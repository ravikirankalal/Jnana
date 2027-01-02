//! A result as text cells and what Copy makes of it: the `Table` kept for
//! the grid and copy (TSV, CSV, raw, JSON, Markdown, INSERT, column
//! summary), the `CopyFormat`s the copy menu offers and what `CopyPart`
//! puts on the clipboard.
//!
//! Not here: the block that holds a table (`block.rs`), drawing the copy
//! menu (`tab/view.rs`), the copy actions (`tab.rs`).

use super::*;

/// A result as text cells, kept for the grid and copy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    pub columns: Vec<String>,
    /// Each column's type name, for the grid's headers; empty in a block
    /// saved before the grid (the headers then show no type).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub types: Vec<String>,
    /// Row-major; `None` is NULL.
    pub rows: super::Shared<Vec<Vec<Option<String>>>>,
    /// The cells (row, column) whose text in `rows` is the words of a
    /// stand-in, not a value. The mark itself is not kept here: what a block
    /// saves and copies is the words.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stand_ins: Vec<(usize, usize)>,
    /// The result's engine, for "Copy as INSERT"; `None` in a block saved
    /// before it was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<jnana_db::Engine>,
    /// The row limit left rows on the server.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

impl Table {
    pub fn from_result(r: &jnana_db::ResultSet) -> Self {
        let columns = r.columns.iter().map(|c| c.name.clone()).collect();
        let types = r.columns.iter().map(|c| c.type_name.clone()).collect();
        let stand_ins = (0..r.row_count())
            .flat_map(|i| r.row(i).iter().enumerate().filter(|(_, c)| c.as_deref().is_some_and(jnana_db::is_stand_in)).map(move |(j, _)| (i, j)))
            .collect();
        let rows: Vec<Vec<Option<String>>> =
            (0..r.row_count()).map(|i| r.row(i).iter().map(|c| c.as_deref().map(|v| jnana_db::stand_in_words(v).to_string())).collect()).collect();
        Self { columns, types, rows: rows.into(), stand_ins, engine: None, cut: r.truncated }
    }

    /// The rows as the grid's own result set (columns with their types).
    pub fn to_result_set(&self) -> jnana_db::ResultSet {
        self.first_rows_result_set(usize::MAX)
    }

    /// [`Table::to_result_set`] with only the first `limit` rows (the
    /// terminal's grid shows ten until "Show all").
    pub fn first_rows_result_set(&self, limit: usize) -> jnana_db::ResultSet {
        let columns = self.columns.iter().enumerate().map(|(i, n)| jnana_db::Column::new(n.clone(), self.types.get(i).cloned().unwrap_or_default())).collect();
        // The grid asks what is a stand-in: give it its mark back.
        let mut cells: Vec<Option<Box<str>>> = self.rows.iter().take(limit).flat_map(|r| r.iter().map(|c| c.as_deref().map(Box::<str>::from))).collect();
        for &(row, column) in &self.stand_ins {
            if let Some(Some(cell)) = (column < self.columns.len()).then(|| cells.get_mut(row * self.columns.len() + column)).flatten() {
                *cell = format!("{}{cell}", jnana_db::STAND_IN).into();
            }
        }
        jnana_db::ResultSet { columns, cells, truncated: false }
    }

    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    /// Tab-separated, a header line first.
    pub fn to_tsv(&self) -> String {
        let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        let mut out = self.columns.iter().map(|c| clean(c)).collect::<Vec<_>>().join("\t");
        for row in &self.rows {
            out.push('\n');
            out.push_str(&row.iter().map(|c| c.as_deref().map(clean).unwrap_or_default()).collect::<Vec<_>>().join("\t"));
        }
        out
    }

    /// RFC 4180 CSV, a header line first.
    pub fn to_csv(&self) -> String {
        let field = |s: &str| {
            if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
        };
        let mut out = self.columns.iter().map(|c| field(c)).collect::<Vec<_>>().join(",");
        for row in &self.rows {
            out.push('\n');
            out.push_str(&row.iter().map(|c| c.as_deref().map(field).unwrap_or_default()).collect::<Vec<_>>().join(","));
        }
        out
    }

    /// A Markdown table.
    /// Values separated by `|`, a header line first, NULL empty (psql `\a`).
    pub fn to_raw(&self) -> String {
        let clean = |s: &str| s.replace('\n', " ");
        let mut out = self.columns.join("|");
        for row in &self.rows {
            out.push('\n');
            out.push_str(&row.iter().map(|c| c.as_deref().map(clean).unwrap_or_default()).collect::<Vec<_>>().join("|"));
        }
        out
    }

    /// An array of objects, one per row, keyed by column; NULL is `null`.
    /// Values stay strings: the client's text is all a terminal has.
    pub fn to_json(&self) -> String {
        let rows: Vec<serde_json::Value> = self
            .rows
            .iter()
            .map(|row| {
                let mut o = serde_json::Map::new();
                for (c, v) in self.columns.iter().zip(row) {
                    o.insert(c.clone(), v.as_ref().map_or(serde_json::Value::Null, |v| serde_json::Value::String(v.clone())));
                }
                serde_json::Value::Object(o)
            })
            .collect();
        serde_json::to_string_pretty(&rows).unwrap_or_default()
    }

    /// Distinct values and NULLs per column, over the rows it holds.
    pub fn summary(&self) -> Vec<ColumnSummary> {
        self.columns
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let mut seen = std::collections::HashSet::new();
                let mut nulls = 0;
                // Two stand-ins are never known to be the same value.
                let mut unshown = 0;
                for (r, row) in self.rows.iter().enumerate() {
                    match row.get(i).and_then(|v| v.as_deref()) {
                        Some(_) if self.stand_ins.contains(&(r, i)) => unshown += 1,
                        Some(v) => {
                            seen.insert(v);
                        }
                        None => nulls += 1,
                    }
                }
                ColumnSummary { name: name.clone(), distinct: seen.len() + unshown, nulls }
            })
            .collect()
    }

    /// `text` (TSV or CSV) without its first line, the header.
    pub fn without_header(text: String) -> String {
        match text.split_once('\n') {
            Some((_, rest)) => rest.to_string(),
            None => String::new(),
        }
    }

    /// One INSERT per row into `table`; NULL stays NULL, values are quoted
    /// strings (the client's text is all a terminal has).
    pub fn to_insert(&self, table: &str) -> String {
        let ident = |c: &str| if c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') && !c.is_empty() { c.to_string() } else { format!("\"{}\"", c.replace('"', "\"\"")) };
        let cols = jnana_db::sql::insert_list(self.engine, &self.columns.iter().map(|c| ident(c)).collect::<Vec<_>>());
        // A row holding a stand-in gets no INSERT: it would write its words.
        // Nor one with a value no statement can hold.
        let too_long = |i: usize| {
            self.engine.is_some_and(|engine| {
                self.rows.get(i).is_some_and(|row| {
                    row.iter().zip(&self.types).any(|(v, t)| v.as_ref().is_some_and(|v| jnana_db::sql::no_literal(engine, t, v)))
                })
            })
        };
        let whole = |i: usize| !self.stand_ins.iter().any(|(row, _)| *row == i) && !too_long(i);
        let left = self.rows.len() - (0..self.rows.len()).filter(|i| whole(*i)).count();
        let note = (left > 0).then(|| {
            format!("-- {left} row{} left out: a value could not be shown, or is too long for a statement.", if left == 1 { " was" } else { "s were" })
        });
        // The database layer's literal for the column's type, when it is known.
        let value = |i: usize, v: Option<&str>| match (self.engine, self.types.get(i)) {
            (Some(engine), Some(type_name)) => jnana_db::sql::insert_literal(engine, type_name, v, Default::default()),
            _ => v.map_or_else(|| "NULL".to_string(), |v| format!("'{}'", v.replace('\'', "''"))),
        };
        let inserts = self.rows.iter().enumerate().filter(|(i, _)| whole(*i)).map(|(_, row)| {
            let vals = row.iter().enumerate().map(|(i, v)| value(i, v.as_deref())).collect::<Vec<_>>();
            let tuple = format!("({})", jnana_db::sql::insert_list(self.engine, &vals));
            jnana_db::sql::insert_statement(self.engine, &format!("INSERT INTO {table} ({cols}) VALUES"), &tuple)
        });
        note.into_iter().chain(inserts).collect::<Vec<_>>().join("\n")
    }

    pub fn to_markdown(&self) -> String {
        let cell = |s: &str| s.replace('|', "\\|").replace('\n', " ");
        let mut out = format!("| {} |\n", self.columns.iter().map(|c| cell(c)).collect::<Vec<_>>().join(" | "));
        out.push_str(&format!("|{}|", self.columns.iter().map(|_| " --- ").collect::<Vec<_>>().join("|")));
        for row in &self.rows {
            out.push_str(&format!(
                "\n| {} |",
                row.iter().map(|c| c.as_deref().map(cell).unwrap_or_else(|| "NULL".into())).collect::<Vec<_>>().join(" | ")
            ));
        }
        out
    }
}

/// How Copy result writes a result (phase 19, the result's copy menu).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CopyFormat {
    /// The text as the block shows it.
    Text,
    /// Tab-separated: pastes into a sheet's cells. The default.
    #[default]
    Tsv,
    Csv,
    Markdown,
    /// An array of rows.
    Json,
    /// INSERT statements into the query's table.
    SqlInsert,
}

impl CopyFormat {
    /// In the menu's order.
    pub const ALL: [CopyFormat; 6] = [CopyFormat::Tsv, CopyFormat::Csv, CopyFormat::Markdown, CopyFormat::Json, CopyFormat::SqlInsert, CopyFormat::Text];

    pub fn label(self) -> &'static str {
        match self {
            CopyFormat::Text => "Plain text",
            CopyFormat::Tsv => "TSV",
            CopyFormat::Csv => "CSV",
            CopyFormat::Markdown => "Markdown table",
            CopyFormat::Json => "JSON",
            CopyFormat::SqlInsert => "SQL INSERT",
        }
    }

    /// The menu's note beside the label.
    pub fn note(self) -> &'static str {
        match self {
            CopyFormat::Text => "as shown",
            CopyFormat::Tsv => "for sheets",
            CopyFormat::Csv => "",
            CopyFormat::Markdown => "",
            CopyFormat::Json => "array of rows",
            CopyFormat::SqlInsert => "into the query\u{2019}s table",
        }
    }

    /// Whether Include header row changes it (Markdown, JSON and INSERT
    /// always name their columns; plain text is as shown).
    pub fn takes_header(self) -> bool {
        matches!(self, CopyFormat::Tsv | CopyFormat::Csv)
    }
}

/// What Copy puts on the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyPart {
    Statement,
    Result(CopyFormat),
    Both(CopyFormat),
}
