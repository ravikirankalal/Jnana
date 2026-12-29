//! Writing a result to a file: CSV, JSON and SQL INSERT statements, in the
//! same text Copy produces ([`crate::formats`]) as a file has it (its line
//! ends; an SQL file says its character set),
//! whole or not at all, and which of those writes are under way.
//!
//! Not here: asking where to write and saying how it ended (`tab/results_ui`).

use std::io::Write as _;
use std::path::{Path, PathBuf};

use gpui_kit::{App, Global};

use crate::formats::{FormatOptions, ResultRows, TextFormat};

/// The exports being written now, whichever tab asked (it may be closed).
#[derive(Default)]
struct Exports {
    writing: Vec<(PathBuf, String)>,
    /// How the last ones ended, for the headless tests.
    #[cfg(test)]
    said: Vec<String>,
}

impl Global for Exports {}

/// Each export being written, in words ("Exporting 3 rows to orders.csv").
pub fn running_exports(cx: &App) -> Vec<String> {
    cx.try_global::<Exports>().map(|e| e.writing.iter().map(|(_, what)| what.clone()).collect()).unwrap_or_default()
}

/// Quitting: what is half written goes, and the files asked for stay as they
/// were.
pub fn abandon_exports(cx: &mut App) {
    for (temp, _) in std::mem::take(&mut cx.default_global::<Exports>().writing) {
        let _ = std::fs::remove_file(temp);
    }
}

/// `what` is being written through `temp`.
pub(crate) fn began(temp: PathBuf, what: String, cx: &mut App) {
    cx.default_global::<Exports>().writing.push((temp, what));
}

pub(crate) fn ended(temp: &Path, said: &str, cx: &mut App) {
    let exports = cx.default_global::<Exports>();
    exports.writing.retain(|(t, _)| t != temp);
    #[cfg(test)]
    exports.said.push(said.to_string());
    #[cfg(not(test))]
    let _ = said;
}

#[cfg(test)]
pub(crate) fn said_for_test(cx: &App) -> Vec<String> {
    cx.try_global::<Exports>().map(|e| e.said.clone()).unwrap_or_default()
}

/// An export under way, for the window's headless tests.
#[cfg(any(test, feature = "test-support"))]
pub fn begin_export_for_test(temp: PathBuf, what: &str, cx: &mut App) {
    began(temp, what.to_string(), cx);
}

/// The file an export of `path` is written to first: beside what it replaces
/// (a link's target), under a name that doesn't pass for the export.
pub(crate) fn part_of(path: &Path) -> (PathBuf, PathBuf) {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temp = path.with_file_name(format!(".{name}.{}.part", uuid::Uuid::new_v4().simple()));
    (path, temp)
}

/// Writes `bytes` to `temp` and renames it over `path`: the file is whole or
/// as it was. A device or a pipe is written to directly.
pub(crate) fn write_whole(path: &Path, temp: &Path, bytes: &[u8]) -> Result<(), String> {
    let there = std::fs::metadata(path).ok();
    if there.as_ref().is_some_and(|m| !m.is_file() && !m.is_dir()) {
        return std::fs::write(path, bytes).map_err(|e| jnana_ui::io_words(&e));
    }
    let written = (|| -> std::io::Result<()> {
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).open(temp)?;
        out.write_all(bytes)?;
        if let Some(there) = there.filter(|m| m.is_file()) {
            out.set_permissions(there.permissions())?;
        }
        out.sync_all()?;
        drop(out);
        std::fs::rename(temp, path)
    })();
    written.map_err(|e| match std::fs::remove_file(temp) {
        Err(left) if left.kind() != std::io::ErrorKind::NotFound => format!("{}. A part of it is left at {}", jnana_ui::io_words(&e), temp.display()),
        _ => jnana_ui::io_words(&e),
    })
}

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
        assert_eq!(ExportFormat::SqlInsert.render(&rows), "SET client_encoding = 'UTF8';\nINSERT INTO t (id, note) VALUES\n  (1, NULL);\n");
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
