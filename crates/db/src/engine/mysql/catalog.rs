//! MySQL / MariaDB dictionary readers over the metadata session.

use std::time::Instant;

use anyhow::{Context as _, Result};
use sqlx::mysql::MySqlConnection;
use sqlx::{AssertSqlSafe, Row};
use tokio::sync::Mutex;

use crate::{
    ColumnInfo, DbObject, Engine, ObjectKind, Origin, Tracer,
    catalog::my_server_filled,
    inspect::{self, ConstraintInfo, ConstraintKind, IndexInfo, TableDetails},
    engine::mysql::driver::describe_error,
    sql::{quote_ident, quote_literal},
};

/// An expression as MySQL 8's `information_schema` lists it (a CHECK clause,
/// an expression default, a generation expression), as `SHOW CREATE TABLE`
/// writes it: one level of backslashes less. MariaDB lists them as written.
pub(crate) fn listed_expression(listed: &str) -> String {
    let mut out = String::with_capacity(listed.len());
    let mut chars = listed.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push(chars.next().unwrap_or('\\')),
            c => out.push(c),
        }
    }
    out
}

/// The metadata session of a MySQL connection (one, opened lazily by the
/// scheduler).
pub(crate) struct MyMeta {
    conn: Mutex<MySqlConnection>,
    /// Whether the server is MariaDB, read once (`SELECT VERSION()`).
    mariadb: std::sync::OnceLock<bool>,
}

impl MyMeta {
    pub(crate) fn new(conn: MySqlConnection) -> Self {
        Self { conn: Mutex::new(conn), mariadb: std::sync::OnceLock::new() }
    }

    pub(crate) async fn ping(&self) -> bool {
        sqlx::Connection::ping(&mut *self.conn.lock().await).await.is_ok()
    }

    async fn is_mariadb(&self, tracer: &Tracer) -> bool {
        if let Some(&m) = self.mariadb.get() {
            return m;
        }
        let Ok(rows) = self.meta_query("SELECT VERSION()", tracer).await else { return false };
        let m = rows.first().and_then(|r| r.first().cloned().flatten()).is_some_and(|v| v.to_lowercase().contains("mariadb"));
        *self.mariadb.get_or_init(|| m)
    }

    pub(crate) async fn meta_query(&self, sql: &str, tracer: &Tracer) -> Result<Vec<Vec<Option<String>>>> {
        let started = Instant::now();
        match sqlx::raw_sql(AssertSqlSafe(sql.to_string())).fetch_all(&mut *self.conn.lock().await).await {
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

    pub(crate) async fn list_objects(&self, tracer: &Tracer) -> Result<Vec<DbObject>> {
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

    /// The same list from the names and kinds alone: MariaDB answers them
    /// from the directory and the `.frm` files, opening no table.
    pub(crate) async fn list_object_names(&self, tracer: &Tracer) -> Result<Vec<DbObject>> {
        let sql = "SELECT TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE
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
                row_estimate: None,
                size_bytes: None,
            })
            .collect())
    }

    pub(crate) async fn list_columns(&self, schema: &str, table: &str, tracer: &Tracer) -> Result<Vec<ColumnInfo>> {
        let (s, t) = (quote_literal(schema, Engine::MySql), quote_literal(table, Engine::MySql));
        let sql = format!(
            "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, COLUMN_DEFAULT, EXTRA, COLUMN_COMMENT
FROM information_schema.COLUMNS
WHERE TABLE_SCHEMA = {s} AND TABLE_NAME = {t}
ORDER BY ORDINAL_POSITION"
        );
        let rows = self.meta_query(&sql, tracer).await?;
        // MariaDB writes the word NULL for a nullable column without a
        // default (a text default stands in quotes there).
        let says_null = |r: &Vec<Option<String>>| r[4].as_deref() == Some("NULL");
        let null_is_none = rows.iter().any(says_null) && self.is_mariadb(tracer).await;
        Ok(rows
            .into_iter()
            .map(|r| {
                let default = r[4].clone().filter(|_| !(null_is_none && says_null(&r)));
                // MySQL alone says so of an expression default.
                let expression = r[5].as_deref().is_some_and(|extra| extra.contains("DEFAULT_GENERATED"));
                let default = if expression { default.map(|d| listed_expression(&d)) } else { default };
                let (default, generated) = my_server_filled(default, r[5].as_deref());
                ColumnInfo {
                    name: r[0].clone().unwrap_or_default(),
                    data_type: r[1].clone().unwrap_or_default(),
                    nullable: r[2].as_deref() == Some("YES"),
                    primary_key: r[3].as_deref() == Some("PRI"),
                    foreign_key: false,
                    default,
                    bind_type: None,
                    generated,
                    comment: inspect::comment(r[6].clone()),
                }
            })
            .collect())
    }

    /// Every column of `schema`, or of every user schema, in one query.
    pub(crate) async fn all_columns(&self, schema: Option<&str>, tracer: &Tracer) -> Result<Vec<crate::catalog::CatalogColumn>> {
        let rows = self.meta_query(&crate::catalog::my_all_columns_sql(schema), tracer).await?;
        Ok(rows.iter().map(crate::catalog::my_column).collect())
    }

    /// Every foreign key of `schema`, or of every user schema, in one query.
    pub(crate) async fn foreign_keys(&self, schema: Option<&str>, tracer: &Tracer) -> Result<Vec<crate::catalog::ForeignKey>> {
        let rows = self.meta_query(&crate::catalog::my_foreign_keys_sql(schema), tracer).await?;
        Ok(crate::catalog::group_foreign_keys(&rows, crate::catalog::text_rule))
    }

    /// Columns, indexes and constraints from `information_schema`, the DDL
    /// from `SHOW CREATE TABLE`. Index sizes are not reported (they need read
    /// access to `mysql.innodb_index_stats`).
    pub(crate) async fn table_details(&self, schema: &str, name: &str, tracer: &Tracer) -> Result<TableDetails> {
        let (s, t) = (quote_literal(schema, Engine::MySql), quote_literal(name, Engine::MySql));
        let rel = self
            .meta_query(
                &format!(
                    "SELECT TABLE_TYPE, TABLE_ROWS, DATA_LENGTH + INDEX_LENGTH, TABLE_COMMENT
FROM information_schema.TABLES
WHERE TABLE_SCHEMA = {s} AND TABLE_NAME = {t}"
                ),
                tracer,
            )
            .await?;
        let Some(rel) = rel.into_iter().next() else {
            anyhow::bail!("{schema}.{name} no longer exists");
        };
        let kind = if rel[0].as_deref() == Some("VIEW") { ObjectKind::View } else { ObjectKind::Table };
        let mut columns = self.list_columns(schema, name, tracer).await?;
        // A generated column has no COLUMN_DEFAULT: its expression is kept
        // apart, and asked for only when there is one.
        if columns.iter().any(|c| c.generated) {
            let mariadb = self.is_mariadb(tracer).await;
            let rows = self
                .meta_query(
                    &format!(
                        "SELECT COLUMN_NAME, GENERATION_EXPRESSION FROM information_schema.COLUMNS
WHERE TABLE_SCHEMA = {s} AND TABLE_NAME = {t}"
                    ),
                    tracer,
                )
                .await
                .unwrap_or_default();
            for c in columns.iter_mut().filter(|c| c.generated && c.default.is_none()) {
                c.default = rows
                    .iter()
                    .find(|r| r[0].as_deref() == Some(c.name.as_str()))
                    .and_then(|r| r[1].clone())
                    .filter(|e| !e.is_empty())
                    .map(|e| if mariadb { e } else { listed_expression(&e) });
            }
        }

        let idx = self
            .meta_query(
                &format!(
                    "SELECT INDEX_NAME, MIN(NON_UNIQUE), MIN(INDEX_TYPE),
       GROUP_CONCAT(CONCAT(COALESCE(COLUMN_NAME, '(expression)'),
                           IF(SUB_PART IS NULL, '', CONCAT('(', SUB_PART, ')')),
                           IF(COLLATION = 'D', ' DESC', ''))
                    ORDER BY SEQ_IN_INDEX SEPARATOR ', ')
FROM information_schema.STATISTICS
WHERE TABLE_SCHEMA = {s} AND TABLE_NAME = {t}
GROUP BY INDEX_NAME
ORDER BY INDEX_NAME = 'PRIMARY' DESC, INDEX_NAME"
                ),
                tracer,
            )
            .await?;
        let indexes = idx
            .into_iter()
            .map(|r| {
                let name = r[0].clone().unwrap_or_default();
                IndexInfo {
                    primary: name == "PRIMARY",
                    unique: r[1].as_deref() == Some("0"),
                    method: r[2].clone(),
                    columns: r[3].clone().unwrap_or_default(),
                    size_bytes: None,
                    name,
                }
            })
            .collect();

        let cons = self
            .meta_query(
                &format!(
                    "SELECT tc.CONSTRAINT_NAME, tc.CONSTRAINT_TYPE,
       GROUP_CONCAT(k.COLUMN_NAME ORDER BY k.ORDINAL_POSITION SEPARATOR '\x1f'),
       MAX(k.REFERENCED_TABLE_SCHEMA), MAX(k.REFERENCED_TABLE_NAME),
       GROUP_CONCAT(k.REFERENCED_COLUMN_NAME ORDER BY k.ORDINAL_POSITION SEPARATOR ', '),
       MAX(rc.DELETE_RULE)
FROM information_schema.TABLE_CONSTRAINTS tc
LEFT JOIN information_schema.KEY_COLUMN_USAGE k
  ON k.CONSTRAINT_SCHEMA = tc.CONSTRAINT_SCHEMA AND k.CONSTRAINT_NAME = tc.CONSTRAINT_NAME
 AND k.TABLE_SCHEMA = tc.TABLE_SCHEMA AND k.TABLE_NAME = tc.TABLE_NAME
LEFT JOIN information_schema.REFERENTIAL_CONSTRAINTS rc
  ON rc.CONSTRAINT_SCHEMA = tc.CONSTRAINT_SCHEMA AND rc.CONSTRAINT_NAME = tc.CONSTRAINT_NAME
 AND rc.TABLE_NAME = tc.TABLE_NAME
WHERE tc.TABLE_SCHEMA = {s} AND tc.TABLE_NAME = {t}
GROUP BY tc.CONSTRAINT_NAME, tc.CONSTRAINT_TYPE
ORDER BY FIELD(tc.CONSTRAINT_TYPE, 'PRIMARY KEY', 'UNIQUE', 'FOREIGN KEY', 'CHECK'), tc.CONSTRAINT_NAME"
                ),
                tracer,
            )
            .await?;
        // CHECK_CONSTRAINTS exists from MySQL 8.0.16 / MariaDB 10.2; older
        // servers simply show checks without their clause. MariaDB names
        // checks per table (a column check is named after its column), so
        // its TABLE_NAME narrows them; MySQL has no such column and names
        // them per schema.
        let mariadb = self.is_mariadb(tracer).await;
        let table_filter = if mariadb { format!(" AND TABLE_NAME = {t}") } else { String::new() };
        let checks: std::collections::HashMap<String, String> = self
            .meta_query(
                &format!(
                    "SELECT CONSTRAINT_NAME, CHECK_CLAUSE FROM information_schema.CHECK_CONSTRAINTS WHERE CONSTRAINT_SCHEMA = {s}{table_filter}"
                ),
                tracer,
            )
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|r| Some((r[0].clone()?, r[1].clone()?)))
            .map(|(name, clause)| (name, if mariadb { clause } else { listed_expression(&clause) }))
            .collect();
        let constraints = cons
            .into_iter()
            .map(|r| {
                let name = r[0].clone().unwrap_or_default();
                let columns: Vec<String> =
                    r[2].as_deref().map(|c| c.split('\u{1f}').map(str::to_string).collect()).unwrap_or_default();
                let quoted = columns.iter().map(|c| quote_ident(c, Engine::MySql)).collect::<Vec<_>>().join(", ");
                let (kind, references, on_delete, definition) = match r[1].as_deref() {
                    Some("PRIMARY KEY") => (ConstraintKind::PrimaryKey, None, None, format!("PRIMARY KEY ({quoted})")),
                    Some("UNIQUE") => (ConstraintKind::Unique, None, None, format!("UNIQUE ({quoted})")),
                    Some("FOREIGN KEY") => {
                        let table = r[4].clone().unwrap_or_default();
                        let table = match r[3].as_deref() {
                            Some(rs) if rs != schema => format!("{}.{}", quote_ident(rs, Engine::MySql), quote_ident(&table, Engine::MySql)),
                            _ => quote_ident(&table, Engine::MySql),
                        };
                        let references = format!("{table}({})", r[5].clone().unwrap_or_default());
                        let rule = r[6].clone();
                        let quoted_cols: Vec<String> = columns.iter().map(|c| quote_ident(c, Engine::MySql)).collect();
                        let def = inspect::foreign_key_definition(&quoted_cols, &references, rule.as_deref());
                        (ConstraintKind::ForeignKey, Some(references), rule, def)
                    }
                    Some("CHECK") => {
                        let clause = checks.get(&name).cloned().unwrap_or_default();
                        (ConstraintKind::Check, None, None, format!("CHECK ({clause})"))
                    }
                    _ => (ConstraintKind::Other, None, None, String::new()),
                };
                ConstraintInfo { name, kind, columns, definition, references, on_delete }
            })
            .collect();

        let show = format!("SHOW CREATE TABLE {}.{}", quote_ident(schema, Engine::MySql), quote_ident(name, Engine::MySql));
        let ddl = match self.meta_query(&show, tracer).await {
            Ok(rows) => rows
                .into_iter()
                .next()
                .and_then(|r| r.get(1).cloned().flatten())
                .map(|d| format!("{d};"))
                .ok_or_else(|| "The server returned no definition.".to_string()),
            Err(e) => Err(format!("{e:#}")),
        };
        Ok(TableDetails {
            schema: schema.to_string(),
            name: name.to_string(),
            kind,
            // A view has no comment of its own here: the server says `VIEW`,
            // or why it can no longer be read.
            comment: if kind == ObjectKind::View { None } else { inspect::comment(rel[3].clone()) },
            columns,
            indexes,
            constraints,
            ddl,
            row_estimate: rel[1].as_deref().and_then(|v| v.parse().ok()),
            size_bytes: rel[2].as_deref().and_then(|v| v.parse().ok()),
        })
    }

}
