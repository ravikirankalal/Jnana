//! Writing a result to a file: CSV, JSON and SQL INSERT statements, in the
//! same text Copy produces ([`crate::formats`]) with a file's line ends.

use crate::formats::{FormatOptions, ResultRows, TextFormat};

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

    pub fn text_format(self) -> TextFormat {
        match self {
            ExportFormat::Csv => TextFormat::Csv,
            ExportFormat::Json => TextFormat::Json,
            ExportFormat::SqlInsert => TextFormat::SqlInsert,
        }
    }

    /// The file's contents: RFC 4180 CSV (CRLF, NULL as an empty field), JSON
    /// or INSERTs, each ending in a line break.
    pub fn render(self, rows: &ResultRows) -> String {
        let format = self.text_format();
        rows.render(format, &FormatOptions::file(format))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use jnana_db::{Column, Engine};

    use super::*;

    #[test]
    fn files_end_with_a_line_break() {
        let rows = ResultRows::new(
            vec![Column::new("id", "int4"), Column::new("note", "text")],
            Arc::new(vec![Some("1".into()), None]),
            Arc::new(vec![0]),
        )
        .with_source(Some("t".into()), Engine::Postgres);
        assert_eq!(ExportFormat::Csv.render(&rows), "id,note\r\n1,\r\n");
        assert_eq!(ExportFormat::Json.render(&rows), "[\n  {\"id\": 1, \"note\": null}\n]\n");
        assert_eq!(ExportFormat::SqlInsert.render(&rows), "INSERT INTO t (id, note) VALUES\n  (1, NULL);\n");
    }

    #[test]
    fn a_csv_file_tells_null_from_the_empty_string() {
        let rows = ResultRows::new(
            vec![Column::new("id", "int4"), Column::new("note", "text")],
            Arc::new(vec![Some("1".into()), None, Some("2".into()), Some("".into())]),
            Arc::new(vec![0, 1]),
        );
        // As COPY … CSV: NULL an empty field, '' a quoted empty one.
        assert_eq!(ExportFormat::Csv.render(&rows), "id,note\r\n1,\r\n2,\"\"\r\n");
    }
}
