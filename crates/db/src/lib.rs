//! Database layer: one enum-dispatched backend per engine, a shared result model,
//! and the activity log that records every statement Jnana sends to a server.

pub mod connect;
pub mod discover;
pub mod fmt;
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
pub mod ssh;
mod url;

pub use history::{History, HistoryEntry};
pub use inspect::{ConstraintInfo, ConstraintKind, DetailsPart, IndexInfo, PartialDetails, TableDetails};
pub use plan::{Plan, PlanNode};
pub use profile::{
    ConnectionProfile, DEFAULT_AUTO_ROLLBACK, DEFAULT_KEEP_ALIVE, EngineSettings, Environment, MySqlSettings,
    OracleConnectAs, OracleConnectBy, OracleSettings, PasswordSource, PgSettings, SshAuth, SshHop, SshTunnel, TabColor,
    TlsMode,
};
pub use store::{
    ColumnPins, FavoriteTable, FavoriteTables, PasswordStorage, Preferences, RecentHost, RecentHosts, SidebarGroup,
    SidebarPrefs, SidebarSort, Store, ThemeMode,
};
pub use connect::{ConnectError, ConnectErrorKind, DatabaseInfo, Fix, SchemaInfo, Stage, StageState};
pub use safety::StatementClass;
pub use ssh::{HopResult, test_tunnel, test_tunnel_to};
pub use tls::CertInfo;
pub use stream::{CHUNK_ROWS, FIRST_CHUNK_ROWS, StreamEvent, StreamOutcome, StreamSummary};

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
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
}

tokio::task_local! {
    /// Set while running statements Jnana generated for the user (the table
    /// query bar, paging, grid edits): they reach Activity but not History.
    static UNRECORDED: ();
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
}

const SESSION_LOST: &str = "The connection to the server was lost. Reconnect to continue; the statement was not retried.";

/// Classification of a failed statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// The server rejected or aborted the statement; the session is fine.
    Server,
    /// The session connection is gone (dropped, killed, network). The
    /// statement may or may not have run; Jnana never retries it. Offer
    /// [`Connection::reconnect`] and let the user run it again.
    SessionLost,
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

    /// Appends `entry`, overwriting its `seq` with the next sequence number.
    pub fn push(&self, mut entry: ActivityEntry) {
        let mut log = self.0.lock();
        if log.entries.len() >= Self::CAP {
            log.entries.drain(..Self::CAP / 10);
        }
        log.last_seq += 1;
        entry.seq = log.last_seq;
        log.entries.push_back(entry);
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
        self.log.push(ActivityEntry {
            at: chrono::Local::now(),
            connection: self.connection.clone(),
            connection_id: self.connection_id,
            seq: 0,
            origin,
            sql: sql.trim().to_string(),
            elapsed: started.elapsed(),
            status,
        });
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
    in_txn: AtomicBool,
    alive: AtomicBool,
    history: Mutex<Option<Arc<History>>>,
    /// The session's current schema and (PostgreSQL) search_path, as last read.
    session_schema: parking_lot::RwLock<SessionSchema>,
    /// The profile as last connected, its TNS alias resolved.
    resolved: parking_lot::RwLock<ConnectionProfile>,
    /// Kept open while the connection lives (dropped on close / replaced on reconnect).
    tunnel: Mutex<Option<ssh::Tunnel>>,
    cert: parking_lot::RwLock<Option<CertInfo>>,
    latency: Mutex<Option<Duration>>,
    status: std::sync::atomic::AtomicU8,
    /// Bumped on every change the UI shows (status, transaction, notices).
    revision: tokio::sync::watch::Sender<u64>,
    notices: Mutex<Vec<SessionNotice>>,
    txn: Mutex<TxnState>,
    /// A statement is running on the session (keep-alive and auto-rollback wait).
    busy: AtomicBool,
    last_used: Mutex<Instant>,
    reconnecting: tokio::sync::Mutex<()>,
    upkeep: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

/// The session's state, for the status dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    Connected,
    /// Reconnecting after the session was found lost.
    Reconnecting,
    /// Found dead (by keep-alive or a failed statement); the next use reconnects.
    Lost,
    Closed,
}

/// Something the UI should tell the user once (see [`Connection::take_notices`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionNotice {
    /// The session was lost and Jnana reconnected. `statement`: the one that
    /// was not run (or did not finish) and is not retried; run it again.
    /// `transaction_lost`: a transaction was open and is gone (rolled back).
    Reconnected { statement: Option<String>, transaction_lost: bool },
    /// Reconnecting failed; the session stays lost.
    ReconnectFailed { message: String },
    /// The open transaction rolled back after [`ConnectionProfile::auto_rollback`].
    AutoRolledBack { statements: usize, rows_changed: u64 },
}

/// The open transaction's writes, waiting for Commit or Roll back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCommit {
    /// Statements that changed data since the transaction began.
    pub statements: usize,
    /// Rows they reported changed.
    pub rows_changed: u64,
    /// The SQL of those statements, in order.
    pub sql: Vec<String>,
    /// Since the transaction began.
    pub open_for: Duration,
    /// When it rolls back by itself, if nothing runs before.
    pub auto_rollback_in: Option<Duration>,
}

#[derive(Debug, Default)]
struct TxnState {
    began: Option<Instant>,
    last_activity: Option<Instant>,
    writes: Vec<String>,
    rows_changed: u64,
}

const STATUS_CONNECTED: u8 = 0;
const STATUS_RECONNECTING: u8 = 1;
const STATUS_LOST: u8 = 2;
const STATUS_CLOSED: u8 = 3;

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
        let tracer = Tracer { log, connection: profile.display_name(), connection_id: Some(profile.id) };
        let label = format!("-- connect {} {}", profile.engine.label(), profile.target());
        let est = connect::establish(&profile, &tracer, &label, &progress).await?;
        let conn = Self {
            profile,
            current_info: parking_lot::RwLock::new(est.info.clone()),
            info: est.info,
            tracer,
            backend: parking_lot::RwLock::new(Arc::new(est.backend)),
            in_txn: AtomicBool::new(false),
            alive: AtomicBool::new(true),
            history: Mutex::new(None),
            session_schema: Default::default(),
            resolved: parking_lot::RwLock::new(est.resolved),
            tunnel: Mutex::new(est.tunnel),
            cert: parking_lot::RwLock::new(est.cert),
            latency: Mutex::new(Some(est.reach)),
            status: std::sync::atomic::AtomicU8::new(STATUS_CONNECTED),
            revision: tokio::sync::watch::Sender::new(0),
            notices: Mutex::new(Vec::new()),
            txn: Mutex::new(TxnState::default()),
            busy: AtomicBool::new(false),
            last_used: Mutex::new(Instant::now()),
            reconnecting: tokio::sync::Mutex::new(()),
            upkeep: Mutex::new(None),
        };
        // Best effort: a server that refuses the read leaves it unknown.
        let _ = conn.refresh_current_schema().await;
        let conn = Arc::new(conn);
        conn.start_upkeep();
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
        let result = self.run_one(&stmt, 0, Origin::Internal).await;
        let _ = self.refresh_current_schema().await;
        match result.outcome {
            Outcome::Error(e) => Err(anyhow::anyhow!(e)),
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
        if !self.is_alive() {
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
        let _one_at_a_time = self.reconnecting.lock().await;
        self.set_status(STATUS_RECONNECTING);
        let label = format!("-- reconnect {} {}", self.engine().label(), self.profile.target());
        let est = match connect::establish(&self.profile, &self.tracer, &label, &progress).await {
            Ok(est) => est,
            Err(e) => {
                self.set_status(if self.is_alive() { STATUS_CONNECTED } else { STATUS_LOST });
                return Err(e);
            }
        };
        let old = std::mem::replace(&mut *self.backend.write(), Arc::new(est.backend));
        let old_tunnel = std::mem::replace(&mut *self.tunnel.lock(), est.tunnel);
        *self.current_info.write() = est.info;
        *self.resolved.write() = est.resolved;
        *self.cert.write() = est.cert;
        *self.latency.lock() = Some(est.reach);
        self.in_txn.store(false, Ordering::Relaxed);
        *self.txn.lock() = TxnState::default();
        self.alive.store(true, Ordering::Relaxed);
        self.set_status(STATUS_CONNECTED);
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

    /// Whether the session has an open transaction, as far as Jnana can tell
    /// from the statements it ran (see [`sql::txn_effect`]).
    pub fn in_transaction(&self) -> bool {
        self.in_txn.load(Ordering::Relaxed)
    }

    /// Records every user statement run on this connection (`run_script`,
    /// `run_statement_at`, `run_streaming`, `commit`, `rollback`) in `history`.
    pub fn set_history(&self, history: Option<Arc<History>>) {
        *self.history.lock() = history;
    }

    /// False once the session connection was found dead (checked with a ping
    /// after every failed statement, and by [`Connection::check_alive`]). A dead
    /// connection should be closed and reopened.
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// Pings the session connection and updates [`Connection::is_alive`].
    /// Waits for a running statement to finish first.
    pub async fn check_alive(&self) -> bool {
        let alive = match &*self.backend() {
            Backend::Postgres(b) => b.ping().await,
            Backend::MySql(b) => b.ping().await,
            Backend::Oracle(b) => b.ping().await,
        };
        self.alive.store(alive, Ordering::Relaxed);
        alive
    }

    /// Runs one statement on the session connection, feeding rows to `sink`,
    /// updates transaction state and liveness, and logs it with `origin`.
    async fn exec(
        &self,
        stmt: &str,
        sink: &mut stream::Sink<'_>,
        origin: Origin,
    ) -> (StreamOutcome, Duration, Option<ErrorKind>) {
        let started = Instant::now();
        let in_txn = self.in_transaction();
        let class = safety::classify(stmt, self.engine());
        *self.last_used.lock() = Instant::now();
        let (outcome, kind) = if origin == Origin::User && self.profile.read_only && class.writes() {
            // Refused before anything is sent.
            (StreamOutcome::Error(safety::read_only_message(&self.profile.display_name())), Some(ErrorKind::Server))
        } else if !self.is_alive() {
            // Lost earlier (keep-alive or a failed statement): reconnect once
            // now, but never run the statement on the new session by itself.
            let msg = self.recover(Some(stmt), "").await;
            (StreamOutcome::Error(msg), Some(ErrorKind::SessionLost))
        } else {
            self.busy.store(true, Ordering::SeqCst);
            let backend = self.backend();
            // Oracle has no session statement timeout: cancel from here.
            let watchdog = match (self.engine(), self.profile.statement_timeout) {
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
                Backend::Postgres(b) => b.execute(stmt, sink, in_txn).await,
                Backend::MySql(b) => b.execute(stmt, sink).await,
                Backend::Oracle(b) => b.execute(stmt, sink).await,
            };
            if let Some(w) = watchdog {
                w.abort();
            }
            self.busy.store(false, Ordering::SeqCst);
            sink.flush().await;
            let outcome = match exec {
                Ok(Exec::Rows) => StreamOutcome::Rows { count: sink.row_count(), truncated: sink.truncated() },
                Ok(Exec::Affected(n)) => StreamOutcome::Affected(n),
                Ok(Exec::Error(e)) => StreamOutcome::Error(e),
                Err(e) => StreamOutcome::Error(format!("{e:#}")),
            };
            let lost = matches!(outcome, StreamOutcome::Error(_)) && !self.check_alive().await;
            match outcome {
                StreamOutcome::Error(e) if lost => {
                    let msg = self.recover(Some(stmt), &e).await;
                    (StreamOutcome::Error(msg), Some(ErrorKind::SessionLost))
                }
                StreamOutcome::Error(e) => (StreamOutcome::Error(e), Some(ErrorKind::Server)),
                ok => (ok, None),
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
        };
        if status.is_ok() {
            self.track_transaction(stmt, class, &outcome);
        }
        let schema_may_have_changed =
            origin == Origin::User && status.is_ok() && sql::may_change_session_schema(stmt, self.engine());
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
        (outcome, elapsed, kind)
    }

    /// Runs one statement, collecting its rows.
    async fn run_one(&self, stmt: &str, row_limit: usize, origin: Origin) -> StatementResult {
        let mut sink = stream::Sink::collect(row_limit);
        let (outcome, elapsed, error_kind) = self.exec(stmt, &mut sink, origin).await;
        let outcome = match outcome {
            StreamOutcome::Rows { .. } => Outcome::Rows(sink.into_result_set()),
            StreamOutcome::Affected(n) => Outcome::Affected(n),
            StreamOutcome::Error(e) => Outcome::Error(e),
        };
        StatementResult { sql: stmt.to_string(), outcome, elapsed, error_kind }
    }

    /// Runs a script like [`Connection::run_script`], but delivers results as
    /// they arrive: for each statement `Started`, then `Columns` and `Rows`
    /// chunks (the first [`FIRST_CHUNK_ROWS`] rows as soon as they are fetched,
    /// then [`CHUNK_ROWS`] at a time, or whatever arrived within 100 ms), then
    /// `Done`. Stops at the first error. If the receiver is dropped the
    /// current fetch stops early, like hitting the row limit.
    pub async fn run_streaming(&self, script: &str, row_limit: usize, tx: tokio::sync::mpsc::Sender<StreamEvent>) {
        let statements = sql::split_statements(script, self.engine());
        self.begin_if_confirming(&statements).await;
        for (i, stmt) in statements.into_iter().enumerate() {
            if tx.send(StreamEvent::Started { stmt: i, sql: stmt.clone() }).await.is_err() {
                return;
            }
            let mut sink = stream::Sink::stream(row_limit, &tx, i);
            let (outcome, elapsed, error_kind) = self.exec(&stmt, &mut sink, Origin::User).await;
            let failed = matches!(outcome, StreamOutcome::Error(_));
            let summary =
                StreamSummary { sql: stmt, outcome, elapsed, first_rows_after: sink.first_rows_after(), error_kind };
            if tx.send(StreamEvent::Done { stmt: i, summary }).await.is_err() || failed {
                return;
            }
        }
    }

    /// [`Connection::run_streaming`] for statements Jnana wrote for the user
    /// (a table query's filters, sort and limit): in Activity, not in History.
    pub async fn run_streaming_unrecorded(&self, script: &str, row_limit: usize, tx: tokio::sync::mpsc::Sender<StreamEvent>) {
        UNRECORDED.scope((), self.run_streaming(script, row_limit, tx)).await
    }

    /// [`Connection::run_script`] kept out of History (paging a table query).
    pub async fn run_script_unrecorded(&self, script: &str, row_limit: usize) -> Vec<StatementResult> {
        UNRECORDED.scope((), self.run_script(script, row_limit)).await
    }

    /// Runs a script statement by statement on the session connection. Stops at
    /// the first error, like psql with ON_ERROR_STOP.
    pub async fn run_script(&self, script: &str, row_limit: usize) -> Vec<StatementResult> {
        let statements = sql::split_statements(script, self.engine());
        self.begin_if_confirming(&statements).await;
        let mut results = Vec::with_capacity(statements.len());
        for stmt in statements {
            let r = self.run_one(&stmt, row_limit, Origin::User).await;
            let failed = matches!(r.outcome, Outcome::Error(_));
            results.push(r);
            if failed {
                break;
            }
        }
        results
    }

    /// Runs the statement of `src` under byte offset `cursor` (see
    /// [`sql::statement_at`]). Returns its byte range in `src`, for highlighting,
    /// with the result; `None` when `src` holds no statement.
    pub async fn run_statement_at(&self, src: &str, cursor: usize, row_limit: usize) -> Option<(Range<usize>, StatementResult)> {
        let range = sql::statement_at(src, cursor, self.engine())?;
        let stmt = src[range.clone()].trim().to_string();
        self.begin_if_confirming(std::slice::from_ref(&stmt)).await;
        let result = self.run_one(&stmt, row_limit, Origin::User).await;
        Some((range, result))
    }

    /// The server's plan for one statement, logged as Internal activity.
    ///
    /// - PostgreSQL: `EXPLAIN (FORMAT JSON[, ANALYZE, BUFFERS])` on the session.
    /// - MariaDB: `EXPLAIN FORMAT=JSON` / `ANALYZE FORMAT=JSON`; MySQL:
    ///   `EXPLAIN FORMAT=JSON` / `EXPLAIN ANALYZE` (8.0.18+), on the session.
    /// - Oracle: `EXPLAIN PLAN` + `PLAN_TABLE` / `DBMS_XPLAN.DISPLAY` on the
    ///   metadata session; `analyze` is refused.
    ///
    /// `analyze` executes the statement, so it is refused for statements that
    /// may change data unless an explicit transaction is open (which the
    /// caller can roll back).
    pub async fn explain(&self, sql_text: &str, analyze: bool) -> Result<Plan> {
        let mut stmts = sql::split_statements(sql_text, self.engine());
        if stmts.len() != 1 {
            anyhow::bail!("Explain needs exactly one statement, got {}.", stmts.len());
        }
        let stmt = stmts.remove(0);
        if analyze && !plan::is_read_only(&stmt, self.engine()) && !self.in_transaction() {
            anyhow::bail!(
                "EXPLAIN ANALYZE runs the statement, and this one may change data. Run BEGIN first \
                 (and ROLLBACK afterwards) to analyze it inside a transaction."
            );
        }
        let explain_sql = match (self.engine(), analyze) {
            (Engine::Oracle, true) => anyhow::bail!(
                "EXPLAIN ANALYZE is not available for Oracle: measured plans need V$SQL_PLAN_STATISTICS_ALL \
                 access. The estimated plan works without it."
            ),
            (Engine::Oracle, false) => {
                return match &*self.backend() {
                    Backend::Oracle(b) => b.explain(&stmt, &self.tracer).await,
                    _ => unreachable!(),
                };
            }
            (Engine::Postgres, false) => format!("EXPLAIN (FORMAT JSON) {stmt}"),
            (Engine::Postgres, true) => format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {stmt}"),
            (Engine::MySql, false) => format!("EXPLAIN FORMAT=JSON {stmt}"),
            (Engine::MySql, true) if self.is_mariadb() => format!("ANALYZE FORMAT=JSON {stmt}"),
            (Engine::MySql, true) => format!("EXPLAIN ANALYZE {stmt}"),
        };
        let r = self.run_one(&explain_sql, 10_000, Origin::Internal).await;
        let raw = match r.outcome {
            Outcome::Rows(rs) => (0..rs.row_count()).filter_map(|i| rs.cell(i, 0)).collect::<Vec<_>>().join("\n"),
            Outcome::Affected(_) => anyhow::bail!("The server returned no plan."),
            Outcome::Error(e) => anyhow::bail!(e),
        };
        match (self.engine(), analyze) {
            (Engine::Postgres, _) => plan::parse_postgres(&raw, analyze),
            (Engine::MySql, true) if !self.is_mariadb() => plan::parse_mysql_tree(&raw),
            _ => plan::parse_mysql_json(&raw, analyze),
        }
    }

    fn is_mariadb(&self) -> bool {
        self.info.version.starts_with("MariaDB")
    }

    /// Commits the session's transaction (`COMMIT`, logged as a user statement).
    pub async fn commit(&self) -> Result<()> {
        self.end_transaction("COMMIT").await
    }

    /// Rolls back the session's transaction (`ROLLBACK`, logged as a user statement).
    pub async fn rollback(&self) -> Result<()> {
        self.end_transaction("ROLLBACK").await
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
        if self.in_transaction() {
            anyhow::bail!(
                "A transaction is open on this connection. Commit or roll it back first, so these changes run on their own."
            );
        }
        if engine != Engine::Oracle
            && let Outcome::Error(e) = self.run_one("BEGIN", 0, Origin::User).await.outcome
        {
            anyhow::bail!(e);
        }
        for (stmt, change) in statements.iter().zip(kinds) {
            let problem = match self.run_one(stmt, 0, Origin::User).await.outcome {
                Outcome::Error(e) => Some(e),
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
                // Best effort: a lost session has rolled back on its own.
                let _ = self.run_one("ROLLBACK", 0, Origin::User).await;
                self.in_txn.store(false, Ordering::Relaxed);
                anyhow::bail!(problem);
            }
        }
        if let Outcome::Error(e) = self.run_one("COMMIT", 0, Origin::User).await.outcome {
            let _ = self.run_one("ROLLBACK", 0, Origin::User).await;
            self.in_txn.store(false, Ordering::Relaxed);
            anyhow::bail!(e);
        }
        Ok(AppliedEdits { sql: script, statements: statements.len() })
    }

    async fn end_transaction(&self, stmt: &str) -> Result<()> {
        match self.run_one(stmt, 0, Origin::User).await.outcome {
            Outcome::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Ok(()),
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
        match &*self.backend() {
            Backend::Postgres(b) => b.close().await,
            Backend::MySql(b) => b.close().await,
            Backend::Oracle(b) => b.close().await,
        }
        self.in_txn.store(false, Ordering::Relaxed);
        *self.txn.lock() = TxnState::default();
        if let Some(task) = self.upkeep.lock().take() {
            task.abort();
        }
        self.tunnel.lock().take();
        self.set_status(STATUS_CLOSED);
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

/// Runs the session setup of `p` (see [`safety::setup_statements`]) on a
/// fresh backend, logged as Internal activity. The first refusal is the error.
pub(crate) async fn run_setup(backend: &Backend, p: &ConnectionProfile, info: &ServerInfo, tracer: &Tracer) -> Result<(), String> {
    let mariadb = info.version.starts_with("MariaDB");
    for stmt in safety::setup_statements(p, mariadb) {
        let started = Instant::now();
        let mut sink = stream::Sink::collect(0);
        let r = match backend {
            Backend::Postgres(b) => b.execute(&stmt, &mut sink, false).await,
            Backend::MySql(b) => b.execute(&stmt, &mut sink).await,
            Backend::Oracle(b) => b.execute(&stmt, &mut sink).await,
        };
        let status = match r {
            Ok(Exec::Error(e)) => Err(e),
            Err(e) => Err(format!("{e:#}")),
            Ok(_) => Ok("set".to_string()),
        };
        tracer.record(Origin::Internal, &stmt, started, status.clone());
        if let Err(e) = status {
            return Err(format!("{stmt}\n{e}"));
        }
    }
    Ok(())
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
    fn set_status(&self, status: u8) {
        self.status.store(status, Ordering::SeqCst);
        self.bump();
    }

    fn bump(&self) {
        self.revision.send_modify(|r| *r += 1);
    }

    /// The session's state for the status dot.
    pub fn status(&self) -> SessionStatus {
        match self.status.load(Ordering::SeqCst) {
            STATUS_CONNECTED if !self.is_alive() => SessionStatus::Lost,
            STATUS_CONNECTED => SessionStatus::Connected,
            STATUS_RECONNECTING => SessionStatus::Reconnecting,
            STATUS_LOST => SessionStatus::Lost,
            _ => SessionStatus::Closed,
        }
    }

    /// Changes whenever the status, the transaction, the latency or the
    /// notices change: await `changed()` on it (on [`runtime`]) and re-read.
    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.revision.subscribe()
    }

    /// Notices not yet shown; each is returned once.
    pub fn take_notices(&self) -> Vec<SessionNotice> {
        std::mem::take(&mut *self.notices.lock())
    }

    fn notice(&self, n: SessionNotice) {
        self.notices.lock().push(n);
        self.bump();
    }

    /// Round-trip time of the last keep-alive ping (or of reaching the host
    /// when connecting), for "Connected · 12 ms".
    pub fn latency(&self) -> Option<Duration> {
        *self.latency.lock()
    }

    /// The server certificate seen while connecting, when TLS was used.
    pub fn server_certificate(&self) -> Option<CertInfo> {
        self.cert.read().clone()
    }

    /// The profile as connected: a TNS alias resolved to host, port and service.
    pub fn resolved_profile(&self) -> ConnectionProfile {
        self.resolved.read().clone()
    }

    /// Pings the session now (waiting for a running statement), updating
    /// liveness, status and latency. Never reconnects.
    pub async fn ping(&self) -> Option<Duration> {
        let started = Instant::now();
        let alive = tokio::time::timeout(Duration::from_secs(10), self.check_alive()).await.unwrap_or(false);
        if alive {
            let rtt = started.elapsed();
            *self.latency.lock() = Some(rtt);
            self.bump();
            Some(rtt)
        } else {
            self.alive.store(false, Ordering::Relaxed);
            self.mark_lost();
            None
        }
    }

    fn mark_lost(&self) {
        if self.status.load(Ordering::SeqCst) == STATUS_CONNECTED {
            self.set_status(STATUS_LOST);
        }
    }

    /// The session was found dead while running `stmt`: reconnect once and
    /// say so. Returns the statement's error message.
    async fn recover(&self, stmt: Option<&str>, error: &str) -> String {
        let transaction_lost = self.in_transaction();
        self.in_txn.store(false, Ordering::Relaxed);
        *self.txn.lock() = TxnState::default();
        self.alive.store(false, Ordering::Relaxed);
        self.mark_lost();
        let name = self.profile.display_name();
        let prefix = if error.is_empty() { String::new() } else { format!("{error}\n") };
        match Box::pin(self.reconnect_staged(|_, _| {})).await {
            Ok(()) => {
                self.notice(SessionNotice::Reconnected { statement: stmt.map(str::to_string), transaction_lost });
                let txn = if transaction_lost { " The open transaction was rolled back by the server." } else { "" };
                format!("{prefix}Reconnected to {name}. Your last statement did not run; run it again.{txn}")
            }
            Err(e) => {
                self.notice(SessionNotice::ReconnectFailed { message: e.to_string() });
                format!("{prefix}{SESSION_LOST}\nReconnecting failed: {e}")
            }
        }
    }

    /// Updates transaction state after `stmt` succeeded.
    fn track_transaction(&self, stmt: &str, class: StatementClass, outcome: &StreamOutcome) {
        let was = self.in_transaction();
        match sql::txn_effect(stmt, self.engine()) {
            sql::TxnEffect::Opens => self.in_txn.store(true, Ordering::Relaxed),
            sql::TxnEffect::Closes => self.in_txn.store(false, Ordering::Relaxed),
            sql::TxnEffect::None => {}
        }
        let now = self.in_transaction();
        let mut txn = self.txn.lock();
        if !now {
            *txn = TxnState::default();
        } else {
            if !was || txn.began.is_none() {
                txn.began = Some(Instant::now());
            }
            txn.last_activity = Some(Instant::now());
            if class == StatementClass::Write || (class == StatementClass::Ddl && self.engine() == Engine::Postgres) {
                txn.writes.push(stmt.trim().to_string());
                if let StreamOutcome::Affected(n) = outcome {
                    txn.rows_changed += n;
                }
            }
        }
        drop(txn);
        if was != now || now {
            self.bump();
        }
    }

    /// Production / confirm-commits: a run with writes starts a transaction
    /// first (PostgreSQL / MySQL `BEGIN`; Oracle never autocommits), so its
    /// changes wait for [`Connection::commit`] or [`Connection::rollback`].
    async fn begin_if_confirming(&self, statements: &[String]) {
        if !self.profile.confirms_commits() || self.in_transaction() || self.engine() == Engine::Oracle {
            return;
        }
        let writes = statements.iter().any(|s| {
            let c = safety::classify(s, self.engine());
            c == StatementClass::Write || (c == StatementClass::Ddl && self.engine() == Engine::Postgres)
        });
        if writes && !(self.profile.read_only) {
            let _ = self.run_one("BEGIN", 0, Origin::Internal).await;
        }
    }

    /// The statements of `script` that commit by themselves (DDL on MySQL
    /// and Oracle), to confirm before running it on a confirm-commits
    /// connection (the ImplicitCommit dialog). Empty on PostgreSQL.
    pub fn implicit_commits(&self, script: &str) -> Vec<String> {
        safety::implicit_commits(script, self.engine())
    }

    /// The open transaction's changes, when it has any (see [`PendingCommit`]).
    pub fn pending_commit(&self) -> Option<PendingCommit> {
        if !self.in_transaction() {
            return None;
        }
        let txn = self.txn.lock();
        if txn.writes.is_empty() {
            return None;
        }
        Some(PendingCommit {
            statements: txn.writes.len(),
            rows_changed: txn.rows_changed,
            sql: txn.writes.clone(),
            open_for: txn.began.map(|b| b.elapsed()).unwrap_or_default(),
            auto_rollback_in: self.auto_rollback_in_locked(&txn),
        })
    }

    /// Time left before the open transaction rolls back by itself; `None`
    /// without a transaction or with auto-rollback off.
    pub fn auto_rollback_in(&self) -> Option<Duration> {
        if !self.in_transaction() {
            return None;
        }
        let txn = self.txn.lock();
        self.auto_rollback_in_locked(&txn)
    }

    fn auto_rollback_in_locked(&self, txn: &TxnState) -> Option<Duration> {
        let limit = self.profile.auto_rollback?;
        let last = txn.last_activity.or(txn.began)?;
        Some(limit.saturating_sub(last.elapsed()))
    }

    /// Starts the background upkeep: every second it checks whether the open
    /// transaction is due for auto-rollback, and pings an idle session every
    /// [`ConnectionProfile::keep_alive`]. A failed ping marks the session
    /// lost; nothing is retried until the next use.
    fn start_upkeep(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let task = runtime().spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut last_ping = Instant::now();
            loop {
                tick.tick().await;
                let Some(conn) = weak.upgrade() else { break };
                if conn.status.load(Ordering::SeqCst) == STATUS_CLOSED {
                    break;
                }
                if conn.busy.load(Ordering::SeqCst) || !conn.is_alive() {
                    continue;
                }
                // A tunnel whose SSH session closed takes the session with it.
                if conn.tunnel.lock().as_ref().is_some_and(|t| !t.is_alive()) {
                    conn.alive.store(false, Ordering::Relaxed);
                    conn.mark_lost();
                    continue;
                }
                if conn.auto_rollback_in() == Some(Duration::ZERO) {
                    let (statements, rows_changed) = {
                        let t = conn.txn.lock();
                        (t.writes.len(), t.rows_changed)
                    };
                    let r = conn.run_one("ROLLBACK", 0, Origin::Internal).await;
                    if !matches!(r.outcome, Outcome::Error(_)) {
                        conn.in_txn.store(false, Ordering::Relaxed);
                        *conn.txn.lock() = TxnState::default();
                        conn.notice(SessionNotice::AutoRolledBack { statements, rows_changed });
                    }
                    continue;
                }
                if let Some(every) = conn.profile.keep_alive {
                    let idle = conn.last_used.lock().elapsed();
                    if idle >= every && last_ping.elapsed() >= every {
                        last_ping = Instant::now();
                        conn.ping().await;
                    }
                }
            }
        });
        *self.upkeep.lock() = Some(task);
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
