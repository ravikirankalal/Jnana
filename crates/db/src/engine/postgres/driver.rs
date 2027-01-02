//! One PostgreSQL session on the wire: connect, run a statement and read its
//! rows, column types and errors, ping and close.
//!
//! Not here: the dialect's SQL and value forms (`super::dialect`), dictionary
//! reads (`super::catalog`), when a statement may run and in whose transaction
//! (`crate::session`).

use std::collections::HashMap;
use std::time::Instant;

use anyhow::Result;
use futures::TryStreamExt;
use sqlx::postgres::{PgConnectOptions, PgConnection, PgDatabaseError, PgSslMode};
use sqlx::{AssertSqlSafe, Column as _, ConnectOptions, Either, Executor, Row, SqlSafeStr, Statement as _, TypeInfo, ValueRef};
use tokio::sync::Mutex;

use crate::bind::Bind;
use crate::sql::ServerSettings;

use crate::{
    connect::Endpoint,
    control::Canceller,
    Column, ConnectionProfile, Exec, Origin, ServerInfo, Tracer, ValueKind,
    returns_rows,
    LastAnswer,
    stream::{Notice, Sink},
};

/// One PostgreSQL user session. Schema reads run on the metadata lane
/// (`meta::postgres`), cancel requests on the control lane (`control`).
pub struct PgSession {
    /// `None` once closed: the socket goes with it, also while the
    /// `UserSession` is still held.
    session: Mutex<Option<PgConnection>>,
    backend_pid: i32,
    /// The names of the database's own types (enums, domains, ranges,
    /// extension types, their arrays) by oid: read at connect, and looked up
    /// again for an oid a result shows that is not here yet. The driver
    /// alone knows only the built-in types ("?" for the rest).
    types: parking_lot::Mutex<HashMap<u32, UserType>>,
    /// Logs that lookup in Activity, as Jnana's own statement.
    tracer: Tracer,
    /// How the server reads a statement's text, as it last reported.
    settings: parking_lot::Mutex<Option<ServerSettings>>,
    /// What the server's answer to the last statement said besides its rows.
    answer: parking_lot::Mutex<LastAnswer>,
}

/// The server's word on `standard_conforming_strings`.
fn reported_settings(conn: &PgConnection) -> Option<ServerSettings> {
    let standard = conn.parameter_status("standard_conforming_strings")?;
    Some(ServerSettings { backslash_escapes: standard == "off", ansi_quotes: false })
}

/// A type the database defines, as a result column shows it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UserType {
    /// `schema.name` (`lab.item_category`), `[]` for an array; built-in
    /// schemas' types unqualified.
    pub name: String,
    pub kind: ValueKind,
}

/// The database's own types (not a table's row type), each row: oid,
/// schema, name, `[]` when the oid is the array of that type, type kind
/// (`pg_type.typtype`), and a domain's base type. `{filter}`: more
/// conditions on `t` (the type or array the result names).
const TYPES_SQL: &str = "SELECT t.oid::text, n.nspname::text, b.typname::text, \
       CASE WHEN b.oid <> t.oid THEN '[]' ELSE '' END, b.typtype::text, \
       CASE WHEN b.typtype = 'd' THEN format_type(b.typbasetype, NULL) END \
FROM pg_type t \
JOIN pg_type b ON b.oid = CASE WHEN t.typcategory = 'A' AND t.typelem <> 0 THEN t.typelem ELSE t.oid END \
JOIN pg_namespace n ON n.oid = b.typnamespace \
LEFT JOIN pg_class c ON c.oid = b.typrelid \
WHERE (b.typrelid = 0 OR c.relkind = 'c') AND {filter}";

/// Every type outside the built-in schemas (read once per session).
fn all_types_sql() -> String {
    TYPES_SQL.replace("{filter}", "n.nspname NOT IN ('pg_catalog', 'information_schema') AND n.nspname NOT LIKE 'pg\\_toast%'")
}

/// The types with these oids (a result's columns the list did not have).
fn types_by_oid_sql(oids: &[u32]) -> String {
    let list = oids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    TYPES_SQL.replace("{filter}", &format!("t.oid IN ({list})")).replace("WHERE (b.typrelid = 0 OR c.relkind = 'c') AND", "WHERE")
}

/// One row of [`TYPES_SQL`] as a column shows it: an enum is text, a
/// domain its base type's kind, an array or anything else other.
pub(crate) fn user_type(schema: &str, name: &str, array: &str, typtype: &str, base: Option<&str>) -> UserType {
    let qualified = if matches!(schema, "pg_catalog" | "information_schema") { name.to_string() } else { format!("{schema}.{name}") };
    let kind = match (array.is_empty(), typtype) {
        (false, _) => ValueKind::Other,
        (true, "e") => ValueKind::Text,
        (true, "d") => base.map(ValueKind::from_type_name).unwrap_or(ValueKind::Other),
        _ => ValueKind::Other,
    };
    UserType { name: format!("{qualified}{array}"), kind }
}

/// Reads [`TYPES_SQL`] rows into `into`.
async fn read_types(conn: &mut PgConnection, sql: String, into: &parking_lot::Mutex<HashMap<u32, UserType>>) -> Result<usize> {
    let rows = sqlx::raw_sql(AssertSqlSafe(sql)).fetch_all(&mut *conn).await?;
    let mut map = into.lock();
    for row in &rows {
        let get = |i: usize| -> Option<&str> { row.try_get_unchecked::<Option<&str>, _>(i).ok().flatten() };
        let Some(oid) = get(0).and_then(|o| o.parse::<u32>().ok()) else { continue };
        let t = user_type(get(1).unwrap_or_default(), get(2).unwrap_or_default(), get(3).unwrap_or_default(), get(4).unwrap_or_default(), get(5));
        map.insert(oid, t);
    }
    Ok(rows.len())
}

/// A result column: a type the driver knows by its name, the database's
/// own by the session's list; one neither knows is `oid N` (and its oid is
/// added to `missing`, to look up after the rows).
fn column(c: &sqlx::postgres::PgColumn, types: &HashMap<u32, UserType>, missing: &mut Vec<(usize, u32)>, i: usize) -> Column {
    let info = c.type_info();
    let oid = info.oid().map(|o| o.0);
    if let Some(t) = oid.and_then(|o| types.get(&o)) {
        return Column { name: c.name().to_string(), type_name: t.name.clone(), kind: t.kind };
    }
    match (info.name(), oid) {
        ("?", Some(o)) => {
            missing.push((i, o));
            Column { name: c.name().to_string(), type_name: format!("oid {o}"), kind: ValueKind::Other }
        }
        (name, _) => Column::new(c.name(), name),
    }
}

/// Formats a Postgres error with SQLSTATE, detail and hint — everything the
/// server told us, nothing hidden.
pub(crate) fn describe_error(e: &sqlx::Error) -> String {
    if let Some(db) = e.as_database_error() {
        if let Some(pg) = db.try_downcast_ref::<PgDatabaseError>() {
            let position = match pg.position() {
                Some(sqlx::postgres::PgErrorPosition::Original(p)) => Some(p),
                _ => None,
            };
            return error_text(pg.severity_str(), pg.code(), pg.message(), pg.detail(), pg.hint(), position);
        }
        return db.message().to_string();
    }
    e.to_string()
}

/// The text [`describe_error`] writes for a server error's fields:
/// `SEVERITY CODE: message`, then `DETAIL: …` and `HINT: …` when sent, and
/// the P field (`position`, 1-based characters) as a `POSITION: n` line,
/// which `DbError::position` reads and the displays leave out.
pub(crate) fn error_text(
    severity: &str,
    code: &str,
    message: &str,
    detail: Option<&str>,
    hint: Option<&str>,
    position: Option<usize>,
) -> String {
    let mut s = format!("{severity} {code}: {message}");
    if let Some(d) = detail {
        s.push_str(&format!("\nDETAIL: {d}"));
    }
    if let Some(h) = hint {
        s.push_str(&format!("\nHINT: {h}"));
    }
    if let Some(p) = position {
        s.push_str(&format!("\n{}{p}", crate::error::POSITION_LINE));
    }
    s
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
        // The database's own type names, for result columns. Without them
        // a column of one shows its oid; nothing else depends on them.
        let types = parking_lot::Mutex::new(HashMap::new());
        let sql = all_types_sql();
        let started = Instant::now();
        let status = match read_types(&mut session, sql.clone(), &types).await {
            Ok(n) => Ok(format!("{n} row{}", if n == 1 { "" } else { "s" })),
            Err(e) => Err(e.to_string()),
        };
        tracer.record(Origin::Internal, &sql, started, status);
        let settings = parking_lot::Mutex::new(reported_settings(&session));
        Ok((Self { session: Mutex::new(Some(session)), backend_pid, types, tracer: tracer.clone(), settings, answer: Default::default() }, info))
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
    /// What the server said with its answer to the last statement run here.
    pub(crate) fn last_answer(&self) -> LastAnswer {
        self.answer.lock().clone()
    }

    /// What is known of how this session's server reads text.
    pub(crate) fn server_settings(&self) -> Option<ServerSettings> {
        *self.settings.lock()
    }

    /// The notices the statement raised (`RAISE NOTICE`, warnings) go to
    /// the sink in order, also when it then fails.
    pub async fn execute(&self, stmt: &str, binds: &[Bind], sink: &mut Sink<'_>, early_stop: Option<&Canceller>) -> Result<Exec> {
        let mut guard = self.session.lock().await;
        let Some(conn) = guard.as_mut() else { return Ok(Exec::Error(crate::SESSION_CLOSED.into())) };
        // Notices from before (a statement whose sink was not a user's) are
        // not this statement's.
        conn.take_notices();
        conn.take_command_tags();
        *self.answer.lock() = LastAnswer::default();
        let r = Self::execute_on(conn, stmt, binds, sink, early_stop, &self.types, &self.tracer).await;
        let status = conn.server_transaction_status().await;
        *self.answer.lock() = LastAnswer { status, tags: conn.take_command_tags() };
        *self.settings.lock() = reported_settings(conn);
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
        types: &parking_lot::Mutex<HashMap<u32, UserType>>,
        tracer: &Tracer,
    ) -> Result<Exec> {
        let mut affected = 0u64;
        let mut bools: Vec<bool> = Vec::new();
        // Columns of a type the session's list did not have: (index, oid).
        let mut missing: Vec<(usize, u32)> = Vec::new();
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
                        let columns: Vec<Column> = {
                            let known = types.lock();
                            row.columns().iter().enumerate().map(|(i, c)| column(c, &known, &mut missing, i)).collect()
                        };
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
                            // Borrowed: this runs for every cell of every row.
                            let text: std::borrow::Cow<'_, str> = match row.try_get_unchecked::<&str, _>(i) {
                                Ok(text) => text.into(),
                                Err(_) => crate::undecodable("value").into(),
                            };
                            Some(match (*is_bool, text.as_ref()) {
                                (true, "t") => "true".into(),
                                (true, "f") => "false".into(),
                                (_, other) => other.into(),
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
                // An error among what is discarded is the statement's: it
                // failed, and in a transaction block that has aborted it.
                if let Err(e) = sqlx::Connection::ping(&mut *conn).await {
                    let ours = early_stop.is_some() && e.as_database_error().and_then(|d| d.code()).as_deref() == Some("57014");
                    if !ours {
                        sink.set_late_error(describe_error(&e));
                    }
                    sqlx::Connection::ping(&mut *conn).await.ok();
                }
            }
            Self::name_missing(conn, &missing, sink, types, tracer).await;
            return Ok(Exec::Rows);
        }
        if binds.is_empty() && returns_rows(stmt) {
            // Zero rows: the text protocol gave us no row to read columns from.
            if let Ok(desc) = (&mut *conn).prepare(AssertSqlSafe(stmt.to_string()).into_sql_str()).await {
                let columns = {
                    let known = types.lock();
                    desc.columns().iter().enumerate().map(|(i, c)| column(c, &known, &mut missing, i)).collect()
                };
                sink.set_columns(columns).await;
                Self::name_missing(conn, &missing, sink, types, tracer).await;
                return Ok(Exec::Rows);
            }
        }
        Ok(Exec::Affected(affected))
    }

    /// Looks up the types of `missing` columns (a type created after the
    /// session read its list), once per result, after its rows: names them
    /// in the result and keeps them for the session's next results. A
    /// failed lookup leaves `oid N`.
    async fn name_missing(
        conn: &mut PgConnection,
        missing: &[(usize, u32)],
        sink: &mut Sink<'_>,
        types: &parking_lot::Mutex<HashMap<u32, UserType>>,
        tracer: &Tracer,
    ) {
        if missing.is_empty() {
            return;
        }
        let mut oids: Vec<u32> = missing.iter().map(|(_, o)| *o).collect();
        oids.sort_unstable();
        oids.dedup();
        let sql = types_by_oid_sql(&oids);
        let started = Instant::now();
        let status = match read_types(conn, sql.clone(), types).await {
            Ok(n) => Ok(format!("{n} row{}", if n == 1 { "" } else { "s" })),
            Err(e) => Err(e.to_string()),
        };
        tracer.record(Origin::Internal, &sql, started, status);
        let known = types.lock();
        for (i, oid) in missing {
            if let Some(t) = known.get(oid) {
                sink.retype_column(*i, &t.name, t.kind);
            }
        }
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

    fn peer_closed(&self) -> Option<bool> {
        // Only while idle: the lock held keeps the socket open meanwhile.
        let guard = self.session.try_lock().ok()?;
        crate::link_probe::peer_closed(guard.as_ref()?.socket_fd()?)
    }
}

#[cfg(test)]
mod type_name_tests {
    use super::*;

    #[test]
    fn the_databases_own_types_are_named_by_schema_and_kind() {
        let t = |s, n, a, k, b| user_type(s, n, a, k, b);
        assert_eq!(t("lab", "item_category", "", "e", None), UserType { name: "lab.item_category".into(), kind: ValueKind::Text });
        assert_eq!(t("lab", "item_category", "[]", "e", None).name, "lab.item_category[]");
        assert_eq!(t("lab", "item_category", "[]", "e", None).kind, ValueKind::Other);
        // A domain takes its base type's kind; its own name never decides
        // it ("print_job" holds "INT").
        assert_eq!(t("public", "price", "", "d", Some("numeric(10,2)")).kind, ValueKind::Number);
        assert_eq!(t("public", "print_job", "", "c", None).kind, ValueKind::Other);
        assert_eq!(t("public", "citext", "", "b", None).name, "public.citext");
        assert_eq!(t("pg_catalog", "aclitem", "[]", "b", None).name, "aclitem[]");
    }

    #[test]
    fn the_lookup_by_oid_reads_only_those_oids_table_row_types_included() {
        let all = all_types_sql();
        assert!(all.contains("c.relkind = 'c'") && all.contains("NOT IN ('pg_catalog', 'information_schema')"), "{all}");
        let some = types_by_oid_sql(&[16423, 16500]);
        assert!(some.ends_with("WHERE t.oid IN (16423,16500)"), "{some}");
        assert!(!some.contains("{filter}") && !all.contains("{filter}"));
    }
}
