use std::time::Instant;

use anyhow::{Context as _, Result};
use futures::TryStreamExt;
use sqlx::postgres::{PgConnectOptions, PgConnection, PgDatabaseError, PgPool, PgPoolOptions, PgSslMode};
use sqlx::{AssertSqlSafe, Column as _, ConnectOptions, Either, Executor, Row, SqlSafeStr, Statement as _, TypeInfo, ValueRef};
use tokio::sync::Mutex;

use super::{
    Column, ColumnInfo, ConnectionProfile, DbObject, Engine, Exec, ObjectKind, Origin, ServerInfo, Tracer,
    returns_rows, sql::quote_literal, stream::Sink,
};

pub struct PgBackend {
    session: Mutex<PgConnection>,
    /// Separate small pool for schema browsing and cancel requests, so the
    /// sidebar keeps working while a long query runs on the session.
    meta: PgPool,
    backend_pid: i32,
}

/// Formats a Postgres error with SQLSTATE, detail and hint — everything the
/// server told us, nothing hidden.
pub(super) fn describe_error(e: &sqlx::Error) -> String {
    if let Some(db) = e.as_database_error() {
        if let Some(pg) = db.try_downcast_ref::<PgDatabaseError>() {
            let mut s = format!("{} {}: {}", pg.severity_str(), pg.code(), pg.message());
            if let Some(d) = pg.detail() {
                s.push_str(&format!("\nDETAIL: {d}"));
            }
            if let Some(h) = pg.hint() {
                s.push_str(&format!("\nHINT: {h}"));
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

impl PgBackend {
    pub async fn connect(p: &ConnectionProfile, tracer: &Tracer) -> Result<(Self, ServerInfo)> {
        let opts = PgConnectOptions::new()
            .host(&p.host)
            .port(p.port)
            .username(&p.user)
            .password(&p.password)
            .database(if p.database.is_empty() { "postgres" } else { &p.database })
            .application_name("jnana")
            .ssl_mode(if p.tls { PgSslMode::Require } else { PgSslMode::Prefer })
            .disable_statement_logging();
        let mut session = opts.connect().await.map_err(|e| anyhow::anyhow!(describe_error(&e)))?;

        let sql = "SELECT version(), current_database(), current_user, pg_backend_pid()::text";
        let started = Instant::now();
        let row = sqlx::raw_sql(sql).fetch_one(&mut session).await?;
        let get = |i: usize| -> String { row.try_get_unchecked::<&str, _>(i).unwrap_or_default().to_string() };
        let info = ServerInfo {
            version: get(0).split(" on ").next().unwrap_or_default().to_string(),
            current_database: get(1),
            current_user: get(2),
            session_id: get(3),
        };
        tracer.record(Origin::Internal, sql, started, Ok("1 row".into()));
        let backend_pid = info.session_id.parse().unwrap_or(0);

        let meta = PgPoolOptions::new()
            .max_connections(2)
            .min_connections(0)
            .connect_lazy_with(opts);
        Ok((Self { session: Mutex::new(session), meta, backend_pid }, info))
    }

    /// `in_txn`: the session has an open transaction, so a fetch stopped early
    /// must not be cancelled (that would abort the transaction); the rest is
    /// drained instead.
    pub async fn execute(&self, stmt: &str, sink: &mut Sink<'_>, in_txn: bool) -> Result<Exec> {
        let mut conn = self.session.lock().await;
        let mut affected = 0u64;
        let mut bools: Vec<bool> = Vec::new();
        let mut stream = sqlx::raw_sql(AssertSqlSafe(stmt.to_string())).fetch_many(&mut *conn);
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
                if !in_txn {
                    // Stop the server from streaming rows nobody will look at.
                    self.cancel_backend(None).await.ok();
                }
                // Read up to ReadyForQuery now (discarding the remaining rows or
                // the cancellation error), so the next statement starts clean.
                sqlx::Connection::ping(&mut *conn).await.ok();
            }
            return Ok(Exec::Rows);
        }
        if returns_rows(stmt) {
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
        sqlx::Connection::ping(&mut *self.session.lock().await).await.is_ok()
    }

    async fn cancel_backend(&self, tracer: Option<&Tracer>) -> Result<()> {
        let sql = format!("SELECT pg_cancel_backend({})", self.backend_pid);
        let started = Instant::now();
        let r = sqlx::raw_sql(AssertSqlSafe(sql.clone())).execute(&self.meta).await;
        if let Some(t) = tracer {
            t.record(Origin::Internal, &sql, started, r.as_ref().map(|_| "cancel requested".into()).map_err(describe_error));
        }
        r.map(|_| ()).map_err(|e| anyhow::anyhow!(describe_error(&e)))
    }

    pub async fn cancel(&self, tracer: &Tracer) -> Result<()> {
        self.cancel_backend(Some(tracer)).await
    }

    async fn meta_query(&self, sql: &str, tracer: &Tracer) -> Result<Vec<Vec<Option<String>>>> {
        let started = Instant::now();
        let res = sqlx::raw_sql(AssertSqlSafe(sql.to_string())).fetch_all(&self.meta).await;
        match res {
            Ok(rows) => {
                tracer.record(Origin::Internal, sql, started, Ok(format!("{} rows", rows.len())));
                Ok(rows
                    .iter()
                    .map(|r| {
                        (0..r.columns().len())
                            .map(|i| r.try_get_unchecked::<Option<&str>, _>(i).ok().flatten().map(str::to_string))
                            .collect()
                    })
                    .collect())
            }
            Err(e) => {
                let msg = describe_error(&e);
                tracer.record(Origin::Internal, sql, started, Err(msg.clone()));
                Err(anyhow::anyhow!(msg)).context("loading schema")
            }
        }
    }

    pub async fn list_objects(&self, tracer: &Tracer) -> Result<Vec<DbObject>> {
        let sql = "SELECT n.nspname, c.relname, c.relkind::text, c.reltuples::bigint::text,
       pg_total_relation_size(c.oid)::text
FROM pg_class c
JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f')
  AND n.nspname NOT IN ('pg_catalog', 'information_schema')
  AND n.nspname NOT LIKE 'pg_toast%'
  AND n.nspname NOT LIKE 'pg_temp%'
ORDER BY 1, 2";
        let rows = self.meta_query(sql, tracer).await?;
        Ok(rows
            .into_iter()
            .map(|r| DbObject {
                schema: r[0].clone().unwrap_or_default(),
                name: r[1].clone().unwrap_or_default(),
                kind: match r[2].as_deref() {
                    Some("v") => ObjectKind::View,
                    Some("m") => ObjectKind::MaterializedView,
                    _ => ObjectKind::Table,
                },
                // reltuples is -1 for never-analyzed tables
                row_estimate: r[3].as_deref().and_then(|s| s.parse().ok()).filter(|n: &i64| *n >= 0),
                size_bytes: r[4].as_deref().and_then(|s| s.parse().ok()),
            })
            .collect())
    }

    pub async fn list_columns(&self, schema: &str, table: &str, tracer: &Tracer) -> Result<Vec<ColumnInfo>> {
        let (s, t) = (quote_literal(schema, Engine::Postgres), quote_literal(table, Engine::Postgres));
        let sql = format!(
            "SELECT a.attname, format_type(a.atttypid, a.atttypmod), (NOT a.attnotnull)::text,
       COALESCE(i.indisprimary, false)::text, pg_get_expr(d.adbin, d.adrelid)
FROM pg_attribute a
JOIN pg_class c ON c.oid = a.attrelid
JOIN pg_namespace n ON n.oid = c.relnamespace
LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
LEFT JOIN pg_index i ON i.indrelid = c.oid AND i.indisprimary AND a.attnum = ANY(i.indkey)
WHERE n.nspname = {s} AND c.relname = {t} AND a.attnum > 0 AND NOT a.attisdropped
ORDER BY a.attnum"
        );
        let rows = self.meta_query(&sql, tracer).await?;
        Ok(rows
            .into_iter()
            .map(|r| ColumnInfo {
                name: r[0].clone().unwrap_or_default(),
                data_type: r[1].clone().unwrap_or_default(),
                nullable: r[2].as_deref() == Some("true"),
                primary_key: r[3].as_deref() == Some("true"),
                default: r[4].clone(),
            })
            .collect())
    }

    pub async fn close(&self) {
        self.meta.close().await;
    }
}
