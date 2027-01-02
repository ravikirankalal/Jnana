//! What the agent learns about a database before it changes anything
//! (phase 9b, docs/PHASE9.md): `describe` and `search_objects` read the
//! catalog the sidebar and palette read; `explain` runs in the agent's
//! terminal, so the user sees it like any other run. Each is a step on the
//! Agent page.
//!
//! Not here: running a write or its approval (`tools`, `approval`); what a
//! statement needs (`check_tools`).

use gpui_kit::{App, AsyncApp, Entity};
use jnana_connections::{ConnectionRegistry, MetaSource};
use jnana_db::{DbObject, DetailsPart, Engine, MetaRequest, ObjectKind, TableDetails};
use jnana_terminal::{RunBy, TerminalTab};
use serde_json::{Value, json};
use uuid::Uuid;

use super::collab_tools::begin_step;
use super::errors::{AgentError, Code, bad_args, err};
use super::tools::{Res, own_terminal, str_arg};
use super::{ClientId, Hub, Target};
use crate::agent_steps::{AgentState, AgentSteps, Entry, Told};

/// Matches `search_objects` returns at most.
const MAX_MATCHES: usize = 50;

pub const TOOLS: [&str; 3] = ["describe", "search_objects", "explain"];

pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    Some(match tool {
        "describe" => describe(client, args, t, cx).await,
        "search_objects" => search_objects(client, args, t, cx).await,
        "explain" => explain(client, args, t, cx).await,
        _ => return None,
    })
}

/// The connection a catalog read is of, and the agent's terminal its step
/// shows in. No terminal is needed: the read is the connection's catalog, as
/// the app holds it. `connection`, else the terminal's, else the one a `run`
/// would open a terminal on.
pub(super) fn catalog_target(client: ClientId, args: &Value, cx: &mut App) -> Result<(Uuid, Option<Entity<TerminalTab>>), AgentError> {
    if let Some(named) = str_arg(args, "connection") {
        let id = super::tools::resolve_connection(named, cx)?.0.id;
        return Ok((id, Hub::global(cx).read(cx).terminals(client).into_iter().rev().find(|t| t.read(cx).connection() == id)));
    }
    if args.get("terminal").is_some_and(|v| !v.is_null()) || !Hub::global(cx).read(cx).terminals(client).is_empty() {
        let tab = own_terminal(client, args, cx)?;
        return Ok((tab.read(cx).connection(), Some(tab)));
    }
    Ok((super::tab_return::default_connection(client, cx)?, None))
}

/// A catalog read that answered: `out` names the connection it was of and
/// the step the user sees it as, in the agent's terminal where it has one
/// there, else a step of its own on the connection. No read goes unseen.
#[allow(clippy::too_many_arguments)]
pub(super) fn say_read(client: ClientId, connection: Uuid, tab: Option<&Entity<TerminalTab>>, title: &str, found: String, args: &Value, out: &mut Value, t: &Target, cx: &mut AsyncApp) -> Result<(), AgentError> {
    out["connection"] = json!(cx.update(|cx| ConnectionRegistry::global(cx).read(cx).profile(connection).map(super::tools::agent_name)));
    let (step, _) = read_step(client, connection, tab, title, found, args, t, cx)?;
    out["step"] = json!(step);
    Ok(())
}

/// A catalog read's `result`: one that failed has its line too, as a failed
/// step's, in the words its answer gives. (One that answered has its line
/// from [`say_read`].)
#[allow(clippy::too_many_arguments)]
pub(super) fn seen_failing<T>(client: ClientId, connection: Uuid, tab: Option<&Entity<TerminalTab>>, title: &str, result: Result<T, AgentError>, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<T, AgentError> {
    let error = match result {
        Ok(read) => return Ok(read),
        Err(error) => error,
    };
    let (_, ix) = read_step(client, connection, tab, title, "failed".into(), args, t, cx)?;
    let told = Told { sub: error.message.clone(), answer: error.to_json().to_string(), at: chrono::Local::now(), failed: true };
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.set_told(connection, ix, told, cx)));
    Err(error)
}

/// The step of a catalog read: its number and its entry.
#[allow(clippy::too_many_arguments)]
fn read_step(client: ClientId, connection: Uuid, tab: Option<&Entity<TerminalTab>>, title: &str, outcome_said: String, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<(u32, usize), AgentError> {
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    Ok(match tab {
        Some(tab) => {
            super::tools::show_tab(tab, t, cx)?;
            let (step, ix) = begin_step(tab, RunBy::Agent, title, &reason, AgentState::Idle, cx);
            outcome(tab, ix, outcome_said, cx);
            (step, ix)
        }
        None => cx.update(|cx| {
            let hub = Hub::global(cx).read(cx);
            let (agent, label) = (hub.client_name(client).unwrap_or_else(|| "Agent".into()), hub.agent_label(client));
            // Another agent's connection stays its: one that only read the
            // schema has its row, under its own name, and no more.
            let held = hub.holder(Some(client), connection).is_some_and(|(_, _, mine)| !mine);
            let (step, ix) = AgentSteps::global(cx).update(cx, |s, cx| {
                if !held {
                    s.set_agent(connection, &agent, cx);
                    s.arrive(connection, cx);
                }
                let step = s.next_step(connection);
                let entry = Entry { step: Some(step), by: RunBy::Agent, actor: Some(agent.clone()), agent_name: label, title: title.to_string(), reason: reason.clone(), outcome: Some(outcome_said), ..Entry::default() };
                (step, s.push(connection, entry, cx))
            });
            super::record::claim(args, connection, ix, cx);
            (step, ix)
        }),
    })
}

/// The catalog of `connection`.
pub(super) fn source_of(connection: Uuid, cx: &mut AsyncApp) -> Result<MetaSource, AgentError> {
    cx.update(|cx| ConnectionRegistry::global(cx).read(cx).metadata(connection)).ok_or_else(not_connected)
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
async fn describe(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let names = describe_names(args)?;
    let (connection, tab) = cx.update(|cx| catalog_target(client, args, cx))?;
    let one = args.get("objects").is_none_or(Value::is_null);
    let read = async {
        let source = source_of(connection, cx)?;
        let all = source.list_objects(MetaRequest::now(None)).await.map_err(catalog_error)?;
        let single = if one { Some(describe_one(&source, &all, &names[0]).await?) } else { None };
        Ok::<_, AgentError>((source, all, single))
    }
    .await;
    let (source, all, single) = seen_failing(client, connection, tab.as_ref(), &format!("Describe {}", names.join(", ")), read, args, t, cx)?;
    if let Some(mut out) = single {
        let title = format!("Described {}.{}", out["schema"].as_str().unwrap_or(""), out["name"].as_str().unwrap_or(""));
        let found = format!("{} columns", out["columns"].as_array().map_or(0, Vec::len));
        say_read(client, connection, tab.as_ref(), &title, found, args, &mut out, t, cx)?;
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
    let mut out = json!({ "objects": found });
    let said = if missing == 0 { format!("{} described", names.len()) } else { format!("{} described, {missing} not found", names.len() - missing) };
    say_read(client, connection, tab.as_ref(), &format!("Described {} objects", names.len()), said, args, &mut out, t, cx)?;
    Ok(out)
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
            // The server computes it: no insert or update may set it.
            if c.generated {
                col["generated"] = json!(true);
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
async fn search_objects(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let query = args.get("query").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let (connection, tab) = cx.update(|cx| catalog_target(client, args, cx))?;
    let read = async { source_of(connection, cx)?.list_objects(MetaRequest::now(None)).await.map_err(catalog_error) }.await;
    let wanted = if query.is_empty() { "List tables and views".to_string() } else { format!("Search for “{query}”") };
    let all = seen_failing(client, connection, tab.as_ref(), &wanted, read, args, t, cx)?;
    let hits: Vec<&DbObject> = all
        .iter()
        .filter(|o| {
            let full = format!("{}.{}", o.schema, o.name).to_lowercase();
            words.iter().all(|w| full.contains(w))
        })
        .collect();
    let title = if query.is_empty() { "Listed tables and views".to_string() } else { format!("Searched for “{query}”") };
    let mut out = json!({
        "found": hits.len(),
        "objects": hits.iter().take(MAX_MATCHES).map(|o| json!({
            "schema": o.schema, "name": o.name, "kind": kind_word(o.kind), "row_estimate": o.row_estimate,
        })).collect::<Vec<_>>(),
        "truncated": hits.len() > MAX_MATCHES,
    });
    say_read(client, connection, tab.as_ref(), &title, format!("{} found", hits.len()), args, &mut out, t, cx)?;
    Ok(out)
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
    let tab = cx.update(|cx| super::tools::terminal_on(client, args, cx))?;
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
    let reason = str_arg(args, "reason").map(str::to_string).unwrap_or_else(|| crate::agent_log::EXPLAIN_REASON.into());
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

/// The agent's `sql` ended so what follows it is a statement of its own:
/// kept as it is after a PL/SQL block's `/` line (a `;` there would make
/// `/;`, which runs nothing) or a `;`, else with `;` added.
pub(super) fn terminated(sql: &str) -> String {
    let s = sql.trim_end();
    let slash = s.lines().last().is_some_and(|l| l.trim() == "/");
    if slash || s.ends_with(';') { s.to_string() } else { format!("{s};") }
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
                "connection": { "type": "string", "description": "Name or id; default: your terminal's, else the only connection you work on or that is connected. No terminal is needed." },
                "terminal": terminal, "reason": reason,
            } },
        }),
        json!({
            "name": "search_objects",
            "description": "Tables and views whose schema.name has every word of query (case-insensitive), with kind and row estimate; without query (or an empty one), all of them. At most 50, with truncated when there are more. From the connection's catalog: no terminal is needed.",
            "inputSchema": { "type": "object", "properties": {
                "query": { "type": "string", "description": "Words of a table or view name. Leave it out to list everything." }, "terminal": terminal, "reason": reason,
                "connection": { "type": "string", "description": "Name or id; default: your terminal's, else the only connection you work on or that is connected." },
            } },
        }),
        json!({
            "name": "explain",
            "description": "The plan of one statement, run as EXPLAIN in your terminal, opened when you have none (on Oracle EXPLAIN PLAN, then DBMS_XPLAN), so the user sees it. Nothing is executed. name is the statement's name, as for run (optional: Jnana names it when you leave it out; the answer says named_by). Returns the block like run.",
            "inputSchema": { "type": "object", "properties": {
                "sql": { "type": "string" }, "name": super::names::schema(), "terminal": terminal, "reason": reason,
                "connection": { "type": "string", "description": "Instead of terminal: your terminal on this connection." },
                "file": { "type": ["integer", "string"], "description": "Instead of sql: a file tab (handle f1, id, path or title); with statement, plans that statement of it." },
                "statement": { "type": "integer", "description": "With file: which statement (1-based)." },
            } },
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

    /// A PL/SQL block ends with its / line, never "/;" (which ran nothing).
    #[test]
    fn a_plsql_block_keeps_its_slash() {
        assert_eq!(terminated("UPDATE t SET a = 1"), "UPDATE t SET a = 1;");
        assert_eq!(terminated("UPDATE t SET a = 1;  "), "UPDATE t SET a = 1;");
        assert_eq!(terminated("BEGIN NULL; END;\n  /  "), "BEGIN NULL; END;\n  /");
    }

    #[test]
    fn explain_needs_one_statement() {
        for args in [json!({}), json!({ "sql": "  " }), json!({ "sql": " ; " })] {
            let e = statement(&args).unwrap_err();
            assert_eq!((e.code, e.hint.as_deref()), (Code::BadArgs, Some("argument: sql")), "{args}");
        }
        assert_eq!(statement(&json!({ "sql": "select 1;" })).unwrap(), "select 1");
        assert_eq!(not_connected().code, Code::Disconnected);
        assert_eq!(catalog_error("permission denied for schema x").code, Code::DbError);
    }
}
