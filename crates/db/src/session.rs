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

use crate::gate::{ConfirmToken, GateState, Reason, Source};
use crate::{ConnectionProfile, Engine, Origin, ReconnectMode, StatementClass};

// ---------------------------------------------------------------------------
// Ids
// ---------------------------------------------------------------------------

/// The `TxnId` and `RunId` counters of one connection, shared by all its
/// sessions, so an id never appears in two sessions.
#[derive(Debug, Default)]
pub struct IdSource {
    txn: AtomicU64,
    run: AtomicU64,
}

impl IdSource {
    pub(crate) fn next_txn(&self) -> TxnId {
        TxnId(self.txn.fetch_add(1, Ordering::Relaxed) + 1)
    }

    pub(crate) fn next_run(&self) -> RunId {
        RunId(self.run.fetch_add(1, Ordering::Relaxed) + 1)
    }
}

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

/// One session of a connection: 1 at connect, +1 every time a reconnect
/// (the user's or Jnana's) replaces it. A transaction, a confirmation or a
/// question about the session belongs to one epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Epoch(u64);

impl Epoch {
    /// The session opened at connect.
    pub const FIRST: Epoch = Epoch(1);

    pub fn get(self) -> u64 {
        self.0
    }

    fn next(self) -> Epoch {
        Epoch(self.0 + 1)
    }
}

impl fmt::Display for Epoch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Epoch {
    /// Test-only: an `Epoch` with value `n`, for tests that stand in for a session.
    pub fn for_test(n: u64) -> Self {
        Self(n)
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
    /// The server has writes in this transaction that the parser could not
    /// see (dynamic SQL, a function behind a SELECT; phase 14n).
    uncounted: bool,
    /// PostgreSQL: a statement failed in this transaction block, so the
    /// server ignores everything until it ends; only ROLLBACK (or ROLLBACK
    /// TO a savepoint) works, and COMMIT rolls back (protocol status `E`).
    aborted: bool,
}

impl Writes {
    /// PostgreSQL: the transaction is aborted (a statement failed in it).
    /// Only ROLLBACK, or ROLLBACK TO a savepoint, works; COMMIT would roll
    /// it back.
    pub fn aborted(&self) -> bool {
        self.aborted
    }

    /// The statements counted. With [`Writes::uncounted`], the server holds
    /// more than these.
    pub fn len(&self) -> usize {
        self.len
    }

    /// The server says this transaction has writes that were not counted
    /// (phase 14n): show "writes not counted" instead of a number.
    pub fn uncounted(&self) -> bool {
        self.uncounted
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

    /// Back to the first `len` writes (a `ROLLBACK TO SAVEPOINT`). The list
    /// is copied, not truncated in place: snapshots taken before still hold
    /// the longer one.
    fn rewind(&mut self, len: usize) {
        if len < self.len {
            let kept = self.list.lock()[..len].to_vec();
            self.list = Arc::new(Mutex::new(kept));
            self.len = len;
        }
    }
}

/// What the open transaction had counted when a savepoint was set, to
/// restore on `ROLLBACK TO SAVEPOINT` (phase 14e: a dry run's writes never
/// count).
#[derive(Debug, Clone, PartialEq, Eq)]
struct SavepointMark {
    txn: TxnId,
    /// Upper-cased, as the statement's words read it.
    name: String,
    writes: usize,
    rows_changed: u64,
    pending_ddl: usize,
}

/// What a successful savepoint statement does to the counts.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SavepointOp {
    Set(String),
    RollbackTo(String),
    Release(String),
}

impl SavepointOp {
    /// `SAVEPOINT x`, `ROLLBACK [WORK | TRANSACTION] TO [SAVEPOINT] x`,
    /// `RELEASE [SAVEPOINT] x`; `None` for any other statement.
    fn of(stmt: &str) -> Option<Self> {
        let w = crate::safety::words_by(stmt, &crate::sql::LexRules::STANDARD);
        let mut it = w.into_iter().peekable();
        let first = it.next()?;
        fn skip(it: &mut std::iter::Peekable<std::vec::IntoIter<String>>, words: &[&str]) {
            while it.peek().is_some_and(|x| words.contains(&x.as_str())) {
                it.next();
            }
        }
        match first.as_str() {
            "SAVEPOINT" => {}
            "ROLLBACK" => {
                skip(&mut it, &["WORK", "TRANSACTION"]);
                if it.next()? != "TO" {
                    return None;
                }
                skip(&mut it, &["SAVEPOINT"]);
            }
            "RELEASE" => skip(&mut it, &["SAVEPOINT"]),
            _ => return None,
        }
        let name = it.next()?;
        Some(match first.as_str() {
            "SAVEPOINT" => SavepointOp::Set(name),
            "ROLLBACK" => SavepointOp::RollbackTo(name),
            _ => SavepointOp::Release(name),
        })
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Writes {
    /// Test-only: writes holding `stmts`, for tests that stand in for a session.
    pub fn for_test(stmts: Vec<String>) -> Self {
        let len = stmts.len();
        Self { list: Arc::new(Mutex::new(stmts)), len, uncounted: false, aborted: false }
    }

    /// Test-only: the same writes, in an aborted transaction (PostgreSQL).
    pub fn with_aborted(mut self) -> Self {
        self.aborted = true;
        self
    }

    /// Test-only: the same writes, with the server's uncounted writes.
    pub fn with_uncounted(mut self) -> Self {
        self.uncounted = true;
        self
    }
}

impl PartialEq for Writes {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len
            && self.uncounted == other.uncounted
            && self.aborted == other.aborted
            && (Arc::ptr_eq(&self.list, &other.list) || self.to_vec() == other.to_vec())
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
    /// The session it runs in.
    pub epoch: Epoch,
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
    /// The server holds writes the parser could not count (phase 14n); see
    /// [`Writes::uncounted`].
    pub fn uncounted(&self) -> bool {
        self.writes.uncounted()
    }

    /// PostgreSQL: a statement failed in the transaction, so only ROLLBACK
    /// (or ROLLBACK TO a savepoint) works and COMMIT would roll it back;
    /// see [`Writes::aborted`].
    pub fn aborted(&self) -> bool {
        self.writes.aborted()
    }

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
    /// The current session.
    pub epoch: Epoch,
    /// The user's session settings (`SET …`, `USE …`, `ALTER SESSION …`)
    /// the last reconnect did not restore, until replayed or dismissed.
    pub not_restored: Vec<String>,
}

/// A transaction a lost session took with it (the server rolled it back).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostTxn {
    pub id: TxnId,
    pub statements: usize,
    pub rows_changed: u64,
    pub writes: Writes,
}

impl LostTxn {
    fn of(t: &TxnInfo) -> Self {
        Self { id: t.id, statements: t.writes.len(), rows_changed: t.rows_changed, writes: t.writes.clone() }
    }
}

/// The statement that was running when the link dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InFlight {
    /// In autocommit, or the COMMIT itself: it may or may not have taken effect.
    Unknown { statement: String },
    /// Inside an open transaction (not the statement ending it): undone with it.
    RolledBack { statement: String, txn: TxnId },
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
    /// The session ended (lost or closed) while `statement` was committing
    /// `txn`: it may or may not be committed. Published instead of
    /// `TxnRolledBack` / `TxnCommitted`, never with either; before
    /// `SessionLost` when the session was lost. Nothing in `txn` should be
    /// shown as committed or as rolled back.
    TxnOutcomeUnknown { txn: LostTxn, statement: String },
    /// User DDL that succeeded, from its classification at execution.
    DdlExecuted { statement: String },
    /// A statement of this connection entered the `ActivityLog`.
    LogAppended { seq: u64 },
    /// The session was found lost; published once, when the loss is found,
    /// after the lost transaction's `TxnRolledBack { SessionLost }` (or its
    /// `TxnOutcomeUnknown`). `epoch`: the session that was lost. When
    /// `in_flight` is [`InFlight::Unknown`] and `txn` is set, the in-flight
    /// statement was committing `txn`: it may or may not be committed (no
    /// rollback is published for it). `settings`: the user's session
    /// settings it held; `temp_objects`: its temporary tables.
    SessionLost {
        epoch: Epoch,
        txn: Option<LostTxn>,
        in_flight: Option<InFlight>,
        settings: Vec<String>,
        temp_objects: Vec<String>,
    },
    /// A fresh session replaced the old one (Jnana's recovery or the user's
    /// Reconnect). `not_restored`: the user's settings the old session held,
    /// which the reconnect did not run again (see
    /// [`crate::Connection::replay_settings`]).
    Reconnected { epoch: Epoch, not_restored: Vec<String> },
    /// Reconnecting after a loss failed; the session stays lost.
    ReconnectFailed { message: String },
}

/// Why [`crate::Connection::commit`] / [`crate::Connection::rollback`] failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TxnError {
    /// The transaction is no longer the open one (it ended, or is ending);
    /// nothing was sent.
    Gone,
    /// The session `epoch` was lost or replaced with the transaction open:
    /// the server rolled it back; nothing was sent.
    Lost { txn: TxnId, epoch: Epoch },
    /// The server refused the COMMIT / ROLLBACK.
    Failed(String),
}

impl fmt::Display for TxnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TxnError::Gone => f.write_str("This transaction already ended."),
            // TODO(mockup 3.0): copy to approve (decision D11).
            TxnError::Lost { .. } => f.write_str(
                "This transaction was lost with its session, and the server rolled it back. Nothing was committed.",
            ),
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

/// The profile's timers and reconnect rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TxnPolicy {
    /// An open transaction rolls back after this long without a statement.
    pub auto_rollback: Option<Duration>,
    /// Ping an idle session this often.
    pub keep_alive: Option<Duration>,
    /// Whether a lost session reconnects by itself on its next use.
    pub reconnect: ReconnectMode,
}

impl TxnPolicy {
    pub fn of(profile: &ConnectionProfile) -> Self {
        Self { auto_rollback: profile.auto_rollback, keep_alive: profile.keep_alive, reconnect: profile.reconnect }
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
    /// The step by the engine's rules in autocommit mode (see
    /// [`TxnStep::with`]).
    pub fn of(stmt: &str, engine: Engine) -> Self {
        Self::with(stmt, engine, false)
    }

    /// The step of `stmt` on a session where `autocommit_off` (MySQL on a
    /// confirm-commits connection, decision D8). Beyond the engine's own
    /// rules ([`TxnStep::explicit`]):
    /// - on Oracle, any successful write opens a transaction (PL/SQL
    ///   blocks, `CALL`, unknown statements), since nothing autocommits;
    /// - on MySQL with autocommit off, a write, or a session statement that
    ///   reads tables (`SET @x = (SELECT f())`), opens one too.
    pub fn with(stmt: &str, engine: Engine, autocommit_off: bool) -> Self {
        engine.dialect().txn_step(stmt, autocommit_off)
    }

    /// The step by the statement's own words (the dialects' shared core).
    /// `begin_commits`: BEGIN / START TRANSACTION commits an open
    /// transaction first (MySQL); `chains`: `COMMIT AND CHAIN` and `ROLLBACK
    /// AND CHAIN` open the next one.
    pub(crate) fn explicit(stmt: &str, effect: crate::sql::TxnEffect, begin_commits: bool, chains: bool) -> Self {
        let chained = || {
            let w = crate::sql::leading_keywords(stmt, 8);
            w.windows(2).any(|p| p[0] == "AND" && p[1] == "CHAIN")
        };
        match effect {
            crate::sql::TxnEffect::Opens if begin_commits => TxnStep::CommitsAndOpens,
            crate::sql::TxnEffect::Opens => TxnStep::Opens,
            crate::sql::TxnEffect::None => TxnStep::None,
            crate::sql::TxnEffect::Closes => match crate::sql::first_keyword(stmt).as_str() {
                "ROLLBACK" if chains && chained() => TxnStep::RollsBackAndOpens,
                "ROLLBACK" | "ABORT" => TxnStep::RollsBack,
                "COMMIT" if chains && chained() => TxnStep::CommitsAndOpens,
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
    /// A statement of a [`crate::gate::Guard`] around a user statement
    /// (`BEGIN READ ONLY` … `ROLLBACK`): it moves nothing but the clock.
    Guard,
    /// The COMMIT / ROLLBACK that ends `txn` (after [`Input::Commit`],
    /// [`Input::Rollback`] or [`Action::Rollback`]).
    End { txn: TxnId, end: TxnEnd },
}

/// What the server said about the session's transaction right after a
/// statement (phase 14n), read with [`ServerTxn::query`] on the same
/// connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerTxn {
    /// No transaction on the server: on PostgreSQL no transaction block
    /// (issue #111: not "no transaction id yet"); on MySQL no InnoDB
    /// transaction; on Oracle none that has written (Oracle has no BEGIN,
    /// and a write that changed nothing leaves nothing to commit).
    None,
    /// A transaction is open; `wrote` when it has changed rows.
    Open { wrote: bool },
    /// PostgreSQL: the transaction block is aborted (a statement failed in
    /// it; the protocol's status `E`): the check itself was refused with
    /// SQLSTATE 25P02. Only ROLLBACK works; COMMIT rolls back.
    Aborted,
}

impl ServerTxn {
    /// The statement that asks, per engine. One row, one column:
    /// - PostgreSQL: `wrote` when the transaction has an id
    ///   (`txid_current_if_assigned()`, 10+; still there in 13+, where
    ///   `pg_current_xact_id_if_assigned()` is its new name), else `open`
    ///   when a transaction block is open, else null. An id is assigned
    ///   only on the first change, so a block after BEGIN with only reads
    ///   or an UPDATE that matched nothing has none (issue #111). The block
    ///   test: this query is sent alone in the simple protocol, so outside
    ///   a block its own implicit transaction starts with it and `now()`
    ///   equals `statement_timestamp()` exactly; inside one `now()` is the
    ///   BEGIN's time, a round trip or more earlier. (sqlx keeps the
    ///   ReadyForQuery status private, so the protocol's own answer is out
    ///   of reach.)
    /// - MariaDB: `@@in_transaction` (1 while a transaction is open), which
    ///   any user may read and which touches no table, so the statement's
    ///   warnings stay. It says nothing about writes, so an open answer is
    ///   "open, not written" (as counted);
    /// - MySQL: not asked (`None`). Its only answers need privileges an
    ///   ordinary user lacks (`information_schema.innodb_trx` needs PROCESS),
    ///   and a probe must never need more than the user's own statement;
    /// - Oracle: the local transaction id, null when none is open.
    ///
    /// `server_version`: the server's version string (MariaDB says so).
    pub fn query(engine: Engine, server_version: &str) -> Option<&'static str> {
        match engine {
            Engine::Postgres => Some(
                "SELECT CASE WHEN txid_current_if_assigned() IS NOT NULL THEN 'wrote' \
                 WHEN now() <> statement_timestamp() THEN 'open' END",
            ),
            Engine::MySql if server_version.to_ascii_lowercase().contains("mariadb") => Some("SELECT @@in_transaction"),
            Engine::MySql => None,
            Engine::Oracle => Some("SELECT DBMS_TRANSACTION.LOCAL_TRANSACTION_ID FROM dual"),
        }
    }

    /// The answer to [`ServerTxn::query`]: `first` is the first row's first
    /// cell, `None` when there was no row or it was null.
    pub fn read(engine: Engine, first: Option<&str>) -> Self {
        match (engine, first.map(str::trim)) {
            (_, None) | (_, Some("")) => ServerTxn::None,
            // MariaDB's @@in_transaction.
            (Engine::MySql, Some("0")) => ServerTxn::None,
            (Engine::MySql, Some(_)) => ServerTxn::Open { wrote: false },
            (Engine::Postgres, Some("open")) => ServerTxn::Open { wrote: false },
            (Engine::Postgres | Engine::Oracle, Some(_)) => ServerTxn::Open { wrote: true },
        }
    }

    /// Whether to ask after a statement: not after a plain read that ran
    /// outside a transaction (so ordinary SELECTs pay nothing), and only for
    /// the user's statements ([`Purpose::Statement`]).
    pub fn worth_asking(class: StatementClass, step: TxnStep, purpose: Purpose, txn_open: bool) -> bool {
        purpose == Purpose::Statement && !(class == StatementClass::Read && step == TxnStep::None && !txn_open)
    }
}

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
    /// Once a second, from the upkeep task.
    Tick,
    /// Session `epoch` is gone (a dead SSH tunnel, a failed statement's
    /// ping), with the statement that was running on it, if any.
    LinkLost { in_flight: Option<InFlight>, epoch: Epoch },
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
    ReconnectFailed { message: String, announce: bool },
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
    /// A `ROLLBACK TO SAVEPOINT` took the open transaction's counts back to
    /// none: the server keeps its transaction id, which then says nothing
    /// about uncounted writes (phase 14n).
    rewound_empty: Option<TxnId>,
    latency: Option<Duration>,
    /// The connection's id counters (shared by its sessions).
    ids: Arc<IdSource>,
    /// The transaction a COMMIT / ROLLBACK was asked for and not finished.
    ending: Option<TxnId>,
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
}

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
            in_flight: Vec::new(),
            epoch: Epoch::FIRST,
            pending_ddl: Vec::new(),
            savepoints: Vec::new(),
            rewound_empty: None,
            latency,
            ids,
            ending: None,
            lost_txns: Vec::new(),
            settings: Vec::new(),
            temp_objects: Vec::new(),
            not_restored: Vec::new(),
            state_pin: None,
            last_used: now,
            last_ping: now,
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

    /// The session as the gate sees it.
    pub fn gate_state(&self) -> GateState {
        GateState {
            epoch: self.epoch,
            txn: self.txn.as_ref().map(|t| t.id),
            open: self.txn.as_ref().map(|t| (t.writes.len(), t.uncounted())),
        }
    }

    pub fn link(&self) -> Link {
        self.link
    }

    /// The current session's epoch: +1 each time a reconnect replaces it.
    pub fn epoch(&self) -> Epoch {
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
                    self.finished(statement, class, step, origin, purpose, ok, rows_changed, server_rolled_back, now, policy, &mut out);
                    if let Some(server) = server
                        && purpose == Purpose::Statement
                    {
                        self.merge_server(server, before, now, policy, &mut out);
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
            Input::Tick => {
                if let Some(action) = self.tick(now, policy) {
                    out.push(Output::Action(action));
                }
            }
            Input::LinkLost { epoch, .. } if epoch != self.epoch => {}
            Input::LinkLost { in_flight, .. } => self.lose(in_flight, policy, &mut out),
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
            Input::Reconnected { latency } => {
                // The old session took its transaction with it.
                let committing = self.committing();
                if let Some(id) = self.end_with_session(committing, &mut out) {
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
                // Closed under a COMMIT still running (the close's drain ran
                // out): its outcome is unknown, not rolled back.
                let committing = self.committing();
                self.end_with_session(committing, &mut out);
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
            TxnStep::Opens | TxnStep::None => self.touch(now, policy),
        }
        if matches!(step, TxnStep::Opens | TxnStep::None)
            && matches!(class, StatementClass::Write | StatementClass::Ddl)
            && let Some(txn) = &mut self.txn
        {
            txn.writes.push(statement.clone());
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
    /// - outside a transaction, nothing.
    ///
    /// COMMIT, ROLLBACK and a lost session clear them all.
    fn savepoint_step(&mut self, statement: &str) {
        let Some(txn) = &mut self.txn else {
            self.savepoints.clear();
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
                writes: txn.writes.len(),
                rows_changed: txn.rows_changed,
                pending_ddl: self.pending_ddl.len(),
            }),
            SavepointOp::RollbackTo(name) => {
                if let Some(i) = latest(&self.savepoints, &name) {
                    self.savepoints.truncate(i + 1);
                    let m = &self.savepoints[i];
                    // PostgreSQL: rolling back to a savepoint ends the abort.
                    txn.writes.aborted = false;
                    txn.writes.rewind(m.writes);
                    txn.rows_changed = m.rows_changed;
                    self.pending_ddl.truncate(m.pending_ddl);
                    if m.writes == 0 && !txn.writes.uncounted {
                        self.rewound_empty = Some(id);
                    }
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
    ///   [`Writes::uncounted`]. Not right after a rollback to a savepoint
    ///   took the counts back to none: the server keeps the transaction id;
    /// - **open, wrote, writes counted:** as counted;
    /// - **open without writes** (MySQL: a read in an open transaction): as
    ///   counted;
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
                let rewound = self.rewound_empty;
                if let Some(t) = &mut self.txn
                    && t.writes.is_empty()
                    && rewound != Some(t.id)
                {
                    t.writes.uncounted = true;
                }
            }
            ServerTxn::Open { wrote: false } => {}
            ServerTxn::None => {
                let Some(t) = &self.txn else { return };
                if t.writes.is_empty() && !t.writes.uncounted {
                    return;
                }
                let id = t.id;
                if before == Some(id) {
                    self.end_txn(TxnEnd::Commit, out);
                } else {
                    out.retain(|o| !matches!(o, Output::Event(SessionEvent::TxnOpened(x)) if *x == id));
                    self.savepoints.clear();
                    self.rewound_empty = None;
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
        self.rewound_empty = None;
        let id = self.ids.next_txn();
        self.txn = Some(TxnInfo {
            id,
            epoch: self.epoch,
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
    /// How a COMMIT that ran ends the open transaction: committed, or, in an
    /// aborted PostgreSQL block (where the server answers COMMIT with
    /// ROLLBACK), rolled back by the server.
    fn commit_end(&self) -> TxnEnd {
        if self.txn.as_ref().is_some_and(|t| t.writes.aborted) { TxnEnd::Rollback(RollbackCause::Server) } else { TxnEnd::Commit }
    }

    fn end_txn(&mut self, end: TxnEnd, out: &mut Vec<Output>) -> Option<TxnId> {
        self.savepoints.clear();
        self.rewound_empty = None;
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
        let txn = self.txn.as_ref().map(LostTxn::of);
        // The statement in flight as its own run found it; else (found lost
        // by a ping, the link check, a closed tunnel) the one this session
        // knows is committing its transaction, if any.
        let in_flight = in_flight.or_else(|| self.committing().map(|statement| InFlight::Unknown { statement }));
        // The statement in flight was the one committing the open
        // transaction: it may or may not be committed. The transaction is
        // gone from this session either way, but it is not reported (or
        // remembered) as rolled back: its outcome stays unknown.
        let committing = match &in_flight {
            Some(InFlight::Unknown { statement }) if self.txn.is_some() => Some(statement.clone()),
            _ => None,
        };
        if let Some(id) = self.end_with_session(committing, out) {
            self.remember_lost(id);
        }
        self.ending = None;
        self.pending_ddl.clear();
        out.push(Output::Event(SessionEvent::SessionLost {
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
        self.in_flight.iter().rev().find(|(_, epoch, commits)| *epoch == self.epoch && commits.is_some())?.2.clone()
    }

    /// The server session ended (lost, replaced or closed) with the open
    /// transaction: the server rolled it back, unless `committing` (a
    /// statement committing it) was in flight, whose outcome is unknown:
    /// then [`SessionEvent::TxnOutcomeUnknown`], never a rollback. The one
    /// rule for every way a session ends. The id when it rolled back.
    fn end_with_session(&mut self, committing: Option<String>, out: &mut Vec<Output>) -> Option<TxnId> {
        match committing {
            Some(statement) if self.txn.is_some() => {
                let t = self.txn.take()?;
                self.savepoints.clear();
                self.rewound_empty = None;
                if self.ending == Some(t.id) {
                    self.ending = None;
                }
                self.pending_ddl.clear();
                out.push(Output::Event(SessionEvent::TxnOutcomeUnknown { txn: LostTxn::of(&t), statement }));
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
    /// The named transaction was lost with this session.
    pub lost: Option<Epoch>,
}

// ---------------------------------------------------------------------------
// Confirmation tokens
// ---------------------------------------------------------------------------

/// How long a confirmation stays valid.
pub const CONFIRM_TTL: Duration = Duration::from_secs(120);
/// Tokens kept per connection; the oldest is dropped first.
const MAX_TOKENS: usize = 8;

#[derive(Debug, Clone)]
struct Issued {
    script_hash: u64,
    source: Source,
    reasons: Vec<Reason>,
    state: GateState,
    expires: Instant,
}

/// The confirmations a session has issued (kept apart from the core: they
/// are not session state anyone subscribes to). A token is valid for the
/// same exact script, source, session (epoch) and transaction, before it
/// expires, and covers exactly the reasons it was issued for.
#[derive(Debug, Default)]
pub struct TokenBook {
    issued: Vec<(u64, Issued)>,
}

impl TokenBook {
    /// Records a confirmation of `reasons` under `id` (random) and returns
    /// its token.
    pub fn issue(
        &mut self,
        id: u64,
        script_hash: u64,
        source: Source,
        reasons: Vec<Reason>,
        state: GateState,
        now: Instant,
    ) -> ConfirmToken {
        if self.issued.len() >= MAX_TOKENS {
            self.issued.remove(0);
        }
        self.issued.push((id, Issued { script_hash, source, reasons, state, expires: now + CONFIRM_TTL }));
        ConfirmToken(id)
    }

    /// Consumes `token`, valid or not. The reasons it covers when it is
    /// valid for this run; `None` otherwise.
    pub fn take(
        &mut self,
        token: ConfirmToken,
        script_hash: u64,
        source: Source,
        state: GateState,
        now: Instant,
    ) -> Option<Vec<Reason>> {
        let at = self.issued.iter().position(|(id, _)| *id == token.0)?;
        let (_, issued) = self.issued.remove(at);
        (issued.script_hash == script_hash && issued.source == source && issued.state == state && now < issued.expires)
            .then_some(issued.reasons)
    }
}

/// A 64-bit SipHash of the exact script text.
pub(crate) fn script_hash(statements: &[String]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    statements.hash(&mut h);
    h.finish()
}

/// A token id nobody can guess.
fn random_id() -> u64 {
    let b = *uuid::Uuid::new_v4().as_bytes();
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

struct Inner {
    core: SessionCore,
    tokens: TokenBook,
    subscribers: Vec<mpsc::UnboundedSender<SessionEvent>>,
    upkeep: Option<tokio::task::JoinHandle<()>>,
}

/// Where a session's events also go (its connection's merged stream),
/// called under the session's lock (lock order: session, then fanout).
pub(crate) type Publish = Arc<dyn Fn(&SessionEvent) + Send + Sync>;

pub(crate) struct Session {
    inner: Mutex<Inner>,
    clock: Arc<dyn Clock>,
    policy: TxnPolicy,
    ids: Arc<IdSource>,
    publish: Option<Publish>,
}

impl Session {
    #[cfg(test)]
    pub(crate) fn new(policy: TxnPolicy, clock: Arc<dyn Clock>, latency: Option<Duration>) -> Self {
        Self::with(policy, clock, latency, Arc::default(), None)
    }

    /// A session of a connection: ids from the connection's `ids`, events
    /// also to `publish`.
    pub(crate) fn with(
        policy: TxnPolicy,
        clock: Arc<dyn Clock>,
        latency: Option<Duration>,
        ids: Arc<IdSource>,
        publish: Option<Publish>,
    ) -> Self {
        let core = SessionCore::with_ids(clock.now(), latency, ids.clone());
        Self {
            inner: Mutex::new(Inner { core, tokens: TokenBook::default(), subscribers: Vec::new(), upkeep: None }),
            clock,
            policy,
            ids,
            publish,
        }
    }

    /// Runs `f` with the current snapshot under the session's lock (a
    /// subscriber of the connection reads every session's state this way).
    pub(crate) fn with_snapshot<R>(&self, f: impl FnOnce(&SessionSnapshot) -> R) -> R {
        let inner = self.inner.lock();
        f(&inner.core.snapshot())
    }

    /// Whether `run` is the statement running on the session now, read
    /// under its lock (a cancel goes only to the run that asked).
    pub(crate) fn is_running(&self, run: RunId) -> bool {
        self.inner.lock().core.in_flight.iter().any(|(r, _, _)| *r == run)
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
        let was_closed = inner.core.link() == Link::Closed;
        let outputs = inner.core.apply(input, now, &self.policy);
        let mut applied = Applied::default();
        for output in outputs {
            match output {
                Output::Event(e) => {
                    if !was_closed && let Some(publish) = &self.publish {
                        publish(&e);
                    }
                    inner.subscribers.retain(|s| s.send(e.clone()).is_ok())
                }
                Output::Action(a) => applied.actions.push(a),
                Output::TxnGone => applied.gone = true,
                Output::TxnLost { epoch } => applied.lost = Some(epoch),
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

    /// See [`SessionCore::state_pin`].
    pub(crate) fn state_pin(&self) -> Option<String> {
        self.inner.lock().core.state_pin().map(str::to_string)
    }

    /// See [`SessionCore::pin_state`].
    pub(crate) fn pin_state(&self, reason: String) {
        self.inner.lock().core.pin_state(reason);
    }

    pub(crate) fn usable(&self) -> bool {
        self.inner.lock().core.usable()
    }

    pub(crate) fn gate_state(&self) -> GateState {
        self.inner.lock().core.gate_state()
    }

    /// Records a confirmation and returns its token (see [`TokenBook`]).
    pub(crate) fn issue_token(&self, hash: u64, source: Source, reasons: Vec<Reason>, state: GateState) -> ConfirmToken {
        let now = self.clock.now();
        self.inner.lock().tokens.issue(random_id(), hash, source, reasons, state, now)
    }

    /// Consumes `token`; the reasons it covers when valid (see [`TokenBook::take`]).
    pub(crate) fn take_token(&self, token: ConfirmToken, hash: u64, source: Source, state: GateState) -> Option<Vec<Reason>> {
        let now = self.clock.now();
        self.inner.lock().tokens.take(token, hash, source, state, now)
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
    /// Starts a run on the current session and picks its backend under one
    /// lock. `None` (nothing started) when `expect` names an epoch the
    /// session has moved past: the run was approved for an earlier session.
    /// `commits`: the statement, when it commits the open transaction
    /// ([`Input::StatementStarted`]).
    pub(crate) fn start_run<R>(
        &self,
        expect: Option<Epoch>,
        commits: Option<String>,
        target: impl FnOnce() -> R,
    ) -> Option<(RunId, Epoch, R)> {
        let mut inner = self.inner.lock();
        if expect.is_some_and(|e| e != inner.core.epoch()) {
            return None;
        }
        let run = self.ids.next_run();
        self.apply_locked(&mut inner, Input::StatementStarted { run, commits });
        Some((run, inner.core.epoch(), target()))
    }

    /// The current epoch with `target()` (the backend), read under one lock,
    /// for a ping to report with [`Input::Ping`].
    pub(crate) fn current<R>(&self, target: impl FnOnce() -> R) -> (Epoch, R) {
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
                server: None,
            });
        }
    }
}

/// Starts the upkeep of one user session: once a second it reports a dead
/// SSH tunnel, then ticks the core and runs what it asks for. This is the
/// only place the automatic ROLLBACK is sent (it takes the session's run
/// lock, so it never slips between a run's statements).
pub(crate) fn start_upkeep(user: &Arc<crate::UserSession>) {
    let weak: Weak<crate::UserSession> = Arc::downgrade(user);
    let task = crate::runtime().spawn(async move {
        // The loss checks run on their own clock, beside the tick's
        // ROLLBACK and ping: neither a run holding the run lock nor a tick
        // action waiting on the server ever holds them up (QA Run 12: an
        // idle terminal's killed session went unnoticed for minutes).
        tokio::join!(watch_link(weak.clone()), tick_upkeep(weak));
    });
    user.actor.set_upkeep(task);
}

/// Once a second, for a Connected session: a tunnel whose SSH session
/// closed, or a server that closed the session's connection (the session
/// killed, the server restarted), marks it lost. Nothing is sent: the
/// server's close is read from the socket's TCP state, and only while no
/// statement is on it (`SessionDriver::peer_closed`). Marked lost only; the
/// next use reconnects (Automatic). Worst case about a second.
async fn watch_link(weak: Weak<crate::UserSession>) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let Some(user) = weak.upgrade() else { break };
        let link = user.actor.snapshot().link;
        if link == Link::Closed {
            break;
        }
        // Two states, two mechanisms (keep both; don't drop this guard to
        // "speed up" detection):
        // - idle (no statement on the session): this check, about a second;
        // - a statement in flight: that statement's own `send()`, which sees
        //   the failure and reports the loss with what it was doing
        //   (`InFlight`: a COMMIT's outcome unknown, a write rolled back).
        //   Marking the session lost from here instead, without knowing the
        //   statement, could report a COMMIT that landed (or may have) as
        //   rolled back.
        if link != Link::Connected || user.actor.snapshot().running.is_some() {
            continue;
        }
        let tunnel_gone = !user.shared.transport_alive();
        if tunnel_gone || user.backend().peer_closed() == Some(true) {
            let epoch = user.actor.snapshot().epoch;
            // Applied only if the session is still idle (checked under the
            // session's lock: a statement may have started meanwhile).
            user.actor.apply(Input::IdleLinkLost { epoch });
            if user.actor.snapshot().link != Link::Connected {
                log::info!(
                    "session {:?}: {}; marked lost",
                    user.id,
                    if tunnel_gone { "its SSH tunnel closed" } else { "the server closed its connection" }
                );
            }
        }
    }
}

/// Once a second: ticks the core and runs what it asks for (the idle
/// transaction's ROLLBACK, the keep-alive ping).
async fn tick_upkeep(weak: Weak<crate::UserSession>) {
    {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(user) = weak.upgrade() else { break };
            let link = user.actor.snapshot().link;
            if link == Link::Closed {
                break;
            }
            // Decided under the run lock: a run waiting for it can't use the
            // transaction between the idle check and its rollback. A busy
            // session is in use, so it needs neither this tick's rollback nor
            // its ping.
            let Ok(_lock) = user.run_lock.try_lock() else { continue };
            for action in user.actor.apply(Input::Tick).actions {
                match action {
                    Action::Rollback { txn, cause } => {
                        let _ = user.send_end(txn, TxnEnd::Rollback(cause), Origin::Internal).await;
                    }
                    Action::Ping => {
                        user.ping().await;
                    }
                    // Only commands ask for a commit; a lost session
                    // reconnects on its next use, never from here.
                    Action::Commit { .. } | Action::Reconnect => {}
                }
            }
        }
    }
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
        assert_eq!(e, [SessionEvent::TxnCommitted(t.id)]);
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
    fn a_real_server_side_commit_still_ends_a_begun_transaction() {
        // MySQL: Jnana's START TRANSACTION, a counted write, then a
        // procedure that commits inside: the server has no transaction any
        // more, and the 14n rule reports it committed.
        let engine = Engine::MySql;
        let mut h = Harness::new();
        h.checked_from(Origin::Internal, "START TRANSACTION", engine, true, 0, ServerTxn::None);
        let t = h.txn();
        assert_eq!(t.opened_by, TxnOrigin::Confirming);
        h.checked("UPDATE t SET a = 1", engine, true, 1, ServerTxn::Open { wrote: true });
        assert_eq!(h.checked("CALL commit_all()", engine, true, 0, ServerTxn::None), [SessionEvent::TxnCommitted(t.id)]);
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
        assert_eq!(h.checked("CALL commit_all()", engine, true, 0, ServerTxn::None), [SessionEvent::TxnCommitted(t.id)]);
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
        // A read in an open InnoDB transaction: nothing opens.
        h.checked("SELECT * FROM t FOR UPDATE", engine, true, 0, ServerTxn::Open { wrote: false });
        assert!(h.core.snapshot().txn.is_none());
        h.checked("START TRANSACTION", engine, true, 0, ServerTxn::None);
        h.checked("DELETE FROM t WHERE 1 = 0", engine, true, 0, ServerTxn::Open { wrote: false });
        assert_eq!((h.txn().writes.len(), h.txn().uncounted()), (1, false), "as counted");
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

    #[test]
    fn a_dry_run_rewound_to_nothing_is_not_uncounted() {
        let engine = Engine::Postgres;
        let mut h = Harness::new();
        h.checked("BEGIN", engine, true, 0, ServerTxn::None);
        h.checked("SAVEPOINT jnana_dry", engine, true, 0, ServerTxn::None);
        h.checked("INSERT INTO t VALUES (1)", engine, true, 1, ServerTxn::Open { wrote: true });
        h.checked("ROLLBACK TO SAVEPOINT jnana_dry", engine, true, 0, ServerTxn::Open { wrote: true });
        h.checked("RELEASE SAVEPOINT jnana_dry", engine, true, 0, ServerTxn::Open { wrote: true });
        h.checked("SELECT 1", engine, true, 0, ServerTxn::Open { wrote: true });
        let t = h.txn();
        assert_eq!((t.writes.len(), t.uncounted()), (0, false), "the server's id comes from the undone write");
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
            // The dry run: savepoint, writes, back to it, release.
            h.user("SAVEPOINT jnana_dry", engine, 0);
            h.run("UPDATE t SET a = 2", engine, Origin::Internal, true, 5);
            h.user("DELETE FROM t", engine, 3);
            let during = h.txn();
            assert_eq!((during.writes.len(), during.rows_changed), (3, 9), "{engine:?}");
            h.user("ROLLBACK TO SAVEPOINT jnana_dry", engine, 0);
            let after = h.txn();
            assert_eq!(after.id, t.id, "{engine:?}: still the same transaction");
            assert_eq!((after.writes.len(), after.rows_changed), (1, 1), "{engine:?}");
            assert_eq!(after.writes.to_vec(), ["INSERT INTO t VALUES (1)"], "{engine:?}");
            // Snapshots taken before keep what they saw.
            assert_eq!(during.writes.to_vec().len(), 3, "{engine:?}");
            assert_eq!(a.to_vec().len(), 1);
            if engine != Engine::Oracle {
                h.user("RELEASE SAVEPOINT jnana_dry", engine, 0);
            }
            // A write after the rollback counts, and old snapshots still read.
            h.user("INSERT INTO t VALUES (2)", engine, 1);
            assert_eq!((h.txn().writes.len(), h.txn().rows_changed), (2, 2), "{engine:?}");
            assert_eq!(during.writes.to_vec()[2], "DELETE FROM t");
            // Released: rolling back to it again changes nothing (the
            // server refuses it; a successful one has no mark to go to).
            if engine != Engine::Oracle {
                h.user("ROLLBACK TO SAVEPOINT jnana_dry", engine, 0);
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
        h.user("SAVEPOINT jnana_dry", engine, 0);
        h.user("CREATE TABLE dry (id int)", engine, 0);
        h.user("ROLLBACK TO SAVEPOINT jnana_dry", engine, 0);
        h.user("RELEASE SAVEPOINT jnana_dry", engine, 0);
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
        assert_eq!(SavepointOp::of("SAVEPOINT jnana_dry"), Some(Set("JNANA_DRY".into())));
        assert_eq!(SavepointOp::of("rollback to savepoint jnana_dry"), Some(RollbackTo("JNANA_DRY".into())));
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
            SessionEvent::TxnOutcomeUnknown { txn: u, statement },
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
        assert!(matches!(&e[..], [SessionEvent::TxnOutcomeUnknown { txn, statement }] if txn.id == id && statement == "COMMIT"), "{e:?}");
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
        let opened = GateState { epoch: Epoch::FIRST, txn: Some(TxnId(1)), open: Some((0, false)) };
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
