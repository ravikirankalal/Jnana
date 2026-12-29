//! The connection's reads for the page, on the metadata session, listed in
//! Activity like Jnana's other reads.
//!
//! Not here: each engine's dictionary queries (`engine/<name>/table.rs`), the
//! scheduler (`crate::meta`).

use std::sync::Arc;

use super::check::{CHECK_LIMIT, CheckAnswer, CheckWhat, DraftCheck};
use super::table::{Rights, TableSchema};
use crate::engine::{mysql, oracle, postgres};
use crate::meta::{MetaBackend, MetaKey, MetaOutput};
use crate::{Connection, Engine, MetaRequest, MetaTicket, Tracer};

/// Columns a foreign key can point at: a table's primary key or a unique.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyTarget {
    pub schema: String,
    pub table: String,
    pub columns: Vec<String>,
    /// The columns' types, as the server writes them.
    pub types: Vec<String>,
    pub primary: bool,
}

/// What the engines' readers need from the connection.
#[derive(Clone)]
struct Facts {
    version: String,
    user: String,
    sql_mode: String,
}

async fn read_table(b: &MetaBackend, f: &Facts, schema: &str, name: Option<&str>, t: &Tracer) -> anyhow::Result<TableSchema> {
    match b {
        MetaBackend::Postgres(m) => postgres::table::read(m, &f.version, schema, name, t).await,
        MetaBackend::MySql(m) => mysql::table::read(m, &f.version, &f.sql_mode, schema, name, t).await,
        MetaBackend::Oracle(m) => oracle::table::read(m, &f.version, &f.user, schema, name, t).await,
        #[cfg(any(test, feature = "test-support"))]
        MetaBackend::Fake => anyhow::bail!("no server"),
    }
}

/// One check's rows, under the server's own time limit where it has one.
async fn answer(b: &MetaBackend, version: &str, sql: &str, t: &Tracer) -> anyhow::Result<Vec<Vec<Option<String>>>> {
    let millis = CHECK_LIMIT.as_millis();
    match b {
        MetaBackend::Postgres(m) => {
            m.meta_query(&format!("SET statement_timeout = {millis}"), t).await?;
            let rows = m.meta_query(sql, t).await;
            m.meta_query("RESET statement_timeout", t).await?;
            rows
        }
        MetaBackend::MySql(m) => {
            let variable = if version.to_ascii_lowercase().contains("mariadb") {
                ("max_statement_time", CHECK_LIMIT.as_secs() as u128)
            } else {
                ("max_execution_time", millis)
            };
            m.meta_query(&format!("SET SESSION {} = {}", variable.0, variable.1), t).await?;
            let rows = m.meta_query(sql, t).await;
            m.meta_query(&format!("SET SESSION {} = DEFAULT", variable.0), t).await?;
            rows
        }
        // Oracle has no statement limit to set: the exchange is cut and the
        // metadata session given up (the next read opens a new one).
        // Live: `live_a_slow_check_is_cut_and_reads_go_on`.
        MetaBackend::Oracle(m) => match tokio::time::timeout(CHECK_LIMIT, m.meta_query(sql, t)).await {
            Ok(rows) => rows,
            Err(_) => {
                let _ = tokio::time::timeout(CHECK_LIMIT, m.close()).await;
                anyhow::bail!("statement timeout")
            }
        },
        #[cfg(any(test, feature = "test-support"))]
        MetaBackend::Fake => Ok(Vec::new()),
    }
}

/// Whether the server stopped the read at its limit.
fn timed_out(message: &str) -> bool {
    // By the error number where there is one (MariaDB 1969, MySQL 3024):
    // the words change between versions.
    let message = message.to_ascii_lowercase();
    ["statement timeout", "error 1969", "error 3024", "max_statement_time", "maximum statement execution time"]
        .iter()
        .any(|m| message.contains(m))
}

impl Connection {
    fn facts(&self) -> Facts {
        Facts {
            version: self.info.version.clone(),
            user: self.info.current_user.clone(),
            sql_mode: self.profile.engine_settings.mysql.sql_mode.clone(),
        }
    }

    /// The full description of a table. Fails for a view or a table that is
    /// no longer there, in words to show.
    pub fn table_schema(&self, schema: &str, name: &str, r: MetaRequest) -> MetaTicket<Arc<TableSchema>> {
        self.schema_read(schema, Some(name), r)
    }

    /// What a new table in `schema` starts from: version, the database's own
    /// types and the right to create. No name, columns or keys.
    pub fn new_table_schema(&self, schema: &str, r: MetaRequest) -> MetaTicket<Arc<TableSchema>> {
        self.schema_read(schema, None, r)
    }

    fn schema_read(&self, schema: &str, name: Option<&str>, r: MetaRequest) -> MetaTicket<Arc<TableSchema>> {
        let (s, n) = (schema.to_string(), name.map(str::to_string));
        let facts = self.facts();
        let read_only = self.profile.read_only;
        self.submit(
            MetaKey::TableSchema(s.clone(), n.clone()),
            r,
            move |b, t| {
                let (s, n, facts) = (s.clone(), n.clone(), facts.clone());
                Box::pin(async move {
                    let mut table = read_table(&b, &facts, &s, n.as_deref(), &t).await?;
                    if read_only {
                        table.rights = Rights::ReadOnly;
                    }
                    Ok(MetaOutput::TableSchema(Arc::new(table)))
                })
            },
            |o| match o {
                MetaOutput::TableSchema(v) => Some(v),
                _ => None,
            },
        )
    }

    /// Whether something in `schema` already has this table's name (a table, a
    /// view…): asked for a new table's draft, which may have been created by a
    /// run that was cut off before it said so.
    pub fn table_name_taken(&self, schema: &str, name: &str, r: MetaRequest) -> MetaTicket<bool> {
        let (s, n) = (schema.to_string(), name.to_string());
        self.submit(
            MetaKey::NameTaken(s.clone(), n.clone()),
            r,
            move |b, t| {
                let (s, n) = (s.clone(), n.clone());
                Box::pin(async move {
                    let q = |engine: Engine, v: &str| crate::sql::quote_literal(v, engine);
                    let rows = match &*b {
                        MetaBackend::Postgres(m) => {
                            let sql = format!(
                                "SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE n.nspname = {} AND c.relname = {}",
                                q(Engine::Postgres, &s),
                                q(Engine::Postgres, &n)
                            );
                            m.meta_query(&sql, &t).await
                        }
                        MetaBackend::MySql(m) => {
                            let sql = format!(
                                "SELECT 1 FROM information_schema.TABLES WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {}",
                                q(Engine::MySql, &s),
                                q(Engine::MySql, &n)
                            );
                            m.meta_query(&sql, &t).await
                        }
                        MetaBackend::Oracle(m) => {
                            let sql = format!(
                                "SELECT 1 FROM all_objects WHERE owner = {} AND object_name = {}
AND object_type IN ('TABLE', 'VIEW', 'MATERIALIZED VIEW', 'SYNONYM', 'SEQUENCE')",
                                q(Engine::Oracle, &s),
                                q(Engine::Oracle, &n)
                            );
                            m.meta_query(&sql, &t).await
                        }
                        #[cfg(any(test, feature = "test-support"))]
                        MetaBackend::Fake => Ok(Vec::new()),
                    }?;
                    Ok(MetaOutput::NameTaken(!rows.is_empty()))
                })
            },
            |o| match o {
                MetaOutput::NameTaken(v) => Some(v),
                _ => None,
            },
        )
    }

    /// Every primary key and unique of `schema`, or of every user schema.
    pub fn key_targets(&self, schema: Option<&str>, r: MetaRequest) -> MetaTicket<Arc<Vec<KeyTarget>>> {
        let s = schema.map(str::to_string);
        self.submit(
            MetaKey::KeyTargets(s.clone()),
            r,
            move |b, t| {
                let s = s.clone();
                Box::pin(async move {
                    let targets = match &*b {
                        MetaBackend::Postgres(m) => postgres::table::key_targets(m, s.as_deref(), &t).await,
                        MetaBackend::MySql(m) => mysql::table::key_targets(m, s.as_deref(), &t).await,
                        MetaBackend::Oracle(m) => oracle::table::key_targets(m, s.as_deref(), &t).await,
                        #[cfg(any(test, feature = "test-support"))]
                        MetaBackend::Fake => Ok(Vec::new()),
                    }?;
                    Ok(MetaOutput::KeyTargets(Arc::new(targets)))
                })
            },
            |o| match o {
                MetaOutput::KeyTargets(v) => Some(v),
                _ => None,
            },
        )
    }

    /// Runs one check, for at most [`super::CHECK_LIMIT`].
    pub fn draft_check(&self, check: &DraftCheck, r: MetaRequest) -> MetaTicket<Arc<CheckAnswer>> {
        let sql = check.sql.clone();
        let names = matches!(check.what, CheckWhat::ViewsUsing { .. });
        let version = self.info.version.clone();
        self.submit(
            MetaKey::Check(sql.clone()),
            r,
            move |b, t| {
                let (sql, version) = (sql.clone(), version.clone());
                Box::pin(async move {
                    // A refusal is an answer: the read isn't tried again.
                    let found = match answer(&b, &version, &sql, &t).await {
                        Ok(rows) if names => {
                            CheckAnswer::Names(rows.into_iter().filter_map(|r| r.into_iter().next().flatten()).collect())
                        }
                        Ok(rows) => rows
                            .first()
                            .and_then(|r| r.first().cloned().flatten())
                            .and_then(|v| v.parse().ok())
                            .map_or_else(|| CheckAnswer::Failed("The server returned no count.".into()), CheckAnswer::Count),
                        Err(e) => {
                            let message = e.root_cause().to_string();
                            if timed_out(&message) { CheckAnswer::TooSlow } else { CheckAnswer::Failed(message) }
                        }
                    };
                    Ok(MetaOutput::Check(Arc::new(found)))
                })
            },
            |o| match o {
                MetaOutput::Check(v) => Some(v),
                _ => None,
            },
        )
    }
}
