//! What the agent learns about a database before it changes anything
//! (phase 9b, docs/PHASE9.md): `describe` and `search_objects` read the
//! catalog the sidebar and palette read; `explain` and `dry_run` run in the
//! agent's terminal, so the user sees them like any other run. Each is a
//! step on the Agent page.

use std::sync::Arc;

use gpui_kit::{AsyncApp, Entity};
use jnana_connections::ConnectionRegistry;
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
async fn objects(tab: &Entity<TerminalTab>, cx: &mut AsyncApp) -> Result<Arc<Vec<DbObject>>, AgentError> {
    let connection = cx.update(|cx| tab.read(cx).connection());
    let source = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).metadata(connection)).ok_or_else(not_connected)?;
    source.list_objects(MetaRequest::now(None)).await.map_err(catalog_error)
}

/// The terminal's connection has no live catalog.
fn not_connected() -> AgentError {
    err(Code::Disconnected, "the connection isn't connected")
}

/// The server refused a catalog read: `db_error`, in the server's words.
fn catalog_error(e: impl std::fmt::Display) -> AgentError {
    err(Code::DbError, e.to_string())
}

/// `schema.name` or `name` (case-insensitive), among `objects`.
fn find<'a>(objects: &'a [DbObject], name: &str) -> Option<&'a DbObject> {
    let (schema, name) = match name.rsplit_once('.') {
        Some((s, n)) => (Some(s.trim_matches('"')), n.trim_matches('"')),
        None => (None, name.trim_matches('"')),
    };
    objects.iter().find(|o| o.name.eq_ignore_ascii_case(name) && schema.is_none_or(|s| o.schema.eq_ignore_ascii_case(s)))
}

fn kind_word(kind: ObjectKind) -> &'static str {
    kind.label()
}

/// Columns, keys, indexes and constraints of one table or view.
async fn describe(client: ClientId, args: &Value, cx: &mut AsyncApp) -> Res {
    let name = str_arg(args, "object").ok_or_else(|| bad_args("object", "\"object\" is required: a table or view, as name or schema.name"))?.to_string();
    let tab = cx.update(|cx| own_terminal(client, args, cx))?;
    let all = objects(&tab, cx).await?;
    let object = find(&all, &name).cloned().ok_or_else(|| bad_args("object", format!("no table or view {name}; search_objects finds names")))?;
    let connection = cx.update(|cx| tab.read(cx).connection());
    let source = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).metadata(connection)).ok_or_else(not_connected)?;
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
    let title = format!("Described {}.{}", object.schema, object.name);
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let (step, ix) = begin_step(&tab, RunBy::Agent, &title, &reason, AgentState::Idle, cx);
    outcome(&tab, ix, format!("{} columns", d.columns.len()), cx);
    Ok(json!({
        "step": step,
        "schema": d.schema,
        "name": d.name,
        "kind": kind_word(d.kind),
        "row_estimate": d.row_estimate,
        "size_bytes": d.size_bytes,
        "columns": d.columns.iter().map(|c| json!({
            "name": c.name, "type": c.data_type, "nullable": c.nullable, "primary_key": c.primary_key, "default": c.default,
        })).collect::<Vec<_>>(),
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
    let sql = statement(args)?;
    let name = super::names::require_one(args)?;
    let tab = cx.update(|cx| own_terminal(client, args, cx))?;
    let input = match cx.update(|cx| tab.read(cx).engine()) {
        Engine::Oracle => format!("EXPLAIN PLAN FOR {sql};\nSELECT plan_table_output FROM TABLE(DBMS_XPLAN.DISPLAY());"),
        _ => format!("EXPLAIN {sql};"),
    };
    let reason = str_arg(args, "reason").map(str::to_string).unwrap_or_else(|| "The plan, before running it".into());
    let mut a = with(args, &input, &reason);
    // The plan is the query's: its name, the statement under it.
    a["_names"] = json!([name]);
    a["_sql"] = json!(sql);
    a["_tag"] = json!("explain");
    super::tools::run_input(client, &a, t, cx).await
}

/// The statement inside a transaction that is rolled back: what it would
/// change, with nothing changed. Needs read and write access; never while
/// the terminal has a transaction open.
async fn dry_run(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let sql = statement(args)?;
    let name = super::names::require_one(args)?;
    let tab = cx.update(|cx| own_terminal(client, args, cx))?;
    let (engine, open, read_only) = cx.update(|cx| {
        let t = tab.read(cx);
        (t.engine(), t.txn(cx).is_some(), t.agent().is_some_and(|a| a.read_only))
    });
    if read_only {
        return Err(err(Code::ReadOnly, "your access here is read only, so even a dry run's write is refused; use explain, or ask_to_run so the user runs it"));
    }
    if open {
        return Err(err(Code::TransactionOpen, "the terminal has a transaction open; a dry run would end it. Wait until it is committed or rolled back"));
    }
    let (input, added) = dry_run_input(engine, &sql);
    let reason = str_arg(args, "reason").map(|r| format!("Dry run, rolled back: {r}")).unwrap_or_else(|| "Dry run, rolled back".into());
    let mut a = with(args, &input, &reason);
    // Activity names the statement, not the BEGIN around it.
    a["_title"] = json!(format!("Dry run: {sql}"));
    a["_dry_run"] = json!(true);
    a["_names"] = json!([name]);
    a["_sql"] = json!(sql);
    a["_added"] = json!(added);
    super::tools::run_input(client, &a, t, cx).await
}

/// `sql` inside a transaction that is rolled back, after the SELECT of the
/// rows it changes when it is a single-table UPDATE or DELETE (phase 10):
/// the input, and the lines Jnana added (drawn faint, "added by Jnana").
pub(super) fn dry_run_input(engine: Engine, sql: &str) -> (String, Vec<String>) {
    let begin = match engine {
        Engine::Oracle => None,
        Engine::MySql => Some("START TRANSACTION;".to_string()),
        _ => Some("BEGIN;".to_string()),
    };
    let preview = jnana_db::preview::write_preview(sql, engine).map(|p| format!("{};", p.select));
    let rollback = "ROLLBACK;".to_string();
    let added: Vec<String> = begin.iter().chain(preview.iter()).chain(std::iter::once(&rollback)).cloned().collect();
    let mut lines: Vec<String> = begin.into_iter().chain(preview).collect();
    lines.push(format!("{sql};"));
    lines.push(rollback);
    (lines.join("\n"), added)
}

/// The schemas `tools/list` gives, after phase 8's and the collab tools.
pub fn tool_list() -> Vec<Value> {
    let terminal = json!({
        "type": ["integer", "string"],
        "description": "One of your terminals (id or title); its connection is the one looked at. Default: the latest you opened.",
    });
    let reason = json!({ "type": "string", "description": "One sentence the user reads in Activity." });
    vec![
        json!({
            "name": "describe",
            "description": "Columns (type, nullable, primary key, default), indexes and constraints (keys, foreign keys with what they reference) of one table or view, from the connection's catalog. Fast; no SQL is run in your terminal.",
            "inputSchema": { "type": "object", "properties": {
                "object": { "type": "string", "description": "name or schema.name" }, "terminal": terminal, "reason": reason,
            }, "required": ["object"] },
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
            "description": "The plan of one statement, run as EXPLAIN in your terminal (on Oracle EXPLAIN PLAN, then DBMS_XPLAN), so the user sees it. Nothing is executed. name (required) is the statement's name, as for run. Returns the block like run.",
            "inputSchema": { "type": "object", "properties": {
                "sql": { "type": "string" }, "name": super::names::schema(), "terminal": terminal, "reason": reason,
            }, "required": ["sql", "name"] },
        }),
        json!({
            "name": "dry_run",
            "description": "Runs one write inside a transaction and rolls it back, in your terminal: the user sees what it would change (rows affected, RETURNING output), and nothing changes. name (required) is the write's name, as for run; the real run takes the same name. Needs read and write access; refused while the terminal has a transaction open. Returns the block like run.",
            "inputSchema": { "type": "object", "properties": {
                "sql": { "type": "string" }, "name": super::names::schema(), "terminal": terminal, "reason": reason,
            }, "required": ["sql", "name"] },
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
fn outcome(tab: &Entity<TerminalTab>, ix: usize, text: String, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let connection = tab.read(cx).connection();
        AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, ix, |e| e.outcome = Some(text), cx));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
