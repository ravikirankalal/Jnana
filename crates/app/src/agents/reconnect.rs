//! An agent reconnects by itself (the user, 10 Dec: "claude should be able
//! to reconnect by itself"; canvas "terminal not connected", boards f1–f4).
//!
//! `reconnect` (with a `why`) on one of its terminals or on a connection,
//! and `run` by itself when its terminal's server wasn't answering. Both
//! within the same limits: up to [`ATTEMPTS`] attempts per call, [`GAPS`]
//! apart, then `retry_after` ([`RETRY_AFTER`] later). A refused password is
//! never sent again by an agent: its reconnect is not run until the saved
//! password changed since the refusal (Enter password… is the user's). It
//! never enters or sees a password and never edits the connection.
//!
//! In plain sight: the terminal's strip and prompt pill ("Reconnecting… 2
//! of 3 · Claude Code", with Stop), a transcript line per attempt, the
//! status bar, and Activity with who, why and the exact answer. Stop ends
//! the attempts at once; the agent is told `stopped`.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use jnana_db::UserSession;

use gpui_kit::{App, AsyncApp, Entity, EntityId, Global};
use jnana_connections::{ConnStatus, ConnectionRegistry, ProfileStore, RegistryEvent};
use jnana_terminal::{AgentReconnect, RunBy, StatusTone, TerminalTab};
use serde_json::{Value, json};
use uuid::Uuid;

use super::errors::{Code, bad_args, client_gone, err};
use super::tools::{Res, agent_name, own_terminal, resolve_connection, show_tab, sleep, str_arg};
use super::{ClientId, Hub, Target};
use crate::agent_steps::{AgentSteps, Entry, Told};

/// The agent's reconnect tool.
pub const TOOLS: [&str; 1] = ["reconnect"];

/// Attempts per call.
pub const ATTEMPTS: u8 = 3;
/// The waits before the second and the third attempt.
pub const GAPS: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(5)];
/// After the attempts of a call, when the agent may call again.
pub const RETRY_AFTER: Duration = Duration::from_secs(30);
/// How long one attempt on a connection may take before it counts as not
/// answering.
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(60);
/// How often a wait looks at Stop.
const STOP_POLL: Duration = Duration::from_millis(50);

/// What is reconnected: one of the agent's terminals, or a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Terminal(EntityId),
    Connection(Uuid),
}

/// A reconnect in progress, for the status bar and Stop.
#[derive(Clone)]
pub struct Live {
    pub key: Key,
    pub agent: String,
    /// "Shop Bad’s terminal", or "Shop Bad".
    pub what: String,
    pub attempt: u8,
    stop: Rc<Cell<bool>>,
}

/// The reconnects running now, and when each target may be tried again.
#[derive(Default)]
pub struct Reconnects {
    live: Vec<Live>,
    retry_after: HashMap<Key, SystemTime>,
    /// When a connection's sign-in was last refused: no agent's call tries
    /// the old password again (it can lock the account).
    refused: HashMap<Uuid, SystemTime>,
}

impl Global for Reconnects {}

impl Reconnects {
    fn get(cx: &mut App) -> &mut Reconnects {
        cx.default_global::<Reconnects>()
    }
}

/// The status bar's line while an agent reconnects (board f1): "Claude
/// Code is reconnecting Shop Bad’s terminal · attempt 2 of 3".
pub fn status_line(cx: &App) -> Option<String> {
    let live = cx.try_global::<Reconnects>()?.live.first()?;
    Some(format!("{} is reconnecting {} · attempt {} of {ATTEMPTS}", live.agent, live.what, live.attempt))
}

/// Stop, on the terminal's strip or prompt: ends that terminal's attempts
/// at once. Whether one was running.
pub fn stop_terminal(tab: &Entity<TerminalTab>, cx: &mut App) -> bool {
    let key = Key::Terminal(tab.entity_id());
    let agent = cx.try_global::<Reconnects>().and_then(|r| r.live.iter().find(|l| l.key == key)).map(|l| l.agent.clone());
    let stopped = stop(key, cx);
    // Nothing opens behind the user's back: an open in flight is dropped
    // on the click itself.
    if let Some(agent) = agent {
        cancel_terminal_open(tab, &agent, cx);
    }
    stopped
}

/// The muted line when an attempt's open landed after Stop.
pub fn landed_line(agent: &str) -> String {
    format!("{agent}’s last attempt connected after you stopped it; closed.")
}

/// After Stop: the terminal's open in flight is cancelled, or the session
/// it opened after Stop is closed (with [`landed_line`]).
fn cancel_terminal_open(tab: &Entity<TerminalTab>, agent: &str, cx: &mut App) -> jnana_terminal::CancelOpen {
    let line = landed_line(agent);
    tab.update(cx, |t, cx| t.cancel_agent_open(line, cx))
}

/// After Stop on a connection: its connect in flight is dropped, or the
/// connection it opened after Stop is closed. `true`: it stays connected,
/// being in use (a statement runs or a transaction is open on it: the person
/// got there first).
fn cancel_connection_open(id: Uuid, cx: &mut App) -> bool {
    ConnectionRegistry::global(cx).update(cx, |r, cx| {
        if r.cancel_connect(id, cx) || r.status(id) != ConnStatus::Connected {
            return false;
        }
        let in_use = r.any_txn(id) || r.any_running(id);
        if !in_use {
            r.disconnect(id, cx);
        }
        in_use
    })
}

/// Ends the attempts on `key` at once; the agent is told `stopped`.
pub fn stop(key: Key, cx: &mut App) -> bool {
    let Some(live) = cx.try_global::<Reconnects>().and_then(|r| r.live.iter().find(|l| l.key == key)) else { return false };
    live.stop.set(true);
    // A connect in flight is dropped at once.
    if let Key::Connection(id) = key {
        cancel_connection_open(id, cx);
    }
    true
}

/// How a reconnect ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Connected on attempt `attempts` (0: it already was).
    Connected { pid: String, attempts: u8 },
    /// Not connected after `attempts` (0: called again before
    /// `retry_after`). `reason`: `not_answering`, or `failed` for any other
    /// error (not retried: trying again wouldn't change it).
    NotConnected { reason: &'static str, detail: String, attempts: u8, retry_after: SystemTime },
    /// The user stopped it after `attempts`.
    /// `button`: the user's button left for it (board CS): Reconnect for
    /// a lost session, Retry for a failed or closed open.
    Stopped { attempts: u8, button: &'static str },
    /// The user stopped it, but it had connected by then and is in use: it
    /// stays connected.
    StoppedInUse { attempts: u8 },
    /// Not run: the password was refused at `refused_at` and hasn't
    /// changed since.
    PasswordRefused { refused_at: SystemTime },
    /// Not run: the SSH host refused the sign-in and no password mends it
    /// (a key); `reason` in `jnana_db::ssh_reason`'s words.
    SshRefused { reason: &'static str },
    /// Not run: the connection needs its password, which the user gives.
    NeedsPassword,
    /// Not run: the SSH tunnel needs something only the user can answer;
    /// `message` says what, and nothing was tried twice.
    WaitingForUser { message: String },
}

/// "16:44:51".
fn clock_s(at: SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(at).format("%H:%M:%S").to_string()
}

/// A pid as the database gives it: a number when it is one.
fn pid_json(pid: &str) -> Value {
    pid.trim().parse::<u64>().map(Value::from).unwrap_or_else(|_| json!(pid))
}

/// The answer the agent gets (board f4), in the one error shape for all
/// but `connected`.
pub fn answer(outcome: &Outcome, name: &str) -> Res {
    match outcome {
        Outcome::Connected { pid, attempts: 0 } => Ok(json!({
            "status": "connected",
            "connection": name,
            "pid": pid_json(pid),
            "attempts": 0,
            "note": format!("{name} is connected: it answered just now. Nothing was tried."),
        })),
        Outcome::Connected { pid, attempts } => Ok(json!({
            "status": "connected",
            "connection": name,
            "pid": pid_json(pid),
            "attempts": attempts,
            "by": "agent",
        })),
        Outcome::NotConnected { reason, detail, attempts, retry_after } => {
            let at = super::sessions::clock_s(chrono::DateTime::<chrono::Utc>::from(*retry_after));
            let note = match (*reason, *attempts) {
                (_, 0) => format!("Not tried: your last reconnect of {name} used its {ATTEMPTS} attempts. Nothing ran. Try again after {at}, or ask the user to start the server."),
                ("not_answering", _) => format!("{name} is not answering. Nothing ran. Try again after {at}, or ask the user to start the server."),
                _ => format!("{name} didn't connect: {detail}. Nothing ran. Try again after {at}, or ask the user to check the connection."),
            };
            let ms = retry_after.duration_since(SystemTime::now()).unwrap_or_default().as_millis() as u64;
            Err(err(Code::Disconnected, note.clone()).retry_after(ms).with(json!({
                "status": "not_connected",
                "reason": reason,
                "detail": detail,
                "attempts": attempts,
                "retry_after": at,
                "note": note,
            })))
        }
        Outcome::Stopped { attempts, .. } => {
            let note = "The user stopped your reconnect. Nothing ran.";
            Err(err(Code::Declined, note).with(json!({ "status": "stopped", "by": "user", "attempts": attempts, "note": note })))
        }
        Outcome::StoppedInUse { attempts } => {
            let note = format!("The user stopped your reconnect. {name} had connected by then and is in use, so it stayed connected. Nothing of yours ran.");
            Err(err(Code::Declined, note.clone()).with(json!({ "status": "stopped", "by": "user", "attempts": attempts, "note": note })))
        }
        Outcome::PasswordRefused { refused_at } => {
            let note = "Not run: the password was refused and hasn't changed since. The user has to choose Enter password…; you can't enter or see it.";
            Err(err(Code::NeedsUser, note).with(json!({
                "status": "not_run",
                "reason": "password_refused",
                "refused_at": super::sessions::clock(chrono::DateTime::<chrono::Utc>::from(*refused_at)),
                "note": note,
            })))
        }
        Outcome::SshRefused { reason } => {
            let note = format!("Not run: the SSH sign-in of {name} was refused ({reason}). The user fixes it in the connection's SSH settings and connects; you can't see or change them. Nothing ran.");
            Err(err(Code::NeedsUser, note.clone()).with(json!({ "status": "not_run", "reason": "ssh_sign_in_refused", "detail": reason, "note": note })))
        }
        Outcome::WaitingForUser { message } => Ok(json!({ "status": "waiting_for_user", "connected": false, "message": message })),
        Outcome::NeedsPassword => {
            let note = format!("Not run: {name} needs its password, which the user gives (Connect, then Enter password). Nothing ran.");
            Err(err(Code::NeedsUser, note.clone()).with(json!({ "status": "not_run", "reason": "needs_password", "needs": "password", "note": note })))
        }
    }
}

/// Whether a refused password may be tried again: only once the saved
/// password changed after the refusal.
pub fn may_retry_refused(refused_at: SystemTime, changed_at: Option<SystemTime>) -> bool {
    changed_at.is_some_and(|c| c > refused_at)
}

/// How what an SSH tunnel tells a connect nobody pressed ends
/// (`jnana_db::SshQuestion::told`).
const WAITS: &str = "Connect again once they have answered.";

/// The outcome of a connect of `connection` that waits for the user: what
/// the question tells whoever isn't them, else what `error` said.
fn waits(connection: Uuid, error: &str) -> Outcome {
    let question = jnana_db::ssh_waiting().into_iter().find(|w| w.profile == connection);
    Outcome::WaitingForUser { message: question.map_or_else(|| error.to_string(), |w| w.question.told()) }
}

/// What a failed attempt means: refused (never retried), not answering
/// (retried), or another failure (not retried).
fn kind_of(error: &str) -> &'static str {
    // The tunnel asks the user: its words end so.
    if error.contains(WAITS) {
        "waiting_for_user"
    } else if jnana_ui::status::no_password_mends(error) {
        "ssh_refused"
    } else if jnana_ui::status::is_refused_sign_in(error) {
        "password_refused"
    } else if jnana_ui::status::is_not_answering(error) {
        "not_answering"
    } else {
        "failed"
    }
}

/// The error's first line, as the server said it.
fn detail_of(error: &str) -> String {
    let first = error.lines().next().unwrap_or_default().trim();
    // The server's words, without the driver's "error connecting to server:".
    first.rsplit_once(": ").filter(|(_, rest)| !rest.is_empty()).map_or(first, |(_, rest)| rest).trim_end_matches('.').to_string()
}

/// What is reconnected, resolved from the call.
enum Subject {
    Terminal(Entity<TerminalTab>),
    Connection(Uuid),
}

/// `reconnect`: on `terminal` (one of the agent's, the latest by default)
/// or on `connection`.
pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    (tool == "reconnect").then_some(())?;
    Some(reconnect(client, args, t, cx).await)
}

async fn reconnect(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let why = str_arg(args, "why")
        .ok_or_else(|| bad_args("why", "\"why\" is required: say in one sentence why you reconnect. The user reads it in the terminal's strip and in Activity."))?
        .chars()
        .take(300)
        .collect::<String>();
    // Run 6: its registered name in every line ("Qa21Bot reconnected …").
    let agent = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client)).ok_or_else(client_gone)?;
    let subject = match (str_arg(args, "connection"), args.get("terminal").is_some_and(|v| !v.is_null())) {
        (Some(arg), false) => {
            let (profile, _) = cx.update(|cx| resolve_connection(arg, cx))?;
            cx.update(|cx| super::check_hold(client, profile.id, cx))?;
            Subject::Connection(profile.id)
        }
        _ => Subject::Terminal(cx.update(|cx| own_terminal(client, args, cx))?),
    };
    match subject {
        Subject::Terminal(tab) => {
            let id = cx.update(|cx| tab.read(cx).connection());
            cx.update(|cx| super::session_state::news::agent_reconnects(client, id, cx));
            let outcome = reconnect_terminal(&agent, &tab, &why, t, cx).await;
            cx.update(|cx| brought_back(id, &outcome, cx));
            let name = cx.update(|cx| name_of(tab.read(cx).connection(), cx));
            answer(&outcome, &name)
        }
        Subject::Connection(id) => {
            let lost = cx.update(|cx| lost_terminals(id, t, cx));
            cx.update(|cx| super::session_state::news::agent_reconnects(client, id, cx));
            let outcome = reconnect_connection(&agent, id, &why, lost, cx).await;
            cx.update(|cx| brought_back(id, &outcome, cx));
            let name = cx.update(|cx| name_of(id, cx));
            answer(&outcome, &name)
        }
    }
}

/// A reconnect that tried nothing or didn't connect brought nothing back.
fn brought_back(connection: Uuid, outcome: &Outcome, cx: &mut App) {
    if !matches!(outcome, Outcome::Connected { attempts, .. } if *attempts > 0) {
        super::session_state::news::agent_reconnect_failed(connection, cx);
    }
}

/// Why a call reconnects: the agent's reason for the call, else Jnana's `or`.
fn why_for(reason: &str, or: &str) -> String {
    match reason.trim() {
        "" => or.to_string(),
        reason => format!("{}{reason}", crate::agent_log::RECONNECT_TO_RUN),
    }
}

/// `run` in a terminal whose server wasn't answering: reconnects first,
/// within the same limits. `None`: nothing to do (connected, opening, or
/// another failure the run reports itself). `Some(Ok)`: the connected
/// answer, for the run's `reconnected`; `Some(Err)`: what the run answers.
pub(super) async fn before_run(client: ClientId, tab: &Entity<TerminalTab>, reason: &str, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    // QA N1 (recheck 3): connected only when the terminal's own session
    // answers a round trip now; a session found lost or not answering,
    // and a terminal whose connection closed or failed, reconnect first.
    // Still opening (just opened), a password to give, or a connect the
    // user stopped: the run says so itself. A terminal waiting for Connect
    // is connected: the agent's run asks for it.
    let (session, skip) = cx.update(|cx| {
        tab.update(cx, |t, cx| {
            let password = t.session().is_none() && jnana_connections::password_prompt::needs_password(t.connection(), cx);
            let stopped = t.stopped_by_user();
            if !stopped {
                t.release_for_agent(cx);
            }
            // `link_state` says whether it is up, not the session: a
            // simulated terminal (headless tests) is open with none.
            let open = matches!(t.link_state(), jnana_terminal::LinkState::Open);
            (t.session().cloned(), open || t.is_opening() || t.is_held() || stopped || password)
        })
    });
    let reconnect_first = match session {
        Some(s) => live_pid(&s, cx).await.is_err(),
        None => !skip,
    };
    if !reconnect_first {
        return None;
    }
    let agent = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client))?;
    let why = why_for(reason, crate::agent_log::RECONNECT_FOR_RUN);
    let id = cx.update(|cx| tab.read(cx).connection());
    cx.update(|cx| super::session_state::news::agent_reconnects(client, id, cx));
    let outcome = reconnect_terminal(&agent, tab, &why, t, cx).await;
    cx.update(|cx| brought_back(id, &outcome, cx));
    let name = cx.update(|cx| name_of(tab.read(cx).connection(), cx));
    Some(match answer(&outcome, &name) {
        Ok(v) => Ok(v),
        Err(mut e) => {
            e.message = format!("Your run didn't run: {}", e.message);
            Err(e)
        }
    })
}

/// Before an agent's run in a query file or table tab, or a table open, on
/// `connection`: connects it when the call can't do that by itself, as an
/// agent's call on any connection does (the user, 23 Dec), in plain sight
/// (status bar, Activity). Never over a password prompt, a refused
/// password or the keychain's. `Some`: it didn't connect, and why.
pub(super) async fn connect_for_call(client: ClientId, connection: Uuid, reason: &str, t: &Target, cx: &mut AsyncApp) -> Option<super::errors::AgentError> {
    let agent = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client))?;
    let why = why_for(reason, crate::agent_log::RECONNECT_FOR_CALL);
    // Lost sessions come back with it, the user's terminals too: as
    // `reconnect` does, each says so and nothing comes back silently.
    let lost = cx.update(|cx| lost_terminals(connection, t, cx));
    if cx.update(|cx| ConnectionRegistry::global(cx).read(cx).is_lost(connection)) {
        cx.update(|cx| super::session_state::news::agent_reconnects(client, connection, cx));
    }
    let outcome = reconnect_connection(&agent, connection, &why, lost, cx).await;
    cx.update(|cx| brought_back(connection, &outcome, cx));
    let name = cx.update(|cx| name_of(connection, cx));
    answer(&outcome, &name).err().map(|mut e| {
        e.message = format!("Your call didn't run: {}", e.message);
        e
    })
}

/// [`connect_for_call`] for query or table tab `tab`, restored and waiting
/// for Connect, on Production, or after a failed open. A tab that waited
/// for Connect is released: the agent's call asked for it.
pub(super) async fn connect_tab(client: ClientId, tab: &Entity<jnana_query::QueryTab>, reason: &str, t: &Target, cx: &mut AsyncApp) -> Option<super::errors::AgentError> {
    let (connection, connect) = cx.update(|cx| {
        let f = tab.read(cx);
        let connection = f.connection(cx)?;
        if jnana_connections::password_prompt::needs_password(connection, cx) {
            return None;
        }
        let registry = ConnectionRegistry::global(cx).read(cx);
        let production = registry.profile(connection).is_some_and(|p| p.environment == Some(jnana_db::Environment::Production));
        let connect = !registry.waits_for_keychain(connection)
            && if registry.is_lost(connection) {
                reconnects_for_call(registry, connection)
            } else {
                match registry.status(connection) {
                    ConnStatus::Failed(_) => true,
                    ConnStatus::Idle => production || f.is_held(),
                    _ => false,
                }
            };
        Some((connection, connect))
    })?;
    if connect && let Some(e) = connect_for_call(client, connection, reason, t, cx).await {
        return Some(e);
    }
    cx.update(|cx| tab.update(cx, |t, cx| t.set_held(false, cx)));
    None
}

/// The user connected it by hand (or it came back): a refusal remembered for
/// it no longer stands.
pub(super) fn on_registry(event: &RegistryEvent, cx: &mut App) {
    let RegistryEvent::StatusChanged(id) = event else { return };
    let registry = ConnectionRegistry::global(cx).read(cx);
    if registry.status(*id) == ConnStatus::Connected && !registry.is_lost(*id) && registry.reconnect_error(*id).is_none() && cx.has_global::<Reconnects>() {
        cx.global_mut::<Reconnects>().refused.remove(id);
    }
}

/// Whether a call on a file or table tab reconnects a lost connection first,
/// as `run` does for its terminal: all of it is lost, and it isn't one whose
/// Reconnect is the user's to press (a Manual profile).
pub(super) fn reconnects_for_call(registry: &ConnectionRegistry, connection: Uuid) -> bool {
    super::tools::connection_lost(registry, connection) && registry.profile(connection).is_none_or(|p| p.reconnect != jnana_db::ReconnectMode::Manual)
}

fn name_of(connection: Uuid, cx: &App) -> String {
    ProfileStore::try_global(cx).and_then(|s| s.read(cx).profile(connection).map(agent_name)).unwrap_or_else(|| connection.to_string())
}

/// One reconnect of an agent's terminal: its strip, pill and lines, the
/// status bar, and Activity.
async fn reconnect_terminal(agent: &str, tab: &Entity<TerminalTab>, why: &str, t: &Target, cx: &mut AsyncApp) -> Outcome {
    let key = Key::Terminal(tab.entity_id());
    let connection = cx.update(|cx| tab.read(cx).connection());
    let name = cx.update(|cx| name_of(connection, cx));
    let what = format!("{name}’s terminal");
    let now = SystemTime::now();
    // Connected already, and it answers now (QA N1: never "connected" on a
    // session that went away): nothing to do, said in Activity (QA N2).
    // A session that doesn't answer is reconnected in place.
    let session = cx.update(|cx| tab.read(cx).session().cloned());
    let alive = match &session {
        Some(s) => live_pid(s, cx).await.ok(),
        None => None,
    };
    if let Some(pid) = alive {
        let outcome = Outcome::Connected { pid, attempts: 0 };
        // QA Run 12 (defect 3): the agent's reconnect is its own terminal's
        // only; the user's lost sessions stay lost until they choose
        // Reconnect.
        let (title, sub) = activity_words(agent, &what, &outcome);
        record(agent, connection, Some(tab), &title, why, sub, &outcome, &name, false, cx);
        return outcome;
    }
    let lost = session;
    cx.update(|cx| {
        tab.update(cx, |t, cx| {
            t.set_strip_note(None, cx);
            t.release_for_agent(cx);
        })
    });
    let early = cx.update(|cx| {
        let t = tab.read(cx);
        if t.session().is_none() && jnana_connections::password_prompt::needs_password(connection, cx) {
            return Some(Outcome::NeedsPassword);
        }
        let failed = t.open_error().map(str::to_string).or_else(|| match ConnectionRegistry::global(cx).read(cx).status(connection) {
            ConnStatus::Failed(e) if t.session().is_none() => Some(e),
            _ => None,
        });
        if let Some(e) = failed.filter(|e| jnana_ui::status::no_password_mends(e)) {
            return Some(Outcome::SshRefused { reason: jnana_db::ssh_reason(&e) });
        }
        if matches!(t.offline(cx), Some(jnana_terminal::Offline::PasswordRefused)) {
            let refused_at = t.open_failed_at().or_else(|| ConnectionRegistry::global(cx).read(cx).failed_at(connection)).unwrap_or(now);
            let changed = ProfileStore::global(cx).read(cx).password_changed_at(connection);
            if !may_retry_refused(refused_at, changed) {
                return Some(Outcome::PasswordRefused { refused_at });
            }
        }
        waiting(key, cx)
    });
    if let Some(outcome) = early {
        if let Outcome::PasswordRefused { refused_at } = &outcome {
            let line = format!(
                "{agent} asked to reconnect {} · not run: the password was refused and hasn’t changed since.",
                jnana_ui::status::clock(now)
            );
            let at = *refused_at;
            cx.update(|cx| {
                tab.update(cx, |t, cx| {
                    t.push_status_line(line, StatusTone::Normal, cx);
                    // Board f3.
                    t.set_strip_note(Some("asked to reconnect: not run. The password was refused and hasn’t changed since; Enter password… is yours.".into()), cx);
                });
            });
            let sub = format!("The password was refused at {} and hasn’t changed since", jnana_ui::status::clock(at));
            record(agent, connection, Some(tab), &format!("{agent}’s reconnect: not run"), why, sub, &outcome, &name, true, cx);
        } else if matches!(outcome, Outcome::NeedsPassword | Outcome::SshRefused { .. }) {
            let (title, sub) = activity_words(agent, &what, &outcome);
            record(agent, connection, Some(tab), &title, why, sub, &outcome, &name, true, cx);
        } else {
            record(agent, connection, Some(tab), &format!("{agent}’s reconnect: not tried again yet"), why, "Called again before its retry_after · nothing ran".into(), &outcome, &name, true, cx);
        }
        return outcome;
    }
    // The agent never works in a tab the user can't see.
    _ = show_tab(tab, t, cx);
    let stop = Rc::new(Cell::new(false));
    cx.update(|cx| {
        Reconnects::get(cx).live.push(Live { key, agent: agent.to_string(), what: what.clone(), attempt: 1, stop: stop.clone() });
    });
    let mut attempts = 0u8;
    let mut last_error = String::new();
    let outcome = loop {
        if attempts == ATTEMPTS {
            break Outcome::NotConnected { reason: "not_answering", detail: detail_of(&last_error), attempts, retry_after: SystemTime::now() + RETRY_AFTER };
        }
        let after = (attempts > 0).then(|| GAPS[usize::from(attempts) - 1]);
        if let Some(gap) = after
            && !wait_unless_stopped(gap, &stop, cx).await
        {
            break Outcome::Stopped { attempts, button: stopped_button(lost.is_some()) };
        }
        attempts += 1;
        let n = attempts;
        let started = SystemTime::now();
        let pending = format!(
            "{agent} reconnecting, attempt {n} of {ATTEMPTS} · {}{}…",
            clock_s(started),
            after.map(|g| format!(" (after {} s)", g.as_secs())).unwrap_or_default()
        );
        let (line, task) = cx.update(|cx| {
            set_attempt(key, n, cx);
            tab.update(cx, |t, cx| {
                t.set_agent_reconnect(Some(AgentReconnect { agent: agent.to_string().into(), attempt: n, of: ATTEMPTS, why: why.to_string().into() }), cx);
                let line = t.push_status_line(pending, StatusTone::Normal, cx);
                // A lost session is reconnected in place; reconnect_attempt
                // would take the session for connected.
                (line, lost.is_none().then(|| t.reconnect_attempt(cx)))
            })
        });
        let result = match (task, &lost) {
            (Some(task), _) => race_stop(task, &stop, cx).await,
            // A session's reconnect can't be called back half way: Stop
            // takes effect once it ends, and a session that came back is
            // said as connected (it is).
            (None, Some(s)) => {
                let r = session_attempt(s.clone(), cx).await;
                if stop.get() && r.is_err() { None } else { Some(r) }
            }
            (None, None) => unreachable!("an attempt either way"),
        };
        // QA N1 (recheck 3): an attempt that says it opened counts only
        // when the terminal's own session answers now, with its live pid.
        let result = match result {
            Some(Ok(_)) => {
                let now_session = cx.update(|cx| tab.read(cx).session().cloned());
                Some(match now_session {
                    Some(s) => live_pid(&s, cx).await,
                    None => Err("No answer: the terminal has no session".to_string()),
                })
            }
            other => other,
        };
        match result {
            None => {
                cx.update(|cx| {
                    tab.update(cx, |t, cx| {
                        t.update_status_line(line, format!("{agent} reconnecting, attempt {n} of {ATTEMPTS} · {} · stopped by you", clock_s(started)), StatusTone::Muted, cx);
                    });
                    // The click already cancelled it; an open that landed
                    // since is closed here.
                    cancel_terminal_open(tab, agent, cx);
                });
                break Outcome::Stopped { attempts: n, button: stopped_button(lost.is_some()) };
            }
            Some(Ok(pid)) => {
                let back = SystemTime::now();
                let text = format!("Reconnected by {agent} {} · own connection, pid {pid}.", clock_s(back));
                cx.update(|cx| {
                    tab.update(cx, |t, cx| {
                        t.update_status_line(line, format!("{agent} reconnecting, attempt {n} of {ATTEMPTS} · {}", clock_s(started)), StatusTone::Muted, cx);
                        t.push_status_line(text, StatusTone::Success, cx);
                        // Board f2.
                        t.set_strip_note(Some(format!("reconnected this terminal at {} and is working in it.", jnana_ui::status::clock(back))), cx);
                    })
                });
                break Outcome::Connected { pid, attempts: n };
            }
            Some(Err(e)) => {
                let detail = detail_of(&e);
                cx.update(|cx| {
                    tab.update(cx, |t, cx| {
                        t.update_status_line(line, format!("{agent} reconnecting, attempt {n} of {ATTEMPTS} · {} · {detail}", clock_s(started)), StatusTone::Muted, cx);
                    })
                });
                match kind_of(&e) {
                    "ssh_refused" => break Outcome::SshRefused { reason: jnana_db::ssh_reason(&e) },
                    "password_refused" => break Outcome::PasswordRefused { refused_at: SystemTime::now() },
                    "waiting_for_user" => break waits(connection, &e),
                    "failed" => break Outcome::NotConnected { reason: "failed", detail, attempts: n, retry_after: SystemTime::now() + RETRY_AFTER },
                    _ => last_error = e,
                }
            }
        }
    };
    let failed = !matches!(outcome, Outcome::Connected { .. } | Outcome::Stopped { .. } | Outcome::StoppedInUse { .. });
    cx.update(|cx| {
        tab.update(cx, |t, cx| {
            t.set_agent_reconnect(None, cx);
            if let Some(line) = end_line(agent, &outcome) {
                t.push_status_line(line, StatusTone::Normal, cx);
            }
        });
        finish(key, &outcome, cx);
        // QA Run 12 (defect 3): only this terminal. The connection's other
        // lost sessions (the user's terminals and tabs) stay lost, said in
        // the switcher with its Reconnect, until the user chooses it: an
        // agent never brings the user's terminal back behind their back.
    });
    let (title, sub) = activity_words(agent, &what, &outcome);
    let by_user = matches!(outcome, Outcome::Stopped { .. } | Outcome::StoppedInUse { .. });
    record(agent, connection, Some(tab), &title, if by_user { "" } else { why }, sub, &outcome, &name, failed, cx);
    outcome
}

/// One reconnect of a connection (no terminal): the status bar and
/// Activity.
async fn reconnect_connection(agent: &str, id: Uuid, why: &str, lost_before: Vec<Entity<TerminalTab>>, cx: &mut AsyncApp) -> Outcome {
    let key = Key::Connection(id);
    let name = cx.update(|cx| name_of(id, cx));
    let now = SystemTime::now();
    // Connected, and it answers now (QA N1): nothing to do, said in
    // Activity (QA N2). Found lost, or no answer to a ping: reconnected.
    let live = cx.update(|cx| {
        let registry = ConnectionRegistry::global(cx).read(cx);
        (registry.status(id) == ConnStatus::Connected).then(|| (registry.is_lost(id), registry.connection(id)))
    });
    // QA N1 (recheck 3): a probe on one of its own query connections, a
    // real round trip with that session's live pid; never the pid saved
    // at connect.
    let mut lost = false;
    if let Some((is_lost, conn)) = live {
        let alive = match conn {
            _ if is_lost => None,
            Some(conn) => probe(conn, cx).await.ok(),
            // A simulated connection (headless tests) has no server to ask.
            None => Some(String::new()),
        };
        if let Some(pid) = alive {
            let outcome = Outcome::Connected { pid, attempts: 0 };
            let (title, sub) = activity_words(agent, &name, &outcome);
            record(agent, id, None, &title, why, sub, &outcome, &name, false, cx);
            return outcome;
        }
        lost = true;
    }
    let early = cx.update(|cx| {
        let registry = ConnectionRegistry::global(cx).read(cx);
        let status = registry.status(id);
        if jnana_connections::password_prompt::needs_password(id, cx) {
            return Some(Outcome::NeedsPassword);
        }
        if let ConnStatus::Failed(e) = &status
            && jnana_ui::status::no_password_mends(e)
        {
            return Some(Outcome::SshRefused { reason: jnana_db::ssh_reason(e) });
        }
        // A refused sign-in, of the connection or of a Reconnect that left
        // other sessions alive, or remembered from an agent's own attempt.
        let refusal = match &status {
            ConnStatus::Failed(e) => jnana_ui::status::is_refused_sign_in(e),
            _ => registry.reconnect_error(id).is_some_and(|(e, _)| jnana_ui::status::is_refused_sign_in(e)),
        };
        let failed_at = registry.failed_at(id);
        let changed = ProfileStore::global(cx).read(cx).password_changed_at(id);
        let refused_at = Reconnects::get(cx).refused.get(&id).copied().or_else(|| refusal.then(|| failed_at.unwrap_or(now)));
        if let Some(refused_at) = refused_at
            && !may_retry_refused(refused_at, changed)
        {
            Reconnects::get(cx).refused.insert(id, refused_at);
            return Some(Outcome::PasswordRefused { refused_at });
        }
        waiting(key, cx)
    });
    if let Some(outcome) = early {
        if !matches!(outcome, Outcome::Connected { .. }) {
            let (title, sub) = activity_words(agent, &name, &outcome);
            record(agent, id, None, &title, why, sub, &outcome, &name, true, cx);
        }
        return outcome;
    }
    let stop = Rc::new(Cell::new(false));
    cx.update(|cx| Reconnects::get(cx).live.push(Live { key, agent: agent.to_string(), what: name.clone(), attempt: 1, stop: stop.clone() }));
    let mut attempts = 0u8;
    let mut last_error = String::new();
    let outcome = loop {
        if attempts == ATTEMPTS {
            break Outcome::NotConnected { reason: "not_answering", detail: detail_of(&last_error), attempts, retry_after: SystemTime::now() + RETRY_AFTER };
        }
        if attempts > 0 && !wait_unless_stopped(GAPS[usize::from(attempts) - 1], &stop, cx).await {
            break Outcome::Stopped { attempts, button: stopped_button(lost) };
        }
        attempts += 1;
        let n = attempts;
        cx.update(|cx| set_attempt(key, n, cx));
        let result = if lost {
            // Its lost sessions reconnected in place (as the status bar's
            // Reconnect); that can't be called back half way, so Stop
            // takes effect once it ends.
            let r = lost_attempt(id, cx).await;
            if stop.get() && r.is_err() { None } else { Some(r) }
        } else {
            let task = cx.spawn(async move |cx| connection_attempt(id, cx).await);
            race_stop(task, &stop, cx).await
        };
        match result {
            None => {
                break match cx.update(|cx| cancel_connection_open(id, cx)) {
                    true => Outcome::StoppedInUse { attempts: n },
                    false => Outcome::Stopped { attempts: n, button: stopped_button(lost) },
                };
            }
            Some(Ok(pid)) => break Outcome::Connected { pid, attempts: n },
            Some(Err(e)) => match kind_of(&e) {
                "ssh_refused" => break Outcome::SshRefused { reason: jnana_db::ssh_reason(&e) },
                "password_refused" => break Outcome::PasswordRefused { refused_at: SystemTime::now() },
                "waiting_for_user" => break waits(id, &e),
                "failed" => break Outcome::NotConnected { reason: "failed", detail: detail_of(&e), attempts: n, retry_after: SystemTime::now() + RETRY_AFTER },
                _ => last_error = e,
            },
        }
    };
    cx.update(|cx| finish(key, &outcome, cx));
    cx.update(|cx| match &outcome {
        Outcome::PasswordRefused { refused_at } => {
            Reconnects::get(cx).refused.insert(id, *refused_at);
        }
        Outcome::Connected { .. } => {
            Reconnects::get(cx).refused.remove(&id);
        }
        _ => {}
    });
    // QA Run 12 (defect 3): the connection's reconnect brings back every
    // lost session there, the user's terminals too; each one says so in
    // its transcript, and Activity names them. Nothing comes back
    // silently.
    let revived: Vec<String> = cx.update(|cx| {
        if !matches!(outcome, Outcome::Connected { .. }) {
            return Vec::new();
        }
        let at = SystemTime::now();
        let back: Vec<&Entity<TerminalTab>> = lost_before.iter().filter(|tab| !tab.read(cx).session_lost()).collect();
        back.into_iter()
            .map(|tab| {
                tab.update(cx, |t, cx| {
                    t.push_status_line(revived_line(agent, &name, at), StatusTone::Normal, cx);
                    t.title().to_string()
                })
            })
            .collect()
    });
    let failed = !matches!(outcome, Outcome::Connected { .. } | Outcome::Stopped { .. } | Outcome::StoppedInUse { .. });
    let (title, mut sub) = activity_words(agent, &name, &outcome);
    if !revived.is_empty() {
        sub.push_str(&format!("{}{}", crate::agent_log::ALSO_BROUGHT_BACK, revived.join(", ")));
    }
    let by_user = matches!(outcome, Outcome::Stopped { .. } | Outcome::StoppedInUse { .. });
    record(agent, id, None, &title, if by_user { "" } else { why }, sub, &outcome, &name, failed, cx);
    outcome
}

/// [`reconnect_connection`], for the headless tests' hook.
#[cfg(any(test, feature = "test-support"))]
pub(super) async fn reconnect_connection_now(agent: &str, id: Uuid, why: &str, cx: &mut AsyncApp) -> Outcome {
    reconnect_connection(agent, id, why, Vec::new(), cx).await
}

/// Connects `id` once and waits for how it ends: its pid, or the error.
async fn connection_attempt(id: Uuid, cx: &mut AsyncApp) -> Result<String, String> {
    let before = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).failed_at(id));
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connect(id, jnana_connections::Asked::ByItself, cx)));
    let begun = std::time::Instant::now();
    while begun.elapsed() < ATTEMPT_TIMEOUT {
        let state = cx.update(|cx| {
            let r = ConnectionRegistry::global(cx).read(cx);
            (r.status(id), r.failed_at(id), r.connection(id).map(|c| c.info.session_id.clone()))
        });
        match state {
            // QA N1: connected once one of its sessions answers, with its pid.
            (ConnStatus::Connected, _, pid) => {
                return match cx.update(|cx| ConnectionRegistry::global(cx).read(cx).connection(id)) {
                    Some(conn) => probe(conn, cx).await,
                    None => landed(true, pid.unwrap_or_default()),
                };
            }
            // A failure from before this attempt isn't its answer.
            (ConnStatus::Failed(e), at, _) if at != before => return Err(e),
            _ => sleep(cx, Duration::from_millis(100)).await,
        }
    }
    Err("No answer: timed out".into())
}

/// `session`'s live pid: it isn't found lost, a ping (a real round trip on
/// this very session) came back, and it has a pid. Else why not (QA N1:
/// "connected" only when the exact session the agent uses answers).
async fn live_pid(session: &Arc<UserSession>, cx: &AsyncApp) -> Result<String, String> {
    if session.snapshot().link != jnana_db::Link::Connected {
        return Err("No answer: the session was lost".into());
    }
    let s = session.clone();
    jnana_ui::on_tokio(cx, async move {
        let alive = s.ping().await.is_some();
        landed(alive, s.server_info().session_id)
    })
    .await
}

/// An attempt's verdict: connected only with an answer and a pid (QA N1:
/// an Ok without a pid is a failure).
pub fn landed(alive: bool, pid: String) -> Result<String, String> {
    match (alive, pid.trim().is_empty()) {
        (false, _) => Err("No answer: the session didn't answer".into()),
        (true, true) => Err("No answer: the session has no server pid".into()),
        (true, false) => Ok(pid),
    }
}

/// A borrower of the pool for the probe below (no tab's).
const PROBE: jnana_db::Borrower = jnana_db::Borrower(u64::MAX - 0x5245_434f);

/// A connection's probe: a query connection from its pool (opened when it
/// has none), a round trip on it, and its pid; given back at once.
async fn probe(conn: Arc<jnana_db::Connection>, cx: &AsyncApp) -> Result<String, String> {
    let on = conn.clone();
    let work = jnana_ui::on_tokio(cx, async move {
        let lease = on.acquire(PROBE).await.map_err(|e| e.to_string())?;
        let alive = lease.ping().await.is_some();
        let pid = lease.server_info().session_id;
        drop(lease);
        on.release(PROBE);
        landed(alive, pid)
    });
    let timer = cx.background_executor().timer(ATTEMPT_TIMEOUT);
    match futures::future::select(Box::pin(work), timer).await {
        futures::future::Either::Left((verdict, _)) => verdict,
        futures::future::Either::Right(_) => {
            // Its wait ends with it.
            conn.release(PROBE);
            Err("No answer: timed out".into())
        }
    }
}

/// One reconnect of a terminal's lost session, in place: its new pid, or
/// the error.
async fn session_attempt(session: Arc<UserSession>, cx: &AsyncApp) -> Result<String, String> {
    jnana_ui::on_tokio(cx, async move {
        // Looked at again under the session's own lock: one that answers by
        // now, with whatever is open on it, is left as it is.
        session.reconnect_if_lost().await.map_err(|e| format!("{e:#}"))?;
        Ok(session.server_info().session_id)
    })
    .await
}

/// One reconnect of a connection's lost sessions, in place, then the probe:
/// the live pid, or why not (QA N1: a reconnect that closed its lost
/// sessions instead of reopening them is not connected). A connection
/// without a server (headless tests) doesn't answer.
async fn lost_attempt(id: Uuid, cx: &AsyncApp) -> Result<String, String> {
    let Some(conn) = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).connection(id)) else {
        return Err("No answer: the session was lost".into());
    };
    let on = conn.clone();
    jnana_ui::on_tokio(cx, async move { on.reconnect_lost().await.map_err(|e| format!("{e:#}")) }).await?;
    probe(conn, cx).await
}

/// Called again before its `retry_after`: not tried.
fn waiting(key: Key, cx: &App) -> Option<Outcome> {
    let until = *cx.try_global::<Reconnects>()?.retry_after.get(&key)?;
    (until > SystemTime::now()).then(|| Outcome::NotConnected { reason: "not_answering", detail: "Not tried again yet".into(), attempts: 0, retry_after: until })
}

fn set_attempt(key: Key, n: u8, cx: &mut App) {
    if let Some(l) = Reconnects::get(cx).live.iter_mut().find(|l| l.key == key) {
        l.attempt = n;
    }
    cx.refresh_windows();
}

/// The reconnect on `key` ended: off the status bar, and its
/// `retry_after` kept when it didn't connect.
fn finish(key: Key, outcome: &Outcome, cx: &mut App) {
    let r = Reconnects::get(cx);
    r.live.retain(|l| l.key != key);
    match outcome {
        Outcome::NotConnected { retry_after, attempts, .. } if *attempts > 0 => {
            r.retry_after.insert(key, *retry_after);
        }
        Outcome::Connected { .. } => {
            r.retry_after.remove(&key);
        }
        _ => {}
    }
    cx.refresh_windows();
}

/// Waits `d` unless Stop comes first: whether it waited it out.
async fn wait_unless_stopped(d: Duration, stop: &Rc<Cell<bool>>, cx: &mut AsyncApp) -> bool {
    // The executor's clock (headless tests advance it).
    let clock = cx.background_executor().clone();
    let begun = clock.now();
    while clock.now().saturating_duration_since(begun) < d {
        if stop.get() {
            return false;
        }
        sleep(cx, STOP_POLL.min(d.saturating_sub(clock.now().saturating_duration_since(begun)))).await;
    }
    !stop.get()
}

/// `task`'s result, unless Stop comes first (`None`).
async fn race_stop<T: 'static>(task: gpui_kit::Task<T>, stop: &Rc<Cell<bool>>, cx: &mut AsyncApp) -> Option<T> {
    let stop = stop.clone();
    let executor = cx.background_executor().clone();
    let watch = Box::pin(async move {
        while !stop.get() {
            executor.timer(STOP_POLL).await;
        }
    });
    match futures::future::select(Box::pin(task), watch).await {
        futures::future::Either::Left((value, _)) => Some(value),
        futures::future::Either::Right(_) => None,
    }
}

/// Board CS: the user's button once they stopped the agent's reconnect:
/// Reconnect for a lost session (reconnected in place, still lost), Retry
/// for a failed or closed open.
fn stopped_button(lost: bool) -> &'static str {
    let action = if lost { jnana_ui::status::ConnAction::Reconnect } else { jnana_ui::status::ConnAction::Retry };
    action.label()
}

/// The terminal's closing line when it didn't connect.
fn end_line(agent: &str, outcome: &Outcome) -> Option<String> {
    match outcome {
        Outcome::NotConnected { retry_after, attempts, .. } => {
            Some(format!("{agent}’s reconnect: not connected after {attempts} of {ATTEMPTS} attempts · nothing ran. It may try again after {}.", clock_s(*retry_after)))
        }
        Outcome::Stopped { attempts, button } => Some(format!("You stopped {agent}’s reconnect after attempt {attempts} · nothing ran. {button} is yours.")),
        Outcome::StoppedInUse { attempts } => Some(format!("You stopped {agent}’s reconnect after attempt {attempts} · it had connected and is in use, so it stayed connected.")),
        Outcome::PasswordRefused { .. } => Some(format!("{agent}’s reconnect: the password was refused · nothing ran. Enter password… is yours.")),
        Outcome::WaitingForUser { .. } => Some(format!("{agent}’s reconnect: the SSH tunnel waits for your answer · nothing ran. Answer… is yours.")),
        Outcome::SshRefused { reason } => Some(format!("{agent}’s reconnect: the SSH sign-in was refused ({reason}) · nothing ran.")),
        _ => None,
    }
}

/// QA Run 12 (defect 3): the line on a terminal of the user's whose lost
/// session came back with the agent's reconnect of the whole connection:
/// nothing comes back silently.
fn revived_line(agent: &str, name: &str, at: SystemTime) -> String {
    format!("Reconnected by {agent} {} · its reconnect of {name} brought back every lost session there, this one too.", clock_s(at))
}

/// The terminals on `connection` whose session is lost now (the user's
/// too): told when the agent's reconnect of the connection brings them
/// back.
fn lost_terminals(connection: Uuid, t: &Target, cx: &App) -> Vec<Entity<TerminalTab>> {
    let Some(ws) = t.startup.read(cx).workspace() else { return Vec::new() };
    ws.read(cx).terminal_tabs().into_iter().filter(|tab| tab.read(cx).connection() == connection && tab.read(cx).session_lost()).collect()
}

/// " · pid 41822", or nothing without one.
fn pid_words(pid: &str) -> String {
    if pid.trim().is_empty() { String::new() } else { format!(" · pid {}", pid.trim()) }
}

/// ", 2 s and 5 s apart": the gaps the attempts actually had.
fn gaps_words(attempts: u8) -> String {
    let gaps: Vec<String> = GAPS.iter().take(usize::from(attempts.saturating_sub(1))).map(|g| format!("{} s", g.as_secs())).collect();
    match gaps.as_slice() {
        [] => String::new(),
        [one] => format!(", {one} apart"),
        many => format!(", {} apart", many.join(" and ")),
    }
}

/// Activity's header and line under it (board f4). The agent's why is
/// not in the line: the entry's own Why line says it (once).
pub fn activity_words(agent: &str, what: &str, outcome: &Outcome) -> (String, String) {
    match outcome {
        // QA recheck 4 (D-a): each line from its own result; a failure is
        // said only for the attempts that failed.
        Outcome::Connected { pid, attempts: 0 } => (
            format!("{agent}’s reconnect: already connected"),
            format!("{what} answered just now{} · nothing was tried", pid_words(pid)),
        ),
        Outcome::Connected { pid, attempts } => {
            let before = match attempts - 1 {
                0 => String::new(),
                1 => " (attempt 1 didn’t answer)".to_string(),
                n => format!(" (attempts 1 to {n} didn’t answer)"),
            };
            (format!("{agent} reconnected {what}"), format!("Reconnected on attempt {attempts} of {ATTEMPTS}{before}{}", pid_words(pid)))
        }
        Outcome::NotConnected { reason: "not_answering", attempts, .. } if *attempts > 0 => (
            format!("{agent}’s reconnect: still not answering"),
            format!("{attempts} of {ATTEMPTS} attempts{} · none answered · nothing ran", gaps_words(*attempts)),
        ),
        Outcome::NotConnected { attempts: 0, retry_after, .. } => (
            format!("{agent}’s reconnect: not tried again yet"),
            format!("Called before {} · nothing ran", clock_s(*retry_after)),
        ),
        Outcome::NotConnected { detail, attempts, .. } => (
            format!("{agent}’s reconnect: didn’t connect"),
            format!("Attempt {attempts} of {ATTEMPTS} · {detail} · nothing ran"),
        ),
        Outcome::Stopped { attempts, button } => (format!("You stopped {agent}’s reconnect"), format!("After attempt {attempts} · {button} stayed yours")),
        Outcome::StoppedInUse { attempts } => (format!("You stopped {agent}’s reconnect"), format!("After attempt {attempts} · it stayed connected: it is in use")),
        Outcome::PasswordRefused { refused_at } => (
            format!("{agent}’s reconnect: not run"),
            format!("The password was refused at {} and hasn’t changed since", jnana_ui::status::clock(*refused_at)),
        ),
        Outcome::NeedsPassword => (format!("{agent}’s reconnect: not run"), format!("{what} needs its password, which only you give")),
        Outcome::SshRefused { reason } => (format!("{agent}’s reconnect: not run"), format!("{what}’s SSH sign-in was refused ({reason}) · nothing ran")),
        Outcome::WaitingForUser { .. } => (format!("{agent}’s reconnect: waits for you"), format!("{what}’s SSH tunnel needs your answer · nothing ran")),
    }
}

/// Activity: who, why, and the exact answer sent.
#[allow(clippy::too_many_arguments)]
fn record(agent: &str, connection: Uuid, tab: Option<&Entity<TerminalTab>>, title: &str, why: &str, sub: String, outcome: &Outcome, name: &str, failed: bool, cx: &mut AsyncApp) {
    let sent = match answer(outcome, name) {
        Ok(v) => v,
        Err(e) => e.to_json(),
    };
    let by_user = matches!(outcome, Outcome::Stopped { .. } | Outcome::StoppedInUse { .. });
    let title = title.to_string();
    let why = why.to_string();
    let agent = agent.to_string();
    let tab = tab.map(|t| t.downgrade());
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.set_agent(connection, &agent, cx);
            let step = (!by_user).then(|| s.next_step(connection));
            let entry = Entry { step, by: if by_user { RunBy::You } else { RunBy::Agent }, actor: (!by_user).then(|| agent.clone()), title, reason: why, tab, ..Entry::default() };
            let told = Told { sub, answer: sent.to_string(), at: chrono::Local::now(), failed };
            s.push_told(connection, entry, told, cx);
        })
    });
}

/// The tool's schema.
pub fn tool_list() -> Vec<Value> {
    vec![json!({
        "name": "reconnect",
        "description": "Opens again the connection of one of your terminals (terminal; the latest you opened by default) or a connection (connection: its name or id) when it isn't connected. why is required: the user reads it in the terminal's strip and in Activity. Up to 3 attempts, 2 s then 5 s apart; the user sees each and can Stop them. Answers status connected {connection, pid, attempts, by}; or, in the error shape, not_connected {reason not_answering, detail, attempts, retry_after, note} (call again only after retry_after), stopped {by user, attempts, note}, or not_run {reason password_refused, refused_at, note}: a refused password is not tried again until the user changes it (Enter password…); you never enter or see it; or not_run {reason needs_password}, or not_run {reason ssh_sign_in_refused, detail}: the SSH host refused a key, which the user fixes. It connects any connection, Production too. run reconnects by itself, within the same limits, when your terminal's server wasn't answering.",
        "inputSchema": { "type": "object", "properties": {
            "terminal": { "type": ["integer", "string"], "description": "One of your terminals (its handle like t1, id or title). Default: the latest you opened." },
            "connection": { "type": "string", "description": "A connection's name or id from list_connections, instead of a terminal." },
            "why": { "type": "string", "description": "One sentence: why you reconnect. The user reads it." },
        }, "required": ["why"] },
    })]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA N1 (recheck 3): connected only with an answer and a pid.
    #[test]
    fn an_attempt_without_an_answer_or_a_pid_is_not_connected() {
        assert_eq!(landed(true, "32762".into()), Ok("32762".into()));
        assert!(landed(true, String::new()).is_err(), "an Ok without a pid is a failure");
        assert!(landed(true, "  ".into()).is_err());
        assert!(landed(false, "32751".into()).is_err(), "a pid without an answer is a stale one");
    }

    fn at(h: u32, m: u32, s: u32) -> SystemTime {
        use chrono::TimeZone as _;
        chrono::Local.with_ymd_and_hms(2026, 12, 10, h, m, s).single().expect("a local time").into()
    }

    #[test]
    fn connected_says_who_and_how_many_attempts() {
        let v = answer(&Outcome::Connected { pid: "41822".into(), attempts: 2 }, "Shop Bad").expect("connected");
        assert_eq!(v, json!({ "status": "connected", "connection": "Shop Bad", "pid": 41822, "attempts": 2, "by": "agent" }));
    }

    #[test]
    fn still_not_answering_says_when_to_try_again() {
        let later = SystemTime::now() + Duration::from_secs(30);
        let e = answer(&Outcome::NotConnected { reason: "not_answering", detail: "Connection refused".into(), attempts: 3, retry_after: later }, "Shop Bad").unwrap_err();
        let v = e.to_json();
        assert_eq!(v["code"], "disconnected");
        assert_eq!(v["status"], "not_connected");
        assert_eq!(v["reason"], "not_answering");
        assert_eq!(v["detail"], "Connection refused");
        assert_eq!(v["attempts"], 3);
        assert_eq!(v["retry_after"], chrono::DateTime::<chrono::Local>::from(later).format("%H:%M:%S %:z").to_string());
        assert!(v["retry_after_ms"].as_u64().is_some_and(|ms| ms > 25_000 && ms <= 30_000));
        let note = v["note"].as_str().unwrap();
        assert!(note.starts_with("Shop Bad is not answering. Nothing ran. Try again after "), "{note}");
        assert_eq!(v["message"], v["note"], "the one error shape's message is the note");
    }

    #[test]
    fn stopped_and_refused_answer_as_board_f4() {
        let v = answer(&Outcome::Stopped { attempts: 1, button: "Try again" }, "Shop Bad").unwrap_err().to_json();
        assert_eq!((v["status"].as_str(), v["by"].as_str(), v["attempts"].as_u64()), (Some("stopped"), Some("user"), Some(1)));
        assert_eq!(v["note"], "The user stopped your reconnect. Nothing ran.");
        let v = answer(&Outcome::PasswordRefused { refused_at: at(16, 42, 7) }, "Shop Bad").unwrap_err().to_json();
        assert_eq!(v["code"], "needs_user");
        let refused = chrono::DateTime::<chrono::Local>::from(at(16, 42, 7)).format("%H:%M %:z").to_string();
        assert_eq!((v["status"].as_str(), v["reason"].as_str(), v["refused_at"].as_str()), (Some("not_run"), Some("password_refused"), Some(refused.as_str())));
        assert!(v["note"].as_str().unwrap().contains("The user has to choose Enter password…; you can't enter or see it."));
    }

    #[test]
    fn a_refused_password_waits_for_a_change_after_the_refusal() {
        let refused = at(16, 42, 0);
        assert!(!may_retry_refused(refused, None), "never changed");
        assert!(!may_retry_refused(refused, Some(at(16, 40, 0))), "changed before the refusal");
        assert!(may_retry_refused(refused, Some(at(16, 44, 0))), "Enter password… after it");
    }

    #[test]
    fn failures_are_sorted_into_refused_not_answering_and_other() {
        assert_eq!(kind_of("FATAL 28P01: password authentication failed for user \"postgres\""), "password_refused");
        assert_eq!(kind_of("error connecting to server: Connection refused (os error 61)"), "not_answering");
        assert_eq!(kind_of("database \"nope\" does not exist"), "failed");
        assert_eq!(detail_of("error connecting to server: Connection refused (os error 61)\nmore"), "Connection refused (os error 61)");
    }

    #[test]
    fn activity_says_who_why_and_how_it_went() {
        // The why is the entry's own Why line, never repeated in this one.
        let (head, sub) = activity_words("Claude Code", "Shop Bad’s terminal", &Outcome::Connected { pid: "41822".into(), attempts: 2 });
        assert_eq!(head, "Claude Code reconnected Shop Bad’s terminal");
        assert_eq!(sub, "Reconnected on attempt 2 of 3 (attempt 1 didn’t answer) · pid 41822");
        let (head, sub) = activity_words("Claude Code", "Shop Bad’s terminal", &Outcome::Stopped { attempts: 1, button: stopped_button(false) });
        assert_eq!((head.as_str(), sub.as_str()), ("You stopped Claude Code’s reconnect", "After attempt 1 · Try again stayed yours"));
        let later = SystemTime::now() + RETRY_AFTER;
        let (head, sub) = activity_words("Claude Code", "x", &Outcome::NotConnected { reason: "not_answering", detail: "Connection refused".into(), attempts: 3, retry_after: later });
        assert_eq!(head, "Claude Code’s reconnect: still not answering");
        assert!(sub.starts_with("3 of 3 attempts, 2 s and 5 s apart · none answered · nothing ran"), "{sub}");
    }

    /// QA Run 12 (defect 3): a terminal of the user's that the agent's
    /// reconnect of the connection brought back says so, by name and time.
    #[test]
    fn a_revived_terminal_says_who_brought_it_back() {
        let line = revived_line("Qa32Bot", "Shop", at(2, 23, 32));
        assert!(line.starts_with("Reconnected by Qa32Bot 02:23:32 · its reconnect of Shop"), "{line}");
    }

    /// QA recheck 4 (D-a): every kind of entry says its own result; only
    /// the failed attempts are said as failed.
    #[test]
    fn each_activity_line_says_its_own_result() {
        let sub = |o: Outcome| activity_words("Claude Code", "Shop Proxy", &o).1;
        let first = sub(Outcome::Connected { pid: "32762".into(), attempts: 1 });
        assert_eq!(first, "Reconnected on attempt 1 of 3 · pid 32762");
        assert!(!first.contains("answering") && !first.contains("didn’t"), "attempt 1 connected: no failure in its line");
        assert_eq!(sub(Outcome::Connected { pid: "9".into(), attempts: 3 }), "Reconnected on attempt 3 of 3 (attempts 1 to 2 didn’t answer) · pid 9");
        assert_eq!(sub(Outcome::Connected { pid: "32751".into(), attempts: 0 }), "Shop Proxy answered just now · pid 32751 · nothing was tried");
        let later = SystemTime::now() + RETRY_AFTER;
        assert!(sub(Outcome::NotConnected { reason: "not_answering", detail: "x".into(), attempts: 0, retry_after: later }).starts_with("Called before "));
        assert_eq!(
            sub(Outcome::NotConnected { reason: "failed", detail: "database \"nope\" does not exist".into(), attempts: 1, retry_after: later }),
            "Attempt 1 of 3 · database \"nope\" does not exist · nothing ran"
        );
        // Board CS: the user's own button by its name: Reconnect for a
        // lost session, Try again for a failed or closed open.
        assert_eq!(sub(Outcome::Stopped { attempts: 2, button: stopped_button(true) }), "After attempt 2 · Reconnect stayed yours");
        assert_eq!(sub(Outcome::Stopped { attempts: 2, button: stopped_button(false) }), "After attempt 2 · Try again stayed yours");
        assert_eq!(
            end_line("Claude Code", &Outcome::Stopped { attempts: 1, button: stopped_button(true) }).as_deref(),
            Some("You stopped Claude Code’s reconnect after attempt 1 · nothing ran. Reconnect is yours.")
        );
        assert!(sub(Outcome::PasswordRefused { refused_at: later }).starts_with("The password was refused at "));
        assert_eq!(sub(Outcome::NeedsPassword), "Shop Proxy needs its password, which only you give");
        assert_eq!(gaps_words(1), "");
        assert_eq!(gaps_words(2), ", 2 s apart");
    }

    #[test]
    fn an_attempt_that_lands_after_stop_says_it_was_closed() {
        assert_eq!(landed_line("Claude Code"), "Claude Code’s last attempt connected after you stopped it; closed.");
    }

    #[test]
    fn the_limits_are_the_canvas_ones() {
        assert_eq!((ATTEMPTS, GAPS, RETRY_AFTER), (3, [Duration::from_secs(2), Duration::from_secs(5)], Duration::from_secs(30)));
    }
}
