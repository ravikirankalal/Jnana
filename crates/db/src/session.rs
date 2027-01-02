//! The session of a connection: the one owner of its link, transaction and
//! run state.
//!
//! - [`SessionCore`] is the state machine. It is pure: [`SessionCore::apply`]
//!   takes an [`Input`], the time and the [`TxnPolicy`], changes the state and
//!   returns what to publish ([`SessionEvent`]) and what to do ([`Action`]).
//!   Nothing else changes session state.
//! - [`Session`] holds the core behind one lock, fans events out to every
//!   subscriber ([`SessionEvents`]) and runs the upkeep task (tick, keep-alive
//!   and the automatic rollback). It is owned by [`crate::Connection`], which
//!   reports every statement, ping and reconnect to it.
//!
//! This file holds the state machine (the [`Input`], [`Action`] and
//! [`Output`] it speaks and [`SessionCore`]) and its tests; the rest lives in
//! children, re-exported here so `crate::session::X` paths do not change:
//! - `model`: the ids, the state a snapshot shows, the events and errors.
//! - `door`: what an agent's statement may do in a shared transaction.
//! - `policy`: the transaction policy, steps and what the server says.
//! - `handle`: the clock, [`Session`] (lock, fan-out, tokens) and the upkeep.
//! - `end`: why a session ended ([`SessionEnd`]) and the words for it.
//!
//! Not here: the user session that owns a [`Session`] (`user.rs`), the
//! connection that merges the sessions' events (`connection.rs`), the gate
//! that decides what may run (`gate.rs`).

mod door;
mod end;
mod handle;
mod model;
mod policy;

pub use door::{Asked, Door, Seen, Stake, Verdict, Word, persons_stake, stakes};
pub(crate) use door::{Judged, cant_tell, judge};
pub use end::*;
pub use handle::*;
pub use model::*;
pub use policy::*;

use std::fmt;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::sync::mpsc;

use crate::gate::{ConfirmToken, GateState, Reason, Source};
use crate::{ConnectionProfile, Engine, Origin, ReconnectMode, StatementClass};

// ---------------------------------------------------------------------------
// The pure core
// ---------------------------------------------------------------------------

/// What happened, as reported to the core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// `commits`: the statement, when it commits the open transaction (a
    /// COMMIT, typed or Jnana's, or a statement that commits implicitly),
    /// so a session ending under it reports the outcome unknown, not a
    /// rollback.
    StatementStarted { run: RunId, commits: Option<String> },
    StatementFinished {
        run: RunId,
        /// The statement, trimmed.
        statement: String,
        class: StatementClass,
        step: TxnStep,
        origin: Origin,
        purpose: Purpose,
        ok: bool,
        /// Rows it reported changed (0 for rows returned or an error).
        rows_changed: u64,
        /// It failed, and the server rolled the whole transaction back.
        server_rolled_back: bool,
        /// What the server said about the transaction right after it
        /// (phase 14n); `None` when it was not asked or did not answer.
        server: Option<ServerTxn>,
    },
    /// A ping's result; `rtt` when it measured the round trip. `epoch`: the
    /// session ([`SessionCore::epoch`]) the ping went to; a ping of a
    /// session a reconnect has since replaced is ignored.
    Ping { alive: bool, rtt: Option<Duration>, epoch: Epoch },
    /// A ping is unanswered after [`crate::limits::PING_IDLE`]. Silence
    /// proves nothing: a session with a change open, or a statement on it,
    /// is kept and the ping is waited for; one with neither is given up.
    PingSilent { epoch: Epoch },
    /// The session is about to be replaced, or what carries it closed, on
    /// purpose: the one place that decides it. It goes on with nothing open,
    /// with the session already gone, or with `asked`, what the person was
    /// shown and said to give up (its epoch and open transaction); then
    /// nothing more starts on the session until the replacement ends
    /// ([`Input::Unseal`] where it never started). Else [`Output::Kept`].
    /// `only_lost`: a live session is kept, whatever is open on it.
    Replace { asked: Option<(Epoch, Option<TxnId>)>, only_lost: bool },
    /// A [`Input::Replace`] that nothing was replaced after.
    Unseal,
    /// Once a second, from the upkeep task.
    Tick,
    /// Whose the statement now on the session is (`None`: Jnana's own), told
    /// as it goes out and again with its outcome. `marks`: it was run by them,
    /// not sent by Jnana for them. `wrote`: a write of theirs may be in it.
    /// `unsure`: a read of theirs may have written, by how much nobody can
    /// say. `setting`: they changed a setting of the session.
    RunBy { by: Option<Party>, marks: bool, wrote: bool, unsure: bool, setting: bool },
    /// The agents let go of their part of the open transaction (Release).
    Released,
    /// The word of this card is used up: it allowed the statement now sent.
    Spend { card: u64 },
    /// The server may now say "wrote" of the open transaction whatever runs
    /// ([`Held::server_wrote`]).
    ServerWrote,
    /// PostgreSQL: Jnana went back to its own savepoint after an agent's
    /// failed statement, so the transaction is no longer aborted.
    Restored,
    /// Oracle sends no BEGIN: the transaction the caller is about to write in
    /// is open from now (its first DML begins it on the server).
    BeginImplicit,
    /// The statement just finished may have written in the open transaction
    /// and nobody can say how much (a MySQL `CALL`): it holds
    /// [`Writes::uncounted`] writes. Nothing when none is open.
    WritesUncounted,
    /// The COMMIT just finished failed and nobody can say whether the server
    /// committed: the open transaction ends with its outcome unknown.
    CommitUnknown { statement: String },
    /// After the statement just finished the server has no transaction open
    /// and doesn't say how it ended.
    EndedUnseen,
    /// The statement just finished commits by itself and failed after it had
    /// committed what was open (MySQL, MariaDB).
    CommittedBefore,
    /// Whether `statement` committed the open transaction is not known yet
    /// (`None`: it is open, after all): a session that ends meanwhile leaves
    /// it unknown, never rolled back.
    InDoubt { statement: Option<String> },
    /// The user asked to keep `txn` open: its countdown starts again and
    /// nothing is sent. [`Output::TxnGone`] when there is nothing to keep
    /// (it ended, a commit or rollback is on its way, it failed, or the
    /// link is down).
    KeepOpen { txn: TxnId },
    /// Session `epoch` is gone (a dead SSH tunnel, a failed statement's
    /// ping), with the statement that was running on it, if any.
    LinkLost { in_flight: Option<InFlight>, epoch: Epoch },
    /// Why session `epoch` is about to be lost or closed, told by whoever
    /// knows, just before it says so. Untold, a loss is
    /// [`SessionEnd::Unknown`].
    Ending { end: SessionEnd, epoch: Epoch },
    /// Session `epoch` was found gone while idle (the link check: a closed
    /// tunnel, the server's close on the socket). Ignored while a statement
    /// runs on it: that statement's own failure reports the loss, with what
    /// the statement was ([`Input::LinkLost`]).
    IdleLinkLost { epoch: Epoch },
    ReconnectStarted,
    /// A fresh session replaced the old one (published as
    /// [`SessionEvent::Reconnected`], whoever asked).
    Reconnected { latency: Option<Duration> },
    /// Reconnecting failed. `announce`: it was Jnana's own recovery after a
    /// loss, so it is published as [`SessionEvent::ReconnectFailed`] (the
    /// user's Reconnect gets the error itself).
    ReconnectFailed { message: String, by: crate::connect::Speaker, announce: bool },
    /// The settings of `epoch`'s `not_restored` ran again.
    ReplayedSettings { epoch: Epoch },
    /// The user dismissed `epoch`'s `not_restored`.
    DismissNotRestored { epoch: Epoch },
    /// Commit `txn` (the user's Commit).
    Commit { txn: TxnId },
    /// Roll back `txn`.
    Rollback { txn: TxnId, cause: RollbackCause },
    LogAppended { seq: u64 },
    Close,
}

/// Something for the session's owner to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Send COMMIT for `txn` with [`Purpose::End`].
    Commit { txn: TxnId },
    /// Send ROLLBACK for `txn` with [`Purpose::End`].
    Rollback { txn: TxnId, cause: RollbackCause },
    /// Ping the session and report [`Input::Ping`].
    Ping,
    /// The session was lost on a profile that reconnects by itself: open a
    /// fresh one (the statement that found the loss is never re-run).
    Reconnect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    Event(SessionEvent),
    Action(Action),
    /// A Commit / Rollback named a transaction that is not the open one.
    TxnGone,
    /// A Commit / Rollback named a transaction that session `epoch` lost.
    TxnLost { epoch: Epoch },
    /// [`Input::Replace`] refused: the session stays as it is.
    Kept,
}

/// The session state machine (see the module docs).
#[derive(Debug, Clone)]
pub struct SessionCore {
    rev: u64,
    link: Link,
    /// The link before `Reconnecting`, to return to when it fails.
    reconnect_from: Link,
    txn: Option<TxnInfo>,
    /// [`Input::RunBy`] of the statement last told: its party, whether they
    /// ran it, and whether it may have written.
    by: Option<Party>,
    marks: bool,
    wrote: bool,
    unsure: bool,
    setting: bool,
    /// Statements in flight, oldest first (normally at most one), with the
    /// epoch of the session each runs on, and the statement when it commits.
    in_flight: Vec<(RunId, Epoch, Option<String>)>,
    /// +1 each time a reconnect replaces the session.
    epoch: Epoch,
    /// User DDL run inside the open transaction: announced once it commits,
    /// when other sessions (the explorer's metadata side) can see it.
    pending_ddl: Vec<String>,
    /// The open transaction's savepoints, oldest first, with its counts when
    /// each was set (see [`SavepointMark`]). Entries of an ended
    /// transaction are ignored and dropped.
    savepoints: Vec<SavepointMark>,
    /// Savepoints set while no transaction was counted (Oracle, before its
    /// first write): marks of nothing in the one that opens next, each with
    /// whose it is.
    early_savepoints: Vec<(String, Option<Party>)>,
    /// The statement that may have committed this transaction, until the
    /// server says ([`Input::InDoubt`]).
    doubt: Option<(TxnId, String)>,
    latency: Option<Duration>,
    /// A replacement was allowed and isn't over: nothing new starts.
    sealed: bool,
    /// Why the newest server session that ended did ([`SessionSnapshot::ended`]).
    ended: Option<SessionEnd>,
    /// [`Input::Ending`], until the loss or the close it announced.
    ending_as: Option<(Epoch, SessionEnd)>,
    /// The connection's id counters (shared by its sessions).
    ids: Arc<IdSource>,
    /// The transaction a COMMIT / ROLLBACK was asked for and not finished.
    ending: Option<TxnId>,
    /// The last transaction that committed, for a run that expects one still
    /// open ([`crate::RunRequest::needs_txn`]).
    committed: Option<TxnId>,
    /// Transactions lost with their session (newest last, a few kept), so
    /// a late Commit says so.
    lost_txns: Vec<(TxnId, Epoch)>,
    /// The user's session settings in this session, in order.
    settings: Vec<String>,
    /// The temporary tables created in this session.
    temp_objects: Vec<String>,
    /// Settings the last reconnect did not restore.
    not_restored: Vec<String>,
    /// Why this server session holds state of the user's that exists only
    /// here (the first such statement: `SET search_path`, a temporary
    /// table…), so the pool keeps it with its tab (phase 5a). Cleared when
    /// a reconnect replaces the server session.
    state_pin: Option<String>,
    last_used: Instant,
    last_ping: Instant,
    /// Both clocks as [`SessionCore::keep_time`] last read them.
    clocks: Option<(Instant, Duration)>,
}

/// The least the two clocks must part for the computer to have slept: less is
/// jitter.
const SLEPT_AT_LEAST: Duration = Duration::from_secs(5);

impl SessionCore {
    pub fn new(now: Instant, latency: Option<Duration>) -> Self {
        Self::with_ids(now, latency, Arc::default())
    }

    /// A core whose transaction ids come from `ids` (a connection's shared
    /// counters).
    pub fn with_ids(now: Instant, latency: Option<Duration>, ids: Arc<IdSource>) -> Self {
        Self {
            rev: 0,
            link: Link::Connected,
            reconnect_from: Link::Connected,
            txn: None,
            by: None,
            marks: false,
            wrote: false,
            unsure: false,
            setting: false,
            in_flight: Vec::new(),
            epoch: Epoch::FIRST,
            pending_ddl: Vec::new(),
            savepoints: Vec::new(),
            early_savepoints: Vec::new(),
            doubt: None,
            latency,
            sealed: false,
            ended: None,
            ending_as: None,
            ids,
            ending: None,
            committed: None,
            lost_txns: Vec::new(),
            settings: Vec::new(),
            temp_objects: Vec::new(),
            not_restored: Vec::new(),
            state_pin: None,
            last_used: now,
            last_ping: now,
            clocks: None,
        }
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        SessionSnapshot {
            rev: self.rev,
            link: self.link,
            txn: self.txn.clone(),
            running: self.in_flight.last().map(|(run, _, _)| *run),
            latency: self.latency,
            epoch: self.epoch,
            not_restored: self.not_restored.clone(),
            ended: self.ended.clone(),
        }
    }

    /// What was told of the current session's end, or `otherwise`.
    fn end_of_current(&mut self, otherwise: SessionEnd) -> SessionEnd {
        match self.ending_as.take() {
            Some((epoch, end)) if epoch == self.epoch => end,
            _ => otherwise,
        }
    }

    /// Why the server session holds state of the user's (see
    /// [`crate::safety::session_pin`]); `None` when it holds none.
    pub fn state_pin(&self) -> Option<&str> {
        self.state_pin.as_deref()
    }

    /// Records state of the user's on the server session that no statement
    /// of theirs set (the schema menu's switch, logged as Jnana's).
    pub fn pin_state(&mut self, reason: String) {
        self.state_pin.get_or_insert(reason);
    }

    /// Forgets `sent` as settings of the user's (a schema change's lock limit,
    /// which Jnana puts back or ends itself): a reconnect doesn't list them.
    /// `unpin`: nothing of them is left on the server session.
    pub fn forget_settings(&mut self, sent: &[String], unpin: bool) {
        self.settings.retain(|s| !sent.contains(s));
        self.not_restored.retain(|s| !sent.contains(s));
        if unpin {
            self.state_pin = None;
        }
    }

    /// The session as the gate sees it.
    /// Whether `txn` was the last one to commit.
    pub fn committed(&self, txn: TxnId) -> bool {
        self.committed == Some(txn)
    }

    pub fn gate_state(&self) -> GateState {
        GateState {
            epoch: self.epoch,
            txn: self.txn.as_ref().map(|t| t.id),
            open: self.txn.as_ref().map(|t| (t.writes.len(), t.uncounted())),
            // The session's own to say (`user::gating`).
            settings: None,
        }
    }

    pub fn link(&self) -> Link {
        self.link
    }

    /// The current session's epoch: +1 each time a reconnect replaces it.
    pub fn epoch(&self) -> Epoch {
        self.epoch
    }

    /// Whether a replacement was allowed and isn't over (see
    /// [`Input::Replace`]).
    pub fn sealed(&self) -> bool {
        self.sealed
    }

    /// Whether statements can run on the current backend: connected, or
    /// reconnecting a session that was not lost.
    pub fn usable(&self) -> bool {
        match self.link {
            Link::Connected => true,
            Link::Reconnecting => self.reconnect_from == Link::Connected,
            Link::Lost | Link::Closed => false,
        }
    }

    /// Reads both clocks, before each input. `now` stops while the computer
    /// sleeps and `with_sleep` goes on: the time slept is taken off the open
    /// transaction's deadline, so a lid closed for hours doesn't hold its
    /// locks for the rest of the limit after it opens. Publishes the new
    /// deadline; the next tick rolls back one that has passed.
    pub fn keep_time(&mut self, now: Instant, with_sleep: Duration) -> Option<Output> {
        let (then, then_with_sleep) = self.clocks.replace((now, with_sleep))?;
        let slept = with_sleep.saturating_sub(then_with_sleep).saturating_sub(now.saturating_duration_since(then));
        if slept < SLEPT_AT_LEAST {
            return None;
        }
        let txn = self.txn.as_mut()?;
        let deadline = txn.deadline?;
        txn.deadline = Some(deadline.checked_sub(slept).filter(|d| *d > now).unwrap_or(now));
        self.rev += 1;
        Some(Output::Event(SessionEvent::State(self.snapshot())))
    }

    /// Applies `input` at `now`. The only code that changes session state,
    /// with [`SessionCore::keep_time`].
    pub fn apply(&mut self, input: Input, now: Instant, policy: &TxnPolicy) -> Vec<Output> {
        let before = self.snapshot();
        let mut out = Vec::new();
        match input {
            Input::StatementStarted { run, commits } => {
                self.in_flight.push((run, self.epoch, commits));
                self.last_used = now;
            }
            Input::StatementFinished {
                run,
                statement,
                class,
                step,
                origin,
                purpose,
                ok,
                rows_changed,
                server_rolled_back,
                server,
            } => {
                let at = self.in_flight.iter().position(|(r, _, _)| *r == run);
                let epoch = at.map_or(self.epoch, |at| self.in_flight.remove(at).1);
                self.last_used = now;
                // It ran on a session a reconnect has since replaced: what it
                // did to that session's transaction is not this one's.
                if epoch == self.epoch {
                    let before = self.txn.as_ref().map(|t| t.id);
                    // A savepoint statement writes nothing, so a server's
                    // "wrote" after it is no write nobody counted: Oracle
                    // gives a transaction its id at `SAVEPOINT`, before the
                    // first write, and keeps it after `ROLLBACK TO`.
                    let server = match server {
                        // With none tracked, a savepoint alone opens none.
                        Some(ServerTxn::Open { wrote: true }) if SavepointOp::of(&statement).is_some() => {
                            before.is_some().then_some(ServerTxn::Open { wrote: false })
                        }
                        server => server,
                    };
                    let locks = ok && takes_locks(&statement, class);
                    self.finished(statement, class, step, origin, purpose, ok, rows_changed, server_rolled_back, now, policy, &mut out);
                    // Nor is one opened from what the server says after a
                    // statement of Jnana's own.
                    let own_open = origin != Origin::User && self.txn.is_none() && server == Some(ServerTxn::Open { wrote: false });
                    if let Some(server) = server
                        && purpose == Purpose::Statement
                        && !own_open
                    {
                        self.merge_server(server, before, now, policy, &mut out);
                    }
                    // What it was of whom, in the transaction open now: also
                    // one this statement opened.
                    if purpose == Purpose::Statement {
                        self.mark(locks);
                    }
                }
            }
            Input::Ping { epoch, .. } if epoch != self.epoch => {}
            Input::Ping { alive, rtt, .. } => {
                if alive {
                    if rtt.is_some() {
                        self.latency = rtt;
                    }
                } else {
                    self.lose(None, policy, &mut out);
                }
            }
            Input::PingSilent { epoch } => {
                if epoch == self.epoch && self.txn.is_none() && self.in_flight.is_empty() {
                    self.lose(None, policy, &mut out);
                }
            }
            Input::Tick => {
                if let Some(action) = self.tick(now, policy) {
                    out.push(Output::Action(action));
                }
            }
            Input::LinkLost { epoch, .. } if epoch != self.epoch => {}
            Input::LinkLost { in_flight, .. } => self.lose(in_flight, policy, &mut out),
            Input::Ending { end, epoch } => {
                if epoch == self.epoch {
                    self.ending_as = Some((epoch, end));
                }
            }
            Input::IdleLinkLost { epoch } => {
                if epoch == self.epoch && !self.in_flight.iter().any(|(_, e, _)| *e == self.epoch) {
                    self.lose(None, policy, &mut out);
                }
            }
            Input::ReconnectStarted => {
                if self.link != Link::Reconnecting {
                    self.reconnect_from = self.link;
                    self.link = Link::Reconnecting;
                }
            }
            Input::Replace { asked, only_lost } => {
                let gone = matches!(self.link, Link::Lost | Link::Closed) || (self.link == Link::Reconnecting && self.reconnect_from == Link::Lost);
                let open = self.txn.is_some() || self.in_flight.iter().any(|(_, epoch, _)| *epoch == self.epoch);
                let consented = asked.is_some_and(|(epoch, txn)| epoch == self.epoch && txn == self.txn.as_ref().map(|t| t.id));
                if !gone && (only_lost || (open && !consented)) {
                    out.push(Output::Kept);
                } else {
                    self.sealed = true;
                }
            }
            Input::Unseal => self.sealed = false,
            Input::Reconnected { latency } => {
                self.sealed = false;
                // The old session took its transaction with it.
                let committing = self.committing();
                // A session not yet lost ends because it is replaced.
                let lost = self.link == Link::Lost || (self.link == Link::Reconnecting && self.reconnect_from == Link::Lost);
                if !lost {
                    self.ended = Some(self.end_of_current(SessionEnd::Closed));
                }
                let end = self.ended.clone().unwrap_or(SessionEnd::Unknown);
                if let Some(id) = self.end_with_session(committing, &end, &mut out) {
                    self.remember_lost(id);
                }
                self.ending = None;
                self.pending_ddl.clear();
                self.epoch = self.epoch.next();
                self.link = Link::Connected;
                self.reconnect_from = Link::Connected;
                if latency.is_some() {
                    self.latency = latency;
                }
                // Only Jnana's setup ran again: the user's settings are
                // reported, added to any not replayed yet.
                for stmt in std::mem::take(&mut self.settings) {
                    self.not_restored.retain(|s| *s != stmt);
                    self.not_restored.push(stmt);
                }
                self.temp_objects.clear();
                self.state_pin = None;
                self.last_used = now;
                self.last_ping = now;
                out.push(Output::Event(SessionEvent::Reconnected {
                    epoch: self.epoch,
                    not_restored: self.not_restored.clone(),
                }));
            }
            Input::ReplayedSettings { epoch } | Input::DismissNotRestored { epoch } => {
                if epoch == self.epoch {
                    self.not_restored.clear();
                }
            }
            Input::ReconnectFailed { message, by, announce } => {
                self.sealed = false;
                if self.link == Link::Reconnecting {
                    self.link = self.reconnect_from;
                }
                if announce {
                    out.push(Output::Event(SessionEvent::ReconnectFailed { message, by }));
                }
            }
            Input::RunBy { by, marks, wrote, unsure, setting } => {
                (self.by, self.marks, self.wrote, self.unsure, self.setting) = (by, marks, wrote, unsure, setting);
                self.mark(false);
            }
            Input::Released => {
                if let Some(t) = &mut self.txn {
                    t.writes.let_go();
                    t.writes.held.changed(None);
                }
            }
            Input::Restored => {
                if let Some(t) = &mut self.txn {
                    t.writes.aborted = false;
                    t.writes.held.server_wrote = true;
                }
            }
            Input::Spend { card } => {
                if let Some(t) = &mut self.txn {
                    t.writes.held.spent.push(card);
                }
            }
            Input::ServerWrote => {
                if let Some(t) = &mut self.txn {
                    t.writes.held.server_wrote = true;
                }
            }
            Input::BeginImplicit => {
                if self.link == Link::Connected && self.txn.is_none() && !self.sealed {
                    self.open_txn(TxnOrigin::User, now, policy, &mut out);
                    // One found open on the server may hold a write.
                    if self.wrote
                        && let (Some(by), Some(t)) = (&self.by, &mut self.txn)
                    {
                        let share = t.writes.held.share(by);
                        (share.wrote, share.uncounted) = (true, true);
                        t.writes.held.changed(Some(by));
                    }
                }
            }
            Input::CommittedBefore => {
                if self.txn.is_some() {
                    let end = self.commit_end();
                    self.end_txn(end, &mut out);
                }
            }
            Input::EndedUnseen => self.end_unseen(&mut out),
            Input::InDoubt { statement } => self.doubt = self.txn.as_ref().zip(statement).map(|(t, s)| (t.id, s)),
            Input::CommitUnknown { statement } => {
                if self.txn.is_some() {
                    self.end_with_session(Some(statement), &SessionEnd::UnknownCommit, &mut out);
                }
            }
            Input::WritesUncounted => {
                if let Some(t) = &mut self.txn {
                    t.writes.uncounted = true;
                    if let Some(by) = &self.by {
                        let share = t.writes.held.share(by);
                        (share.uncounted, share.wrote) = (true, true);
                    }
                    t.writes.held.changed(self.by.as_ref());
                }
            }
            Input::KeepOpen { txn } => {
                if self.link == Link::Connected
                    && self.ending.is_none()
                    // A time already run out is not kept: the rollback is due.
                    && self.txn.as_ref().is_some_and(|t| t.id == txn && !t.writes.aborted && t.deadline.is_none_or(|d| now < d))
                {
                    self.touch(now, policy);
                } else {
                    out.push(Output::TxnGone);
                }
            }
            Input::Commit { txn } => out.push(self.ask_end(txn, TxnEnd::Commit)),
            Input::Rollback { txn, cause } => out.push(self.ask_end(txn, TxnEnd::Rollback(cause))),
            Input::LogAppended { seq } => out.push(Output::Event(SessionEvent::LogAppended { seq })),
            Input::Close => {
                // Closed under a COMMIT still running (the close's drain ran
                // out): its outcome is unknown, not rolled back.
                let committing = self.committing();
                // A session lost before this close keeps why it was lost.
                if !matches!(self.link, Link::Lost | Link::Closed) {
                    self.ended = Some(self.end_of_current(SessionEnd::Closed));
                }
                let end = self.ended.clone().unwrap_or(SessionEnd::Closed);
                self.end_with_session(committing, &end, &mut out);
                self.link = Link::Closed;
                self.reconnect_from = Link::Closed;
            }
        }
        let mut after = self.snapshot();
        after.rev = before.rev;
        if after != before {
            self.rev += 1;
            out.push(Output::Event(SessionEvent::State(self.snapshot())));
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn finished(
        &mut self,
        statement: String,
        class: StatementClass,
        step: TxnStep,
        origin: Origin,
        purpose: Purpose,
        ok: bool,
        rows_changed: u64,
        server_rolled_back: bool,
        now: Instant,
        policy: &TxnPolicy,
        out: &mut Vec<Output>,
    ) {
        if purpose == Purpose::Guard {
            // A guard's BEGIN READ ONLY / ROLLBACK: no transaction of the
            // user's opens or ends. A failed one is a failed statement
            // (the caller pings and reports a loss).
            return;
        }
        if let Purpose::End { txn, end } = purpose {
            if self.ending == Some(txn) {
                self.ending = None;
            }
            if self.txn.as_ref().is_some_and(|t| t.id == txn) {
                if ok {
                    let end = if end == TxnEnd::Commit { self.commit_end() } else { end };
                    self.end_txn(end, out);
                } else if server_rolled_back {
                    // A COMMIT the server refused by rolling back (a deferred
                    // constraint): the transaction is over.
                    self.end_txn(TxnEnd::Rollback(RollbackCause::Server), out);
                } else {
                    // Still open; the clock starts again, so a failed
                    // automatic rollback is retried one period later.
                    self.touch(now, policy);
                }
            } else if ok {
                // A statement that ran before it (a deadlock, the user's own
                // ROLLBACK) already ended `txn`: this end did nothing to it.
                out.push(Output::TxnGone);
            }
            return;
        }
        if !ok {
            if server_rolled_back {
                self.end_txn(TxnEnd::Rollback(RollbackCause::Server), out);
            } else {
                self.touch(now, policy);
            }
            return;
        }
        // PostgreSQL's PREPARE TRANSACTION: the block is over, and its
        // changes wait, neither committed nor rolled back.
        if crate::sql::prepared_as(&statement).is_some() && self.txn.is_some() {
            if let Some(event) = self.take_ended_elsewhere() {
                out.push(Output::Event(SessionEvent::TxnPrepared(event)));
            }
            return;
        }
        let opened_by = match (class, origin) {
            (StatementClass::Transaction, Origin::Internal) => TxnOrigin::Confirming,
            (StatementClass::Transaction, Origin::User) => TxnOrigin::User,
            _ => TxnOrigin::Implicit,
        };
        match step {
            TxnStep::Opens if self.txn.is_none() => self.open_txn(opened_by, now, policy, out),
            TxnStep::Commits => {
                let end = self.commit_end();
                self.end_txn(end, out);
            }
            TxnStep::RollsBack => {
                self.end_txn(TxnEnd::Rollback(RollbackCause::User), out);
            }
            TxnStep::CommitsAndOpens => {
                let end = self.commit_end();
                self.end_txn(end, out);
                self.open_txn(opened_by, now, policy, out);
            }
            TxnStep::RollsBackAndOpens => {
                self.end_txn(TxnEnd::Rollback(RollbackCause::User), out);
                self.open_txn(opened_by, now, policy, out);
            }
            TxnStep::Opens | TxnStep::None | TxnStep::Kept => self.touch(now, policy),
        }
        if matches!(step, TxnStep::Opens | TxnStep::None)
            && matches!(class, StatementClass::Write | StatementClass::Ddl)
            && let Some(txn) = &mut self.txn
        {
            txn.writes.push(statement.clone(), self.by.clone(), rows_changed);
            txn.writes.held.changed(self.by.as_ref());
            txn.rows_changed += rows_changed;
        }
        if class == StatementClass::Transaction && step == TxnStep::None {
            self.savepoint_step(&statement);
        }
        if origin == Origin::User
            && self.state_pin.is_none()
            && let Some(reason) = crate::safety::session_pin(&statement)
        {
            self.state_pin = Some(reason);
        }
        if origin == Origin::User {
            if class == StatementClass::Session {
                // Kept in order; a repeat replaces the earlier copy.
                self.settings.retain(|s| *s != statement);
                self.settings.push(statement.clone());
            } else if class == StatementClass::Ddl
                && let Some(name) = crate::safety::temp_table_name(&statement)
                && !self.temp_objects.contains(&name)
            {
                self.temp_objects.push(name);
            }
        }
        if class == StatementClass::Ddl && origin == Origin::User {
            if self.txn.is_some() {
                // Transactional DDL (PostgreSQL): visible elsewhere once committed.
                self.pending_ddl.push(statement);
            } else {
                out.push(Output::Event(SessionEvent::DdlExecuted { statement }));
            }
        }
    }

    /// Whether `stmt` would move or take away a savepoint of the person's: a
    /// `SAVEPOINT` of the same name (MySQL and Oracle move theirs), or a
    /// `RELEASE` of theirs or of one set before theirs.
    pub fn takes_persons_savepoint(&self, stmt: &str) -> bool {
        let marks: Vec<(&str, Option<&Party>)> = match &self.txn {
            Some(t) => self.savepoints.iter().filter(|m| m.txn == t.id).map(|m| (m.name.as_str(), m.by.as_ref())).collect(),
            // Set before the transaction was counted: still theirs.
            None => self.early_savepoints.iter().map(|(name, by)| (name.as_str(), by.as_ref())).collect(),
        };
        let persons = |(_, by): &(&str, Option<&Party>)| *by == Some(&Party::You);
        match SavepointOp::of(stmt) {
            Some(SavepointOp::Set(name)) => marks.iter().any(|m| m.0 == name && persons(m)),
            Some(SavepointOp::Release(name)) => {
                marks.iter().rposition(|m| m.0 == name).is_some_and(|at| marks[at..].iter().any(persons))
            }
            // Going back destroys the ones set after it.
            Some(SavepointOp::RollbackTo(name)) => {
                marks.iter().rposition(|m| m.0 == name).is_some_and(|at| marks[at + 1..].iter().any(persons))
            }
            _ => false,
        }
    }

    /// Whether `stmt` goes back to a savepoint behind which something of the
    /// person's came: it would be taken back with the rest. A savepoint
    /// Jnana doesn't know of is taken to be.
    pub fn rolls_back_yours(&self, stmt: &str) -> bool {
        let Some(SavepointOp::RollbackTo(name)) = SavepointOp::of(stmt) else { return false };
        let Some(t) = &self.txn else { return false };
        self.savepoints
            .iter()
            .rfind(|m| m.txn == t.id && m.name == name)
            .is_none_or(|m| m.yours != t.writes.held.yours_changes)
    }

    /// Keeps the savepoint marks of a successful `SAVEPOINT`, `ROLLBACK TO
    /// SAVEPOINT` or `RELEASE SAVEPOINT` (phase 14e):
    /// - `SAVEPOINT x` records the counts under `x`. Marks stack; a later
    ///   `x` is the one found (the engines replace, or shadow, an older one
    ///   of the same name);
    /// - `ROLLBACK TO SAVEPOINT x` restores the writes, rows changed and
    ///   pending DDL to the latest `x`, which stays; later marks go, as the
    ///   later savepoints do on the server;
    /// - `RELEASE SAVEPOINT x` drops the latest `x` and the marks after it,
    ///   keeping the counts;
    /// - outside a transaction, a `SAVEPOINT x` is kept as a mark of nothing
    ///   for the one that opens next (Oracle's first write), so that
    ///   `ROLLBACK TO x` there counts back to none.
    ///
    /// COMMIT, ROLLBACK and a lost session clear them all.
    fn savepoint_step(&mut self, statement: &str) {
        let Some(txn) = &mut self.txn else {
            self.savepoints.clear();
            if let Some(SavepointOp::Set(name)) = SavepointOp::of(statement) {
                self.early_savepoints.push((name, self.by.clone()));
            }
            return;
        };
        let Some(op) = SavepointOp::of(statement) else { return };
        let id = txn.id;
        self.savepoints.retain(|m| m.txn == id);
        let latest = |marks: &[SavepointMark], name: &str| marks.iter().rposition(|m| m.name == name);
        match op {
            SavepointOp::Set(name) => self.savepoints.push(SavepointMark {
                txn: id,
                name,
                by: self.by.clone(),
                writes: txn.writes.len(),
                rows_changed: txn.rows_changed,
                pending_ddl: self.pending_ddl.len(),
                yours: txn.writes.held.yours_changes,
            }),
            SavepointOp::RollbackTo(name) => {
                if let Some(i) = latest(&self.savepoints, &name) {
                    self.savepoints.truncate(i + 1);
                    let m = &self.savepoints[i];
                    // PostgreSQL: rolling back to a savepoint ends the abort.
                    txn.writes.aborted = false;
                    txn.writes.rewind(m.writes);
                    // Taking back its own, not spending its permission; what
                    // of the person's would go with it has its own door.
                    txn.writes.held.changes += 1;
                    if let Some(by @ Party::Agent(_)) = &self.by {
                        txn.writes.held.share(by).changes += 1;
                    }
                    txn.rows_changed = m.rows_changed;
                    self.pending_ddl.truncate(m.pending_ddl);
                }
            }
            SavepointOp::Release(name) => {
                if let Some(i) = latest(&self.savepoints, &name) {
                    self.savepoints.truncate(i);
                }
            }
        }
    }

    /// Merges the server's answer after a statement (phase 14n). The server
    /// wins for open versus closed:
    /// - **open, wrote, nothing counted:** writes the parser could not see
    ///   (dynamic SQL, a function behind a SELECT). The transaction opens
    ///   if it was not (`Implicit`) and its writes are
    ///   [`Writes::uncounted`]. Also after a rollback to a savepoint took the
    ///   counts back to none: the server keeps its transaction id, so a
    ///   function that wrote since can't be told from the undone write, and
    ///   where it isn't known that nothing was written it may have (the
    ///   savepoint statements themselves write nothing);
    /// - **open, wrote, writes counted:** as counted;
    /// - **open without writes:** as counted. With none tracked (MySQL: a
    ///   `SET @x = f()` with autocommit off), the transaction opens
    ///   (`Implicit`): the server's word, not the statement's, says one is;
    /// - **none, with writes counted or uncounted:** it ended on the server
    ///   (a raw COMMIT the parser did not read; a read-only PL/SQL block
    ///   counted as a write). The counts clear: a transaction this
    ///   statement opened goes quietly (its `TxnOpened` is withdrawn), an
    ///   older one is reported committed, the likely end;
    /// - **none, nothing counted** (a BEGIN with no write yet, where an
    ///   engine's answer cannot see the block): as counted;
    /// - **aborted** (PostgreSQL): the transaction is marked
    ///   [`TxnInfo::aborted`] (opened `Implicit` if it was not); an open
    ///   answer later (after ROLLBACK TO SAVEPOINT) clears the mark.
    ///
    /// "None" must mean the block is over, not only that nothing was
    /// written yet: on PostgreSQL [`ServerTxn::query`] tests the block
    /// itself, so a BEGIN followed by reads or by an UPDATE that matched no
    /// row stays open (issue #111).
    fn merge_server(&mut self, server: ServerTxn, before: Option<TxnId>, now: Instant, policy: &TxnPolicy, out: &mut Vec<Output>) {
        // Open again after a ROLLBACK TO SAVEPOINT: no longer aborted.
        if matches!(server, ServerTxn::Open { .. })
            && let Some(t) = &mut self.txn
        {
            t.writes.aborted = false;
        }
        match server {
            ServerTxn::Aborted => {
                if self.txn.is_none() {
                    self.open_txn(TxnOrigin::Implicit, now, policy, out);
                }
                if let Some(t) = &mut self.txn {
                    t.writes.aborted = true;
                }
            }
            ServerTxn::Open { wrote: true } => {
                if self.txn.is_none() {
                    self.open_txn(TxnOrigin::Implicit, now, policy, out);
                }
                if let Some(t) = &mut self.txn
                    && t.writes.is_empty()
                {
                    t.writes.uncounted = true;
                    if let Some(by) = &self.by {
                        let share = t.writes.held.share(by);
                        (share.uncounted, share.wrote) = (true, true);
                    }
                    t.writes.held.changed(self.by.as_ref());
                }
            }
            // One the server reports and the statement's words didn't open
            // (MySQL: `SET @x = f()`): it is there, and is the one's who ran
            // the statement.
            ServerTxn::Open { wrote: false } => {
                if self.txn.is_none() {
                    self.open_txn(TxnOrigin::Implicit, now, policy, out);
                }
            }
            ServerTxn::None => {
                let Some(t) = &self.txn else { return };
                if t.writes.is_empty() && !t.writes.uncounted {
                    return;
                }
                let id = t.id;
                if before == Some(id) {
                    // Nothing Jnana read says it committed: a statement the
                    // server commits by itself has ended it already.
                    self.end_unseen(out);
                } else {
                    out.retain(|o| !matches!(o, Output::Event(SessionEvent::TxnOpened(x)) if *x == id));
                    self.savepoints.clear();
                    self.txn = None;
                    if self.ending == Some(id) {
                        self.ending = None;
                    }
                    let ddl = std::mem::take(&mut self.pending_ddl);
                    out.extend(ddl.into_iter().map(|statement| Output::Event(SessionEvent::DdlExecuted { statement })));
                }
            }
        }
    }

    fn open_txn(&mut self, opened_by: TxnOrigin, now: Instant, policy: &TxnPolicy, out: &mut Vec<Output>) {
        self.savepoints.clear();
        let id = self.ids.next_txn();
        let early = std::mem::take(&mut self.early_savepoints);
        self.savepoints.extend(early.into_iter().map(|(name, by)| SavepointMark { txn: id, name, by, writes: 0, rows_changed: 0, pending_ddl: 0, yours: 0 }));
        let mut writes = Writes::default();
        writes.held.opened_by = self.by.clone();
        self.txn = Some(TxnInfo {
            id,
            epoch: self.epoch,
            opened_by,
            opened_at: now,
            last_activity: now,
            deadline: policy.auto_rollback.map(|d| now + d),
            writes,
            rows_changed: 0,
        });
        out.push(Output::Event(SessionEvent::TxnOpened(id)));
    }

    /// Records the statement last told ([`Input::RunBy`]) in the open
    /// transaction, as its party's own run.
    fn mark(&mut self, locks: bool) {
        if self.marks
            && let (Some(by), Some(t)) = (&self.by, &mut self.txn)
        {
            let share = t.writes.held.share(by);
            share.ran = true;
            share.wrote |= self.wrote;
            share.locked |= locks;
            share.uncounted |= self.unsure;
            share.setting |= self.setting;
            if locks || self.unsure || self.setting {
                t.writes.held.changed(Some(by));
            }
        }
    }

    fn touch(&mut self, now: Instant, policy: &TxnPolicy) {
        if let Some(txn) = &mut self.txn {
            txn.last_activity = now;
            txn.deadline = policy.auto_rollback.map(|d| now + d);
        }
    }

    /// Ends the open transaction, if any, and says how; returns its id.
    /// How a COMMIT that ran ends the open transaction: committed, or, in an
    /// aborted PostgreSQL block (where the server answers COMMIT with
    /// ROLLBACK), rolled back by the server.
    fn commit_end(&self) -> TxnEnd {
        if self.txn.as_ref().is_some_and(|t| t.writes.aborted) { TxnEnd::Rollback(RollbackCause::Server) } else { TxnEnd::Commit }
    }

    /// Takes the open transaction out as ended no one can say how.
    fn end_unseen(&mut self, out: &mut Vec<Output>) {
        if let Some(t) = self.take_ended_elsewhere() {
            out.push(Output::Event(SessionEvent::TxnEndedUnseen(t)));
        }
    }

    /// Takes the open transaction out as ended neither by commit nor by
    /// rollback, as far as Jnana can say.
    fn take_ended_elsewhere(&mut self) -> Option<LostTxn> {
        let t = self.txn.take()?;
        self.savepoints.clear();
        if self.ending == Some(t.id) {
            self.ending = None;
        }
        self.pending_ddl.clear();
        Some(LostTxn::of(&t))
    }

    fn end_txn(&mut self, end: TxnEnd, out: &mut Vec<Output>) -> Option<TxnId> {
        self.savepoints.clear();
        self.early_savepoints.clear();
        let txn = self.txn.take()?;
        if self.ending == Some(txn.id) {
            self.ending = None;
        }
        if end == TxnEnd::Commit {
            self.committed = Some(txn.id);
        }
        out.push(Output::Event(match end {
            TxnEnd::Commit => SessionEvent::TxnCommitted(txn.id),
            TxnEnd::Rollback(cause) => SessionEvent::TxnRolledBack {
                txn: txn.id,
                cause,
                statements: txn.writes.len(),
                rows_changed: txn.rows_changed,
            },
        }));
        let ddl = std::mem::take(&mut self.pending_ddl);
        if end == TxnEnd::Commit {
            out.extend(ddl.into_iter().map(|statement| Output::Event(SessionEvent::DdlExecuted { statement })));
        }
        Some(txn.id)
    }

    fn ask_end(&mut self, txn: TxnId, end: TxnEnd) -> Output {
        let open = self.txn.as_ref().is_some_and(|t| t.id == txn);
        if !open && let Some(&(_, epoch)) = self.lost_txns.iter().find(|(id, _)| *id == txn) {
            return Output::TxnLost { epoch };
        }
        if !open || self.ending.is_some() || !self.usable() {
            return Output::TxnGone;
        }
        self.ending = Some(txn);
        Output::Action(match end {
            TxnEnd::Commit => Action::Commit { txn },
            TxnEnd::Rollback(cause) => Action::Rollback { txn, cause },
        })
    }

    /// The session was found lost: its transaction rolls back (published
    /// first), then the loss is published once, with what went with it.
    fn lose(&mut self, in_flight: Option<InFlight>, policy: &TxnPolicy, out: &mut Vec<Output>) {
        match self.link {
            Link::Connected => self.link = Link::Lost,
            Link::Reconnecting if self.reconnect_from != Link::Lost => self.reconnect_from = Link::Lost,
            Link::Reconnecting | Link::Lost | Link::Closed => return,
        }
        let end = self.end_of_current(SessionEnd::Unknown);
        self.ended = Some(end.clone());
        let txn = self.txn.as_ref().map(LostTxn::of);
        // The statement in flight as its own run found it; else (found lost
        // by a ping, the link check, a closed tunnel) the one this session
        // knows is committing its transaction, if any.
        // Or one that may already have committed it (`doubt`).
        let in_flight = match self.doubted() {
            Some(statement) => Some(InFlight::Unknown { statement }),
            None => in_flight.or_else(|| self.committing().map(|statement| InFlight::Unknown { statement })),
        };
        // The statement in flight was the one committing the open
        // transaction: it may or may not be committed. The transaction is
        // gone from this session either way, but it is not reported (or
        // remembered) as rolled back: its outcome stays unknown.
        let committing = match &in_flight {
            Some(InFlight::Unknown { statement }) if self.txn.is_some() => Some(statement.clone()),
            _ => None,
        };
        if let Some(id) = self.end_with_session(committing, &end, out) {
            self.remember_lost(id);
        }
        self.ending = None;
        self.pending_ddl.clear();
        out.push(Output::Event(SessionEvent::SessionLost {
            end,
            epoch: self.epoch,
            txn,
            in_flight,
            settings: self.settings.clone(),
            temp_objects: self.temp_objects.clone(),
        }));
        if policy.reconnect == ReconnectMode::Automatic && self.link == Link::Lost {
            out.push(Output::Action(Action::Reconnect));
        }
    }

    /// The statement committing the open transaction, when one is in flight
    /// on the current session.
    fn committing(&self) -> Option<String> {
        self.txn.as_ref()?;
        let running = self.in_flight.iter().rev().find(|(_, epoch, commits)| *epoch == self.epoch && commits.is_some());
        running.and_then(|(_, _, commits)| commits.clone()).or_else(|| self.doubted())
    }

    /// The statement that may have committed the open transaction.
    fn doubted(&self) -> Option<String> {
        let open = self.txn.as_ref()?.id;
        self.doubt.as_ref().filter(|(id, _)| *id == open).map(|(_, statement)| statement.clone())
    }

    /// The server session ended (lost, replaced or closed) with the open
    /// transaction: the server rolled it back, unless `committing` (a
    /// statement committing it) was in flight, whose outcome is unknown:
    /// then [`SessionEvent::TxnOutcomeUnknown`], never a rollback. The one
    /// rule for every way a session ends. The id when it rolled back.
    fn end_with_session(&mut self, committing: Option<String>, end: &SessionEnd, out: &mut Vec<Output>) -> Option<TxnId> {
        match committing {
            Some(statement) if self.txn.is_some() => {
                let t = self.txn.take()?;
                self.savepoints.clear();
                if self.ending == Some(t.id) {
                    self.ending = None;
                }
                self.pending_ddl.clear();
                out.push(Output::Event(SessionEvent::TxnOutcomeUnknown { txn: LostTxn::of(&t), statement, end: end.clone() }));
                None
            }
            _ => self.end_txn(TxnEnd::Rollback(RollbackCause::SessionLost), out),
        }
    }

    fn remember_lost(&mut self, id: TxnId) {
        const KEEP: usize = 16;
        if self.lost_txns.len() >= KEEP {
            self.lost_txns.remove(0);
        }
        self.lost_txns.push((id, self.epoch));
    }

    fn tick(&mut self, now: Instant, policy: &TxnPolicy) -> Option<Action> {
        if self.link != Link::Connected || !self.in_flight.is_empty() {
            return None;
        }
        if let Some(txn) = &self.txn
            && self.ending.is_none()
            && txn.deadline.is_some_and(|d| now >= d)
        {
            self.ending = Some(txn.id);
            return Some(Action::Rollback { txn: txn.id, cause: RollbackCause::Timeout });
        }
        if self.ending.is_some() {
            return None;
        }
        let every = policy.keep_alive?;
        if now.saturating_duration_since(self.last_used) >= every && now.saturating_duration_since(self.last_ping) >= every {
            self.last_ping = now;
            return Some(Action::Ping);
        }
        None
    }
}

/// Whether `statement` takes locks on rows or tables that it holds until its
/// transaction ends: a `LOCK`, or a SELECT (a read) that says so. Not what
/// only names such a SELECT, as a procedure's cursor does.
pub(crate) fn takes_locks(statement: &str, class: StatementClass) -> bool {
    let words = crate::safety::words_by(statement, &crate::sql::LexRules::STANDARD);
    // FOR [NO KEY] UPDATE, FOR [KEY] SHARE, MySQL's LOCK IN SHARE MODE.
    words.first().is_some_and(|w| w == "LOCK")
        || class == StatementClass::Read
            && (words.windows(2).any(|w| w[0] == "FOR" && matches!(w[1].as_str(), "UPDATE" | "SHARE" | "NO" | "KEY"))
                || words.windows(3).any(|w| w[0] == "LOCK" && w[1] == "IN" && w[2] == "SHARE"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_secs(300);

    /// A core with a manual clock and the default policy (5 min
    /// auto-rollback, keep-alive every minute).
    struct Harness {
        core: SessionCore,
        clock: ManualClock,
        policy: TxnPolicy,
        run: u64,
    }

    impl Harness {
        fn new() -> Self {
            Self::with(TxnPolicy { auto_rollback: Some(LIMIT), keep_alive: Some(Duration::from_secs(60)), ..TxnPolicy::default() })
        }

        fn with(policy: TxnPolicy) -> Self {
            let clock = ManualClock::new();
            Self { core: SessionCore::new(clock.now(), Some(Duration::from_millis(3))), clock, policy, run: 0 }
        }

        /// As [`Session`] does it: the clocks first, then the input.
        fn apply(&mut self, input: Input) -> Vec<Output> {
            let now = self.clock.now();
            let mut out: Vec<Output> = self.core.keep_time(now, self.clock.with_sleep()).into_iter().collect();
            out.extend(self.core.apply(input, now, &self.policy));
            out
        }

        fn advance(&mut self, by: Duration) {
            self.clock.advance(by);
        }

        /// Runs `sql` to the end: started, then finished with `ok`. Returns
        /// the events of both, without `State`.
        fn run(&mut self, sql: &str, engine: Engine, origin: Origin, ok: bool, rows: u64) -> Vec<SessionEvent> {
            self.run_for(sql, engine, origin, Purpose::Statement, ok, rows)
        }

        fn run_for(&mut self, sql: &str, engine: Engine, origin: Origin, purpose: Purpose, ok: bool, rows: u64) -> Vec<SessionEvent> {
            self.run += 1;
            let run = RunId(self.run);
            let mut out = self.apply(Input::StatementStarted { run, commits: None });
            assert_eq!(self.core.snapshot().running, Some(run));
            out.extend(self.apply(Input::StatementFinished {
                run,
                statement: sql.to_string(),
                class: crate::safety::classify(sql, engine),
                step: TxnStep::of(sql, engine),
                origin,
                purpose,
                ok,
                rows_changed: rows,
                server_rolled_back: false,
                server: None,
            }));
            assert_eq!(self.core.snapshot().running, None);
            typed(out)
        }

        fn user(&mut self, sql: &str, engine: Engine, rows: u64) -> Vec<SessionEvent> {
            self.run(sql, engine, Origin::User, true, rows)
        }

        /// A user statement that ran with `ok`, and the server's answer
        /// after it (phase 14n).
        fn checked(&mut self, sql: &str, engine: Engine, ok: bool, rows: u64, server: ServerTxn) -> Vec<SessionEvent> {
            self.checked_from(Origin::User, sql, engine, ok, rows, server)
        }

        /// [`Harness::checked`] from `origin` (`Internal`: Jnana's own
        /// confirm-commits BEGIN).
        fn checked_from(&mut self, origin: Origin, sql: &str, engine: Engine, ok: bool, rows: u64, server: ServerTxn) -> Vec<SessionEvent> {
            self.run += 1;
            let run = RunId(self.run);
            let mut out = self.apply(Input::StatementStarted { run, commits: None });
            out.extend(self.apply(Input::StatementFinished {
                run,
                statement: sql.to_string(),
                class: crate::safety::classify(sql, engine),
                step: TxnStep::of(sql, engine),
                origin,
                purpose: Purpose::Statement,
                ok,
                rows_changed: rows,
                server_rolled_back: false,
                server: Some(server),
            }));
            typed(out)
        }

        fn txn(&self) -> TxnInfo {
            self.core.snapshot().txn.expect("a transaction is open")
        }

        fn tick(&mut self) -> Vec<Action> {
            actions(self.apply(Input::Tick))
        }
    }

    /// Two sessions of one connection: their own cores, shared id counters.
    fn two_sessions() -> (Harness, Harness) {
        let ids: Arc<IdSource> = Arc::default();
        let mk = || {
            let mut h = Harness::new();
            h.core = SessionCore::with_ids(h.clock.now(), None, ids.clone());
            h
        };
        (mk(), mk())
    }

    #[test]
    fn txn_ids_of_two_sessions_never_collide() {
        let (mut s2, mut s3) = two_sessions();
        s2.user("BEGIN", Engine::Postgres, 0);
        s3.user("BEGIN", Engine::Postgres, 0);
        assert_ne!(s2.txn().id, s3.txn().id);
        s2.user("COMMIT", Engine::Postgres, 0);
        s2.user("BEGIN", Engine::Postgres, 0);
        assert_ne!(s2.txn().id, s3.txn().id);
    }

    #[test]
    fn a_token_of_s2_is_not_found_in_s3() {
        let ids: Arc<IdSource> = Arc::default();
        let s2 = Session::with(TxnPolicy::default(), Arc::new(ManualClock::new()), None, ids.clone(), None);
        let s3 = Session::with(TxnPolicy::default(), Arc::new(ManualClock::new()), None, ids, None);
        let state = GateState::idle(Epoch::FIRST);
        let token = s2.issue_token(7, Source::Typed, vec![], state);
        let again = ConfirmToken(token.0);
        assert_eq!(s3.take_token(token, 7, Source::Typed, state), None, "presented to S3: a new question");
        assert_eq!(s2.take_token(again, 7, Source::Typed, state), Some(vec![]), "still valid in S2");
    }

    #[test]
    fn a_loss_bumps_only_its_own_sessions_epoch() {
        let (mut s2, mut s3) = two_sessions();
        let e = s2.core.epoch();
        s2.apply(Input::LinkLost { in_flight: None, epoch: e });
        s2.apply(Input::ReconnectStarted);
        s2.apply(Input::Reconnected { latency: None });
        assert_eq!(s2.core.epoch(), Epoch(2));
        assert_eq!(s3.core.epoch(), Epoch::FIRST);
        assert_eq!(s3.core.link(), Link::Connected);
        // An expected epoch is checked against the run's own session.
        assert_eq!(s3.core.gate_state().epoch, Epoch::FIRST);
        assert_ne!(s2.core.gate_state().epoch, Epoch::FIRST);
        let _ = s3.tick();
    }

    #[test]
    fn committing_another_sessions_txn_is_gone() {
        let (mut s2, mut s3) = two_sessions();
        s2.user("BEGIN", Engine::Postgres, 0);
        let theirs = s2.txn().id;
        let out = s3.apply(Input::Commit { txn: theirs });
        assert!(out.contains(&Output::TxnGone), "{out:?}");
        assert!(s2.core.snapshot().txn.is_some(), "S2's transaction is untouched");
    }

    fn typed(out: Vec<Output>) -> Vec<SessionEvent> {
        out.into_iter()
            .filter_map(|o| match o {
                Output::Event(SessionEvent::State(_)) => None,
                Output::Event(e) => Some(e),
                _ => None,
            })
            .collect()
    }

    fn actions(out: Vec<Output>) -> Vec<Action> {
        out.into_iter().filter_map(|o| if let Output::Action(a) = o { Some(a) } else { None }).collect()
    }

    fn rolled_back(txn: TxnId, cause: RollbackCause, statements: usize, rows_changed: u64) -> SessionEvent {
        SessionEvent::TxnRolledBack { txn, cause, statements, rows_changed }
    }

    #[test]
    fn postgres_confirming_begin_writes_then_user_commit() {
        let mut h = Harness::new();
        let e = h.run("BEGIN", Engine::Postgres, Origin::Internal, true, 0);
        let id = h.txn().id;
        assert_eq!(e, [SessionEvent::TxnOpened(id)]);
        assert_eq!(h.txn().opened_by, TxnOrigin::Confirming);
        assert_eq!(h.txn().deadline, Some(h.clock.now() + LIMIT));
        // Reads change nothing but the clock; writes are recorded.
        h.advance(Duration::from_secs(10));
        assert!(h.user("SELECT 1", Engine::Postgres, 0).is_empty());
        assert!(h.user("UPDATE t SET v = 1", Engine::Postgres, 3).is_empty());
        assert!(h.user("DELETE FROM t WHERE id = 1", Engine::Postgres, 1).is_empty());
        let t = h.txn();
        assert_eq!(t.writes.to_vec(), ["UPDATE t SET v = 1", "DELETE FROM t WHERE id = 1"]);
        assert_eq!(t.rows_changed, 4);
        assert_eq!(t.last_activity, h.clock.now());
        assert_eq!(t.deadline, Some(h.clock.now() + LIMIT));
        // A failed statement keeps it open (and nothing is recorded).
        assert!(h.run("UPDATE nope SET v = 1", Engine::Postgres, Origin::User, false, 0).is_empty());
        assert_eq!(h.txn().writes.len(), 2);
        // DDL is transactional on PostgreSQL: recorded, and announced once
        // committed (other sessions cannot see it before).
        assert!(h.user("CREATE TABLE x (id int)", Engine::Postgres, 0).is_empty());
        assert_eq!(h.txn().writes.len(), 3);
        // The user's own COMMIT.
        assert_eq!(
            h.user("commit", Engine::Postgres, 0),
            [SessionEvent::TxnCommitted(id), SessionEvent::DdlExecuted { statement: "CREATE TABLE x (id int)".into() }]
        );
        assert!(h.core.snapshot().txn.is_none());
        // Outside a transaction it is announced at once.
        assert_eq!(
            h.user("DROP TABLE x", Engine::Postgres, 0),
            [SessionEvent::DdlExecuted { statement: "DROP TABLE x".into() }]
        );
    }

    #[test]
    fn the_server_says_a_block_committed() {
        // E15: a PL/SQL block wrote through EXECUTE IMMEDIATE, then a
        // COMMIT the parser cannot read (here, inside another block).
        let engine = Engine::Oracle;
        let mut h = Harness::new();
        let opened = h.checked("BEGIN EXECUTE IMMEDIATE 'UPDATE t SET a = 1'; END;", engine, true, 1, ServerTxn::Open { wrote: true });
        let t = h.txn();
        assert!(matches!(opened.as_slice(), [SessionEvent::TxnOpened(id)] if *id == t.id), "{opened:?}");
        assert_eq!((t.writes.len(), t.uncounted()), (1, false), "the block itself is counted");
        let e = h.checked("BEGIN COMMIT; END;", engine, true, 0, ServerTxn::None);
        assert!(matches!(e.as_slice(), [SessionEvent::TxnEndedUnseen(u)] if u.id == t.id), "never told as committed: {e:?}");
        assert!(h.core.snapshot().txn.is_none(), "the server's closed wins over 2 counted writes");
    }

    #[test]
    fn a_write_that_changed_nothing_keeps_the_begin_open() {
        // Issue #111: confirm commits sends BEGIN, then the UPDATE matches no
        // row. No transaction id is assigned, but the block is open: the
        // server says "open, not written", and the transaction stays.
        let engine = Engine::Postgres;
        let mut h = Harness::new();
        let e = h.checked_from(Origin::Internal, "BEGIN", engine, true, 0, ServerTxn::Open { wrote: false });
        let t = h.txn();
        assert_eq!(e, [SessionEvent::TxnOpened(t.id)]);
        assert_eq!(t.opened_by, TxnOrigin::Confirming);
        let e = h.checked("UPDATE t SET a = 1 WHERE 1 = 0", engine, true, 0, ServerTxn::Open { wrote: false });
        assert!(e.is_empty(), "nothing committed or withdrawn: {e:?}");
        let now = h.txn();
        assert_eq!(now.id, t.id, "the same transaction stays open");
        assert_eq!((now.writes.len(), now.rows_changed, now.uncounted()), (1, 0, false), "the write is counted");
        // Commit still ends it as usual.
        assert_eq!(h.checked("COMMIT", engine, true, 0, ServerTxn::None), [SessionEvent::TxnCommitted(t.id)]);
        assert!(h.core.snapshot().txn.is_none());
    }

    #[test]
    fn a_begin_with_only_reads_stays_open() {
        let engine = Engine::Postgres;
        let mut h = Harness::new();
        h.checked("BEGIN", engine, true, 0, ServerTxn::Open { wrote: false });
        let t = h.txn();
        assert!(h.checked("SELECT * FROM t", engine, true, 0, ServerTxn::Open { wrote: false }).is_empty());
        assert!(h.checked("SELECT 1", engine, true, 0, ServerTxn::Open { wrote: false }).is_empty());
        assert_eq!(h.txn().id, t.id);
        assert_eq!((h.txn().writes.len(), h.txn().uncounted()), (0, false));
    }

    #[test]
    fn a_procedure_that_ends_a_begun_transaction_leaves_it_unknown() {
        // MySQL: Jnana's START TRANSACTION, a counted write, then a
        // procedure that commits or rolls back inside: the server has no
        // transaction any more and doesn't say how it ended.
        let engine = Engine::MySql;
        let mut h = Harness::new();
        h.checked_from(Origin::Internal, "START TRANSACTION", engine, true, 0, ServerTxn::None);
        let t = h.txn();
        assert_eq!(t.opened_by, TxnOrigin::Confirming);
        h.checked("UPDATE t SET a = 1", engine, true, 1, ServerTxn::Open { wrote: true });
        let e = h.checked("CALL commit_all()", engine, true, 0, ServerTxn::None);
        assert!(matches!(e.as_slice(), [SessionEvent::TxnEndedUnseen(u)] if u.id == t.id), "{e:?}");
        assert!(h.core.snapshot().txn.is_none());
    }

    #[test]
    fn a_committing_statement_not_yet_confirmed_claims_nothing() {
        // Oracle, a DDL the server couldn't be asked about: the transaction
        // stays with its count until the server says it is gone.
        let engine = Engine::Oracle;
        let mut h = Harness::new();
        h.checked("INSERT INTO t VALUES (1)", engine, true, 1, ServerTxn::Open { wrote: true });
        let t = h.txn();
        let run = RunId(100);
        h.apply(Input::StatementStarted { run, commits: None });
        let e = typed(h.apply(Input::StatementFinished {
            run,
            statement: "CREATE TABLE x (a int)".into(),
            class: StatementClass::Ddl,
            step: TxnStep::Kept,
            origin: Origin::User,
            purpose: Purpose::Statement,
            ok: true,
            rows_changed: 0,
            server_rolled_back: false,
            server: None,
        }));
        assert!(e.is_empty(), "{e:?}");
        assert_eq!((h.txn().id, h.txn().writes.len()), (t.id, 1));
        let e = typed(h.apply(Input::CommittedBefore));
        assert_eq!(e.first(), Some(&SessionEvent::TxnCommitted(t.id)), "{e:?}");
    }

    #[test]
    fn a_session_lost_while_a_commit_is_in_doubt_is_unknown() {
        let engine = Engine::Oracle;
        let mut h = Harness::new();
        h.checked("INSERT INTO t VALUES (1)", engine, true, 1, ServerTxn::Open { wrote: true });
        let t = h.txn();
        h.apply(Input::InDoubt { statement: Some("CREATE TABLE x (a int)".into()) });
        let epoch = h.core.epoch();
        let e = typed(h.apply(Input::LinkLost { in_flight: None, epoch }));
        assert!(matches!(&e[0], SessionEvent::TxnOutcomeUnknown { txn, .. } if txn.id == t.id), "{e:?}");
        assert!(!e.iter().any(|e| matches!(e, SessionEvent::TxnRolledBack { .. })), "{e:?}");

        // Settled as still open: a later loss is an ordinary one.
        let mut h = Harness::new();
        h.checked("INSERT INTO t VALUES (1)", engine, true, 1, ServerTxn::Open { wrote: true });
        h.apply(Input::InDoubt { statement: Some("CREATE TABLE x (a int)".into()) });
        h.apply(Input::InDoubt { statement: None });
        let epoch = h.core.epoch();
        let e = typed(h.apply(Input::LinkLost { in_flight: None, epoch }));
        assert!(matches!(&e[0], SessionEvent::TxnRolledBack { .. }), "{e:?}");
    }

    #[test]
    fn set_password_and_set_default_role_commit_the_open_transaction() {
        let engine = Engine::MySql;
        for sql in ["SET PASSWORD = 'x'", "SET PASSWORD FOR u = 'x'", "SET DEFAULT ROLE r TO u", "SET DEFAULT ROLE NONE"] {
            assert_eq!(TxnStep::of(sql, engine), TxnStep::Commits, "{sql}");
            assert_eq!(crate::safety::classify(sql, engine), StatementClass::Write, "{sql}: no session setting");
            let mut h = Harness::new();
            h.checked("START TRANSACTION", engine, true, 0, ServerTxn::None);
            let t = h.txn();
            h.checked("INSERT INTO t VALUES (1)", engine, true, 1, ServerTxn::Open { wrote: true });
            let e = h.checked(sql, engine, true, 0, ServerTxn::None);
            assert_eq!(e, [SessionEvent::TxnCommitted(t.id)], "{sql}");
        }
    }

    #[test]
    fn a_prepared_transaction_is_told_as_prepared() {
        let engine = Engine::Postgres;
        let mut h = Harness::new();
        h.checked("BEGIN", engine, true, 0, ServerTxn::Open { wrote: false });
        let t = h.txn();
        h.checked("UPDATE t SET a = 1", engine, true, 1, ServerTxn::Open { wrote: true });
        let e = h.checked("PREPARE TRANSACTION 'g1'", engine, true, 0, ServerTxn::None);
        assert!(matches!(e.as_slice(), [SessionEvent::TxnPrepared(u)] if u.id == t.id), "never committed, rolled back or unknown: {e:?}");
        assert!(h.core.snapshot().txn.is_none());
    }

    #[test]
    fn a_failed_statement_aborts_a_postgres_block() {
        let engine = Engine::Postgres;
        let mut h = Harness::new();
        h.checked("BEGIN", engine, true, 0, ServerTxn::Open { wrote: false });
        let t = h.txn();
        h.checked("UPDATE t SET a = 1", engine, true, 1, ServerTxn::Open { wrote: true });
        assert!(!h.txn().aborted());
        // The error, then the check refused with 25P02: aborted.
        assert!(h.checked("SELECT 1 / 0", engine, false, 0, ServerTxn::Aborted).is_empty());
        let now = h.txn();
        assert_eq!(now.id, t.id, "still the same transaction");
        assert!(now.aborted() && now.writes.aborted());
        assert_eq!(now.writes.len(), 1, "the counted write stays");
        // Another statement in it fails as well, and it stays aborted.
        h.checked("SELECT 1", engine, false, 0, ServerTxn::Aborted);
        assert!(h.txn().aborted());
        // COMMIT there is the server's ROLLBACK.
        assert_eq!(
            h.checked("COMMIT", engine, true, 0, ServerTxn::None),
            [SessionEvent::TxnRolledBack { txn: t.id, cause: RollbackCause::Server, statements: 1, rows_changed: 1 }]
        );
        assert!(h.core.snapshot().txn.is_none());
        // The next transaction starts clean.
        h.checked("BEGIN", engine, true, 0, ServerTxn::Open { wrote: false });
        assert!(!h.txn().aborted());
    }

    #[test]
    fn rollback_to_a_savepoint_ends_the_abort() {
        let engine = Engine::Postgres;
        let mut h = Harness::new();
        h.checked("BEGIN", engine, true, 0, ServerTxn::Open { wrote: false });
        h.checked("SAVEPOINT s", engine, true, 0, ServerTxn::Open { wrote: false });
        h.checked("INSERT INTO t VALUES (1)", engine, false, 0, ServerTxn::Aborted);
        assert!(h.txn().aborted());
        h.checked("ROLLBACK TO SAVEPOINT s", engine, true, 0, ServerTxn::Open { wrote: false });
        assert!(!h.txn().aborted());
        // And an open answer alone clears it too.
        h.checked("SELECT nope", engine, false, 0, ServerTxn::Aborted);
        assert!(h.txn().aborted());
        h.checked("SELECT 1", engine, true, 0, ServerTxn::Open { wrote: false });
        assert!(!h.txn().aborted());
        // ROLLBACK ends an aborted one as the user's rollback.
        h.checked("SELECT nope", engine, false, 0, ServerTxn::Aborted);
        let t = h.txn();
        assert!(matches!(
            h.checked("ROLLBACK", engine, true, 0, ServerTxn::None).as_slice(),
            [SessionEvent::TxnRolledBack { txn, cause: RollbackCause::User, .. }] if *txn == t.id
        ));
    }

    #[test]
    fn a_rollback_with_no_transaction_open_ends_nothing() {
        // Finding 2: ROLLBACK after the user committed. No event: a caller
        // must not report "rolled_back" for it.
        for engine in Engine::ALL {
            let mut h = Harness::new();
            assert!(h.checked("ROLLBACK", engine, true, 0, ServerTxn::None).is_empty(), "{engine:?}");
            assert!(h.core.snapshot().txn.is_none());
        }
    }

    #[test]
    fn the_server_says_a_read_wrote() {
        let engine = Engine::Postgres;
        let mut h = Harness::new();
        // A function behind a SELECT wrote: open, writes not counted.
        let e = h.checked("SELECT log_visit()", engine, true, 0, ServerTxn::Open { wrote: true });
        let t = h.txn();
        assert_eq!(e, [SessionEvent::TxnOpened(t.id)]);
        assert_eq!(t.opened_by, TxnOrigin::Implicit);
        assert!(t.uncounted() && t.writes.is_empty());
        // A counted write after it keeps "not counted".
        h.checked("UPDATE t SET a = 1", engine, true, 1, ServerTxn::Open { wrote: true });
        assert!(h.txn().uncounted() && h.txn().writes.len() == 1);
        // COMMIT ends it as usual; the next transaction starts counted.
        assert_eq!(h.checked("COMMIT", engine, true, 0, ServerTxn::None), [SessionEvent::TxnCommitted(t.id)]);
        h.checked("BEGIN", engine, true, 0, ServerTxn::None);
        assert!(!h.txn().uncounted(), "a BEGIN with no write yet stays open, counted");
        // Uncounted, then the server says closed: the counts clear.
        let t = h.txn();
        h.checked("SELECT log_visit()", engine, true, 0, ServerTxn::Open { wrote: true });
        assert!(h.txn().uncounted());
        let e = h.checked("CALL commit_all()", engine, true, 0, ServerTxn::None);
        assert!(matches!(e.as_slice(), [SessionEvent::TxnEndedUnseen(u)] if u.id == t.id), "{e:?}");
    }

    #[test]
    fn a_read_only_block_opens_nothing() {
        let engine = Engine::Oracle;
        let mut h = Harness::new();
        // Counted as a write (not provably read-only), but the server has no
        // transaction: the opening is withdrawn, no event at all.
        let e = h.checked("BEGIN DBMS_OUTPUT.PUT_LINE('x'); END;", engine, true, 1, ServerTxn::None);
        assert!(e.is_empty(), "{e:?}");
        assert!(h.core.snapshot().txn.is_none());
    }

    #[test]
    fn the_server_without_writes_leaves_the_counts() {
        let engine = Engine::MySql;
        let mut h = Harness::new();
        // The server says one is open after a statement whose words opened
        // none (`SET @x = f()`): it is open, nothing counted.
        h.checked("SET @x = f()", engine, true, 0, ServerTxn::Open { wrote: false });
        let t = h.txn();
        assert_eq!((t.opened_by, t.writes.len(), t.uncounted()), (TxnOrigin::Implicit, 0, false));
        h.checked("ROLLBACK", engine, true, 0, ServerTxn::None);
        assert!(h.core.snapshot().txn.is_none());
        h.checked("START TRANSACTION", engine, true, 0, ServerTxn::None);
        h.checked("DELETE FROM t WHERE 1 = 0", engine, true, 0, ServerTxn::Open { wrote: false });
        assert_eq!((h.txn().writes.len(), h.txn().uncounted()), (1, false), "as counted");
    }

    #[test]
    fn writes_nobody_can_count_are_marked_on_the_open_transaction() {
        let engine = Engine::MySql;
        let mut h = Harness::new();
        // Nothing open: nothing to mark, nothing opens.
        h.apply(Input::WritesUncounted);
        assert!(h.core.snapshot().txn.is_none());
        h.checked("START TRANSACTION", engine, true, 0, ServerTxn::None);
        h.checked("CALL p()", engine, true, 0, ServerTxn::Open { wrote: false });
        h.apply(Input::WritesUncounted);
        assert_eq!((h.txn().writes.len(), h.txn().rows_changed, h.txn().uncounted()), (1, 0, true));
    }

    #[test]
    fn a_failed_statement_that_wrote_opens_uncounted() {
        let engine = Engine::Postgres;
        let mut h = Harness::new();
        h.checked("BEGIN", engine, true, 0, ServerTxn::None);
        let t = h.txn();
        h.checked("SELECT f_that_writes_then_fails()", engine, false, 0, ServerTxn::Open { wrote: true });
        assert_eq!(h.txn().id, t.id);
        assert!(h.txn().uncounted());
    }

    /// Oracle's grid edit: `SAVEPOINT` before the first write answers with a
    /// transaction id already. Nothing of it is a write nobody counted, and
    /// rolling back to it counts none; the same where the mark was set before
    /// any transaction was counted.
    #[test]
    fn a_savepoint_before_the_first_write_counts_nothing() {
        let engine = Engine::Oracle;
        let wrote = ServerTxn::Open { wrote: true };
        let mut h = Harness::new();
        for opened in [true, false] {
            if opened {
                h.apply(Input::BeginImplicit);
            }
            h.checked("SAVEPOINT a", engine, true, 0, wrote);
            h.checked("UPDATE t SET a = 1", engine, true, 1, wrote);
            let t = h.txn();
            assert_eq!((t.writes.len(), t.uncounted()), (1, false), "{opened}");
            h.checked("ROLLBACK TO SAVEPOINT a", engine, true, 0, wrote);
            let t = h.txn();
            assert_eq!((t.writes.len(), t.uncounted()), (0, false), "{opened}");
            h.checked("ROLLBACK", engine, true, 0, ServerTxn::None);
        }
    }

    #[test]
    fn a_write_after_a_rewind_to_nothing_is_not_known_to_be_none() {
        let engine = Engine::Postgres;
        let mut h = Harness::new();
        h.checked("BEGIN", engine, true, 0, ServerTxn::None);
        h.checked("SAVEPOINT sp_user", engine, true, 0, ServerTxn::None);
        h.checked("INSERT INTO t VALUES (1)", engine, true, 1, ServerTxn::Open { wrote: true });
        h.checked("ROLLBACK TO SAVEPOINT sp_user", engine, true, 0, ServerTxn::Open { wrote: true });
        h.checked("RELEASE SAVEPOINT sp_user", engine, true, 0, ServerTxn::Open { wrote: true });
        let t = h.txn();
        assert_eq!((t.writes.len(), t.uncounted()), (0, false), "the savepoint statements write nothing");
        // The server's id is the undone write's too, so it can't say that
        // this wrote nothing.
        h.checked("SELECT f()", engine, true, 0, ServerTxn::Open { wrote: true });
        let t = h.txn();
        assert_eq!((t.writes.len(), t.uncounted()), (0, true));
    }

    #[test]
    fn server_answers_are_read_per_engine() {
        assert_eq!(ServerTxn::read(Engine::Postgres, None), ServerTxn::None);
        assert_eq!(ServerTxn::read(Engine::Postgres, Some("7421")), ServerTxn::Open { wrote: true });
        assert_eq!(ServerTxn::read(Engine::Postgres, Some("wrote")), ServerTxn::Open { wrote: true });
        assert_eq!(ServerTxn::read(Engine::Postgres, Some("open")), ServerTxn::Open { wrote: false });
        assert_eq!(ServerTxn::read(Engine::Oracle, Some("10.3.4521")), ServerTxn::Open { wrote: true });
        assert_eq!(ServerTxn::read(Engine::Oracle, None), ServerTxn::None);
        assert_eq!(ServerTxn::read(Engine::MySql, None), ServerTxn::None);
        // MariaDB's @@in_transaction.
        assert_eq!(ServerTxn::read(Engine::MySql, Some("0")), ServerTxn::None);
        assert_eq!(ServerTxn::read(Engine::MySql, Some("1")), ServerTxn::Open { wrote: false });
        for engine in [Engine::Postgres, Engine::Oracle] {
            assert!(ServerTxn::query(engine, "").is_some_and(|q| q.starts_with("SELECT")));
        }
        // No probe may need a privilege the user's statement didn't: MariaDB
        // reads a session variable; MySQL is not asked.
        assert_eq!(ServerTxn::query(Engine::MySql, "11.4.4-MariaDB-ubu2404"), Some("SELECT @@in_transaction"));
        assert_eq!(ServerTxn::query(Engine::MySql, "8.0.36"), None);
        for engine in Engine::ALL {
            let q = ServerTxn::query(engine, "11.4.4-MariaDB").unwrap_or_default().to_ascii_lowercase();
            assert!(!q.contains("information_schema") && !q.contains("innodb_trx") && !q.contains("performance_schema"), "{q}");
        }
        let read = |sql: &str| (crate::safety::classify(sql, Engine::Postgres), TxnStep::of(sql, Engine::Postgres));
        let (c, s) = read("SELECT * FROM t");
        assert!(!ServerTxn::worth_asking(c, s, Purpose::Statement, false), "a plain read outside a transaction");
        assert!(ServerTxn::worth_asking(c, s, Purpose::Statement, true), "a read inside one");
        let (c, s) = read("UPDATE t SET a = 1");
        assert!(ServerTxn::worth_asking(c, s, Purpose::Statement, false));
        let (c, s) = read("COMMIT");
        assert!(ServerTxn::worth_asking(c, s, Purpose::Statement, true));
        assert!(!ServerTxn::worth_asking(c, s, Purpose::Guard, true), "never Jnana's own guard");
    }

    #[test]
    fn rollback_to_savepoint_rewinds_the_counts() {
        for engine in Engine::ALL {
            let mut h = Harness::new();
            if engine != Engine::Oracle {
                h.user("BEGIN", engine, 0);
            }
            h.user("INSERT INTO t VALUES (1)", engine, 1);
            let t = h.txn();
            let a = t.writes.clone();
            assert_eq!((t.writes.len(), t.rows_changed), (1, 1), "{engine:?}");
            // Savepoint, writes, back to it, release.
            h.user("SAVEPOINT jnana_sp", engine, 0);
            h.run("UPDATE t SET a = 2", engine, Origin::Internal, true, 5);
            h.user("DELETE FROM t", engine, 3);
            let during = h.txn();
            assert_eq!((during.writes.len(), during.rows_changed), (3, 9), "{engine:?}");
            h.user("ROLLBACK TO SAVEPOINT jnana_sp", engine, 0);
            let after = h.txn();
            assert_eq!(after.id, t.id, "{engine:?}: still the same transaction");
            assert_eq!((after.writes.len(), after.rows_changed), (1, 1), "{engine:?}");
            assert_eq!(after.writes.to_vec(), ["INSERT INTO t VALUES (1)"], "{engine:?}");
            // Snapshots taken before keep what they saw.
            assert_eq!(during.writes.to_vec().len(), 3, "{engine:?}");
            assert_eq!(a.to_vec().len(), 1);
            if engine != Engine::Oracle {
                h.user("RELEASE SAVEPOINT jnana_sp", engine, 0);
            }
            // A write after the rollback counts, and old snapshots still read.
            h.user("INSERT INTO t VALUES (2)", engine, 1);
            assert_eq!((h.txn().writes.len(), h.txn().rows_changed), (2, 2), "{engine:?}");
            assert_eq!(during.writes.to_vec()[2], "DELETE FROM t");
            // Released: rolling back to it again changes nothing (the
            // server refuses it; a successful one has no mark to go to).
            if engine != Engine::Oracle {
                h.user("ROLLBACK TO SAVEPOINT jnana_sp", engine, 0);
                assert_eq!(h.txn().writes.len(), 2, "{engine:?}");
            }
        }
    }

    #[test]
    fn savepoints_stack_and_the_latest_name_wins() {
        let engine = Engine::Postgres;
        let mut h = Harness::new();
        h.user("BEGIN", engine, 0);
        h.user("SAVEPOINT a", engine, 0);
        h.user("INSERT INTO t VALUES (1)", engine, 1); // 1 write
        h.user("SAVEPOINT b", engine, 0);
        h.user("INSERT INTO t VALUES (2)", engine, 2); // 2 writes
        h.user("savepoint A", engine, 0); // a later a
        h.user("INSERT INTO t VALUES (3)", engine, 4); // 3 writes
        h.user("ROLLBACK WORK TO a", engine, 0);
        assert_eq!((h.txn().writes.len(), h.txn().rows_changed), (2, 3), "to the later a");
        h.user("INSERT INTO t VALUES (4)", engine, 8);
        h.user("ROLLBACK TO SAVEPOINT b", engine, 0);
        assert_eq!((h.txn().writes.len(), h.txn().rows_changed), (1, 1), "to b; the later a went with it");
        // b stays after a rollback to it.
        h.user("UPDATE t SET a = 0", engine, 1);
        h.user("ROLLBACK TO b", engine, 0);
        assert_eq!(h.txn().writes.len(), 1);
        // Releasing b keeps the counts; a is still there.
        h.user("UPDATE t SET a = 0", engine, 1);
        h.user("RELEASE b", engine, 0);
        assert_eq!(h.txn().writes.len(), 2);
        h.user("ROLLBACK TO SAVEPOINT a", engine, 0);
        assert_eq!((h.txn().writes.len(), h.txn().rows_changed), (0, 0));
        // A failed rollback-to changes nothing.
        h.user("INSERT INTO t VALUES (5)", engine, 1);
        h.run("ROLLBACK TO SAVEPOINT a", engine, Origin::User, false, 0);
        assert_eq!(h.txn().writes.len(), 1);
        // COMMIT clears the marks: the next transaction does not see them.
        h.user("COMMIT", engine, 0);
        h.user("BEGIN", engine, 0);
        h.user("INSERT INTO t VALUES (6)", engine, 1);
        h.user("ROLLBACK TO SAVEPOINT a", engine, 0);
        assert_eq!(h.txn().writes.len(), 1, "a belonged to the committed transaction");
    }

    #[test]
    fn transactional_ddl_under_a_savepoint_is_not_announced() {
        let engine = Engine::Postgres;
        let mut h = Harness::new();
        h.user("BEGIN", engine, 0);
        h.user("CREATE TABLE kept (id int)", engine, 0);
        h.user("SAVEPOINT jnana_sp", engine, 0);
        h.user("CREATE TABLE undone (id int)", engine, 0);
        h.user("ROLLBACK TO SAVEPOINT jnana_sp", engine, 0);
        h.user("RELEASE SAVEPOINT jnana_sp", engine, 0);
        let e = h.user("COMMIT", engine, 0);
        let ddl: Vec<_> = e.iter().filter_map(|e| match e {
            SessionEvent::DdlExecuted { statement } => Some(statement.as_str()),
            _ => None,
        }).collect();
        assert_eq!(ddl, ["CREATE TABLE kept (id int)"]);
    }

    #[test]
    fn savepoint_statements_are_read() {
        use SavepointOp::*;
        assert_eq!(SavepointOp::of("SAVEPOINT jnana_sp"), Some(Set("JNANA_SP".into())));
        assert_eq!(SavepointOp::of("rollback to savepoint jnana_sp"), Some(RollbackTo("JNANA_SP".into())));
        assert_eq!(SavepointOp::of("ROLLBACK WORK TO x"), Some(RollbackTo("X".into())));
        assert_eq!(SavepointOp::of("ROLLBACK TRANSACTION TO SAVEPOINT x"), Some(RollbackTo("X".into())));
        assert_eq!(SavepointOp::of("RELEASE SAVEPOINT x"), Some(Release("X".into())));
        assert_eq!(SavepointOp::of("RELEASE x"), Some(Release("X".into())));
        assert_eq!(SavepointOp::of("ROLLBACK"), None);
        assert_eq!(SavepointOp::of("ROLLBACK WORK"), None);
        assert_eq!(SavepointOp::of("COMMIT"), None);
        assert_eq!(TxnStep::of("ROLLBACK WORK TO SAVEPOINT x", Engine::Postgres), TxnStep::None);
        assert_eq!(TxnStep::of("ROLLBACK TRANSACTION TO x", Engine::MySql), TxnStep::None);
        assert_eq!(TxnStep::of("ROLLBACK WORK TO x", Engine::Oracle), TxnStep::None);
        assert_eq!(TxnStep::of("ROLLBACK WORK", Engine::Oracle), TxnStep::RollsBack);
    }

    #[test]
    fn users_begin_and_rollback() {
        for engine in [Engine::Postgres, Engine::MySql] {
            let mut h = Harness::new();
            h.user("START TRANSACTION", engine, 0);
            let t = h.txn();
            assert_eq!(t.opened_by, TxnOrigin::User);
            h.user("INSERT INTO t VALUES (1)", engine, 1);
            assert_eq!(h.user("ROLLBACK", engine, 0), [rolled_back(t.id, RollbackCause::User, 1, 1)]);
            // A savepoint rollback keeps it.
            h.user("BEGIN", engine, 0);
            h.user("ROLLBACK TO SAVEPOINT a", engine, 0);
            assert!(h.core.snapshot().txn.is_some());
            // A second BEGIN: PostgreSQL keeps it; MySQL commits it and
            // opens another.
            let id = h.txn().id;
            let e = h.user("BEGIN", engine, 0);
            if engine == Engine::Postgres {
                assert!(e.is_empty());
                assert_eq!(h.txn().id, id);
            } else {
                let next = h.txn().id;
                assert_ne!(next, id);
                assert_eq!(e, [SessionEvent::TxnCommitted(id), SessionEvent::TxnOpened(next)]);
                assert_eq!(h.txn().opened_by, TxnOrigin::User);
            }
        }
    }

    #[test]
    fn mysql_start_transaction_commits_the_open_one() {
        let mut h = Harness::new();
        h.user("START TRANSACTION", Engine::MySql, 0);
        let a = h.txn().id;
        h.user("UPDATE t SET v = 1", Engine::MySql, 1);
        let e = h.user("START TRANSACTION", Engine::MySql, 0);
        let b = h.txn().id;
        assert_eq!(e, [SessionEvent::TxnCommitted(a), SessionEvent::TxnOpened(b)]);
        assert!(h.txn().writes.is_empty(), "A's write went with A");
        // Commit / Roll back of A is refused: it no longer exists.
        assert_eq!(h.apply(Input::Rollback { txn: a, cause: RollbackCause::User }), [Output::TxnGone]);
    }

    #[test]
    fn and_chain_ends_and_opens_the_next() {
        for engine in [Engine::Postgres, Engine::MySql] {
            let mut h = Harness::new();
            h.user("BEGIN", engine, 0);
            let a = h.txn().id;
            h.user("INSERT INTO t VALUES (1)", engine, 1);
            let e = h.user("COMMIT AND CHAIN", engine, 0);
            let b = h.txn().id;
            assert_eq!(e, [SessionEvent::TxnCommitted(a), SessionEvent::TxnOpened(b)]);
            assert_eq!(h.txn().deadline, Some(h.clock.now() + LIMIT));
            h.user("INSERT INTO t VALUES (2)", engine, 1);
            let e = h.user("rollback work and chain", engine, 0);
            let c = h.txn().id;
            assert_eq!(e, [rolled_back(b, RollbackCause::User, 1, 1), SessionEvent::TxnOpened(c)]);
            // NO CHAIN leaves none.
            assert_eq!(h.user("COMMIT AND NO CHAIN", engine, 0), [SessionEvent::TxnCommitted(c)]);
            assert!(h.core.snapshot().txn.is_none());
            // PostgreSQL's other spellings chain too.
            if engine == Engine::Postgres {
                h.user("BEGIN", engine, 0);
                let d = h.txn().id;
                let e = h.user("END AND CHAIN", engine, 0);
                let f = h.txn().id;
                assert_eq!(e, [SessionEvent::TxnCommitted(d), SessionEvent::TxnOpened(f)]);
                let e = h.user("ABORT AND CHAIN", engine, 0);
                assert_eq!(e, [rolled_back(f, RollbackCause::User, 0, 0), SessionEvent::TxnOpened(h.txn().id)]);
            }
        }
    }

    #[test]
    fn mysql_ddl_commits_implicitly() {
        let mut h = Harness::new();
        h.run("BEGIN", Engine::MySql, Origin::Internal, true, 0);
        let id = h.txn().id;
        h.user("UPDATE t SET v = 2", Engine::MySql, 2);
        let e = h.user("ALTER TABLE t ADD COLUMN w int", Engine::MySql, 0);
        assert_eq!(
            e,
            [SessionEvent::TxnCommitted(id), SessionEvent::DdlExecuted { statement: "ALTER TABLE t ADD COLUMN w int".into() }]
        );
        assert!(h.core.snapshot().txn.is_none());
        // Writes outside a transaction autocommit: nothing opens.
        assert!(h.user("UPDATE t SET v = 3", Engine::MySql, 2).is_empty());
        assert!(h.core.snapshot().txn.is_none());
    }

    #[test]
    fn oracle_dml_opens_and_ddl_commits() {
        let mut h = Harness::new();
        // Reads never open one.
        assert!(h.user("SELECT 1 FROM dual", Engine::Oracle, 0).is_empty());
        let e = h.user("UPDATE customers SET balance = 0 WHERE id = 1", Engine::Oracle, 1);
        let t = h.txn();
        assert_eq!(e, [SessionEvent::TxnOpened(t.id)]);
        assert_eq!(t.opened_by, TxnOrigin::Implicit);
        assert_eq!((t.writes.len(), t.rows_changed), (1, 1));
        // More DML stays in it.
        assert!(h.user("DELETE FROM orders WHERE id = 9", Engine::Oracle, 2).is_empty());
        assert_eq!((h.txn().writes.len(), h.txn().rows_changed), (2, 3));
        let e = h.user("CREATE TABLE x (id NUMBER)", Engine::Oracle, 0);
        assert_eq!(e[0], SessionEvent::TxnCommitted(t.id));
        assert!(matches!(&e[1], SessionEvent::DdlExecuted { .. }));
        // Next DML opens a new one, with a new id.
        h.user("INSERT INTO x VALUES (1)", Engine::Oracle, 1);
        let next = h.txn();
        assert!(next.id > t.id);
        let e = h.user("ROLLBACK", Engine::Oracle, 0);
        assert_eq!(e, [rolled_back(next.id, RollbackCause::User, 1, 1)]);
    }

    #[test]
    fn internal_ddl_is_not_announced() {
        let mut h = Harness::new();
        assert!(h.run("CREATE TABLE x (id int)", Engine::Postgres, Origin::Internal, true, 0).is_empty());
        // Failed DDL neither.
        assert!(h.run("DROP TABLE nope", Engine::Postgres, Origin::User, false, 0).is_empty());
    }

    #[test]
    fn auto_rollback_at_the_deadline_exactly_once() {
        // No keep-alive: an idle tick would ask for a ping instead.
        let mut h = Harness::with(TxnPolicy { auto_rollback: Some(LIMIT), keep_alive: None, ..TxnPolicy::default() });
        h.run("BEGIN", Engine::Postgres, Origin::Internal, true, 0);
        h.user("UPDATE t SET v = 1", Engine::Postgres, 2);
        let id = h.txn().id;
        h.advance(LIMIT - Duration::from_secs(1));
        assert!(h.tick().is_empty());
        // Activity restarts the clock.
        h.user("SELECT 1", Engine::Postgres, 0);
        h.advance(LIMIT - Duration::from_secs(1));
        assert!(h.tick().is_empty());
        h.advance(Duration::from_secs(1));
        assert_eq!(h.tick(), [Action::Rollback { txn: id, cause: RollbackCause::Timeout }]);
        // Asked once: later ticks wait for it, and so does the user's commit.
        h.advance(Duration::from_secs(5));
        assert!(h.tick().is_empty());
        assert_eq!(h.apply(Input::Commit { txn: id }), [Output::TxnGone]);
        let e = h.run_for(
            "ROLLBACK",
            Engine::Postgres,
            Origin::Internal,
            Purpose::End { txn: id, end: TxnEnd::Rollback(RollbackCause::Timeout) },
            true,
            0,
        );
        assert_eq!(e, [rolled_back(id, RollbackCause::Timeout, 1, 2)]);
        assert!(h.core.snapshot().txn.is_none());
        h.advance(LIMIT * 2);
        assert!(h.tick().is_empty());
    }

    /// Oracle's edits: the transaction is open before any statement, so every
    /// statement can be checked against its id; the first write joins it.
    #[test]
    fn an_implicit_begin_opens_a_transaction_the_first_write_joins() {
        let mut h = Harness::new();
        h.apply(Input::BeginImplicit);
        let id = h.txn().id;
        h.user("UPDATE t SET v = 1", Engine::Oracle, 1);
        assert_eq!((h.txn().id, h.txn().writes.len()), (id, 1));
        h.apply(Input::BeginImplicit);
        assert_eq!(h.txn().id, id, "one at a time");
    }

    #[test]
    fn keeping_it_open_restarts_the_countdown_only_while_there_is_one_to_keep() {
        let mut h = Harness::with(TxnPolicy { auto_rollback: Some(LIMIT), keep_alive: None, ..TxnPolicy::default() });
        h.user("BEGIN", Engine::Postgres, 0);
        let id = h.txn().id;
        h.advance(LIMIT - Duration::from_secs(1));
        let out = h.apply(Input::KeepOpen { txn: id });
        assert!(matches!(&out[..], [Output::Event(SessionEvent::State(_))]), "only the new deadline is published: {out:?}");
        assert_eq!(h.txn().deadline, Some(h.clock.now() + LIMIT), "the whole time again, never added up");
        h.advance(LIMIT - Duration::from_secs(1));
        assert!(h.tick().is_empty());
        // A rollback is on its way.
        h.advance(Duration::from_secs(1));
        assert_eq!(h.tick(), [Action::Rollback { txn: id, cause: RollbackCause::Timeout }]);
        let deadline = h.txn().deadline;
        assert_eq!(h.apply(Input::KeepOpen { txn: id }), [Output::TxnGone]);
        assert_eq!(h.txn().deadline, deadline);
        // It ended.
        let end = Purpose::End { txn: id, end: TxnEnd::Rollback(RollbackCause::Timeout) };
        h.run_for("ROLLBACK", Engine::Postgres, Origin::Internal, end, true, 0);
        assert_eq!(h.apply(Input::KeepOpen { txn: id }), [Output::TxnGone]);
        // A failed statement aborted it: only Roll back is left.
        h.user("BEGIN", Engine::Postgres, 0);
        let failed = h.txn().id;
        h.checked("SELECT 1/0", Engine::Postgres, false, 0, ServerTxn::Aborted);
        assert_eq!(h.apply(Input::KeepOpen { txn: failed }), [Output::TxnGone]);
    }

    /// The computer asleep: `now` stands, the clock that counts sleep goes on.
    #[test]
    fn time_asleep_counts_against_the_deadline() {
        let mut h = Harness::with(TxnPolicy { auto_rollback: Some(LIMIT), keep_alive: None, ..TxnPolicy::default() });
        h.user("BEGIN", Engine::Postgres, 0);
        let id = h.txn().id;
        let nap = Duration::from_secs(100);
        h.clock.sleep(nap);
        assert!(h.tick().is_empty());
        assert_eq!(h.txn().remaining(h.clock.now()), Some(LIMIT - nap));
        // Awake again, nothing more is taken off.
        h.advance(Duration::from_secs(1));
        assert!(h.tick().is_empty());
        assert_eq!(h.txn().remaining(h.clock.now()), Some(LIMIT - nap - Duration::from_secs(1)));
        // A lid closed for an hour: it is over, and Keep open comes too late.
        h.clock.sleep(LIMIT * 12);
        assert!(h.apply(Input::KeepOpen { txn: id }).contains(&Output::TxnGone));
        assert_eq!(h.tick(), [Action::Rollback { txn: id, cause: RollbackCause::Timeout }]);
    }

    #[test]
    fn failed_auto_rollback_is_retried_one_period_later() {
        let mut h = Harness::new();
        h.user("BEGIN", Engine::Postgres, 0);
        let id = h.txn().id;
        h.advance(LIMIT);
        assert_eq!(h.tick(), [Action::Rollback { txn: id, cause: RollbackCause::Timeout }]);
        let end = Purpose::End { txn: id, end: TxnEnd::Rollback(RollbackCause::Timeout) };
        assert!(h.run_for("ROLLBACK", Engine::Postgres, Origin::Internal, end, false, 0).is_empty());
        assert_eq!(h.txn().id, id);
        assert!(h.tick().is_empty(), "not again at once");
        h.advance(LIMIT);
        assert_eq!(h.tick(), [Action::Rollback { txn: id, cause: RollbackCause::Timeout }]);
    }

    #[test]
    fn no_auto_rollback_while_running_lost_or_without_a_limit() {
        let mut h = Harness::new();
        h.user("BEGIN", Engine::Postgres, 0);
        h.advance(LIMIT);
        h.apply(Input::StatementStarted { run: RunId(99), commits: None });
        assert!(h.tick().is_empty(), "a statement is running");
        let mut h = Harness::with(TxnPolicy { auto_rollback: None, keep_alive: None, ..TxnPolicy::default() });
        h.user("BEGIN", Engine::Postgres, 0);
        assert_eq!(h.txn().deadline, None);
        h.advance(LIMIT * 100);
        assert!(h.tick().is_empty());
    }

    #[test]
    fn stale_txn_ids_are_refused() {
        let mut h = Harness::new();
        // Nothing open.
        assert_eq!(h.apply(Input::Commit { txn: TxnId(1) }), [Output::TxnGone]);
        h.user("BEGIN", Engine::MySql, 0);
        let first = h.txn().id;
        h.user("COMMIT", Engine::MySql, 0);
        h.user("BEGIN", Engine::MySql, 0);
        let second = h.txn().id;
        assert_ne!(first, second, "ids are never reused");
        // The one on screen ended, and the next write opened another.
        assert_eq!(h.apply(Input::Commit { txn: first }), [Output::TxnGone]);
        assert_eq!(h.apply(Input::Rollback { txn: first, cause: RollbackCause::User }), [Output::TxnGone]);
        assert_eq!(h.txn().id, second);
        // The open one is accepted once.
        assert_eq!(h.apply(Input::Commit { txn: second }), [Output::Action(Action::Commit { txn: second })]);
        assert_eq!(h.apply(Input::Rollback { txn: second, cause: RollbackCause::User }), [Output::TxnGone]);
        let e = h.run_for("COMMIT", Engine::MySql, Origin::User, Purpose::End { txn: second, end: TxnEnd::Commit }, true, 0);
        assert_eq!(e, [SessionEvent::TxnCommitted(second)]);
        assert_eq!(h.apply(Input::Commit { txn: second }), [Output::TxnGone]);
    }

    #[test]
    fn a_failed_commit_leaves_it_open_for_another_try() {
        let mut h = Harness::new();
        h.user("BEGIN", Engine::Postgres, 0);
        let id = h.txn().id;
        assert_eq!(actions(h.apply(Input::Commit { txn: id })), [Action::Commit { txn: id }]);
        let end = Purpose::End { txn: id, end: TxnEnd::Commit };
        assert!(h.run_for("COMMIT", Engine::Postgres, Origin::User, end, false, 0).is_empty());
        assert_eq!(actions(h.apply(Input::Commit { txn: id })), [Action::Commit { txn: id }]);
    }

    #[test]
    fn a_commit_the_server_rolled_back_ends_it() {
        // A deferred constraint fails at COMMIT: PostgreSQL ends the transaction.
        let mut h = Harness::new();
        h.run("BEGIN", Engine::Postgres, Origin::Internal, true, 0);
        h.user("INSERT INTO o VALUES (1, 99)", Engine::Postgres, 1);
        let id = h.txn().id;
        assert_eq!(actions(h.apply(Input::Commit { txn: id })), [Action::Commit { txn: id }]);
        h.run += 1;
        let run = RunId(h.run);
        h.apply(Input::StatementStarted { run, commits: None });
        let e = typed(h.apply(Input::StatementFinished {
            run,
            statement: "COMMIT".into(),
            class: StatementClass::Transaction,
            step: TxnStep::Commits,
            origin: Origin::User,
            purpose: Purpose::End { txn: id, end: TxnEnd::Commit },
            ok: false,
            rows_changed: 0,
            server_rolled_back: true,
            server: None,
        }));
        assert_eq!(e, [rolled_back(id, RollbackCause::Server, 1, 1)]);
        assert!(h.core.snapshot().txn.is_none(), "the next write is not taken as inside it");
    }

    #[test]
    fn an_end_after_a_statement_that_ended_it_is_gone() {
        // Commit is asked while a statement runs; the statement (a deadlock)
        // ends the transaction first, so the COMMIT that follows did nothing.
        let mut h = Harness::new();
        h.user("BEGIN", Engine::MySql, 0);
        let id = h.txn().id;
        h.apply(Input::StatementStarted { run: RunId(50), commits: None });
        assert_eq!(actions(h.apply(Input::Commit { txn: id })), [Action::Commit { txn: id }]);
        h.apply(Input::StatementFinished {
            run: RunId(50),
            statement: "UPDATE t SET v = 1".into(),
            class: StatementClass::Write,
            step: TxnStep::None,
            origin: Origin::User,
            purpose: Purpose::Statement,
            ok: false,
            rows_changed: 0,
            server_rolled_back: true,
            server: None,
        });
        let out = {
            h.apply(Input::StatementStarted { run: RunId(51), commits: None });
            h.apply(Input::StatementFinished {
                run: RunId(51),
                statement: "COMMIT".into(),
                class: StatementClass::Transaction,
                step: TxnStep::Commits,
                origin: Origin::User,
                purpose: Purpose::End { txn: id, end: TxnEnd::Commit },
                ok: true,
                rows_changed: 0,
                server_rolled_back: false,
                server: None,
            })
        };
        assert!(out.contains(&Output::TxnGone));
        assert!(typed(out).is_empty(), "no second end is published");
    }

    #[test]
    fn results_from_a_replaced_session_are_ignored() {
        let mut h = Harness::new();
        // A ping and a statement start on the old session...
        let old = h.core.epoch();
        h.apply(Input::StatementStarted { run: RunId(60), commits: None });
        h.apply(Input::ReconnectStarted);
        h.apply(Input::Reconnected { latency: None });
        assert_ne!(h.core.epoch(), old);
        // ...and end after the reconnect: neither touches the new one.
        assert!(typed(h.apply(Input::Ping { alive: false, rtt: None, epoch: old })).is_empty());
        assert_eq!(h.core.snapshot().link, Link::Connected);
        h.apply(Input::StatementFinished {
            run: RunId(60),
            statement: "BEGIN".into(),
            class: StatementClass::Transaction,
            step: TxnStep::Opens,
            origin: Origin::User,
            purpose: Purpose::Statement,
            ok: true,
            rows_changed: 0,
            server_rolled_back: false,
            server: None,
        });
        let s = h.core.snapshot();
        assert_eq!((s.txn, s.running), (None, None));
        // The new session's own ping still counts.
        let now = h.core.epoch();
        h.apply(Input::Ping { alive: false, rtt: None, epoch: now });
        assert_eq!(h.core.snapshot().link, Link::Lost);
    }

    #[test]
    fn rolled_back_ddl_is_never_announced() {
        let mut h = Harness::new();
        h.user("BEGIN", Engine::Postgres, 0);
        assert!(h.user("CREATE TABLE x (id int)", Engine::Postgres, 0).is_empty());
        let id = h.txn().id;
        assert_eq!(h.user("ROLLBACK", Engine::Postgres, 0), [rolled_back(id, RollbackCause::User, 1, 0)]);
        h.user("BEGIN", Engine::Postgres, 0);
        assert!(!h.user("COMMIT", Engine::Postgres, 0).iter().any(|e| matches!(e, SessionEvent::DdlExecuted { .. })));
    }

    #[test]
    fn a_lost_link_rolls_the_transaction_back_and_recovery_says_so() {
        let mut h = Harness::new();
        h.run("BEGIN", Engine::Postgres, Origin::Internal, true, 0);
        h.user("UPDATE t SET v = 1", Engine::Postgres, 5);
        let txn = h.txn();
        let id = txn.id;
        // A statement fails and its ping finds the session dead.
        let out = h.apply(Input::Ping { alive: false, rtt: None, epoch: Epoch::FIRST });
        assert_eq!(actions(out.clone()), [Action::Reconnect], "automatic: reconnect on the next use");
        assert_eq!(
            typed(out),
            [
                rolled_back(id, RollbackCause::SessionLost, 1, 5),
                SessionEvent::SessionLost {
                    end: SessionEnd::Unknown,
                    epoch: Epoch::FIRST,
                    txn: Some(LostTxn { id, statements: 1, rows_changed: 5, writes: txn.writes.clone() }),
                    in_flight: None,
                    settings: vec![],
                    temp_objects: vec![],
                }
            ]
        );
        assert_eq!(h.core.snapshot().link, Link::Lost);
        assert!(!h.core.usable());
        // Reported again by recovery: nothing more (published once).
        assert!(h.apply(Input::LinkLost { in_flight: None, epoch: Epoch::FIRST }).is_empty());
        assert_eq!(h.apply(Input::Commit { txn: id }), [Output::TxnLost { epoch: Epoch::FIRST }]);
        h.apply(Input::ReconnectStarted);
        assert_eq!(h.core.snapshot().link, Link::Reconnecting);
        assert!(!h.core.usable());
        let e = typed(h.apply(Input::Reconnected { latency: Some(Duration::from_millis(7)) }));
        assert_eq!(e, [SessionEvent::Reconnected { epoch: Epoch(2), not_restored: vec![] }]);
        let s = h.core.snapshot();
        assert_eq!((s.link, s.latency, s.txn, s.epoch), (Link::Connected, Some(Duration::from_millis(7)), None, Epoch(2)));
        // Still lost after the reconnect, never Gone.
        assert_eq!(h.apply(Input::Rollback { txn: id, cause: RollbackCause::User }), [Output::TxnLost { epoch: Epoch::FIRST }]);
    }

    #[test]
    fn a_failed_recovery_stays_lost() {
        let mut h = Harness::new();
        h.apply(Input::LinkLost { in_flight: None, epoch: Epoch::FIRST });
        h.apply(Input::ReconnectStarted);
        let by = crate::connect::Speaker::Driver;
        let e = typed(h.apply(Input::ReconnectFailed { message: "refused".into(), by, announce: true }));
        assert_eq!(e, [SessionEvent::ReconnectFailed { message: "refused".into(), by }]);
        assert_eq!(h.core.snapshot().link, Link::Lost);
        assert!(h.tick().is_empty(), "nothing pings a lost session");
    }

    #[test]
    fn the_users_reconnect_of_a_live_session() {
        let mut h = Harness::new();
        h.user("BEGIN", Engine::MySql, 0);
        let id = h.txn().id;
        h.apply(Input::ReconnectStarted);
        assert!(h.core.usable(), "the old session still runs statements");
        // A failure goes back to connected, the transaction intact.
        assert!(typed(h.apply(Input::ReconnectFailed { message: "x".into(), by: Default::default(), announce: false })).is_empty());
        assert_eq!(h.core.snapshot().link, Link::Connected);
        assert_eq!(h.txn().id, id);
        // Success replaces the session: its transaction is gone, and the
        // reconnect is published (decision D10).
        h.apply(Input::ReconnectStarted);
        let e = typed(h.apply(Input::Reconnected { latency: None }));
        assert_eq!(
            e,
            [rolled_back(id, RollbackCause::SessionLost, 0, 0), SessionEvent::Reconnected { epoch: Epoch(2), not_restored: vec![] }]
        );
        assert_eq!(h.core.snapshot().latency, Some(Duration::from_millis(3)), "kept");
        assert_eq!(h.apply(Input::Commit { txn: id }), [Output::TxnLost { epoch: Epoch::FIRST }]);
    }

    #[test]
    fn failed_edits_roll_back_with_their_cause() {
        let mut h = Harness::new();
        h.user("BEGIN", Engine::Postgres, 0);
        h.user("UPDATE t SET v = 1 WHERE id = 1", Engine::Postgres, 1);
        h.user("UPDATE t SET v = 2 WHERE id = 2", Engine::Postgres, 0);
        let id = h.txn().id;
        let cause = RollbackCause::Failed;
        assert_eq!(actions(h.apply(Input::Rollback { txn: id, cause })), [Action::Rollback { txn: id, cause }]);
        let end = Purpose::End { txn: id, end: TxnEnd::Rollback(cause) };
        let e = h.run_for("ROLLBACK", Engine::Postgres, Origin::User, end, true, 0);
        assert_eq!(e, [rolled_back(id, cause, 2, 1)]);
    }

    #[test]
    fn a_deadlock_rolled_back_by_the_server() {
        let mut h = Harness::new();
        h.user("BEGIN", Engine::MySql, 0);
        let id = h.txn().id;
        h.run += 1;
        let run = RunId(h.run);
        h.apply(Input::StatementStarted { run, commits: None });
        let e = typed(h.apply(Input::StatementFinished {
            run,
            statement: "UPDATE t SET v = 1".into(),
            class: StatementClass::Write,
            step: TxnStep::None,
            origin: Origin::User,
            purpose: Purpose::Statement,
            ok: false,
            rows_changed: 0,
            server_rolled_back: true,
            server: None,
        }));
        assert_eq!(e, [rolled_back(id, RollbackCause::Server, 0, 0)]);
    }

    #[test]
    fn keep_alive_pings_an_idle_session() {
        let mut h = Harness::new();
        h.advance(Duration::from_secs(59));
        assert!(h.tick().is_empty());
        h.advance(Duration::from_secs(1));
        assert_eq!(h.tick(), [Action::Ping]);
        assert!(h.tick().is_empty(), "once per period");
        let out = h.apply(Input::Ping { alive: true, rtt: Some(Duration::from_millis(12)), epoch: Epoch::FIRST });
        assert!(matches!(out.as_slice(), [Output::Event(SessionEvent::State(s))] if s.latency == Some(Duration::from_millis(12))));
        // Use postpones it.
        h.advance(Duration::from_secs(50));
        h.user("SELECT 1", Engine::Postgres, 0);
        h.advance(Duration::from_secs(50));
        assert!(h.tick().is_empty());
        h.advance(Duration::from_secs(10));
        assert_eq!(h.tick(), [Action::Ping]);
        // Not while running.
        h.advance(Duration::from_secs(120));
        h.apply(Input::StatementStarted { run: RunId(77), commits: None });
        assert!(h.tick().is_empty());
        // A failed ping loses the link.
        h.apply(Input::StatementFinished {
            run: RunId(77),
            statement: "SELECT 1".into(),
            class: StatementClass::Read,
            step: TxnStep::None,
            origin: Origin::User,
            purpose: Purpose::Statement,
            ok: true,
            rows_changed: 0,
            server_rolled_back: false,
            server: None,
        });
        h.apply(Input::Ping { alive: false, rtt: None, epoch: Epoch::FIRST });
        assert_eq!(h.core.snapshot().link, Link::Lost);
        // No keep-alive at all.
        let mut h = Harness::with(TxnPolicy::default());
        h.advance(Duration::from_secs(3600));
        assert!(h.tick().is_empty());
    }

    #[test]
    fn a_session_is_replaced_on_purpose_only_with_nothing_open_or_as_asked() {
        let mut h = Harness::new();
        let replace = |asked, only_lost| Input::Replace { asked, only_lost };
        h.run("BEGIN", Engine::Postgres, Origin::Internal, true, 0);
        h.user("UPDATE t SET v = 1", Engine::Postgres, 5);
        let id = h.txn().id;
        assert!(h.apply(replace(None, false)).contains(&Output::Kept));
        assert!(h.apply(replace(Some((Epoch::FIRST, None)), false)).contains(&Output::Kept), "another transaction than asked about");
        assert!(!h.core.sealed());
        assert!(!h.apply(replace(Some((Epoch::FIRST, Some(id))), false)).contains(&Output::Kept));
        assert!(h.core.sealed());
        h.apply(Input::Unseal);
        h.user("ROLLBACK", Engine::Postgres, 0);
        assert!(h.apply(replace(None, true)).contains(&Output::Kept), "a live session is no lost one");
        assert!(!h.apply(replace(None, false)).contains(&Output::Kept), "nothing open");
    }

    #[test]
    fn a_silent_ping_loses_only_a_session_with_nothing_open() {
        let mut h = Harness::new();
        h.run("BEGIN", Engine::Postgres, Origin::Internal, true, 0);
        h.user("UPDATE t SET v = 1", Engine::Postgres, 5);
        assert!(typed(h.apply(Input::PingSilent { epoch: Epoch::FIRST })).is_empty());
        assert_eq!(h.core.snapshot().link, Link::Connected);
        assert!(h.core.snapshot().txn.is_some(), "the change stays");
        h.user("ROLLBACK", Engine::Postgres, 0);
        h.apply(Input::PingSilent { epoch: Epoch::FIRST });
        assert_eq!(h.core.snapshot().link, Link::Lost);
    }

    #[test]
    fn every_change_bumps_rev_and_ends_with_state() {
        let mut h = Harness::new();
        let out = h.apply(Input::StatementStarted { run: RunId(1), commits: None });
        assert!(matches!(out.as_slice(), [Output::Event(SessionEvent::State(s))] if s.rev == 1 && s.running == Some(RunId(1))));
        let out = h.apply(Input::StatementFinished {
            run: RunId(1),
            statement: "BEGIN".into(),
            class: StatementClass::Transaction,
            step: TxnStep::Opens,
            origin: Origin::User,
            purpose: Purpose::Statement,
            ok: true,
            rows_changed: 0,
            server_rolled_back: false,
            server: None,
        });
        assert!(matches!(&out[0], Output::Event(SessionEvent::TxnOpened(_))));
        assert!(matches!(&out[1], Output::Event(SessionEvent::State(s)) if s.rev == 2 && s.txn.is_some() && s.running.is_none()));
        // No change, no State.
        assert_eq!(h.apply(Input::LogAppended { seq: 4 }), [Output::Event(SessionEvent::LogAppended { seq: 4 })]);
        assert!(h.apply(Input::Tick).is_empty());
        assert!(h.apply(Input::Ping { alive: true, rtt: None, epoch: Epoch::FIRST }).is_empty());
        assert_eq!(h.core.snapshot().rev, 2);
    }

    #[test]
    fn closing_ends_the_transaction() {
        let mut h = Harness::new();
        h.user("BEGIN", Engine::Postgres, 0);
        let id = h.txn().id;
        let e = typed(h.apply(Input::Close));
        assert_eq!(e, [rolled_back(id, RollbackCause::SessionLost, 0, 0)]);
        assert_eq!(h.core.snapshot().link, Link::Closed);
        assert!(h.tick().is_empty());
    }

    #[test]
    fn snapshots_keep_their_writes() {
        let mut h = Harness::new();
        h.user("BEGIN", Engine::Postgres, 0);
        h.user("UPDATE t SET v = 1", Engine::Postgres, 1);
        let early = h.core.snapshot();
        h.user("UPDATE t SET v = 2", Engine::Postgres, 1);
        assert_eq!(early.txn.unwrap().writes.to_vec(), ["UPDATE t SET v = 1"]);
        assert_eq!(h.txn().writes.len(), 2);
    }

    #[test]
    fn session_fans_out_in_order_and_ends_streams_on_close() {
        let clock = Arc::new(ManualClock::new());
        let session = Session::new(TxnPolicy { auto_rollback: Some(LIMIT), keep_alive: None, ..TxnPolicy::default() }, clock.clone(), None);
        let mut a = session.subscribe();
        assert!(matches!(a.try_recv(), Some(SessionEvent::State(s)) if s.rev == 0 && s.link == Link::Connected));
        let (run, epoch, ()) = session.start_run(None, None, || ()).unwrap();
        assert_eq!(epoch, Epoch::FIRST);
        assert_eq!(session.start_run(Some(Epoch::FIRST), None, || ()).unwrap().0, RunId(run.get() + 1));
        // A run approved for another session starts nothing.
        assert!(session.start_run(Some(Epoch::for_test(2)), None, || ()).is_none());
        let mut b = session.subscribe();
        assert!(matches!(b.try_recv(), Some(SessionEvent::State(s)) if s.running.is_some()));
        session.apply(Input::LogAppended { seq: 1 });
        assert!(matches!(a.try_recv(), Some(SessionEvent::State(s)) if s.rev == 1));
        assert!(matches!(a.try_recv(), Some(SessionEvent::State(s)) if s.rev == 2));
        assert_eq!(a.try_recv(), Some(SessionEvent::LogAppended { seq: 1 }));
        assert_eq!(b.try_recv(), Some(SessionEvent::LogAppended { seq: 1 }));
        drop(b);
        session.apply(Input::Close);
        let rest: Vec<_> = std::iter::from_fn(|| a.try_recv()).collect();
        assert!(matches!(rest.as_slice(), [SessionEvent::State(s)] if s.link == Link::Closed));
        let closed = futures::executor::block_on(a.recv());
        assert_eq!(closed, None, "the stream ended");
        // A late subscriber still gets the state, then the end.
        let mut late = session.subscribe();
        assert!(matches!(late.try_recv(), Some(SessionEvent::State(s)) if s.link == Link::Closed));
        assert_eq!(futures::executor::block_on(late.recv()), None);
    }

    // -- batch A: guards, implicit opens, epochs, loss, settings ------------

    fn finish(h: &mut Harness, sql: &str, engine: Engine, step: TxnStep, purpose: Purpose, ok: bool) -> Vec<SessionEvent> {
        h.run += 1;
        let run = RunId(h.run);
        let mut out = h.apply(Input::StatementStarted { run, commits: None });
        out.extend(h.apply(Input::StatementFinished {
            run,
            statement: sql.into(),
            class: crate::safety::classify(sql, engine),
            step,
            origin: Origin::Internal,
            purpose,
            ok,
            rows_changed: 0,
            server_rolled_back: false,
            server: None,
        }));
        typed(out)
    }

    #[test]
    fn guard_statements_publish_no_transaction_events() {
        let mut h = Harness::new();
        let begin = TxnStep::of("BEGIN READ ONLY", Engine::Postgres);
        assert!(finish(&mut h, "BEGIN READ ONLY", Engine::Postgres, begin, Purpose::Guard, true).is_empty());
        assert!(h.core.snapshot().txn.is_none());
        assert!(h.user("SELECT f()", Engine::Postgres, 0).is_empty());
        let rollback = TxnStep::of("ROLLBACK", Engine::Postgres);
        assert!(finish(&mut h, "ROLLBACK", Engine::Postgres, rollback, Purpose::Guard, true).is_empty());
        let start = TxnStep::of("START TRANSACTION READ ONLY", Engine::MySql);
        assert_eq!(start, TxnStep::CommitsAndOpens);
        assert!(finish(&mut h, "START TRANSACTION READ ONLY", Engine::MySql, start, Purpose::Guard, true).is_empty());
        let s = h.core.snapshot();
        assert_eq!((s.txn, s.running), (None, None));
    }

    #[test]
    fn an_oracle_write_opens_an_implicit_transaction() {
        for block in ["BEGIN UPDATE t SET a = 1; END;", "CALL p()", "frobnicate"] {
            assert_eq!(TxnStep::of(block, Engine::Oracle), TxnStep::Opens, "{block}");
            let mut h = Harness::new();
            let e = h.user(block, Engine::Oracle, 0);
            let t = h.txn();
            assert_eq!(e, [SessionEvent::TxnOpened(t.id)]);
            assert_eq!(t.opened_by, TxnOrigin::Implicit);
            assert_eq!(t.writes.to_vec(), [block]);
            assert_eq!(t.epoch, Epoch::FIRST);
        }
        assert_eq!(TxnStep::of("SELECT 1 FROM dual", Engine::Oracle), TxnStep::None);
        assert_eq!(TxnStep::of("ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY'", Engine::Oracle), TxnStep::None);
    }

    #[test]
    fn mysql_with_autocommit_off_opens_on_a_write() {
        let step = |s| TxnStep::with(s, Engine::MySql, true);
        assert_eq!(step("UPDATE t SET a = 1"), TxnStep::Opens);
        assert_eq!(step("SET @x = (SELECT f())"), TxnStep::Opens);
        assert_eq!(step("SET @x = 1"), TxnStep::None);
        assert_eq!(step("SELECT 1"), TxnStep::None);
        assert_eq!(TxnStep::with("UPDATE t SET a = 1", Engine::MySql, false), TxnStep::None, "autocommit on");
        let mut h = Harness::new();
        h.run += 1;
        let run = RunId(h.run);
        h.apply(Input::StatementStarted { run, commits: None });
        let e = typed(h.apply(Input::StatementFinished {
            run,
            statement: "SET @x = (SELECT f())".into(),
            class: StatementClass::Session,
            step: step("SET @x = (SELECT f())"),
            origin: Origin::User,
            purpose: Purpose::Statement,
            ok: true,
            rows_changed: 0,
            server_rolled_back: false,
            server: None,
        }));
        let t = h.txn();
        assert_eq!(e, [SessionEvent::TxnOpened(t.id)]);
        assert_eq!(t.opened_by, TxnOrigin::Implicit);
        // `SET autocommit = 1` with the transaction open committed it: the
        // session reports it with the Commits step (see `UserSession::send`).
        h.run += 1;
        let run = RunId(h.run);
        h.apply(Input::StatementStarted { run, commits: None });
        h.apply(Input::StatementFinished {
            run,
            statement: "SET autocommit = 1".into(),
            class: StatementClass::Session,
            step: TxnStep::Commits,
            origin: Origin::User,
            purpose: Purpose::Statement,
            ok: true,
            rows_changed: 0,
            server_rolled_back: false,
            server: None,
        });
        assert!(h.core.snapshot().txn.is_none(), "committed by SET autocommit = 1");
    }

    #[test]
    fn every_reconnect_bumps_the_epoch() {
        let mut h = Harness::new();
        assert_eq!(h.core.epoch(), Epoch::FIRST);
        assert_eq!(h.core.gate_state(), GateState::idle(Epoch::FIRST));
        // The user's own Reconnect.
        h.apply(Input::ReconnectStarted);
        h.apply(Input::Reconnected { latency: None });
        assert_eq!(h.core.epoch(), Epoch(2));
        // Jnana's recovery after a loss.
        h.apply(Input::LinkLost { in_flight: None, epoch: Epoch(2) });
        h.apply(Input::ReconnectStarted);
        let e = typed(h.apply(Input::Reconnected { latency: None }));
        assert_eq!(e, [SessionEvent::Reconnected { epoch: Epoch(3), not_restored: vec![] }]);
        assert_eq!(h.core.snapshot().epoch, Epoch(3));
        // A loss reported for an older session is ignored.
        assert!(h.apply(Input::LinkLost { in_flight: None, epoch: Epoch(2) }).is_empty());
        h.user("BEGIN", Engine::Postgres, 0);
        assert_eq!(h.txn().epoch, Epoch(3));
        assert_eq!(h.core.gate_state().txn, Some(h.txn().id));
    }

    #[test]
    fn session_state_pins_until_a_reconnect() {
        let mut h = Harness::new();
        h.user("SELECT 1", Engine::Postgres, 0);
        assert_eq!(h.core.state_pin(), None);
        // Jnana's own SET (setup) pins nothing.
        h.run("SET search_path TO public", Engine::Postgres, Origin::Internal, true, 0);
        assert_eq!(h.core.state_pin(), None);
        // A failed one neither.
        h.run("SET search_path TO nfs", Engine::Postgres, Origin::User, false, 0);
        assert_eq!(h.core.state_pin(), None);
        h.user("SET search_path TO nfs, public", Engine::Postgres, 0);
        assert_eq!(h.core.state_pin(), Some("SET search_path"));
        // The first reason stays.
        h.user("CREATE TEMP TABLE t (id int)", Engine::Postgres, 0);
        assert_eq!(h.core.state_pin(), Some("SET search_path"));
        h.apply(Input::Reconnected { latency: None });
        assert_eq!(h.core.state_pin(), None, "a fresh server session holds none of it");
    }

    #[test]
    fn settings_and_temp_tables_are_tracked_per_epoch() {
        let mut h = Harness::new();
        h.user("SET search_path TO nfs, public", Engine::Postgres, 0);
        h.user("SET ROLE recon_analyst", Engine::Postgres, 0);
        h.user("SET search_path TO nfs, public", Engine::Postgres, 0);
        h.user("CREATE TEMP TABLE tmp_late (id int)", Engine::Postgres, 0);
        h.user("CREATE TEMP TABLE tmp_late (id int)", Engine::Postgres, 0);
        // Not the user's, or failed: not tracked.
        h.run("SET statement_timeout = 5", Engine::Postgres, Origin::Internal, true, 0);
        h.run("SET nope = 1", Engine::Postgres, Origin::User, false, 0);
        let out = h.apply(Input::Ping { alive: false, rtt: None, epoch: Epoch::FIRST });
        let lost = typed(out).into_iter().find(|e| matches!(e, SessionEvent::SessionLost { .. })).unwrap();
        assert_eq!(
            lost,
            SessionEvent::SessionLost {
                end: SessionEnd::Unknown,
                epoch: Epoch::FIRST,
                txn: None,
                in_flight: None,
                settings: vec!["SET ROLE recon_analyst".into(), "SET search_path TO nfs, public".into()],
                temp_objects: vec!["tmp_late".into()],
            }
        );
        let e = typed(h.apply(Input::Reconnected { latency: None }));
        let expected = vec!["SET ROLE recon_analyst".to_string(), "SET search_path TO nfs, public".to_string()];
        assert_eq!(e, [SessionEvent::Reconnected { epoch: Epoch(2), not_restored: expected.clone() }]);
        assert_eq!(h.core.snapshot().not_restored, expected);
        // The new session starts with no settings of its own.
        h.apply(Input::ReconnectStarted);
        let e = typed(h.apply(Input::Reconnected { latency: None }));
        assert_eq!(e, [SessionEvent::Reconnected { epoch: Epoch(3), not_restored: expected.clone() }], "not replayed yet: kept");
    }

    #[test]
    fn replayed_or_dismissed_settings_clear_not_restored() {
        let mut h = Harness::new();
        h.user("SET TIME ZONE 'Asia/Kolkata'", Engine::Postgres, 0);
        h.apply(Input::ReconnectStarted);
        h.apply(Input::Reconnected { latency: None });
        assert_eq!(h.core.snapshot().not_restored.len(), 1);
        // A stale epoch changes nothing.
        h.apply(Input::ReplayedSettings { epoch: Epoch::FIRST });
        assert_eq!(h.core.snapshot().not_restored.len(), 1);
        h.apply(Input::ReplayedSettings { epoch: Epoch(2) });
        assert!(h.core.snapshot().not_restored.is_empty());
        h.user("SET TIME ZONE 'UTC'", Engine::Postgres, 0);
        h.apply(Input::ReconnectStarted);
        h.apply(Input::Reconnected { latency: None });
        h.apply(Input::DismissNotRestored { epoch: Epoch(3) });
        assert!(h.core.snapshot().not_restored.is_empty());
    }

    #[test]
    fn a_loss_says_what_was_in_flight() {
        // Inside a transaction: rolled back with it.
        let mut h = Harness::new();
        h.run("BEGIN", Engine::Postgres, Origin::Internal, true, 0);
        h.user("UPDATE t SET v = 1", Engine::Postgres, 2);
        let id = h.txn().id;
        let in_flight = InFlight::RolledBack { statement: "UPDATE t SET v = 2".into(), txn: id };
        let e = typed(h.apply(Input::LinkLost { in_flight: Some(in_flight.clone()), epoch: Epoch::FIRST }));
        assert!(matches!(&e[0], SessionEvent::TxnRolledBack { cause: RollbackCause::SessionLost, statements: 1, .. }));
        assert!(matches!(&e[1], SessionEvent::SessionLost { in_flight: Some(f), txn: Some(t), .. } if *f == in_flight && t.id == id));
        // Autocommit, and an in-flight COMMIT: unknown.
        for stmt in ["DELETE FROM t", "COMMIT"] {
            let mut h = Harness::new();
            let in_flight = InFlight::Unknown { statement: stmt.into() };
            let e = typed(h.apply(Input::LinkLost { in_flight: Some(in_flight.clone()), epoch: Epoch::FIRST }));
            assert!(matches!(&e[..], [SessionEvent::SessionLost { in_flight: Some(f), .. }] if *f == in_flight));
        }
        // The COMMIT of an open transaction in flight: its outcome stays
        // unknown. No rollback is published or remembered, so a later
        // Commit hears "already ended", never "nothing was committed".
        let mut h = Harness::new();
        h.run("BEGIN", Engine::Postgres, Origin::Internal, true, 0);
        h.user("UPDATE t SET v = 1", Engine::Postgres, 2);
        let id = h.txn().id;
        let in_flight = InFlight::Unknown { statement: "COMMIT".into() };
        let e = typed(h.apply(Input::LinkLost { in_flight: Some(in_flight.clone()), epoch: Epoch::FIRST }));
        assert!(!e.iter().any(|e| matches!(e, SessionEvent::TxnRolledBack { .. })), "{e:?}");
        assert!(matches!(&e[..], [
            SessionEvent::TxnOutcomeUnknown { txn: u, statement, .. },
            SessionEvent::SessionLost { in_flight: Some(f), txn: Some(t), .. },
        ] if u.id == id && u.statements == 1 && statement == "COMMIT" && *f == in_flight && t.id == id));
        assert!(h.core.snapshot().txn.is_none());
        assert!(!h.core.lost_txns.iter().any(|(t, _)| *t == id));
    }

    /// Starts `sql` (a COMMIT when `commits`) without finishing it.
    fn start(h: &mut Harness, sql: &str, commits: bool) -> RunId {
        h.run += 1;
        let run = RunId(h.run);
        h.apply(Input::StatementStarted { run, commits: commits.then(|| sql.to_string()) });
        run
    }

    /// An open transaction with one write, on a fresh harness.
    fn with_write() -> (Harness, TxnId) {
        let mut h = Harness::new();
        h.user("BEGIN", Engine::Postgres, 0);
        h.user("UPDATE t SET v = 1", Engine::Postgres, 2);
        let id = h.txn().id;
        (h, id)
    }

    fn rolled_back_any(e: &[SessionEvent]) -> bool {
        e.iter().any(|e| matches!(e, SessionEvent::TxnRolledBack { .. }))
    }

    #[test]
    fn a_session_closed_under_a_running_commit_reports_the_outcome_unknown() {
        // The close's drain ran out with the COMMIT still on the wire.
        let (mut h, id) = with_write();
        start(&mut h, "COMMIT", true);
        let e = typed(h.apply(Input::Close));
        assert!(!rolled_back_any(&e), "{e:?}");
        assert!(matches!(&e[..], [SessionEvent::TxnOutcomeUnknown { txn, statement, end: SessionEnd::Closed }] if txn.id == id && statement == "COMMIT"), "{e:?}");
        // A write in flight instead: the server rolls the transaction back.
        let (mut h, id) = with_write();
        start(&mut h, "UPDATE t SET v = 2", false);
        let e = typed(h.apply(Input::Close));
        assert!(matches!(&e[..], [SessionEvent::TxnRolledBack { txn, cause: RollbackCause::SessionLost, .. }] if *txn == id), "{e:?}");
        // Nothing in flight: rolled back, as before.
        let (mut h, id) = with_write();
        let e = typed(h.apply(Input::Close));
        assert!(matches!(&e[..], [SessionEvent::TxnRolledBack { txn, cause: RollbackCause::SessionLost, .. }] if *txn == id), "{e:?}");
    }

    #[test]
    fn a_session_keeps_why_it_ended() {
        let mut h = Harness::new();
        assert_eq!(h.core.snapshot().ended, None);
        h.apply(Input::Ending { end: SessionEnd::Stop, epoch: Epoch::FIRST });
        h.apply(Input::LinkLost { in_flight: None, epoch: Epoch::FIRST });
        assert_eq!(h.core.snapshot().ended, Some(SessionEnd::Stop));
        // The first reason stays, and a reconnect doesn't forget it.
        h.apply(Input::Close);
        assert_eq!(h.core.snapshot().ended, Some(SessionEnd::Stop));
        let mut h = Harness::new();
        h.apply(Input::LinkLost { in_flight: None, epoch: Epoch::FIRST });
        h.apply(Input::Reconnected { latency: None });
        assert_eq!(h.core.snapshot().ended, Some(SessionEnd::Unknown));
        // A live session replaced or closed: by the person.
        h.apply(Input::Reconnected { latency: None });
        assert_eq!(h.core.snapshot().ended, Some(SessionEnd::Closed));
        // What was told of an earlier session is not this one's.
        let epoch = h.core.epoch();
        h.apply(Input::Ending { end: SessionEnd::Stop, epoch: Epoch::FIRST });
        h.apply(Input::LinkLost { in_flight: None, epoch });
        assert_eq!(h.core.snapshot().ended, Some(SessionEnd::Unknown));
    }

    #[test]
    fn a_loss_found_without_the_statement_still_knows_a_commit_was_running() {
        // A failed ping or any `LinkLost` without the statement, while a
        // COMMIT runs: the session's own record of it decides.
        let (mut h, id) = with_write();
        start(&mut h, "COMMIT", true);
        let e = typed(h.apply(Input::LinkLost { in_flight: None, epoch: Epoch::FIRST }));
        assert!(!rolled_back_any(&e), "{e:?}");
        assert!(matches!(&e[..], [
            SessionEvent::TxnOutcomeUnknown { txn, .. },
            SessionEvent::SessionLost { in_flight: Some(InFlight::Unknown { statement }), txn: Some(t), .. },
        ] if txn.id == id && statement == "COMMIT" && t.id == id), "{e:?}");
        assert!(!h.core.lost_txns.iter().any(|(t, _)| *t == id), "not remembered as rolled back");
        // A write running instead: rolled back with its transaction.
        let (mut h, id) = with_write();
        start(&mut h, "UPDATE t SET v = 2", false);
        let e = typed(h.apply(Input::LinkLost { in_flight: None, epoch: Epoch::FIRST }));
        assert!(matches!(&e[0], SessionEvent::TxnRolledBack { txn, cause: RollbackCause::SessionLost, .. } if *txn == id), "{e:?}");
    }

    #[test]
    fn a_reconnect_under_a_running_commit_reports_the_outcome_unknown() {
        let (mut h, id) = with_write();
        start(&mut h, "COMMIT", true);
        h.apply(Input::ReconnectStarted);
        let e = typed(h.apply(Input::Reconnected { latency: None }));
        assert!(!rolled_back_any(&e), "{e:?}");
        assert!(matches!(&e[0], SessionEvent::TxnOutcomeUnknown { txn, .. } if txn.id == id), "{e:?}");
    }

    /// The worst window of the link check (QA question on phase 23): the
    /// COMMIT succeeded, the driver let go of the socket, the server then
    /// closed it, and the COMMIT's `StatementFinished` is not applied yet.
    #[test]
    fn a_commit_that_landed_before_the_server_closed_is_never_reported_rolled_back() {
        let (mut h, id) = with_write();
        let run = start(&mut h, "COMMIT", true);
        // The link check finds the server's close now: ignored, a statement
        // is in flight (its own send reports any loss).
        let e = typed(h.apply(Input::IdleLinkLost { epoch: Epoch::FIRST }));
        assert!(e.is_empty(), "{e:?}");
        assert_eq!(h.core.snapshot().link, Link::Connected);
        // The COMMIT's own answer: committed.
        let e = typed(h.apply(Input::StatementFinished {
            run,
            statement: "COMMIT".into(),
            class: StatementClass::Transaction,
            step: TxnStep::Commits,
            origin: Origin::User,
            purpose: Purpose::Statement,
            ok: true,
            rows_changed: 0,
            server_rolled_back: false,
            server: None,
        }));
        assert_eq!(e, [SessionEvent::TxnCommitted(id)]);
        // Next second, idle: now the loss is marked, with nothing to roll back.
        let e = typed(h.apply(Input::IdleLinkLost { epoch: Epoch::FIRST }));
        assert!(!rolled_back_any(&e), "{e:?}");
        assert!(matches!(&e[..], [SessionEvent::SessionLost { txn: None, in_flight: None, .. }]), "{e:?}");

        // Should anything mark the loss without the statement in that same
        // window (a ping, a LinkLost of another path): unknown, then the
        // COMMIT's late success changes nothing, and never a rollback.
        let (mut h, id) = with_write();
        let run = start(&mut h, "COMMIT", true);
        let mut e = typed(h.apply(Input::LinkLost { in_flight: None, epoch: Epoch::FIRST }));
        e.extend(typed(h.apply(Input::StatementFinished {
            run,
            statement: "COMMIT".into(),
            class: StatementClass::Transaction,
            step: TxnStep::Commits,
            origin: Origin::User,
            purpose: Purpose::Statement,
            ok: true,
            rows_changed: 0,
            server_rolled_back: false,
            server: None,
        })));
        assert!(!rolled_back_any(&e), "{e:?}");
        assert!(matches!(&e[0], SessionEvent::TxnOutcomeUnknown { txn, .. } if txn.id == id), "{e:?}");
    }

    #[test]
    fn the_link_check_marks_an_idle_session_lost_and_leaves_a_running_one_to_its_statement() {
        // Idle: the link check is what notices (about a second).
        let (mut h, id) = with_write();
        let e = typed(h.apply(Input::IdleLinkLost { epoch: Epoch::FIRST }));
        assert!(matches!(&e[0], SessionEvent::TxnRolledBack { txn, cause: RollbackCause::SessionLost, .. } if *txn == id));
        assert_eq!(h.core.snapshot().link, Link::Lost);
        // A statement running: the statement's own failure reports the loss
        // (`LinkLost` with its `InFlight`); the link check leaves it alone.
        let (mut h, _) = with_write();
        start(&mut h, "UPDATE t SET v = 2", false);
        assert!(typed(h.apply(Input::IdleLinkLost { epoch: Epoch::FIRST })).is_empty());
        assert_eq!(h.core.snapshot().link, Link::Connected);
        // A replaced session's late check is ignored.
        let mut h = Harness::new();
        assert!(typed(h.apply(Input::IdleLinkLost { epoch: Epoch::for_test(9) })).is_empty());
        assert_eq!(h.core.snapshot().link, Link::Connected);
    }

    #[test]
    fn a_manual_profile_never_reconnects_by_itself() {
        let mut h = Harness::with(TxnPolicy { reconnect: ReconnectMode::Manual, ..TxnPolicy::default() });
        let out = h.apply(Input::Ping { alive: false, rtt: None, epoch: Epoch::FIRST });
        assert!(actions(out).is_empty());
        assert_eq!(h.core.snapshot().link, Link::Lost);
        let mut h = Harness::new();
        let out = h.apply(Input::LinkLost { in_flight: None, epoch: Epoch::FIRST });
        assert_eq!(actions(out), [Action::Reconnect]);
    }

    #[test]
    fn tokens_are_bound_to_script_source_session_and_time() {
        let clock = ManualClock::new();
        let mut book = TokenBook::default();
        let state = GateState::idle(Epoch::FIRST);
        let reasons = vec![Reason::AnalyzeRuns { verb: "DELETE".into() }];
        let hash = script_hash(&["DELETE FROM t".to_string()]);
        let issue = |book: &mut TokenBook, id| book.issue(id, hash, Source::Typed, reasons.clone(), state, clock.now());
        // A valid resubmit; then a second use finds nothing.
        let t = issue(&mut book, 1);
        assert_eq!(book.take(t, hash, Source::Typed, state, clock.now()), Some(reasons.clone()));
        assert_eq!(book.take(ConfirmToken(1), hash, Source::Typed, state, clock.now()), None);
        // A changed byte.
        let t = issue(&mut book, 2);
        let other = script_hash(&["DELETE FROM t ".to_string()]);
        assert_ne!(other, hash);
        assert_eq!(book.take(t, other, Source::Typed, state, clock.now()), None);
        assert_eq!(book.take(ConfirmToken(2), hash, Source::Typed, state, clock.now()), None, "consumed though invalid");
        // Another source.
        let t = issue(&mut book, 3);
        assert_eq!(book.take(t, hash, Source::Generated, state, clock.now()), None);
        // Expiry at 120 s.
        let t = issue(&mut book, 4);
        clock.advance(CONFIRM_TTL - Duration::from_secs(1));
        assert!(book.take(t, hash, Source::Typed, state, clock.now()).is_some());
        let t = issue(&mut book, 5);
        clock.advance(CONFIRM_TTL);
        assert_eq!(book.take(t, hash, Source::Typed, state, clock.now()), None);
        // A transaction opened in between, or a new session.
        let t = issue(&mut book, 6);
        let opened = GateState { epoch: Epoch::FIRST, txn: Some(TxnId(1)), open: Some((0, false)), settings: None };
        assert_eq!(book.take(t, hash, Source::Typed, opened, clock.now()), None);
        let t = issue(&mut book, 7);
        assert_eq!(book.take(t, hash, Source::Typed, GateState::idle(Epoch(2)), clock.now()), None);
        // A token from another connection's book.
        let t = issue(&mut book, 8);
        let mut other_book = TokenBook::default();
        assert_eq!(other_book.take(t, hash, Source::Typed, state, clock.now()), None);
        // At most 8 kept, the oldest dropped first.
        for id in 100..109 {
            let _ = issue(&mut book, id);
        }
        assert_eq!(book.take(ConfirmToken(100), hash, Source::Typed, state, clock.now()), None);
        assert!(book.take(ConfirmToken(108), hash, Source::Typed, state, clock.now()).is_some());
    }

    #[test]
    fn session_tokens_and_reasons() {
        let clock = Arc::new(ManualClock::new());
        let session = Session::new(TxnPolicy::default(), clock.clone(), None);
        let state = session.gate_state();
        let hash = script_hash(&["DELETE FROM t".to_string()]);
        let reasons = vec![Reason::UnboundedWrite { verb: "DELETE".into(), table: Some("t".into()) }];
        let token = session.issue_token(hash, Source::Typed, reasons.clone(), state);
        assert_eq!(session.take_token(token, hash, Source::Typed, state), Some(reasons));
        // Ids are random: two sessions never share one.
        let a = session.issue_token(hash, Source::Typed, vec![], state);
        let b = session.issue_token(hash, Source::Typed, vec![], state);
        assert_ne!(a, b);
    }
}
