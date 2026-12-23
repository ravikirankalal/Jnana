//! The agent in a table tab (phase 9c, docs/PHASE9.md, board "The agent in
//! a table tab"): it filters, sorts and limits with the tab's own table
//! query, reads and marks rows with a note, and edits cells in edit mode.
//! Its edits wait unsaved, like the user's; `table_review` opens Review and
//! the user applies them. Each is a step, in front, with the agent's strip.

use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use super::access::AgentAccess;
use jnana_query::{AgentEdits, AgentFilter, QueryTab, RowRef, filter_op};
use serde_json::{Value, json};

use super::errors::{AgentError, Code, bad_args, busy, err, tab_refusal, window_gone};
use super::file_tools::{begin_step, finish, name_of, readable_file, show};
use super::tools::{Res, sleep, str_arg};
use super::{ClientId, Hub, Target};
use crate::agent_steps::AgentState;

pub const TOOLS: [&str; 5] = ["table_query", "table_read", "table_mark", "table_edit", "table_review"];

/// Rows the tools return by default.
const ROWS: usize = 50;
/// How long `table_query` waits for the rows.
const QUERY_WAIT: Duration = Duration::from_secs(30);
const STRIP: &str = "is working in this table. You can filter, sort and edit too.";

pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    let result = match tool {
        "table_query" => table_query(client, args, t, cx).await,
        "table_read" => table_read(client, args, t, cx).await,
        "table_mark" => table_mark(client, args, t, cx).await,
        "table_edit" => table_edit(client, args, t, cx).await,
        "table_review" => table_review(client, args, t, cx).await,
        _ => return None,
    };
    // With no run of it on its way, the tab's next query is the user's.
    if let Ok(tab) = readable_file(client, args, t, cx) {
        cx.update(|cx| tab.update(cx, |t, _| t.end_agent_table_run()));
    }
    Some(result)
}

/// What to do when the table tab isn't there: the agent opens one itself.
const NO_TABLE_TAB: &str = "open it with open_table { table, connection }; list_tabs shows the open ones with kind table";

/// Who the table queries of a call are for, and why.
pub(super) fn run_note(client: ClientId, args: &Value, cx: &gpui_kit::App) -> Option<jnana_db::AgentNote> {
    let hub = Hub::try_global(cx)?;
    let name = hub.read(cx).client_name(client)?;
    Some(jnana_db::AgentNote {
        name: name.as_str().into(),
        reason: str_arg(args, "reason").filter(|r| !r.is_empty()).map(Into::into),
        agent_name: hub.read(cx).agent_label(client).map(|l| l.as_str().into()),
        code: super::code::step_ref_of(args, cx),
    })
}

/// A table tab the agent may use (one the user has open, or one it
/// opened), in front and counted as the agent's.
fn table_tab(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Entity<QueryTab>, AgentError> {
    let tab = table_tab_to_read(client, args, t, cx)?;
    cx.update(|cx| super::claim_file(client, &tab, cx))?;
    Ok(tab)
}

/// A table tab to read or query, in front: reading never takes it from
/// the user (list_tabs keeps opened_by the user); only marking and editing
/// do. Its connection must not be another agent's (connection_busy).
fn table_tab_to_read(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Entity<QueryTab>, AgentError> {
    if args.get("file").is_none_or(Value::is_null) {
        return Err(bad_args("file", "\"file\" is required: the table tab's id or title (see list_tabs)"));
    }
    let tab = readable_file(client, args, t, cx).map_err(|e| e.hint(NO_TABLE_TAB))?;
    if !cx.update(|cx| tab.read(cx).is_table_tab()) {
        return Err(bad_args("file", "that tab isn't a table tab (list_tabs: kind table); use open_file for a query tab").hint(NO_TABLE_TAB));
    }
    // A table query this call causes (shown, connected, reloaded) is the
    // agent's in Activity.
    cx.update(|cx| {
        if let Some(note) = run_note(client, args, cx) {
            tab.update(cx, |t, _| t.set_agent_table_run(note));
        }
    });
    // Its Review is open (the call only waits), or the user is typing in a
    // cell: nothing moves in front of them.
    let busy_with_user = cx.update(|cx| {
        let c = tab.read(cx).results_controls().read(cx);
        c.agent_reviewing() || c.agent_user_typing(cx)
    });
    if !busy_with_user {
        show(&tab, t, cx)?;
    }
    if let Some(connection) = cx.update(|cx| tab.read(cx).connection(cx)) {
        cx.update(|cx| super::check_hold(client, connection, cx))?;
    }
    Ok(tab)
}

/// Waits for the tab's run, once it has started (or didn't within 800 ms).
/// A run waiting for its connection counts as started.
async fn wait_run(tab: &Entity<QueryTab>, cx: &mut AsyncApp) {
    let begun = Instant::now();
    let mut started = false;
    loop {
        sleep(cx, Duration::from_millis(50)).await;
        let running = cx.update(|cx| {
            let tab = tab.read(cx);
            tab.is_running() || tab.is_waiting_for_connection()
        });
        started |= running;
        if (started && !running) || (!started && begun.elapsed() > Duration::from_millis(800)) || begun.elapsed() > QUERY_WAIT {
            break;
        }
    }
}

/// The not_connected answer when the tab's rows aren't loaded and can't be
/// without the user, or while its connection is lost or connecting. A tab
/// waiting to be connected is connected first: the agent's call asks.
async fn cannot_load(client: ClientId, args: &Value, tab: &Entity<QueryTab>, cx: &mut AsyncApp) -> Option<Res> {
    if !cx.update(|cx| tab.read(cx).results_controls().read(cx).agent_ready())
        && let Some(e) = super::reconnect::connect_tab(client, tab, str_arg(args, "reason").unwrap_or(""), cx).await
    {
        return Some(Err(e));
    }
    cx.update(|cx| {
        if tab.read(cx).results_controls().read(cx).agent_ready() {
            return None;
        }
        super::session_state::tab_not_connected(tab, json!([{ "read": "the table's rows", "why": "not connected: nothing was sent" }]), cx).map(Ok)
    })
}

/// The table's own rows on show (not the user's statement's): runs the
/// table query when they aren't, then waits for the edit check.
async fn ensure_rows(tab: &Entity<QueryTab>, t: &Target, cx: &mut AsyncApp) -> Result<(), AgentError> {
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    if !cx.update(|cx| controls.read(cx).agent_ready()) {
        cx.update_window(t.window, |_, window, cx| controls.update(cx, |c, cx| c.agent_show_table(window, cx))).map_err(window_gone)?;
        wait_run(tab, cx).await;
    }
    let begun = Instant::now();
    while cx.update(|cx| controls.read(cx).agent_edit_check_pending()) && begun.elapsed() < Duration::from_secs(5) {
        sleep(cx, Duration::from_millis(50)).await;
    }
    if cx.update(|cx| controls.read(cx).agent_ready()) { Ok(()) } else { Err(err(Code::Timeout, "the table's rows didn't load; try again")) }
}

/// The rows on show from `offset`, at most `max`: what was returned, what
/// the tab shows, whether more are in the tab (read them with offset) and
/// whether the server may have more (the limit was reached).
fn rows_json(client: ClientId, tab: &Entity<QueryTab>, offset: usize, max: usize, cx: &mut AsyncApp) -> Value {
    cx.update(|cx| {
        let me = Hub::global(cx).read(cx).agent_label(client);
        let controls = tab.read(cx).results_controls().clone();
        let c = controls.read(cx);
        match c.agent_rows(offset.saturating_add(max), cx) {
            None => json!({ "rows": [], "returned": 0, "shown": 0 }),
            Some(r) => {
                // The rows hold the new values of unsaved edits; `pending`
                // marks those rows.
                let rows: Vec<Vec<Option<String>>> = r.rows.into_iter().skip(offset).collect();
                let pending_rows: Vec<bool> = r.pending.into_iter().skip(offset).collect();
                let mut out = json!({
                    "sql": c.table_sql(),
                    "columns": r.columns,
                    "types": r.types,
                    "keys": r.keys,
                    "not_null": r.not_null,
                    "offset": offset,
                    "rows": rows,
                    "pending": pending_rows,
                    "empty": r.empty,
                    "unsaved_changes": c.agent_pending(cx),
                    "pending_changes": pending_json(&c.agent_pending_changes(cx), me.as_deref()),
                    "last_review": c.agent_last_review().map(|r| review_json(&r)),
                });
                page(&mut out, offset, r.shown, r.truncated, c.query().limit);
                if let Some(after) = c.agent_after_save(cx) {
                    add_after_save(&mut out, &after);
                }
                // Said only when so: the rows here are not all the query's.
                if r.still_loading {
                    out["still_loading"] = json!(true);
                }
                if r.stopped_early {
                    out["stopped_early"] = json!(true);
                }
                out
            }
        }
    })
}

/// Unsaved changes as the agent `me` reads them: kind, row (a shown row's
/// number, or new1…), column, old → new, and whose: you, user, or another
/// agent's name.
fn pending_json(changes: &[jnana_query::PendingChange], me: Option<&str>) -> Value {
    json!(changes
        .iter()
        .map(|p| json!({
            "kind": match p.kind {
                jnana_query::PendingKind::Update => "update",
                jnana_query::PendingKind::Delete => "delete",
                jnana_query::PendingKind::Insert => "insert",
            },
            "row": match p.new_row {
                Some(id) => json!(format!("new{id}")),
                None => json!(p.row),
            },
            "column": p.column,
            "old": p.old,
            "new": p.new,
            "by": match p.by.as_deref() {
                None => "user",
                Some(by) if Some(by) == me => "you",
                Some(by) => by,
            },
        }))
        .collect::<Vec<_>>())
}

/// A Review's end in one word.
fn outcome_word(r: &jnana_query::ReviewOutcome) -> &'static str {
    match r.outcome {
        jnana_query::ReviewResult::Applied => "applied",
        jnana_query::ReviewResult::Discarded => "discarded",
        jnana_query::ReviewResult::Cancelled => "cancelled",
        jnana_query::ReviewResult::ApplyFailed if r.failure.as_ref().is_some_and(|f| f.unknown) => "apply_unknown",
        jnana_query::ReviewResult::ApplyFailed => "apply_failed",
    }
}

/// How the user's last Review ended, when (IST), the rows written, and the
/// failed Apply still standing. `committed` is null while that can't be told.
fn review_json(r: &jnana_query::ReviewOutcome) -> Value {
    // Apply runs the changes in one transaction and records `applied` only
    // once its COMMIT succeeded.
    let unknown = r.failure.as_ref().is_some_and(|f| f.unknown);
    let mut out = json!({
        "committed": if unknown { Value::Null } else { json!(r.outcome == jnana_query::ReviewResult::Applied) },
        "outcome": outcome_word(r),
        "at": r.at.format("%H:%M:%S").to_string(),
        "rows_written": r.rows_written,
    });
    if let Some(f) = &r.failure {
        out["apply_error"] = json!(f.error);
        out["outcome_unknown"] = json!(f.unknown);
    }
    out
}

/// What the grid holds after an Apply: `after_save`, and `rows_match_sql`
/// false when the rows on show are not what `sql` would return now.
fn add_after_save(out: &mut Value, after: &jnana_query::AfterSave) {
    let mut v = serde_json::Map::new();
    if let Some(message) = &after.message {
        v.insert("message".into(), json!(message));
        out["rows_match_sql"] = json!(false);
    }
    for (key, rows) in [
        ("no_longer_match", &after.no_longer_match),
        ("may_be_out_of_order", &after.may_be_out_of_order),
        ("not_found", &after.not_found),
        ("shows_typed_values", &after.shows_typed),
        ("cannot_edit", &after.cannot_edit),
        ("deleted_rows", &after.deleted),
    ] {
        if !rows.is_empty() {
            v.insert(key.into(), json!(rows));
        }
    }
    // Deleted rows leave on Apply, so later rows moved up: said, with the
    // numbers the deleted ones had.
    if !after.deleted.is_empty() {
        v.insert("rows_moved".into(), json!(true));
    }
    if !after.added.is_empty() {
        let added: Vec<Value> = after
            .added
            .iter()
            .map(|a| {
                let key = a.key.as_ref().map(|k| Value::Object(k.iter().map(|(c, v)| (c.clone(), json!(v))).collect()));
                json!({ "was": format!("new{}", a.new_row), "row": a.row, "key": key })
            })
            .collect();
        v.insert("new_rows".into(), json!(added));
    }
    if !v.is_empty() {
        out["after_save"] = Value::Object(v);
    }
}

/// The paging fields of a rows answer: `returned` (rows in it), `shown`
/// (rows the tab shows), `more_in_tab` and the `next_offset` to read them,
/// and `more_on_server` (the tab knows the server likely has more: raise or
/// drop the limit), `limit_reached` when that is the table query's limit.
fn page(out: &mut Value, offset: usize, shown: usize, cut: bool, limit: Option<usize>) {
    let returned = out["rows"].as_array().map_or(0, Vec::len);
    let more_in_tab = offset + returned < shown;
    let limit_reached = cut && limit.is_some_and(|l| shown >= l);
    out["returned"] = json!(returned);
    out["shown"] = json!(shown);
    out["more_in_tab"] = json!(more_in_tab);
    if more_in_tab {
        out["next_offset"] = json!(offset + returned);
    }
    out["limit"] = json!(limit);
    out["limit_reached"] = json!(limit_reached);
    out["more_on_server"] = json!(cut);
}

/// `table_query` refuses while edits wait unsaved: re-running the query
/// would drop them.
fn unsaved_refusal(pending: usize) -> Option<AgentError> {
    (pending > 0).then(|| {
        err(Code::UnsavedChanges, format!("{pending} unsaved {} in this table would be lost by re-running its query", if pending == 1 { "change waits" } else { "changes wait" }))
            .hint("ask the user to apply or discard them in Review (table_review opens it), then query again")
    })
}

fn filters_arg(args: &Value) -> Result<Option<(Vec<AgentFilter>, bool)>, AgentError> {
    let Some(list) = args.get("filters") else { return Ok(None) };
    let list = list.as_array().ok_or_else(|| bad_args("filters", "\"filters\" is a list of {column, op, value}"))?;
    let mut out = Vec::new();
    for f in list {
        let column = f.get("column").and_then(Value::as_str).ok_or_else(|| bad_args("filters", "each filter needs \"column\""))?.to_string();
        let word = f.get("op").and_then(Value::as_str).unwrap_or("=");
        let op = filter_op(word).ok_or_else(|| bad_args("filters", format!("\"{word}\" isn't a filter op; use =, !=, >, <, >=, <=, between, contains, not_contains, starts_with, ends_with, is_true, is_false, is_null, is_not_null")))?;
        let text = |k: &str| match f.get(k) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(v) => v.to_string(),
        };
        out.push(AgentFilter { column, op, value: text("value"), value2: text("value2") });
    }
    Ok(Some((out, args.get("any").and_then(Value::as_bool).unwrap_or(false))))
}

fn sorts_arg(args: &Value) -> Result<Option<Vec<(String, bool)>>, AgentError> {
    let Some(list) = args.get("sort") else { return Ok(None) };
    let list = list.as_array().ok_or_else(|| bad_args("sort", "\"sort\" is a list of {column, desc}"))?;
    list.iter()
        .map(|s| {
            sort_entry_keys(s)?;
            let column = s.get("column").and_then(Value::as_str).ok_or_else(|| bad_args("sort", "each sort needs \"column\""))?.to_string();
            Ok((column, s.get("desc").and_then(Value::as_bool).unwrap_or(false)))
        })
        .collect::<Result<Vec<_>, AgentError>>()
        .map(Some)
}

/// A sort entry has only `column` and `desc`. Any other key (the tester's
/// `direction: "desc"`) is refused naming it, before anything runs: a dropped
/// `desc` would come back sorted the wrong way round with no sign of it.
fn sort_entry_keys(entry: &Value) -> Result<(), AgentError> {
    let Some(given) = entry.as_object() else { return Err(bad_args("sort", "each sort is an object {column, desc}")) };
    let unknown: Vec<&String> = given.keys().filter(|k| !matches!(k.as_str(), "column" | "desc")).collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let names = unknown.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(", ");
    let meant: Vec<String> = unknown
        .iter()
        .filter(|k| {
            let key: String = k.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
            matches!(key.as_str(), "direction" | "dir" | "order" | "descending" | "reverse" | "sortorder")
        })
        .map(|k| format!("\"{k}\" probably meant \"desc\" (true for largest first, false or left out for smallest first)"))
        .collect();
    let mut message = if unknown.len() == 1 { format!("A sort entry has no key {names}.") } else { format!("A sort entry has no keys {names}.") };
    if !meant.is_empty() {
        message.push_str(&format!(" {}.", meant.join("; ")));
    }
    message.push_str(" A sort entry is {column, desc}. Nothing was run: no query was sent and the table is unchanged.");
    Err(bad_args("sort", message))
}

/// `limit`: absent (keep the tab's), null (no limit), or a row count.
fn limit_arg(args: &Value) -> Result<Option<Option<usize>>, AgentError> {
    Ok(match args.get("limit") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(v) => Some(Some(v.as_u64().ok_or_else(|| bad_args("limit", "\"limit\" is a row count, or null for no limit"))? as usize)),
    })
}

/// `table_mark`'s rows (none clears the marks).
fn rows_arg(args: &Value) -> Result<Vec<usize>, AgentError> {
    match args.get("rows") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => a.iter().map(|v| v.as_u64().map(|n| n as usize).ok_or_else(|| bad_args("rows", "\"rows\" holds 0-based shown row numbers (added rows can't be marked)"))).collect(),
        Some(_) => Err(bad_args("rows", "\"rows\" is a list of 0-based row numbers")),
    }
}

/// A row `table_edit` names: a shown row's number, or `new1` for an added one.
fn row_ref(v: &Value) -> Option<RowRef> {
    match v {
        Value::String(s) => match s.strip_prefix("new") {
            Some(n) => n.parse().ok().map(RowRef::New),
            None => s.parse().ok().map(RowRef::Shown),
        },
        v => v.as_u64().map(|n| RowRef::Shown(n as usize)),
    }
}

/// A value as typed into a cell; `None` sets NULL.
fn value_arg(v: Option<&Value>) -> Option<String> {
    match v {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(v) => Some(v.to_string()),
    }
}

/// A list argument of `table_edit`; absent is empty.
fn list_arg<'a>(args: &'a Value, name: &str) -> Result<&'a [Value], AgentError> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) => Ok(a),
        Some(_) => Err(bad_args(name, format!("\"{name}\" is a list"))),
    }
}

/// `table_edit`'s cells, added rows, deletions and take-backs; at least one.
fn edits_arg(args: &Value) -> Result<AgentEdits, AgentError> {
    let mut edits = AgentEdits::default();
    for c in list_arg(args, "cells")? {
        let row = c.get("row").and_then(row_ref).ok_or_else(|| bad_args("cells", "each cell needs \"row\" (a shown row's number, or new1 for an added one)"))?;
        let column = c.get("column").and_then(Value::as_str).ok_or_else(|| bad_args("cells", "each cell needs \"column\""))?.to_string();
        edits.cells.push((row, column, value_arg(c.get("value"))));
    }
    for row in list_arg(args, "add")? {
        let row = row.as_object().ok_or_else(|| bad_args("add", "each row of \"add\" is {column: value}"))?;
        edits.add.push(row.iter().map(|(column, v)| (column.clone(), value_arg(Some(v)))).collect());
    }
    for row in list_arg(args, "delete")? {
        match row_ref(row) {
            Some(RowRef::Shown(n)) => edits.delete.push(n),
            Some(RowRef::New(_)) => return Err(bad_args("delete", "to take back a row you added, use \"undo\"")),
            None => return Err(bad_args("delete", "\"delete\" holds shown row numbers")),
        }
    }
    for row in list_arg(args, "undo")? {
        edits.undo.push(row_ref(row).ok_or_else(|| bad_args("undo", "\"undo\" holds row numbers and new1…"))?);
    }
    if edits.cells.is_empty() && edits.add.is_empty() && edits.delete.is_empty() && edits.undo.is_empty() {
        return Err(bad_args("cells", "nothing to change: give cells [{row, column, value}], add [{column: value}], delete [row] or undo [row]"));
    }
    Ok(edits)
}

/// The real argument an unknown name probably meant, if it is a near miss.
fn table_query_near_miss(name: &str) -> Option<&'static str> {
    let key: String = name.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    Some(match key.as_str() {
        "where" | "filter" | "filters" | "whereclause" |"condition" | "conditions" | "criteria" => "filters",
        "orderby" | "order" | "sortby" | "sorts" | "sorting" | "ordering" => "sort",
        "limits" | "rowlimit" | "limitrows" | "limitto" | "top" | "rows" | "numrows" | "maxlimit" => "limit",
        "maxrows" | "pagesize" | "maxresults" | "returnrows" => "max_rows",
        "or" | "anyof" | "matchany" | "joinor" => "any",
        "tab" | "table" | "tabid" | "handle" => "file",
        _ => return None,
    })
}

/// An argument that isn't one of `table_query`'s answers `bad_args` naming
/// it and the valid ones, before anything runs: a dropped filter must never
/// come back as unfiltered rows that look filtered.
fn table_query_unknown_args(args: &Value) -> Result<(), AgentError> {
    let Some(given) = args.as_object() else { return Ok(()) };
    let valid: Vec<String> = super::unknown_args::document_waits(tool_list())
        .iter()
        .find(|t| t["name"] == "table_query")
        .and_then(|t| t.pointer("/inputSchema/properties").and_then(Value::as_object).map(|p| p.keys().cloned().collect()))
        .unwrap_or_default();
    // Keys starting with "_" are Jnana's own (code steps, requests), never the agent's.
    let unknown: Vec<&String> = given.keys().filter(|k| !k.starts_with('_') && !valid.contains(k)).collect();
    let Some(first) = unknown.first() else { return Ok(()) };
    let names = unknown.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(", ");
    let mut message = if unknown.len() == 1 {
        format!("table_query has no argument {names}.")
    } else {
        format!("table_query has no arguments {names}.")
    };
    let meant: Vec<String> = unknown.iter().filter_map(|k| table_query_near_miss(k).map(|real| format!("\"{k}\" probably meant \"{real}\""))).collect();
    if !meant.is_empty() {
        message.push_str(&format!(" {}.", meant.join("; ")));
    }
    message.push_str(&format!(" Valid arguments: {}. Nothing was run: no query was sent and the table is unchanged.", valid.join(", ")));
    Err(bad_args(first, message))
}

async fn table_query(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    table_query_unknown_args(args)?;
    let tab = table_tab_to_read(client, args, t, cx)?;
    // Nothing runs in a tab beside a run or a page of its rows.
    let (running, paging) = cx.update(|cx| {
        let t = tab.read(cx);
        (t.is_running(), t.is_paging(cx))
    });
    if running {
        return Err(busy("the tab is running a statement, so the query did not run; wait for it, then call again"));
    }
    if paging {
        return Err(busy("the tab is still loading more rows, so the query did not run; wait for them (table_read says still_loading), or the user can stop it with Esc"));
    }
    let filters = filters_arg(args)?;
    let sorts = sorts_arg(args)?;
    let limit = limit_arg(args)?;
    // P0: re-running the query drops unsaved edits; never silently.
    let pending = cx.update(|cx| tab.read(cx).results_controls().read(cx).agent_pending(cx));
    if let Some(refusal) = unsaved_refusal(pending) {
        return Err(refusal);
    }
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let name = cx.update(|cx| name_of(&tab, cx));
    let what = match (&filters, &sorts) {
        (Some((f, _)), _) if !f.is_empty() => format!("Filtered {name}"),
        (_, Some(s)) if !s.is_empty() => format!("Sorted {name}"),
        _ => format!("Queried {name}"),
    };
    // Waiting to be connected: the call connects it.
    if let Some(e) = super::reconnect::connect_tab(client, &tab, &reason, cx).await {
        return Err(e);
    }
    // Nothing to run it on: said at once, the table left as it is (never
    // the old rows as this query's).
    if let Some(answer) = cx.update(|cx| super::session_state::tab_not_connected(&tab, json!([{ "read": "this table query", "why": "not connected: nothing was sent" }]), cx)) {
        return Ok(answer);
    }
    let (step, ix) = begin_step(client, &tab, &what, &reason, STRIP, AgentState::Working("Querying a table".into()), cx)?;
    if let Err(e) = ensure_rows(&tab, t, cx).await {
        finish(&tab, ix, Some("failed".into()), cx);
        return Err(e);
    }
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let set = cx
        .update_window(t.window, |_, window, cx| controls.update(cx, |c, cx| c.agent_query(filters, sorts, limit, window, cx)))
        .map_err(window_gone)?;
    if let Err(e) = set {
        finish(&tab, ix, Some("failed".into()), cx);
        return Err(tab_refusal(e));
    }
    // The run starts on the next frame (deferred); then wait for it.
    wait_run(&tab, cx).await;
    // Not finished, or failed: no rows, which would be the last query's.
    let (unfinished, problem) = cx.update(|cx| {
        let tab = tab.read(cx);
        (tab.is_running() || tab.is_waiting_for_connection(), tab.load_problem())
    });
    if unfinished {
        finish(&tab, ix, Some("still running".into()), cx);
        return Ok(json!({ "step": step, "status": "running", "message": "The query hasn't finished: it runs or waits for its connection in the tab, and will show there. Read it with table_read; no rows are given until then." }));
    }
    if let Some(problem) = problem {
        finish(&tab, ix, Some("failed".into()), cx);
        return Ok(json!({ "step": step, "status": "failed", "message": problem.copy_text() }));
    }
    let mut out = rows_json(client, &tab, 0, max_rows(args), cx);
    finish(&tab, ix, Some(format!("{} rows", out["shown"])), cx);
    calm_strip_table(client, &tab, step, cx);
    out["step"] = json!(step);
    Ok(out)
}

async fn table_read(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab_to_read(client, args, t, cx)?;
    let offset = args.get("offset").and_then(Value::as_u64).map_or(0, |n| n as usize);
    // Stuck fix: on a lost or connecting connection, rows already in the
    // tab are read from it, said as such; only a new fetch answers
    // not_connected or reconnecting at once, never a silent wait.
    if !cx.update(|cx| tab.read(cx).results_controls().read(cx).agent_ready())
        && let Some(e) = super::reconnect::connect_tab(client, &tab, str_arg(args, "reason").unwrap_or(""), cx).await
    {
        return Err(e);
    }
    let down = cx.update(|cx| super::session_state::tab_not_connected(&tab, json!([{ "read": "the table's rows", "why": "not connected: nothing was sent" }]), cx));
    if let Some(answer) = down {
        if cx.update(|cx| tab.read(cx).results_controls().read(cx).agent_ready()) {
            let mut out = rows_json(client, &tab, offset, max_rows(args), cx);
            // The tab's own time its rows arrived (never a guess).
            let at = cx.update(|cx| tab.read(cx).results_controls().read(cx).loaded_at(cx));
            out["note"] = json!(loaded_rows_note(&answer, at));
            out["connection_status"] = answer["status"].clone();
            return Ok(out);
        }
        return Ok(answer);
    }
    ensure_rows(&tab, t, cx).await?;
    Ok(rows_json(client, &tab, offset, max_rows(args), cx))
}

/// "connection to Shop is lost; these are the rows loaded at 17:20".
pub(crate) fn loaded_rows_note(down: &Value, at: Option<chrono::DateTime<chrono::Local>>) -> String {
    let name = down["connection"].as_str().unwrap_or("the connection");
    let state = if down["status"] == "reconnecting" {
        "reconnecting"
    } else if down["needs"].is_string() {
        "not connected"
    } else {
        "lost"
    };
    match at {
        Some(at) => format!("connection to {name} is {state}; these are the rows loaded at {}", at.format("%H:%M")),
        None => format!("connection to {name} is {state}; these are the rows loaded before"),
    }
}

/// `max_rows`: rows to return (default 50, at most 1000).
fn max_rows(args: &Value) -> usize {
    args.get("max_rows").and_then(Value::as_u64).map_or(ROWS, |n| n as usize).min(1000)
}

async fn table_mark(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab(client, args, t, cx)?;
    if let Some(answer) = cannot_load(client, args, &tab, cx).await {
        return answer;
    }
    ensure_rows(&tab, t, cx).await?;
    let rows = rows_arg(args)?;
    let agent = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client)).unwrap_or_else(|| "Agent".into());
    let note = str_arg(args, "note").map(|n| (agent, n.chars().take(600).collect::<String>()));
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let title = if rows.is_empty() { "Cleared the marks".to_string() } else { format!("Marked {} rows", rows.len()) };
    let (step, ix) = begin_step(client, &tab, &title, &reason, STRIP, AgentState::Idle, cx)?;
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let r = cx.update(|cx| controls.update(cx, |c, cx| c.agent_mark(&rows, note, cx)));
    finish(&tab, ix, r.as_ref().err().map(|_| "failed".to_string()), cx);
    r.map_err(tab_refusal)?;
    Ok(json!({ "step": step, "marked": rows.len() }))
}

async fn table_edit(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab(client, args, t, cx)?;
    if let Some(answer) = cannot_load(client, args, &tab, cx).await {
        return answer;
    }
    ensure_rows(&tab, t, cx).await?;
    let access = cx.update(|cx| {
        let connection = tab.read(cx).connection(cx)?;
        let profile = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection)?.clone();
        Some(super::access::access_of(&profile))
    });
    // The edits wait unsaved until the user applies them in Review; only a
    // read-only connection refuses them.
    if access != Some(AgentAccess::AskWrites) {
        return Err(err(
            Code::ReadOnly,
            "this connection is read only, so its rows can't be edited. Mark the rows and say what to change (table_mark), so the user decides.",
        ));
    }
    let edits = edits_arg(args)?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let name = cx.update(|cx| name_of(&tab, cx));
    let me = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client)).unwrap_or_else(|| "Agent".into());
    let title = edit_title(&edits, &name);
    let (step, ix) = begin_step(client, &tab, &title, &reason, STRIP, AgentState::Working("Editing a table".into()), cx)?;
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let by = me.clone();
    let r = cx
        .update_window(t.window, |_, window, cx| controls.update(cx, |c, cx| c.agent_edit(edits, &by, window, cx)))
        .map_err(window_gone)?;
    match r {
        Ok(done) => {
            finish(&tab, ix, Some("unsaved".into()), cx);
            calm_strip_table(client, &tab, step, cx);
            let changes = cx.update(|cx| pending_json(&controls.read(cx).agent_pending_changes(cx), Some(&me)));
            let added: Vec<String> = done.added.iter().map(|id| format!("new{id}")).collect();
            Ok(json!({ "step": step, "unsaved_changes": done.pending, "added": added, "pending_changes": changes, "hint": "Nothing is written yet. Call table_review with wait_ms so the user can apply them." }))
        }
        Err(refusal) => {
            finish(&tab, ix, Some("failed".into()), cx);
            let message = format!("Nothing of this call was applied: {}.", refusal.message.trim_end_matches('.'));
            Err(if refusal.users {
                err(Code::UnsavedChanges, format!("{message} The user's values are kept."))
                    .hint("leave those out, or ask the user to apply or discard their changes in Review")
            } else {
                tab_refusal(message)
            })
        }
    }
}

/// "Edited 2 cells, added 1 row of shop.orders", for the step.
fn edit_title(edits: &AgentEdits, name: &str) -> String {
    let count = |n: usize, verb: &str, noun: &str| (n > 0).then(|| format!("{verb} {n} {noun}{}", if n == 1 { "" } else { "s" }));
    let mut parts: Vec<String> = [
        count(edits.cells.len(), "edited", "cell"),
        count(edits.add.len(), "added", "row"),
        count(edits.delete.len(), "deleted", "row"),
        count(edits.undo.len(), "took back", "change"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        parts.push("edited nothing".into());
    }
    let mut said = parts.join(", ");
    if let Some(first) = said.get(..1).map(str::to_uppercase) {
        said.replace_range(..1, &first);
    }
    format!("{said} of {name}")
}

/// Whether the call names a table tab whose Review is open: waiting on it
/// is the one thing that isn't held while the user decides.
pub(super) fn review_open(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> bool {
    readable_file(client, args, t, cx).is_ok_and(|tab| cx.update(|cx| tab.read(cx).results_controls().read(cx).agent_reviewing()))
}

async fn table_review(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab(client, args, t, cx)?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let (open, pending) = cx.update(|cx| {
        let c = controls.read(cx);
        (c.agent_reviewing(), c.agent_pending(cx))
    });
    // The user answered the Review it asked for between its calls: that
    // answer first, never a second Review over their "no".
    if !open
        && let Some(outcome) = cx.update(|cx| controls.update(cx, |c, _| c.agent_take_review()))
    {
        return Ok(review_answer(None, &outcome, &tab, cx));
    }
    let title = if open { format!("Waited for your review of {pending} changes") } else { format!("Asked you to review {pending} changes") };
    let (step, ix) = begin_step(client, &tab, &title, &reason, STRIP, AgentState::Waiting("Asked you to review its changes".into()), cx)?;
    let r = cx.update_window(t.window, |_, window, cx| controls.update(cx, |c, cx| c.agent_review(window, cx))).map_err(window_gone)?;
    if !open {
        super::collab_tools::front(t, true, cx);
    }
    r.map_err(|e| {
        finish(&tab, ix, Some("failed".into()), cx);
        tab_refusal(e)
    })?;
    // wait_ms: wait for the user's Apply, Discard or Cancel, or a failed
    // Apply.
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(0));
    let begun = Instant::now();
    let ended = loop {
        if let Some(outcome) = cx.update(|cx| controls.update(cx, |c, _| c.agent_take_review())) {
            break Some(outcome);
        }
        if begun.elapsed() >= wait {
            break None;
        }
        sleep(cx, Duration::from_millis(100)).await;
    };
    finish(&tab, ix, ended.as_ref().map(|o| outcome_word(o).to_string()), cx);
    Ok(match ended {
        Some(outcome) => review_answer(Some(step), &outcome, &tab, cx),
        None => json!({
            "step": step,
            "status": "reviewing",
            "message": "The user reviews them now. Call table_review with wait_ms to wait for what they do (table_read is held while Review is open).",
        }),
    })
}

/// How a Review ended or failed, with what the agent needs to go on.
fn review_answer(step: Option<u32>, outcome: &jnana_query::ReviewOutcome, tab: &Entity<QueryTab>, cx: &mut AsyncApp) -> Value {
    let word = outcome_word(outcome);
    let (pending, after) = cx.update(|cx| {
        let c = tab.read(cx).results_controls().read(cx);
        (c.agent_pending(cx), c.agent_after_save(cx))
    });
    let failed = outcome.failure.as_ref().map(|f| {
        if f.unknown {
            format!("The COMMIT's outcome is unknown: the changes may or may not have been saved. {} Check the data before anything is applied again.", f.error)
        } else {
            format!("The server refused it: {} Nothing was saved (all of it was rolled back).", f.error)
        }
    });
    let message = match word {
        "apply_failed" | "apply_unknown" => format!(
            "The user pressed Apply. {} The unsaved changes are kept and Review is still open; table_review with wait_ms waits for what they do next.",
            failed.unwrap_or_default()
        ),
        "applied" => "The user applied the changes and they are committed.".to_string(),
        "discarded" => "The user discarded the changes; nothing was written by this.".to_string(),
        _ => match failed {
            Some(failed) => format!("The user closed Review. Before that their Apply failed: {failed} The changes still wait."),
            None => "The user closed Review without applying; nothing was written and the changes still wait.".to_string(),
        },
    };
    let mut out = json!({ "status": word, "review": review_json(outcome), "unsaved_changes": pending, "message": message });
    if let Some(step) = step {
        out["step"] = json!(step);
    }
    if word == "applied"
        && let Some(after) = after
    {
        add_after_save(&mut out, &after);
    }
    out
}

/// The strip at rest after a table step.
fn calm_strip_table(client: ClientId, tab: &Entity<QueryTab>, step: u32, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let Some(agent) = Hub::global(cx).read(cx).agent_label(client) else { return };
        tab.update(cx, |f, cx| f.set_agent_strip(Some((&agent, Some(step), STRIP)), cx));
    });
}

/// The schemas `tools/list` gives.
pub fn tool_list() -> Vec<Value> {
    let file = json!({ "type": ["integer", "string"], "description": "The table tab: its handle (f1), id or title (list_tabs shows the user's tabs)." });
    let reason = json!({ "type": "string", "description": "One sentence the user reads in Activity." });
    let row = json!({ "type": ["integer", "string"], "description": "A shown row's number, or new1… for an added row." });
    vec![
        json!({
            "name": "table_query",
            "description": "Filters, sorts and limits a table tab with its own table query (the user sees the filter pills change), runs it and returns the first rows (max_rows, default 50) as table_read does. Omitted parts stay as they are; filters [] clears the filters and keeps the sort. contains, not_contains, starts_with and ends_with ignore case. Refused with unsaved_changes while edits wait unsaved (re-running would drop them): ask the user to apply or discard them in Review first.",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "filters": { "type": "array", "items": { "type": "object", "properties": {
                    "column": { "type": "string" }, "op": { "type": "string", "description": "=, !=, >, <, >=, <=, between, contains, not_contains, starts_with, ends_with, is_true, is_false, is_null, is_not_null" },
                    "value": {}, "value2": {},
                }, "required": ["column"] } },
                "any": { "type": "boolean", "description": "Join filters with OR" },
                "sort": { "type": "array", "items": { "type": "object", "properties": { "column": { "type": "string" }, "desc": { "type": "boolean" } }, "required": ["column"] } },
                "limit": { "type": ["integer", "null"] },
                "max_rows": { "type": "integer", "description": "Rows to return (default 50, at most 1000)." },
                "reason": reason,
            }, "required": ["file"] },
        }),
        json!({
            "name": "table_read",
            "description": "The rows a table tab shows, its SQL and unsaved changes. Rows are numbered from 0 as shown; one marked for deletion keeps its number until Apply; added rows are new1, new2… (in pending_changes, never renumbered). Cell values are text (\"3\", \"true\") or null. more_in_tab with next_offset: read the rest with offset; more_on_server: the server likely has more (raise or drop limit with table_query). still_loading: rows are still arriving; stopped_early: the load was stopped. rows_match_sql false (with after_save): after an Apply these are not what sql returns now. Held while Review is open: wait with table_review.",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "offset": { "type": "integer", "description": "First row to return (0-based, as shown; default 0)." },
                "max_rows": { "type": "integer", "description": "Rows to return (default 50, at most 1000)." },
            }, "required": ["file"] },
        }),
        json!({
            "name": "table_mark",
            "description": "Highlights rows of a table tab (the shown numbers; added rows can't be marked) and puts a note under the grid for the user; rows [] and no note clear them. Marks go when the table query runs again.",
            "inputSchema": { "type": "object", "properties": {
                "file": file, "rows": { "type": "array", "items": { "type": "integer" } }, "note": { "type": "string" }, "reason": reason,
            }, "required": ["file"] },
        }),
        json!({
            "name": "table_edit",
            "description": "Edits a table tab's rows, all of one call or none: cells to set, add (insert: add a row), delete (remove: delete a row) and undo (take back your own added or deleted row; to take back a cell, set its old value). Row numbers are table_read's and don't shift while changes wait. value null sets NULL. Like the user's edits they wait unsaved: only the user applies them, in Review (table_review). Never changes or takes back the user's own pending changes. Needs a connection that isn't read only and a primary key. For SQL writes use run.",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "cells": { "type": "array", "items": { "type": "object", "properties": { "row": row, "column": { "type": "string" }, "value": {} }, "required": ["row", "column"] } },
                "add": { "type": "array", "description": "New rows, each {column: value}; a column left out takes its default.", "items": { "type": "object" } },
                "delete": { "type": "array", "description": "Shown row numbers to mark for deletion.", "items": { "type": "integer" } },
                "undo": { "type": "array", "description": "Your own deleted row numbers and added rows (new1) to take back.", "items": { "type": ["integer", "string"] } },
                "reason": reason,
            }, "required": ["file"] },
        }),
        json!({
            "name": "table_review",
            "description": "Opens Review on a table tab's unsaved changes: the user applies them in one transaction, discards them or cancels. Give wait_ms to wait for the outcome (table_read is held while Review is open; calling this again waits on the open Review). status applied, discarded, cancelled, apply_failed (refused: nothing saved, changes kept, Review open), apply_unknown (the COMMIT may or may not have landed) or reviewing (not answered yet). After applied, after_save gives new rows' keys (null: not known yet) and where rows are now.",
            "inputSchema": { "type": "object", "properties": { "file": file, "reason": reason, "wait_ms": { "type": "integer", "description": "How long to wait for the user's answer (default 0: answer at once)." } }, "required": ["file"] },
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unsaved edits are never dropped by a re-query.
    #[test]
    fn a_requery_with_unsaved_edits_is_refused() {
        let e = unsaved_refusal(2).unwrap();
        assert_eq!(e.code, Code::UnsavedChanges);
        assert!(e.hint.as_deref().unwrap().contains("apply or discard them in Review"));
        assert!(unsaved_refusal(0).is_none());
    }

    /// Rows cut to max_rows say so; a reached limit means more on the server.
    #[test]
    fn rows_say_what_is_left() {
        let mut out = json!({ "rows": vec![json!([]); 50] });
        page(&mut out, 0, 100, true, Some(100));
        assert_eq!((out["returned"].as_u64(), out["shown"].as_u64(), out["more_in_tab"].as_bool()), (Some(50), Some(100), Some(true)));
        assert_eq!(out["next_offset"], 50);
        assert_eq!((out["limit_reached"].as_bool(), out["more_on_server"].as_bool()), (Some(true), Some(true)));
        // Load all fetched everything: the limit's size says nothing.
        let mut all = json!({ "rows": vec![json!([]); 50] });
        page(&mut all, 0, 2_500, false, Some(1_000));
        assert_eq!((all["limit_reached"].as_bool(), all["more_on_server"].as_bool()), (Some(false), Some(false)));
        let mut last = json!({ "rows": vec![json!([]); 50] });
        page(&mut last, 50, 100, false, Some(500));
        assert_eq!((last["more_in_tab"].as_bool(), last["more_on_server"].as_bool()), (Some(false), Some(false)));
        assert!(last.get("next_offset").is_none());
    }

    /// Phase 14d: each argument check is `bad_args` naming its argument.
    #[test]
    fn table_arguments_refuse_with_bad_args() {
        let cases = [
            (filters_arg(&json!({ "filters": "status = 1" })).err(), "filters"),
            (filters_arg(&json!({ "filters": [{ "op": "=" }] })).err(), "filters"),
            (filters_arg(&json!({ "filters": [{ "column": "a", "op": "like" }] })).err(), "filters"),
            (sorts_arg(&json!({ "sort": {} })).err(), "sort"),
            (sorts_arg(&json!({ "sort": [{ "desc": true }] })).err(), "sort"),
            (sorts_arg(&json!({ "sort": [{ "column": "total", "direction": "desc" }] })).err(), "sort"),
            (sorts_arg(&json!({ "sort": ["total"] })).err(), "sort"),
            (limit_arg(&json!({ "limit": "ten" })).err(), "limit"),
            (rows_arg(&json!({ "rows": 3 })).err(), "rows"),
            (rows_arg(&json!({ "rows": [-1] })).err(), "rows"),
            (edits_arg(&json!({})).err(), "cells"),
            (edits_arg(&json!({ "cells": [{ "column": "a" }] })).err(), "cells"),
            (edits_arg(&json!({ "cells": [{ "row": 0 }] })).err(), "cells"),
            (edits_arg(&json!({ "add": ["x"] })).err(), "add"),
            (edits_arg(&json!({ "delete": ["new1"] })).err(), "delete"),
            (edits_arg(&json!({ "undo": [{}] })).err(), "undo"),
        ];
        for (e, arg) in cases {
            let e = e.unwrap_or_else(|| panic!("{arg} should be refused"));
            assert_eq!(e.code, Code::BadArgs, "{e}");
            assert_eq!(e.hint, Some(format!("argument: {arg}")));
        }
        assert_eq!(limit_arg(&json!({ "limit": null })).unwrap(), Some(None));
        assert_eq!(limit_arg(&json!({})).unwrap(), None);
        assert_eq!(rows_arg(&json!({ "rows": [0, 2] })).unwrap(), vec![0, 2]);
        let edits = edits_arg(&json!({ "cells": [{ "row": "new2", "column": "a", "value": null }], "add": [{ "a": 3 }], "delete": [1], "undo": ["new1", 4] })).unwrap();
        assert_eq!(edits.cells, vec![(RowRef::New(2), "a".to_string(), None)]);
        assert_eq!(edits.add, vec![vec![("a".to_string(), Some("3".to_string()))]]);
        assert_eq!((edits.delete, edits.undo), (vec![1], vec![RowRef::New(1), RowRef::Shown(4)]));
        assert!(filters_arg(&json!({ "filters": [{ "column": "a", "op": "=", "value": 1 }] })).unwrap().is_some());
    }

    /// A sort entry with a key other than column and desc (the tester's
    /// `direction`) is refused naming it and the key it probably meant, so a
    /// dropped `desc` never comes back as the smallest rows under a "largest" note.
    #[test]
    fn a_sort_entry_with_an_unknown_key_is_refused_not_ignored() {
        let e = sorts_arg(&json!({ "sort": [{ "column": "total", "direction": "desc" }] })).unwrap_err();
        // The error is a JSON answer: read its message, where the quotes are not escaped.
        let said = serde_json::from_str::<serde_json::Value>(&e.to_string()).expect("a JSON answer")["message"].as_str().expect("a message").to_string();
        for want in ["no key \"direction\"", "probably meant \"desc\"", "{column, desc}", "Nothing was run"] {
            assert!(said.contains(want), "{want:?} in {said:?}");
        }
        assert_eq!(sorts_arg(&json!({ "sort": [{ "column": "total", "desc": true }] })).unwrap(), Some(vec![("total".to_string(), true)]));
    }

    /// An argument that isn't table_query's (the tester's where and order_by)
    /// answers bad_args naming it, the valid ones and that nothing ran, before
    /// any tab is touched; valid arguments pass.
    #[test]
    fn table_query_refuses_unknown_arguments() {
        let e = table_query_unknown_args(&json!({ "file": "orders", "where": "status = 1", "order_by": "id" })).unwrap_err();
        assert_eq!(e.code, Code::BadArgs);
        assert_eq!(e.hint.as_deref(), Some("argument: where"));
        for want in [
            "table_query has no arguments \"where\", \"order_by\".",
            "\"where\" probably meant \"filters\"",
            "\"order_by\" probably meant \"sort\"",
            "Valid arguments: ",
            "filters",
            "Nothing was run: no query was sent and the table is unchanged.",
        ] {
            assert!(e.message.contains(want), "{want}: {}", e.message);
        }
        let one = table_query_unknown_args(&json!({ "file": "orders", "colour": "red" })).unwrap_err();
        assert!(one.message.starts_with("table_query has no argument \"colour\"."), "{}", one.message);
        assert!(!one.message.contains("probably meant"), "{}", one.message);
        // Every valid argument, and Jnana's own underscore keys, pass.
        let valid = json!({ "file": "orders", "filters": [], "any": true, "sort": [], "limit": null, "max_rows": 5, "reason": "x", "_code_step": {} });
        assert!(table_query_unknown_args(&valid).is_ok());
        assert!(table_query_unknown_args(&json!({ "file": "orders" })).is_ok());
    }

    /// table_read and table_edit echo each unsaved change, old → new.
    #[test]
    fn pending_changes_say_old_and_new() {
        let change = |kind, row, new_row, column: Option<&str>, old: Option<&str>, by: Option<&str>| jnana_query::PendingChange {
            kind,
            row,
            new_row,
            column: column.map(str::to_string),
            old: old.map(str::to_string),
            new: None,
            by: by.map(str::to_string),
        };
        let changes = [
            change(jnana_query::PendingKind::Update, Some(2), None, Some("note"), Some("a"), Some("RaviBot")),
            change(jnana_query::PendingKind::Delete, Some(4), None, None, None, None),
            change(jnana_query::PendingKind::Insert, None, Some(3), None, None, Some("LedgerBot")),
        ];
        let v = pending_json(&changes, Some("RaviBot"));
        assert_eq!(v[0], json!({ "kind": "update", "row": 2, "column": "note", "old": "a", "new": null, "by": "you" }));
        assert_eq!((v[1]["kind"].as_str(), v[1]["by"].as_str()), (Some("delete"), Some("user")));
        assert_eq!((v[2]["row"].as_str(), v[2]["by"].as_str()), (Some("new3"), Some("LedgerBot")));
        let r = review_json(&jnana_query::ReviewOutcome::new(jnana_query::ReviewResult::Cancelled, 0));
        assert_eq!((r["outcome"].as_str(), r["rows_written"].as_u64()), (Some("cancelled"), Some(0)));
    }

    /// The stuck fix: rows already loaded are read while the connection is
    /// down, said as such and when they were loaded.
    #[test]
    fn rows_read_while_down_say_when_they_were_loaded() {
        use chrono::TimeZone as _;
        let at = chrono::Local.with_ymd_and_hms(2026, 12, 18, 17, 20, 0).unwrap();
        let lost = json!({ "status": "not_connected", "connection": "Shop" });
        assert_eq!(loaded_rows_note(&lost, Some(at)), "connection to Shop is lost; these are the rows loaded at 17:20");
        let connecting = json!({ "status": "reconnecting", "connection": "Shop" });
        assert_eq!(loaded_rows_note(&connecting, Some(at)), "connection to Shop is reconnecting; these are the rows loaded at 17:20");
        assert_eq!(loaded_rows_note(&lost, None), "connection to Shop is lost; these are the rows loaded before");
    }
}
