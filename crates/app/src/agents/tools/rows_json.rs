//! A result's rows as code reads them: `columns`, `types` and `rows` (objects
//! keyed by column), each column one kind of JSON value, values whole up to a
//! cap that the answer names. Pure.
//!
//! Not here: which result an answer carries (`block_json.rs`, `run_file`),
//! the terminal's text of it (`jnana_terminal`), or what is hidden from an
//! agent (`jnana_query::cut_for_agent`, applied here).

use std::collections::HashSet;

use jnana_db::{Column, ValueKind};
use serde_json::{Map, Value, json};

/// The most rows one result gives.
pub(in crate::agents) const MAX_ROWS: usize = 1000;
/// The most bytes of values one result gives.
pub(in crate::agents) const MAX_BYTES: usize = 1_000_000;
/// The largest integer JavaScript holds exactly.
const SAFE_INTEGER: u64 = (1 << 53) - 1;

/// Puts the typed rows of a result into `out`: `rows` are its rows in order
/// (stand-ins still marked), `total` how many it has here, `more_on_server`
/// that the row limit left rows on the server. `max_bytes` is what this
/// answer still has for values ([`MAX_BYTES`] for a result alone); returns
/// what was used.
pub(in crate::agents) fn add_rows<'a>(out: &mut Value, columns: &[Column], rows: impl Iterator<Item = &'a [Option<Box<str>>]>, total: usize, more_on_server: bool, max_bytes: usize) -> usize {
    let max_bytes = max_bytes.min(MAX_BYTES);
    let (mut taken, mut bytes, mut unshown) = (Vec::new(), 0, 0);
    for row in rows.take(MAX_ROWS) {
        let told: Vec<Option<String>> = row.iter().zip(columns).map(|(v, c)| v.as_deref().map(|v| jnana_query::cut_for_agent(&c.type_name, v.to_string()))).collect();
        let size = told.iter().flatten().map(String::len).sum::<usize>();
        if bytes + size > max_bytes {
            break;
        }
        bytes += size;
        unshown += row
            .iter()
            .zip(&told)
            .zip(columns)
            .filter(|((raw, told), c)| {
                // A stand-in, or bytes (a geometry's and a vector's too) cut short.
                let (raw, told) = (raw.as_deref(), told.as_deref());
                raw.is_some_and(jnana_db::is_stand_in)
                    || told.is_some_and(|v| v.ends_with('…') && (c.kind == ValueKind::Binary || raw != Some(v)))
            })
            .count();
        taken.push(told);
    }
    let keys = keys(columns);
    let shapes: Vec<Shape> = columns.iter().enumerate().map(|(i, c)| shape(c, taken.iter().filter_map(|r| r[i].as_deref()))).collect();
    let objects: Vec<Value> = taken
        .iter()
        .map(|r| {
            let fields: Map<String, Value> = keys.iter().zip(r).zip(&shapes).map(|((k, v), s)| (k.clone(), v.as_deref().map_or(Value::Null, |v| s.value(v)))).collect();
            Value::Object(fields)
        })
        .collect();
    let here = objects.len();
    out["columns"] = json!(keys);
    out["types"] = json!(columns.iter().map(|c| c.type_name.as_str()).collect::<Vec<_>>());
    out["rows"] = Value::Array(objects);
    out["row_count"] = json!(total);
    out["rows_truncated"] = json!(here < total || more_on_server);
    let rest = "page with LIMIT and OFFSET (Oracle: OFFSET … ROWS FETCH NEXT … ROWS ONLY), or write every row to a file with jnana.export";
    if here < total && here < MAX_ROWS && max_bytes < MAX_BYTES {
        out["rows_note"] = json!(format!("Only {here} of {total} rows are here: this answer's rows are capped at 2 MB, newest first. Run the query again for these, or write them to a file with jnana.export."));
    } else if here < total {
        out["rows_note"] = json!(format!("Only the first {here} of {total} rows are here (one result gives at most {MAX_ROWS} rows or 1 MB of values): {rest}."));
    } else if more_on_server {
        out["rows_note"] = json!(format!("The server holds more than these {total} rows (the row limit): {rest}."));
    }
    if unshown > 0 {
        out["values_not_shown"] = json!(jnana_query::not_shown_note(unshown));
    }
    bytes
}

/// `answer` without the typed rows of its results (`row_count` stays), for a
/// reader that isn't code: the Agent log, a `wait` called directly. With
/// `noted`, each says how many rows code was given.
pub(in crate::agents) fn without_rows(answer: &Value, noted: bool) -> Value {
    match answer {
        Value::Array(items) => Value::Array(items.iter().map(|v| without_rows(v, noted)).collect()),
        Value::Object(fields) => {
            // Only typed results have `rows_truncated` (a table's read has
            // rows and columns of its own, which stay).
            let typed = fields.contains_key("rows_truncated");
            let mut out: Map<String, Value> = fields
                .iter()
                .filter(|(k, _)| !(typed && matches!(k.as_str(), "columns" | "types" | "rows")))
                .map(|(k, v)| (k.clone(), without_rows(v, noted)))
                .collect();
            if noted && let Some(n) = fields.get("rows").filter(|_| typed).and_then(Value::as_array).map(Vec::len) {
                out.insert("rows_given".into(), json!(format!("{n} rows given to the code")));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// The columns' names as keys: a name seen before becomes name_2.
fn keys(columns: &[Column]) -> Vec<String> {
    let mut used = HashSet::new();
    columns
        .iter()
        .map(|c| {
            let mut key = c.name.clone();
            let mut n = 2;
            while !used.insert(key.clone()) {
                key = format!("{}_{n}", c.name);
                n += 1;
            }
            key
        })
        .collect()
}

/// The one kind of JSON value a column gives.
#[derive(Clone, Copy)]
enum Shape {
    Bool,
    Integer,
    Float,
    Text,
}

impl Shape {
    /// `text` in this shape, which [`shape`] found every value of the column
    /// to fit.
    fn value(self, text: &str) -> Value {
        match self {
            Shape::Bool => boolean(text).map(Value::Bool),
            Shape::Integer => integer(text).map(Value::from),
            Shape::Float => float(text).map(Value::from),
            Shape::Text => None,
        }
        .unwrap_or_else(|| Value::String(text.to_string()))
    }
}

/// The column's shape: a number or a boolean only where every one of its
/// `values` is exactly that; else text.
fn shape<'a>(column: &Column, mut values: impl Iterator<Item = &'a str> + Clone) -> Shape {
    let name = column.type_name.to_ascii_uppercase();
    let base = name.split('(').next().unwrap_or_default().trim_end_matches(" UNSIGNED");
    if column.kind == ValueKind::Bool && values.clone().all(|v| boolean(v).is_some()) {
        return Shape::Bool;
    }
    let whole = matches!(
        base,
        "INT2" | "INT4" | "INT8" | "INT" | "INTEGER" | "SMALLINT" | "BIGINT" | "TINYINT" | "MEDIUMINT" | "SERIAL" | "SMALLSERIAL" | "BIGSERIAL" | "OID" | "YEAR" | "BINARY_INTEGER"
    // MySQL calls TINYINT(1) BOOLEAN; it may hold more than 0 and 1.
    ) || base == "BOOLEAN"
        || (base == "NUMBER" && name.contains('(') && (name.ends_with(",0)") || !name.contains(',')));
    if whole && values.clone().all(|v| integer(v).is_some()) {
        return Shape::Integer;
    }
    // With a precision (Oracle's FLOAT(126)) it is a decimal.
    let floating = matches!(name.trim_end_matches(" UNSIGNED"), "FLOAT4" | "FLOAT8" | "FLOAT" | "DOUBLE" | "REAL" | "DOUBLE PRECISION" | "BINARY_FLOAT" | "BINARY_DOUBLE");
    if floating && values.all(|v| float(v).is_some()) {
        return Shape::Float;
    }
    Shape::Text
}

fn boolean(text: &str) -> Option<bool> {
    match text.to_ascii_lowercase().as_str() {
        "true" | "t" | "1" => Some(true),
        "false" | "f" | "0" => Some(false),
        _ => None,
    }
}

fn integer(text: &str) -> Option<i64> {
    text.parse::<i64>().ok().filter(|n| n.unsigned_abs() <= SAFE_INTEGER)
}

fn float(text: &str) -> Option<f64> {
    text.parse::<f64>().ok().filter(|n| n.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(columns: &[(&str, &str)], rows: &[&[Option<&str>]], more: bool) -> Value {
        let columns: Vec<Column> = columns.iter().map(|(n, t)| Column::new(*n, *t)).collect();
        let cells: Vec<Vec<Option<Box<str>>>> = rows.iter().map(|r| r.iter().map(|v| v.map(Box::from)).collect()).collect();
        let mut out = json!({});
        add_rows(&mut out, &columns, cells.iter().map(Vec::as_slice), cells.len(), more, MAX_BYTES);
        out
    }

    #[test]
    fn a_cut_geometry_counts_as_not_shown() {
        let bytes = format!("0x{}", "AB".repeat(2_000));
        let out = told(&[("g", "GEOMETRY")], &[&[Some(bytes.as_str())]], false);
        assert!(out["values_not_shown"].is_string(), "{out}");
    }

    #[test]
    fn the_copy_without_rows_keeps_their_count_and_leaves_other_rows() {
        let typed = told(&[("id", "int4")], &[&[Some("1")], &[Some("2")]], false);
        let answer = json!({ "blocks": [typed], "table": { "columns": ["a"], "rows": [["1"]] } });
        let log = without_rows(&answer, true);
        assert_eq!(log["blocks"][0].get("rows"), None);
        assert_eq!(log["blocks"][0]["row_count"], 2);
        assert_eq!(log["blocks"][0]["rows_given"], "2 rows given to the code");
        assert_eq!(log["table"], answer["table"]);
        assert_eq!(without_rows(&answer, false)["blocks"][0].get("rows_given"), None);
    }

    #[test]
    fn each_column_gives_one_kind_of_value() {
        let out = told(
            &[("id", "int8"), ("big", "int8"), ("total", "numeric"), ("ratio", "float8"), ("paid", "bool"), ("due", "date"), ("n", "NUMBER(10,0)"), ("m", "NUMBER")],
            &[
                &[Some("1"), Some("1"), Some("10.50"), Some("0.5"), Some("true"), Some("2026-01-02"), Some("7"), Some("7")],
                &[Some("2"), Some("9007199254740993"), None, Some("NaN"), Some("false"), None, Some("8"), Some("1.5")],
            ],
            false,
        );
        assert_eq!(out["rows"][0], json!({ "id": 1, "big": "1", "total": "10.50", "ratio": "0.5", "paid": true, "due": "2026-01-02", "n": 7, "m": "7" }));
        assert_eq!(out["rows"][1]["big"], "9007199254740993");
        assert_eq!(out["rows"][1]["total"], Value::Null);
        assert_eq!((out["row_count"].as_u64(), out["rows_truncated"].as_bool()), (Some(2), Some(false)));
    }

    #[test]
    fn a_repeated_column_name_takes_a_number() {
        let out = told(&[("id", "int4"), ("id", "int4"), ("id_2", "int4")], &[&[Some("1"), Some("2"), Some("3")]], false);
        assert_eq!(out["columns"], json!(["id", "id_2", "id_2_2"]));
        assert_eq!(out["rows"][0], json!({ "id": 1, "id_2": 2, "id_2_2": 3 }));
    }

    #[test]
    fn long_values_come_whole_and_hidden_bytes_stay_hidden() {
        let long = "x".repeat(5_000);
        let bytes = format!("0x{}", "AB".repeat(2_000));
        let out = told(&[("t", "text"), ("b", "BLOB")], &[&[Some(long.as_str()), Some(bytes.as_str())]], false);
        assert_eq!(out["rows"][0]["t"], json!(long));
        assert!(out["rows"][0]["b"].as_str().unwrap().contains("the first 512 of 2000 bytes"), "{}", out["rows"][0]["b"]);
        assert!(out["values_not_shown"].is_string());
    }

    #[test]
    fn the_caps_are_said_with_how_to_get_the_rest() {
        let rows: Vec<Vec<Option<&str>>> = (0..MAX_ROWS + 5).map(|_| vec![Some("1")]).collect();
        let refs: Vec<&[Option<&str>]> = rows.iter().map(Vec::as_slice).collect();
        let out = told(&[("n", "int4")], &refs, false);
        assert_eq!(out["rows"].as_array().map(Vec::len), Some(MAX_ROWS));
        assert_eq!((out["row_count"].as_u64(), out["rows_truncated"].as_bool()), (Some(1005), Some(true)));
        assert!(out["rows_note"].as_str().unwrap().contains("OFFSET"));
        let huge = "y".repeat(MAX_BYTES / 2 + 1);
        let out = told(&[("t", "text")], &[&[Some(huge.as_str())], &[Some(huge.as_str())]], true);
        assert_eq!(out["rows"].as_array().map(Vec::len), Some(1));
    }
}
