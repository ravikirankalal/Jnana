//! The agent in a table tab (phase 9c, docs/PHASE9.md, board "The agent in
//! a table tab"): it filters, sorts and limits with the tab's own table
//! query, reads and marks rows with a note, and edits cells in edit mode.
//! Its edits wait unsaved, like the user's; `table_review` opens Review and
//! the user applies them. Each is a step, in front, with the agent's strip.

use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_db::AgentAccess;
use jnana_query::{AgentFilter, QueryTab, filter_op};
use jnana_ui::AppPrefs;
use serde_json::{Value, json};

use super::errors::{AgentError, Code, bad_args, err, tab_refusal, window_gone};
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
    Some(match tool {
        "table_query" => table_query(client, args, t, cx).await,
        "table_read" => table_read(client, args, t, cx).await,
        "table_mark" => table_mark(client, args, t, cx).await,
        "table_edit" => table_edit(client, args, t, cx).await,
        "table_review" => table_review(client, args, t, cx),
        _ => return None,
    })
}

/// A table tab the agent may use (one the user has open on a connection in
/// agent mode, or one it opened), in front and counted as the agent's.
fn table_tab(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Entity<QueryTab>, AgentError> {
    if args.get("file").is_none_or(Value::is_null) {
        return Err(bad_args("file", "\"file\" is required: the table tab's id or title (see list_tabs)"));
    }
    let tab = readable_file(client, args, t, cx)?;
    if !cx.update(|cx| tab.read(cx).is_table_tab()) {
        return Err(bad_args("file", "that tab isn't a table tab; open the table from the sidebar, or use open_file for a query tab"));
    }
    show(&tab, t, cx)?;
    cx.update(|cx| super::claim_file(client, &tab, cx))?;
    Ok(tab)
}

/// Waits for the tab's run, once it has started (or didn't within 800 ms).
async fn wait_run(tab: &Entity<QueryTab>, cx: &mut AsyncApp) {
    let begun = Instant::now();
    let mut started = false;
    loop {
        sleep(cx, Duration::from_millis(50)).await;
        let running = cx.update(|cx| tab.read(cx).is_running());
        started |= running;
        if (started && !running) || (!started && begun.elapsed() > Duration::from_millis(800)) || begun.elapsed() > QUERY_WAIT {
            break;
        }
    }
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

fn rows_json(tab: &Entity<QueryTab>, max: usize, cx: &mut AsyncApp) -> Value {
    cx.update(|cx| {
        let controls = tab.read(cx).results_controls().clone();
        let c = controls.read(cx);
        match c.agent_rows(max, cx) {
            None => json!({ "rows": [], "shown": 0 }),
            Some(r) => json!({
                "sql": c.table_sql(),
                "columns": r.columns,
                "rows": r.rows,
                "shown": r.shown,
                "empty": r.empty,
                "more_on_server": r.truncated,
                "unsaved_changes": c.agent_pending(cx),
            }),
        }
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
            let column = s.get("column").and_then(Value::as_str).ok_or_else(|| bad_args("sort", "each sort needs \"column\""))?.to_string();
            Ok((column, s.get("desc").and_then(Value::as_bool).unwrap_or(false)))
        })
        .collect::<Result<Vec<_>, AgentError>>()
        .map(Some)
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
        Some(Value::Array(a)) => a.iter().map(|v| v.as_u64().map(|n| n as usize).ok_or_else(|| bad_args("rows", "\"rows\" holds 0-based row numbers"))).collect(),
        Some(_) => Err(bad_args("rows", "\"rows\" is a list of 0-based row numbers")),
    }
}

/// `table_edit`'s cells: (row, column, value; `None` sets NULL).
fn cells_arg(args: &Value) -> Result<Vec<(usize, String, Option<String>)>, AgentError> {
    let list = args.get("cells").and_then(Value::as_array).ok_or_else(|| bad_args("cells", "\"cells\" is required: a list of {row, column, value} (value null sets NULL)"))?;
    let mut cells = Vec::new();
    for c in list {
        let row = c.get("row").and_then(Value::as_u64).ok_or_else(|| bad_args("cells", "each cell needs \"row\" (0-based, as shown)"))? as usize;
        let column = c.get("column").and_then(Value::as_str).ok_or_else(|| bad_args("cells", "each cell needs \"column\""))?.to_string();
        let value = match c.get("value") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(v) => Some(v.to_string()),
        };
        cells.push((row, column, value));
    }
    Ok(cells)
}

async fn table_query(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab(client, args, t, cx)?;
    if let Some(answer) = super::tools::gate_tab(client, &tab, args, t, cx).await? {
        return Ok(answer);
    }
    let filters = filters_arg(args)?;
    let sorts = sorts_arg(args)?;
    let limit = limit_arg(args)?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let name = cx.update(|cx| name_of(&tab, cx));
    let what = match (&filters, &sorts) {
        (Some((f, _)), _) if !f.is_empty() => format!("Filtered {name}"),
        (_, Some(s)) if !s.is_empty() => format!("Sorted {name}"),
        _ => format!("Queried {name}"),
    };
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
    let mut out = rows_json(&tab, ROWS, cx);
    finish(&tab, ix, Some(format!("{} rows", out["shown"])), cx);
    calm_strip_table(client, &tab, step, cx);
    out["step"] = json!(step);
    Ok(out)
}

async fn table_read(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab(client, args, t, cx)?;
    ensure_rows(&tab, t, cx).await?;
    let max = args.get("max_rows").and_then(Value::as_u64).map_or(ROWS, |n| n as usize).min(1000);
    Ok(rows_json(&tab, max, cx))
}

async fn table_mark(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab(client, args, t, cx)?;
    ensure_rows(&tab, t, cx).await?;
    let rows = rows_arg(args)?;
    let agent = cx.update(|cx| Hub::global(cx).read(cx).client_name(client)).unwrap_or_else(|| "Agent".into());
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
    if let Some(answer) = super::tools::gate_tab(client, &tab, args, t, cx).await? {
        return Ok(answer);
    }
    ensure_rows(&tab, t, cx).await?;
    let access = cx.update(|cx| {
        let connection = tab.read(cx).connection(cx)?;
        let profile = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection)?.clone();
        Some(AppPrefs::global(cx).prefs().agents.access_to(&profile))
    });
    // Ask before writes allows it too: the edits wait unsaved until the
    // user applies them in Review.
    if !matches!(access, Some(AgentAccess::ReadWrite | AgentAccess::AskWrites)) {
        return Err(err(
            Code::ReadOnly,
            "editing rows needs read and write access on this connection, and yours is read only. Mark the rows and say what to change (table_mark), so the user edits them.",
        ));
    }
    let cells = cells_arg(args)?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let name = cx.update(|cx| name_of(&tab, cx));
    let n = cells.len();
    let (step, ix) = begin_step(client, &tab, &format!("Edited {n} {} of {name}", if n == 1 { "cell" } else { "cells" }), &reason, STRIP, AgentState::Working("Editing a table".into()), cx)?;
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let r = cx
        .update_window(t.window, |_, window, cx| controls.update(cx, |c, cx| c.agent_edit(cells, window, cx)))
        .map_err(window_gone)?;
    match r {
        Ok(pending) => {
            finish(&tab, ix, Some("unsaved".into()), cx);
            calm_strip_table(client, &tab, step, cx);
            Ok(json!({ "step": step, "unsaved_changes": pending, "hint": "Nothing is written yet. Call table_review so the user can apply them." }))
        }
        Err(e) => {
            finish(&tab, ix, Some("failed".into()), cx);
            Err(tab_refusal(e))
        }
    }
}

fn table_review(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab(client, args, t, cx)?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let pending = cx.update(|cx| tab.read(cx).results_controls().read(cx).agent_pending(cx));
    let (step, ix) = begin_step(client, &tab, &format!("Asked you to review {pending} changes"), &reason, STRIP, AgentState::Waiting("Asked you to review its changes".into()), cx)?;
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let r = cx.update_window(t.window, |_, window, cx| controls.update(cx, |c, cx| c.agent_review(window, cx))).map_err(window_gone)?;
    super::collab_tools::front(t, true, cx);
    finish(&tab, ix, None, cx);
    r.map_err(tab_refusal)?;
    Ok(json!({ "step": step, "status": "the user reviews them now; table_read shows unsaved_changes 0 once applied or discarded" }))
}

/// The strip at rest after a table step.
fn calm_strip_table(client: ClientId, tab: &Entity<QueryTab>, step: u32, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let Some(agent) = Hub::global(cx).read(cx).client_name(client) else { return };
        tab.update(cx, |f, cx| f.set_agent_strip(Some((&agent, Some(step), STRIP)), cx));
    });
}

/// The schemas `tools/list` gives.
pub fn tool_list() -> Vec<Value> {
    let file = json!({ "type": ["integer", "string"], "description": "The table tab: its handle (f1), id or title (list_tabs shows the user's tabs)." });
    let reason = json!({ "type": "string", "description": "One sentence the user reads in Activity." });
    vec![
        json!({
            "name": "table_query",
            "description": "Filters, sorts and limits a table tab with its own table query (the user sees the filter pills change), runs it and returns the first 50 rows. Omitted parts stay as they are; filters [] clears them.",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "filters": { "type": "array", "items": { "type": "object", "properties": {
                    "column": { "type": "string" }, "op": { "type": "string", "description": "=, !=, >, <, >=, <=, between, contains, not_contains, starts_with, ends_with, is_true, is_false, is_null, is_not_null" },
                    "value": {}, "value2": {},
                }, "required": ["column"] } },
                "any": { "type": "boolean", "description": "Join filters with OR" },
                "sort": { "type": "array", "items": { "type": "object", "properties": { "column": { "type": "string" }, "desc": { "type": "boolean" } }, "required": ["column"] } },
                "limit": { "type": ["integer", "null"] },
                "reason": reason,
            }, "required": ["file"] },
        }),
        json!({
            "name": "table_read",
            "description": "The rows a table tab shows (0-based, as shown), its SQL and its unsaved changes.",
            "inputSchema": { "type": "object", "properties": { "file": file, "max_rows": { "type": "integer" } }, "required": ["file"] },
        }),
        json!({
            "name": "table_mark",
            "description": "Highlights rows of a table tab (0-based, as shown) and puts a note under the grid for the user; rows [] and no note clear them. Marks go when the table query runs again.",
            "inputSchema": { "type": "object", "properties": {
                "file": file, "rows": { "type": "array", "items": { "type": "integer" } }, "note": { "type": "string" }, "reason": reason,
            }, "required": ["file"] },
        }),
        json!({
            "name": "table_edit",
            "description": "Changes cells of a table tab in edit mode (rows 0-based as shown; value null sets NULL). Like the user's edits they wait unsaved: nothing is written until the user applies them in Review (table_review). Needs read and write access and a table with a primary key.",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "cells": { "type": "array", "items": { "type": "object", "properties": { "row": { "type": "integer" }, "column": { "type": "string" }, "value": {} }, "required": ["row", "column"] } },
                "reason": reason,
            }, "required": ["file", "cells"] },
        }),
        json!({
            "name": "table_review",
            "description": "Opens Review on a table tab's unsaved changes: the user sees the statements and applies them in one transaction, or not. Read table_read later for the outcome.",
            "inputSchema": { "type": "object", "properties": { "file": file, "reason": reason }, "required": ["file"] },
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Phase 14d: each argument check is `bad_args` naming its argument.
    #[test]
    fn table_arguments_refuse_with_bad_args() {
        let cases = [
            (filters_arg(&json!({ "filters": "status = 1" })).err(), "filters"),
            (filters_arg(&json!({ "filters": [{ "op": "=" }] })).err(), "filters"),
            (filters_arg(&json!({ "filters": [{ "column": "a", "op": "like" }] })).err(), "filters"),
            (sorts_arg(&json!({ "sort": {} })).err(), "sort"),
            (sorts_arg(&json!({ "sort": [{ "desc": true }] })).err(), "sort"),
            (limit_arg(&json!({ "limit": "ten" })).err(), "limit"),
            (rows_arg(&json!({ "rows": 3 })).err(), "rows"),
            (rows_arg(&json!({ "rows": [-1] })).err(), "rows"),
            (cells_arg(&json!({})).err(), "cells"),
            (cells_arg(&json!({ "cells": [{ "column": "a" }] })).err(), "cells"),
            (cells_arg(&json!({ "cells": [{ "row": 0 }] })).err(), "cells"),
        ];
        for (e, arg) in cases {
            let e = e.unwrap_or_else(|| panic!("{arg} should be refused"));
            assert_eq!(e.code, Code::BadArgs, "{e}");
            assert_eq!(e.hint, Some(format!("argument: {arg}")));
        }
        assert_eq!(limit_arg(&json!({ "limit": null })).unwrap(), Some(None));
        assert_eq!(limit_arg(&json!({})).unwrap(), None);
        assert_eq!(rows_arg(&json!({ "rows": [0, 2] })).unwrap(), vec![0, 2]);
        assert_eq!(cells_arg(&json!({ "cells": [{ "row": 1, "column": "a", "value": null }] })).unwrap(), vec![(1, "a".to_string(), None)]);
        assert!(filters_arg(&json!({ "filters": [{ "column": "a", "op": "=", "value": 1 }] })).unwrap().is_some());
    }
}
