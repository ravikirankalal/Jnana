//! Whether what a draft asks for is what the server now says: servers write a
//! type, a default or a condition back in their own words (`varchar(10)` as
//! `character varying(10)`, `'x'` as `'x'::text`).
//!
//! It only answers for a change that may already be on the server
//! (`rebase`); two different definitions that read alike would be taken for
//! one, so it folds spelling and nothing else.
//!
//! Not here: comparing before Apply (`crate::alter::apply`, exact).

use super::super::diff::digits;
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

/// A type in one spelling: the server's names for the aliases, its defaults
/// written out.
fn type_of(engine: Engine, type_sql: &str) -> String {
    let t = folded(type_sql).replace(", ", ",").replace(" (", "(");
    let (t, array) = t.strip_suffix("[]").map_or((t.as_str(), ""), |t| (t, "[]"));
    let (base, rest) = t.find('(').map_or((t, ""), |i| t.split_at(i));
    // What follows the brackets: `(3) with time zone`.
    let (size, after) = rest.find(')').map_or((rest, ""), |i| rest.split_at(i + 1));
    // `timestamp(3)` puts the zone words after the digits.
    let (base, zone) = match base.find(" with") {
        Some(i) => (&base[..i], &base[i..]),
        None => (base, after),
    };
    let (base, size, zone) = match (engine, base) {
        (Engine::Postgres, "varchar") => ("character varying", size, zone),
        (Engine::Postgres, "char" | "character") => ("character", if size.is_empty() { "(1)" } else { size }, zone),
        (Engine::Postgres, "int" | "int4") => ("integer", size, zone),
        (Engine::Postgres, "int8") => ("bigint", size, zone),
        (Engine::Postgres, "int2") => ("smallint", size, zone),
        (Engine::Postgres, "bool") => ("boolean", size, zone),
        (Engine::Postgres, "decimal") => ("numeric", size, zone),
        (Engine::Postgres, "float8" | "float") => ("double precision", size, zone),
        (Engine::Postgres, "float4") => ("real", size, zone),
        (Engine::Postgres, "timestamptz") => ("timestamp", size, " with time zone"),
        (Engine::Postgres, "timetz") => ("time", size, " with time zone"),
        (Engine::Postgres, "timestamp" | "time") if zone.is_empty() => (base, size, " without time zone"),
        (Engine::MySql, "integer") => ("int", size, zone),
        (Engine::MySql, "numeric" | "dec") => ("decimal", size, zone),
        (Engine::MySql, "bool" | "boolean") => ("tinyint", "(1)", zone),
        (Engine::MySql, "double precision" | "real") => ("double", size, zone),
        (Engine::MySql, "char" | "binary" | "bit") if size.is_empty() => (base, "(1)", zone),
        (Engine::Oracle, "varchar" | "character varying") => ("varchar2", size, zone),
        (Engine::Oracle, "char") if size.is_empty() => (base, "(1)", zone),
        (Engine::Oracle, "timestamp") if size.is_empty() => (base, "(6)", zone),
        (Engine::Oracle, "float") if size.is_empty() => (base, "(126)", zone),
        (Engine::Oracle, "int" | "integer" | "smallint") => ("number", "(*,0)", zone),
        (Engine::Oracle, "decimal" | "numeric") => ("number", size, zone),
        _ => (base, size, zone),
    };
    // Precision and scale: `numeric(10)` is `numeric(10,0)`.
    if matches!(base, "numeric" | "decimal" | "number") {
        let sized = if size.is_empty() && engine == Engine::MySql { "(10,0)" } else { size };
        if let Some(digits) = digits(&format!("{base}{sized}")) {
            return format!("{base}{digits:?}{array}");
        }
    }
    // MariaDB and old MySQL write a display width on whole numbers.
    let width = engine == Engine::MySql
        && (matches!(base, "int" | "bigint" | "smallint" | "mediumint") || (base == "tinyint" && size != "(1)"));
    let size = if width { "" } else { size };
    format!("{base}{size}{zone}{array}")
}

/// Whether the server's type is the one asked for. Oracle adds the unit of a
/// length (`(40 CHAR)`) where none was typed.
pub(in crate::alter) fn same_type(engine: Engine, wanted: &str, there: &str) -> bool {
    let (wanted, mut there) = (type_of(engine, wanted), type_of(engine, there));
    if engine == Engine::Oracle && !wanted.ends_with(" char)") && !wanted.ends_with(" byte)") {
        there = there.replace(" char)", ")").replace(" byte)", ")");
    }
    wanted == there
}

fn default_of(default: &str) -> String {
    let mut d = folded(default);
    // PostgreSQL writes a literal with its type.
    if let Some(at) = d.rfind("'::") {
        d.truncate(at + 1);
    }
    let d = d.replace("current_timestamp()", "current_timestamp");
    let d = d.strip_prefix('(').and_then(|d| d.strip_suffix(')')).map(str::to_string).unwrap_or(d);
    // PostgreSQL writes a negative number as a quoted one.
    match d.strip_prefix('\'').and_then(|n| n.strip_suffix('\'')) {
        Some(number) if number.parse::<f64>().is_ok() => number.to_string(),
        _ => d,
    }
}

pub(super) fn column(engine: Engine, wanted: &SchemaColumn, there: &SchemaColumn) -> bool {
    wanted.name == there.name
        && same_type(engine, &wanted.type_sql, &there.type_sql)
        && wanted.nullable == there.nullable
        && wanted.default.as_deref().map(default_of) == there.default.as_deref().map(default_of)
        && wanted.identity == there.identity
        && wanted.comment == there.comment
}

/// A condition without the brackets, spaces and casts a server adds, and with
/// `IN (…)` as PostgreSQL writes it.
fn condition_of(condition: &str) -> String {
    let mut s = folded(condition);
    for cast in ["::text[]", "::text", "::character varying[]", "::character varying", "::numeric", "::integer", "::bigint"] {
        s = s.replace(cast, "");
    }
    let s = s.replace("= any (array[", "in ").replace(']', "").replace("!=", "<>");
    s.chars().filter(|c| !matches!(c, '(' | ')' | ' ' | '"')).collect()
}

/// Both mean "refuse"; MariaDB says one for the other.
fn refuses(rule: OnDelete) -> OnDelete {
    if rule == OnDelete::Restrict { OnDelete::NoAction } else { rule }
}

/// The same key, whatever it is called.
pub(super) fn key(wanted: &DraftKey, there: &DraftKey) -> bool {
    match (&wanted.kind, &there.kind) {
        // A typed check names no columns; the server lists those it uses.
        (KeyKind::Check(a), KeyKind::Check(b)) => condition_of(a) == condition_of(b),
        (KeyKind::Foreign(a), KeyKind::Foreign(b)) => {
            wanted.columns == there.columns
                && (&a.schema, &a.table, &a.columns) == (&b.schema, &b.table, &b.columns)
                && refuses(a.on_delete) == refuses(b.on_delete)
                && refuses(a.on_update) == refuses(b.on_update)
        }
        (a, b) => wanted.columns == there.columns && a == b,
    }
}
