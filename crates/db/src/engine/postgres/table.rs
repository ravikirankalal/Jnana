//! PostgreSQL's full description of a table for changing it, on the metadata
//! session.
//!
//! Not here: the inspector's details (`catalog`), the statements (`alter`).

use anyhow::{Context as _, Result};

use super::catalog::PgMeta;
use crate::alter::{
    Dependent, DependentKind, ForeignRef, Identity, KeyColumn, KeyKind, KeyTarget, Limits, Locked, OnDelete, Rights, SchemaColumn,
    SchemaKey, TableSchema,
};
use crate::sql::quote_literal;
use crate::{Engine, Tracer};

type Row = Vec<Option<String>>;

fn cell(r: &Row, i: usize) -> String {
    r.get(i).cloned().flatten().unwrap_or_default()
}

fn opt(r: &Row, i: usize) -> Option<String> {
    r.get(i).cloned().flatten().filter(|s| !s.is_empty())
}

fn yes(r: &Row, i: usize) -> bool {
    matches!(r.get(i).cloned().flatten().as_deref(), Some("true" | "t"))
}

/// Names joined with the unit separator: they may hold commas.
fn names(r: &Row, i: usize) -> Vec<String> {
    opt(r, i).map(|s| s.split('\u{1f}').map(str::to_string).collect()).unwrap_or_default()
}

fn rule(code: &str) -> OnDelete {
    match code {
        "r" => OnDelete::Restrict,
        "c" => OnDelete::Cascade,
        "n" => OnDelete::SetNull,
        "d" => OnDelete::SetDefault,
        _ => OnDelete::NoAction,
    }
}

/// `((a > 0))` without one pair of outer brackets.
fn unbracketed(s: &str) -> String {
    let Some(inner) = s.strip_prefix('(').and_then(|s| s.strip_suffix(')')) else { return s.to_string() };
    let mut depth = 0i32;
    let mut quoted = None;
    for c in inner.chars() {
        match (quoted, c) {
            (Some(q), c) if c == q => quoted = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quoted = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth < 0 {
                    // The two outer brackets are not one pair.
                    return s.to_string();
                }
            }
            _ => {}
        }
    }
    inner.to_string()
}

async fn own_types(m: &PgMeta, tracer: &Tracer) -> Result<Vec<String>> {
    let rows = m
        .meta_query(
            "SELECT format_type(t.oid, NULL)
FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
WHERE t.typtype IN ('e', 'd') AND n.nspname NOT IN ('pg_catalog', 'information_schema')
ORDER BY 1",
            tracer,
        )
        .await?;
    Ok(rows.iter().map(|r| cell(r, 0)).collect())
}

/// The database's domains and enums, and the casts added to it that happen
/// when a value is stored.
async fn conversions(m: &PgMeta, limits: &mut Limits, tracer: &Tracer) -> Result<()> {
    let types = m
        .meta_query(
            "SELECT format_type(t.oid, NULL), CASE WHEN t.typtype = 'd' THEN format_type(t.typbasetype, NULL) ELSE '' END
FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
WHERE t.typtype IN ('d', 'e') AND n.nspname NOT IN ('pg_catalog', 'information_schema')",
            tracer,
        )
        .await?;
    limits.type_bases = types.iter().map(|r| (cell(r, 0), cell(r, 1))).collect();
    let casts = m
        .meta_query(
            "SELECT format_type(castsource, NULL), format_type(casttarget, NULL) FROM pg_cast
WHERE oid >= 16384 AND castcontext IN ('a', 'i')",
            tracer,
        )
        .await?;
    limits.casts = casts.iter().map(|r| (cell(r, 0), cell(r, 1))).collect();
    Ok(())
}

/// The columns of the table that a view's definition uses.
async fn viewed_columns(m: &PgMeta, oid: u32, tracer: &Tracer) -> Result<Vec<String>> {
    let rows = m
        .meta_query(
            &format!(
                "SELECT DISTINCT a.attname FROM pg_depend d
JOIN pg_attribute a ON a.attrelid = d.refobjid AND a.attnum = d.refobjsubid
WHERE d.classid = 'pg_rewrite'::regclass AND d.refclassid = 'pg_class'::regclass AND d.refobjid = {oid} AND d.refobjsubid > 0"
            ),
            tracer,
        )
        .await?;
    Ok(rows.iter().map(|r| cell(r, 0)).collect())
}

/// Tables the user can't point a foreign key at.
async fn no_references(m: &PgMeta, tracer: &Tracer) -> Result<Vec<(String, String)>> {
    let rows = m
        .meta_query(
            "SELECT n.nspname, c.relname FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE c.relkind IN ('r', 'p') AND n.nspname NOT IN ('pg_catalog', 'information_schema')
  AND NOT has_table_privilege(c.oid, 'REFERENCES') AND NOT has_any_column_privilege(c.oid, 'REFERENCES')",
            tracer,
        )
        .await?;
    Ok(rows.iter().map(|r| (cell(r, 0), cell(r, 1))).collect())
}

/// What depends on a column of the table: `deptype` `a` goes with it, `n`
/// makes the drop be refused. Views are asked about by their own check.
async fn dependents(m: &PgMeta, oid: u32, tracer: &Tracer) -> Result<Vec<Dependent>> {
    let rows = m
        .meta_query(
            &format!(
                "SELECT a.attname,
       CASE WHEN x.relkind IN ('i', 'I') THEN 'index' WHEN x.relkind = 'S' THEN 'sequence'
            WHEN con.oid IS NOT NULL THEN 'constraint' WHEN st.oid IS NOT NULL THEN 'statistics'
            WHEN pol.oid IS NOT NULL THEN 'policy' WHEN tg.oid IS NOT NULL THEN 'trigger'
            WHEN gen.attname IS NOT NULL THEN 'generated' END,
       COALESCE(x.relname, con.conname, st.stxname, pol.polname, tg.tgname, gen.attname), d.deptype::text
FROM pg_depend d
JOIN pg_attribute a ON a.attrelid = d.refobjid AND a.attnum = d.refobjsubid
LEFT JOIN pg_class x ON d.classid = 'pg_class'::regclass AND x.oid = d.objid
LEFT JOIN pg_constraint con ON d.classid = 'pg_constraint'::regclass AND con.oid = d.objid
LEFT JOIN pg_statistic_ext st ON d.classid = 'pg_statistic_ext'::regclass AND st.oid = d.objid
LEFT JOIN pg_policy pol ON d.classid = 'pg_policy'::regclass AND pol.oid = d.objid
LEFT JOIN pg_trigger tg ON d.classid = 'pg_trigger'::regclass AND tg.oid = d.objid
LEFT JOIN pg_attrdef ad ON d.classid = 'pg_attrdef'::regclass AND ad.oid = d.objid
LEFT JOIN pg_attribute gen ON gen.attrelid = ad.adrelid AND gen.attnum = ad.adnum AND gen.attnum <> d.refobjsubid
WHERE d.refclassid = 'pg_class'::regclass AND d.refobjid = {oid} AND d.refobjsubid > 0 AND d.deptype IN ('a', 'n')
ORDER BY 1, 2, 3"
            ),
            tracer,
        )
        .await?;
    let mut out: Vec<Dependent> = Vec::new();
    for r in &rows {
        let kind = match cell(r, 1).as_str() {
            "index" => DependentKind::Index,
            "sequence" => DependentKind::Sequence,
            "constraint" => DependentKind::Constraint,
            "statistics" => DependentKind::Statistics,
            "policy" => DependentKind::Policy,
            "trigger" => DependentKind::Trigger,
            "generated" => DependentKind::GeneratedColumn,
            // The column's own default, a view's rule, a type.
            _ => continue,
        };
        let found = Dependent { column: cell(r, 0), kind, name: cell(r, 2), refuses: cell(r, 3) == "n" };
        // A column can be named twice (its index's key and condition).
        if !out.contains(&found) {
            out.push(found);
        }
    }
    Ok(out)
}

/// `name`: `None` for what a new table in `schema` starts from.
pub(crate) async fn read(m: &PgMeta, version: &str, schema: &str, name: Option<&str>, tracer: &Tracer) -> Result<TableSchema> {
    let s = quote_literal(schema, Engine::Postgres);
    let mut table = TableSchema {
        engine: Engine::Postgres,
        version: version.to_string(),
        schema: schema.to_string(),
        name: String::new(),
        comment: None,
        columns: Vec::new(),
        keys: Vec::new(),
        row_estimate: None,
        size_bytes: None,
        own_types: own_types(m, tracer).await?,
        rights: Rights::Unknown,
        backslash_escapes: false,
        limits: Limits { no_references: no_references(m, tracer).await?, ..Limits::default() },
    };
    // A read-only server (a standby, or the database set so) refuses every change.
    let read_only = m.meta_query("SELECT current_setting('transaction_read_only')", tracer).await?;
    let read_only = read_only.first().is_some_and(|r| cell(r, 0) == "on");
    let Some(name) = name else {
        let rows = m
            .meta_query(
                &format!("SELECT has_schema_privilege(n.oid, 'CREATE')::text FROM pg_namespace n WHERE n.nspname = {s}"),
                tracer,
            )
            .await?;
        if let Some(r) = rows.first() {
            table.rights = if yes(r, 0) { Rights::Allowed } else { Rights::Missing { privilege: "CREATE".into() } };
        }
        if read_only {
            table.rights = Rights::ReadOnly;
        }
        return Ok(table);
    };
    table.name = name.to_string();
    let t = quote_literal(name, Engine::Postgres);
    let rel = m
        .meta_query(
            &format!(
                "SELECT c.oid::text, c.relkind::text, c.reltuples::bigint::text, pg_total_relation_size(c.oid)::text,
       obj_description(c.oid, 'pg_class'), pg_get_userbyid(c.relowner), pg_has_role(c.relowner, 'USAGE')::text,
       has_schema_privilege(c.relnamespace, 'CREATE')::text
FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE n.nspname = {s} AND c.relname = {t}"
            ),
            tracer,
        )
        .await?;
    let Some(rel) = rel.into_iter().next() else { anyhow::bail!("{schema}.{name} no longer exists") };
    if !matches!(cell(&rel, 1).as_str(), "r" | "p") {
        anyhow::bail!("{schema}.{name} is not a table");
    }
    let oid: u32 = cell(&rel, 0).parse().context("reading the table's oid")?;
    table.row_estimate = cell(&rel, 2).parse().ok().filter(|n: &i64| *n >= 0);
    table.size_bytes = cell(&rel, 3).parse().ok();
    table.comment = opt(&rel, 4);
    table.rights = if read_only {
        Rights::ReadOnly
    } else if yes(&rel, 6) {
        Rights::Allowed
    } else {
        Rights::NotOwner { owner: cell(&rel, 5) }
    };
    // An index, a unique and a primary key need CREATE on the schema too.
    if !yes(&rel, 7) {
        table.limits.no_index = Some("CREATE".into());
    }

    table.limits.dependents = dependents(m, oid, tracer).await?;
    conversions(m, &mut table.limits, tracer).await?;
    table.limits.viewed_columns = viewed_columns(m, oid, tracer).await?;

    let columns = m
        .meta_query(
            &format!(
                "SELECT a.attname, format_type(a.atttypid, a.atttypmod), a.attnotnull::text,
       pg_get_expr(d.adbin, d.adrelid), a.attidentity::text, a.attgenerated::text,
       col_description(a.attrelid, a.attnum),
       CASE WHEN a.attcollation <> t.typcollation THEN quote_ident(n.nspname) || '.' || quote_ident(l.collname) END
FROM pg_attribute a
JOIN pg_type t ON t.oid = a.atttypid
LEFT JOIN pg_collation l ON l.oid = a.attcollation
LEFT JOIN pg_namespace n ON n.oid = l.collnamespace
LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
WHERE a.attrelid = {oid} AND a.attnum > 0 AND NOT a.attisdropped
ORDER BY a.attnum"
            ),
            tracer,
        )
        .await?;
    table.columns = columns
        .iter()
        .map(|r| {
            let generated = opt(r, 5).is_some();
            SchemaColumn {
                name: cell(r, 0),
                type_sql: cell(r, 1),
                nullable: !yes(r, 2),
                default: if generated { None } else { opt(r, 3) },
                identity: match cell(r, 4).as_str() {
                    "a" => Some(Identity::Always),
                    "d" => Some(Identity::ByDefault),
                    _ => None,
                },
                comment: opt(r, 6),
                locked: generated.then_some(Locked::Generated),
                collation: opt(r, 7),
                on_update: None,
            }
        })
        .collect();

    let constraints = m
        .meta_query(
            &format!(
                "SELECT con.conname, con.contype::text, pg_get_constraintdef(con.oid, true),
       array_to_string(ARRAY(SELECT a.attname FROM unnest(con.conkey) WITH ORDINALITY k(n, o)
         JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.n ORDER BY k.o), chr(31)),
       rn.nspname, rc.relname,
       array_to_string(ARRAY(SELECT a.attname FROM unnest(con.confkey) WITH ORDINALITY k(n, o)
         JOIN pg_attribute a ON a.attrelid = con.confrelid AND a.attnum = k.n ORDER BY k.o), chr(31)),
       con.confdeltype::text, con.confupdtype::text,
       (con.condeferrable OR NOT con.convalidated OR (con.contype = 'f' AND con.confmatchtype <> 's')
        OR (con.contype = 'c' AND con.connoinherit)
        OR EXISTS (SELECT 1 FROM pg_index i WHERE i.indexrelid = con.conindid AND i.indrelid = con.conrelid
                   AND i.indnatts > i.indnkeyatts))::text,
       pg_get_expr(con.conbin, con.conrelid)
FROM pg_constraint con
LEFT JOIN pg_class rc ON rc.oid = con.confrelid
LEFT JOIN pg_namespace rn ON rn.oid = rc.relnamespace
WHERE con.conrelid = {oid} AND con.contype IN ('p', 'u', 'f', 'c', 'x')
ORDER BY CASE con.contype WHEN 'p' THEN 0 WHEN 'u' THEN 1 WHEN 'f' THEN 2 ELSE 3 END, con.conname"
            ),
            tracer,
        )
        .await?;
    for r in &constraints {
        let definition = cell(r, 2);
        let kind = match cell(r, 1).as_str() {
            "p" => KeyKind::Primary,
            "u" => KeyKind::Unique,
            "f" => KeyKind::Foreign(ForeignRef {
                schema: cell(r, 4),
                table: cell(r, 5),
                columns: names(r, 6),
                on_delete: rule(&cell(r, 7)),
                on_update: rule(&cell(r, 8)),
            }),
            "c" => KeyKind::Check(unbracketed(&cell(r, 10))),
            // An exclusion constraint: shown as a check, so it drops as a constraint.
            _ => KeyKind::Check(definition.clone()),
        };
        let drop_only = (yes(r, 9) || cell(r, 1) == "x").then_some(definition);
        table.keys.push(SchemaKey {
            name: cell(r, 0),
            kind,
            columns: names(r, 3).into_iter().map(|name| KeyColumn { name, descending: false }).collect(),
            drop_only,
        });
    }

    // Indexes no constraint owns. `indoption` bit 1: DESC, bit 2: NULLS FIRST,
    // which is what DESC means unless said otherwise.
    let indexes = m
        .meta_query(
            &format!(
                "SELECT ic.relname, i.indisunique::text, am.amname, pg_get_indexdef(i.indexrelid),
       array_to_string(ARRAY(SELECT COALESCE(a.attname, '') FROM unnest(i.indkey::int2[]) WITH ORDINALITY k(n, o)
         LEFT JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k.n ORDER BY k.o), chr(31)),
       array_to_string(i.indoption::int2[], ' '),
       (i.indpred IS NOT NULL OR i.indexprs IS NOT NULL OR i.indnatts > i.indnkeyatts OR NOT i.indisvalid
        OR EXISTS (SELECT 1 FROM unnest(i.indclass::oid[]) x(c) JOIN pg_opclass o ON o.oid = x.c WHERE NOT o.opcdefault))::text
FROM pg_index i
JOIN pg_class ic ON ic.oid = i.indexrelid
JOIN pg_am am ON am.oid = ic.relam
WHERE i.indrelid = {oid}
  AND NOT EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conindid = i.indexrelid AND k.conrelid = i.indrelid)
ORDER BY ic.relname"
            ),
            tracer,
        )
        .await?;
    for r in &indexes {
        let options: Vec<u8> = cell(r, 5).split(' ').filter_map(|o| o.parse().ok()).collect();
        let nulls_said = options.iter().any(|o| (o & 2 != 0) != (o & 1 != 0));
        let columns = names(r, 4)
            .into_iter()
            .enumerate()
            .filter(|(_, n)| !n.is_empty())
            .map(|(i, name)| KeyColumn { name, descending: options.get(i).is_some_and(|o| o & 1 != 0) })
            .collect();
        let method = opt(r, 2).filter(|m| m != "btree");
        table.keys.push(SchemaKey {
            name: cell(r, 0),
            kind: KeyKind::Index { unique: yes(r, 1), method },
            columns,
            drop_only: (yes(r, 6) || nulls_said).then(|| cell(r, 3)),
        });
    }
    Ok(table)
}

pub(crate) async fn key_targets(m: &PgMeta, schema: Option<&str>, tracer: &Tracer) -> Result<Vec<KeyTarget>> {
    let filter = schema.map(|s| format!(" AND n.nspname = {}", quote_literal(s, Engine::Postgres))).unwrap_or_default();
    let rows = m
        .meta_query(
            &format!(
                "SELECT n.nspname, c.relname, (con.contype = 'p')::text,
       array_to_string(ARRAY(SELECT a.attname FROM unnest(con.conkey) WITH ORDINALITY k(n, o)
         JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.n ORDER BY k.o), chr(31)),
       array_to_string(ARRAY(SELECT format_type(a.atttypid, a.atttypmod) FROM unnest(con.conkey) WITH ORDINALITY k(n, o)
         JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.n ORDER BY k.o), chr(31))
FROM pg_constraint con
JOIN pg_class c ON c.oid = con.conrelid
JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE con.contype IN ('p', 'u') AND n.nspname NOT IN ('pg_catalog', 'information_schema'){filter}
ORDER BY 1, 2, 3 DESC"
            ),
            tracer,
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| KeyTarget { schema: cell(r, 0), table: cell(r, 1), primary: yes(r, 2), columns: names(r, 3), types: names(r, 4) })
        .collect())
}
