//! What each table tab has been seen to hold: its `tab_state` and
//! `transaction` as told to an agent, and the refusal of a call made on a tab
//! that changed since (`tab_changed`).
//!
//! Not here: the shape and version rules (`agents/tab_state.rs`), rows and
//! changes as answered (`told`).

use std::collections::HashMap;

use gpui_kit::{App, Entity, EntityId, Global};
use jnana_query::{PendingChange, PendingState, QueryTab, TableTarget};
use serde_json::{Value, json};

use super::super::errors::{AgentError, Code, err};
use super::super::tab_state::{self, Call, RowKey, Snapshot, TabChange, TabState, Versions, Waiting, Who};
use super::super::{ClientId, Hub};

/// Each table tab's version, and what it held at the last look.
#[derive(Default)]
pub(super) struct Watched(pub(super) HashMap<EntityId, (Versions, Snapshot)>);
impl Global for Watched {}

pub(super) fn who(change: &PendingChange) -> Who {
    match (&change.session, &change.by) {
        (Some(session), Some(name)) => Who::Agent { session: session.clone(), name: name.clone() },
        _ => Who::User,
    }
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
        server: tab.read(cx).own_session_key(cx).and_then(|key| Some((format!("{key:?}"), jnana_query::txn::session_pid(key, cx)?))),
        grid: controls.agent_grid().map(|id| id.as_u64()),
        stop: tab.read(cx).stop_id(),
    }
}

/// Takes note of what changed in the tab since the last look; what is gone
/// is told as `by_gone`'s.
fn observe(tab: &Entity<QueryTab>, by_gone: &Who, cx: &mut App) {
    let mut now = snapshot(tab, cx);
    let (versions, last) = cx.default_global::<Watched>().0.entry(tab.entity_id()).or_default();
    // With no grid for a moment, the next one is still another.
    now.grid = now.grid.or(last.grid.filter(|_| now.stop == last.stop));
    for (by, change) in tab_state::changed(last, &now, by_gone) {
        versions.record(by, change);
    }
    *last = now;
}

/// The name the user knows the agent by, and its session's key.
/// The `transaction_lost` refusal of a table tab's call, saying too that the
/// tab keeps the agent's own rolled-back changes, and how they are forgotten:
/// until then no edit of its runs there.
pub(super) fn say_kept(mut refusal: AgentError, client: ClientId, tab: &Entity<QueryTab>, cx: &App) -> AgentError {
    let session = me_and_session(client, cx).1;
    if tab.read(cx).results_controls().read(cx).agent_own_kept(&session) {
        refusal.message = format!("{} Your own changes are still kept in this tab, not run: table_rollback forgets them, then edit again. The user can also run them again there.", refusal.message);
    }
    refusal
}

pub(super) fn me_and_session(client: ClientId, cx: &App) -> (String, String) {
    let hub = Hub::global(cx).read(cx);
    (hub.agent_label(client).unwrap_or_else(|| "Agent".into()), hub.session_token(client).unwrap_or_default())
}

/// "public.orders", as `open_table` names it (the name alone without a
/// schema).
fn table_name(target: &TableTarget) -> String {
    match target.schema().is_empty() {
        true => target.name().to_string(),
        false => format!("{}.{}", target.schema(), target.name()),
    }
}

/// `tab_state` of `tab` as told to `client`, which has now seen it.
pub(in crate::agents) fn state_json(client: ClientId, tab: &Entity<QueryTab>, cx: &mut App) -> Value {
    let session = me_and_session(client, cx).1;
    observe(tab, &Who::User, cx);
    let f = tab.read(cx);
    let controls = f.results_controls().read(cx);
    let changes = controls.agent_pending_changes(cx);
    let production = f
        .connection(cx)
        .and_then(|id| jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(id))
        .is_some_and(|p| p.environment == Some(jnana_db::Environment::Production));
    let (kept, open): (Vec<&PendingChange>, Vec<&PendingChange>) =
        changes.iter().partition(|c| matches!(c.state, PendingState::NotRun | PendingState::Unknown));
    // What a lost COMMIT took is never listed as not run.
    let (unknown, not_run): (Vec<&PendingChange>, Vec<&PendingChange>) = kept.into_iter().partition(|c| c.state == PendingState::Unknown);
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
    // Said beside the rows' count, so of the rows' own query; a newer one
    // that brought nothing is told apart.
    let older = controls.older_rows_query(cx);
    let q = older.as_ref().unwrap_or_else(|| controls.query());
    let rows = controls.agent_rows(0, cx);
    let mut query = json!({
        "shown": rows.as_ref().map(|r| r.shown),
        "more_on_server": rows.as_ref().map(|r| r.truncated),
        "filters": q.filters.len(),
        "any": q.any,
        "sort": q.sorts.iter().map(|(c, desc)| json!({ "column": c, "desc": desc })).collect::<Vec<_>>(),
        "limit": q.limit,
    });
    if older.is_some() {
        let newer = controls.query();
        query["not_run"] = json!({
            "filters": newer.filters.len(),
            "sort": newer.sorts.iter().map(|(c, desc)| json!({ "column": c, "desc": desc })).collect::<Vec<_>>(),
            "limit": newer.limit,
        });
    }
    let state = TabState {
        version: 0,
        // The table on show, never just the tab's own.
        table: f.table_target().map(table_name),
        trail: f.stops().iter().map(|s| table_name(s.target())).collect(),
        trail_at: f.stop_at(),
        held_by,
        production,
        edit_mode: controls.agent_editing(),
        not_run_because: controls.agent_stop_cause().map(|why| match why {
            "idle" | "disconnected" | "deadlock" | "commit_unknown" => why,
            _ => "failed",
        }),
        uncommitted: open.iter().map(|c| waiting(c)).collect(),
        not_run: not_run.iter().map(|c| waiting(c)).collect(),
        may_have_committed: unknown.iter().map(|c| waiting(c)).collect(),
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
pub(super) fn absorb(client: ClientId, tab: &Entity<QueryTab>, cx: &mut App) {
    let (name, session) = me_and_session(client, cx);
    let mut now = snapshot(tab, cx);
    let (versions, last) = cx.default_global::<Watched>().0.entry(tab.entity_id()).or_default();
    now.grid = now.grid.or(last.grid.filter(|_| now.stop == last.stop));
    let me = Who::Agent { session, name };
    for (who, change) in tab_state::changed(last, &now, &me) {
        // A run of the query may be the user's: it is never taken as known
        // for row numbers.
        let who = if matches!(change, TabChange::Rerun | TabChange::Table) { who } else { me.clone() };
        versions.record(who, change);
    }
    *last = now;
}

/// The `transaction` of `tab`, as told to the agent of session `me`.
pub(super) fn transaction_of(tab: &Entity<QueryTab>, me: &str, cx: &App) -> Value {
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
pub(in crate::agents) fn listed_transaction(client: ClientId, tab: &Entity<QueryTab>, cx: &App) -> Option<Value> {
    let out = transaction_of(tab, &me_and_session(client, cx).1, cx);
    (out["open"] == json!(true)).then_some(out)
}

/// The transaction of the tab's edits. `users_hand`: the user has undone
/// something in it, so it is theirs too. A failed statement rolls it back,
/// so one that is open is never aborted.
fn transaction_json(changes: &[PendingChange], me: &str, users_hand: bool) -> Value {
    let open: Vec<&PendingChange> = changes.iter().filter(|c| !matches!(c.state, PendingState::NotRun | PendingState::Unknown)).collect();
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
pub(super) fn unchanged(client: ClientId, args: &Value, tab: &Entity<QueryTab>, call: Call<'_>, cx: &mut App) -> Result<(), AgentError> {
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
