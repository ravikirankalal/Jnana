//! What the agent learns about a database before it changes anything
//! (phase 9b, docs/PHASE9.md): `describe` and `search_objects` read the
//! catalog the sidebar and palette read; `explain` and `dry_run` run in the
//! agent's terminal, so the user sees them like any other run. Each is a
//! step on the Agent page.

use std::sync::Arc;

use gpui_kit::{AsyncApp, Entity};
use jnana_connections::{ConnectionRegistry, MetaSource};
use jnana_db::{DbObject, DetailsPart, Engine, MetaRequest, ObjectKind, TableDetails};
use jnana_terminal::{RunBy, TerminalTab};
use serde_json::{Value, json};

use super::collab_tools::begin_step;
use super::errors::{AgentError, Code, bad_args, err};
use super::tools::{Res, own_terminal, str_arg};
use super::{ClientId, Target};
use crate::agent_steps::{AgentState, AgentSteps};

/// Matches `search_objects` returns at most.
const MAX_MATCHES: usize = 50;

pub const TOOLS: [&str; 4] = ["describe", "search_objects", "explain", "dry_run"];

pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    Some(match tool {
        "describe" => describe(client, args, cx).await,
        "search_objects" => search_objects(client, args, cx).await,
        "explain" => explain(client, args, t, cx).await,
        "dry_run" => dry_run(client, args, t, cx).await,
        _ => return None,
    })
}

/// The catalog of the connection the agent works on (its terminal's).
pub(super) async fn objects(tab: &Entity<TerminalTab>, cx: &mut AsyncApp) -> Result<Arc<Vec<DbObject>>, AgentError> {
    let connection = cx.update(|cx| tab.read(cx).connection());
    let source = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).metadata(connection)).ok_or_else(not_connected)?;
    source.list_objects(MetaRequest::now(None)).await.map_err(catalog_error)
}

/// The terminal's connection has no live catalog.
pub(super) fn not_connected() -> AgentError {
    err(Code::Disconnected, "the connection isn't connected")
}

/// The server refused a catalog read: `db_error`, in the server's words.
pub(super) fn catalog_error(e: impl std::fmt::Display) -> AgentError {
    err(Code::DbError, jnana_db::error::without_position(&e.to_string()).into_owned())
}

/// `schema.name` or `name` (case-insensitive), among `objects`.
pub(super) fn find<'a>(objects: &'a [DbObject], name: &str) -> Option<&'a DbObject> {
    let (schema, name) = match name.rsplit_once('.') {
        Some((s, n)) => (Some(s.trim_matches('"')), n.trim_matches('"')),
        None => (None, name.trim_matches('"')),
    };
    objects.iter().find(|o| o.name.eq_ignore_ascii_case(name) && schema.is_none_or(|s| o.schema.eq_ignore_ascii_case(s)))
}

/// A column's default for describe: `None` (no key) without one, JSON
/// null for NULL (`NULL`, PostgreSQL's `NULL::type`), else its text.
fn default_json(d: Option<&str>) -> Option<Value> {
    let d = d?.trim();
    if d.is_empty() {
        return None;
    }
    let upper = d.to_ascii_uppercase();
    Some(if upper == "NULL" || upper.starts_with("NULL::") { Value::Null } else { json!(d) })
}

fn kind_word(kind: ObjectKind) -> &'static str {
    kind.label()
}

/// How many objects one `describe` takes (14f).
const MAX_DESCRIBE: usize = 20;

/// Columns, keys, indexes and constraints of tables and views: `object`,
/// or (14f) up to 20 `objects` in one answer.
async fn describe(client: ClientId, args: &Value, cx: &mut AsyncApp) -> Res {
    let names = describe_names(args)?;
    let tab = cx.update(|cx| own_terminal(client, args, cx))?;
    let all = objects(&tab, cx).await?;
    let connection = cx.update(|cx| tab.read(cx).connection());
    let source = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).metadata(connection)).ok_or_else(not_connected)?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    if args.get("objects").is_none_or(Value::is_null) {
        let mut out = describe_one(&source, &all, &names[0]).await?;
        let title = format!("Described {}.{}", out["schema"].as_str().unwrap_or(""), out["name"].as_str().unwrap_or(""));
        let (step, ix) = begin_step(&tab, RunBy::Agent, &title, &reason, AgentState::Idle, cx);
        outcome(&tab, ix, format!("{} columns", out["columns"].as_array().map_or(0, Vec::len)), cx);
        out["step"] = json!(step);
        return Ok(out);
    }
    let mut found = Vec::with_capacity(names.len());
    let mut missing = 0;
    for name in &names {
        match describe_one(&source, &all, name).await {
            Ok(v) => found.push(v),
            Err(e) => {
                missing += 1;
                found.push(json!({ "object": name, "error": e.to_json() }));
            }
        }
    }
    let (step, ix) = begin_step(&tab, RunBy::Agent, &format!("Described {} objects", names.len()), &reason, AgentState::Idle, cx);
    outcome(&tab, ix, if missing == 0 { format!("{} described", names.len()) } else { format!("{} described, {missing} not found", names.len() - missing) }, cx);
    Ok(json!({ "step": step, "objects": found }))
}

/// `object`, or the `objects` list (at most 20).
fn describe_names(args: &Value) -> Result<Vec<String>, AgentError> {
    if let Some(list) = args.get("objects").filter(|v| !v.is_null()) {
        let names: Vec<String> = list.as_array().ok_or_else(|| bad_args("objects", "\"objects\" must be a list of names"))?.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        if names.is_empty() {
            return Err(bad_args("objects", "\"objects\" lists no names"));
        }
        if names.len() > MAX_DESCRIBE {
            return Err(bad_args("objects", format!("at most {MAX_DESCRIBE} objects in one describe, not {}", names.len())));
        }
        return Ok(names);
    }
    Ok(vec![str_arg(args, "object").ok_or_else(|| bad_args("object", "\"object\" (or \"objects\") is required: a table or view, as name or schema.name"))?.to_string()])
}

/// One object's description (no step): the answer of `describe` and of
/// the `jnana://<connection>/table/<schema.name>` resource.
pub(super) async fn describe_one(source: &MetaSource, all: &[DbObject], name: &str) -> Res {
    let object = find(all, name).cloned().ok_or_else(|| bad_args("object", format!("no table or view {name}; search_objects finds names")))?;
    // Parts as the engine gives them: all at once, or one by one (Oracle).
    let mut details: Option<TableDetails> = None;
    let mut read: Vec<DetailsPart> = Vec::new();
    for part in [DetailsPart::Columns, DetailsPart::Indexes, DetailsPart::Constraints] {
        if read.contains(&part) {
            continue;
        }
        let partial = source.table_details_part(&object.schema, &object.name, object.kind, part, MetaRequest::now(None)).await.map_err(catalog_error)?;
        read.extend(partial.parts.iter().copied());
        let d = &partial.details;
        let into = details.get_or_insert_with(|| d.clone());
        if partial.parts.contains(&DetailsPart::Indexes) {
            into.indexes = d.indexes.clone();
            into.size_bytes = d.size_bytes;
        }
        if partial.parts.contains(&DetailsPart::Constraints) {
            into.constraints = d.constraints.clone();
        }
    }
    let d = details.ok_or_else(|| err(Code::DbError, "the server gave no details"))?;
    Ok(json!({
        "schema": d.schema,
        "name": d.name,
        "kind": kind_word(d.kind),
        "row_estimate": d.row_estimate,
        "size_bytes": d.size_bytes,
        "columns": d.columns.iter().map(|c| {
            let mut col = json!({ "name": c.name, "type": c.data_type, "nullable": c.nullable, "primary_key": c.primary_key });
            // A NULL default is JSON null; no default leaves the key out.
            if let Some(d) = default_json(c.default.as_deref()) {
                col["default"] = d;
            }
            col
        }).collect::<Vec<_>>(),
        "indexes": d.indexes.iter().map(|i| json!({
            "name": i.name, "kind": i.kind_label(), "method": i.method, "columns": i.columns,
        })).collect::<Vec<_>>(),
        "constraints": d.constraints.iter().map(|c| json!({
            "name": c.name, "kind": format!("{:?}", c.kind), "columns": c.columns, "references": c.references, "on_delete": c.on_delete,
        })).collect::<Vec<_>>(),
    }))
}

/// Tables and views whose name has every word of `query`; without words,
/// all of them.
async fn search_objects(client: ClientId, args: &Value, cx: &mut AsyncApp) -> Res {
    let query = args.get("query").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let tab = cx.update(|cx| own_terminal(client, args, cx))?;
    let all = objects(&tab, cx).await?;
    let hits: Vec<&DbObject> = all
        .iter()
        .filter(|o| {
            let full = format!("{}.{}", o.schema, o.name).to_lowercase();
            words.iter().all(|w| full.contains(w))
        })
        .collect();
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let title = if query.is_empty() { "Listed tables and views".to_string() } else { format!("Searched for “{query}”") };
    let (step, ix) = begin_step(&tab, RunBy::Agent, &title, &reason, AgentState::Idle, cx);
    outcome(&tab, ix, format!("{} found", hits.len()), cx);
    Ok(json!({
        "step": step,
        "found": hits.len(),
        "objects": hits.iter().take(MAX_MATCHES).map(|o| json!({
            "schema": o.schema, "name": o.name, "kind": kind_word(o.kind), "row_estimate": o.row_estimate,
        })).collect::<Vec<_>>(),
        "truncated": hits.len() > MAX_MATCHES,
    }))
}

/// The plan, run as `EXPLAIN` in the agent's terminal (visible as a run).
async fn explain(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    // With file + statement: that statement of the file, planned in your
    // terminal (a plan reads no rows; the note says the file's open
    // transaction isn't seen there).
    let from_file = super::file_tools::file_statement(client, args, t, cx)?;
    let sql = match &from_file {
        Some(f) => f.sql.trim().trim_end_matches(';').trim().to_string(),
        None => statement(args)?,
    };
    let tab = cx.update(|cx| own_terminal(client, args, cx))?;
    let engine = cx.update(|cx| tab.read(cx).engine());
    // A file statement's plan keeps the name it has in the file, unless the
    // agent gives one.
    let (name, by) = match from_file.as_ref().and_then(|f| f.name.clone()).filter(|_| super::names::sent(args).iter().all(String::is_empty)) {
        // Not Jnana's new name: the one the file already has.
        Some(n) => (n, super::names::NamedBy::Agent),
        None => super::names::fill_one(args, &sql, engine)?,
    };
    let input = match engine {
        Engine::Oracle => format!("EXPLAIN PLAN FOR {sql};\nSELECT plan_table_output FROM TABLE(DBMS_XPLAN.DISPLAY());"),
        _ => format!("EXPLAIN {sql};"),
    };
    let reason = str_arg(args, "reason").map(str::to_string).unwrap_or_else(|| "The plan, before running it".into());
    let mut a = with(args, &input, &reason);
    // The plan is the query's: its name, the statement under it.
    a["_names"] = json!([name]);
    a["_named_by"] = json!([by.word()]);
    a["_sql"] = json!(sql);
    a["_tag"] = json!("explain");
    let mut out = super::tools::run_input(client, &a, t, cx).await?;
    if from_file.is_some_and(|f| f.txn.is_some()) {
        out["note"] = json!("Planned in your terminal's session: the file's open transaction (its uncommitted changes, a table it created) isn't seen there.");
    }
    Ok(out)
}

/// The statement inside a transaction that is rolled back: what it would
/// change, with nothing changed. Not on a read-only connection. With a
/// transaction open (14e) it runs under a savepoint instead, and what a
/// savepoint can't undo is refused (`transaction_open`).
async fn dry_run(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let sql = statement(args)?;
    let tab = cx.update(|cx| own_terminal(client, args, cx))?;
    let (engine, open, read_only) = cx.update(|cx| {
        let t = tab.read(cx);
        (t.engine(), t.txn(cx).is_some(), t.agent().is_some_and(|a| a.read_only))
    });
    let (name, by) = super::names::fill_one(args, &sql, engine)?;
    if read_only {
        return Err(err(Code::ReadOnly, "this connection is read only, so even a dry run's write is refused; use explain (ask_to_run only if you want the user to run it)"));
    }
    if open && let Some(refusal) = in_transaction_refusal(&sql, engine) {
        return Err(refusal);
    }
    if let Some(refusal) = procedural_refusal(&sql, engine) {
        return Err(refusal);
    }
    // Phase 14: the agent mode gate first, so its answer comes back as is.
    let connection = cx.update(|cx| tab.read(cx).connection());
    if let Some(answer) = super::tools::gate(client, connection, args, t, cx).await? {
        return Ok(answer);
    }
    let (input, added) = dry_run_input(engine, &sql, open);
    let reason = str_arg(args, "reason").map(|r| format!("Dry run, rolled back: {r}")).unwrap_or_else(|| "Dry run, rolled back".into());
    let mut a = with(args, &input, &reason);
    // Activity names the statement, not the BEGIN around it.
    a["_title"] = json!(format!("Dry run: {sql}"));
    a["_dry_run"] = json!(true);
    a["_names"] = json!([name]);
    a["_named_by"] = json!([by.word()]);
    a["_sql"] = json!(sql);
    a["_added"] = json!(added);
    let mut out = super::tools::run_input(client, &a, t, cx).await?;
    if open {
        out["savepoint"] = json!(jnana_db::DRY_RUN_SAVEPOINT);
    }
    Ok(out)
}

/// 14e: why `sql` can't be dry-run inside the open transaction, if it
/// can't: it commits by itself (DDL on Oracle and MySQL…), it is
/// transaction control, or (PostgreSQL) it can't run in a transaction.
pub(super) fn in_transaction_refusal(sql: &str, engine: Engine) -> Option<AgentError> {
    // None of these has a dry run outside a transaction either (check says
    // so): the hint says run, not dry_run.
    let refuse = |why: String, no_dry_run: &str| {
        Some(
            err(Code::TransactionOpen, format!("A transaction is open here, and {why}, so a dry run would end or break it."))
                .hint(format!("commit or roll back first (or wait_transaction for the user); then run it (it can't be dry-run: {no_dry_run})")),
        )
    };
    if jnana_db::commits_implicitly(sql, engine) {
        let engine_name = match engine {
            Engine::Oracle => "Oracle",
            Engine::MySql => "MySQL",
            Engine::Postgres => "PostgreSQL",
        };
        return refuse(format!("{} commits it on {engine_name}", jnana_db::gate::implicit_commit_verb(sql)), "it commits by itself");
    }
    if jnana_db::safety::classify(sql, engine) == jnana_db::StatementClass::Transaction {
        return refuse("this statement starts, ends or marks a transaction itself".into(), "it is transaction control");
    }
    if let Some(verb) = jnana_db::safety::outside_transaction_verb(sql, engine) {
        return refuse(format!("{verb} can't run inside a transaction on PostgreSQL"), "it can't run inside a transaction");
    }
    None
}

/// `sql` inside a transaction that is rolled back, after the SELECT of the
/// rows it changes when it is a single-table UPDATE or DELETE (phase 10):
/// the input, and the lines Jnana added (drawn faded, "dry run by Jnana").
/// `in_transaction` (14e): under the savepoint `jnana_dry` instead, undone
/// with ROLLBACK TO SAVEPOINT and released where the engine has RELEASE.
/// `dry_run` of procedural code (a PL/SQL or DO block, a procedure call):
/// refused, as its dry run would run it for real; `run` asks the user.
fn procedural_refusal(sql: &str, engine: Engine) -> Option<AgentError> {
    let what = super::check_tools::procedural_kind(sql, engine)?;
    Some(
        err(Code::NeedsUser, format!("{what} can't be dry-run: running it twice could repeat its side effects or commit inside it"))
            .hint("call run: the user is asked to Run it, or Esc, with no dry run"),
    )
}

/// The agent's `sql` ended so what follows it is a statement of its own:
/// kept as it is after a PL/SQL block's `/` line (a `;` there would make
/// `/;`, which runs nothing) or a `;`, else with `;` added.
pub(super) fn terminated(sql: &str) -> String {
    let s = sql.trim_end();
    let slash = s.lines().last().is_some_and(|l| l.trim() == "/");
    if slash || s.ends_with(';') { s.to_string() } else { format!("{s};") }
}

pub(super) fn dry_run_input(engine: Engine, sql: &str, in_transaction: bool) -> (String, Vec<String>) {
    let (open, undo, release) = if in_transaction {
        let (open, undo) = jnana_db::savepoint_wrap(engine, jnana_db::DRY_RUN_SAVEPOINT);
        (Some(format!("{open};")), format!("{undo};"), jnana_db::savepoint_release(engine, jnana_db::DRY_RUN_SAVEPOINT).map(|r| format!("{r};")))
    } else {
        let begin = match engine {
            Engine::Oracle => None,
            Engine::MySql => Some("START TRANSACTION;".to_string()),
            _ => Some("BEGIN;".to_string()),
        };
        (begin, "ROLLBACK;".to_string(), None)
    };
    // Live QA (13 Dec, the user's call): no preview SELECT before the write;
    // the dry run is the write itself, undone. Its count is what the card
    // and the agent are told.
    let mut added: Vec<String> = open.iter().cloned().collect();
    added.push(undo.clone());
    added.extend(release.iter().cloned());
    let mut lines: Vec<String> = open.into_iter().collect();
    lines.push(terminated(sql));
    lines.push(undo);
    lines.extend(release);
    (lines.join("\n"), added)
}

/// The schemas `tools/list` gives, after phase 8's and the collab tools.
pub fn tool_list() -> Vec<Value> {
    let terminal = json!({
        "type": ["integer", "string"],
        "description": "One of your terminals (its handle like t1, id or title); its connection is the one looked at. Default: the latest you opened.",
    });
    let reason = json!({ "type": "string", "description": "One sentence the user reads in Activity." });
    vec![
        json!({
            "name": "describe",
            "description": "Columns (type, nullable, primary key, default), indexes and constraints (keys, foreign keys with what they reference) of one table or view (object), or of up to 20 at once (objects: one answer, with objects listed in order and an error for any not found), from the connection's catalog. Fast; no SQL is run in your terminal.",
            "inputSchema": { "type": "object", "properties": {
                "object": { "type": "string", "description": "name or schema.name" },
                "objects": { "type": "array", "items": { "type": "string" }, "description": "Up to 20 names (name or schema.name), described in one call." },
                "terminal": terminal, "reason": reason,
            } },
        }),
        json!({
            "name": "search_objects",
            "description": "Tables and views whose schema.name has every word of query (case-insensitive), with kind and row estimate; without query (or an empty one), all of them. At most 50, with truncated when there are more.",
            "inputSchema": { "type": "object", "properties": {
                "query": { "type": "string", "description": "Words of a table or view name. Leave it out to list everything." }, "terminal": terminal, "reason": reason,
            } },
        }),
        json!({
            "name": "explain",
            "description": "The plan of one statement, run as EXPLAIN in your terminal (on Oracle EXPLAIN PLAN, then DBMS_XPLAN), so the user sees it. Nothing is executed. name is the statement's name, as for run (optional: Jnana names it when you leave it out; the answer says named_by). Returns the block like run.",
            "inputSchema": { "type": "object", "properties": {
                "sql": { "type": "string" }, "name": super::names::schema(), "terminal": terminal, "reason": reason,
                "file": { "type": ["integer", "string"], "description": "Instead of sql: a file tab (handle f1, id, path or title); with statement, plans that statement of it." },
                "statement": { "type": "integer", "description": "With file: which statement (1-based)." },
            } },
        }),
        json!({
            "name": "dry_run",
            "description": "Runs one write and undoes it, in your terminal: the user sees what it would change (rows affected, RETURNING output), and nothing changes. Outside a transaction it runs inside BEGIN and ROLLBACK; while the terminal has a transaction open, under the savepoint jnana_dry (ROLLBACK TO SAVEPOINT, and RELEASE where the engine has it), so the open transaction keeps its earlier writes and loses nothing of the dry run. A statement a savepoint can't undo is refused there with transaction_open: DDL that commits implicitly (Oracle, MySQL), COMMIT, ROLLBACK or SAVEPOINT, and on PostgreSQL VACUUM and the like. name is the write's name, as for run (optional: Jnana names it when you leave it out); the real run takes the same name. Refused on a read-only connection. Returns the block like run.",
            "inputSchema": { "type": "object", "properties": {
                "sql": { "type": "string" }, "name": super::names::schema(), "terminal": terminal, "reason": reason,
            }, "required": ["sql"] },
        }),
    ]
}

/// One statement from `sql`, without its trailing `;`.
fn statement(args: &Value) -> Result<String, AgentError> {
    let sql = str_arg(args, "sql").ok_or_else(|| bad_args("sql", "\"sql\" is required: one statement"))?.trim().trim_end_matches(';').trim().to_string();
    if sql.is_empty() {
        return Err(bad_args("sql", "\"sql\" is empty"));
    }
    Ok(sql)
}

/// `args` with `sql` and `reason` replaced, for `run`.
fn with(args: &Value, sql: &str, reason: &str) -> Value {
    let mut a = args.clone();
    a["sql"] = json!(sql);
    a["reason"] = json!(reason);
    a
}

/// Sets Activity entry `ix`'s outcome ("3 found").
pub(super) fn outcome(tab: &Entity<TerminalTab>, ix: usize, text: String, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let connection = tab.read(cx).connection();
        AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, ix, |e| e.outcome = Some(text), cx));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// describe: a NULL default is JSON null, no default leaves the key out.
    #[test]
    fn a_null_default_is_json_null() {
        assert_eq!(default_json(None), None);
        assert_eq!(default_json(Some("NULL")), Some(Value::Null));
        assert_eq!(default_json(Some("NULL::character varying")), Some(Value::Null));
        assert_eq!(default_json(Some("0")), Some(json!("0")));
    }

    /// P0: a PL/SQL block ends with its / line, never "/;" (which ran
    /// nothing and skipped the dry run); ROLLBACK follows on its own line.
    /// SAFETY: dry_run never runs procedural code (its dry run is a real
    /// run); it says to call run, which asks the user.
    #[test]
    fn dry_run_refuses_procedural_code() {
        let e = procedural_refusal("BEGIN\n  UPDATE orders SET note = 'x' WHERE id = 1;\n  COMMIT;\nEND;\n/", Engine::Oracle).expect("refused");
        assert_eq!(e.code, Code::NeedsUser);
        assert!(e.message.starts_with("A PL/SQL block can't be dry-run"), "{}", e.message);
        assert!(e.hint.as_deref().is_some_and(|h| h.contains("call run")));
        assert!(procedural_refusal("DO $$ BEGIN PERFORM 1; END $$", Engine::Postgres).is_some());
        assert!(procedural_refusal("CALL archive_orders(2024)", Engine::MySql).is_some());
        assert!(procedural_refusal("UPDATE orders SET note = 'x' WHERE id = 1", Engine::Oracle).is_none());
    }

    #[test]
    fn a_plsql_dry_run_keeps_its_slash_and_rolls_back() {
        let block = "BEGIN\n  UPDATE orders SET note = 'x' WHERE id = 1;\nEND;\n/";
        let (input, added) = dry_run_input(Engine::Oracle, block, false);
        assert!(input.ends_with("END;\n/\nROLLBACK;"), "{input}");
        assert!(!input.contains("/;"), "{input}");
        assert_eq!(added, vec!["ROLLBACK;".to_string()]);
        // As approval passes it: the agent's text with a trailing ; trimmed.
        let body = format!("{block}\n").trim().trim_end_matches(';').trim().to_string();
        assert!(dry_run_input(Engine::Oracle, &body, false).0.ends_with("END;\n/\nROLLBACK;"));
        assert_eq!(terminated("UPDATE t SET a = 1"), "UPDATE t SET a = 1;");
        assert_eq!(terminated("UPDATE t SET a = 1;  "), "UPDATE t SET a = 1;");
        assert_eq!(terminated("BEGIN NULL; END;\n  /  "), "BEGIN NULL; END;\n  /");
        let (pg, _) = dry_run_input(Engine::Postgres, "UPDATE t SET a = 1 WHERE id = 2", false);
        assert!(pg.starts_with("BEGIN;") && pg.ends_with("UPDATE t SET a = 1 WHERE id = 2;\nROLLBACK;"), "{pg}");
        // Live QA (13 Dec): no preview SELECT is added before the write.
        assert_eq!(pg, "BEGIN;\nUPDATE t SET a = 1 WHERE id = 2;\nROLLBACK;");
        let (in_txn, added) = dry_run_input(Engine::Postgres, "DELETE FROM t WHERE id = 2", true);
        assert!(!in_txn.contains("SELECT"), "{in_txn}");
        assert!(added.iter().all(|l| !l.starts_with("SELECT")), "{added:?}");
    }

    /// 14e: inside an open transaction, a dry run refuses what a savepoint
    /// can't undo, with transaction_open.
    #[test]
    fn a_dry_run_in_a_transaction_refuses_what_ends_it() {
        let refused = [
            ("CREATE TABLE t (id int)", Engine::Oracle, "commits it on Oracle"),
            ("ALTER TABLE orders ADD note varchar(20)", Engine::MySql, "commits it on MySQL"),
            ("COMMIT", Engine::Postgres, "starts, ends or marks a transaction"),
            ("ROLLBACK", Engine::Oracle, ""),
            ("START TRANSACTION", Engine::MySql, ""),
            ("VACUUM orders", Engine::Postgres, "can't run inside a transaction on PostgreSQL"),
        ];
        for (sql, engine, why) in refused {
            let e = in_transaction_refusal(sql, engine).unwrap_or_else(|| panic!("{sql} on {engine:?} is refused"));
            assert_eq!(e.code, Code::TransactionOpen, "{sql}");
            assert!(e.message.contains(why), "{sql}: {}", e.message);
            assert!(e.hint.as_deref().is_some_and(|h| h.contains("wait_transaction")), "{sql}");
            // check says it has no dry run: the hint never says dry_run it.
            let hint = e.hint.as_deref().unwrap();
            assert!(hint.contains("then run it (it can't be dry-run") && !hint.contains("dry_run it"), "{sql}: {hint}");
        }
        for (sql, engine) in [
            ("UPDATE orders SET status = 'x' WHERE id = 1", Engine::Postgres),
            ("CREATE TABLE t (id int)", Engine::Postgres),
            ("DELETE FROM orders WHERE id = 1", Engine::Oracle),
            ("INSERT INTO orders (id) VALUES (1)", Engine::MySql),
        ] {
            assert!(in_transaction_refusal(sql, engine).is_none(), "{sql} on {engine:?} runs under the savepoint");
        }
    }

    #[test]
    fn explain_and_dry_run_need_one_statement() {
        for args in [json!({}), json!({ "sql": "  " }), json!({ "sql": " ; " })] {
            let e = statement(&args).unwrap_err();
            assert_eq!((e.code, e.hint.as_deref()), (Code::BadArgs, Some("argument: sql")), "{args}");
        }
        assert_eq!(statement(&json!({ "sql": "select 1;" })).unwrap(), "select 1");
        assert_eq!(not_connected().code, Code::Disconnected);
        assert_eq!(catalog_error("permission denied for schema x").code, Code::DbError);
    }
}
