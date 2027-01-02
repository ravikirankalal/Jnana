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

use gpui_kit::{App, AppContext as _, AsyncApp, Entity, Global};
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

/// An [`Ended::status`] for a COMMIT in flight when the session ended.
pub const OUTCOME_UNKNOWN: &str = "outcome_unknown";

/// How one transaction ended, as `wait_transaction` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ended {
    pub txn: jnana_db::TxnId,
    /// "committed", "rolled_back" or [`OUTCOME_UNKNOWN`].
    pub status: &'static str,
    /// "user", "agent" or "jnana".
    pub ended_by: &'static str,
    /// "always_allow" when Jnana committed it by itself under the user's
    /// Always allow (ended_by is then "jnana").
    pub by: Option<&'static str>,
    pub writes: Option<usize>,
    pub rows_changed: u64,
    /// When it ended (live retest 3: `last` had no time, so an older one
    /// read as the latest).
    pub at: chrono::DateTime<chrono::Local>,
    /// Why Jnana rolled it back by itself ([`rollback_why_with`]), when it
    /// did.
    pub why: Option<String>,
}

/// The open transaction of a session, as last seen (its counts, for a
/// commit, whose event carries none).
#[derive(Clone, Copy, Debug)]
struct Seen {
    /// The tab that held the session while it was open: the pool may have
    /// taken it back by the time the end is told.
    holder: Option<gpui_kit::EntityId>,
    txn: jnana_db::TxnId,
    writes: Option<usize>,
    rows_changed: u64,
}

#[derive(Default)]
struct Txns {
    open: HashMap<SessionKey, Seen>,
    ended: HashMap<SessionKey, Ended>,
    /// How the latest ones to end did, newest last: [`STATUSES_KEPT`] of them.
    statuses: std::collections::VecDeque<((SessionKey, jnana_db::TxnId), &'static str)>,
}
/// Far more than end while one card or held write waits on its transaction.
const STATUSES_KEPT: usize = 512;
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
        Some(RollbackCause::Agent) => "agent",
        Some(_) => "jnana",
    }
}

/// Since when Jnana follows transactions (its first registry event), for
/// "none ended since …".
static WATCHING_SINCE: std::sync::OnceLock<chrono::DateTime<chrono::Local>> = std::sync::OnceLock::new();

/// Follows the registry: what each session's transaction is, and how it
/// ended. Called from `agents::start`.
pub(super) fn on_registry(event: &RegistryEvent, t: &Target, cx: &mut App) {
    WATCHING_SINCE.get_or_init(chrono::Local::now);
    match event {
        RegistryEvent::TxnChanged(key) => {
            let holder = ConnectionRegistry::global(cx).read(cx).holder_of(*key);
            let seen = ConnectionRegistry::global(cx).read(cx).txn(*key).map(|txn| Seen {
                holder,
                txn: txn.id,
                writes: (!txn.uncounted()).then(|| txn.writes.len()),
                rows_changed: txn.rows_changed,
            });
            if let Some(mut seen) = seen {
                let open = &mut cx.default_global::<Txns>().open;
                if let Some(before) = open.get(key).filter(|b| b.txn == seen.txn) {
                    seen.holder = seen.holder.or(before.holder);
                }
                open.insert(*key, seen);
                // What an agent's run has open holds its writes (`unsaved`).
                let running = agent_running_on(*key, holder, t, cx);
                super::unsaved::opened(*key, seen.txn, running, cx);
            }
        }
        RegistryEvent::TxnEnded(key, ending) => {
            let agent_running = terminal_of(*key, t, cx).is_some_and(|tab| {
                let tab = tab.read(cx);
                tab.is_running() && tab.blocks().last().is_some_and(|b| b.run_by == RunBy::Agent)
            });
            // Jnana's automatic COMMIT under Always allow runs as an agent
            // block tagged "Always allowed": Jnana sent it, not the agent.
            let automatic = agent_running
                && terminal_of(*key, t, cx).is_some_and(|tab| {
                    let tab = tab.read(cx);
                    let engine = tab.engine();
                    tab.blocks().last().is_some_and(|b| {
                        // Not the agent's own COMMIT sent under its
                        // allowance ("Committed · Always allow …"): that one
                        // is the agent's.
                        b.agent.as_ref().is_some_and(|a| a.always_allowed.is_some() && a.reason.starts_with("Committed automatically"))
                            && jnana_db::AllowKind::is_commit(&b.input, engine)
                    })
                });
            let seen = cx.default_global::<Txns>().open.remove(key);
            // Only the counts of the transaction that ended.
            let seen = seen.filter(|s| s.txn == ending.txn());
            let at = chrono::Local::now();
            let ended = match *ending {
                TxnEnding::Committed(txn) => Ended {
                    txn,
                    status: "committed",
                    ended_by: if automatic { "jnana" } else { ended_by(None, agent_running) },
                    by: automatic.then_some("always_allow"),
                    writes: seen.and_then(|s| s.writes),
                    rows_changed: seen.map_or(0, |s| s.rows_changed),
                    at,
                    why: None,
                },
                TxnEnding::RolledBack { txn, cause, statements, rows_changed } => {
                    let by = ended_by(Some(cause), agent_running);
                    let limit = ConnectionRegistry::global(cx).read(cx).profile(key.connection).and_then(|p| p.auto_rollback);
                    Ended {
                        txn,
                        status: "rolled_back",
                        ended_by: by,
                        by: None,
                        // Unsaid where the server held writes that none were
                        // counted of (a CALL, a DO or PL/SQL block).
                        writes: seen.map_or(Some(statements), |s| s.writes.map(|_| statements)),
                        rows_changed,
                        at,
                        why: (by == "jnana").then(|| rollback_why_with(cause, limit)),
                    }
                }
                // The session ended with its COMMIT in flight: neither
                // committed nor rolled back, and never noted as lost.
                TxnEnding::Unknown { txn, statements, rows_changed, inside, prepared } => Ended {
                    txn,
                    status: OUTCOME_UNKNOWN,
                    // A statement's own, where a procedure or block ended it.
                    ended_by: match (prepared, inside) {
                        (true, _) => "prepare",
                        (_, true) => "statement",
                        _ => "jnana",
                    },
                    by: None,
                    writes: Some(statements),
                    rows_changed,
                    at,
                    why: None,
                },
            };
            if let TxnEnding::RolledBack { cause, .. } = *ending
                && ended.ended_by == "jnana"
            {
                note_lost(*key, cause, &ended, t, cx);
            }
            let holder = seen.and_then(|s| s.holder).or_else(|| ConnectionRegistry::global(cx).read(cx).holder_of(*key));
            super::session_state::news::transaction_ended(*key, holder, &ended, t, cx);
            let running = agent_running || agent_running_on(*key, holder, t, cx);
            let cause = match *ending {
                TxnEnding::RolledBack { cause, .. } => Some(cause),
                _ => None,
            };
            // The agent's COMMIT is what ran as it ended.
            let committing = agent_running
                && terminal_of(*key, t, cx).is_some_and(|tab| {
                    let tab = tab.read(cx);
                    let engine = tab.engine();
                    tab.blocks().last().is_some_and(|b| jnana_db::AllowKind::is_commit(&b.input, engine))
                });
            let undone = super::unsaved::undone_by_user(*key, ended.txn, t, cx);
            super::unsaved::ended(*key, &ended, cause, ended.writes, undone, running, committing, cx);
            let txns = cx.default_global::<Txns>();
            txns.statuses.push_back(((*key, ended.txn), ended.status));
            if txns.statuses.len() > STATUSES_KEPT {
                txns.statuses.pop_front();
            }
            txns.ended.insert(*key, ended);
        }
        _ => {}
    }
}

/// Transactions of agents' sessions that Jnana (or the server) rolled
/// back by itself, per session token, for the agent's next answer
/// (`transaction_lost`, taken once). Never silent: Activity says it too.
#[derive(Default)]
struct LostTxns(HashMap<String, Vec<Value>>);
impl Global for LostTxns {}

/// Why Jnana rolled a transaction back by itself, as the lines say it.
pub(super) fn rollback_why(cause: RollbackCause) -> &'static str {
    match cause {
        RollbackCause::Timeout => "it was left open too long",
        RollbackCause::SessionLost => "the connection's session ended",
        RollbackCause::Server => "the server rolled it back",
        RollbackCause::Failed => "a statement in it failed",
        RollbackCause::User => "you rolled it back",
        RollbackCause::Agent => "the agent rolled it back",
    }
}

/// "1 row change undone", "3 row changes undone", "2 writes undone"; `None`
/// where there was nothing to undo, which is not worth saying.
fn undone_words(writes: Option<usize>, rows: u64) -> Option<String> {
    Some(match (rows, writes) {
        (1, _) => "1 row change undone".into(),
        (0, Some(1)) => "1 write undone".into(),
        (0, Some(n)) if n > 0 => format!("{n} writes undone"),
        (0, Some(_)) => return None,
        (0, None) => "writes Jnana couldn’t count undone".into(),
        (n, _) => format!("{n} row changes undone"),
    })
}

/// [`rollback_why`] with the connection's limit for a timeout: "it was
/// left open longer than 5 minutes" (live retest 5: "too long" said no
/// limit).
pub(super) fn rollback_why_with(cause: RollbackCause, limit: Option<std::time::Duration>) -> String {
    match (cause, limit) {
        (RollbackCause::Timeout, Some(limit)) => {
            format!("it was left open longer than {}, the connection's automatic rollback limit", span_words(limit))
        }
        _ => rollback_why(cause).to_string(),
    }
}

/// "5 minutes", "90 seconds".
pub(super) fn span_words(span: std::time::Duration) -> String {
    let secs = span.as_secs();
    if secs % 60 == 0 {
        let m = secs / 60;
        format!("{m} minute{}", if m == 1 { "" } else { "s" })
    } else {
        format!("{secs} seconds")
    }
}

/// Where the server did the rollback (the session ended, or it chose to),
/// the words that say so: `why` is [`rollback_why`]'s.
pub(super) fn done_by_server(why: &str) -> Option<&'static str> {
    if why == rollback_why(RollbackCause::SessionLost) {
        Some("The session ended, so the server rolled back the open transaction")
    } else {
        (why == rollback_why(RollbackCause::Server)).then_some("The server rolled back the open transaction")
    }
}

/// Who a rollback's answer names, and how its sentence starts.
fn rolled_back_by(why: &str) -> (&'static str, String) {
    match done_by_server(why) {
        Some(lead) => ("server", lead.to_string()),
        None => ("jnana", format!("Jnana rolled back the open transaction by itself ({why})")),
    }
}

/// The agent's `transaction_lost` entry for a rollback not asked for; `why`
/// from [`rollback_why_with`].
fn lost_json(where_: &str, handle: Option<String>, why: &str, e: &Ended, at: &str) -> Value {
    let (by, lead) = rolled_back_by(why);
    json!({
        "where": where_,
        "handle": handle,
        "status": "rolled_back",
        "ended_by": by,
        "why": why,
        "writes": e.writes,
        "rows_changed": e.rows_changed,
        "at": at,
        "message": match undone_words(e.writes, e.rows_changed) {
            Some(undone) => format!("{lead}: {undone}. Nothing in it is saved; run the writes again if they are still wanted."),
            None => format!("{lead}. No write was counted in it."),
        },
    })
}

/// A rollback Jnana did on session `key`: Jnana's line in its connection's
/// log ("rolled back the open transaction · In Terminal 2, the
/// connection's session ended: 1 row change undone · Rolled back
/// automatically", with what the agent is told) and, when the session was an agent's
/// terminal or file, its `transaction_lost` for the agent's next answer.
fn note_lost(key: SessionKey, cause: RollbackCause, e: &Ended, t: &Target, cx: &mut App) {
    let at = super::sessions::clock(chrono::Local::now());
    let terminal = terminal_of(key, t, cx);
    let file = terminal.is_none().then(|| file_of(key, t, cx)).flatten();
    let hub = Hub::try_global(cx);
    let (token, where_, handle, connection, by_agent) = if let Some(tab) = &terminal {
        let token = hub.as_ref().and_then(|h| h.read(cx).session_of_terminal(tab, cx));
        let handle = token.as_deref().and_then(|tk| hub.as_ref().and_then(|h| h.read(cx).handle_in(tk, super::handles::Kind::Terminal, tab.entity_id().as_u64())));
        let r = tab.read(cx);
        (token, r.title().to_string(), handle, Some(r.connection()), r.last_agent().is_some() || r.agent().is_some())
    } else if let Some(file) = &file {
        let token = hub.as_ref().and_then(|h| h.read(cx).live_session_of_file(file.entity_id()));
        let handle = token.as_deref().and_then(|tk| hub.as_ref().and_then(|h| h.read(cx).handle_in(tk, super::handles::Kind::File, file.entity_id().as_u64())));
        let f = file.read(cx);
        (token.clone(), super::file_tools::name_of(file, cx), handle, f.connection(cx), token.is_some())
    } else {
        return;
    };
    if !by_agent && token.is_none() {
        return;
    }
    let limit = ConnectionRegistry::global(cx).read(cx).profile(key.connection).and_then(|p| p.auto_rollback);
    let why = rollback_why_with(cause, limit);
    let lost = lost_json(&where_, handle, &why, e, &at);
    if let Some(connection) = connection {
        // Jnana's, on the agent's thread (canvas agent activity, Spec (a)):
        // what it undid and why, and what the agent is told.
        let steps = AgentSteps::global(cx);
        let entry = crate::agent_steps::Entry {
            by: RunBy::Jnana,
            title: done_by_server(&why).map_or("Rolled back the open transaction", |_| "The server rolled back the open transaction").into(),
            tab: terminal.as_ref().map(Entity::downgrade),
            file: file.as_ref().map(Entity::downgrade),
            outcome: Some(done_by_server(&why).map_or("rolled back automatically", |_| "rolled back by the server").into()),
            ..Default::default()
        };
        let undone = undone_words(e.writes, e.rows_changed).map(|u| format!(": {u}")).unwrap_or_default();
        let sentence = format!("In {where_}, {why}{undone}.");
        let told = crate::agent_steps::Told { sub: sentence, answer: lost.to_string(), at: chrono::Local::now(), failed: false };
        steps.update(cx, |s, cx| {
            s.push_told(connection, entry, told, cx);
        });
    }
    if let Some(token) = token {
        cx.default_global::<LostTxns>().0.entry(token).or_default().push(lost);
    }
}

/// The file tab whose own session is `key`.
fn file_of(key: SessionKey, t: &Target, cx: &App) -> Option<Entity<jnana_query::QueryTab>> {
    let ws = t.startup.read(cx).workspace()?;
    ws.read(cx).all_query_tabs().into_iter().find(|q| q.read(cx).session_key(cx) == Some(key))
}

/// The rollbacks Jnana did on session `token`'s transactions since its
/// last answer (taken once), for `transaction_lost` on the next one.
pub(super) fn take_lost(token: &str, cx: &mut App) -> Vec<Value> {
    cx.try_global::<LostTxns>().is_some_and(|l| l.0.contains_key(token)).then(|| cx.default_global::<LostTxns>().0.remove(token).unwrap_or_default()).unwrap_or_default()
}

/// The terminal whose session is `key`.
fn terminal_of(key: SessionKey, t: &Target, cx: &App) -> Option<Entity<TerminalTab>> {
    let ws = t.startup.read(cx).workspace()?;
    ws.read(cx).terminal_tabs().into_iter().find(|tab| tab.read(cx).session_key() == Some(key))
}

/// How the last transaction on `key` ended, if Jnana saw it.
pub(super) fn last_ended(key: SessionKey, cx: &App) -> Option<Ended> {
    cx.try_global::<Txns>().and_then(|t| t.ended.get(&key).cloned())
}

/// How transaction `txn` of `key` ended, if Jnana saw it end: asked of one
/// that others may have followed.
pub(super) fn status_of(key: SessionKey, txn: jnana_db::TxnId, cx: &App) -> Option<&'static str> {
    cx.try_global::<Txns>().and_then(|t| t.statuses.iter().rev().find(|(of, _)| *of == (key, txn)).map(|(_, status)| *status))
}

/// Whether an agent's run goes on session `key` now: its terminal's, or the
/// run of the file tab that holds it (`holder`, who may have handed it back).
fn agent_running_on(key: SessionKey, holder: Option<gpui_kit::EntityId>, t: &Target, cx: &App) -> bool {
    if let Some(tab) = terminal_of(key, t, cx) {
        let tab = tab.read(cx);
        return tab.is_running() && tab.blocks().last().is_some_and(|b| b.run_by == RunBy::Agent);
    }
    let held_by = holder.and_then(|id| t.startup.read(cx).workspace()?.read(cx).all_query_tabs().into_iter().find(|q| q.entity_id() == id));
    // Never the user's own run in that tab.
    held_by.or_else(|| file_of(key, t, cx)).is_some_and(|f| f.read(cx).is_agent_run())
}

/// The last transaction on `key` Jnana saw end, and how.
pub(super) fn last_ended_of(key: SessionKey, cx: &App) -> Option<(jnana_db::TxnId, &'static str)> {
    last_ended(key, cx).map(|e| (e.txn, e.status))
}

/// `wait_transaction`'s answer once the transaction ended.
pub fn ended_json(e: &Ended) -> Value {
    let mut v = json!({ "status": e.status, "writes": e.writes, "rows_changed": e.rows_changed, "ended_by": e.ended_by, "at": super::sessions::clock_s(e.at) });
    // Jnana's automatic commit says why it was allowed (also in `last`).
    if let Some(by) = e.by {
        v["by"] = json!(by);
    }
    // Why Jnana rolled it back by itself (live Oracle retest: a file's
    // said only ended_by jnana).
    if e.status == OUTCOME_UNKNOWN && e.ended_by == "prepare" {
        v["why"] = json!("PREPARE TRANSACTION prepared it");
        v["message"] = json!(
            "The transaction is prepared: it is neither committed nor rolled back until COMMIT PREPARED or ROLLBACK PREPARED, under the name its PREPARE TRANSACTION gave. Don't run its writes again."
        );
    } else if e.status == OUTCOME_UNKNOWN && e.ended_by == "statement" {
        v["why"] = json!("a statement ended the transaction itself (a procedure or block), and the server doesn't say how");
        v["message"] = json!(
            "A statement ended the open transaction itself and the server doesn't say how, so whether the earlier changes were committed is unknown. Don't run them again: check the data first (or ask the user)."
        );
    } else if e.status == OUTCOME_UNKNOWN {
        // Never told as committed or rolled back: nobody knows which. An
        // agent told "undone" would run the writes again, and on a COMMIT
        // that landed that applies each one twice.
        v["why"] = json!("the connection's session ended while its COMMIT ran");
        v["message"] = json!(
            "The session ended while the COMMIT ran, so it may or may not have committed. Don't run its writes again: check the data first (or ask the user)."
        );
    } else if let Some(why) = &e.why {
        v["why"] = json!(why);
        let (by, lead) = rolled_back_by(why);
        v["ended_by"] = json!(by);
        v["message"] = json!(format!("{lead}. Nothing in it is saved; run the writes again if they are still wanted."));
    } else if e.ended_by == "user" {
        // The user's own end says so too (explore-pg trace: no why).
        let (why, message) = if e.status == "committed" {
            ("the user committed it in Jnana (the Commit bar's Commit, or their own COMMIT)", "The user committed it: the writes are saved.")
        } else {
            ("the user rolled it back in Jnana (the Commit bar's Roll back, or their own ROLLBACK)", "The user rolled it back: nothing in it is saved. Don't run the writes again unless the user asks.")
        };
        v["why"] = json!(why);
        v["message"] = json!(message);
    }
    v
}

/// `still_open` after the wait.
pub fn still_open(writes: Option<usize>, rows: u64) -> Value {
    json!({
        "status": "still_open",
        "writes": writes,
        "rows_changed": rows,
        "ended_by": null,
        "hint": "The user hasn't committed or rolled back yet. Call wait_transaction again to keep waiting.",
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
    v["hint"] = json!("Only a Roll back ends it; Commit would roll it back too. Call wait_transaction again to keep waiting.");
    v
}

// ---------------------------------------------------------------------------
// wait_transaction
// ---------------------------------------------------------------------------

/// Waits up to `wait` for transaction `txn` of session `key` to end: how
/// it ended, or that it is still open (aborted or not).
async fn watch_transaction(client: ClientId, key: SessionKey, txn: jnana_db::TxnId, wait: Duration, args: &Value, cx: &mut AsyncApp) -> Value {
    let begun = Instant::now();
    loop {
        let now = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).txn(key).map(|t| (t.id, (!t.uncounted()).then(|| t.writes.len()), t.rows_changed, t.aborted())));
        match now {
            Some((id, writes, rows, aborted)) if id == txn => {
                // The user released the connection: the transaction stays
                // open and is theirs; the wait ends now.
                if let Some(released) = cx.update(|cx| super::release::during(client, key.connection, begun, cx)) {
                    return json!({
                        "status": "released",
                        "writes": writes,
                        "rows_changed": rows,
                        "ended_by": null,
                        "owner": "user",
                        "message": "The user released the connection while you waited: the transaction stays open and is the user's now. Don't commit or roll it back; it is no longer yours to wait on.",
                        "released": [released],
                    });
                }
                // Timed out, or the agent went: the line goes.
                let gone = cx.update(|cx| Hub::global(cx).read(cx).session_token(client).is_none());
                // Its code run stopped or ended: nothing waits on for it.
                let over = cx.update(|cx| super::halt::run_over(args, cx)).is_some();
                if begun.elapsed() > wait || gone || over {
                    return if aborted { still_open_aborted(writes, rows) } else { still_open(writes, rows) };
                }
            }
            // It ended (another may have opened since).
            _ => {
                let ended = cx.update(|cx| last_ended(key, cx)).filter(|e| e.txn == txn);
                return match ended {
                    Some(e) => ended_json(&e),
                    // The session went without a word: the server rolled it back.
                    None => json!({ "status": "rolled_back", "writes": null, "rows_changed": 0, "ended_by": "server" }),
                };
            }
        }
        sleep(cx, POLL).await;
    }
}

/// `wait_transaction { file }`: the same wait on a file tab's session
/// (its own transaction, as run_file left it). One step on the file.
/// `rollback: true` on a transaction that isn't the agent's own.
const USERS_ROLLBACK: &str = "the open transaction isn't only yours: the user commits or rolls it back, also when it is aborted or holds nothing. Call wait_transaction without rollback to learn how it ended";

/// Why the open transaction on `key` holds nothing the user could save:
/// it has no writes, or (PostgreSQL) an error aborted it. None while it
/// holds writes (or ones Jnana couldn't count) that only the user ends.
fn holds_nothing(key: SessionKey, cx: &App) -> Option<&'static str> {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let t = registry.txn(key)?;
    if t.aborted() {
        Some("it is aborted by an error, so nothing in it can be saved any more")
    } else if t.writes.is_empty() && !t.uncounted() {
        let unknown = registry.profile(key.connection).is_some_and(|p| zero_is_unknown(p.engine));
        Some(if unknown { WRITES_UNKNOWN } else { "it holds no changes (0 writes)" })
    } else {
        None
    }
}

/// Whether "0 writes" is no proof of none there. Such a transaction is the
/// agent's to end all the same, and nothing says it holds or lost nothing:
/// every place that would asks this, and says [`WRITES_UNKNOWN`].
pub(crate) use jnana_db::zero_is_unknown;

/// What "0 writes" means there.
pub(crate) const WRITES_UNKNOWN: &str = "no write was counted in it, but on MySQL and MariaDB a write a function makes inside a SELECT isn't counted, so whether anything was written isn't known";

/// The step's line in Activity for a wait that ends a transaction with
/// nothing counted, or only looks at it.
fn rollback_step(rollback: bool, why: &str) -> &'static str {
    match (rollback, why == WRITES_UNKNOWN) {
        (false, _) => "Checked the open transaction",
        (true, false) => "Rolled back a transaction that held nothing to save",
        (true, true) => "Rolled back a transaction with no write counted",
    }
}

/// A transaction that holds nothing (explore-pg trace: the agent waited
/// for the user's Commit on an aborted, 0-write transaction): never a wait
/// on the user. With `rollback: true` Jnana rolls it back now, without a
/// card, on a step of its own; otherwise the answer says the agent may.
/// The answer, and the step's outcome.
async fn end_empty(tab: gpui_kit::EntityId, key: SessionKey, txn: jnana_db::TxnId, why: &str, rollback: bool, client: ClientId, cx: &mut AsyncApp) -> (Value, &'static str) {
    // Whether ending it is known to lose nothing.
    let known = why != WRITES_UNKNOWN;
    if !rollback {
        let mut v = still_open(Some(0), 0);
        // Never claimed where it isn't known.
        if known {
            v["holds_nothing"] = json!(true);
        }
        v["why"] = json!(why);
        v["waits_for_user"] = json!(false);
        let lost = if known { "Nothing is lost by ending it; " } else { "" };
        v["message"] = json!(format!("Not waiting for the user: {why}. {lost}ROLLBACK it yourself."));
        v["hint"] = json!("Call wait_transaction again with rollback: true and Jnana rolls it back now (no card; Activity shows it), or send ROLLBACK in that session.");
        v["next_args"] = json!({ "rollback": true });
        return (v, if known { "holds nothing to save" } else { "no write counted" });
    }
    let sent = cx.update(|cx| {
        let txns = jnana_query::txn::Transactions::ensure(cx);
        let sent = txns.update(cx, |t, cx| {
            let free = !t.is_busy(key);
            t.rollback(key, txn, cx);
            free && t.is_busy(key)
        });
        // Written down as the agent's only when it went: a session busy
        // with another end takes nothing, and its end isn't the agent's.
        if sent {
            super::session_state::news::agent_did(client, jnana_connections::acts::Did::Ended, tab, cx);
        }
        sent
    });
    // A ROLLBACK already sent: its end is waited for whatever the run does.
    let mut out = watch_transaction(client, key, txn, Duration::from_secs(5), &Value::Null, cx).await;
    let done = out["status"] != "still_open";
    // Ours only when it was sent and rolled back: the user's own end already
    // on its way keeps their words.
    let ours = done && sent && out["status"] == "rolled_back";
    if ours {
        out["ended_by"] = json!("agent");
        // Not the user's words: Jnana sent it for the agent, and `last`
        // keeps saying so (MySQL, MariaDB: the end is the session's
        // "user" one, with no statement of the agent's running).
        out["why"] = json!("you asked Jnana to roll it back (wait_transaction with rollback: true)");
        cx.update(|cx| {
            if let Some(e) = cx.default_global::<Txns>().ended.get_mut(&key).filter(|e| e.txn == txn && e.ended_by == "user") {
                e.ended_by = "agent";
            }
        });
        let lost = if known { ", so nothing was lost" } else { "" };
        out["message"] = json!(format!("Rolled back at your request, without a card: {why}{lost}."));
    } else if !done && sent {
        out["message"] = json!("Jnana sent the ROLLBACK, but hasn't seen the transaction end within 5 s. Call wait_transaction again to learn how it ended.");
    }
    let step = match (ours, out["status"].as_str()) {
        (true, _) if known => "rolled back (held nothing to save)",
        (true, _) => "rolled back (no write counted)",
        (false, Some("committed")) => "committed",
        (false, Some("rolled_back")) => "rolled back",
        (false, _) if sent => "rollback sent, end not seen yet",
        (false, _) => "still open",
    };
    (out, step)
}

async fn wait_file_transaction(client: ClientId, args: &Value, reason: &str, wait: Duration, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = super::file_tools::readable_file(client, args, t, cx)?;
    // The wait is shown where it waits, never over what the user decides.
    if super::hold::deciding(t, cx).is_none() {
        super::file_tools::show(&file, t, cx)?;
    }
    // A table tab's edit transaction is the grid's to watch.
    if let Some(answer) = super::table_tools::wait_end(client, &file, wait, cx).await {
        return Ok(answer);
    }
    // Its session now, else the one its last run used (a file tab may give
    // its session back once nothing is open): how the last one ended.
    let id = file.entity_id();
    // Nothing open: still a step of its own (live retest 2).
    let none_open = |last: Option<Ended>, cx: &mut AsyncApp| -> Res {
        let (step, ix) = super::file_tools::begin_step(client, &file, "Checked for an open transaction", reason, "is working in this file with you.", AgentState::Idle, cx)?;
        super::record::claim_file(args, &file, ix, cx);
        super::file_tools::finish(&file, ix, Some("none open".into()), cx);
        let mut v = no_transaction(last, 0, WATCHING_SINCE.get().copied());
        v["step"] = json!(step);
        cx.update(|cx| {
            let here = file.read(cx).session_key(cx);
            let elsewhere = super::tools::uncommitted_elsewhere(client, here, "committed", cx);
            super::tools::say_elsewhere(&mut v, elsewhere);
        });
        Ok(v)
    };
    let Some(key) = cx.update(|cx| file.read(cx).session_key(cx).or_else(|| cx.try_global::<FileSessions>().and_then(|f| f.0.get(&id).copied()))) else {
        return none_open(None, cx);
    };
    let open = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).txn(key).map(|t| t.id));
    let Some(txn) = open else {
        let last = cx.update(|cx| last_ended(key, cx));
        return none_open(last, cx);
    };
    let title = cx.update(|cx| super::file_tools::name_of(&file, cx));
    let rollback = args.get("rollback").and_then(Value::as_bool).unwrap_or(false);
    // Only the agent's own is ever ended at its request.
    let theirs = cx.update(|cx| file.read(cx).users_txn_open(cx));
    if rollback && theirs {
        return Err(bad_args("rollback", USERS_ROLLBACK));
    }
    if let Some(why) = cx.update(|cx| holds_nothing(key, cx)).filter(|_| !theirs) {
        let what = rollback_step(rollback, why);
        let (step, ix) = super::file_tools::begin_step(client, &file, what, reason, "is working in this file with you.", AgentState::Idle, cx)?;
        super::record::claim_file(args, &file, ix, cx);
        let (mut out, outcome) = end_empty(file.entity_id(), key, txn, why, rollback, client, cx).await;
        super::file_tools::finish(&file, ix, Some(outcome.into()), cx);
        out["step"] = json!(step);
        out["file"] = json!(id.as_u64());
        if out["status"] == "still_open" {
            out["next_args"]["file"] = json!(id.as_u64());
        }
        return Ok(out);
    }
    if rollback {
        return Err(bad_args("rollback", "rollback: true is only for a transaction that holds nothing to save (0 writes, or aborted); this one holds writes the user commits or rolls back"));
    }
    let (step, ix) = super::file_tools::begin_step(
        client,
        &file,
        "Waiting for your Commit or Roll back",
        reason,
        "is waiting for your Commit or Roll back.",
        AgentState::WaitingCommit(title),
        cx,
    )?;
    super::record::claim_file(args, &file, ix, cx);
    let mut out = watch_transaction(client, key, txn, wait, args, cx).await;
    let outcome = match out["status"].as_str() {
        Some("still_open") => "still open",
        Some("committed") => "committed",
        Some("released") => "yours now: you released the connection",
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
    if super::hold::deciding(t, cx).is_none() {
        super::tools::show_tab(&tab, t, cx)?;
    }
    // Nothing open: still a step of its own (live retest 2: it had none).
    let none_open = |last: Option<Ended>, cx: &mut AsyncApp| {
        let (step, ix) = super::collab_tools::begin_step(&tab, RunBy::Agent, "Checked for an open transaction", &reason, AgentState::Idle, cx);
        super::record::claim_tab(args, &tab, ix, cx);
        let connection = cx.update(|cx| tab.read(cx).connection());
        cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, ix, |e| e.outcome = Some("none open".into()), cx)));
        let saved = cx.update(|cx| writes_after(&tab, last.as_ref().map(|l| l.at), cx));
        let mut v = no_transaction(last, saved, WATCHING_SINCE.get().copied());
        v["step"] = json!(step);
        cx.update(|cx| {
            let here = tab.read(cx).session_key();
            let elsewhere = super::tools::uncommitted_elsewhere(client, here, "committed", cx);
            super::tools::say_elsewhere(&mut v, elsewhere);
        });
        v
    };
    let Some(key) = cx.update(|cx| tab.read(cx).session_key()) else {
        return Ok(none_open(None, cx));
    };
    let open = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).txn(key).map(|t| (t.id, (!t.uncounted()).then(|| t.writes.len()), t.rows_changed)));
    let Some((txn, _, _)) = open else {
        let last = cx.update(|cx| last_ended(key, cx));
        return Ok(none_open(last, cx));
    };
    // A step per call (live retest 5: two calls both said step 14); a
    // call that ends still open says so on its own step.
    let connection = cx.update(|cx| tab.read(cx).connection());
    let title = cx.update(|cx| tab.read(cx).title().to_string());
    let rollback = args.get("rollback").and_then(Value::as_bool).unwrap_or(false);
    let theirs = cx.update(|cx| super::tools::users_txn_open(&tab, cx));
    if rollback && theirs {
        return Err(bad_args("rollback", USERS_ROLLBACK));
    }
    if let Some(why) = cx.update(|cx| holds_nothing(key, cx)).filter(|_| !theirs) {
        let what = rollback_step(rollback, why);
        let (step, ix) = super::collab_tools::begin_step(&tab, RunBy::Agent, what, &reason, AgentState::Idle, cx);
        super::record::claim_tab(args, &tab, ix, cx);
        let (mut out, outcome) = end_empty(tab.entity_id(), key, txn, why, rollback, client, cx).await;
        cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, ix, |e| e.outcome = Some(outcome.into()), cx)));
        out["step"] = json!(step);
        return Ok(out);
    }
    if rollback {
        return Err(bad_args("rollback", "rollback: true is only for a transaction that holds nothing to save (0 writes, or aborted); this one holds writes the user commits or rolls back"));
    }
    let (step, ix) = super::collab_tools::begin_step(&tab, RunBy::Agent, "Waiting for your Commit or Roll back", &reason, AgentState::WaitingCommit(title.clone()), cx);
    super::record::claim_tab(args, &tab, ix, cx);
    // The Commit bar says "{agent} is waiting for your Commit or Roll back"
    // while this call waits: its registered name (Qa19Bot), as the status
    // bar says it, never its client's (live check: "Claude Code").
    let agent = cx.update(|cx| super::name_of_agent(client, &tab, cx));
    // Its commits always allowed here (and only its writes in it): the tab
    // commits by itself, with its visible line, instead of waiting.
    cx.update(|cx| super::allow::sync_tab(&tab, cx));
    let auto = cx
        .update_window(t.window, |_, window, cx| tab.update(cx, |tab, cx| tab.commit_automatically(Some(step), window, cx)))
        .is_ok_and(|a| a != jnana_terminal::AutoCommit::No);
    if !auto {
        set_waiter(&tab, Some(agent), cx);
    }
    let mut answer = watch_transaction(client, key, txn, wait, args, cx).await;
    set_waiter(&tab, None, cx);
    // Said only when Jnana's COMMIT did end it (ended_by jnana): a failed
    // automatic COMMIT leaves the transaction open, and the answer says so.
    if auto && answer["status"] == json!("committed") {
        answer["by"] = json!("always_allow");
        answer["ended_by"] = json!("jnana");
        answer["message"] = json!("Committed without asking: the user chose Always allow your writes on this connection, which carries their commit. The terminal says \"Committed automatically\".");
    }
    if answer["status"] != "still_open" {
        let outcome = match answer["status"].as_str() {
            Some("committed") => "committed",
            Some("released") => "yours now: you released the connection",
            _ => "rolled back",
        };
        cx.update(|cx| {
            AgentSteps::global(cx).update(cx, |s, cx| {
                s.update(connection, ix, |e| e.outcome = Some(outcome.into()), cx);
                s.set_state(connection, AgentState::Idle, cx);
            });
        });
    } else {
        // Not waiting any more until it calls again (its next call is a
        // step of its own).
        cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, ix, |e| e.outcome = Some("still open".into()), cx)));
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

/// No transaction open there: how the last one ended, with its time, if
/// Jnana saw it, else "none since"; `saved_since`: the writes that ran
/// after it with none open (each commits by itself), so `last`
/// never reads as the latest when it isn't (live retest 3). `since`: when
/// Jnana began to watch (the session's start), for "none since".
fn no_transaction(last: Option<Ended>, saved_since: usize, since: Option<chrono::DateTime<chrono::Local>>) -> Value {
    let mut v = json!({ "status": "no_transaction", "writes": null, "rows_changed": 0, "ended_by": null });
    let after = if last.is_some() { " after it" } else { "" };
    let autocommit = match saved_since {
        0 => String::new(),
        1 => format!(" 1 write ran{after} with no transaction open (it commits by itself), so it was saved as it ran."),
        n => format!(" {n} writes ran{after} with no transaction open (they commit by themselves), so each was saved as it ran."),
    };
    match &last {
        Some(last) => {
            v["last"] = ended_json(last);
            v["message"] = json!(format!(
                "No transaction is open. The last one Jnana saw end was {} at {} (ended_by {}).{autocommit}",
                last.status.replace('_', " "),
                super::sessions::clock_s(last.at),
                last.ended_by
            ));
        }
        None => {
            v["last"] = Value::Null;
            let since = since.map(|s| format!(" since {}", super::sessions::clock_s(s))).unwrap_or_default();
            v["message"] = json!(format!("No transaction is open, and none ended{since}.{autocommit}"));
        }
    }
    if saved_since > 0 {
        v["saved_since_last"] = json!(saved_since);
    }
    v
}

/// The writes in `tab` that finished after `after` (all of them when
/// `None`): with no transaction open now, each was saved as it ran.
fn writes_after(tab: &Entity<TerminalTab>, after: Option<chrono::DateTime<chrono::Local>>, cx: &App) -> usize {
    tab.read(cx)
        .blocks()
        .iter()
        .filter(|b| b.rows_changed().is_some())
        .filter(|b| match (b.finished, after) {
            (Some(f), Some(a)) => f > a,
            (Some(_), None) => true,
            (None, _) => false,
        })
        .count()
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
            // A code run's step that paused on it ends as answered now,
            // whether or not the agent ever collects it (QA pass 3).
            super::code::request_answered(&rid, &answer, cx);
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
pub(super) async fn wait(client: ClientId, args: &Value, cx: &mut AsyncApp) -> Res {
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
            Found::Done(answer) => {
                // It names the step it belongs to (connection and step),
                // as the Agent page shows it.
                let answer = answer.map(|a| {
                    cx.update(|cx| {
                        let mut a = super::tools::refreshed(client, a, cx);
                        if let (Some((connection, step)), Some(o)) = (super::record::step_of_request(&id, cx), a.as_object_mut()) {
                            o.entry("step").or_insert(json!(step));
                            o.entry("connection").or_insert(json!(connection.to_string()));
                        }
                        a
                    })
                });
                // Its steps carry the answer collected here, and only here:
                // a wait that finds nothing (already collected, unknown)
                // never replaces it (QA D9).
                let told = match &answer {
                    Ok(v) => v.clone(),
                    Err(e) => e.to_json(),
                };
                cx.update(|cx| super::record::collect(&id, &told, cx));
                return answer;
            }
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
            "description": "Waits for the transaction your write left open in your terminal (or, with file, in that file tab's own session, as run_file left it) to end, when the user commits or rolls back in Jnana (the answer's transaction says waits_for_user, next: wait_transaction). Use it instead of asking the user whether they committed. Returns status committed, rolled_back, still_open (after wait_ms: call again to keep waiting), released (the user released the connection from you: the transaction stays open and is theirs) or no_transaction (with last: how the last one ended), the writes and rows changed, and ended_by: user, agent, server (the session ended, or the server rolled it back) or jnana (it rolled back by itself, e.g. at the connection's time limit). Writes Jnana couldn't count still count as open. With file naming a table tab: status committed, rolled_back, unknown (the COMMIT's answer was lost: check the data), ended, pending or no_transaction, with last_end and tab_state. async: true returns a request at once; collect it with wait.",
            "inputSchema": { "type": "object", "properties": {
                "terminal": terminal,
                "file": { "description": "A file tab (its id, path or title, or handle like f7) whose transaction to wait for, instead of your terminal's." },
                "wait_ms": { "type": "integer", "description": "How long to wait (default 600000, 10 minutes)." },
                "rollback": { "type": "boolean", "description": "Only for a transaction that holds nothing to save (0 writes, or aborted by an error; the answer says holds_nothing, except on MySQL and MariaDB, where a function's write inside a SELECT isn't counted): Jnana rolls it back now, without a card, and Activity shows it. Such a transaction is never waited on. Refused for one with writes: those are the user's to commit or roll back." },
                "reason": { "type": "string", "description": "Why you wait, in one sentence; shown in Activity." },
                "async": super::requests::async_schema(),
            }, "required": ["reason"] },
        }),
        json!({
            "name": "wait",
            "description": "Collects a request a tool started with async: true (ask_to_run, run waiting for approval, wait_transaction): the tool's normal answer once it has one, or status pending after wait_ms (default 30000). A request is collected once.",
            "inputSchema": { "type": "object", "properties": {
                "request": { "type": "string", "description": "The request id, like r7." },
                "wait_ms": { "type": "integer" },
            }, "required": ["request"] },
        }),
        json!({
            "name": "requests",
            "description": "Your open requests (pending, or done and not collected yet), with the tool and since when.",
            "inputSchema": { "type": "object", "properties": {} },
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA D9: `wait` collects a request's answer onto its step once; a
    /// second `wait` on it (already collected: an error) never replaces it.
    #[gpui_kit::test]
    fn a_second_wait_never_replaces_the_collected_answer(cx: &mut gpui_kit::TestAppContext) {
        let client: ClientId = 7;
        let connection = uuid::Uuid::new_v4();
        let (id, ix) = cx.update(|cx| {
            let hub = cx.new(|_| Hub::default());
            cx.set_global(super::super::GlobalHub(hub.clone()));
            let id = hub.update(cx, |h, _| {
                let token = h.sessions.issue("Claude Code", "/tmp/p", client, chrono::Utc::now());
                h.requests.open(&token, "ask_to_run", chrono::Utc::now())
            });
            // The request's run began its step, and ended.
            let ix = AgentSteps::global(cx).update(cx, |s, cx| {
                s.push(connection, crate::agent_steps::Entry { step: Some(1), actor: Some("Claude Code".into()), title: "Asked: Go on?".into(), ..Default::default() }, cx)
            });
            super::super::record::claim(&json!({ "_request": id }), connection, ix, cx);
            hub.update(cx, |h, _| h.requests.finish(&id, Ok(json!({ "status": "answered", "answer": "yes" }))));
            (id, ix)
        });
        let told = |cx: &mut gpui_kit::TestAppContext| cx.update(|cx| AgentSteps::global(cx).read(cx).told(connection, ix).map(|t| t.answer.clone()));
        let mut acx = cx.to_async();
        let first = futures::executor::block_on(wait(client, &json!({ "request": id, "wait_ms": 0 }), &mut acx));
        assert_eq!(first.as_ref().ok().and_then(|v| v["answer"].as_str()), Some("yes"));
        let collected = told(cx).expect("the step carries what wait collected");
        assert!(collected.contains("\"answered\""), "{collected}");
        let second = futures::executor::block_on(wait(client, &json!({ "request": id, "wait_ms": 0 }), &mut acx));
        assert!(second.is_err(), "already collected: {second:?}");
        assert_eq!(told(cx), Some(collected), "the failed wait changed nothing");
    }

    #[test]
    fn who_ended_it() {
        assert_eq!(ended_by(None, false), "user", "the Commit bar, or a typed COMMIT");
        assert_eq!(ended_by(None, true), "agent", "the agent's own COMMIT");
        assert_eq!(ended_by(Some(RollbackCause::User), false), "user");
        assert_eq!(ended_by(Some(RollbackCause::SessionLost), false), "jnana");
        assert_eq!(ended_by(Some(RollbackCause::Timeout), true), "jnana");
    }

    /// A rollback Jnana did by itself is told: what was undone and why,
    /// never a silent `transaction: null`.
    #[test]
    fn a_rollback_jnana_did_is_told_with_what_was_undone() {
        assert_eq!(undone_words(Some(1), 1).as_deref(), Some("1 row change undone"));
        assert_eq!(undone_words(Some(2), 5).as_deref(), Some("5 row changes undone"));
        assert_eq!(undone_words(Some(2), 0).as_deref(), Some("2 writes undone"));
        assert_eq!(undone_words(Some(0), 0), None);
        assert_eq!(undone_words(None, 0).as_deref(), Some("writes Jnana couldn’t count undone"));
        let e = Ended { txn: jnana_db::TxnId::for_test(3), status: "rolled_back", ended_by: "jnana", by: None, writes: Some(1), rows_changed: 1, at: chrono::Local::now(), why: None };
        let why = rollback_why_with(RollbackCause::Timeout, Some(std::time::Duration::from_secs(300)));
        assert_eq!(why, "it was left open longer than 5 minutes, the connection's automatic rollback limit");
        let v = lost_json("Terminal 1", Some("t1".into()), &why, &e, "15:58");
        assert_eq!(v["ended_by"], "jnana");
        assert_eq!(v["why"], why.as_str());
        assert_eq!(rollback_why_with(RollbackCause::Timeout, None), "it was left open too long");
        assert_eq!(v["handle"], "t1");
        assert!(v["message"].as_str().unwrap().contains("1 row change undone"), "{v}");
        assert_eq!(rollback_why(RollbackCause::SessionLost), "the connection's session ended");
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
        use chrono::TimeZone;
        // Times are read in the computer's local zone, with its offset.
        let local = |t: chrono::DateTime<chrono::Local>| t.format("%H:%M:%S %:z").to_string();
        let since = chrono::Utc.with_ymd_and_hms(2026, 12, 9, 11, 0, 0).unwrap().with_timezone(&chrono::Local);
        let none = no_transaction(None, 0, Some(since));
        assert_eq!(none["status"], "no_transaction");
        assert_eq!(none["last"], Value::Null);
        assert_eq!(none["message"], format!("No transaction is open, and none ended since {}.", local(since)));
        let at = chrono::Utc.with_ymd_and_hms(2026, 12, 9, 11, 22, 7).unwrap().with_timezone(&chrono::Local);
        let e = Ended { txn: jnana_db::TxnId::for_test(1), status: "committed", ended_by: "user", by: None, writes: Some(1), rows_changed: 3, at, why: None };
        let v = no_transaction(Some(e.clone()), 0, Some(since));
        assert_eq!(
            v["last"],
            json!({ "status": "committed", "writes": 1, "rows_changed": 3, "ended_by": "user", "at": local(at),
                "why": "the user committed it in Jnana (the Commit bar's Commit, or their own COMMIT)", "message": "The user committed it: the writes are saved." })
        );
        assert!(v.get("saved_since_last").is_none());
        // Live retest 3: writes after it, with none open, were saved as
        // they ran; `last` doesn't read as the latest.
        let v = no_transaction(Some(e), 2, Some(since));
        assert_eq!(v["saved_since_last"], 2);
        assert!(v["message"].as_str().unwrap().contains(&format!("at {} (ended_by user). 2 writes ran after it with no transaction open", local(at))), "{v}");
    }
}
