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

use std::fmt;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::sync::mpsc;

use crate::{ConnectionProfile, Engine, Origin, StatementClass};

// ---------------------------------------------------------------------------
// Ids
// ---------------------------------------------------------------------------

/// One transaction of a connection: unique per `Connection`, never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TxnId(u64);

impl TxnId {
    pub fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for TxnId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// One statement sent on the session: unique per `Connection`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RunId(u64);

impl RunId {
    pub fn get(self) -> u64 {
        self.0
    }
}

#[cfg(any(test, feature = "test-support"))]
impl TxnId {
    /// Test-only: a `TxnId` with value `n`, for tests that stand in for a session.
    pub fn for_test(n: u64) -> Self {
        Self(n)
    }
}

#[cfg(any(test, feature = "test-support"))]
impl RunId {
    /// Test-only: a `RunId` with value `n`, for tests that stand in for a session.
    pub fn for_test(n: u64) -> Self {
        Self(n)
    }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// The session's link to the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Connected,
    /// Opening a fresh session (after a loss, or when asked).
    Reconnecting,
    /// Found dead (by keep-alive or a failed statement); the next use reconnects.
    Lost,
    Closed,
}

/// Who opened a transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxnOrigin {
    /// Jnana's own BEGIN before a run with writes on a confirm-commits connection.
    Confirming,
    /// The user's BEGIN / START TRANSACTION (also the BEGIN of grid edits).
    User,
    /// A statement that opens one by itself (Oracle DML).
    Implicit,
}

/// The statements that changed data in a transaction, in order.
///
/// Append-only while the transaction lasts, so a snapshot shares the list
/// with the session and sees exactly the writes made when it was taken:
/// cloning is O(1), however many statements a script ran.
#[derive(Clone, Default)]
pub struct Writes {
    list: Arc<Mutex<Vec<String>>>,
    len: usize,
}

impl Writes {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The statement at `i`.
    pub fn get(&self, i: usize) -> Option<String> {
        if i < self.len { self.list.lock().get(i).cloned() } else { None }
    }

    /// All of them, in order.
    pub fn to_vec(&self) -> Vec<String> {
        self.list.lock()[..self.len].to_vec()
    }

    fn push(&mut self, stmt: String) {
        let mut list = self.list.lock();
        // A snapshot never pushes, so the list holds exactly `len` entries.
        list.truncate(self.len);
        list.push(stmt);
        self.len = list.len();
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Writes {
    /// Test-only: writes holding `stmts`, for tests that stand in for a session.
    pub fn for_test(stmts: Vec<String>) -> Self {
        let len = stmts.len();
        Self { list: Arc::new(Mutex::new(stmts)), len }
    }
}

impl PartialEq for Writes {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && (Arc::ptr_eq(&self.list, &other.list) || self.to_vec() == other.to_vec())
    }
}

impl Eq for Writes {}

impl fmt::Debug for Writes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.to_vec()).finish()
    }
}

/// The open transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxnInfo {
    pub id: TxnId,
    pub opened_by: TxnOrigin,
    pub opened_at: Instant,
    /// The last statement that ran in it (or its opening).
    pub last_activity: Instant,
    /// When it rolls back by itself, if nothing runs before; `None` when the
    /// profile has no auto-rollback.
    pub deadline: Option<Instant>,
    /// Statements that changed data, in order.
    pub writes: Writes,
    /// Rows those statements reported changed.
    pub rows_changed: u64,
}

impl TxnInfo {
    /// Time left before the automatic rollback, from `now`.
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        self.deadline.map(|d| d.saturating_duration_since(now))
    }
}

/// The session's complete state; cheap to clone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSnapshot {
    /// +1 on every change.
    pub rev: u64,
    pub link: Link,
    pub txn: Option<TxnInfo>,
    /// The statement running on the session, if any.
    pub running: Option<RunId>,
    /// Round-trip time of the last keep-alive ping (or of reaching the host
    /// when connecting), for "Connected · 12 ms".
    pub latency: Option<Duration>,
}

/// Why a transaction ended without a commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollbackCause {
    /// The user's Roll back, or their own ROLLBACK statement.
    User,
    /// The profile's auto-rollback time ran out.
    Timeout,
    /// The server rolled it back (a MySQL deadlock).
    Server,
    /// The session ended (lost, replaced by a reconnect, or closed); the
    /// server rolled it back.
    SessionLost,
    /// Grid edits failed and were rolled back.
    Failed,
}

/// What the session publishes. Each change's typed events come first, then
/// one `State` with the new snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// After every change; always first on a new stream.
    State(SessionSnapshot),
    TxnOpened(TxnId),
    TxnCommitted(TxnId),
    TxnRolledBack { txn: TxnId, cause: RollbackCause, statements: usize, rows_changed: u64 },
    /// User DDL that succeeded, from its classification at execution.
    DdlExecuted { statement: String },
    /// A statement of this connection entered the `ActivityLog`.
    LogAppended { seq: u64 },
    /// The session was found lost and Jnana reconnected. `statement`: the
    /// one that did not run (or did not finish) and is not retried.
    /// `lost_txn`: the transaction the old session took with it.
    Reconnected { statement: Option<String>, lost_txn: Option<TxnId> },
    /// Reconnecting after a loss failed; the session stays lost.
    ReconnectFailed { message: String },
}

/// Why [`crate::Connection::commit`] / [`crate::Connection::rollback`] failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TxnError {
    /// The transaction is no longer the open one (it ended, or is ending);
    /// nothing was sent.
    Gone,
    /// The server refused the COMMIT / ROLLBACK.
    Failed(String),
}

impl fmt::Display for TxnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TxnError::Gone => f.write_str("This transaction already ended."),
            TxnError::Failed(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for TxnError {}

// ---------------------------------------------------------------------------
// Clock
// ---------------------------------------------------------------------------

/// Where the session reads the time, so tests can drive it.
pub trait Clock: Send + Sync {
    fn now(&self) -> Instant;
}

/// The real clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// A clock that moves only when told to.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug)]
pub struct ManualClock(Mutex<Instant>);

#[cfg(any(test, feature = "test-support"))]
impl ManualClock {
    pub fn new() -> Self {
        Self(Mutex::new(Instant::now()))
    }

    pub fn advance(&self, by: Duration) {
        *self.0.lock() += by;
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Default for ManualClock {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Clock for ManualClock {
    fn now(&self) -> Instant {
        *self.0.lock()
    }
}

// ---------------------------------------------------------------------------
// The pure core
// ---------------------------------------------------------------------------

/// The profile's timers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TxnPolicy {
    /// An open transaction rolls back after this long without a statement.
    pub auto_rollback: Option<Duration>,
    /// Ping an idle session this often.
    pub keep_alive: Option<Duration>,
}

impl TxnPolicy {
    pub fn of(profile: &ConnectionProfile) -> Self {
        Self { auto_rollback: profile.auto_rollback, keep_alive: profile.keep_alive }
    }
}

/// What a successful statement does to the transaction, by the engine's rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxnStep {
    None,
    /// BEGIN, START TRANSACTION; Oracle DML.
    Opens,
    /// COMMIT, END; DDL on MySQL and Oracle (implicit commit).
    Commits,
    /// ROLLBACK, ABORT (not ROLLBACK TO SAVEPOINT).
    RollsBack,
    /// Commits the open transaction, if any, and opens the next one:
    /// `COMMIT AND CHAIN`; MySQL's BEGIN / START TRANSACTION (an implicit
    /// commit of the open one).
    CommitsAndOpens,
    /// `ROLLBACK AND CHAIN`: rolls back and opens the next one.
    RollsBackAndOpens,
}

impl TxnStep {
    pub fn of(stmt: &str, engine: Engine) -> Self {
        let chained = || {
            let w = crate::sql::leading_keywords(stmt, 8);
            w.windows(2).any(|p| p[0] == "AND" && p[1] == "CHAIN")
        };
        match crate::sql::txn_effect(stmt, engine) {
            crate::sql::TxnEffect::Opens
                if engine == Engine::MySql && crate::safety::classify(stmt, engine) == StatementClass::Transaction =>
            {
                TxnStep::CommitsAndOpens
            }
            crate::sql::TxnEffect::Opens => TxnStep::Opens,
            crate::sql::TxnEffect::None => TxnStep::None,
            crate::sql::TxnEffect::Closes => match crate::sql::first_keyword(stmt).as_str() {
                "ROLLBACK" if engine != Engine::Oracle && chained() => TxnStep::RollsBackAndOpens,
                "ROLLBACK" | "ABORT" => TxnStep::RollsBack,
                "COMMIT" if engine != Engine::Oracle && chained() => TxnStep::CommitsAndOpens,
                _ => TxnStep::Commits,
            },
        }
    }
}

/// How a transaction is ended on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxnEnd {
    Commit,
    Rollback(RollbackCause),
}

/// Why a statement was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Statement,
    /// The COMMIT / ROLLBACK that ends `txn` (after [`Input::Commit`],
    /// [`Input::Rollback`] or [`Action::Rollback`]).
    End { txn: TxnId, end: TxnEnd },
}

/// What happened, as reported to the core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    StatementStarted { run: RunId },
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
    },
    /// A ping's result; `rtt` when it measured the round trip. `epoch`: the
    /// session ([`SessionCore::epoch`]) the ping went to; a ping of a
    /// session a reconnect has since replaced is ignored.
    Ping { alive: bool, rtt: Option<Duration>, epoch: u64 },
    /// Once a second, from the upkeep task.
    Tick,
    /// The session is gone (a dead SSH tunnel, a failed statement's ping).
    LinkLost,
    ReconnectStarted,
    /// A fresh session replaced the old one. `announce`: it was Jnana's own
    /// recovery after a loss (not the user's Reconnect), so it is published
    /// as [`SessionEvent::Reconnected`] with `statement`.
    Reconnected { statement: Option<String>, announce: bool, latency: Option<Duration> },
    ReconnectFailed { message: String, announce: bool },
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    Event(SessionEvent),
    Action(Action),
    /// A Commit / Rollback named a transaction that is not the open one.
    TxnGone,
}

/// The session state machine (see the module docs).
#[derive(Debug, Clone)]
pub struct SessionCore {
    rev: u64,
    link: Link,
    /// The link before `Reconnecting`, to return to when it fails.
    reconnect_from: Link,
    txn: Option<TxnInfo>,
    /// Statements in flight, oldest first (normally at most one), with the
    /// epoch of the session each runs on.
    in_flight: Vec<(RunId, u64)>,
    /// +1 each time a reconnect replaces the session.
    epoch: u64,
    /// User DDL run inside the open transaction: announced once it commits,
    /// when other sessions (the explorer's metadata side) can see it.
    pending_ddl: Vec<String>,
    latency: Option<Duration>,
    last_txn: u64,
    /// The transaction a COMMIT / ROLLBACK was asked for and not finished.
    ending: Option<TxnId>,
    /// The transaction the last loss took with it, until announced.
    lost_txn: Option<TxnId>,
    last_used: Instant,
    last_ping: Instant,
}

impl SessionCore {
    pub fn new(now: Instant, latency: Option<Duration>) -> Self {
        Self {
            rev: 0,
            link: Link::Connected,
            reconnect_from: Link::Connected,
            txn: None,
            in_flight: Vec::new(),
            epoch: 0,
            pending_ddl: Vec::new(),
            latency,
            last_txn: 0,
            ending: None,
            lost_txn: None,
            last_used: now,
            last_ping: now,
        }
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        SessionSnapshot {
            rev: self.rev,
            link: self.link,
            txn: self.txn.clone(),
            running: self.in_flight.last().map(|(run, _)| *run),
            latency: self.latency,
        }
    }

    pub fn link(&self) -> Link {
        self.link
    }

    /// The current session's epoch: +1 each time a reconnect replaces it.
    pub fn epoch(&self) -> u64 {
        self.epoch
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

    /// Applies `input` at `now`. The only code that changes session state.
    pub fn apply(&mut self, input: Input, now: Instant, policy: &TxnPolicy) -> Vec<Output> {
        let before = self.snapshot();
        let mut out = Vec::new();
        match input {
            Input::StatementStarted { run } => {
                self.in_flight.push((run, self.epoch));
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
            } => {
                let at = self.in_flight.iter().position(|(r, _)| *r == run);
                let epoch = at.map_or(self.epoch, |at| self.in_flight.remove(at).1);
                self.last_used = now;
                // It ran on a session a reconnect has since replaced: what it
                // did to that session's transaction is not this one's.
                if epoch == self.epoch {
                    self.finished(statement, class, step, origin, purpose, ok, rows_changed, server_rolled_back, now, policy, &mut out);
                }
            }
            Input::Ping { epoch, .. } if epoch != self.epoch => {}
            Input::Ping { alive, rtt, .. } => {
                if alive {
                    if rtt.is_some() {
                        self.latency = rtt;
                    }
                } else {
                    self.lose(&mut out);
                }
            }
            Input::Tick => {
                if let Some(action) = self.tick(now, policy) {
                    out.push(Output::Action(action));
                }
            }
            Input::LinkLost => self.lose(&mut out),
            Input::ReconnectStarted => {
                if self.link != Link::Reconnecting {
                    self.reconnect_from = self.link;
                    self.link = Link::Reconnecting;
                }
            }
            Input::Reconnected { statement, announce, latency } => {
                self.epoch += 1;
                self.link = Link::Connected;
                self.reconnect_from = Link::Connected;
                if latency.is_some() {
                    self.latency = latency;
                }
                // The old session took its transaction with it.
                if let Some(id) = self.end_txn(TxnEnd::Rollback(RollbackCause::SessionLost), &mut out) {
                    self.lost_txn = Some(id);
                }
                let lost_txn = self.lost_txn.take();
                self.last_used = now;
                self.last_ping = now;
                if announce {
                    out.push(Output::Event(SessionEvent::Reconnected { statement, lost_txn }));
                }
            }
            Input::ReconnectFailed { message, announce } => {
                if self.link == Link::Reconnecting {
                    self.link = self.reconnect_from;
                }
                if announce {
                    out.push(Output::Event(SessionEvent::ReconnectFailed { message }));
                }
            }
            Input::Commit { txn } => out.push(self.ask_end(txn, TxnEnd::Commit)),
            Input::Rollback { txn, cause } => out.push(self.ask_end(txn, TxnEnd::Rollback(cause))),
            Input::LogAppended { seq } => out.push(Output::Event(SessionEvent::LogAppended { seq })),
            Input::Close => {
                self.end_txn(TxnEnd::Rollback(RollbackCause::SessionLost), &mut out);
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
        if let Purpose::End { txn, end } = purpose {
            if self.ending == Some(txn) {
                self.ending = None;
            }
            if self.txn.as_ref().is_some_and(|t| t.id == txn) {
                if ok {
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
        let opened_by = match (class, origin) {
            (StatementClass::Transaction, Origin::Internal) => TxnOrigin::Confirming,
            (StatementClass::Transaction, Origin::User) => TxnOrigin::User,
            _ => TxnOrigin::Implicit,
        };
        match step {
            TxnStep::Opens if self.txn.is_none() => self.open_txn(opened_by, now, policy, out),
            TxnStep::Commits => {
                self.end_txn(TxnEnd::Commit, out);
            }
            TxnStep::RollsBack => {
                self.end_txn(TxnEnd::Rollback(RollbackCause::User), out);
            }
            TxnStep::CommitsAndOpens => {
                self.end_txn(TxnEnd::Commit, out);
                self.open_txn(opened_by, now, policy, out);
            }
            TxnStep::RollsBackAndOpens => {
                self.end_txn(TxnEnd::Rollback(RollbackCause::User), out);
                self.open_txn(opened_by, now, policy, out);
            }
            TxnStep::Opens | TxnStep::None => self.touch(now, policy),
        }
        if matches!(step, TxnStep::Opens | TxnStep::None)
            && matches!(class, StatementClass::Write | StatementClass::Ddl)
            && let Some(txn) = &mut self.txn
        {
            txn.writes.push(statement.clone());
            txn.rows_changed += rows_changed;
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

    fn open_txn(&mut self, opened_by: TxnOrigin, now: Instant, policy: &TxnPolicy, out: &mut Vec<Output>) {
        self.last_txn += 1;
        let id = TxnId(self.last_txn);
        self.txn = Some(TxnInfo {
            id,
            opened_by,
            opened_at: now,
            last_activity: now,
            deadline: policy.auto_rollback.map(|d| now + d),
            writes: Writes::default(),
            rows_changed: 0,
        });
        out.push(Output::Event(SessionEvent::TxnOpened(id)));
    }

    fn touch(&mut self, now: Instant, policy: &TxnPolicy) {
        if let Some(txn) = &mut self.txn {
            txn.last_activity = now;
            txn.deadline = policy.auto_rollback.map(|d| now + d);
        }
    }

    /// Ends the open transaction, if any, and says how; returns its id.
    fn end_txn(&mut self, end: TxnEnd, out: &mut Vec<Output>) -> Option<TxnId> {
        let txn = self.txn.take()?;
        if self.ending == Some(txn.id) {
            self.ending = None;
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
        if !open || self.ending.is_some() || !self.usable() {
            return Output::TxnGone;
        }
        self.ending = Some(txn);
        Output::Action(match end {
            TxnEnd::Commit => Action::Commit { txn },
            TxnEnd::Rollback(cause) => Action::Rollback { txn, cause },
        })
    }

    fn lose(&mut self, out: &mut Vec<Output>) {
        match self.link {
            Link::Connected => self.link = Link::Lost,
            Link::Reconnecting => self.reconnect_from = Link::Lost,
            Link::Lost | Link::Closed => return,
        }
        if let Some(id) = self.end_txn(TxnEnd::Rollback(RollbackCause::SessionLost), out) {
            self.lost_txn = Some(id);
        }
        self.ending = None;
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

// ---------------------------------------------------------------------------
// Session: the core behind one lock, with subscribers
// ---------------------------------------------------------------------------

/// A subscription to a session's events: unbounded, so a subscriber that
/// falls behind loses nothing. The first item is `State`. It ends when the
/// connection is closed or dropped. Usable from any executor.
pub struct SessionEvents(mpsc::UnboundedReceiver<SessionEvent>);

impl SessionEvents {
    /// The next event; `None` once the session is closed or gone.
    pub async fn recv(&mut self) -> Option<SessionEvent> {
        self.0.recv().await
    }

    /// The next event if one is waiting.
    pub fn try_recv(&mut self) -> Option<SessionEvent> {
        self.0.try_recv().ok()
    }
}

impl futures::Stream for SessionEvents {
    type Item = SessionEvent;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<SessionEvent>> {
        self.0.poll_recv(cx)
    }
}

impl fmt::Debug for SessionEvents {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionEvents")
    }
}

/// What [`Session::apply`] left for the caller.
#[derive(Debug, Default)]
pub(crate) struct Applied {
    pub actions: Vec<Action>,
    pub gone: bool,
}

struct Inner {
    core: SessionCore,
    subscribers: Vec<mpsc::UnboundedSender<SessionEvent>>,
    upkeep: Option<tokio::task::JoinHandle<()>>,
}

pub(crate) struct Session {
    inner: Mutex<Inner>,
    clock: Arc<dyn Clock>,
    policy: TxnPolicy,
    last_run: AtomicU64,
}

impl Session {
    pub(crate) fn new(policy: TxnPolicy, clock: Arc<dyn Clock>, latency: Option<Duration>) -> Self {
        let core = SessionCore::new(clock.now(), latency);
        Self {
            inner: Mutex::new(Inner { core, subscribers: Vec::new(), upkeep: None }),
            clock,
            policy,
            last_run: AtomicU64::new(0),
        }
    }

    pub(crate) fn now(&self) -> Instant {
        self.clock.now()
    }

    /// Feeds `input` to the core and publishes its events, in order, under
    /// the one lock. Never call it from inside itself (the tracer hook runs
    /// outside it).
    pub(crate) fn apply(&self, input: Input) -> Applied {
        self.apply_with(input, || ())
    }

    /// [`Session::apply`], running `before` first under the same lock: a
    /// reconnect swaps the backend in `before`, so no statement or ping can
    /// pair the new backend with the old epoch, or the reverse.
    pub(crate) fn apply_with(&self, input: Input, before: impl FnOnce()) -> Applied {
        let mut inner = self.inner.lock();
        before();
        self.apply_locked(&mut inner, input)
    }

    fn apply_locked(&self, inner: &mut Inner, input: Input) -> Applied {
        let now = self.clock.now();
        let outputs = inner.core.apply(input, now, &self.policy);
        let mut applied = Applied::default();
        for output in outputs {
            match output {
                Output::Event(e) => inner.subscribers.retain(|s| s.send(e.clone()).is_ok()),
                Output::Action(a) => applied.actions.push(a),
                Output::TxnGone => applied.gone = true,
            }
        }
        if inner.core.link() == Link::Closed {
            // Closed: every stream ends after what it already holds.
            inner.subscribers.clear();
        }
        applied
    }

    pub(crate) fn snapshot(&self) -> SessionSnapshot {
        self.inner.lock().core.snapshot()
    }

    pub(crate) fn usable(&self) -> bool {
        self.inner.lock().core.usable()
    }

    pub(crate) fn subscribe(&self) -> SessionEvents {
        let mut inner = self.inner.lock();
        let (tx, rx) = mpsc::unbounded_channel();
        let _ = tx.send(SessionEvent::State(inner.core.snapshot()));
        if inner.core.link() != Link::Closed {
            inner.subscribers.push(tx);
        }
        SessionEvents(rx)
    }

    /// A statement starts on the session: a fresh [`RunId`], reported, and
    /// `target()` (the backend it runs on), read under the same lock so the
    /// run is bound to that backend's epoch.
    pub(crate) fn start_run<R>(&self, target: impl FnOnce() -> R) -> (RunId, R) {
        let run = RunId(self.last_run.fetch_add(1, Ordering::Relaxed) + 1);
        let mut inner = self.inner.lock();
        self.apply_locked(&mut inner, Input::StatementStarted { run });
        (run, target())
    }

    /// The current epoch with `target()` (the backend), read under one lock,
    /// for a ping to report with [`Input::Ping`].
    pub(crate) fn current<R>(&self, target: impl FnOnce() -> R) -> (u64, R) {
        let inner = self.inner.lock();
        (inner.core.epoch(), target())
    }

    pub(crate) fn set_upkeep(&self, task: tokio::task::JoinHandle<()>) {
        if let Some(old) = self.inner.lock().upkeep.replace(task) {
            old.abort();
        }
    }

    pub(crate) fn stop_upkeep(&self) {
        if let Some(task) = self.inner.lock().upkeep.take() {
            task.abort();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(task) = self.inner.get_mut().upkeep.take() {
            task.abort();
        }
    }
}

/// Reports a run as failed when dropped armed: the statement's future was
/// dropped before it finished, and `running` must not stay set.
pub(crate) struct RunGuard<'a> {
    session: &'a Session,
    run: Option<RunId>,
}

impl<'a> RunGuard<'a> {
    pub(crate) fn new(session: &'a Session, run: RunId) -> Self {
        Self { session, run: Some(run) }
    }

    /// The run is reported by its owner.
    pub(crate) fn disarm(&mut self) {
        self.run = None;
    }
}

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        if let Some(run) = self.run.take() {
            self.session.apply(Input::StatementFinished {
                run,
                statement: String::new(),
                class: StatementClass::Read,
                step: TxnStep::None,
                origin: Origin::Internal,
                purpose: Purpose::Statement,
                ok: false,
                rows_changed: 0,
                server_rolled_back: false,
            });
        }
    }
}

/// Starts the upkeep of `conn`'s session: once a second it reports a dead
/// SSH tunnel, then ticks the core and runs what it asks for. This is the
/// only place the automatic ROLLBACK is sent.
pub(crate) fn start_upkeep(conn: &Arc<crate::Connection>) {
    let weak: Weak<crate::Connection> = Arc::downgrade(conn);
    let task = crate::runtime().spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(conn) = weak.upgrade() else { break };
            let link = conn.session.snapshot().link;
            if link == Link::Closed {
                break;
            }
            // A tunnel whose SSH session closed takes the session with it.
            if link == Link::Connected && conn.tunnel.lock().as_ref().is_some_and(|t| !t.is_alive()) {
                conn.session.apply(Input::LinkLost);
                continue;
            }
            for action in conn.session.apply(Input::Tick).actions {
                match action {
                    Action::Rollback { txn, cause } => {
                        let _ = conn.send_end(txn, TxnEnd::Rollback(cause), Origin::Internal).await;
                    }
                    Action::Ping => {
                        conn.ping().await;
                    }
                    // Only commands ask for a commit.
                    Action::Commit { .. } => {}
                }
            }
        }
    });
    conn.session.set_upkeep(task);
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
            Self::with(TxnPolicy { auto_rollback: Some(LIMIT), keep_alive: Some(Duration::from_secs(60)) })
        }

        fn with(policy: TxnPolicy) -> Self {
            let clock = ManualClock::new();
            Self { core: SessionCore::new(clock.now(), Some(Duration::from_millis(3))), clock, policy, run: 0 }
        }

        fn apply(&mut self, input: Input) -> Vec<Output> {
            self.core.apply(input, self.clock.now(), &self.policy)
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
            let mut out = self.apply(Input::StatementStarted { run });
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
            }));
            assert_eq!(self.core.snapshot().running, None);
            typed(out)
        }

        fn user(&mut self, sql: &str, engine: Engine, rows: u64) -> Vec<SessionEvent> {
            self.run(sql, engine, Origin::User, true, rows)
        }

        fn txn(&self) -> TxnInfo {
            self.core.snapshot().txn.expect("a transaction is open")
        }

        fn tick(&mut self) -> Vec<Action> {
            actions(self.apply(Input::Tick))
        }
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
        let mut h = Harness::with(TxnPolicy { auto_rollback: Some(LIMIT), keep_alive: None });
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
        h.apply(Input::StatementStarted { run: RunId(99) });
        assert!(h.tick().is_empty(), "a statement is running");
        let mut h = Harness::with(TxnPolicy { auto_rollback: None, keep_alive: None });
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
        h.apply(Input::StatementStarted { run });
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
        h.apply(Input::StatementStarted { run: RunId(50) });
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
        });
        let out = {
            h.apply(Input::StatementStarted { run: RunId(51) });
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
        h.apply(Input::StatementStarted { run: RunId(60) });
        h.apply(Input::ReconnectStarted);
        h.apply(Input::Reconnected { statement: None, announce: false, latency: None });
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
        let id = h.txn().id;
        // A statement fails and its ping finds the session dead.
        let e = typed(h.apply(Input::Ping { alive: false, rtt: None, epoch: 0 }));
        assert_eq!(e, [rolled_back(id, RollbackCause::SessionLost, 1, 5)]);
        assert_eq!(h.core.snapshot().link, Link::Lost);
        assert!(!h.core.usable());
        // Reported again by recovery: nothing more.
        assert!(typed(h.apply(Input::LinkLost)).is_empty());
        assert_eq!(h.apply(Input::Commit { txn: id }), [Output::TxnGone]);
        h.apply(Input::ReconnectStarted);
        assert_eq!(h.core.snapshot().link, Link::Reconnecting);
        assert!(!h.core.usable());
        let e = typed(h.apply(Input::Reconnected {
            statement: Some("SELECT 1".into()),
            announce: true,
            latency: Some(Duration::from_millis(7)),
        }));
        assert_eq!(e, [SessionEvent::Reconnected { statement: Some("SELECT 1".into()), lost_txn: Some(id) }]);
        let s = h.core.snapshot();
        assert_eq!((s.link, s.latency, s.txn), (Link::Connected, Some(Duration::from_millis(7)), None));
    }

    #[test]
    fn a_failed_recovery_stays_lost() {
        let mut h = Harness::new();
        h.apply(Input::LinkLost);
        h.apply(Input::ReconnectStarted);
        let e = typed(h.apply(Input::ReconnectFailed { message: "refused".into(), announce: true }));
        assert_eq!(e, [SessionEvent::ReconnectFailed { message: "refused".into() }]);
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
        assert!(typed(h.apply(Input::ReconnectFailed { message: "x".into(), announce: false })).is_empty());
        assert_eq!(h.core.snapshot().link, Link::Connected);
        assert_eq!(h.txn().id, id);
        // Success replaces the session; its transaction is gone, unannounced.
        h.apply(Input::ReconnectStarted);
        let e = typed(h.apply(Input::Reconnected { statement: None, announce: false, latency: None }));
        assert_eq!(e, [rolled_back(id, RollbackCause::SessionLost, 0, 0)]);
        assert_eq!(h.core.snapshot().latency, Some(Duration::from_millis(3)), "kept");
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
        h.apply(Input::StatementStarted { run });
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
        let out = h.apply(Input::Ping { alive: true, rtt: Some(Duration::from_millis(12)), epoch: 0 });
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
        h.apply(Input::StatementStarted { run: RunId(77) });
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
        });
        h.apply(Input::Ping { alive: false, rtt: None, epoch: 0 });
        assert_eq!(h.core.snapshot().link, Link::Lost);
        // No keep-alive at all.
        let mut h = Harness::with(TxnPolicy::default());
        h.advance(Duration::from_secs(3600));
        assert!(h.tick().is_empty());
    }

    #[test]
    fn every_change_bumps_rev_and_ends_with_state() {
        let mut h = Harness::new();
        let out = h.apply(Input::StatementStarted { run: RunId(1) });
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
        });
        assert!(matches!(&out[0], Output::Event(SessionEvent::TxnOpened(_))));
        assert!(matches!(&out[1], Output::Event(SessionEvent::State(s)) if s.rev == 2 && s.txn.is_some() && s.running.is_none()));
        // No change, no State.
        assert_eq!(h.apply(Input::LogAppended { seq: 4 }), [Output::Event(SessionEvent::LogAppended { seq: 4 })]);
        assert!(h.apply(Input::Tick).is_empty());
        assert!(h.apply(Input::Ping { alive: true, rtt: None, epoch: 0 }).is_empty());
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
        let session = Session::new(TxnPolicy { auto_rollback: Some(LIMIT), keep_alive: None }, clock.clone(), None);
        let mut a = session.subscribe();
        assert!(matches!(a.try_recv(), Some(SessionEvent::State(s)) if s.rev == 0 && s.link == Link::Connected));
        let (run, ()) = session.start_run(|| ());
        assert_eq!(session.start_run(|| ()).0, RunId(run.get() + 1));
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
}
