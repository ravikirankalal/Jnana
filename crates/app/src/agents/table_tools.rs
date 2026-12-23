//! The agent in a table tab (phase 9c, docs/PHASE9.md, board "The agent in
//! a table tab"; docs/PHASE32.md section 8): it filters, sorts and limits
//! with the tab's own table query, reads and marks rows, and changes them
//! under the terminal's rules (the write card or Always allow, held while
//! the user's transaction is open), ending its own transaction with
//! `table_commit` or `table_rollback`. Each is a step, in front, with the
//! agent's strip, and every answer carries `tab_state`.
//!
//! Not here: the grid's side of an edit (`jnana_query`), the `tab_state`
//! shape and version (`tab_state.rs`), what a commit or rollback answers
//! (`table_end.rs`).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{App, AppContext as _, AsyncApp, Entity, EntityId, Global, WeakEntity};
use jnana_query::{AgentAdded, AgentCard, AgentCell, AgentEdit, AgentFilter, AgentOutcome, AgentRunRefused, EndedBy, LastEnd, PendingChange, PendingState, PlannedEdit, QueryTab, TableRows, filter_op};
use jnana_ui::AppPrefs;
use jnana_ui::system::WriteAnswer;
use serde_json::{Value, json};

use super::access::AgentAccess;
use super::errors::{AgentError, Code, bad_args, busy, err, tab_refusal, window_gone};
use super::file_tools::{begin_step, finish, name_of, readable_file, show};
use super::tab_state::{self, Call, RowKey, Snapshot, TabChange, TabState, Versions, Waiting, Who};
use super::table_end;
use super::tools::{Res, sleep, str_arg};
use super::{ClientId, Hub, Target};
use crate::agent_steps::AgentState;

pub const TOOLS: [&str; 6] = ["table_query", "table_read", "table_mark", "table_edit", "table_commit", "table_rollback"];

/// Rows the tools return by default.
const ROWS: usize = 50;
/// How long `table_query` waits for the rows.
const QUERY_WAIT: Duration = Duration::from_secs(30);
/// How long a write waits for the user (their Commit, or their Allow) when
/// the call gives no `wait_ms`, as in a terminal.
const ANSWER_WAIT: Duration = Duration::from_secs(10 * 60);
const POLL: Duration = Duration::from_millis(50);
const STRIP: &str = "is working in this table. You can filter, sort and edit too.";
const ALL_ROLLED_BACK: &str = "Everything in this transaction was rolled back; nothing is changed.";
/// Said after a failure, not after the user's Stop.
const SEND_AGAIN: &str = "failed says why: fix that before sending any of undone again.";
/// Said after the user's Deny or Stop.
const STOPPED_NEXT: &str = " Don't send it again unless they ask.";

pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    let mut result = match tool {
        "table_query" => table_query(client, args, t, cx).await,
        "table_read" => table_read(client, args, t, cx).await,
        "table_mark" => table_mark(client, args, t, cx).await,
        "table_edit" => table_edit(client, args, t, cx).await,
        "table_commit" => table_finish(client, args, true, t, cx).await,
        "table_rollback" => table_finish(client, args, false, t, cx).await,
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
        cx.update(|cx| super::check_hold(client, connection, cx))?;
    }
    Ok(tab)
}

/// Whether a run of the tab is under way or to come: running, waiting for its
/// connection, or waiting for an edit's statement. Its rows aren't there yet.
fn on_the_way(tab: &Entity<QueryTab>, cx: &App) -> bool {
    let tab = tab.read(cx);
    tab.is_running() || tab.is_waiting_for_connection() || tab.is_table_run_waiting(cx)
}

/// Rows still on their way make row numbers and values unreliable: waits for
/// them before anything is named or changed.
async fn settled(tab: &Entity<QueryTab>, cx: &mut AsyncApp) -> Result<(), AgentError> {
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
async fn wait_run(tab: &Entity<QueryTab>, cx: &mut AsyncApp) {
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
    let tab_state = cx.update(|cx| state_json(client, tab, cx));
    let me = cx.update(|cx| me_and_session(client, cx).1);
    let mut out = cx.update(|cx| {
        let controls = tab.read(cx).results_controls().clone();
        let c = controls.read(cx);
        match c.agent_rows(offset.saturating_add(max), cx) {
            None => json!({ "rows": [], "returned": 0, "shown": 0 }),
            Some(r) => {
                // The rows hold the new values of uncommitted changes;
                // `uncommitted` marks those rows.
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
                    "uncommitted": pending_rows,
                    "empty": r.empty,
                    "uncommitted_changes": pending_json(&c.agent_pending_changes(cx), &me),
                });
                page(&mut out, offset, r.shown, r.truncated, c.query().limit);
                // Added rows are named too, by number "new3".
                let added: serde_json::Map<String, Value> = r.added.iter().map(|(row, id)| (row.to_string(), json!(new_name(*id)))).collect();
                if !added.is_empty() {
                    out["added"] = Value::Object(added);
                }
                if let Some(after) = c.agent_after_save(cx) {
                    add_after_save(&mut out, &after);
                }
                if let Some(end) = c.agent_last_end() {
                    out["last_end"] = end_json(end, &me);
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
    });
    out["tab_state"] = tab_state;
    out["transaction"] = cx.update(|cx| transaction_of(tab, &me, cx));
    let coming = cx.update(|cx| on_the_way(tab, cx));
    if coming {
        out["rows_match_sql"] = json!(false);
        out["note"] = json!("The table query hasn't finished (it runs, or waits for an edit's statement): don't act on these rows or their numbers, read again.");
    } else {
        for change in out.get_mut("uncommitted_changes").and_then(Value::as_array_mut).into_iter().flatten() {
            if change["row"].is_null() {
                change["in_results"] = json!(false);
            }
        }
        // The row numbers this session holds are now these.
        cx.update(|cx| {
            let session = me_and_session(client, cx).1;
            cx.default_global::<Watched>().0.entry(tab.entity_id()).or_default().0.gave_rows(&session);
        });
    }
    out
}

/// The uncommitted changes, cell by cell: row (a shown row's number),
/// column, old → new, whose ("you": the agent of session `me`), and where
/// each stands: run in the open transaction, running, or kept and not run.
fn pending_json(changes: &[PendingChange], me: &str) -> Value {
    json!(changes
        .iter()
        .map(|p| {
            let mut change = json!({
                "id": format!("c{}", p.id),
                "kind": p.kind,
                "row": p.row,
                "column": p.column,
                "old": p.old,
                "new": p.new,
                "by": who(p).told(me),
                "state": match p.state {
                    PendingState::Ran => "ran",
                    PendingState::Running => "running",
                    PendingState::NotRun => "not_run",
                },
            });
            if let Some(id) = p.new_row {
                change["added"] = json!(new_name(id));
            }
            // With no row number, its key names it.
            if p.row.is_none() && !p.key.is_empty() {
                change["key"] = object(&p.key);
            }
            change
        })
        .collect::<Vec<_>>())
}

/// How the tab's last transaction ended, as told to the agent of session
/// `me`: `end`, `by` ("you", "user", "jnana" or an agent), `cause` when
/// Jnana ended it, `at` and the `rows` it held.
fn end_json(end: &LastEnd, me: &str) -> Value {
    let by = match &end.by {
        EndedBy::User => "user".to_string(),
        EndedBy::Jnana => "jnana".to_string(),
        EndedBy::Agent { session, name } => Who::Agent { session: session.clone(), name: name.clone() }.told(me),
    };
    let mut out = json!({ "end": end.end, "by": by, "at": end.at, "rows": end.rows });
    if let Some(cause) = end.cause {
        out["cause"] = json!(cause);
    }
    out
}

/// How added row `id` is named to an agent.
fn new_name(id: usize) -> String {
    format!("new{id}")
}

/// The number in "new3".
fn new_number(name: &str) -> Option<usize> {
    name.trim().strip_prefix("new")?.parse().ok()
}

fn who(change: &PendingChange) -> Who {
    match (&change.session, &change.by) {
        (Some(session), Some(name)) => Who::Agent { session: session.clone(), name: name.clone() },
        _ => Who::User,
    }
}

/// Each table tab's version, and what it held at the last look.
#[derive(Default)]
struct Watched(HashMap<EntityId, (Versions, Snapshot)>);
impl Global for Watched {}

/// Each agent's table calls under way: `stop` raises their flags.
#[derive(Default)]
struct Stops(HashMap<ClientId, Vec<UnderWay>>);
impl Global for Stops {}

#[derive(Clone)]
struct UnderWay {
    flag: Rc<Cell<bool>>,
    session: String,
    tab: WeakEntity<QueryTab>,
    /// Its action in the tab's journal, once it has one.
    action: Rc<Cell<Option<u32>>>,
    /// The stop was the user's.
    by_user: Rc<Cell<bool>>,
    /// Its write is held for the user's Commit or Roll back.
    held: Rc<Cell<bool>>,
}

/// Whether a call of `client`'s already holds a write for the user in `tab`.
fn another_held(client: ClientId, tab: &Entity<QueryTab>, cx: &mut App) -> bool {
    let id = tab.entity_id();
    cx.default_global::<Stops>().0.get(&client).is_some_and(|calls| calls.iter().any(|c| c.held.get() && Rc::strong_count(&c.flag) > 1 && c.tab.entity_id() == id))
}

/// The strip over `tab` offers Stop while a call that waits or runs there can
/// be stopped.
fn refresh_stop(tab: &Entity<QueryTab>, cx: &mut App) {
    let id = tab.entity_id();
    let live = cx.default_global::<Stops>().0.values().flatten().any(|c| Rc::strong_count(&c.flag) > 1 && c.tab.entity_id() == id);
    tab.update(cx, |t, cx| t.set_agent_stoppable(live, cx));
}

/// The user's Stop on the strip or in Activity: every agent's call under way
/// in `tab` is to stop, whatever it waits for or runs. False when none was.
pub fn user_stop(tab: &Entity<QueryTab>, cx: &mut App) -> bool {
    let id = tab.entity_id();
    let mut found = false;
    for call in cx.default_global::<Stops>().0.values().flatten() {
        if Rc::strong_count(&call.flag) > 1 && call.tab.entity_id() == id {
            call.by_user.set(true);
            call.flag.set(true);
            found = true;
        }
    }
    found
}

/// The agent's `stop`: `None` when it had no table call under way. They are
/// now to stop (the card goes, the wait ends, the statement is cancelled);
/// `Some(true)`: a statement of its runs beside the user's changes, which a
/// cancel would cost, so it is not cancelled.
pub(super) fn stop(client: ClientId, cx: &mut App) -> Option<bool> {
    let calls = cx.default_global::<Stops>().0.remove(&client).unwrap_or_default();
    let mut found = None;
    for call in calls {
        // A flag only this list holds is a call that has ended.
        if Rc::strong_count(&call.flag) < 2 {
            continue;
        }
        call.flag.set(true);
        let beside = call.action.get().zip(call.tab.upgrade()).is_some_and(|(id, tab)| {
            let controls = tab.read(cx).results_controls().read(cx);
            controls.agent_outcome(id) == AgentOutcome::Sending && !controls.agent_owns_all(&call.session)
        });
        found = Some(found.unwrap_or(false) || beside);
    }
    found
}

fn under_way(client: ClientId, tab: &Entity<QueryTab>, cx: &mut App) -> UnderWay {
    let session = me_and_session(client, cx).1;
    let call = UnderWay { flag: Rc::default(), session, tab: tab.downgrade(), action: Rc::default(), by_user: Rc::default(), held: Rc::default() };
    let mine = cx.default_global::<Stops>().0.entry(client).or_default();
    mine.retain(|c| Rc::strong_count(&c.flag) > 1);
    mine.push(call.clone());
    tab.update(cx, |t, cx| t.set_agent_stoppable(true, cx));
    call
}

fn key_of(change: &PendingChange) -> RowKey {
    change.key.clone()
}

fn waiting(change: &PendingChange) -> Waiting {
    Waiting { kind: change.kind, row: change.row, key: key_of(change), by: who(change), new_row: change.new_row }
}

fn snapshot(tab: &Entity<QueryTab>, cx: &App) -> Snapshot {
    let controls = tab.read(cx).results_controls().read(cx);
    let q = controls.query();
    Snapshot {
        changes: controls.agent_pending_changes(cx).iter().map(|c| (waiting(c), c.column.clone(), c.new.clone())).collect(),
        query: [format!("{:?} {}", q.filters, q.any), format!("{:?}", q.sorts), format!("{:?}", q.limit)],
        editing: controls.agent_editing(),
        ends: controls.agent_ends(),
        struck: controls.agent_committed_shown(cx).1,
        // Which server session the tab's connection slot is: another one in
        // the same slot is a reconnect.
        server: tab.read(cx).session_key_or_primary(cx).and_then(|key| Some((format!("{key:?}"), jnana_query::txn::session_pid(key, cx)?))),
        grid: controls.agent_grid().map(|id| id.as_u64()),
    }
}

/// Takes note of what changed in the tab since the last look; what is gone
/// is told as `by_gone`'s.
fn observe(tab: &Entity<QueryTab>, by_gone: &Who, cx: &mut App) {
    let mut now = snapshot(tab, cx);
    let (versions, last) = cx.default_global::<Watched>().0.entry(tab.entity_id()).or_default();
    // With no grid for a moment, the next one is still another.
    now.grid = now.grid.or(last.grid);
    for (by, change) in tab_state::changed(last, &now, by_gone) {
        versions.record(by, change);
    }
    *last = now;
}

/// The name the user knows the agent by, and its session's key.
fn me_and_session(client: ClientId, cx: &App) -> (String, String) {
    let hub = Hub::global(cx).read(cx);
    (hub.agent_label(client).unwrap_or_else(|| "Agent".into()), hub.session_token(client).unwrap_or_default())
}

/// `tab_state` of `tab` as told to `client`, which has now seen it.
pub(super) fn state_json(client: ClientId, tab: &Entity<QueryTab>, cx: &mut App) -> Value {
    let session = me_and_session(client, cx).1;
    observe(tab, &Who::User, cx);
    let f = tab.read(cx);
    let controls = f.results_controls().read(cx);
    let changes = controls.agent_pending_changes(cx);
    let production = f
        .connection(cx)
        .and_then(|id| jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(id))
        .is_some_and(|p| p.environment == Some(jnana_db::Environment::Production));
    let (not_run, open): (Vec<&PendingChange>, Vec<&PendingChange>) = changes.iter().partition(|c| c.state == PendingState::NotRun);
    // Once the user has undone something there, the transaction is theirs.
    let held_by = match controls.agent_users_hand() {
        true => Some(Who::User),
        false => open.iter().find(|c| c.by.is_none()).or_else(|| open.first()).map(|c| who(c)),
    };
    let running = if open.iter().any(|c| c.state == PendingState::Running) {
        Some("edit")
    } else if f.is_running() {
        Some("query")
    } else {
        f.is_paging(cx).then_some("load")
    };
    let (committed_changed, committed_deleted) = controls.agent_committed_shown(cx);
    let q = controls.query();
    let rows = controls.agent_rows(0, cx);
    let query = json!({
        "shown": rows.as_ref().map(|r| r.shown),
        "more_on_server": rows.as_ref().map(|r| r.truncated),
        "filters": q.filters.len(),
        "any": q.any,
        "sort": q.sorts.iter().map(|(c, desc)| json!({ "column": c, "desc": desc })).collect::<Vec<_>>(),
        "limit": q.limit,
    });
    let state = TabState {
        version: 0,
        held_by,
        production,
        edit_mode: controls.agent_editing(),
        not_run_because: controls.agent_stop_cause().map(|why| match why {
            "idle" | "disconnected" | "deadlock" | "commit_unknown" => why,
            _ => "failed",
        }),
        uncommitted: open.iter().map(|c| waiting(c)).collect(),
        not_run: not_run.iter().map(|c| waiting(c)).collect(),
        typing: controls.agent_typing(cx),
        running,
        query: Some(query),
        committed_changed,
        committed_deleted,
    };
    let (versions, _) = cx.default_global::<Watched>().0.entry(tab.entity_id()).or_default();
    versions.told(&session);
    TabState { version: versions.version(), ..state }.json(&session)
}

/// What `client`'s own call changed: recorded as its own, so it never stops
/// it.
fn absorb(client: ClientId, tab: &Entity<QueryTab>, cx: &mut App) {
    let (name, session) = me_and_session(client, cx);
    let mut now = snapshot(tab, cx);
    let (versions, last) = cx.default_global::<Watched>().0.entry(tab.entity_id()).or_default();
    now.grid = now.grid.or(last.grid);
    let me = Who::Agent { session, name };
    for (who, change) in tab_state::changed(last, &now, &me) {
        // A run of the query may be the user's: it is never taken as known
        // for row numbers.
        let who = if change == TabChange::Rerun { who } else { me.clone() };
        versions.record(who, change);
    }
    *last = now;
}

/// The `transaction` of `tab`, as told to the agent of session `me`.
fn transaction_of(tab: &Entity<QueryTab>, me: &str, cx: &App) -> Value {
    let controls = tab.read(cx).results_controls().read(cx);
    let mut out = transaction_json(&controls.agent_pending_changes(cx), me, controls.agent_users_hand());
    if out["open"] == json!(true) {
        if let Some(left) = controls.agent_rollback_in(cx) {
            out["rollback_in_s"] = json!(left.as_secs());
        }
        if let Some(since) = controls.agent_since(cx) {
            out["since"] = json!(since);
        }
    }
    out
}

/// The `transaction` of a table tab's grid edits for `list_tabs`; `None` when
/// they hold none (the tab's own session then says).
pub(super) fn listed_transaction(client: ClientId, tab: &Entity<QueryTab>, cx: &App) -> Option<Value> {
    let out = transaction_of(tab, &me_and_session(client, cx).1, cx);
    (out["open"] == json!(true)).then_some(out)
}

/// The transaction of the tab's edits. `users_hand`: the user has undone
/// something in it, so it is theirs too. A failed statement rolls it back,
/// so one that is open is never aborted.
fn transaction_json(changes: &[PendingChange], me: &str, users_hand: bool) -> Value {
    let open: Vec<&PendingChange> = changes.iter().filter(|c| c.state != PendingState::NotRun).collect();
    if open.is_empty() {
        return json!({ "open": false });
    }
    let mut counts = serde_json::Map::new();
    for c in &open {
        let n = counts.entry(who(c).told(me)).or_insert(json!(0));
        *n = json!(n.as_u64().unwrap_or(0) + 1);
    }
    let waits = users_hand || counts.keys().any(|k| k != "you");
    json!({ "open": true, "status": "open", "changes": counts, "waits_for_user": waits, "next": if waits { "wait_transaction" } else { "table_commit" } })
}

/// The call runs nothing when what it depends on changed since the agent
/// looked (`tab_changed`).
fn unchanged(client: ClientId, args: &Value, tab: &Entity<QueryTab>, call: Call<'_>, cx: &mut App) -> Result<(), AgentError> {
    let session = me_and_session(client, cx).1;
    observe(tab, &Who::User, cx);
    let expect = args.get("expect_version").and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())));
    let (versions, _) = cx.default_global::<Watched>().0.entry(tab.entity_id()).or_default();
    let Err(changed) = versions.check(&session, call, expect) else { return Ok(()) };
    let state = state_json(client, tab, cx);
    Err(err(Code::TabChanged, "The table tab changed since you looked: nothing was run.")
        .hint("read tab_state and changed_since (table_read's last_end says how a transaction ended), then call again")
        .with(json!({ "tab_state": state, "changed_since": changed })))
}

/// What the grid holds after edits ran: `after_edit`, and `rows_match_sql`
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
    ] {
        if !rows.is_empty() {
            v.insert(key.into(), json!(rows));
        }
    }
    if !v.is_empty() {
        out["after_edit"] = Value::Object(v);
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
fn rows_arg(args: &Value) -> Result<Vec<Named<'_>>, AgentError> {
    let wrong = || bad_args("rows", "\"rows\" holds 0-based shown row numbers or {\"key\": {column: value}} (added rows can't be marked)");
    match args.get("rows") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| match v {
                Value::Object(o) => o.get("key").and_then(Value::as_object).map(Named::Key).ok_or_else(wrong),
                v => v.as_u64().map(|n| Named::Number(n as usize)).ok_or_else(wrong),
            })
            .collect(),
        Some(_) => Err(bad_args("rows", "\"rows\" is a list of row numbers or keys")),
    }
}

/// How `table_mark` names a row.
#[derive(Debug)]
enum Named<'a> {
    Number(usize),
    Key(&'a serde_json::Map<String, Value>),
}

/// The shown row with `key`, which must give every key column.
fn row_by_key(field: &str, key: &serde_json::Map<String, Value>, shown: &TableRows) -> Result<usize, AgentError> {
    let wanted: Vec<(usize, Option<String>)> = shown
        .keys
        .iter()
        .map(|k| {
            let given = key.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).ok_or_else(|| bad_args(field, format!("\"key\" needs every key column: {}", shown.keys.join(", "))))?;
            let column = shown.columns.iter().position(|c| c.eq_ignore_ascii_case(k)).ok_or_else(|| bad_args(field, format!("no column {k} in the table")))?;
            Ok((column, value_of(given.1)))
        })
        .collect::<Result<_, AgentError>>()?;
    shown
        .rows
        .iter()
        .position(|r| wanted.iter().all(|(i, v)| r.get(*i) == Some(v)))
        .ok_or_else(|| bad_args(field, "not among the rows shown: filter for it first"))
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
        (t.is_running() || t.is_table_run_waiting(cx), t.is_paging(cx))
    });
    if running {
        return Err(busy("the tab is running a statement or a query of its table already waits, so this query did not run; wait for it, then call again"));
    }
    if paging {
        return Err(busy("the tab is still loading more rows, so the query did not run; wait for them (table_read says still_loading), or the user can stop it with Esc"));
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
    if let Some(e) = super::reconnect::connect_tab(client, &tab, &reason, cx).await {
        return Err(e);
    }
    // Nothing to run it on: said at once, the table left as it is (never
    // the old rows as this query's).
    if let Some(answer) = cx.update(|cx| super::session_state::tab_not_connected(&tab, json!([{ "read": "this table query", "why": "not connected: nothing was sent" }]), cx)) {
        return Ok(answer);
    }
    cx.update(|cx| unchanged(client, args, &tab, Call::Query, cx))?;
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
    let before = cx.update(|cx| controls.read(cx).agent_grid());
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

/// The keys of shown rows `rows`, as the server has them.
fn keys_of_rows(tab: &Entity<QueryTab>, rows: &[usize], cx: &App) -> Vec<RowKey> {
    let Some(shown) = tab.read(cx).results_controls().read(cx).agent_rows(usize::MAX, cx) else { return Vec::new() };
    rows.iter().filter_map(|&row| key_at(&shown, row)).collect()
}

/// The key of shown row `row`.
fn key_at(shown: &TableRows, row: usize) -> Option<RowKey> {
    let values = shown.rows.get(row)?;
    Some(shown.keys.iter().filter_map(|k| shown.columns.iter().position(|c| c.eq_ignore_ascii_case(k)).map(|i| (shown.columns[i].clone(), values[i].clone()))).collect())
}

/// A row a call names, held by what stays the same when the table query runs
/// again: its key, or an added row's number.
enum RowRef {
    Key(RowKey),
    New(usize),
    /// No key to hold it by (past the rows shown): left to the plan to refuse.
    Number(usize),
}

fn row_ref(shown: &TableRows, row: usize) -> RowRef {
    if let Some((_, id)) = shown.added.iter().find(|(at, _)| *at == row) {
        return RowRef::New(*id);
    }
    match key_at(shown, row).filter(|k| !k.is_empty()) {
        Some(key) => RowRef::Key(key),
        None => RowRef::Number(row),
    }
}

/// A JSON value as the grid holds it: text, or NULL.
fn value_of(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        v => Some(v.to_string()),
    }
}

/// The list `args` holds under `name`; empty when it is left out.
fn list_arg<'a>(args: &'a Value, name: &str) -> Result<&'a [Value], AgentError> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(list)) => Ok(list),
        Some(_) => Err(bad_args(name, format!("\"{name}\" is a list"))),
    }
}

/// The change ids of `undo` ("c3").
fn undo_arg(args: &Value) -> Result<Vec<u32>, AgentError> {
    let mut ids = Vec::new();
    for id in list_arg(args, "undo")? {
        let id = id.as_str().and_then(|s| s.trim().strip_prefix('c')).and_then(|s| s.parse().ok()).ok_or_else(|| bad_args("undo", "\"undo\" holds your change ids, \"c3\""))?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// What a `table_edit` call asks for.
struct Asked {
    edit: AgentEdit,
    /// The shown rows it names, for the tab's version.
    rows: Vec<usize>,
    /// Some are named by number, which a new query would move.
    by_number: bool,
    /// Each row `edit` names by number, as it was when the call came.
    named: Vec<(usize, RowRef)>,
}

impl Asked {
    /// The call's changes on the rows as they are now: each row is found
    /// again, never taken from its old place.
    fn now(&self, tab: &Entity<QueryTab>, cx: &App) -> Result<AgentEdit, AgentError> {
        let c = tab.read(cx).results_controls().read(cx);
        let shown = c.agent_rows(usize::MAX, cx).ok_or_else(|| bad_args("cells", "the tab shows no rows yet"))?;
        let gone = || err(Code::TabChanged, "A row this call names is no longer among the rows shown: nothing was run.").hint("read the rows with table_read, filtering for it if needed, and name it by key");
        let at = |row: usize| -> Result<usize, AgentError> {
            match self.named.iter().find(|(r, _)| *r == row).map(|(_, r)| r) {
                Some(RowRef::Key(key)) => (0..shown.rows.len()).find(|&n| key_at(&shown, n).as_ref() == Some(key)).ok_or_else(gone),
                Some(RowRef::New(id)) => c.agent_new_row(*id, cx).ok_or_else(gone),
                Some(RowRef::Number(_)) | None => Ok(row),
            }
        };
        let mut edit = self.edit.clone();
        for cell in &mut edit.cells {
            cell.row = at(cell.row)?;
        }
        for row in &mut edit.delete {
            *row = at(*row)?;
        }
        Ok(edit)
    }
}

/// The card's rows and the rows about to change are the same rows, holding
/// the same: an Allow is never for anything else.
fn as_on_card(card: &PlannedEdit, now: &PlannedEdit) -> bool {
    card.cells.len() == now.cells.len()
        && card.delete.len() == now.delete.len()
        && card.cells.iter().zip(&now.cells).all(|(a, b)| a.key == b.key && a.column == b.column && a.before == b.before)
        && card.delete.iter().zip(&now.delete).all(|(a, b)| a.key == b.key && a.values == b.values)
}

/// `table_edit`'s cells, added rows and deleted rows; each row named by its
/// number, "new3" or its key.
fn edit_arg(args: &Value, tab: &Entity<QueryTab>, cx: &App) -> Result<Asked, AgentError> {
    let (cells, add, delete) = (list_arg(args, "cells")?, list_arg(args, "add")?, list_arg(args, "delete")?);
    if cells.is_empty() && add.is_empty() && delete.is_empty() {
        return Err(bad_args("cells", "give \"cells\" ({row or key, column, value}), \"add\" ({column: value} rows), \"delete\" (rows or keys) or \"undo\" (change ids)"));
    }
    let controls = tab.read(cx).results_controls().read(cx);
    let shown = controls.agent_rows(usize::MAX, cx).ok_or_else(|| bad_args("cells", "the tab shows no rows yet"))?;
    let mut by_number = false;
    // A row named by number, by "new3" or by {column: value} of its key.
    let mut row_of = |field: &str, row: Option<&Value>, key: Option<&Value>| -> Result<usize, AgentError> {
        if let Some(n) = row.and_then(Value::as_u64) {
            by_number = true;
            return Ok(n as usize);
        }
        if let Some(name) = row.and_then(Value::as_str) {
            let id = new_number(name).ok_or_else(|| bad_args(field, format!("\"{name}\" names no row: give a shown row's number, new3 for an added one, or its key")))?;
            return controls.agent_new_row(id, cx).ok_or_else(|| bad_args(field, format!("there is no added row {name} in this tab")));
        }
        let key = key.and_then(Value::as_object).filter(|k| !k.is_empty()).ok_or_else(|| bad_args(field, "each needs \"row\" or \"key\""))?;
        row_by_key(field, key, &shown)
    };
    let mut edit = AgentEdit::default();
    let mut rows = Vec::new();
    for cell in cells {
        let name = cell.get("column").and_then(Value::as_str).ok_or_else(|| bad_args("cells", "each cell needs \"column\""))?;
        let value = cell.get("value").ok_or_else(|| bad_args("cells", "each cell needs \"value\" (null for NULL)"))?;
        let row = row_of("cells", cell.get("row"), cell.get("key"))?;
        rows.push(row);
        edit.cells.push(AgentCell { row, column: name.to_string(), value: value_of(value) });
    }
    for given in delete {
        let row = match given {
            Value::Object(o) => row_of("delete", o.get("row"), o.get("key"))?,
            other => row_of("delete", Some(other), None)?,
        };
        rows.push(row);
        edit.delete.push(row);
    }
    for new in add {
        let new = new.as_object().ok_or_else(|| bad_args("add", "each row of \"add\" is {column: value}"))?;
        edit.add.push(new.iter().map(|(c, v)| (c.clone(), value_of(v))).collect());
    }
    let named = rows.iter().map(|&row| (row, row_ref(&shown, row))).collect();
    Ok(Asked { edit, rows, by_number, named })
}

fn object(values: &[(String, Option<String>)]) -> Value {
    Value::Object(values.iter().map(|(c, v)| (c.clone(), json!(v))).collect())
}

/// Where a call's changes are once they ran, each found by its row's key:
/// never read by the place the row had when the call was planned.
struct Ran {
    /// Per planned cell: what it holds (`None`: it couldn't be read back).
    after: Vec<Option<Option<String>>>,
    /// Per planned cell, then per planned delete: the row's number now.
    cell_rows: Vec<Option<usize>>,
    delete_rows: Vec<Option<usize>>,
    added: Vec<AgentAdded>,
    /// The rows shown are complete, so a row without a number isn't in them.
    settled: bool,
}

/// A call's changes, a row each, with what they held and hold: the cells
/// changed, the rows deleted and the rows added. All carry the call's id,
/// which `undo` takes.
fn changes_json(id: u32, plan: &PlannedEdit, ran: &Ran) -> Value {
    let id = format!("c{id}");
    let mut rows: Vec<(usize, Option<usize>, &RowKey, serde_json::Map<String, Value>, serde_json::Map<String, Value>)> = Vec::new();
    for ((cell, after), row) in plan.cells.iter().zip(&ran.after).zip(&ran.cell_rows) {
        let at = rows.iter().position(|r| r.0 == cell.row).unwrap_or_else(|| {
            rows.push((cell.row, *row, &cell.key, Default::default(), Default::default()));
            rows.len() - 1
        });
        rows[at].3.insert(cell.column.clone(), json!(cell.before));
        if let Some(after) = after {
            rows[at].4.insert(cell.column.clone(), json!(after));
        }
    }
    let updates = rows.into_iter().map(|(_, row, key, before, after)| json!({ "id": id, "kind": "update", "row": row, "key": object(key), "before": before, "after": after }));
    let deletes = plan.delete.iter().zip(&ran.delete_rows).map(|(d, row)| json!({ "id": id, "kind": "delete", "row": row, "key": object(&d.key), "before": object(&d.values) }));
    // A key the server didn't say is null: that row can't be changed again.
    let inserts = ran.added.iter().map(|a| {
        json!({ "id": id, "kind": "insert", "row": a.row, "added": new_name(a.id), "key": a.key.as_deref().map(object), "after": object(&a.values) })
    });
    let mut changes: Vec<Value> = updates.chain(deletes).chain(inserts).collect();
    if ran.settled {
        for change in changes.iter_mut().filter(|c| c["row"].is_null()) {
            change["in_results"] = json!(false);
        }
    }
    json!(changes)
}

/// The changes told as undone or taken back, numbered as their rows are now.
fn renumbered(mut changes: Vec<PendingChange>, tab: &Entity<QueryTab>, cx: &App) -> Vec<PendingChange> {
    let controls = tab.read(cx).results_controls().read(cx);
    for change in &mut changes {
        change.row = controls.agent_row_of_key(&change.key, cx);
    }
    changes
}

/// What a call's changes are, for its step's title: "Edited 2 cells of t".
fn edit_title(plan: &PlannedEdit, table: &str) -> String {
    let part = |n: usize, verb: &str, noun: &str| (n > 0).then(|| format!("{verb} {n} {noun}{}", if n == 1 { "" } else { "s" }));
    let rows = [part(plan.cells.len(), "edited", "cell"), part(plan.add.len(), "added", "row"), part(plan.delete.len(), "deleted", "row")];
    let mut said = rows.into_iter().flatten().collect::<Vec<_>>().join(", ");
    if let Some(first) = said.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    format!("{said} of {table}")
}

/// `table_edit`'s `undo`: takes back changes of the agent's own that haven't
/// run. Nothing is written, so there is no card.
async fn table_undo(client: ClientId, args: &Value, ids: Vec<u32>, tab: Entity<QueryTab>, cx: &mut AsyncApp) -> Res {
    if ["cells", "add", "delete"].into_iter().any(|k| args.get(k).and_then(Value::as_array).is_some_and(|a| !a.is_empty())) {
        return Err(bad_args("undo", "\"undo\" goes alone: nothing was run. Send the other changes in their own call."));
    }
    cx.update(|cx| unchanged(client, args, &tab, Call::Edit { keys: &[], by_number: false }, cx))?;
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let session = cx.update(|cx| me_and_session(client, cx).1);
    let name = cx.update(|cx| name_of(&tab, cx));
    let count = ids.len();
    let title = format!("Undid {count} {} of {name}", if count == 1 { "change" } else { "changes" });
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let note = cx.update(|cx| run_note(client, args, cx)).ok_or_else(super::errors::client_gone)?;
    let under = cx.update(|cx| under_way(client, &tab, cx));
    let (step, ix) = begin_step(client, &tab, &title, &reason, STRIP, AgentState::Working("Undoing a change".into()), cx)?;
    // What the transaction holds of the agent's now: a failure undoes it.
    let held: Vec<PendingChange> = cx.update(|cx| controls.read(cx).agent_pending_changes(cx)).into_iter().filter(|c| c.session.as_deref() == Some(&session)).collect();
    let asked = cx.update(|cx| controls.update(cx, |c, cx| c.agent_undo(&ids, note, &session, cx)));
    let before = match asked {
        Ok(before) => before,
        Err(why) => {
            finish(&tab, ix, Some("not run".into()), cx);
            let out = json!({ "status": "not_run", "message": format!("Nothing was undone: {why}."), "not_run": [{ "edit": title, "why": why }] });
            return Ok(answered(client, &tab, step, out, cx));
        }
    };
    let mut told_to_stop = false;
    let outcome = loop {
        let outcome = cx.update(|cx| controls.read(cx).agent_undo_outcome(&ids, &before));
        if outcome != AgentOutcome::Sending {
            break outcome;
        }
        if !told_to_stop && (under.flag.get() || under.by_user.get()) {
            told_to_stop = true;
            // Only the user's Stop cancels a statement running again.
            if under.by_user.get() {
                cx.update(|cx| controls.update(cx, |c, cx| c.agent_user_stop_replay(&session, cx)));
            }
        }
        sleep(cx, POLL).await;
    };
    let named = |ids: &[u32]| ids.iter().map(|id| format!("c{id}")).collect::<Vec<_>>();
    let out = match outcome {
        AgentOutcome::Failed { why, words, .. } if why == "not_sent" => {
            json!({ "status": "not_run", "message": format!("Nothing was undone: {words}."), "not_run": [{ "edit": title, "why": words }] })
        }
        AgentOutcome::Failed { why, words, refused } => {
            cx.update(|cx| controls.update(cx, |c, cx| c.agent_drop_failed(&session, cx)));
            let mut failed = json!({ "error": words, "why": why });
            if let Some(refused) = refused {
                failed["where"] = json!(refused);
            }
            let held = cx.update(|cx| renumbered(held, &tab, cx));
            json!({ "status": "failed", "failed": failed, "rolled_back": true, "undone": pending_json(&held, &session), "not_run": [], "message": format!("{ALL_ROLLED_BACK} {SEND_AGAIN}") })
        }
        _ => {
            // With the ids asked for go any of the agent's that only changed
            // a row one of them added.
            let gone = cx.update(|cx| controls.read(cx).agent_gone(&before));
            let mut out = json!({ "status": "ran", "undid": named(&gone), "not_run": [] });
            if told_to_stop && under.by_user.get() {
                out["message"] = json!("The user chose Stop, but the undo had already run.");
            }
            out
        }
    };
    let word = match out["status"].as_str() {
        Some("ran") => None,
        status => status.map(|s| s.replace('_', " ")),
    };
    finish(&tab, ix, word, cx);
    calm_strip_table(client, &tab, step, cx);
    Ok(answered(client, &tab, step, out, cx))
}

/// A call's answer: its step, the transaction and `tab_state`.
fn answered(client: ClientId, tab: &Entity<QueryTab>, step: u32, mut out: Value, cx: &mut AsyncApp) -> Value {
    cx.update(|cx| {
        let me = me_and_session(client, cx).1;
        absorb(client, tab, cx);
        out["step"] = json!(step);
        out["transaction"] = transaction_of(tab, &me, cx);
        out["tab_state"] = state_json(client, tab, cx);
        out
    })
}

/// How long the call waits for the user.
fn wait_of(args: &Value) -> Duration {
    args.get("wait_ms").and_then(Value::as_u64).map_or(ANSWER_WAIT, Duration::from_millis)
}

async fn table_edit(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab(client, args, t, cx)?;
    if let Some(answer) = cannot_load(client, args, &tab, cx).await {
        return answer;
    }
    ensure_rows(&tab, t, cx).await?;
    settled(&tab, cx).await?;
    let (access, production, connection, place) = cx.update(|cx| {
        let id = tab.read(cx).connection(cx);
        let profile = id.and_then(|id| jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(id).cloned());
        (
            profile.as_ref().map(super::access::access_of),
            profile.as_ref().is_some_and(|p| p.environment == Some(jnana_db::Environment::Production)),
            id,
            profile.map(|p| p.display_name()).unwrap_or_default(),
        )
    });
    if access != Some(AgentAccess::AskWrites) {
        return Err(err(
            Code::ReadOnly,
            "this connection is read only, so its rows can't be edited. Mark the rows and say what to change (table_mark), so the user decides.",
        ));
    }
    let undo = undo_arg(args)?;
    if !undo.is_empty() {
        return table_undo(client, args, undo, tab, cx).await;
    }
    let asked_for = cx.update(|cx| edit_arg(args, &tab, cx))?;
    let by_number = asked_for.by_number;
    // `me` is shown; `session` is who owns the changes.
    let ((me, session), program) = cx.update(|cx| (me_and_session(client, cx), Hub::global(cx).read(cx).client_name(client).unwrap_or_default()));
    let keys = cx.update(|cx| keys_of_rows(&tab, &asked_for.rows, cx));
    cx.update(|cx| unchanged(client, args, &tab, Call::Edit { keys: &keys, by_number }, cx))?;
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let refused = |r: jnana_query::AgentEditRefusal| {
        let message = format!("Nothing of this call was applied: {}.", r.message.trim_end_matches('.'));
        if r.users {
            err(Code::UnsavedChanges, format!("{message} The user's values are kept.")).hint("leave those out, or ask the user to commit or roll back their changes; where they are typing, tell them rather than trying again")
        } else {
            tab_refusal(message)
        }
    };
    // Planned from the rows as they are at that moment, every time.
    let planned = |cx: &App| -> Result<PlannedEdit, AgentError> {
        let edit = asked_for.now(&tab, cx)?;
        tab.read(cx).results_controls().read(cx).agent_plan_edit(&edit, &session, cx).map_err(refused)
    };
    let plan = cx.update(|cx| planned(cx))?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let note = cx.update(|cx| run_note(client, args, cx)).ok_or_else(super::errors::client_gone)?;
    let name = cx.update(|cx| name_of(&tab, cx));
    let title = edit_title(&plan, &name);
    let ticket = cx.update(|cx| super::halt::ticket(client, args, &[], Some(&tab), cx));
    let under = cx.update(|cx| under_way(client, &tab, cx));
    let (step, ix) = begin_step(client, &tab, &title, &reason, STRIP, AgentState::Working("Editing a table".into()), cx)?;
    // Why the call is to stop, when it is.
    let stopped = |cx: &mut AsyncApp| -> Option<&'static str> {
        if under.by_user.get() {
            return Some("the user chose Stop");
        }
        if under.flag.get() {
            return Some("you called stop");
        }
        cx.update(|cx| ticket.stopped(t, cx))
    };
    let not_run = |why: &str| json!([{ "edit": title.clone(), "why": why }]);
    let begun = Instant::now();
    let wait = wait_of(args);
    let ended = |status: &str, message: String, why: &str, cx: &mut AsyncApp| -> Res {
        finish(&tab, ix, Some(if status == "no_answer" { "no answer".into() } else { status.replace('_', " ") }), cx);
        let out = json!({ "status": status, "message": message, "not_run": not_run(why) });
        Ok(answered(client, &tab, step, out, cx))
    };

    let mut allowed = cx.update(|cx| AppPrefs::global(cx).prefs().agents.allowed(&program, jnana_db::AllowKind::Writes).is_some());
    // Allowed before this call: no card will be shown, and the answer says why.
    let always = allowed;
    // What the card showed: an Allow is for that and nothing else.
    let mut on_card: Option<PlannedEdit> = None;
    let (ran, plan) = loop {
        // The terminal's rule: while the user's transaction is open the write
        // waits, with no card.
        if cx.update(|cx| controls.read(cx).agent_blocked(&session, cx)) {
            // One held write at a time, as in a terminal.
            if cx.update(|cx| another_held(client, &tab, cx)) {
                let why = "another write of yours already waits for the user";
                return ended("not_run", format!("Nothing was run: {why} in this tab. wait_transaction says when it can."), why, cx);
            }
            under.held.set(true);
            cx.update(|cx| tab.update(cx, |f, cx| f.set_commit_waiter(Some(me.clone().into()), None, cx)));
            let held = loop {
                if let Some(why) = stopped(cx) {
                    break Some(why);
                }
                if begun.elapsed() >= wait {
                    break Some("the user's changes are still uncommitted");
                }
                if !cx.update(|cx| controls.read(cx).agent_blocked(&session, cx)) {
                    break None;
                }
                sleep(cx, POLL).await;
            };
            under.held.set(false);
            cx.update(|cx| tab.update(cx, |f, cx| f.set_commit_waiter(None, None, cx)));
            if let Some(why) = held {
                let next = match why {
                    "the user's changes are still uncommitted" => " Call wait_transaction, then send it again.",
                    "the user chose Stop" => STOPPED_NEXT,
                    _ => "",
                };
                return ended("not_run", format!("Your write waited for the user's Commit or Roll back in this tab: nothing was run, because {why}.{next}"), why, cx);
            }
        }

        // The write card, unless allowed already. One card at a time: it
        // waits its turn behind another call's.
        if !allowed {
            let ticket = loop {
                let mut holder = None;
                // No card over rows still on their way.
                if !cx.update(|cx| on_the_way(&tab, cx)) {
                    let asked = cx.update(|cx| {
                        let shown = planned(cx)?;
                        let card = controls.update(cx, |c, cx| {
                            let (columns, keys, rows) = c.agent_card_rows(&shown, cx);
                            let card = AgentCard { agent: me.clone(), table: name.clone(), connection: place.clone(), production, columns, keys, rows, reason: reason.clone() };
                            c.agent_ask(card, cx)
                        });
                        Ok::<_, AgentError>(card.map(|ticket| (ticket, shown)))
                    });
                    match asked {
                        Ok(Ok((ticket, shown))) => {
                            on_card = Some(shown);
                            break ticket;
                        }
                        Ok(Err(ahead)) => holder = Some(ahead),
                        Err(e) => {
                            finish(&tab, ix, Some("not run".into()), cx);
                            return Err(e);
                        }
                    }
                }
                let stop = stopped(cx);
                if stop.is_some() || begun.elapsed() >= wait {
                    let (why, message) = match holder {
                        Some(holder) => {
                            let why = stop.unwrap_or("the card ahead of yours was still waiting");
                            (why, format!("Your write was held behind {holder}'s card, which waits for the user: nothing was run, because {why}."))
                        }
                        None => {
                            let why = stop.unwrap_or("the table query had not finished");
                            (why, format!("Nothing was run: {why}."))
                        }
                    };
                    return ended("not_run", message, why, cx);
                }
                sleep(cx, POLL).await;
            };
            super::collab_tools::front(t, true, cx);
            let asked = Instant::now();
            // What the card's change builds on: the agent's own changes run
            // in the open transaction.
            let (ends, built_on) = cx.update(|cx| {
                let c = controls.read(cx);
                (c.agent_ends(), c.agent_pending_changes(cx).iter().any(|p| p.state == PendingState::Ran && p.session.as_deref() == Some(&session)))
            });
            let answer = loop {
                // They are rolled back (the idle limit, the server): the card
                // goes, and nothing of it can run.
                if built_on && cx.update(|cx| controls.read(cx).agent_ends() != ends && controls.read(cx).agent_last_end().is_some_and(|e| e.end != "committed")) {
                    break Err(("not_run", "the transaction your earlier changes were in was rolled back while the card waited"));
                }
                if let Some(answer) = cx.update(|cx| controls.update(cx, |c, cx| c.agent_take_answer(&ticket, cx))) {
                    break Ok(answer);
                }
                if let Some(why) = stopped(cx) {
                    break Err(("declined", why));
                }
                if asked.elapsed() >= wait {
                    break Err(("no_answer", "the user didn't answer"));
                }
                sleep(cx, POLL).await;
            };
            let refusal = match answer {
                Ok(WriteAnswer::Deny) => Some(("declined", "the user chose Deny")),
                Ok(WriteAnswer::Always) => {
                    cx.update(|cx| super::allow::set_agent_kind(&program, connection, jnana_db::AllowKind::Writes, true, cx));
                    None
                }
                Ok(WriteAnswer::Allow) => None,
                Err(why) => Some(why),
            };
            if let Some((status, why)) = refusal {
                cx.update(|cx| controls.update(cx, |c, cx| c.agent_withdraw(&ticket, cx)));
                let next = match (status, why) {
                    ("no_answer", _) => " Tell the user, and call again once they are there.",
                    (_, "the user chose Deny" | "the user chose Stop") => STOPPED_NEXT,
                    ("not_run", _) => " Read the rows with table_read before calling again.",
                    _ => "",
                };
                return ended(status, format!("Nothing was run: {why}.{next}"), why, cx);
            }
            allowed = true;
        }

        // Checked again: an Allow never applies to a row that changed while
        // it waited.
        if let Err(e) = settled(&tab, cx).await {
            finish(&tab, ix, Some("not run".into()), cx);
            return Err(e);
        }
        if let Err(e) = cx.update(|cx| unchanged(client, args, &tab, Call::Edit { keys: &keys, by_number }, cx)) {
            finish(&tab, ix, Some("not run".into()), cx);
            return Err(e);
        }
        if let Some(why) = stopped(cx) {
            return ended("not_run", format!("Stopped before anything was sent: {why}."), why, cx);
        }
        // The user came between: it waits again, allowed as it was.
        if cx.update(|cx| controls.read(cx).agent_blocked(&session, cx)) {
            continue;
        }
        let plan_now = match cx.update(|cx| planned(cx)) {
            Ok(plan) => plan,
            Err(e) => {
                finish(&tab, ix, Some("not run".into()), cx);
                return Err(e);
            }
        };
        if on_card.as_ref().is_some_and(|card| !as_on_card(card, &plan_now)) {
            finish(&tab, ix, Some("not run".into()), cx);
            return Err(err(Code::TabChanged, "What a row on the card holds changed while it waited: nothing was run.").hint("read the rows with table_read, then call again"));
        }
        let made = cx
            .update_window(t.window, |_, window, cx| controls.update(cx, |c, cx| c.agent_run_edit(&plan_now, note.clone(), &session, window, cx)))
            .map_err(window_gone)?;
        match made {
            Ok(Some(ran)) => break (ran, plan_now),
            Ok(None) => {
                finish(&tab, ix, Some("nothing to change".into()), cx);
                return Ok(answered(client, &tab, step, json!({ "status": "ran", "changes": [], "message": "Every cell already holds that value: nothing was sent." }), cx));
            }
            Err(AgentRunRefused::Wait) => {}
            Err(AgentRunRefused::Cannot(e)) => {
                finish(&tab, ix, Some("failed".into()), cx);
                return Err(tab_refusal(e));
            }
        }
        sleep(cx, POLL).await;
    };
    let id = ran.action;
    under.action.set(Some(id));
    // The call's line over the grid opens this step in Activity.
    cx.update(|cx| controls.update(cx, |c, _| c.agent_line_step(id, step)));
    // What the transaction holds of the agent's now: a failure undoes it.
    let before: Vec<PendingChange> = cx.update(|cx| controls.read(cx).agent_pending_changes(cx)).into_iter().filter(|c| c.session.as_deref() == Some(&session)).collect();
    let mut told_to_stop = false;
    let mut left_running = false;
    let outcome = loop {
        let outcome = cx.update(|cx| controls.read(cx).agent_outcome(id));
        if outcome != AgentOutcome::Sending {
            break outcome;
        }
        if !told_to_stop && stopped(cx).is_some() {
            told_to_stop = true;
            // The agent's own stop never costs the user's changes; the
            // user's Stop is theirs to spend.
            let by_user = under.by_user.get();
            left_running = !cx.update(|cx| {
                controls.update(cx, |c, cx| match by_user {
                    true => c.agent_user_stop_action(id, &session, cx),
                    false => c.agent_stop_action(id, &session, cx),
                })
            });
        }
        sleep(cx, POLL).await;
    };
    let out = match outcome {
        AgentOutcome::Done => {
            // A run that waited for this statement moves the rows: its
            // numbers are given. Not finishing in time only leaves them out.
            let is_settled = settled(&tab, cx).await.is_ok();
            let told = cx.update(|cx| {
                let c = controls.read(cx);
                Ran {
                    after: plan.cells.iter().map(|cell| c.agent_value(cell, cx)).collect(),
                    cell_rows: plan.cells.iter().map(|cell| c.agent_row_of_key(&cell.key, cx)).collect(),
                    delete_rows: plan.delete.iter().map(|d| c.agent_row_of_key(&d.key, cx)).collect(),
                    added: ran.added.iter().enumerate().map(|(nth, new)| c.agent_added(*new, &plan, nth, cx)).collect(),
                    settled: is_settled,
                }
            });
            finish(&tab, ix, Some("uncommitted".into()), cx);
            calm_strip_table(client, &tab, step, cx);
            let mut out = json!({ "status": "ran", "changes": changes_json(id, &plan, &told), "not_run": [] });
            if always {
                out["by"] = json!("always_allow");
            }
            if under.by_user.get() {
                out["message"] = json!("The user chose Stop, but this change had already run: it is in the transaction, uncommitted. table_rollback, or the user's Undo or Roll back, takes it back.");
            } else if left_running {
                out["message"] = json!("Stop came while the statement ran beside the user's changes, so it was not cancelled: it ran.");
            }
            out
        }
        AgentOutcome::Failed { why, words, refused } => {
            let changes = cx.update(|cx| controls.read(cx).agent_pending_changes(cx));
            cx.update(|cx| controls.update(cx, |c, cx| c.agent_drop_failed(&session, cx)));
            finish(&tab, ix, Some("failed".into()), cx);
            if why == "not_sent" {
                json!({ "status": "not_run", "message": format!("Nothing was sent: {words}"), "not_run": not_run(&words) })
            } else {
                let mut failed = json!({ "error": words, "why": why });
                if let Some(refused) = refused {
                    failed["where"] = json!(refused);
                }
                // The change the server stopped at, when it said which.
                if let Some(at) = cx.update(|cx| controls.read(cx).agent_refused_change().cloned()) {
                    failed["id"] = json!(format!("c{id}"));
                    failed["kind"] = json!(at.kind);
                    failed["row"] = json!(cx.update(|cx| controls.read(cx).agent_row_of_key(&at.key, cx)));
                    failed["key"] = object(&at.key);
                    if let Some(column) = at.column {
                        failed["column"] = json!(column);
                        failed["value"] = json!(at.value);
                    }
                }
                // What the transaction held before this call, and what of
                // this call is kept nowhere: all of it is undone.
                let mut undone = before.clone();
                undone.extend(changes.into_iter().filter(|c| !before.contains(c)));
                let undone = cx.update(|cx| renumbered(undone, &tab, cx));
                let message = match under.by_user.get() {
                    true => format!("The user chose Stop. {ALL_ROLLED_BACK}"),
                    false => format!("{ALL_ROLLED_BACK} {SEND_AGAIN}"),
                };
                json!({ "status": "failed", "failed": failed, "rolled_back": true, "undone": pending_json(&undone, &session), "not_run": [], "message": message })
            }
        }
        AgentOutcome::Gone | AgentOutcome::Sending => {
            finish(&tab, ix, Some("ended".into()), cx);
            json!({ "status": "not_run", "message": "The change was taken back before it ran: the user rolled back or gave it up, or stop did. tab_state says how the tab stands.", "not_run": not_run("taken back before it ran") })
        }
    };
    Ok(answered(client, &tab, step, out, cx))
}

/// `table_commit` and `table_rollback`: the agent's own transaction, with no
/// card.
async fn table_finish(client: ClientId, args: &Value, commit: bool, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab(client, args, t, cx)?;
    cx.update(|cx| unchanged(client, args, &tab, Call::End, cx))?;
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let session = cx.update(|cx| me_and_session(client, cx).1);
    let (changes, owns) = cx.update(|cx| {
        let c = controls.read(cx);
        (c.agent_pending_changes(cx), c.agent_owns_all(&session))
    });
    let name = cx.update(|cx| name_of(&tab, cx));
    let n = changes.len();
    let what = format!("{} {n} {} of {name}", if commit { "Committed" } else { "Rolled back" }, if n == 1 { "change" } else { "changes" });
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let note = cx.update(|cx| run_note(client, args, cx)).ok_or_else(super::errors::client_gone)?;
    let (step, ix) = begin_step(client, &tab, &what, &reason, STRIP, AgentState::Working("Ending a transaction".into()), cx)?;
    if !owns {
        finish(&tab, ix, Some("not run".into()), cx);
        let out = if changes.is_empty() { json!({ "status": "not_run", "message": "Nothing of yours is uncommitted in this tab, so nothing was run; table_read's last_end says how your changes ended." }) } else { table_end::not_yours() };
        return Ok(answered(client, &tab, step, out, cx));
    }
    if !cx.update(|cx| controls.update(cx, |c, cx| c.agent_end(commit, note, &session, cx))) {
        finish(&tab, ix, Some("not run".into()), cx);
        let out = json!({ "status": "not_run", "message": "A change of yours has not run, so neither COMMIT nor ROLLBACK was sent; table_read shows where it stands." });
        return Ok(answered(client, &tab, step, out, cx));
    }
    let outcome = loop {
        let outcome = cx.update(|cx| controls.read(cx).agent_end_outcome(&session));
        if outcome != AgentOutcome::Sending {
            break outcome;
        }
        sleep(cx, POLL).await;
    };
    let out = match &outcome {
        AgentOutcome::Failed { why, words, .. } => {
            let kind = match *why {
                "commit_unknown" => jnana_db::EditFailureKind::CommitUnknown,
                "ended" | "idle" => jnana_db::EditFailureKind::Ended,
                "not_sent" => jnana_db::EditFailureKind::NotRun,
                _ => jnana_db::EditFailureKind::CommitRefused,
            };
            let failure = jnana_db::EditFailure { kind, error: words.clone(), change: None };
            let out = table_end::end_answer(commit, Err(&failure));
            if kind != jnana_db::EditFailureKind::CommitUnknown {
                cx.update(|cx| controls.update(cx, |c, cx| c.agent_drop_failed(&session, cx)));
            }
            out
        }
        _ => table_end::end_answer(commit, Ok(())),
    };
    let word = out["status"].as_str().unwrap_or("done").replace('_', " ");
    finish(&tab, ix, Some(word), cx);
    calm_strip_table(client, &tab, step, cx);
    Ok(answered(client, &tab, step, out, cx))
}

/// `wait_transaction` on a table tab: waits for anyone's uncommitted changes
/// there to be committed or rolled back; with none, says how the last
/// transaction ended (the user may have ended it already). `None`: the tab is
/// no table tab.
pub(super) async fn wait_end(client: ClientId, tab: &Entity<QueryTab>, wait: Duration, cx: &mut AsyncApp) -> Option<Value> {
    let open = |cx: &mut AsyncApp| cx.update(|cx| tab.read(cx).results_controls().read(cx).uncommitted_changes().0 > 0);
    if !cx.update(|cx| tab.read(cx).is_table_tab()) {
        return None;
    }
    let was_open = open(cx);
    let under = cx.update(|cx| under_way(client, tab, cx));
    let begun = Instant::now();
    while open(cx) && begun.elapsed() < wait && !under.flag.get() {
        sleep(cx, POLL).await;
    }
    let waiting = open(cx);
    let me = cx.update(|cx| me_and_session(client, cx).1);
    let end = if waiting { None } else { cx.update(|cx| tab.read(cx).results_controls().read(cx).agent_last_end().cloned()) };
    // How it ended: never "ended" where nothing is known to have landed.
    let status = match &end {
        _ if waiting => "pending",
        Some(end) => end.end,
        None if was_open => "ended",
        None => "no_transaction",
    };
    let message = match status {
        "pending" if under.by_user.get() => "The user chose Stop: the changes in this table tab are still uncommitted.",
        "pending" => "The changes in this table tab are still uncommitted: call again to keep waiting.",
        "no_transaction" => "Nothing is uncommitted in this table tab: there is nothing to wait for.",
        "committed" => "The transaction in this table tab was committed.",
        "rolled_back" => "The transaction in this table tab was rolled back: nothing of it is in the database.",
        "unknown" => "The COMMIT was sent but its answer was lost: the changes may or may not be in the database. Check the data.",
        _ => "The transaction in this table tab has ended; tab_state says how it stands.",
    };
    drop(under);
    cx.update(|cx| refresh_stop(tab, cx));
    let tab_state = cx.update(|cx| state_json(client, tab, cx));
    let transaction = cx.update(|cx| transaction_of(tab, &me, cx));
    let mut out = json!({ "status": status, "message": message, "tab_state": tab_state, "transaction": transaction });
    if let Some(end) = end {
        out["last_end"] = end_json(&end, &me);
    }
    Some(out)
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
    let row = json!({ "type": "integer", "description": "A shown row's number, as in the tab_state you last saw." });
    let key = json!({ "type": "object", "description": "The row by its primary key, {column: value}; survives sort and filter. It must be among the rows shown." });
    let expect = json!({ "type": "string", "description": "The tab_state.state_version your row numbers come from; leave out to use the last one Jnana told you." });
    let wait = json!({ "type": "integer", "description": "How long to wait for the user, on the card or for their Commit (default 10 minutes)." });
    vec![
        json!({
            "name": "table_query",
            "description": "Filters, sorts and limits a table tab with its own table query (the user sees the filter pills change), runs it and returns the first rows (max_rows, default 50) as table_read does. Omitted parts stay as they are; filters [] clears the filters and keeps the sort. contains, not_contains, starts_with and ends_with ignore case. Uncommitted changes are kept: each follows its row by primary key, so row numbers may move, and one the query no longer returns stays uncommitted. With an edit's statement on its way it waits for that first. While the user is typing in a cell it waits for them to leave it. Throws tab_changed if the filter, sort or limit changed since you looked.",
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

#[cfg(test)]
mod tests {
    use super::*;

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
        ];
        for (e, arg) in cases {
            let e = e.unwrap_or_else(|| panic!("{arg} should be refused"));
            assert_eq!(e.code, Code::BadArgs, "{e}");
            assert_eq!(e.hint, Some(format!("argument: {arg}")));
        }
        assert_eq!(limit_arg(&json!({ "limit": null })).unwrap(), Some(None));
        assert_eq!(limit_arg(&json!({})).unwrap(), None);
        let given = json!({ "rows": [0, { "key": { "id": 2 } }] });
        assert!(matches!(rows_arg(&given).unwrap().as_slice(), [Named::Number(0), Named::Key(key)] if key.contains_key("id")));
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

    /// table_read echoes each uncommitted change, old to new, whose it is and
    /// where it stands.
    #[test]
    fn pending_changes_say_old_new_whose_and_state() {
        let change = jnana_query::PendingChange {
            kind: "update",
            row: Some(2),
            key: Vec::new(),
            column: Some("note".into()),
            old: Some("a".into()),
            new: None,
            state: jnana_query::PendingState::NotRun,
            by: None,
            session: None,
            new_row: None,
            id: 3,
        };
        let v = pending_json(&[change], "s1");
        assert_eq!(v[0], json!({ "id": "c3", "kind": "update", "row": 2, "column": "note", "old": "a", "new": null, "by": "user", "state": "not_run" }));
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
