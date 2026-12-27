//! MySQL's and MariaDB's full description of a table for changing it, on the
//! metadata session. What a `MODIFY` would lose and Jnana doesn't restate
//! locks its column.
//!
//! Not here: the inspector's details (`catalog`), the statements (`alter`).

use std::collections::HashMap;

use anyhow::Result;

use super::catalog::MyMeta;
use crate::alter::{ForeignRef, Identity, KeyColumn, KeyKind, KeyTarget, Locked, OnDelete, Rights, SchemaColumn, SchemaKey, TableSchema};
use crate::engine::Dialect as _;
use crate::{Engine, LiteralStyle, Tracer};

type Row = Vec<Option<String>>;

fn cell(r: &Row, i: usize) -> String {
    r.get(i).cloned().flatten().unwrap_or_default()
}

fn opt(r: &Row, i: usize) -> Option<String> {
    r.get(i).cloned().flatten().filter(|s| !s.is_empty())
}

fn rule(text: &str) -> OnDelete {
    match text {
        "RESTRICT" => OnDelete::Restrict,
        "CASCADE" => OnDelete::Cascade,
        "SET NULL" => OnDelete::SetNull,
        "SET DEFAULT" => OnDelete::SetDefault,
        _ => OnDelete::NoAction,
    }
}

/// The default of `information_schema` as SQL, and why it can't be restated.
/// MariaDB gives SQL; MySQL gives the bare value, or an expression marked
/// `DEFAULT_GENERATED`.
fn default_sql(mariadb: bool, raw: Option<String>, type_sql: &str, extra: &str, style: LiteralStyle) -> (Option<String>, bool) {
    let Some(raw) = raw else { return (None, false) };
    if mariadb {
        return ((raw != "NULL").then_some(raw), false);
    }
    let now = raw.to_ascii_uppercase().starts_with("CURRENT_TIMESTAMP");
    let t = type_sql.to_ascii_lowercase();
    if now && (t.starts_with("timestamp") || t.starts_with("datetime")) {
        return (Some(raw), false);
    }
    if extra.contains("DEFAULT_GENERATED") {
        // verify: MySQL lists an expression's quotes escaped; such a one
        // isn't restated.
        let unclear = raw.contains("\\'");
        return (Some(format!("({raw})")), unclear);
    }
    let number = ["tinyint", "smallint", "mediumint", "int", "bigint", "decimal", "float", "double", "year"]
        .iter()
        .any(|n| t.starts_with(n));
    if (number && raw.parse::<f64>().is_ok()) || (t.starts_with("bit") && raw.starts_with("b'")) {
        return (Some(raw), false);
    }
    // verify: a binary default's listed form restates to the same bytes.
    let binary = t.contains("binary") || t.contains("blob");
    (Some(crate::engine::mysql::DIALECT.quote_literal(&raw, style)), binary)
}

/// `CURRENT_TIMESTAMP(6)` out of `EXTRA`'s `on update CURRENT_TIMESTAMP(6)`.
fn on_update(extra: &str) -> Option<String> {
    let at = extra.to_ascii_lowercase().find("on update ")?;
    extra[at + "on update ".len()..].split_whitespace().next().map(str::to_string)
}

async fn mode(m: &MyMeta, profile_mode: &str, tracer: &Tracer) -> Result<bool> {
    let sql_mode = if profile_mode.trim().is_empty() {
        let rows = m.meta_query("SELECT @@SESSION.sql_mode", tracer).await?;
        rows.first().map(|r| cell(r, 0)).unwrap_or_default()
    } else {
        profile_mode.to_string()
    };
    Ok(LiteralStyle::from_sql_mode(&sql_mode).mysql_backslash_escapes)
}

/// Whether the user holds `privilege` on the table or schema. Privileges of a
/// role in use aren't listed, so with one nothing is said.
async fn rights(m: &MyMeta, schema: &str, table: Option<&str>, privilege: &str, tracer: &Tracer) -> Rights {
    let q = |s: &str| crate::sql::quote_literal(s, Engine::MySql);
    let me = "CONCAT('''', REPLACE(CURRENT_USER(), '@', '''@'''), '''')";
    let (s, p) = (q(schema), q(privilege));
    let on_table = table
        .map(|t| {
            format!(
                "\nUNION ALL SELECT 1 FROM information_schema.TABLE_PRIVILEGES WHERE GRANTEE = {me} AND PRIVILEGE_TYPE = {p} AND TABLE_SCHEMA = {s} AND TABLE_NAME = {}",
                q(t)
            )
        })
        .unwrap_or_default();
    let sql = format!(
        "SELECT 1 FROM information_schema.USER_PRIVILEGES WHERE GRANTEE = {me} AND PRIVILEGE_TYPE = {p}
UNION ALL SELECT 1 FROM information_schema.SCHEMA_PRIVILEGES WHERE GRANTEE = {me} AND PRIVILEGE_TYPE = {p} AND {s} LIKE TABLE_SCHEMA{on_table}"
    );
    // verify: a user without grants on mysql.* sees its own privileges here.
    match m.meta_query(&sql, tracer).await {
        Ok(rows) if !rows.is_empty() => Rights::Allowed,
        Ok(_) => match m.meta_query("SELECT CURRENT_ROLE()", tracer).await {
            Ok(r) if r.first().and_then(|r| opt(r, 0)).is_none_or(|v| v == "NONE") => {
                Rights::Missing { privilege: privilege.to_string() }
            }
            _ => Rights::Unknown,
        },
        Err(_) => Rights::Unknown,
    }
}

/// `name`: `None` for what a new table in `schema` starts from.
/// `profile_mode`: the profile's `sql_mode`, which user sessions run under.
pub(crate) async fn read(
    m: &MyMeta,
    version: &str,
    profile_mode: &str,
    schema: &str,
    name: Option<&str>,
    tracer: &Tracer,
) -> Result<TableSchema> {
    let q = |s: &str| crate::sql::quote_literal(s, Engine::MySql);
    let s = q(schema);
    let mariadb = version.to_ascii_lowercase().contains("mariadb");
    let mut table = TableSchema {
        engine: Engine::MySql,
        version: version.to_string(),
        schema: schema.to_string(),
        name: String::new(),
        comment: None,
        columns: Vec::new(),
        keys: Vec::new(),
        row_estimate: None,
        size_bytes: None,
        own_types: Vec::new(),
        rights: Rights::Unknown,
        backslash_escapes: mode(m, profile_mode, tracer).await?,
    };
    let style = LiteralStyle { mysql_backslash_escapes: table.backslash_escapes };
    let Some(name) = name else {
        table.rights = rights(m, schema, None, "CREATE", tracer).await;
        return Ok(table);
    };
    table.name = name.to_string();
    let t = q(name);
    let rel = m
        .meta_query(
            &format!(
                "SELECT TABLE_TYPE, TABLE_ROWS, DATA_LENGTH + INDEX_LENGTH, TABLE_COMMENT, TABLE_COLLATION
FROM information_schema.TABLES WHERE TABLE_SCHEMA = {s} AND TABLE_NAME = {t}"
            ),
            tracer,
        )
        .await?;
    let Some(rel) = rel.into_iter().next() else { anyhow::bail!("{schema}.{name} no longer exists") };
    if cell(&rel, 0) == "VIEW" {
        anyhow::bail!("{schema}.{name} is not a table");
    }
    table.row_estimate = cell(&rel, 1).parse().ok();
    table.size_bytes = cell(&rel, 2).parse().ok();
    table.comment = opt(&rel, 3);
    let collation = opt(&rel, 4);
    table.rights = rights(m, schema, Some(name), "ALTER", tracer).await;

    // SRS_ID is MySQL 8's alone.
    let srs = if mariadb || version.starts_with('5') { "NULL" } else { "SRS_ID" };
    let columns = m
        .meta_query(
            &format!(
                "SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_DEFAULT, EXTRA, COLUMN_COMMENT, COLLATION_NAME, {srs}
FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = {s} AND TABLE_NAME = {t}
ORDER BY ORDINAL_POSITION"
            ),
            tracer,
        )
        .await?;
    // MariaDB keeps a column's own CHECK with the column, and MODIFY drops it.
    // MySQL names checks per schema and lists their table elsewhere.
    let check_sql = if mariadb {
        format!(
            "SELECT CONSTRAINT_NAME, CHECK_CLAUSE, LEVEL FROM information_schema.CHECK_CONSTRAINTS
WHERE CONSTRAINT_SCHEMA = {s} AND TABLE_NAME = {t} ORDER BY CONSTRAINT_NAME"
        )
    } else {
        format!(
            "SELECT c.CONSTRAINT_NAME, c.CHECK_CLAUSE, 'Table' FROM information_schema.CHECK_CONSTRAINTS c
JOIN information_schema.TABLE_CONSTRAINTS t ON t.CONSTRAINT_SCHEMA = c.CONSTRAINT_SCHEMA AND t.CONSTRAINT_NAME = c.CONSTRAINT_NAME
WHERE t.TABLE_SCHEMA = {s} AND t.TABLE_NAME = {t} AND t.CONSTRAINT_TYPE = 'CHECK' ORDER BY c.CONSTRAINT_NAME"
        )
    };
    // Servers without the view enforce no checks.
    let checks = m.meta_query(&check_sql, tracer).await.unwrap_or_default();
    let column_checks: Vec<String> = checks.iter().filter(|r| cell(r, 2) == "Column").map(|r| cell(r, 0)).collect();

    table.columns = columns
        .iter()
        .map(|r| {
            let column = cell(r, 0);
            let type_sql = cell(r, 1);
            let extra = cell(r, 4);
            let upper = extra.to_ascii_uppercase();
            let generated = upper.contains("VIRTUAL GENERATED")
                || upper.contains("STORED GENERATED")
                || upper == "VIRTUAL"
                || upper == "PERSISTENT";
            let auto = upper.contains("AUTO_INCREMENT");
            let (default, unclear) =
                if generated || auto { (None, false) } else { default_sql(mariadb, r[3].clone(), &type_sql, &upper, style) };
            let locked = if generated {
                Some(Locked::Generated)
            } else if upper.split_whitespace().any(|w| w == "INVISIBLE") {
                Some(Locked::Attribute("INVISIBLE".into()))
            } else if type_sql.contains("/*") {
                Some(Locked::Attribute("COMPRESSED".into()))
            } else if let Some(id) = opt(r, 7) {
                Some(Locked::Attribute(format!("SRID {id}")))
            } else if column_checks.contains(&column) {
                Some(Locked::Attribute("CHECK".into()))
            } else {
                unclear.then(|| Locked::Attribute("DEFAULT".into()))
            };
            SchemaColumn {
                name: column,
                type_sql,
                nullable: cell(r, 2) == "YES",
                default,
                identity: auto.then_some(Identity::AutoIncrement),
                comment: opt(r, 5),
                locked,
                collation: opt(r, 6).filter(|c| Some(c) != collation.as_ref()),
                on_update: on_update(&extra),
            }
        })
        .collect();

    // EXPRESSION and IS_VISIBLE are MySQL 8's, IGNORED is MariaDB's.
    let (expression, hidden) = if mariadb {
        ("NULL", "'NO'")
    } else if version.starts_with('5') {
        ("NULL", "'NO'")
    } else {
        ("EXPRESSION", "IF(IS_VISIBLE = 'NO', 'YES', 'NO')")
    };
    let statistics = m
        .meta_query(
            &format!(
                "SELECT INDEX_NAME, NON_UNIQUE, INDEX_TYPE, COLUMN_NAME, SUB_PART, COLLATION, INDEX_COMMENT, {expression}, {hidden}
FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = {s} AND TABLE_NAME = {t}
ORDER BY INDEX_NAME, SEQ_IN_INDEX"
            ),
            tracer,
        )
        .await?;
    let constraints = m
        .meta_query(
            &format!(
                "SELECT tc.CONSTRAINT_NAME, tc.CONSTRAINT_TYPE, k.COLUMN_NAME, k.REFERENCED_TABLE_SCHEMA, k.REFERENCED_TABLE_NAME,
       k.REFERENCED_COLUMN_NAME, rc.DELETE_RULE, rc.UPDATE_RULE
FROM information_schema.TABLE_CONSTRAINTS tc
JOIN information_schema.KEY_COLUMN_USAGE k
  ON k.CONSTRAINT_SCHEMA = tc.CONSTRAINT_SCHEMA AND k.CONSTRAINT_NAME = tc.CONSTRAINT_NAME
 AND k.TABLE_SCHEMA = tc.TABLE_SCHEMA AND k.TABLE_NAME = tc.TABLE_NAME
LEFT JOIN information_schema.REFERENTIAL_CONSTRAINTS rc
  ON rc.CONSTRAINT_SCHEMA = tc.CONSTRAINT_SCHEMA AND rc.CONSTRAINT_NAME = tc.CONSTRAINT_NAME AND rc.TABLE_NAME = tc.TABLE_NAME
WHERE tc.TABLE_SCHEMA = {s} AND tc.TABLE_NAME = {t} AND tc.CONSTRAINT_TYPE IN ('PRIMARY KEY', 'UNIQUE', 'FOREIGN KEY')
ORDER BY FIELD(tc.CONSTRAINT_TYPE, 'PRIMARY KEY', 'UNIQUE', 'FOREIGN KEY'), tc.CONSTRAINT_NAME, k.ORDINAL_POSITION"
            ),
            tracer,
        )
        .await?;

    // Indexes in the server's order, their columns gathered.
    let mut indexes: Vec<(String, SchemaKey)> = Vec::new();
    for r in &statistics {
        let index = cell(r, 0);
        if indexes.last().is_none_or(|(n, _)| *n != index) {
            let method = opt(r, 2).filter(|m| m != "BTREE");
            let kind = KeyKind::Index { unique: cell(r, 1) == "0", method: method.clone() };
            let odd = method.filter(|m| m != "HASH").or_else(|| opt(r, 6)).or_else(|| (cell(r, 8) == "YES").then(|| "INVISIBLE".into()));
            indexes.push((index.clone(), SchemaKey { name: index, kind, columns: Vec::new(), drop_only: odd }));
        }
        let Some((_, key)) = indexes.last_mut() else { continue };
        match opt(r, 3) {
            Some(column) => {
                if let Some(length) = opt(r, 4) {
                    key.drop_only = Some(format!("{column}({length})"));
                }
                key.columns.push(KeyColumn { name: column, descending: cell(r, 5) == "D" });
            }
            None => key.drop_only = Some(opt(r, 7).unwrap_or_else(|| "(expression)".into())),
        }
    }

    let mut keys: Vec<SchemaKey> = Vec::new();
    for r in &constraints {
        let (constraint, kind_text) = (cell(r, 0), cell(r, 1));
        let kind = match kind_text.as_str() {
            "PRIMARY KEY" => KeyKind::Primary,
            "UNIQUE" => KeyKind::Unique,
            _ => KeyKind::Foreign(ForeignRef {
                schema: cell(r, 3),
                table: cell(r, 4),
                columns: Vec::new(),
                on_delete: rule(&cell(r, 6)),
                on_update: rule(&cell(r, 7)),
            }),
        };
        let same = keys.last().is_some_and(|k| {
            k.name == constraint && std::mem::discriminant(&k.kind) == std::mem::discriminant(&kind)
        });
        if !same {
            // A primary key or unique is its index: what that can't say, it can't.
            let drop_only = (!matches!(kind, KeyKind::Foreign(_)))
                .then(|| indexes.iter().find(|(n, _)| *n == constraint).and_then(|(_, k)| k.drop_only.clone()))
                .flatten();
            keys.push(SchemaKey { name: constraint, kind, columns: Vec::new(), drop_only });
        }
        let Some(key) = keys.last_mut() else { continue };
        key.columns.push(KeyColumn { name: cell(r, 2), descending: false });
        if let KeyKind::Foreign(f) = &mut key.kind {
            f.columns.push(cell(r, 5));
        }
    }
    for r in checks.iter().filter(|r| cell(r, 2) != "Column") {
        let clause = cell(r, 1);
        // verify: MySQL lists a clause's quotes escaped.
        let drop_only = clause.contains("\\'").then(|| clause.clone());
        let columns = table
            .columns
            .iter()
            .filter(|c| clause.contains(&format!("`{}`", c.name)))
            .map(|c| KeyColumn { name: c.name.clone(), descending: false })
            .collect();
        keys.push(SchemaKey { name: cell(r, 0), kind: KeyKind::Check(clause), columns, drop_only });
    }
    let backing: Vec<String> =
        keys.iter().filter(|k| matches!(k.kind, KeyKind::Primary | KeyKind::Unique)).map(|k| k.name.clone()).collect();
    keys.extend(indexes.into_iter().filter(|(n, _)| !backing.contains(n)).map(|(_, k)| k));
    table.keys = keys;
    Ok(table)
}

pub(crate) async fn key_targets(m: &MyMeta, schema: Option<&str>, tracer: &Tracer) -> Result<Vec<KeyTarget>> {
    let filter = schema
        .map(|s| format!("tc.TABLE_SCHEMA = {}", crate::sql::quote_literal(s, Engine::MySql)))
        .unwrap_or_else(|| "tc.TABLE_SCHEMA NOT IN ('mysql', 'information_schema', 'performance_schema', 'sys')".into());
    let rows = m
        .meta_query(
            &format!(
                "SELECT tc.TABLE_SCHEMA, tc.TABLE_NAME, tc.CONSTRAINT_NAME, tc.CONSTRAINT_TYPE, k.COLUMN_NAME, c.COLUMN_TYPE
FROM information_schema.TABLE_CONSTRAINTS tc
JOIN information_schema.KEY_COLUMN_USAGE k
  ON k.CONSTRAINT_SCHEMA = tc.CONSTRAINT_SCHEMA AND k.CONSTRAINT_NAME = tc.CONSTRAINT_NAME
 AND k.TABLE_SCHEMA = tc.TABLE_SCHEMA AND k.TABLE_NAME = tc.TABLE_NAME
JOIN information_schema.COLUMNS c
  ON c.TABLE_SCHEMA = k.TABLE_SCHEMA AND c.TABLE_NAME = k.TABLE_NAME AND c.COLUMN_NAME = k.COLUMN_NAME
WHERE {filter} AND tc.CONSTRAINT_TYPE IN ('PRIMARY KEY', 'UNIQUE')
ORDER BY 1, 2, 3, k.ORDINAL_POSITION"
            ),
            tracer,
        )
        .await?;
    let mut out: Vec<KeyTarget> = Vec::new();
    let mut seen: HashMap<(String, String, String), usize> = HashMap::new();
    for r in &rows {
        let at = *seen.entry((cell(r, 0), cell(r, 1), cell(r, 2))).or_insert_with(|| {
            out.push(KeyTarget {
                schema: cell(r, 0),
                table: cell(r, 1),
                columns: Vec::new(),
                types: Vec::new(),
                primary: cell(r, 3) == "PRIMARY KEY",
            });
            out.len() - 1
        });
        out[at].columns.push(cell(r, 4));
        out[at].types.push(cell(r, 5));
    }
    Ok(out)
}
