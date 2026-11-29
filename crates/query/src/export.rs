//! Writing a result to a file: CSV, JSON and SQL INSERT statements. The rows
//! are shared with the grid ([`ExportRows`]), so formatting runs off the UI
//! thread without copying them first.

use std::sync::Arc;

use jnana_db::sql::{quote_ident, quote_literal};
use jnana_db::{Column, Engine, ValueKind};

use crate::logic::csv_field;

/// Rows per multi-row INSERT (PostgreSQL and MySQL).
const INSERT_BATCH: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Csv,
    Json,
    SqlInsert,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 3] = [ExportFormat::Csv, ExportFormat::Json, ExportFormat::SqlInsert];

    /// The menu item, which opens a save dialog.
    pub fn menu_label(self) -> &'static str {
        match self {
            ExportFormat::Csv => "CSV…",
            ExportFormat::Json => "JSON…",
            ExportFormat::SqlInsert => "SQL INSERT statements…",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Csv => "csv",
            ExportFormat::Json => "json",
            ExportFormat::SqlInsert => "sql",
        }
    }
}

/// A result's rows in the grid's order at the time of export.
pub struct ExportRows {
    columns: Vec<Column>,
    cells: Arc<Vec<Option<Box<str>>>>,
    order: Arc<Vec<usize>>,
}

impl ExportRows {
    pub fn new(columns: Vec<Column>, cells: Arc<Vec<Option<Box<str>>>>, order: Arc<Vec<usize>>) -> Self {
        Self { columns, cells, order }
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    fn rows(&self) -> impl Iterator<Item = &[Option<Box<str>>]> {
        let n = self.columns.len();
        self.order.iter().map(move |&r| &self.cells[r * n..r * n + n])
    }

    /// RFC 4180: header line, CRLF line ends, NULL as an empty field.
    pub fn to_csv(&self) -> String {
        let mut out = String::new();
        let header: Vec<_> = self.columns.iter().map(|c| csv_field(Some(&c.name))).collect();
        out.push_str(&header.join(","));
        out.push_str("\r\n");
        for row in self.rows() {
            let fields: Vec<_> = row.iter().map(|c| csv_field(c.as_deref())).collect();
            out.push_str(&fields.join(","));
            out.push_str("\r\n");
        }
        out
    }

    /// An array of objects, one per line. NULL is `null`; values of number
    /// columns are JSON numbers when they are valid ones, else strings.
    pub fn to_json(&self) -> String {
        let keys: Vec<String> = self.columns.iter().map(|c| json_string(&c.name)).collect();
        let mut out = String::from("[");
        for (i, row) in self.rows().enumerate() {
            out.push_str(if i == 0 { "\n  {" } else { ",\n  {" });
            for (c, value) in row.iter().enumerate() {
                if c > 0 {
                    out.push_str(", ");
                }
                out.push_str(&keys[c]);
                out.push_str(": ");
                out.push_str(&json_value(value.as_deref(), self.columns[c].kind));
            }
            out.push('}');
        }
        out.push_str(if self.order.is_empty() { "]\n" } else { "\n]\n" });
        out
    }

    /// INSERT statements into `table` (dotted names are quoted per part).
    /// PostgreSQL and MySQL get multi-row INSERTs of up to 500 rows; Oracle,
    /// which has no multi-row VALUES before 23ai, gets one INSERT per row.
    pub fn to_inserts(&self, table: &str, engine: Engine) -> String {
        let target = table.split('.').map(|p| quote_ident(p, engine)).collect::<Vec<_>>().join(".");
        let columns = self.columns.iter().map(|c| quote_ident(&c.name, engine)).collect::<Vec<_>>().join(", ");
        let head = format!("INSERT INTO {target} ({columns}) VALUES");
        let tuple = |row: &[Option<Box<str>>]| {
            let values: Vec<_> = row
                .iter()
                .zip(&self.columns)
                .map(|(v, col)| sql_value(v.as_deref(), col.kind, engine))
                .collect();
            format!("({})", values.join(", "))
        };
        let mut out = String::new();
        let rows: Vec<_> = self.rows().collect();
        if engine == Engine::Oracle {
            for row in rows {
                out.push_str(&format!("{head} {};\n", tuple(row)));
            }
            return out;
        }
        for batch in rows.chunks(INSERT_BATCH) {
            out.push_str(&head);
            for (i, row) in batch.iter().enumerate() {
                out.push_str(if i == 0 { "\n  " } else { ",\n  " });
                out.push_str(&tuple(row));
            }
            out.push_str(";\n");
        }
        out
    }
}

fn json_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn json_value(value: Option<&str>, kind: ValueKind) -> String {
    match value {
        None => "null".into(),
        Some(v) if kind == ValueKind::Number && is_json_number(v) => v.to_string(),
        Some(v) if kind == ValueKind::Bool => match v.to_ascii_lowercase().as_str() {
            "true" | "t" | "1" => "true".into(),
            "false" | "f" | "0" => "false".into(),
            _ => json_string(v),
        },
        // JSON columns are embedded as values, not as strings holding JSON.
        Some(v) if kind == ValueKind::Json && serde_json::from_str::<serde_json::Value>(v).is_ok() => v.to_string(),
        Some(v) => json_string(v),
    }
}

/// JSON's number grammar: `-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?`.
pub fn is_json_number(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - start
    };
    if b.first() == Some(&b'-') {
        i += 1;
    }
    let int_start = i;
    let n = digits(&mut i);
    if n == 0 || (n > 1 && b[int_start] == b'0') {
        return false;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        if digits(&mut i) == 0 {
            return false;
        }
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return false;
        }
    }
    i == b.len()
}

/// A value as an SQL literal: NULL, a bare number for number columns, else a
/// quoted string the server casts to the column's type.
fn sql_value(value: Option<&str>, kind: ValueKind, engine: Engine) -> String {
    match value {
        None => "NULL".into(),
        Some(v) if kind == ValueKind::Number && is_sql_number(v) => v.to_string(),
        Some(v) => quote_literal(v, engine),
    }
}

fn is_sql_number(s: &str) -> bool {
    let t = s.strip_prefix('-').unwrap_or(s);
    let t = t.strip_prefix('.').map(|r| format!("0.{r}")).unwrap_or_else(|| t.to_string());
    is_json_number(&t) || (t.len() > 1 && t.starts_with('0') && t.bytes().all(|c| c.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> ExportRows {
        let columns = vec![Column::new("id", "int4"), Column::new("Note", "text"), Column::new("total", "numeric")];
        let cells: Vec<Option<Box<str>>> = vec![
            Some("1".into()), Some("it's \"x\"".into()), Some("12.50".into()),
            Some("2".into()), None, Some("NaN".into()),
        ];
        // Shown in reverse order.
        ExportRows::new(columns, Arc::new(cells), Arc::new(vec![1, 0]))
    }

    #[test]
    fn json_types_and_order() {
        assert_eq!(
            rows().to_json(),
            "[\n  {\"id\": 2, \"Note\": null, \"total\": \"NaN\"},\n  {\"id\": 1, \"Note\": \"it's \\\"x\\\"\", \"total\": 12.50}\n]\n"
        );
        let empty = ExportRows::new(vec![Column::new("a", "int4")], Arc::new(vec![]), Arc::new(vec![]));
        assert_eq!(empty.to_json(), "[]\n");
    }

    #[test]
    fn json_bools_and_documents() {
        assert_eq!(json_value(Some("t"), ValueKind::Bool), "true");
        assert_eq!(json_value(Some("false"), ValueKind::Bool), "false");
        assert_eq!(json_value(Some("{\"a\": 1}"), ValueKind::Json), "{\"a\": 1}");
        assert_eq!(json_value(Some("{bad"), ValueKind::Json), "\"{bad\"");
    }

    #[test]
    fn json_numbers() {
        for ok in ["0", "-1", "12.5", "1e10", "-0.5E-3"] {
            assert!(is_json_number(ok), "{ok}");
        }
        for bad in ["", "007", ".5", "1.", "NaN", "Infinity", "1e", "--1", "1,000"] {
            assert!(!is_json_number(bad), "{bad}");
        }
    }

    #[test]
    fn inserts_per_engine() {
        assert_eq!(
            rows().to_inserts("shop.orders", Engine::Postgres),
            "INSERT INTO shop.orders (id, \"Note\", total) VALUES\n  (2, NULL, 'NaN'),\n  (1, 'it''s \"x\"', 12.50);\n"
        );
        assert_eq!(
            rows().to_inserts("orders", Engine::MySql),
            "INSERT INTO `orders` (`id`, `Note`, `total`) VALUES\n  (2, NULL, 'NaN'),\n  (1, 'it''s \"x\"', 12.50);\n"
        );
        assert_eq!(
            rows().to_inserts("ORDERS", Engine::Oracle),
            "INSERT INTO ORDERS (\"id\", \"Note\", \"total\") VALUES (2, NULL, 'NaN');\n\
             INSERT INTO ORDERS (\"id\", \"Note\", \"total\") VALUES (1, 'it''s \"x\"', 12.50);\n"
        );
    }

    #[test]
    fn inserts_are_batched() {
        let n = 1001;
        let cells: Vec<Option<Box<str>>> = (0..n).map(|i| Some(i.to_string().into())).collect();
        let rows = ExportRows::new(vec![Column::new("a", "int4")], Arc::new(cells), Arc::new((0..n).collect()));
        let sql = rows.to_inserts("t", Engine::Postgres);
        assert_eq!(sql.matches("INSERT INTO").count(), 3);
        assert_eq!(sql.matches(";\n").count(), 3);
    }
}
