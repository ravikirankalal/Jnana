//! Whether what a draft asks for is what the server now says: servers write a
//! type, a default or a condition back in their own words (`varchar(10)` as
//! `character varying(10)`, `'x'` as `'x'::text`).
//!
//! It only answers for a change that may already be on the server
//! (`rebase`); two different definitions that read alike would be taken for
//! one, so it folds spelling and nothing else.
//!
//! Not here: comparing before Apply (`crate::alter::apply`, exact).

use super::super::table::{KeyKind, OnDelete, SchemaColumn};
use super::DraftKey;
use crate::Engine;

/// Lowercase and single-spaced outside quotes; backticks dropped.
fn folded(text: &str) -> String {
    let mut out = String::new();
    let mut quoted = false;
    for c in text.trim().chars() {
        match c {
            '\'' => {
                quoted = !quoted;
                out.push(c);
            }
            _ if quoted => out.push(c),
            '`' => {}
            c if c.is_whitespace() => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c => out.extend(c.to_lowercase()),
        }
    }
    out
}

fn type_of(engine: Engine, type_sql: &str) -> String {
    let t = folded(type_sql).replace(", ", ",").replace(" (", "(");
    let (base, rest) = t.find('(').map_or((t.as_str(), ""), |i| t.split_at(i));
    let base = match (engine, base) {
        (Engine::Postgres, "varchar") => "character varying",
        (Engine::Postgres, "char") => "character",
        (Engine::Postgres, "int" | "int4") => "integer",
        (Engine::Postgres, "int8") => "bigint",
        (Engine::Postgres, "int2") => "smallint",
        (Engine::Postgres, "bool") => "boolean",
        (Engine::Postgres, "decimal") => "numeric",
        (Engine::Postgres, "float8") => "double precision",
        (Engine::Postgres, "float4") => "real",
        (Engine::Postgres, "timestamptz") => "timestamp with time zone",
        (Engine::Postgres, "timestamp") => "timestamp without time zone",
        (Engine::MySql, "integer") => "int",
        (Engine::MySql, "numeric") => "decimal",
        (Engine::MySql, "bool" | "boolean") => return "tinyint(1)".into(),
        _ => base,
    };
    // MariaDB and old MySQL write a display width on whole numbers.
    let width = engine == Engine::MySql && matches!(base, "int" | "bigint" | "smallint" | "mediumint");
    if width { base.to_string() } else { format!("{base}{rest}") }
}

fn default_of(default: &str) -> String {
    let mut d = folded(default);
    // PostgreSQL writes a literal with its type.
    if let Some(at) = d.rfind("'::") {
        d.truncate(at + 1);
    }
    let d = d.replace("current_timestamp()", "current_timestamp");
    d.strip_prefix('(').and_then(|d| d.strip_suffix(')')).map(str::to_string).unwrap_or(d)
}

pub(super) fn column(engine: Engine, wanted: &SchemaColumn, there: &SchemaColumn) -> bool {
    wanted.name == there.name
        && type_of(engine, &wanted.type_sql) == type_of(engine, &there.type_sql)
        && wanted.nullable == there.nullable
        && wanted.default.as_deref().map(default_of) == there.default.as_deref().map(default_of)
        && wanted.identity == there.identity
        && wanted.comment == there.comment
}

/// A condition without the brackets, spaces and casts a server adds.
fn condition_of(condition: &str) -> String {
    folded(condition).replace("::text", "").chars().filter(|c| !matches!(c, '(' | ')' | ' ' | '"')).collect()
}

/// Both mean "refuse"; MariaDB says one for the other.
fn refuses(rule: OnDelete) -> OnDelete {
    if rule == OnDelete::Restrict { OnDelete::NoAction } else { rule }
}

/// The same key, whatever it is called.
pub(super) fn key(wanted: &DraftKey, there: &DraftKey) -> bool {
    wanted.columns == there.columns
        && match (&wanted.kind, &there.kind) {
            (KeyKind::Check(a), KeyKind::Check(b)) => condition_of(a) == condition_of(b),
            (KeyKind::Foreign(a), KeyKind::Foreign(b)) => {
                (&a.schema, &a.table, &a.columns) == (&b.schema, &b.table, &b.columns)
                    && refuses(a.on_delete) == refuses(b.on_delete)
                    && refuses(a.on_update) == refuses(b.on_update)
            }
            (a, b) => a == b,
        }
}
