//! The control lane: one per connection, carrying only cancel requests,
//! "who blocks this session" questions ([`BlockedBy`]: one quick query,
//! at most 2 s) and its own keep-alive ping, so Cancel never waits behind
//! schema browsing or another tab's statement.
//!
//! - PostgreSQL: `SELECT pg_cancel_backend(pid)` on the lane's own session.
//! - MySQL / MariaDB: `KILL QUERY id` on the lane's own session.
//! - Oracle: a TNS break on the user session's socket once verified
//!   ([`ORACLE_BREAK_VERIFIED`]), otherwise `ALTER SYSTEM CANCEL SQL
//!   'sid,serial'` on a dedicated control session.
//!
//! Which path a connection has is decided once at connect ([`cancel_path`],
//! pure) and published as [`Capabilities`].

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use sqlx::{AssertSqlSafe, Row as _};

use crate::connect::Endpoint;
use crate::{ConnectionProfile, Engine, Origin, Tracer};

/// Whether the vendored driver's TNS break (with its reset handshake) is
/// verified against a live server. Set to true once the `oracle_break_*`
/// live tests pass on every version and setup it covers.
pub const ORACLE_BREAK_VERIFIED: bool = false;

/// [`ORACLE_BREAK_VERIFIED`], or `JNANA_ORACLE_BREAK=1`: how the tester
/// tries the break in an ordinary build.
pub fn oracle_break_trusted() -> bool {
    ORACLE_BREAK_VERIFIED || std::env::var("JNANA_ORACLE_BREAK").is_ok_and(|v| v == "1")
}

/// How long one control-lane exchange (a cancel, a ping) may take before
/// the lane's session is given up.
const LANE_IO: Duration = Duration::from_secs(5);
/// Why a lane opens nothing more ([`ControlLane::close`]).
const CLOSED: &str = "The connection was disconnected.";

/// How a connection stops a running statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelPath {
    /// PostgreSQL `pg_cancel_backend` / MySQL `KILL QUERY` / Oracle
    /// `ALTER SYSTEM CANCEL SQL`, on the lane's own session.
    ControlSession,
    /// Oracle TNS break + reset on the user session's socket (plain TCP,
    /// verified servers only).
    Break,
    Unavailable(CancelUnavailable),
}

/// Why a connection cannot stop a running statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelUnavailable {
    /// Oracle without ALTER SYSTEM.
    NoPrivilege { privilege: &'static str, user: String },
    /// Oracle: the session's serial number is not readable (DBMS_DEBUG_JDWP revoked).
    SessionIdUnknown { user: String },
    /// Oracle before 18c: no `ALTER SYSTEM CANCEL SQL`.
    ServerTooOld { version: String },
    /// The control session could not be opened (any engine); retried on the
    /// next cancel.
    LaneFailed { message: String },
}

/// What a connection can do, published at connect and on change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capabilities {
    /// What the engine can do (static per engine).
    pub engine: &'static crate::engine::EngineCapabilities,
    pub cancel: CancelPath,
    /// User sessions this connection may hold ([`ConnectionProfile::session_limit`]).
    pub session_limit: u8,
}

/// Which cancel path a connection has (pure; see the module docs).
/// `has_alter_system`: Oracle's `session_privs` read (`None` when unread);
/// `lane`: whether the control session opened.
#[allow(clippy::too_many_arguments)]
pub fn cancel_path(
    engine: Engine,
    version: &str,
    serial_known: bool,
    has_alter_system: Option<bool>,
    break_usable: bool,
    lane: Result<(), String>,
    user: &str,
) -> CancelPath {
    let lane_path = |lane: Result<(), String>| match lane {
        Ok(()) => CancelPath::ControlSession,
        Err(message) => CancelPath::Unavailable(CancelUnavailable::LaneFailed { message }),
    };
    // Engine-specific reasons the lane can't cancel come first (Oracle).
    match crate::engine::cancel_precheck(engine, version, serial_known, has_alter_system, break_usable, user) {
        Some(path) => path,
        None => lane_path(lane),
    }
}

/// [`cancel_path`] with the break check of a verified driver, for tests of
/// the `Break` row.
#[cfg(test)]
fn cancel_path_verified(break_usable: bool) -> bool {
    break_usable
}

/// What the control lane cancels for one user session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    Pid(i32),
    Thread(u64),
    /// `sid,serial,@instance` as read at connect, empty when unknown, and the
    /// session's audsid, by which the lane reads them again before a cancel. (A break
    /// goes on the user session's own socket instead.)
    OracleSidSerial(String, Option<u64>),
}

/// How the words for a press that did nothing begin: added to what is shown
/// already (what a second Stop costs), never put in its place.
pub const PRESS_NOT_COUNTED: &str = "Nothing was closed: that press didn’t count.";

/// Why a cancel did not reach the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelError {
    Unavailable(CancelUnavailable),
    /// A first Stop that can't reach the server: why, and what closing the
    /// connection (the second Stop) would cost.
    Refused { why: CancelUnavailable, costs: Closing },
    /// Nothing of this run is running.
    NotRunning,
    /// The server was reached and would not take the cancel: the statement
    /// runs on, its connection stays, and the cancel may be asked again.
    NotTaken(String),
    /// Only the person may stop it: an agent asked, where stopping means
    /// closing the connection with a change open. The words say so.
    PersonOnly(String),
    /// A first Stop, with a change open, of a statement the cancel didn't
    /// reach: nothing is closed yet, and `costs` is what the second Stop
    /// would cost.
    Unreached { costs: Closing },
    /// The server took a cancel long ago and the statement hasn't answered:
    /// the person is told what closing the connection would cost.
    Unanswered { costs: Closing },
    /// A Stop that changes nothing: a held key, a double click, or a second
    /// press too soon after the words about what it costs. The `first` one of
    /// a statement is told ([`CancelError::naming`]), the rest are not; `key`
    /// is the key pressed, when one was.
    TooSoon { first: bool, key: Option<&'static str> },
    Failed(String),
}

/// What closing a connection over a statement costs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closing {
    /// A COMMIT is on its way, which closing doesn't undo.
    Commit,
    /// A transaction is open, or the statement can change data.
    Undoes,
    /// The statement commits as it runs (DDL on MySQL and Oracle): the
    /// server may go on with it after the connection has closed.
    RunsOn,
    /// The same, with a transaction open that it commits.
    RunsOnSaving,
    Nothing,
}

impl CancelUnavailable {
    /// What is said of a connection `name` that can't stop statements
    /// (approved `CancelUnavailable`, C1): its title, then its lines.
    pub fn copy(&self, name: &str) -> (String, Vec<String>) {
        use CancelUnavailable as U;
        let title = format!("Cancel isn’t available on {name}");
        // The tooltip of the toolbar's Cancel.
        let runs_on = "Press Cancel twice to close the connection instead.".to_string();
        let lines = match self {
            U::NoPrivilege { privilege, user } => vec![
                format!("Stopping a statement on this server needs the {privilege} privilege, and {user} doesn’t have it."),
                runs_on,
                "Ask your DBA for the privilege.".to_string(),
            ],
            U::SessionIdUnknown { user } => vec![
                format!(
                    "Stopping a statement on this server needs the session’s serial number, and {user} can’t read it (DBMS_DEBUG_JDWP isn’t available)."
                ),
                runs_on,
            ],
            U::ServerTooOld { version } => {
                vec![format!("Stopping a statement needs Oracle 18c or later; this server is {version}."), runs_on]
            }
            U::LaneFailed { message } => vec![
                "Jnana couldn’t open the extra connection it uses to stop statements. It tries again on the next Cancel.".to_string(),
                message.clone(),
            ],
        };
        (title, lines)
    }
}

/// The statement that cancels `target`, sent as text: its ids are numbers.
fn cancel_sql(target: &Target, user: &str) -> Result<String, CancelError> {
    Ok(match target {
        // The driver reads 0 where the server gave no number for it.
        Target::Pid(pid) if *pid <= 0 => {
            return Err(CancelError::Failed("The server didn’t give this session’s process id as a number, so no cancel can be sent.".into()));
        }
        Target::Pid(pid) => format!("SELECT pg_cancel_backend({pid})"),
        Target::Thread(id) => format!("KILL QUERY {id}"),
        Target::OracleSidSerial(s, _) if s.is_empty() => {
            return Err(CancelError::Unavailable(CancelUnavailable::SessionIdUnknown { user: user.to_string() }));
        }
        // Oracle 18c+; requires ALTER SYSTEM.
        Target::OracleSidSerial(s, _) => crate::engine::oracle::cancel_statement(s),
    })
}

/// Why this user's Stop can't reach the server.
pub(crate) fn cannot(why: &CancelUnavailable) -> String {
    match why {
        CancelUnavailable::NoPrivilege { user, .. } | CancelUnavailable::SessionIdUnknown { user } => {
            format!("{user} may not cancel on this server.")
        }
        _ => "This server can’t be told to cancel.".to_string(),
    }
}

impl CancelError {
    /// The words, with what is to be pressed again named as it is where they
    /// are shown ("Cancel", "Esc").
    pub fn naming(&self, press: &str) -> String {
        if let CancelError::NotTaken(said) = self {
            return format!("{said}. The statement is still running. Press {press} again to try again.");
        }
        if let CancelError::TooSoon { key, .. } = self {
            let press = key.unwrap_or(press);
            return format!("{PRESS_NOT_COUNTED} Wait a moment, then press {press} once more.");
        }
        let (said, costs) = match self {
            CancelError::Refused { why, costs } => (cannot(why), costs),
            CancelError::Unreached { costs } => ("The server hasn’t taken the cancel.".to_string(), costs),
            CancelError::Unanswered { costs } => (
                format!(
                    "The server took the cancel over {} s ago and the statement hasn’t answered; it may still be rolling back. Closing doesn’t make that faster.",
                    crate::limits::BREAK_ANSWER.get().as_secs()
                ),
                costs,
            ),
            _ => return self.to_string(),
        };
        let costs = match costs {
            Closing::Commit => " Whether the COMMIT went through is then unknown.",
            Closing::Undoes => " Changes not yet committed are undone.",
            Closing::RunsOn => " It may still run, and it commits by itself: check before you run it again.",
            Closing::RunsOnSaving => " It may still run, and it commits by itself, your open changes with it: check before you run it again.",
            Closing::Nothing => "",
        };
        format!("{said} Press {press} again to close the connection.{costs}")
    }
}

impl std::fmt::Display for CancelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CancelError::Unavailable(CancelUnavailable::LaneFailed { message }) => {
                write!(f, "The server couldn’t be told to stop: {message}")
            }
            CancelError::Unavailable(u) => f.write_str(&cannot(u)),
            CancelError::Refused { .. } | CancelError::Unreached { .. } | CancelError::Unanswered { .. } | CancelError::NotTaken(_) => {
                f.write_str(&self.naming("Cancel"))
            }
            CancelError::NotRunning => f.write_str("Nothing is running."),
            CancelError::PersonOnly(words) => f.write_str(words),
            CancelError::TooSoon { .. } => f.write_str(&self.naming("Cancel")),
            CancelError::Failed(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for CancelError {}

/// The lane's own server session.
pub(crate) enum ControlConn {
    Postgres(sqlx::postgres::PgConnection),
    MySql(sqlx::mysql::MySqlConnection),
    Oracle(oracle_rs::Connection),
}

impl ControlConn {
    async fn open(engine: Engine, p: &ConnectionProfile, ep: &Endpoint) -> anyhow::Result<Self> {
        crate::engine::open_control(engine, p, ep).await
    }

    /// Runs a cancel statement; `Ok(false)` when the server says there was
    /// nothing to signal (PostgreSQL's `pg_cancel_backend` answers false).
    async fn execute(&mut self, sql: &str) -> Result<bool, String> {
        match self {
            // The simple protocol: one way there and back, not a prepare and
            // then its run, which on a slow line outlasts the time a cancel
            // has. What is sent names a pid, a number.
            ControlConn::Postgres(c) => sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
                .fetch_one(c)
                .await
                .and_then(|row| row.try_get::<Option<bool>, _>(0))
                .map(|signalled| signalled.unwrap_or(false))
                .map_err(|e| crate::engine::postgres::driver::describe_error(&e)),
            ControlConn::MySql(c) => {
                sqlx::raw_sql(AssertSqlSafe(sql.to_string())).execute(c).await.map(|_| true).map_err(|e| crate::engine::mysql::driver::describe_error(&e))
            }
            ControlConn::Oracle(c) => c.execute(sql, &[]).await.map(|_| true).map_err(|e| crate::engine::oracle::driver::describe_error(&e)),
        }
    }

    /// The first column of every row of `sql`, as text (`None` for NULL).
    async fn texts(&mut self, sql: &str) -> Result<Vec<Option<String>>, String> {
        match self {
            // The simple protocol too: the look before a resent cancel.
            ControlConn::Postgres(c) => sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
                .fetch_all(c)
                .await
                .and_then(|rows| rows.iter().map(|row| row.try_get::<Option<String>, _>(0)).collect())
                .map_err(|e| crate::engine::postgres::driver::describe_error(&e)),
            ControlConn::MySql(c) => sqlx::query_scalar::<_, Option<String>>(AssertSqlSafe(sql.to_string()))
                .fetch_all(c)
                .await
                .map_err(|e| crate::engine::mysql::driver::describe_error(&e)),
            ControlConn::Oracle(c) => match c.query(sql, &[]).await {
                Ok(r) => {
                    // Rows past the first batch aren't asked for.
                    if r.has_more_rows {
                        c.release_cursor(r.cursor_id).await;
                    }
                    Ok(r.rows.iter().map(|row| row.get(0).filter(|v| !v.is_null()).map(|v| v.to_string())).collect())
                }
                Err(e) => Err(crate::engine::oracle::driver::describe_error(&e)),
            },
        }
    }

    /// Its own server session id (for its Activity lines), best effort.
    async fn session_id(&mut self) -> Option<String> {
        match self {
            ControlConn::Postgres(c) => {
                sqlx::query_scalar::<_, Option<String>>("SELECT pg_backend_pid()::text").fetch_one(c).await.ok().flatten()
            }
            ControlConn::MySql(c) => {
                sqlx::query_scalar::<_, Option<String>>("SELECT CAST(CONNECTION_ID() AS CHAR)").fetch_one(c).await.ok().flatten()
            }
            ControlConn::Oracle(c) => {
                let r = c.query("SELECT SYS_CONTEXT('USERENV', 'SID') FROM dual", &[]).await.ok()?;
                r.rows.first().and_then(|r| r.get(0)).filter(|v| !v.is_null()).map(|v| v.to_string())
            }
        }
    }

    async fn ping(&mut self) -> bool {
        match self {
            ControlConn::Postgres(c) => sqlx::Connection::ping(c).await.is_ok(),
            ControlConn::MySql(c) => sqlx::Connection::ping(c).await.is_ok(),
            ControlConn::Oracle(c) => !c.is_closed() && c.ping().await.is_ok(),
        }
    }

    async fn close(self) {
        match self {
            ControlConn::Postgres(c) => {
                let _ = sqlx::Connection::close(c).await;
            }
            ControlConn::MySql(c) => {
                let _ = sqlx::Connection::close(c).await;
            }
            ControlConn::Oracle(c) => {
                let _ = c.close().await;
            }
        }
    }
}

/// How long one "who blocks this session" question may take on the lane.
const BLOCKERS_IO: Duration = Duration::from_secs(2);

/// Which server sessions a waiting session waits on: what holds the row
/// (or table) locks it asked for. Ids are server session ids, as
/// [`crate::UserSession::server_session_id`] gives them: PostgreSQL's
/// backend pid, MySQL's / MariaDB's connection id, Oracle's SID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockedBy {
    /// It waits on these sessions (sorted, no repeats).
    Ids(Vec<i64>),
    /// It waits for a lock whose holder can't be named (MySQL, MariaDB: a
    /// metadata lock, without performance_schema).
    Waiting,
    /// No lock wait found: it isn't waiting on another session's lock (or
    /// waits on something the server doesn't report as one).
    NotBlocked,
    /// The server couldn't be asked or wouldn't say (no privilege on
    /// `v$session` / InnoDB's tables, the lane busy or closed): the reason,
    /// for logs. Never shown to the user as an error.
    Unknown(String),
}

impl BlockedBy {
    pub(crate) fn from_rows(rows: Vec<Option<String>>) -> Self {
        let mut ids: Vec<i64> = rows.into_iter().flatten().filter_map(|s| s.trim().parse().ok()).collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() { BlockedBy::NotBlocked } else { BlockedBy::Ids(ids) }
    }
}

/// What the server keeps of a statement's text is never less than this
/// (PostgreSQL's smallest `track_activity_query_size`, less a character cut
/// in two).
const SHOWN_AT_LEAST: usize = 96;

/// How much longer the server may have had a statement than Jnana has had it
/// sent. Shorter is any time: it may have been late there.
const OLDER_BY_AT_MOST: Duration = Duration::from_secs(2);

/// Whether the statement PostgreSQL shows for a session is the one `sent` on
/// it `age` ago: the same text (or its beginning, where the server cut it),
/// running no longer than that. Behind a pooler the session's pid may serve
/// somebody else by now, also with the same SELECT.
pub fn shows_statement(shown: &str, shown_age: Duration, sent: &str, age: Duration) -> bool {
    let trimmed = |s: &str| s.trim().trim_end_matches(';').trim_end().to_string();
    let (shown, sent) = (trimmed(shown), trimmed(sent));
    let same_text = !shown.is_empty() && (shown == sent || shown.len() >= SHOWN_AT_LEAST && sent.starts_with(&shown));
    same_text && shown_age <= age + OLDER_BY_AT_MOST
}

/// How long the look right before a Stop may take, lane and query together:
/// well inside the time the cancel has to be delivered.
const LOOK_BEFORE_STOP: Duration = Duration::from_millis(500);

fn state_of(blocked: i64) -> String {
    format!("SELECT STATE FROM information_schema.PROCESSLIST WHERE ID = {blocked}")
}

/// The processlist state of a session waiting for a table's metadata lock.
const METADATA_WAIT: &str = "Waiting for table metadata lock";

/// Who holds a metadata lock session `blocked` waits for.
fn metadata_holders(blocked: i64) -> String {
    format!(
        "SELECT DISTINCT CAST(holder.PROCESSLIST_ID AS CHAR) FROM performance_schema.metadata_locks p \
         JOIN performance_schema.metadata_locks h ON h.OBJECT_TYPE = p.OBJECT_TYPE AND h.OBJECT_SCHEMA <=> p.OBJECT_SCHEMA \
         AND h.OBJECT_NAME <=> p.OBJECT_NAME AND h.LOCK_STATUS = 'GRANTED' \
         JOIN performance_schema.threads waiter ON waiter.THREAD_ID = p.OWNER_THREAD_ID \
         JOIN performance_schema.threads holder ON holder.THREAD_ID = h.OWNER_THREAD_ID \
         WHERE p.LOCK_STATUS = 'PENDING' AND waiter.PROCESSLIST_ID = {blocked} AND holder.PROCESSLIST_ID <> {blocked}"
    )
}

/// The questions that name `blocked`'s blockers, tried in order until one
/// answers. MySQL 8 has `performance_schema.data_lock_waits`; MariaDB (and
/// MySQL 5.7) `information_schema.innodb_lock_waits` (both need the PROCESS
/// privilege or performance_schema access). Oracle needs SELECT on
/// `v$session`.
pub(crate) fn blocker_queries(engine: Engine, blocked: i64) -> Vec<String> {
    match engine {
        Engine::Postgres => vec![format!("SELECT unnest(pg_blocking_pids({blocked}))::text")],
        Engine::MySql => vec![
            format!(
                "SELECT DISTINCT CAST(b.PROCESSLIST_ID AS CHAR) FROM performance_schema.data_lock_waits w \
                 JOIN performance_schema.threads r ON r.THREAD_ID = w.REQUESTING_THREAD_ID \
                 JOIN performance_schema.threads b ON b.THREAD_ID = w.BLOCKING_THREAD_ID \
                 WHERE r.PROCESSLIST_ID = {blocked}"
            ),
            format!(
                "SELECT DISTINCT CAST(b.trx_mysql_thread_id AS CHAR) FROM information_schema.innodb_lock_waits w \
                 JOIN information_schema.innodb_trx b ON b.trx_id = w.blocking_trx_id \
                 JOIN information_schema.innodb_trx r ON r.trx_id = w.requesting_trx_id \
                 WHERE r.trx_mysql_thread_id = {blocked}"
            ),
        ],
        Engine::Oracle => vec![format!("SELECT TO_CHAR(blocking_session) FROM v$session WHERE sid = {blocked}")],
    }
}

/// Where the lane connects (re-read on every reopen: a reconnect may move
/// the tunnel's local end).
pub(crate) struct LaneTarget {
    pub profile: ConnectionProfile,
    pub endpoint: Endpoint,
}

/// The control lane of one connection.
pub(crate) struct ControlLane {
    engine: Engine,
    conn: std::sync::Arc<tokio::sync::Mutex<Option<ControlConn>>>,
    /// Held while the lane's session is opened anew: once, however many
    /// wait for it.
    opening: tokio::sync::Mutex<()>,
    /// The connection was disconnected: no session is opened or kept from
    /// here. (Connecting again makes a lane of its own.)
    closed: std::sync::atomic::AtomicBool,
    /// Counts the reconnects that asked for the lane to be opened again.
    round: std::sync::atomic::AtomicU64,
    path: parking_lot::RwLock<CancelPath>,
    /// The lane's server session id, for its Activity lines ("Cancel").
    pid: crate::PidCell,
}

/// What [`ControlLane::cancel`] did.
pub(crate) enum Sent {
    /// The request went out.
    Requested,
    /// The lane was reopened first (its path changed to `ControlSession`).
    ReopenedAndRequested,
}

impl ControlLane {
    /// A lane with no session yet (see [`ControlLane::open`]).
    pub(crate) fn new(engine: Engine) -> Self {
        Self {
            engine,
            conn: Default::default(),
            opening: Default::default(),
            closed: Default::default(),
            round: Default::default(),
            path: parking_lot::RwLock::new(CancelPath::Unavailable(CancelUnavailable::LaneFailed {
                message: "not opened".into(),
            })),
            pid: Default::default(),
        }
    }

    /// Opens the lane's session at connect, without stages. `Err` is the
    /// driver's message (the path then is `LaneFailed`).
    pub(crate) async fn open(&self, to: &LaneTarget, tracer: &Tracer) -> Result<(), String> {
        let tracer = &tracer.on_lane(crate::Lane::Cancel, self.pid.clone());
        let started = Instant::now();
        let opened = crate::ssh::ask::within(Duration::from_secs(30), ControlConn::open(self.engine, &to.profile, &to.endpoint))
            .await
            .map_err(|_| "The control session did not open within 30 s.".to_string())
            .and_then(|r| r.map_err(|e| format!("{e:#}")));
        let label = format!("-- connect {} {} (cancel connection)", self.engine.label(), to.profile.target());
        match opened {
            Ok(mut c) => {
                *self.pid.write() = tokio::time::timeout(LANE_IO, c.session_id()).await.ok().flatten();
                // Looked at with the lane held, which [`Self::close`] takes
                // after its mark: a sign-in under way at a Disconnect ends
                // here, never kept.
                let mut conn = self.conn.lock().await;
                let closed = self.closed.load(Ordering::SeqCst);
                let said = if closed { "opened, and closed at once: the connection was disconnected" } else { "opened" };
                crate::as_own_now(crate::OwnKind::Reconnect, || tracer.record(Origin::Internal, &label, started, Ok(said.into())));
                if closed {
                    drop(conn);
                    let _ = tokio::time::timeout(Duration::from_secs(2), c.close()).await;
                    return Err(CLOSED.into());
                }
                if let Some(old) = conn.replace(c) {
                    old.close().await;
                }
                Ok(())
            }
            Err(e) => {
                crate::as_own_now(crate::OwnKind::Reconnect, || tracer.record(Origin::Internal, &label, started, Err(e.clone())));
                Err(e)
            }
        }
    }

    pub(crate) fn path(&self) -> CancelPath {
        self.path.read().clone()
    }

    pub(crate) fn set_path(&self, path: CancelPath) {
        *self.path.write() = path;
    }

    /// Whether the lane has a session; `None` where something else still
    /// holds it after [`LOOK_BEFORE_STOP`]: a request the server doesn't
    /// answer, not a healthy server's look or resend, over in a moment.
    pub(crate) async fn has_session(&self) -> Option<bool> {
        tokio::time::timeout(LOOK_BEFORE_STOP, self.conn.lock()).await.ok().map(|conn| conn.is_some())
    }

    /// A reconnect asks for the lane to be opened again: its number, which
    /// only the latest one still holds ([`Self::is_round`]).
    pub(crate) fn next_round(&self) -> u64 {
        self.round.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub(crate) fn is_round(&self, round: u64) -> bool {
        self.round.load(Ordering::SeqCst) == round
    }

    /// Once whatever holds the lane has let it go: a request to a server
    /// that says nothing ends by dropping it.
    pub(crate) async fn let_go(&self) {
        drop(self.conn.lock().await);
    }

    /// Opens the lane's session anew where it has none: it failed, or its
    /// ping or a cancel found it dead and emptied it. `true`: opened now. A
    /// server cancelled by break, or not at all, needs none. None is opened
    /// after [`Self::close`].
    pub(crate) async fn ensure_open(&self, to: &LaneTarget, tracer: &Tracer) -> Result<bool, CancelUnavailable> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(CancelUnavailable::LaneFailed { message: CLOSED.into() });
        }
        let failed = match self.path() {
            CancelPath::Unavailable(CancelUnavailable::LaneFailed { .. }) => true,
            CancelPath::ControlSession => false,
            CancelPath::Break | CancelPath::Unavailable(_) => return Ok(false),
        };
        // One in use is open: waiting for it would wait for the very cancel whose time this starts.
        if !failed && self.conn.try_lock().map_or(true, |conn| conn.is_some()) {
            return Ok(false);
        }
        let _one = self.opening.lock().await;
        // Disconnected while it waited: no sign-in is started.
        if self.closed.load(Ordering::SeqCst) {
            return Err(CancelUnavailable::LaneFailed { message: CLOSED.into() });
        }
        // Another that waited for it may have done it.
        if matches!(self.path(), CancelPath::ControlSession) && self.conn.lock().await.is_some() {
            return Ok(false);
        }
        match crate::opening(crate::Opening::Again, self.open(to, tracer)).await {
            Ok(()) => {
                self.set_path(CancelPath::ControlSession);
                Ok(true)
            }
            Err(message) => {
                let u = CancelUnavailable::LaneFailed { message };
                self.set_path(CancelPath::Unavailable(u.clone()));
                Err(u)
            }
        }
    }

    /// Sends one cancel request for `target`, logged as Internal. A
    /// `LaneFailed` lane is reopened once first (`to`); on success the
    /// caller publishes the new capabilities.
    ///
    /// `still` is asked right before the request goes: a reopen, or a wait
    /// for the lane, can outlast the statement, and the request names only
    /// its session, so it would stop the next one. No server here takes a
    /// cancel of one named statement.
    pub(crate) async fn cancel(
        &self,
        target: &Target,
        to: &LaneTarget,
        tracer: &Tracer,
        still: &(dyn Fn() -> bool + Send + Sync),
        sending: &tokio::sync::RwLock<()>,
    ) -> Result<Sent, CancelError> {
        let tracer = &tracer.on_lane(crate::Lane::Cancel, self.pid.clone());
        match self.path() {
            CancelPath::Break => return Err(CancelError::Failed("the break is sent by the session".into())),
            CancelPath::Unavailable(u) if !matches!(u, CancelUnavailable::LaneFailed { .. }) => return Err(CancelError::Unavailable(u)),
            CancelPath::Unavailable(_) | CancelPath::ControlSession => {}
        }
        let sql = cancel_sql(target, &to.profile.user)?;
        let reopened = self.ensure_open(to, tracer).await.map_err(CancelError::Unavailable)?;
        let mut sql = sql;
        let mut conn = self.conn.lock().await;
        // Oracle: the session's sid and serial as they are now (a shared
        // server's aren't always what it said at connect). Where the user
        // may read neither view, what it said then. A view that was read
        // and doesn't hold the session: nothing runs, nothing is sent.
        if let Target::OracleSidSerial(known, Some(audsid)) = target {
            for ask in crate::engine::oracle::session_lookups(known, *audsid) {
                let Some(c) = conn.as_mut() else { break };
                let asked = Instant::now();
                let answer = tokio::time::timeout(LANE_IO, c.texts(&ask)).await;
                match answer {
                    Ok(Ok(rows)) => {
                        tracer.record(Origin::Internal, &ask, asked, Ok(format!("{} row(s)", rows.len())));
                        match crate::engine::oracle::session_now(known, &rows) {
                            crate::engine::oracle::SessionNow::Is(now) => sql = crate::engine::oracle::cancel_statement(&now),
                            crate::engine::oracle::SessionNow::Gone => return Err(CancelError::NotRunning),
                            crate::engine::oracle::SessionNow::Unknown => {}
                        }
                        break;
                    }
                    Ok(Err(e)) => tracer.record(Origin::Internal, &ask, asked, Err(e)),
                    Err(_) => {
                        conn.take();
                        return Err(CancelError::Failed(format!("The cancel request got no answer within {} s.", LANE_IO.as_secs())));
                    }
                }
            }
        }
        let started = Instant::now();
        let oracle = matches!(target, Target::OracleSidSerial(..));
        let mut tries = 0u32;
        let (r, dead) = loop {
            // Asked before every try: a cancel names only its session, and
            // would stop the next statement. Read-locked from the asking to
            // the answer, and no longer: the statement's own answer waits for
            // a request on its way, never for a connection being opened.
            let _on_its_way = sending.read().await;
            if !still() {
                if tries > 0 {
                    let ended = format!("the statement ended before the server took it ({tries} tries)");
                    tracer.record(Origin::Internal, &sql, started, Ok(ended));
                }
                return Err(CancelError::NotRunning);
            }
            let Some(c) = conn.as_mut() else { break (Err("The control session is not open.".into()), false) };
            tries += 1;
            match tokio::time::timeout(LANE_IO, c.execute(&sql)).await {
                // Oracle behind a dispatcher: see `cancel_refused_for_now`.
                Ok(Err(e))
                    if oracle
                        && crate::engine::oracle::cancel_refused_for_now(&e)
                        && started.elapsed() < crate::engine::oracle::CANCEL_AGAIN_FOR =>
                {
                    tokio::time::sleep(crate::engine::oracle::CANCEL_AGAIN_AFTER).await;
                }
                // A refusal on a healthy lane keeps it; a dead one is dropped.
                Ok(Err(e)) => {
                    let alive = matches!(tokio::time::timeout(LANE_IO, c.ping()).await, Ok(true));
                    break (Err(e), !alive);
                }
                Ok(r) => break (r, false),
                // Mid-exchange: never reused.
                Err(_) => break (Err(format!("The cancel request got no answer within {} s.", LANE_IO.as_secs())), true),
            }
        };
        if dead {
            conn.take();
        }
        drop(conn);
        tracer.record(
            Origin::Internal,
            &sql,
            started,
            r.clone().map(|signalled| match (signalled, tries) {
                (false, _) => "nothing to cancel".into(),
                (true, 1) => "cancel requested".into(),
                (true, n) => format!("cancel requested (sent {n} times)"),
            }),
        );
        let r = r.map_err(|e| match target {
            // Still refused after all the tries: the server is there.
            Target::OracleSidSerial(..) if crate::engine::oracle::cancel_refused_for_now(&e) => {
                CancelError::NotTaken(crate::engine::oracle::cancel_refused(&e))
            }
            Target::OracleSidSerial(..) => CancelError::Failed(crate::engine::oracle::cancel_refused(&e)),
            _ => CancelError::Failed(e),
        });
        if !r? {
            return Err(CancelError::NotRunning);
        }
        Ok(if reopened { Sent::ReopenedAndRequested } else { Sent::Requested })
    }

    /// Which server sessions hold the locks server session `blocked` waits
    /// on (see [`BlockedBy`]). Asked on the lane, since the blocked session
    /// itself is busy. Never waits behind a cancel: a lane busy for more
    /// than a moment answers `Unknown`. Not recorded in Activity: the app
    /// asks about once a second while a statement waits, and shows the
    /// answer where the statement runs.
    pub(crate) async fn blockers(&self, blocked: i64) -> BlockedBy {
        let Ok(mut conn) = tokio::time::timeout(Duration::from_millis(250), self.conn.lock()).await else {
            return BlockedBy::Unknown("the control session is busy".into());
        };
        let Some(c) = conn.as_mut() else {
            return BlockedBy::Unknown("the control session is not open".into());
        };
        let mut errors = Vec::new();
        // MySQL, MariaDB: a wait for a table's metadata lock (ALTER TABLE) is
        // no row lock. The session's own state says it, to its own user with
        // no rights; who holds it is read where performance_schema allows.
        // A query that got no answer leaves the lane mid-answer, where the
        // next KILL would queue behind it: the lane is dropped.
        let metadata = self.engine == Engine::MySql
            && match tokio::time::timeout(BLOCKERS_IO, c.texts(&state_of(blocked))).await {
                Ok(rows) => rows.is_ok_and(|rows| rows.iter().flatten().any(|state| state == METADATA_WAIT)),
                Err(_) => {
                    conn.take();
                    return BlockedBy::Unknown(format!("no answer within {} s", BLOCKERS_IO.as_secs()));
                }
            };
        if metadata {
            return match tokio::time::timeout(BLOCKERS_IO, c.texts(&metadata_holders(blocked))).await {
                Ok(rows) => match rows.ok().map(BlockedBy::from_rows) {
                    Some(BlockedBy::Ids(ids)) => BlockedBy::Ids(ids),
                    _ => BlockedBy::Waiting,
                },
                Err(_) => {
                    conn.take();
                    BlockedBy::Waiting
                }
            };
        }
        for sql in blocker_queries(self.engine, blocked) {
            match tokio::time::timeout(BLOCKERS_IO, c.texts(&sql)).await {
                Ok(Ok(rows)) => return BlockedBy::from_rows(rows),
                Ok(Err(e)) => errors.push(e),
                Err(_) => {
                    // Mid-exchange: never reused; the next cancel reopens it.
                    conn.take();
                    return BlockedBy::Unknown(format!("no answer within {} s", BLOCKERS_IO.as_secs()));
                }
            }
        }
        BlockedBy::Unknown(errors.join(" · "))
    }

    /// MySQL, right before a Stop: whether `blocked` waits for a metadata
    /// lock. The session's state alone, in [`LOOK_BEFORE_STOP`] at most, so
    /// that the KILL behind it keeps its time; `None` where that doesn't
    /// tell.
    pub(crate) async fn waits_for_metadata(&self, blocked: i64) -> Option<bool> {
        let by = tokio::time::Instant::now() + LOOK_BEFORE_STOP;
        let mut conn = tokio::time::timeout_at(by, self.conn.lock()).await.ok()?;
        let c = conn.as_mut()?;
        match tokio::time::timeout_at(by, c.texts(&state_of(blocked))).await {
            Ok(rows) => {
                let rows = rows.ok().filter(|rows| !rows.is_empty())?;
                Some(rows.iter().flatten().any(|state| state == METADATA_WAIT))
            }
            Err(_) => {
                conn.take();
                None
            }
        }
    }

    /// PostgreSQL: how long the statement the server shows running under
    /// `pid` has run, and its text; `None` where it shows none or doesn't
    /// answer in [`LOOK_BEFORE_STOP`].
    pub(crate) async fn running_statement(&self, pid: i64) -> Option<(Duration, String)> {
        let sql = format!(
            "SELECT (extract(epoch FROM now() - query_start) * 1000)::bigint::text || ' ' || query \
             FROM pg_stat_activity WHERE pid = {pid} AND state = 'active'"
        );
        let by = tokio::time::Instant::now() + LOOK_BEFORE_STOP;
        let mut conn = tokio::time::timeout_at(by, self.conn.lock()).await.ok()?;
        let c = conn.as_mut()?;
        match tokio::time::timeout_at(by, c.texts(&sql)).await {
            Ok(rows) => {
                let row = rows.ok()?.into_iter().next().flatten()?;
                let (age, text) = row.split_once(' ')?;
                Some((Duration::from_millis(age.parse::<i64>().ok()?.max(0) as u64), text.to_string()))
            }
            Err(_) => {
                conn.take();
                None
            }
        }
    }

    /// The lane's keep-alive (from the connection's upkeep). A dead lane is
    /// reopened on the next cancel.
    pub(crate) async fn ping(&self) {
        let Ok(mut conn) = self.conn.try_lock() else { return };
        if let Some(c) = conn.as_mut()
            && !matches!(tokio::time::timeout(LANE_IO, c.ping()).await, Ok(true))
        {
            log::debug!(target: "jnana::db", "control lane ping failed: reopened on the next cancel");
            conn.take();
        }
    }

    /// Drops the session of a transport that has been replaced (a tunnel built
    /// anew): it would only be found dead by the next Stop. In the background,
    /// so the reconnect doesn't wait behind a request on the dead tunnel.
    pub(crate) fn drop_session(&self) {
        let conn = self.conn.clone();
        // Takes the old one only: the lock is first come, first served, and this asks before a new sign-in ends.
        crate::runtime().spawn(async move {
            let old = conn.lock().await.take();
            if let Some(c) = old {
                let _ = tokio::time::timeout(Duration::from_secs(2), c.close()).await;
            }
        });
    }

    pub(crate) async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        if let Some(c) = self.conn.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), c.close()).await;
        }
    }
}

/// Sends Oracle's TNS break on `session`'s socket while a call runs (the
/// [`CancelPath::Break`] path); the call ends with ORA-01013 after the
/// driver's reset handshake.
pub(crate) fn interrupt(session: &crate::SessionBackend) -> std::io::Result<()> {
    match session {
        crate::SessionBackend::Oracle(b) if !b.is_running() => Ok(()),
        crate::SessionBackend::Oracle(b) => match b.break_handle() {
            Some(h) => h.send_break(),
            None => Err(std::io::Error::other("no break handle (TLS)")),
        },
        _ => Err(std::io::Error::other("only Oracle sessions take a break")),
    }
}

/// A cancel of one session's running statement through its connection's
/// control lane, handed to the backends for an early-stopped fetch
/// (PostgreSQL, MySQL) and to Oracle's statement-timeout watchdog.
#[derive(Clone)]
pub(crate) struct Canceller {
    pub lane: std::sync::Arc<crate::Shared>,
    pub target: Target,
    pub tracer: Tracer,
}

impl Canceller {
    /// Sends the request; failures are logged by the lane and otherwise
    /// ignored (the statement then drains).
    pub(crate) async fn cancel(&self) {
        self.lane.cancel_target(&self.target, &self.tracer).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pg(lane: Result<(), String>) -> CancelPath {
        cancel_path(Engine::Postgres, "PostgreSQL 16.2", true, None, false, lane, "u")
    }

    fn ora(serial: bool, alter: Option<bool>, brk: bool, version: &str) -> CancelPath {
        cancel_path(Engine::Oracle, version, serial, alter, brk, Ok(()), "SCOTT")
    }

    /// A DDL that commits by itself is never said to be undone by closing.
    #[test]
    fn closing_over_a_self_committing_statement_says_it_may_still_run() {
        let why = CancelUnavailable::NoPrivilege { privilege: "ALTER SYSTEM", user: "APP".into() };
        for (refused, said) in [
            (CancelError::Refused { why, costs: Closing::RunsOn }, "APP may not cancel on this server."),
            (CancelError::Unreached { costs: Closing::RunsOn }, "The server hasn’t taken the cancel."),
        ] {
            let words = refused.naming("Esc");
            assert_eq!(
                words,
                format!("{said} Press Esc again to close the connection. It may still run, and it commits by itself: check before you run it again.")
            );
        }
    }

    /// With a change open, it says that the statement saves it too, and
    /// never that a COMMIT nobody typed is unknown.
    #[test]
    fn closing_over_it_with_a_change_open_says_it_saves_that_too() {
        let words = CancelError::Unreached { costs: Closing::RunsOnSaving }.naming("Cancel");
        assert!(words.ends_with("It may still run, and it commits by itself, your open changes with it: check before you run it again."), "{words}");
        assert!(!words.contains("COMMIT"), "{words}");
    }

    /// A pid that shows another query gets no resent cancel.
    #[test]
    fn only_the_statement_that_was_sent_is_recognised() {
        let ours = "SELECT pg_sleep(60);";
        let age = Duration::from_secs(10);
        let same = |shown: &str, sent: &str| shows_statement(shown, age, sent, age);
        assert!(same("SELECT pg_sleep(60)", ours));
        assert!(!same("SELECT pg_sleep(61)", ours), "somebody else's");
        assert!(!same("SELECT", ours), "a short beginning could be anyone's");
        assert!(!same("", ours));
        let long = format!("UPDATE orders SET note = '{}' WHERE id = 1", "x".repeat(2000));
        assert!(same(&long[..1023], &long), "cut by the server");
        assert!(!same(&long, &long[..1023]));
        // The same words by somebody who started them before ours went.
        assert!(shows_statement(ours, age + Duration::from_secs(2), ours, age));
        assert!(!shows_statement(ours, Duration::from_secs(90), ours, age), "started long before");
        assert!(shows_statement(ours, Duration::from_secs(1), ours, age), "ours was late there");
    }

    #[test]
    fn postgres_and_mysql_use_the_lane() {
        assert_eq!(pg(Ok(())), CancelPath::ControlSession);
        assert_eq!(
            pg(Err("refused".into())),
            CancelPath::Unavailable(CancelUnavailable::LaneFailed { message: "refused".into() })
        );
        assert_eq!(
            cancel_path(Engine::MySql, "MySQL 8.0", true, None, false, Ok(()), "u"),
            CancelPath::ControlSession
        );
        assert_eq!(
            cancel_path(Engine::MySql, "MySQL 8.0", true, None, false, Err("x".into()), "u"),
            CancelPath::Unavailable(CancelUnavailable::LaneFailed { message: "x".into() })
        );
    }

    #[test]
    fn oracle_paths() {
        // The break is used only once verified.
        let verified = oracle_break_trusted() && cancel_path_verified(true);
        assert_eq!(ora(true, Some(true), true, "Oracle 23.4.0.24.5") == CancelPath::Break, verified);
        // TLS (no break) or an unverified break, with ALTER SYSTEM: the control session.
        assert_eq!(ora(true, Some(true), false, "Oracle 23.4.0.24.5"), CancelPath::ControlSession);
        if !oracle_break_trusted() {
            assert_eq!(ora(true, Some(true), true, "Oracle 19.3.0.0.0"), CancelPath::ControlSession);
        }
        assert_eq!(
            ora(true, Some(false), false, "Oracle 19.3.0.0.0"),
            CancelPath::Unavailable(CancelUnavailable::NoPrivilege { privilege: "ALTER SYSTEM", user: "SCOTT".into() })
        );
        assert_eq!(
            ora(false, Some(true), false, "Oracle 19.3.0.0.0"),
            CancelPath::Unavailable(CancelUnavailable::SessionIdUnknown { user: "SCOTT".into() })
        );
        assert_eq!(
            ora(true, Some(true), false, "Oracle 12.2.0.1"),
            CancelPath::Unavailable(CancelUnavailable::ServerTooOld { version: "12.2.0.1".into() })
        );
        assert_eq!(
            cancel_path(Engine::Oracle, "Oracle 19.3", true, Some(true), false, Err("ORA-12541".into()), "SCOTT"),
            CancelPath::Unavailable(CancelUnavailable::LaneFailed { message: "ORA-12541".into() })
        );
    }
}
