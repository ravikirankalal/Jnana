//! The agent in a table tab (phase 9c, docs/PHASE9.md, board "The agent in
//! a table tab"; docs/PHASE32.md section 8): it filters, sorts and limits
//! with the tab's own table query, reads and marks rows, and changes them
//! under the terminal's rules (the write card or Always allow, held while
//! the user's transaction is open), ending its own transaction with
//! `table_commit` or `table_rollback`. Each is a step, in front, with the
//! agent's strip, and every answer carries `tab_state`.
//!
//! This module dispatches the tools and gives their schemas. Its children:
//! `args` (arguments and naming rows), `reach` (the tab and its rows),
//! `state` (`tab_state` and `tab_changed`), `told` (rows and changes as
//! answered), `look` (query, read, mark), `edit`, `undo`, `ran` (an edit's
//! changes as told), `end` (commit, rollback, wait), `stops` (Stop).
//!
//! Not here: the grid's side of an edit (`jnana_query`), the `tab_state`
//! shape and version (`tab_state.rs`), what a commit or rollback answers
//! (`table_end.rs`).

mod args;
mod edit;
mod end;
mod look;
mod ran;
mod reach;
mod state;
mod stops;
mod told;
mod undo;

use std::time::Duration;

use gpui_kit::AsyncApp;
use serde_json::{Value, json};

use super::file_tools::readable_file;
use super::tools::Res;
use super::{ClientId, Target};

pub(super) use end::wait_end;
pub(super) use reach::{first_query, run_note};
pub(super) use state::{listed_transaction, state_json};
pub(super) use stops::stop;
pub use stops::user_stop;

use stops::refresh_stop;

pub const TOOLS: [&str; 6] = ["table_query", "table_read", "table_mark", "table_edit", "table_commit", "table_rollback"];

/// How long `table_query` waits for the rows.
const QUERY_WAIT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(50);
const STRIP: &str = "is working in this table. You can filter, sort and edit too.";

pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    let mut result = match tool {
        "table_query" => look::table_query(client, args, t, cx).await,
        "table_read" => look::table_read(client, args, t, cx).await,
        "table_mark" => look::table_mark(client, args, t, cx).await,
        "table_edit" => edit::table_edit(client, args, t, cx).await,
        "table_commit" => end::table_finish(client, args, true, t, cx).await,
        "table_rollback" => end::table_finish(client, args, false, t, cx).await,
        _ => return None,
    };
    // With no run of it on its way, the tab's next query is the user's.
    if let Ok(tab) = readable_file(client, args, t, cx) {
        cx.update(|cx| {
            // A run waiting for an edit's statement is still to come, and is
            // still the agent's.
            if !tab.read(cx).is_table_run_waiting(cx) {
                tab.update(cx, |t, _| t.end_agent_table_run());
            }
            refresh_stop(&tab, cx);
            // A refusal about a table tab says how the tab stands too.
            if let Err(e) = &mut result
                && tab.read(cx).is_table_tab()
            {
                let mut extra = e.extra.take().unwrap_or_else(|| json!({}));
                if extra.get("tab_state").is_none() {
                    extra["tab_state"] = state_json(client, &tab, cx);
                }
                e.extra = Some(extra);
            }
        });
    }
    Some(result)
}

/// The schemas `tools/list` gives.
pub fn tool_list() -> Vec<Value> {
    let file = json!({ "type": ["integer", "string"], "description": "The table tab: its handle (f1), id or title (list_tabs shows the user's tabs)." });
    let reason = json!({ "type": "string", "description": "One sentence the user reads in Activity." });
    let row = json!({ "type": "integer", "description": "A shown row's number, as in the tab_state you last saw." });
    let key = json!({ "type": "object", "description": "The row by its primary key, {column: value}; survives sort and filter. It must be among the rows shown." });
    let expect = json!({ "type": "string", "description": "The tab_state.state_version your row numbers come from; leave out to use the last one Jnana told you." });
    let wait = json!({ "type": "integer", "description": "How long to wait for the user, on the card or for their Commit (default 10 minutes)." });
    vec![
        json!({
            "name": "table_query",
            "description": "Filters, sorts and limits a table tab with its own table query (the user sees the query and the Filter button's count change), runs it and returns the first rows (max_rows, default 50) as table_read does. Omitted parts stay as they are; filters [] clears the filters and keeps the sort. contains, not_contains, starts_with and ends_with ignore case. Uncommitted changes are kept: each follows its row by primary key, so row numbers may move, and one the query no longer returns stays uncommitted. With an edit's statement on its way it waits for that first. While the user is typing in a cell it waits for them to leave it. Throws tab_changed if the filter, sort or limit changed since you looked.",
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
                "expect_version": expect,
            }, "required": ["file"] },
        }),
        json!({
            "name": "table_read",
            "description": "The rows a table tab shows, its SQL, its uncommitted changes and tab_state. Rows are numbered from 0 as shown. Cell values are text (\"3\", \"true\") or null. uncommitted_changes: each change, old to new, whose it is (by: you, user or an agent) and state: ran (in the open transaction, not committed), running, or not_run (kept, in no transaction); in_results false (with key, no row): the table query no longer returns that row. added: which rows are new ones, by row number (\"new3\"). last_end: how the last transaction ended and by whom. more_in_tab with next_offset: read the rest with offset; more_on_server: the server likely has more (raise or drop limit with table_query). still_loading: rows are still arriving; stopped_early: the load was stopped. rows_match_sql false (with after_edit): these are not what sql returns now.",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "offset": { "type": "integer", "description": "First row to return (0-based, as shown; default 0)." },
                "max_rows": { "type": "integer", "description": "Rows to return (default 50, at most 1000)." },
            }, "required": ["file"] },
        }),
        json!({
            "name": "table_mark",
            "description": "Highlights rows of a table tab (the shown numbers, or {key}; added rows can't be marked) and puts a note under the grid for the user; rows [] and no note clear them. Marks go when the table query runs again. Throws tab_changed if those rows changed since you looked.",
            "inputSchema": { "type": "object", "properties": {
                "file": file, "rows": { "type": "array", "items": { "type": ["integer", "object"] } }, "note": { "type": "string" }, "reason": reason, "expect_version": expect,
            }, "required": ["file"] },
        }),
        json!({
            "name": "table_edit",
            "description": "Changes a table tab's rows, all of one call or none: cells to set, rows to add and rows to delete. Name a row by number, new3 (a row added here) or key; value null sets NULL; a column left out of an added row takes its default. The call waits for the user's Allow on a write card unless they chose Always allow, then runs at once in the tab's transaction: nothing is saved until table_commit. If any change fails, everything in the transaction is rolled back. While the user's own changes are uncommitted it waits for their Commit or Roll back. Never changes the user's values. A new row's key is null when the server didn't say it: that row can't be changed again. undo takes back your own changes, run or not (what you made after them runs again), alone in the call and with no card; not once the user has changes of their own in the transaction, nor when someone else built on the change. Needs a connection that isn't read only and a primary key. For SQL writes use run.",
            "inputSchema": { "type": "object", "properties": {
                "file": file,
                "cells": { "type": "array", "items": { "type": "object", "properties": { "row": row, "key": key, "column": { "type": "string" }, "value": {} }, "required": ["column", "value"] } },
                "add": { "type": "array", "description": "New rows, each {column: value}.", "items": { "type": "object" } },
                "delete": { "type": "array", "description": "Rows to delete, each {row} or {key} (a number or new3 also does).", "items": { "type": ["integer", "string", "object"] } },
                "undo": { "type": "array", "description": "Your change ids to take back (\"c3\"), alone in the call.", "items": { "type": "string" } },
                "reason": reason,
                "wait_ms": wait,
                "expect_version": expect,
                "async": super::requests::async_schema(),
            }, "required": ["file", "reason"] },
        }),
        json!({
            "name": "table_commit",
            "description": "Commits your own transaction in a table tab; no card, the Allow covered it. Only when every change in it is yours, else nothing runs and the user ends it (next: wait_transaction). status committed, commit_failed (all rolled back), unknown (the COMMIT may or may not have landed: check the data) or not_run.",
            "inputSchema": { "type": "object", "properties": { "file": file, "reason": reason, "expect_version": expect }, "required": ["file", "reason"] },
        }),
        json!({
            "name": "table_rollback",
            "description": "Rolls back your own transaction in a table tab; no card. Only when every change in it is yours, else nothing runs and the user ends it. status rolled_back or not_run.",
            "inputSchema": { "type": "object", "properties": { "file": file, "reason": reason, "expect_version": expect }, "required": ["file", "reason"] },
        }),
    ]
}
