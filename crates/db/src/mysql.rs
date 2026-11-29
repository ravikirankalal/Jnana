use std::time::Instant;

use anyhow::{Context as _, Result};
use futures::TryStreamExt;
use sqlx::mysql::{MySqlConnectOptions, MySqlConnection, MySqlDatabaseError, MySqlPool, MySqlPoolOptions, MySqlSslMode};
use sqlx::{AssertSqlSafe, Column as _, ConnectOptions, Either, Executor, Row, SqlSafeStr, Statement as _, TypeInfo, ValueRef};
use tokio::sync::Mutex;

use super::{
    Column, ColumnInfo, ConnectionProfile, DbObject, Engine, Exec, ObjectKind, Origin, ServerInfo, Tracer,
    returns_rows, sql::quote_literal, stream::Sink,
};

pub struct MyBackend {
    session: Mutex<MySqlConnection>,
    meta: MySqlPool,
    connection_id: u64,
}

fn describe_error(e: &sqlx::Error) -> String {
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
    e.to_string()
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(2 + bytes.len() * 2);
    s.push_str("0x");
    for b in bytes.iter().take(512) {
        s.push_str(&format!("{b:02X}"));
    }
    if bytes.len() > 512 {
        s.push('…');
    }
    s
}

impl MyBackend {
    pub async fn connect(p: &ConnectionProfile, tracer: &Tracer) -> Result<(Self, ServerInfo)> {
        let mut opts = MySqlConnectOptions::new()
            .host(&p.host)
            .port(p.port)
            .username(&p.user)
            .password(&p.password)
            .ssl_mode(if p.tls { MySqlSslMode::Required } else { MySqlSslMode::Preferred })
            .disable_statement_logging();
        if !p.database.is_empty() {
            opts = opts.database(&p.database);
        }
        let mut session = opts.connect().await.map_err(|e| anyhow::anyhow!(describe_error(&e)))?;
        let sql = "SELECT VERSION(), COALESCE(DATABASE(), ''), CURRENT_USER(), CONNECTION_ID()";
        let started = Instant::now();
        let row = sqlx::raw_sql(sql).fetch_one(&mut session).await?;
        let get = |i: usize| -> String { row.try_get_unchecked::<&str, _>(i).unwrap_or_default().to_string() };
        let version = get(0);
        let info = ServerInfo {
            version: if version.to_lowercase().contains("mariadb") { format!("MariaDB {version}") } else { format!("MySQL {version}") },
            current_database: get(1),
            current_user: get(2),
            session_id: get(3),
        };
        tracer.record(Origin::Internal, sql, started, Ok("1 row".into()));
        let connection_id = info.session_id.parse().unwrap_or(0);
        let meta = MySqlPoolOptions::new().max_connections(2).min_connections(0).connect_lazy_with(opts);
        Ok((Self { session: Mutex::new(session), meta, connection_id }, info))
    }

    pub async fn execute(&self, stmt: &str, sink: &mut Sink<'_>) -> Result<Exec> {
        let mut conn = self.session.lock().await;
        let mut affected = 0u64;
        let mut ncols = 0;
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
                        ncols = columns.len();
                        sink.set_columns(columns).await;
                    }
                    if !sink.accept() {
                        break;
                    }
                    for i in 0..ncols {
                        let raw = row.try_get_raw(i)?;
                        let cell = if raw.is_null() {
                            None
                        } else {
                            match row.try_get_unchecked::<&str, _>(i) {
                                Ok(s) => Some(s.into()),
                                Err(_) => Some(
                                    row.try_get_unchecked::<&[u8], _>(i).map(hex).unwrap_or_else(|_| "<undecodable>".into()).into(),
                                ),
                            }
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
                self.kill_query(None).await.ok();
                // Drain the rest of the result (or the kill error) now.
                sqlx::Connection::ping(&mut *conn).await.ok();
            }
            return Ok(Exec::Rows);
        }
        if returns_rows(stmt) {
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

    async fn kill_query(&self, tracer: Option<&Tracer>) -> Result<()> {
        let sql = format!("KILL QUERY {}", self.connection_id);
        let started = Instant::now();
        let r = sqlx::raw_sql(AssertSqlSafe(sql.clone())).execute(&self.meta).await;
        if let Some(t) = tracer {
            t.record(Origin::Internal, &sql, started, r.as_ref().map(|_| "cancel requested".into()).map_err(describe_error));
        }
        r.map(|_| ()).map_err(|e| anyhow::anyhow!(describe_error(&e)))
    }

    pub async fn cancel(&self, tracer: &Tracer) -> Result<()> {
        self.kill_query(Some(tracer)).await
    }

    async fn meta_query(&self, sql: &str, tracer: &Tracer) -> Result<Vec<Vec<Option<String>>>> {
        let started = Instant::now();
        match sqlx::raw_sql(AssertSqlSafe(sql.to_string())).fetch_all(&self.meta).await {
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
        let sql = "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE, TABLE_ROWS, DATA_LENGTH + INDEX_LENGTH
FROM information_schema.TABLES
WHERE TABLE_SCHEMA NOT IN ('mysql', 'information_schema', 'performance_schema', 'sys')
ORDER BY TABLE_SCHEMA, TABLE_NAME";
        let rows = self.meta_query(sql, tracer).await?;
        Ok(rows
            .into_iter()
            .map(|r| DbObject {
                schema: r[0].clone().unwrap_or_default(),
                name: r[1].clone().unwrap_or_default(),
                kind: if r[2].as_deref() == Some("VIEW") { ObjectKind::View } else { ObjectKind::Table },
                row_estimate: r[3].as_deref().and_then(|s| s.parse().ok()),
                size_bytes: r[4].as_deref().and_then(|s| s.parse().ok()),
            })
            .collect())
    }

    pub async fn list_columns(&self, schema: &str, table: &str, tracer: &Tracer) -> Result<Vec<ColumnInfo>> {
        let (s, t) = (quote_literal(schema, Engine::MySql), quote_literal(table, Engine::MySql));
        let sql = format!(
            "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, COLUMN_DEFAULT
FROM information_schema.COLUMNS
WHERE TABLE_SCHEMA = {s} AND TABLE_NAME = {t}
ORDER BY ORDINAL_POSITION"
        );
        let rows = self.meta_query(&sql, tracer).await?;
        Ok(rows
            .into_iter()
            .map(|r| ColumnInfo {
                name: r[0].clone().unwrap_or_default(),
                data_type: r[1].clone().unwrap_or_default(),
                nullable: r[2].as_deref() == Some("YES"),
                primary_key: r[3].as_deref() == Some("PRI"),
                default: r[4].clone(),
            })
            .collect())
    }

    pub async fn close(&self) {
        self.meta.close().await;
    }
}
