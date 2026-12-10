//! Every query an agent adds, edits or runs has a name (Phase 12, board
//! AgentNames; phase 14c): the agent's `name` on any tool that takes SQL
//! (run, batch, ask_to_run, explain, dry_run, open_file, edit_file and
//! run_file), one per statement; a statement it leaves unnamed gets Jnana's
//! generated one (`named_by: jnana`). Jnana writes it as the query's
//! `-- jnana:` comment (files) or keeps it with the run in History
//! (terminals). More names than statements are refused (`names_extra`).
//!
//! A name the user set wins ("kept the user's name"); another comment above
//! a query stays ("kept the existing comment").

use std::ops::Range;

use jnana_db::Engine;
use jnana_db::names::{self, Above};
use serde_json::{Value, json};

use super::errors::{AgentError, Code, err};

/// What the tool descriptions say about `name`.
pub(super) const NAME_DOC: &str = "A short, sentence-case name for the query that says what it finds or changes, like \"Failed payments this week\" (about 48 characters at most). Jnana writes it above the query as a -- jnana: comment and History keeps it. Several statements: a list, one name per statement in order. Leave it out (or give fewer) and Jnana names the rest itself (named_by: jnana); more names than statements are refused (names_extra). A name the user gave a query is kept.";

/// Who named a statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NamedBy {
    /// The agent's `name`, or its own `-- jnana:` line above the statement.
    Agent,
    /// Jnana's generated name (`jnana_db::names::generate`), or "Query N".
    Jnana,
}

impl NamedBy {
    pub(super) fn word(self) -> &'static str {
        match self {
            NamedBy::Agent => "agent",
            NamedBy::Jnana => "jnana",
        }
    }
}

/// `named_by` for an answer, in statement order.
pub(super) fn named_by_json(named: &[(String, NamedBy)]) -> Value {
    json!(named.iter().map(|(_, by)| by.word()).collect::<Vec<_>>())
}

/// The names alone.
pub(super) fn only_names(named: &[(String, NamedBy)]) -> Vec<String> {
    named.iter().map(|(n, _)| n.clone()).collect()
}

/// The longest name kept (the board's "about 48", with room).
const NAME_MAX: usize = 80;

/// The `name` input schema shared by the tools.
pub(super) fn schema() -> Value {
    json!({
        "type": ["string", "array"],
        "items": { "type": "string" },
        "description": NAME_DOC,
    })
}

/// A sent name on one line, trimmed, at most [`NAME_MAX`] characters.
pub(super) fn clean(name: &str) -> String {
    let one: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let one = one.strip_prefix(names::PREFIX).map(str::trim).unwrap_or(&one).to_string();
    one.chars().take(NAME_MAX).collect()
}

/// The names the call sent: `name` as a string or a list of strings.
pub(super) fn sent(args: &Value) -> Vec<String> {
    match args.get("name") {
        Some(Value::String(s)) => Some(clean(s)).filter(|s| !s.is_empty()).into_iter().collect(),
        Some(Value::Array(a)) => a.iter().map(|v| v.as_str().map(clean).unwrap_or_default()).collect(),
        _ => Vec::new(),
    }
}

/// The statements of `sql` that take a name (not commands such as `\d`,
/// SET, SHOW, BEGIN or COMMIT), as byte ranges. The terminal's own rule
/// (`is_command`), so the count is the one the run uses: a statement
/// Jnana can't name (`SELECT … FROM (VALUES …) v`) still takes one
/// ("Query N" when none is given).
pub(super) fn nameable(sql: &str, engine: Engine) -> Vec<Range<usize>> {
    jnana_db::sql::split_with_ranges(sql, engine)
        .into_iter()
        .filter(|r| sql.get(r.clone()).is_some_and(|s| !s.trim().is_empty() && !jnana_terminal::names::is_command(s)))
        .collect()
}

/// One name per nameable statement of `sql`, in order (14c): the ones
/// sent, in order; else a `-- jnana:` line the agent wrote above the
/// statement; else Jnana's generated name ("Query N" when it has none).
/// More names than statements: `names_extra`.
pub(super) fn fill(args: &Value, sql: &str, engine: Engine) -> Result<Vec<(String, NamedBy)>, AgentError> {
    let stmts = nameable(sql, engine);
    let sent = sent(args);
    if !stmts.is_empty() && sent.len() > stmts.len() {
        return Err(extra(stmts.len(), sent.len(), &commands_in(sql, engine)));
    }
    let mut out: Vec<(String, NamedBy)> = Vec::with_capacity(stmts.len());
    for (i, r) in stmts.iter().enumerate() {
        let named = match sent.get(i).filter(|s| !s.is_empty()) {
            Some(n) => (n.clone(), NamedBy::Agent),
            None => match names::above(sql, r.start, engine).0 {
                Above::Jnana(n) if !n.trim().is_empty() => (clean(&n), NamedBy::Agent),
                _ => {
                    // Unique within the call: "… (2)" for a second one alike.
                    let taken: Vec<String> = out.iter().map(|(n, _)| n.clone()).collect();
                    (distinct(generated(sql.get(r.clone()).unwrap_or_default(), engine, i), &taken), NamedBy::Jnana)
                }
            },
        };
        out.push(named);
    }
    Ok(out)
}

/// `name`, or `name (2)`, `name (3)`… when `taken` has it already (Jnana's
/// names for statements alike in one call, so History tells them apart).
pub(super) fn distinct(name: String, taken: &[String]) -> String {
    let used = |n: &str| taken.iter().any(|t| t.eq_ignore_ascii_case(n));
    if !used(&name) {
        return name;
    }
    (2..).map(|k| format!("{name} ({k})")).find(|n| !used(n)).expect("some number is free")
}

/// [`fill`]'s names alone.
pub(super) fn require(args: &Value, sql: &str, engine: Engine) -> Result<Vec<String>, AgentError> {
    fill(args, sql, engine).map(|named| only_names(&named))
}

/// The name of a call that takes one statement (`explain`, `dry_run`):
/// the first sent, or Jnana's for `sql`.
pub(super) fn fill_one(args: &Value, sql: &str, engine: Engine) -> Result<(String, NamedBy), AgentError> {
    let sent = sent(args);
    if sent.len() > 1 {
        return Err(extra(1, sent.len(), &[]));
    }
    Ok(match sent.into_iter().find(|s| !s.is_empty()) {
        Some(n) => (n, NamedBy::Agent),
        None => (generated(sql, engine, 0), NamedBy::Jnana),
    })
}

/// Jnana's name for statement `i` (0-based): generated, or "Query N".
pub(super) fn generated(stmt: &str, engine: Engine, i: usize) -> String {
    names::generate(stmt, engine).map(|n| clean(&n)).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Query {}", i + 1))
}

/// More names than statements (`names_extra`); `commands`: the statements
/// of the input that take no name ([`commands_in`]), said so the agent
/// sees why its count was off.
pub(super) fn extra(statements: usize, sent: usize, commands: &[String]) -> AgentError {
    let what = if statements == 1 { "1 statement".to_string() } else { format!("{statements} statements") };
    let why = match commands {
        [] => String::new(),
        [one] => format!(" ({one} takes no name: commands such as BEGIN, COMMIT, SET and \\d never do)"),
        many => format!(" ({} take no name: commands such as BEGIN, COMMIT, SET and \\d never do)", many.join(", ")),
    };
    let hint = match commands {
        [] => "argument: name; leave a name out and Jnana names that statement".to_string(),
        cmds => format!("leave {} unnamed: name only the other statements, in order (argument: name); leave a name out and Jnana names that statement", cmds.join(", ")),
    };
    err(Code::NamesExtra, format!("{sent} names for {what}{why}: give at most one name per statement, in order")).hint(hint)
}

/// The statements of `sql` that take no name (commands: BEGIN, COMMIT,
/// SET, `\d`…), each by its first word, in order, once each.
pub(super) fn commands_in(sql: &str, engine: Engine) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in jnana_db::sql::split_with_ranges(sql, engine) {
        let Some(s) = sql.get(r) else { continue };
        if s.trim().is_empty() || !jnana_terminal::names::is_command(s) {
            continue;
        }
        let word = s.split_whitespace().find(|w| !w.starts_with("--")).unwrap_or("").trim_end_matches(';').to_ascii_uppercase();
        if !word.is_empty() && !out.contains(&word) {
            out.push(word);
        }
    }
    out
}

/// The words a tool answers with, for what happened to a name.
pub(super) fn outcome_word(o: &jnana_query::AgentNameOutcome) -> &'static str {
    match o {
        jnana_query::AgentNameOutcome::Written => "written",
        jnana_query::AgentNameOutcome::KeptUserName => "kept the user's name",
        jnana_query::AgentNameOutcome::KeptComment => "kept the existing comment",
        jnana_query::AgentNameOutcome::NotNameable => "not named (a command)",
    }
}

/// `text` with `-- jnana: <name>` above each nameable statement that has
/// nothing above it (a new file's text), and what happened to each name.
pub(super) fn write_into(text: &str, sent: &[String], engine: Engine) -> (String, Vec<(String, &'static str)>) {
    let stmts = nameable(text, engine);
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut report = Vec::new();
    for (i, r) in stmts.iter().enumerate() {
        let Some(name) = (if stmts.len() == 1 { sent.first() } else { sent.get(i) }).filter(|s| !s.is_empty()) else { continue };
        match names::above(text, r.start, engine).0 {
            Above::Nothing => {
                if let Some(e) = names::edit(text, r.start, &names::Decision::Add(name.clone()), engine) {
                    edits.push(e);
                }
                report.push((name.clone(), "written"));
            }
            Above::Jnana(own) => report.push((clean(&own), "written")),
            Above::OtherComment => report.push((name.clone(), "kept the existing comment")),
        }
    }
    let mut out = text.to_string();
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    for (r, s) in edits {
        if r.end <= out.len() && out.is_char_boundary(r.start) && out.is_char_boundary(r.end) {
            out.replace_range(r, &s);
        }
    }
    (out, report)
}

/// The statements of a file's `text`, each with its 1-based number, line,
/// name (its `-- jnana:` comment) and label: the name, or "Query N" by its
/// place in the file (a label only, never written).
pub(super) fn file_queries(text: &str, engine: Engine) -> Vec<Value> {
    jnana_db::sql::split_with_ranges(text, engine)
        .into_iter()
        .enumerate()
        .map(|(i, r)| {
            let name = match names::above(text, r.start, engine).0 {
                Above::Jnana(n) => Some(clean(&n)),
                _ => None,
            };
            let line = text[..r.start].matches('\n').count() + 1;
            let label = name.clone().unwrap_or_else(|| format!("Query {}", i + 1));
            json!({ "statement": i + 1, "line": line, "name": name, "label": label, "sql": text[r].trim() })
        })
        .collect()
}

/// `(label, sql)` of each statement of `text` within byte `range` (all
/// when `None`): what an Activity step about a file lists.
pub(super) fn listed(text: &str, engine: Engine, only: Option<&[usize]>) -> Vec<(String, String)> {
    file_queries(text, engine)
        .into_iter()
        .filter(|q| only.is_none_or(|o| q["statement"].as_u64().is_some_and(|n| o.contains(&(n as usize)))))
        .map(|q| (q["label"].as_str().unwrap_or_default().to_string(), q["sql"].as_str().unwrap_or_default().to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 14c: a statement without a name gets Jnana's.
    #[test]
    fn a_missing_name_is_filled_in_by_jnana() {
        let sql = "select * from orders";
        let named = fill(&json!({ "sql": "select 1" }), sql, Engine::Postgres).unwrap();
        assert_eq!(named.len(), 1);
        assert_eq!(named[0].1, NamedBy::Jnana);
        assert_eq!(named[0].0, generated(sql, Engine::Postgres, 0));
        assert!(!named[0].0.is_empty());
        assert_eq!(named_by_json(&named), json!(["jnana"]));
        // A blank name counts as none.
        assert_eq!(fill_one(&json!({ "name": "  " }), sql, Engine::Postgres).unwrap().1, NamedBy::Jnana);
        assert_eq!(fill_one(&json!({ "name": "Orders" }), sql, Engine::Postgres).unwrap(), ("Orders".to_string(), NamedBy::Agent));
    }

    /// Acceptance: three INSERTs alike, unnamed, in one run got one name.
    #[test]
    fn generated_names_are_unique_within_a_call() {
        let sql = "insert into jnana_accept (id) values (1);\ninsert into jnana_accept (id) values (2);\ninsert into jnana_accept (id) values (3);\ncommit;";
        let named = fill(&json!({}), sql, Engine::Oracle).unwrap();
        let names = only_names(&named);
        assert_eq!(names.len(), 3, "COMMIT takes no name: {names:?}");
        assert_eq!(names[1], format!("{} (2)", names[0]));
        assert_eq!(names[2], format!("{} (3)", names[0]));
        assert!(named.iter().all(|(_, by)| *by == NamedBy::Jnana));
        // The agent's own name is never changed.
        let given = fill(&json!({ "name": ["Add row", "Add row"] }), sql, Engine::Oracle).unwrap();
        assert_eq!((given[0].0.as_str(), given[1].0.as_str()), ("Add row", "Add row"));
        assert_eq!(distinct("X".into(), &["x".into(), "X (2)".into()]), "X (3)");
    }

    #[test]
    fn given_names_apply_in_order_and_the_rest_are_generated() {
        let sql = "select * from orders;\nselect * from refunds;";
        let both = fill(&json!({ "name": ["Orders", "Refunds"] }), sql, Engine::Postgres).unwrap();
        assert_eq!(both, vec![("Orders".to_string(), NamedBy::Agent), ("Refunds".to_string(), NamedBy::Agent)]);
        let one = fill(&json!({ "name": "Orders" }), sql, Engine::Postgres).unwrap();
        assert_eq!(one[0], ("Orders".to_string(), NamedBy::Agent), "the given name is the first statement's");
        assert_eq!(one[1].1, NamedBy::Jnana, "the second is Jnana's");
        assert_eq!(named_by_json(&one), json!(["agent", "jnana"]));
    }

    #[test]
    fn more_names_than_statements_are_refused() {
        let e = fill(&json!({ "name": ["A", "B", "C"] }), "select 1;\nselect 2;", Engine::Postgres).unwrap_err();
        assert_eq!(e.code, super::super::errors::Code::NamesExtra);
        assert_eq!(e.message, "3 names for 2 statements: give at most one name per statement, in order");
        // A COMMIT among them: said, so the agent sees why.
        let e = fill(&json!({ "name": ["A", "B", "C"] }), "insert into t values (1);\ninsert into t values (2);\ncommit;", Engine::Postgres).unwrap_err();
        assert_eq!(e.message, "3 names for 2 statements (COMMIT takes no name: commands such as BEGIN, COMMIT, SET and \\d never do): give at most one name per statement, in order");
        assert_eq!(commands_in("begin;\nset x = 1;\nselect 1;\ncommit;\nCOMMIT;", Engine::Postgres), vec!["BEGIN", "SET", "COMMIT"]);
        assert_eq!(fill_one(&json!({ "name": ["A", "B"] }), "select 1", Engine::Postgres).unwrap_err().code, super::super::errors::Code::NamesExtra);
    }

    #[test]
    fn a_statement_jnana_cannot_name_is_query_n() {
        assert_eq!(generated("\\d orders", Engine::Postgres, 2), "Query 3");
    }

    #[test]
    fn commands_need_no_name() {
        assert!(require(&json!({}), "\\d orders", Engine::Postgres).unwrap().is_empty());
        assert!(require(&json!({}), "set search_path to shop;", Engine::Postgres).unwrap().is_empty());
    }

    #[test]
    fn a_name_written_above_counts() {
        let sql = "-- jnana: Open orders\nselect * from orders where status = 'open'";
        assert_eq!(fill(&json!({}), sql, Engine::Postgres).unwrap(), vec![("Open orders".to_string(), NamedBy::Agent)]);
    }

    #[test]
    fn names_are_one_clean_line() {
        assert_eq!(clean("  Failed\n payments  "), "Failed payments");
        assert_eq!(clean("-- jnana: Failed payments"), "Failed payments");
        assert_eq!(clean(&"x".repeat(200)).len(), NAME_MAX);
    }

    #[test]
    fn a_new_files_text_gets_names_and_keeps_other_comments() {
        let text = "select * from orders;\n\n/* daily */\nselect * from refunds;\n";
        let (out, report) = write_into(text, &["Orders".into(), "Refunds".into()], Engine::Postgres);
        assert!(out.starts_with("-- jnana: Orders\nselect * from orders;"), "{out}");
        assert!(out.contains("/* daily */\nselect * from refunds;"));
        assert!(!out.contains("-- jnana: Refunds"));
        assert_eq!(report[1].1, "kept the existing comment");
    }

    #[test]
    fn unnamed_statements_are_labelled_query_n() {
        let text = "-- jnana: Orders\nselect * from orders;\nselect * from refunds;";
        let q = file_queries(text, Engine::Postgres);
        assert_eq!(q[0]["label"], "Orders");
        assert_eq!(q[1]["label"], "Query 2");
        assert_eq!(q[1]["name"], Value::Null);
        assert_eq!(q[1]["line"], 3);
    }

    #[test]
    fn a_statement_jnana_cannot_name_still_counts() {
        let values = "select * from (values (1, 'a'), (2, 'b')) v";
        assert_eq!(nameable(values, Engine::Postgres).len(), 1);
        assert_eq!(fill(&json!({}), values, Engine::Postgres).unwrap()[0].0, "Query 1");
        let script = format!("select 1;\nselect 2;\n{values};\nselect 3;");
        let names = json!({ "name": ["One", "Two", "Values", "Three"] });
        let filled = fill(&names, &script, Engine::Postgres).expect("4 names for 4 statements");
        assert_eq!(only_names(&filled), vec!["One", "Two", "Values", "Three"]);
        // Commands still take none.
        assert_eq!(nameable("begin;\nselect 1;\ncommit;", Engine::Postgres).len(), 1);
    }
}
