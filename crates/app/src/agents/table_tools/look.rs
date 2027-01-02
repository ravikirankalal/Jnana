//! The calls that change no data: `table_query`, `table_read` and
//! `table_mark`.
//!
//! Not here: reading their arguments (`args`), the rows' JSON (`told`),
//! changing rows (`edit`).

use std::time::Instant;

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_query::QueryTab;
use serde_json::{Value, json};

use super::super::errors::{AgentError, Code, bad_args, busy, err, tab_refusal, window_gone};
use super::super::file_tools::{begin_step, finish, name_of};
use super::super::tab_state::Call;
use super::super::tools::{Res, sleep, str_arg};
use super::super::{ClientId, Hub, Target};
use super::args::{Named, filters_arg, keys_of_rows, limit_arg, max_rows, row_by_key, rows_arg, sorts_arg, table_query_unknown_args};
use super::reach::{cannot_load, ensure_rows, on_the_way, settled, table_tab, table_tab_to_read, wait_run};
use super::state::{absorb, me_and_session, state_json, transaction_of, unchanged};
use super::stops::calm_strip_table;
use super::told::{loaded_rows_note, rows_json};
use super::{POLL, QUERY_WAIT, STRIP};
use crate::agent_steps::AgentState;

/// Waits for the user to leave the cell they are typing in: a query would
/// close it under them.
async fn cell_left(tab: &Entity<QueryTab>, cx: &mut AsyncApp) -> Result<(), AgentError> {
    let begun = Instant::now();
    while cx.update(|cx| tab.read(cx).results_controls().read(cx).agent_user_typing(cx)) {
        if begun.elapsed() >= QUERY_WAIT {
            return Err(err(Code::UnsavedChanges, "The user is typing in this table, so the query did not run.").hint("tell the user; call again once they have left the cell"));
        }
        sleep(cx, POLL).await;
    }
    Ok(())
}

fn not_queried(why: &str) -> String {
    format!("{why}, so this query did not run; call again once the tab has reconnected")
}

pub(super) async fn table_query(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    table_query_unknown_args(args)?;
    let tab = table_tab_to_read(client, args, t, cx)?;
    // Nothing runs in a tab beside a run or a page of its rows.
    let (running, paging) = cx.update(|cx| {
        let t = tab.read(cx);
        (t.is_running() || t.is_table_run_waiting(cx), t.is_paging(cx))
    });
    if running {
        return Err(busy("the tab is running a statement or a query of its table already waits, so this query did not run; wait for it, then call again"));
    }
    if paging {
        return Err(busy("the tab is still loading more rows, so the query did not run; wait for them (table_read says still_loading), or the user can stop it with Esc"));
    }
    if let Some(why) = cx.update(|cx| tab.update(cx, |t, cx| t.hold_send(cx))) {
        return Err(busy(not_queried(why)));
    }
    let filters = filters_arg(args)?;
    let sorts = sorts_arg(args)?;
    let limit = limit_arg(args)?;
    cell_left(&tab, cx).await?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let name = cx.update(|cx| name_of(&tab, cx));
    let what = match (&filters, &sorts) {
        (Some((f, _)), _) if !f.is_empty() => format!("Filtered {name}"),
        (_, Some(s)) if !s.is_empty() => format!("Sorted {name}"),
        _ => format!("Queried {name}"),
    };
    // Waiting to be connected: the call connects it.
    if let Some(e) = super::super::reconnect::connect_tab(client, &tab, &reason, t, cx).await {
        return Err(e);
    }
    // Nothing to run it on: said at once, the table left as it is (never
    // the old rows as this query's).
    if let Some(answer) = cx.update(|cx| super::super::session_state::tab_not_connected(&tab, json!([{ "read": "this table query", "why": "not connected: nothing was sent" }]), cx)) {
        return Ok(answer);
    }
    cx.update(|cx| unchanged(client, args, &tab, Call::Query, cx))?;
    let stop = cx.update(|cx| tab.read(cx).stop_id());
    let (step, ix) = begin_step(client, &tab, &what, &reason, STRIP, AgentState::Working("Querying a table".into()), cx)?;
    if let Err(e) = ensure_rows(&tab, t, cx).await {
        finish(&tab, ix, Some("failed".into()), cx);
        return Err(e);
    }
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    // They may have begun typing since: nothing is awaited between this and
    // the query.
    if let Err(e) = cell_left(&tab, cx).await {
        finish(&tab, ix, Some("not run".into()), cx);
        return Err(e);
    }
    // While the call waited the tab may have gone to another table.
    if cx.update(|cx| tab.read(cx).stop_id()) != stop {
        finish(&tab, ix, Some("not run".into()), cx);
        return Err(err(Code::TabChanged, "The tab shows another table now: nothing was run.").hint("read it with table_read, then call again"));
    }
    // Nor into a tab without its session: it would set the query and send
    // nothing.
    if let Some(why) = cx.update(|cx| tab.update(cx, |t, cx| t.hold_send(cx))) {
        finish(&tab, ix, Some("not run".into()), cx);
        return Err(busy(not_queried(why)));
    }
    let before = cx.update(|cx| controls.read(cx).agent_grid());
    cx.update(|cx| super::super::session_state::news::agent_did(client, jnana_connections::acts::Did::Queried, tab.entity_id(), cx));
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
    let (unfinished, held, problem, after) = cx.update(|cx| {
        let f = tab.read(cx);
        (on_the_way(&tab, cx), f.is_table_run_waiting(cx), f.load_problem(), controls.read(cx).agent_grid())
    });
    if unfinished {
        finish(&tab, ix, Some("still running".into()), cx);
        let message = match held {
            true => "The query waits for an edit's statement to finish, then runs by itself in the tab: it has not run yet. Read it with table_read.",
            false => "The query hasn't finished: it runs or waits for its connection in the tab, and will show there. Read it with table_read; no rows are given until then.",
        };
        return Ok(json!({ "step": step, "status": "running", "message": message }));
    }
    if let Some(problem) = problem {
        finish(&tab, ix, Some("failed".into()), cx);
        return Ok(json!({ "step": step, "status": "failed", "message": problem.copy_text() }));
    }
    // No new rows came: never the old ones as this query's.
    if after == before {
        finish(&tab, ix, Some("not run".into()), cx);
        return Ok(json!({ "step": step, "status": "not_run", "message": "The query did not run: something in the tab waits for the user (a question, or a reconnect). Its filter and sort are set; call again once that is answered." }));
    }
    // Its own change of the query never stops its next call.
    cx.update(|cx| absorb(client, &tab, cx));
    let mut out = rows_json(client, &tab, 0, max_rows(args), cx);
    finish(&tab, ix, Some(format!("{} rows", out["shown"])), cx);
    calm_strip_table(client, &tab, step, cx);
    out["step"] = json!(step);
    Ok(out)
}

pub(super) async fn table_read(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab_to_read(client, args, t, cx)?;
    let offset = args.get("offset").and_then(Value::as_u64).map_or(0, |n| n as usize);
    // Stuck fix: on a lost or connecting connection, rows already in the
    // tab are read from it, said as such; only a new fetch answers
    // not_connected or reconnecting at once, never a silent wait.
    if !cx.update(|cx| tab.read(cx).results_controls().read(cx).agent_ready())
        && let Some(e) = super::super::reconnect::connect_tab(client, &tab, str_arg(args, "reason").unwrap_or(""), t, cx).await
    {
        return Err(e);
    }
    let down = cx.update(|cx| super::super::session_state::tab_not_connected(&tab, json!([{ "read": "the table's rows", "why": "not connected: nothing was sent" }]), cx));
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

pub(super) async fn table_mark(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab(client, args, t, cx)?;
    if let Some(answer) = cannot_load(client, args, &tab, t, cx).await {
        return answer;
    }
    ensure_rows(&tab, t, cx).await?;
    settled(&tab, cx).await?;
    let named = rows_arg(args)?;
    let rows = cx.update(|cx| {
        let shown = tab.read(cx).results_controls().read(cx).agent_rows(usize::MAX, cx);
        named
            .iter()
            .map(|row| match row {
                Named::Number(n) => Ok(*n),
                Named::Key(key) => row_by_key("rows", key, shown.as_ref().ok_or_else(|| bad_args("rows", "the tab shows no rows yet"))?),
            })
            .collect::<Result<Vec<_>, AgentError>>()
    })?;
    let by_number = named.iter().any(|row| matches!(row, Named::Number(_)));
    let agent = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client)).unwrap_or_else(|| "Agent".into());
    let note = str_arg(args, "note").map(|n| (agent, n.chars().take(600).collect::<String>()));
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let title = if rows.is_empty() { "Cleared the marks".to_string() } else { format!("Marked {} rows", rows.len()) };
    let keys = cx.update(|cx| keys_of_rows(&tab, &rows, cx));
    cx.update(|cx| unchanged(client, args, &tab, Call::Mark { keys: &keys, by_number }, cx))?;
    let (step, ix) = begin_step(client, &tab, &title, &reason, STRIP, AgentState::Idle, cx)?;
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let r = cx.update(|cx| controls.update(cx, |c, cx| c.agent_mark(&rows, note, cx)));
    finish(&tab, ix, r.as_ref().err().map(|_| "failed".to_string()), cx);
    r.map_err(tab_refusal)?;
    let (tab_state, transaction) = cx.update(|cx| {
        let tab_state = state_json(client, &tab, cx);
        (tab_state, transaction_of(&tab, &me_and_session(client, cx).1, cx))
    });
    Ok(json!({ "step": step, "marked": rows.len(), "tab_state": tab_state, "transaction": transaction }))
}
