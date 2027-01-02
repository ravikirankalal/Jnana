//! Getting hold of the table tab a call works on: which one, whose the run it
//! causes is, and waiting until its rows are there.
//!
//! Not here: what is read from the tab once reached (`state`, `told`), what
//! the calls do (`look`, `edit`, `undo`, `end`).

use std::time::{Duration, Instant};

use gpui_kit::{App, AppContext as _, AsyncApp, Entity};
use jnana_query::{LoadProblemKind, QueryTab};
use serde_json::{Value, json};

use super::super::errors::{AgentError, Code, bad_args, busy, err, window_gone};
use super::super::file_tools::{readable_file, show};
use super::super::tools::{Res, clock_now, sleep, str_arg, waited_since};
use super::super::{ClientId, Hub, Target};
use super::{POLL, QUERY_WAIT};

/// What to do when the table tab isn't there: the agent opens one itself.
const NO_TABLE_TAB: &str = "open it with open_table { table, connection }; list_tabs shows the open ones with kind table";

/// Who the table queries of a call are for, and why.
pub(in crate::agents) fn run_note(client: ClientId, args: &Value, cx: &gpui_kit::App) -> Option<jnana_db::AgentNote> {
    let hub = Hub::try_global(cx)?;
    let name = hub.read(cx).client_name(client)?;
    Some(jnana_db::AgentNote {
        name: name.as_str().into(),
        reason: str_arg(args, "reason").filter(|r| !r.is_empty()).map(Into::into),
        agent_name: hub.read(cx).agent_label(client).map(|l| l.as_str().into()),
        code: super::super::code::step_ref_of(args, cx),
        session: hub.read(cx).session_token(client).map(Into::into),
        may_write: false,
    })
}

/// A table tab the agent may use (one the user has open, or one it
/// opened), in front and counted as the agent's.
pub(super) fn table_tab(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Entity<QueryTab>, AgentError> {
    let tab = table_tab_to_read(client, args, t, cx)?;
    cx.update(|cx| super::super::claim_file(client, &tab, cx))?;
    Ok(tab)
}

/// A table tab to read or query, in front: reading never takes it from
/// the user (list_tabs keeps opened_by the user); only marking and editing
/// do. Its connection must not be another agent's (connection_busy).
pub(super) fn table_tab_to_read(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Entity<QueryTab>, AgentError> {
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
        // A run already waiting is whoever's asked for it.
        if !tab.read(cx).is_table_run_waiting(cx)
            && let Some(note) = run_note(client, args, cx)
        {
            tab.update(cx, |t, _| t.set_agent_table_run(note));
        }
    });
    // The user is typing in a cell: nothing moves in front of them.
    let busy_with_user = cx.update(|cx| tab.read(cx).results_controls().read(cx).agent_user_typing(cx));
    if !busy_with_user {
        show(&tab, t, cx)?;
    }
    if let Some(connection) = cx.update(|cx| tab.read(cx).connection(cx)) {
        cx.update(|cx| super::super::check_hold(client, connection, cx))?;
    }
    Ok(tab)
}

/// Whether a run of the tab is under way or to come: running, waiting for its
/// connection, or waiting for an edit's statement. Its rows aren't there yet.
pub(super) fn on_the_way(tab: &Entity<QueryTab>, cx: &App) -> bool {
    let tab = tab.read(cx);
    tab.is_running() || tab.is_waiting_for_connection() || tab.is_table_run_waiting(cx)
}

/// Rows still on their way make row numbers and values unreliable: waits for
/// them before anything is named or changed.
pub(super) async fn settled(tab: &Entity<QueryTab>, cx: &mut AsyncApp) -> Result<(), AgentError> {
    let begun = Instant::now();
    while cx.update(|cx| on_the_way(tab, cx)) {
        if begun.elapsed() >= QUERY_WAIT {
            return Err(busy("the table query hasn't finished (it runs, or waits for an edit's statement), so nothing was run; call again once table_read shows its rows"));
        }
        sleep(cx, POLL).await;
    }
    Ok(())
}

/// Waits for the tab's run, once it has started (or didn't within 800 ms).
/// A run waiting for its connection or an edit's statement counts as
/// started.
pub(super) async fn wait_run(tab: &Entity<QueryTab>, cx: &mut AsyncApp) {
    let begun = Instant::now();
    let mut started = false;
    loop {
        sleep(cx, Duration::from_millis(50)).await;
        let running = cx.update(|cx| on_the_way(tab, cx));
        started |= running;
        if (started && !running) || (!started && begun.elapsed() > Duration::from_millis(800)) || begun.elapsed() > QUERY_WAIT {
            break;
        }
    }
}

/// Waits for the query a table tab started by being opened again for this
/// call (`tab_return`), so the call doesn't find it in its own way: at most
/// the call's `wait_ms` (else [`QUERY_WAIT`]); past it the call answers as it
/// would have. `Some`: the call's answer, when the user took that query back
/// (Esc) or something stopped the call meanwhile. A closed tab is left to
/// the call, which says so.
pub(in crate::agents) async fn first_query(client: ClientId, tab: &Entity<QueryTab>, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    let wait = args.get("wait_ms").and_then(Value::as_u64).map_or(QUERY_WAIT, Duration::from_millis);
    let ticket = cx.update(|cx| super::super::halt::ticket(client, args, &[], Some(tab), cx));
    let begun = Instant::now();
    let mut started = false;
    let stopped = loop {
        if let Some(why) = cx.update(|cx| ticket.stopped(t, cx)) {
            break Some(why);
        }
        let running = cx.update(|cx| on_the_way(tab, cx));
        started |= running;
        // It starts a frame after the tab opens.
        if (!running && (started || begun.elapsed() > Duration::from_millis(800))) || begun.elapsed() >= wait {
            break None;
        }
        sleep(cx, POLL).await;
    };
    let open = cx.update(|cx| t.startup.read(cx).workspace().is_some_and(|ws| ws.read(cx).shared_files(cx).contains(tab)));
    if !open {
        return None;
    }
    // Ended with no rows and nothing wrong said, or cancelled: the user's.
    let taken_back = started
        && cx.update(|cx| {
            let f = tab.read(cx);
            !on_the_way(tab, cx) && !f.results_controls().read(cx).agent_ready() && f.load_problem().is_none_or(|p| p.kind == LoadProblemKind::Cancelled)
        });
    let why = stopped.or(taken_back.then_some("the user cancelled the query the reopened table started"))?;
    let tab_state = cx.update(|cx| super::state::state_json(client, tab, cx));
    Some(Ok(json!({ "status": "not_run", "message": format!("Nothing of this call was run: {why}."), "tab_state": tab_state })))
}

/// The not_connected answer when the tab's rows aren't loaded and can't be
/// without the user, or while its connection is lost or connecting. A tab
/// waiting to be connected is connected first: the agent's call asks.
pub(super) async fn cannot_load(client: ClientId, args: &Value, tab: &Entity<QueryTab>, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    if !cx.update(|cx| tab.read(cx).results_controls().read(cx).agent_ready())
        && let Some(e) = super::super::reconnect::connect_tab(client, tab, str_arg(args, "reason").unwrap_or(""), t, cx).await
    {
        return Some(Err(e));
    }
    cx.update(|cx| {
        if tab.read(cx).results_controls().read(cx).agent_ready() {
            return None;
        }
        super::super::session_state::tab_not_connected(tab, json!([{ "read": "the table's rows", "why": "not connected: nothing was sent" }]), cx).map(Ok)
    })
}

/// The table's own rows on show (not the user's statement's): runs the
/// table query when they aren't, then waits for the edit check.
pub(super) async fn ensure_rows(tab: &Entity<QueryTab>, t: &Target, cx: &mut AsyncApp) -> Result<(), AgentError> {
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    if !cx.update(|cx| controls.read(cx).agent_ready()) {
        // A tab without its session loads nothing: said, not "try again".
        if let Some(why) = cx.update(|cx| tab.update(cx, |t, cx| t.hold_send(cx))) {
            return Err(busy(format!("{why}, so the table's rows weren't read; call again once the tab has reconnected")));
        }
        cx.update_window(t.window, |_, window, cx| controls.update(cx, |c, cx| c.agent_show_table(window, cx))).map_err(window_gone)?;
        wait_run(tab, cx).await;
    }
    let begun = clock_now(cx);
    // Only a drawn Edit toggle starts the edit check: asked for here, so a
    // tab nothing drew has its key columns too. Reads go on without them.
    while cx.update(|cx| check_pending(tab, false, cx)) && waited_since(begun, cx) < Duration::from_secs(5) {
        sleep(cx, Duration::from_millis(50)).await;
    }
    if cx.update(|cx| controls.read(cx).agent_ready()) { Ok(()) } else { Err(err(Code::Timeout, "the table's rows didn't load; try again")) }
}

/// Starts the edit check if it isn't under way, and says whether its answer
/// is still to come.
fn check_pending(tab: &Entity<QueryTab>, retry: bool, cx: &mut App) -> bool {
    let controls = tab.read(cx).results_controls().clone();
    controls.update(cx, |c, cx| {
        c.agent_check_edit(retry, cx);
        c.agent_edit_check_pending()
    })
}

/// Waits for the edit check's answer before a change is planned: a change is
/// never refused for an answer that hasn't come. One that failed before is
/// asked again.
pub(super) async fn edit_checked(client: ClientId, args: &Value, tab: &Entity<QueryTab>, t: &Target, cx: &mut AsyncApp) -> Result<(), AgentError> {
    let ticket = cx.update(|cx| super::super::halt::ticket(client, args, &[], Some(tab), cx));
    let begun = clock_now(cx);
    // As long as the call gives its other waits.
    let wait = args.get("wait_ms").and_then(Value::as_u64).map_or(QUERY_WAIT, Duration::from_millis);
    let mut retry = true;
    while cx.update(|cx| check_pending(tab, std::mem::take(&mut retry), cx)) {
        if let Some(why) = cx.update(|cx| ticket.stopped(t, cx)) {
            return Err(busy(format!("{why}, so nothing was run")));
        }
        if waited_since(begun, cx) >= wait {
            return Err(err(Code::Timeout, "nothing was run: the check whether this table's rows can be edited (a read of its columns) hasn't answered yet; call again"));
        }
        sleep(cx, POLL).await;
    }
    Ok(())
}
