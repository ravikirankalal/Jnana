//! Oracle's full description of a table for changing it, on the metadata
//! session.
//!
//! Not here: the inspector's details (`catalog`), the statements (`alter`).

use std::collections::HashMap;

use anyhow::Result;

use super::catalog::{OraMeta, oracle_major};
use super::driver::{column_type, index_expression, is_not_null_check};
use crate::alter::{
    ForeignRef, Identity, KeyColumn, KeyKind, KeyTarget, Limits, Locked, OnDelete, Rights, SchemaColumn, SchemaKey, TableSchema,
};
use crate::sql::quote_literal;
use crate::{Engine, ObjectKind, Tracer};

type Row = Vec<Option<String>>;

fn cell(r: &Row, i: usize) -> String {
    r.get(i).cloned().flatten().unwrap_or_default()
}

fn opt(r: &Row, i: usize) -> Option<String> {
    r.get(i).cloned().flatten().filter(|s| !s.is_empty())
}

fn number(r: &Row, i: usize) -> Option<i64> {
    opt(r, i).and_then(|v| v.parse().ok())
}

fn q(s: &str) -> String {
    quote_literal(s, Engine::Oracle)
}

/// A privilege of the signed-in user or a role in use.
async fn holds(m: &OraMeta, system: &str, tracer: &Tracer) -> Result<bool> {
    Ok(!m.meta_query(&format!("SELECT 1 FROM session_privs WHERE privilege = {}", q(system)), tracer).await?.is_empty())
}

async fn rights(m: &OraMeta, user: &str, schema: &str, table: Option<&str>, tracer: &Tracer) -> Result<Rights> {
    let Some(table) = table else {
        let privilege = if schema == user { "CREATE TABLE" } else { "CREATE ANY TABLE" };
        return Ok(if holds(m, privilege, tracer).await? { Rights::Allowed } else { Rights::Missing { privilege: privilege.into() } });
    };
    if schema == user || holds(m, "ALTER ANY TABLE", tracer).await? {
        return Ok(Rights::Allowed);
    }
    let granted = m
        .meta_query_with(
            "SELECT 1 FROM all_tab_privs WHERE table_schema = :1 AND table_name = :2 AND privilege = 'ALTER'
AND (grantee IN (USER, 'PUBLIC') OR grantee IN (SELECT role FROM session_roles))
UNION ALL SELECT 1 FROM role_tab_privs WHERE owner = :3 AND table_name = :4 AND privilege = 'ALTER'
AND role IN (SELECT role FROM session_roles)",
            &[schema, table, schema, table],
            tracer,
        )
        .await?;
    Ok(if granted.is_empty() { Rights::Missing { privilege: "ALTER".into() } } else { Rights::Allowed })
}

/// On another user's table: `ALTER` allows neither dropping a column nor a new
/// index in its schema.
async fn limits(m: &OraMeta, user: &str, schema: &str, tracer: &Tracer) -> Result<Limits> {
    let mut limits = Limits::default();
    // A foreign key needs REFERENCES granted to the table's owner himself
    // (never through a role); only one's own grants can be read for sure.
    if schema == user {
        // Set differences: each side is read once, not once for every table.
        limits.no_references = m
            .meta_query(
                "SELECT t.owner, t.table_name FROM all_tables t JOIN all_users u ON u.username = t.owner
WHERE u.oracle_maintained = 'N' AND t.owner <> USER
MINUS SELECT table_schema, table_name FROM all_tab_privs WHERE privilege = 'REFERENCES' AND grantee IN (USER, 'PUBLIC')
MINUS SELECT table_schema, table_name FROM all_col_privs WHERE privilege = 'REFERENCES' AND grantee IN (USER, 'PUBLIC')",
                tracer,
            )
            .await?
            .iter()
            .map(|r| (cell(r, 0), cell(r, 1)))
            .collect();
    }
    if schema != user {
        if !holds(m, "DROP ANY TABLE", tracer).await? {
            limits.no_drop_column = Some("DROP ANY TABLE".into());
        }
        if !holds(m, "CREATE ANY INDEX", tracer).await? {
            limits.no_index = Some("CREATE ANY INDEX".into());
        }
    }
    Ok(limits)
}

/// `name`: `None` for what a new table in `schema` starts from. `user`: the
/// sessions' `USER`.
pub(crate) async fn read(
    m: &OraMeta,
    version: &str,
    user: &str,
    schema: &str,
    name: Option<&str>,
    tracer: &Tracer,
) -> Result<TableSchema> {
    let mut table = TableSchema {
        engine: Engine::Oracle,
        version: version.to_string(),
        schema: schema.to_string(),
        name: String::new(),
        comment: None,
        columns: Vec::new(),
        keys: Vec::new(),
        row_estimate: None,
        size_bytes: None,
        own_types: Vec::new(),
        rights: rights(m, user, schema, name, tracer).await.unwrap_or_default(),
        backslash_escapes: false,
        limits: limits(m, user, schema, tracer).await.unwrap_or_default(),
    };
    let Some(name) = name else { return Ok(table) };
    table.name = name.to_string();
    // Bound, never quoted in: one parsed cursor serves every table (a hard
    // parse of a dictionary query costs far more than running it).
    let of = [schema, name];
    let major = oracle_major(version);
    let rel = m
        .meta_query_with("SELECT num_rows, read_only FROM all_tables WHERE owner = :1 AND table_name = :2", &of, tracer)
        .await?;
    let Some(rel) = rel.into_iter().next() else { anyhow::bail!("{schema}.{name} no longer exists") };
    table.row_estimate = number(&rel, 0);
    table.limits.read_only_table = cell(&rel, 1) == "YES";
    if schema == user {
        let size = m
            .meta_query_with("SELECT SUM(bytes) FROM user_segments WHERE segment_name = :1 AND segment_type LIKE 'TABLE%'", &[name], tracer)
            .await
            .unwrap_or_default();
        table.size_bytes = size.first().and_then(|r| number(r, 0));
    }
    table.comment = m.table_comment(schema, name, ObjectKind::Table, tracer).await?;

    let identity = if major >= 12 { "c.identity_column" } else { "NULL" };
    let on_null = if major >= 12 { "c.default_on_null" } else { "NULL" };
    let default = if major >= 23 { "c.data_default_vc" } else { "NULL" };
    let columns = m
        .meta_query_with(
            &format!(
                "SELECT c.column_name, c.data_type, c.char_length, c.char_used, c.data_length, c.data_precision, c.data_scale,
       c.nullable, {default}, c.default_length, {identity}, c.virtual_column, c.hidden_column, {on_null}, c.data_type_owner
FROM all_tab_cols c
WHERE c.owner = :1 AND c.table_name = :2 AND c.user_generated = 'YES'
ORDER BY c.column_id, c.internal_column_id"
            ),
            &of,
            tracer,
        )
        .await?;
    // Apart from the columns: joined, the two views are read far more slowly.
    let comments: HashMap<String, String> = m
        .meta_query_with(
            "SELECT column_name, comments FROM all_col_comments WHERE owner = :1 AND table_name = :2 AND comments IS NOT NULL",
            &of,
            tracer,
        )
        .await?
        .iter()
        .map(|r| (cell(r, 0), cell(r, 1)))
        .collect();
    // Before 23ai a default is only in the LONG column.
    let mut defaults: HashMap<String, String> = HashMap::new();
    if major < 23 && columns.iter().any(|r| number(r, 9).is_some_and(|n| n > 0)) {
        for r in m
            .meta_query_with(
                "SELECT column_name, data_default FROM all_tab_columns WHERE owner = :1 AND table_name = :2 AND default_length > 0",
                &of,
                tracer,
            )
            .await?
        {
            defaults.insert(cell(&r, 0), cell(&r, 1));
        }
    }
    let generations: HashMap<String, String> = if major >= 12 {
        m.meta_query_with(
            "SELECT column_name, generation_type FROM all_tab_identity_cols WHERE owner = :1 AND table_name = :2",
            &of,
            tracer,
        )
        .await?
        .iter()
        .map(|r| (cell(r, 0), cell(r, 1)))
        .collect()
    } else {
        HashMap::new()
    };
    table.columns = columns
        .iter()
        .map(|r| {
            let column = cell(r, 0);
            let identity = (cell(r, 10) == "YES").then(|| match generations.get(&column).map(String::as_str) {
                Some("ALWAYS") => Identity::Always,
                _ if cell(r, 13) == "YES" => Identity::ByDefaultOnNull,
                _ => Identity::ByDefault,
            });
            let generated = cell(r, 11) == "YES";
            let raw = opt(r, 8).or_else(|| defaults.remove(&column));
            // A removed default is kept as the word NULL.
            let default = raw.map(|d| d.trim().to_string()).filter(|d| !d.eq_ignore_ascii_case("null") && !d.is_empty());
            let locked = if generated {
                Some(Locked::Generated)
            } else if cell(r, 12) == "YES" {
                Some(Locked::Attribute("INVISIBLE".into()))
            } else {
                None
            };
            let mut type_sql =
                column_type(&cell(r, 1), number(r, 2), cell(r, 3) == "C", number(r, 4), number(r, 5), number(r, 6));
            // An object type of another schema is named with it.
            if let Some(owner) = opt(r, 14).filter(|o| o != schema && o != "SYS" && o != "PUBLIC") {
                type_sql = format!("{owner}.{type_sql}");
            }
            SchemaColumn {
                default: if identity.is_some() || generated { None } else { default },
                nullable: cell(r, 7) == "Y",
                comment: comments.get(&column).cloned(),
                name: column,
                type_sql,
                identity,
                locked,
                collation: None,
                on_update: None,
            }
        })
        .collect();

    // SEARCH_CONDITION_VC is 12.2+.
    let constraints_sql = |condition: &str| {
        format!(
            "SELECT c.constraint_name, c.constraint_type, cc.column_name, c.delete_rule, c.r_owner, c.r_constraint_name,
       c.index_name, {condition}, c.status, c.validated, c.deferrable
FROM all_constraints c
LEFT JOIN all_cons_columns cc ON cc.owner = c.owner AND cc.constraint_name = c.constraint_name AND cc.table_name = c.table_name
WHERE c.owner = :1 AND c.table_name = :2 AND c.constraint_type IN ('P', 'U', 'R', 'C')
ORDER BY DECODE(c.constraint_type, 'P', 0, 'U', 1, 'R', 2, 3), c.constraint_name, cc.position"
        )
    };
    let constraints = match m.meta_query_with(&constraints_sql("c.search_condition_vc"), &of, tracer).await {
        Ok(rows) => rows,
        Err(_) => m.meta_query_with(&constraints_sql("NULL"), &of, tracer).await?,
    };
    // What foreign keys reference, read only when there is one: (owner,
    // constraint) -> (table, columns).
    let mut referenced: HashMap<(String, String), (String, Vec<String>)> = HashMap::new();
    if constraints.iter().any(|r| cell(r, 1) == "R") {
        for r in m
            .meta_query_with(
                "SELECT rc.owner, rc.constraint_name, rc.table_name, rc.column_name FROM all_cons_columns rc
WHERE (rc.owner, rc.constraint_name) IN (SELECT c.r_owner, c.r_constraint_name FROM all_constraints c
  WHERE c.owner = :1 AND c.table_name = :2 AND c.constraint_type = 'R')
ORDER BY rc.owner, rc.constraint_name, rc.position",
                &of,
                tracer,
            )
            .await?
        {
            let entry = referenced.entry((cell(&r, 0), cell(&r, 1))).or_insert_with(|| (cell(&r, 2), Vec::new()));
            entry.1.push(cell(&r, 3));
        }
    }
    let mut keys: Vec<SchemaKey> = Vec::new();
    for r in &constraints {
        let (constraint, kind_text, condition) = (cell(r, 0), cell(r, 1), cell(r, 7));
        // NOT NULL is the column's.
        if kind_text == "C" && is_not_null_check(&condition) {
            continue;
        }
        if keys.last().is_none_or(|k| k.name != constraint) {
            let kind = match kind_text.as_str() {
                "P" => KeyKind::Primary,
                "U" => KeyKind::Unique,
                "R" => {
                    let (of_table, columns) = referenced.get(&(cell(r, 4), cell(r, 5))).cloned().unwrap_or_default();
                    KeyKind::Foreign(ForeignRef {
                        schema: cell(r, 4),
                        table: of_table,
                        columns,
                        on_delete: match cell(r, 3).as_str() {
                            "CASCADE" => OnDelete::Cascade,
                            "SET NULL" => OnDelete::SetNull,
                            _ => OnDelete::NoAction,
                        },
                        on_update: OnDelete::NoAction,
                    })
                }
                _ => KeyKind::Check(condition.trim().to_string()),
            };
            let odd = cell(r, 8) != "ENABLED" || cell(r, 9) != "VALIDATED" || cell(r, 10) == "DEFERRABLE";
            let drop_only = odd.then(|| format!("{} {} {}", cell(r, 8), cell(r, 9), cell(r, 10)));
            keys.push(SchemaKey { name: constraint, kind, columns: Vec::new(), drop_only });
        }
        let Some(key) = keys.last_mut() else { continue };
        if let Some(column) = opt(r, 2) {
            key.columns.push(KeyColumn { name: column, descending: false });
        }
    }

    // Indexes that back no constraint: those that do are named by the
    // constraints just read.
    let backing: std::collections::HashSet<String> =
        constraints.iter().filter(|r| matches!(cell(r, 1).as_str(), "P" | "U")).filter_map(|r| opt(r, 6)).collect();
    let mut indexes = m
        .meta_query_with(
            "SELECT i.index_name, i.uniqueness, i.index_type, ic.column_name, ic.descend, ic.column_position, i.owner
FROM all_indexes i
JOIN all_ind_columns ic ON ic.index_owner = i.owner AND ic.index_name = i.index_name AND ic.table_name = i.table_name
WHERE i.table_owner = :1 AND i.table_name = :2 AND i.index_type <> 'LOB'
ORDER BY i.index_name, ic.column_position",
            &of,
            tracer,
        )
        .await?;
    indexes.retain(|r| !backing.contains(&cell(r, 0)));
    // A DESC column is stored as the expression `"COL"` of a function-based index.
    let mut expressions: HashMap<(String, String), String> = HashMap::new();
    if indexes.iter().any(|r| cell(r, 2).starts_with("FUNCTION-BASED")) {
        for r in m
            .meta_query_with(
                "SELECT index_name, column_position, column_expression FROM all_ind_expressions
WHERE table_owner = :1 AND table_name = :2",
                &of,
                tracer,
            )
            .await?
        {
            expressions.insert((cell(&r, 0), cell(&r, 1)), cell(&r, 2));
        }
    }
    let first_index = keys.len();
    for r in &indexes {
        let index = cell(r, 0);
        if keys.len() == first_index || keys.last().is_none_or(|k| k.name != index) {
            let index_type = cell(r, 2);
            let method = (!index_type.ends_with("NORMAL")).then(|| index_type.clone());
            // An index in another schema can't be named as this one's are.
            let drop_only = method.clone().or_else(|| (cell(r, 6) != schema).then(|| format!("{}.{index}", cell(r, 6))));
            let kind = KeyKind::Index { unique: cell(r, 1) == "UNIQUE", method };
            keys.push(SchemaKey { name: index.clone(), kind, columns: Vec::new(), drop_only });
        }
        let Some(key) = keys.last_mut() else { continue };
        let column = match expressions.get(&(index, cell(r, 5))) {
            Some(e) => {
                let plain = index_expression(e);
                if table.columns.iter().all(|c| c.name != plain) {
                    key.drop_only = Some(match key.drop_only.take() {
                        Some(before) => format!("{before}, {plain}"),
                        None => plain.clone(),
                    });
                }
                plain
            }
            None => cell(r, 3),
        };
        key.columns.push(KeyColumn { name: column, descending: cell(r, 4) == "DESC" });
    }
    table.keys = keys;
    Ok(table)
}

pub(crate) async fn key_targets(m: &OraMeta, schema: Option<&str>, tracer: &Tracer) -> Result<Vec<KeyTarget>> {
    let filter = schema
        .map(|s| format!("c.owner = {}", q(s)))
        .unwrap_or_else(|| "c.owner IN (SELECT username FROM all_users WHERE oracle_maintained = 'N')".into());
    let rows = m
        .meta_query(
            &format!(
                "SELECT c.owner, c.table_name, c.constraint_name, c.constraint_type, cc.column_name,
       t.data_type, t.char_length, t.char_used, t.data_length, t.data_precision, t.data_scale
FROM all_constraints c
JOIN all_cons_columns cc ON cc.owner = c.owner AND cc.constraint_name = c.constraint_name AND cc.table_name = c.table_name
JOIN all_tab_columns t ON t.owner = cc.owner AND t.table_name = cc.table_name AND t.column_name = cc.column_name
WHERE {filter} AND c.constraint_type IN ('P', 'U')
ORDER BY c.owner, c.table_name, c.constraint_type, c.constraint_name, cc.position"
            ),
            tracer,
        )
        .await?;
    let mut out: Vec<KeyTarget> = Vec::new();
    let mut last = (String::new(), String::new());
    for r in &rows {
        let key = (cell(r, 0), cell(r, 2));
        if key != last {
            out.push(KeyTarget {
                schema: cell(r, 0),
                table: cell(r, 1),
                columns: Vec::new(),
                types: Vec::new(),
                primary: cell(r, 3) == "P",
            });
            last = key;
        }
        if let Some(target) = out.last_mut() {
            target.columns.push(cell(r, 4));
            target.types.push(column_type(&cell(r, 5), number(r, 6), cell(r, 7) == "C", number(r, 8), number(r, 9), number(r, 10)));
        }
    }
    Ok(out)
}
