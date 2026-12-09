//! Phase 14a and 14b: the tools that wait.
//!
//! - `wait_transaction` (14a, E1): instead of asking the user "did you
//!   commit?", the agent waits for the transaction its write left open to
//!   end, and hears how: committed or rolled back, by whom. It reads the
//!   server's state (14n's `TxnInfo`), so writes Jnana couldn't count still
//!   count as open. `still_open` after `wait_ms` (10 minutes by default,
//!   decision 2); calling again resumes, with no second step in Activity.
//! - `wait { request }` and `requests {}` (14b): collect a request a tool
//!   started with `async: true`, and list the open ones.
//!
//! How each transaction ended is recorded from the registry's `TxnEnded`
//! events ([`on_registry`]): the session publishes it, so a Commit bar
//! click, a typed COMMIT, the agent's own statement and a lost session all
//! arrive the same way.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::{App, AsyncApp, Entity, Global};
use jnana_connections::{ConnectionRegistry, RegistryEvent, SessionKey, TxnEnding};
use jnana_db::RollbackCause;
use jnana_terminal::{RunBy, TerminalTab};
use serde_json::{Value, json};

use super::errors::{bad_args, client_gone};
use super::requests::Found;
use super::tools::{Res, own_terminal, sleep, str_arg};
use super::{ClientId, Hub, Target};
use crate::agent_steps::{AgentState, AgentSteps};

pub const TOOLS: [&str; 3] = ["wait_transaction", "wait", "requests"];

/// How long `wait_transaction` waits by default (decision 2).
const TXN_WAIT_MS: u64 = 600_000;
/// How long `wait` waits for a request by default.
const REQUEST_WAIT_MS: u64 = 30_000;
const POLL: Duration = Duration::from_millis(100);

pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    Some(match tool {
        "wait_transaction" => wait_transaction(client, args, t, cx).await,
        "wait" => wait(client, args, cx).await,
        "requests" => requests(client, cx),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// How transactions ended
// ---------------------------------------------------------------------------

/// How one transaction ended, as `wait_transaction` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ended {
    pub txn: jnana_db::TxnId,
    /// "committed" or "rolled_back".
    pub status: &'static str,
    /// "user", "agent" or "jnana".
    pub ended_by: &'static str,
    pub writes: Option<usize>,
    pub rows_changed: u64,
}

/// The open transaction of a session, as last seen (its counts, for a
/// commit, whose event carries none).
#[derive(Clone, Copy, Debug)]
struct Seen {
    txn: jnana_db::TxnId,
    writes: Option<usize>,
    rows_changed: u64,
}

#[derive(Default)]
struct Txns {
    open: HashMap<SessionKey, Seen>,
    ended: HashMap<SessionKey, Ended>,
    /// The Activity step of a wait on a transaction, so calling again
    /// resumes it instead of adding another (`(step, entry)`).
    waits: HashMap<jnana_db::TxnId, (u32, usize)>,
}
impl Global for Txns {}

/// Who ended a transaction. A rollback Jnana or the server did (timeout,
/// lost session, failed edits) is Jnana's; otherwise the agent's when its
/// own statement was running in the terminal, else the user's.
pub fn ended_by(cause: Option<RollbackCause>, agent_running: bool) -> &'static str {
    match cause {
        Some(RollbackCause::User) | None => {
            if agent_running {
                "agent"
            } else {
                "user"
            }
        }
        Some(_) => "jnana",
    }
}

/// Follows the registry: what each session's transaction is, and how it
/// ended. Called from `agents::start`.
pub(super) fn on_registry(event: &RegistryEvent, t: &Target, cx: &mut App) {
    match event {
        RegistryEvent::TxnChanged(key) => {
            let seen = ConnectionRegistry::global(cx).read(cx).txn(*key).map(|txn| Seen {
                txn: txn.id,
                writes: (!txn.uncounted()).then(|| txn.writes.len()),
                rows_changed: txn.rows_changed,
            });
            if let Some(seen) = seen {
                cx.default_global::<Txns>().open.insert(*key, seen);
            }
        }
        RegistryEvent::TxnEnded(key, ending) => {
            let agent_running = terminal_of(*key, t, cx).is_some_and(|tab| {
                let tab = tab.read(cx);
                tab.is_running() && tab.blocks().last().is_some_and(|b| b.run_by == RunBy::Agent)
            });
            let seen = cx.default_global::<Txns>().open.remove(key);
            // Only the counts of the transaction that ended.
            let seen = seen.filter(|s| s.txn == ending.txn());
            let ended = match *ending {
                TxnEnding::Committed(txn) => Ended {
                    txn,
                    status: "committed",
                    ended_by: ended_by(None, agent_running),
                    writes: seen.and_then(|s| s.writes),
                    rows_changed: seen.map_or(0, |s| s.rows_changed),
                },
                TxnEnding::RolledBack { txn, cause, statements, rows_changed } => Ended {
                    txn,
                    status: "rolled_back",
                    ended_by: ended_by(Some(cause), agent_running),
                    writes: Some(statements),
                    rows_changed,
                },
            };
            cx.default_global::<Txns>().ended.insert(*key, ended);
        }
        _ => {}
    }
}

/// The terminal whose session is `key`.
fn terminal_of(key: SessionKey, t: &Target, cx: &App) -> Option<Entity<TerminalTab>> {
    let ws = t.startup.read(cx).workspace()?;
    ws.read(cx).terminal_tabs().into_iter().find(|tab| tab.read(cx).session_key() == Some(key))
}

/// How the last transaction on `key` ended, if Jnana saw it.
fn last_ended(key: SessionKey, cx: &App) -> Option<Ended> {
    cx.try_global::<Txns>().and_then(|t| t.ended.get(&key).cloned())
}

/// The last transaction on `key` Jnana saw end, and how.
pub(super) fn last_ended_of(key: SessionKey, cx: &App) -> Option<(jnana_db::TxnId, &'static str)> {
    last_ended(key, cx).map(|e| (e.txn, e.status))
}

/// `wait_transaction`'s answer once the transaction ended.
pub fn ended_json(e: &Ended) -> Value {
    json!({ "status": e.status, "writes": e.writes, "rows_changed": e.rows_changed, "ended_by": e.ended_by })
}

/// `still_open` after the wait.
pub fn still_open(writes: Option<usize>, rows: u64) -> Value {
    json!({
        "status": "still_open",
        "writes": writes,
        "rows_changed": rows,
        "ended_by": null,
        "hint": "The user hasn't committed or rolled back yet. Call wait_transaction again to keep waiting; don't ask_user about it.",
    })
}

/// [`still_open`] for an aborted transaction (PostgreSQL, a statement
/// failed in it): `aborted: true`, and it says only ROLLBACK works.
pub fn still_open_aborted(writes: Option<usize>, rows: u64) -> Value {
    let mut v = still_open(writes, rows);
    v["aborted"] = json!(true);
    // Lost only when it held writes (None: uncounted ones).
    v["writes_lost"] = json!(writes.is_none_or(|n| n > 0));
    v["message"] = json!(super::tools::ABORTED);
    v["hint"] = json!("Only the user's Roll back (or a ROLLBACK) ends it; Commit would roll it back too. Call wait_transaction again to keep waiting; don't ask_user about it.");
    v
}

// ---------------------------------------------------------------------------
// wait_transaction
// ---------------------------------------------------------------------------

/// Waits up to `wait` for transaction `txn` of session `key` to end: how
/// it ended, or that it is still open (aborted or not).
async fn watch_transaction(client: ClientId, key: SessionKey, txn: jnana_db::TxnId, wait: Duration, cx: &mut AsyncApp) -> Value {
    let begun = Instant::now();
    loop {
        let now = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).txn(key).map(|t| (t.id, (!t.uncounted()).then(|| t.writes.len()), t.rows_changed, t.aborted())));
        match now {
            Some((id, writes, rows, aborted)) if id == txn => {
                // Timed out, or the agent went: the line goes.
                let gone = cx.update(|cx| Hub::global(cx).read(cx).session_token(client).is_none());
                if begun.elapsed() > wait || gone {
                    return if aborted { still_open_aborted(writes, rows) } else { still_open(writes, rows) };
                }
            }
            // It ended (another may have opened since).
            _ => {
                let ended = cx.update(|cx| last_ended(key, cx)).filter(|e| e.txn == txn);
                return match ended {
                    Some(e) => ended_json(&e),
                    // The session went without a word: the server rolled it back.
                    None => json!({ "status": "rolled_back", "writes": null, "rows_changed": 0, "ended_by": "jnana" }),
                };
            }
        }
        sleep(cx, POLL).await;
    }
}

/// `wait_transaction { file }`: the same wait on a file tab's session
/// (its own transaction, as run_file left it). One step on the file.
async fn wait_file_transaction(client: ClientId, args: &Value, reason: &str, wait: Duration, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = super::file_tools::readable_file(client, args, t, cx)?;
    // Its session now, else the one its last run used (a file tab may give
    // its session back once nothing is open): how the last one ended.
    let id = file.entity_id();
    let Some(key) = cx.update(|cx| file.read(cx).session_key(cx).or_else(|| cx.try_global::<FileSessions>().and_then(|f| f.0.get(&id).copied()))) else {
        return Ok(no_transaction(None));
    };
    let open = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).txn(key).map(|t| t.id));
    let Some(txn) = open else {
        return Ok(no_transaction(cx.update(|cx| last_ended(key, cx))));
    };
    let title = cx.update(|cx| super::file_tools::name_of(&file, cx));
    let (step, ix) = super::file_tools::begin_step(
        client,
        &file,
        "Waiting for your Commit or Roll back",
        reason,
        "is waiting for your Commit or Roll back.",
        AgentState::WaitingCommit(title),
        cx,
    )?;
    let mut out = watch_transaction(client, key, txn, wait, cx).await;
    let outcome = match out["status"].as_str() {
        Some("still_open") => "still open",
        Some("committed") => "committed",
        _ => "rolled back",
    };
    super::file_tools::finish(&file, ix, Some(outcome.into()), cx);
    super::file_tools::calm_strip(client, &file, step, cx);
    out["step"] = json!(step);
    out["file"] = json!(file.entity_id().as_u64());
    Ok(out)
}

async fn wait_transaction(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let reason = str_arg(args, "reason").ok_or_else(|| bad_args("reason", "\"reason\" is required: one sentence on why you wait, shown in Activity"))?.to_string();
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(TXN_WAIT_MS));
    // A file tab's transaction (run_file's): its own session.
    if args.get("file").is_some_and(|f| !f.is_null()) {
        return wait_file_transaction(client, args, &reason, wait, t, cx).await;
    }
    let tab = cx.update(|cx| own_terminal(client, args, cx))?;
    let Some(key) = cx.update(|cx| tab.read(cx).session_key()) else {
        return Ok(no_transaction(None));
    };
    let open = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).txn(key).map(|t| (t.id, (!t.uncounted()).then(|| t.writes.len()), t.rows_changed)));
    let Some((txn, _, _)) = open else {
        return Ok(no_transaction(cx.update(|cx| last_ended(key, cx))));
    };
    // One step per transaction: calling again resumes it.
    let connection = cx.update(|cx| tab.read(cx).connection());
    let title = cx.update(|cx| tab.read(cx).title().to_string());
    let known = cx.update(|cx| cx.try_global::<Txns>().and_then(|w| w.waits.get(&txn).copied()));
    let (step, ix) = match known {
        Some(found) => {
            super::collab_tools::set_state(&tab, AgentState::WaitingCommit(title.clone()), cx);
            found
        }
        None => {
            let found = super::collab_tools::begin_step(&tab, RunBy::Agent, "Waiting for your Commit or Roll back", &reason, AgentState::WaitingCommit(title.clone()), cx);
            cx.update(|cx| cx.default_global::<Txns>().waits.insert(txn, found));
            found
        }
    };
    // The Commit bar says "{agent} is waiting for your Commit or Roll back"
    // while this call waits.
    let agent = cx.update(|cx| Hub::global(cx).read(cx).client_name(client)).unwrap_or_else(|| "The agent".into());
    set_waiter(&tab, Some(agent), cx);
    let answer = watch_transaction(client, key, txn, wait, cx).await;
    set_waiter(&tab, None, cx);
    if answer["status"] != "still_open" {
        let outcome = match answer["status"].as_str() {
            Some("committed") => "committed",
            _ => "rolled back",
        };
        cx.update(|cx| {
            cx.default_global::<Txns>().waits.remove(&txn);
            AgentSteps::global(cx).update(cx, |s, cx| {
                s.update(connection, ix, |e| e.outcome = Some(outcome.into()), cx);
                s.set_state(connection, AgentState::Idle, cx);
            });
        });
    } else {
        // Not waiting any more until it calls again.
        super::collab_tools::set_state(&tab, AgentState::Idle, cx);
    }
    let mut out = answer;
    out["step"] = json!(step);
    Ok(out)
}

/// The Commit bar's waiting line (14a): the agent's name while
/// `wait_transaction` waits, none once it ends (committed, rolled back,
/// timed out, or the agent went).
fn set_waiter(tab: &Entity<TerminalTab>, agent: Option<String>, cx: &mut AsyncApp) {
    cx.update(|cx| tab.update(cx, |t, cx| t.set_commit_waiter(agent.map(Into::into), cx)));
}

/// The session each file tab's last agent run used, so a later
/// wait_transaction can say how its transaction ended.
#[derive(Default)]
struct FileSessions(HashMap<gpui_kit::EntityId, SessionKey>);
impl Global for FileSessions {}

/// Remembers the session file tab `file` ran on (run_file).
pub(super) fn note_file_session(file: gpui_kit::EntityId, key: SessionKey, cx: &mut App) {
    cx.default_global::<FileSessions>().0.insert(file, key);
}

/// No transaction open there: and how the last one ended, if Jnana saw it.
fn no_transaction(last: Option<Ended>) -> Value {
    let mut v = json!({ "status": "no_transaction", "writes": null, "rows_changed": 0, "ended_by": null });
    if let Some(last) = last {
        v["last"] = ended_json(&last);
    }
    v
}

// ---------------------------------------------------------------------------
// Requests (14b)
// ---------------------------------------------------------------------------

/// Starts `tool` as a request of `client`'s session: it runs on in Jnana,
/// and the answer now is its id.
pub(super) fn start_request(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let token = cx.update(|cx| Hub::global(cx).read(cx).session_token(client)).ok_or_else(client_gone)?;
    let id = cx.update(|cx| Hub::global(cx).update(cx, |h, _| h.requests.open(&token, tool, chrono::Utc::now())));
    let mut args = args.clone();
    if let Some(o) = args.as_object_mut() {
        o.remove("async");
        // Its approval knows the request, so closing the terminal can say
        // which request it cancelled.
        o.insert("_request".into(), json!(id));
    }
    let (tool, t2, rid) = (tool.to_string(), t.clone(), id.clone());
    cx.spawn(async move |cx| {
        let call: futures::future::LocalBoxFuture<'_, Res> = Box::pin(super::tools::run(client, &tool, &args, &t2, cx));
        let answer = call.await;
        cx.update(|cx| {
            if let Some(hub) = Hub::try_global(cx) {
                hub.update(cx, |h, _| h.requests.finish(&rid, answer));
            }
        });
    })
    .detach();
    Ok(super::requests::pending(&id))
}

/// `wait { request, wait_ms? }`: the request's normal answer, or
/// `{ status: "pending" }` after `wait_ms`.
async fn wait(client: ClientId, args: &Value, cx: &mut AsyncApp) -> Res {
    let id = str_arg(args, "request").ok_or_else(|| bad_args("request", "\"request\" is required: the id a tool gave with async: true"))?.to_string();
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(REQUEST_WAIT_MS));
    let begun = Instant::now();
    loop {
        let found = cx.update(|cx| {
            let hub = Hub::global(cx);
            let token = hub.read(cx).session_token(client).ok_or_else(client_gone)?;
            hub.update(cx, |h, _| h.requests.take(&id, &token))
        })?;
        match found {
            // A run that answered timed_out is read again: never a stale
            // copy of a run stopped or ended since.
            Found::Done(answer) => return answer.map(|a| cx.update(|cx| super::tools::refreshed(client, a, cx))),
            Found::Pending if begun.elapsed() > wait => {
                return Ok(json!({ "request": id, "status": "pending", "hint": "still waiting for the user; call wait again" }));
            }
            Found::Pending => sleep(cx, POLL).await,
        }
    }
}

/// `requests {}`: this session's open requests.
fn requests(client: ClientId, cx: &mut AsyncApp) -> Res {
    cx.update(|cx| {
        let hub = Hub::global(cx).read(cx);
        let token = hub.session_token(client).ok_or_else(client_gone)?;
        Ok(json!({ "requests": hub.requests.of_session(&token) }))
    })
}

/// The schemas `tools/list` gives.
pub fn tool_list() -> Vec<Value> {
    let terminal = json!({
        "type": ["integer", "string"],
        "description": "One of your terminals (its handle like t1, id or title). Default: the latest you opened.",
    });
    vec![
        json!({
            "name": "wait_transaction",
            "description": "Waits for the transaction your write left open in your terminal (or, with file, in that file tab's own session, as run_file left it) to end, when the user commits or rolls back in Jnana (the answer's transaction says waits_for_user, next: wait_transaction). Use it instead of asking the user whether they committed. Returns status committed, rolled_back, still_open (after wait_ms: call again to keep waiting) or no_transaction (with last: how the last one ended), the writes and rows changed, and ended_by: user, agent or jnana (it rolled back when the session ended). Writes Jnana couldn't count still count as open. async: true returns a request at once; collect it with wait.",
            "inputSchema": { "type": "object", "properties": {
                "terminal": terminal,
                "file": { "description": "A file tab (its id, path or title, or handle like f7) whose transaction to wait for, instead of your terminal's." },
                "wait_ms": { "type": "integer", "description": "How long to wait (default 600000, 10 minutes)." },
                "reason": { "type": "string", "description": "Why you wait, in one sentence; shown in Activity." },
                "async": super::requests::async_schema(),
            }, "required": ["reason"] },
        }),
        json!({
            "name": "wait",
            "description": "Collects a request a tool started with async: true (ask_user, ask_to_run, run waiting for approval, wait_transaction): the tool's normal answer once it has one, or status pending after wait_ms (default 30000). A request is collected once.",
            "inputSchema": { "type": "object", "properties": {
                "request": { "type": "string", "description": "The request id, like r7." },
                "wait_ms": { "type": "integer" },
            }, "required": ["request"] },
        }),
        json!({
            "name": "requests",
            "description": "Your open requests (pending, or done and not collected yet), with the tool and since when (IST).",
            "inputSchema": { "type": "object", "properties": {} },
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_ended_it() {
        assert_eq!(ended_by(None, false), "user", "the Commit bar, or a typed COMMIT");
        assert_eq!(ended_by(None, true), "agent", "the agent's own COMMIT");
        assert_eq!(ended_by(Some(RollbackCause::User), false), "user");
        assert_eq!(ended_by(Some(RollbackCause::SessionLost), false), "jnana");
        assert_eq!(ended_by(Some(RollbackCause::Timeout), true), "jnana");
    }

    #[test]
    fn still_open_says_to_call_again() {
        let v = still_open(Some(2), 5);
        assert_eq!(v["status"], "still_open");
        assert_eq!(v["writes"], 2);
        assert!(v["hint"].as_str().unwrap().contains("wait_transaction again"));
        // Uncounted writes (14n): open, with no number.
        assert_eq!(still_open(None, 0)["writes"], Value::Null);
    }

    #[test]
    fn an_aborted_wait_says_only_rollback_works() {
        let v = still_open_aborted(Some(1), 1);
        assert_eq!((v["status"].clone(), v["aborted"].clone()), (json!("still_open"), json!(true)));
        assert_eq!(v["message"], "The transaction is aborted by an error: only ROLLBACK works; COMMIT would roll it back.");
        assert!(!v["hint"].as_str().unwrap().contains("committed or rolled back yet"));
        assert!(still_open(Some(1), 1).get("aborted").is_none());
    }

    #[test]
    fn no_transaction_tells_how_the_last_one_ended() {
        assert_eq!(no_transaction(None)["status"], "no_transaction");
        assert!(no_transaction(None).get("last").is_none());
        let e = Ended { txn: jnana_db::TxnId::for_test(1), status: "committed", ended_by: "user", writes: Some(1), rows_changed: 3 };
        let v = no_transaction(Some(e));
        assert_eq!(v["last"], json!({ "status": "committed", "writes": 1, "rows_changed": 3, "ended_by": "user" }));
    }
}
