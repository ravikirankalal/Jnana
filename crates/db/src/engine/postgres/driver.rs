use std::time::Instant;

use anyhow::Result;
use futures::TryStreamExt;
use sqlx::postgres::{PgConnectOptions, PgConnection, PgDatabaseError, PgSslMode};
use sqlx::{AssertSqlSafe, Column as _, ConnectOptions, Either, Executor, Row, SqlSafeStr, Statement as _, TypeInfo, ValueRef};
use tokio::sync::Mutex;

use crate::bind::Bind;

use crate::{
    connect::Endpoint,
    control::Canceller,
    Column, ConnectionProfile, Exec, Origin, ServerInfo, Tracer,
    returns_rows,
    stream::{Notice, Sink},
};

/// One PostgreSQL user session. Schema reads run on the metadata lane
/// (`meta::postgres`), cancel requests on the control lane (`control`).
pub struct PgSession {
    /// `None` once closed: the socket goes with it, also while the
    /// `UserSession` is still held.
    session: Mutex<Option<PgConnection>>,
    backend_pid: i32,
}

/// Formats a Postgres error with SQLSTATE, detail and hint — everything the
/// server told us, nothing hidden.
pub(crate) fn describe_error(e: &sqlx::Error) -> String {
    if let Some(db) = e.as_database_error() {
        if let Some(pg) = db.try_downcast_ref::<PgDatabaseError>() {
            let mut s = format!("{} {}: {}", pg.severity_str(), pg.code(), pg.message());
            if let Some(d) = pg.detail() {
                s.push_str(&format!("\nDETAIL: {d}"));
            }
            if let Some(h) = pg.hint() {
                s.push_str(&format!("\nHINT: {h}"));
            }
            // The P field: where in the statement (1-based, in characters).
            // Read into `DbError::position`; the displays leave it out.
            if let Some(sqlx::postgres::PgErrorPosition::Original(p)) = pg.position() {
                s.push_str(&format!("\n{}{p}", crate::error::POSITION_LINE));
            }
            return s;
        }
        return db.message().to_string();
    }
    e.to_string()
}

trait SeverityStr {
    fn severity_str(&self) -> &'static str;
}
impl SeverityStr for PgDatabaseError {
    fn severity_str(&self) -> &'static str {
        use sqlx::postgres::PgSeverity::*;
        match self.severity() {
            Panic => "PANIC",
            Fatal => "FATAL",
            Error => "ERROR",
            Warning => "WARNING",
            Notice => "NOTICE",
            Debug => "DEBUG",
            Info => "INFO",
            Log => "LOG",
        }
    }
}

impl PgSession {
    /// The driver options for `p` reached at `ep` (the tunnel's local end, if
    /// any, with the database's own host name kept for TLS).
    pub(crate) fn options(p: &ConnectionProfile, ep: &Endpoint) -> PgConnectOptions {
        let app = p.engine_settings.postgres.application_name.trim();
        let mut opts = PgConnectOptions::new()
            .host(&ep.host)
            .port(ep.port)
            .username(&p.user)
            .password(&p.password)
            .database(if p.database.is_empty() { "postgres" } else { &p.database })
            .application_name(if app.is_empty() { "jnana" } else { app })
            .ssl_mode(match p.tls_mode {
                crate::TlsMode::Off => PgSslMode::Disable,
                crate::TlsMode::Prefer => PgSslMode::Prefer,
                crate::TlsMode::Require => PgSslMode::Require,
                crate::TlsMode::VerifyCa => PgSslMode::VerifyCa,
                crate::TlsMode::VerifyFull => PgSslMode::VerifyFull,
            })
            .disable_statement_logging();
        if let Some(dial) = ep.dial {
            opts = opts.hostaddr(dial.ip()).port(dial.port());
        }
        if let Some(ca) = &p.ca_cert {
            opts = opts.ssl_root_cert(ca);
        }
        if let (Some(cert), Some(key)) = (&p.client_cert, &p.client_key) {
            opts = opts.ssl_client_cert(cert).ssl_client_key(key);
        }
        opts
    }

    /// A plain connection (no session setup), for the metadata and control lanes.
    pub(crate) async fn connect_plain(p: &ConnectionProfile, ep: &Endpoint) -> Result<PgConnection> {
        Self::options(p, ep).connect().await.map_err(|e| anyhow::anyhow!(describe_error(&e)))
    }

    pub async fn connect(p: &ConnectionProfile, ep: &Endpoint, tracer: &Tracer) -> Result<(Self, ServerInfo)> {
        let mut session = Self::connect_plain(p, ep).await?;

        let sql = "SELECT version(), current_database(), current_user, pg_backend_pid()::text, current_schema()";
        let started = Instant::now();
        let row = sqlx::raw_sql(sql).fetch_one(&mut session).await?;
        // NULL (no schema on the search_path) reads as empty.
        let get = |i: usize| -> String { row.try_get_unchecked::<Option<&str>, _>(i).ok().flatten().unwrap_or_default().to_string() };
        let info = ServerInfo {
            version: get(0).split(" on ").next().unwrap_or_default().to_string(),
            current_database: get(1),
            current_schema: get(4),
            current_user: get(2),
            session_id: get(3),
        };
        tracer.record(Origin::Internal, sql, started, Ok("1 row".into()));
        let backend_pid = info.session_id.parse().unwrap_or(0);
        Ok((Self { session: Mutex::new(Some(session)), backend_pid }, info))
    }

    /// The server process id, the control lane cancels (see `control`).
    pub fn pid(&self) -> i32 {
        self.backend_pid
    }

    /// `early_stop`: how to cancel a fetch stopped early (the control lane);
    /// `None` inside a transaction, where a cancel would abort it, so the
    /// rest is drained instead.
    ///
    /// With `binds`, the statement runs as an unnamed prepared statement
    /// (nothing stays behind on the server) with the values sent as text;
    /// without, as a simple-protocol query, exactly as typed.
    ///
    /// The notices the statement raised (`RAISE NOTICE`, warnings) go to
    /// the sink in order, also when it then fails.
    pub async fn execute(&self, stmt: &str, binds: &[Bind], sink: &mut Sink<'_>, early_stop: Option<&Canceller>) -> Result<Exec> {
        let mut guard = self.session.lock().await;
        let Some(conn) = guard.as_mut() else { return Ok(Exec::Error(crate::SESSION_CLOSED.into())) };
        // Notices from before (a statement whose sink was not a user's) are
        // not this statement's.
        conn.take_notices();
        let r = Self::execute_on(conn, stmt, binds, sink, early_stop).await;
        for n in conn.take_notices() {
            sink.push_notice(Notice {
                severity: n.severity_str(),
                message: n.message().to_string(),
                detail: n.detail().map(str::to_string),
                hint: n.hint().map(str::to_string),
            });
        }
        r
    }

    async fn execute_on(
        conn: &mut PgConnection,
        stmt: &str,
        binds: &[Bind],
        sink: &mut Sink<'_>,
        early_stop: Option<&Canceller>,
    ) -> Result<Exec> {
        let mut affected = 0u64;
        let mut bools: Vec<bool> = Vec::new();
        let mut stream = if binds.is_empty() {
            sqlx::raw_sql(AssertSqlSafe(stmt.to_string())).fetch_many(&mut *conn)
        } else {
            let mut q = sqlx::query(AssertSqlSafe(stmt.to_string())).persistent(false);
            for b in binds {
                q = q.bind(bound_text(b));
            }
            sqlx::Executor::fetch_many(&mut *conn, q)
        };
        loop {
            let item = match stream.try_next().await {
                Ok(Some(item)) => item,
                Ok(None) => break,
                Err(e) => return Ok(Exec::Error(describe_error(&e))),
            };
            match item {
                Either::Left(done) => affected += done.rows_affected(),
                Either::Right(row) => {
                    if !sink.has_columns() {
                        let columns: Vec<Column> =
                            row.columns().iter().map(|c| Column::new(c.name(), c.type_info().name())).collect();
                        bools = columns.iter().map(|c| c.type_name == "BOOL").collect();
                        sink.set_columns(columns).await;
                    }
                    if !sink.accept() {
                        break;
                    }
                    for (i, is_bool) in bools.iter().enumerate() {
                        let raw = row.try_get_raw(i)?;
                        let cell = if raw.is_null() {
                            None
                        } else {
                            let text: &str = row.try_get_unchecked(i).unwrap_or("<undecodable>");
                            Some(match (*is_bool, text) {
                                (true, "t") => "true".into(),
                                (true, "f") => "false".into(),
                                _ => text.into(),
                            })
                        };
                        sink.push(cell);
                    }
                    sink.end_row().await;
                }
            }
        }
        drop(stream);
        if sink.has_columns() {
            if sink.stopped_early() {
                if let Some(cancel) = early_stop {
                    // Stop the server from streaming rows nobody will look at.
                    cancel.cancel().await;
                }
                // Read up to ReadyForQuery now (discarding the remaining rows or
                // the cancellation error), so the next statement starts clean.
                sqlx::Connection::ping(&mut *conn).await.ok();
            }
            return Ok(Exec::Rows);
        }
        if binds.is_empty() && returns_rows(stmt) {
            // Zero rows: the text protocol gave us no row to read columns from.
            if let Ok(desc) = (&mut *conn).prepare(AssertSqlSafe(stmt.to_string()).into_sql_str()).await {
                let columns = desc.columns().iter().map(|c| Column::new(c.name(), c.type_info().name())).collect();
                sink.set_columns(columns).await;
                return Ok(Exec::Rows);
            }
        }
        Ok(Exec::Affected(affected))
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

/// The text a bound value is sent as (the placeholder's CAST converts it).
fn bound_text(b: &Bind) -> Option<String> {
    b.value.clone()
}

impl crate::engine::SessionDriver for PgSession {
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
        Box::pin(PgSession::ping(self))
    }

    fn close(&self) -> futures::future::BoxFuture<'_, ()> {
        Box::pin(PgSession::close(self))
    }

    fn target(&self) -> crate::control::Target {
        crate::control::Target::Pid(self.pid())
    }
}
