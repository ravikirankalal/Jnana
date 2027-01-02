//! A result's rows as text: every format Copy, the Raw view and Export write.
//!
//! One pure module, no UI: [`ResultRows`] holds the rows (shared with the grid,
//! in the grid's order), [`TextFormat`] names the format and [`FormatOptions`]
//! the choices Copy offers (column names, how NULL is written) plus the line
//! ends a file wants. Export, Copy and Raw all call [`ResultRows::render`], so
//! what Raw shows is exactly what Copy puts on the clipboard.
//!
//! JSON: a JSON column's value is that value itself (so its `null` is `null`,
//! as SQL NULL is). A number is bare with every digit it has, however large or
//! precise (JSON's grammar sets no limit; a reader that takes it as a double
//! may), so a column holds one kind of value. `NaN` and `Infinity`, which JSON
//! can't write, are strings.

use std::sync::Arc;

use jnana_db::sql::{insert_list, insert_literal, insert_statement, is_negative_zero, no_literal, quote_ident};
use jnana_db::{Column, Engine, LiteralStyle, ValueKind};

use crate::logic::{csv_field, tsv_field};

/// Rows per multi-row INSERT (PostgreSQL and MySQL).
const INSERT_BATCH: usize = 500;

/// The most text of one multi-row INSERT in a MySQL or MariaDB file; a row
/// longer than that stands alone.
const INSERT_TEXT: usize = 1 << 20;

/// The table an INSERT targets when the result's source table is unknown.
const FALLBACK_TABLE: &str = "exported_rows";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextFormat {
    Tsv,
    Csv,
    Json,
    Markdown,
    SqlInsert,
    /// psql-style aligned columns, as the Raw view shows by default.
    TextTable,
}

impl TextFormat {
    /// The order of the Copy menu's "Copy as" list.
    pub const COPY_ORDER: [TextFormat; 6] = [
        TextFormat::Tsv,
        TextFormat::Csv,
        TextFormat::Json,
        TextFormat::Markdown,
        TextFormat::SqlInsert,
        TextFormat::TextTable,
    ];

    /// The order of the Raw view's Format menu.
    pub const RAW_ORDER: [TextFormat; 6] = [
        TextFormat::TextTable,
        TextFormat::Csv,
        TextFormat::Tsv,
        TextFormat::Json,
        TextFormat::Markdown,
        TextFormat::SqlInsert,
    ];

    /// The format's name in menus.
    pub fn label(self) -> &'static str {
        match self {
            TextFormat::Tsv => "Tab-separated",
            TextFormat::Csv => "CSV",
            TextFormat::Json => "JSON",
            TextFormat::Markdown => "Markdown table",
            TextFormat::SqlInsert => "SQL INSERT",
            TextFormat::TextTable => "Text table",
        }
    }

    /// The short name in "Copied 12 rows as TSV".
    pub fn short_label(self) -> &'static str {
        match self {
            TextFormat::Tsv => "TSV",
            TextFormat::Csv => "CSV",
            TextFormat::Json => "JSON",
            TextFormat::Markdown => "Markdown",
            TextFormat::SqlInsert => "SQL INSERT",
            TextFormat::TextTable => "text table",
        }
    }

    /// The muted note after the format in the Copy menu.
    pub fn copy_hint(self) -> Option<&'static str> {
        match self {
            TextFormat::Tsv => Some("pastes into spreadsheets"),
            TextFormat::TextTable => Some("as shown in Raw"),
            _ => None,
        }
    }
}

/// How rows are written. The defaults are Copy's: column names on, NULL
/// written as `NULL`, `\n` line ends and no line break after the last row.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FormatOptions {
    /// A header line (CSV, TSV, text table), keys (JSON, as objects rather
    /// than arrays) or a column list (INSERT). Markdown always has its header.
    pub header: bool,
    /// NULL as an empty field instead of `NULL` (CSV, TSV, Markdown, text
    /// table). JSON always writes `null` and SQL `NULL`.
    pub null_as_empty: bool,
    /// CRLF line ends, as RFC 4180 asks of a CSV file.
    pub crlf: bool,
    /// A line break after the last line, as files end.
    pub final_newline: bool,
    /// A file another client runs later: its INSERTs say the character set
    /// they are written in, and MySQL's stay under a packet's size.
    pub script_file: bool,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self { header: true, null_as_empty: false, crlf: false, final_newline: false, script_file: false }
    }
}

impl FormatOptions {
    /// A file: CRLF for CSV, a final line break, NULL as an empty CSV field.
    pub fn file(format: TextFormat) -> Self {
        Self { header: true, null_as_empty: true, crlf: format == TextFormat::Csv, final_newline: true, script_file: true }
    }
}

/// Whether a cell of `column` holds a stand-in instead of its value
/// ([`jnana_db::is_stand_in`]), or bytes cut short (`0x4142…`) as an agent is
/// told them.
pub(crate) fn unshown(column: &Column, value: Option<&str>) -> bool {
    let Some(v) = value else { return false };
    jnana_db::is_stand_in(v) || (column.kind == ValueKind::Binary && v.ends_with('…'))
}

/// What an agent is told when `n` of the values it was given are stand-ins.
pub fn not_shown_note(n: usize) -> String {
    let (values, are) = if n == 1 { ("value", "is") } else { ("values", "are") };
    format!("{n} {values} could not be shown. Text such as <undecodable …> or <not shown: …>, or bytes ending in …, {are} a marker and not the value.")
}

/// A result's rows in the grid's order, shared with the grid rather than
/// copied, so formatting can run off the UI thread.
#[derive(Clone)]
pub struct ResultRows {
    columns: Vec<Column>,
    cells: Arc<Vec<Option<Box<str>>>>,
    /// The rows written, as data rows, in order.
    order: Arc<Vec<usize>>,
    /// The table an INSERT targets, as written in the SQL.
    table: Option<String>,
    /// `None`: no engine known, standard SQL quoting.
    engine: Option<Engine>,
    /// How the session the rows came from reads a literal.
    style: LiteralStyle,
}

impl ResultRows {
    pub fn new(columns: Vec<Column>, cells: Arc<Vec<Option<Box<str>>>>, order: Arc<Vec<usize>>) -> Self {
        Self { columns, cells, order, table: None, engine: None, style: LiteralStyle::default() }
    }

    /// INSERTs' strings as the session of `style` reads them.
    pub fn written_in(mut self, style: LiteralStyle) -> Self {
        self.style = style;
        self
    }

    /// The source table INSERTs target and the engine whose quoting they use.
    pub fn with_source(mut self, table: Option<String>, engine: Engine) -> Self {
        self.table = table;
        self.engine = Some(engine);
        self
    }

    /// Only the rows at these positions of the current order, in that order;
    /// positions past the end are skipped.
    pub fn only(mut self, positions: &[usize]) -> Self {
        let rows: Vec<usize> = positions.iter().filter_map(|p| self.order.get(*p).copied()).collect();
        self.order = Arc::new(rows);
        self
    }

    /// Without the data rows `rows` (the ones a delete struck).
    pub fn without(mut self, rows: &std::collections::BTreeSet<usize>) -> Self {
        if !rows.is_empty() {
            let kept: Vec<usize> = self.order.iter().copied().filter(|r| !rows.contains(r)).collect();
            self.order = Arc::new(kept);
        }
        self
    }

    /// These rows with each long binary value cut as an agent is told it
    /// ([`crate::cut_for_agent`]).
    pub fn for_an_agent(mut self) -> Self {
        let cells: Vec<Option<Box<str>>> = self
            .rows()
            .flat_map(|row| row.iter().zip(&self.columns))
            .map(|(v, c)| v.as_deref().map(|v| crate::cut_for_agent(&c.type_name, v.to_string()).into()))
            .collect();
        self.order = Arc::new((0..self.order.len()).collect());
        self.cells = Arc::new(cells);
        self
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The rows written, in order, each a cell per column.
    pub fn rows(&self) -> impl Iterator<Item = &[Option<Box<str>>]> {
        let n = self.columns.len();
        self.order.iter().map(move |&r| &self.cells[r * n..r * n + n])
    }

    /// How many of a row's values could not be shown.
    fn unshown_in(&self, row: &[Option<Box<str>>]) -> usize {
        row.iter().zip(&self.columns).filter(|(v, c)| unshown(c, v.as_deref())).count()
    }

    /// How many of these rows' values could not be shown.
    pub fn unshown(&self) -> usize {
        self.rows().map(|row| self.unshown_in(row)).sum()
    }

    /// Whether a value of the row fits no statement ([`no_literal`]).
    fn unwritable_in(&self, row: &[Option<Box<str>>]) -> bool {
        let Some(engine) = self.engine else { return false };
        row.iter().zip(&self.columns).any(|(v, c)| v.as_ref().is_some_and(|v| no_literal(engine, &c.type_name, v)))
    }

    /// The rows an INSERT leaves out: it would write a marker as the value,
    /// or can't be written at all.
    fn left_out(&self) -> usize {
        self.rows().filter(|row| self.unshown_in(row) > 0 || self.unwritable_in(row)).count()
    }

    /// How many rows `format` writes.
    pub fn written(&self, format: TextFormat) -> usize {
        match format {
            TextFormat::SqlInsert => self.len() - self.left_out(),
            _ => self.len(),
        }
    }

    /// The `null`s a JSON column holds as values: the JSON format writes them
    /// as it writes SQL NULL.
    fn json_nulls(&self) -> usize {
        self.rows()
            .flat_map(|row| row.iter().zip(&self.columns))
            .filter(|(v, c)| c.kind == ValueKind::Json && v.as_deref().is_some_and(|v| v.trim() == "null"))
            .count()
    }

    /// Whether a value written is a MySQL `FLOAT`, which the server shows
    /// rounded to six digits: what is written is what was shown.
    fn rounded(&self) -> bool {
        let float = |c: &Column| self.engine.is_some_and(|e| jnana_db::rounded_by_server(e, &c.type_name));
        self.columns.iter().any(float)
            && self.rows().any(|row| row.iter().zip(&self.columns).any(|(v, c)| v.is_some() && float(c)))
    }

    /// What to say after writing these rows as `format`: values that could
    /// not be shown, values written rounded, and what the format can't tell
    /// apart.
    pub fn not_shown(&self, format: TextFormat) -> Option<String> {
        let mut told = Vec::new();
        let n = self.unshown();
        let left = if format == TextFormat::SqlInsert { self.left_out() } else { 0 };
        if left > 0 {
            told.push(format!("{left} row{} left out", if left == 1 { "" } else { "s" }));
        }
        if n > 0 {
            told.push(format!("{n} value{} not shown", if n == 1 { "" } else { "s" }));
        }
        if self.rounded() {
            told.push(jnana_db::FLOAT_ROUNDED.to_string());
        }
        let nulls = if format == TextFormat::Json { self.json_nulls() } else { 0 };
        if nulls > 0 {
            told.push(format!("{nulls} JSON null{} written as null, like NULL", if nulls == 1 { "" } else { "s" }));
        }
        (!told.is_empty()).then(|| told.join(", "))
    }

    /// The rows as `format`.
    pub fn render(&self, format: TextFormat, options: &FormatOptions) -> String {
        let lines = match format {
            TextFormat::Tsv => self.delimited(options, '\t', tsv_field),
            // CSV always writes NULL as an empty field ('' is ""), copied or
            // saved (project owner, 5 Dec); the other formats keep the option.
            TextFormat::Csv => self.delimited(&FormatOptions { null_as_empty: true, ..options.clone() }, ',', csv_field),
            TextFormat::Json => self.json(options),
            TextFormat::Markdown => self.markdown(options),
            TextFormat::SqlInsert => self.inserts(options),
            TextFormat::TextTable => self.text_table(options),
        };
        let end = if options.crlf { "\r\n" } else { "\n" };
        let mut out = lines.join(end);
        if options.final_newline && !lines.is_empty() {
            out.push_str(end);
        }
        out
    }

    /// A cell as these text formats write it: a stand-in in its words.
    fn null<'a>(&self, value: Option<&'a str>, options: &FormatOptions) -> Option<&'a str> {
        match value {
            None if !options.null_as_empty => Some("NULL"),
            v => v.map(jnana_db::stand_in_words),
        }
    }

    fn delimited(&self, options: &FormatOptions, sep: char, field: fn(Option<&str>) -> String) -> Vec<String> {
        let mut lines = Vec::with_capacity(self.len() + 1);
        let sep = sep.to_string();
        if options.header {
            lines.push(self.columns.iter().map(|c| field(Some(&c.name))).collect::<Vec<_>>().join(&sep));
        }
        for row in self.rows() {
            lines.push(row.iter().map(|v| field(self.null(v.as_deref(), options))).collect::<Vec<_>>().join(&sep));
        }
        lines
    }

    /// An array with one object per row (one array per row without column
    /// names), one row per line. NULL is `null`; values of number columns are
    /// JSON numbers when they are valid ones, else strings.
    fn json(&self, options: &FormatOptions) -> Vec<String> {
        if self.is_empty() {
            return vec!["[]".into()];
        }
        let keys: Vec<String> = self.columns.iter().map(|c| json_string(&c.name)).collect();
        let mut lines = Vec::with_capacity(self.len() + 2);
        lines.push("[".to_string());
        let count = self.len();
        for (i, row) in self.rows().enumerate() {
            let values = row.iter().enumerate().map(|(c, value)| {
                let value = json_value(value.as_deref().map(jnana_db::stand_in_words), self.columns[c].kind);
                if options.header { format!("{}: {value}", keys[c]) } else { value }
            });
            let body = values.collect::<Vec<_>>().join(", ");
            let comma = if i + 1 < count { "," } else { "" };
            lines.push(if options.header { format!("  {{{body}}}{comma}") } else { format!("  [{body}]{comma}") });
        }
        lines.push("]".to_string());
        lines
    }

    /// A GitHub-flavoured table: numbers right-aligned, `|` escaped, line
    /// breaks as `<br>`.
    fn markdown(&self, options: &FormatOptions) -> Vec<String> {
        let mut lines = Vec::with_capacity(self.len() + 2);
        let cell = |v: &str| v.replace('|', "\\|").replace("\r\n", "<br>").replace(['\n', '\r'], "<br>");
        lines.push(format!("| {} |", self.columns.iter().map(|c| cell(&c.name)).collect::<Vec<_>>().join(" | ")));
        let rule: Vec<&str> = self.columns.iter().map(|c| if c.kind.right_aligned() { " ---: " } else { " --- " }).collect();
        lines.push(format!("|{}|", rule.join("|")));
        for row in self.rows() {
            let cells: Vec<String> = row.iter().map(|v| cell(self.null(v.as_deref(), options).unwrap_or(""))).collect();
            lines.push(format!("| {} |", cells.join(" | ")));
        }
        lines
    }

    /// INSERT statements into the source table (dotted names are quoted per
    /// part). PostgreSQL and MySQL get multi-row INSERTs of up to 500 rows;
    /// Oracle, which has no multi-row VALUES before 23ai, one INSERT per row.
    fn inserts(&self, options: &FormatOptions) -> Vec<String> {
        let engine = self.engine;
        // The placeholder name as the engine stores an unquoted one, so it is
        // written unquoted (Oracle's EXPORTED_ROWS, not "exported_rows").
        let fallback = crate::logic::fold_unquoted(FALLBACK_TABLE, engine);
        let table = self.table.as_deref().unwrap_or(&fallback);
        let quote = |s: &str| match engine {
            Some(engine) => quote_ident(s, engine),
            None => jnana_db::sql::quote_ident_standard(s),
        };
        let target = table.split('.').map(quote).collect::<Vec<_>>().join(".");
        let head = if options.header {
            let columns = insert_list(engine, &self.columns.iter().map(|c| quote(&c.name)).collect::<Vec<_>>());
            format!("INSERT INTO {target} ({columns}) VALUES")
        } else {
            format!("INSERT INTO {target} VALUES")
        };
        let tuple = |row: &[Option<Box<str>>]| {
            let values: Vec<_> = row
                .iter()
                .zip(&self.columns)
                // With an engine, the database layer's own literal for every
                // type: a BIT, a geometry, a date are not their text.
                .map(|(v, col)| match engine {
                    Some(engine) => insert_literal(engine, &col.type_name, v.as_deref(), self.style),
                    None => sql_value(v.as_deref(), col.kind),
                })
                .collect();
            format!("({})", insert_list(engine, &values))
        };
        // A row holding a marker gets no INSERT: it would write the marker.
        let rows: Vec<_> = self.rows().filter(|row| self.unshown_in(row) == 0 && !self.unwritable_in(row)).collect();
        let mut lines = Vec::with_capacity(rows.len() + rows.len() / INSERT_BATCH + 3);
        // The file is UTF-8: a client set to another set would read its bytes
        // as other letters, without a word. A file with no INSERT needs none.
        match engine.filter(|_| options.script_file && !rows.is_empty()) {
            Some(Engine::MySql) => lines.push("SET NAMES utf8mb4;".to_string()),
            Some(Engine::Postgres) => lines.push("SET client_encoding = 'UTF8';".to_string()),
            _ => {}
        }
        let left = self.left_out();
        if left > 0 {
            let (n, were, they) = if left == 1 { ("1 row".to_string(), "was", "it") } else { (format!("{left} rows"), "were", "them") };
            lines.push(format!("-- {n} {were} left out: a value in {they} could not be shown, or is too long for a statement (an Oracle BLOB or RAW over 2,000 bytes, a LONG over 4,000), so nothing here writes {they}."));
        }
        if engine.is_some_and(|e| !e.capabilities().multi_row_insert) {
            lines.extend(rows.into_iter().map(|row| insert_statement(engine, &head, &tuple(row))));
            return lines;
        }
        // MySQL and MariaDB refuse a statement over `max_allowed_packet`.
        let most = if options.script_file && engine == Some(Engine::MySql) { INSERT_TEXT } else { usize::MAX };
        let statement = |lines: &mut Vec<String>, batch: &mut Vec<String>| {
            if batch.is_empty() {
                return;
            }
            lines.push(head.clone());
            let last = batch.len() - 1;
            lines.extend(batch.drain(..).enumerate().map(|(i, row)| format!("  {row}{}", if i == last { ";" } else { "," })));
        };
        let (mut batch, mut size) = (Vec::new(), head.len());
        for row in rows {
            let row = tuple(row);
            // The row's line: its indent, comma and line end.
            let line = row.len() + 4;
            if batch.len() == INSERT_BATCH || size.saturating_add(line) > most {
                statement(&mut lines, &mut batch);
                size = head.len();
            }
            size = size.saturating_add(line);
            batch.push(row);
        }
        statement(&mut lines, &mut batch);
        lines
    }

    /// psql's aligned format: ` id | name`, a `---+---` rule, numbers
    /// right-aligned, then `(N rows)`. Line breaks and tabs in a value are
    /// written as `\n` and `\t` so every row stays on one line.
    fn text_table(&self, options: &FormatOptions) -> Vec<String> {
        let cell = |v: Option<&str>| -> String {
            let v = self.null(v, options).unwrap_or("");
            if v.contains(['\n', '\r', '\t']) {
                v.replace("\r\n", "\\n").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t")
            } else {
                v.to_string()
            }
        };
        let header: Vec<String> = self.columns.iter().map(|c| c.name.clone()).collect();
        let body: Vec<Vec<String>> = self.rows().map(|row| row.iter().map(|v| cell(v.as_deref())).collect()).collect();
        let mut widths: Vec<usize> =
            if options.header { header.iter().map(|h| display_width(h)).collect() } else { vec![0; header.len()] };
        for row in &body {
            for (w, v) in widths.iter_mut().zip(row) {
                *w = (*w).max(display_width(v));
            }
        }
        let right: Vec<bool> = self.columns.iter().map(|c| c.kind.right_aligned()).collect();
        let line = |cells: &[String]| {
            let padded: Vec<String> = cells
                .iter()
                .enumerate()
                .map(|(j, v)| {
                    let pad = " ".repeat(widths[j].saturating_sub(display_width(v)));
                    if right[j] { format!("{pad}{v}") } else { format!("{v}{pad}") }
                })
                .collect();
            format!(" {}", padded.join(" | "))
        };
        let mut lines = Vec::with_capacity(body.len() + 3);
        if options.header {
            lines.push(line(&header));
            lines.push(format!("-{}-", widths.iter().map(|w| "-".repeat(*w)).collect::<Vec<_>>().join("-+-")));
        }
        for row in &body {
            lines.push(line(row));
        }
        let n = body.len();
        lines.push(format!("({n} row{})", if n == 1 { "" } else { "s" }));
        lines
    }
}

/// Terminal columns a string takes: East Asian wide and fullwidth characters
/// take two, combining marks none.
fn display_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

fn char_width(c: char) -> usize {
    let u = c as u32;
    match u {
        // Combining marks and zero-width characters.
        0x0300..=0x036F | 0x200B..=0x200F | 0xFE00..=0xFE0F | 0x20D0..=0x20FF => 0,
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1F64F
        | 0x1F900..=0x1F9FF
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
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

/// A value as standard SQL, for rows with no engine: NULL, a bare number for
/// number columns, `X'…'` for bytes, else a quoted string. With an engine the
/// database layer writes it ([`literal_in`]).
fn sql_value(value: Option<&str>, kind: ValueKind) -> String {
    match value {
        None => "NULL".into(),
        Some(v) if kind == ValueKind::Number && is_sql_number(v) && !is_negative_zero(v) => v.to_string(),
        Some(v) => match v.strip_prefix("0x").filter(|h| kind == ValueKind::Binary && h.bytes().all(|b| b.is_ascii_hexdigit())) {
            Some(hex) => format!("X'{hex}'"),
            None => jnana_db::sql::quote_literal_standard(v),
        },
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

    /// id, Note, total; shown in reverse order.
    fn rows() -> ResultRows {
        let columns = vec![Column::new("id", "int4"), Column::new("Note", "text"), Column::new("total", "numeric")];
        let cells: Vec<Option<Box<str>>> = vec![
            Some("1".into()), Some("it's \"x\"".into()), Some("12.50".into()),
            Some("2".into()), None, Some("NaN".into()),
        ];
        ResultRows::new(columns, Arc::new(cells), Arc::new(vec![1, 0]))
    }

    fn opts() -> FormatOptions {
        FormatOptions::default()
    }

    /// The mockup's orders sample.
    fn orders() -> ResultRows {
        let columns = vec![
            Column::new("id", "int4"),
            Column::new("customer_id", "int4"),
            Column::new("status", "text"),
            Column::new("total", "numeric"),
            Column::new("placed_at", "timestamptz"),
        ];
        let data = [
            ["1", "7920", "paid", "1068.81", "2026-11-30 19:21:56+00"],
            ["12", "45029", "shipped", "", "2026-11-30 19:21:45+00"],
        ];
        let cells = data
            .iter()
            .flat_map(|r| r.iter().map(|v| if v.is_empty() { None } else { Some(Box::from(*v)) }))
            .collect();
        ResultRows::new(columns, Arc::new(cells), Arc::new(vec![0, 1])).with_source(Some("public.orders".into()), Engine::Postgres)
    }

    #[test]
    fn text_table_is_psql_aligned() {
        assert_eq!(
            orders().render(TextFormat::TextTable, &opts()),
            " id | customer_id | status  |   total | placed_at             \n\
             ----+-------------+---------+---------+------------------------\n\
             \x20 1 |        7920 | paid    | 1068.81 | 2026-11-30 19:21:56+00\n\
             \x2012 |       45029 | shipped |    NULL | 2026-11-30 19:21:45+00\n\
             (2 rows)"
        );
        let one = orders().only(&[0]);
        assert!(one.render(TextFormat::TextTable, &opts()).ends_with("\n(1 row)"));
        let bare = orders().render(TextFormat::TextTable, &FormatOptions { header: false, null_as_empty: true, ..opts() });
        assert_eq!(bare.lines().nth(1), Some(" 12 | 45029 | shipped |         | 2026-11-30 19:21:45+00"));
    }

    #[test]
    fn text_table_keeps_rows_on_one_line_and_counts_wide_characters() {
        let columns = vec![Column::new("名前", "text"), Column::new("n", "int4")];
        let cells = vec![Some("東京".into()), Some("1".into()), Some("a\tb\nc".into()), Some("22".into())];
        let rows = ResultRows::new(columns, Arc::new(cells), Arc::new(vec![0, 1]));
        assert_eq!(
            rows.render(TextFormat::TextTable, &opts()),
            " 名前    |  n\n---------+----\n 東京    |  1\n a\\tb\\nc | 22\n(2 rows)"
        );
    }

    #[test]
    fn tsv_quotes_tabs_and_line_breaks() {
        let columns = vec![Column::new("a", "text"), Column::new("b", "text")];
        let cells = vec![Some("tab\there".into()), None, Some("two\nlines".into()), Some("ünï".into())];
        let rows = ResultRows::new(columns, Arc::new(cells), Arc::new(vec![0, 1]));
        assert_eq!(rows.render(TextFormat::Tsv, &opts()), "a\tb\n\"tab\there\"\tNULL\n\"two\nlines\"\tünï");
        let empty_null = FormatOptions { null_as_empty: true, header: false, ..opts() };
        assert_eq!(rows.render(TextFormat::Tsv, &empty_null), "\"tab\there\"\t\n\"two\nlines\"\tünï");
    }

    #[test]
    fn csv_follows_rfc_4180() {
        // Copied too, NULL is an empty field (never the text NULL).
        assert_eq!(rows().render(TextFormat::Csv, &opts()), "id,Note,total\n2,,NaN\n1,\"it's \"\"x\"\"\",12.50");
        assert_eq!(
            rows().render(TextFormat::Csv, &FormatOptions::file(TextFormat::Csv)),
            "id,Note,total\r\n2,,NaN\r\n1,\"it's \"\"x\"\"\",12.50\r\n"
        );
        let columns = vec![Column::new("a,b", "text")];
        let rows = ResultRows::new(columns, Arc::new(vec![Some("x\ny".into())]), Arc::new(vec![0]));
        assert_eq!(rows.render(TextFormat::Csv, &opts()), "\"a,b\"\n\"x\ny\"");
    }

    #[test]
    fn json_types_and_order() {
        assert_eq!(
            rows().render(TextFormat::Json, &opts()),
            "[\n  {\"id\": 2, \"Note\": null, \"total\": \"NaN\"},\n  {\"id\": 1, \"Note\": \"it's \\\"x\\\"\", \"total\": 12.50}\n]"
        );
        assert_eq!(
            rows().render(TextFormat::Json, &FormatOptions { header: false, ..opts() }),
            "[\n  [2, null, \"NaN\"],\n  [1, \"it's \\\"x\\\"\", 12.50]\n]"
        );
        let empty = ResultRows::new(vec![Column::new("a", "int4")], Arc::new(vec![]), Arc::new(vec![]));
        assert_eq!(empty.render(TextFormat::Json, &FormatOptions::file(TextFormat::Json)), "[]\n");
        // NULL stays null whatever the NULL option says.
        assert!(rows().render(TextFormat::Json, &FormatOptions { null_as_empty: true, ..opts() }).contains("\"Note\": null"));
    }

    #[test]
    fn json_unicode_is_kept() {
        let rows = ResultRows::new(vec![Column::new("ключ", "text")], Arc::new(vec![Some("日本 \u{1F600}".into())]), Arc::new(vec![0]));
        assert_eq!(rows.render(TextFormat::Json, &opts()), "[\n  {\"ключ\": \"日本 \u{1F600}\"}\n]");
    }

    #[test]
    fn json_bools_and_documents() {
        assert_eq!(json_value(Some("t"), ValueKind::Bool), "true");
        assert_eq!(json_value(Some("false"), ValueKind::Bool), "false");
        assert_eq!(json_value(Some("{\"a\": 1}"), ValueKind::Json), "{\"a\": 1}");
        assert_eq!(json_value(Some("{bad"), ValueKind::Json), "\"{bad\"");
    }

    /// A number is written with all its digits, also one no double holds, and
    /// a minus zero keeps its sign in SQL.
    #[test]
    fn numbers_are_written_with_all_their_digits() {
        let columns = vec![Column::new("n", "numeric")];
        let values = ["12.50", "9223372036854775807", "1e400", "-0"];
        let cells = values.iter().map(|v| Some((*v).into())).collect();
        let rows = ResultRows::new(columns, Arc::new(cells), Arc::new(vec![0, 1, 2, 3]));
        let json = rows.render(TextFormat::Json, &opts());
        for want in ["\"n\": 12.50}", "\"n\": 9223372036854775807}", "\"n\": 1e400}", "\"n\": -0}"] {
            assert!(json.contains(want), "{want} in {json}");
        }
        assert!(rows.render(TextFormat::SqlInsert, &opts()).contains("('-0')"));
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
    fn markdown_escapes_pipes_and_aligns_numbers() {
        let columns = vec![Column::new("id", "int4"), Column::new("a|b", "text")];
        let cells = vec![Some("1".into()), Some("x|y\nz".into()), Some("2".into()), None];
        let rows = ResultRows::new(columns, Arc::new(cells), Arc::new(vec![0, 1]));
        assert_eq!(
            rows.render(TextFormat::Markdown, &opts()),
            "| id | a\\|b |\n| ---: | --- |\n| 1 | x\\|y<br>z |\n| 2 | NULL |"
        );
        assert!(rows.render(TextFormat::Markdown, &FormatOptions { null_as_empty: true, ..opts() }).ends_with("| 2 |  |"));
    }

    #[test]
    fn inserts_per_engine() {
        let file = FormatOptions::file(TextFormat::SqlInsert);
        let with = |table: &str, engine| rows().with_source(Some(table.into()), engine).render(TextFormat::SqlInsert, &file);
        assert_eq!(
            with("shop.orders", Engine::Postgres),
            "SET client_encoding = 'UTF8';\nINSERT INTO shop.orders (id, \"Note\", total) VALUES\n  (2, NULL, 'NaN'),\n  (1, 'it''s \"x\"', 12.50);\n"
        );
        assert_eq!(
            with("orders", Engine::MySql),
            "SET NAMES utf8mb4;\nINSERT INTO `orders` (`id`, `Note`, `total`) VALUES\n  (2, NULL, 'NaN'),\n  (1, 'it''s \"x\"', 12.50);\n"
        );
        // A file of no rows holds nothing.
        let none = rows().only(&[]).with_source(Some("t".into()), Engine::Postgres);
        assert_eq!(none.render(TextFormat::SqlInsert, &file), "");
        assert_eq!(
            with("ORDERS", Engine::Oracle),
            "INSERT INTO ORDERS (\"id\", \"Note\", \"total\") VALUES (2, NULL, 'NaN');\n\
             INSERT INTO ORDERS (\"id\", \"Note\", \"total\") VALUES (1, 'it''s \"x\"', 12.50);\n"
        );
        // Without column names; unknown table.
        assert_eq!(
            rows().render(TextFormat::SqlInsert, &FormatOptions { header: false, ..opts() }),
            "INSERT INTO exported_rows VALUES\n  (2, NULL, 'NaN'),\n  (1, 'it''s \"x\"', 12.50);"
        );
        assert_eq!(
            orders().only(&[1]).render(TextFormat::SqlInsert, &opts()),
            "INSERT INTO public.orders (id, customer_id, status, total, placed_at) VALUES\n  (12, 45029, 'shipped', NULL, '2026-11-30 19:21:45+00');"
        );
    }

    #[test]
    fn copied_csv_tells_null_from_the_empty_string_and_tsv_keeps_its_option() {
        let columns = vec![Column::new("a", "text")];
        let rows = ResultRows::new(columns, Arc::new(vec![None, Some("".into())]), Arc::new(vec![0, 1]));
        assert_eq!(rows.render(TextFormat::Csv, &FormatOptions { header: false, ..opts() }), "\n\"\"");
        assert_eq!(rows.render(TextFormat::Tsv, &FormatOptions { header: false, ..opts() }), "NULL\n");
    }

    #[test]
    fn binary_values_insert_their_bytes_per_engine() {
        let one = |value: &str, engine| {
            ResultRows::new(vec![Column::new("data", if engine == Engine::Oracle { "RAW" } else { "bytea" })], Arc::new(vec![Some(value.into())]), Arc::new(vec![0]))
                .with_source(Some("blobs".into()), engine)
                .render(TextFormat::SqlInsert, &FormatOptions { header: false, ..opts() })
        };
        assert_eq!(one("\\xdeadbeef", Engine::Postgres), "INSERT INTO blobs VALUES\n  (E'\\\\xDEADBEEF'::bytea);");
        let mysql = ResultRows::new(vec![Column::new("data", "BLOB")], Arc::new(vec![Some("0xDEADBEEF".into())]), Arc::new(vec![0]))
            .with_source(Some("blobs".into()), Engine::MySql)
            .render(TextFormat::SqlInsert, &FormatOptions { header: false, ..opts() });
        assert_eq!(mysql, "INSERT INTO `blobs` VALUES\n  (X'DEADBEEF');");
        assert_eq!(one("DEADBEEF", Engine::Oracle), "INSERT INTO \"blobs\" VALUES (HEXTORAW('DEADBEEF'));");
        // Not hex: written as text rather than guessed at.
        assert_eq!(one("not hex", Engine::Postgres), "INSERT INTO blobs VALUES\n  ('not hex');");
    }

    /// MySQL's BIT, BOOLEAN and geometry are shown as text that would load as
    /// something else: each is written as the value it is.
    #[test]
    fn mysql_inserts_write_what_a_value_is_not_its_text() {
        let columns = vec![Column::new("b", "BIT"), Column::new("t", "BOOLEAN"), Column::new("g", "GEOMETRY")];
        let cells = vec![Some("5".into()), Some("true".into()), Some("0x0000000001".into())];
        let rows = ResultRows::new(columns, Arc::new(cells), Arc::new(vec![0])).with_source(Some("t".into()), Engine::MySql);
        assert_eq!(rows.render(TextFormat::SqlInsert, &FormatOptions { header: false, ..opts() }), "INSERT INTO `t` VALUES\n  (5, 1, X'0000000001');");
    }

    /// A BLOB too long for one Oracle literal gets no INSERT, and it is said.
    #[test]
    fn oracle_leaves_out_a_row_whose_blob_no_statement_can_hold() {
        let columns = vec![Column::new("ID", "NUMBER"), Column::new("B", "BLOB")];
        let long: Box<str> = "AB".repeat(2001).into();
        let cells = vec![Some("1".into()), Some(long), Some("2".into()), Some("AB".into())];
        let rows = ResultRows::new(columns, Arc::new(cells), Arc::new(vec![0, 1])).with_source(Some("T".into()), Engine::Oracle);
        let sql = rows.render(TextFormat::SqlInsert, &opts());
        assert!(sql.starts_with("-- 1 row was left out:") && sql.contains("HEXTORAW('AB')") && !sql.contains("ABAB"), "{sql}");
        assert_eq!(rows.not_shown(TextFormat::SqlInsert).as_deref(), Some("1 row left out"));
    }

    /// An INSERT for Oracle writes a date so that any session reads the same
    /// one, and an empty LOB as itself.
    #[test]
    fn oracle_inserts_write_dates_and_empty_lobs_as_themselves() {
        let columns = vec![Column::new("D", "DATE"), Column::new("B", "BLOB"), Column::new("C", "NCLOB")];
        let cells = vec![Some("-0044-03-15 00:00:00".into()), Some("".into()), Some("".into())];
        let rows = ResultRows::new(columns, Arc::new(cells), Arc::new(vec![0])).with_source(Some("T".into()), Engine::Oracle);
        let sql = rows.render(TextFormat::SqlInsert, &opts());
        assert_eq!(sql, "INSERT INTO T (D, B, C) VALUES (TO_DATE('-0044-03-15 00:00:00', 'SYYYY-MM-DD HH24:MI:SS'), EMPTY_BLOB(), EMPTY_CLOB());");
    }

    /// National text is written so that the database's own character set
    /// can't replace a letter of it, in pieces when one literal can't hold it.
    #[test]
    fn oracle_inserts_write_national_text_by_its_code_units() {
        let one = |ty: &str, value: String| {
            ResultRows::new(vec![Column::new("V", ty)], Arc::new(vec![Some(value.into())]), Arc::new(vec![0]))
                .with_source(Some("T".into()), Engine::Oracle)
                .render(TextFormat::SqlInsert, &FormatOptions { header: false, ..opts() })
        };
        assert_eq!(one("NVARCHAR2", "it's".into()), "INSERT INTO T VALUES (N'it''s');");
        assert_eq!(one("NCHAR", "a\\é'😀".into()), "INSERT INTO T VALUES (UNISTR('a\\\\\\00E9''\\D83D\\DE00'));");
        // 2,500 characters: more than one literal of the national set holds
        // (and each line is cut at 1,500).
        let long = one("NCLOB", "x".repeat(2500)).replace("' ||\nN'", "").replace(" ||\n", " || ");
        assert_eq!(long, format!("INSERT INTO T VALUES (TO_NCLOB(N'{}') || TO_NCLOB(N'{}'));", "x".repeat(2000), "x".repeat(500)));
        // 900 letters outside ASCII: 4,500 characters of escapes.
        assert_eq!(one("NCLOB", "é".repeat(900)).matches("TO_NCLOB(UNISTR('").count(), 2);
    }

    /// JSON, XML and a vector past one literal are made from CLOB pieces; a
    /// RAW or LONG can't be, so its row is left out and said.
    #[test]
    fn oracle_inserts_join_long_values_or_leave_the_row_out() {
        let rows = |ty: &str, value: String| {
            ResultRows::new(vec![Column::new("V", ty)], Arc::new(vec![Some(value.into())]), Arc::new(vec![0]))
                .with_source(Some("T".into()), Engine::Oracle)
        };
        for (ty, made) in [("JSON", "JSON("), ("XMLTYPE", "XMLTYPE("), ("VECTOR", "TO_VECTOR(")] {
            let sql = rows(ty, "1".repeat(4001)).render(TextFormat::SqlInsert, &opts());
            // Without the cuts that keep lines short.
            let sql = sql.replace("' ||\n'", "").replace(" ||\n", " || ");
            assert!(sql.contains(&format!("VALUES ({made}TO_CLOB('1")) && sql.contains("') || TO_CLOB('1'))"), "{ty}: {sql}");
        }
        for ty in ["RAW", "LONG", "LONG RAW", "BLOB"] {
            let rows = rows(ty, "AB".repeat(2001));
            assert!(rows.render(TextFormat::SqlInsert, &opts()).starts_with("-- 1 row was left out:"), "{ty}");
            assert_eq!(rows.not_shown(TextFormat::SqlInsert).as_deref(), Some("1 row left out"), "{ty}");
        }
    }

    #[test]
    fn an_unknown_oracle_table_is_named_as_oracle_stores_it() {
        let rows = ResultRows::new(vec![Column::new("ID", "NUMBER")], Arc::new(vec![Some("1".into())]), Arc::new(vec![0]))
            .with_source(None, Engine::Oracle);
        assert_eq!(rows.render(TextFormat::SqlInsert, &opts()), "INSERT INTO EXPORTED_ROWS (ID) VALUES (1);");
        // A source typed in lower case is folded as Oracle folds it.
        assert_eq!(crate::logic::export_table_name("select * from shop.orders", Engine::Oracle).as_deref(), Some("SHOP.ORDERS"));
        assert_eq!(crate::logic::export_table_name("select * from \"Mixed\"", Engine::Oracle).as_deref(), Some("Mixed"));
        assert_eq!(crate::logic::export_table_name("select * from Public.Orders", Engine::Postgres).as_deref(), Some("public.orders"));
        assert_eq!(crate::logic::export_table_name("select * from Orders", Engine::MySql).as_deref(), Some("Orders"));
    }

    #[test]
    fn inserts_are_batched() {
        let n = 1001;
        let cells: Vec<Option<Box<str>>> = (0..n).map(|i| Some(i.to_string().into())).collect();
        let rows = ResultRows::new(vec![Column::new("a", "int4")], Arc::new(cells), Arc::new((0..n).collect()))
            .with_source(Some("t".into()), Engine::Postgres);
        let sql = rows.render(TextFormat::SqlInsert, &FormatOptions::file(TextFormat::SqlInsert));
        assert_eq!(sql.matches("INSERT INTO").count(), 3);
        // The three statements, after the file's character set line.
        assert_eq!(sql.matches(";\n").count(), 4);
        assert!(sql.starts_with("SET client_encoding = 'UTF8';\n"), "{sql}");
    }

    /// A file says its character set; the clipboard doesn't. A MySQL file's
    /// statements stay near 1 MiB, a longer row alone.
    #[test]
    fn files_say_their_character_set_and_mysql_statements_stay_small() {
        let rows = |engine, values: Vec<String>| {
            let order = (0..values.len()).collect();
            ResultRows::new(vec![Column::new("v", "text")], Arc::new(values.into_iter().map(|v| Some(v.into())).collect()), Arc::new(order))
                .with_source(Some("t".into()), engine)
        };
        let file = FormatOptions::file(TextFormat::SqlInsert);
        let one = |engine| rows(engine, vec!["a".into()]).render(TextFormat::SqlInsert, &file);
        assert!(one(Engine::MySql).starts_with("SET NAMES utf8mb4;\nINSERT INTO"));
        assert!(one(Engine::Oracle).starts_with("INSERT INTO"));
        assert!(rows(Engine::MySql, vec!["a".into()]).render(TextFormat::SqlInsert, &opts()).starts_with("INSERT INTO"));
        // Two of 400 KiB fit under 1 MiB, a third doesn't; 2 MiB goes alone.
        let sizes = [400 << 10, 400 << 10, 400 << 10, 2 << 20, 1];
        let sql = rows(Engine::MySql, sizes.iter().map(|n| "x".repeat(*n)).collect()).render(TextFormat::SqlInsert, &file);
        let held: Vec<usize> = sql.split("INSERT INTO").skip(1).map(|s| s.matches("('x").count()).collect();
        assert_eq!(held, [2, 1, 1, 1]);
    }

    /// SQL*Plus and SQLcl take `&` as a variable: an Oracle INSERT writes it
    /// apart, in a file and copied alike.
    #[test]
    fn oracle_inserts_write_an_ampersand_so_no_tool_replaces_it() {
        let one = |ty: &str, value: &str| {
            ResultRows::new(vec![Column::new("V", ty)], Arc::new(vec![Some(value.into())]), Arc::new(vec![0]))
                .with_source(Some("T".into()), Engine::Oracle)
                .render(TextFormat::SqlInsert, &FormatOptions { header: false, ..opts() })
        };
        assert_eq!(one("VARCHAR2", "R&D's"), "INSERT INTO T VALUES ('R' || CHR(38) || 'D''s');");
        assert_eq!(one("NVARCHAR2", "R&D"), "INSERT INTO T VALUES (N'R' || CHR(38) || N'D');");
        assert_eq!(one("NVARCHAR2", "é&"), "INSERT INTO T VALUES (UNISTR('\\00E9\\0026'));");
    }

    /// What SQL*Plus changed or refused: line breaks, spaces and `-` at a
    /// line's end, `#`, `/`, `;`. None of it reaches a line of its own.
    #[test]
    fn oracle_inserts_keep_a_value_on_one_line() {
        let one = |ty: &str, value: &str| {
            ResultRows::new(vec![Column::new("V", ty)], Arc::new(vec![Some(value.into())]), Arc::new(vec![0]))
                .with_source(Some("T".into()), Engine::Oracle)
                .render(TextFormat::SqlInsert, &FormatOptions { header: false, ..opts() })
        };
        assert_eq!(
            one("VARCHAR2", "a -\r\n\n#b\n/\nc;"),
            "INSERT INTO T VALUES ('a -' || CHR(13) || '' || CHR(10) || '' || CHR(10) || '#b' || CHR(10) || '/' || CHR(10) || 'c;');"
        );
        assert_eq!(one("NVARCHAR2", "é\r\n"), "INSERT INTO T VALUES (UNISTR('\\00E9\\000D\\000A'));");
    }

    /// No line of an Oracle INSERT passes what SQL*Plus reads, and the value
    /// is whole: long strings in two columns, escapes, many line breaks.
    #[test]
    fn oracle_inserts_break_their_lines_between_pieces_and_columns() {
        let columns = vec![Column::new("A", "VARCHAR2"), Column::new("B", "VARCHAR2"), Column::new("C", "NCLOB"), Column::new("D", "CLOB")];
        let values = ["a".repeat(3000), "b".repeat(3000), "é&".repeat(1500), "x\n".repeat(1500)];
        let cells = values.iter().map(|v| Some(v.clone().into())).collect();
        let rows = ResultRows::new(columns, Arc::new(cells), Arc::new(vec![0])).with_source(Some("T".into()), Engine::Oracle);
        let sql = rows.render(TextFormat::SqlInsert, &opts());
        let longest = sql.lines().map(|l| l.chars().count()).max().unwrap_or(0);
        assert!(longest <= 2100, "{longest}");
        assert!(sql.lines().all(|l| !l.is_empty() && !l.starts_with('#') && !l.ends_with(['-', ' '])), "{sql}");
        assert_eq!(sql.matches('a').count(), 3000);
        assert_eq!((sql.matches("\\00E9").count(), sql.matches("\\0026").count()), (1500, 1500));
        assert_eq!(sql.matches("CHR(10)").count(), 1500);
        // No literal of the national set is over what one holds.
        assert!(sql.split("UNISTR('").skip(1).all(|s| s.split("')").next().is_some_and(|s| s.len() <= 4000)));
    }

    /// An empty LOB the grid holds is written as one, not as NULL.
    #[test]
    fn oracle_inserts_write_an_empty_lob() {
        let columns = vec![Column::new("C", "CLOB"), Column::new("N", "NCLOB"), Column::new("B", "BLOB")];
        let rows = ResultRows::new(columns, Arc::new(vec![Some("".into()), Some("".into()), Some("".into())]), Arc::new(vec![0]))
            .with_source(Some("T".into()), Engine::Oracle);
        assert_eq!(rows.render(TextFormat::SqlInsert, &opts()), "INSERT INTO T (C, N, B) VALUES (EMPTY_CLOB(), EMPTY_CLOB(), EMPTY_BLOB());");
    }

    /// A MySQL string that would load as another one, by the loader's mode or
    /// client, is written as its bytes.
    #[test]
    fn mysql_inserts_write_backslashes_returns_and_nuls_as_bytes() {
        let one = |ty: &str, value: &str| {
            ResultRows::new(vec![Column::new("v", ty)], Arc::new(vec![Some(value.into())]), Arc::new(vec![0]))
                .with_source(Some("t".into()), Engine::MySql)
                .render(TextFormat::SqlInsert, &FormatOptions { header: false, ..opts() })
        };
        for (ty, value, written) in [
            ("VARCHAR", "a\\b", "_utf8mb4 X'615C62'"),
            ("TEXT", "a\r\nb", "_utf8mb4 X'610D0A62'"),
            ("TEXT", "a\0b", "_utf8mb4 X'610062'"),
            ("JSON", "{\"a\": \"\\n\"}", "_utf8mb4 X'7B2261223A20225C6E227D'"),
            ("ENUM", "é\\", "_utf8mb4 X'C3A95C'"),
            ("TEXT", "it's\nfine", "'it''s\nfine'"),
        ] {
            assert_eq!(one(ty, value), format!("INSERT INTO `t` VALUES\n  ({written});"), "{value:?}");
        }
    }

    #[test]
    fn no_insert_writes_a_marker_and_other_formats_say_how_many_there_are() {
        let columns = vec![Column::new("id", "NUMBER"), Column::new("doc", "CLOB"), Column::new("note", "VARCHAR2")];
        let cells = vec![
            Some("1".into()), Some(jnana_db::not_shown("CLOB of 9 characters").into()), Some("a".into()),
            Some("2".into()), Some("b".into()), Some("<undecodable JSON>".into()),
        ];
        let rows = ResultRows::new(columns, Arc::new(cells), Arc::new(vec![0, 1])).with_source(Some("T".into()), Engine::Oracle);
        let sql = rows.render(TextFormat::SqlInsert, &opts());
        assert!(!sql.contains("<not shown"), "{sql}");
        assert!(sql.starts_with("-- 1 row was left out:") && sql.contains("'<undecodable JSON>'"), "a text column's own words are its value: {sql}");
        assert_eq!(rows.written(TextFormat::SqlInsert), 1);
        assert_eq!(rows.not_shown(TextFormat::SqlInsert).as_deref(), Some("1 row left out, 1 value not shown"));
        assert_eq!(rows.not_shown(TextFormat::Csv).as_deref(), Some("1 value not shown"));
        assert!(rows.render(TextFormat::Csv, &opts()).contains("<not shown: CLOB of 9 characters>"));
    }

    /// A `jsonb` value of `null` and SQL NULL look alike in a JSON file, so
    /// writing one says so.
    #[test]
    fn json_says_how_many_json_nulls_it_wrote_as_null() {
        let columns = vec![Column::new("doc", "JSONB"), Column::new("note", "TEXT")];
        let cells = vec![Some("null".into()), Some("null".into()), None, None];
        let rows = ResultRows::new(columns, Arc::new(cells), Arc::new(vec![0, 1]));
        assert_eq!(rows.not_shown(TextFormat::Json).as_deref(), Some("1 JSON null written as null, like NULL"));
        assert_eq!(rows.not_shown(TextFormat::Csv), None);
    }

    /// MySQL shows a FLOAT to six digits, so writing one says it is rounded.
    #[test]
    fn a_mysql_float_is_said_to_be_rounded() {
        let rows = |engine| {
            ResultRows::new(vec![Column::new("r", "FLOAT")], Arc::new(vec![Some("1.67772e7".into())]), Arc::new(vec![0]))
                .with_source(Some("t".into()), engine)
        };
        assert_eq!(rows(Engine::MySql).not_shown(TextFormat::Csv).as_deref(), Some("FLOAT values rounded, as the server shows them"));
        assert_eq!(rows(Engine::Oracle).not_shown(TextFormat::Csv), None);
    }

    /// The mark that makes a stand-in one leaves by no format, for Copy, Raw
    /// or a file, and no INSERT writes a stand-in's words.
    #[test]
    fn no_format_writes_a_stand_ins_mark() {
        let columns = vec![Column::new("id", "int4"), Column::new("doc", "text")];
        let stand_in = jnana_db::not_shown("9000 characters of text");
        let cells = vec![Some("1".into()), Some(stand_in.into()), Some("2".into()), Some("b".into())];
        let rows = ResultRows::new(columns, Arc::new(cells), Arc::new(vec![0, 1])).with_source(Some("t".into()), Engine::Postgres);
        for format in TextFormat::COPY_ORDER {
            for options in [FormatOptions::default(), FormatOptions::file(format)] {
                let text = rows.render(format, &options);
                assert!(!text.contains(jnana_db::STAND_IN), "{format:?}: {text}");
            }
        }
        assert!(!rows.render(TextFormat::SqlInsert, &opts()).contains("<not shown"));
        assert_eq!(rows.not_shown(TextFormat::Csv).as_deref(), Some("1 value not shown"));
        let told = rows.clone().for_an_agent().render(TextFormat::Tsv, &opts());
        assert!(told.contains("<not shown: 9000 characters of text>") && !told.contains(jnana_db::STAND_IN), "{told}");
    }

    #[test]
    fn only_picks_positions_in_the_shown_order() {
        // Shown order is data rows 1, 0; position 0 is data row 1 (id 2).
        let picked = rows().only(&[1, 0, 7]);
        assert_eq!(picked.len(), 2);
        assert_eq!(picked.render(TextFormat::Csv, &FormatOptions { header: false, ..opts() }), "1,\"it's \"\"x\"\"\",12.50\n2,,NaN");
    }
}
