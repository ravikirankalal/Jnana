//! Oracle via `oracle-rs`, a pure-Rust implementation of the TNS wire protocol —
//! no Instant Client needed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{Result, anyhow};
use oracle_rs::types::{OracleVector, VectorData};
use oracle_rs::{ColumnInfo, Config, Connection, ImplicitResult, LobData, LobValue, OracleType, Row, Value};

use super::zone::LocalTimes;
use crate::bind::Bind;
use crate::{
    connect::Endpoint,
    Column, ConnectionProfile, Engine, Exec, Origin, ResultSet, ServerInfo, Tracer,
    sql::quote_literal,
    stream::{MoreResult, Sink},
};

/// Limit for opening one session (TCP, TLS, handshake, logon). Longer than the
/// driver's 10 s default, since a busy server can take a while to start the
/// session's process; without a limit a stalled server left "connecting" forever.
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Idle time before TCP keep-alive probes start on a session's socket: with
/// the driver's 3 probes 5 s apart, a dead link is noticed within ~30 s,
/// as on Postgres and MySQL (their vendored drivers).
const TCP_KEEPALIVE: std::time::Duration = std::time::Duration::from_secs(15);

/// One Oracle user session. Schema reads run on the metadata lane
/// (`meta::oracle`), cancel on the control lane (`control`).
pub struct OraSession {
    session: Connection,
    /// `sid,serial` for the control lane (see `control`); empty when the serial
    /// could not be read (DBMS_DEBUG_JDWP not available).
    sid_serial: String,
    /// The session's auditing id (`V$SESSION.AUDSID`), by which the control
    /// lane finds it again before a cancel; `None` where there is none.
    audsid: Option<u64>,
    /// The instance the session is on, which a cancel names (RAC: its sid
    /// and serial are another session's on another instance).
    instance: Option<u32>,
    /// A call is in flight on `session` (a break is only sent then).
    running: AtomicBool,
    /// The call in flight is a fetch of rows: a stop asked now takes effect
    /// when it returns.
    fetching: AtomicBool,
    /// A Cancel was asked for while the statement runs: no further call is
    /// made for it. Between calls nothing runs on the server, where nothing
    /// can cancel it either.
    stop_asked: AtomicBool,
    /// How to open another connection, for the time zone regions' names, and
    /// those names once asked.
    again: (ConnectionProfile, Endpoint),
    regions: tokio::sync::OnceCell<std::collections::HashMap<u16, String>>,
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

pub(crate) const FETCH_BATCH: u32 = 500;
/// A result's batches start this small, so rows show on a slow link, and
/// double up to [`FETCH_BATCH`] while each comes within [`QUICK_FETCH`].
const FIRST_FETCH_BATCH: u32 = 100;
/// A LOB is read through its locator this many units at a time.
const LOB_PIECE: u64 = 128 << 10;
const QUICK_FETCH: std::time::Duration = std::time::Duration::from_millis(200);

fn type_name(t: OracleType, precision: i16, scale: i16) -> String {
    match t {
        OracleType::Varchar => "VARCHAR2".into(),
        OracleType::Number if precision > 0 => format!("NUMBER({precision},{scale})"),
        OracleType::Number => "NUMBER".into(),
        OracleType::BinaryInteger => "BINARY_INTEGER".into(),
        OracleType::Long => "LONG".into(),
        OracleType::Rowid => "ROWID".into(),
        OracleType::Urowid => "UROWID".into(),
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
        OracleType::Unknown => "UNKNOWN".into(),
    }
}

/// A result column as the grid shows it.
fn column(c: &ColumnInfo) -> Column {
    let name = type_name(c.oracle_type, c.precision, c.scale);
    // The national character set's types (charset form 2) have their own names.
    let national = c.csfrm == 2 && matches!(c.oracle_type, OracleType::Char | OracleType::Varchar | OracleType::Clob);
    Column::new(c.name.clone(), if national { format!("N{name}") } else { name })
}

/// What a column's values are read by.
struct CellType {
    oracle_type: OracleType,
    /// A TIMESTAMP's fractional-second precision.
    scale: i16,
    /// An object column's type, to name what isn't shown.
    object: Option<String>,
}

impl CellType {
    fn of(c: &ColumnInfo) -> Self {
        Self { oracle_type: c.oracle_type, scale: c.scale, object: c.type_name.clone() }
    }
}

/// A dense vector as Oracle reads it back, `[1.5,-2,0]`; `None` for a sparse
/// one.
fn vector_text(vector: &OracleVector) -> Option<String> {
    use oracle_rs::types::{binary_double_text, binary_float_text};
    let OracleVector::Dense(data) = vector else { return None };
    let items: Vec<String> = match data {
        VectorData::Float32(v) => v.iter().map(|&x| binary_float_text(x)).collect(),
        VectorData::Float64(v) => v.iter().map(|&x| binary_double_text(x)).collect(),
        VectorData::Int8(v) => v.iter().map(i8::to_string).collect(),
        VectorData::Binary(v) => v.iter().map(u8::to_string).collect(),
    };
    Some(format!("[{}]", items.join(",")))
}

/// A TIMESTAMP value as `YYYY-MM-DD HH24:MI:SS[.F…][ ±TZH:TZM]`, with as
/// many fractional digits as the column's precision (`scale`), as SQL*Plus
/// shows them with `FF`. Out of range: 6, or 9 when there are nanoseconds.
/// Never shortened: it is what keys, filters and exports write back.
pub(crate) fn timestamp_text(ts: &oracle_rs::types::OracleTimestamp, scale: i16) -> String {
    let fraction = format!("{:06}{:03}", ts.microsecond, ts.nanos_past_micro);
    let declared = if (0..=9).contains(&scale) { scale as usize } else { 6 };
    // Digits the value has are written, whatever the column was said to hold.
    let digits = declared.max(fraction.trim_end_matches('0').len());
    // A year before Christ has its sign and four digits (SYYYY).
    let sign = if ts.year < 0 { "-" } else { "" };
    let year = ts.year.unsigned_abs();
    let mut s = format!("{sign}{year:04}-{:02}-{:02} {:02}:{:02}:{:02}", ts.month, ts.day, ts.hour, ts.minute, ts.second);
    if digits > 0 {
        s.push('.');
        s.push_str(&fraction[..digits]);
    }
    if ts.has_timezone() {
        let total = i32::from(ts.tz_hour_offset) * 60 + i32::from(ts.tz_minute_offset);
        s.push_str(&format!(" {}{:02}:{:02}", if total < 0 { '-' } else { '+' }, total.abs() / 60, total.abs() % 60));
    }
    s
}

/// Server errors as Oracle prints them (`ORA-00942: table or view ... does not
/// exist`), without the driver repeating the code.
pub(crate) fn describe_error(e: &oracle_rs::Error) -> String {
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
        // Where a REDIRECT led, in the driver's words.
        oracle_rs::Error::ConnectionRedirected { address } => address.clone(),
        oracle_rs::Error::ConnectionRefused { error_code: Some(code), .. } => {
            format!("ORA-{code:05}: the listener refused the connection.")
        }
        // The sign-in failed in the driver, with no error of the server's:
        // no ORA code is put to it.
        oracle_rs::Error::AuthenticationFailed(detail) => format!("The sign-in didn't complete: {detail}."),
        oracle_rs::Error::ConnectionTimeout(limit) => format!(
            "Connecting timed out after {} s: the server did not complete the connection in time. It may be unreachable or overloaded.",
            limit.as_secs()
        ),
        other => other.to_string(),
    }
}

/// The SQL as the activity log shows it: the bind values follow the first
/// line as a comment, so a one-line log still says which table was read.
pub(crate) fn traced_sql(sql: &str, binds: &[&str]) -> String {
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
pub(crate) fn column_type(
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
        ("RAW" | "UROWID", ..) if data_length.is_some() => format!("{data_type}({})", data_length.unwrap_or_default()),
        ("NUMBER", Some(p), Some(s)) => format!("NUMBER({p},{s})"),
        ("NUMBER", Some(p), None) => format!("NUMBER({p})"),
        ("NUMBER", None, Some(s)) => format!("NUMBER(*,{s})"),
        ("FLOAT", Some(p), _) => format!("FLOAT({p})"),
        _ => data_type.to_string(),
    }
}

/// An index expression as the Indexes tab lists it: a DESC column is stored
/// as the expression `"COL"`, shown as the plain name like other columns.
pub(crate) fn index_expression(expression: &str) -> String {
    let e = expression.trim();
    match e.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
        Some(name) if !name.contains('"') => name.to_string(),
        _ => e.to_string(),
    }
}

/// A generated `"COL" IS NOT NULL` check: Oracle's way of storing NOT NULL.
pub(crate) fn is_not_null_check(condition: &str) -> bool {
    let c = condition.trim();
    c.ends_with(" IS NOT NULL") && !c.contains(" AND ") && !c.contains(" OR ") && c.matches('"').count() <= 2
}

/// An anonymous PL/SQL block or a `CALL`, whose row count is the server's
/// fixed 1 for a call.
fn plsql_call(stmt: &str) -> bool {
    (crate::console::is_plsql(stmt) && !crate::sql::first_keyword(stmt).eq_ignore_ascii_case("CREATE"))
        || crate::sql::first_keyword(stmt).eq_ignore_ascii_case("CALL")
}

impl OraSession {
    /// `p` has its TNS alias resolved (see `connect::resolve`): `database` is
    /// the service name or SID that `connect_by` says.
    pub(crate) async fn open(p: &ConnectionProfile, ep: &Endpoint) -> Result<Connection> {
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
            .tcp_keepalive(Some(TCP_KEEPALIVE))
            // Breaks by urgent data, while they are being tried: never through
            // an SSH tunnel, whose channel carries none (TLS rules it out in
            // the driver). The driver falls back by itself where the check
            // of it gets nowhere.
            .out_of_band(crate::control::oracle_break_trusted() && ep.dial.is_none())
            // A tunnel forwards to the one address it was opened for; its
            // last hop reaches whatever else a listener names.
            .follow_redirects(ep.dial.is_none() || ep.onward.is_some());
        if let Some(onward) = ep.onward.clone() {
            cfg = cfg.redirect_via(oracle_rs::Via(std::sync::Arc::new(move |host: String, port: u16| -> oracle_rs::ViaFuture {
                Box::pin(onward.clone().forward(host, port))
            })));
        }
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
        let session = Self::open(p, ep).await?;
        // The serial number comes from DBMS_DEBUG_JDWP, which PUBLIC may execute
        // by default, rather than v$session, which most application users
        // cannot read: that cost every connect a logged ORA-00942. The fallback
        // is for databases that revoked the package from PUBLIC.
        let sql = "SELECT SYS_CONTEXT('USERENV', 'CON_NAME'), USER, SYS_CONTEXT('USERENV', 'SID'),
       DBMS_DEBUG_JDWP.CURRENT_SESSION_SERIAL, SYS_CONTEXT('USERENV', 'SESSIONID'), SYS_CONTEXT('USERENV', 'INSTANCE')
FROM dual";
        let started = Instant::now();
        let (db, user, sid, serial, audsid, instance) = match session.query(sql, &[]).await {
            Ok(r) => {
                tracer.record(Origin::Internal, sql, started, Ok("1 row".into()));
                let row = r.rows.first();
                let g = |i| row.and_then(|r| r.get(i)).filter(|v| !v.is_null()).map(|v| v.to_string()).unwrap_or_default();
                (g(0), g(1), g(2), g(3), g(4), g(5))
            }
            Err(e) => {
                tracer.record(Origin::Internal, sql, started, Err(describe_error(&e)));
                let fallback = "SELECT SYS_CONTEXT('USERENV', 'CON_NAME'), USER, SYS_CONTEXT('USERENV', 'SID'), SYS_CONTEXT('USERENV', 'SESSIONID'), SYS_CONTEXT('USERENV', 'INSTANCE') FROM dual";
                let started = Instant::now();
                let r = session.query(fallback, &[]).await.map_err(|e| anyhow!(describe_error(&e)))?;
                tracer.record(Origin::Internal, fallback, started, Ok("1 row".into()));
                let row = r.rows.first();
                let g = |i| row.and_then(|r| r.get(i)).map(|v| v.to_string()).unwrap_or_default();
                (g(0), g(1), g(2), String::new(), g(3), g(4))
            }
        };
        // 0 is every internal session's and 4294967295 SYS's: neither finds
        // this one.
        let audsid = audsid.parse::<u64>().ok().filter(|n| *n != 0 && *n != u64::from(u32::MAX));
        let instance = instance.parse::<u32>().ok();
        let server = session.server_info().await;
        // The driver leaves its version empty: read it from the server
        // (PRODUCT_COMPONENT_VERSION is PUBLIC), so the major version that
        // picks dictionary columns and the cancel path is known.
        let server_version = if server.version.is_empty() {
            let sql = "SELECT version FROM product_component_version WHERE product LIKE 'Oracle%' AND ROWNUM = 1";
            let started = Instant::now();
            match session.query(sql, &[]).await {
                Ok(r) => {
                    tracer.record(Origin::Internal, sql, started, Ok("1 row".into()));
                    r.rows.first().and_then(|r| r.get(0)).filter(|v| !v.is_null()).map(|v| v.to_string()).unwrap_or_default()
                }
                Err(e) => {
                    tracer.record(Origin::Internal, sql, started, Err(describe_error(&e)));
                    String::new()
                }
            }
        } else {
            server.version.clone()
        };
        let version = if server_version.is_empty() { "Oracle".to_string() } else { format!("Oracle {server_version}") };
        let sid_serial = if serial.is_empty() { String::new() } else { format!("{sid},{serial}") };
        let info = ServerInfo {
            version,
            current_database: db,
            // A new session's schema is its user's; the session reads the
            // real one right after it opens (a logon trigger may change it).
            current_schema: user.clone(),
            current_user: user.clone(),
            session_id: if sid_serial.is_empty() { sid } else { sid_serial.clone() },
        };
        let backend = Self {
            session,
            sid_serial,
            audsid,
            instance,
            running: AtomicBool::new(false),
            fetching: AtomicBool::new(false),
            stop_asked: AtomicBool::new(false),
            again: (p.clone(), ep.clone()),
            regions: tokio::sync::OnceCell::new(),
        };
        Ok((backend, info))
    }

    /// The time zone regions' names, asked once, on a connection of its own.
    async fn region_names(&self) -> &std::collections::HashMap<u16, String> {
        self.regions
            .get_or_init(|| async {
                let ask = async {
                    let (p, ep) = &self.again;
                    let other = Self::open(p, ep).await.ok()?;
                    let names = super::regions::read(&other).await;
                    let _ = other.close().await;
                    Some(names)
                };
                tokio::time::timeout(CONNECT_TIMEOUT, ask).await.ok().flatten().unwrap_or_default()
            })
            .await
    }

    /// Learns how to show the local timestamps of `rows`.
    async fn localize(&self, rows: &[Row], types: &[CellType], zones: &mut LocalTimes) {
        let mut values = Vec::new();
        for (i, _) in types.iter().enumerate().filter(|(_, t)| t.oracle_type == OracleType::TimestampLtz) {
            values.extend(rows.iter().filter_map(|row| match row.get(i) {
                Some(Value::Timestamp(ts)) => Some(ts),
                _ => None,
            }));
        }
        zones.read(&self.session, &values).await;
    }

    /// A row's cells as text, by each column's type; `zones` has read its
    /// local timestamps.
    async fn cells(&self, row: &Row, types: &[CellType], zones: &LocalTimes, max: crate::ValueMax) -> Vec<Option<Box<str>>> {
        let mut cells = Vec::with_capacity(types.len());
        for (i, t) in types.iter().enumerate() {
            cells.push(match row.get(i) {
                Some(Value::Timestamp(ts)) if t.oracle_type == OracleType::TimestampLtz => Some(match zones.local(ts) {
                    Some((local, None)) => timestamp_text(&local, t.scale).into(),
                    Some((local, Some(offset))) => format!("{} {offset}", timestamp_text(&local, t.scale)).into(),
                    None => crate::undecodable("TIMESTAMP WITH LOCAL TIME ZONE: the session's zone couldn't be read").into(),
                }),
                // A zoned value at +00:00 says so: written back without it,
                // the session's zone would be taken.
                Some(Value::Timestamp(ts)) if t.oracle_type == OracleType::TimestampTz && !ts.has_timezone() => {
                    Some(format!("{} +00:00", timestamp_text(ts, t.scale)).into())
                }
                Some(Value::Timestamp(ts)) => Some(timestamp_text(ts, t.scale).into()),
                Some(v) => self.render(v, t, max).await,
                None => None,
            });
        }
        cells
    }

    /// One value as text. A value this can't show is said to be so in angle
    /// brackets, never given as something it isn't.
    async fn render(&self, v: &Value, column: &CellType, max: crate::ValueMax) -> Option<Box<str>> {
        let hex = |bytes: &[u8]| crate::bytes_text("", bytes, max);
        let t = column.oracle_type;
        Some(match v {
            Value::Null | Value::Lob(LobValue::Null) => return None,
            Value::String(s) => match s.strip_prefix(oracle_rs::REGION_MARK) {
                Some(value) => super::regions::shown(value, self.region_names().await).into(),
                None => s.as_str().into(),
            },
            Value::Bytes(_) | Value::Collection(_) if t == OracleType::Object => {
                crate::undecodable(column.object.as_deref().unwrap_or("OBJECT")).into()
            }
            Value::Cursor(_) => crate::undecodable("REF CURSOR").into(),
            Value::Vector(vector) => vector_text(vector).unwrap_or_else(|| crate::undecodable("sparse VECTOR")).into(),
            Value::Lob(LobValue::Locator(loc)) if t == OracleType::Bfile => match loc.get_file_name() {
                Some((directory, file)) => format!(
                    "BFILENAME({}, {})",
                    quote_literal(&directory, Engine::Oracle),
                    quote_literal(&file, Engine::Oracle)
                )
                .into(),
                None => crate::undecodable("BFILE").into(),
            },
            Value::Bytes(b) => hex(b).into(),
            // An empty LOB is a value, not NULL; nothing to read.
            Value::Lob(LobValue::Empty) => "".into(),
            Value::Lob(LobValue::Locator(loc)) if matches!(t, OracleType::Clob | OracleType::Blob) && loc.size() == 0 => "".into(),
            Value::Lob(LobValue::Inline(b)) => {
                if t == OracleType::Blob { hex(b).into() } else { String::from_utf8_lossy(b).into() }
            }
            // A cell reads a small one; an export, one up to its own limit.
            Value::Lob(LobValue::Locator(loc)) if t == OracleType::Clob && loc.size() <= max.clob as u64 => {
                match self.session.read_lob_pieces(loc, LOB_PIECE).await {
                    Ok(LobData::String(s)) => s.into(),
                    _ => crate::not_shown(&format!("CLOB of {} characters", loc.size())).into(),
                }
            }
            Value::Lob(LobValue::Locator(loc)) if t == OracleType::Blob && loc.size() <= max.blob as u64 => {
                match self.session.read_lob_pieces(loc, LOB_PIECE).await {
                    Ok(LobData::Bytes(b)) => hex(&b).into(),
                    _ => crate::not_shown(&format!("BLOB of {} bytes", loc.size())).into(),
                }
            }
            Value::Lob(LobValue::Locator(loc)) if t == OracleType::Clob => {
                crate::not_shown(&format!("CLOB of {} characters, {}", loc.size(), max.over)).into()
            }
            Value::Lob(LobValue::Locator(loc)) => crate::not_shown(&format!("BLOB of {} bytes, {}", loc.size(), max.over)).into(),
            other => other.to_string().into(),
        })
    }

    /// The rows of a set returned with `DBMS_SQL.RETURN_RESULT`, up to
    /// `limit`; `None` when it isn't fetched: a LOB, JSON or VECTOR column
    /// needs a define this cursor never had.
    async fn implicit_set(&self, set: ImplicitResult, limit: usize, budget: &mut crate::ResultBudget) -> Option<MoreResult> {
        let id = set.cursor_id;
        if set.columns.iter().any(|c| c.is_lob()) {
            self.session.release_cursor(id).await;
            return None;
        }
        let _running = Running::start(&self.running);
        let cols = set.columns;
        let types: Vec<CellType> = cols.iter().map(CellType::of).collect();
        let columns: Vec<Column> = cols.iter().map(column).collect();
        let cursor = oracle_rs::types::RefCursor::new(id, cols);
        let mut result = match self.session.fetch_cursor_with_size(&cursor, FIRST_FETCH_BATCH).await {
            Ok(r) => r,
            Err(e) => {
                self.session.release_cursor(id).await;
                return Some(MoreResult::Error(describe_error(&e)));
            }
        };
        let (mut cells, mut rows, mut truncated) = (Vec::new(), 0, false);
        let mut zones = LocalTimes::default();
        loop {
            let take = result.rows.len().min(limit - rows);
            truncated = truncated || take < result.rows.len();
            self.localize(&result.rows[..take], &types, &mut zones).await;
            for row in &result.rows[..take] {
                let row = self.cells(row, &types, &zones, budget.max()).await;
                cells.extend(columns.iter().zip(row).map(|(column, cell)| budget.hold(column, cell)));
                rows += 1;
            }
            if truncated || !result.has_more_rows {
                break;
            }
            // A returned cursor's further batches are asked for as its first.
            if self.stop_asked() {
                self.session.release_cursor(id).await;
                return Some(MoreResult::Cancelled(crate::results::cancelled_between_calls(rows)));
            }
            let next = {
                let _fetching = Running::start(&self.fetching);
                self.session.fetch_cursor_with_size(&cursor, FETCH_BATCH).await
            };
            result = match next {
                Ok(next) => next,
                Err(e) => return Some(MoreResult::Error(format!("{} (after {rows} rows)", describe_error(&e)))),
            };
        }
        // The driver closes a cursor it read to the end.
        if result.has_more_rows {
            self.session.release_cursor(id).await;
        }
        Some(MoreResult::Rows(ResultSet { columns, cells, truncated }))
    }

    /// With `binds`: numbers bind as Oracle numbers (so the session's NLS
    /// settings cannot change them), everything else as strings that the
    /// placeholder's wrapper converts (`TO_DATE(:1, …)`, `HEXTORAW(:1)`).
    pub async fn execute(&self, stmt: &str, binds: &[Bind], sink: &mut Sink<'_>) -> Result<Exec> {
        self.run(stmt, binds, sink, true).await
    }

    /// One of Jnana's own statements: sent whatever a Stop of the person's
    /// statement has asked, and leaving that Stop as it is.
    pub(crate) async fn execute_own(&self, stmt: &str, sink: &mut Sink<'_>) -> Result<Exec> {
        self.run(stmt, &[], sink, false).await
    }

    /// `stoppable`: a Stop asked keeps it, and its further fetches, unsent.
    async fn run(&self, stmt: &str, binds: &[Bind], sink: &mut Sink<'_>, stoppable: bool) -> Result<Exec> {
        let values: Vec<Value> = binds.iter().map(bind_value).collect();
        self.session.take_compile_warning();
        // Sets a failed statement returned before its error were never
        // taken: their cursors are given up, not forgotten.
        for unread in self.session.take_implicit_results() {
            self.session.release_cursor(unread.cursor_id).await;
        }
        let mut result = {
            let _running = Running::start(&self.running);
            // Cancelled before anything went: nothing is sent.
            if stoppable && self.stop_asked() {
                sink.set_cancelled();
                return Ok(Exec::Error("Cancelled before it was sent: nothing ran.".to_string()));
            }
            match self.session.execute(stmt, &values).await {
                Ok(r) => r,
                Err(e) => {
                    if matches!(e, oracle_rs::Error::UnboundBind { .. }) {
                        sink.set_not_sent();
                    }
                    return Ok(Exec::Error(describe_error(&e)));
                }
            }
        };
        if result.columns.is_empty() {
            // A PL/SQL unit created with compilation errors: it exists, the
            // result says so (SQL*Plus's warning; SHOW ERRORS lists them).
            if self.session.take_compile_warning()
                && let Some(warning) = crate::console::compiled_with_errors(stmt)
            {
                sink.set_note(warning);
            }
            // DBMS_SQL.RETURN_RESULT: each set follows the statement's own
            // result, in the order returned.
            let mut unshown = 0;
            for set in self.session.take_implicit_results() {
                let limit = sink.limit();
                match self.implicit_set(set, limit, sink.budget()).await {
                    Some(result) => sink.push_more(result),
                    None => unshown += 1,
                }
            }
            if unshown > 0 {
                sink.set_note(format!(
                    "{unshown} result set{} with a LOB, JSON or VECTOR column, returned with DBMS_SQL.RETURN_RESULT, {} not shown.",
                    if unshown == 1 { "" } else { "s" },
                    if unshown == 1 { "was" } else { "were" },
                ));
            }
            // Oracle reports 1 for any PL/SQL call (a block, CALL): not rows
            // the call changed, so no count is shown.
            if plsql_call(stmt) {
                return Ok(Exec::Affected(0));
            }
            return Ok(Exec::Affected(result.rows_affected));
        }
        let columns: Vec<Column> = result.columns.iter().map(column).collect();
        let types: Vec<CellType> = result.columns.iter().map(CellType::of).collect();
        // fetch_more does not echo the cursor id; keep the one from the execute.
        let cursor_id = result.cursor_id;
        sink.set_columns(columns).await;
        let mut batch = FIRST_FETCH_BATCH;
        let mut zones = LocalTimes::default();
        let mut stopped = false;
        'fetch: loop {
            {
                let _running = Running::start(&self.running);
                self.localize(&result.rows, &types, &mut zones).await;
            }
            for row in &result.rows {
                if !sink.accept() {
                    break 'fetch;
                }
                let max = sink.budget().max();
                for cell in self.cells(row, &types, &zones, max).await {
                    sink.push(cell);
                }
                sink.end_row().await;
            }
            if !result.has_more_rows || cursor_id == 0 {
                break;
            }
            let cols = result.columns.clone();
            // What has come shows now, not after the next round trip.
            sink.flush().await;
            let asked = Instant::now();
            let next = {
                // `fetching` first: a stop that sees the call sees what it is.
                let _fetching = Running::start(&self.fetching);
                let _running = Running::start(&self.running);
                // Cancelled while the rows before were on their way to their
                // reader: the next batch isn't asked for.
                if stoppable && self.stop_asked() {
                    stopped = true;
                    break 'fetch;
                }
                self.session.fetch_more(cursor_id, &cols, batch).await
            };
            if asked.elapsed() < QUICK_FETCH {
                batch = (batch * 2).min(FETCH_BATCH);
            }
            match next {
                Ok(mut next) => {
                    next.columns = cols;
                    result = next;
                }
                // The driver's own stop, after a break that fell between
                // two fetches: not a word of the server's.
                Err(oracle_rs::Error::Stopped) => {
                    stopped = true;
                    break;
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
        // A LOB read that failed part-way cut the connection, and `render`
        // showed the locator in the value's place: not a result to show as
        // complete.
        if self.session.is_closed() {
            return Ok(Exec::Error(format!(
                "The connection closed while a LOB value was read: some values are missing ({} rows).",
                sink.row_count()
            )));
        }
        // Jnana's own stop, in its own words: the server said nothing.
        if stopped {
            sink.set_cancelled();
            return Ok(Exec::Error(crate::results::cancelled_between_calls(sink.row_count())));
        }
        Ok(Exec::Rows)
    }

    /// Reads every line DBMS_OUTPUT holds (in batches of up to 30 kB per
    /// round trip), then enables it again for the next statement.
    pub(crate) async fn drain_output(&self) -> Result<Vec<String>> {
        const BLOCK: &str = "DECLARE l VARCHAR2(32767); s INTEGER; b VARCHAR2(32767); n PLS_INTEGER := 0; \
            d PLS_INTEGER := 0; sp VARCHAR2(32767); \
            BEGIN LOOP DBMS_OUTPUT.GET_LINE(l, s); IF s <> 0 THEN d := 1; EXIT; END IF; \
            IF NVL(LENGTHB(b), 0) + NVL(LENGTHB(l), 0) + 1 > 30000 THEN sp := l; EXIT; END IF; \
            b := b || l || CHR(10); n := n + 1; END LOOP; \
            DBMS_OUTPUT.ENABLE(NULL); :1 := b; :2 := n; :3 := d; :4 := sp; END;";
        let text = |v: Option<&Value>| match v {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(other) => Some(other.to_string()),
        };
        let mut lines = Vec::new();
        for _ in 0..10_000 {
            let params = [
                oracle_rs::BindParam::output(OracleType::Varchar, 32767),
                oracle_rs::BindParam::output(OracleType::Number, 22),
                oracle_rs::BindParam::output(OracleType::Number, 22),
                oracle_rs::BindParam::output(OracleType::Varchar, 32767),
            ];
            let r = {
                let _running = Running::start(&self.running);
                self.session.execute_plsql(BLOCK, &params).await
            }
            .map_err(|e| anyhow!(describe_error(&e)))?;
            let batch = text(r.out_values.first()).unwrap_or_default();
            let n: usize = text(r.out_values.get(1)).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
            let done = text(r.out_values.get(2)).is_some_and(|v| v.trim() == "1");
            lines.extend(batch.split('\n').take(n).map(str::to_string));
            if done {
                break;
            }
            lines.push(text(r.out_values.get(3)).unwrap_or_default());
        }
        Ok(lines)
    }

    /// Whether the session still answers. The metadata session gets its own
    /// keep-alive through the scheduler (`MetaKey::Ping`).
    pub async fn ping(&self) -> bool {
        !self.session.is_closed() && self.session.ping().await.is_ok()
    }

    /// `sid,serial` of the session, for the control lane (see `control`); empty
    /// when the serial is unknown.
    pub fn sid_serial(&self) -> &str {
        &self.sid_serial
    }

    /// Whether a call is in flight on the session.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Whether the call in flight is a fetch.
    pub(crate) fn is_fetching(&self) -> bool {
        self.fetching.load(Ordering::SeqCst)
    }

    /// Has the running statement's fetches stop. `true`: no call is under
    /// way, so there is nothing to tell the server. Set before `running` is
    /// read, and the fetch loop reads it after setting `running`, so one of
    /// the two sees the other.
    pub(crate) fn stop_fetching(&self) -> bool {
        self.stop_asked.store(true, Ordering::SeqCst);
        !self.is_running()
    }

    /// Forgets a stop asked for a statement that has ended.
    pub(crate) fn clear_stop(&self) {
        self.stop_asked.store(false, Ordering::SeqCst);
    }

    fn stop_asked(&self) -> bool {
        self.stop_asked.load(Ordering::SeqCst)
    }

    /// Whether the driver can interrupt this session with a TNS break
    /// (plain TCP only).
    pub fn break_usable(&self) -> bool {
        self.session.break_handle().is_some()
    }

    /// Why Jnana's driver gave the connection up, to complete "Jnana closed
    /// it: …"; `None` when it didn't, or nothing is known of why.
    pub fn cut_why(&self) -> Option<String> {
        self.session.unreadable_answer().then(|| "it could not read the server’s answer".to_string())
    }

    /// The driver's break handle for this session's socket (plain TCP only).
    pub(crate) fn break_handle(&self) -> Option<&oracle_rs::BreakHandle> {
        self.session.break_handle()
    }

    /// Logs off; when a call still holds the driver past 2 s, the socket is
    /// shut down instead (plain TCP), so the transport never outlives close.
    pub async fn close(&self) {
        if tokio::time::timeout(std::time::Duration::from_secs(2), self.session.close()).await.is_err()
            && let Some(h) = self.session.break_handle()
        {
            let _ = h.shutdown();
        }
    }
}

/// The driver value of a bound value (see [`OraSession::execute`]).
fn bind_value(b: &Bind) -> Value {
    // BINARY_FLOAT / BINARY_DOUBLE bind in their own form: Oracle's NUMBER
    // has no infinity or NaN and a smaller range. A float is read as one, so
    // the double sent is exactly the value the column holds.
    if let Some(v) = b.value.as_deref().map(str::trim) {
        let parsed = match b.type_name.to_ascii_uppercase().as_str() {
            "BINARY_FLOAT" => v.parse::<f32>().ok().map(f64::from),
            "BINARY_DOUBLE" => v.parse::<f64>().ok(),
            _ => None,
        };
        if let Some(f) = parsed {
            return Value::Float(f);
        }
    }
    match b.value.as_deref() {
        None => Value::Null,
        Some(v) if b.kind == crate::ValueKind::Number => Value::Number(oracle_rs::types::OracleNumber::new(v.trim())),
        // A BLOB's hex as its bytes (the placeholder has no HEXTORAW).
        Some(v) if b.type_name.eq_ignore_ascii_case("BLOB") && !v.trim().is_empty() && crate::sql::is_hex(v) => {
            let digits = v.trim().as_bytes();
            let nibble = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
            Value::Bytes(digits.chunks_exact(2).map(|p| nibble(p[0]) << 4 | nibble(p[1])).collect())
        }
        Some(v) => Value::String(crate::engine::oracle::dialect::bound_text(b, v)),
    }
}


impl crate::engine::SessionDriver for OraSession {
    fn execute<'a>(
        &'a self,
        stmt: &'a str,
        binds: &'a [Bind],
        sink: &'a mut Sink<'_>,
        _early_stop: Option<&'a crate::control::Canceller>,
    ) -> futures::future::BoxFuture<'a, Result<Exec>> {
        let b = self;
        let early_stop = _early_stop; let _ = early_stop;
        Box::pin(async move { b.execute(stmt, binds, sink).await })
    }

    fn ping(&self) -> futures::future::BoxFuture<'_, bool> {
        Box::pin(OraSession::ping(self))
    }

    fn close(&self) -> futures::future::BoxFuture<'_, ()> {
        Box::pin(OraSession::close(self))
    }

    fn target(&self) -> crate::control::Target {
        // `sid,serial,@instance`, as ALTER SYSTEM CANCEL SQL takes it.
        let named = match self.instance {
            Some(instance) if !self.sid_serial.is_empty() => format!("{},@{instance}", self.sid_serial),
            _ => self.sid_serial.clone(),
        };
        crate::control::Target::OracleSidSerial(named, self.audsid)
    }

    fn is_cut(&self) -> bool {
        self.session.is_closed()
    }

    fn cut_why(&self) -> Option<String> {
        OraSession::cut_why(self)
    }

    fn peer_closed(&self) -> Option<bool> {
        // A cut connection is gone, TLS or not: the idle watch marks it lost.
        if self.session.is_closed() {
            return Some(true);
        }
        // Plain TCP only (the break handle is a second handle on the
        // socket, kept for the connection's life); never mid-call.
        if self.is_running() {
            return None;
        }
        #[cfg(unix)]
        {
            crate::link_probe::peer_closed(self.break_handle()?.raw_fd())
        }
        #[cfg(not(unix))]
        {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Live 9 Dec: SYSTIMESTAMP (precision 6) showed 3 digits. The text
    /// carries the column's precision, as SQL*Plus's `FF` shows it.
    #[test]
    fn timestamps_carry_the_column_precision() {
        use oracle_rs::types::OracleTimestamp;
        let ts = OracleTimestamp::new(2026, 12, 9, 5, 57, 0, 502_318);
        assert_eq!(timestamp_text(&ts, 6), "2026-12-09 05:57:00.502318");
        assert_eq!(timestamp_text(&OracleTimestamp::new(2026, 12, 9, 5, 57, 0, 502_000), 3), "2026-12-09 05:57:00.502");
        assert_eq!(timestamp_text(&OracleTimestamp::new(2026, 12, 9, 5, 57, 0, 0), 0), "2026-12-09 05:57:00");
        assert_eq!(timestamp_text(&ts, 9), "2026-12-09 05:57:00.502318000");
        let fine = OracleTimestamp { nanos_past_micro: 789, ..ts };
        assert_eq!(timestamp_text(&fine, 9), "2026-12-09 05:57:00.502318789");
        assert_eq!(timestamp_text(&fine, -1), "2026-12-09 05:57:00.502318789", "unknown: nothing is cut");
        assert_eq!(timestamp_text(&ts, -1), "2026-12-09 05:57:00.502318", "unknown: 6");
        let tz = OracleTimestamp::with_timezone(2026, 12, 9, 5, 57, 0, 502_318, 5, 30);
        assert_eq!(timestamp_text(&tz, 6), "2026-12-09 05:57:00.502318 +05:30");
        let tz = OracleTimestamp::with_timezone(2026, 12, 9, 5, 57, 0, 1, -3, -30);
        assert_eq!(timestamp_text(&tz, 6), "2026-12-09 05:57:00.000001 -03:30");
    }

    /// BINARY_FLOAT / BINARY_DOUBLE: from the wire bytes (sign bit set on a
    /// positive value, all bits flipped on a negative one) to the shortest
    /// text that reads back.
    #[test]
    fn binary_floats_read_from_their_wire_form() {
        use oracle_rs::types::{binary_double_text, binary_float_text, decode_binary_double, decode_binary_float};
        let float = |b: [u8; 4]| binary_float_text(decode_binary_float(&b));
        let double = |b: [u8; 8]| binary_double_text(decode_binary_double(&b));
        assert_eq!(float([0xbd, 0xcc, 0xcc, 0xcd]), "0.1");
        assert_eq!(float([0xbf, 0xc0, 0, 0]), "1.5");
        assert_eq!(float([0x40, 0x3f, 0xff, 0xff]), "-1.5");
        assert_eq!(double([0xbf, 0xb9, 0x99, 0x99, 0x99, 0x99, 0x99, 0x9a]), "0.1");
        for v in [0.0, -0.0, 100.0, -2.5, 1e300, -1e-300, 5e-324, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            let text = binary_double_text(v);
            let back: f64 = text.parse().unwrap();
            assert!(back.to_bits() == v.to_bits() || (v.is_nan() && back.is_nan()), "{v:?}: {text}");
            assert_eq!(double(oracle_rs::types::encode_binary_double(v)), text);
        }
        for v in [0.1f32, -0.0, f32::MIN_POSITIVE, 1e-45, f32::MAX, f32::INFINITY] {
            assert_eq!(binary_float_text(v).parse::<f32>().unwrap().to_bits(), v.to_bits());
        }
        assert_eq!(binary_double_text(-0.0), "-0");
        assert_eq!(binary_double_text(1e300), "1e300");
        assert_eq!(binary_double_text(f64::NEG_INFINITY), "-Inf");
        assert_eq!(binary_float_text(f32::NAN), "NaN");
    }

    /// Every field of an interval travels biased; a negative one has each
    /// field negative.
    #[test]
    fn intervals_read_from_their_wire_form() {
        use oracle_rs::types::{interval_ds_text, interval_ym_text};
        let ym = |years: i32, months: i8| {
            let mut b = (years as u32).wrapping_add(0x8000_0000).to_be_bytes().to_vec();
            b.push((months + 60) as u8);
            interval_ym_text(&b).unwrap()
        };
        assert_eq!(ym(1, 2), "+01-02");
        assert_eq!(ym(0, -3), "-00-03");
        assert_eq!(ym(-1234, -11), "-1234-11");
        assert_eq!(ym(0, 0), "+00-00");
        let ds = |days: i32, h: i8, m: i8, s: i8, nanos: i32, scale: i16| {
            let biased = |v: i32| (v as u32).wrapping_add(0x8000_0000).to_be_bytes();
            let mut b = biased(days).to_vec();
            b.extend([(h + 60) as u8, (m + 60) as u8, (s + 60) as u8]);
            b.extend(biased(nanos));
            interval_ds_text(&b, scale).unwrap()
        };
        assert_eq!(ds(1, 2, 3, 4, 500_000_000, 6), "+01 02:03:04.500000");
        assert_eq!(ds(-100, 0, 0, 0, -1_000, 6), "-100 00:00:00.000001");
        assert_eq!(ds(0, 0, 0, -1, 0, 0), "-00 00:00:01");
        assert_eq!(ds(0, 0, 0, 1, 1, 6), "+00 00:00:01.000000001", "no digit is dropped");
        assert_eq!(interval_ym_text(&[0; 3]), None);
        assert_eq!(interval_ds_text(&[0; 3], 6), None);
    }

    #[test]
    fn intervals_bind_and_write_as_intervals() {
        let dialect = Engine::Oracle.dialect();
        let bind = Bind::new("D", "INTERVAL DAY TO SECOND", Some("+01 02:03:04.5".into()));
        assert_eq!(dialect.placeholder(1, &bind), "TO_DSINTERVAL(:1)");
        assert!(matches!(bind_value(&bind), Value::String(v) if v == "+01 02:03:04.5"));
        assert_eq!(
            crate::sql::literal(Engine::Oracle, "INTERVAL YEAR TO MONTH", Some("-01-02")),
            "INTERVAL '-01-02' YEAR(9) TO MONTH"
        );
    }

    #[test]
    fn binary_floats_bind_in_their_own_form_and_write_as_literals() {
        let bind = |t: &str, v: &str| Bind::new("F", t, Some(v.into()));
        assert!(matches!(bind_value(&bind("BINARY_FLOAT", "0.1")), Value::Float(f) if f == f64::from(0.1f32)));
        assert!(matches!(bind_value(&bind("BINARY_DOUBLE", "-Inf")), Value::Float(f) if f == f64::NEG_INFINITY));
        let literal = |t: &str, v: &str| crate::sql::literal(Engine::Oracle, t, Some(v));
        assert_eq!(literal("BINARY_DOUBLE", "0.1"), "0.1");
        assert_eq!(literal("BINARY_DOUBLE", "1e300"), "1e300d");
        assert_eq!(literal("BINARY_FLOAT", "-Inf"), "-BINARY_FLOAT_INFINITY");
        assert_eq!(literal("BINARY_DOUBLE", "NaN"), "BINARY_DOUBLE_NAN");
        assert!(crate::sql::check_value("F", "BINARY_FLOAT", "Inf").is_ok());
        assert!(crate::sql::check_value("F", "NUMBER", "Inf").is_err());
    }

    /// QA D2: Oracle's fixed count of 1 for a PL/SQL call is not shown.
    #[test]
    fn plsql_calls_show_no_row_count() {
        for call in [
            "BEGIN DBMS_OUTPUT.PUT_LINE('x'); END;",
            "begin null; end;",
            "DECLARE n NUMBER; BEGIN n := 1; END;",
            "-- c\nBEGIN NULL; END;",
            "<<l>> BEGIN NULL; END;",
            "CALL p(1)",
        ] {
            assert!(plsql_call(call), "{call}");
        }
        for not in ["UPDATE t SET a = 1", "INSERT INTO t VALUES (1)", "CREATE OR REPLACE PROCEDURE p AS BEGIN NULL; END;", "MERGE INTO t USING s ON (1 = 1) WHEN MATCHED THEN UPDATE SET a = 1"] {
            assert!(!plsql_call(not), "{not}");
        }
    }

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

    #[test]
    fn a_refusal_with_no_reason_is_given_no_ora_code() {
        let p = ConnectionProfile::new(crate::Engine::Oracle);
        let msg = describe_error(&oracle_rs::Error::SignInRefused);
        assert_eq!(msg, "The server refused the sign-in without saying why.");
        let told = crate::connect::classify(&p, &msg);
        assert_eq!(told.kind, crate::ConnectErrorKind::Other);
        assert_eq!(told.title, msg);
        // The server's own refusal keeps its code and words.
        let said = describe_error(&oracle_rs::Error::oracle(1017, "invalid credential or not authorized; logon denied"));
        assert!(said.starts_with("ORA-01017"), "{said}");
        assert_eq!(crate::connect::classify(&p, &said).kind, crate::ConnectErrorKind::AuthFailed);
    }

    #[test]
    fn an_unfilled_bind_is_told_in_jnanas_words() {
        let msg = describe_error(&oracle_rs::Error::UnboundBind { name: "NAME".into() });
        assert_eq!(msg, ":NAME has no value; nothing was sent.");
    }
}
