use std::time::Instant;

use anyhow::{Context as _, Result};
use futures::TryStreamExt;
use sqlx::postgres::{PgConnectOptions, PgConnection, PgDatabaseError, PgPool, PgPoolOptions, PgSslMode};
use sqlx::{AssertSqlSafe, Column as _, ConnectOptions, Either, Executor, Row, SqlSafeStr, Statement as _, TypeInfo, ValueRef};
use tokio::sync::Mutex;

use super::{
    connect::Endpoint,
    Column, ColumnInfo, ConnectionProfile, DbObject, Engine, Exec, ObjectKind, Origin, ServerInfo, Tracer,
    inspect::{self, ConstraintInfo, ConstraintKind, IndexInfo, PgColumnDef, TableDetails},
    returns_rows,
    sql::{quote_ident, quote_literal},
    stream::Sink,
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

    pub async fn connect(p: &ConnectionProfile, ep: &Endpoint, tracer: &Tracer) -> Result<(Self, ServerInfo)> {
        let opts = Self::options(p, ep);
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

    pub(crate) async fn meta_query(&self, sql: &str, tracer: &Tracer) -> Result<Vec<Vec<Option<String>>>> {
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
                foreign_key: false,
                default: r[4].clone(),
            })
            .collect())
    }

    /// Columns, indexes, constraints, composed DDL and size of one relation,
    /// from the catalog (four queries on the metadata pool).
    pub async fn table_details(&self, schema: &str, name: &str, tracer: &Tracer) -> Result<TableDetails> {
        let (s, t) = (quote_literal(schema, Engine::Postgres), quote_literal(name, Engine::Postgres));
        let rel = self
            .meta_query(
                &format!(
                    "SELECT c.oid::text, c.relkind::text, c.reltuples::bigint::text, pg_total_relation_size(c.oid)::text,
       CASE WHEN c.relkind = 'p' THEN pg_get_partkeydef(c.oid) END,
       CASE WHEN c.relkind IN ('v', 'm') THEN pg_get_viewdef(c.oid, true) END
FROM pg_class c
JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE n.nspname = {s} AND c.relname = {t}"
                ),
                tracer,
            )
            .await?;
        let Some(rel) = rel.into_iter().next() else {
            anyhow::bail!("{schema}.{name} no longer exists");
        };
        let oid: u32 = rel[0].as_deref().and_then(|o| o.parse().ok()).context("reading the table's oid")?;
        let relkind = rel[1].clone().unwrap_or_default();
        let kind = match relkind.as_str() {
            "v" => ObjectKind::View,
            "m" => ObjectKind::MaterializedView,
            _ => ObjectKind::Table,
        };

        let cols = self
            .meta_query(
                &format!(
                    "SELECT a.attname, format_type(a.atttypid, a.atttypmod), a.attnotnull::text,
       pg_get_expr(d.adbin, d.adrelid), a.attidentity::text, a.attgenerated::text,
       EXISTS (SELECT 1 FROM pg_index i
               WHERE i.indrelid = a.attrelid AND i.indisprimary AND a.attnum = ANY(i.indkey))::text
FROM pg_attribute a
LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
WHERE a.attrelid = {oid} AND a.attnum > 0 AND NOT a.attisdropped
ORDER BY a.attnum"
                ),
                tracer,
            )
            .await?;
        let defs: Vec<PgColumnDef> = cols
            .iter()
            .map(|r| PgColumnDef {
                name: r[0].clone().unwrap_or_default(),
                data_type: r[1].clone().unwrap_or_default(),
                not_null: r[2].as_deref() == Some("true"),
                default: r[3].clone(),
                identity: r[4].as_deref().and_then(|c| c.chars().next()).filter(|c| matches!(c, 'a' | 'd')),
                generated: r[5].as_deref() == Some("s"),
            })
            .collect();
        let columns: Vec<ColumnInfo> = cols
            .iter()
            .zip(&defs)
            .map(|(r, d)| ColumnInfo {
                name: d.name.clone(),
                data_type: d.data_type.clone(),
                nullable: !d.not_null,
                primary_key: r[6].as_deref() == Some("true"),
                foreign_key: false,
                default: d.default.clone(),
            })
            .collect();

        // Column lists use the unit separator: names may hold commas.
        let cons = self
            .meta_query(
                &format!(
                    "SELECT con.conname, con.contype::text, pg_get_constraintdef(con.oid, true),
       array_to_string(ARRAY(
         SELECT a.attname FROM unnest(con.conkey) WITH ORDINALITY k(n, o)
         JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.n ORDER BY k.o), chr(31)),
       CASE WHEN con.contype = 'f' THEN con.confrelid::regclass::text || '(' || array_to_string(ARRAY(
         SELECT quote_ident(a.attname) FROM unnest(con.confkey) WITH ORDINALITY k(n, o)
         JOIN pg_attribute a ON a.attrelid = con.confrelid AND a.attnum = k.n ORDER BY k.o), ', ') || ')' END,
       con.confdeltype::text
FROM pg_constraint con
WHERE con.conrelid = {oid} AND con.contype IN ('p', 'u', 'f', 'c', 'x')
ORDER BY CASE con.contype WHEN 'p' THEN 0 WHEN 'u' THEN 1 WHEN 'f' THEN 2 ELSE 3 END, con.conname"
                ),
                tracer,
            )
            .await?;
        let mut constraints = Vec::new();
        let mut ddl_constraints = Vec::new();
        for r in &cons {
            let name = r[0].clone().unwrap_or_default();
            let def = r[2].clone().unwrap_or_default();
            let kind = match r[1].as_deref() {
                Some("p") => ConstraintKind::PrimaryKey,
                Some("u") => ConstraintKind::Unique,
                Some("f") => ConstraintKind::ForeignKey,
                Some("c") => ConstraintKind::Check,
                _ => ConstraintKind::Other,
            };
            let on_delete = if kind == ConstraintKind::ForeignKey {
                r[5].as_deref().and_then(inspect::pg_fk_rule).map(str::to_string)
            } else {
                None
            };
            ddl_constraints.push((name.clone(), def.clone()));
            constraints.push(ConstraintInfo {
                definition: inspect::display_definition(&def, kind, on_delete.as_deref()),
                name,
                kind,
                columns: r[3].as_deref().map(|c| c.split('\u{1f}').map(str::to_string).collect()).unwrap_or_default(),
                references: r[4].clone(),
                on_delete,
            });
        }

        let idx = self
            .meta_query(
                &format!(
                    "SELECT ic.relname, i.indisprimary::text, i.indisunique::text, pg_get_indexdef(i.indexrelid),
       pg_relation_size(i.indexrelid)::text,
       EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conindid = i.indexrelid AND k.conrelid = i.indrelid)::text
FROM pg_index i
JOIN pg_class ic ON ic.oid = i.indexrelid
WHERE i.indrelid = {oid}
ORDER BY i.indisprimary DESC, ic.relname"
                ),
                tracer,
            )
            .await?;
        let mut indexes = Vec::new();
        let mut ddl_indexes = Vec::new();
        for r in &idx {
            let def = r[3].clone().unwrap_or_default();
            let (method, cols) = inspect::pg_index_parts(&def);
            if r[5].as_deref() != Some("true") {
                // Indexes a constraint owns are part of the constraint's DDL.
                ddl_indexes.push(def.clone());
            }
            indexes.push(IndexInfo {
                name: r[0].clone().unwrap_or_default(),
                primary: r[1].as_deref() == Some("true"),
                unique: r[2].as_deref() == Some("true"),
                method,
                columns: cols,
                size_bytes: r[4].as_deref().and_then(|v| v.parse().ok()),
            });
        }

        let qualified = format!("{}.{}", quote_ident(schema, Engine::Postgres), quote_ident(name, Engine::Postgres));
        let ddl = match kind {
            ObjectKind::Table => inspect::compose_pg_create_table(
                &qualified,
                &defs,
                &ddl_constraints,
                &ddl_indexes,
                rel[4].as_deref(),
            ),
            ObjectKind::View | ObjectKind::MaterializedView => {
                let mut ddl = inspect::compose_pg_view(
                    &qualified,
                    kind == ObjectKind::MaterializedView,
                    rel[5].as_deref().unwrap_or_default(),
                );
                for ix in &ddl_indexes {
                    ddl.push_str("\n\n");
                    ddl.push_str(&inspect::pg_index_statement(ix));
                }
                ddl
            }
        };
        Ok(TableDetails {
            schema: schema.to_string(),
            name: name.to_string(),
            kind,
            columns,
            indexes,
            constraints,
            ddl: Ok(ddl),
            // reltuples is -1 for never-analyzed tables
            row_estimate: rel[2].as_deref().and_then(|v| v.parse().ok()).filter(|n: &i64| *n >= 0),
            size_bytes: rel[3].as_deref().and_then(|v| v.parse().ok()),
        })
    }

    pub async fn close(&self) {
        self.meta.close().await;
    }
}
