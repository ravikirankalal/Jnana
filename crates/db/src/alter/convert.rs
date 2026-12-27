//! Whether a server can't change a column's type as the column stands, said
//! only where certain: PostgreSQL without a `USING` (its assignment casts),
//! Oracle on a column with values (ORA-01439).
//!
//! Not here: what follows from it (`engine/postgres/alter.rs`, `check`).

use super::table::Limits;

/// A type's name without its size, in the spelling `format_type` uses.
pub(super) fn postgres_name(type_sql: &str) -> String {
    let mut plain = String::new();
    let mut depth = 0;
    for c in type_sql.trim().chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ if depth > 0 => {}
            c if c.is_whitespace() => {
                if !plain.ends_with(' ') {
                    plain.push(' ');
                }
            }
            c => plain.extend(c.to_lowercase()),
        }
    }
    let (name, array) = plain.trim().strip_suffix("[]").map_or((plain.trim(), ""), |n| (n.trim(), "[]"));
    let name = match name {
        "varchar" => "character varying",
        "char" => "character",
        "int" | "int4" => "integer",
        "int8" => "bigint",
        "int2" => "smallint",
        "bool" => "boolean",
        "decimal" => "numeric",
        "float8" | "float" => "double precision",
        "float4" => "real",
        "timestamptz" => "timestamp with time zone",
        "timestamp" => "timestamp without time zone",
        "timetz" => "time with time zone",
        "time" => "time without time zone",
        other => other,
    };
    format!("{name}{array}")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Number,
    Text,
    Boolean,
    Date,
    Time,
    TimeZoned,
    Stamp,
    StampZoned,
    Interval,
    /// Converts to text and to itself only.
    Alone,
}

fn family(name: &str, limits: &Limits) -> Option<Family> {
    Some(match name {
        "smallint" | "integer" | "bigint" | "numeric" | "real" | "double precision" => Family::Number,
        "text" | "character varying" | "character" => Family::Text,
        "boolean" => Family::Boolean,
        "date" => Family::Date,
        "time without time zone" => Family::Time,
        "time with time zone" => Family::TimeZoned,
        "timestamp without time zone" => Family::Stamp,
        "timestamp with time zone" => Family::StampZoned,
        "interval" => Family::Interval,
        "uuid" | "json" | "jsonb" | "bytea" => Family::Alone,
        // The database's enums; a type not listed here isn't judged.
        _ => return limits.type_bases.iter().any(|(t, base)| t == name && base.is_empty()).then_some(Family::Alone),
    })
}

/// A domain's base type, else the name itself.
pub(super) fn postgres_base(mut name: String, limits: &Limits) -> String {
    // A domain over a domain; bounded, whatever the list says.
    for _ in 0..8 {
        match limits.type_bases.iter().find(|(t, base)| *t == name && !base.is_empty()) {
            Some((_, under)) => name = postgres_name(under),
            None => break,
        }
    }
    name
}

/// Whether PostgreSQL won't turn a `from` value into `to` without a `USING`.
pub(crate) fn postgres_wont_convert(from: &str, to: &str, limits: &Limits) -> bool {
    use Family::*;
    let cast = |a: &str, b: &str| limits.casts.iter().any(|(s, t)| s == a && t == b);
    let (from, to) = (postgres_name(from), postgres_name(to));
    if from == to || cast(&from, &to) {
        return false;
    }
    let (mut a, mut b) = (postgres_base(from, limits), postgres_base(to, limits));
    // An array converts as its elements do.
    while let (Some(x), Some(y)) = (a.strip_suffix("[]"), b.strip_suffix("[]")) {
        (a, b) = (postgres_base(x.to_string(), limits), postgres_base(y.to_string(), limits));
    }
    if a == b || cast(&a, &b) {
        return false;
    }
    // Anything is written as text.
    if family(&b, limits) == Some(Text) {
        return false;
    }
    let element = |n: &str| family(n.trim_end_matches("[]"), limits);
    let (Some(x), Some(y)) = (element(&a), element(&b)) else { return false };
    if a.ends_with("[]") != b.ends_with("[]") {
        return true;
    }
    !matches!(
        (x, y),
        (Number, Number)
            | (Date, Stamp | StampZoned)
            | (Stamp, Date | Time | StampZoned)
            | (StampZoned, Date | Time | Stamp | TimeZoned)
            | (Time, TimeZoned | Interval)
            | (TimeZoned, Time)
            | (Interval, Time)
    )
}

/// The group of Oracle types a column with values can move within.
fn oracle_group(type_sql: &str) -> Option<&'static str> {
    let t = type_sql.to_ascii_uppercase();
    let base = t.split('(').next().unwrap_or_default().trim();
    Some(match base {
        "NUMBER" | "NUMERIC" | "DECIMAL" | "INTEGER" | "INT" | "SMALLINT" | "FLOAT" => "number",
        "VARCHAR2" | "VARCHAR" | "CHAR" => "char",
        "NVARCHAR2" | "NCHAR" => "nchar",
        "TIMESTAMP" if t.contains("WITH TIME ZONE") => "zoned",
        "DATE" | "TIMESTAMP" => "date",
        "RAW" => "raw",
        "CLOB" => "clob",
        "BLOB" => "blob",
        "BINARY_FLOAT" => "binary float",
        "BINARY_DOUBLE" => "binary double",
        _ => return None,
    })
}

/// Whether Oracle changes `from` into `to` only while the column is empty.
///
/// Not said between the national and the database character types: 23.26
/// takes it with a value there, and older servers aren't measured (see
/// [`oracle_crosses_character_sets`]).
pub(crate) fn oracle_needs_empty(from: &str, to: &str) -> bool {
    !oracle_crosses_character_sets(from, to) && oracle_group(from).zip(oracle_group(to)).is_some_and(|(a, b)| a != b)
}

/// Text moving between `VARCHAR2`/`CHAR` and `NVARCHAR2`/`NCHAR`: it may or
/// may not be taken with values.
pub(super) fn oracle_crosses_character_sets(from: &str, to: &str) -> bool {
    matches!(
        (oracle_group(from), oracle_group(to)),
        (Some("char"), Some("nchar")) | (Some("nchar"), Some("char"))
    )
}
