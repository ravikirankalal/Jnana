//! One MySQL or MariaDB session on the wire: connect, run a statement and read
//! its rows and errors, ping and close.
//!
//! Not here: the dialect's SQL and value forms (`super::dialect`), dictionary
//! reads (`super::catalog`), when a statement may run and in whose transaction
//! (`crate::session`).

use std::time::Instant;

use anyhow::Result;
use futures::TryStreamExt;
use sqlx::mysql::{MySqlConnectOptions, MySqlConnection, MySqlDatabaseError, MySqlRow, MySqlSslMode};
use sqlx::{AssertSqlSafe, Column as _, ConnectOptions, Either, Row, TypeInfo, ValueRef};
use tokio::sync::Mutex;

use crate::bind::Bind;
use crate::engine::mysql::dialect::{bit_value, hex_digits};

use crate::{
    connect::Endpoint,
    control::Canceller,
    Column, ConnectionProfile, Exec, Origin, ResultSet, ServerInfo, Tracer,
    stream::{MoreResult, Sink},
};

/// One MySQL / MariaDB user session. Schema reads run on the metadata lane
/// (`meta::mysql`), cancel requests on the control lane (`control`).
pub struct MySession {
    /// `None` once closed: the socket goes with it, also while the
    /// `UserSession` is still held.
    session: Mutex<Option<MySqlConnection>>,
    connection_id: u64,
    /// From `@@session.sql_mode`, read at setup (open item C9).
    style: parking_lot::Mutex<crate::engine::LiteralStyle>,
    settings: parking_lot::Mutex<Option<crate::sql::ServerSettings>>,
}

pub(crate) fn describe_error(e: &sqlx::Error) -> String {
    if let Some(db) = e.as_database_error() {
        // Like the mysql client: `ERROR 1146 (42S02): Table 'shop.x' doesn't exist`.
        if let Some(my) = db.try_downcast_ref::<MySqlDatabaseError>() {
            return match my.code() {
                Some(state) => format!("ERROR {} ({state}): {}", my.number(), my.message()),
                None => format!("ERROR {}: {}", my.number(), my.message()),
            };
        }
        return db.message().to_string();
    }
    let text = e.to_string();
    // caching_sha2_password (MySQL 8's default) and sha256_password send
    // the password only over TLS here: say what helps.
    if text.contains("RSA auth backend disabled") {
        return "This user needs an encrypted connection: turn TLS on in the connection's settings (Prefer or Require).".into();
    }
    text
}

/// The 1-based character of `sql` where a syntax error says it stopped:
/// "… near 'text' at line 3". `None` unless that text is found, once, on that
/// line.
fn error_position(message: &str, sql: &str) -> Option<usize> {
    let (before, line) = message.rsplit_once("' at line ")?;
    let line: usize = line.trim().parse().ok()?;
    let (_, near) = before.split_once(" near '")?;
    let start = match line.checked_sub(1)? {
        0 => 0,
        n => sql.match_indices('\n').nth(n - 1)?.0 + 1,
    };
    let end = sql[start..].find('\n').map_or(sql.len(), |p| start + p);
    let at = if near.is_empty() {
        // The end of the statement: only when that is on the line named.
        sql[start..].trim_end().find('\n').is_none().then(|| sql.trim_end().len())?
    } else {
        // The server quotes what is left of the statement, its first 80 bytes.
        // Shorter than that, it is the whole of the rest.
        let whole = near.len() < 76;
        let tail = |text: &str| text.trim_end_matches(|c: char| c.is_whitespace() || c == ';').len();
        let mut found = sql[start..]
            .match_indices(near)
            .map(|(i, _)| start + i)
            .filter(|&i| i <= end && (!whole || tail(&sql[i..]) == tail(near)));
        let at = found.next()?;
        if found.next().is_some() {
            return None;
        }
        at
    };
    Some(sql[..at].chars().count() + 1)
}

/// One cell as text (`None`: NULL): a BIT as its number; bytes that are not
/// text (binary strings, GEOMETRY, VECTOR) as hex, up to `max`.
fn cell(row: &MySqlRow, i: usize, max: crate::ValueMax) -> Result<Option<Box<str>>> {
    let hex = |bytes: &[u8]| crate::bytes_text("0x", bytes, max);
    let raw = row.try_get_raw(i)?;
    // The raw bytes of these can happen to read as text.
    let type_info = raw.type_info();
    let kind = type_info.name();
    Ok(if raw.is_null() {
        None
    } else if kind == "BIT" {
        let number = row.try_get_unchecked::<&[u8], _>(i).ok().filter(|b| b.len() <= 8);
        Some(match number {
            Some(bytes) => bytes.iter().fold(0u64, |n, &b| (n << 8) | u64::from(b)).to_string().into(),
            None => crate::undecodable("BIT").into(),
        })
    } else if type_info.is_binary_string() || matches!(kind, "GEOMETRY" | "VECTOR") {
        // Bytes, not text: hex even when they happen to be valid UTF-8.
        Some(row.try_get_unchecked::<&[u8], _>(i).map(hex).unwrap_or_else(|_| crate::undecodable("value")).into())
    } else {
        match row.try_get_unchecked::<&str, _>(i) {
            Ok(s) => Some(s.into()),
            Err(_) => Some(row.try_get_unchecked::<&[u8], _>(i).map(hex).unwrap_or_else(|_| crate::undecodable("value")).into()),
        }
    })
}

impl MySession {
    /// How literals are written for this session (its SQL mode).
    pub(crate) fn literal_style(&self) -> crate::engine::LiteralStyle {
        *self.style.lock()
    }

    /// Takes what `@@session.sql_mode` says (`None`: it couldn't be read).
    pub(crate) fn note_sql_mode(&self, sql_mode: Option<&str>) {
        if let Some(mode) = sql_mode {
            *self.style.lock() = crate::engine::LiteralStyle::from_sql_mode(mode);
        }
        *self.settings.lock() = sql_mode.map(|mode| {
            let mode = mode.to_ascii_uppercase();
            crate::sql::ServerSettings {
                backslash_escapes: !mode.contains("NO_BACKSLASH_ESCAPES"),
                ansi_quotes: mode.split(',').any(|m| m.trim() == "ANSI_QUOTES"),
            }
        });
    }

    /// What is known of how this session's server reads text.
    pub(crate) fn server_settings(&self) -> Option<crate::sql::ServerSettings> {
        *self.settings.lock()
    }
    pub(crate) fn options(p: &ConnectionProfile, ep: &Endpoint) -> MySqlConnectOptions {
        let s = &p.engine_settings.mysql;
        let mut opts = MySqlConnectOptions::new()
            .host(&ep.host)
            .port(ep.port)
            .username(&p.user)
            .password(&p.password)
            .ssl_mode(match p.tls_mode {
                crate::TlsMode::Off => MySqlSslMode::Disabled,
                crate::TlsMode::Prefer => MySqlSslMode::Preferred,
                crate::TlsMode::Require => MySqlSslMode::Required,
                crate::TlsMode::VerifyCa => MySqlSslMode::VerifyCa,
                crate::TlsMode::VerifyFull => MySqlSslMode::VerifyIdentity,
            })
            // The server's sql_mode, as its own client has it: the driver's
            // PIPES_AS_CONCAT would make `a || b` something other than OR.
            .pipes_as_concat(false)
            .no_engine_substitution(false)
            // The server's time zone unless the connection sets one; the
            // driver's own default is UTC.
            .timezone(Some(s.time_zone.trim().to_string()).filter(|zone| !zone.is_empty()))
            .disable_statement_logging();
        if let Some(dial) = ep.dial {
            opts = opts.host(&dial.ip().to_string()).port(dial.port()).tls_sni_servername(&ep.host);
        }
        if !p.database.is_empty() {
            opts = opts.database(&p.database);
        }
        if let Some(ca) = &p.ca_cert {
            opts = opts.ssl_ca(ca);
        }
        if let (Some(cert), Some(key)) = (&p.client_cert, &p.client_key) {
            opts = opts.ssl_client_cert(cert).ssl_client_key(key);
        }
        if !s.charset.trim().is_empty() {
            opts = opts.charset(s.charset.trim());
        }
        if !s.collation.trim().is_empty() {
            opts = opts.collation(s.collation.trim());
        }
        opts
    }

    /// A plain connection (no session setup), for the metadata and control lanes.
    pub(crate) async fn connect_plain(p: &ConnectionProfile, ep: &Endpoint) -> Result<MySqlConnection> {
        Self::options(p, ep).connect().await.map_err(|e| anyhow::anyhow!(describe_error(&e)))
    }

    pub async fn connect(p: &ConnectionProfile, ep: &Endpoint, tracer: &Tracer) -> Result<(Self, ServerInfo)> {
        let mut session = Self::connect_plain(p, ep).await?;
        let sql = "SELECT VERSION(), COALESCE(DATABASE(), ''), CURRENT_USER(), CONNECTION_ID()";
        let started = Instant::now();
        let row = sqlx::raw_sql(sql).fetch_one(&mut session).await?;
        let get = |i: usize| -> String { row.try_get_unchecked::<&str, _>(i).unwrap_or_default().to_string() };
        let version = get(0);
        let info = ServerInfo {
            version: if version.to_lowercase().contains("mariadb") { format!("MariaDB {version}") } else { format!("MySQL {version}") },
            current_database: get(1),
            // A database is its schema: nothing more to show.
            current_schema: String::new(),
            current_user: get(2),
            session_id: get(3),
        };
        tracer.record(Origin::Internal, sql, started, Ok("1 row".into()));
        let connection_id = info.session_id.parse().unwrap_or(0);
        Ok((Self { session: Mutex::new(Some(session)), connection_id, style: Default::default(), settings: Default::default() }, info))
    }

    /// The connection id the control lane cancels (see `control`).
    pub fn thread(&self) -> u64 {
        self.connection_id
    }

    /// `early_stop`: how to stop a fetch stopped early (the control lane's
    /// cancel, which leaves a MySQL transaction open).
    ///
    /// With `binds`, the statement runs as an unnamed prepared statement
    /// (nothing stays behind on the server) with the values sent as text;
    /// without, as a simple-protocol query, exactly as typed.
    pub async fn execute(&self, stmt: &str, binds: &[Bind], sink: &mut Sink<'_>, early_stop: Option<&Canceller>) -> Result<Exec> {
        let mut guard = self.session.lock().await;
        let Some(conn) = guard.as_mut() else { return Ok(Exec::Error(crate::SESSION_CLOSED.into())) };
        let mut affected = 0u64;
        let mut ncols = 0;
        let mut stream = if binds.is_empty() {
            sqlx::raw_sql(AssertSqlSafe(stmt.to_string())).fetch_many(&mut *conn)
        } else {
            let mut q = sqlx::query(AssertSqlSafe(stmt.to_string())).persistent(false);
            for b in binds {
                let value = b.value.as_deref();
                // A BIT and bytes go as what they are, not as their text.
                q = if let Some(n) = value.and_then(|v| bit_value(&b.type_name, v)) {
                    q.bind(n)
                } else if let Some(bytes) = value.and_then(|v| hex_digits(&b.type_name, v)).map(unhex) {
                    q.bind(bytes)
                } else {
                    q.bind(bound_text(b))
                };
            }
            sqlx::Executor::fetch_many(&mut *conn, q)
        };
        // A statement that returns several result sets (a CALL, a compound
        // statement): the first is the result; what follows it (further
        // result sets, the closing OK, an error part-way) goes to the sink's
        // `more`, in order, never under the first one's headings. A packet
        // that ends a result set carries its columns, also with no rows.
        //
        // Only a plain read is cut short at the row limit: anything else may
        // go on to write and to send further sets, so it is read to its end.
        let cut_short = matches!(
            crate::sql::first_keyword(stmt).as_str(),
            "SELECT" | "SHOW" | "VALUES" | "TABLE" | "DESCRIBE" | "DESC" | "EXPLAIN"
        );
        let mut broke = false;
        let mut first_ended = false;
        // The later result set being read: its columns, cells, truncated.
        let mut later: Option<(Vec<Column>, Vec<Option<Box<str>>>, bool)> = None;
        loop {
            let item = match stream.try_next().await {
                Ok(Some(item)) => item,
                Ok(None) => break,
                Err(e) if first_ended => {
                    if let Some((columns, cells, truncated)) = later.take() {
                        sink.push_more(MoreResult::Rows(ResultSet { columns, cells, truncated }));
                    }
                    sink.push_more(MoreResult::Error(describe_error(&e)));
                    break;
                }
                Err(e) => {
                    let mut error = describe_error(&e);
                    if let Some(position) = error_position(&error, stmt) {
                        error.push_str(&format!("\n{}{position}", crate::error::POSITION_LINE));
                    }
                    return Ok(Exec::Error(error));
                }
            };
            match item {
                Either::Left(done) => {
                    sink.add_warnings(done.warnings());
                    if done.last_insert_id() > 0 {
                        sink.set_insert_id(done.last_insert_id());
                    }
                    match done.result_columns() {
                        // A result set ended.
                        Some(columns) => {
                            let named = || columns.iter().map(|c| Column::new(c.name(), c.type_info().name())).collect::<Vec<_>>();
                            if !first_ended {
                                if !sink.has_columns() {
                                    sink.set_columns(named()).await;
                                }
                                first_ended = true;
                            } else {
                                let (columns, cells, truncated) = later.take().unwrap_or_else(|| (named(), Vec::new(), false));
                                sink.push_more(MoreResult::Rows(ResultSet { columns, cells, truncated }));
                            }
                        }
                        // The OK of a statement with no result set.
                        None if first_ended => sink.push_more(MoreResult::Affected(done.rows_affected())),
                        None => affected += done.rows_affected(),
                    }
                }
                Either::Right(row) if first_ended => {
                    let (columns, cells, truncated) = later.get_or_insert_with(|| {
                        (row.columns().iter().map(|c| Column::new(c.name(), c.type_info().name())).collect(), Vec::new(), false)
                    });
                    let n = columns.len();
                    if n > 0 && cells.len() / n >= sink.limit() {
                        *truncated = true;
                    } else {
                        for i in 0..n {
                            let max = sink.budget().max();
                            cells.push(sink.budget().hold(&columns[i], cell(&row, i, max)?));
                        }
                    }
                }
                Either::Right(row) => {
                    if !sink.has_columns() {
                        let columns: Vec<Column> =
                            row.columns().iter().map(|c| Column::new(c.name(), c.type_info().name())).collect();
                        ncols = columns.len();
                        sink.set_columns(columns).await;
                    }
                    if !sink.accept() {
                        if cut_short || sink.receiver_gone() {
                            broke = true;
                            break;
                        }
                        sink.flush().await;
                        continue;
                    }
                    let max = sink.budget().max();
                    for i in 0..ncols {
                        sink.push(cell(&row, i, max)?);
                    }
                    sink.end_row().await;
                }
            }
        }
        drop(stream);
        if sink.has_columns() {
            if broke {
                if let Some(cancel) = early_stop {
                    cancel.cancel().await;
                }
                // Drain the rest of the result (or the kill error) now. Any
                // other error among it is the statement's (a deadlock in a
                // later row rolls the transaction back).
                if let Err(e) = sqlx::Connection::ping(&mut *conn).await {
                    let error = describe_error(&e);
                    let ours = early_stop.is_some() && error.starts_with("ERROR 1317 ");
                    if e.as_database_error().is_some() && !ours {
                        sink.set_late_error(error);
                    }
                    // Its status flags, which the error's packet has none of.
                    sqlx::Connection::ping(&mut *conn).await.ok();
                }
            }
            return Ok(Exec::Rows);
        }
        Ok(Exec::Affected(affected))
    }

    /// Whether a transaction is open, as the server's last OK or EOF packet
    /// said (an error packet says nothing: a ping after it brings the flags).
    pub(crate) async fn in_transaction(&self) -> Option<bool> {
        self.session.lock().await.as_ref().map(|c| c.in_transaction())
    }

    /// Whether the session connection still answers.
    pub async fn ping(&self) -> bool {
        match self.session.lock().await.as_mut() {
            Some(c) => sqlx::Connection::ping(c).await.is_ok(),
            None => false,
        }
    }

    pub async fn close(&self) {
        let conn = self.session.lock().await.take();
        if let Some(c) = conn {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), sqlx::Connection::close(c)).await;
        }
    }
}

/// The bytes an even run of hex digits spells.
fn unhex(digits: &str) -> Vec<u8> {
    digits.as_bytes().chunks(2).filter_map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok()).collect()
}

/// The text a bound value is sent as: booleans as `1` / `0`, as literals
/// write them; everything else as the grid holds it, converted by the server.
fn bound_text(b: &Bind) -> Option<String> {
    let v = b.value.as_deref()?;
    if b.kind == crate::ValueKind::Bool
        && let Some(flag) = crate::sql::parse_bool(v)
    {
        return Some(if flag { "1" } else { "0" }.into());
    }
    Some(v.to_string())
}

impl crate::engine::SessionDriver for MySession {
    fn execute<'a>(
        &'a self,
        stmt: &'a str,
        binds: &'a [Bind],
        sink: &'a mut Sink<'_>,
        early_stop: Option<&'a crate::control::Canceller>,
    ) -> futures::future::BoxFuture<'a, Result<Exec>> {
        let b = self;
        
        Box::pin(async move { b.execute(stmt, binds, sink, early_stop).await })
    }

    fn ping(&self) -> futures::future::BoxFuture<'_, bool> {
        Box::pin(MySession::ping(self))
    }

    fn close(&self) -> futures::future::BoxFuture<'_, ()> {
        Box::pin(MySession::close(self))
    }

    fn target(&self) -> crate::control::Target {
        crate::control::Target::Thread(self.thread())
    }

    fn peer_closed(&self) -> Option<bool> {
        // Only while idle: the lock held keeps the socket open meanwhile.
        let guard = self.session.try_lock().ok()?;
        crate::link_probe::peer_closed(guard.as_ref()?.socket_fd()?)
    }
}
