//! The session's vocabulary: the ids, the state a snapshot shows (link,
//! open transaction, writes), and what the session publishes (events and
//! transaction errors).
//!
//! Not here: how the state changes ([`super::SessionCore`]), the policy and
//! the transaction steps ([`super::policy`]), the lock, fan-out and upkeep
//! ([`super::handle`]).

use super::*;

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
pub struct TxnId(pub(super) u64);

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
pub struct RunId(pub(super) u64);

impl RunId {
    pub fn get(self) -> u64 {
        self.0
    }
}

/// One session of a connection: 1 at connect, +1 every time a reconnect
/// (the user's or Jnana's) replaces it. A transaction, a confirmation or a
/// question about the session belongs to one epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Epoch(pub(super) u64);

impl Epoch {
    /// The session opened at connect.
    pub const FIRST: Epoch = Epoch(1);

    pub fn get(self) -> u64 {
        self.0
    }

    pub(super) fn next(self) -> Epoch {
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

/// Whether a transaction on `engine` with no write counted may hold one all
/// the same: the server of MySQL and MariaDB never says whether it wrote, and
/// a write a function makes inside a SELECT isn't counted. Nothing says such
/// a one holds or lost nothing, and whatever would end it with the user's
/// work in it asks first. Only here is it decided.
pub fn zero_is_unknown(engine: crate::Engine) -> bool {
    engine == crate::Engine::MySql
}

/// Whose a statement in a transaction was: the person's or an agent's. Jnana's
/// own are neither.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Party {
    You,
    Agent(AgentParty),
}

/// An agent as a party: told apart by `key` (the client's id where known, else
/// its program's name, so that a name registered in the middle makes no second
/// party) and called `name`.
#[derive(Debug, Clone)]
pub struct AgentParty {
    pub key: Arc<str>,
    pub name: Arc<str>,
}

impl PartialEq for AgentParty {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for AgentParty {}

/// What is in the open transaction of one party. What isn't set, with no
/// write counted, means they only read in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    pub by: Party,
    /// An agent's, let go of (Release): still theirs by who wrote it, and the
    /// person's for what may be done with it.
    pub released: bool,
    /// A statement of theirs was sent in it, also one that failed.
    pub ran: bool,
    /// A write of theirs may be in it, counted or not. Never taken back by a
    /// rollback to a savepoint.
    pub wrote: bool,
    /// The server holds writes a statement of theirs made that no one counted.
    pub uncounted: bool,
    /// A statement of theirs locks rows or tables until it ends.
    pub locked: bool,
    /// They changed a setting of the session in it (PostgreSQL takes it back
    /// with a rollback).
    pub setting: bool,
    /// How much of [`Held::changes`] is an agent's own.
    pub(super) changes: u64,
}

/// One counted write: its statement, whose it was (`None`: Jnana's), whether
/// they let go of it, and the rows it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counted {
    pub sql: String,
    pub by: Option<Party>,
    pub released: bool,
    pub rows: u64,
}

/// Who the open transaction is of: facts only, with no rule in them. The
/// writes counted of each are [`Writes::counted_by`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Held {
    /// Who opened it; `None`: Jnana, for itself.
    pub opened_by: Option<Party>,
    /// One entry per party with something in it, in the order they came.
    pub shares: Vec<Share>,
    /// Goes up whenever anything that can be lost or saved is added or taken
    /// back: a permission is good for exactly one of these.
    pub(super) changes: u64,
    /// The same of the person's part alone: what a savepoint can tell its
    /// going back would take.
    pub(super) yours_changes: u64,
    /// The server has said, or may now say, that this transaction wrote
    /// (PostgreSQL and Oracle keep its id after a write that was undone): its
    /// saying so again tells nothing of the statement just run.
    pub(crate) server_wrote: bool,
    /// The cards whose word has been used.
    pub(super) spent: Vec<u64>,
}

impl Held {
    /// The person's share, when they have one.
    pub fn yours(&self) -> Option<&Share> {
        self.shares.iter().find(|s| s.by == Party::You)
    }

    /// Whether any of `by`'s part here was let go of.
    pub fn released(&self, by: &Party) -> bool {
        self.shares.iter().any(|s| &s.by == by && s.released)
    }

    /// Counts a change of `by`'s part (`None`: Jnana's, taken as the
    /// person's).
    pub(super) fn changed(&mut self, by: Option<&Party>) {
        self.changes += 1;
        match by {
            Some(agent @ Party::Agent(_)) => self.share(agent).changes += 1,
            _ => self.yours_changes += 1,
        }
    }

    /// The changes counted that aren't `agent`'s own: what spends a
    /// permission given to it. What it let go of counts among them.
    pub(super) fn changes_but(&self, agent: &Party) -> u64 {
        let own: u64 = self.shares.iter().filter(|s| &s.by == agent && !s.released).map(|s| s.changes).sum();
        self.changes - own
    }

    /// The share `by`'s next statement goes into, called by its latest name.
    pub(super) fn share(&mut self, by: &Party) -> &mut Share {
        let at = match self.shares.iter().position(|s| &s.by == by && !s.released) {
            Some(at) => at,
            None => {
                self.shares.push(Share { by: by.clone(), released: false, ran: false, wrote: false, uncounted: false, locked: false, setting: false, changes: 0 });
                self.shares.len() - 1
            }
        };
        self.shares[at].by = by.clone();
        &mut self.shares[at]
    }
}

/// The statements that changed data in a transaction, in order.
///
/// Append-only while the transaction lasts, so a snapshot shares the list
/// with the session and sees exactly the writes made when it was taken:
/// cloning is O(1), however many statements a script ran.
#[derive(Clone, Default)]
pub struct Writes {
    /// Each with whose it was, and whether they let go of it (Release).
    list: Arc<Mutex<Vec<Counted>>>,
    len: usize,
    /// Who opened the transaction and what is in it of whom.
    pub(super) held: Held,
    /// The server has writes in this transaction that the parser could not
    /// see (dynamic SQL, a function behind a SELECT; phase 14n).
    pub(super) uncounted: bool,
    /// PostgreSQL: a statement failed in this transaction block, so the
    /// server ignores everything until it ends; only ROLLBACK (or ROLLBACK
    /// TO a savepoint) works, and COMMIT rolls back (protocol status `E`).
    pub(super) aborted: bool,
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
        if i < self.len { self.list.lock().get(i).map(|w| w.sql.clone()) } else { None }
    }

    /// All of them, in order.
    pub fn to_vec(&self) -> Vec<String> {
        self.list.lock()[..self.len].iter().map(|w| w.sql.clone()).collect()
    }

    /// All of them with whose each is and the rows it changed.
    pub fn entries(&self) -> Vec<Counted> {
        self.list.lock()[..self.len].to_vec()
    }

    /// How many of the counted ones are `by`'s, let go of or not.
    pub fn counted_by(&self, by: &Party) -> usize {
        self.list.lock()[..self.len].iter().filter(|w| w.by.as_ref() == Some(by)).count()
    }

    /// The counted ones that are the person's to answer for, in order: their
    /// own, and what an agent let go of.
    pub fn counted_for_you(&self) -> Vec<String> {
        self.list.lock()[..self.len]
            .iter()
            .filter(|w| w.released || w.by == Some(Party::You))
            .map(|w| w.sql.clone())
            .collect()
    }

    pub(super) fn push(&mut self, sql: String, by: Option<Party>, rows: u64) {
        let mut list = self.list.lock();
        // A snapshot never pushes, so the list holds exactly `len` entries.
        list.truncate(self.len);
        list.push(Counted { sql, by, released: false, rows });
        self.len = list.len();
    }

    /// Every agent's share of it becomes the person's (Release).
    pub(super) fn let_go(&mut self) {
        let agents = |p: &Option<Party>| matches!(p, Some(Party::Agent(_)));
        let kept: Vec<Counted> =
            self.list.lock()[..self.len].iter().map(|w| Counted { released: w.released || agents(&w.by), ..w.clone() }).collect();
        // A copy: snapshots taken before keep what they saw.
        self.list = Arc::new(Mutex::new(kept));
        for share in &mut self.held.shares {
            share.released |= share.by != Party::You;
        }
        // One it opened and ran nothing in has a share all the same.
        if let Some(by @ Party::Agent(_)) = self.held.opened_by.clone()
            && !self.held.released(&by)
        {
            self.held.share(&by).released = true;
        }
    }

    /// Back to the first `len` writes (a `ROLLBACK TO SAVEPOINT`). The list
    /// is copied, not truncated in place: snapshots taken before still hold
    /// the longer one.
    pub(super) fn rewind(&mut self, len: usize) {
        if len < self.len {
            let kept = self.list.lock()[..len].to_vec();
            self.list = Arc::new(Mutex::new(kept));
            self.len = len;
        }
    }
}

/// What the open transaction had counted when a savepoint was set, to
/// restore on `ROLLBACK TO SAVEPOINT` (the writes undone back to it never
/// count).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SavepointMark {
    pub(super) txn: TxnId,
    /// Upper-cased, as the statement's words read it.
    pub(super) name: String,
    /// Whose it is.
    pub(super) by: Option<Party>,
    pub(super) writes: usize,
    pub(super) rows_changed: u64,
    pub(super) pending_ddl: usize,
    /// The person's changes counted by then ([`Held::yours_changes`]).
    pub(super) yours: u64,
}

/// Whether `stmt` is a `SAVEPOINT`, `ROLLBACK TO` or `RELEASE`.
pub(crate) fn is_savepoint_statement(stmt: &str) -> bool {
    SavepointOp::of(stmt).is_some()
}

/// What a successful savepoint statement does to the counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SavepointOp {
    Set(String),
    RollbackTo(String),
    Release(String),
}

impl SavepointOp {
    /// `SAVEPOINT x`, `ROLLBACK [WORK | TRANSACTION] TO [SAVEPOINT] x`,
    /// `RELEASE [SAVEPOINT] x`; `None` for any other statement.
    pub(super) fn of(stmt: &str) -> Option<Self> {
        use crate::sql::TokenKind;
        // A quoted name too, and without regard to case, as MySQL and MariaDB
        // take it: where a server tells two apart, one of yours is the one in
        // doubt.
        let w: Vec<String> = crate::safety::lexemes_by(stmt, &crate::sql::LexRules::STANDARD)
            .into_iter()
            .filter(|l| {
                matches!(l.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Function | TokenKind::Type | TokenKind::QuotedIdent)
            })
            .map(|l| l.text.trim_matches(['"', '`', '[', ']']).to_string())
            .collect();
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
        let list = stmts.into_iter().map(|sql| Counted { sql, by: None, released: false, rows: 0 }).collect();
        Self { list: Arc::new(Mutex::new(list)), len, uncounted: false, aborted: false, held: Held::default() }
    }

    /// Test-only: writes the server holds that none were counted of (a CALL,
    /// a DO or PL/SQL block).
    pub fn uncounted_for_test() -> Self {
        Self { uncounted: true, ..Self::for_test(Vec::new()) }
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
            && self.held == other.held
            && (Arc::ptr_eq(&self.list, &other.list) || {
                // One lock at a time: two snapshots compared both ways round
                // must not wait on each other.
                let mine = self.list.lock()[..self.len].to_vec();
                mine[..] == other.list.lock()[..other.len]
            })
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

    /// Who opened it and what is in it of whom.
    pub fn held(&self) -> &Held {
        &self.writes.held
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
    /// Why the newest server session that ended did; `None` while none has.
    /// Kept after a reconnect, so what that session cut off can still be told.
    pub ended: Option<super::SessionEnd>,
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
    pub(super) fn of(t: &TxnInfo) -> Self {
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
    /// An agent's own Roll back or stop of its grid edits.
    Agent,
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
    TxnOutcomeUnknown { txn: LostTxn, statement: String, end: super::SessionEnd },
    /// A statement ended `txn` itself (a procedure or block with a COMMIT or
    /// ROLLBACK of its own) and the server doesn't say how: it may or may
    /// not be committed. Never told as either.
    TxnEndedUnseen(LostTxn),
    /// PostgreSQL's `PREPARE TRANSACTION` took `txn`: neither committed nor
    /// rolled back until `COMMIT PREPARED` or `ROLLBACK PREPARED`.
    TxnPrepared(LostTxn),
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
        end: super::SessionEnd,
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
    ReconnectFailed { message: String, by: crate::connect::Speaker },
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
    /// The server took the COMMIT / ROLLBACK, and what became of the changes
    /// before it is unknown: neither a failure nor the outcome asked for.
    Unknown(String),
}

impl fmt::Display for TxnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TxnError::Gone => f.write_str("This transaction already ended."),
            // TODO(mockup 3.0): copy to approve (decision D11).
            TxnError::Lost { .. } => f.write_str(
                "This transaction was lost with its session, and the server rolls it back. Nothing was committed.",
            ),
            TxnError::Failed(e) | TxnError::Unknown(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for TxnError {}
