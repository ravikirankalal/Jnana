//! Database layer: one enum-dispatched backend per engine, a shared result model,
//! and the activity log that records every statement Jnana sends to a server.

pub mod connect;
pub mod discover;
pub mod fmt;
pub mod gate;
pub mod history;
pub mod inspect;
pub mod parse;
pub mod plan;
mod profile;
mod mysql;
mod oracle;
mod postgres;
pub mod sql;
pub mod store;
pub mod stream;
pub mod tns;
pub mod tls;
pub mod safety;
pub mod session;
pub mod ssh;
mod url;

pub use history::{History, HistoryEntry};
pub use inspect::{ConstraintInfo, ConstraintKind, DetailsPart, IndexInfo, PartialDetails, TableDetails};
pub use plan::{Plan, PlanNode};
pub use profile::{
    ConnectionProfile, DEFAULT_AUTO_ROLLBACK, DEFAULT_KEEP_ALIVE, EngineSettings, Environment, MySqlSettings,
    OracleConnectAs, OracleConnectBy, OracleSettings, PasswordSource, PgSettings, ReconnectMode, SshAuth, SshHop,
    SshTunnel, TabColor, TlsMode,
};
pub use store::{
    ColumnPins, FavoriteTable, FavoriteTables, PasswordStorage, Preferences, RecentHost, RecentHosts, SidebarGroup,
    SidebarPrefs, SidebarSort, Store, ThemeMode,
};
pub use connect::{ConnectError, ConnectErrorKind, DatabaseInfo, Fix, SchemaInfo, Stage, StageState};
pub use safety::StatementClass;
pub use session::{
    Clock, Epoch, InFlight, Link, LostTxn, RollbackCause, RunId, SessionEvent, SessionEvents, SessionSnapshot,
    SystemClock, TxnError, TxnId, TxnInfo, TxnOrigin, Writes,
};
pub use gate::{ConfirmToken, Confirmation, Gated, Reason, RefuseReason, Refusal, RunRequest};
#[cfg(any(test, feature = "test-support"))]
pub use session::ManualClock;
pub use ssh::{HopResult, test_tunnel, test_tunnel_to};
pub use tls::CertInfo;
pub use stream::{CHUNK_ROWS, FIRST_CHUNK_ROWS, StreamEvent, StreamOutcome, StreamSummary};

use std::ops::Range;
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
    static UNRECORDED: ();
    /// The session epoch the gate approved the current run for: a statement
    /// of it is never sent on a later session.
    static APPROVED: Epoch;
}

/// What [`Connection::apply_edits`] committed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedEdits {
    /// The exact script that ran (see [`sql::edit_script`]).
    pub sql: String,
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
}

/// The outcome of a COMMIT the link dropped under (the approved "Outcome
/// unknown" copy).
const COMMIT_UNKNOWN: &str =
    "Outcome unknown. The connection dropped while COMMIT ran: the transaction may or may not be committed. Check the data before you redo any of it.";

const SESSION_LOST: &str = "The connection to the server was lost. Reconnect to continue; the statement was not retried.";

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
}

#[derive(Debug, Clone, Default)]
pub struct ServerInfo {
    pub version: String,
    pub current_database: String,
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
}

#[derive(Default)]
struct LogInner {
    entries: std::collections::VecDeque<ActivityEntry>,
    last_seq: u64,
}

#[derive(Clone, Default)]
pub struct ActivityLog(Arc<Mutex<LogInner>>);

impl ActivityLog {
    const CAP: usize = 5_000;

    /// Appends `entry`, overwriting its `seq` with the next sequence number,
    /// which it returns.
    pub fn push(&self, mut entry: ActivityEntry) -> u64 {
        let mut log = self.0.lock();
        if log.entries.len() >= Self::CAP {
            log.entries.drain(..Self::CAP / 10);
        }
        log.last_seq += 1;
        entry.seq = log.last_seq;
        log.entries.push_back(entry);
        log.last_seq
    }

    pub fn snapshot(&self) -> Vec<ActivityEntry> {
        self.0.lock().entries.iter().cloned().collect()
    }

    /// Entries with `seq > seq`, oldest first; clones only those.
    pub fn since(&self, seq: u64) -> Vec<ActivityEntry> {
        let log = self.0.lock();
        let start = log.entries.partition_point(|e| e.seq <= seq);
        log.entries.range(start..).cloned().collect()
    }

    /// Sequence number of the newest entry ever pushed (0 if none).
    pub fn last_seq(&self) -> u64 {
        self.0.lock().last_seq
    }

    pub fn len(&self) -> usize {
        self.0.lock().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&self) {
        self.0.lock().entries.clear()
    }
}

/// Context passed to backends so they can log what they send.
#[derive(Clone)]
pub struct Tracer {
    pub log: ActivityLog,
    pub connection: String,
    pub connection_id: Option<uuid::Uuid>,
    /// Told the sequence number of every entry it appends (the session's
    /// `LogAppended`). Never called with the session lock held.
    on_append: Option<Arc<dyn Fn(u64) + Send + Sync>>,
}

impl Tracer {
    /// A tracer for `connection` that only appends to `log`.
    pub fn new(log: ActivityLog, connection: String, connection_id: Option<uuid::Uuid>) -> Self {
        Self { log, connection, connection_id, on_append: None }
    }
}

impl Tracer {
    pub fn record(&self, origin: Origin, sql: &str, started: Instant, status: Result<String, String>) {
        // Mirror to the `log` facade, so a terminal run shows what failed
        // without opening the Activity panel (see the app's `logging` module).
        let first_line = sql.trim().lines().next().unwrap_or_default();
        match &status {
            Err(e) => log::warn!(target: "jnana::db", "[{}] {first_line} -> {e}", self.connection),
            Ok(s) => log::debug!(target: "jnana::db", "[{}] {first_line} -> {s} in {:?}", self.connection, started.elapsed()),
        }
        let seq = self.log.push(ActivityEntry {
            at: chrono::Local::now(),
            connection: self.connection.clone(),
            connection_id: self.connection_id,
            seq: 0,
            origin,
            sql: sql.trim().to_string(),
            elapsed: started.elapsed(),
            status,
        });
        if let Some(on_append) = &self.on_append {
            on_append(seq);
        }
    }
}

// ---------------------------------------------------------------------------
// Backend dispatch
// ---------------------------------------------------------------------------

pub(crate) enum Backend {
    Postgres(postgres::PgBackend),
    MySql(mysql::MyBackend),
    Oracle(oracle::OraBackend),
}

/// A live connection: a dedicated session for user statements plus whatever the
/// engine needs for metadata and cancellation. `Send + Sync`; share it as
/// `Arc<Connection>` and call its async methods on [`runtime`] (see [`spawn`]).
pub struct Connection {
    pub profile: ConnectionProfile,
    pub info: ServerInfo,
    pub tracer: Tracer,
    backend: parking_lot::RwLock<Arc<Backend>>,
    current_info: parking_lot::RwLock<ServerInfo>,
    /// The one owner of link, transaction and run state (see [`session`]).
    session: Arc<session::Session>,
    history: Mutex<Option<Arc<History>>>,
    /// The session's current schema and (PostgreSQL) search_path, as last read.
    session_schema: parking_lot::RwLock<SessionSchema>,
    /// The profile as last connected, its TNS alias resolved.
    resolved: parking_lot::RwLock<ConnectionProfile>,
    /// Kept open while the connection lives (dropped on close / replaced on reconnect).
    tunnel: Mutex<Option<ssh::Tunnel>>,
    cert: parking_lot::RwLock<Option<CertInfo>>,
    /// One reconnect at a time.
    reconnecting: tokio::sync::Mutex<()>,
}

/// The session's link, for the status dot. Kept for the UI crates until
/// they read [`Connection::snapshot`]; it is [`Link`].
pub type SessionStatus = Link;

/// The session's current schema as last read from the server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SessionSchema {
    current: Option<String>,
    /// PostgreSQL only: `current_setting('search_path')`.
    search_path: Option<String>,
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Connection>();
    assert_send_sync::<ActivityLog>();
};

impl Connection {
    /// [`Connection::connect_staged`] without progress reports.
    pub async fn open(profile: ConnectionProfile, log: ActivityLog) -> Result<Arc<Self>> {
        Self::connect_staged(profile, log, |_, _| {}).await.map_err(|e| anyhow::anyhow!(e))
    }

    /// Connects stage by stage: `Reach(host:port) → Tunnel (per SSH hop, then
    /// the forward) → TLS → SignIn(user) → Open(database)`, reporting each
    /// stage's start and end with its timing through `progress`, then runs the
    /// session setup (read-only, statement timeout, engine settings, session
    /// SQL) and starts the keep-alive and auto-rollback upkeep. A failure is
    /// classified (see [`ConnectError`]) with a suggested [`Fix`].
    pub async fn connect_staged(
        profile: ConnectionProfile,
        log: ActivityLog,
        progress: impl Fn(Stage, StageState) + Send + Sync,
    ) -> Result<Arc<Self>, ConnectError> {
        let session = Arc::new(session::Session::new(
            session::TxnPolicy::of(&profile),
            Arc::new(SystemClock),
            None,
        ));
        let weak = Arc::downgrade(&session);
        let on_append: Arc<dyn Fn(u64) + Send + Sync> = Arc::new(move |seq| {
            if let Some(s) = weak.upgrade() {
                s.apply(session::Input::LogAppended { seq });
            }
        });
        let tracer = Tracer { on_append: Some(on_append), ..Tracer::new(log, profile.display_name(), Some(profile.id)) };
        let label = format!("-- connect {} {}", profile.engine.label(), profile.target());
        let est = connect::establish(&profile, &tracer, &label, &progress).await?;
        session.apply(session::Input::Ping { alive: true, rtt: Some(est.reach), epoch: Epoch::FIRST });
        let conn = Self {
            profile,
            current_info: parking_lot::RwLock::new(est.info.clone()),
            info: est.info,
            tracer,
            backend: parking_lot::RwLock::new(Arc::new(est.backend)),
            session,
            history: Mutex::new(None),
            session_schema: Default::default(),
            resolved: parking_lot::RwLock::new(est.resolved),
            tunnel: Mutex::new(est.tunnel),
            cert: parking_lot::RwLock::new(est.cert),
            reconnecting: tokio::sync::Mutex::new(()),
        };
        // Best effort: a server that refuses the read leaves it unknown.
        let _ = conn.refresh_current_schema().await;
        let conn = Arc::new(conn);
        session::start_upkeep(&conn);
        Ok(conn)
    }

    /// The session's current schema as last read: the head of `search_path`
    /// that exists (PostgreSQL `current_schema()`), `DATABASE()` (MySQL) or
    /// `SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')` (Oracle). Read after
    /// connecting, after any statement that may change it (see
    /// [`sql::may_change_session_schema`]) and after
    /// [`Connection::set_current_schema`]. `None` when unknown or unset
    /// (MySQL without a database).
    pub fn current_schema(&self) -> Option<String> {
        self.session_schema.read().current.clone()
    }

    /// PostgreSQL: the session's `search_path` as last read.
    pub fn search_path(&self) -> Option<String> {
        self.session_schema.read().search_path.clone()
    }

    /// The exact statement [`Connection::set_current_schema`] runs for
    /// `schema` (see [`sql::schema_switch_sql`]).
    pub fn schema_switch_sql(&self, schema: &str) -> String {
        sql::schema_switch_sql(self.engine(), schema, self.search_path().as_deref())
    }

    /// Makes `schema` the session's current schema with
    /// [`Connection::schema_switch_sql`], logged as Internal activity, then
    /// reads the current schema back. Waits for a running statement first.
    pub async fn set_current_schema(&self, schema: &str) -> Result<()> {
        let stmt = self.schema_switch_sql(schema);
        // Built from the user's pick: generated SQL, through the gate (a
        // refusal is the error).
        if let Err(stop) = self.gated_run(gate::Source::Generated, std::slice::from_ref(&stmt), RunRequest::default()).await {
            return match stop {
                GateStop::Refused(r) => Err(r.into()),
                GateStop::Confirm(_) => Err(anyhow::anyhow!("Switching the schema needs a confirmation, so it was not run.")),
            };
        }
        let result = self.run_one(&stmt, 0, Origin::Internal, gate::Source::Generated).await;
        let _ = self.refresh_current_schema().await;
        match result.outcome {
            Outcome::Error(e) | Outcome::Unknown(e) => Err(anyhow::anyhow!(e)),
            _ => Ok(()),
        }
    }

    /// Reads the session's current schema from the server (logged as
    /// Internal activity) and stores it; returns it.
    pub async fn refresh_current_schema(&self) -> Result<Option<String>> {
        let sql = sql::current_schema_sql(self.engine());
        let row = self.session_row(sql).await?;
        let get = |i: usize| row.get(i).cloned().flatten().filter(|s| !s.is_empty());
        let read = SessionSchema { current: get(0), search_path: if self.engine() == Engine::Postgres { get(1) } else { None } };
        let current = read.current.clone();
        *self.session_schema.write() = read;
        Ok(current)
    }

    /// Runs a one-row query on the session connection (whose state it reads)
    /// directly on the backend, logging it as Internal activity.
    async fn session_row(&self, sql: &str) -> Result<Vec<Option<String>>> {
        if !self.session.usable() {
            anyhow::bail!(SESSION_LOST);
        }
        let started = Instant::now();
        let mut sink = stream::Sink::collect(1);
        let exec = match &*self.backend() {
            Backend::Postgres(b) => b.execute(sql, &mut sink, self.in_transaction()).await,
            Backend::MySql(b) => b.execute(sql, &mut sink).await,
            Backend::Oracle(b) => b.execute(sql, &mut sink).await,
        };
        let result = match exec {
            Ok(Exec::Rows) => {
                let rs = sink.into_result_set();
                Ok((0..rs.columns.len()).map(|i| rs.cell(0, i).map(str::to_string)).collect::<Vec<_>>())
            }
            Ok(Exec::Affected(_)) => Err("no rows".to_string()),
            Ok(Exec::Error(e)) => Err(e),
            Err(e) => Err(format!("{e:#}")),
        };
        let status = result.as_ref().map(|_| "1 row".to_string()).map_err(Clone::clone);
        self.tracer.record(Origin::Internal, sql, started, status);
        result.map_err(|e| anyhow::anyhow!(e))
    }

    fn backend(&self) -> Arc<Backend> {
        self.backend.read().clone()
    }

    /// Server details of the current session. `info` is the snapshot taken
    /// when the connection was opened; after [`Connection::reconnect`] the
    /// session id (and possibly the version) can differ.
    pub fn server_info(&self) -> ServerInfo {
        self.current_info.read().clone()
    }

    /// Opens a fresh session (and metadata side) with the same profile and
    /// swaps it in; the activity log and history hooks stay. Any transaction of
    /// the old session is gone. Statements are never re-run.
    pub async fn reconnect(&self) -> Result<()> {
        self.reconnect_staged(|_, _| {}).await.map_err(|e| anyhow::anyhow!(e))
    }

    /// [`Connection::reconnect`] reporting its stages like
    /// [`Connection::connect_staged`]. The SSH tunnel is opened again too.
    /// Session setup runs again; the transaction (if any) is gone.
    pub async fn reconnect_staged(&self, progress: impl Fn(Stage, StageState) + Send + Sync) -> Result<(), ConnectError> {
        self.replace_session(progress, false).await
    }

    /// Opens a fresh session and swaps it in, reporting to the session core
    /// (published as `Reconnected { epoch, not_restored }`). Only Jnana's
    /// setup runs on it. `announce`: Jnana's own recovery after a loss, so
    /// a failure is published as `ReconnectFailed`.
    async fn replace_session(
        &self,
        progress: impl Fn(Stage, StageState) + Send + Sync,
        announce: bool,
    ) -> Result<(), ConnectError> {
        let _one_at_a_time = self.reconnecting.lock().await;
        self.session.apply(session::Input::ReconnectStarted);
        let label = format!("-- reconnect {} {}", self.engine().label(), self.profile.target());
        let est = match connect::establish(&self.profile, &self.tracer, &label, &progress).await {
            Ok(est) => est,
            Err(e) => {
                self.session.apply(session::Input::ReconnectFailed { message: e.to_string(), announce });
                return Err(e);
            }
        };
        let mut old = None;
        // The swap and the new epoch go together (see `Session::apply_with`).
        self.session.apply_with(session::Input::Reconnected { latency: Some(est.reach) }, || {
            old = Some(std::mem::replace(&mut *self.backend.write(), Arc::new(est.backend)));
        });
        let old = old.expect("swapped");
        let old_tunnel = std::mem::replace(&mut *self.tunnel.lock(), est.tunnel);
        *self.current_info.write() = est.info;
        *self.resolved.write() = est.resolved;
        *self.cert.write() = est.cert;
        // A fresh session starts from the server's default schema again.
        *self.session_schema.write() = SessionSchema::default();
        let _ = self.refresh_current_schema().await;
        // Release the old side's pools/sockets; it is dead or about to be.
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            match &*old {
                Backend::Postgres(b) => b.close().await,
                Backend::MySql(b) => b.close().await,
                Backend::Oracle(b) => b.close().await,
            }
        })
        .await;
        drop(old_tunnel);
        Ok(())
    }

    pub fn engine(&self) -> Engine {
        self.profile.engine
    }

    /// The session's complete state now (link, transaction, running
    /// statement, latency).
    pub fn snapshot(&self) -> SessionSnapshot {
        self.session.snapshot()
    }

    /// Every change of the session from now on, starting with its state
    /// (see [`SessionEvents`]).
    pub fn events(&self) -> SessionEvents {
        self.session.subscribe()
    }

    /// Whether the session has an open transaction, as far as Jnana can tell
    /// from the statements it ran (see [`sql::txn_effect`]). Reads
    /// [`Connection::snapshot`].
    pub fn in_transaction(&self) -> bool {
        self.snapshot().txn.is_some()
    }

    /// Records every user statement run on this connection (`run_script`,
    /// `run_statement_at`, `run_streaming`, `commit`, `rollback`) in `history`.
    pub fn set_history(&self, history: Option<Arc<History>>) {
        *self.history.lock() = history;
    }

    /// Whether the session's link is up ([`Link::Connected`]). False once it
    /// was found dead (checked with a ping after every failed statement, by
    /// keep-alive and by [`Connection::check_alive`]) until a reconnect.
    /// Reads [`Connection::snapshot`].
    pub fn is_alive(&self) -> bool {
        self.snapshot().link == Link::Connected
    }

    /// Pings the session connection and reports the result to the session
    /// (a dead one is lost). Waits for a running statement to finish first.
    pub async fn check_alive(&self) -> bool {
        let (epoch, backend) = self.session.current(|| self.backend());
        let alive = Self::backend_ping(&backend).await;
        self.session.apply(session::Input::Ping { alive, rtt: None, epoch });
        alive
    }

    async fn backend_ping(backend: &Backend) -> bool {
        match backend {
            Backend::Postgres(b) => b.ping().await,
            Backend::MySql(b) => b.ping().await,
            Backend::Oracle(b) => b.ping().await,
        }
    }

    /// The profile's gate mode.
    fn mode(&self) -> gate::Mode {
        gate::Mode::of(&self.profile)
    }

    /// Whether the session is lost and the profile waits for Reconnect.
    fn waits_for_reconnect(&self) -> bool {
        self.profile.reconnect == ReconnectMode::Manual && !self.session.usable() && self.snapshot().link != Link::Closed
    }

    /// The one entry of every gated run: reads the session as the gate sees
    /// it, checks the caller's epoch, asks [`gate::evaluate`], and checks or
    /// issues the confirmation token. Nothing is sent before it says yes.
    /// Asking sends and logs nothing; a refusal is logged once, as the
    /// user's statement; a confirmed run logs `-- confirmed: <kinds>` first.
    async fn gated_run(&self, source: gate::Source, statements: &[String], req: RunRequest) -> Result<Epoch, GateStop> {
        let name = self.profile.display_name();
        let first = statements.first().map(String::as_str).unwrap_or_default();
        let state = self.session.gate_state();
        let hash = session::script_hash(statements);
        // Consumed whenever presented, valid or not.
        let covered = req.token.and_then(|t| self.session.take_token(t, hash, source, state));
        if let Some(expected) = req.expect_epoch
            && expected != state.epoch
        {
            let reason = RefuseReason::SessionReplaced { expected, current: state.epoch };
            let message = gate::session_replaced_message(&name, req.expect_txn);
            return Err(self.refused(Refusal { reason, statement: first.to_string(), message }));
        }
        if source != gate::Source::Internal && self.waits_for_reconnect() {
            return Err(self.refused(gate::refuse(RefuseReason::SessionLost, first, &name)));
        }
        match gate::evaluate(self.mode(), self.engine(), gate::prefs(), state, source, statements, &name) {
            gate::Verdict::Allow => Ok(state.epoch),
            gate::Verdict::Refuse(r) => Err(self.refused(r)),
            gate::Verdict::Confirm(reasons) => {
                if let Some(covered) = covered
                    && reasons.iter().all(|r| covered.contains(r))
                {
                    let kinds: Vec<&str> = reasons.iter().map(Reason::kind).collect();
                    self.tracer.record(Origin::Internal, &format!("-- confirmed: {}", kinds.join(", ")), Instant::now(), Ok("confirmed".into()));
                    Ok(state.epoch)
                } else {
                    let token = self.session.issue_token(hash, source, reasons.clone(), state);
                    Err(GateStop::Confirm(Confirmation { reasons, token }))
                }
            }
        }
    }

    /// Logs a refusal once, as the user's statement, and stops the run.
    fn refused(&self, r: Refusal) -> GateStop {
        self.tracer.record(Origin::User, &r.statement, Instant::now(), Err(r.message.clone()));
        GateStop::Refused(r)
    }

    /// Runs one statement on the session connection, feeding rows to `sink`,
    /// reports it to the session (which tracks the transaction and the
    /// link), and logs it with `origin`. Text from the user (`source` not
    /// Internal) is checked by the gate again right before it is sent, and
    /// wrapped as [`gate::guard`] says.
    async fn exec(
        &self,
        stmt: &str,
        sink: &mut stream::Sink<'_>,
        origin: Origin,
        source: gate::Source,
        purpose: session::Purpose,
    ) -> Executed {
        let started = Instant::now();
        let engine = self.engine();
        let class = safety::classify(stmt, engine);
        let name = self.profile.display_name();
        // An end (`Purpose::End`) that found its transaction already ended.
        let mut end_gone = false;
        let mut note = None;
        let mut sent = false;
        let refusal = if source == gate::Source::Internal {
            None
        } else {
            gate::refusal_for(self.mode(), engine, source, self.in_transaction(), stmt, &name)
        };
        let (outcome, kind) = if let Some(r) = refusal {
            (StreamOutcome::Error(r.message), Some(ErrorKind::Refused))
        } else if !self.session.usable() {
            if self.profile.reconnect == ReconnectMode::Manual {
                (StreamOutcome::Error(gate::session_lost_message(&name)), Some(ErrorKind::SessionLost))
            } else {
                // Lost earlier (keep-alive or a failed statement): reconnect
                // once now, but never run the statement on the new session.
                let msg = self.recover().await;
                (StreamOutcome::Error(msg), Some(ErrorKind::SessionLost))
            }
        } else {
            let in_txn = self.in_transaction();
            let guard = if source == gate::Source::Internal { gate::Guard::None } else { gate::guard(self.mode(), engine, class, in_txn) };
            let (before, after) = gate::guard_statements(guard, engine);
            let opened = match before {
                Some(b) => {
                    let purpose = if guard == gate::Guard::ReadTxn { session::Purpose::Guard } else { session::Purpose::Statement };
                    let mut s = stream::Sink::collect(0);
                    let r = Box::pin(self.exec(b, &mut s, Origin::Internal, gate::Source::Internal, purpose)).await;
                    match r.outcome {
                        StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => Err((e, r.kind)),
                        _ => Ok(()),
                    }
                }
                None => Ok(()),
            };
            match opened {
                // The guard failed: the statement was not sent.
                Err((e, kind)) => (StreamOutcome::Error(e), kind.or(Some(ErrorKind::Server))),
                Ok(()) => {
                    let (outcome, kind) = self.send(stmt, sink, class, origin, purpose, &mut end_gone).await;
                    // `send` refuses (sends nothing) on a replaced session.
                    sent = kind != Some(ErrorKind::Refused);
                    if let Some(a) = after
                        && self.session.usable()
                    {
                        let mut s = stream::Sink::collect(0);
                        let _ = Box::pin(self.exec(a, &mut s, Origin::Internal, gate::Source::Internal, session::Purpose::Guard)).await;
                    }
                    if kind.is_none()
                        && source != gate::Source::Internal
                        && matches!(class, StatementClass::Session | StatementClass::Transaction)
                    {
                        // A setting that can't be checked or restored stops
                        // the run: the script never sends its next statement.
                        match self.recheck_safety().await {
                            Ok(n) => {
                                note = n;
                                (outcome, kind)
                            }
                            Err(problem) => (StreamOutcome::Error(problem), Some(ErrorKind::SessionLost)),
                        }
                    } else {
                        (outcome, kind)
                    }
                }
            }
        };
        let elapsed = started.elapsed();
        let status = match &outcome {
            StreamOutcome::Rows { count, truncated } => Ok(format!(
                "{count} row{}{}",
                if *count == 1 { "" } else { "s" },
                if *truncated { " (limit reached)" } else { "" }
            )),
            StreamOutcome::Affected(n) => Ok(format!("{n} affected")),
            StreamOutcome::Error(e) => Err(e.clone()),
            // History and Activity keep it unknown, never "failed" alone.
            StreamOutcome::Unknown(e) => Err(format!("Outcome unknown: {e}")),
        };
        let schema_may_have_changed =
            origin == Origin::User && status.is_ok() && sql::may_change_session_schema(stmt, engine);
        if origin == Origin::User && UNRECORDED.try_with(|_| ()).is_err() {
            let history = self.history.lock().clone();
            if let Some(history) = history {
                let (ok, summary) = match &status {
                    Ok(s) => (true, s.clone()),
                    Err(e) => (false, e.lines().next().unwrap_or_default().to_string()),
                };
                let entry = HistoryEntry {
                    at: chrono::Local::now(),
                    connection: self.profile.id,
                    sql: stmt.trim().to_string(),
                    elapsed,
                    summary,
                    ok,
                };
                // History is a convenience; a full disk must not fail the statement.
                let _ = history.record(entry);
            }
        }
        self.tracer.record(origin, stmt, started, status);
        if schema_may_have_changed {
            // Logged after the statement that caused it.
            let _ = self.refresh_current_schema().await;
        }
        Executed { outcome, elapsed, kind, end_gone, note, sent }
    }

    /// Sends `stmt` on the backend and reports it to the session. A failure
    /// on a dead link is the run's loss: the statement may or may not have
    /// taken effect ([`StreamOutcome::Unknown`]), and the session is told
    /// what was in flight.
    async fn send(
        &self,
        stmt: &str,
        sink: &mut stream::Sink<'_>,
        class: StatementClass,
        origin: Origin,
        purpose: session::Purpose,
        end_gone: &mut bool,
    ) -> (StreamOutcome, Option<ErrorKind>) {
        let engine = self.engine();
        let in_txn = self.snapshot().txn.map(|t| t.id);
        // A run the gate approved runs only on the session it approved it
        // for: checked with the backend's pick, under the session's lock.
        let approved = APPROVED.try_with(|e| *e).ok();
        let Some((run, epoch, backend)) = self.session.start_run(approved, || self.backend()) else {
            let name = self.profile.display_name();
            return (StreamOutcome::Error(gate::session_replaced_message(&name, None)), Some(ErrorKind::Refused));
        };
        // Reports the run finished if this future is dropped midway.
        let mut guard = session::RunGuard::new(&self.session, run);
        // Oracle has no session statement timeout: cancel from here.
        let watchdog = match (engine, self.profile.statement_timeout) {
            (Engine::Oracle, Some(limit)) => {
                let (b, t) = (backend.clone(), self.tracer.clone());
                Some(tokio::spawn(async move {
                    tokio::time::sleep(limit).await;
                    let _ = cancel_backend(&b, &t).await;
                }))
            }
            _ => None,
        };
        let exec = match &*backend {
            Backend::Postgres(b) => b.execute(stmt, sink, in_txn.is_some()).await,
            Backend::MySql(b) => b.execute(stmt, sink).await,
            Backend::Oracle(b) => b.execute(stmt, sink).await,
        };
        if let Some(w) = watchdog {
            w.abort();
        }
        sink.flush().await;
        let outcome = match exec {
            Ok(Exec::Rows) => StreamOutcome::Rows { count: sink.row_count(), truncated: sink.truncated() },
            Ok(Exec::Affected(n)) => StreamOutcome::Affected(n),
            Ok(Exec::Error(e)) => StreamOutcome::Error(e),
            Err(e) => StreamOutcome::Error(format!("{e:#}")),
        };
        let failed = matches!(outcome, StreamOutcome::Error(_));
        let lost = failed && !Self::backend_ping(&backend).await;
        guard.disarm();
        let autocommit_off = engine == Engine::MySql && self.profile.confirms_commits();
        let step = session::TxnStep::with(stmt, engine, autocommit_off);
        let applied = self.session.apply(session::Input::StatementFinished {
            run,
            statement: stmt.trim().to_string(),
            class,
            step,
            origin,
            purpose,
            ok: !failed,
            rows_changed: if let StreamOutcome::Affected(n) = &outcome { *n } else { 0 },
            server_rolled_back: matches!(&outcome, StreamOutcome::Error(e)
                if !lost && (sql::server_rolled_back(engine, e)
                    || (step == session::TxnStep::Commits && sql::failed_commit_rolled_back(engine, e)))),
        });
        *end_gone = applied.gone;
        match outcome {
            StreamOutcome::Error(e) if lost => {
                let in_flight = (purpose != session::Purpose::Guard).then(|| in_flight_of(stmt, step, purpose, in_txn));
                let applied = self.session.apply(session::Input::LinkLost { in_flight, epoch });
                if applied.actions.contains(&session::Action::Reconnect) {
                    // Published as Reconnected / ReconnectFailed; the
                    // statement is never re-run.
                    let _ = Box::pin(self.replace_session(|_, _| {}, true)).await;
                }
                if purpose == session::Purpose::Guard {
                    (StreamOutcome::Error(e), Some(ErrorKind::SessionLost))
                } else {
                    (StreamOutcome::Unknown(e), Some(ErrorKind::OutcomeUnknown))
                }
            }
            StreamOutcome::Error(e) => (StreamOutcome::Error(e), Some(ErrorKind::Server)),
            ok => (ok, None),
        }
    }

    /// After a user statement that changes session or transaction
    /// settings, on a read-only or MySQL confirm-commits connection: checks
    /// the server still holds the safety settings, and turns a setting back
    /// on (logged as Internal) when the statement turned it off. Returns
    /// the note for that statement.
    ///
    /// `Err` when the setting could not be read back, or could not be turned
    /// back on (verified by reading it again): the session is then set
    /// aside as lost, so nothing more runs on it until it is replaced, and
    /// the message says so.
    async fn recheck_safety(&self) -> Result<Option<String>, String> {
        let version = self.server_info().version;
        let read = |check: &'static str| async move {
            self.session_row(check).await.map(|row| row.first().cloned().flatten().unwrap_or_default()).map_err(|e| format!("{e:#}"))
        };
        for check in safety::safety_checks(&self.profile, &version) {
            let value = match read(check.sql).await {
                Ok(v) => v,
                Err(e) => return Err(self.set_aside(safety::recheck_failed_message(&e))),
            };
            if value.trim().eq_ignore_ascii_case(check.expect) {
                continue;
            }
            let mut sink = stream::Sink::collect(0);
            let r = Box::pin(self.exec(check.restore, &mut sink, Origin::Internal, gate::Source::Internal, session::Purpose::Statement)).await;
            let restored = match r.outcome {
                StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => Err(e),
                _ => match read(check.sql).await {
                    Ok(v) if v.trim().eq_ignore_ascii_case(check.expect) => Ok(()),
                    Ok(v) => Err(format!("it still reads {}", v.trim())),
                    Err(e) => Err(e),
                },
            };
            return match restored {
                Ok(()) => Ok(Some(safety::drift_message(&check).to_string())),
                Err(e) => Err(self.set_aside(safety::restore_failed_message(&check, &e))),
            };
        }
        Ok(None)
    }

    /// Treats the session as lost after a safety check failed: no user SQL
    /// runs on it until it is replaced (Reconnect, or the next run's
    /// recovery on an Automatic profile). Returns `message`.
    fn set_aside(&self, message: String) -> String {
        let (epoch, ()) = self.session.current(|| ());
        // Never reconnects here: the replacement runs the setup and its
        // checks when the user (or the next run) asks for it.
        let _ = self.session.apply(session::Input::LinkLost { in_flight: None, epoch });
        message
    }

    /// Runs one statement, collecting its rows.
    async fn run_one(&self, stmt: &str, row_limit: usize, origin: Origin, source: gate::Source) -> StatementResult {
        self.run_one_for(stmt, row_limit, origin, source, session::Purpose::Statement).await
    }

    async fn run_one_for(
        &self,
        stmt: &str,
        row_limit: usize,
        origin: Origin,
        source: gate::Source,
        purpose: session::Purpose,
    ) -> StatementResult {
        let mut sink = stream::Sink::collect(row_limit);
        let r = self.exec(stmt, &mut sink, origin, source, purpose).await;
        let outcome = match r.outcome {
            StreamOutcome::Rows { .. } => Outcome::Rows(sink.into_result_set()),
            StreamOutcome::Affected(n) => Outcome::Affected(n),
            StreamOutcome::Error(e) => Outcome::Error(e),
            StreamOutcome::Unknown(e) => Outcome::Unknown(e),
        };
        StatementResult { sql: stmt.to_string(), outcome, elapsed: r.elapsed, error_kind: r.kind, note: r.note }
    }

    /// Runs a script like [`Connection::run_script`], but delivers results as
    /// they arrive: for each statement `Started`, then `Columns` and `Rows`
    /// chunks (the first [`FIRST_CHUNK_ROWS`] rows as soon as they are fetched,
    /// then [`CHUNK_ROWS`] at a time, or whatever arrived within 100 ms), then
    /// `Done`. Stops at the first error. If the receiver is dropped the
    /// current fetch stops early, like hitting the row limit.
    ///
    /// The whole script passes the gate first: nothing is sent when it is
    /// refused, or when it needs a confirmation (resubmit with the token).
    pub async fn run_streaming(
        &self,
        script: &str,
        row_limit: usize,
        req: RunRequest,
        tx: tokio::sync::mpsc::Sender<StreamEvent>,
    ) -> Gated<()> {
        self.stream_as(gate::Source::Typed, script, row_limit, req, tx).await
    }

    /// [`Connection::run_streaming`] for statements Jnana wrote for the user
    /// (a table query's filters, sort and limit): in Activity, not in History.
    pub async fn run_streaming_unrecorded(
        &self,
        script: &str,
        row_limit: usize,
        req: RunRequest,
        tx: tokio::sync::mpsc::Sender<StreamEvent>,
    ) -> Gated<()> {
        UNRECORDED.scope((), self.stream_as(gate::Source::Generated, script, row_limit, req, tx)).await
    }

    async fn stream_as(
        &self,
        source: gate::Source,
        script: &str,
        row_limit: usize,
        req: RunRequest,
        tx: tokio::sync::mpsc::Sender<StreamEvent>,
    ) -> Gated<()> {
        let statements = sql::split_statements(script, self.engine());
        let approved = match self.gated_run(source, &statements, req).await {
            Ok(epoch) => epoch,
            Err(stop) => return stop.into_gated(),
        };
        APPROVED.scope(approved, async move {
        for (i, stmt) in statements.into_iter().enumerate() {
            if tx.send(StreamEvent::Started { stmt: i, sql: stmt.clone() }).await.is_err() {
                break;
            }
            let mut sink = stream::Sink::stream(row_limit, &tx, i);
            let r = self.exec(&stmt, &mut sink, Origin::User, source, session::Purpose::Statement).await;
            let failed = matches!(r.outcome, StreamOutcome::Error(_) | StreamOutcome::Unknown(_));
            let summary = StreamSummary {
                sql: stmt,
                outcome: r.outcome,
                elapsed: r.elapsed,
                first_rows_after: sink.first_rows_after(),
                error_kind: r.kind,
                note: r.note,
                sent: r.sent,
            };
            if tx.send(StreamEvent::Done { stmt: i, summary }).await.is_err() || failed {
                break;
            }
        }
        })
        .await;
        Gated::Ran(())
    }

    /// [`Connection::run_script`] kept out of History (paging a table query).
    pub async fn run_script_unrecorded(&self, script: &str, row_limit: usize, req: RunRequest) -> Gated<Vec<StatementResult>> {
        UNRECORDED.scope((), self.script_as(gate::Source::Generated, script, row_limit, req)).await
    }

    /// Runs a script statement by statement on the session connection. Stops at
    /// the first error, like psql with ON_ERROR_STOP. The whole script
    /// passes the gate first.
    pub async fn run_script(&self, script: &str, row_limit: usize, req: RunRequest) -> Gated<Vec<StatementResult>> {
        self.script_as(gate::Source::Typed, script, row_limit, req).await
    }

    async fn script_as(&self, source: gate::Source, script: &str, row_limit: usize, req: RunRequest) -> Gated<Vec<StatementResult>> {
        let statements = sql::split_statements(script, self.engine());
        let approved = match self.gated_run(source, &statements, req).await {
            Ok(epoch) => epoch,
            Err(stop) => return stop.into_gated(),
        };
        let results = APPROVED
            .scope(approved, async move {
                let mut results = Vec::with_capacity(statements.len());
                for stmt in statements {
                    let r = self.run_one(&stmt, row_limit, Origin::User, source).await;
                    let failed = matches!(r.outcome, Outcome::Error(_) | Outcome::Unknown(_));
                    results.push(r);
                    if failed {
                        break;
                    }
                }
                results
            })
            .await;
        Gated::Ran(results)
    }

    /// Runs the statement of `src` under byte offset `cursor` (see
    /// [`sql::statement_at`]). Returns its byte range in `src`, for highlighting,
    /// with the result; `None` when `src` holds no statement.
    pub async fn run_statement_at(
        &self,
        src: &str,
        cursor: usize,
        row_limit: usize,
        req: RunRequest,
    ) -> Gated<Option<(Range<usize>, StatementResult)>> {
        let Some(range) = sql::statement_at(src, cursor, self.engine()) else { return Gated::Ran(None) };
        let stmt = src[range.clone()].trim().to_string();
        let approved = match self.gated_run(gate::Source::Typed, std::slice::from_ref(&stmt), req).await {
            Ok(epoch) => epoch,
            Err(stop) => return stop.into_gated(),
        };
        let result = APPROVED.scope(approved, self.run_one(&stmt, row_limit, Origin::User, gate::Source::Typed)).await;
        Gated::Ran(Some((range, result)))
    }

    /// The server's plan for one statement, through the gate
    /// ([`gate::Source::Explain`]); logged as the user's statement, kept
    /// out of History.
    ///
    /// - PostgreSQL: `EXPLAIN (FORMAT JSON[, ANALYZE, BUFFERS])` on the session.
    /// - MariaDB: `EXPLAIN FORMAT=JSON` / `ANALYZE FORMAT=JSON`; MySQL:
    ///   `EXPLAIN FORMAT=JSON` / `EXPLAIN ANALYZE` (8.0.18+), on the session.
    /// - Oracle: `EXPLAIN PLAN` + `PLAN_TABLE` / `DBMS_XPLAN.DISPLAY` on the
    ///   metadata session; `analyze` is refused.
    ///
    /// `analyze` executes the statement: for one that may change data the
    /// gate asks first ([`Reason::AnalyzeRuns`]), and refuses it outside a
    /// transaction on a connection that does not confirm commits.
    pub async fn explain(&self, sql_text: &str, analyze: bool, req: RunRequest) -> Result<Gated<Plan>> {
        let mut stmts = sql::split_statements(sql_text, self.engine());
        if stmts.len() != 1 {
            anyhow::bail!("Explain needs exactly one statement, got {}.", stmts.len());
        }
        let stmt = stmts.remove(0);
        let source = gate::Source::Explain { analyze };
        let approved = match self.gated_run(source, std::slice::from_ref(&stmt), req).await {
            Ok(epoch) => epoch,
            Err(stop) => return Ok(stop.into_gated()),
        };
        let explain_sql = match (self.engine(), analyze) {
            (Engine::Oracle, true) => anyhow::bail!(gate::ANALYZE_UNAVAILABLE),
            (Engine::Oracle, false) => {
                return match &*self.backend() {
                    Backend::Oracle(b) => b.explain(&stmt, &self.tracer).await.map(Gated::Ran),
                    _ => unreachable!(),
                };
            }
            (Engine::Postgres, false) => format!("EXPLAIN (FORMAT JSON) {stmt}"),
            (Engine::Postgres, true) => format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {stmt}"),
            (Engine::MySql, false) => format!("EXPLAIN FORMAT=JSON {stmt}"),
            (Engine::MySql, true) if self.is_mariadb() => format!("ANALYZE FORMAT=JSON {stmt}"),
            (Engine::MySql, true) => format!("EXPLAIN ANALYZE {stmt}"),
        };
        let r = APPROVED.scope(approved, UNRECORDED.scope((), self.run_one(&explain_sql, 10_000, Origin::User, source))).await;
        let raw = match r.outcome {
            Outcome::Rows(rs) => (0..rs.row_count()).filter_map(|i| rs.cell(i, 0)).collect::<Vec<_>>().join("\n"),
            Outcome::Affected(_) => anyhow::bail!("The server returned no plan."),
            Outcome::Error(e) | Outcome::Unknown(e) => anyhow::bail!(e),
        };
        match (self.engine(), analyze) {
            (Engine::Postgres, _) => plan::parse_postgres(&raw, analyze),
            (Engine::MySql, true) if !self.is_mariadb() => plan::parse_mysql_tree(&raw),
            _ => plan::parse_mysql_json(&raw, analyze),
        }
        .map(Gated::Ran)
    }

    /// Runs the user's session settings the last reconnect did not restore
    /// ([`SessionSnapshot::not_restored`]) again, each through the gate as
    /// generated SQL: a refused one (a read-only switch) or a failed one is
    /// reported in its result, and the others still run. Refused as a
    /// whole when the session moved past `epoch` (or is lost on a manual
    /// profile). Clears `not_restored` once done.
    pub async fn replay_settings(&self, epoch: Epoch, req: RunRequest) -> Gated<Vec<StatementResult>> {
        let snap = self.snapshot();
        let name = self.profile.display_name();
        let first = snap.not_restored.first().cloned().unwrap_or_default();
        if snap.epoch != epoch {
            let reason = RefuseReason::SessionReplaced { expected: epoch, current: snap.epoch };
            return Gated::Refused(Refusal { reason, statement: first, message: gate::session_replaced_message(&name, None) });
        }
        let mut results = Vec::with_capacity(snap.not_restored.len());
        for stmt in snap.not_restored {
            let req = RunRequest { token: None, expect_epoch: req.expect_epoch.or(Some(epoch)), expect_txn: None };
            match self.gated_run(gate::Source::Generated, std::slice::from_ref(&stmt), req).await {
                Ok(approved) => results.push(
                    APPROVED.scope(approved, UNRECORDED.scope((), self.run_one(&stmt, 0, Origin::User, gate::Source::Generated))).await,
                ),
                Err(GateStop::Refused(r)) if matches!(r.reason, RefuseReason::SessionReplaced { .. } | RefuseReason::SessionLost) => {
                    return Gated::Refused(r);
                }
                Err(GateStop::Refused(r)) => results.push(StatementResult {
                    sql: stmt,
                    outcome: Outcome::Error(r.message),
                    elapsed: Duration::ZERO,
                    error_kind: Some(ErrorKind::Refused),
                    note: None,
                }),
                // Settings never need a question; a bug if they do.
                Err(GateStop::Confirm(c)) => {
                    debug_assert!(false, "a replayed setting asked for a confirmation: {:?}", c.reasons);
                    results.push(StatementResult {
                        sql: stmt,
                        outcome: Outcome::Error("This setting needs a confirmation, so it was not run.".into()),
                        elapsed: Duration::ZERO,
                        error_kind: Some(ErrorKind::Refused),
                        note: None,
                    });
                }
            }
        }
        self.session.apply(session::Input::ReplayedSettings { epoch });
        Gated::Ran(results)
    }

    /// The user dismissed the settings `epoch`'s reconnect did not restore.
    pub fn dismiss_not_restored(&self, epoch: Epoch) {
        self.session.apply(session::Input::DismissNotRestored { epoch });
    }

    fn is_mariadb(&self) -> bool {
        self.info.version.starts_with("MariaDB")
    }

    /// Commits transaction `txn` (`COMMIT`, logged as a user statement).
    /// [`TxnError::Gone`], with nothing sent, when `txn` is no longer the
    /// open transaction (it ended, or is ending).
    pub async fn commit(&self, txn: TxnId) -> Result<(), TxnError> {
        self.end_txn(txn, session::TxnEnd::Commit, Origin::User).await
    }

    /// Rolls back transaction `txn` (`ROLLBACK`, logged as a user
    /// statement). [`TxnError::Gone`] like [`Connection::commit`].
    pub async fn rollback(&self, txn: TxnId) -> Result<(), TxnError> {
        self.end_txn(txn, session::TxnEnd::Rollback(RollbackCause::User), Origin::User).await
    }

    /// Asks the session to end `txn`, then sends the statement.
    async fn end_txn(&self, txn: TxnId, end: session::TxnEnd, origin: Origin) -> Result<(), TxnError> {
        let input = match end {
            session::TxnEnd::Commit => session::Input::Commit { txn },
            session::TxnEnd::Rollback(cause) => session::Input::Rollback { txn, cause },
        };
        let applied = self.session.apply(input);
        if let Some(epoch) = applied.lost {
            return Err(TxnError::Lost { txn, epoch });
        }
        if applied.gone {
            return Err(TxnError::Gone);
        }
        self.send_end(txn, end, origin).await
    }

    /// Sends the COMMIT / ROLLBACK that ends `txn`, once the session asked
    /// for it (a command above, or its automatic rollback).
    pub(crate) async fn send_end(&self, txn: TxnId, end: session::TxnEnd, origin: Origin) -> Result<(), TxnError> {
        let stmt = match end {
            session::TxnEnd::Commit => "COMMIT",
            session::TxnEnd::Rollback(_) => "ROLLBACK",
        };
        let mut sink = stream::Sink::collect(0);
        let r = self.exec(stmt, &mut sink, origin, gate::Source::Internal, session::Purpose::End { txn, end }).await;
        match r.outcome {
            // The link dropped while COMMIT ran: it may or may not be
            // committed. Never reported as rolled back.
            StreamOutcome::Unknown(_) if matches!(end, session::TxnEnd::Commit) => Err(TxnError::Failed(COMMIT_UNKNOWN.into())),
            StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => Err(TxnError::Failed(e)),
            // A statement that ran first had already ended it.
            _ if r.end_gone => Err(TxnError::Gone),
            _ => Ok(()),
        }
    }

    /// Applies grid edits to `target` in one transaction: `BEGIN` (implicit
    /// on Oracle), the statements of [`sql::edit_statements`] with
    /// parameter-free literals typed by `columns`, then `COMMIT`. An UPDATE
    /// or DELETE must match exactly one row (MySQL may report 0 for an UPDATE
    /// that changed nothing). Any error, or a statement matching another
    /// number of rows, rolls everything back and is returned; nothing is
    /// changed then. Refused while the session has a transaction of its own,
    /// which the COMMIT would otherwise commit too. Every statement is
    /// logged as a user statement.
    pub async fn apply_edits(
        &self,
        target: &sql::TableRef,
        columns: &[Column],
        key_columns: &[usize],
        changes: &[sql::RowChange],
    ) -> Result<AppliedEdits> {
        // In Activity, not in History: the user reviewed edits, not SQL.
        UNRECORDED.scope((), self.apply_edits_in_transaction(target, columns, key_columns, changes)).await
    }

    async fn apply_edits_in_transaction(
        &self,
        target: &sql::TableRef,
        columns: &[Column],
        key_columns: &[usize],
        changes: &[sql::RowChange],
    ) -> Result<AppliedEdits> {
        let engine = self.engine();
        let order = sql::edit_order(changes);
        let mut statements = Vec::with_capacity(changes.len());
        let mut kinds = Vec::with_capacity(changes.len());
        for i in order {
            if let Some(stmt) = sql::edit_statement(engine, target, columns, key_columns, &changes[i]) {
                statements.push(stmt);
                kinds.push(&changes[i]);
            }
        }
        let script = sql::edit_script(engine, &statements);
        if statements.is_empty() {
            return Ok(AppliedEdits { sql: String::new(), statements: 0 });
        }
        // Generated from the user's edits: through the gate (a read-only
        // connection refuses them; the refusal is the error).
        match self.gated_run(gate::Source::Generated, &statements, RunRequest::default()).await {
            Ok(_) => {}
            Err(GateStop::Refused(r)) => return Err(r.into()),
            Err(GateStop::Confirm(c)) => {
                debug_assert!(false, "grid edits asked for a confirmation: {:?}", c.reasons);
                anyhow::bail!("These changes need a confirmation, so they were not applied.");
            }
        }
        if self.in_transaction() {
            anyhow::bail!(
                "A transaction is open on this connection. Commit or roll it back first, so these changes run on their own."
            );
        }
        if engine != Engine::Oracle
            && let Outcome::Error(e) | Outcome::Unknown(e) = self.run_one("BEGIN", 0, Origin::User, gate::Source::Generated).await.outcome
        {
            anyhow::bail!(e);
        }
        for (stmt, change) in statements.iter().zip(kinds) {
            let problem = match self.run_one(stmt, 0, Origin::User, gate::Source::Generated).await.outcome {
                Outcome::Error(e) | Outcome::Unknown(e) => Some(e),
                Outcome::Affected(n) => match change {
                    sql::RowChange::Insert { .. } => None,
                    sql::RowChange::Update { .. } if n == 0 && engine == Engine::MySql => None,
                    _ if n == 1 => None,
                    c if n == 0 => Some(format!(
                        "{} matched no row: it was changed or deleted since it was fetched.",
                        c.verb()
                    )),
                    c => Some(format!("{} matched {n} rows instead of one.", c.verb())),
                },
                Outcome::Rows(_) => None,
            };
            if let Some(problem) = problem {
                self.roll_back_edits().await;
                anyhow::bail!(problem);
            }
        }
        if let Outcome::Error(e) | Outcome::Unknown(e) = self.run_one("COMMIT", 0, Origin::User, gate::Source::Generated).await.outcome {
            self.roll_back_edits().await;
            anyhow::bail!(e);
        }
        Ok(AppliedEdits { sql: script, statements: statements.len() })
    }

    /// Grid edits failed: their transaction rolls back with cause `Failed`.
    /// Best effort: a lost session has rolled back on its own.
    async fn roll_back_edits(&self) {
        match self.snapshot().txn {
            Some(t) => {
                let _ = self.end_txn(t.id, session::TxnEnd::Rollback(RollbackCause::Failed), Origin::User).await;
            }
            // Oracle's first statement failed before opening one: nothing to
            // report, but make sure.
            None => {
                let _ = self.run_one("ROLLBACK", 0, Origin::User, gate::Source::Internal).await;
            }
        }
    }

    /// Asks the server to cancel whatever the session connection is running.
    /// Uses a separate connection, so it can be called while a statement runs.
    pub async fn cancel(&self) -> Result<()> {
        match &*self.backend() {
            Backend::Postgres(b) => b.cancel(&self.tracer).await,
            Backend::MySql(b) => b.cancel(&self.tracer).await,
            Backend::Oracle(b) => b.cancel(&self.tracer).await,
        }
    }

    /// Tables, views and materialized views outside system schemas. Runs on the
    /// metadata connection, so it works while a user statement is running.
    pub async fn list_objects(&self) -> Result<Vec<DbObject>> {
        match &*self.backend() {
            Backend::Postgres(b) => b.list_objects(&self.tracer).await,
            Backend::MySql(b) => b.list_objects(&self.tracer).await,
            Backend::Oracle(b) => b.list_objects(&self.tracer).await,
        }
    }

    /// [`Connection::list_objects`] stamped with the load time.
    pub async fn load_schema(&self) -> Result<SchemaSnapshot> {
        self.list_objects().await.map(SchemaSnapshot::new)
    }

    /// Everything the inspector shows about one table or view (columns,
    /// indexes, constraints, DDL, size), on the metadata connection. `kind`
    /// picks the Oracle `DBMS_METADATA` object type; the others read it.
    pub async fn table_details(&self, schema: &str, name: &str, kind: ObjectKind) -> Result<TableDetails> {
        match &*self.backend() {
            Backend::Postgres(b) => b.table_details(schema, name, &self.tracer).await,
            Backend::MySql(b) => b.table_details(schema, name, &self.tracer).await,
            Backend::Oracle(b) => b.table_details(schema, name, kind, &self.tracer).await,
        }
    }

    /// One part of [`Connection::table_details`], for the inspector tab that
    /// shows it: on Oracle each part is its own dictionary queries (each
    /// ~1 s on a cold remote 19c), so only what is looked at is read. The
    /// other engines read everything at once and return every part. A DDL
    /// that could not be read is `Ok` with `ddl: Err`.
    pub async fn table_details_part(
        &self,
        schema: &str,
        name: &str,
        kind: ObjectKind,
        part: DetailsPart,
    ) -> Result<PartialDetails> {
        let backend = self.backend();
        let Backend::Oracle(b) = &*backend else {
            drop(backend);
            let details = self.table_details(schema, name, kind).await?;
            return Ok(PartialDetails { details, parts: DetailsPart::ALL.to_vec() });
        };
        let mut details = TableDetails::empty(schema, name, kind);
        match part {
            DetailsPart::Columns => {
                (details.columns, details.row_estimate) = b.columns_part(schema, name, &self.tracer).await?;
            }
            DetailsPart::Indexes => {
                (details.indexes, details.size_bytes) = b.indexes_part(schema, name, &self.tracer).await?;
            }
            DetailsPart::Constraints => details.constraints = b.constraints_part(schema, name, &self.tracer).await?,
            DetailsPart::Ddl => details.ddl = b.ddl(schema, name, kind, &self.tracer).await.map_err(|e| format!("{e:#}")),
        }
        Ok(PartialDetails { details, parts: vec![part] })
    }

    pub async fn list_columns(&self, schema: &str, table: &str) -> Result<Vec<ColumnInfo>> {
        match &*self.backend() {
            Backend::Postgres(b) => b.list_columns(schema, table, &self.tracer).await,
            Backend::MySql(b) => b.list_columns(schema, table, &self.tracer).await,
            Backend::Oracle(b) => b.list_columns(schema, table, &self.tracer).await,
        }
    }

    /// Closes the metadata connections (and the Oracle session); the session
    /// connection of PostgreSQL / MySQL closes when the last `Arc` is dropped.
    pub async fn close(&self) {
        let started = Instant::now();
        // An open transaction is rolled back first, on every engine, so
        // nothing depends on what the server does at logoff.
        if self.session.usable()
            && let Some(t) = self.snapshot().txn
        {
            let _ = self.send_end(t.id, session::TxnEnd::Rollback(RollbackCause::SessionLost), Origin::Internal).await;
        }
        match &*self.backend() {
            Backend::Postgres(b) => b.close().await,
            Backend::MySql(b) => b.close().await,
            Backend::Oracle(b) => b.close().await,
        }
        self.session.stop_upkeep();
        self.tunnel.lock().take();
        self.session.apply(session::Input::Close);
        self.tracer.record(Origin::Internal, "-- disconnect", started, Ok("closed".into()));
    }

    /// A ready-to-run preview query for a table, in this engine's dialect.
    pub fn preview_sql(&self, obj: &DbObject, limit: usize) -> String {
        preview_sql(self.engine(), obj, limit)
    }
}

/// Opens the session and metadata side of `profile` at `ep`, logging `label`.
pub(crate) async fn open_backend_at(
    profile: &ConnectionProfile,
    ep: &connect::Endpoint,
    tracer: &Tracer,
    label: &str,
) -> Result<(Backend, ServerInfo)> {
    let started = Instant::now();
    let opened = match profile.engine {
        Engine::Postgres => postgres::PgBackend::connect(profile, ep, tracer).await.map(|(b, i)| (Backend::Postgres(b), i)),
        Engine::MySql => mysql::MyBackend::connect(profile, ep, tracer).await.map(|(b, i)| (Backend::MySql(b), i)),
        Engine::Oracle => oracle::OraBackend::connect(profile, ep, tracer).await.map(|(b, i)| (Backend::Oracle(b), i)),
    };
    match &opened {
        Ok((_, info)) => tracer.record(Origin::Internal, label, started, Ok(format!("connected · {}", info.version))),
        Err(e) => tracer.record(Origin::Internal, label, started, Err(format!("{e:#}"))),
    }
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
/// session SQL passes the gate first ([`gate::Source::Setup`]): one that
/// would turn read-only off or autocommit on fails the connect, and so does
/// the first statement the server refuses.
pub(crate) async fn run_setup(backend: &Backend, p: &ConnectionProfile, info: &ServerInfo, tracer: &Tracer) -> Result<(), SetupError> {
    let mariadb = info.version.starts_with("MariaDB");
    let own = safety::session_sql(p);
    let state = gate::GateState { epoch: Epoch::FIRST, txn: None };
    if let gate::Verdict::Refuse(r) =
        gate::evaluate(gate::Mode::of(p), p.engine, gate::prefs(), state, gate::Source::Setup, &own, &p.display_name())
    {
        tracer.record(Origin::Internal, &r.statement, Instant::now(), Err(r.message.clone()));
        return Err(SetupError { hint: r.message, message: r.statement });
    }
    for stmt in safety::setup_statements(p, mariadb) {
        let started = Instant::now();
        let mut sink = stream::Sink::collect(0);
        let status = match setup_execute(backend, &stmt, &mut sink).await {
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
        let read = match setup_execute(backend, check.sql, &mut sink).await {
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
    Ok(())
}

/// One setup statement on a fresh backend (setup runs before any session).
async fn setup_execute(backend: &Backend, stmt: &str, sink: &mut stream::Sink<'_>) -> Result<Exec> {
    match backend {
        Backend::Postgres(b) => b.execute(stmt, sink, false).await,
        Backend::MySql(b) => b.execute(stmt, sink).await,
        Backend::Oracle(b) => b.execute(stmt, sink).await,
    }
}

pub(crate) async fn close_backend(backend: &Backend) {
    match backend {
        Backend::Postgres(b) => b.close().await,
        Backend::MySql(b) => b.close().await,
        Backend::Oracle(b) => b.close().await,
    }
}

async fn cancel_backend(backend: &Backend, tracer: &Tracer) -> Result<()> {
    match backend {
        Backend::Postgres(b) => b.cancel(tracer).await,
        Backend::MySql(b) => b.cancel(tracer).await,
        Backend::Oracle(b) => b.cancel(tracer).await,
    }
}

/// Session upkeep, transactions, keep-alive and the pick-database step.
impl Connection {
    /// The session's link for the status dot. Reads [`Connection::snapshot`].
    pub fn status(&self) -> SessionStatus {
        self.snapshot().link
    }

    /// Round-trip time of the last keep-alive ping (or of reaching the host
    /// when connecting), for "Connected · 12 ms". Reads [`Connection::snapshot`].
    pub fn latency(&self) -> Option<Duration> {
        self.snapshot().latency
    }

    /// The server certificate seen while connecting, when TLS was used.
    pub fn server_certificate(&self) -> Option<CertInfo> {
        self.cert.read().clone()
    }

    /// The profile as connected: a TNS alias resolved to host, port and service.
    pub fn resolved_profile(&self) -> ConnectionProfile {
        self.resolved.read().clone()
    }

    /// Pings the session now (waiting for a running statement), reporting
    /// liveness and latency to the session. Never reconnects.
    pub async fn ping(&self) -> Option<Duration> {
        let started = Instant::now();
        let (epoch, backend) = self.session.current(|| self.backend());
        let alive = tokio::time::timeout(Duration::from_secs(10), Self::backend_ping(&backend)).await.unwrap_or(false);
        let rtt = alive.then(|| started.elapsed());
        self.session.apply(session::Input::Ping { alive, rtt, epoch });
        rtt
    }

    /// The session was lost before a statement was sent: reconnect once
    /// (published as `Reconnected` / `ReconnectFailed`) and say so. Returns
    /// the statement's error message.
    async fn recover(&self) -> String {
        let name = self.profile.display_name();
        match Box::pin(self.replace_session(|_, _| {}, true)).await {
            Ok(()) => format!("Reconnected to {name}. Your last statement did not run; run it again."),
            Err(e) => format!("{SESSION_LOST}\nReconnecting failed: {e}"),
        }
    }

    /// Time left before the open transaction rolls back by itself; `None`
    /// without a transaction or with auto-rollback off. Reads
    /// [`Connection::snapshot`].
    pub fn auto_rollback_in(&self) -> Option<Duration> {
        self.snapshot().txn?.remaining(self.session.now())
    }

    /// Databases on the server, for the "pick database" step. Runs on the
    /// metadata connection. MySQL: its databases (schemas); Oracle: the
    /// current container.
    pub async fn list_databases(&self) -> Result<Vec<DatabaseInfo>> {
        let current = self.server_info().current_database;
        let backend = self.backend();
        let rows = match &*backend {
            Backend::Postgres(b) => {
                b.meta_query(
                    "SELECT datname, CASE WHEN has_database_privilege(oid, 'CONNECT') THEN pg_database_size(oid)::text END
FROM pg_database WHERE NOT datistemplate AND datallowconn ORDER BY 1",
                    &self.tracer,
                )
                .await?
            }
            Backend::MySql(b) => {
                b.meta_query(
                    "SELECT s.SCHEMA_NAME, CAST(SUM(t.DATA_LENGTH + t.INDEX_LENGTH) AS CHAR)
FROM information_schema.SCHEMATA s LEFT JOIN information_schema.TABLES t ON t.TABLE_SCHEMA = s.SCHEMA_NAME
WHERE s.SCHEMA_NAME NOT IN ('information_schema', 'performance_schema', 'mysql', 'sys')
GROUP BY s.SCHEMA_NAME ORDER BY 1",
                    &self.tracer,
                )
                .await?
            }
            Backend::Oracle(_) => vec![vec![Some(current.clone()), None]],
        };
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let name = r.first().cloned().flatten()?;
                Some(DatabaseInfo {
                    current: name == current,
                    size_bytes: r.get(1).cloned().flatten().and_then(|s| s.parse::<f64>().ok()).map(|f| f as i64),
                    name,
                })
            })
            .collect())
    }

    /// Schemas of database `db` with their table and view counts, for the
    /// "pick schema" step. PostgreSQL reads another database through a
    /// short-lived connection to it; MySQL's schema is the database itself;
    /// Oracle lists the users that own objects (not Oracle-maintained ones).
    pub async fn list_schemas(&self, db: &str) -> Result<Vec<SchemaInfo>> {
        let current_schema = self.current_schema();
        let backend = self.backend();
        let pg_sql = "SELECT n.nspname,
       count(*) FILTER (WHERE c.relkind IN ('r', 'p', 'f'))::text,
       count(*) FILTER (WHERE c.relkind IN ('v', 'm'))::text
FROM pg_namespace n LEFT JOIN pg_class c ON c.relnamespace = n.oid
WHERE n.nspname NOT IN ('pg_catalog', 'information_schema')
  AND n.nspname NOT LIKE 'pg_toast%' AND n.nspname NOT LIKE 'pg_temp%'
GROUP BY 1 ORDER BY 1";
        let rows = match &*backend {
            Backend::Postgres(b) if db.is_empty() || db == self.server_info().current_database => {
                b.meta_query(pg_sql, &self.tracer).await?
            }
            Backend::Postgres(_) => {
                use sqlx::{ConnectOptions as _, Row as _};
                let mut p = self.resolved_profile();
                p.database = db.to_string();
                let tunnel_dial = self.tunnel.lock().as_ref().map(|t| t.local);
                let ep = connect::Endpoint { host: p.host.clone(), port: p.port, dial: tunnel_dial };
                let started = Instant::now();
                let mut c = postgres::PgBackend::options(&p, &ep)
                    .connect()
                    .await
                    .map_err(|e| anyhow::anyhow!(postgres::describe_error(&e)))?;
                let result = sqlx::raw_sql(pg_sql).fetch_all(&mut c).await;
                let _ = sqlx::Connection::close(c).await;
                let rows = result.map_err(|e| anyhow::anyhow!(postgres::describe_error(&e)))?;
                self.tracer.record(Origin::Internal, &format!("-- in {db}\n{pg_sql}"), started, Ok(format!("{} rows", rows.len())));
                rows.iter()
                    .map(|r| (0..3).map(|i| r.try_get_unchecked::<Option<&str>, _>(i).ok().flatten().map(str::to_string)).collect())
                    .collect()
            }
            Backend::MySql(b) => {
                let sql = format!(
                    "SELECT {lit}, CAST(COALESCE(SUM(TABLE_TYPE = 'BASE TABLE'), 0) AS CHAR), CAST(COALESCE(SUM(TABLE_TYPE = 'VIEW'), 0) AS CHAR)
FROM information_schema.TABLES WHERE TABLE_SCHEMA = {lit}",
                    lit = sql::quote_literal(db, Engine::MySql)
                );
                b.meta_query(&sql, &self.tracer).await?
            }
            Backend::Oracle(b) => {
                b.meta_query(
                    "SELECT u.username,
       (SELECT COUNT(*) FROM all_tables t WHERE t.owner = u.username),
       (SELECT COUNT(*) FROM all_views v WHERE v.owner = u.username)
FROM all_users u WHERE u.oracle_maintained = 'N' ORDER BY 1",
                    &self.tracer,
                )
                .await?
            }
        };
        let num = |v: Option<&Option<String>>| v.cloned().flatten().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0);
        Ok(rows
            .into_iter()
            .filter_map(|r| {
                let name = r.first().cloned().flatten()?;
                Some(SchemaInfo {
                    current: current_schema.as_deref() == Some(name.as_str()),
                    tables: num(r.get(1)),
                    views: num(r.get(2)),
                    name,
                })
            })
            .collect())
    }
}

/// A ready-to-run preview query for a table, in `engine`'s dialect.
pub fn preview_sql(engine: Engine, obj: &DbObject, limit: usize) -> String {
    let q = |s: &str| sql::quote_ident(s, engine);
    let name = format!("{}.{}", q(&obj.schema), q(&obj.name));
    match engine {
        Engine::Oracle => format!("SELECT *\nFROM {name}\nFETCH FIRST {limit} ROWS ONLY"),
        _ => format!("SELECT *\nFROM {name}\nLIMIT {limit}"),
    }
}

/// Why a gated run stopped before anything was sent.
enum GateStop {
    Confirm(Confirmation),
    Refused(Refusal),
}

impl GateStop {
    fn into_gated<T>(self) -> Gated<T> {
        match self {
            GateStop::Confirm(c) => Gated::NeedsConfirmation(c),
            GateStop::Refused(r) => Gated::Refused(r),
        }
    }
}

/// What `exec` did with one statement.
struct Executed {
    outcome: StreamOutcome,
    elapsed: Duration,
    kind: Option<ErrorKind>,
    /// An end (`Purpose::End`) that found its transaction already ended.
    end_gone: bool,
    note: Option<String>,
    /// The statement reached the server.
    sent: bool,
}

/// What became of `stmt`, running when the link dropped: undone with the
/// open transaction it ran in, unless it was the statement committing it
/// (or ran in autocommit), whose outcome is unknown.
fn in_flight_of(stmt: &str, step: session::TxnStep, purpose: session::Purpose, txn: Option<TxnId>) -> InFlight {
    use session::{Purpose, TxnEnd, TxnStep};
    let statement = stmt.trim().to_string();
    let commits = matches!(step, TxnStep::Commits | TxnStep::CommitsAndOpens)
        || matches!(purpose, Purpose::End { end: TxnEnd::Commit, .. });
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
        }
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
        let all = log.snapshot();
        assert!(all.windows(2).all(|w| w[0].seq < w[1].seq));
        assert_eq!(all.last().unwrap().seq, log.last_seq());
    }
}
