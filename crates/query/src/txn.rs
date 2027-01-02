//! Production commits: on a connection that confirms commits (Production,
//! always), a run that writes leaves its transaction open, and nothing is
//! committed until the user chooses Commit. Boards ProdConfirm,
//! ProdConfirmFile and ProdDDL (phase 2 canvas) and TxGuard (phase 3).
//!
//! - [`Transactions`] is a projection of each connection's open transaction,
//!   built only from the session's events (forwarded by Connections), plus
//!   what only the UI knows: which tab's run made the writes and which file
//!   statements its gutter marks. The connection tab's Uncommitted pill, the
//!   strip under the output bar and the gutter's pending marks all read it.
//!   Commit and Roll back name the transaction on screen; one that already
//!   ended is refused by the session ("This transaction already ended.").
//! - DDL that MySQL and Oracle commit at once is named by the session's
//!   gate; the tab asks with [`confirm_implicit_commit`] before it runs.
//! - [`guard`] asks before a tab or connection closes, or the session is
//!   replaced, while a transaction is open (Cancel has the default focus).
//!
//! The database side (opening the transaction around a write, `commit`,
//! `rollback`, and the automatic rollback when the time runs out) belongs
//! to `jnana-db`'s session, the only one that decides; this module never
//! sends a statement on its own and never retries anything.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EntityId, EventEmitter, FocusHandle, Global, InteractiveElement as _,
    ParentElement as _, StatefulInteractiveElement as _,
    Role, SharedString, Styled as _, Subscription, Task, Window, div, rems,
};
use jnana_ui::system::{DialogWords, Question as _};
use jnana_connections::{ConnectionRegistry, ProfileEvent, ProfileStore, RegistryEvent, SessionKey, TxnEnding};
use jnana_db::{CancelError, ConnectionProfile, Engine, RollbackCause, TxnError, TxnId, TxnInfo};

use crate::esc_stops::EscStops;

/// What a transaction's writes are called when the server holds some the
/// parser couldn't count (14n); the terminal's `prompt::NOT_COUNTED`.
pub const NOT_COUNTED: &str = "writes not counted";

/// What is said of one with no write counted where that is no proof of none
/// ([`jnana_db::zero_is_unknown`]).
pub const HOLDS_UNKNOWN: &str = "Whether it holds changes isn’t known.";

/// Whether runs on `profile` wait for Commit: every connection does.
pub fn confirms_commits(profile: &ConnectionProfile) -> bool {
    profile.confirms_commits()
}

/// "nfs-prod (Production)", or just the name when it has no marked role.
pub fn connection_label(profile: &ConnectionProfile) -> String {
    match profile.environment.filter(|e| e.is_marked()) {
        Some(env) => format!("{} ({})", profile.display_name(), env.label()),
        None => profile.display_name(),
    }
}

/// What the projection needs of a transaction: [`TxnInfo`] in the app.
pub trait TxnView: Clone + PartialEq + std::fmt::Debug {
    type Id: Copy + Eq + std::fmt::Debug;
    fn id(&self) -> Self::Id;
    /// Statements that changed data, in order.
    fn writes(&self) -> Vec<String>;
    fn write_count(&self) -> usize;
    fn first_write(&self) -> Option<String>;
    fn rows_changed(&self) -> u64;
    fn deadline(&self) -> Option<Instant>;
    /// The server holds writes the parser could not count (phase 14n):
    /// dynamic SQL, a function behind a SELECT.
    fn uncounted(&self) -> bool {
        false
    }
    /// PostgreSQL: a statement failed in it, so only Roll back goes on
    /// (COMMIT would roll it back).
    fn aborted(&self) -> bool {
        false
    }
    /// Jnana's own BEGIN opened it (Confirm commits, before a statement
    /// not known to be a read).
    fn opened_by_jnana(&self) -> bool {
        false
    }
}

impl TxnView for TxnInfo {
    type Id = TxnId;
    fn id(&self) -> TxnId {
        self.id
    }
    fn writes(&self) -> Vec<String> {
        self.writes.to_vec()
    }
    fn write_count(&self) -> usize {
        self.writes.len()
    }
    fn first_write(&self) -> Option<String> {
        self.writes.get(0)
    }
    fn rows_changed(&self) -> u64 {
        self.rows_changed
    }
    fn deadline(&self) -> Option<Instant> {
        self.deadline
    }
    fn uncounted(&self) -> bool {
        TxnInfo::uncounted(self)
    }
    fn aborted(&self) -> bool {
        TxnInfo::aborted(self)
    }
    fn opened_by_jnana(&self) -> bool {
        self.opened_by == jnana_db::TxnOrigin::Confirming
    }
}

/// One connection's open transaction, as its session published it, with
/// what only the UI knows: the tab whose run made the writes and the file
/// statements its gutter marks. The counts are the session's alone (it
/// counts a write's returned rows too).
#[derive(Clone, Debug, PartialEq)]
pub struct OpenTxn<T: TxnView = TxnInfo> {
    info: T,
    /// The connection waits for Commit (Production, "Confirm commits").
    confirms: bool,
    tab: Option<EntityId>,
    marks: Vec<usize>,
    /// Who made its writes, in order of their first write: `None` is the
    /// user, `Some(name)` an agent (phase 14, Always allow).
    writers: Vec<Option<String>>,
    /// Its engine's 0 counted is no proof of none
    /// ([`jnana_db::zero_is_unknown`]).
    zero_unknown: bool,
}

/// An open transaction as the app shows it.
pub type PendingCommit = OpenTxn<TxnInfo>;

impl OpenTxn<TxnInfo> {
    /// When the session opened it.
    pub fn opened_at(&self) -> Instant {
        self.info.opened_at
    }
}

impl<T: TxnView> OpenTxn<T> {
    fn new(info: T, confirms: bool) -> Self {
        Self { info, confirms, tab: None, marks: Vec::new(), writers: Vec::new(), zero_unknown: false }
    }

    /// Who made its writes, as the runs that made them said (`None` is the
    /// user). Empty when no run of a query tab was tied to it.
    pub fn writers(&self) -> &[Option<String>] {
        &self.writers
    }

    /// The transaction, for Commit and Roll back.
    pub fn id(&self) -> T::Id {
        self.info.id()
    }

    /// The session's view of it.
    pub fn info(&self) -> &T {
        &self.info
    }

    /// Statements that changed data, so far.
    pub fn statements(&self) -> usize {
        self.info.write_count()
    }

    /// Rows they changed, together.
    pub fn rows(&self) -> u64 {
        self.info.rows_changed()
    }

    /// The query tab whose run made the writes.
    pub fn tab(&self) -> Option<EntityId> {
        self.tab
    }

    /// The statements (0-based, in the tab's file) waiting for Commit.
    pub fn marks(&self) -> &[usize] {
        &self.marks
    }

    /// How long until it rolls back by itself.
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        self.info.deadline().map(|d| d.saturating_duration_since(now))
    }

    /// Whether it is shown as waiting for Commit: writes on a connection
    /// that confirms commits, counted or not (14n: the server says it
    /// wrote though the parser counted nothing; the terminal's Commit bar
    /// shows those too).
    pub fn waits_for_commit(&self) -> bool {
        self.confirms && self.has_writes()
    }

    /// It holds writes, counted or not, on any connection: a query tab
    /// shows its Commit bar for them (Oracle opens one with any DML, and a
    /// BEGIN does on the others), so the user can always end it.
    pub fn has_writes(&self) -> bool {
        self.info.write_count() > 0 || self.info.uncounted()
    }

    /// It has no write counted, and whether it holds one isn't known.
    pub fn holds_unknown(&self) -> bool {
        self.zero_unknown && !self.has_writes()
    }

    /// Ending it may save or lose something of the user's: it holds writes,
    /// or that isn't known. Whatever would end it asks first.
    pub fn may_hold_writes(&self) -> bool {
        self.has_writes() || self.holds_unknown()
    }

    /// The connection confirms commits (Production, "Confirm commits").
    pub fn confirms(&self) -> bool {
        self.confirms
    }

    /// PostgreSQL: a statement failed in it; only Roll back goes on.
    pub fn aborted(&self) -> bool {
        self.info.aborted()
    }

    /// The Commit bar's sentence for a transaction with no writes:
    /// "Transaction open in shop (pid 4242), nothing written yet." and, when
    /// Jnana's own BEGIN opened it, why; for an aborted one, what to do.
    pub fn empty_summary(&self, connection: &str) -> String {
        if self.aborted() {
            return format!("An error ended this transaction’s work in {connection}. Roll back to go on.");
        }
        let why = if self.info.opened_by_jnana() {
            " Jnana began it because every edit waits for COMMIT, and it couldn’t tell this statement was a read."
        } else {
            ""
        };
        if self.holds_unknown() {
            return format!("Transaction open in {connection}. {HOLDS_UNKNOWN}{why}");
        }
        format!("Transaction open in {connection}, nothing written yet.{why}")
    }

    /// The server holds writes that were not counted (14n).
    pub fn uncounted(&self) -> bool {
        self.info.uncounted()
    }

    /// The strip's sentence after "Not committed yet.":
    /// "UPDATE changed 42 rows in nfs-prod (Production).",
    /// "2 statements changed 57 rows in nfs-prod (Production)." or, with
    /// writes the parser could not count (14n, the terminal's copy),
    /// "1 transaction open in nfs-prod (Production) · writes not counted."
    pub fn summary(&self, connection: &str) -> String {
        if self.info.uncounted() {
            return format!("1 transaction open in {connection} · {NOT_COUNTED}.");
        }
        let rows = self.rows();
        let rows = format!("{} row{}", jnana_db::fmt::count(rows), if rows == 1 { "" } else { "s" });
        let verb = match self.statements() {
            1 => self.info.first_write().and_then(|sql| jnana_db::sql::leading_keywords(&sql, 1).into_iter().next()),
            _ => None,
        };
        match (verb, self.statements()) {
            (Some(verb), _) => format!("{verb} changed {rows} in {connection}."),
            (None, n) => format!("{n} statement{} changed {rows} in {connection}.", if n == 1 { "" } else { "s" }),
        }
    }

    fn adopt(&mut self, run: RunWrites) {
        if !self.writers.contains(&run.by) {
            self.writers.push(run.by.clone());
        }
        if self.tab.is_none() || self.tab == run.tab {
            self.tab = run.tab;
            for mark in run.marks {
                if !self.marks.contains(&mark) {
                    self.marks.push(mark);
                }
            }
        }
    }
}

/// What one finished run wrote, for [`Transactions::record`]: presentation
/// only (the session counts the writes themselves).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunWrites {
    /// The run's statements that changed data, as sent: they tie the run to
    /// the transaction whose writes they are.
    pub statements: Vec<String>,
    /// The file statements (0-based) of those writes, for the gutter.
    pub marks: Vec<usize>,
    pub tab: Option<EntityId>,
    /// Who ran it: `None` the user, `Some(name)` an agent.
    pub by: Option<String>,
}

impl RunWrites {
    /// Whether `writes` holds these statements, in this order.
    fn made(&self, writes: &[String]) -> bool {
        let mut writes = writes.iter().map(|w| w.trim());
        self.statements.iter().all(|s| writes.any(|w| w == s.trim()))
    }
}

/// The query connection `key` by its server session: "pid 25412", Oracle
/// "SID 123,4567", MySQL "thread 88"; `None` until it is known.
pub fn session_pid(key: SessionKey, cx: &App) -> Option<String> {
    let connections = ConnectionRegistry::global(cx).read(cx);
    let engine = connections.profile(key.connection)?.engine;
    let id = connections.server_info(key).map(|i| i.session_id.clone()).filter(|s| !s.is_empty())?;
    Some(jnana_connections::session_id_label(engine, &id).to_string())
}

/// "4:32".
pub fn countdown(d: Duration) -> String {
    let secs = d.as_secs();
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// How a transaction ended, as the session published it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Committed,
    RolledBack(RollbackCause),
    /// Its COMMIT was on the wire when the session ended, so neither of the
    /// above is known to be true (phase 23). It is its own case precisely
    /// so nobody can fold it into one of them: "rolled back" here sends a
    /// user to run committed work a second time.
    Unknown,
    /// The same, where a statement ended it itself (a procedure or a block)
    /// and the server doesn't say how.
    EndedInside,
    /// PostgreSQL's `PREPARE TRANSACTION` took it: it waits for `COMMIT
    /// PREPARED` or `ROLLBACK PREPARED`.
    Prepared,
}

/// What the projection noticed in one session event.
#[derive(Clone, Debug, PartialEq)]
pub enum Note<Id> {
    /// The open transaction began, grew, or ended.
    Changed,
    /// A transaction with writes ended without the user's Commit or Roll
    /// back from Jnana (those report their own outcome): the auto-rollback,
    /// the server, the session's loss, or the user's own statement.
    Ended { txn: Id, how: Ended, tab: Option<EntityId>, held: TxnHeld },
}

/// What a transaction held when it ended (phase 23): read from it at the
/// moment it ends, never reconstructed afterwards — by then it is out of
/// the book and any figure would be a guess. It is what lets the rollback
/// line say *what* was undone rather than only that something was.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TxnHeld {
    /// Its write statements and the rows they changed together. `None` when
    /// the parser could not count them (14n: the server says it wrote and
    /// Jnana cannot say how much) — the line must then say so, as the
    /// Commit strip does, rather than print a zero on exactly the
    /// connections where the user is least sure what happened.
    pub writes: Option<(usize, u64)>,
    /// Who made them, in order of their first write; `None` is the user,
    /// `Some(name)` an agent.
    pub writers: Vec<Option<String>>,
    /// A statement ended it itself ([`Ended::EndedInside`]).
    pub inside: bool,
    /// It is prepared ([`Ended::Prepared`]).
    pub prepared: bool,
    /// No write was counted in it, and whether it held one isn't known
    /// ([`jnana_db::zero_is_unknown`]).
    pub unknown: bool,
}

/// Every connection's open transaction, built only from session events:
/// the pure part of [`Transactions`].
#[derive(Debug)]
pub struct Book<T: TxnView = TxnInfo> {
    open: HashMap<SessionKey, OpenTxn<T>>,
    /// A run's writes whose transaction has not been published yet.
    unbound: HashMap<SessionKey, RunWrites>,
    /// The transaction a Commit or Roll back from Jnana is ending.
    ending: HashMap<SessionKey, T::Id>,
    /// The transaction a `State` just closed, until its end event says how
    /// (Connections announces the new state first, then the end).
    closed: HashMap<SessionKey, OpenTxn<T>>,
}

impl<T: TxnView> Default for Book<T> {
    fn default() -> Self {
        Self { open: HashMap::new(), unbound: HashMap::new(), ending: HashMap::new(), closed: HashMap::new() }
    }
}

impl<T: TxnView> Book<T> {
    /// Any open transaction of `connection`.
    pub fn open(&self, connection: SessionKey) -> Option<&OpenTxn<T>> {
        self.open.get(&connection)
    }

    /// `connection`'s writes waiting for Commit.
    pub fn pending(&self, connection: SessionKey) -> Option<&OpenTxn<T>> {
        self.open(connection).filter(|p| p.waits_for_commit())
    }

    /// The connections whose strip shows a countdown.
    pub fn counting_down(&self) -> Vec<SessionKey> {
        // Every open transaction with a deadline: the bar shows for each,
        // writes or not, and its clock must not stand still.
        self.open.iter().filter(|(_, p)| p.info.deadline().is_some()).map(|(id, _)| *id).collect()
    }

    /// The session's open transaction now (`State`): `None` when it has none.
    pub fn set(&mut self, connection: SessionKey, txn: Option<&T>, confirms: bool) -> Vec<Note<T::Id>> {
        let Some(info) = txn else {
            return match self.open.remove(&connection) {
                Some(old) => {
                    self.closed.insert(connection, old);
                    vec![Note::Changed]
                }
                None => Vec::new(),
            };
        };
        match self.open.get_mut(&connection) {
            Some(p) if p.info.id() == info.id() => {
                if p.info == *info && p.confirms == confirms {
                    return Vec::new();
                }
                p.info = info.clone();
                p.confirms = confirms;
            }
            // A new transaction; the old one (if any) ended before it.
            _ => {
                if let Some(old) = self.open.insert(connection, OpenTxn::new(info.clone(), confirms)) {
                    self.closed.insert(connection, old);
                }
            }
        }
        let entry = self.open.get_mut(&connection).expect("set above");
        if self.unbound.get(&connection).is_some_and(|run| run.made(&entry.info.writes())) {
            let run = self.unbound.remove(&connection).unwrap_or_default();
            entry.adopt(run);
        }
        vec![Note::Changed]
    }

    /// The session ended `txn` (`TxnEnded`, after the `State` it left).
    pub fn end(&mut self, connection: SessionKey, txn: T::Id, how: Ended) -> Vec<Note<T::Id>> {
        let mut notes = Vec::new();
        let ended = if self.open.get(&connection).is_some_and(|p| p.info.id() == txn) {
            notes.push(Note::Changed);
            self.open.remove(&connection)
        } else if self.closed.get(&connection).is_some_and(|p| p.info.id() == txn) {
            self.closed.remove(&connection)
        } else {
            None
        };
        if self.ending.get(&connection) == Some(&txn) {
            // Jnana's own Commit / Roll back reports its outcome itself.
            self.ending.remove(&connection);
            return notes;
        }
        // One with nothing counted where that is no proof of none: its end is
        // told too, when nobody asked for it.
        let unknown = matches!(how, Ended::RolledBack(RollbackCause::Timeout | RollbackCause::Server | RollbackCause::SessionLost))
            && ended.as_ref().is_some_and(|p| p.holds_unknown());
        if let Some(p) = ended
            && (p.info.write_count() > 0 || p.info.uncounted() || unknown)
        {
            // Read here, while the transaction is still in hand: afterwards
            // it is out of the book and nothing could say what it held.
            let inside = matches!(how, Ended::EndedInside);
            let prepared = matches!(how, Ended::Prepared);
            let held = TxnHeld { writes: (!p.uncounted()).then(|| (p.statements(), p.rows())), writers: p.writers().to_vec(), inside, prepared, unknown };
            notes.push(Note::Ended { txn, how, tab: p.tab, held });
        }
        notes
    }

    /// Ties a run's writes to the transaction that holds them: the open one
    /// when it already has them, else the next one published with them.
    pub fn record(&mut self, connection: SessionKey, run: RunWrites) -> Vec<Note<T::Id>> {
        if run.statements.is_empty() {
            return Vec::new();
        }
        match self.open.get_mut(&connection) {
            Some(p) if run.made(&p.info.writes()) => {
                p.adopt(run);
                vec![Note::Changed]
            }
            _ => {
                self.unbound.insert(connection, run);
                Vec::new()
            }
        }
    }

    /// Forgets `connection` entirely: its session is gone (closed or replaced).
    pub fn forget(&mut self, connection: SessionKey) -> bool {
        self.unbound.remove(&connection);
        self.ending.remove(&connection);
        self.closed.remove(&connection);
        self.open.remove(&connection).is_some()
    }

    /// Jnana is ending `txn` (Commit or Roll back); its end event is then
    /// not reported as [`Note::Ended`].
    pub fn begin_end(&mut self, connection: SessionKey, txn: T::Id) {
        self.ending.insert(connection, txn);
    }

    /// The end Jnana asked for did not happen (refused, or already gone).
    pub fn end_failed(&mut self, connection: SessionKey, txn: T::Id) {
        if self.ending.get(&connection) == Some(&txn) {
            self.ending.remove(&connection);
        }
    }
}

/// What happened to a connection's transaction, for the tabs.
#[derive(Clone, Debug, PartialEq)]
pub enum TxEvent {
    /// It began, grew or ended, or its countdown ticked.
    Changed(SessionKey),
    /// The user's Commit went through. `tab`: the tab whose writes it held.
    /// `txn`: which transaction ended, so the rows that ran inside it can be
    /// marked by `(connection, txn)` and never by SQL text or time
    /// (phase 23; `jnana_db::ActivityEntry::txn` is the other half).
    Committed { connection: SessionKey, txn: TxnId, tab: Option<EntityId> },
    /// Rolled back: by the user's Roll back (`User`), when its time ran out
    /// (`Timeout`), by the server (`Server`) or with the session
    /// (`SessionLost`).
    /// `held`: what it held when it ended, so the line can say what was
    /// undone (phase 23).
    /// `txn`: which transaction, for the same reason as [`Self::Committed`].
    RolledBack { connection: SessionKey, txn: TxnId, cause: RollbackCause, tab: Option<EntityId>, held: TxnHeld },
    /// Its COMMIT was on the wire when the session ended: it may be in the
    /// database and it may not (phase 23). Published instead of
    /// [`Self::Committed`] and [`Self::RolledBack`], never with either,
    /// because the row must not claim what nobody knows.
    OutcomeUnknown { connection: SessionKey, txn: TxnId, tab: Option<EntityId>, held: TxnHeld },
    /// Commit or Roll back named a transaction that already ended; nothing
    /// was sent.
    Gone(SessionKey),
    /// Commit or rollback failed: the server's message.
    Failed { connection: SessionKey, message: String },
    /// A Commit went through and the server left something to say of it.
    CommitNote { connection: SessionKey, note: String },
    /// Commit (`commit`) or Roll back named a transaction its session lost:
    /// the server rolled it back; nothing was sent (decision D11).
    /// `writes`: its statements and rows, as the strip last showed them.
    Lost { connection: SessionKey, txn: TxnId, commit: bool, writes: Option<(usize, u64)>, tab: Option<EntityId> },
}

impl TxEvent {
    pub fn key(&self) -> SessionKey {
        match self {
            TxEvent::Changed(id) | TxEvent::Gone(id) => *id,
            TxEvent::Committed { connection, .. }
            | TxEvent::RolledBack { connection, .. }
            | TxEvent::Failed { connection, .. }
            | TxEvent::CommitNote { connection, .. }
            | TxEvent::OutcomeUnknown { connection, .. }
            | TxEvent::Lost { connection, .. } => *connection,
        }
    }
}

/// Every connection's open transaction: a projection of the session events
/// Connections forwards, plus presentation state. One entity, stored as a
/// global. It never decides anything about a transaction: the session does.
pub struct Transactions {
    book: Book,
    /// Repaints the countdown once a second while one shows.
    ticker: Option<Task<()>>,
    /// Commits and rollbacks in flight.
    busy: HashMap<SessionKey, Ending>,
    /// Sessions the user closed over a COMMIT or ROLLBACK under way: not
    /// asked about again.
    let_go: HashSet<SessionKey>,
    /// The transaction each session's last Commit or Roll back ended, which
    /// the session may go on publishing for a moment ([`has_ended`]). By when
    /// it opened too: ids start again on a new connection.
    ended: HashMap<SessionKey, (TxnId, Instant)>,
    _connections: Subscription,
    _profiles: Subscription,
}

/// One Commit or Roll back in flight.
struct Ending {
    _work: Task<()>,
    /// Moves `esc` on; dropped with it, so it never moves a later one.
    _clock: Task<()>,
    /// Where it stands for Esc.
    esc: EscStops,
    /// A COMMIT, not a ROLLBACK.
    commit: bool,
    /// What a Stop was last answered: what stopping again would cost, or
    /// why the press didn't count.
    told: Option<String>,
}

impl EventEmitter<TxEvent> for Transactions {}

struct GlobalTransactions(Entity<Transactions>);
impl Global for GlobalTransactions {}

pub fn init(cx: &mut App) {
    if cx.has_global::<GlobalTransactions>() {
        return;
    }
    let connections = ConnectionRegistry::global(cx);
    let entity = cx.new(|cx| Transactions {
        book: Book::default(),
        ticker: None,
        busy: HashMap::new(),
        let_go: HashSet::new(),
        ended: HashMap::new(),
        _connections: cx.subscribe(&connections, |this: &mut Transactions, connections, event: &RegistryEvent, cx| {
            this.on_connections_event(&connections, event, cx)
        }),
        // "Confirm commits" may have changed.
        _profiles: cx.subscribe(&ProfileStore::global(cx), |this: &mut Transactions, _, _: &ProfileEvent, cx| {
            let connections = ConnectionRegistry::global(cx);
            let ids: Vec<SessionKey> = this.book.open.keys().copied().collect();
            for id in ids {
                this.refresh_from(&connections, id, cx);
            }
        }),
    });
    cx.set_global(GlobalTransactions(entity));
}

impl Transactions {
    pub fn global(cx: &App) -> Entity<Transactions> {
        cx.global::<GlobalTransactions>().0.clone()
    }

    /// The global, when [`init`] ran.
    pub fn try_global(cx: &App) -> Option<Entity<Transactions>> {
        cx.try_global::<GlobalTransactions>().map(|g| g.0.clone())
    }

    /// The global, installing it first when needed (tabs made in tests).
    pub fn ensure(cx: &mut App) -> Entity<Transactions> {
        init(cx);
        Self::global(cx)
    }

    /// `connection`'s writes waiting for Commit.
    pub fn pending(&self, connection: SessionKey) -> Option<&PendingCommit> {
        self.book.pending(connection)
    }

    /// Writes down that the user pressed Commit or Roll back (the bar, its
    /// question) for `connection`'s open transaction. Said by whoever is the
    /// user's own control: [`Self::commit`] and [`Self::rollback`] are also
    /// an agent's.
    pub(crate) fn note_press(&self, connection: SessionKey, cx: &mut App) {
        if let Some(tab) = self.book.open(connection).and_then(|p| p.tab()) {
            jnana_connections::acts::by_user(tab, jnana_connections::acts::Did::Ended, cx);
        }
    }

    /// `connection`'s open transaction with writes in it, or where that
    /// isn't known, whether or not the connection confirms commits: nothing
    /// ends it without asking (see [`OpenTxn::may_hold_writes`]).
    pub fn uncommitted(&self, connection: SessionKey) -> Option<&PendingCommit> {
        self.book.open(connection).filter(|p| p.may_hold_writes())
    }

    /// Any open transaction of `connection` (also one the user's BEGIN
    /// opened on a connection that does not confirm commits).
    pub fn open(&self, connection: SessionKey) -> Option<&PendingCommit> {
        self.book.open(connection)
    }

    /// For headless tests: what `connection` publishes has ended, and the
    /// session hasn't said so yet.
    #[cfg(feature = "test-support")]
    pub fn simulate_end_unpublished(&mut self, connection: SessionKey, cx: &mut Context<Self>) {
        self.ended.extend(published(connection, cx).map(|e| (connection, e)));
    }

    /// For headless tests: a COMMIT of `connection` is in flight, and the
    /// server never answers.
    #[cfg(feature = "test-support")]
    pub fn simulate_commit_under_way(&mut self, connection: SessionKey, cx: &mut Context<Self>) {
        let ending = Ending { _work: Task::ready(()), _clock: Task::ready(()), esc: Default::default(), commit: true, told: None };
        self.busy.insert(connection, ending);
        cx.notify();
    }

    /// Whether a commit or rollback of `connection` is in flight.
    pub fn is_busy(&self, connection: SessionKey) -> bool {
        self.busy.contains_key(&connection)
    }

    /// Where `connection`'s Commit or Roll back stands for Esc.
    /// What the last Stop of `connection`'s end was answered, if not sent.
    pub(crate) fn esc_told(&self, connection: SessionKey) -> Option<String> {
        self.busy.get(&connection).and_then(|e| e.told.clone())
    }

    pub(crate) fn esc_stops(&self, connection: SessionKey) -> EscStops {
        self.busy.get(&connection).map(|e| e.esc).unwrap_or_default()
    }

    /// Esc on `connection`'s Commit or Roll back: sends the stop when
    /// [`EscStops`] says so. The task brings why it couldn't be sent.
    pub(crate) fn press_esc(&mut self, connection: SessionKey, cx: &mut Context<Self>) -> Option<Task<Option<CancelError>>> {
        let ending = self.busy.get_mut(&connection)?;
        let breaking = ending.esc == EscStops::Break;
        if !ending.esc.press() {
            return None;
        }
        let session = ConnectionRegistry::global(cx).read(cx).user_session(connection)?;
        cx.emit(TxEvent::Changed(connection));
        cx.notify();
        let press = jnana_db::StopPress::now();
        let request = jnana_ui::on_tokio(cx, press.carried(async move { session.stop().await }));
        Some(cx.spawn(async move |this, cx| match request.await {
            // Already answered: its own line says how it ended.
            // A held key or a second press too soon: told once.
            Err(CancelError::NotRunning | CancelError::TooSoon { first: false, .. }) => None,
            Err(e) => {
                _ = this.update(cx, |this, cx| {
                    if let Some(ending) = this.busy.get_mut(&connection) {
                        // The break didn't go: the next Esc is heard again.
                        if breaking {
                            ending.esc.break_failed();
                        }
                        // Said on the bar too, where the person looks.
                        ending.told = Some(crate::esc_stops::told(ending.told.as_deref(), e.naming("Esc")));
                        cx.emit(TxEvent::Changed(connection));
                        cx.notify();
                    }
                });
                Some(e)
            }
            Ok(()) => {
                // It went through: the bar no longer asks for another press.
                _ = this.update(cx, |this, cx| {
                    if let Some(ending) = this.busy.get_mut(&connection)
                        && ending.told.take().is_some()
                    {
                        cx.emit(TxEvent::Changed(connection));
                        cx.notify();
                    }
                });
                if breaking {
                    // Timed from when the break went.
                    _ = this.update(cx, |this, cx| {
                        let wait = jnana_db::limits::BREAK_ANSWER.get();
                        let clock = Self::esc_after(connection, wait, EscStops::break_unanswered, cx);
                        if let Some(ending) = this.busy.get_mut(&connection) {
                            ending._clock = clock;
                        }
                    });
                }
                None
            }
        }))
    }

    /// Moves `connection`'s end on, `wait` from now.
    fn esc_after(connection: SessionKey, wait: Duration, on: impl FnOnce(&mut EscStops) + 'static, cx: &mut Context<Self>) -> Task<()> {
        let wait = cx.background_executor().timer(wait);
        cx.spawn(async move |this, cx| {
            wait.await;
            _ = this.update(cx, |this, cx| {
                if let Some(ending) = this.busy.get_mut(&connection) {
                    on(&mut ending.esc);
                    cx.emit(TxEvent::Changed(connection));
                    cx.notify();
                }
            });
        })
    }

    /// Whether any connection's commit or rollback is in flight.
    pub fn any_busy(&self) -> bool {
        !self.busy.is_empty()
    }

    /// Follows Connections' projection of each session: the only way
    /// transaction state enters the UI.
    fn on_connections_event(&mut self, connections: &Entity<ConnectionRegistry>, event: &RegistryEvent, cx: &mut Context<Self>) {
        match event {
            RegistryEvent::TxnChanged(id) => self.refresh_from(connections, *id, cx),
            RegistryEvent::TxnEnded(id, ending) => {
                let how = match ending {
                    TxnEnding::Committed(_) => Ended::Committed,
                    TxnEnding::RolledBack { cause, .. } => Ended::RolledBack(*cause),
                    // Neither, and deliberately not mapped to either.
                    TxnEnding::Unknown { prepared: true, .. } => Ended::Prepared,
                    TxnEnding::Unknown { inside: false, .. } => Ended::Unknown,
                    TxnEnding::Unknown { inside: true, .. } => Ended::EndedInside,
                };
                let notes = self.book.end(*id, ending.txn(), how);
                self.publish(*id, notes, cx);
            }
            _ => {}
        }
    }

    /// Reads `connection`'s open transaction from Connections' projection.
    fn refresh_from(&mut self, connections: &Entity<ConnectionRegistry>, connection: SessionKey, cx: &mut Context<Self>) {
        let (txn, confirms, zero_unknown) = {
            let c = connections.read(cx);
            let profile = ProfileStore::global(cx).read(cx).profile(connection.connection);
            let confirms = profile.is_some_and(confirms_commits);
            let zero_unknown = profile.is_some_and(|p| jnana_db::zero_is_unknown(p.engine));
            (c.txn(connection).cloned(), confirms, zero_unknown)
        };
        let notes = self.book.set(connection, txn.as_ref(), confirms);
        if let Some(open) = self.book.open.get_mut(&connection) {
            open.zero_unknown = zero_unknown;
        }
        self.publish(connection, notes, cx);
    }

    /// Ties a finished run's writes to `connection`'s transaction, for the
    /// tab's gutter marks and the strip's row count.
    pub fn record(&mut self, connection: SessionKey, run: RunWrites, cx: &mut Context<Self>) {
        let notes = self.book.record(connection, run);
        self.publish(connection, notes, cx);
    }

    /// The sessions of connection `id` with an open transaction here, by id.
    pub fn open_sessions(&self, id: uuid::Uuid) -> Vec<SessionKey> {
        let mut keys: Vec<SessionKey> = self.book.open.keys().filter(|k| k.connection == id).copied().collect();
        keys.sort();
        keys
    }

    /// Forgets every transaction of connection `id` (its sessions are gone).
    pub fn forget_connection(&mut self, id: uuid::Uuid, cx: &mut Context<Self>) {
        let keys: Vec<SessionKey> = self
            .book
            .open
            .keys()
            .chain(self.book.unbound.keys())
            .chain(self.book.closed.keys())
            .filter(|k| k.connection == id)
            .copied()
            .collect();
        for key in keys {
            self.forget(key, cx);
        }
    }

    /// Forgets `connection`'s transaction without touching the server: the
    /// session that held it is gone (closed or replaced).
    pub fn forget(&mut self, connection: SessionKey, cx: &mut Context<Self>) {
        self.busy.remove(&connection);
        self.let_go.remove(&connection);
        if self.book.forget(connection) {
            self.publish(connection, vec![Note::Changed], cx);
        }
    }

    fn publish(&mut self, connection: SessionKey, notes: Vec<Note<TxnId>>, cx: &mut Context<Self>) {
        if notes.is_empty() {
            return;
        }
        for note in notes {
            match note {
                Note::Changed => cx.emit(TxEvent::Changed(connection)),
                Note::Ended { txn, how: Ended::RolledBack(cause), tab, held }
                    if matches!(cause, RollbackCause::Timeout | RollbackCause::Server | RollbackCause::SessionLost) =>
                {
                    cx.emit(TxEvent::RolledBack { connection, txn, cause, tab, held })
                }
                // Nobody can say whether it committed, so it is published
                // whoever asked — unlike a Commit the user made and watched
                // succeed, this has no result to read off the statement.
                Note::Ended { txn, how: Ended::Unknown | Ended::EndedInside | Ended::Prepared, tab, held } => {
                    cx.emit(TxEvent::OutcomeUnknown { connection, txn, tab, held })
                }
                // The user's own COMMIT / ROLLBACK shows as that statement's
                // result; failed grid edits say so themselves.
                Note::Ended { .. } => {}
            }
        }
        self.ensure_ticker(cx);
        cx.notify();
    }

    /// Commits `txn`, the transaction on screen.
    pub fn commit(&mut self, connection: SessionKey, txn: TxnId, cx: &mut Context<Self>) {
        self.finish(connection, txn, true, None, cx);
    }

    /// Rolls back `txn`, the transaction on screen.
    pub fn rollback(&mut self, connection: SessionKey, txn: TxnId, cx: &mut Context<Self>) {
        self.finish(connection, txn, false, None, cx);
    }

    /// [`Self::rollback`] asked for an agent, without the user's word: the
    /// session refuses it under its run lock where something of the user's
    /// is in the transaction by then, and nothing is said of that to them.
    pub fn rollback_for(&mut self, connection: SessionKey, txn: TxnId, who: jnana_db::Who, cx: &mut Context<Self>) {
        self.finish(connection, txn, false, Some(who), cx);
    }

    /// Starts `txn`'s automatic-rollback countdown again; nothing is sent.
    /// The clock changes only when the session publishes the new deadline,
    /// so a press that came too late changes nothing on screen.
    pub fn keep_open(&mut self, connection: SessionKey, txn: TxnId, cx: &mut Context<Self>) {
        if self.busy.contains_key(&connection) {
            return;
        }
        if let Some(session) = ConnectionRegistry::global(cx).read(cx).user_session(connection) {
            session.keep_open(txn);
        }
    }

    /// Asks the session to commit or roll back `txn`. The projection changes
    /// only when the session publishes the end.
    fn finish(&mut self, connection: SessionKey, txn: TxnId, commit: bool, agent: Option<jnana_db::Who>, cx: &mut Context<Self>) {
        if self.busy.contains_key(&connection) {
            return;
        }
        let open = self.book.open(connection).filter(|p| p.id() == txn);
        let tab = open.and_then(|p| p.tab());
        let writes = open.filter(|p| !p.uncounted()).map(|p| (p.statements(), p.rows()));
        // What it holds now, for the line that says what the end undid.
        let held = TxnHeld { writes, writers: open.map(|p| p.writers().to_vec()).unwrap_or_default(), inside: false, prepared: false, unknown: false };
        // PostgreSQL answers COMMIT in a failed transaction with ROLLBACK:
        // asked for here, it is sent and told as the rollback it is, never
        // "Committed".
        let failed = commit && open.is_some_and(|p| p.aborted());
        let commit = commit && !failed;
        let cause = if failed { RollbackCause::Server } else { RollbackCause::User };
        let ending = published(connection, cx).filter(|(id, _)| *id == txn);
        let Some(conn) = ConnectionRegistry::global(cx).read(cx).user_session(connection) else {
            // The session is gone, and its transaction with it: nothing was
            // committed, whichever was asked.
            if self.book.forget(connection) {
                self.ended.extend(ending.map(|e| (connection, e)));
                cx.emit(if commit {
                    TxEvent::Failed { connection, message: "The session was closed, so nothing was committed.".into() }
                } else {
                    TxEvent::RolledBack { connection, txn, cause: RollbackCause::User, tab, held: held.clone() }
                });
                cx.emit(TxEvent::Changed(connection));
                cx.notify();
            }
            return;
        };
        self.book.begin_end(connection, txn);
        let breaks = conn.cancels_by_break();
        let informs = conn.stop_only_informs();
        let session = conn.clone();
        let asked_for_agent = agent.is_some();
        let work = jnana_ui::on_tokio(cx, async move {
            match agent {
                _ if commit => conn.commit(txn).await,
                Some(who) => conn.rollback_for(txn, &who).await,
                None => conn.rollback(txn).await,
            }
        });
        let task = cx.spawn(async move |this, cx| {
            let result = work.await;
            // Only a Commit has one; taking it clears it.
            let note = commit.then(|| session.take_commit_note()).flatten();
            _ = this.update(cx, |this, cx| {
                this.busy.remove(&connection);
                this.let_go.remove(&connection);
                // Over, whichever way, before whoever waits for it is told.
                if matches!(result, Ok(()) | Err(TxnError::Gone | TxnError::Lost { .. })) {
                    this.ended.extend(ending.map(|e| (connection, e)));
                }
                match result {
                    Ok(()) => cx.emit(if commit {
                        TxEvent::Committed { connection, txn, tab }
                    } else {
                        TxEvent::RolledBack { connection, txn, cause, tab, held: held.clone() }
                    }),
                    Err(TxnError::Gone) => {
                        this.book.end_failed(connection, txn);
                        cx.emit(TxEvent::Gone(connection));
                        this.refresh_from(&ConnectionRegistry::global(cx), connection, cx);
                    }
                    Err(TxnError::Failed(message)) => {
                        this.book.end_failed(connection, txn);
                        // The agent hears the refusal; the user asked
                        // nothing and is told of no failure.
                        if !(asked_for_agent && message == jnana_db::NEEDS_WORD) {
                            cx.emit(TxEvent::Failed { connection, message });
                        }
                    }
                    // Taken by the server: the session's event tells the
                    // unknown outcome, and this says what was sent.
                    Err(TxnError::Unknown(message)) => {
                        this.book.end_failed(connection, txn);
                        cx.emit(TxEvent::CommitNote { connection, note: message });
                        this.refresh_from(&ConnectionRegistry::global(cx), connection, cx);
                    }
                    Err(TxnError::Lost { txn, .. }) => {
                        this.book.end_failed(connection, txn);
                        cx.emit(TxEvent::Lost { connection, txn, commit, writes, tab });
                        this.refresh_from(&ConnectionRegistry::global(cx), connection, cx);
                    }
                }
                if let Some(note) = note {
                    cx.emit(TxEvent::CommitNote { connection, note });
                }
                cx.emit(TxEvent::Changed(connection));
                cx.notify();
            });
        });
        let clock = Self::esc_after(connection, jnana_db::limits::STOP_END.get(), move |esc| esc.waited(breaks, informs), cx);
        self.busy.insert(connection, Ending { _work: task, _clock: clock, esc: EscStops::default(), commit, told: None });
        cx.notify();
    }

    /// Repaints the countdown once a second while one shows. It only
    /// repaints: the session rolls back by itself, and says so.
    fn ensure_ticker(&mut self, cx: &mut Context<Self>) {
        if self.ticker.is_some() || self.book.counting_down().is_empty() {
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let go_on = this.update(cx, |this, cx| this.tick(cx));
                if !matches!(go_on, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// One repaint; returns whether a countdown still shows.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let ids = self.book.counting_down();
        for id in &ids {
            cx.emit(TxEvent::Changed(*id));
        }
        cx.notify();
        if ids.is_empty() {
            self.ticker = None;
            false
        } else {
            true
        }
    }
}

/// The pre-run question's title: "ALTER TABLE commits immediately on Oracle
/// and can’t be rolled back."
pub fn implicit_commit_title(verb: &str, engine: Engine) -> String {
    if jnana_db::gate::stops_server(verb) {
        return format!("{verb} stops the {} server: an open transaction is lost.", engine.label());
    }
    if !jnana_db::gate::commits_when_run(verb, engine) {
        return format!("{verb} {} on {} and can’t be rolled back.", jnana_db::gate::at_once_words(verb), engine.label());
    }
    format!("{verb} commits immediately on {} and can’t be rolled back.", engine.label())
}

/// What the guard is protecting against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardReason {
    CloseTab,
    CloseConnection,
    /// Jnana is quitting (or restarting into an update). Asked in the words
    /// of closing a connection; a server that doesn't answer is not waited
    /// for: Roll back goes on after [`jnana_db::limits::QUIT_ROLLBACK`], and
    /// a Commit whose outcome is unknown takes the quit back.
    Leave,
    Reconnect,
    /// The tab moves to another connection, leaving the query connection
    /// its transaction pins.
    LeaveSession { session: u8 },
}

/// The guard's title: "Transaction open on nfs-prod".
pub fn guard_title(name: &str) -> String {
    format!("Transaction open on {name}")
}

/// The guard's body: "Commit or roll back before closing this tab. Cancel
/// keeps it open. Otherwise it is undone in 4:32 unless you commit." Where
/// the transaction failed and can't be committed: "… undone in 4:32."
pub fn guard_body(reason: GuardReason, remaining: Option<Duration>, failed: bool) -> String {
    let mut body = match reason {
        GuardReason::CloseTab => "Commit or roll back before closing this tab. Cancel keeps it open.".to_string(),
        GuardReason::CloseConnection | GuardReason::Leave => {
            "Commit or roll back before closing this connection. Cancel keeps it open.".to_string()
        }
        GuardReason::Reconnect => "Commit or roll back before reconnecting. Cancel keeps this session.".to_string(),
        GuardReason::LeaveSession { .. } => {
            "Commit or roll back before this tab leaves its connection. Cancel keeps it there.".to_string()
        }
    };
    if let Some(left) = remaining {
        let unless = if failed { "" } else { " unless you commit" };
        body.push_str(&format!(" Otherwise it is undone in {}{unless}.", countdown(left)));
    }
    body
}

/// Asks before closing or reconnecting while `connection` has a transaction
/// open: "Transaction open on nfs-prod" with Cancel (the default focus),
/// Roll back and Commit. `then` runs after Roll back or Commit finished
/// (with `true`), never after Cancel.
pub fn guard(
    connection: SessionKey,
    reason: GuardReason,
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let name = ConnectionRegistry::global(cx).read(cx).profile(connection.connection).map(|p| p.display_name()).unwrap_or_default();
    let transactions = Transactions::ensure(cx);
    // A server that isn't answering can't commit or roll back: Reconnect
    // only gives the transaction up, and says so. (Nothing of a Commit
    // waiting for it has been sent.)
    let silent = ConnectionRegistry::global(cx).read(cx).silent_sessions(connection.connection).iter().any(|s| s.session == connection.session);
    if reason == GuardReason::Reconnect && silent {
        ask_to_go_on(connection, reason, guard_title(&name), SILENT_RECONNECT, window, cx, then);
        return;
    }
    // A Commit that waits for a silent server was never sent: said so.
    if ConnectionRegistry::global(cx).read(cx).commit_unsent(connection) {
        ask_to_go_on(connection, reason, format!("A commit is waiting, in {name}"), COMMIT_NOT_SENT, window, cx, then);
        return;
    }
    // A COMMIT under way can't be taken back, so no Roll back is offered.
    if commit_under_way(connection, cx) {
        ask_to_go_on(connection, reason, format!("A commit is still under way, in {name}"), COMMIT_UNDER_WAY, window, cx, then);
        return;
    }
    // Rolling back already: nothing to ask. It goes on when the server
    // answers, or after a while: closing the socket rolls back as well.
    if transactions.read(cx).is_busy(connection) {
        let txn = transactions.read(cx).open(connection).map(|p| p.id());
        finish_then(&transactions, connection, txn, false, true, Some(Box::new(then)), window, cx);
        return;
    }
    let title: SharedString = guard_title(&name).into();
    // The transaction on screen: the answer ends this one, never a later one.
    let txn = transactions.read(cx).open(connection).map(|p| p.id());
    let then: Rc<RefCell<Option<Box<dyn FnOnce(&mut Window, &mut App)>>>> = Rc::new(RefCell::new(Some(Box::new(then))));
    let cancel_focus: FocusHandle = cx.focus_handle();
    let first = Cell::new(true);
    // 440px as drawn (at Jnana's 15px rem).
    let width = rems(29.3333).to_pixels(window.rem_size());
    // Named to an agent that waits for it.
    let asked = jnana_ui::ask_question(title.clone(), cx);
    window.open_dialog(cx, move |dialog, window, cx| {
        let _asked = asked.clone();
        if first.replace(false) {
            cancel_focus.focus(window, cx);
        }
        let open = transactions.read(cx).open(connection).filter(|p| Some(p.id()) == txn);
        let remaining = open.and_then(|p| p.remaining(Instant::now()));
        let failed = open.is_some_and(|p| p.aborted());
        let unknown = open.is_some_and(|p| p.holds_unknown());
        let answer = |commit: bool| {
            let then = then.clone();
            let transactions = transactions.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                window.close_dialog(cx);
                let then = then.borrow_mut().take();
                finish_then(&transactions, connection, txn, commit, reason == GuardReason::Leave, then, window, cx);
            }
        };
        dialog
            .w(width)
            .centered()
            .close_button(false)
            .title(DialogWords::new("tx-guard-title", title.clone()))
            .child(
                v_flex().child({
                    let mut body = guard_body(reason, remaining, failed);
                    if unknown {
                        body = format!("{HOLDS_UNKNOWN} {body}");
                    }
                    let body: SharedString = body.into();
                    div()
                        .id("tx-guard-body")
                        .test_support()
                        .role(Role::Group)
                        .aria_label(SharedString::from(format!("{title}. {body}")))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(body)
                }),
            )
            .question(
                DialogFooter::new()
                    .w_full()
                    .child(
                        Button::new("tx-guard-cancel")
                            .outline()
                            .label("Cancel")
                            .track_focus(&cancel_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(div().flex_1())
                    .child(Button::new("tx-guard-rollback").outline().label("Roll back").on_click(answer(false)))
                    .child(Button::new("tx-guard-commit").warning().label("Commit").on_click(answer(true))),
            )
    });
}

/// What can only be gone on over, not committed or rolled back (a COMMIT
/// under way, a server that isn't answering): `title` and `body` say which;
/// Cancel, or go on. `then` runs after going on, and the session is not asked
/// about again.
fn ask_to_go_on(
    connection: SessionKey,
    reason: GuardReason,
    title: String,
    body: &'static str,
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let title: SharedString = title.into();
    let body: SharedString = body.into();
    let go = match reason {
        GuardReason::CloseTab => "Close",
        GuardReason::CloseConnection => "Close connection",
        GuardReason::Leave => "Quit",
        GuardReason::Reconnect => "Reconnect",
        GuardReason::LeaveSession { .. } => "Move",
    };
    let then: Rc<RefCell<Option<Box<dyn FnOnce(&mut Window, &mut App)>>>> = Rc::new(RefCell::new(Some(Box::new(then))));
    let width = rems(29.3333).to_pixels(window.rem_size());
    let asked = jnana_ui::ask_question(title.clone(), cx);
    window.open_dialog(cx, move |dialog, _, cx| {
        let _asked = asked.clone();
        let then = then.clone();
        dialog
            .w(width)
            .centered()
            .close_button(false)
            .title(DialogWords::new("tx-guard-title", title.clone()))
            .child(
                v_flex().child(
                    div()
                        .id("tx-guard-body")
                        .test_support()
                        .role(Role::Group)
                        .aria_label(SharedString::from(format!("{title}. {body}")))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(body.clone()),
                ),
            )
            .question(
                DialogFooter::new()
                    .w_full()
                    .child(Button::new("tx-guard-cancel").outline().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(div().flex_1())
                    .child(Button::new("tx-guard-go").warning().label(go).on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        let_go(connection, cx);
                        let next = then.borrow_mut().take();
                        if let Some(next) = next {
                            next(window, cx);
                        }
                    })),
            )
    });
}

/// What Reconnect asks over a transaction on a server that isn't answering.
pub const SILENT_RECONNECT: &str = "The server isn’t answering, so this can’t be committed or rolled back now. \
     Reconnect gives it up: what isn’t committed is lost. Cancel keeps this session, and it goes on waiting.";

/// What is said of going on over a COMMIT that waits, unsent.
pub const COMMIT_NOT_SENT: &str = "It hasn’t been sent: the server isn’t answering. Going on gives it up, and what isn’t committed is lost.";

/// What is said of going on over a COMMIT under way.
pub const COMMIT_UNDER_WAY: &str = "Whether it goes through will be unknown.";

/// What closing or quitting over `connection`'s COMMIT says, `place` being
/// where it is: one still waiting for a silent server was never sent, and
/// isn't said to have an unknown outcome.
pub fn commit_words(connection: SessionKey, place: &str, cx: &App) -> (String, &'static str) {
    match ConnectionRegistry::global(cx).read(cx).commit_unsent(connection) {
        true => (format!("A commit is waiting, in {place}"), COMMIT_NOT_SENT),
        false => (format!("A commit is still under way, in {place}"), COMMIT_UNDER_WAY),
    }
}

/// Whether a COMMIT of `key`'s is under way, from the bar, the grid, the
/// editor or the terminal: it can't be taken back. The bar's counts from the
/// press, also while it waits for a statement before it.
pub fn commit_under_way(key: SessionKey, cx: &App) -> bool {
    Transactions::try_global(cx).is_some_and(|t| t.read(cx).busy.get(&key).is_some_and(|e| e.commit))
        || ConnectionRegistry::global(cx).read(cx).user_session(key).is_some_and(|s| s.is_committing())
}

/// The user goes on over `key`'s COMMIT or ROLLBACK under way.
pub fn let_go(key: SessionKey, cx: &mut App) {
    Transactions::ensure(cx).update(cx, |t, _| _ = t.let_go.insert(key));
}

/// Whether the user went on over `key`'s end: no close asks about it again,
/// for as long as it is under way. One that came back with the transaction
/// still open is asked about as ever.
pub fn is_let_go(key: SessionKey, cx: &App) -> bool {
    Transactions::try_global(cx).is_some_and(|t| {
        let t = t.read(cx);
        t.let_go.contains(&key) && (t.is_busy(key) || commit_under_way(key, cx))
    })
}

/// Asks [`guard`] for each of `keys` in turn (closing a connection asks once
/// per session with an open transaction, in id order); `then` runs after
/// the last answer. Cancel at any step stops there.
pub fn guard_each(
    mut keys: Vec<SessionKey>,
    reason: GuardReason,
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    if keys.is_empty() {
        then(window, cx);
        return;
    }
    let first = keys.remove(0);
    guard(first, reason, window, cx, move |window, cx| guard_each(keys, reason, window, cx, then));
}

/// The question before the person's Reconnect gives up `keys`, the sessions
/// with a change open that the server or their tunnel has stopped answering
/// for: one question, saying how many when more than one. `then` runs on
/// Reconnect, never after Cancel.
pub fn guard_silent(keys: Vec<SessionKey>, window: &mut Window, cx: &mut App, then: impl FnOnce(&mut Window, &mut App) + 'static) {
    let Some(first) = keys.first().copied() else {
        then(window, cx);
        return;
    };
    let name = ConnectionRegistry::global(cx).read(cx).profile(first.connection).map(|p| p.display_name()).unwrap_or_default();
    let title = if keys.len() > 1 { format!("{} tabs have open changes on {name}", keys.len()) } else { guard_title(&name) };
    ask_to_go_on(first, GuardReason::Reconnect, title, SILENT_RECONNECT, window, cx, move |window, cx| {
        keys.iter().skip(1).for_each(|key| let_go(*key, cx));
        then(window, cx);
    });
}

/// Rolls back the open transaction of each of `keys` in turn, without
/// asking (phase 21: the Disconnect dialog already said "it rolls back"),
/// then runs `then`. A rollback that fails stops there: `then` does not run,
/// and the transaction's tab says what happened.
pub fn roll_back_each(mut keys: Vec<SessionKey>, window: &mut Window, cx: &mut App, then: impl FnOnce(&mut Window, &mut App) + 'static) {
    if keys.is_empty() {
        then(window, cx);
        return;
    }
    let first = keys.remove(0);
    let transactions = Transactions::ensure(cx);
    let txn = transactions.read(cx).open(first).map(|p| p.id());
    let next: Box<dyn FnOnce(&mut Window, &mut App)> = Box::new(move |window, cx| roll_back_each(keys, window, cx, then));
    // A COMMIT sent meanwhile can't be rolled back: that is asked.
    if commit_under_way(first, cx) {
        guard(first, GuardReason::CloseConnection, window, cx, next);
        return;
    }
    finish_then(&transactions, first, txn, false, false, Some(next), window, cx);
}

/// Commits or rolls back `txn` on `connection`, then runs `then` once the
/// session answered without error. A transaction that already ended, with
/// none open since, needs no answer: `then` runs at once. If another one
/// opened meanwhile, the answer was not about it: `then` does not run (the
/// next close or reconnect asks about that one). `leaving`: see
/// [`GuardReason::Leave`].
#[allow(clippy::too_many_arguments)]
fn finish_then(
    transactions: &Entity<Transactions>,
    connection: SessionKey,
    txn: Option<TxnId>,
    commit: bool,
    leaving: bool,
    then: Option<Box<dyn FnOnce(&mut Window, &mut App)>>,
    window: &mut Window,
    cx: &mut App,
) {
    let open = transactions.read(cx).open(connection).map(|p| p.id());
    let Some(txn) = txn.filter(|t| Some(*t) == open) else {
        if open.is_none()
            && let Some(then) = then
        {
            then(window, cx);
        }
        return;
    };
    let handle = window.window_handle();
    let then = Rc::new(RefCell::new(then));
    // Quitting: the server rolls back when the socket closes, so a ROLLBACK
    // is given only so long.
    if leaving && !commit {
        let then = then.clone();
        let wait = cx.background_executor().timer(jnana_db::limits::QUIT_ROLLBACK.get());
        window
            .spawn(cx, async move |cx| {
                wait.await;
                let next = then.borrow_mut().take();
                if let Some(next) = next {
                    _ = cx.update(|window, cx| {
                        let_go(connection, cx);
                        next(window, cx);
                    });
                }
            })
            .detach();
    }
    // Waits for this connection's answer once; later events find `then` taken.
    cx.subscribe(transactions, move |_, event: &TxEvent, cx| {
        if event.key() != connection {
            return;
        }
        let done = match event {
            // Quitting over a COMMIT nobody can vouch for would hide it:
            // stay, where the tab says so.
            TxEvent::OutcomeUnknown { .. } if leaving && commit => {
                then.borrow_mut().take();
                false
            }
            // An unknown outcome also ends the wait: the answer is that
            // there is no answer, and waiting longer will not produce one.
            TxEvent::Committed { .. } | TxEvent::RolledBack { .. } | TxEvent::Gone(_) | TxEvent::OutcomeUnknown { .. } => true,
            // Rolled back with its session: what Roll back asked for. A
            // Commit did not happen, so the tab stays to say so.
            TxEvent::Lost { commit: false, .. } => true,
            TxEvent::Lost { commit: true, .. } | TxEvent::Failed { .. } => {
                then.borrow_mut().take();
                false
            }
            TxEvent::Changed(_) | TxEvent::CommitNote { .. } => false,
        };
        if done && let Some(then) = then.borrow_mut().take() {
            _ = handle.update(cx, |_, window, cx| then(window, cx));
        }
    })
    .detach();
    transactions.update(cx, |t, cx| {
        t.note_press(connection, cx);
        if commit { t.commit(connection, txn, cx) } else { t.rollback(connection, txn, cx) }
    });
}

/// Asks before running DDL that commits at once on a connection that
/// confirms commits: "ALTER TABLE commits immediately on Oracle and can’t
/// be rolled back." / "Run it on nfs-ora (Production)?", Cancel and Run.
pub fn confirm_implicit_commit(
    verb: &str,
    engine: Engine,
    connection: &str,
    window: &mut Window,
    cx: &mut App,
    run: impl Fn(&mut Window, &mut App) + 'static,
) {
    confirm_implicit_commit_or_cancel(verb, engine, connection, None, window, cx, run, |_, _| {});
}

/// The question's body: what it does to the open transaction of the session
/// it runs on (`open`: its writes), then where it runs.
pub fn implicit_commit_body(verb: &str, open: Option<(usize, bool)>, connection: &str) -> String {
    match jnana_db::gate::implicit_commit_question(verb, open) {
        Some(saves) => format!("{saves} Run it on {connection}?"),
        None => format!("Run it on {connection}?"),
    }
}

/// [`confirm_implicit_commit`], with `cancel` called on Cancel or Esc.
pub fn confirm_implicit_commit_or_cancel(
    verb: &str,
    engine: Engine,
    connection: &str,
    open: Option<(usize, bool)>,
    window: &mut Window,
    cx: &mut App,
    run: impl Fn(&mut Window, &mut App) + 'static,
    cancel: impl Fn(&mut Window, &mut App) + 'static,
) {
    let cancel = Rc::new(cancel);
    let title: SharedString = implicit_commit_title(verb, engine).into();
    let body: SharedString = implicit_commit_body(verb, open, connection).into();
    let run = Rc::new(run);
    let cancel_focus: FocusHandle = cx.focus_handle();
    let first = Cell::new(true);
    let width = rems(29.3333).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            cancel_focus.focus(window, cx);
        }
        let run = run.clone();
        let (on_esc, on_button) = (cancel.clone(), cancel.clone());
        dialog
            .w(width)
            .centered()
            .close_button(false)
            .on_cancel(move |_, window, cx| {
                on_esc(window, cx);
                true
            })
            .title(DialogWords::new("implicit-commit-title", title.clone()))
            .child(
                v_flex().child(
                    div()
                        .id("implicit-commit-body")
                        .test_support()
                        .role(Role::Group)
                        .aria_label(SharedString::from(format!("{title} {body}")))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(body.clone()),
                ),
            )
            .question(
                DialogFooter::new()
                    .child(
                        Button::new("implicit-commit-cancel")
                            .outline()
                            .label("Cancel")
                            .track_focus(&cancel_focus)
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                on_button(window, cx);
                            }),
                    )
                    .child(Button::new("implicit-commit-run").warning().label("Run").on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        run(window, cx);
                    })),
            )
    });
}


// ---------------------------------------------------------------------------
// What the shell asks of transactions (phase 4 step 7.3: it holds no logic)
// ---------------------------------------------------------------------------

/// Forgets every transaction of connection `id` (its tab closed).
pub fn forget_connection(id: uuid::Uuid, cx: &mut App) {
    Transactions::ensure(cx).update(cx, |t, cx| t.forget_connection(id, cx));
}

/// Whether Jnana tracks an open transaction on session `key`.
pub fn is_open(key: SessionKey, cx: &App) -> bool {
    Transactions::try_global(cx).is_some_and(|t| t.read(cx).open(key).is_some())
}

/// The transaction `key`'s session publishes, and when it opened.
fn published(key: SessionKey, cx: &App) -> Option<(TxnId, Instant)> {
    ConnectionRegistry::global(cx).read(cx).txn(key).map(|t| (t.id, t.opened_at))
}

/// Whether the transaction `key` still publishes is one a Commit or Roll
/// back has ended: nothing is asked about it again.
pub fn has_ended(key: SessionKey, cx: &App) -> bool {
    published(key, cx).is_some_and(|now| Transactions::try_global(cx).is_some_and(|t| t.read(cx).ended.get(&key) == Some(&now)))
}

/// The sessions of `id` with a pending commit.
pub fn pending_sessions(id: uuid::Uuid, cx: &App) -> Vec<SessionKey> {
    Transactions::try_global(cx)
        .map(|t| {
            let t = t.read(cx);
            t.open_sessions(id).into_iter().filter(|k| t.pending(*k).is_some()).collect()
        })
        .unwrap_or_default()
}

/// The tab that owns `key`'s pending commit (`Some(None)`: pending, no tab).
pub fn pending_tab(key: SessionKey, cx: &App) -> Option<Option<gpui_kit::EntityId>> {
    Transactions::try_global(cx).and_then(|t| t.read(cx).pending(key).map(|p| p.tab()))
}

/// Why closing a connection needs a yes, or `None` when nothing would be lost.
pub fn closing_question(running: &[SharedString], in_transaction: bool) -> Option<String> {
    let running = match running {
        [] => None,
        [title] => Some(format!("“{title}” is still running. Closing the connection ends its session.")),
        many => Some(format!("{} query tabs are still running. Closing the connection ends their session.", many.len())),
    };
    let transaction = in_transaction
        .then_some("A transaction is open. Commit or roll it back first, or close the connection without either.");
    match (running, transaction) {
        (None, None) => None,
        (Some(r), None) => Some(r),
        (None, Some(t)) => Some(t.to_string()),
        (Some(r), Some(t)) => Some(format!("{r} {t}")),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn closing_asks_only_when_work_would_be_lost() {
        assert_eq!(closing_question(&[], false), None);
        let one = closing_question(&["orders".into()], false).unwrap();
        assert!(one.starts_with("“orders” is still running"), "{one}");
        let many = closing_question(&["a".into(), "b".into()], false).unwrap();
        assert!(many.starts_with("2 query tabs are still running"), "{many}");
        let txn = closing_question(&[], true).unwrap();
        assert!(txn.starts_with("A transaction is open"), "{txn}");
        let both = closing_question(&["a".into()], true).unwrap();
        assert!(both.contains("still running") && both.contains("transaction"), "{both}");
    }

    use super::*;
    use jnana_db::Environment;

    /// A transaction as a session would publish it.
    #[derive(Clone, Debug, PartialEq)]
    struct Txn {
        id: u64,
        writes: Vec<(String, u64)>,
        deadline: Option<Instant>,
        uncounted: bool,
    }

    impl TxnView for Txn {
        type Id = u64;
        fn id(&self) -> u64 {
            self.id
        }
        fn writes(&self) -> Vec<String> {
            self.writes.iter().map(|(s, _)| s.clone()).collect()
        }
        fn write_count(&self) -> usize {
            self.writes.len()
        }
        fn first_write(&self) -> Option<String> {
            self.writes.first().map(|(s, _)| s.clone())
        }
        fn rows_changed(&self) -> u64 {
            self.writes.iter().map(|(_, n)| n).sum()
        }
        fn deadline(&self) -> Option<Instant> {
            self.deadline
        }
        fn uncounted(&self) -> bool {
            self.uncounted
        }
    }

    fn txn(id: u64, writes: &[(&str, u64)]) -> Txn {
        Txn {
            id,
            writes: writes.iter().map(|(s, n)| (s.to_string(), *n)).collect(),
            deadline: Some(Instant::now() + jnana_db::DEFAULT_AUTO_ROLLBACK),
            uncounted: false,
        }
    }

    fn open(writes: &[(&str, u64)]) -> OpenTxn<Txn> {
        OpenTxn::new(txn(1, writes), true)
    }

    const CONN: SessionKey = SessionKey { connection: uuid::Uuid::from_u128(1), session: jnana_db::SessionId::FIRST };

    /// #111: writes the server holds but the parser didn't count (14n) wait
    /// for Commit like counted ones, and the strip says so.
    #[test]
    fn uncounted_writes_wait_for_commit() {
        let mut book: Book<Txn> = Book::default();
        let uncounted = Txn { uncounted: true, ..txn(7, &[]) };
        book.set(CONN, Some(&uncounted), true);
        let p = book.pending(CONN).expect("an uncounted transaction waits for Commit");
        assert!(p.uncounted());
        assert_eq!(p.summary("shop"), "1 transaction open in shop · writes not counted.");
        // Counted writes as before.
        book.set(CONN, Some(&txn(8, &[("UPDATE t SET a = 1", 3)])), true);
        assert_eq!(book.pending(CONN).map(|p| p.summary("shop")).as_deref(), Some("UPDATE changed 3 rows in shop."));
        // No writes at all, or a connection that doesn't confirm commits: no strip.
        book.set(CONN, Some(&txn(9, &[])), true);
        assert!(book.pending(CONN).is_none());
        book.set(CONN, Some(&uncounted), false);
        assert!(book.pending(CONN).is_none());
    }

    #[test]
    fn an_uncounted_transaction_s_rollback_is_reported() {
        let mut book: Book<Txn> = Book::default();
        book.set(CONN, Some(&Txn { uncounted: true, ..txn(7, &[]) }), true);
        let notes = book.end(CONN, 7, Ended::RolledBack(RollbackCause::Timeout));
        assert!(notes.iter().any(|n| matches!(n, Note::Ended { .. })), "{notes:?}");
    }

    #[test]
    fn several_writes_keep_their_facts() {
        let p = open(&[("UPDATE a SET x = 1", 40), ("UPDATE b SET y = 2", 17)]);
        assert_eq!(p.summary("nfs-prod (Production)"), "2 statements changed 57 rows in nfs-prod (Production).");
    }

    #[test]
    fn guard_copy_names_the_connection_and_no_pid() {
        assert_eq!(guard_title("nfs-prod"), "Transaction open on nfs-prod");
        assert_eq!(
            guard_body(GuardReason::LeaveSession { session: 2 }, None, false),
            "Commit or roll back before this tab leaves its connection. Cancel keeps it there."
        );
        let failed = guard_body(GuardReason::CloseTab, Some(Duration::from_secs(272)), true);
        assert!(failed.ends_with("Otherwise it is undone in 4:32."), "{failed}");
    }

    fn tab(n: u64) -> EntityId {
        EntityId::from(n)
    }

    fn run(tab_id: u64, statements: &[&str], marks: &[usize]) -> RunWrites {
        RunWrites {
            statements: statements.iter().map(|s| s.to_string()).collect(),
            marks: marks.to_vec(),
            tab: Some(tab(tab_id)),
            by: None,
        }
    }

    #[test]
    fn the_strip_names_what_waits() {
        let one = open(&[("UPDATE orders SET a = 1", 42)]);
        assert_eq!(one.summary("nfs-prod (Production)"), "UPDATE changed 42 rows in nfs-prod (Production).");
        let two = open(&[("DELETE FROM a RETURNING *", 50), ("update b set c = 1", 7)]);
        assert_eq!(two.summary("nfs-prod (Production)"), "2 statements changed 57 rows in nfs-prod (Production).");
        let row = open(&[("INSERT INTO t VALUES (1)", 1)]);
        assert_eq!(row.summary("x"), "INSERT changed 1 row in x.");
    }

    #[test]
    fn the_projection_follows_the_sessions_transaction() {
        let mut book = Book::<Txn>::default();
        // Jnana's BEGIN: open, nothing written yet, so nothing waits.
        assert_eq!(book.set(CONN, Some(&txn(1, &[])), true), vec![Note::Changed]);
        assert!(book.open(CONN).is_some() && book.pending(CONN).is_none());
        // The write arrives: it waits for Commit.
        let written = txn(1, &[("UPDATE t SET a = 1", 3)]);
        book.set(CONN, Some(&written), true);
        let p = book.pending(CONN).expect("pending");
        assert_eq!((p.id(), p.statements(), p.rows()), (1, 1, 3));
        // The same state again changes nothing.
        assert!(book.set(CONN, Some(&written.clone()), true).is_empty());
        // Committed by the user's own COMMIT: Connections announces the new
        // state first, then how it ended; said once.
        assert_eq!(book.set(CONN, None, true), vec![Note::Changed]);
        assert!(book.open(CONN).is_none());
        let notes = book.end(CONN, 1, Ended::Committed);
        let held = TxnHeld { writes: Some((1, 3)), writers: Vec::new(), inside: false, prepared: false, unknown: false };
        assert_eq!(notes, vec![Note::Ended { txn: 1, how: Ended::Committed, tab: None, held }], "what it held, read as it ended");
        assert!(book.end(CONN, 1, Ended::Committed).is_empty(), "never twice");
        // An end for a transaction it never saw says nothing.
        assert!(book.end(CONN, 7, Ended::Committed).is_empty());
    }

    #[test]
    fn only_connections_that_confirm_commits_wait_for_commit() {
        let mut book = Book::<Txn>::default();
        book.set(CONN, Some(&txn(1, &[("UPDATE t SET a = 1", 1)])), false);
        assert!(book.open(CONN).is_some(), "the user's BEGIN is still an open transaction");
        assert!(book.pending(CONN).is_none());
        assert_eq!(book.counting_down(), vec![CONN], "its bar still shows a clock to repaint");
        // Its writes still show a Commit bar in the query tab (P0, Oracle
        // retest): the user can always end it.
        assert!(book.open(CONN).is_some_and(|p| p.has_writes() && !p.confirms()));
    }

    #[test]
    fn an_empty_or_aborted_transaction_says_what_it_is() {
        let mut book = Book::<Txn>::default();
        book.set(CONN, Some(&txn(1, &[])), true);
        let p = book.open(CONN).expect("open, no writes");
        assert!(!p.has_writes());
        assert_eq!(p.empty_summary("shop"), "Transaction open in shop, nothing written yet.");
    }

    #[test]
    fn the_session_rolling_back_by_itself_is_reported_with_its_cause_and_tab() {
        for cause in [RollbackCause::Timeout, RollbackCause::Server, RollbackCause::SessionLost] {
            let mut book = Book::<Txn>::default();
            book.set(CONN, Some(&txn(4, &[("DELETE FROM t", 9)])), true);
            book.record(CONN, run(10, &["DELETE FROM t"], &[2]));
            assert_eq!(book.counting_down(), vec![CONN]);
            let notes = book.end(CONN, 4, Ended::RolledBack(cause));
            // What it held travels with the end: the line that says what was
            // undone cannot ask afterwards, since the book no longer has it.
            let held = TxnHeld { writes: Some((1, 9)), writers: vec![None], inside: false, prepared: false, unknown: false };
            assert_eq!(
                notes,
                vec![Note::Changed, Note::Ended { txn: 4, how: Ended::RolledBack(cause), tab: Some(tab(10)), held }]
            );
            assert!(book.pending(CONN).is_none(), "and the book has nothing left to ask");
            assert!(book.pending(CONN).is_none());
            assert!(book.counting_down().is_empty());
        }
    }

    #[test]
    fn the_countdown_follows_the_sessions_deadline() {
        let mut book = Book::<Txn>::default();
        let now = Instant::now();
        let mut t = txn(1, &[("UPDATE t SET a = 1", 1)]);
        t.deadline = Some(now + Duration::from_secs(300));
        book.set(CONN, Some(&t), true);
        assert_eq!(book.pending(CONN).unwrap().remaining(now), Some(Duration::from_secs(300)));
        // Another statement restarted the session's clock.
        t.deadline = Some(now + Duration::from_secs(420));
        t.writes.push(("UPDATE t SET a = 2".into(), 1));
        book.set(CONN, Some(&t), true);
        assert_eq!(book.pending(CONN).unwrap().remaining(now), Some(Duration::from_secs(420)));
        // Auto-rollback off: no countdown.
        t.deadline = None;
        book.set(CONN, Some(&t), true);
        assert_eq!(book.pending(CONN).unwrap().remaining(now), None);
        assert!(book.counting_down().is_empty());
    }

    #[test]
    fn jnanas_own_commit_is_not_reported_twice() {
        let mut book = Book::<Txn>::default();
        book.set(CONN, Some(&txn(2, &[("UPDATE t SET a = 1", 1)])), true);
        book.begin_end(CONN, 2);
        // The session's end event clears it, without an Ended note: the
        // command's own answer reports Committed.
        assert_eq!(book.end(CONN, 2, Ended::Committed), vec![Note::Changed]);
        assert!(book.open(CONN).is_none());
        // A refused end leaves the next end reported as usual.
        book.set(CONN, Some(&txn(3, &[("UPDATE t SET a = 1", 1)])), true);
        book.begin_end(CONN, 3);
        book.end_failed(CONN, 3);
        assert_eq!(book.end(CONN, 3, Ended::RolledBack(RollbackCause::Timeout)).len(), 2);
    }

    #[test]
    fn a_runs_writes_bind_to_their_transaction_whichever_comes_first() {
        // The session's events came first.
        let mut book = Book::<Txn>::default();
        book.set(CONN, Some(&txn(1, &[("UPDATE a SET x = 1", 4)])), true);
        let r = run(10, &["UPDATE a SET x = 1  "], &[1]);
        assert_eq!(book.record(CONN, r), vec![Note::Changed]);
        let p = book.pending(CONN).unwrap();
        assert_eq!((p.tab(), p.marks()), (Some(tab(10)), &[1][..]));

        // The run's end came first: held until its transaction shows its writes.
        let mut book = Book::<Txn>::default();
        assert!(book.record(CONN, run(10, &["DELETE FROM a RETURNING *"], &[0])).is_empty());
        book.set(CONN, Some(&txn(1, &[])), true);
        assert_eq!(book.open(CONN).unwrap().tab(), None, "the BEGIN alone is not the run's write");
        book.set(CONN, Some(&txn(1, &[("DELETE FROM a RETURNING *", 0)])), true);
        assert_eq!(book.pending(CONN).unwrap().marks(), &[0]);
    }

    #[test]
    fn rows_a_write_returned_are_counted_once() {
        let mut book = Book::<Txn>::default();
        // The session counts the rows DELETE … RETURNING sent back.
        book.set(CONN, Some(&txn(1, &[("DELETE FROM a RETURNING *", 50)])), true);
        book.record(CONN, run(10, &["DELETE FROM a RETURNING *"], &[0]));
        assert_eq!(book.pending(CONN).unwrap().summary("x"), "DELETE changed 50 rows in x.");
    }

    #[test]
    fn the_first_tab_keeps_the_gutter_marks() {
        let mut book = Book::<Txn>::default();
        book.set(CONN, Some(&txn(1, &[("UPDATE a SET x = 1", 1), ("UPDATE b SET y = 1", 1)])), true);
        book.record(CONN, run(10, &["UPDATE a SET x = 1"], &[0]));
        book.record(CONN, run(11, &["UPDATE b SET y = 1"], &[5]));
        book.record(CONN, run(10, &["UPDATE a SET x = 1"], &[0, 3]));
        let p = book.pending(CONN).unwrap();
        assert_eq!((p.tab(), p.marks()), (Some(tab(10)), &[0, 3][..]));
        assert_eq!(p.rows(), 2);
    }

    #[test]
    fn a_new_transaction_starts_without_the_old_ones_marks() {
        let mut book = Book::<Txn>::default();
        book.set(CONN, Some(&txn(1, &[("UPDATE a SET x = 1", 1)])), true);
        book.record(CONN, run(10, &["UPDATE a SET x = 1"], &[0]));
        book.end(CONN, 1, Ended::RolledBack(RollbackCause::User));
        book.set(CONN, Some(&txn(2, &[("UPDATE c SET z = 1", 1)])), true);
        let p = book.pending(CONN).unwrap();
        assert_eq!((p.id(), p.tab(), p.marks()), (2, None, &[][..]));
    }

    #[test]
    fn forgetting_drops_everything_of_the_connection() {
        let mut book = Book::<Txn>::default();
        book.set(CONN, Some(&txn(1, &[("UPDATE a SET x = 1", 1)])), true);
        book.record(CONN, run(10, &["UPDATE q SET r = 1"], &[0]));
        assert!(book.forget(CONN));
        assert!(book.open(CONN).is_none());
        // The held run is gone too: it never binds to a later transaction.
        book.set(CONN, Some(&txn(2, &[("UPDATE q SET r = 1", 1)])), true);
        assert_eq!(book.open(CONN).unwrap().tab(), None);
    }

    #[test]
    fn the_countdown_reads_minutes_and_seconds() {
        assert_eq!(countdown(Duration::from_secs(272)), "4:32");
        assert_eq!(countdown(Duration::from_secs(5)), "0:05");
    }

    #[test]
    fn the_implicit_commit_question() {
        assert_eq!(
            implicit_commit_title("ALTER TABLE", Engine::Oracle),
            "ALTER TABLE commits immediately on Oracle and can’t be rolled back."
        );
        // PostgreSQL's VACUUM commits nothing: the card's words.
        assert_eq!(implicit_commit_title("VACUUM", Engine::Postgres), "VACUUM takes effect at once on PostgreSQL and can’t be rolled back.");
        // The open transaction is named.
        assert_eq!(
            implicit_commit_body("CREATE TABLE", Some((1, false)), "local"),
            "CREATE TABLE commits by itself: it would commit the open transaction (1 write) first. Run it on local?"
        );
        assert_eq!(implicit_commit_body("CREATE TABLE", None, "local"), "Run it on local?");
    }

    #[test]
    fn the_guard_says_what_cancel_keeps() {
        assert_eq!(
            guard_body(GuardReason::CloseTab, Some(Duration::from_secs(272)), false),
            "Commit or roll back before closing this tab. Cancel keeps it open. Otherwise it is undone in 4:32 unless you commit."
        );
        assert_eq!(
            guard_body(GuardReason::Reconnect, None, false),
            "Commit or roll back before reconnecting. Cancel keeps this session."
        );
    }

    #[test]
    fn production_confirms_commits() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.name = "nfs-prod".into();
        assert!(confirms_commits(&p), "every connection does");
        assert_eq!(connection_label(&p), "nfs-prod");
        p.environment = Some(Environment::Production);
        assert!(confirms_commits(&p));
        assert_eq!(connection_label(&p), "nfs-prod (Production)");
    }
}
