//! Board LN4 for a row lock (the user, 16 Dec): an agent's statement that
//! waits on a lock held by the user's own open transaction (a query tab
//! or a terminal of theirs on the same connection) shows as a wait for
//! the user's Commit, like a held write: header line 2 ("Qa21Bot waits for
//! your Commit"), the status bar, the Agent panel's "Waiting for you", the
//! notification, and in the user's terminal the Commit bar naming the
//! agent. The agent's terminal marks the block "Waiting for you".
//!
//! While the agent's statement has run over a second, Jnana asks the
//! server once a second who blocks it (on the connection's control lane,
//! never the busy session; `jnana_db::Connection::blocked_by`). A blocker
//! that isn't one of the user's sessions with a transaction open is never
//! named: that stays "still running", no false claim. The wait clears
//! when the block ends (the user commits or rolls back) or the statement
//! ends or is cancelled; the run's answer then says it waited, and for
//! what.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{App, AsyncApp, Entity, EntityId, Global};
use jnana_connections::ConnectionRegistry;
use jnana_terminal::TerminalTab;
use serde_json::{Value, json};
use uuid::Uuid;

use super::Target;
use crate::agent_steps::{AgentSteps, AgentState};

/// How long a statement runs before Jnana asks who blocks it, and how
/// often after that.
const FIRST_ASK: Duration = Duration::from_secs(1);
const EVERY: Duration = Duration::from_secs(1);

/// One of the user's sessions with a transaction open, as a blocker: its
/// server session id, where its Commit bar is (the tab's title), and its
/// terminal when it is one (for the Commit bar's waiting line).
#[derive(Clone)]
pub(crate) struct UserTxn {
    pub server_id: i64,
    pub place: String,
    pub terminal: Option<Entity<TerminalTab>>,
    /// Its query tab when it is one (the same line on its Commit bar).
    pub query: Option<Entity<jnana_query::QueryTab>>,
}

/// The first of the user's open transactions among `blockers` (the
/// server's session ids that block the agent's statement); `None` when
/// none of them is the user's (another program, another agent): then
/// nothing is claimed.
pub(crate) fn user_blocker<'a>(blockers: &[i64], users: &'a [UserTxn]) -> Option<&'a UserTxn> {
    blockers.iter().find_map(|id| users.iter().find(|u| u.server_id == *id))
}

/// What the run's answer says about a wait it had: where, and that the
/// statement went on after it ended.
pub(crate) fn waited_words(place: &str, still_running: bool) -> String {
    if still_running {
        format!("It waited on a row lock held by the user's open transaction in {place}; that ended, and the statement is still running.")
    } else {
        format!("It waited on a row lock held by the user's open transaction in {place}, and ran once the user ended it (Commit or Roll back).")
    }
}

/// The waits each agent terminal's block had, for the run's answer
/// (taken once).
#[derive(Default)]
struct Waited(HashMap<(EntityId, u64), String>);
impl Global for Waited {}

/// The wait the run of `block` in `tab` had, if any (taken once): the
/// place whose transaction blocked it.
pub(crate) fn take_waited(tab: &Entity<TerminalTab>, block: u64, cx: &mut App) -> Option<String> {
    if cx.try_global::<Waited>().is_none() {
        return None;
    }
    cx.default_global::<Waited>().0.remove(&(tab.entity_id(), block))
}

/// Adds the wait to the run's answer: still waiting (`waiting_for_user`,
/// the statement still runs) or waited (`waited_for_user`, taken once).
pub(crate) fn say_waited(out: &mut Value, tab: &Entity<TerminalTab>, block: Option<u64>, still_running: bool, cx: &mut AsyncApp) {
    let Some(block) = block else { return };
    let now = cx.update(|cx| {
        let waiting = tab.read(cx).run_blocked(block);
        let place = cx.try_global::<Waited>().and_then(|w| w.0.get(&(tab.entity_id(), block)).cloned());
        (waiting, place)
    });
    match now {
        (true, Some(place)) if still_running => {
            out["waiting_for_user"] = json!({
                "for": "commit_or_rollback",
                "place": place,
                "note": format!("Your statement is still running: it waits on a row lock held by the user's open transaction in {place}. Nothing is decided for the user; it goes on once they commit or roll back."),
            });
        }
        _ => {
            if let Some(place) = cx.update(|cx| take_waited(tab, block, cx)) {
                out["waited_for_user"] = json!({ "for": "commit_or_rollback", "place": place, "note": waited_words(&place, still_running) });
            }
        }
    }
}

/// The user's sessions on `connection` with a transaction open: their
/// query tabs and their own terminals (not an agent's).
fn user_txns(connection: Uuid, t: &Target, cx: &App) -> Vec<UserTxn> {
    let Some(ws) = t.startup.read(cx).workspace() else { return Vec::new() };
    let registry = ConnectionRegistry::global(cx).read(cx);
    let mut out = Vec::new();
    for tab in ws.read(cx).all_query_tabs() {
        let q = tab.read(cx);
        let Some(key) = q.session_key(cx).filter(|k| k.connection == connection) else { continue };
        if registry.txn(key).is_none() {
            continue;
        }
        if let Some(id) = registry.user_session(key).and_then(|s| s.server_session_id()) {
            out.push(UserTxn { server_id: id, place: q.title().to_string(), terminal: None, query: Some(tab.clone()) });
        }
    }
    for tab in ws.read(cx).terminal_tabs() {
        let term = tab.read(cx);
        if term.connection() != connection || term.agent().is_some() || term.txn(cx).is_none() {
            continue;
        }
        if let Some(id) = term.session().and_then(|s| s.server_session_id()) {
            out.push(UserTxn { server_id: id, place: term.title().to_string(), terminal: Some(tab.clone()), query: None });
        }
    }
    out
}

/// Watches the agent's run of `block` in its terminal `tab` until it ends
/// (see the module notes). Detached: it outlives the run's call when that
/// times out with the statement still running.
/// `agent`: the agent's registered name (B2, Run 7), as every wait says it.
pub(crate) fn watch(tab: Entity<TerminalTab>, block: u64, agent: String, t: Target, cx: &mut AsyncApp) {
    cx.spawn(async move |cx| {
        super::tools::sleep(cx, FIRST_ASK).await;
        // The wait shown now: its place and the user's terminal, if one.
        let mut shown: Option<UserTxn> = None;
        loop {
            let running = cx.update(|cx| tab.read(cx).blocks().iter().any(|b| b.id == block) && tab.read(cx).is_running() && tab.read(cx).blocks().last().is_some_and(|b| b.id == block));
            if !running {
                break;
            }
            let (connection, session, conn) = cx.update(|cx| {
                let t = tab.read(cx);
                let connection = t.connection();
                (connection, t.session().cloned(), ConnectionRegistry::global(cx).read(cx).connection(connection))
            });
            let found = match (session, conn) {
                (Some(session), Some(conn)) => {
                    let asked = ask(conn, session, cx).await;
                    match asked {
                        jnana_db::BlockedBy::Ids(ids) => cx.update(|cx| {
                            let users = user_txns(connection, &t, cx);
                            user_blocker(&ids, &users).cloned()
                        }),
                        // Not blocked, or the server wouldn't say: nothing
                        // is claimed.
                        _ => None,
                    }
                }
                _ => None,
            };
            match (&shown, found) {
                (None, Some(user)) => {
                    show(&tab, block, &user, &agent, &t, cx);
                    shown = Some(user);
                }
                (Some(was), Some(user)) if was.server_id != user.server_id => {
                    clear(&tab, block, was, true, cx);
                    show(&tab, block, &user, &agent, &t, cx);
                    shown = Some(user);
                }
                (Some(was), None) => {
                    clear(&tab, block, was, true, cx);
                    shown = None;
                }
                _ => {}
            }
            super::tools::sleep(cx, EVERY).await;
        }
        if let Some(was) = shown {
            clear(&tab, block, &was, false, cx);
        }
    })
    .detach();
}

/// Who blocks `session`, asked on `conn`'s control lane (tokio).
async fn ask(conn: Arc<jnana_db::Connection>, session: Arc<jnana_db::UserSession>, cx: &mut AsyncApp) -> jnana_db::BlockedBy {
    jnana_ui::on_tokio(&*cx, async move { conn.blocked_by(&session).await }).await
}

/// The wait goes up everywhere a held write's does (board LN4).
fn show(tab: &Entity<TerminalTab>, block: u64, user: &UserTxn, agent: &str, t: &Target, cx: &mut AsyncApp) {
    let place = user.place.clone();
    // B2 (Run 7): the registered name, never the program's, never "The
    // agent" (a guest in the user's terminal included).
    let agent = agent.to_string();
    let conn = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).profile(tab.read(cx).connection()).map(|p| p.display_name()).unwrap_or_default());
    cx.update(|cx| {
        tab.update(cx, |t, cx| t.set_run_blocked(block, true, cx));
        if let Some(term) = &user.terminal {
            let name: gpui_kit::SharedString = agent.clone().into();
            term.update(cx, |t, cx| t.set_commit_waiter(Some(name), cx));
        }
        if let Some(q) = &user.query {
            // The step: the agent's reason for the waiting statement.
            let step = tab.read(cx).blocks().iter().find(|b| b.id == block).and_then(|b| b.agent.as_ref().map(|a| a.reason.clone())).filter(|r| !r.is_empty());
            let name: gpui_kit::SharedString = agent.clone().into();
            q.update(cx, |q, cx| q.set_commit_waiter(Some(name), step.map(Into::into), cx));
        }
        cx.default_global::<Waited>().0.insert((tab.entity_id(), block), place.clone());
    });
    super::collab_tools::set_state(tab, AgentState::WaitingCommit(place.clone()), cx);
    let key = format!("lock-{}-{block}", tab.entity_id().as_u64());
    super::attention::call_user(t, &key, &format!("{agent} waits for your Commit or Roll back in {place} on {conn}"), cx);
}

/// The wait comes down: the lock cleared (`still_running`: the statement
/// goes on) or the statement ended.
fn clear(tab: &Entity<TerminalTab>, block: u64, was: &UserTxn, still_running: bool, cx: &mut AsyncApp) {
    cx.update(|cx| {
        tab.update(cx, |t, cx| t.set_run_blocked(block, false, cx));
        if let Some(term) = &was.terminal {
            term.update(cx, |t, cx| t.set_commit_waiter(None, cx));
        }
        if let Some(q) = &was.query {
            q.update(cx, |q, cx| q.set_commit_waiter(None, None, cx));
        }
    });
    let connection = cx.update(|cx| tab.read(cx).connection());
    let ours = cx.update(|cx| matches!(AgentSteps::global(cx).read(cx).state(connection), AgentState::WaitingCommit(p) if p == was.place));
    if ours {
        let next = if still_running { AgentState::Working("Running a statement".into()) } else { AgentState::Idle };
        super::collab_tools::set_state(tab, next, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(id: i64, place: &str) -> UserTxn {
        UserTxn { server_id: id, place: place.into(), terminal: None, query: None }
    }

    /// Only the user's own open transactions are named; another session
    /// (another program, another agent) is never claimed.
    #[test]
    fn only_the_users_open_transaction_is_named() {
        let users = [user(4711, "Query 2"), user(4800, "Terminal 1")];
        assert_eq!(user_blocker(&[4711], &users).map(|u| u.place.as_str()), Some("Query 2"));
        assert_eq!(user_blocker(&[12, 4800], &users).map(|u| u.place.as_str()), Some("Terminal 1"), "the first of the user's among them");
        assert!(user_blocker(&[12, 13], &users).is_none(), "someone else's lock: still running, no claim");
        assert!(user_blocker(&[], &users).is_none());
    }

    #[test]
    fn the_answer_says_it_waited_and_for_what() {
        assert_eq!(
            waited_words("Query 2", false),
            "It waited on a row lock held by the user's open transaction in Query 2, and ran once the user ended it (Commit or Roll back)."
        );
        assert!(waited_words("Query 2", true).contains("still running"));
    }
}
