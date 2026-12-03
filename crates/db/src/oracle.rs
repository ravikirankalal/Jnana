//! Oracle via `oracle-rs`, a pure-Rust implementation of the TNS wire protocol —
//! no Instant Client needed.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{Context as _, Result, anyhow};
use oracle_rs::{Config, Connection, LobValue, OracleType, Value};

use super::{
    connect::Endpoint,
    Column, ColumnInfo, ConnectionProfile, DbObject, Engine, Exec, ObjectKind, Origin, ServerInfo, Tracer,
    inspect::{self, ConstraintInfo, ConstraintKind, IndexInfo, TableDetails},
    plan::Plan,
    sql::{quote_ident, quote_literal},
    stream::Sink,
};

/// Limit for opening one session (TCP, TLS, handshake, logon). Longer than the
/// driver's 10 s default, since a busy server can take a while to start the
/// session's process; without a limit a stalled server left "connecting" forever.
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// How long a column list read is shared with later callers (the explorer
/// and the inspector ask together when a table is opened).
const COLUMNS_SHARED_FOR: std::time::Duration = std::time::Duration::from_secs(2);

type SharedColumns = Arc<tokio::sync::OnceCell<Vec<ColumnInfo>>>;

/// Idle time before TCP keep-alive probes start on a session's socket.
const TCP_KEEPALIVE: std::time::Duration = std::time::Duration::from_secs(60);

pub struct OraBackend {
    session: Connection,
    /// Second session for schema browsing and the ALTER SYSTEM cancel fallback.
    meta: Connection,
    sid_serial: String,
    /// `USER` of the sessions (the proxy target under proxy login): index
    /// sizes come from `USER_SEGMENTS`, so only for indexes it owns.
    user: String,
    /// A call is in flight on `session` (a break is only sent then).
    running: AtomicBool,
    /// Whether `ALL_TAB_COLUMNS.DATA_DEFAULT_VC` exists (23ai and later, from
    /// the server version; the dictionary probe took up to 2.6 s on podimpl).
    /// Older servers only have the LONG column `DATA_DEFAULT`, and naming the
    /// new one there is ORA-00904.
    has_default_vc: bool,
    /// Whether `ALL_TAB_COLUMNS.IDENTITY_COLUMN` exists (12c and later).
    has_identity: bool,
    /// [`OraBackend::list_columns`] reads shared by calls close together.
    columns_shared: parking_lot::Mutex<HashMap<(String, String), (Instant, SharedColumns)>>,
    /// `DBMS_METADATA` transform parameters set on `meta` (once per session).
    ddl_transforms: tokio::sync::OnceCell<()>,
}

/// Clears `running` when a call ends, however it ends.
struct Running<'a>(&'a AtomicBool);
impl<'a> Running<'a> {
    fn start(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::SeqCst);
        Self(flag)
    }
}
impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

const FETCH_BATCH: u32 = 500;

fn type_name(t: OracleType, precision: i16, scale: i16) -> String {
    match t {
        OracleType::Varchar => "VARCHAR2".into(),
        OracleType::Number if precision > 0 => format!("NUMBER({precision},{scale})"),
        OracleType::Number => "NUMBER".into(),
        OracleType::BinaryInteger => "BINARY_INTEGER".into(),
        OracleType::Long => "LONG".into(),
        OracleType::Rowid | OracleType::Urowid => "ROWID".into(),
        OracleType::Date => "DATE".into(),
        OracleType::Raw => "RAW".into(),
        OracleType::LongRaw => "LONG RAW".into(),
        OracleType::Char => "CHAR".into(),
        OracleType::BinaryFloat => "BINARY_FLOAT".into(),
        OracleType::BinaryDouble => "BINARY_DOUBLE".into(),
        OracleType::Cursor => "REF CURSOR".into(),
        OracleType::Object => "OBJECT".into(),
        OracleType::Clob => "CLOB".into(),
        OracleType::Blob => "BLOB".into(),
        OracleType::Bfile => "BFILE".into(),
        OracleType::Json => "JSON".into(),
        OracleType::Vector => "VECTOR".into(),
        OracleType::Timestamp => "TIMESTAMP".into(),
        OracleType::TimestampTz => "TIMESTAMP WITH TIME ZONE".into(),
        OracleType::TimestampLtz => "TIMESTAMP WITH LOCAL TIME ZONE".into(),
        OracleType::IntervalYm => "INTERVAL YEAR TO MONTH".into(),
        OracleType::IntervalDs => "INTERVAL DAY TO SECOND".into(),
        OracleType::Boolean => "BOOLEAN".into(),
    }
}

/// Server errors as Oracle prints them (`ORA-00942: table or view ... does not
/// exist`), without the driver repeating the code.
fn describe_error(e: &oracle_rs::Error) -> String {
    match e {
        oracle_rs::Error::OracleError { code, message } => {
            let message = message.trim();
            if message.starts_with("ORA-") { message.to_string() } else { format!("ORA-{code:05}: {message}") }
        }
        // The listener refused the connection: say why, as Oracle would,
        // rather than echoing its raw `(DESCRIPTION=(ERR=…))` reply.
        oracle_rs::Error::InvalidServiceName { service_name, .. } => format!(
            "ORA-12514: the listener does not know the service \"{}\". Check the database field: it takes a service name (such as ORCLPDB1 or FREEPDB1), not a SID.",
            service_name.as_deref().unwrap_or_default()
        ),
        oracle_rs::Error::InvalidSid { sid, .. } => {
            format!("ORA-12505: the listener does not know the SID \"{}\".", sid.as_deref().unwrap_or_default())
        }
        oracle_rs::Error::ConnectionRefused { error_code: Some(code), .. } => {
            format!("ORA-{code:05}: the listener refused the connection.")
        }
        // A wrong password: with a large SDU the server answers the second
        // logon phase with a MARKER, which the driver reports without the
        // code. Say it as Oracle would, so the connect dialog offers the fix.
        oracle_rs::Error::InvalidCredentials => "ORA-01017: invalid username/password; logon denied".to_string(),
        oracle_rs::Error::AuthenticationFailed(detail) => {
            format!("ORA-01017: invalid username/password; logon denied ({detail})")
        }
        oracle_rs::Error::ConnectionTimeout(limit) => format!(
            "Connecting timed out after {} s: the server did not complete the connection in time. It may be unreachable or overloaded.",
            limit.as_secs()
        ),
        other => other.to_string(),
    }
}

/// The SQL as the activity log shows it: the bind values follow the first
/// line as a comment, so a one-line log still says which table was read.
fn traced_sql(sql: &str, binds: &[&str]) -> String {
    if binds.is_empty() {
        return sql.to_string();
    }
    let values = binds.iter().map(|b| quote_literal(b, Engine::Oracle)).collect::<Vec<_>>().join(", ");
    match sql.split_once('\n') {
        Some((first, rest)) => format!("{first}  -- {values}\n{rest}"),
        None => format!("{sql}  -- {values}"),
    }
}

/// A column's type as DDL writes it, from `ALL_TAB_COLUMNS`: lengths in
/// characters say so (`VARCHAR2(100 CHAR)`), a precision-less NUMBER keeps
/// its scale (`NUMBER(*,0)`), FLOAT its binary precision.
fn column_type(
    data_type: &str,
    char_length: Option<i64>,
    char_semantics: bool,
    data_length: Option<i64>,
    precision: Option<i64>,
    scale: Option<i64>,
) -> String {
    match (data_type, precision, scale) {
        ("VARCHAR2" | "CHAR", ..) if char_length.is_some() => {
            format!("{data_type}({}{})", char_length.unwrap_or_default(), if char_semantics { " CHAR" } else { "" })
        }
        ("NVARCHAR2" | "NCHAR", ..) if char_length.is_some() => format!("{data_type}({})", char_length.unwrap_or_default()),
        ("RAW", ..) if data_length.is_some() => format!("RAW({})", data_length.unwrap_or_default()),
        ("NUMBER", Some(p), Some(s)) => format!("NUMBER({p},{s})"),
        ("NUMBER", Some(p), None) => format!("NUMBER({p})"),
        ("NUMBER", None, Some(s)) => format!("NUMBER(*,{s})"),
        ("FLOAT", Some(p), _) => format!("FLOAT({p})"),
        _ => data_type.to_string(),
    }
}

/// An index expression as the Indexes tab lists it: a DESC column is stored
/// as the expression `"COL"`, shown as the plain name like other columns.
fn index_expression(expression: &str) -> String {
    let e = expression.trim();
    match e.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
        Some(name) if !name.contains('"') => name.to_string(),
        _ => e.to_string(),
    }
}

/// A generated `"COL" IS NOT NULL` check: Oracle's way of storing NOT NULL.
fn is_not_null_check(condition: &str) -> bool {
    let c = condition.trim();
    c.ends_with(" IS NOT NULL") && !c.contains(" AND ") && !c.contains(" OR ") && c.matches('"').count() <= 2
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len().min(512) * 2 + 3);
    for b in bytes.iter().take(512) {
        s.push_str(&format!("{b:02X}"));
    }
    if bytes.len() > 512 {
        s.push('…');
    }
    s
}

impl OraBackend {
    /// `p` has its TNS alias resolved (see `connect::resolve`): `database` is
    /// the service name or SID that `connect_by` says.
    async fn open(p: &ConnectionProfile, ep: &Endpoint) -> Result<Connection> {
        let o = &p.engine_settings.oracle;
        let (host, port) = match ep.dial {
            Some(d) => (d.ip().to_string(), d.port()),
            None => (ep.host.clone(), ep.port),
        };
        // No statement cache: re-running a cached query whose cursor was left
        // open (row limit reached) came back without columns, i.e. as
        // "0 affected". Interactive SQL gains little from the cache anyway.
        let cfg = match o.connect_by {
            crate::OracleConnectBy::Sid => Config::with_sid(&host, port, &p.database, &p.user, &p.password),
            _ => Config::new(&host, port, &p.database, &p.user, &p.password),
        };
        // CLOBs come inline with the rows (as LONG): read through locators,
        // every value was a round trip of its own and rows trickled in one
        // at a time on a remote server.
        let mut cfg = cfg
            .stmtcachesize(0)
            .connect_timeout(CONNECT_TIMEOUT)
            .sysdba(o.connect_as == crate::OracleConnectAs::Sysdba)
            .clobs_as_long(true)
            // TCP keep-alive on both sessions: idle ones (the metadata side
            // above all) were dropped by a firewall after ~10 minutes.
            .tcp_keepalive(Some(TCP_KEEPALIVE));
        if p.tls_mode.requires_tls() || o.wallet.is_some() {
            let mut tls = oracle_rs::TlsConfig::new().with_server_name(ep.host.trim_matches(|c| c == '[' || c == ']'));
            if let Some(ca) = &p.ca_cert {
                tls = tls.with_ca_cert(ca.to_string_lossy());
            }
            if let (Some(cert), Some(key)) = (&p.client_cert, &p.client_key) {
                tls = tls.with_client_cert(cert.to_string_lossy(), key.to_string_lossy());
            }
            if let Some(wallet) = &o.wallet {
                tls = tls.with_wallet(wallet.to_string_lossy(), None);
            }
            if o.wallet.is_none() {
                let verifier = crate::tls::verifier(p).map_err(|e| anyhow!(e))?;
                tls = tls.with_custom_verifier(verifier);
            }
            cfg = cfg.tls_config(tls);
        }
        Connection::connect_with_config(cfg).await.map_err(|e| anyhow!(describe_error(&e)))
    }

    pub async fn connect(p: &ConnectionProfile, ep: &Endpoint, tracer: &Tracer) -> Result<(Self, ServerInfo)> {
        // Both sessions log in at the same time: an Oracle logon on a busy
        // server can take many seconds, and one after the other doubled it.
        let (session, meta) = tokio::try_join!(Self::open(p, ep), async {
            Self::open(p, ep).await.context("opening metadata session")
        })?;
        // The serial number comes from DBMS_DEBUG_JDWP, which PUBLIC may execute
        // by default, rather than v$session, which most application users
        // cannot read: that cost every connect a logged ORA-00942. The fallback
        // is for databases that revoked the package from PUBLIC.
        let sql = "SELECT SYS_CONTEXT('USERENV', 'CON_NAME'), USER, SYS_CONTEXT('USERENV', 'SID'),
       DBMS_DEBUG_JDWP.CURRENT_SESSION_SERIAL
FROM dual";
        let started = Instant::now();
        let (db, user, sid, serial) = match session.query(sql, &[]).await {
            Ok(r) => {
                tracer.record(Origin::Internal, sql, started, Ok("1 row".into()));
                let row = r.rows.first();
                let g = |i| row.and_then(|r| r.get(i)).filter(|v| !v.is_null()).map(|v| v.to_string()).unwrap_or_default();
                (g(0), g(1), g(2), g(3))
            }
            Err(e) => {
                tracer.record(Origin::Internal, sql, started, Err(describe_error(&e)));
                let fallback = "SELECT SYS_CONTEXT('USERENV', 'CON_NAME'), USER, SYS_CONTEXT('USERENV', 'SID') FROM dual";
                let started = Instant::now();
                let r = session.query(fallback, &[]).await.map_err(|e| anyhow!(describe_error(&e)))?;
                tracer.record(Origin::Internal, fallback, started, Ok("1 row".into()));
                let row = r.rows.first();
                let g = |i| row.and_then(|r| r.get(i)).map(|v| v.to_string()).unwrap_or_default();
                (g(0), g(1), g(2), String::new())
            }
        };
        let server = session.server_info().await;
        // DATA_DEFAULT_VC from 23ai; unknown versions take the LONG column,
        // which every version has.
        let major: u32 = server.version.split('.').next().and_then(|m| m.trim().parse().ok()).unwrap_or(0);
        let version = if server.version.is_empty() { "Oracle".to_string() } else { format!("Oracle {}", server.version) };
        let sid_serial = if serial.is_empty() { String::new() } else { format!("{sid},{serial}") };
        let info = ServerInfo {
            version,
            current_database: db,
            current_user: user.clone(),
            session_id: if sid_serial.is_empty() { sid } else { sid_serial.clone() },
        };
        let backend = Self {
            session,
            meta,
            sid_serial,
            user,
            running: AtomicBool::new(false),
            has_default_vc: major >= 23,
            has_identity: major >= 12,
            columns_shared: parking_lot::Mutex::new(HashMap::new()),
            ddl_transforms: tokio::sync::OnceCell::new(),
        };
        Ok((backend, info))
    }

    async fn render(&self, v: &Value, t: OracleType) -> Option<Box<str>> {
        Some(match v {
            Value::Null | Value::Lob(LobValue::Null) => return None,
            Value::String(s) => s.as_str().into(),
            Value::Bytes(b) => hex(b).into(),
            Value::Lob(LobValue::Inline(b)) => {
                if t == OracleType::Blob { hex(b).into() } else { String::from_utf8_lossy(b).into() }
            }
            Value::Lob(LobValue::Locator(loc)) if t == OracleType::Clob && loc.size() <= 256 * 1024 => {
                match self.session.read_clob(loc).await {
                    Ok(s) => s.into(),
                    Err(_) => v.to_string().into(),
                }
            }
            other => other.to_string().into(),
        })
    }

    pub async fn execute(&self, stmt: &str, sink: &mut Sink<'_>) -> Result<Exec> {
        let mut result = {
            let _running = Running::start(&self.running);
            match self.session.execute(stmt, &[]).await {
                Ok(r) => r,
                Err(e) => return Ok(Exec::Error(describe_error(&e))),
            }
        };
        if result.columns.is_empty() {
            return Ok(Exec::Affected(result.rows_affected));
        }
        let columns: Vec<Column> = result
            .columns
            .iter()
            .map(|c| Column::new(c.name.clone(), type_name(c.oracle_type, c.precision, c.scale)))
            .collect();
        let types: Vec<OracleType> = result.columns.iter().map(|c| c.oracle_type).collect();
        // fetch_more does not echo the cursor id; keep the one from the execute.
        let cursor_id = result.cursor_id;
        sink.set_columns(columns).await;
        'fetch: loop {
            for row in &result.rows {
                if !sink.accept() {
                    break 'fetch;
                }
                for (i, t) in types.iter().enumerate() {
                    let cell = match row.get(i) {
                        Some(v) => self.render(v, *t).await,
                        None => None,
                    };
                    sink.push(cell);
                }
                sink.end_row().await;
            }
            if !result.has_more_rows || cursor_id == 0 {
                break;
            }
            let cols = result.columns.clone();
            let next = {
                let _running = Running::start(&self.running);
                self.session.fetch_more(cursor_id, &cols, FETCH_BATCH).await
            };
            match next {
                Ok(mut next) => {
                    next.columns = cols;
                    result = next;
                }
                Err(e) => {
                    return Ok(Exec::Error(format!("{} (after {} rows)", describe_error(&e), sink.row_count())));
                }
            }
        }
        // The sink stopped (row limit) with rows left on the server: give the
        // cursor up, or it stays open until the session ends. Exhausted and
        // failed cursors are released by the driver.
        if result.has_more_rows {
            self.session.release_cursor(cursor_id).await;
        }
        Ok(Exec::Rows)
    }

    /// Whether both sessions still answer. The keep-alive ping goes through
    /// here, so the metadata session gets traffic too: pinging only the
    /// statement session left `meta` idle, and a firewall dropped it after
    /// ~10 minutes (the schema tree and inspector then failed).
    pub async fn ping(&self) -> bool {
        for c in [&self.session, &self.meta] {
            if c.is_closed() || c.ping().await.is_err() {
                return false;
            }
        }
        true
    }

    /// Cancels the running call with `ALTER SYSTEM CANCEL SQL` on the metadata
    /// session (needs ALTER SYSTEM, and the serial number read at connect).
    ///
    /// The vendored driver's `BreakHandle` (TNS break marker) is not used: on
    /// Oracle Free 23ai the server ignored the in-band INTERRUPT marker during
    /// DBMS_SESSION.SLEEP, and with an urgent byte added the session hung on
    /// the next call.
    pub async fn cancel(&self, tracer: &Tracer) -> Result<()> {
        if !self.running.load(Ordering::SeqCst) {
            tracer.record(Origin::Internal, "-- cancel", Instant::now(), Ok("nothing running".into()));
            return Ok(());
        }
        if self.sid_serial.is_empty() {
            return Err(anyhow!("cancel needs this session's serial number, which the server did not reveal (DBMS_DEBUG_JDWP is not available to this user)"));
        }
        // Oracle 18c+; requires ALTER SYSTEM privilege.
        let sql = format!("ALTER SYSTEM CANCEL SQL '{}'", self.sid_serial);
        let started = Instant::now();
        let r = self.meta.execute(&sql, &[]).await;
        tracer.record(Origin::Internal, &sql, started, r.as_ref().map(|_| "cancel requested".into()).map_err(describe_error));
        r.map(|_| ()).map_err(|e| anyhow!(describe_error(&e)))
    }

    pub(crate) async fn meta_query(&self, sql: &str, tracer: &Tracer) -> Result<Vec<Vec<Option<String>>>> {
        self.meta_query_with(sql, &[], tracer).await
    }

    /// [`Self::meta_query`] with bind values, one per placeholder occurrence
    /// (`:1`, `:2`, … in order). The dictionary queries bind the owner and
    /// table instead of quoting them in: one shared cursor for every table,
    /// so a table opened for the first time skips the hard parse (~1.1-1.5 s
    /// a query on podimpl, against ~0.1-0.3 s for a parsed one).
    async fn meta_query_with(&self, sql: &str, binds: &[&str], tracer: &Tracer) -> Result<Vec<Vec<Option<String>>>> {
        let started = Instant::now();
        let traced = traced_sql(sql, binds);
        let params: Vec<Value> = binds.iter().map(|b| Value::String((*b).to_string())).collect();
        let mut out = Vec::new();
        let mut result = match self.meta.query(sql, &params).await {
            Ok(r) => r,
            Err(e) => {
                let msg = describe_error(&e);
                tracer.record(Origin::Internal, &traced, started, Err(msg.clone()));
                return Err(anyhow!(msg)).context("loading schema");
            }
        };
        let cursor_id = result.cursor_id;
        loop {
            for row in &result.rows {
                out.push(
                    (0..result.columns.len())
                        .map(|i| row.get(i).filter(|v| !v.is_null()).map(|v| v.to_string()))
                        .collect(),
                );
            }
            if !result.has_more_rows || cursor_id == 0 {
                break;
            }
            if out.len() > 100_000 {
                // Stopping early: the cursor still has rows, so give it up.
                self.meta.release_cursor(cursor_id).await;
                break;
            }
            let cols = result.columns.clone();
            result = self.meta.fetch_more(cursor_id, &cols, FETCH_BATCH).await.map_err(|e| anyhow!(describe_error(&e)))?;
            result.columns = cols;
        }
        tracer.record(Origin::Internal, &traced, started, Ok(format!("{} rows", out.len())));
        Ok(out)
    }

    async fn meta_exec(&self, sql: &str, tracer: &Tracer) -> Result<()> {
        let started = Instant::now();
        let r = self.meta.execute(sql, &[]).await;
        tracer.record(Origin::Internal, sql, started, r.as_ref().map(|_| "done".into()).map_err(describe_error));
        r.map(|_| ()).map_err(|e| anyhow!(describe_error(&e)))
    }

    /// `EXPLAIN PLAN` on the metadata session (it inserts into PLAN_TABLE,
    /// which must not open a transaction on the user's session), then reads
    /// the rows for the tree and `DBMS_XPLAN.DISPLAY` for the raw text.
    pub async fn explain(&self, stmt: &str, tracer: &Tracer) -> Result<Plan> {
        let id = format!("jnana_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        self.meta_exec(&format!("EXPLAIN PLAN SET STATEMENT_ID = '{id}' FOR {stmt}"), tracer).await?;
        let result = async {
            let rows = self
                .meta_query(
                    &format!(
                        "SELECT id, parent_id, operation, options, object_owner, object_name, cardinality, cost,
       access_predicates, filter_predicates
FROM plan_table WHERE statement_id = '{id}' ORDER BY id"
                    ),
                    tracer,
                )
                .await?;
            let raw = self
                .meta_query(&format!("SELECT plan_table_output FROM TABLE(DBMS_XPLAN.DISPLAY('PLAN_TABLE', '{id}', 'TYPICAL'))"), tracer)
                .await?
                .into_iter()
                .map(|r| r.into_iter().next().flatten().unwrap_or_default())
                .collect::<Vec<_>>()
                .join("\n");
            crate::plan::parse_oracle(&rows, raw)
        }
        .await;
        // Always clean up, also when reading failed.
        let _ = self.meta_exec(&format!("DELETE FROM plan_table WHERE statement_id = '{id}'"), tracer).await;
        let _ = self.meta_exec("COMMIT", tracer).await;
        result
    }

    pub async fn list_objects(&self, tracer: &Tracer) -> Result<Vec<DbObject>> {
        // Only schemas not maintained by Oracle itself (12c+), so SYS & co stay out of the way.
        let sql = "SELECT t.owner, t.table_name, 'TABLE', t.num_rows, NULL
FROM all_tables t JOIN all_users u ON u.username = t.owner
WHERE u.oracle_maintained = 'N' AND t.nested = 'NO' AND t.secondary = 'N'
UNION ALL
SELECT v.owner, v.view_name, 'VIEW', NULL, NULL
FROM all_views v JOIN all_users u ON u.username = v.owner
WHERE u.oracle_maintained = 'N'
UNION ALL
SELECT m.owner, m.mview_name, 'MVIEW', NULL, NULL
FROM all_mviews m JOIN all_users u ON u.username = m.owner
WHERE u.oracle_maintained = 'N'
ORDER BY 1, 2";
        let rows = self.meta_query(sql, tracer).await?;
        Ok(rows
            .into_iter()
            .map(|r| DbObject {
                schema: r[0].clone().unwrap_or_default(),
                name: r[1].clone().unwrap_or_default(),
                kind: match r[2].as_deref() {
                    Some("VIEW") => ObjectKind::View,
                    Some("MVIEW") => ObjectKind::MaterializedView,
                    _ => ObjectKind::Table,
                },
                row_estimate: r[3].as_deref().and_then(|s| s.parse().ok()),
                size_bytes: None,
            })
            .collect())
    }

    /// The explorer and the inspector ask for the same table's columns at
    /// once when it is opened, and the metadata session runs them one after
    /// the other: calls within [`COLUMNS_SHARED_FOR`] share one read.
    pub async fn list_columns(&self, schema: &str, table: &str, tracer: &Tracer) -> Result<Vec<ColumnInfo>> {
        let cell = {
            let mut shared = self.columns_shared.lock();
            shared.retain(|_, (at, _)| at.elapsed() < COLUMNS_SHARED_FOR);
            shared
                .entry((schema.to_string(), table.to_string()))
                .or_insert_with(|| (Instant::now(), Arc::new(tokio::sync::OnceCell::new())))
                .1
                .clone()
        };
        cell.get_or_try_init(|| self.read_columns(schema, table, tracer)).await.cloned()
    }

    /// The dictionary is read with flat queries, not correlated subqueries:
    /// on a 19c with a large dictionary (podimpl, ~150k columns) a primary-key
    /// subquery per column cost ~200 ms a column (26 s for 107 columns). The
    /// primary and foreign key columns come from a materialized WITH (one
    /// read: ~1.2 s cold, ~0.25 s warm on podimpl), so the Columns tab marks
    /// them without reading the constraints.
    async fn read_columns(&self, schema: &str, table: &str, tracer: &Tracer) -> Result<Vec<ColumnInfo>> {
        let has_vc = self.has_default_vc;
        let default_column = if has_vc { "c.data_default_vc" } else { "NULL" };
        // An identity column's default is its internal sequence
        // ("ISEQ$$_171885".nextval): it is shown as an identity instead.
        let identity_column = if self.has_identity { "c.identity_column" } else { "NULL" };
        let not_identity = if self.has_identity { " AND c.identity_column = 'NO'" } else { "" };
        let sql = format!(
            "WITH keys AS (SELECT /*+ MATERIALIZE */ kc.column_name, k.constraint_type
  FROM all_constraints k JOIN all_cons_columns kc
    ON kc.owner = k.owner AND kc.constraint_name = k.constraint_name AND kc.table_name = k.table_name
  WHERE k.owner = :1 AND k.table_name = :2 AND k.constraint_type IN ('P', 'R'))
SELECT c.column_name,
       c.data_type, c.char_length, c.char_used, c.data_length, c.data_precision, c.data_scale,
       c.nullable,
       (SELECT 'Y' FROM keys WHERE keys.column_name = c.column_name AND keys.constraint_type = 'P' AND ROWNUM = 1),
       {default_column},
       c.default_length,
       (SELECT 'Y' FROM keys WHERE keys.column_name = c.column_name AND keys.constraint_type = 'R' AND ROWNUM = 1),
       {identity_column}
FROM all_tab_columns c
WHERE c.owner = :3 AND c.table_name = :4
ORDER BY c.column_id"
        );
        let rows = self.meta_query_with(&sql, &[schema, table, schema, table], tracer).await?;
        // Before 23ai the default is only in the LONG DATA_DEFAULT, which comes
        // a row per round trip; read it just for the columns that have one.
        let mut defaults: HashMap<String, String> = HashMap::new();
        let identity = |r: &[Option<String>]| r[12].as_deref() == Some("YES");
        let any_default = rows.iter().any(|r| r[10].as_deref().is_some_and(|n| n != "0") && !identity(r));
        if !has_vc && any_default {
            let rows = self
                .meta_query_with(
                    &format!(
                        "SELECT c.column_name, c.data_default FROM all_tab_columns c
WHERE c.owner = :1 AND c.table_name = :2 AND c.default_length > 0{not_identity}"
                    ),
                    &[schema, table],
                    tracer,
                )
                .await?;
            for r in rows {
                if let [Some(name), Some(default)] = &r[..] {
                    defaults.insert(name.clone(), default.clone());
                }
            }
        }
        Ok(rows
            .into_iter()
            .map(|r| {
                let name = r[0].clone().unwrap_or_default();
                let default = if identity(&r) {
                    Some("GENERATED AS IDENTITY".to_string())
                } else {
                    r[9].clone().or_else(|| defaults.remove(&name))
                };
                let n = |i: usize| r[i].as_deref().and_then(|v| v.parse::<i64>().ok());
                ColumnInfo {
                    primary_key: r[8].as_deref() == Some("Y"),
                    foreign_key: r[11].as_deref() == Some("Y"),
                    data_type: column_type(
                        r[1].as_deref().unwrap_or_default(),
                        n(2),
                        r[3].as_deref() == Some("C"),
                        n(4),
                        n(5),
                        n(6),
                    ),
                    nullable: r[7].as_deref() == Some("Y"),
                    default: default.map(|d| d.trim().to_string()),
                    name,
                }
            })
            .collect())
    }

    /// Columns, indexes and constraints from the `ALL_*` views, the DDL from
    /// `DBMS_METADATA.GET_DDL`. Sizes come from `USER_SEGMENTS`, so only for
    /// the user's own tables; row counts are the optimizer statistics. The
    /// inspector reads these parts one at a time, as their tabs are opened.
    pub async fn table_details(&self, schema: &str, name: &str, kind: ObjectKind, tracer: &Tracer) -> Result<TableDetails> {
        let (columns, row_estimate) = self.columns_part(schema, name, tracer).await?;
        let constraints = self.constraints_part(schema, name, tracer).await?;
        let (indexes, size_bytes) = self.indexes_part(schema, name, tracer).await?;
        let ddl = self.ddl(schema, name, kind, tracer).await.map_err(|e| format!("{e:#}"));
        Ok(TableDetails {
            schema: schema.to_string(),
            name: name.to_string(),
            kind,
            columns,
            indexes,
            constraints,
            ddl,
            row_estimate,
            size_bytes,
        })
    }

    // Each part is flat queries, joined here: correlated subqueries per row
    // took ~7 s each for indexes and constraints on podimpl, and every extra
    // query waits its turn on the one metadata session.

    /// The columns (with their key marks) and the optimizer's row count.
    pub async fn columns_part(&self, schema: &str, name: &str, tracer: &Tracer) -> Result<(Vec<ColumnInfo>, Option<i64>)> {
        let columns = self.list_columns(schema, name, tracer).await?;
        let row_estimate = self
            .meta_query_with("SELECT num_rows FROM all_tables WHERE owner = :1 AND table_name = :2", &[schema, name], tracer)
            .await?
            .into_iter()
            .next()
            .and_then(|r| r.into_iter().next().flatten())
            .and_then(|v| v.parse().ok());
        Ok((columns, row_estimate))
    }

    /// The constraints with their columns, and for foreign keys the columns
    /// they reference.
    pub async fn constraints_part(&self, schema: &str, name: &str, tracer: &Tracer) -> Result<Vec<ConstraintInfo>> {
        // Constraints with their columns, one row per column.
        // SEARCH_CONDITION_VC is 12.2+; earlier servers only have the LONG column.
        let constraints_sql = |condition: &str| {
            format!(
                "SELECT c.constraint_name, c.constraint_type, c.r_owner, c.r_constraint_name,
       c.delete_rule, c.index_owner, c.index_name, {condition}, cc.column_name
FROM all_constraints c
LEFT JOIN all_cons_columns cc
  ON cc.owner = c.owner AND cc.constraint_name = c.constraint_name AND cc.table_name = c.table_name
WHERE c.owner = :1 AND c.table_name = :2 AND c.constraint_type IN ('P', 'U', 'R', 'C')
ORDER BY DECODE(c.constraint_type, 'P', 0, 'U', 1, 'R', 2, 3), c.constraint_name, cc.position"
            )
        };
        let binds = [schema, name];
        let cons_rows = match self.meta_query_with(&constraints_sql("c.search_condition_vc"), &binds, tracer).await {
            Ok(rows) => rows,
            Err(_) => self.meta_query_with(&constraints_sql("NULL"), &binds, tracer).await?,
        };
        // One row per constraint (as ordered), its columns gathered.
        let mut cons: Vec<Vec<Option<String>>> = Vec::new();
        let mut cons_columns: HashMap<String, Vec<String>> = HashMap::new();
        for mut r in cons_rows {
            let column = r.pop().flatten();
            let constraint = r[0].clone().unwrap_or_default();
            if cons.last().is_none_or(|last| last[0] != r[0]) {
                cons.push(r);
            }
            if let Some(column) = column {
                cons_columns.entry(constraint).or_default().push(column);
            }
        }
        // Referenced keys (owner, constraint) -> (table, columns), only when
        // there are foreign keys.
        let mut referenced: HashMap<(String, String), (String, Vec<String>)> = HashMap::new();
        if cons.iter().any(|r| r[1].as_deref() == Some("R")) {
            for r in self
                .meta_query_with(
                    "SELECT rc.owner, rc.constraint_name, rc.table_name, rc.column_name FROM all_cons_columns rc
WHERE (rc.owner, rc.constraint_name) IN (SELECT c.r_owner, c.r_constraint_name FROM all_constraints c
  WHERE c.owner = :1 AND c.table_name = :2 AND c.constraint_type = 'R')
ORDER BY rc.owner, rc.constraint_name, rc.position",
                    &binds,
                    tracer,
                )
                .await?
            {
                if let [Some(owner), Some(constraint), Some(table), Some(column)] = &r[..] {
                    referenced
                        .entry((owner.clone(), constraint.clone()))
                        .or_insert_with(|| (table.clone(), Vec::new()))
                        .1
                        .push(column.clone());
                }
            }
        }
        let q = |s: &str| quote_ident(s, Engine::Oracle);
        Ok(cons
            .into_iter()
            .filter_map(|r| {
                let name = r[0].clone().unwrap_or_default();
                let columns: Vec<String> = cons_columns.remove(&name).unwrap_or_default();
                let quoted = columns.iter().map(|c| q(c)).collect::<Vec<_>>().join(", ");
                let condition = r[7].clone().unwrap_or_default();
                let (kind, references, on_delete, definition) = match r[1].as_deref() {
                    Some("P") => (ConstraintKind::PrimaryKey, None, None, format!("PRIMARY KEY ({quoted})")),
                    Some("U") => (ConstraintKind::Unique, None, None, format!("UNIQUE ({quoted})")),
                    Some("R") => {
                        let r_owner = r[2].clone().unwrap_or_default();
                        let (table, ref_cols) = referenced
                            .get(&(r_owner.clone(), r[3].clone().unwrap_or_default()))
                            .cloned()
                            .unwrap_or_default();
                        let table = if !r_owner.is_empty() && r_owner != schema {
                            format!("{}.{}", q(&r_owner), q(&table))
                        } else {
                            q(&table)
                        };
                        let references = format!("{table}({})", ref_cols.join(", "));
                        let rule = r[4].clone();
                        let cols: Vec<String> = columns.iter().map(|c| q(c)).collect();
                        let def = inspect::foreign_key_definition(&cols, &references, rule.as_deref());
                        (ConstraintKind::ForeignKey, Some(references), rule, def)
                    }
                    // NOT NULL is shown on the column, not as a constraint.
                    Some("C") if is_not_null_check(&condition) => return None,
                    Some("C") => (ConstraintKind::Check, None, None, format!("CHECK ({condition})")),
                    _ => (ConstraintKind::Other, None, None, String::new()),
                };
                Some(ConstraintInfo { name, kind, columns, definition, references, on_delete })
            })
            .collect())
    }

    /// The indexes with their columns (the primary key's marked) and sizes,
    /// and the table's size including its indexes.
    pub async fn indexes_part(&self, schema: &str, name: &str, tracer: &Tracer) -> Result<(Vec<IndexInfo>, Option<i64>)> {
        // Indexes with their columns, one row per column; the primary key's
        // index from a materialized WITH, so the constraints need not be read
        // (~1.35 s cold, ~0.4 s warm on podimpl).
        let idx_rows = self
            .meta_query_with(
                "WITH pkx AS (SELECT /*+ MATERIALIZE */ k.index_owner, k.index_name FROM all_constraints k
  WHERE k.owner = :1 AND k.table_name = :2 AND k.constraint_type = 'P')
SELECT i.owner, i.index_name, i.uniqueness, i.index_type,
       (SELECT 'Y' FROM pkx WHERE pkx.index_name = i.index_name AND NVL(pkx.index_owner, i.owner) = i.owner AND ROWNUM = 1),
       ic.column_position, ic.column_name, ic.descend
FROM all_indexes i
LEFT JOIN all_ind_columns ic
  ON ic.index_owner = i.owner AND ic.index_name = i.index_name
 AND ic.table_owner = i.table_owner AND ic.table_name = i.table_name
WHERE i.table_owner = :3 AND i.table_name = :4 AND i.index_type <> 'LOB'
ORDER BY i.index_name, i.owner, ic.column_position",
                &[schema, name, schema, name],
                tracer,
            )
            .await?;
        // A function-based index (DESC columns too) lists hidden SYS_NC…$
        // columns: the expressions come from ALL_IND_EXPRESSIONS, a LONG read
        // only when there is such an index.
        let mut expressions: HashMap<(String, String, String), String> = HashMap::new();
        if idx_rows.iter().any(|r| r[3].as_deref().is_some_and(|t| t.starts_with("FUNCTION-BASED"))) {
            for r in self
                .meta_query_with(
                    "SELECT e.index_owner, e.index_name, e.column_position, e.column_expression FROM all_ind_expressions e
WHERE e.table_owner = :1 AND e.table_name = :2",
                    &[schema, name],
                    tracer,
                )
                .await?
            {
                if let [Some(owner), Some(index), Some(position), Some(expression)] = &r[..] {
                    expressions.insert((owner.clone(), index.clone(), position.clone()), expression.clone());
                }
            }
        }
        let mut idx: Vec<Vec<Option<String>>> = Vec::new();
        let mut idx_columns: HashMap<(String, String), Vec<String>> = HashMap::new();
        for mut r in idx_rows {
            let descend = r.pop().flatten();
            let column = r.pop().flatten();
            let position = r.pop().flatten();
            let key = (r[0].clone().unwrap_or_default(), r[1].clone().unwrap_or_default());
            let expression = position.and_then(|p| expressions.remove(&(key.0.clone(), key.1.clone(), p)));
            if idx.last().is_none_or(|last| last[0] != r[0] || last[1] != r[1]) {
                idx.push(r);
            }
            if let Some(column) = expression.map(|e| index_expression(&e)).or(column) {
                let column = if descend.as_deref() == Some("DESC") { format!("{column} DESC") } else { column };
                idx_columns.entry(key).or_default().push(column);
            }
        }

        // Sizes from USER_SEGMENTS, so only for the user's own table and
        // indexes; looked up by name (with a subquery on USER_INDEXES the
        // query took 1-2 s on podimpl). The table's size includes its indexes.
        let user = self.user.as_str();
        let mut sizes: HashMap<String, i64> = HashMap::new();
        let own_indexes: Vec<&str> =
            idx.iter().filter(|r| r[0].as_deref() == Some(user)).filter_map(|r| r[1].as_deref()).collect();
        if schema == user {
            // One placeholder per name: tables with as many indexes share a cursor.
            let segments: Vec<&str> = std::iter::once(name).chain(own_indexes.iter().copied()).collect();
            let placeholders = (1..=segments.len()).map(|i| format!(":{i}")).collect::<Vec<_>>().join(", ");
            for r in self
                .meta_query_with(
                    &format!(
                        "SELECT segment_name, SUM(bytes) FROM user_segments WHERE segment_name IN ({placeholders}) GROUP BY segment_name"
                    ),
                    &segments,
                    tracer,
                )
                .await?
            {
                if let [Some(segment), Some(bytes)] = &r[..] {
                    if let Ok(bytes) = bytes.parse() {
                        sizes.insert(segment.clone(), bytes);
                    }
                }
            }
        }
        let size_bytes = sizes.contains_key(name).then(|| {
            sizes[name] + own_indexes.iter().filter_map(|i| sizes.get(*i)).sum::<i64>()
        });
        let mut indexes: Vec<IndexInfo> = idx
            .into_iter()
            .map(|r| {
                let owner = r[0].clone().unwrap_or_default();
                let name = r[1].clone().unwrap_or_default();
                let key = (owner, name);
                IndexInfo {
                    unique: r[2].as_deref() == Some("UNIQUE"),
                    method: r[3].clone(),
                    columns: idx_columns.remove(&key).unwrap_or_default().join(", "),
                    primary: r[4].as_deref() == Some("Y"),
                    size_bytes: if key.0 == user { sizes.get(&key.1).copied() } else { None },
                    name: key.1,
                }
            })
            .collect();
        indexes.sort_by_key(|i| !i.primary);
        Ok((indexes, size_bytes))
    }

    /// `DBMS_METADATA.GET_DDL` without storage clauses, with terminators.
    pub async fn ddl(&self, schema: &str, name: &str, kind: ObjectKind, tracer: &Tracer) -> Result<String> {
        self.ddl_transforms
            .get_or_try_init(|| async {
                self.meta_exec(
                    "BEGIN
  DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'SEGMENT_ATTRIBUTES', FALSE);
  DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'SQLTERMINATOR', TRUE);
END;",
                    tracer,
                )
                .await
            })
            .await?;
        let object_type = match kind {
            ObjectKind::Table => "TABLE",
            ObjectKind::View => "VIEW",
            ObjectKind::MaterializedView => "MATERIALIZED_VIEW",
        };
        let sql = format!("SELECT DBMS_METADATA.GET_DDL('{object_type}', :1, :2) FROM dual");
        let traced = traced_sql(&sql, &[name, schema]);
        let started = Instant::now();
        let params = [Value::String(name.to_string()), Value::String(schema.to_string())];
        let result = match self.meta.query(&sql, &params).await {
            Ok(r) => r,
            Err(e) => {
                let msg = describe_error(&e);
                tracer.record(Origin::Internal, &traced, started, Err(msg.clone()));
                return Err(anyhow!(msg));
            }
        };
        let value = result.rows.first().and_then(|r| r.get(0)).cloned();
        let text = match value {
            Some(Value::Lob(LobValue::Locator(loc))) => self.meta.read_clob(&loc).await.map_err(|e| anyhow!(describe_error(&e)))?,
            Some(Value::Lob(LobValue::Inline(b))) => String::from_utf8_lossy(&b).into_owned(),
            Some(Value::String(s)) => s,
            Some(v) if !v.is_null() => v.to_string(),
            _ => String::new(),
        };
        tracer.record(Origin::Internal, &traced, started, Ok("1 row".into()));
        Ok(text.trim().to_string())
    }

    pub async fn close(&self) {
        let _ = self.session.close().await;
        let _ = self.meta.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_shows_the_bind_values_on_the_first_line() {
        assert_eq!(
            traced_sql("SELECT num_rows FROM all_tables\nWHERE owner = :1 AND table_name = :2", &["APP", "O'BRIEN"]),
            "SELECT num_rows FROM all_tables  -- 'APP', 'O''BRIEN'\nWHERE owner = :1 AND table_name = :2"
        );
        assert_eq!(traced_sql("SELECT 1 FROM dual WHERE :1 = 'x'", &["x"]), "SELECT 1 FROM dual WHERE :1 = 'x'  -- 'x'");
        assert_eq!(traced_sql("SELECT 1 FROM dual", &[]), "SELECT 1 FROM dual");
    }

    #[test]
    fn column_types_read_as_ddl_writes_them() {
        // (data_type, char_length, char semantics, data_length, precision, scale)
        let cases: &[(&str, Option<i64>, bool, Option<i64>, Option<i64>, Option<i64>, &str)] = &[
            ("VARCHAR2", Some(100), true, Some(400), None, None, "VARCHAR2(100 CHAR)"),
            ("VARCHAR2", Some(100), false, Some(100), None, None, "VARCHAR2(100)"),
            ("CHAR", Some(1), true, Some(4), None, None, "CHAR(1 CHAR)"),
            ("NVARCHAR2", Some(50), true, Some(100), None, None, "NVARCHAR2(50)"),
            ("RAW", Some(0), false, Some(16), None, None, "RAW(16)"),
            ("NUMBER", Some(0), false, Some(22), Some(10), Some(2), "NUMBER(10,2)"),
            ("NUMBER", Some(0), false, Some(22), Some(19), Some(0), "NUMBER(19,0)"),
            ("NUMBER", Some(0), false, Some(22), None, Some(0), "NUMBER(*,0)"),
            ("NUMBER", Some(0), false, Some(22), None, None, "NUMBER"),
            ("FLOAT", Some(0), false, Some(22), Some(126), None, "FLOAT(126)"),
            ("DATE", Some(0), false, Some(7), None, None, "DATE"),
            ("TIMESTAMP(6)", Some(0), false, Some(11), None, Some(6), "TIMESTAMP(6)"),
        ];
        for &(t, chars, semantics, bytes, p, s, want) in cases {
            assert_eq!(column_type(t, chars, semantics, bytes, p, s), want);
        }
    }

    #[test]
    fn index_expressions_show_plain_columns_by_name() {
        assert_eq!(index_expression("\"SUBMITTED_AT\""), "SUBMITTED_AT");
        assert_eq!(index_expression("SYS_EXTRACT_UTC(\"SUBMITTED_AT\")"), "SYS_EXTRACT_UTC(\"SUBMITTED_AT\")");
        assert_eq!(
            index_expression("CASE \"ACTIVE\" WHEN 1 THEN \"NETWORK\" END "),
            "CASE \"ACTIVE\" WHEN 1 THEN \"NETWORK\" END"
        );
        assert_eq!(index_expression("UPPER(\"A\")||\"B\""), "UPPER(\"A\")||\"B\"");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rejected_logon_reads_as_ora_01017() {
        let p = ConnectionProfile::new(crate::Engine::Oracle);
        for e in [
            oracle_rs::Error::InvalidCredentials,
            oracle_rs::Error::AuthenticationFailed("Server sent MARKER - authentication rejected".into()),
        ] {
            let msg = describe_error(&e);
            assert!(msg.starts_with("ORA-01017"), "{msg}");
            assert_eq!(crate::connect::classify(&p, &msg).kind, crate::ConnectErrorKind::AuthFailed);
        }
    }
}
