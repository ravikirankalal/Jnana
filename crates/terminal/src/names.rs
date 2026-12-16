//! Query names in the terminal (phase 12d, board TerminalRules).
//!
//! A terminal has no file, so a name lives on the block and in History.
//! Names are decided before a run (they are deterministic and local), go
//! to History with the run ([`jnana_db::RunRequest::names`]), and show on
//! the block once it finishes (an agent's at once, with its reason).
//!
//! - An agent's statement: the name it sent.
//! - A typed statement: `-- jnana: X` directly above it is the user's name,
//!   as is; any other comment above: no name; nothing above: Jnana's name
//!   from the SQL (when Preferences › Name queries in the terminal is on).
//! - Commands (`\d`, SET, SHOW, settings) and BEGIN / COMMIT / ROLLBACK: no
//!   name; nor Jnana's own lines around a dry run.
//! - A dry run, then the real run: the same name on both.
//!
//! The pure planning here is tested on its own; [`api`] is the one place
//! that reaches other owners' Phase 12 APIs.

use std::collections::HashMap;
use std::ops::Range;

use jnana_db::Engine;

use crate::block::{BlockName, NameBy};
use crate::tab::sql_key;

/// The `-- jnana:` prefix (`jnana_db::names::PREFIX`).
pub const PREFIX: &str = "-- jnana:";

/// Who is running an input, for naming it.
#[derive(Debug, Clone, Default)]
pub struct Who<'a> {
    /// Preferences › Name queries in the terminal: Jnana names the user's
    /// statements. Agents name theirs either way (History needs them).
    pub names_on: bool,
    /// The agent running it (its name), with the names it sent, one per
    /// statement in order.
    pub agent: Option<(&'a str, &'a [String])>,
    /// An ask to run waits: the name the agent put in the prompt, and the
    /// agent's name. Running it unchanged keeps the agent's name.
    pub ask: Option<(&'a str, &'a str)>,
    /// Lines Jnana added around a dry run (never named).
    pub added: &'a [String],
    /// Names of earlier dry runs, by statement (the real run takes the
    /// same name).
    pub dry_named: Option<&'a HashMap<String, BlockName>>,
}

/// What an input's statements are called, and whether it splits into one
/// block per statement.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    /// One per step of the parsed input: a name for a named SQL statement.
    pub names: Vec<Option<BlockName>>,
    /// Several statements in one go: each statement's text as typed
    /// (with the comment above it), one block each. `None`: one block.
    pub pieces: Option<Vec<String>>,
}

/// Plans names for `input`, parsed into steps whose SQL is `sql` (`None`
/// for a step that isn't SQL). `split`: whether several statements may
/// become several blocks (not for a dry run or the settings sheet).
pub fn plan(input: &str, sql: &[Option<&str>], engine: Engine, who: &Who, split: bool) -> Plan {
    let ranges = jnana_db::sql::split_with_ranges(input, engine);
    let sql_steps = sql.iter().filter(|s| s.is_some()).count();
    // The statements' places in the input, when the splitter and the
    // console agree on them (they don't for client commands mixed in, or
    // a delimiter change): the comment above each is read there.
    let starts: Option<Vec<usize>> = (ranges.len() == sql_steps).then(|| ranges.iter().map(|r| r.start).collect());
    let mut names = Vec::with_capacity(sql.len());
    let (mut k, mut nameable) = (0usize, 0usize);
    for step in sql {
        let Some(text) = step else {
            names.push(None);
            continue;
        };
        let start = starts.as_ref().and_then(|s| s.get(k).copied());
        k += 1;
        if is_command(text) || who.added.iter().any(|a| sql_key(a) == sql_key(text)) {
            names.push(None);
            continue;
        }
        let i = nameable;
        nameable += 1;
        names.push(name_one(input, start, text, engine, who, i));
    }
    // Statements Jnana added (Phase 19: the COMMIT after an allowed write)
    // stay in the block of the statement they serve; only the sender's own
    // statements split it.
    let own = sql.iter().flatten().filter(|t| !who.added.iter().any(|a| sql_key(a) == sql_key(t))).count();
    let pieces = (split && own >= 2 && sql_steps == sql.len() && ranges.len() == sql_steps).then(|| pieces(input, &ranges, engine));
    Plan { names, pieces }
}

fn name_one(input: &str, start: Option<usize>, sql: &str, engine: Engine, who: &Who, i: usize) -> Option<BlockName> {
    // The real run after a dry run: the user's rename of the dry run (made
    // before answering) wins; otherwise the agent's own name for this run
    // does, as any other run.
    if let Some(n) = who.dry_named.and_then(|m| m.get(&sql_key(sql))).filter(|n| n.by == NameBy::User || who.agent.is_none()) {
        return Some(n.clone());
    }
    if let Some((agent, sent)) = who.agent {
        let sent = sent.get(i).or(if sent.len() == 1 { sent.first() } else { None });
        return match sent.map(|s| clean(s)).filter(|s| !s.is_empty()) {
            Some(s) => Some(BlockName::new(s, NameBy::Agent(agent.to_string()))),
            // Not sent (an agent from before names): Jnana's.
            None => api::generate(sql, engine).map(|s| BlockName::new(s, NameBy::Jnana)),
        };
    }
    match start.map(|s| api::above(input, s, engine)).unwrap_or(Above::Nothing) {
        Above::Jnana(text) => {
            let text = clean(&text);
            match who.ask {
                // The agent's name, run as it put it there.
                Some((asked, agent)) if clean(asked) == text => Some(BlockName::new(text, NameBy::Agent(agent.to_string()))),
                _ if !who.names_on || text.is_empty() => None,
                _ => Some(BlockName::new(text, NameBy::User)),
            }
        }
        Above::OtherComment => None,
        // Run 9: an asked statement you edited (its name line gone with
        // the edit) is still the one the agent asked for: its name, never
        // one Jnana makes up from the SQL ("Value").
        Above::Nothing if i == 0 && who.ask.is_some_and(|(asked, _)| !clean(asked).is_empty()) => {
            who.ask.map(|(asked, agent)| BlockName::new(clean(asked), NameBy::Agent(agent.to_string())))
        }
        Above::Nothing if who.names_on => api::generate(sql, engine).map(|s| BlockName::new(s, NameBy::Jnana)),
        Above::Nothing => None,
    }
}

/// What sits on the line directly above a statement (`jnana_db::names::Above`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Above {
    Nothing,
    Jnana(String),
    OtherComment,
}

/// Each statement's text as typed, the comments above it included: from
/// the end of the statement before (after its terminator) to its own end.
fn pieces(input: &str, ranges: &[Range<usize>], engine: Engine) -> Vec<String> {
    let mut out = Vec::with_capacity(ranges.len());
    let mut from = 0;
    for (i, r) in ranges.iter().enumerate() {
        let end = if i + 1 == ranges.len() { input.len() } else { after_terminator(input, r.end, engine) };
        out.push(input[from.min(r.start)..end].trim().to_string());
        from = end;
    }
    out
}

/// Past a statement's terminator (`;`, or SQL*Plus's `/` on its own line).
fn after_terminator(input: &str, end: usize, engine: Engine) -> usize {
    let rest = &input[end..];
    let skipped = rest.len() - rest.trim_start_matches([' ', '\t']).len();
    let at = end + skipped;
    let tail = &input[at..];
    if tail.starts_with(';') {
        return at + 1;
    }
    // SQL*Plus: a `/` alone on the next line ends the block.
    if engine == Engine::Oracle {
        let line = tail.trim_start();
        let after = line.strip_prefix('/').map(|r| r.trim_start_matches([' ', '\t']));
        if after.is_some_and(|r| r.is_empty() || r.starts_with(['\n', '\r'])) {
            return input.len() - line.len() + 1;
        }
    }
    at
}

/// A name on one line, trimmed, at most a sentence (no trailing period).
pub fn clean(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").trim_end_matches('.').trim().to_string()
}

/// Commands, not queries (never named): transaction control, session
/// settings and the client's commands.
pub fn is_command(sql: &str) -> bool {
    let body = strip_leading_comments(sql);
    if body.starts_with('\\') {
        return true;
    }
    let words: Vec<String> = body.split(|c: char| c.is_whitespace() || c == ';' || c == '(').filter(|w| !w.is_empty()).take(2).map(str::to_ascii_uppercase).collect();
    let first = words.first().map(String::as_str).unwrap_or("");
    let second = words.get(1).map(String::as_str).unwrap_or("");
    match first {
        "" => true,
        // BEGIN alone opens a transaction; BEGIN followed by code is a
        // PL/SQL or stored-program block.
        "BEGIN" => matches!(second, "" | "TRANSACTION" | "WORK" | "ISOLATION" | "READ"),
        "START" => second == "TRANSACTION",
        "COMMIT" | "ROLLBACK" | "END" | "ABORT" | "SAVEPOINT" | "RELEASE" | "SET" | "SHOW" | "USE" | "RESET" | "DISCARD" | "DESCRIBE" | "DESC" | "PROMPT" | "DEFINE" | "UNDEFINE" | "VARIABLE" | "COLUMN" | "SPOOL" | "CONNECT" | "DELIMITER" => true,
        "ALTER" => second == "SESSION",
        _ => false,
    }
}

fn strip_leading_comments(sql: &str) -> &str {
    let mut s = sql.trim_start();
    loop {
        if let Some(rest) = s.strip_prefix("--") {
            s = rest.split_once('\n').map_or("", |(_, r)| r).trim_start();
        } else if let Some(rest) = s.strip_prefix("/*") {
            s = rest.split_once("*/").map_or("", |(_, r)| r).trim_start();
        } else {
            return s;
        }
    }
}

/// The input without its `-- jnana:` lines: what ↑ and ⌃R bring back
/// (the SQL only; the name stays with the run in History).
pub fn strip_names(input: &str) -> String {
    let kept: Vec<&str> = input.split('\n').filter(|l| !l.trim_start().to_ascii_lowercase().starts_with(PREFIX)).collect();
    kept.join("\n").trim().to_string()
}

/// The `-- jnana:` line for `name`, as an ask puts it in the prompt.
pub fn comment_line(name: &str) -> String {
    format!("{PREFIX} {}", clean(name))
}

/// Whether an agent's reason says the same as its name (Jnana compares the
/// words): then the block shows the name alone, so the header never
/// repeats itself.
pub fn reason_repeats_name(name: &str, reason: &str) -> bool {
    let (n, r) = (words(name), words(reason));
    if r.is_empty() {
        return true;
    }
    if n.is_empty() {
        return false;
    }
    let extra_in_reason = r.iter().filter(|w| !n.contains(*w)).count();
    let extra_in_name = n.iter().filter(|w| !r.contains(*w)).count();
    extra_in_reason == 0 || (extra_in_name == 0 && extra_in_reason <= 1)
}

/// The words that carry meaning, lowercased, light plurals folded.
fn words(text: &str) -> Vec<String> {
    const SMALL: &[&str] = &["a", "an", "the", "of", "for", "by", "in", "on", "to", "and", "or", "with", "from", "at", "s", "this", "that", "these", "those", "is", "are"];
    let mut out: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| !w.is_empty() && !SMALL.contains(&w.as_str()))
        .map(|w| if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") { w[..w.len() - 1].to_string() } else { w })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The cross-owner Phase 12 APIs, in one place: `jnana_db::names`
/// (db-owner), History's names (db-owner), the run's names
/// ([`jnana_db::RunRequest`]) and `AppPrefs` (shell-owner).
pub(crate) mod api {
    use super::Above;
    use crate::block::{BlockName, NameBy};
    use gpui_kit::App;
    use jnana_db::Engine;

    /// A name from the SQL (`jnana_db::names::generate`); `None` for commands.
    pub fn generate(sql: &str, engine: Engine) -> Option<String> {
        jnana_db::names::generate(sql, engine)
    }

    /// The comment directly above the statement starting at `start`.
    pub fn above(text: &str, start: usize, engine: Engine) -> Above {
        match jnana_db::names::above(text, start, engine).0 {
            jnana_db::names::Above::Nothing => Above::Nothing,
            jnana_db::names::Above::Jnana(name) => Above::Jnana(name),
            jnana_db::names::Above::OtherComment => Above::OtherComment,
        }
    }

    /// Preferences › Name queries in the terminal (on by default).
    pub fn names_in_terminal(cx: &App) -> bool {
        jnana_ui::AppPrefs::global(cx).names_in_terminal()
    }

    pub fn named_by(by: &NameBy) -> jnana_db::history::NamedBy {
        match by {
            NameBy::Jnana => jnana_db::history::NamedBy::Jnana,
            NameBy::User => jnana_db::history::NamedBy::User,
            NameBy::Agent(name) => jnana_db::history::NamedBy::Agent(name.clone()),
        }
    }

    fn name_by(by: &jnana_db::history::NamedBy) -> NameBy {
        match by {
            jnana_db::history::NamedBy::Jnana => NameBy::Jnana,
            jnana_db::history::NamedBy::User => NameBy::User,
            jnana_db::history::NamedBy::Agent(name) => NameBy::Agent(name.clone()),
        }
    }

    /// The run's names for History: the one statement a terminal run sends.
    pub fn run_names(name: Option<&BlockName>, reason: Option<String>) -> Vec<jnana_db::gate::RunName> {
        name.map(|n| jnana_db::gate::RunName { statement: 0, name: n.text.clone(), by: named_by(&n.by), was: n.was.clone(), reason })
            .into_iter()
            .collect()
    }

    /// A rename on a block (or Let Jnana name it), into History.
    pub fn record_rename(connection: uuid::Uuid, engine: Engine, sql: &str, name: &BlockName, cx: &App) {
        if let Some(h) = jnana_connections::StatementLog::global(cx).read(cx).history() {
            h.record_name(connection, Some(engine), sql, &name.text, named_by(&name.by));
        }
    }

    /// Names History keeps for this connection's recent queries, by
    /// statement (⌃R matches and shows them).
    pub fn history_names(connection: Option<uuid::Uuid>, cx: &App) -> Vec<(String, BlockName)> {
        let Some(h) = jnana_connections::StatementLog::global(cx).read(cx).history() else { return Vec::new() };
        h.recent_queries(connection, 2_000)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|q| {
                let name = q.name?;
                let by = q.named_by.as_ref().map(name_by).unwrap_or(NameBy::Jnana);
                Some((crate::tab::sql_key(&q.text), BlockName::new(name, by)))
            })
            .collect()
    }

    /// The name History has for this query when someone other than Jnana
    /// gave it (a rename in History, an agent): the terminal keeps it.
    pub fn kept_name(connection: uuid::Uuid, engine: Engine, sql: &str, cx: &App) -> Option<BlockName> {
        let h = jnana_connections::StatementLog::global(cx).read(cx).history()?;
        let q = h.query(jnana_db::history::QueryKey::of(connection, engine, sql)).ok()??;
        let (name, by) = (q.name?, q.named_by.as_ref().map(name_by)?);
        (by != NameBy::Jnana).then(|| BlockName::new(name, by))
    }
}

#[cfg(test)]
mod ask_name_tests {
    use super::*;

    /// Run 9: the Run box's statement keeps the agent's name, run as asked
    /// or edited (even with its name line gone); a name you typed wins.
    #[test]
    fn an_edited_ask_keeps_the_agent_s_name() {
        let who = Who { names_on: true, ask: Some(("Mark 1042 shipped", "Qa26Bot")), ..Who::default() };
        let agent = Some(BlockName::new("Mark 1042 shipped", NameBy::Agent("Qa26Bot".into())));
        let as_asked = "-- jnana: Mark 1042 shipped\nupdate orders set value = 1 where id = 1042;";
        assert_eq!(plan(as_asked, &[Some("update orders set value = 1 where id = 1042")], Engine::Postgres, &who, true).names, vec![agent.clone()]);
        let edited = "update orders set value = 2 where id = 1042;";
        assert_eq!(plan(edited, &[Some("update orders set value = 2 where id = 1042")], Engine::Postgres, &who, true).names, vec![agent], "not \"Value\"");
        let renamed = "-- jnana: My fix\nupdate orders set value = 2 where id = 1042;";
        assert_eq!(plan(renamed, &[Some("update orders set value = 2 where id = 1042")], Engine::Postgres, &who, true).names, vec![Some(BlockName::new("My fix", NameBy::User))]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_that_says_the_name_is_left_out() {
        assert!(reason_repeats_name("Orders this week, by status", "Orders this week by status"));
        assert!(reason_repeats_name("Orders this week, by status", "Show orders this week by status"));
        assert!(reason_repeats_name("Failed payments", ""));
        assert!(!reason_repeats_name("Orders this week, by status", "You asked why pending orders went up"));
        assert!(!reason_repeats_name("Put customer 4410’s pending orders on hold", "To stop them shipping before the invoice clears"));
    }

    #[test]
    fn commands_are_not_named() {
        for c in ["BEGIN;", "begin", "COMMIT", "rollback;", "SET search_path TO x", "show timezone", "\\d orders", "START TRANSACTION", "alter session set nls_date_format='YYYY'", "-- a note\nSET x = 1", "USE shop", "SAVEPOINT a"] {
            assert!(is_command(c), "{c}");
        }
        for q in ["select 1", "update orders set status = 'x'", "BEGIN\n  dbms_output.put_line('x');\nEND;", "with a as (select 1) select * from a", "alter table t add c int", "settle"] {
            assert!(!is_command(q), "{q}");
        }
    }

    #[test]
    fn recall_brings_back_the_sql_only() {
        assert_eq!(strip_names("-- jnana: Failed payments\nselect * from payments;"), "select * from payments;");
        assert_eq!(strip_names("-- a note\nselect 1;"), "-- a note\nselect 1;");
        assert_eq!(comment_line("  Hold customer  4410’s orders. "), "-- jnana: Hold customer 4410’s orders");
    }

    #[test]
    fn several_statements_split_with_their_comments() {
        let input = "select 1;\n-- jnana: Two\nselect 2;  select 3";
        let ranges = jnana_db::sql::split_with_ranges(input, Engine::Postgres);
        assert_eq!(pieces(input, &ranges, Engine::Postgres), vec!["select 1;", "-- jnana: Two\nselect 2;", "select 3"]);
    }

    #[test]
    fn plans_split_only_plain_statements() {
        let who = Who { names_on: false, ..Who::default() };
        let input = "select 1;\nselect 2;";
        let p = plan(input, &[Some("select 1"), Some("select 2")], Engine::Postgres, &who, true);
        assert_eq!(p.pieces.as_ref().map(Vec::len), Some(2));
        assert_eq!(p.names, vec![None, None], "naming off: no names for typed statements");
        // Not split: a dry run, or a client command among them.
        assert_eq!(plan(input, &[Some("select 1"), Some("select 2")], Engine::Postgres, &who, false).pieces, None);
        assert_eq!(plan("select 1;\n\\x", &[Some("select 1"), None], Engine::Postgres, &who, true).pieces, None);
    }

    #[test]
    fn agents_name_theirs_and_commands_and_added_lines_are_skipped() {
        let sent = vec!["Put customer 4410’s pending orders on hold".to_string()];
        let added = vec!["BEGIN;".to_string(), "ROLLBACK;".to_string()];
        let who = Who { names_on: false, agent: Some(("Claude Code", &sent)), added: &added, ..Who::default() };
        let input = "BEGIN;\nupdate orders set status = 'on_hold' where customer_id = 4410;\nROLLBACK;";
        let p = plan(input, &[Some("BEGIN"), Some("update orders set status = 'on_hold' where customer_id = 4410"), Some("ROLLBACK")], Engine::Postgres, &who, false);
        assert_eq!(p.names[0], None);
        assert_eq!(p.names[1], Some(BlockName::new(sent[0].clone(), NameBy::Agent("Claude Code".into()))));
        assert_eq!(p.names[2], None);
        // The real run after it takes the dry run's name, even one the user changed.
        let mut dry = HashMap::new();
        dry.insert(sql_key("update orders set status = 'on_hold' where customer_id = 4410"), BlockName::new("Hold 4410", NameBy::User));
        let other = vec!["Something else".to_string()];
        let who = Who { agent: Some(("Claude Code", &other)), dry_named: Some(&dry), ..Who::default() };
        let p = plan("update orders set status = 'on_hold' where customer_id = 4410;", &[Some("update orders set status = 'on_hold' where customer_id = 4410")], Engine::Postgres, &who, true);
        assert_eq!(p.names, vec![Some(BlockName::new("Hold 4410", NameBy::User))]);
        // A stale dry-run name the agent gave never overrides the name it
        // sends now (retest 3: "Final rows…" over "All rows…").
        let sql = "SELECT * FROM jnana_b ORDER BY id";
        let mut stale = HashMap::new();
        stale.insert(sql_key(sql), BlockName::new("Final rows of jnana_b", NameBy::Agent("Claude Code".into())));
        let now = vec!["All rows of jnana_b".to_string()];
        let who = Who { agent: Some(("Claude Code", &now)), dry_named: Some(&stale), ..Who::default() };
        let p = plan(&format!("{sql};"), &[Some(sql)], Engine::Postgres, &who, true);
        assert_eq!(p.names, vec![Some(BlockName::new("All rows of jnana_b", NameBy::Agent("Claude Code".into())))]);
    }
}
