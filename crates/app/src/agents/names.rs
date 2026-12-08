//! Agents name every query they add, edit or run (Phase 12, board
//! AgentNames): `name` is required on every tool that takes SQL (run,
//! batch, ask_to_run, explain, dry_run, open_file, edit_file and run_file),
//! one per statement. Jnana writes it as the query's `-- jnana:` comment
//! (files) or keeps it with the run in History (terminals).
//!
//! A name the user set wins ("kept the user's name"); another comment above
//! a query stays ("kept the existing comment").

use std::ops::Range;

use jnana_db::Engine;
use jnana_db::names::{self, Above};
use serde_json::{Value, json};

use super::errors::{AgentError, bad_args};

/// The refusal when `name` is missing (board AgentNames, word for word).
pub(super) const NAME_REQUIRED: &str = "name is required. Give this query a short, sentence-case name that says what it finds or changes, like “Failed payments this week”. Jnana writes it above the query.";

/// What the tool descriptions say about `name`.
pub(super) const NAME_DOC: &str = "Required: a short, sentence-case name for the query that says what it finds or changes, like \"Failed payments this week\" (about 48 characters at most). Jnana writes it above the query as a -- jnana: comment and History keeps it. Several statements: a list, one name per statement in order. A name the user gave a query is kept.";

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
/// SET, SHOW, BEGIN or COMMIT), as byte ranges.
pub(super) fn nameable(sql: &str, engine: Engine) -> Vec<Range<usize>> {
    jnana_db::sql::split_with_ranges(sql, engine)
        .into_iter()
        .filter(|r| sql.get(r.clone()).is_some_and(|s| names::generate(s, engine).is_some()))
        .collect()
}

/// One name per nameable statement of `sql`, in order: the ones sent, or
/// a `-- jnana:` line the agent wrote above the statement itself. Refused
/// with the board's hint when one is missing.
pub(super) fn require(args: &Value, sql: &str, engine: Engine) -> Result<Vec<String>, AgentError> {
    let stmts = nameable(sql, engine);
    let sent = sent(args);
    let mut out = Vec::with_capacity(stmts.len());
    for (i, r) in stmts.iter().enumerate() {
        let given = if stmts.len() == 1 { sent.first() } else { sent.get(i) }.filter(|s| !s.is_empty());
        match given {
            Some(n) => out.push(n.clone()),
            None => match names::above(sql, r.start, engine).0 {
                Above::Jnana(n) if !n.trim().is_empty() => out.push(clean(&n)),
                _ => return Err(missing(stmts.len(), sent.len())),
            },
        }
    }
    Ok(out)
}

/// A name is required but not all were sent (`bad_args` on `name`).
fn missing(statements: usize, sent: usize) -> AgentError {
    if statements <= 1 || sent == 0 {
        name_required(NAME_REQUIRED)
    } else {
        name_required(format!("{NAME_REQUIRED} This SQL has {statements} statements and {sent} names: give name as a list, one per statement in order."))
    }
}

/// The refusal for a missing name, with `message`.
pub(super) fn name_required(message: impl Into<String>) -> AgentError {
    bad_args("name", message)
}

/// The required name of a call that takes one statement.
pub(super) fn require_one(args: &Value) -> Result<String, AgentError> {
    sent(args).into_iter().find(|s| !s.is_empty()).ok_or_else(|| name_required(NAME_REQUIRED))
}

/// Whether a batch step's tool takes SQL, so its args need a name (checked
/// up front, before the step's engine is known: a terminal command such as
/// `\d` takes none; the step itself checks again on its engine).
pub(super) fn step_needs_name(tool: &str, args: &Value) -> bool {
    let has = |k: &str| args.get(k).and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty());
    let sql_named = || args.get("sql").and_then(Value::as_str).is_some_and(|s| !nameable(s, Engine::Postgres).is_empty());
    match tool {
        "run" | "ask_to_run" => sql_named(),
        "explain" | "dry_run" => has("sql"),
        "edit_file" => has("text"),
        "open_file" => has("text") && args.get("path").is_some(),
        "run_file" => true,
        _ => false,
    }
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

    #[test]
    fn a_name_is_required_with_the_boards_words() {
        let err = require(&json!({ "sql": "select 1" }), "select * from orders", Engine::Postgres).unwrap_err();
        assert_eq!(err.message, NAME_REQUIRED);
        assert!(err.message.starts_with("name is required."));
        // Phase 14d: bad_args, the hint naming the argument.
        assert_eq!(err.code, super::super::errors::Code::BadArgs);
        assert_eq!(err.hint.as_deref(), Some("argument: name"));
        assert_eq!(require_one(&json!({ "name": "  " })).unwrap_err(), err);
    }

    #[test]
    fn one_name_per_statement() {
        let sql = "select * from orders;\nselect * from refunds;";
        let ok = require(&json!({ "name": ["Orders", "Refunds"] }), sql, Engine::Postgres).unwrap();
        assert_eq!(ok, vec!["Orders", "Refunds"]);
        let err = require(&json!({ "name": "Orders" }), sql, Engine::Postgres).unwrap_err();
        assert!(err.message.contains("2 statements and 1 names"), "{err}");
        assert_eq!(err.code, super::super::errors::Code::BadArgs);
    }

    #[test]
    fn commands_need_no_name() {
        assert!(require(&json!({}), "\\d orders", Engine::Postgres).unwrap().is_empty());
        assert!(require(&json!({}), "set search_path to shop;", Engine::Postgres).unwrap().is_empty());
    }

    #[test]
    fn a_name_written_above_counts() {
        let sql = "-- jnana: Open orders\nselect * from orders where status = 'open'";
        assert_eq!(require(&json!({}), sql, Engine::Postgres).unwrap(), vec!["Open orders"]);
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
    fn batch_steps_that_take_sql_need_names() {
        assert!(step_needs_name("run", &json!({ "sql": "select 1" })));
        assert!(!step_needs_name("annotate", &json!({ "block": 1 })));
        assert!(!step_needs_name("run", &json!({ "sql": "\\d orders" })));
        assert!(step_needs_name("run_file", &json!({})));
    }
}
