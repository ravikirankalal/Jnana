//! Database layer: one enum-dispatched backend per engine, a shared result model,
//! and the activity log that records every statement Jnana sends to a server.

pub mod agents;
pub mod bind;
pub mod catalog;
pub mod connect;
pub mod console;
pub mod engine;
pub mod control;
pub mod error;
pub mod discover;
pub mod fmt;
pub mod found;
pub mod fuzzy;
pub mod gate;
pub mod history;
pub mod import;
pub mod inspect;
pub mod parse;
pub mod meta;
pub mod names;
pub mod plan;
pub mod preview;
pub mod pool;
mod link_probe;
mod profile;
mod run;
mod user;
pub mod sql;
pub mod store;
pub mod suggest;
pub mod stream;
pub mod tns;
pub mod tls;
pub mod safety;
pub mod savepoint;
pub mod session;
pub mod ssh;
mod url;

pub use history::{
    History, HistoryEntry, HistoryLimits, ImportedFrom, ImportedStatement, MovedHistory, OftenUsed, QueryKey, QuerySummary, ResultDiff, ResultId, ResultState, RunFilter,
    HistoryRunId, RunPage, RunRecord, RunSource, SourceKind, StatusFilter,
};
pub use agents::{
    AgentAllow, AgentPrefs, AllowKind, AllowedClient, BringToFront, CodeLimit, CodeRunLimits,
};
pub use agents::code_runs::{CodeRefs, CodeSha, CodeStepRef, CodeStore, RunId as CodeRunId};
pub use catalog::{CatalogColumn, ForeignKey};
pub use error::DbError;
pub use inspect::{ConstraintInfo, ConstraintKind, DetailsPart, IndexInfo, PartialDetails, TableDetails};
pub use plan::{Plan, PlanNode};
pub use profile::{
    ConnectionProfile, DEFAULT_AUTO_ROLLBACK, DEFAULT_KEEP_ALIVE, DEFAULT_MAX_SESSIONS, EngineMark, EngineSettings, Environment, Flavor, MySqlSettings,
    OracleConnectAs, OracleConnectBy, OracleSettings, PasswordSource, PgSettings, ReconnectMode, SshAuth, SshHop,
    SshTunnel, TabColor, TlsMode, MAX_SESSIONS_RANGE, clamp_sessions,
};
pub use store::{
    ColumnPins, ConnectionLinks, FavoriteTable, FavoriteTables, HintKey, HintUses, MovedFavorites, NamePrefs, PasswordStorage, Preferences, RecentHost, RecentHosts, SecretClear, SidebarGroup,
    SuggestPrefs,
    SidebarPrefs, SidebarSort, Store, ThemeMode,
};
pub use connect::{ConnectError, ConnectErrorKind, DatabaseInfo, Fix, SchemaInfo, Stage, StageState};
pub use safety::{CheckKind, StatementClass, check_kind};
pub use savepoint::{DRY_RUN_SAVEPOINT, commits_implicitly, savepoint_release, savepoint_wrap};
pub use session::{
    Clock, Epoch, InFlight, Link, LostTxn, RollbackCause, RunId, SessionEvent, SessionEvents, SessionSnapshot,
    SystemClock, TxnError, TxnId, TxnInfo, TxnOrigin, Writes,
};
pub use gate::{ConfirmToken, Confirmation, Gated, Reason, RefuseReason, Refusal, RunRequest};
#[cfg(any(test, feature = "test-support"))]
pub use session::ManualClock;
pub use ssh::{HopResult, test_tunnel, test_tunnel_to};
pub use tls::CertInfo;
pub use stream::{CHUNK_ROWS, FIRST_CHUNK_ROWS, Notice, StreamEvent, StreamOutcome, StreamSummary};
pub use control::{BlockedBy, CancelError, CancelPath, CancelUnavailable, Capabilities};
pub use meta::{MetaError, MetaPriority, MetaRequest, MetaSlot, MetaTicket};
#[cfg(any(test, feature = "test-support"))]
pub use meta::{FAKE_LOST, FakeMeta};
pub use run::{RunCancel, RunDone, RunDropped, RunHandle};
pub use pool::{Acquire, AcquireError, Borrower, IDLE_CLOSE, Lease, Pin, PoolSnapshot, PooledConn, TerminalConn, UiConnection};
#[cfg(any(test, feature = "test-support"))]
pub use run::RunProbe;
pub use user::UserSession;
pub use bind::{Bind, BindError, BoundStatement};
pub use engine::{
    BindStyle, Catalog, CatalogShape, ContainerLevel, DdlSource, Dialect, EngineCapabilities, LiteralStyle, ObjectChildren,
    StatementKind,
};

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Result;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Runtime
// ---------------------------------------------------------------------------

/// The process-wide tokio runtime all database I/O runs on. The drivers need a
/// tokio reactor, which GPUI's executor does not provide.
pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("jnana-db")
            .enable_all()
            .build()
            .expect("starting the database runtime")
    })
}

/// Runs `fut` on [`runtime`]. The returned handle is a plain future, so it can be
/// awaited from any executor (e.g. a GPUI background or foreground task);
/// it resolves to `Err` only if the task panicked.
pub fn spawn<F>(fut: F) -> tokio::task::JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    runtime().spawn(fut)
}

// ---------------------------------------------------------------------------
// Connection profiles
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Engine {
    Postgres,
    MySql,
    Oracle,
}

impl Engine {
    pub const ALL: [Engine; 3] = [Engine::Postgres, Engine::MySql, Engine::Oracle];

    /// The engine assumed where no connection is known (a table tab whose
    /// profile is gone or not loaded yet): standard SQL, PostgreSQL quoting.
    pub const DEFAULT: Engine = Engine::Postgres;

    pub fn label(self) -> &'static str {
        match self {
            Engine::Postgres => "PostgreSQL",
            Engine::MySql => "MySQL",
            Engine::Oracle => "Oracle",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Engine::Postgres => "PG",
            Engine::MySql => "MY",
            Engine::Oracle => "OR",
        }
    }

    /// Other ports the engine is commonly found on (the connect hint).
    pub fn alternate_ports(self) -> &'static [u16] {
        match self {
            Engine::Postgres => &[5432, 5433, 5434, 5435],
            Engine::MySql => &[3306, 3307, 3308, 33060],
            Engine::Oracle => &[1521, 1522, 1523, 2484],
        }
    }

    /// The Open stage selects a database ("Select shop") rather than opening it.
    pub fn selects_database(self) -> bool {
        matches!(self, Engine::MySql)
    }

    /// The profile can name a TNS alias, and TLS comes from a wallet (transport).
    pub fn uses_tns(self) -> bool {
        matches!(self, Engine::Oracle)
    }

    pub fn default_port(self) -> u16 {
        match self {
            Engine::Postgres => 5432,
            Engine::MySql => 3306,
            Engine::Oracle => 1521,
        }
    }

    pub fn default_user(self) -> &'static str {
        match self {
            Engine::Postgres => "postgres",
            Engine::MySql => "root",
            Engine::Oracle => "system",
        }
    }

    /// What the "database" field means for this engine.
    pub fn database_label(self) -> &'static str {
        match self {
            Engine::Oracle => "Service name",
            _ => "Database",
        }
    }

    pub fn default_database(self) -> &'static str {
        match self {
            Engine::Postgres => "postgres",
            Engine::MySql => "",
            Engine::Oracle => "FREEPDB1",
        }
    }
}

// ---------------------------------------------------------------------------
// Result model
// ---------------------------------------------------------------------------

/// Coarse classification of a column's type, used for alignment and colouring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    Text,
    Number,
    Bool,
    Temporal,
    Json,
    Binary,
    Uuid,
    Other,
}

impl ValueKind {
    pub fn from_type_name(name: &str) -> Self {
        let n = name.to_ascii_uppercase();
        let n = n.as_str();
        if n.contains("INT") || n.contains("NUMERIC") || n.contains("DECIMAL") || n.contains("NUMBER")
            || n.contains("FLOAT") || n.contains("DOUBLE") || n.contains("REAL") || n == "MONEY"
            || n.contains("SERIAL") || n == "OID" || n == "YEAR" || n.starts_with("BINARY_")
        {
            ValueKind::Number
        } else if n.starts_with("BOOL") || n == "BIT" {
            ValueKind::Bool
        } else if n.contains("TIME") || n.contains("DATE") || n == "INTERVAL" {
            ValueKind::Temporal
        } else if n.contains("JSON") {
            ValueKind::Json
        } else if n.contains("BLOB") || n == "BYTEA" || n.contains("BINARY") || n == "RAW" || n == "LONG RAW" {
            ValueKind::Binary
        } else if n == "UUID" {
            ValueKind::Uuid
        } else if n.contains("CHAR") || n.contains("TEXT") || n.contains("CLOB") || n == "NAME"
            || n == "ENUM" || n == "SET" || n == "CITEXT"
        {
            ValueKind::Text
        } else {
            ValueKind::Other
        }
    }

    pub fn right_aligned(self) -> bool {
        matches!(self, ValueKind::Number)
    }
}

#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub type_name: String,
    pub kind: ValueKind,
}

impl Column {
    pub fn new(name: impl Into<String>, type_name: impl Into<String>) -> Self {
        let type_name = type_name.into();
        Self { name: name.into(), kind: ValueKind::from_type_name(&type_name), type_name }
    }
}

/// A tabular result. Cells are stored row-major in a single flat vector for cache
/// locality; `None` is SQL NULL.
#[derive(Debug, Default)]
pub struct ResultSet {
    pub columns: Vec<Column>,
    pub cells: Vec<Option<Box<str>>>,
    /// True when the row limit stopped the fetch before the server ran out of rows.
    pub truncated: bool,
}

impl ResultSet {
    pub fn row_count(&self) -> usize {
        if self.columns.is_empty() { 0 } else { self.cells.len() / self.columns.len() }
    }

    pub fn cell(&self, row: usize, col: usize) -> Option<&str> {
        self.cells.get(row * self.columns.len() + col).and_then(|c| c.as_deref())
    }

    pub fn row(&self, row: usize) -> &[Option<Box<str>>] {
        let n = self.columns.len();
        &self.cells[row * n..row * n + n]
    }
}

/// What a backend's `execute` produced; rows went to the [`stream::Sink`].
pub(crate) enum Exec {
    Rows,
    Affected(u64),
    Error(String),
}

#[derive(Debug)]
pub enum Outcome {
    Rows(ResultSet),
    Affected(u64),
    Error(String),
    /// The link dropped while the statement ran: it may or may not have
    /// taken effect (the driver's error; see the session's `SessionLost`).
    Unknown(String),
}

tokio::task_local! {
    /// Set while running statements Jnana generated for the user (the table
    /// query bar, paging, grid edits): they reach Activity but not History.
    pub(crate) static UNRECORDED: ();
    /// The session epoch the gate approved the current run for: a statement
    /// of it is never sent on a later session.
    pub(crate) static APPROVED: Epoch;
    /// Where the current run comes from ([`RunRequest::run_source`]),
    /// written with each statement it records in History.
    pub(crate) static RUN_SOURCE: history::RunSource;
    /// The current run's statement names ([`gate::RunRequest::names`]).
    pub(crate) static RUN_NAMES: Arc<Vec<gate::RunName>>;
    /// The place in the run's script (split order) of the statement now
    /// running, for [`RUN_NAMES`].
    pub(crate) static RUN_STATEMENT: usize;
    /// The agent the current run is for ([`gate::RunRequest::agent`]).
    pub(crate) static RUN_AGENT: Option<AgentNote>;
    /// The tab the current run was started from ([`gate::RunRequest::tab`]).
    pub(crate) static RUN_TAB: Option<u64>;
    /// Set while a server session of a connection opens: its first open, or
    /// a reopen of a lost one (a user session, the UI or cancel connection).
    pub(crate) static OPENING: Opening;
    /// What Jnana's own statements logged now are for ([`ActivityEntry::own`]).
    pub(crate) static OWN_KIND: OwnKind;
}

/// Which open of a server session is under way ([`OPENING`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opening {
    First,
    Again,
}

/// Runs `work` as the `opening` of a server session: the steps inside it
/// marked with [`as_own`] say what they were for.
pub(crate) async fn opening<T>(opening: Opening, work: impl std::future::Future<Output = T>) -> T {
    OPENING.scope(opening, work).await
}

/// The kind a step of the open under way is logged as: `kind` names the
/// reconnect's step; a first open's is its connect counterpart. `None`
/// outside an open.
fn own_kind_now(kind: OwnKind) -> Option<OwnKind> {
    match OPENING.try_with(|o| *o).ok()? {
        Opening::Again => Some(kind),
        Opening::First => Some(match kind {
            OwnKind::Reconnect | OwnKind::Connect => OwnKind::Connect,
            OwnKind::RestoreSettings | OwnKind::SetUp => OwnKind::SetUp,
            OwnKind::ServerCheck | OwnKind::ConnectCheck => OwnKind::ConnectCheck,
        }),
    }
}

/// Runs `work` with Jnana's own rows it logs marked as the open's step
/// `kind` (see [`own_kind_now`]); unmarked outside an open.
pub(crate) async fn as_own<T>(kind: OwnKind, work: impl std::future::Future<Output = T>) -> T {
    match own_kind_now(kind) {
        Some(k) => OWN_KIND.scope(k, work).await,
        None => work.await,
    }
}

/// [`as_own`] for a synchronous step (logging one row).
pub(crate) fn as_own_now<T>(kind: OwnKind, f: impl FnOnce() -> T) -> T {
    match own_kind_now(kind) {
        Some(k) => OWN_KIND.sync_scope(k, f),
        None => f(),
    }
}

/// The agent the current run was started for ([`gate::RunRequest::agent`]),
/// which overrides the session's own agent tag on its rows.
pub(crate) fn current_run_agent() -> Option<AgentNote> {
    RUN_AGENT.try_with(Clone::clone).ok().flatten()
}

/// The tab the current run was started from ([`gate::RunRequest::tab`]):
/// every row the run logs carries it.
pub(crate) fn current_run_tab() -> Option<u64> {
    RUN_TAB.try_with(|t| *t).ok().flatten()
}

/// Runs `work` as the run of `agent` started from `tab` (see
/// [`current_run_agent`], [`current_run_tab`]).
pub(crate) async fn as_run_of<T>(agent: Option<AgentNote>, tab: Option<u64>, work: impl std::future::Future<Output = T>) -> T {
    RUN_AGENT.scope(agent, RUN_TAB.scope(tab, work)).await
}

/// The name the current run gave the statement now running, if any.
pub(crate) fn current_run_name() -> Option<gate::RunName> {
    let ix = RUN_STATEMENT.try_with(|i| *i).unwrap_or(0);
    RUN_NAMES.try_with(|names| names.iter().find(|n| n.statement == ix).cloned()).ok().flatten()
}

/// A statement not sent because its run's handle was dropped.
pub(crate) const RUN_STOPPED: &str = "Not run: the run was stopped.";
/// A statement sent to a session already closed.
pub(crate) const SESSION_CLOSED: &str = "Not run: the session was closed.";

/// What [`UserSession::apply_edits`] committed (the plan Review showed is
/// what ran).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedEdits {
    /// Statements run between BEGIN and COMMIT.
    pub statements: usize,
}

/// The result of one statement of a script.
#[derive(Debug)]
pub struct StatementResult {
    pub sql: String,
    pub outcome: Outcome,
    /// Server round-trip time, including fetching the rows.
    pub elapsed: Duration,
    /// Why the statement failed, when `outcome` is an error.
    pub error_kind: Option<ErrorKind>,
    /// Something to say about a statement that ran (the read-only drift
    /// it caused was restored).
    pub note: Option<String>,
    /// Read, write or DDL, by the session's dialect (for presentation).
    pub kind: engine::StatementKind,
    /// MySQL: the warnings the server counted for the statement (the
    /// client's "1 row in set, 1 warning"); 0 elsewhere.
    pub warnings: u32,
    /// The SQL actually sent when Jnana rewrote the statement (Oracle's
    /// LIMIT as FETCH FIRST, a terminal's bind-variable block); `None`
    /// when it was sent as typed.
    pub sent: Option<String>,
}

/// The outcome of a COMMIT the link dropped under (the approved "Outcome
/// unknown" copy).
pub(crate) const COMMIT_UNKNOWN: &str =
    "Outcome unknown. The connection dropped while COMMIT ran: the transaction may or may not be committed. Check the data before you redo any of it.";

pub(crate) const SESSION_LOST: &str = "The connection to the server was lost. Reconnect to continue; the statement was not retried.";

/// Classification of a failed statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// The server rejected or aborted the statement; the session is fine.
    Server,
    /// The session was already lost, so nothing was sent; Jnana never
    /// retries it. Offer [`Connection::reconnect`] and let the user run it
    /// again.
    SessionLost,
    /// The link dropped while the statement ran: it may or may not have
    /// taken effect ([`Outcome::Unknown`]).
    OutcomeUnknown,
    /// The gate refused it right before it was sent (the session changed
    /// since the run was checked); nothing was sent.
    Refused,
}

// ---------------------------------------------------------------------------
// Schema model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    Table,
    View,
    MaterializedView,
}

impl ObjectKind {
    pub fn label(self) -> &'static str {
        match self {
            ObjectKind::Table => "table",
            ObjectKind::View => "view",
            ObjectKind::MaterializedView => "materialized view",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DbObject {
    pub schema: String,
    pub name: String,
    pub kind: ObjectKind,
    /// Planner/statistics estimate, not an exact count.
    pub row_estimate: Option<i64>,
    pub size_bytes: Option<i64>,
}

/// The objects of one connection as loaded at a point in time, for sharing
/// between the sidebar, completion and the command palette.
#[derive(Debug, Clone)]
pub struct SchemaSnapshot {
    pub objects: Vec<DbObject>,
    pub loaded_at: chrono::DateTime<chrono::Local>,
}

impl SchemaSnapshot {
    pub fn new(objects: Vec<DbObject>) -> Self {
        Self { objects, loaded_at: chrono::Local::now() }
    }

    /// Case-insensitive lookup by schema and name.
    pub fn find(&self, schema: &str, name: &str) -> Option<&DbObject> {
        self.objects.iter().find(|o| o.schema.eq_ignore_ascii_case(schema) && o.name.eq_ignore_ascii_case(name))
    }

    /// Distinct schema names, in object order (objects are sorted by schema).
    pub fn schemas(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for o in &self.objects {
            if out.last() != Some(&o.schema.as_str()) {
                out.push(&o.schema);
            }
        }
        out
    }
}

#[derive(Debug, Clone)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub primary_key: bool,
    /// Part of a foreign key, where the engine reads it with the columns
    /// (Oracle); elsewhere false, and the constraints tell.
    pub foreign_key: bool,
    pub default: Option<String>,
    /// The base type a bound value is cast to, without modifiers
    /// (PostgreSQL: `format_type(atttypid, NULL)`); `None` elsewhere.
    pub bind_type: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerInfo {
    pub version: String,
    /// The session's database: PostgreSQL `current_database()`, Oracle the
    /// service, MySQL `DATABASE()` (empty when none; updated after `USE`).
    pub current_database: String,
    /// The session's current schema: PostgreSQL `current_schema()`, Oracle
    /// `SYS_CONTEXT('USERENV','CURRENT_SCHEMA')`; empty on MySQL (a
    /// database is its schema) or when there is none. Read when the session
    /// opens or reconnects and after a statement that can change it (`SET
    /// search_path`, `ALTER SESSION SET CURRENT_SCHEMA`, `USE`, …).
    pub current_schema: String,
    pub current_user: String,
    /// Backend process / session id on the server, shown for transparency and
    /// used to cancel running statements.
    pub session_id: String,
}

// ---------------------------------------------------------------------------
// Activity log — every statement sent to a server, by the user or by Jnana.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Typed and run by the user.
    User,
    /// Issued by Jnana itself (schema browsing, session setup, cancel...).
    Internal,
}

#[derive(Debug, Clone)]
pub struct ActivityEntry {
    pub at: chrono::DateTime<chrono::Local>,
    /// Display name of the connection.
    pub connection: String,
    /// `ConnectionProfile::id` of the connection, when known.
    pub connection_id: Option<uuid::Uuid>,
    /// Position in the log, assigned by [`ActivityLog::push`]: starts at 1 and
    /// only grows, also across `clear` and trimming.
    pub seq: u64,
    pub origin: Origin,
    pub sql: String,
    pub elapsed: Duration,
    pub status: Result<String, String>,
    /// The query connection that ran it; `None` for the UI and cancel
    /// connections and the connection's own lines.
    pub session: Option<SessionId>,
    /// Which of the connection's server sessions ran it (Activity's tag);
    /// `None` for the connection's own lines (connect, disconnect).
    pub lane: Option<Lane>,
    /// That server session's id (pid / thread / SID), once known.
    pub pid: Option<String>,
    /// A bound statement's SQL and values (generated edits): `sql` then has
    /// the engine's placeholders (decision D5, step 6.2).
    pub binds: Option<Arc<bind::BoundStatement>>,
    /// The engine of the connection (to render `binds`); `None` when unknown.
    pub engine: Option<Engine>,
    /// The AI agent that sent it, and the reason it gave (an agent's
    /// terminal, docs/AGENTS.md); `None` for the user's own and Jnana's
    /// statements.
    pub agent: Option<AgentNote>,
    /// The query's name (phase 12), from the run's [`gate::RunRequest::names`];
    /// `None` for Jnana's own statements and unnamed ones.
    pub name: Option<String>,
    /// What the server said about this statement, in order, exactly as it
    /// said it (each [`Notice`]'s severity, message, detail and hint as the
    /// driver read them): PostgreSQL's notices, MariaDB/MySQL's SHOW
    /// WARNINGS rows, and for a query tab's run Oracle's DBMS_OUTPUT lines
    /// (severity `OUTPUT`). Filled for the user's statements, also when one
    /// failed; empty for Jnana's own and when the server said nothing.
    pub notices: Vec<Notice>,
    /// The tab whose run logged it ([`gate::RunRequest::tab`], an opaque
    /// tag the UI chooses): every row of that run, Jnana's own included
    /// (guards, DBMS_OUTPUT reads, a grid edit's BEGIN and COMMIT). `None`
    /// outside a tagged run.
    pub tab: Option<u64>,
    /// What one of Jnana's own statements was for, when Jnana knows it
    /// (a reconnect's rows); `None` for the user's statements and where
    /// Activity reads it from the SQL (catalog reads, cancels, set-up).
    pub own: Option<OwnKind>,
    /// Jnana's own words about the statement, never the server's (those are
    /// `notices`): what a setting change did beyond the statement ("Turning
    /// autocommit on committed the open transaction."), or what became of a
    /// statement the connection dropped under ("Outcome unknown", "Rolled
    /// back with transaction 7"). `None` for most rows.
    pub note: Option<(NoteTone, String)>,
    /// Who asked to stop the statement, when it was stopped and the asker
    /// said who it was ([`RunHandle::cancel_by`]): "Stopped by you",
    /// "Stopped by LedgerBot". `None` when it wasn't stopped, or was stopped
    /// without a name (a closed tab, [`RunCancel::cancel`]): then Activity
    /// can say only "Stopped".
    pub cancelled_by: Option<CancelledBy>,
    /// The transaction the statement ran in, when it ran in one: the one
    /// open when it was sent, or the one it opened (a first write with
    /// autocommit off, BEGIN). The statement ending a transaction (COMMIT,
    /// ROLLBACK, Jnana's own) carries the one it ended. Unique per
    /// connection (`connection_id`), never reused: the transaction's later
    /// fate ([`SessionEvent`]: committed, rolled back by the user, a
    /// timeout or the server) applies to every row carrying its id.
    pub txn: Option<TxnId>,
}

/// Who asked to stop a running statement.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CancelledBy {
    /// The user: Esc, the stop button, the gutter's stop.
    User,
    /// An agent, by the name its session **registered** (phase 17g), never
    /// the MCP client's own name.
    Agent(Arc<str>),
    /// Jnana itself, on no one's request (quitting stops an agent's code
    /// run): neither the user nor the agent asked.
    Jnana,
}

impl CancelledBy {
    /// The agent behind `tag`, by its registered name; `None` when it has
    /// registered none (the caller must not fall back to the client name).
    pub fn agent(tag: &AgentTag) -> Option<Self> {
        tag.agent_name().map(CancelledBy::Agent)
    }
}

/// How an [`ActivityEntry::note`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoteTone {
    /// The statement did more than it says (a drift note: a setting change
    /// that committed, a unit created with compilation errors, a safety
    /// setting turned back on).
    Warning,
    /// The connection dropped while it ran, outside a transaction or while
    /// it committed: it may or may not have taken effect.
    Unknown,
    /// News, nothing to act on: the connection dropped while it ran inside
    /// a transaction, which the server rolled back (it has no effect), or
    /// Oracle's LIMIT rewrite saying how it was sent ("Ran as: …").
    Muted,
}

impl NoteTone {
    /// The tone as the Activity export writes it.
    pub fn key(self) -> &'static str {
        match self {
            NoteTone::Warning => "warning",
            NoteTone::Unknown => "unknown",
            NoteTone::Muted => "muted",
        }
    }
}

/// What Jnana itself knows about a statement it logs, apart from the
/// server's notices: [`ActivityEntry::note`] and
/// [`ActivityEntry::cancelled_by`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Said {
    pub note: Option<(NoteTone, String)>,
    pub cancelled_by: Option<CancelledBy>,
    pub txn: Option<TxnId>,
}

/// The transaction a statement ran in ([`ActivityEntry::txn`]), from the
/// session's open transaction `before` it was sent and `after` it finished:
/// the one it ran inside (also when it ended it: COMMIT, ROLLBACK, a server
/// rollback, a MySQL BEGIN committing the open one), else the one it opened.
pub(crate) fn statement_txn(before: Option<TxnId>, after: Option<TxnId>) -> Option<TxnId> {
    before.or(after)
}

/// The note of a statement that ran: Oracle's LIMIT rewrite ("Ran as: …")
/// says how it was sent and reads muted; anything else drifted (a warning).
pub(crate) fn drift_note(note: String) -> (NoteTone, String) {
    let tone = if note.starts_with(console::limit::RAN_AS) { NoteTone::Muted } else { NoteTone::Warning };
    (tone, note)
}

/// The note of a statement that was running when the link dropped.
pub(crate) fn lost_note(in_flight: &InFlight) -> (NoteTone, String) {
    match in_flight {
        InFlight::RolledBack { txn, .. } => (NoteTone::Muted, format!("Rolled back with transaction {txn}")),
        InFlight::Unknown { .. } => (NoteTone::Unknown, "Outcome unknown".to_string()),
    }
}

/// What one of Jnana's own statements was for (Activity says so instead of
/// "Jnana read the catalog"): the steps of opening a server session, the
/// first time or again after it was lost, on every lane (a user session,
/// the UI connection, the cancel connection).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OwnKind {
    /// Opening a server session the first time (the `-- connect` row).
    Connect,
    /// Setting up a new session (the profile's setup and safety statements
    /// and their checks, `sql_mode`, Oracle's DBMS_OUTPUT).
    SetUp,
    /// Reading a new session's server details (version, user, session id,
    /// type names, current database or schema).
    ConnectCheck,
    /// Opening the new server session of a lost one (the `-- reconnect`
    /// row, a lane's `-- connect` row when it reopens).
    Reconnect,
    /// [`OwnKind::SetUp`] on the session that replaced a lost one: its
    /// settings restored.
    RestoreSettings,
    /// [`OwnKind::ConnectCheck`] after a reconnect.
    ServerCheck,
}

impl OwnKind {
    /// The kind as the Activity export writes it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::SetUp => "set_up",
            Self::ConnectCheck => "connect_check",
            Self::Reconnect => "reconnect",
            Self::RestoreSettings => "restore_settings",
            Self::ServerCheck => "server_check",
        }
    }
}

/// An empty Internal entry, so tests and callers can name only the fields
/// they set (`..Default::default()`) and keep compiling as fields are added.
impl Default for ActivityEntry {
    fn default() -> Self {
        Self {
            at: chrono::Local::now(),
            connection: String::new(),
            connection_id: None,
            seq: 0,
            origin: Origin::Internal,
            sql: String::new(),
            elapsed: Duration::ZERO,
            status: Ok(String::new()),
            session: None,
            lane: None,
            pid: None,
            binds: None,
            engine: None,
            agent: None,
            name: None,
            notices: Vec::new(),
            tab: None,
            own: None,
            note: None,
            cancelled_by: None,
            txn: None,
        }
    }
}

/// Who sent a statement for an agent, and why (Activity's agent lines).
/// `Default` lets callers build one with `..Default::default()`, so fields
/// added later do not break them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AgentNote {
    /// The client's name as it gave it ("Claude Code").
    pub name: Arc<str>,
    /// The reason it gave for the statement it ran.
    pub reason: Option<Arc<str>>,
    /// The name its session registered ("RaviBot", phase 17g), as it was
    /// when the row was made (decision 33).
    pub agent_name: Option<Arc<str>>,
    /// The code run and step that sent it (phase 17f): `code_run`,
    /// `code_step`, `code_sha`, `code_saved`.
    pub code: Option<agents::code_runs::CodeStepRef>,
}

/// An agent's session tag: its name, and the reason for the statement it
/// is running now (set before each run, read by every Activity line).
#[derive(Debug)]
pub struct AgentTag {
    pub name: Arc<str>,
    reason: parking_lot::RwLock<Option<Arc<str>>>,
    /// The name the session registered (phase 17g); renaming changes it
    /// from the next row on.
    agent_name: parking_lot::RwLock<Option<Arc<str>>>,
    /// The code step being run now (phase 17f), if the agent's statement
    /// comes from a code run.
    code: parking_lot::RwLock<Option<agents::code_runs::CodeStepRef>>,
    /// The agent runs what the session runs now (phase 9: the user types in
    /// the same terminal, and the user's runs carry no tag).
    active: std::sync::atomic::AtomicBool,
}

impl AgentTag {
    pub fn new(name: Arc<str>) -> Self {
        Self {
            name,
            reason: parking_lot::RwLock::new(None),
            agent_name: parking_lot::RwLock::new(None),
            code: parking_lot::RwLock::new(None),
            active: std::sync::atomic::AtomicBool::new(true),
        }
    }

    /// [`AgentTag::new`] with the name the session registered already set
    /// (`display`), so its first rows carry it, never the program's name.
    pub fn named(name: Arc<str>, display: Option<&str>) -> Self {
        let tag = Self::new(name);
        tag.set_agent_name(display);
        tag
    }

    /// The name the session registered ("RaviBot"); `None` clears it.
    pub fn set_agent_name(&self, name: Option<&str>) {
        *self.agent_name.write() = name.map(str::trim).filter(|n| !n.is_empty()).map(Arc::from);
    }

    pub fn agent_name(&self) -> Option<Arc<str>> {
        self.agent_name.read().clone()
    }

    /// The code step the agent's next statements belong to; `None` outside
    /// a code run.
    pub fn set_code_step(&self, step: Option<agents::code_runs::CodeStepRef>) {
        *self.code.write() = step;
    }

    pub fn code_step(&self) -> Option<agents::code_runs::CodeStepRef> {
        self.code.read().clone()
    }

    /// Whether the session's current run is the agent's.
    pub fn set_active(&self, active: bool) {
        self.active.store(active, std::sync::atomic::Ordering::Relaxed);
    }

    /// The note for an Activity line: only while the agent runs.
    pub fn active_note(&self) -> Option<AgentNote> {
        self.active.load(std::sync::atomic::Ordering::Relaxed).then(|| self.note())
    }

    /// The reason the agent gave for what it runs next.
    pub fn set_reason(&self, reason: Option<&str>) {
        *self.reason.write() = reason.map(str::trim).filter(|r| !r.is_empty()).map(Arc::from);
    }

    pub fn reason(&self) -> Option<Arc<str>> {
        self.reason.read().clone()
    }

    pub fn note(&self) -> AgentNote {
        AgentNote { name: self.name.clone(), reason: self.reason(), agent_name: self.agent_name(), code: self.code_step() }
    }
}

/// A terminal opened for an AI agent over MCP (docs/AGENTS.md): who it is,
/// and whether its access there is read only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSession {
    /// The client's name as it gave it ("Claude Code").
    pub name: Arc<str>,
    /// Writes are refused on this session (and the server session is
    /// read-only where the engine enforces it), whatever the profile says.
    pub read_only: bool,
    /// Each write waits for the user's Allow on the permission card; false
    /// when the user always allows this agent (or the session is read-only).
    pub ask_writes: bool,
}

impl AgentSession {
    /// The refusal of a write on a read-only agent session: only the
    /// connection's own Read-only switch makes one.
    pub fn read_only_message(&self) -> String {
        format!(
            "This connection is read-only, so agents may only read here. {} was told the same. To let agents write here, turn off Read-only in the connection’s Safety settings.",
            self.name
        )
    }
}

/// Who runs a terminal's next input (phase 9, docs/PHASE9.md): the user
/// (also when the agent assisted), or the agent with its access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Runner {
    #[default]
    User,
    Agent,
}

impl ActivityEntry {
    /// The statement cell: the first line of the SQL, then the values of a
    /// bound statement (`  -- $1 = 'cancelled', $2 = 10`, copy C3).
    pub fn statement_line(&self) -> String {
        let first = self.sql.lines().next().unwrap_or("").to_string();
        match (&self.binds, self.engine) {
            (Some(b), Some(e)) if !b.binds.is_empty() => format!("{first}  -- {}", b.values_line(e, engine::LiteralStyle::default())),
            _ => first,
        }
    }

    /// What Copy cell copies: the full SQL, with a bound statement's values
    /// comment on its own line.
    pub fn copied_sql(&self) -> String {
        match (&self.binds, self.engine) {
            (Some(b), Some(e)) => b.copied(e, engine::LiteralStyle::default()),
            _ => self.sql.clone(),
        }
    }

    /// A bound statement written with literals ("Copy as literal SQL");
    /// `None` for a statement without values.
    pub fn literal_sql(&self) -> Option<String> {
        match (&self.binds, self.engine) {
            (Some(b), Some(e)) if !b.binds.is_empty() => Some(b.literal(e, engine::LiteralStyle::default())),
            _ => None,
        }
    }

    /// The row as the Activity export writes it (one JSON object; a line of
    /// a `.jsonl` export). Agent rows carry the agent's client name, its
    /// registered `agent_name`, the reason, and for a code run's steps the
    /// debug reference `code_run`, `code_step`, `code_sha` and `code_saved`
    /// (docs/PHASE17.md, decision 9). Absent values are left out.
    pub fn export_json(&self) -> serde_json::Value {
        use serde_json::{Map, Value, json};
        let mut o = Map::new();
        o.insert("seq".into(), json!(self.seq));
        o.insert("at".into(), json!(self.at.to_rfc3339()));
        o.insert("connection".into(), json!(self.connection));
        if let Some(id) = self.connection_id {
            o.insert("connection_id".into(), json!(id.to_string()));
        }
        let origin = match (self.origin, &self.agent) {
            (_, Some(_)) => "agent",
            (Origin::User, None) => "user",
            (Origin::Internal, None) => "jnana",
        };
        o.insert("origin".into(), json!(origin));
        if let Some(lane) = self.lane {
            let lane = match lane {
                Lane::Query => "query",
                Lane::Ui => "ui",
                Lane::Cancel => "cancel",
            };
            o.insert("lane".into(), json!(lane));
        }
        if let Some(s) = self.session {
            o.insert("session".into(), json!(s.number()));
        }
        if let Some(pid) = &self.pid {
            o.insert("pid".into(), json!(pid));
        }
        o.insert("sql".into(), json!(self.copied_sql()));
        o.insert("elapsed_ms".into(), json!(self.elapsed.as_secs_f64() * 1000.0));
        match &self.status {
            Ok(s) => {
                o.insert("ok".into(), Value::Bool(true));
                o.insert("status".into(), json!(s));
            }
            Err(e) => {
                o.insert("ok".into(), Value::Bool(false));
                o.insert("error".into(), json!(e));
            }
        }
        if let Some(name) = &self.name {
            o.insert("name".into(), json!(name));
        }
        if let Some(tab) = self.tab {
            o.insert("tab".into(), json!(tab));
        }
        if let Some(own) = self.own {
            o.insert("purpose".into(), json!(own.key()));
        }
        if !self.notices.is_empty() {
            let notices: Vec<Value> = self
                .notices
                .iter()
                .map(|n| {
                    let mut m = Map::new();
                    m.insert("severity".into(), json!(n.severity));
                    m.insert("message".into(), json!(n.message));
                    if let Some(d) = &n.detail {
                        m.insert("detail".into(), json!(d));
                    }
                    if let Some(h) = &n.hint {
                        m.insert("hint".into(), json!(h));
                    }
                    Value::Object(m)
                })
                .collect();
            o.insert("notices".into(), Value::Array(notices));
        }
        if let Some((tone, text)) = &self.note {
            o.insert("note".into(), json!({ "tone": tone.key(), "text": text }));
        }
        match &self.cancelled_by {
            Some(CancelledBy::User) => {
                o.insert("cancelled_by".into(), json!({ "by": "user" }));
            }
            Some(CancelledBy::Agent(name)) => {
                o.insert("cancelled_by".into(), json!({ "by": "agent", "agent_name": &**name }));
            }
            Some(CancelledBy::Jnana) => {
                o.insert("cancelled_by".into(), json!({ "by": "jnana" }));
            }
            None => {}
        }
        if let Some(txn) = self.txn {
            o.insert("txn".into(), json!(txn.get()));
        }
        if let Some(a) = &self.agent {
            o.insert("agent".into(), json!(&*a.name));
            if let Some(n) = &a.agent_name {
                o.insert("agent_name".into(), json!(&**n));
            }
            if let Some(r) = &a.reason {
                o.insert("reason".into(), json!(&**r));
            }
            if let Some(c) = &a.code {
                o.insert("code_run".into(), json!(c.run.to_string()));
                o.insert("code_step".into(), json!(c.step));
                o.insert("code_sha".into(), json!(c.sha.as_str()));
                if let Some(saved) = &c.saved {
                    o.insert("code_saved".into(), json!(saved));
                }
            }
        }
        Value::Object(o)
    }
}

/// A page of the log read by cursor ([`ActivityLog::read`]).
#[derive(Debug, Clone, Default)]
pub struct LogPage {
    /// Entries after the cursor, oldest first.
    pub entries: Vec<ActivityEntry>,
    /// The newest sequence number in the log (the next cursor when the page
    /// holds everything).
    pub last_seq: u64,
    /// Entries after the cursor the ring already dropped.
    pub missed: u64,
}

#[derive(Default)]
struct LogInner {
    entries: std::collections::VecDeque<ActivityEntry>,
    last_seq: u64,
    /// Highest sequence number dropped by trimming (not by `clear`).
    trimmed_through: u64,
    /// Entries kept with `Origin::User`.
    user: usize,
}

/// The statement log: a ring of the last [`ActivityLog::CAP`] statements,
/// read by sequence number.
#[derive(Clone)]
pub struct ActivityLog {
    inner: Arc<Mutex<LogInner>>,
    seq: Arc<tokio::sync::watch::Sender<u64>>,
}

impl Default for ActivityLog {
    fn default() -> Self {
        Self { inner: Arc::default(), seq: Arc::new(tokio::sync::watch::Sender::new(0)) }
    }
}

impl ActivityLog {
    const CAP: usize = 5_000;

    /// Appends `entry`, overwriting its `seq` with the next sequence number,
    /// which it returns.
    pub fn push(&self, mut entry: ActivityEntry) -> u64 {
        let seq = {
            let mut log = self.inner.lock();
            if log.entries.len() >= Self::CAP {
                let dropped: Vec<ActivityEntry> = log.entries.drain(..Self::CAP / 10).collect();
                log.user -= dropped.iter().filter(|e| e.origin == Origin::User).count();
                if let Some(last) = dropped.last() {
                    log.trimmed_through = last.seq;
                }
            }
            log.last_seq += 1;
            entry.seq = log.last_seq;
            if entry.origin == Origin::User {
                log.user += 1;
            }
            log.entries.push_back(entry);
            // Published under the lock, so the watch never goes back.
            self.seq.send_replace(log.last_seq);
            log.last_seq
        };
        seq
    }

    /// Entries with `seq > after`, oldest first, at most `max` (the oldest
    /// ones); `missed` counts entries after `after` the ring already dropped.
    pub fn read(&self, after: u64, max: usize) -> LogPage {
        let log = self.inner.lock();
        let start = log.entries.partition_point(|e| e.seq <= after);
        LogPage {
            entries: log.entries.range(start..).take(max).cloned().collect(),
            last_seq: log.last_seq,
            missed: log.trimmed_through.saturating_sub(after),
        }
    }

    /// The last sequence number, updated on every push and clear
    /// (runtime-agnostic: awaitable from any executor).
    pub fn watch(&self) -> tokio::sync::watch::Receiver<u64> {
        self.seq.subscribe()
    }

    /// Entries kept: `(user, all)`.
    pub fn counts(&self) -> (usize, usize) {
        let log = self.inner.lock();
        (log.user, log.entries.len())
    }

    /// Entries with `seq > seq`, oldest first; clones only those.
    pub fn since(&self, seq: u64) -> Vec<ActivityEntry> {
        self.read(seq, usize::MAX).entries
    }

    /// Sequence number of the newest entry ever pushed (0 if none).
    pub fn last_seq(&self) -> u64 {
        self.inner.lock().last_seq
    }

    pub fn len(&self) -> usize {
        self.inner.lock().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Drops every entry; the sequence keeps growing.
    pub fn clear(&self) {
        let mut log = self.inner.lock();
        log.entries.clear();
        log.user = 0;
        // Watchers see a change even though the sequence did not move.
        let last = log.last_seq;
        self.seq.send_modify(|s| *s = last);
    }
}

/// Which kind of server session ran a statement (Activity tags it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// A query connection from the pool.
    Query,
    /// The UI connection: the app's own reads (schema, completion), not
    /// counted in the limit.
    Ui,
    /// The short connection that only sends cancel requests.
    Cancel,
}

/// A server session's id as its tracer logs it (changes on reconnect).
pub(crate) type PidCell = Arc<parking_lot::RwLock<Option<String>>>;

/// Context passed to backends so they can log what they send.
#[derive(Clone)]
pub struct Tracer {
    pub log: ActivityLog,
    pub connection: String,
    pub connection_id: Option<uuid::Uuid>,
    /// The user session it logs for; `None` for the lanes.
    pub session: Option<SessionId>,
    /// The connection's engine, to render bound values.
    pub engine: Option<Engine>,
    /// The kind of server session it logs for (`None`: the connection's own lines).
    pub lane: Option<Lane>,
    /// That session's server id, read when each entry is logged.
    pid: Option<PidCell>,
    /// Told the sequence number of every entry it appends (the session's
    /// `LogAppended`). Never called with the session lock held.
    on_append: Option<Arc<dyn Fn(u64) + Send + Sync>>,
    /// The agent whose session it logs for (docs/AGENTS.md).
    pub agent: Option<Arc<AgentTag>>,
}

impl Tracer {
    /// A tracer for `connection` that only appends to `log`.
    pub fn new(log: ActivityLog, connection: String, connection_id: Option<uuid::Uuid>) -> Self {
        Self { log, connection, connection_id, session: None, engine: None, lane: None, pid: None, on_append: None, agent: None }
    }

    /// The same tracer, naming the connection's engine.
    pub fn with_engine(mut self, engine: Engine) -> Self {
        self.engine = Some(engine);
        self
    }

    /// A copy logging for query connection `id`, announcing entries to `on_append`.
    pub(crate) fn for_session(&self, id: SessionId, on_append: Arc<dyn Fn(u64) + Send + Sync>) -> Self {
        Self { session: Some(id), lane: Some(Lane::Query), on_append: Some(on_append), ..self.clone() }
    }

    /// The same tracer, logging as `lane` with the server id in `pid`.
    pub(crate) fn on_lane(&self, lane: Lane, pid: PidCell) -> Self {
        let session = if lane == Lane::Query { self.session } else { None };
        Self { session, lane: Some(lane), pid: Some(pid), ..self.clone() }
    }
}

impl Tracer {
    pub fn record(&self, origin: Origin, sql: &str, started: Instant, status: Result<String, String>) {
        self.push(origin, sql.trim().to_string(), None, started.elapsed(), status, Vec::new(), Said::default());
    }

    /// Logs a bound statement: its SQL with placeholders, and its values.
    pub fn record_bound(&self, origin: Origin, stmt: &bind::BoundStatement, started: Instant, status: Result<String, String>) {
        self.push(origin, stmt.sql.trim().to_string(), Some(Arc::new(stmt.clone())), started.elapsed(), status, Vec::new(), Said::default());
    }

    /// Logs a statement (bound or not) that took `elapsed`, with what the
    /// server said about it (`notices`, kept as they are).
    pub(crate) fn record_with_notices(
        &self,
        origin: Origin,
        sql: &str,
        bound: Option<&bind::BoundStatement>,
        elapsed: Duration,
        status: Result<String, String>,
        notices: Vec<Notice>,
    ) {
        self.record_noted(origin, sql, bound, elapsed, status, notices, Said::default());
    }

    /// [`Tracer::record_with_notices`], with what Jnana itself knows about
    /// the statement ([`Said`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_noted(
        &self,
        origin: Origin,
        sql: &str,
        bound: Option<&bind::BoundStatement>,
        elapsed: Duration,
        status: Result<String, String>,
        notices: Vec<Notice>,
        said: Said,
    ) {
        match bound {
            Some(b) => self.push(origin, b.sql.trim().to_string(), Some(Arc::new(b.clone())), elapsed, status, notices, said),
            None => self.push(origin, sql.trim().to_string(), None, elapsed, status, notices, said),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        &self,
        origin: Origin,
        sql: String,
        binds: Option<Arc<bind::BoundStatement>>,
        elapsed: Duration,
        status: Result<String, String>,
        notices: Vec<Notice>,
        said: Said,
    ) {
        // Mirror to the `log` facade, so a terminal run shows what failed
        // without opening the Activity panel (see the app's `logging` module).
        let first_line = sql.trim().lines().next().unwrap_or_default();
        match &status {
            Err(e) => log::warn!(target: "jnana::db", "[{}] {first_line} -> {e}", self.connection),
            Ok(s) => log::debug!(target: "jnana::db", "[{}] {first_line} -> {s} in {elapsed:?}", self.connection),
        }
        let seq = self.log.push(ActivityEntry {
            at: chrono::Local::now(),
            connection: self.connection.clone(),
            connection_id: self.connection_id,
            seq: 0,
            origin,
            sql,
            elapsed,
            status,
            session: self.session,
            lane: self.lane,
            pid: self.pid.as_ref().and_then(|p| p.read().clone()),
            binds,
            engine: self.engine,
            // The run's own agent (a step in a tab) before the session's tag.
            agent: current_run_agent().or_else(|| self.agent.as_ref().and_then(|a| a.active_note())),
            // Only the user's statements carry the run's names.
            name: if origin == Origin::User { current_run_name().map(|n| n.name) } else { None },
            notices,
            tab: current_run_tab(),
            own: if origin == Origin::Internal { OWN_KIND.try_with(|k| *k).ok() } else { None },
            note: said.note,
            cancelled_by: said.cancelled_by,
            txn: said.txn,
        });
        if let Some(on_append) = &self.on_append {
            on_append(seq);
        }
    }
}

// ---------------------------------------------------------------------------
// Sessions and backends
// ---------------------------------------------------------------------------

/// A user session of a connection: S1 opens at connect, the others on
/// demand (1-based; the lowest free number is reused).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(u8);

impl SessionId {
    /// The session opened at connect; open while the connection is.
    pub const FIRST: SessionId = SessionId(1);

    pub fn number(self) -> u8 {
        self.0
    }

    /// Session `n` (1-based); for tests and stand-ins.
    pub fn new(n: u8) -> Self {
        Self(n.max(1))
    }

    /// Terminal connection `n` (1-based): ids above every query connection's.
    pub fn terminal(n: u8) -> Self {
        Self(TERMINAL_BASE.saturating_add(n.max(1)))
    }

    /// A terminal tab's own connection ([`Connection::open_terminal`]),
    /// not a query connection of the pool.
    pub fn is_terminal(self) -> bool {
        self.0 > TERMINAL_BASE
    }
}

/// Terminal connections are numbered from here up (T1 is 101).
const TERMINAL_BASE: u8 = 100;

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_terminal() { write!(f, "T{}", self.0 - TERMINAL_BASE) } else { write!(f, "S{}", self.0) }
    }
}

/// Why [`Connection::open_session`] did not open one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenSessionError {
    /// All `limit` sessions are open.
    Limit { limit: u8 },
    Connect(ConnectError),
    /// The connection is closing.
    Closed,
}

impl std::fmt::Display for OpenSessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenSessionError::Limit { limit } => write!(f, "All {limit} sessions are in use."),
            OpenSessionError::Connect(e) => write!(f, "{e}"),
            OpenSessionError::Closed => f.write_str("The connection was closed."),
        }
    }
}

impl std::error::Error for OpenSessionError {}

/// The id the next session gets: the lowest number not open, within
/// `limit` (pure).
pub(crate) fn next_session_id(open: &[SessionId], limit: u8) -> Result<SessionId, OpenSessionError> {
    if open.len() >= limit as usize {
        return Err(OpenSessionError::Limit { limit });
    }
    (1..=limit).map(SessionId).find(|id| !open.contains(id)).ok_or(OpenSessionError::Limit { limit })
}

/// One user session's server connection.
pub(crate) enum SessionBackend {
    Postgres(crate::engine::postgres::driver::PgSession),
    MySql(crate::engine::mysql::driver::MySession),
    Oracle(crate::engine::oracle::driver::OraSession),
}

impl SessionBackend {
    /// The engine's driver behind this session.
    pub(crate) fn driver(&self) -> &dyn engine::SessionDriver {
        match self {
            SessionBackend::Postgres(b) => b,
            SessionBackend::MySql(b) => b,
            SessionBackend::Oracle(b) => b,
        }
    }

    /// Runs one statement, with `binds` for its placeholders (generated
    /// edits only). `early_stop` cancels a fetch the sink stopped early
    /// (through the control lane).
    pub(crate) async fn execute(
        &self,
        stmt: &str,
        binds: &[bind::Bind],
        sink: &mut stream::Sink<'_>,
        early_stop: Option<&control::Canceller>,
    ) -> Result<Exec> {
        self.driver().execute(stmt, binds, sink, early_stop).await
    }

    pub(crate) async fn ping(&self) -> bool {
        self.driver().ping().await
    }

    pub(crate) async fn close(&self) {
        self.driver().close().await
    }

    /// See [`engine::SessionDriver::peer_closed`].
    pub(crate) fn peer_closed(&self) -> Option<bool> {
        self.driver().peer_closed()
    }

    /// What the control lane cancels for this session.
    pub(crate) fn target(&self) -> control::Target {
        self.driver().target()
    }

    /// How literals are written for this session (MySQL: its SQL mode).
    pub(crate) fn literal_style(&self) -> engine::LiteralStyle {
        match self {
            SessionBackend::MySql(b) => b.literal_style(),
            _ => engine::LiteralStyle::default(),
        }
    }
}

/// The session's current schema as last read from the server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionSchema {
    pub current: Option<String>,
    /// PostgreSQL only: `current_setting('search_path')`.
    pub search_path: Option<String>,
}

// ---------------------------------------------------------------------------
// Connection events
// ---------------------------------------------------------------------------

/// What a connection publishes: its capabilities, and every session's
/// opening, events and closing, merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionEvent {
    /// First item of a stream; again on change.
    Capabilities(Capabilities),
    /// Then that session's `State`. Published again after the session is
    /// reconnected, with the new server details.
    SessionOpened { session: SessionId, info: ServerInfo },
    Session { session: SessionId, event: SessionEvent },
    /// The last item for that session.
    SessionClosed { session: SessionId },
    /// The query connection pool changed: who holds which connection, pins,
    /// waiting runs, the limit (see [`pool`]).
    Pool(PoolSnapshot),
    /// The UI connection changed: opened, a read started or ended.
    UiConnection(UiConnection),
}

/// A subscription to a connection's events: unbounded, so a subscriber that
/// falls behind loses nothing. First `Capabilities`, then `SessionOpened` and
/// `State` per open session, then `Pool` and `UiConnection`; each session's
/// events keep their order. It
/// ends when the connection is closed or dropped. Usable from any executor.
pub struct ConnectionEvents(tokio::sync::mpsc::UnboundedReceiver<ConnectionEvent>);

impl ConnectionEvents {
    pub async fn recv(&mut self) -> Option<ConnectionEvent> {
        self.0.recv().await
    }

    pub fn try_recv(&mut self) -> Option<ConnectionEvent> {
        self.0.try_recv().ok()
    }
}

impl futures::Stream for ConnectionEvents {
    type Item = ConnectionEvent;

    fn poll_next(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<ConnectionEvent>> {
        self.0.poll_recv(cx)
    }
}

impl std::fmt::Debug for ConnectionEvents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ConnectionEvents")
    }
}

/// The connection's subscribers. Lock order: a session's lock, then this
/// one, never the reverse.
#[derive(Default)]
pub(crate) struct Fanout {
    subscribers: Mutex<Vec<tokio::sync::mpsc::UnboundedSender<ConnectionEvent>>>,
    closed: std::sync::atomic::AtomicBool,
}

impl Fanout {
    pub(crate) fn publish(&self, e: ConnectionEvent) {
        self.subscribers.lock().retain(|s| s.send(e.clone()).is_ok());
    }

    /// A session's event (called under that session's lock).
    pub(crate) fn session(&self, session: SessionId, event: &SessionEvent) {
        self.publish(ConnectionEvent::Session { session, event: event.clone() });
    }

    /// Registers a subscriber whose stream starts with `first`.
    fn subscribe(&self, first: Vec<ConnectionEvent>) -> ConnectionEvents {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        for e in first {
            let _ = tx.send(e);
        }
        // Checked and registered under one lock, so `close` can't fall between.
        let mut subscribers = self.subscribers.lock();
        if !self.closed.load(std::sync::atomic::Ordering::SeqCst) {
            subscribers.push(tx);
        }
        ConnectionEvents(rx)
    }

    fn close(&self) {
        let mut subscribers = self.subscribers.lock();
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        subscribers.clear();
    }
}

// ---------------------------------------------------------------------------
// The connection
// ---------------------------------------------------------------------------

/// What every session and lane of a connection shares.
pub(crate) struct Shared {
    pub profile: ConnectionProfile,
    /// The connection's tracer: the metadata and control lanes log with it
    /// (`session: None`); sessions log with [`Tracer::for_session`] copies.
    pub tracer: Tracer,
    /// S1 when connected, for `info` of the lanes.
    pub info: ServerInfo,
    history: Mutex<Option<Arc<History>>>,
    /// History keeps read results ([`ConnectionProfile::keep_results`],
    /// changed with [`Connection::set_keep_results`]).
    keep_results: std::sync::atomic::AtomicBool,
    /// Confirm commits as set now ([`ConnectionProfile::confirm_commits`],
    /// changed with [`Connection::set_confirm_commits`], e.g. by the
    /// terminal's Autocommit checkbox): applies from the next statement.
    confirm_commits: std::sync::atomic::AtomicBool,
    /// Primary keys read for History's row keys, by (schema, table)
    /// (`None`: the table has none); emptied by a DDL statement.
    primary_keys: Mutex<std::collections::HashMap<(String, String), Option<Vec<String>>>>,
    pub transport: parking_lot::RwLock<connect::Transport>,
    /// One reconnect (and transport re-establishment) at a time.
    pub reconnecting: tokio::sync::Mutex<()>,
    pub control: control::ControlLane,
    capabilities: parking_lot::RwLock<Capabilities>,
    pub ids: Arc<session::IdSource>,
    pub fanout: Fanout,
    pub clock: Arc<dyn Clock>,
    pub meta: meta::MetaScheduler,
    /// The open sessions, for lookups from inside (the connection owns them).
    registry: parking_lot::RwLock<Vec<std::sync::Weak<UserSession>>>,
    /// The query connection pool (see [`pool`]).
    pub pool: Mutex<pool::PoolState>,
    /// The UI connection as last published.
    pub ui: Mutex<UiConnection>,
    /// The UI connection's server id, for its Activity lines.
    pub ui_pid: PidCell,
    /// The connection, for the pool's opens and closes (set once it exists).
    pub owner: OnceLock<std::sync::Weak<Connection>>,
}

impl Shared {
    /// Whether commits wait for the user's Commit now: the live flag, or
    /// Production (always).
    pub(crate) fn confirms_commits(&self) -> bool {
        self.confirm_commits.load(std::sync::atomic::Ordering::Relaxed) || self.profile.environment == Some(Environment::Production)
    }

    pub(crate) fn transport_alive(&self) -> bool {
        self.transport.read().alive()
    }

    pub(crate) fn session(&self, id: SessionId) -> Option<Arc<UserSession>> {
        self.registry.read().iter().filter_map(std::sync::Weak::upgrade).find(|s| s.id == id)
    }

    fn lane_target(&self) -> control::LaneTarget {
        let t = self.transport.read();
        control::LaneTarget { profile: t.resolved.clone(), endpoint: t.endpoint.clone() }
    }

    pub(crate) fn capabilities(&self) -> Capabilities {
        self.capabilities.read().clone()
    }

    fn set_capabilities(&self, caps: Capabilities) {
        // Published under the write lock: notifications keep the writes' order.
        let mut c = self.capabilities.write();
        if *c != caps {
            *c = caps.clone();
            self.fanout.publish(ConnectionEvent::Capabilities(caps));
        }
    }

    /// One cancel request for `target` through the control lane; a lane
    /// reopened on the way publishes the new capabilities.
    pub(crate) async fn cancel_with(&self, target: &control::Target, tracer: &Tracer) -> Result<(), control::CancelError> {
        let to = self.lane_target();
        let r = self.control.cancel(target, &to, tracer).await;
        let path = self.control.path();
        let caps = Capabilities { engine: self.profile.engine.capabilities(), cancel: path, session_limit: self.pool_limit() };
        self.set_capabilities(caps);
        r.map(|_| ())
    }

    /// The pool's limit now.
    pub(crate) fn pool_limit(&self) -> u8 {
        self.pool.lock().core.limit()
    }

    /// Updates the UI connection's state with `f` and publishes it.
    pub(crate) fn set_ui(&self, f: impl FnOnce(&mut UiConnection)) {
        let mut ui = self.ui.lock();
        let before = ui.clone();
        f(&mut ui);
        if *ui != before {
            self.fanout.publish(ConnectionEvent::UiConnection(ui.clone()));
        }
    }

    /// An early-stopped fetch's cancel (errors are logged by the lane).
    pub(crate) async fn cancel_target(&self, target: &control::Target, tracer: &Tracer) {
        let _ = self.cancel_with(target, tracer).await;
    }

    /// The limits to capture a read's result by, when History is set and
    /// this connection keeps results.
    pub(crate) fn result_capture_limits(&self) -> Option<history::HistoryLimits> {
        if !self.keep_results.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        self.history.lock().as_ref().map(|h| h.limits())
    }

    /// Records a user statement's run in History (queued; written in the
    /// background). `captured`: what the sink kept of a read's result;
    /// `columns`: the result's columns; `schema`: the session's current
    /// schema (for the row key of a plain one-table SELECT: the table's
    /// primary key, read on the metadata lane when it is open).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_history(
        self: &Arc<Self>,
        stmt: &str,
        class: StatementClass,
        elapsed: Duration,
        outcome: &StreamOutcome,
        status: &Result<String, String>,
        captured: Option<stream::Captured>,
        columns: &[Column],
        schema: Option<String>,
        agent: Option<AgentNote>,
    ) {
        let history = self.history.lock().clone();
        let Some(history) = history else { return };
        let (ok, summary) = match status {
            Ok(s) => (true, s.clone()),
            Err(e) => (false, e.lines().next().unwrap_or_default().to_string()),
        };
        let rows = match outcome {
            StreamOutcome::Rows { count, .. } => Some(*count as u64),
            StreamOutcome::Affected(n) => Some(*n),
            StreamOutcome::Error(_) | StreamOutcome::Unknown(_) => None,
        };
        let keeps = self.keep_results.load(std::sync::atomic::Ordering::Relaxed);
        let capture = match (outcome, captured) {
            (StreamOutcome::Rows { .. }, _) if class == StatementClass::Read && !keeps => history::Capture::Off,
            (StreamOutcome::Rows { .. }, Some(stream::Captured::Complete(r))) if class == StatementClass::Read => {
                history::Capture::Result(r)
            }
            (StreamOutcome::Rows { .. }, Some(stream::Captured::TooLarge)) => history::Capture::TooLarge,
            (StreamOutcome::Rows { .. }, Some(stream::Captured::Incomplete)) => history::Capture::Incomplete,
            _ => history::Capture::NotRead,
        };
        if class == StatementClass::Ddl {
            self.primary_keys.lock().clear();
        }
        let columns: Vec<history::ColumnShape> = match outcome {
            StreamOutcome::Rows { .. } => {
                columns.iter().map(|c| history::ColumnShape { name: c.name.clone(), type_name: c.type_name.clone() }).collect()
            }
            _ => Vec::new(),
        };
        let mut run = history::NewRun {
            connection: self.profile.id,
            engine: Some(self.profile.engine),
            sql: stmt.trim().to_string(),
            at: chrono::Local::now(),
            source: RUN_SOURCE.try_with(Clone::clone).unwrap_or(history::RunSource::Unknown),
            class: Some(class),
            elapsed,
            rows,
            ok,
            summary,
            capture,
            affected: match outcome {
                StreamOutcome::Affected(n) => Some(*n),
                _ => None,
            },
            error: status.as_ref().err().cloned(),
            columns,
            ..Default::default()
        };
        if let Some(n) = current_run_name() {
            run.name = Some(n.name);
            run.named_by = Some(n.by);
            run.name_was = n.was;
            run.reason = n.reason;
        }
        // The agent's run (phase 17): its registered name and its code step.
        if let Some(a) = agent {
            run.agent_name = a.agent_name.map(|n| n.to_string());
            run.code = a.code;
        }
        // History is a convenience: queued, never failing the statement.
        let table = if ok && class == StatementClass::Read && !run.columns.is_empty() {
            history::single_table(stmt, self.profile.engine)
        } else {
            None
        };
        let Some((Some(schema), table)) = table.map(|(s, t)| (s.or(schema), t)) else {
            history.record_run(run);
            return;
        };
        let cached = self.primary_keys.lock().get(&(schema.clone(), table.clone())).cloned();
        if let Some(pk) = cached {
            run.key = history::key_rule(&run.columns, pk.as_deref());
            history.record_run(run);
            return;
        }
        if !self.meta.is_open() {
            // Not worth opening the metadata session for: the first column.
            history.record_run(run);
            return;
        }
        // Numbered now (runs keep their order), written once the key is read.
        let id = history.reserve_run_id();
        let ticket = self.list_columns(&schema, &table, MetaRequest::later());
        let me = self.clone();
        runtime().spawn(async move {
            let pk = match tokio::time::timeout(Duration::from_secs(5), ticket).await {
                Ok(Ok(cols)) => {
                    let pk: Vec<String> = cols.iter().filter(|c| c.primary_key).map(|c| c.name.clone()).collect();
                    let pk = (!pk.is_empty()).then_some(pk);
                    me.primary_keys.lock().insert((schema, table), pk.clone());
                    pk
                }
                _ => None,
            };
            run.key = history::key_rule(&run.columns, pk.as_deref());
            history.record_run_as(id, run);
        });
    }

    /// The columns of one table or view, on the metadata lane.
    pub(crate) fn list_columns(&self, schema: &str, table: &str, r: MetaRequest) -> MetaTicket<Arc<Vec<ColumnInfo>>> {
        let (s, n) = (schema.to_string(), table.to_string());
        let tracer = self.tracer.clone();
        let work: meta::JobFn = Arc::new(move |b| {
            let (s, n, t) = (s.clone(), n.clone(), tracer.clone());
            Box::pin(async move {
                let v = match &*b {
                    meta::MetaBackend::Postgres(m) => m.list_columns(&s, &n, &t).await,
                    meta::MetaBackend::MySql(m) => m.list_columns(&s, &n, &t).await,
                    meta::MetaBackend::Oracle(m) => m.list_columns(&s, &n, &t).await,
                    #[cfg(any(test, feature = "test-support"))]
                    meta::MetaBackend::Fake => Ok(Vec::new()),
                }?;
                Ok(meta::MetaOutput::Columns(Arc::new(v)))
            })
        });
        self.meta.submit(meta::MetaKey::Columns(schema.into(), table.into()), r, work, |o| match o {
            meta::MetaOutput::Columns(v) => Some(v),
            _ => None,
        })
    }

    /// Re-establishes the transport when it is down (a dead tunnel), under
    /// the caller's `reconnecting` lock. Direct connections run the Reach
    /// and TLS stages again, as a reconnect always did; an additional session
    /// (`reuse_direct`) keeps a direct transport as it is.
    pub(crate) async fn ensure_transport(
        &self,
        reuse_direct: bool,
        progress: &(dyn Fn(Stage, StageState) + Send + Sync),
    ) -> Result<(), ConnectError> {
        let has_tunnel = self.transport.read().tunnel.is_some();
        if (has_tunnel || reuse_direct) && self.transport_alive() {
            return Ok(());
        }
        let t = connect::establish_transport(&self.profile, progress).await?;
        let old = std::mem::replace(&mut *self.transport.write(), t);
        drop(old);
        Ok(())
    }

    /// Oracle `EXPLAIN PLAN` on the metadata lane (a `Now` job, never shared).
    /// `schema`: the tab session's current schema, so unqualified names
    /// resolve as they would in the tab.
    pub(crate) async fn oracle_explain(&self, stmt: &str, schema: Option<String>) -> Result<Arc<Plan>, meta::MetaError> {
        let tracer = self.tracer.clone();
        let stmt = stmt.to_string();
        let work: meta::JobFn = Arc::new(move |b| {
            let (tracer, stmt, schema) = (tracer.clone(), stmt.clone(), schema.clone());
            Box::pin(async move {
                match &*b {
                    meta::MetaBackend::Oracle(m) => {
                        m.explain(&stmt, schema.as_deref(), &tracer).await.map(|p| meta::MetaOutput::Plan(Arc::new(p)))
                    }
                    _ => anyhow::bail!("EXPLAIN PLAN is Oracle's"),
                }
            })
        });
        let map: fn(meta::MetaOutput) -> Option<Arc<Plan>> = |o| match o {
            meta::MetaOutput::Plan(p) => Some(p),
            _ => None,
        };
        self.meta.submit(meta::MetaKey::explain(), MetaRequest::now(None), work, map).await
    }
}

/// A live connection: one transport (resolved profile, SSH tunnel, TLS),
/// a control lane that carries only cancel, a metadata lane (one session
/// behind a scheduler), and 1..=limit user sessions (S1 opened at connect).
/// `Send + Sync`; share it as `Arc<Connection>`.
pub struct Connection {
    pub profile: ConnectionProfile,
    /// S1's server details at connect.
    pub info: ServerInfo,
    pub tracer: Tracer,
    shared: Arc<Shared>,
    sessions: parking_lot::RwLock<Vec<Arc<UserSession>>>,
    /// One `open_session` at a time; `true` once `close` began (it waits
    /// for an open under way, so that session is closed with the others).
    opening: tokio::sync::Mutex<bool>,
    /// The lanes' keep-alive.
    upkeep: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Closes idle query connections.
    reaper: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Terminal tabs' own connections (outside the pool's limit).
    pub(crate) terminals: parking_lot::RwLock<Vec<Arc<UserSession>>>,
    /// Terminal ids taken by opens under way (not in `terminals` yet), so
    /// two opens at once never pick the same id.
    pub(crate) terminals_opening: parking_lot::Mutex<Vec<SessionId>>,
}

/// The session's link, for the status dot.
pub type SessionStatus = Link;

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Connection>();
    assert_send_sync::<ActivityLog>();
};

/// How long [`Connection::close`] lets runs drain before it closes sockets.
const CLOSE_DRAIN: Duration = Duration::from_secs(5);

impl Connection {
    /// [`Connection::connect_staged`] without progress reports.
    pub async fn open(profile: ConnectionProfile, log: ActivityLog) -> Result<Arc<Self>> {
        Self::connect_staged(profile, log, |_, _| {}).await.map_err(|e| anyhow::anyhow!(e))
    }

    /// Connects stage by stage: `Reach(host:port) → Tunnel (per SSH hop, then
    /// the forward) → TLS → SignIn(user) → Open(database)`, reporting each
    /// stage through `progress`, for session S1 (with its setup, checks and
    /// upkeep). Then opens the control lane and decides the cancel
    /// capability, without stages; a lane failure is not fatal. The
    /// metadata session opens at the first metadata read.
    pub async fn connect_staged(
        profile: ConnectionProfile,
        log: ActivityLog,
        progress: impl Fn(Stage, StageState) + Send + Sync,
    ) -> Result<Arc<Self>, ConnectError> {
        // The lanes' activity is announced through an open query connection
        // (any: the pool may close any of them).
        let owner: Arc<std::sync::OnceLock<std::sync::Weak<Shared>>> = Arc::default();
        let hook = owner.clone();
        let on_append: Arc<dyn Fn(u64) + Send + Sync> = Arc::new(move |seq| {
            let Some(shared) = hook.get().and_then(std::sync::Weak::upgrade) else { return };
            let any = shared.registry.read().iter().find_map(std::sync::Weak::upgrade);
            if let Some(u) = any {
                u.actor.apply(session::Input::LogAppended { seq });
            }
        });
        let tracer = Tracer { on_append: Some(on_append), ..Tracer::new(log, profile.display_name(), Some(profile.id)).with_engine(profile.engine) };
        // A failed connect is logged too (until 0.1.0-alpha.11 only a success
        // was, so a debug log said nothing about why a connection failed).
        let failed = |e: &ConnectError| {
            log::warn!(
                target: "jnana::db",
                "connecting {} ({} {}) failed at {:?}: {} {} {}",
                profile.display_name(),
                profile.engine.label(),
                connect::host_port(&profile.host, profile.port),
                e.stage,
                e.title,
                e.hint,
                e.message,
            );
        };
        let transport = connect::establish_transport(&profile, &progress).await.inspect_err(&failed)?;
        let dial = transport.dial();
        let limit = profile.session_limit();
        let s1_tracer = tracer.for_session(SessionId::FIRST, Arc::new(|_| {}));
        let label = format!("-- connect {} {} (query connection 1 of {limit})", profile.engine.label(), profile.target());
        let (backend, info) =
            opening(Opening::First, connect::open_session(&dial, &s1_tracer, &label, &progress)).await.inspect_err(&failed)?;
        let ui_pid: PidCell = Arc::default();
        let ui_tracer = tracer.on_lane(Lane::Ui, ui_pid.clone());
        let ui_label = format!("-- connect {} {} (UI connection)", profile.engine.label(), profile.target());
        let shared = Arc::new_cyclic(|weak: &std::sync::Weak<Shared>| Shared {
            info: info.clone(),
            history: Mutex::new(None),
            keep_results: std::sync::atomic::AtomicBool::new(profile.keep_results),
            confirm_commits: std::sync::atomic::AtomicBool::new(profile.confirm_commits),
            primary_keys: Mutex::default(),
            transport: parking_lot::RwLock::new(transport),
            reconnecting: tokio::sync::Mutex::new(()),
            control: control::ControlLane::new(profile.engine),
            capabilities: parking_lot::RwLock::new(Capabilities {
                engine: profile.engine.capabilities(),
                cancel: control::CancelPath::Unavailable(control::CancelUnavailable::LaneFailed { message: "not opened".into() }),
                session_limit: limit,
            }),
            ids: Arc::default(),
            fanout: Fanout::default(),
            clock: Arc::new(SystemClock),
            meta: meta::MetaScheduler::new(meta_opener(weak.clone()), ui_tracer, ui_label, Some(ui_state(weak.clone()))),
            registry: Default::default(),
            pool: Mutex::new(pool::PoolState::new(pool::PoolCore::new(limit))),
            ui: Mutex::new(UiConnection::default()),
            ui_pid,
            owner: OnceLock::new(),
            tracer: tracer.clone(),
            profile: profile.clone(),
        });
        let s1 = UserSession::new(SessionId::FIRST, shared.clone(), backend, info.clone(), Some(dial.reach));
        let _ = owner.set(Arc::downgrade(&shared));
        shared.registry.write().push(Arc::downgrade(&s1));
        shared.pool.lock().core.add_idle(SessionId::FIRST, shared.clock.now());
        // Best effort: a server that refuses the read leaves it unknown.
        let _ = opening(Opening::First, as_own(OwnKind::ServerCheck, s1.refresh_current_schema())).await;
        // Oracle: DBMS_OUTPUT on, so a block's PUT_LINE shows in the tab.
        opening(Opening::First, as_own(OwnKind::RestoreSettings, s1.enable_tab_output())).await;
        // The cancel connection opens here too (its `-- connect` row).
        let cancel = opening(Opening::First, detect_cancel(&shared, &s1)).await;
        *shared.capabilities.write() = Capabilities { engine: profile.engine.capabilities(), cancel, session_limit: limit };
        session::start_upkeep(&s1);
        let conn = Arc::new(Self {
            profile,
            info,
            tracer,
            shared,
            sessions: parking_lot::RwLock::new(vec![s1]),
            opening: tokio::sync::Mutex::new(false),
            upkeep: Mutex::new(None),
            reaper: Mutex::new(None),
            terminals: parking_lot::RwLock::new(Vec::new()),
            terminals_opening: parking_lot::Mutex::new(Vec::new()),
        });
        let _ = conn.shared.owner.set(Arc::downgrade(&conn));
        // The snapshot with S1, published as the subscription's first `Pool`.
        conn.shared.pool_step(|_| Vec::new());
        conn.start_lane_upkeep();
        conn.start_reaper();
        Ok(conn)
    }

    /// Closes idle query connections after [`IDLE_CLOSE`], keeping one
    /// (checked every 15 s; nothing is sent while none is due).
    fn start_reaper(self: &Arc<Self>) {
        let shared = Arc::downgrade(&self.shared);
        let task = runtime().spawn(async move {
            loop {
                // Every 15 s, or sooner when idle connections close sooner
                // (a timeout set for tests).
                let every = shared
                    .upgrade()
                    .map(|s| s.pool.lock().core.idle_close() / 4)
                    .map_or(Duration::from_secs(15), |d| d.clamp(Duration::from_millis(100), Duration::from_secs(15)));
                tokio::time::sleep(every).await;
                let Some(shared) = shared.upgrade() else { break };
                let now = shared.clock.now();
                if shared.pool.lock().core.next_reap().is_some_and(|due| due <= now) {
                    shared.pool_step(|c| c.reap(now));
                }
            }
        });
        *self.reaper.lock() = Some(task);
    }

    /// Pings the control lane and the metadata session at the profile's
    /// keep-alive interval.
    fn start_lane_upkeep(self: &Arc<Self>) {
        let Some(every) = self.profile.keep_alive else { return };
        let weak = Arc::downgrade(self);
        let task = runtime().spawn(async move {
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            tick.tick().await;
            loop {
                tick.tick().await;
                let Some(conn) = weak.upgrade() else { break };
                conn.shared.control.ping().await;
                if conn.shared.meta.is_open() {
                    let work: meta::JobFn = Arc::new(|_| Box::pin(async { Ok(meta::MetaOutput::Ping(true)) }));
                    let ticket = conn.shared.meta.submit(meta::MetaKey::Ping, MetaRequest::later(), work, |o| match o {
                        meta::MetaOutput::Ping(alive) => Some(alive),
                        _ => None,
                    });
                    drop(conn);
                    let _ = ticket.await;
                }
            }
        });
        *self.upkeep.lock() = Some(task);
    }

    pub fn engine(&self) -> Engine {
        self.profile.engine
    }

    /// What the connection can do (cancel path, session limit).
    pub fn capabilities(&self) -> Capabilities {
        self.shared.capabilities()
    }

    /// Query connections the pool may hold now (the profile's, or the last
    /// [`Connection::set_pool_limit`]).
    pub fn session_limit(&self) -> u8 {
        self.shared.pool_limit()
    }

    /// The open query connections, by id.
    pub fn sessions(&self) -> Vec<Arc<UserSession>> {
        let mut v = self.sessions.read().clone();
        v.sort_by_key(|s| s.id);
        v
    }

    /// Which server sessions hold the locks server session `blocked` waits on
    /// (an id from [`UserSession::server_session_id`]), asked on the
    /// connection's control lane since the waiting session is busy. Cheap
    /// enough to ask once a second while a statement runs. Never an error:
    /// what can't be asked is [`BlockedBy::Unknown`].
    pub async fn blockers(&self, blocked: i64) -> BlockedBy {
        self.shared.control.blockers(blocked).await
    }

    /// [`Connection::blockers`] of `session` (any connection's session:
    /// only its server id is used).
    pub async fn blocked_by(&self, session: &UserSession) -> BlockedBy {
        match session.server_session_id() {
            Some(id) => self.blockers(id).await,
            None => BlockedBy::Unknown("the session's server id is unknown".into()),
        }
    }

    /// The open session `id`: a query connection, or a terminal's
    /// (ids never collide: terminals are 101 and up).
    pub fn session(&self, id: SessionId) -> Option<Arc<UserSession>> {
        self.pool_session(id).or_else(|| self.terminals.read().iter().find(|s| s.id == id).cloned())
    }

    /// The open query connection `id` (not a terminal's).
    fn pool_session(&self, id: SessionId) -> Option<Arc<UserSession>> {
        self.sessions.read().iter().find(|s| s.id == id).cloned()
    }

    /// The open query connection with the lowest id (connection-wide reads:
    /// the database name, the default schema). `None` while the pool has
    /// none open (the last one is being replaced).
    pub fn any_session(&self) -> Option<Arc<UserSession>> {
        self.sessions().into_iter().next()
    }

    // -----------------------------------------------------------------------
    // The pool
    // -----------------------------------------------------------------------

    /// The query connection pool as last published.
    pub fn pool(&self) -> PoolSnapshot {
        self.shared.pool.lock().published().clone()
    }

    /// A query connection for `who` now, without waiting or opening one:
    /// the one it holds (pinned), else a free one when no run waits.
    pub fn try_acquire(&self, who: Borrower) -> Option<Lease> {
        self.shared.try_acquire(who)
    }

    /// A query connection for `who`'s next run: the one it holds, else the
    /// one it used last when free, else any free one, else a new one under
    /// the limit, else after waiting (first in, first out). Dropping the
    /// future cancels the wait.
    pub fn acquire(&self, who: Borrower) -> Acquire {
        self.shared.acquire(who)
    }

    /// `who` (a tab) closed or moved to another connection: the connection
    /// it holds goes back to the pool, or is closed when it holds a
    /// transaction or session state; its waits end.
    pub fn release(&self, who: Borrower) {
        self.shared.pool_release(who);
    }

    /// A new limit for the pool, applied at once (Edit connection ›
    /// Connections): free connections above it close; busy ones when freed.
    /// How long a free query connection stays open unused before the pool
    /// closes it (one always stays open); [`IDLE_CLOSE`] unless changed,
    /// as the live tests do.
    pub fn set_idle_close(&self, after: Duration) {
        self.shared.pool.lock().core.set_idle_close(after);
    }

    pub fn set_pool_limit(&self, limit: u8) {
        let now = self.shared.clock.now();
        self.shared.pool_step(|c| c.set_limit(limit, now));
        let mut caps = self.shared.capabilities();
        caps.session_limit = self.shared.pool_limit();
        self.shared.set_capabilities(caps);
    }

    /// Opens the next query connection (lowest free id): sign in, setup,
    /// checks, upkeep. Logged "-- connect … (query connection 2 of 4)". The
    /// pool decides when (it keeps the limit); called directly, it opens one
    /// the pool does not hand out.
    pub async fn open_session(&self) -> Result<Arc<UserSession>, OpenSessionError> {
        let closing = self.opening.lock().await;
        if *closing {
            return Err(OpenSessionError::Closed);
        }
        let open: Vec<SessionId> = self.sessions.read().iter().map(|s| s.id).collect();
        let id = next_session_id(&open, *MAX_SESSIONS_RANGE.end())?;
        let dial = {
            let _r = self.shared.reconnecting.lock().await;
            self.shared.ensure_transport(true, &|_, _| {}).await.map_err(OpenSessionError::Connect)?;
            self.shared.transport.read().dial()
        };
        let label = format!(
            "-- connect {} {} (query connection {} of {})",
            self.engine().label(),
            self.profile.target(),
            id.number(),
            self.session_limit()
        );
        let s_tracer = self.tracer.for_session(id, Arc::new(|_| {}));
        let (backend, info) =
            opening(Opening::First, connect::open_session(&dial, &s_tracer, &label, &|_, _| {})).await.map_err(OpenSessionError::Connect)?;
        let user = UserSession::new(id, self.shared.clone(), backend, info.clone(), Some(dial.reach));
        // Bounded: this open holds the open lock, which terminals wait on.
        let schema_read = opening(Opening::First, as_own(OwnKind::ServerCheck, user.refresh_current_schema()));
        if tokio::time::timeout(Duration::from_secs(20), schema_read).await.is_err() {
            log::warn!("open session {id}: the current schema read took longer than 20 s");
            user.close(CLOSE_DRAIN, "-- disconnect: the new session did not answer").await;
            return Err(OpenSessionError::Connect(ConnectError::new(
                connect::Stage::Open { target: String::new() },
                connect::ConnectErrorKind::Timeout,
                "The new session didn’t answer.",
                "Reading its current schema took longer than 20 s. Try again.",
                "",
            )));
        }
        // Oracle: DBMS_OUTPUT on (bounded like the schema read).
        let output_on = opening(Opening::First, as_own(OwnKind::RestoreSettings, user.enable_tab_output()));
        if tokio::time::timeout(Duration::from_secs(20), output_on).await.is_err() {
            log::warn!("open session {id}: turning on DBMS_OUTPUT took longer than 20 s");
            user.close(CLOSE_DRAIN, "-- disconnect: the new session did not answer").await;
            return Err(OpenSessionError::Connect(ConnectError::new(
                connect::Stage::Open { target: String::new() },
                connect::ConnectErrorKind::Timeout,
                "The new session didn’t answer.",
                "Turning on DBMS_OUTPUT took longer than 20 s. Try again.",
                "",
            )));
        }
        {
            // Opened, then its first State, ahead of any of its events.
            let mut sessions = self.sessions.write();
            user.actor.with_snapshot(|snap| {
                self.shared.fanout.publish(ConnectionEvent::SessionOpened { session: id, info });
                self.shared.fanout.session(id, &SessionEvent::State(snap.clone()));
            });
            sessions.push(user.clone());
            self.shared.registry.write().push(Arc::downgrade(&user));
        }
        session::start_upkeep(&user);
        Ok(user)
    }

    /// Rolls back an open transaction (Internal, cause SessionLost), logs
    /// off, publishes `SessionClosed`.
    pub async fn close_session(&self, id: SessionId) {
        self.close_session_as(id, &format!("-- close session {id}")).await;
    }

    /// [`Connection::close_session`], logging `label` (why the pool closed it).
    pub(crate) async fn close_session_as(&self, id: SessionId, label: &str) {
        // A terminal closes with its tab (`close_terminal`), never here.
        let Some(user) = self.pool_session(id) else { return };
        user.close(CLOSE_DRAIN, label).await;
        // Only this instance: a session opened meanwhile may reuse the id.
        let removed = {
            let mut sessions = self.sessions.write();
            let before = sessions.len();
            sessions.retain(|s| !Arc::ptr_eq(s, &user));
            self.shared.registry.write().retain(|s| s.upgrade().is_some_and(|s| !Arc::ptr_eq(&s, &user)));
            sessions.len() != before
        };
        if !removed {
            return;
        }
        self.shared.fanout.publish(ConnectionEvent::SessionClosed { session: id });
    }

    /// Reconnects every lost session, terminals' included (the status bar's
    /// Reconnect: an explicit user action).
    pub async fn reconnect_lost(&self) -> Result<(), ConnectError> {
        let mut first_err = None;
        let all: Vec<Arc<UserSession>> = self.sessions().into_iter().chain(self.terminals.read().iter().cloned()).collect();
        for s in all {
            if matches!(s.snapshot().link, Link::Lost) {
                if let Err(e) = s.reconnect_staged(|_, _| {}).await {
                    first_err.get_or_insert(e);
                }
            }
        }
        first_err.map_or(Ok(()), Err)
    }

    /// Every change of the connection from now on (see [`ConnectionEvents`]).
    pub fn events(&self) -> ConnectionEvents {
        // Held to the registration: a session opening meanwhile publishes
        // its SessionOpened either before (listed here) or after (received).
        // Terminals' sessions are listed too (their transactions and links
        // are projected like the pool's). Lock order: sessions, terminals.
        let sessions = self.sessions.read();
        let terminals = self.terminals.read();
        let sessions: Vec<Arc<UserSession>> = sessions.iter().chain(terminals.iter()).cloned().collect();
        // Every session's snapshot, the pool's and the registration happen
        // under their locks, so no event of theirs falls in between (lock
        // order: sessions, then the pool, then the fanout).
        let mut first = vec![ConnectionEvent::Capabilities(self.capabilities())];
        fn subscribe_under(
            sessions: &[Arc<UserSession>],
            first: &mut Vec<ConnectionEvent>,
            shared: &Shared,
        ) -> ConnectionEvents {
            match sessions.split_first() {
                None => {
                    let pool = shared.pool.lock();
                    let ui = shared.ui.lock();
                    first.push(ConnectionEvent::Pool(pool.published().clone()));
                    first.push(ConnectionEvent::UiConnection(ui.clone()));
                    shared.fanout.subscribe(std::mem::take(first))
                }
                Some((s, rest)) => s.actor.with_snapshot(|snap| {
                    first.push(ConnectionEvent::SessionOpened { session: s.id, info: s.server_info() });
                    first.push(ConnectionEvent::Session { session: s.id, event: SessionEvent::State(snap.clone()) });
                    subscribe_under(rest, first, shared)
                }),
            }
        }
        subscribe_under(&sessions, &mut first, &self.shared)
    }

    /// Records every user statement run on this connection in `history`.
    pub fn set_history(&self, history: Option<Arc<History>>) {
        *self.shared.history.lock() = history;
    }

    /// Whether History keeps this connection's read results (the
    /// per-connection switch, [`ConnectionProfile::keep_results`]); applies
    /// from the next statement. Runs are recorded either way.
    pub fn set_keep_results(&self, on: bool) {
        let was = self.shared.keep_results.swap(on, std::sync::atomic::Ordering::Relaxed);
        // A marker on the history timeline ("Keep results turned off").
        if was != on
            && let Some(h) = self.shared.history.lock().clone()
        {
            h.record_keep_results(self.profile.id, on);
        }
    }

    /// See [`Connection::set_keep_results`].
    pub fn keeps_results(&self) -> bool {
        self.shared.keep_results.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Confirm commits on or off without reconnecting (the terminal's
    /// Autocommit checkbox, 13 Dec): from each session's next statement.
    /// A transaction already open stays open. Production confirms anyway.
    pub fn set_confirm_commits(&self, on: bool) {
        self.shared.confirm_commits.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// The flag [`Connection::set_confirm_commits`] last set (not counting
    /// Production).
    pub fn confirm_commits_flag(&self) -> bool {
        self.shared.confirm_commits.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The server certificate seen while connecting, when TLS was used.
    pub fn server_certificate(&self) -> Option<CertInfo> {
        self.shared.transport.read().cert.clone()
    }

    /// The profile as connected: a TNS alias resolved to host, port and service.
    pub fn resolved_profile(&self) -> ConnectionProfile {
        self.shared.transport.read().resolved.clone()
    }

    /// Cancels every unfinished run and waits for the drains (at most 5 s),
    /// then rolls back open transactions and logs off every session; closes
    /// the lanes. Past the drain, the sockets are closed.
    pub async fn close(&self) {
        let started = Instant::now();
        // After an open under way; none starts later.
        let mut closing = self.opening.lock().await;
        *closing = true;
        self.shared.pool_close();
        if let Some(t) = self.reaper.lock().take() {
            t.abort();
        }
        let mut sessions = self.sessions();
        sessions.extend(self.terminals.write().drain(..));
        for s in &sessions {
            s.abandon_runs();
        }
        let deadline = Instant::now() + CLOSE_DRAIN;
        futures::future::join_all(
            sessions.iter().map(|s| s.close(deadline.saturating_duration_since(Instant::now()), "-- disconnect")),
        )
        .await;
        if let Some(t) = self.upkeep.lock().take() {
            t.abort();
        }
        self.shared.meta.close().await;
        self.shared.control.close().await;
        self.shared.transport.write().tunnel.take();
        for s in &sessions {
            self.shared.fanout.publish(ConnectionEvent::SessionClosed { session: s.id });
        }
        self.tracer.record(Origin::Internal, "-- disconnect", started, Ok("closed".into()));
        self.shared.fanout.close();
    }

    /// A ready-to-run preview query for a table, in this engine's dialect.
    pub fn preview_sql(&self, obj: &DbObject, limit: usize) -> String {
        preview_sql(self.engine(), obj, limit)
    }

    // -----------------------------------------------------------------------
    // Metadata, through the scheduler
    // -----------------------------------------------------------------------

    fn submit<T>(
        &self,
        key: meta::MetaKey,
        r: MetaRequest,
        work: impl Fn(Arc<meta::MetaBackend>, Tracer) -> futures::future::BoxFuture<'static, Result<meta::MetaOutput>> + Send + Sync + 'static,
        map: fn(meta::MetaOutput) -> Option<T>,
    ) -> MetaTicket<T> {
        let tracer = self.tracer.clone();
        let work: meta::JobFn = Arc::new(move |b| work(b, tracer.clone()));
        self.shared.meta.submit(key, r, work, map)
    }

    /// Tables, views and materialized views outside system schemas.
    pub fn list_objects(&self, r: MetaRequest) -> MetaTicket<Arc<Vec<DbObject>>> {
        self.submit(
            meta::MetaKey::Objects,
            r,
            |b, t| {
                Box::pin(async move {
                    let v = match &*b {
                        meta::MetaBackend::Postgres(m) => m.list_objects(&t).await,
                        meta::MetaBackend::MySql(m) => m.list_objects(&t).await,
                        meta::MetaBackend::Oracle(m) => m.list_objects(&t).await,
                        #[cfg(any(test, feature = "test-support"))]
                        meta::MetaBackend::Fake => Ok(Vec::new()),
                    }?;
                    Ok(meta::MetaOutput::Objects(Arc::new(v)))
                })
            },
            |o| match o {
                meta::MetaOutput::Objects(v) => Some(v),
                _ => None,
            },
        )
    }

    /// The columns of one table or view.
    pub fn list_columns(&self, schema: &str, table: &str, r: MetaRequest) -> MetaTicket<Arc<Vec<ColumnInfo>>> {
        self.shared.list_columns(schema, table, r)
    }

    /// Every column of `schema`, or of every user schema (`None`), in one
    /// dictionary query (phase 14f): `(schema, table, column)`, ordered by
    /// schema, table and column position. System schemas are left out, as
    /// in [`Connection::list_objects`]. On Oracle before 23ai the defaults
    /// are not read (`None`).
    pub fn all_columns(&self, schema: Option<&str>, r: MetaRequest) -> MetaTicket<Arc<Vec<CatalogColumn>>> {
        let s = schema.map(str::to_string);
        self.submit(
            meta::MetaKey::AllColumns(s.clone()),
            r,
            move |b, t| {
                let s = s.clone();
                Box::pin(async move {
                    let v = match &*b {
                        meta::MetaBackend::Postgres(m) => m.all_columns(s.as_deref(), &t).await,
                        meta::MetaBackend::MySql(m) => m.all_columns(s.as_deref(), &t).await,
                        meta::MetaBackend::Oracle(m) => m.all_columns(s.as_deref(), &t).await,
                        #[cfg(any(test, feature = "test-support"))]
                        meta::MetaBackend::Fake => Ok(Vec::new()),
                    }?;
                    Ok(meta::MetaOutput::AllColumns(Arc::new(v)))
                })
            },
            |o| match o {
                meta::MetaOutput::AllColumns(v) => Some(v),
                _ => None,
            },
        )
    }

    /// Every foreign key whose referencing table is in `schema`, or in any
    /// user schema (`None`), in one dictionary query (phase 14f), so the
    /// keys that point at a table come from one call too. Multi-column keys
    /// keep their column order. Ordered by schema, table and key name.
    pub fn foreign_keys(&self, schema: Option<&str>, r: MetaRequest) -> MetaTicket<Arc<Vec<ForeignKey>>> {
        let s = schema.map(str::to_string);
        self.submit(
            meta::MetaKey::ForeignKeys(s.clone()),
            r,
            move |b, t| {
                let s = s.clone();
                Box::pin(async move {
                    let v = match &*b {
                        meta::MetaBackend::Postgres(m) => m.foreign_keys(s.as_deref(), &t).await,
                        meta::MetaBackend::MySql(m) => m.foreign_keys(s.as_deref(), &t).await,
                        meta::MetaBackend::Oracle(m) => m.foreign_keys(s.as_deref(), &t).await,
                        #[cfg(any(test, feature = "test-support"))]
                        meta::MetaBackend::Fake => Ok(Vec::new()),
                    }?;
                    Ok(meta::MetaOutput::ForeignKeys(Arc::new(v)))
                })
            },
            |o| match o {
                meta::MetaOutput::ForeignKeys(v) => Some(v),
                _ => None,
            },
        )
    }

    /// One part of a table's details, for the inspector tab that shows it:
    /// on Oracle each part is its own dictionary queries, so only what is
    /// looked at is read. The other engines read everything at once and
    /// return every part. A DDL that could not be read is `Ok` with `ddl: Err`.
    pub fn table_details_part(
        &self,
        schema: &str,
        name: &str,
        kind: ObjectKind,
        part: DetailsPart,
        r: MetaRequest,
    ) -> MetaTicket<Arc<PartialDetails>> {
        let (s, n) = (schema.to_string(), name.to_string());
        let key_part = if self.engine().capabilities().details_by_part { part } else { DetailsPart::Columns };
        self.submit(
            meta::MetaKey::Part(s.clone(), n.clone(), kind, key_part),
            r,
            move |b, t| {
                let (s, n) = (s.clone(), n.clone());
                Box::pin(async move {
                    let partial = match &*b {
                        meta::MetaBackend::Postgres(m) => {
                            let details = m.table_details(&s, &n, &t).await?;
                            PartialDetails { details, parts: DetailsPart::ALL.to_vec() }
                        }
                        meta::MetaBackend::MySql(m) => {
                            let details = m.table_details(&s, &n, &t).await?;
                            PartialDetails { details, parts: DetailsPart::ALL.to_vec() }
                        }
                        #[cfg(any(test, feature = "test-support"))]
                        meta::MetaBackend::Fake => PartialDetails { details: TableDetails::empty(&s, &n, kind), parts: vec![part] },
                        meta::MetaBackend::Oracle(m) => {
                            let mut details = TableDetails::empty(&s, &n, kind);
                            match part {
                                DetailsPart::Columns => {
                                    (details.columns, details.row_estimate) = m.columns_part(&s, &n, &t).await?;
                                }
                                DetailsPart::Indexes => {
                                    (details.indexes, details.size_bytes) = m.indexes_part(&s, &n, &t).await?;
                                }
                                DetailsPart::Constraints => details.constraints = m.constraints_part(&s, &n, &t).await?,
                                DetailsPart::Ddl => details.ddl = m.ddl(&s, &n, kind, &t).await.map_err(|e| format!("{e:#}")),
                            }
                            PartialDetails { details, parts: vec![part] }
                        }
                    };
                    Ok(meta::MetaOutput::Part(Arc::new(partial)))
                })
            },
            |o| match o {
                meta::MetaOutput::Part(v) => Some(v),
                _ => None,
            },
        )
    }

    /// Databases on the server, for the "pick database" step. MySQL: its
    /// databases (schemas); Oracle: the current container.
    pub fn list_databases(&self, r: MetaRequest) -> MetaTicket<Arc<Vec<DatabaseInfo>>> {
        let current = self.any_session().map(|s| s.server_info().current_database).unwrap_or_else(|| self.info.current_database.clone());
        self.submit(
            meta::MetaKey::Databases,
            r,
            move |b, t| {
                let current = current.clone();
                Box::pin(async move { Ok(meta::MetaOutput::Databases(Arc::new(meta::databases(&b, &current, &t).await?))) })
            },
            |o| match o {
                meta::MetaOutput::Databases(v) => Some(v),
                _ => None,
            },
        )
    }

    /// Schemas of database `db` with their table and view counts, for the
    /// "pick schema" step. PostgreSQL reads another database through a
    /// short-lived connection to it (as a metadata job); MySQL's schema is
    /// the database itself; Oracle lists the users that own objects.
    pub fn list_schemas(&self, db: &str, r: MetaRequest) -> MetaTicket<Arc<Vec<SchemaInfo>>> {
        let current_schema = self.any_session().and_then(|s| s.current_schema());
        let current_db = self.any_session().map(|s| s.server_info().current_database).unwrap_or_else(|| self.info.current_database.clone());
        let db = db.to_string();
        let shared = Arc::downgrade(&self.shared);
        self.submit(
            meta::MetaKey::Schemas(db.clone()),
            r,
            move |b, t| {
                let (db, current_schema, current_db, shared) = (db.clone(), current_schema.clone(), current_db.clone(), shared.clone());
                Box::pin(async move {
                    let Some(shared) = shared.upgrade() else { anyhow::bail!("The connection was closed.") };
                    let dial = shared.transport.read().dial();
                    let list = meta::schemas(&b, &db, &current_db, current_schema.as_deref(), &dial, &t).await?;
                    Ok(meta::MetaOutput::Schemas(Arc::new(list)))
                })
            },
            |o| match o {
                meta::MetaOutput::Schemas(v) => Some(v),
                _ => None,
            },
        )
    }
}

/// Opens the metadata session of the connection behind `shared` (lazily,
/// at the first job): a plain session, no setup (it holds no user state).
fn meta_opener(shared: std::sync::Weak<Shared>) -> meta::Opener {
    Arc::new(move || {
        let shared = shared.clone();
        Box::pin(async move {
            let Some(shared) = shared.upgrade() else { anyhow::bail!("The connection was closed.") };
            let dial = shared.transport.read().dial();
            let (p, ep) = (&dial.resolved, &dial.endpoint);
            let b = tokio::time::timeout(connect::SIGN_IN_TIMEOUT, async {
                engine::open_meta(p, ep, &shared.info).await
            })
            .await
            .map_err(|_| anyhow::anyhow!("The UI connection did not open within {} s.", connect::SIGN_IN_TIMEOUT.as_secs()))??;
            // Its server id, for the popover and its Activity lines (best effort).
            let tracer = shared.tracer.on_lane(Lane::Ui, shared.ui_pid.clone());
            let id = b.session_id(&tracer).await;
            *shared.ui_pid.write() = id.clone();
            let now = shared.clock.now();
            shared.set_ui(|u| {
                u.open = true;
                u.session_id = id;
                u.busy = false;
                u.since = Some(now);
            });
            Ok(b)
        })
    })
}

/// How the UI connection's reads are published (opened, busy, idle).
fn ui_state(shared: std::sync::Weak<Shared>) -> meta::OnState {
    Arc::new(move |e| {
        let Some(shared) = shared.upgrade() else { return };
        let now = shared.clock.now();
        shared.set_ui(|u| match e {
            meta::UiEvent::Busy => u.busy = true,
            meta::UiEvent::Idle => {
                u.busy = false;
                u.since = Some(now);
            }
            meta::UiEvent::Closed => *u = UiConnection::default(),
        });
    })
}

/// Decides the connection's cancel path at connect (see [`control::cancel_path`]),
/// opening the control lane when the path needs it.
async fn detect_cancel(shared: &Arc<Shared>, s1: &Arc<UserSession>) -> control::CancelPath {
    let info = s1.server_info();
    let engine = shared.profile.engine;
    let (serial_known, has_alter_system, break_usable) = match &*s1.backend() {
        SessionBackend::Oracle(b) => {
            let usable = b.break_usable();
            let alter = if usable && control::ORACLE_BREAK_VERIFIED {
                None
            } else {
                // A server check (may Jnana cancel this way?), not a catalog read.
                as_own(OwnKind::ServerCheck, s1.session_row("SELECT COUNT(*) FROM session_privs WHERE privilege = 'ALTER SYSTEM'"))
                    .await
                    .ok()
                    .and_then(|r| r.first().cloned().flatten())
                    .map(|n| n.trim() != "0")
            };
            (!b.sid_serial().is_empty(), alter, usable)
        }
        _ => (true, None, false),
    };
    // Open the lane only when the path would use it.
    let without_lane =
        control::cancel_path(engine, &info.version, serial_known, has_alter_system, break_usable, Ok(()), &info.current_user);
    let path = if without_lane == control::CancelPath::ControlSession {
        let lane = shared.control.open(&shared.lane_target(), &shared.tracer).await;
        control::cancel_path(engine, &info.version, serial_known, has_alter_system, break_usable, lane, &info.current_user)
    } else {
        without_lane
    };
    shared.control.set_path(path.clone());
    path
}

/// Opens one user session of `profile` at `ep`, logging `label`.
pub(crate) async fn open_backend_at(
    profile: &ConnectionProfile,
    ep: &connect::Endpoint,
    tracer: &Tracer,
    label: &str,
) -> Result<(SessionBackend, ServerInfo)> {
    let started = Instant::now();
    // A reconnect's probe reads the new session's details.
    let opened = as_own(OwnKind::ServerCheck, engine::open_session(profile, ep, tracer)).await;
    as_own_now(OwnKind::Reconnect, || match &opened {
        Ok((_, info)) => tracer.record(Origin::Internal, label, started, Ok(format!("connected · {}", info.version))),
        Err(e) => tracer.record(Origin::Internal, label, started, Err(format!("{e:#}"))),
    });
    opened
}

/// Why the session setup failed: the detail line and the server's answer
/// (or the statement), for the connect error at `Stage::Open`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SetupError {
    pub hint: String,
    pub message: String,
}

/// Runs the session setup of `p` (see [`safety::setup_statements`]) on a
/// fresh backend, logged as Internal activity, then checks that the server
/// holds the safety settings ([`safety::safety_checks`]). The profile's
/// session SQL passes the gate first ([`gate::Source::Setup`]). Every user
/// session runs it.
pub(crate) async fn run_setup(backend: &SessionBackend, p: &ConnectionProfile, info: &ServerInfo, tracer: &Tracer) -> Result<(), SetupError> {
    let mariadb = info.version.starts_with("MariaDB");
    let own = safety::session_sql(p);
    let state = gate::GateState::idle(Epoch::FIRST);
    if let gate::Verdict::Refuse(r) =
        gate::evaluate(gate::Mode::of(p), p.engine, gate::prefs(), state, gate::Source::Setup, &own, &p.display_name())
    {
        tracer.record(Origin::Internal, &r.statement, Instant::now(), Err(r.message.clone()));
        return Err(SetupError { hint: r.message, message: r.statement });
    }
    for stmt in safety::setup_statements(p, mariadb) {
        let started = Instant::now();
        let mut sink = stream::Sink::collect(0);
        let status = match backend.execute(&stmt, &[], &mut sink, None).await {
            Ok(Exec::Error(e)) => Err(e),
            Err(e) => Err(format!("{e:#}")),
            Ok(_) => Ok("set".to_string()),
        };
        tracer.record(Origin::Internal, &stmt, started, status.clone());
        if let Err(e) = status {
            return Err(SetupError {
                hint: "A statement in Session setup SQL (or a safety or engine setting) was refused. Fix it in Advanced.".into(),
                message: format!("{stmt}\n{e}"),
            });
        }
    }
    for check in safety::safety_checks(p, &info.version) {
        let started = Instant::now();
        let mut sink = stream::Sink::collect(1);
        let read = match backend.execute(check.sql, &[], &mut sink, None).await {
            Ok(Exec::Rows) => Ok(sink.into_result_set().cell(0, 0).unwrap_or_default().trim().to_string()),
            Ok(Exec::Affected(_)) => Err("no rows".to_string()),
            Ok(Exec::Error(e)) => Err(e),
            Err(e) => Err(format!("{e:#}")),
        };
        tracer.record(Origin::Internal, check.sql, started, read.clone());
        match read {
            Ok(v) if v.eq_ignore_ascii_case(check.expect) => {}
            Ok(v) => {
                return Err(SetupError { hint: check.detail.into(), message: format!("{} returned {v}.", check.sql) });
            }
            Err(e) => return Err(SetupError { hint: check.detail.into(), message: e }),
        }
    }
    if p.engine.capabilities().reads_sql_mode {
        // The literal preview escapes as the server will (open item C9).
        const SQL_MODE: &str = "SELECT @@session.sql_mode";
        let started = Instant::now();
        let mut sink = stream::Sink::collect(1);
        let read = match backend.execute(SQL_MODE, &[], &mut sink, None).await {
            Ok(Exec::Rows) => Ok(sink.into_result_set().cell(0, 0).unwrap_or_default().to_string()),
            Ok(Exec::Affected(_)) => Err("no rows".to_string()),
            Ok(Exec::Error(e)) => Err(e),
            Err(e) => Err(format!("{e:#}")),
        };
        tracer.record(Origin::Internal, SQL_MODE, started, read.as_ref().map(|_| "1 row".to_string()).map_err(Clone::clone));
        // A failed read keeps the default style: it only shapes previews.
        if let (Ok(mode), SessionBackend::MySql(b)) = (read, backend) {
            b.set_literal_style(engine::LiteralStyle::from_sql_mode(&mode));
        }
    }
    Ok(())
}

/// A ready-to-run preview query for a table, in `engine`'s dialect.
pub fn preview_sql(engine: Engine, obj: &DbObject, limit: usize) -> String {
    engine.dialect().preview(&obj.schema, &obj.name, limit, false)
}

/// Why a gated run stopped before anything was sent.
pub(crate) enum GateStop {
    Confirm(Confirmation),
    Refused(Refusal),
}

impl GateStop {
    pub(crate) fn into_gated<T>(self) -> Gated<T> {
        match self {
            GateStop::Confirm(c) => Gated::NeedsConfirmation(c),
            GateStop::Refused(r) => Gated::Refused(r),
        }
    }
}

/// What `exec` did with one statement.
pub(crate) struct Executed {
    pub outcome: StreamOutcome,
    pub elapsed: Duration,
    pub kind: Option<ErrorKind>,
    /// An end (`Purpose::End`) that found its transaction already ended.
    pub end_gone: bool,
    pub note: Option<String>,
    /// The statement reached the server.
    pub sent: bool,
    /// The SQL sent, when it was a rewrite of what was typed
    /// ([`StatementResult::sent`]).
    pub rewritten: Option<String>,
}

/// Whether a statement commits the open transaction: a COMMIT (typed, or
/// Jnana's for the user's Commit), or one that commits implicitly.
pub(crate) fn statement_commits(step: session::TxnStep, purpose: session::Purpose) -> bool {
    use session::{Purpose, TxnEnd, TxnStep};
    matches!(step, TxnStep::Commits | TxnStep::CommitsAndOpens) || matches!(purpose, Purpose::End { end: TxnEnd::Commit, .. })
}

/// What became of `stmt`, running when the link dropped: undone with the
/// open transaction it ran in, unless it was the statement committing it
/// (or ran in autocommit), whose outcome is unknown.
pub(crate) fn in_flight_of(stmt: &str, step: session::TxnStep, purpose: session::Purpose, txn: Option<TxnId>) -> InFlight {
    let statement = stmt.trim().to_string();
    let commits = statement_commits(step, purpose);
    match txn {
        Some(txn) if !commits => InFlight::RolledBack { statement, txn },
        _ => InFlight::Unknown { statement },
    }
}

/// Shared helper: classify a statement so a zero-row text-protocol result can be
/// told apart from a DML acknowledgement.
pub(crate) fn returns_rows(stmt: &str) -> bool {
    let kw = sql::first_keyword(stmt);
    matches!(
        kw.as_str(),
        "SELECT" | "WITH" | "SHOW" | "VALUES" | "TABLE" | "EXPLAIN" | "DESCRIBE" | "DESC" | "PRAGMA"
    ) || stmt.to_ascii_uppercase().contains(" RETURNING ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(sql: &str) -> ActivityEntry {
        ActivityEntry {
            at: chrono::Local::now(),
            connection: "c".into(),
            connection_id: None,
            seq: 0,
            origin: Origin::User,
            sql: sql.into(),
            elapsed: Duration::ZERO,
            status: Ok(String::new()),
            session: None,
            lane: None,
            pid: None,
            binds: None,
            engine: None,
            agent: None,
            name: None,
            notices: Vec::new(),
            tab: None,
            own: None,
            note: None,
            cancelled_by: None,
            txn: None,
        }
    }

    #[test]
    fn the_activity_export_carries_the_agent_name_and_the_code_reference() {
        let tag = AgentTag::new("Claude Code".into());
        tag.set_reason(Some("Table sizes"));
        tag.set_agent_name(Some(" RaviBot "));
        let sha = agents::code_runs::CodeSha::of("return 1");
        tag.set_code_step(Some(agents::code_runs::CodeStepRef {
            run: agents::code_runs::RunId(4),
            step: 6,
            sha: sha.clone(),
            saved: Some("Sizes".into()),
        }));
        let e = ActivityEntry { agent: tag.active_note(), ..entry("select 1") };
        let j = e.export_json();
        assert_eq!(j["origin"], "agent");
        assert_eq!(j["agent"], "Claude Code");
        assert_eq!(j["agent_name"], "RaviBot");
        assert_eq!(j["reason"], "Table sizes");
        assert_eq!(j["code_run"], "c4");
        assert_eq!(j["code_step"], 6);
        assert_eq!(j["code_sha"], sha.as_str());
        assert_eq!(j["code_saved"], "Sizes");
        assert_eq!(j["ok"], true);

        // A user's row has none of it.
        let j = ActivityEntry { status: Err("ERROR: boom".into()), ..entry("select 1") }.export_json();
        assert_eq!(j["origin"], "user");
        assert_eq!(j["error"], "ERROR: boom");
        for key in ["agent", "agent_name", "code_run", "code_step", "code_sha", "code_saved"] {
            assert!(j.get(key).is_none(), "{key}");
        }
        // Outside a code run the agent's rows carry no code reference.
        tag.set_code_step(None);
        let j = ActivityEntry { agent: Some(tag.note()), ..entry("select 1") }.export_json();
        assert!(j.get("code_run").is_none());
        assert_eq!(j["agent_name"], "RaviBot");
    }

    #[test]
    fn a_statements_row_carries_what_the_server_said_verbatim_and_in_order() {
        let log = ActivityLog::default();
        let tracer = Tracer::new(log.clone(), "shop".into(), None);
        let said = vec![
            Notice {
                severity: "WARNING",
                message: "  there is no transaction in progress ".into(),
                detail: Some("Line 1\nLine 2".into()),
                hint: Some("COMMIT only ends one".into()),
            },
            Notice { severity: "NOTICE", message: "table \"t\" does not exist, skipping".into(), detail: None, hint: None },
            Notice { severity: "Warning", message: "Data truncated for column 'x' at row 1 (Code 1265)".into(), detail: None, hint: None },
            Notice { severity: "OUTPUT", message: "".into(), detail: None, hint: None },
        ];
        tracer.record_with_notices(Origin::User, "commit", None, Duration::from_millis(3), Ok("0 affected".into()), said.clone());
        // A failed statement keeps what the server said before the error.
        tracer.record_with_notices(Origin::User, "select boom()", None, Duration::ZERO, Err("ERROR: boom".into()), said[1..2].to_vec());
        tracer.record(Origin::Internal, "-- read DBMS_OUTPUT", Instant::now(), Ok("0 lines".into()));
        let rows = log.since(0);
        assert_eq!(rows[0].notices, said, "every notice, its level and text as sent, in order");
        assert_eq!(rows[0].elapsed, Duration::from_millis(3));
        assert_eq!(rows[1].notices, said[1..2]);
        assert!(rows[1].status.is_err());
        assert!(rows[2].notices.is_empty(), "Jnana's own rows carry none");
        assert!(ActivityEntry::default().notices.is_empty());
        // The export writes them too; a row without any has no key.
        let j = rows[0].export_json();
        assert_eq!(j["notices"][0]["severity"], "WARNING");
        assert_eq!(j["notices"][0]["message"], "  there is no transaction in progress ");
        assert_eq!(j["notices"][0]["detail"], "Line 1\nLine 2");
        assert_eq!(j["notices"][0]["hint"], "COMMIT only ends one");
        assert!(j["notices"][1].get("detail").is_none());
        assert_eq!(j["notices"][3]["message"], "");
        assert_eq!(j["notices"].as_array().map(Vec::len), Some(4));
        assert!(rows[2].export_json().get("notices").is_none());
    }

    #[test]
    fn jnanas_own_words_about_a_statement_are_its_note_not_a_notice() {
        let log = ActivityLog::default();
        let tracer = Tracer::new(log.clone(), "shop".into(), None);
        let ids = session::IdSource::default();
        let txn = ids.next_txn();
        let rolled_back = lost_note(&InFlight::RolledBack { statement: "update t set v = 2".into(), txn });
        let unknown = lost_note(&InFlight::Unknown { statement: "commit".into() });
        assert_eq!(rolled_back, (NoteTone::Muted, format!("Rolled back with transaction {txn}")));
        assert_eq!(unknown, (NoteTone::Unknown, "Outcome unknown".to_string()));
        let drift = drift_note("Turning autocommit on committed the open transaction.".to_string());
        assert_eq!(drift.0, NoteTone::Warning, "a drift note is a warning");
        // How a statement was sent is news, not a warning.
        let ran_as = drift_note("Ran as: … FETCH FIRST 10 ROWS ONLY (Oracle has no LIMIT)".to_string());
        assert_eq!(ran_as, (NoteTone::Muted, "Ran as: … FETCH FIRST 10 ROWS ONLY (Oracle has no LIMIT)".to_string()));
        let rewrite = console::limit::oracle_limit("select * from t limit 10", Some(19)).expect("rewritten");
        assert_eq!(drift_note(rewrite.note).0, NoteTone::Muted, "the rewrite's own note reads muted");
        let said = vec![Notice { severity: "NOTICE", message: "done".into(), detail: None, hint: None }];
        let noted = |note: (NoteTone, String)| Said { note: Some(note), ..Said::default() };
        tracer.record_noted(Origin::User, "set autocommit = 1", None, Duration::ZERO, Ok("0 affected".into()), said.clone(), noted(drift.clone()));
        tracer.record_noted(
            Origin::User,
            "update t set v = 2",
            None,
            Duration::ZERO,
            Err("Outcome unknown: connection reset".into()),
            Vec::new(),
            noted(rolled_back.clone()),
        );
        tracer.record_noted(Origin::User, "commit", None, Duration::ZERO, Err("Outcome unknown: eof".into()), Vec::new(), noted(unknown));
        tracer.record_with_notices(Origin::User, "select 1", None, Duration::ZERO, Ok("1 row".into()), Vec::new());
        let rows = log.since(0);
        assert_eq!(rows[0].note.as_ref(), Some(&drift));
        assert_eq!(rows[0].notices, said, "the server's words stay the server's");
        assert_eq!(rows[1].note.as_ref(), Some(&rolled_back));
        assert!(rows[1].notices.is_empty(), "Jnana's note is never a notice");
        assert_eq!(rows[2].note.as_ref().map(|n| n.0), Some(NoteTone::Unknown));
        assert!(rows[3].note.is_none());
        assert!(ActivityEntry::default().note.is_none());
        // The export writes it apart from the notices; a row without one has no key.
        let j = rows[1].export_json();
        assert_eq!(j["note"]["tone"], "muted");
        assert_eq!(j["note"]["text"], format!("Rolled back with transaction {txn}"));
        assert!(j.get("notices").is_none());
        assert_eq!(rows[0].export_json()["note"]["tone"], "warning");
        assert_eq!(rows[2].export_json()["note"]["text"], "Outcome unknown");
        assert!(rows[3].export_json().get("note").is_none());
    }

    #[test]
    fn a_statements_row_carries_the_transaction_it_ran_in() {
        let ids = session::IdSource::default();
        let (t1, t2) = (ids.next_txn(), ids.next_txn());
        // Autocommit, no transaction before or after.
        assert_eq!(statement_txn(None, None), None);
        // A write inside an open transaction, which stays open.
        assert_eq!(statement_txn(Some(t1), Some(t1)), Some(t1));
        // The first write with autocommit off (or BEGIN) opens one.
        assert_eq!(statement_txn(None, Some(t1)), Some(t1));
        // COMMIT, ROLLBACK, a server rollback: the one it ended.
        assert_eq!(statement_txn(Some(t1), None), Some(t1));
        // MySQL's BEGIN with one open commits it and opens the next: it ran in the first.
        assert_eq!(statement_txn(Some(t1), Some(t2)), Some(t1));

        let log = ActivityLog::default();
        let tracer = Tracer::new(log.clone(), "shop".into(), None);
        let in_txn = |txn| Said { txn, ..Said::default() };
        tracer.record_noted(Origin::User, "update t set v = 2", None, Duration::ZERO, Ok("41 affected".into()), Vec::new(), in_txn(Some(t1)));
        tracer.record_noted(Origin::Internal, "ROLLBACK", None, Duration::ZERO, Ok(String::new()), Vec::new(), in_txn(Some(t1)));
        tracer.record_noted(Origin::User, "update t set v = 3", None, Duration::ZERO, Ok("1 affected".into()), Vec::new(), in_txn(None));
        let rows = log.since(0);
        assert_eq!(rows[0].txn, Some(t1), "the write is marked with its transaction");
        assert_eq!(rows[1].txn, Some(t1), "so is the statement that ended it");
        assert_eq!(rows[2].txn, None, "a statement outside any transaction carries none");
        assert!(ActivityEntry::default().txn.is_none());
        assert_eq!(rows[0].export_json()["txn"], t1.get());
        assert!(rows[2].export_json().get("txn").is_none());
    }

    #[test]
    fn a_stopped_statements_row_says_who_stopped_it_by_registered_name() {
        let log = ActivityLog::default();
        let tracer = Tracer::new(log.clone(), "shop".into(), None);
        let stopped = Err("ERROR: canceling statement due to user request".to_string());
        let by = |b: CancelledBy| Said { cancelled_by: Some(b), ..Said::default() };
        tracer.record_noted(Origin::User, "select pg_sleep(60)", None, Duration::ZERO, stopped.clone(), Vec::new(), by(CancelledBy::User));
        // The agent by the name its session registered, not the client's.
        let tag = AgentTag::named("Claude Code".into(), Some("LedgerBot"));
        let agent = CancelledBy::agent(&tag).expect("registered");
        tracer.record_noted(Origin::User, "select pg_sleep(60)", None, Duration::ZERO, stopped.clone(), Vec::new(), by(agent));
        tracer.record_noted(Origin::User, "select pg_sleep(60)", None, Duration::ZERO, stopped.clone(), Vec::new(), Said::default());
        tracer.record_noted(Origin::User, "select pg_sleep(60)", None, Duration::ZERO, stopped, Vec::new(), by(CancelledBy::Jnana));
        let rows = log.since(0);
        assert_eq!(rows[0].cancelled_by, Some(CancelledBy::User));
        assert_eq!(rows[1].cancelled_by, Some(CancelledBy::Agent("LedgerBot".into())));
        assert_eq!(rows[2].cancelled_by, None, "stopped without a name: no one is named");
        assert!(ActivityEntry::default().cancelled_by.is_none());
        // An agent that registered no name is never named by its client name.
        assert_eq!(CancelledBy::agent(&AgentTag::new("Claude Code".into())), None);
        // The export.
        assert_eq!(rows[0].export_json()["cancelled_by"]["by"], "user");
        let j = rows[1].export_json();
        assert_eq!(j["cancelled_by"]["by"], "agent");
        assert_eq!(j["cancelled_by"]["agent_name"], "LedgerBot");
        assert!(!j.to_string().contains("Claude Code"), "the client name never appears");
        assert!(rows[2].export_json().get("cancelled_by").is_none());
        assert_eq!(rows[3].cancelled_by, Some(CancelledBy::Jnana), "quitting is Jnana's stop, not the user's");
        assert_eq!(rows[3].export_json()["cancelled_by"]["by"], "jnana");
    }

    #[test]
    fn a_runs_own_agent_stamps_its_rows_in_place_of_the_sessions_tag() {
        let log = ActivityLog::default();
        let mut tracer = Tracer::new(log.clone(), "shop".into(), None);
        let own = AgentNote { name: "Claude Code".into(), agent_name: Some("RaviBot".into()), ..Default::default() };
        // A tab's session: no tag. Its run for an agent carries the agent.
        futures::executor::block_on(as_run_of(Some(own.clone()), None, async {
            tracer.record(Origin::User, "select 1", Instant::now(), Ok("1 row".into()));
        }));
        tracer.record(Origin::User, "select 2", Instant::now(), Ok("1 row".into()));
        // A session with its own tag: the run's agent wins inside the run.
        tracer.agent = Some(Arc::new(AgentTag::new("Cursor".into())));
        futures::executor::block_on(as_run_of(Some(own.clone()), None, async {
            tracer.record(Origin::User, "select 3", Instant::now(), Ok("1 row".into()));
        }));
        futures::executor::block_on(as_run_of(None, None, async {
            tracer.record(Origin::User, "select 4", Instant::now(), Ok("1 row".into()));
        }));
        let rows = log.since(0);
        assert_eq!(rows[0].agent.as_ref(), Some(&own));
        assert_eq!(rows[1].agent, None);
        assert_eq!(rows[2].agent.as_ref(), Some(&own));
        assert_eq!(rows[3].agent.as_ref().map(|a| &*a.name), Some("Cursor"));
    }

    #[test]
    fn a_reconnects_own_rows_say_what_they_were_for() {
        let log = ActivityLog::default();
        let tracer = Tracer::new(log.clone(), "shop".into(), None);
        let steps = |tracer: &Tracer| {
            let tracer = tracer.clone();
            async move {
                as_own(OwnKind::ServerCheck, async {
                    tracer.record(Origin::Internal, "SELECT VERSION(), CONNECTION_ID()", Instant::now(), Ok("1 row".into()));
                })
                .await;
                as_own_now(OwnKind::Reconnect, || {
                    tracer.record(Origin::Internal, "-- reconnect MariaDB shop s1", Instant::now(), Ok("connected".into()))
                });
                as_own(OwnKind::RestoreSettings, async {
                    tracer.record(Origin::Internal, "SELECT @@session.sql_mode", Instant::now(), Ok("1 row".into()));
                })
                .await;
                as_own(OwnKind::ServerCheck, async {
                    tracer.record(Origin::Internal, "SELECT DATABASE()", Instant::now(), Ok("1 row".into()));
                })
                .await;
                // Not one of the reconnect's steps: unmarked.
                tracer.record(Origin::Internal, "SELECT table_name FROM information_schema.tables", Instant::now(), Ok("3 rows".into()));
            }
        };
        futures::executor::block_on(opening(Opening::Again, steps(&tracer)));
        // The same steps of a first connect say so.
        futures::executor::block_on(opening(Opening::First, steps(&tracer)));
        // Outside an open nothing is marked.
        futures::executor::block_on(steps(&tracer));
        let own: Vec<Option<OwnKind>> = log.since(0).iter().map(|e| e.own).collect();
        use OwnKind::*;
        assert_eq!(
            own,
            [
                Some(ServerCheck),
                Some(Reconnect),
                Some(RestoreSettings),
                Some(ServerCheck),
                None,
                Some(ConnectCheck),
                Some(Connect),
                Some(SetUp),
                Some(ConnectCheck),
                None,
                None,
                None,
                None,
                None,
                None,
            ]
        );
        assert_eq!(log.since(0)[1].export_json()["purpose"], "reconnect");
        assert_eq!(log.since(0)[6].export_json()["purpose"], "connect");
        assert!(log.since(0)[4].export_json().get("purpose").is_none());
    }

    #[test]
    fn every_row_of_a_tabs_run_carries_the_tab() {
        let log = ActivityLog::default();
        let tracer = Tracer::new(log.clone(), "shop".into(), None);
        futures::executor::block_on(as_run_of(None, Some(42), async {
            tracer.record(Origin::User, "update t set a = 1", Instant::now(), Ok("1 affected".into()));
            // Jnana's own statements of the run (a guard, a COMMIT) too.
            tracer.record(Origin::Internal, "COMMIT", Instant::now(), Ok("committed".into()));
        }));
        tracer.record(Origin::User, "select 1", Instant::now(), Ok("1 row".into()));
        futures::executor::block_on(as_run_of(None, Some(7), async {
            tracer.record(Origin::User, "select 2", Instant::now(), Ok("1 row".into()));
        }));
        let rows = log.since(0);
        let tabs: Vec<Option<u64>> = rows.iter().map(|e| e.tab).collect();
        assert_eq!(tabs, [Some(42), Some(42), None, Some(7)]);
        assert_eq!(rows[0].export_json()["tab"], 42);
        assert!(rows[2].export_json().get("tab").is_none());
    }

    #[test]
    fn session_ids_reuse_the_lowest_free_number_within_the_limit() {
        let s = SessionId::new;
        assert_eq!(next_session_id(&[s(1)], 4), Ok(s(2)));
        assert_eq!(next_session_id(&[s(1), s(3)], 4), Ok(s(2)));
        assert_eq!(next_session_id(&[s(1), s(2), s(4)], 4), Ok(s(3)));
        assert_eq!(next_session_id(&[s(1), s(2), s(3)], 3), Err(OpenSessionError::Limit { limit: 3 }));
        assert_eq!(next_session_id(&[s(1)], 1), Err(OpenSessionError::Limit { limit: 1 }));
        assert_eq!(SessionId::FIRST.to_string(), "S1");
    }

    #[test]
    fn connection_events_keep_each_sessions_order() {
        let fanout = Fanout::default();
        let caps = Capabilities { engine: Engine::Postgres.capabilities(), cancel: control::CancelPath::ControlSession, session_limit: 3 };
        let snap = session::SessionCore::new(Instant::now(), None).snapshot();
        let first = vec![
            ConnectionEvent::Capabilities(caps.clone()),
            ConnectionEvent::SessionOpened { session: SessionId::FIRST, info: ServerInfo::default() },
            ConnectionEvent::Session { session: SessionId::FIRST, event: SessionEvent::State(snap.clone()) },
        ];
        let mut events = fanout.subscribe(first.clone());
        let s2 = SessionId::new(2);
        fanout.publish(ConnectionEvent::SessionOpened { session: s2, info: ServerInfo::default() });
        fanout.session(s2, &SessionEvent::State(snap.clone()));
        fanout.session(s2, &SessionEvent::LogAppended { seq: 1 });
        fanout.publish(ConnectionEvent::SessionClosed { session: s2 });
        let got: Vec<ConnectionEvent> = std::iter::from_fn(|| events.try_recv()).collect();
        assert_eq!(&got[..3], &first[..], "Capabilities, then Opened + State per open session");
        let of_s2: Vec<&ConnectionEvent> = got[3..].iter().collect();
        assert!(matches!(of_s2[0], ConnectionEvent::SessionOpened { session, .. } if *session == s2));
        assert!(matches!(of_s2[1], ConnectionEvent::Session { event: SessionEvent::State(_), .. }));
        assert!(matches!(of_s2.last(), Some(ConnectionEvent::SessionClosed { session }) if *session == s2));
        fanout.close();
        assert!(events.try_recv().is_none());
    }

    #[test]
    fn activity_log_sequence() {
        let log = ActivityLog::default();
        assert_eq!(log.last_seq(), 0);
        log.push(entry("a"));
        log.push(entry("b"));
        let seen = log.last_seq();
        assert_eq!(seen, 2);
        log.push(entry("c"));
        let new = log.since(seen);
        assert_eq!(new.len(), 1);
        assert_eq!((new[0].sql.as_str(), new[0].seq), ("c", 3));
        assert_eq!(log.since(0).len(), 3);
        log.clear();
        log.push(entry("d"));
        assert_eq!(log.since(seen).iter().map(|e| e.seq).collect::<Vec<_>>(), [4]);
        // Trimming keeps sequence numbers monotonic.
        for i in 0..ActivityLog::CAP + 10 {
            log.push(entry(&i.to_string()));
        }
        assert!(log.len() <= ActivityLog::CAP);
        let all = log.read(0, usize::MAX).entries;
        assert!(all.windows(2).all(|w| w[0].seq < w[1].seq));
        assert_eq!(all.last().unwrap().seq, log.last_seq());
    }

    #[test]
    fn the_log_is_read_by_cursor() {
        let log = ActivityLog::default();
        let mut watch = log.watch();
        for s in ["a", "b", "c", "d"] {
            log.push(entry(s));
        }
        assert!(watch.has_changed().unwrap());
        assert_eq!(*watch.borrow_and_update(), 4);
        let page = log.read(1, 2);
        assert_eq!(page.entries.iter().map(|e| e.sql.as_str()).collect::<Vec<_>>(), ["b", "c"]);
        assert_eq!((page.last_seq, page.missed), (4, 0));
        assert!(log.read(4, 10).entries.is_empty());
        // Clear moves the watch although the sequence stays.
        log.clear();
        assert!(watch.has_changed().unwrap());
        assert_eq!(log.counts(), (0, 0));
        // After a trim, a reader behind it is told how many it missed.
        let mut internal = entry("i");
        internal.origin = Origin::Internal;
        log.push(internal);
        for i in 0..ActivityLog::CAP {
            log.push(entry(&i.to_string()));
        }
        let page = log.read(4, 10);
        assert_eq!(page.missed, (ActivityLog::CAP / 10) as u64);
        assert_eq!(page.entries.len(), 10);
        assert_eq!(page.entries[0].seq, 5 + (ActivityLog::CAP / 10) as u64);
        let (user, all) = log.counts();
        assert_eq!(all, log.len());
        assert_eq!(user, all, "the internal entry was trimmed");
    }

    #[test]
    fn a_bound_entry_shows_its_values() {
        let stmt = bind::BoundStatement {
            sql: "UPDATE public.orders SET status = $1 WHERE id = $2".into(),
            binds: vec![
                bind::Bind::new("status", "text", Some("cancelled".into())),
                bind::Bind::new("id", "int8", Some("10".into())),
            ],
        };
        let mut e = entry(&stmt.sql);
        e.binds = Some(Arc::new(stmt));
        e.engine = Some(Engine::Postgres);
        assert_eq!(e.statement_line(), "UPDATE public.orders SET status = $1 WHERE id = $2  -- $1 = 'cancelled', $2 = 10");
        assert_eq!(e.copied_sql(), "UPDATE public.orders SET status = $1 WHERE id = $2\n-- $1 = 'cancelled', $2 = 10");
        assert_eq!(e.literal_sql().as_deref(), Some("UPDATE public.orders SET status = 'cancelled' WHERE id = 10"));
        assert_eq!(entry("SELECT 1").literal_sql(), None);
    }
}
