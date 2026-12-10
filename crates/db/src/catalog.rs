//! The catalog in one call (phase 14f): every column, and every foreign
//! key, of one schema or of every visible schema, each read with a single
//! dictionary query on the metadata session. Agents search columns and
//! follow references with these instead of one query per table.
//!
//! System schemas stay out, as in `list_objects`: PostgreSQL `pg_catalog`,
//! `information_schema`, `pg_toast*`, `pg_temp*`; MySQL `mysql`,
//! `information_schema`, `performance_schema`, `sys`; Oracle the schemas
//! Oracle maintains. Asking for one of those by name answers nothing.
//!
//! The SQL builders and row readers here are pure; the engines' catalog
//! readers run them.

use crate::sql::quote_literal;
use crate::{ColumnInfo, Engine};

/// One column of the catalog: `(schema, table, column)`.
pub type CatalogColumn = (String, String, ColumnInfo);

/// A foreign key, with its columns in key order (`from_cols[i]` references
/// `to_cols[i]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKey {
    /// The constraint's name.
    pub name: String,
    /// The referencing table: `(schema, table)`.
    pub from: (String, String),
    pub from_cols: Vec<String>,
    /// The referenced table: `(schema, table)`.
    pub to: (String, String),
    pub to_cols: Vec<String>,
    /// `NO ACTION`, `RESTRICT`, `CASCADE`, `SET NULL` or `SET DEFAULT`, as
    /// the engine reports it; `None` when it reports none.
    pub on_delete: Option<String>,
}

/// One dictionary row.
pub(crate) type Row = Vec<Option<String>>;

fn cell(r: &Row, i: usize) -> String {
    r.get(i).cloned().flatten().unwrap_or_default()
}

// ---------------------------------------------------------------------------
// PostgreSQL
// ---------------------------------------------------------------------------

const PG_USER_SCHEMAS: &str = "n.nspname NOT IN ('pg_catalog', 'information_schema')
  AND n.nspname NOT LIKE 'pg_toast%'
  AND n.nspname NOT LIKE 'pg_temp%'";

fn pg_schema_filter(column: &str, schema: Option<&str>) -> String {
    schema.map(|s| format!("\n  AND {column} = {}", quote_literal(s, Engine::Postgres))).unwrap_or_default()
}

/// Every column of the tables, views, materialized views and foreign
/// tables `list_objects` lists, ordered by schema, table and position.
/// Columns: schema, table, then those of `PgMeta::list_columns`.
pub(crate) fn pg_all_columns_sql(schema: Option<&str>) -> String {
    format!(
        "SELECT n.nspname, c.relname,
       a.attname, format_type(a.atttypid, a.atttypmod), (NOT a.attnotnull)::text,
       COALESCE(i.indisprimary, false)::text, pg_get_expr(d.adbin, d.adrelid),
       CASE WHEN tn.nspname = 'pg_catalog' THEN format_type(a.atttypid, NULL)
            WHEN et.oid IS NOT NULL AND en.nspname = 'pg_catalog' THEN format_type(a.atttypid, NULL)
            WHEN et.oid IS NOT NULL THEN quote_ident(en.nspname) || '.' || quote_ident(et.typname) || '[]'
            ELSE quote_ident(tn.nspname) || '.' || quote_ident(t.typname) END
FROM pg_attribute a
JOIN pg_type t ON t.oid = a.atttypid
JOIN pg_namespace tn ON tn.oid = t.typnamespace
LEFT JOIN pg_type et ON et.oid = t.typelem AND t.typcategory = 'A'
LEFT JOIN pg_namespace en ON en.oid = et.typnamespace
JOIN pg_class c ON c.oid = a.attrelid
JOIN pg_namespace n ON n.oid = c.relnamespace
LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
LEFT JOIN pg_index i ON i.indrelid = c.oid AND i.indisprimary AND a.attnum = ANY((i.indkey::int2[])[0:i.indnkeyatts - 1])
WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') AND a.attnum > 0 AND NOT a.attisdropped
  AND {PG_USER_SCHEMAS}{}
ORDER BY n.nspname, c.relname, a.attnum",
        pg_schema_filter("n.nspname", schema)
    )
}

pub(crate) fn pg_column(r: &Row) -> CatalogColumn {
    let col = ColumnInfo {
        name: cell(r, 2),
        data_type: cell(r, 3),
        nullable: r.get(4).cloned().flatten().as_deref() == Some("true"),
        primary_key: r.get(5).cloned().flatten().as_deref() == Some("true"),
        foreign_key: false,
        default: r.get(6).cloned().flatten(),
        bind_type: r.get(7).cloned().flatten(),
    };
    (cell(r, 0), cell(r, 1), col)
}

/// Every foreign key whose referencing table is in a user schema, one row
/// per column pair in key order (the [`group_foreign_keys`] shape). A
/// partition's copy of its parent's key (`conparentid` set) is left out.
pub(crate) fn pg_foreign_keys_sql(schema: Option<&str>) -> String {
    format!(
        "SELECT n.nspname, c.relname, con.conname, con.confdeltype::text, a.attname, rn.nspname, rc.relname, ra.attname
FROM pg_constraint con
JOIN pg_class c ON c.oid = con.conrelid
JOIN pg_namespace n ON n.oid = c.relnamespace
JOIN pg_class rc ON rc.oid = con.confrelid
JOIN pg_namespace rn ON rn.oid = rc.relnamespace
CROSS JOIN LATERAL unnest(con.conkey, con.confkey) WITH ORDINALITY AS k(f, t, o)
JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.f
JOIN pg_attribute ra ON ra.attrelid = con.confrelid AND ra.attnum = k.t
WHERE con.contype = 'f' AND con.conparentid = 0
  AND {PG_USER_SCHEMAS}{}
ORDER BY n.nspname, c.relname, con.conname, k.o",
        pg_schema_filter("n.nspname", schema)
    )
}

pub(crate) fn pg_rule(code: &str) -> Option<String> {
    crate::inspect::pg_fk_rule(code).map(str::to_string)
}

// ---------------------------------------------------------------------------
// MySQL / MariaDB
// ---------------------------------------------------------------------------

const MY_SYSTEM_SCHEMAS: &str = "('mysql', 'information_schema', 'performance_schema', 'sys')";

fn my_schema_filter(column: &str, schema: Option<&str>) -> String {
    schema.map(|s| format!("\n  AND {column} = {}", quote_literal(s, Engine::MySql))).unwrap_or_default()
}

/// Columns: schema, table, then those of `MyMeta::list_columns`.
pub(crate) fn my_all_columns_sql(schema: Option<&str>) -> String {
    format!(
        "SELECT TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, COLUMN_DEFAULT
FROM information_schema.COLUMNS
WHERE TABLE_SCHEMA NOT IN {MY_SYSTEM_SCHEMAS}{}
ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION",
        my_schema_filter("TABLE_SCHEMA", schema)
    )
}

pub(crate) fn my_column(r: &Row) -> CatalogColumn {
    let col = ColumnInfo {
        name: cell(r, 2),
        data_type: cell(r, 3),
        nullable: r.get(4).cloned().flatten().as_deref() == Some("YES"),
        primary_key: r.get(5).cloned().flatten().as_deref() == Some("PRI"),
        foreign_key: false,
        default: r.get(6).cloned().flatten(),
        bind_type: None,
    };
    (cell(r, 0), cell(r, 1), col)
}

/// One row per column pair, in key order.
pub(crate) fn my_foreign_keys_sql(schema: Option<&str>) -> String {
    format!(
        "SELECT k.TABLE_SCHEMA, k.TABLE_NAME, k.CONSTRAINT_NAME, rc.DELETE_RULE,
       k.COLUMN_NAME, k.REFERENCED_TABLE_SCHEMA, k.REFERENCED_TABLE_NAME, k.REFERENCED_COLUMN_NAME
FROM information_schema.KEY_COLUMN_USAGE k
JOIN information_schema.REFERENTIAL_CONSTRAINTS rc
  ON rc.CONSTRAINT_SCHEMA = k.CONSTRAINT_SCHEMA AND rc.CONSTRAINT_NAME = k.CONSTRAINT_NAME
 AND rc.TABLE_NAME = k.TABLE_NAME
WHERE k.REFERENCED_TABLE_NAME IS NOT NULL
  AND k.TABLE_SCHEMA NOT IN {MY_SYSTEM_SCHEMAS}{}
ORDER BY k.TABLE_SCHEMA, k.TABLE_NAME, k.CONSTRAINT_NAME, k.ORDINAL_POSITION",
        my_schema_filter("k.TABLE_SCHEMA", schema)
    )
}

/// `DELETE_RULE` as reported (`CASCADE`, `NO ACTION`, …).
pub(crate) fn text_rule(rule: &str) -> Option<String> {
    let r = rule.trim();
    (!r.is_empty()).then(|| r.to_ascii_uppercase())
}

// ---------------------------------------------------------------------------
// Oracle
// ---------------------------------------------------------------------------

/// Every column of the tables and views of the schemas Oracle does not
/// maintain, with their key marks, ordered by owner, table and column id;
/// the binds to send (`:1`, `:2` in order). `has_default_vc`: 23ai's
/// `DATA_DEFAULT_VC`; before it the default is only in a LONG column, read
/// a row per round trip, so the bulk read leaves defaults out (`None`).
/// `has_identity`: 12c's `IDENTITY_COLUMN`.
///
/// Columns: owner, table, then those of `OraMeta::read_columns`.
pub(crate) fn ora_all_columns_sql(schema: Option<&str>, has_default_vc: bool, has_identity: bool) -> (String, Vec<String>) {
    let default_column = if has_default_vc { "c.data_default_vc" } else { "NULL" };
    let identity_column = if has_identity { "c.identity_column" } else { "NULL" };
    let (key_owner, col_owner, binds) = match schema {
        Some(s) => ("\n    AND k.owner = :1", "\n  AND c.owner = :2", vec![s.to_string(), s.to_string()]),
        None => ("", "", Vec::new()),
    };
    let sql = format!(
        "WITH keys AS (SELECT /*+ MATERIALIZE */ kc.owner, kc.table_name, kc.column_name,
         MAX(CASE WHEN k.constraint_type = 'P' THEN 'Y' END) pk,
         MAX(CASE WHEN k.constraint_type = 'R' THEN 'Y' END) fk
  FROM all_constraints k
  JOIN all_users ku ON ku.username = k.owner
  JOIN all_cons_columns kc
    ON kc.owner = k.owner AND kc.constraint_name = k.constraint_name AND kc.table_name = k.table_name
  WHERE k.constraint_type IN ('P', 'R') AND ku.oracle_maintained = 'N'{key_owner}
  GROUP BY kc.owner, kc.table_name, kc.column_name)
SELECT c.owner, c.table_name, c.column_name,
       c.data_type, c.char_length, c.char_used, c.data_length, c.data_precision, c.data_scale,
       c.nullable, keys.pk, {default_column}, c.default_length, keys.fk, {identity_column}
FROM all_tab_columns c
JOIN all_users u ON u.username = c.owner
LEFT JOIN keys ON keys.owner = c.owner AND keys.table_name = c.table_name AND keys.column_name = c.column_name
WHERE u.oracle_maintained = 'N' AND c.table_name NOT LIKE 'BIN$%'{col_owner}
ORDER BY c.owner, c.table_name, c.column_id"
    );
    (sql, binds)
}

pub(crate) fn ora_column(r: &Row) -> CatalogColumn {
    let n = |i: usize| r.get(i).cloned().flatten().and_then(|v| v.parse::<i64>().ok());
    let is = |i: usize, v: &str| r.get(i).cloned().flatten().as_deref() == Some(v);
    let default = if is(14, "YES") {
        // An identity's default is its internal sequence: shown as identity.
        Some("GENERATED AS IDENTITY".to_string())
    } else {
        r.get(11).cloned().flatten().map(|d| d.trim().to_string())
    };
    let col = ColumnInfo {
        name: cell(r, 2),
        data_type: crate::engine::oracle::driver::column_type(&cell(r, 3), n(4), is(5, "C"), n(6), n(7), n(8)),
        nullable: is(9, "Y"),
        primary_key: is(10, "Y"),
        foreign_key: is(13, "Y"),
        default,
        bind_type: None,
    };
    (cell(r, 0), cell(r, 1), col)
}

/// One row per column pair, in key order (matched on `position`); only
/// keys whose referenced key is visible to the user.
pub(crate) fn ora_foreign_keys_sql(schema: Option<&str>) -> (String, Vec<String>) {
    let (owner, binds) = match schema {
        Some(s) => ("\n  AND c.owner = :1", vec![s.to_string()]),
        None => ("", Vec::new()),
    };
    let sql = format!(
        "SELECT c.owner, c.table_name, c.constraint_name, c.delete_rule,
       cc.column_name, r.owner, r.table_name, rc.column_name
FROM all_constraints c
JOIN all_users u ON u.username = c.owner
JOIN all_cons_columns cc
  ON cc.owner = c.owner AND cc.constraint_name = c.constraint_name AND cc.table_name = c.table_name
JOIN all_constraints r ON r.owner = c.r_owner AND r.constraint_name = c.r_constraint_name
JOIN all_cons_columns rc
  ON rc.owner = r.owner AND rc.constraint_name = r.constraint_name AND rc.table_name = r.table_name
 AND rc.position = cc.position
WHERE c.constraint_type = 'R' AND u.oracle_maintained = 'N' AND c.table_name NOT LIKE 'BIN$%'{owner}
ORDER BY c.owner, c.table_name, c.constraint_name, cc.position"
    );
    (sql, binds)
}

// ---------------------------------------------------------------------------
// Shared
// ---------------------------------------------------------------------------

/// Foreign keys from rows of (schema, table, constraint, delete rule,
/// column, referenced schema, referenced table, referenced column), one
/// per column pair, a key's rows together and in key order. `rule` reads
/// the engine's delete rule.
pub(crate) fn group_foreign_keys(rows: &[Row], rule: impl Fn(&str) -> Option<String>) -> Vec<ForeignKey> {
    let mut out: Vec<ForeignKey> = Vec::new();
    for r in rows {
        let (schema, table, name) = (cell(r, 0), cell(r, 1), cell(r, 2));
        let same = out.last().is_some_and(|k| k.from.0 == schema && k.from.1 == table && k.name == name);
        if !same {
            out.push(ForeignKey {
                name,
                from: (schema, table),
                from_cols: Vec::new(),
                to: (cell(r, 5), cell(r, 6)),
                to_cols: Vec::new(),
                on_delete: r.get(3).cloned().flatten().and_then(|d| rule(&d)),
            });
        }
        let key = out.last_mut().expect("pushed above");
        key.from_cols.push(cell(r, 4));
        key.to_cols.push(cell(r, 7));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[Option<&str>]) -> Row {
        cells.iter().map(|c| c.map(str::to_string)).collect()
    }

    #[test]
    fn sql_filters_one_schema_or_none() {
        let all = pg_all_columns_sql(None);
        // No schema filter (the type CASE's `tn.nspname = 'pg_catalog'` is not one).
        assert!(all.contains("NOT LIKE 'pg_temp%'") && !all.contains("AND n.nspname = '"), "{all}");
        assert!(all.trim_end().ends_with("ORDER BY n.nspname, c.relname, a.attnum"));
        let one = pg_all_columns_sql(Some("sh'op"));
        assert!(one.contains("AND n.nspname = 'sh''op'"), "{one}");
        assert!(pg_foreign_keys_sql(Some("public")).contains("AND n.nspname = 'public'"));
        assert!(pg_foreign_keys_sql(None).contains("con.conparentid = 0"));

        let my = my_all_columns_sql(Some("shop"));
        assert!(my.contains("TABLE_SCHEMA NOT IN ('mysql'") && my.contains("AND TABLE_SCHEMA = 'shop'"), "{my}");
        assert!(my.trim_end().ends_with("ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION"));
        assert!(!my_foreign_keys_sql(None).contains("k.TABLE_SCHEMA = '"));
        assert!(my_foreign_keys_sql(Some("shop")).contains("AND k.TABLE_SCHEMA = 'shop'"));
        assert!(my_foreign_keys_sql(None).trim_end().ends_with("k.ORDINAL_POSITION"));

        let (sql, binds) = ora_all_columns_sql(Some("JNANA"), true, true);
        assert_eq!(binds, ["JNANA", "JNANA"]);
        assert!(sql.contains("k.owner = :1") && sql.contains("c.owner = :2") && sql.contains("c.data_default_vc"), "{sql}");
        let (sql, binds) = ora_all_columns_sql(None, false, false);
        assert!(binds.is_empty() && !sql.contains(":1") && !sql.contains("data_default_vc") && !sql.contains("identity_column"));
        assert!(sql.contains("oracle_maintained = 'N'"));
        let (sql, binds) = ora_foreign_keys_sql(Some("JNANA"));
        assert_eq!(binds, ["JNANA"]);
        assert!(sql.contains("c.owner = :1") && sql.contains("rc.position = cc.position"));
        assert!(ora_foreign_keys_sql(None).1.is_empty());
    }

    #[test]
    fn columns_are_read_per_engine() {
        let (s, t, c) = pg_column(&row(&[
            Some("public"),
            Some("orders"),
            Some("id"),
            Some("integer"),
            Some("false"),
            Some("true"),
            Some("nextval('orders_id_seq'::regclass)"),
            Some("integer"),
        ]));
        assert_eq!((s.as_str(), t.as_str(), c.name.as_str(), c.data_type.as_str()), ("public", "orders", "id", "integer"));
        assert!(!c.nullable && c.primary_key && !c.foreign_key);
        assert_eq!(c.bind_type.as_deref(), Some("integer"));

        let (s, t, c) = my_column(&row(&[Some("shop"), Some("orders"), Some("note"), Some("varchar(200)"), Some("YES"), Some(""), None]));
        assert_eq!((s.as_str(), t.as_str(), c.name.as_str(), c.data_type.as_str()), ("shop", "orders", "note", "varchar(200)"));
        assert!(c.nullable && !c.primary_key && c.default.is_none() && c.bind_type.is_none());

        let ora = |identity: Option<&str>, default: Option<&str>| {
            ora_column(&row(&[
                Some("JNANA"),
                Some("ORDERS"),
                Some("CUSTOMER_ID"),
                Some("NUMBER"),
                None,
                None,
                Some("22"),
                Some("10"),
                Some("0"),
                Some("N"),
                None,
                default,
                Some("0"),
                Some("Y"),
                identity,
            ]))
        };
        let (s, t, c) = ora(Some("NO"), Some(" 0 "));
        assert_eq!((s.as_str(), t.as_str(), c.name.as_str(), c.data_type.as_str()), ("JNANA", "ORDERS", "CUSTOMER_ID", "NUMBER(10,0)"));
        assert!(!c.nullable && !c.primary_key && c.foreign_key);
        assert_eq!(c.default.as_deref(), Some("0"));
        assert_eq!(ora(Some("YES"), Some("\"ISEQ$$_1\".nextval")).2.default.as_deref(), Some("GENERATED AS IDENTITY"));
        assert_eq!(ora(None, None).2.default, None);
    }

    #[test]
    fn foreign_keys_group_their_columns_in_order() {
        let rows = vec![
            row(&[Some("shop"), Some("lines"), Some("lines_order_fk"), Some("c"), Some("order_id"), Some("shop"), Some("orders"), Some("id")]),
            row(&[Some("shop"), Some("lines"), Some("lines_prod_fk"), Some("a"), Some("sku"), Some("cat"), Some("products"), Some("sku")]),
            row(&[Some("shop"), Some("lines"), Some("lines_prod_fk"), Some("a"), Some("variant"), Some("cat"), Some("products"), Some("variant")]),
            // Same constraint name on another table: its own key.
            row(&[Some("shop"), Some("notes"), Some("lines_order_fk"), Some("?"), Some("order_id"), Some("shop"), Some("orders"), Some("id")]),
        ];
        let keys = group_foreign_keys(&rows, pg_rule);
        assert_eq!(keys.len(), 3);
        assert_eq!(
            keys[1],
            ForeignKey {
                name: "lines_prod_fk".into(),
                from: ("shop".into(), "lines".into()),
                from_cols: vec!["sku".into(), "variant".into()],
                to: ("cat".into(), "products".into()),
                to_cols: vec!["sku".into(), "variant".into()],
                on_delete: Some("NO ACTION".into()),
            }
        );
        assert_eq!(keys[0].on_delete.as_deref(), Some("CASCADE"));
        assert_eq!((keys[2].from.1.as_str(), keys[2].on_delete.as_deref()), ("notes", None));

        let my = group_foreign_keys(
            &[row(&[Some("shop"), Some("orders"), Some("fk"), Some("set null"), Some("c"), Some("shop"), Some("customers"), Some("id")])],
            text_rule,
        );
        assert_eq!(my[0].on_delete.as_deref(), Some("SET NULL"));
        assert_eq!(text_rule("  "), None);
        assert!(group_foreign_keys(&[], text_rule).is_empty());
    }
}
