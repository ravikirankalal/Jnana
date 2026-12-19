//! The Agent panel's list (phase 20, canvas "Jnana phase 20: agent
//! activity", approved): the terminal's margin lifted out and stacked. Each
//! activity is one row of at most two lines (who, what in plain words, the
//! clock; then ◷ run time and the state word, in the margin's own icons and
//! colours), with everything else in the selected row's detail: the reason,
//! the outcome in words, the user's part, what the agent was told, and the
//! one way to its block. Never SQL, not even in the detail: an unnamed
//! statement says Jnana's generated name or its kind ("Update on orders").
//!
//! Pure: the workspace reads the record (`AgentSteps`, the blocks' facts,
//! the tabs) into [`Facts`], and draws the [`Row`]s and [`Item`]s with
//! theme tokens only.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use chrono::{DateTime, Local};
use jnana_db::Engine;
use jnana_terminal::{BlockFacts, MarginStatus, TxnState};
use jnana_ui::{EntryKind, MarkKind};

/// Quiet this long between two rows: a "12 min later" break.
pub const BREAK_SECS: i64 = 10 * 60;
/// A code run of more steps than this folds to its last [`FOLDED_TAIL`].
pub const MAX_STEPS: usize = 10;
pub const FOLDED_TAIL: usize = 5;

/// Who an entry is by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    /// An agent, by its name.
    Agent(String),
    You,
    /// Jnana, for the agent (an automatic COMMIT or rollback, a merge note).
    Jnana,
}

/// The tag of a write the user was asked to run on the card and didn't
/// (Don't run, or no answer).
pub const ASKED: &str = "asked";
/// The title of a wait_transaction step that waits for the user.
pub const WAITS_FOR_COMMIT: &str = "Waiting for your Commit or Roll back";
/// Run 10: the outcome of a call held while the user decides ("held: to
/// close Preferences"), and of one whose wait ended first ("not run:
/// held: Preferences was open"). Lower case: outcomes compare so.
pub const HELD: &str = "held:";
pub const HELD_NOT_RUN: &str = "not run: held:";
/// QA Run 12 (c218): a statement kept back because its session was lost
/// or still connecting: "⊘ Not run · not connected", "· still connecting".
pub const NOT_RUN_NOT_CONNECTED: &str = "not run: not connected";
pub const NOT_RUN_CONNECTING: &str = "not run: still connecting";
/// QA Run 12 (c217): an open_terminal whose terminal didn't connect:
/// "× Failed · didn't connect: <why>". Followed by the why.
pub const OPEN_FAILED: &str = "failed: didn't connect:";

/// The tags of presence lines and folded reads (as `agent_steps` records
/// them).
pub use crate::agent_steps::{PRESENCE, READ};

/// What the record says about one entry, read once.
#[derive(Clone, Debug)]
pub struct Facts {
    pub who: Who,
    pub step: Option<u32>,
    /// The agent's reason.
    pub reason: String,
    pub title: String,
    /// The query's name, for a step that runs or hands over SQL.
    pub name: Option<String>,
    /// "dry run", "explain", "waiting", "approved", [`ASKED`], [`PRESENCE`], [`READ`].
    pub tag: Option<String>,
    /// The entry's own outcome word ("declined", "not run: read only"…);
    /// empty when only its block says.
    pub outcome: String,
    /// Its statement, only to name its kind when it has no name; never
    /// shown.
    pub sql: String,
    pub engine: Engine,
    /// The names of the statements a step on a file touched.
    pub queries: Vec<String>,
    /// The same statements' SQL, to tell reads from writes (never shown).
    pub statements: Vec<String>,
    /// How many of a file run's statements failed.
    pub failed: Option<u32>,
    /// How many times in a row (folded reads).
    pub repeat: u32,
    /// What the agent was told: the line under it, the exact answer (JSON
    /// text), and whether it failed.
    pub told: Option<(String, String, bool)>,
    /// Where it happened or waits: "Terminal 2", "late_refunds.sql".
    pub place: Option<String>,
    /// When the entry was made, "16:41:18".
    pub clock: String,
    /// Its block, as the terminal's margin says it.
    pub block: Option<BlockFacts>,
    /// The agent's name, for "RaviBot was told".
    pub agent: String,
    /// How long the user was asked before it ended with no answer.
    pub waited: Option<std::time::Duration>,
}

/// "5 minutes", "1 minute", "45 seconds", "1 min 30 s": how long a request
/// waited for the user, as the detail says it.
pub fn wait_words(d: std::time::Duration) -> String {
    let s = d.as_secs();
    let plural = |n: u64, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    match (s / 60, s % 60) {
        (0, sec) => plural(sec, "second"),
        (min, 0) => plural(min, "minute"),
        (min, sec) => format!("{min} min {sec} s"),
    }
}

/// Which filter an entry also shows under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Plain,
    /// Waits for the user: Needs you.
    Waiting,
    /// Changed data or a file: Changes.
    Change,
    /// Failed, refused or didn't run: Problems.
    Problem,
}

/// The ink a word or a sentence is drawn in: the terminal margin's colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Fg,
    Muted,
    /// Ochre: waiting, uncommitted, refused.
    Warning,
    Danger,
    Success,
    /// Rolled back.
    Rose,
    /// Run time's steel blue.
    Time,
}

/// A row's state word, exactly as the terminal margin draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// The spinner and the time so far.
    Running(String),
    Waiting,
    Failed,
    NotRun,
    Cancelled,
    Refused,
    Uncommitted,
    Committed,
    Autocommitted,
    RolledBack,
    /// A dry run's rollback: muted.
    DryRolledBack,
    InTransaction,
    CantCommit,
    /// A code run's own ends.
    Completed,
    /// Board AG (AGL9): a code run that returned with some of its steps
    /// failed (Danger, ×): "Completed with errors · 1 of 2 steps failed".
    CompletedWithErrors,
    Stopped,
    /// A code run that ended on the user's answer to a step (Deny, or a
    /// step's Cancel): nobody stopped it (QA P20-3).
    Ended,
}

impl State {
    /// Its mark: which of the shared state marks (`jnana_ui::StateMark`,
    /// the one map of state to shape and colour, the terminal's too).
    pub fn icon(&self) -> MarkKind {
        match self {
            State::Running(_) => MarkKind::Running,
            State::Waiting => MarkKind::Waiting,
            State::Uncommitted => MarkKind::Uncommitted,
            State::InTransaction => MarkKind::InTransaction,
            State::Committed => MarkKind::Committed,
            State::Autocommitted => MarkKind::Autocommitted,
            State::Completed => MarkKind::Completed,
            State::Failed | State::CantCommit | State::CompletedWithErrors => MarkKind::Failed,
            State::NotRun | State::Cancelled | State::Stopped | State::Ended => MarkKind::NotRun,
            State::Refused => MarkKind::Refused,
            State::RolledBack => MarkKind::RolledBack,
            State::DryRolledBack => MarkKind::DryRolledBack,
        }
    }

    /// Drawn as its icon alone, its word only on hover or focus: the two
    /// commits.
    pub fn icon_only(&self) -> bool {
        matches!(self, State::Committed | State::Autocommitted)
    }

    /// The icon in the margin's icon column (`None`: the spinner or the
    /// ochre ring, drawn).
    pub fn glyph(&self) -> Option<&'static str> {
        match self {
            State::Running(_) | State::Waiting | State::Uncommitted | State::InTransaction => None,
            State::Failed | State::CantCommit | State::CompletedWithErrors => Some("×"),
            State::NotRun | State::Cancelled | State::Refused | State::Stopped | State::Ended => Some("⊘"),
            State::Committed | State::Autocommitted | State::Completed => Some("✓"),
            State::RolledBack | State::DryRolledBack => Some("↺"),
        }
    }

    pub fn word(&self) -> String {
        match self {
            State::Running(t) => t.clone(),
            State::Waiting => "Waiting for you".into(),
            State::Failed => "Failed".into(),
            State::NotRun => "Not run".into(),
            State::Cancelled => "Cancelled".into(),
            State::Refused => "Refused".into(),
            State::Uncommitted => "Uncommitted".into(),
            State::Committed => "Committed".into(),
            State::Autocommitted => "Autocommitted".into(),
            State::RolledBack | State::DryRolledBack => "Rolled back".into(),
            State::InTransaction => "In transaction".into(),
            State::CantCommit => "Can’t commit".into(),
            State::Completed => "Completed".into(),
            State::CompletedWithErrors => "Completed with errors".into(),
            State::Stopped => "Stopped".into(),
            State::Ended => "Ended".into(),
        }
    }

    /// The icon's ink, and the word's.
    pub fn inks(&self) -> (Ink, Ink) {
        match self {
            State::Running(_) => (Ink::Fg, Ink::Time),
            State::Waiting | State::Uncommitted => (Ink::Warning, Ink::Warning),
            State::Refused => (Ink::Warning, Ink::Warning),
            State::InTransaction => (Ink::Warning, Ink::Muted),
            State::Failed | State::CantCommit | State::CompletedWithErrors => (Ink::Danger, Ink::Danger),
            State::NotRun | State::Cancelled | State::Stopped | State::Ended | State::DryRolledBack => (Ink::Muted, Ink::Muted),
            State::Committed | State::Autocommitted | State::Completed => (Ink::Success, Ink::Success),
            State::RolledBack => (Ink::Rose, Ink::Rose),
        }
    }

    fn kind(&self) -> Option<Kind> {
        match self {
            State::Waiting => Some(Kind::Waiting),
            State::Failed | State::CantCommit | State::NotRun | State::Cancelled | State::Refused => Some(Kind::Problem),
            _ => None,
        }
    }
}

/// The 3 px bar at a write's edge, as on its block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bar {
    /// Ochre: it changed data.
    Write,
    /// Rose: rolled back.
    Back,
    /// Red: it failed or can't commit.
    Fail,
}

/// The one way from an activity to where it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Go {
    /// "Show in Terminal 8", "Show in late_refunds.sql".
    Show(String),
    /// A waiting step's: "Answer in Terminal 2" (Allow and Deny stay on the
    /// card).
    Answer(String),
}

impl Go {
    pub fn label(&self) -> String {
        match self {
            Go::Show(place) => format!("Show in {place}"),
            Go::Answer(place) => format!("Answer in {place}"),
        }
    }
}

/// What the selected activity opens: its reason, the outcome in words, the
/// user's part, what the agent was told, the one button.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detail {
    pub reason: Option<String>,
    pub prose: Vec<(String, Ink)>,
    /// The user's part, with their badge ("You chose Deny at 16:20:16.").
    pub stamp: Option<String>,
    /// "declined, not run": after "RaviBot was told:".
    pub told: Option<String>,
    pub go: Option<Go>,
}

/// One activity as the list draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// What happened, in plain words: a name or a kind, never SQL.
    pub what: String,
    /// Presence, reads, the user's release: one muted line.
    pub quiet: bool,
    /// ◷ run time ("3 ms").
    pub ms: Option<String>,
    pub state: Option<State>,
    /// A word after the state ("you chose Deny", "3 lines").
    pub also: Option<String>,
    pub bar: Option<Bar>,
    /// A rolled-back write's title is faded, as its block is.
    pub faded: bool,
    pub kind: Kind,
    pub detail: Detail,
    /// It ran (or was to run) a statement: it has an icon in its run head's
    /// strip. Opened Terminal, Turned Autocommit on, Waited for your
    /// Commit… stay rows without one.
    pub statement: bool,
    /// The state as assistive tech hears it: its word, and for the icon-only
    /// commits who committed ("Committed · RaviBot committed it").
    pub state_label: Option<String>,
    /// How long its statement has run, while it runs (past 2 s a hover
    /// offers Stop).
    pub running_for: Option<Duration>,
    /// Its block's piece of its transaction's line (ST23), with the place
    /// it ran in: rows of one transaction share one line.
    pub txn: Option<(String, jnana_terminal::block::TxnSeg)>,
    /// What it is about, for its glyph in the left column.
    pub entry: EntryKind,
    /// A statement that deletes: its run glyph is red.
    pub deletes: bool,
    /// An edit's lines, added and removed (the diffstat).
    pub diff: Option<(u32, u32)>,
    /// A file run's statements: how many read, how many wrote, and how many
    /// of them failed ("3 reads, 2 writes, 1 failed").
    pub counts: Option<(u32, u32, u32)>,
}

/// One entry of the list: its index in the record, who, when, its row.
#[derive(Clone, Debug)]
pub struct Line {
    pub ix: usize,
    pub who: Who,
    pub step: Option<u32>,
    pub reason: String,
    pub at: DateTime<Local>,
    pub row: Row,
}

impl Line {
    pub fn new(ix: usize, at: DateTime<Local>, facts: Facts) -> Self {
        let row = row(&facts);
        Line { ix, who: facts.who, step: facts.step, reason: facts.reason, at, row }
    }
}

/// "", " twice", " 3 times".
fn times(n: u32) -> String {
    match n {
        0 | 1 => String::new(),
        2 => " twice".into(),
        n => format!(" {n} times"),
    }
}

/// A tab as the list names it: an agent's terminal is titled "Claude Code
/// · Terminal 2", and the row's mark says who already, so "Terminal 2".
pub fn tab_label(title: &str, agent: &str) -> String {
    match title.strip_prefix(agent).and_then(|rest| rest.strip_prefix(" · ")) {
        Some(rest) if !agent.is_empty() && !rest.is_empty() => rest.to_string(),
        _ => title.to_string(),
    }
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Whether text is a statement (its first word an SQL verb).
fn looks_like_sql(s: &str) -> bool {
    let word = s.split_whitespace().next().unwrap_or_default().trim_end_matches(';').to_uppercase();
    matches!(
        word.as_str(),
        "SELECT" | "WITH" | "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "BEGIN" | "START" | "COMMIT" | "END" | "ROLLBACK" | "EXPLAIN" | "SHOW" | "SET" | "CALL" | "GRANT" | "REVOKE" | "VALUES" | "TABLE" | "DO" | "DECLARE" | "SAVEPOINT" | "DESCRIBE" | "DESC" | "USE"
    ) || s.trim_start().starts_with('\\')
}

/// The first word of `sql`, upper case, past comments and parentheses.
fn verb(sql: &str) -> String {
    sql.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("--"))
        .flat_map(str::split_whitespace)
        .map(|w| w.trim_start_matches('(').trim_end_matches(';').to_uppercase())
        .find(|w| !w.is_empty())
        .unwrap_or_default()
}

/// The words of `sql` past comment lines, as they are.
fn words(sql: &str) -> Vec<String> {
    sql.lines().map(str::trim).filter(|l| !l.starts_with("--")).flat_map(str::split_whitespace).map(str::to_string).collect()
}

/// An identifier as said in a sentence: unquoted, no punctuation after it.
fn ident(w: &str) -> String {
    let w = w.split(['(', ';', ',']).next().unwrap_or_default();
    w.chars().filter(|c| !matches!(c, '"' | '`' | '[' | ']')).collect()
}

/// The table a DML statement works on ("orders"), when it says one plainly.
fn dml_table(sql: &str) -> Option<String> {
    let w = words(sql);
    let up: Vec<String> = w.iter().map(|x| x.to_uppercase()).collect();
    let after = |kw: &str| up.iter().position(|x| x == kw).and_then(|i| w.get(i + 1)).map(|t| ident(t)).filter(|t| !t.is_empty() && !t.starts_with('$'));
    match up.first().map(String::as_str) {
        Some("UPDATE") => after("UPDATE").filter(|t| t.to_uppercase() != "ONLY").or_else(|| up.get(2).and_then(|_| w.get(2)).map(|t| ident(t))),
        Some("INSERT") | Some("MERGE") => after("INTO"),
        Some("DELETE") => after("FROM"),
        Some("WITH") => after("UPDATE").or_else(|| after("INTO")).or_else(|| after("FROM")),
        _ => None,
    }
}

/// A DDL statement as words: "table jnana_tt", "index orders_by_day".
fn ddl_object(sql: &str) -> Option<String> {
    let w = words(sql);
    let skip = ["OR", "REPLACE", "UNIQUE", "IF", "NOT", "EXISTS", "GLOBAL", "LOCAL", "TEMPORARY", "TEMP", "UNLOGGED", "MATERIALIZED", "CONCURRENTLY", "ONLY"];
    let mut rest = w.iter().skip(1).filter(|x| !skip.contains(&x.to_uppercase().as_str()));
    let kind = rest.next()?.to_lowercase();
    let name = rest.next().map(|n| ident(n)).filter(|n| !n.is_empty());
    Some(match name {
        Some(n) => format!("{kind} {n}"),
        None => kind,
    })
}

/// A statement's kind in words when it has no name: Jnana's generated name
/// first ("Late refunds by day"), else what it does ("Begin transaction",
/// "Update on orders", "Do block"). Never the SQL itself.
pub fn kind_words(sql: &str, engine: Engine) -> String {
    if sql.trim().is_empty() {
        return "A statement".into();
    }
    if let Some(words) = txn_control_words(sql) {
        return words.into();
    }
    // The agent's own name, written above it ("-- jnana: Delete nothing"),
    // wins over Jnana's generated one (QA P20-2: a waiting write showed
    // "Delete jnana tt 999" until answered).
    if let Some(name) = name_above(sql, engine) {
        return name;
    }
    if let Some(name) = jnana_db::names::generate(sql, engine).filter(|n| !n.trim().is_empty()) {
        return name;
    }
    let v = verb(sql);
    let rest_words = words(sql);
    match v.as_str() {
        "BEGIN" if rest_words.len() > 1 && rest_words.iter().any(|w| w.trim_end_matches(';').eq_ignore_ascii_case("END")) => "PL/SQL block".into(),
        "BEGIN" | "START" => "Begin transaction".into(),
        "COMMIT" | "END" => "Commit".into(),
        "ROLLBACK" | "ABORT" => "Roll back".into(),
        "SAVEPOINT" | "RELEASE" => "Savepoint".into(),
        "DO" => "Do block".into(),
        "DECLARE" => "PL/SQL block".into(),
        "CALL" | "EXEC" | "EXECUTE" => "Procedure call".into(),
        "SET" => "Change a setting".into(),
        "SHOW" => "Show a setting".into(),
        "USE" => "Switch database".into(),
        "DESCRIBE" | "DESC" => "Describe".into(),
        "UPDATE" | "INSERT" | "DELETE" | "MERGE" => match dml_table(sql) {
            Some(t) => format!("{} on {t}", capital(&v.to_lowercase())),
            None => capital(&v.to_lowercase()),
        },
        "CREATE" | "ALTER" | "DROP" | "TRUNCATE" => match ddl_object(sql) {
            Some(o) => format!("{} {o}", capital(&v.to_lowercase())),
            None => capital(&v.to_lowercase()),
        },
        _ if sql.trim_start().starts_with('\\') => "Client command".into(),
        "" => "A statement".into(),
        v => format!("{} statement", capital(&v.to_lowercase())),
    }
}

/// A transaction's own statement in words ("Commit", "Roll back", "Begin
/// transaction"): it is its own step, never named after the write before
/// it (QA P20-6). `None` for anything else, a PL/SQL block included.
pub fn txn_control_words(sql: &str) -> Option<&'static str> {
    let w = words(sql);
    match verb(sql).as_str() {
        "COMMIT" | "END" => Some("Commit"),
        "ROLLBACK" | "ABORT" => Some("Roll back"),
        "BEGIN" if w.len() > 1 && w.iter().any(|x| x.trim_end_matches(';').eq_ignore_ascii_case("END")) => None,
        "BEGIN" | "START" => Some("Begin transaction"),
        _ => None,
    }
}

/// Whether `sql` is one transaction-control statement and nothing else
/// (comment-only pieces aside): a batch that also writes is not.
fn standalone_txn_control(sql: &str) -> bool {
    let statements = sql
        .split(';')
        .filter(|piece| piece.lines().map(str::trim).any(|l| !l.is_empty() && !l.starts_with("--")))
        .count();
    statements == 1 && txn_control_words(sql).is_some()
}

/// The name in a `-- jnana: …` comment right above the statement in
/// `sql`, if it has one.
pub fn name_above(sql: &str, engine: Engine) -> Option<String> {
    match jnana_db::names::above(sql, 0, engine).0 {
        jnana_db::names::Above::Jnana(name) => Some(name).filter(|n| !n.trim().is_empty()),
        _ => None,
    }
}

/// "Updated 3 rows in orders": what a write did, from its statement and
/// the rows it reported; `None` for a read.
fn write_words(sql: &str, rows: Option<u64>) -> Option<String> {
    let v = verb(sql);
    let past = match v.as_str() {
        "UPDATE" => "Updated",
        "INSERT" => "Inserted",
        "DELETE" => "Deleted",
        "MERGE" => "Merged",
        "CREATE" => "Created",
        "ALTER" => "Altered",
        "DROP" => "Dropped",
        "TRUNCATE" => "Truncated",
        _ => return None,
    };
    if matches!(v.as_str(), "CREATE" | "ALTER" | "DROP" | "TRUNCATE") {
        return Some(match ddl_object(sql) {
            Some(o) => format!("{past} {o}"),
            None => past.to_string(),
        });
    }
    let rows = match rows {
        Some(1) => " 1 row".to_string(),
        Some(n) => format!(" {n} rows"),
        None => " rows".to_string(),
    };
    Some(match dml_table(sql) {
        Some(t) => format!("{past}{rows} in {t}"),
        None => format!("{past}{rows}"),
    })
}

/// "12.4 s", "3 ms", "1 min 4 s": the margin's run time.
pub fn duration_words(d: Duration) -> String {
    let ms = d.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        format!("{:.1} s", ms as f64 / 1000.)
    } else {
        let s = ms / 1000;
        format!("{} min {} s", s / 60, s % 60)
    }
}

/// What the agent was told, in a few words ("declined, not run", "done · 1
/// row changed", "failed · column does not exist").
pub fn told_words(sub: &str, answer: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(answer).ok()?;
    let status = v.get("status").and_then(serde_json::Value::as_str);
    let message = v
        .pointer("/error/message")
        .or_else(|| v.get("message"))
        .and_then(serde_json::Value::as_str)
        .map(|m| {
            let m = m.lines().next().unwrap_or_default().trim().trim_end_matches('.');
            // Its quoted object goes: "column “x” does not exist" → "column does not exist".
            let mut out = String::new();
            let mut quoted = false;
            for c in m.chars() {
                match c {
                    '"' | '“' | '”' => quoted = !quoted && c != '”',
                    _ if quoted => {}
                    _ => out.push(c),
                }
            }
            let out = one_line(&out).to_lowercase();
            match out.char_indices().nth(48) {
                Some((cut, _)) => format!("{}…", out[..cut].trim_end()),
                None => out,
            }
        })
        .filter(|m| !m.is_empty());
    let rows = v.get("rows_changed").or_else(|| v.get("changed")).and_then(serde_json::Value::as_u64);
    let words = match status {
        Some("ok" | "done" | "completed" | "approved") => match rows {
            Some(1) => "done · 1 row changed".to_string(),
            Some(n) => format!("done · {n} rows changed"),
            None => "done".to_string(),
        },
        Some("declined") => "declined, not run".to_string(),
        Some("error" | "failed") => match message {
            Some(m) => format!("failed · {m}"),
            None => "failed".to_string(),
        },
        Some("refused") => match message {
            Some(m) => format!("refused · {m}"),
            None => "refused".to_string(),
        },
        Some(s) => s.replace('_', " "),
        None if !sub.trim().is_empty() => return Some(sub.trim().to_string()),
        None => return None,
    };
    // Run 12e (defect 3): a connection's reconnect that brought back other
    // lost sessions says so on its row ("connected · also brought back
    // Terminal 7"), as the Activity sub and each terminal's line say it.
    match sub.find(ALSO_BROUGHT_BACK) {
        Some(i) => Some(format!("{words}{}", &sub[i..])),
        None => Some(words),
    }
}

/// How a reconnect's sub names the other sessions it brought back.
pub const ALSO_BROUGHT_BACK: &str = " · also brought back ";

/// An edit's lines in words: "Changed 3 lines in late_refunds.sql (2
/// added, 1 removed)"; `None` for any other answer.
pub fn edit_words(answer: &serde_json::Value, file: Option<&str>) -> Option<String> {
    let written = answer.get("written")?.as_str()?;
    answer.get("start_line")?;
    let replaced = answer.get("replaced").and_then(serde_json::Value::as_str).unwrap_or_default();
    let (added, removed) = (written.lines().count(), replaced.lines().count());
    let n = added + removed;
    let lines = if n == 1 { "1 line".to_string() } else { format!("{n} lines") };
    let file = file.map(|f| format!(" in {f}")).unwrap_or_default();
    Some(format!("Changed {lines}{file} ({added} added, {removed} removed)."))
}

/// The state of an entry with no block to read, from its own outcome word.
fn state_of_outcome(outcome: &str, tag: &str) -> Option<State> {
    let o = outcome.trim().to_lowercase();
    Some(match o.as_str() {
        "" | "done" | "released" | "turned on" | "merged" | "answered" | "connected" => return None,
        "running" | "still running" => State::Running(String::new()),
        "declined" | "not now" => State::NotRun,
        "error" | "failed" => State::Failed,
        "refused" | "not sent" => State::Refused,
        "stopped" | "cancelled" => State::Cancelled,
        "committed automatically" => State::Autocommitted,
        "committed" => State::Committed,
        o if o.starts_with("rolled back") && tag == "dry run" => State::DryRolledBack,
        o if o.starts_with("rolled back") => State::RolledBack,
        o if o.starts_with("not run · you chose") || o.starts_with("not run: the user chose") || o.starts_with("not run: no answer") => State::NotRun,
        // Run 10: held while the user decided until its wait ended.
        o if o.starts_with(HELD_NOT_RUN) => State::NotRun,
        NOT_RUN_NOT_CONNECTED | NOT_RUN_CONNECTING => State::NotRun,
        o if o.starts_with(OPEN_FAILED) => State::Failed,
        // Build 6: never sent, with nothing refused: a COMMIT with nothing
        // to commit, a code run's step it never reached.
        "not run" | "not run: nothing to commit" | "nothing to commit" => State::NotRun,
        o if o.starts_with("not run") => State::Refused,
        o if o.starts_with("cancelled") => State::Cancelled,
        _ => return None,
    })
}

/// A block's margin status as a row state; a read that simply ran has none.
fn state_of_block(b: &BlockFacts, tag: &str) -> Option<State> {
    Some(match b.status {
        // The running clock, as the terminal ticks it (ST22).
        MarginStatus::Running(d) => State::Running(jnana_terminal::prompt::clock(d)),
        MarginStatus::Waiting => State::Waiting,
        MarginStatus::Refused => State::Refused,
        MarginStatus::NotRun => State::NotRun,
        MarginStatus::Cancelled => State::Cancelled,
        MarginStatus::Done => return None,
        MarginStatus::Txn(t) => match t {
            TxnState::RolledBack if tag == "dry run" => State::DryRolledBack,
            TxnState::RolledBack => State::RolledBack,
            TxnState::Failed => State::Failed,
            TxnState::CantCommit => State::CantCommit,
            // A read says only its run time, as the canvas's rows do.
            TxnState::Committed | TxnState::Autocommitted | TxnState::InTransaction if !b.writes && !is_txn_control(&b.statements) => return None,
            TxnState::Committed => State::Committed,
            TxnState::Autocommitted => State::Autocommitted,
            TxnState::Uncommitted => State::Uncommitted,
            TxnState::InTransaction => State::InTransaction,
        },
    })
}

/// What an entry is about, for its glyph (board "agent-kinds"): judged from
/// its tag, its title and its statement, never from how it ended.
pub fn entry_kind(f: &Facts) -> EntryKind {
    let tag = f.tag.as_deref().unwrap_or_default();
    let title = f.title.trim();
    let lower = title.to_lowercase();
    let starts = |p: &str| lower.starts_with(p);
    if tag == PRESENCE {
        return if lower.contains("released") {
            EntryKind::Disconnect
        } else if lower.contains("reconnected") {
            EntryKind::Reconnect
        } else if lower.contains("left") {
            EntryKind::Left
        } else if lower.contains("allowed") || lower.contains("always allow") {
            EntryKind::Access
        } else {
            EntryKind::Connect
        };
    }
    if tag == READ {
        return EntryKind::Read;
    }
    if title == WAITS_FOR_COMMIT || starts("waited ") {
        return EntryKind::WaitForCommit;
    }
    if tag == ASKED && f.sql.trim().is_empty() {
        return EntryKind::Ask;
    }
    match () {
        _ if starts("asked:") => return EntryKind::Ask,
        _ if starts("created ") => return EntryKind::CreateFile,
        _ if starts("edited ") || starts("inserted at ") => return EntryKind::EditFile,
        _ if starts("saved ") => return EntryKind::SaveFile,
        _ if starts("moved ") || starts("renamed ") => return EntryKind::MoveFile,
        _ if starts("deleted ") || starts("wants to delete") || starts("wanted to delete") => return EntryKind::DeleteFile,
        _ if starts("released ") => return EntryKind::ReleaseFile,
        _ if starts("ran statement ") || (starts("ran ") && !f.place.as_deref().unwrap_or_default().is_empty() && title.ends_with(".sql")) => return EntryKind::RunFile,
        _ if starts("took over ") => return EntryKind::Terminal,
        _ if starts("opened ") => return if title.contains('.') { EntryKind::OpenFile } else { EntryKind::Terminal },
        _ if starts("turned autocommit") => return EntryKind::Commit,
        _ if starts("rolled back the open") => return EntryKind::RollBack,
        _ if starts("described") || starts("listed ") || starts("searched ") => return EntryKind::Catalog,
        _ if starts("marked ") || starts("cleared the marks") => return EntryKind::Read,
        _ => {}
    }
    let own = if !f.sql.trim().is_empty() { f.sql.as_str() } else { title };
    match txn_control_words(own) {
        Some("Commit") => return EntryKind::Commit,
        Some("Roll back") => return EntryKind::RollBack,
        _ => {}
    }
    if starts("committed") {
        return EntryKind::Commit;
    }
    match tag {
        "dry run" => EntryKind::DryRun,
        "explain" => EntryKind::Explain,
        _ => EntryKind::Run,
    }
}

/// The statement (1-based) a file step ran, from its title ("Ran statement
/// 2 of retest.sql"); `None` for a step on the whole file.
pub fn statement_number(title: &str) -> Option<usize> {
    title.trim().strip_prefix("Ran statement ")?.split_whitespace().next()?.parse().ok()
}

/// Whether a statement changes data or the schema (a write), rather than
/// only reads: its verb, or a WITH that carries an INSERT, UPDATE or DELETE.
pub fn writes_data(sql: &str) -> bool {
    match verb(sql).as_str() {
        "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "GRANT" | "REVOKE" | "CALL" | "EXEC" | "EXECUTE" => true,
        "WITH" => words(sql).iter().any(|w| matches!(w.trim_matches(|c: char| !c.is_alphanumeric()).to_uppercase().as_str(), "INSERT" | "UPDATE" | "DELETE")),
        _ => false,
    }
}

/// Whether a statement deletes rows or objects, for its red glyph.
fn deleting(sql: &str) -> bool {
    matches!(verb(sql).as_str(), "DELETE" | "TRUNCATE" | "DROP")
}

/// COMMIT and ROLLBACK say their state; BEGIN does not.
fn is_txn_control(statements: &[String]) -> bool {
    statements.iter().any(|s| matches!(verb(s).as_str(), "COMMIT" | "END" | "ROLLBACK"))
}

/// What one entry shows.
pub fn row(f: &Facts) -> Row {
    let tag = f.tag.as_deref().unwrap_or_default();
    let outcome = f.outcome.trim().to_lowercase();
    let presence = tag == PRESENCE;
    let read = tag == READ;
    let waits_commit = f.title == WAITS_FOR_COMMIT;
    let block = f.block.as_ref();
    let sql = block.map(|b| b.statements.join("\n")).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| f.sql.clone());

    // What happened, in plain words.
    // A COMMIT, ROLLBACK or BEGIN says what it is, never the name of the
    // write before it, even when it joined that write's block and so reads
    // its name and statements (QA P20-6): judged by the entry's own
    // statement, the block's only when the block is that statement alone.
    let own_sql = if !f.sql.trim().is_empty() {
        f.sql.as_str()
    } else if looks_like_sql(&f.title) {
        f.title.as_str()
    } else if block.is_some_and(|b| b.statements.len() == 1) {
        sql.as_str()
    } else {
        ""
    };
    let control = if presence || read || waits_commit { None } else { txn_control_words(own_sql) };
    let name = f.name.clone().or_else(|| block.and_then(|b| b.name.clone())).filter(|n| !n.trim().is_empty()).filter(|_| control.is_none());
    let what = if presence || (f.who == Who::You && outcome == "released") {
        one_line(&f.title)
    } else if let Some(words) = control {
        words.to_string()
    } else if read {
        match &f.place {
            Some(p) => format!("Read {p}{}", times(f.repeat)),
            None => format!("Read{}", times(f.repeat)),
        }
    } else if waits_commit {
        if outcome.is_empty() { WAITS_FOR_COMMIT.to_string() } else { "Waited for your Commit or Roll back".to_string() }
    } else if let Some(name) = name {
        one_line(&name)
    } else if !sql.trim().is_empty() && (looks_like_sql(&f.title) || f.title.trim().is_empty() || f.title == "Was refused" || tag == ASKED) {
        kind_words(&sql, f.engine)
    } else if looks_like_sql(&f.title) {
        kind_words(&f.title, f.engine)
    } else if f.title == "Was refused" {
        "A statement".to_string()
    } else {
        let title = one_line(&f.title);
        match &f.who {
            // Its own terminal's title names it again ("Opened Claude Code ·
            // Terminal 2"): once is enough.
            Who::Agent(name) => title.replace(&format!("{name} · "), ""),
            _ => title,
        }
    };

    // Its state, in the margin's words.
    let waiting = tag == "waiting" || (waits_commit && outcome.is_empty()) || block.is_some_and(|b| b.status == MarginStatus::Waiting);
    let told_failed = f.told.as_ref().is_some_and(|t| t.2);
    let state = if waiting {
        Some(State::Waiting)
    } else if presence || read {
        None
    } else {
        // The entry's own word wins where the block can't say it (declined
        // on the card, refused before a block); else the block's margin.
        let own = state_of_outcome(&outcome, tag);
        match (own, block.and_then(|b| state_of_block(b, tag))) {
            (Some(s @ (State::NotRun | State::Refused)), _) => Some(s),
            (_, Some(b)) => Some(b),
            (Some(s), None) => Some(s),
            (None, None) if told_failed => Some(State::Failed),
            (None, None) => None,
        }
    };
    // A BEGIN, COMMIT or ROLLBACK step is no write, even when it joined
    // the write's block (QA: c143's Begin and Roll back drew thick).
    // Only a standalone one: "begin; update …; commit;" sent as one run
    // still is the write it carries.
    let writes = block.is_some_and(|b| b.writes) && tag != "dry run" && tag != "explain" && !standalone_txn_control(&f.sql);
    let bar = match &state {
        Some(State::RolledBack) if writes => Some(Bar::Back),
        Some(State::Failed | State::CantCommit) if writes => Some(Bar::Fail),
        Some(State::Committed | State::Autocommitted | State::Uncommitted | State::Waiting) if writes => Some(Bar::Write),
        Some(State::Waiting) if tag == "waiting" => Some(Bar::Write),
        _ => None,
    };
    let ms = block.and_then(|b| b.run_time).map(duration_words).filter(|_| !matches!(state, Some(State::Running(_))));
    let edit = f.told.as_ref().filter(|t| !t.2).and_then(|t| serde_json::from_str::<serde_json::Value>(&t.1).ok()).and_then(|v| edit_words(&v, f.place.as_deref()));
    let also = match (&state, &edit) {
        (Some(State::NotRun), _) if outcome == "declined" || outcome.contains("you chose") => Some("you chose Deny".to_string()),
        // "⊘ Not run · nothing to commit", "· no answer".
        (Some(State::NotRun), _) if outcome.ends_with("nothing to commit") => Some("nothing to commit".to_string()),
        (Some(State::NotRun), _) if outcome == "not run: no answer" => Some("no answer".to_string()),
        // Run 10: "⊘ Not run · Preferences was open"; held: "Waiting for
        // you · to close Preferences".
        (Some(State::NotRun), _) if outcome.starts_with(HELD_NOT_RUN) => Some(f.outcome.trim()[HELD_NOT_RUN.len()..].trim().to_string()),
        (Some(State::Waiting), _) if outcome.starts_with(HELD) => Some(f.outcome.trim()[HELD.len()..].trim().to_string()),
        // QA Run 12: "⊘ Not run · not connected"; "× Failed · didn't
        // connect: Can't reach …".
        (Some(State::NotRun), _) if outcome == NOT_RUN_NOT_CONNECTED || outcome == NOT_RUN_CONNECTING => Some(outcome["not run: ".len()..].to_string()),
        (Some(State::Failed), _) if outcome.starts_with(OPEN_FAILED) => Some(f.outcome.trim()["failed: ".len()..].trim().to_string()),
        (_, Some(_)) => f
            .told
            .as_ref()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t.1).ok())
            .and_then(|v| Some(v.get("written")?.as_str()?.lines().count() + v.get("replaced").and_then(serde_json::Value::as_str).unwrap_or_default().lines().count()))
            .map(|n| if n == 1 { "1 line".to_string() } else { format!("{n} lines") }),
        _ => None,
    };
    let quiet = presence || read || (f.who == Who::You && outcome == "released") || (block.is_none() && state.is_none() && f.title.starts_with("Opened ") && f.name.is_none());

    // Which filter it falls under.
    let kind = match state.as_ref().and_then(State::kind) {
        Some(k) => k,
        None if writes && matches!(state, Some(State::Committed | State::Autocommitted | State::Uncommitted | State::RolledBack)) => Kind::Change,
        None if f.who == Who::Jnana && matches!(state, Some(State::Committed | State::Autocommitted | State::RolledBack)) => Kind::Change,
        None if edit.is_some() || ["Edited", "Saved", "Committed"].iter().any(|w| f.title.starts_with(w)) => Kind::Change,
        None => Kind::Plain,
    };

    let detail = detail(f, &state, &sql, edit, waiting);
    let statement = !presence && !read && !waits_commit && (block.is_some() || !f.sql.trim().is_empty() || looks_like_sql(&f.title) || tag == ASKED || f.title == "Was refused");
    let ended_by = block.and_then(|b| b.txn_end.as_ref()).and_then(|e| e.by.clone());
    let state_label = state.as_ref().map(|s| state_label(s, &f.who, ended_by.as_deref(), &f.agent));
    let running_for = block.and_then(|b| match b.status {
        MarginStatus::Running(d) => Some(d),
        _ => None,
    });
    // ST23: its block's piece of its transaction's line, keyed by place so
    // two terminals' transactions never join.
    let txn = f.block.as_ref().and_then(|b| b.txn.clone()).map(|s| (f.place.clone().unwrap_or_default(), s));
    let entry = entry_kind(f);
    let deletes = matches!(entry, EntryKind::Run) && writes && deleting(&sql);
    let diff = f
        .told
        .as_ref()
        .filter(|t| !t.2)
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t.1).ok())
        .filter(|_| entry == EntryKind::EditFile)
        .and_then(|v| Some((v.get("written")?.as_str()?.lines().count() as u32, v.get("replaced").and_then(serde_json::Value::as_str).unwrap_or_default().lines().count() as u32)));
    // A whole-file run counts its statements: reads, writes, failures. The
    // count of failures says "failed", so the state needn't say it again.
    let counts = (entry == EntryKind::RunFile && !f.title.starts_with("Ran statement") && !f.statements.is_empty()).then(|| {
        let writes = f.statements.iter().filter(|s| writes_data(s)).count() as u32;
        (f.statements.len() as u32 - writes, writes, f.failed.unwrap_or(0))
    });
    // An edit's diffstat says its lines; "3 lines" would say it twice.
    let also = also.filter(|_| diff.is_none());
    Row { what, quiet, ms, state: state.clone(), also, bar, faded: matches!(state, Some(State::RolledBack)) && writes, kind, detail, statement, state_label, running_for, txn, entry, deletes, diff, counts }
}

/// A state as assistive tech hears it. The icon-only commits say who
/// committed: "Autocommitted · Jnana committed it on RaviBot’s Autocommit",
/// "Committed · RaviBot committed it" (`by`: who ended the transaction, as
/// its block says; else whose row it is).
pub fn state_label(state: &State, who: &Who, by: Option<&str>, agent: &str) -> String {
    match state {
        State::Autocommitted => match who {
            Who::You => "Autocommitted · Jnana committed it on your Autocommit".to_string(),
            Who::Agent(name) => format!("Autocommitted · Jnana committed it on {name}’s Autocommit"),
            Who::Jnana => format!("Autocommitted · Jnana committed it on {agent}’s Autocommit"),
        },
        State::Committed => {
            let by = match (by, who) {
                (Some(b), _) => b.to_string(),
                (None, Who::You) => "you".to_string(),
                (None, Who::Agent(name)) => name.clone(),
                (None, Who::Jnana) => "Jnana".to_string(),
            };
            format!("Committed · {by} committed it")
        }
        // "Running · 3.2 s": the time ticks in the label, the word doesn't.
        State::Running(t) if !t.is_empty() => format!("Running · {t}"),
        State::Running(_) => "Running".to_string(),
        s => s.word(),
    }
}

/// The run head's step strip: one icon per statement, at most `STRIP_CAP`;
/// past that "+N" first (the earlier steps) and the last `STRIP_CAP - 1`.
pub const STRIP_CAP: usize = 12;

/// What the strip shows of `states` (each statement's state, in order;
/// `None`: it ran with nothing to report): the index it starts at, and the
/// "+N" before it with its ink (red if a hidden step failed, ochre if one
/// waits, else muted).
pub fn strip(states: &[Option<State>]) -> (usize, Option<(usize, Ink)>) {
    if states.len() <= STRIP_CAP {
        return (0, None);
    }
    let from = states.len() - (STRIP_CAP - 1);
    let hidden = &states[..from];
    let ink = if hidden.iter().any(|s| matches!(s, Some(State::Failed | State::CantCommit))) {
        Ink::Danger
    } else if hidden.iter().any(|s| matches!(s, Some(State::Waiting))) {
        Ink::Warning
    } else {
        Ink::Muted
    };
    (from, Some((from, ink)))
}

/// A strip icon's word: its state's, "Ran" for a statement with nothing to
/// report.
pub fn strip_word(state: &Option<State>) -> String {
    match state {
        Some(State::Running(_)) => "Running".to_string(),
        Some(s) => s.word(),
        None => "Ran".to_string(),
    }
}

/// How a run that ended early says so after its strip, in muted words:
/// "Ended · you chose Deny", "Stopped · you stopped it", "Ended · RaviBot
/// left". `None` for a run that ran to its end, failed (its × says so) or
/// still runs.
pub fn run_end_words(state: &State, also: Option<&str>, agent: &str) -> Option<String> {
    let also = also.unwrap_or_default();
    match state {
        State::Ended if also.starts_with("you chose Deny") => Some("Ended · you chose Deny".to_string()),
        State::Ended if also.is_empty() => Some("Ended".to_string()),
        State::Ended => Some(format!("Ended · {also}")),
        State::Stopped if also == format!("{agent} left") => Some(format!("Ended · {also}")),
        State::Stopped if also.is_empty() => Some("Stopped".to_string()),
        State::Stopped => Some(format!("Stopped · {also}")),
        _ => None,
    }
}

/// The selected activity's detail.
fn detail(f: &Facts, state: &Option<State>, sql: &str, edit: Option<String>, waiting: bool) -> Detail {
    let tag = f.tag.as_deref().unwrap_or_default();
    let outcome = f.outcome.trim().to_lowercase();
    let block = f.block.as_ref();
    let mut prose: Vec<(String, Ink)> = Vec::new();
    let error = block.and_then(|b| b.error.clone()).map(|e| e.trim_end_matches('.').to_string());
    let told_sub = f.told.as_ref().map(|t| t.0.trim().to_string()).filter(|s| !s.is_empty());
    let finished = block.and_then(|b| b.finished).map(|t| t.format("%H:%M:%S").to_string());
    let did = write_words(sql, block.and_then(|b| b.rows)).filter(|_| tag != "explain");
    let ended = block.and_then(|b| b.txn_end.clone());
    let end_by = |verb: &str| match ended.as_ref().and_then(|e| e.by.clone()) {
        Some(by) if by == "you" => format!("you {verb} at {}", ended.as_ref().map(|e| e.at.as_str()).unwrap_or_default()),
        Some(by) => format!("{by} {verb} at {}", ended.as_ref().map(|e| e.at.as_str()).unwrap_or_default()),
        None if ended.is_some() => format!("{verb} automatically at {}", ended.as_ref().map(|e| e.at.as_str()).unwrap_or_default()),
        None => verb.to_string(),
    };
    match state {
        Some(State::Waiting) => {}
        Some(State::Failed) => {
            let why = error.clone().or(told_sub.clone()).unwrap_or_else(|| "it didn’t run".into());
            prose.push((format!("Failed: {why}. Nothing changed."), Ink::Danger));
        }
        Some(State::CantCommit) => prose.push((format!("{}; a later statement failed its transaction, so it can’t be committed.", did.clone().unwrap_or_else(|| "It ran".into())), Ink::Danger)),
        Some(State::Refused) => {
            let why = error.clone().or(told_sub.clone()).or_else(|| outcome.strip_prefix("not run:").map(|w| w.trim().to_string())).filter(|w| !w.is_empty());
            prose.push((
                match why {
                    Some(w) => format!("Refused: {}. Nothing was sent.", w.trim_end_matches('.')),
                    None => "Refused: Jnana wouldn’t send it. Nothing was sent.".into(),
                },
                Ink::Warning,
            ));
        }
        Some(State::NotRun) => prose.push(("Not run: nothing was sent.".into(), Ink::Muted)),
        Some(State::Cancelled) => prose.push((
            match &finished {
                Some(at) => format!("Cancelled at {at}. Nothing it did is kept."),
                None => "Cancelled. Nothing it did is kept.".into(),
            },
            Ink::Muted,
        )),
        Some(State::Running(_)) => prose.push(("Still running.".into(), Ink::Muted)),
        Some(State::DryRolledBack) => prose.push((
            match &did {
                Some(d) => format!("Dry run: {} and rolled back. Nothing changed.", d.to_lowercase()),
                None => "Dry run: rolled back. Nothing changed.".into(),
            },
            Ink::Muted,
        )),
        Some(State::RolledBack) => prose.push((format!("{}; {}, so the change is undone.", did.clone().unwrap_or_else(|| "It ran".into()), end_by("rolled back")), Ink::Muted)),
        Some(State::Committed) => prose.push((format!("{}; {}.", did.clone().unwrap_or_else(|| "It ran".into()), if ended.is_some() { end_by("committed") } else { "committed".into() }), Ink::Fg)),
        // Jnana's automatic COMMIT (Always allow commits) didn't commit by
        // itself: Jnana sent the COMMIT. Its why follows (below).
        Some(State::Autocommitted) if f.who == Who::Jnana => prose.push(("Jnana committed the open transaction.".into(), Ink::Fg)),
        Some(State::Autocommitted) => prose.push((format!("{}; committed by itself.", did.clone().unwrap_or_else(|| "It ran".into())), Ink::Fg)),
        Some(State::Uncommitted) => prose.push((format!("{}; not committed yet.", did.clone().unwrap_or_else(|| "It ran".into())), Ink::Warning)),
        Some(State::InTransaction) => prose.push(("Read inside the open transaction: it sees its uncommitted changes.".into(), Ink::Muted)),
        Some(State::Completed | State::CompletedWithErrors | State::Stopped | State::Ended) => {}
        None => {
            if let Some(e) = &edit {
                prose.push((e.clone(), Ink::Fg));
            } else if let Some(d) = did.filter(|_| block.is_some()) {
                prose.push((format!("{d}."), Ink::Fg));
            } else if let Some(rows) = block.and_then(|_| rows_returned(&f.outcome)) {
                prose.push((rows, Ink::Fg));
            }
        }
    }
    // Jnana's own lines (an automatic COMMIT or rollback, a merge note) say
    // why Jnana did it without asking: what the agent was told.
    if f.who == Who::Jnana
        && let Some(why) = &told_sub
        && !prose.iter().any(|(p, _)| p.contains(why.as_str()))
    {
        prose.push((why.clone(), Ink::Muted));
    }
    if !f.queries.is_empty() {
        let n = f.queries.len();
        let list = f.queries.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
        let more = if n > 4 { format!(" and {} more", n - 4) } else { String::new() };
        prose.push((format!("{}: {list}{more}.", if n == 1 { "Query" } else { "Queries" }), Ink::Muted));
    }
    let place = f.place.clone();
    if waiting {
        let what = if f.title == WAITS_FOR_COMMIT { "Commit or Roll back" } else { "Allow or Deny on its card" };
        if let Some(p) = &place {
            prose.push((format!("{what} in {p}."), Ink::Muted));
        }
    }
    let at = |clock: Option<&String>| clock.filter(|c| !c.is_empty()).map(|c| format!(" at {c}")).unwrap_or_default();
    let stamp = match (tag, outcome.as_str()) {
        ("approved", _) => Some(format!("You chose Allow{}.", at(Some(&f.clock)))),
        ("Always allowed by you", _) => Some("Ran at once, because you always allow it here.".to_string()),
        (_, "declined") => Some(format!("You chose Deny{}.", at(finished.as_ref().or(Some(&f.clock))))),
        (_, o) if o.starts_with("not run · you chose") => Some(format!("You chose Deny{}.", at(finished.as_ref().or(Some(&f.clock))))),
        // The real wait (ask_to_run's wait_ms, the card's), never a fixed one.
        (ASKED, o) if o.contains("no answer") => Some(match f.waited {
            Some(d) => format!("You didn’t answer in {}.", wait_words(d)),
            None => "You didn’t answer before the wait ended.".to_string(),
        }),
        _ => None,
    };
    let reason = if tag == PRESENCE { None } else { Some(f.reason.trim().to_string()).filter(|r| !r.is_empty()) };
    // A presence line's own why ("At once, because you always allow …").
    if tag == PRESENCE && !f.reason.trim().is_empty() {
        prose.push((f.reason.trim().to_string(), Ink::Muted));
    }
    let told = if waiting { None } else { f.told.as_ref().and_then(|t| told_words(&t.0, &t.1)) };
    let go = place.map(|p| if waiting { Go::Answer(p) } else { Go::Show(p) });
    Detail { reason, prose, stamp, told, go }
}

/// "Returned 12 rows." from a read's outcome word ("12 rows", "1 row").
fn rows_returned(outcome: &str) -> Option<String> {
    let o = outcome.trim();
    let n: u64 = o.split_whitespace().next()?.parse().ok()?;
    o.split_whitespace().nth(1).filter(|w| w.starts_with("row"))?;
    Some(if n == 1 { "Returned 1 row.".to_string() } else { format!("Returned {n} rows.") })
}

/// A write of the agent's waiting for the user's OK on its card, as a row:
/// what it wants (`sentence`, the card's own line), where it waits.
pub fn waiting_row(what: String, sentence: Option<String>, place: &str, reason: String, write: bool) -> Row {
    let mut prose = Vec::new();
    if let Some(s) = sentence.filter(|s| !s.trim().is_empty()) {
        prose.push((s, Ink::Fg));
    }
    prose.push((format!("Allow or Deny on its card in {place}."), Ink::Muted));
    Row {
        what,
        quiet: false,
        ms: None,
        state: Some(State::Waiting),
        also: None,
        bar: write.then_some(Bar::Write),
        faded: false,
        kind: Kind::Waiting,
        detail: Detail { reason: Some(reason).filter(|r| !r.trim().is_empty()), prose, stamp: None, told: None, go: Some(Go::Answer(place.to_string())) },
        statement: true,
        state_label: Some(State::Waiting.word()),
        running_for: None,
        txn: None,
        entry: EntryKind::Run,
        deletes: false,
        diff: None,
        counts: None,
    }
}

/// Phase 21b: the Agent panel's text filter (it replaced the filter tabs).
/// `query` is lowercase and trimmed; a line matches when its words do (what
/// happened, its state, the word after it, why), or its SQL (`sql`).
pub fn matches_text(line: &Line, sql: Option<&str>, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let row = &line.row;
    let state = row.state.as_ref().map(State::word);
    [Some(row.what.as_str()), state.as_deref(), row.state_label.as_deref(), row.also.as_deref(), Some(line.reason.as_str()), row.detail.reason.as_deref(), sql]
        .into_iter()
        .flatten()
        .any(|text| text.to_lowercase().contains(query))
}


/// "12 min later", "1 h later", "2 h 5 min later".
pub fn later(secs: i64) -> String {
    let min = secs / 60;
    match (min / 60, min % 60) {
        (0, m) => format!("{m} min later"),
        (h, 0) => format!("{h} h later"),
        (h, m) => format!("{h} h {m} min later"),
    }
}

/// What the list draws, in order. Flat: a code run is a quiet head with
/// its steps under it; no threads, no rails, no boxes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// "52 min later", on the hairline.
    Break(String),
    /// A code run's head, before its first step shown.
    Head(u64),
    /// "Steps 1 to N · Show N more": the first `n` steps of run `run` are
    /// folded.
    Fold { run: u64, n: usize },
    /// Entry `ix` of the record; `in_run`: a numbered step under its head.
    Entry { ix: usize, in_run: bool },
}

/// The list (the lines the text filter keeps): every row in order, a break after 10 quiet
/// minutes, each code run's head before its first step (`run_of` says a
/// line's run). A run of more than [`MAX_STEPS`] steps folds to its last
/// [`FOLDED_TAIL`] unless the user unfolded it, or a folded step is
/// selected or failed.
pub fn layout(lines: &[Line], run_of: impl Fn(&Line) -> Option<u64>, unfolded: &HashSet<u64>, selected: Option<usize>) -> Vec<Item> {
    let shown: Vec<&Line> = lines.iter().collect();
    let runs: Vec<Option<u64>> = shown.iter().map(|l| run_of(l)).collect();
    // Each run's steps shown, in order, to fold the long ones.
    let mut hidden: HashSet<usize> = HashSet::new();
    let mut folds: std::collections::HashMap<usize, (u64, usize)> = std::collections::HashMap::new();
    let mut seen_runs: Vec<u64> = Vec::new();
    for r in runs.iter().flatten() {
        if !seen_runs.contains(r) {
            seen_runs.push(*r);
        }
    }
    for run in seen_runs {
        let steps: Vec<usize> = shown.iter().zip(&runs).filter(|(_, r)| **r == Some(run)).map(|(l, _)| l.ix).collect();
        if steps.len() <= MAX_STEPS || unfolded.contains(&run) {
            continue;
        }
        let n = steps.len() - FOLDED_TAIL;
        let keeps_open = steps[..n].iter().any(|ix| selected == Some(*ix) || shown.iter().any(|l| l.ix == *ix && matches!(l.row.state, Some(State::Failed))));
        if keeps_open {
            continue;
        }
        folds.insert(steps[0], (run, n));
        hidden.extend(steps[..n].iter().copied());
    }
    let mut out = Vec::new();
    let mut headed: HashSet<u64> = HashSet::new();
    let mut prev: Option<DateTime<Local>> = None;
    for (l, run) in shown.iter().zip(&runs) {
        if let Some(p) = prev {
            let quiet = l.at.signed_duration_since(p).num_seconds();
            if quiet >= BREAK_SECS {
                out.push(Item::Break(later(quiet)));
            }
        }
        prev = Some(l.at);
        if let Some(run) = run
            && headed.insert(*run)
        {
            out.push(Item::Head(*run));
        }
        if let Some((run, n)) = folds.get(&l.ix) {
            out.push(Item::Fold { run: *run, n: *n });
        }
        if hidden.contains(&l.ix) {
            continue;
        }
        out.push(Item::Entry { ix: l.ix, in_run: run.is_some() });
    }
    out
}

/// Which code run each line belongs to, and its number in that run: a
/// line by its page step (`page_run`: the run and number of a page step),
/// and the write waiting on its card by the run's step that asked
/// (`waiting`: its line, run and number), since a waiting step has no
/// page step until it is answered (QA P20-4).
pub fn place_in_runs(lines: &[Line], mut page_run: impl FnMut(u32) -> Option<(u64, u32)>, extra: impl IntoIterator<Item = (usize, u64, u32)>) -> HashMap<usize, (u64, u32)> {
    let mut out: HashMap<usize, (u64, u32)> = lines.iter().filter_map(|l| Some((l.ix, page_run(l.step?)?))).collect();
    // Lines placed by their run's step, not a page step: the write waiting
    // on its card (QA P20-4), a read a code run made (QA build 5).
    for (ix, run, n) in extra {
        if lines.iter().any(|l| l.ix == ix) {
            out.entry(ix).or_insert((run, n));
        }
    }
    out
}

/// The entries the list shows, in order (↑↓ move through them).
pub fn entries(items: &[Item]) -> Vec<usize> {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Entry { ix, .. } => Some(*ix),
            _ => None,
        })
        .collect()
}

/// ↑/↓ in the list: the entry before or after the selected one, staying at
/// the ends; with none selected, ↓ takes the first and ↑ the last.
pub fn step_selection(order: &[usize], selected: Option<usize>, down: bool) -> Option<usize> {
    if order.is_empty() {
        return None;
    }
    let at = selected.and_then(|s| order.iter().position(|ix| *ix == s));
    Some(match (at, down) {
        (None, true) => order[0],
        (None, false) => order[order.len() - 1],
        (Some(i), true) => order[(i + 1).min(order.len() - 1)],
        (Some(i), false) => order[i.saturating_sub(1)],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    fn at(h: u32, m: u32, s: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 11, h, m, s).unwrap()
    }

    fn facts(who: Who, step: Option<u32>, title: &str) -> Facts {
        Facts {
            who,
            step,
            reason: String::new(),
            title: title.into(),
            name: None,
            tag: None,
            outcome: String::new(),
            sql: String::new(),
            engine: Engine::Postgres,
            queries: Vec::new(),
            statements: Vec::new(),
            failed: None,
            repeat: 0,
            told: None,
            place: Some("Terminal 8".into()),
            clock: "18:19:21".into(),
            block: None,
            agent: "RaviBot".into(),
            waited: None,
        }
    }

    /// An entry's glyph is judged from what it is about: files by their verb,
    /// statements by their words, never by how they ended.
    #[test]
    fn an_entry_has_the_kind_of_what_it_is_about() {
        let kind = |title: &str, sql: &str, tag: Option<&str>| {
            let mut f = facts(Who::Agent("RaviBot".into()), None, title);
            f.sql = sql.into();
            f.tag = tag.map(str::to_string);
            entry_kind(&f)
        };
        assert_eq!(kind("Created late_refunds.sql", "", None), EntryKind::CreateFile);
        assert_eq!(kind("Edited line 3 of late_refunds.sql", "", None), EntryKind::EditFile);
        assert_eq!(kind("Saved late_refunds.sql", "", None), EntryKind::SaveFile);
        assert_eq!(kind("Moved a.sql to finance", "", None), EntryKind::MoveFile);
        assert_eq!(kind("Ran statement 2 of retest.sql", "", None), EntryKind::RunFile);
        assert_eq!(kind("Opened late_refunds.sql", "", None), EntryKind::OpenFile);
        assert_eq!(kind("Opened Terminal 2", "", None), EntryKind::Terminal);
        assert_eq!(kind("Rolled back the open transaction", "", None), EntryKind::RollBack);
        assert_eq!(kind("", "COMMIT", None), EntryKind::Commit);
        assert_eq!(kind("", "SELECT 1", None), EntryKind::Run);
        assert_eq!(kind("", "SELECT 1", Some("dry run")), EntryKind::DryRun);
        assert_eq!(kind("", "SELECT 1", Some("explain")), EntryKind::Explain);
        assert_eq!(kind("Listed tables and views", "", None), EntryKind::Catalog);
        assert!(deleting("-- x\nDELETE FROM t") && !deleting("SELECT 1"));
    }

    /// A whole-file run counts its statements: reads, writes, failures. A
    /// single statement of a file, or a run with no statements, has none.
    #[test]
    fn a_file_run_counts_its_reads_and_writes() {
        let counts = |title: &str, sqls: &[&str], failed: Option<u32>| {
            let mut f = facts(Who::Agent("RaviBot".into()), None, title);
            f.statements = sqls.iter().map(|s| s.to_string()).collect();
            f.failed = failed;
            row(&f).counts
        };
        let sqls = ["SELECT 1", "UPDATE t SET a = 1", "insert into t values (1)", "WITH x AS (DELETE FROM t RETURNING *) SELECT * FROM x", "-- c\nSELECT 2"];
        assert_eq!(counts("Ran retest.sql", &sqls, Some(1)), Some((2, 3, 1)));
        assert_eq!(counts("Ran retest.sql", &sqls, None), Some((2, 3, 0)));
        assert_eq!(counts("Ran statement 2 of retest.sql", &sqls, None), None);
        assert_eq!(counts("Ran retest.sql", &[], None), None);
    }

    /// The detail of an unanswered ask says the real wait (ask_to_run's
    /// wait_ms, 5 minutes by default), never a fixed "10 minutes".
    #[test]
    fn an_unanswered_ask_says_how_long_it_waited() {
        assert_eq!(wait_words(std::time::Duration::from_secs(300)), "5 minutes");
        assert_eq!(wait_words(std::time::Duration::from_secs(60)), "1 minute");
        assert_eq!(wait_words(std::time::Duration::from_secs(45)), "45 seconds");
        assert_eq!(wait_words(std::time::Duration::from_secs(90)), "1 min 30 s");
        let mut f = facts(rb(), Some(7), "Mark 1042 shipped");
        f.tag = Some(ASKED.into());
        f.outcome = "not run: no answer".into();
        f.waited = Some(std::time::Duration::from_secs(300));
        assert_eq!(row(&f).detail.stamp.as_deref(), Some("You didn’t answer in 5 minutes."));
        f.waited = Some(std::time::Duration::from_secs(45));
        assert_eq!(row(&f).detail.stamp.as_deref(), Some("You didn’t answer in 45 seconds."));
        f.waited = None;
        assert_eq!(row(&f).detail.stamp.as_deref(), Some("You didn’t answer before the wait ended."), "never a made-up time");
    }

    fn rb() -> Who {
        Who::Agent("RaviBot".into())
    }

    fn block(sql: &str, status: MarginStatus, writes: bool) -> BlockFacts {
        BlockFacts {
            status,
            writes,
            run_time: Some(Duration::from_millis(7)),
            finished: Some(at(18, 19, 22)),
            rows: writes.then_some(1),
            error: None,
            txn_end: None,
            name: None,
            statements: vec![sql.to_string()],
            engine: Engine::Postgres,
            txn: None,
        }
    }

    /// The user's rule (phase 20): no SQL anywhere in the panel. Every
    /// row's words and every detail sentence are free of the statement.
    fn no_sql(row: &Row, sql: &str) {
        let mut all = vec![row.what.clone()];
        all.extend(row.detail.prose.iter().map(|(p, _)| p.clone()));
        all.extend(row.detail.stamp.clone());
        all.extend(row.detail.told.clone());
        all.extend(row.also.clone());
        for text in all {
            assert!(!text.to_lowercase().contains(&sql.to_lowercase().trim_end_matches(';').to_string()), "SQL in “{text}”");
            assert!(!text.to_lowercase().contains(" set ") && !text.to_lowercase().contains("where"), "SQL words in “{text}”");
        }
    }

    #[test]
    fn an_unnamed_statement_says_its_kind_never_its_sql() {
        assert_eq!(kind_words("begin;", Engine::Postgres), "Begin transaction");
        assert_eq!(kind_words("COMMIT", Engine::Postgres), "Commit");
        assert_eq!(kind_words("rollback;", Engine::Postgres), "Roll back");
        // A DO block: Jnana's generated name when it gives one, else its kind.
        let do_block = kind_words("do $$ begin perform 1; end $$;", Engine::Postgres);
        assert!(!do_block.contains("$$") && !do_block.to_lowercase().contains("perform"), "a name, not SQL: {do_block}");
        assert_eq!(kind_words("", Engine::Postgres), "A statement");
        let update = "update orders set status = 'held' where id = 3;";
        let name = kind_words(update, Engine::Postgres);
        assert!(!name.to_lowercase().contains("set ") && !name.contains("where"), "a name, not SQL: {name}");
        let mut f = facts(rb(), Some(6), update);
        f.sql = update.into();
        f.block = Some(block(update, MarginStatus::Txn(TxnState::Uncommitted), true));
        let r = row(&f);
        assert_eq!(r.what, name, "the row says Jnana's name for it");
        no_sql(&r, update);
    }

    #[test]
    fn a_named_step_says_its_name_and_its_run_time_and_state() {
        let sql = "update jnana_tt set n = n + 1 where id = 2";
        let mut f = facts(rb(), Some(7), sql);
        f.name = Some("Bump row 2".into());
        f.reason = "Re-check C8: the agent’s own transaction.".into();
        f.block = Some(block(sql, MarginStatus::Txn(TxnState::Committed), true));
        f.block.as_mut().unwrap().txn_end = Some(jnana_terminal::TxnEnd { committed: true, at: "18:19:24".into(), by: Some("RaviBot".into()) });
        f.told = Some((String::new(), r#"{"status":"ok","rows_changed":1}"#.into(), false));
        let r = row(&f);
        assert_eq!((r.what.as_str(), r.ms.as_deref(), r.state.clone(), r.bar, r.kind), ("Bump row 2", Some("7 ms"), Some(State::Committed), Some(Bar::Write), Kind::Change));
        assert_eq!(r.state.as_ref().map(|s| (s.glyph(), s.word())), Some((Some("✓"), "Committed".to_string())));
        assert_eq!(r.detail.prose, [("Updated 1 row in jnana_tt; RaviBot committed at 18:19:24.".to_string(), Ink::Fg)]);
        assert_eq!(r.detail.told.as_deref(), Some("done · 1 row changed"));
        assert_eq!(r.detail.reason.as_deref(), Some("Re-check C8: the agent’s own transaction."));
        assert_eq!(r.detail.go, Some(Go::Show("Terminal 8".into())));
        assert_eq!(r.detail.go.as_ref().map(Go::label).as_deref(), Some("Show in Terminal 8"));
        no_sql(&r, sql);
    }

    #[test]
    fn every_state_word_is_the_margins() {
        let cases = [
            (MarginStatus::Txn(TxnState::Committed), true, State::Committed, Some("✓"), (Ink::Success, Ink::Success)),
            (MarginStatus::Txn(TxnState::Uncommitted), true, State::Uncommitted, None, (Ink::Warning, Ink::Warning)),
            (MarginStatus::Txn(TxnState::RolledBack), true, State::RolledBack, Some("↺"), (Ink::Rose, Ink::Rose)),
            (MarginStatus::Txn(TxnState::Failed), false, State::Failed, Some("×"), (Ink::Danger, Ink::Danger)),
            (MarginStatus::NotRun, true, State::NotRun, Some("⊘"), (Ink::Muted, Ink::Muted)),
            (MarginStatus::Cancelled, false, State::Cancelled, Some("⊘"), (Ink::Muted, Ink::Muted)),
            (MarginStatus::Refused, false, State::Refused, Some("⊘"), (Ink::Warning, Ink::Warning)),
            (MarginStatus::Waiting, true, State::Waiting, None, (Ink::Warning, Ink::Warning)),
        ];
        for (status, writes, state, glyph, inks) in cases {
            let mut f = facts(rb(), Some(3), "x");
            f.name = Some("Hold order 88102".into());
            f.block = Some(block("update orders set held = true", status, writes));
            let r = row(&f);
            assert_eq!(r.state.as_ref(), Some(&state), "{status:?}");
            assert_eq!((state.glyph(), state.inks()), (glyph, inks), "{status:?}");
        }
        let mut back = facts(rb(), Some(8), "x");
        back.name = Some("Bump all prices".into());
        back.block = Some(block("update products set price = price * 1.1", MarginStatus::Txn(TxnState::RolledBack), true));
        back.block.as_mut().unwrap().txn_end = Some(jnana_terminal::TxnEnd { committed: false, at: "18:21:40".into(), by: Some("you".into()) });
        back.block.as_mut().unwrap().rows = Some(214);
        let r = row(&back);
        assert_eq!((r.bar, r.faded), (Some(Bar::Back), true), "rose bar, faded, as its block");
        assert_eq!(r.detail.prose[0].0, "Updated 214 rows in products; you rolled back at 18:21:40, so the change is undone.");
        // A read that ran says only its run time.
        let mut read = facts(rb(), Some(1), "x");
        read.name = Some("Tables in public".into());
        read.block = Some(block("select * from pg_tables", MarginStatus::Txn(TxnState::Autocommitted), false));
        let r = row(&read);
        assert_eq!((r.state.clone(), r.ms.as_deref(), r.bar, r.kind), (None, Some("7 ms"), None, Kind::Plain));
    }

    /// QA Run 12: a statement kept back on a lost or connecting session
    /// says it didn't run and why (c218); an open_terminal whose terminal
    /// didn't connect says it failed and why (c217), never a quiet
    /// "Opened Terminal 1".
    #[test]
    fn not_connected_and_a_failed_open_say_so() {
        let mut f = facts(rb(), Some(1), "select 1");
        f.outcome = NOT_RUN_CONNECTING.into();
        let r = row(&f);
        assert_eq!((r.state.clone(), r.also.as_deref()), (Some(State::NotRun), Some("still connecting")));
        f.outcome = NOT_RUN_NOT_CONNECTED.into();
        assert_eq!(row(&f).also.as_deref(), Some("not connected"));
        let mut f = facts(rb(), Some(1), "Opened Terminal 1");
        f.outcome = crate::agents::tools::open_failed_outcome("Can't reach 10.255.255.1:5432. Are you on the VPN?\nNo answer within 5 s.");
        let r = row(&f);
        assert_eq!(r.state, Some(State::Failed));
        assert_eq!(r.also.as_deref(), Some("didn't connect: Can't reach 10.255.255.1:5432. Are you on the VPN?"));
        assert!(!r.quiet, "a failed open is no quiet line");
        assert_eq!(r.kind, Kind::Problem);
    }

    /// Run 12e (defect 3): a reconnect that brought back other lost
    /// sessions says which on its row.
    #[test]
    fn a_reconnect_row_says_what_else_it_brought_back() {
        let sub = format!("Qa32Bot reconnected Shop{ALSO_BROUGHT_BACK}Terminal 7");
        assert_eq!(told_words(&sub, r#"{"status":"connected"}"#).as_deref(), Some("connected · also brought back Terminal 7"));
        assert_eq!(told_words("Qa32Bot reconnected Shop", r#"{"status":"connected"}"#).as_deref(), Some("connected"));
    }

    #[test]
    fn detail_says_the_outcome_in_words() {
        // Failed: the error in one sentence; nothing changed.
        let mut f = facts(rb(), Some(2), "x");
        f.name = Some("Late refunds by day".into());
        f.block = Some(block("select refunded_on from refunds", MarginStatus::Txn(TxnState::Failed), false));
        f.block.as_mut().unwrap().error = Some("column \"refunded_on\" does not exist".into());
        f.told = Some((String::new(), r#"{"status":"error","error":{"message":"column \"refunded_on\" does not exist"}}"#.into(), true));
        let r = row(&f);
        assert_eq!(r.detail.prose, [("Failed: column \"refunded_on\" does not exist. Nothing changed.".to_string(), Ink::Danger)]);
        assert_eq!(r.detail.told.as_deref(), Some("failed · column does not exist"));
        assert_eq!(r.kind, Kind::Problem);
        // Declined: not run, your Deny with its time.
        let mut f = facts(rb(), Some(6), "x");
        f.name = Some("Delete test rows".into());
        f.tag = Some(ASKED.into());
        f.outcome = "declined".into();
        f.clock = "16:20:10".into();
        f.told = Some((String::new(), r#"{"status":"declined"}"#.into(), false));
        let r = row(&f);
        assert_eq!((r.state.clone(), r.also.as_deref()), (Some(State::NotRun), Some("you chose Deny")));
        assert_eq!(r.detail.prose, [("Not run: nothing was sent.".to_string(), Ink::Muted)]);
        assert_eq!(r.detail.stamp.as_deref(), Some("You chose Deny at 16:20:10."));
        assert_eq!(r.detail.told.as_deref(), Some("declined, not run"));
        // Refused before it was sent.
        let mut f = facts(rb(), Some(7), "Was refused");
        f.outcome = "not run: read only".into();
        f.sql = "use other_db".into();
        let r = row(&f);
        assert_eq!((r.what.as_str(), r.state.clone()), ("Switch database", Some(State::Refused)));
        assert_eq!(r.detail.prose, [("Refused: read only. Nothing was sent.".to_string(), Ink::Warning)]);
        // Build 6: a COMMIT with nothing to commit was never sent: "⊘ Not
        // run · nothing to commit", a statement step (its strip icon).
        let mut f = facts(rb(), Some(9), "commit;");
        f.sql = "commit;".into();
        f.outcome = "not run: nothing to commit".into();
        let r = row(&f);
        assert_eq!((r.what.as_str(), r.state.clone(), r.also.as_deref(), r.statement), ("Commit", Some(State::NotRun), Some("nothing to commit"), true));
        // A code run's step it never reached, and no answer: not run too.
        for (o, also) in [("not run", None), ("not run: no answer", Some("no answer"))] {
            let mut f = facts(rb(), Some(10), "x");
            f.sql = "update t set a = 1".into();
            f.outcome = o.into();
            let r = row(&f);
            assert_eq!((r.state.clone(), r.also.as_deref()), (Some(State::NotRun), also), "{o}");
        }
        // Run 10: held while the user decides, then not run when its wait
        // ended first, each saying why.
        let mut f = facts(rb(), None, "select 1");
        f.sql = "select 1".into();
        f.tag = Some("waiting".into());
        f.outcome = format!("{HELD} to close Preferences");
        let r = row(&f);
        assert_eq!((r.state.clone(), r.also.as_deref()), (Some(State::Waiting), Some("to close Preferences")));
        f.tag = None;
        f.outcome = format!("{HELD_NOT_RUN} Preferences was open");
        let r = row(&f);
        assert_eq!((r.state.clone(), r.also.as_deref()), (Some(State::NotRun), Some("Preferences was open")));
    }

    #[test]
    fn a_waiting_step_answers_in_its_terminal() {
        let r = waiting_row("Hold orders past due".into(), Some("Asks to update 3 rows in orders.".into()), "Terminal 2", "Put the late orders on hold.".into(), true);
        assert_eq!((r.state.clone(), r.kind, r.bar), (Some(State::Waiting), Kind::Waiting, Some(Bar::Write)));
        assert_eq!(r.detail.go.as_ref().map(Go::label).as_deref(), Some("Answer in Terminal 2"));
        assert_eq!(r.detail.prose.last().map(|p| p.0.as_str()), Some("Allow or Deny on its card in Terminal 2."));
        let mut f = facts(rb(), Some(8), WAITS_FOR_COMMIT);
        f.told = Some((String::new(), r#"{"status":"pending"}"#.into(), false));
        let r = row(&f);
        assert_eq!((r.what.as_str(), r.kind, r.detail.told.clone()), (WAITS_FOR_COMMIT, Kind::Waiting, None));
        assert_eq!(r.detail.go, Some(Go::Answer("Terminal 8".into())));
        f.outcome = "committed".into();
        let r = row(&f);
        assert_eq!((r.what.as_str(), r.state.clone()), ("Waited for your Commit or Roll back", Some(State::Committed)));
    }

    /// QA P20-4: a run's step waiting on its card has no page step yet; it
    /// sits under its run by the run's step that asked, numbered there.
    #[test]
    fn a_waiting_step_sits_in_its_run() {
        let line = |ix: usize, step: Option<u32>| Line::new(ix, at(18, 0, ix as u32), facts(rb(), step, "select 1"));
        let lines = vec![line(0, Some(10)), line(1, Some(11)), line(2, None), line(3, None)];
        // Page steps 10 and 11 are run 112's steps 1 and 2; line 3 waits.
        let placed = place_in_runs(&lines, |p| (p >= 10).then_some((112, p - 9)), Some((3, 112, 3)));
        assert_eq!(placed.get(&0), Some(&(112, 1)));
        assert_eq!(placed.get(&1), Some(&(112, 2)));
        assert_eq!(placed.get(&2), None, "not the run's");
        assert_eq!(placed.get(&3), Some(&(112, 3)), "the waiting step, step 3 of its run");
        let items = layout(&lines, |l| placed.get(&l.ix).map(|(r, _)| *r), &HashSet::new(), None);
        assert_eq!(items.first(), Some(&Item::Head(112)));
        assert!(items.contains(&Item::Entry { ix: 3, in_run: true }), "under its head: {items:?}");
        // A waiting line that isn't in the list places nothing.
        assert_eq!(place_in_runs(&lines, |_| None, Some((9, 112, 3))).len(), 0);
    }

    /// QA P20-6: a COMMIT, ROLLBACK or BEGIN is its own step, never named
    /// after the write before it.
    #[test]
    fn transaction_statements_say_what_they_are() {
        let mut f = facts(rb(), Some(4), "");
        f.name = Some("Bump row 1".into());
        f.sql = "-- jnana: Bump row 1\ncommit;".into();
        assert_eq!(row(&f).what, "Commit");
        f.sql = "rollback".into();
        assert_eq!(row(&f).what, "Roll back");
        f.sql = "begin;".into();
        assert_eq!(row(&f).what, "Begin transaction");
        f.sql = "begin\n  null;\nend;".into();
        assert_eq!(row(&f).what, "Bump row 1", "a PL/SQL block keeps its name");
    }

    /// QA P20-2: the agent's name above its statement is the row's words,
    /// never Jnana's generated name.
    #[test]
    fn the_agents_name_above_wins() {
        let sql = "-- jnana: Delete nothing\ndelete from jnana_tt where id = 999";
        assert_eq!(kind_words(sql, Engine::Postgres), "Delete nothing");
        assert_eq!(name_above("delete from jnana_tt where id = 999", Engine::Postgres), None);
    }

    /// Jnana's automatic COMMIT (Always allow commits): Jnana sent it, not
    /// "committed by itself", and the detail says why it didn't ask.
    #[test]
    fn jnanas_commit_says_who_and_why() {
        let mut f = facts(Who::Jnana, None, "Committed “Mark paid”");
        f.outcome = "committed automatically".into();
        let why = "Committed at once, because you always allow RaviBot’s commits on shop.";
        f.told = Some((why.into(), r#"{"status":"committed"}"#.into(), false));
        let r = row(&f);
        assert_eq!((r.what.as_str(), r.state.clone(), r.kind), ("Committed “Mark paid”", Some(State::Autocommitted), Kind::Change));
        let prose: Vec<&str> = r.detail.prose.iter().map(|p| p.0.as_str()).collect();
        assert_eq!(prose, ["Jnana committed the open transaction.", why]);
    }

    #[test]
    fn presence_reads_and_edits() {
        let mut on = facts(Who::You, None, "Claude Code connected");
        on.tag = Some(PRESENCE.into());
        on.place = None;
        let r = row(&on);
        assert_eq!((r.what.as_str(), r.quiet, r.state.clone(), r.detail.go.clone()), ("Claude Code connected", true, None, None));
        let mut read = facts(rb(), None, "Read");
        read.tag = Some(READ.into());
        read.repeat = 2;
        assert_eq!((row(&read).what.as_str(), row(&read).quiet), ("Read Terminal 8 twice", true));
        let mut opened = facts(rb(), Some(1), "Opened RaviBot · Terminal 8");
        opened.place = Some("Terminal 8".into());
        assert_eq!((row(&opened).what.as_str(), row(&opened).quiet), ("Opened Terminal 8", true));
        let mut edit = facts(rb(), Some(4), "Edited late_refunds.sql");
        edit.place = Some("late_refunds.sql".into());
        edit.told = Some((String::new(), r#"{"start_line":3,"replaced":"a","written":"b\nc"}"#.into(), false));
        let r = row(&edit);
        // The diffstat (+2 −1) says the lines; the "3 lines" word is gone.
        assert_eq!((r.kind, r.also.as_deref(), r.diff, r.entry), (Kind::Change, None, Some((2, 1)), EntryKind::EditFile));
        assert_eq!(r.detail.prose, [("Changed 3 lines in late_refunds.sql (2 added, 1 removed).".to_string(), Ink::Fg)]);
        assert_eq!(r.detail.go.as_ref().map(Go::label).as_deref(), Some("Show in late_refunds.sql"));
    }

    fn line(ix: usize, step: Option<u32>, when: DateTime<Local>, state: Option<State>) -> Line {
        let mut f = facts(rb(), step, "Opened Terminal 8");
        f.name = Some(format!("Step {ix}"));
        let mut l = Line::new(ix, when, f);
        l.row.state = state.clone();
        l.row.kind = state.as_ref().and_then(State::kind).unwrap_or(Kind::Plain);
        l
    }

    #[test]
    fn the_list_is_flat_with_run_heads_breaks_and_folds() {
        let lines = vec![
            line(0, Some(1), at(18, 18, 30), None),
            line(1, Some(2), at(18, 18, 41), Some(State::NotRun)),
            line(2, Some(3), at(18, 18, 49), None),
            line(3, Some(4), at(18, 40, 0), Some(State::Failed)),
        ];
        let run = |l: &Line| (l.ix == 1 || l.ix == 2).then_some(85);
        let e = |ix, in_run| Item::Entry { ix, in_run };
        assert_eq!(
            layout(&lines, run, &HashSet::new(), None),
            [e(0, false), Item::Head(85), e(1, true), e(2, true), Item::Break("21 min later".into()), e(3, false)]
        );
        // A run of 17 steps folds to its last 5, unless unfolded or a
        // folded step is selected.
        let long: Vec<Line> = (0..17).map(|i| line(i, Some(i as u32 + 1), at(17, 2, i as u32), None)).collect();
        let all = |_: &Line| Some(17u64);
        let items = layout(&long, all, &HashSet::new(), None);
        assert_eq!(items[..2], [Item::Head(17), Item::Fold { run: 17, n: 12 }]);
        assert_eq!(entries(&items), (12..17).collect::<Vec<_>>());
        assert_eq!(entries(&layout(&long, all, &HashSet::from([17]), None)).len(), 17, "unfolded");
        assert_eq!(entries(&layout(&long, all, &HashSet::new(), Some(3))).len(), 17, "a selected step keeps it open");
    }

    #[test]
    fn keys_move_the_selection() {
        let order = [2, 5, 9];
        assert_eq!(step_selection(&order, None, true), Some(2));
        assert_eq!(step_selection(&order, None, false), Some(9));
        assert_eq!(step_selection(&order, Some(5), true), Some(9));
        assert_eq!(step_selection(&order, Some(9), true), Some(9), "stays at the end");
        assert_eq!(step_selection(&order, Some(2), false), Some(2));
        assert_eq!(step_selection(&[], Some(2), false), None);
    }

    #[test]
    fn small_words() {
        assert_eq!(later(12 * 60 + 30), "12 min later");
        assert_eq!(later(125 * 60), "2 h 5 min later");
        assert_eq!(duration_words(Duration::from_millis(3)), "3 ms");
        assert_eq!(duration_words(Duration::from_millis(12_400)), "12.4 s");
        assert_eq!(duration_words(Duration::from_millis(1_100)), "1.1 s");
        assert_eq!(tab_label("Claude Code · Terminal 2", "Claude Code"), "Terminal 2");
        assert_eq!(tab_label("Terminal 2", "Claude Code"), "Terminal 2");
    }

    /// Phase 20 (ST17–ST20): the commits are ✓✓ alone, told apart by their
    /// second tick; every other state keeps its icon and word. Assistive
    /// tech hears a commit in full.
    #[test]
    fn commits_are_icon_only_with_their_full_label() {
        assert_eq!(State::Autocommitted.icon(), MarkKind::Autocommitted);
        assert_eq!(State::Committed.icon(), MarkKind::Committed);
        assert!(State::Committed.icon_only() && State::Autocommitted.icon_only());
        for s in [State::Failed, State::NotRun, State::RolledBack, State::Uncommitted, State::Waiting, State::Running("1 s".into()), State::Cancelled, State::Refused] {
            assert!(!s.icon_only(), "{s:?} keeps its word");
        }
        assert_eq!(State::Failed.icon(), MarkKind::Failed);
        assert_eq!(State::RolledBack.icon(), MarkKind::RolledBack);
        assert_eq!(State::Waiting.icon(), MarkKind::Waiting, "two bars, not the ring");
        assert_eq!(State::Uncommitted.icon(), MarkKind::Uncommitted);
        assert_eq!(State::Running(String::new()).icon(), MarkKind::Running);
        assert_eq!(state_label(&State::Autocommitted, &rb(), None, "RaviBot"), "Autocommitted · Jnana committed it on RaviBot’s Autocommit");
        assert_eq!(state_label(&State::Committed, &rb(), None, "RaviBot"), "Committed · RaviBot committed it");
        assert_eq!(state_label(&State::Committed, &rb(), Some("you"), "RaviBot"), "Committed · you committed it", "the block says who ended it");
        assert_eq!(state_label(&State::Failed, &rb(), None, "RaviBot"), "Failed");
        // A row reads it so.
        let mut f = facts(rb(), Some(4), "update orders set paid = true");
        f.block = Some(block("update orders set paid = true", MarginStatus::Txn(TxnState::Autocommitted), true));
        let r = row(&f);
        assert_eq!(r.state, Some(State::Autocommitted));
        assert_eq!(r.state_label.as_deref(), Some("Autocommitted · Jnana committed it on RaviBot’s Autocommit"));
        assert!(r.statement);
    }

    /// ST21: the run head's strip keeps the order, shows at most 12, and
    /// "+N" says in its ink what the hidden steps hold.
    #[test]
    fn the_strip_caps_at_twelve_and_colours_its_plus() {
        let ran = |n: usize| vec![None; n];
        assert_eq!(strip(&ran(12)), (0, None), "twelve fit");
        assert_eq!(strip(&ran(13)), (2, Some((2, Ink::Muted))), "+2, then the last 11");
        let mut thirty: Vec<Option<State>> = ran(30);
        thirty[4] = Some(State::Failed);
        assert_eq!(strip(&thirty), (19, Some((19, Ink::Danger))), "a hidden failure: red");
        let mut waits = ran(20);
        waits[0] = Some(State::Waiting);
        assert_eq!(strip(&waits), (9, Some((9, Ink::Warning))), "a hidden wait: ochre");
        let mut late = ran(20);
        late[19] = Some(State::Failed);
        assert_eq!(strip(&late).1, Some((9, Ink::Muted)), "a shown failure leaves +N muted");
        assert_eq!(strip_word(&None), "Ran");
        assert_eq!(strip_word(&Some(State::Running("2 s".into()))), "Running");
        assert_eq!(strip_word(&Some(State::Failed)), "Failed");
        // Only statements get icons.
        assert!(!row(&facts(rb(), Some(2), "Opened Terminal 2")).statement);
        assert!(!row(&facts(rb(), Some(3), WAITS_FOR_COMMIT)).statement);
        assert!(row(&facts(rb(), Some(3), "select 1")).statement);
    }

    #[test]
    fn a_run_that_ended_early_says_so_after_its_strip() {
        assert_eq!(run_end_words(&State::Ended, Some("you chose Deny on step 2"), "RaviBot").as_deref(), Some("Ended · you chose Deny"));
        assert_eq!(run_end_words(&State::Stopped, Some("you stopped it"), "RaviBot").as_deref(), Some("Stopped · you stopped it"));
        assert_eq!(run_end_words(&State::Stopped, Some("RaviBot left"), "RaviBot").as_deref(), Some("Ended · RaviBot left"));
        assert_eq!(run_end_words(&State::Completed, None, "RaviBot"), None, "no “Completed”");
        assert_eq!(run_end_words(&State::Failed, Some("1 failed"), "RaviBot"), None, "its × says so");
        assert_eq!(run_end_words(&State::Running("3 s".into()), None, "RaviBot"), None);
    }
}
