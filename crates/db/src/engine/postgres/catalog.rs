//! PostgreSQL dictionary readers over the metadata session.

use std::time::Instant;

use anyhow::{Context as _, Result};
use sqlx::postgres::PgConnection;
use sqlx::{AssertSqlSafe, Row};
use tokio::sync::Mutex;

use crate::{
    ColumnInfo, DbObject, Engine, ObjectKind, Origin, Tracer,
    catalog::{PG_DEFAULT, PG_GENERATED},
    inspect::{self, ConstraintInfo, ConstraintKind, IndexInfo, PgColumnDef, TableDetails},
    engine::postgres::driver::describe_error,
    sql::{quote_ident, quote_literal},
};

/// The metadata session of a PostgreSQL connection (one, opened lazily by
/// the scheduler).
pub(crate) struct PgMeta {
    conn: Mutex<PgConnection>,
}

impl PgMeta {
    pub(crate) fn new(conn: PgConnection) -> Self {
        Self { conn: Mutex::new(conn) }
    }

    pub(crate) async fn ping(&self) -> bool {
        sqlx::Connection::ping(&mut *self.conn.lock().await).await.is_ok()
    }

    pub(crate) async fn close(&self) {
        let _ = sqlx::Connection::ping(&mut *self.conn.lock().await).await;
    }

    pub(crate) async fn meta_query(&self, sql: &str, tracer: &Tracer) -> Result<Vec<Vec<Option<String>>>> {
        let started = Instant::now();
        let res = sqlx::raw_sql(AssertSqlSafe(sql.to_string())).fetch_all(&mut *self.conn.lock().await).await;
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

    pub(crate) async fn list_objects(&self, tracer: &Tracer) -> Result<Vec<DbObject>> {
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

    /// The bind type is asked for with modifier -1, not NULL: NULL names
    /// `char(n)` and `bit(n)` as `character` and `bit`, which a cast reads as
    /// one character and one bit, so an edit would cut the value and find
    /// another row. -1 gives `bpchar` and `"bit"`, of any length.
    pub(crate) async fn list_columns(&self, schema: &str, table: &str, tracer: &Tracer) -> Result<Vec<ColumnInfo>> {
        let (s, t) = (quote_literal(schema, Engine::Postgres), quote_literal(table, Engine::Postgres));
        let sql = format!(
            "SELECT a.attname, format_type(a.atttypid, a.atttypmod), (NOT a.attnotnull)::text,
       COALESCE(i.indisprimary, false)::text, {PG_DEFAULT},
       CASE WHEN tn.nspname = 'pg_catalog' THEN format_type(a.atttypid, -1)
            WHEN et.oid IS NOT NULL AND en.nspname = 'pg_catalog' THEN format_type(a.atttypid, -1)
            WHEN et.oid IS NOT NULL THEN quote_ident(en.nspname) || '.' || quote_ident(et.typname) || '[]'
            ELSE quote_ident(tn.nspname) || '.' || quote_ident(t.typname) END,
       {PG_GENERATED}
FROM pg_attribute a
JOIN pg_type t ON t.oid = a.atttypid
JOIN pg_namespace tn ON tn.oid = t.typnamespace
LEFT JOIN pg_type et ON et.oid = t.typelem AND t.typcategory = 'A'
LEFT JOIN pg_namespace en ON en.oid = et.typnamespace
JOIN pg_class c ON c.oid = a.attrelid
JOIN pg_namespace n ON n.oid = c.relnamespace
LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
LEFT JOIN pg_index i ON i.indrelid = c.oid AND i.indisprimary AND a.attnum = ANY((i.indkey::int2[])[0:i.indnkeyatts - 1])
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
                bind_type: r[5].clone(),
                generated: r[6].as_deref() == Some("true"),
                comment: None,
            })
            .collect())
    }

    /// Every column of `schema`, or of every user schema, in one query.
    pub(crate) async fn all_columns(&self, schema: Option<&str>, tracer: &Tracer) -> Result<Vec<crate::catalog::CatalogColumn>> {
        let rows = self.meta_query(&crate::catalog::pg_all_columns_sql(schema), tracer).await?;
        Ok(rows.iter().map(crate::catalog::pg_column).collect())
    }

    /// Every foreign key of `schema`, or of every user schema, in one query.
    pub(crate) async fn foreign_keys(&self, schema: Option<&str>, tracer: &Tracer) -> Result<Vec<crate::catalog::ForeignKey>> {
        let rows = self.meta_query(&crate::catalog::pg_foreign_keys_sql(schema), tracer).await?;
        Ok(crate::catalog::group_foreign_keys(&rows, crate::catalog::pg_rule))
    }

    /// The bind type (last column of the column reads) is schema-qualified
    /// outside `pg_catalog`, so it names the same type whatever a user
    /// session's `search_path` is.
    ///
    /// Columns, indexes, constraints, composed DDL and size of one relation,
    /// from the catalog (four queries on the metadata pool).
    pub(crate) async fn table_details(&self, schema: &str, name: &str, tracer: &Tracer) -> Result<TableDetails> {
        let (s, t) = (quote_literal(schema, Engine::Postgres), quote_literal(name, Engine::Postgres));
        let rel = self
            .meta_query(
                &format!(
                    "SELECT c.oid::text, c.relkind::text, c.reltuples::bigint::text, pg_total_relation_size(c.oid)::text,
       CASE WHEN c.relkind = 'p' THEN pg_get_partkeydef(c.oid) END,
       CASE WHEN c.relkind IN ('v', 'm') THEN pg_get_viewdef(c.oid, true) END,
       obj_description(c.oid, 'pg_class')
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
               WHERE i.indrelid = a.attrelid AND i.indisprimary AND a.attnum = ANY((i.indkey::int2[])[0:i.indnkeyatts - 1]))::text,
       CASE WHEN tn.nspname = 'pg_catalog' THEN format_type(a.atttypid, -1)
            WHEN et.oid IS NOT NULL AND en.nspname = 'pg_catalog' THEN format_type(a.atttypid, -1)
            WHEN et.oid IS NOT NULL THEN quote_ident(en.nspname) || '.' || quote_ident(et.typname) || '[]'
            ELSE quote_ident(tn.nspname) || '.' || quote_ident(t.typname) END,
       col_description(a.attrelid, a.attnum)
FROM pg_attribute a
JOIN pg_type t ON t.oid = a.atttypid
JOIN pg_namespace tn ON tn.oid = t.typnamespace
LEFT JOIN pg_type et ON et.oid = t.typelem AND t.typcategory = 'A'
LEFT JOIN pg_namespace en ON en.oid = et.typnamespace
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
                generated: r[5].as_deref().and_then(|g| g.chars().next()).filter(|g| matches!(g, 's' | 'v')),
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
                default: d.default.clone().or_else(|| {
                    let how = if d.identity? == 'a' { "ALWAYS" } else { "BY DEFAULT" };
                    Some(format!("GENERATED {how} AS IDENTITY"))
                }),
                bind_type: r[7].clone(),
                generated: d.generated.is_some(),
                comment: inspect::comment(r[8].clone()),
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
            comment: inspect::comment(rel[6].clone()),
            columns,
            indexes,
            constraints,
            ddl: Ok(ddl),
            // reltuples is -1 for never-analyzed tables
            row_estimate: rel[2].as_deref().and_then(|v| v.parse().ok()).filter(|n: &i64| *n >= 0),
            size_bytes: rel[3].as_deref().and_then(|v| v.parse().ok()),
        })
    }

}
