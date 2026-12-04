//! Stand-in for `jnana_db::console` (contract in docs/OWNERSHIP.md; the
//! db-owner is writing it). Only the contract's types and a few hardcoded
//! cases, enough to drive the tab and its tests. Delete this file and
//! `pub use jnana_db::console::*` once the real module lands.

use std::path::PathBuf;

use jnana_db::{Engine, ResultSet};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromptState {
    pub database: String,
    pub user: String,
    pub txn: PromptTxn,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PromptTxn {
    #[default]
    Idle,
    Open,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Completeness {
    Complete,
    NeedMore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DataFormat {
    #[default]
    Csv,
    Tsv,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meta {
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileOp {
    Execute { path: PathBuf, relative: bool },
    LoadStatement { path: PathBuf },
    ReadData { path: PathBuf, table: String, format: DataFormat },
    WriteOutput { path: Option<PathBuf> },
    WriteStatement { path: PathBuf },
    WriteData { query: String, path: PathBuf, format: DataFormat },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Sql { text: String, expanded: bool },
    Meta(Meta),
    File(FileOp),
    Edit { text: String },
    Output(String),
    Refused { command: String, why: String, instead: String },
    Unsupported { command: String },
}

#[derive(Debug, Clone)]
pub struct Console {
    engine: Engine,
}

impl Console {
    pub fn new(engine: Engine) -> Self {
        Self { engine }
    }

    pub fn prompt(&self, s: &PromptState) -> String {
        match self.engine {
            Engine::Postgres => {
                let mark = match s.txn {
                    PromptTxn::Idle => "=",
                    PromptTxn::Open => "=*",
                    PromptTxn::Failed => "=!",
                };
                format!("{}{mark}>", s.database)
            }
            Engine::MySql => format!("MariaDB [{}]>", s.database),
            Engine::Oracle => "SQL>".into(),
        }
    }

    /// Hardcoded: a backslash command, a trailing `;`, or a `/` line.
    pub fn completeness(&self, input: &str) -> Completeness {
        let t = input.trim();
        if t.is_empty() || t.starts_with('\\') || t.ends_with(';') || t.lines().last().is_some_and(|l| l.trim() == "/") {
            Completeness::Complete
        } else {
            Completeness::NeedMore
        }
    }

    /// Hardcoded cases: `\!` refused, `\o [file]`, `\i file`, `\e`; other
    /// backslash commands unsupported; anything else is one SQL statement.
    pub fn parse(&mut self, input: &str) -> Vec<Step> {
        let t = input.trim();
        if t.is_empty() {
            return Vec::new();
        }
        let (word, arg) = match t.split_once(char::is_whitespace) {
            Some((w, a)) => (w, Some(PathBuf::from(a.trim()))),
            None => (t, None),
        };
        let step = match word {
            "\\!" => Step::Refused {
                command: word.into(),
                why: "Jnana's terminal runs SQL only; it never starts programs.".into(),
                instead: String::new(),
            },
            "\\o" => Step::File(FileOp::WriteOutput { path: arg }),
            "\\i" if arg.is_some() => Step::File(FileOp::Execute { path: arg.unwrap_or_default(), relative: false }),
            "\\e" => Step::Edit { text: String::new() },
            w if w.starts_with('\\') => Step::Unsupported { command: w.into() },
            _ => Step::Sql { text: t.trim_end_matches(['/', ';']).trim().to_string(), expanded: false },
        };
        vec![step]
    }

    /// Plain aligned columns and a row count.
    pub fn format(&self, result: &ResultSet) -> String {
        let rows = result.row_count();
        let cols = result.columns.len();
        let mut widths: Vec<usize> = result.columns.iter().map(|c| c.name.chars().count()).collect();
        for r in 0..rows {
            for (c, w) in widths.iter_mut().enumerate() {
                *w = (*w).max(result.cell(r, c).unwrap_or("").chars().count());
            }
        }
        let line = |cells: Vec<&str>| {
            cells.iter().zip(&widths).map(|(s, w)| format!("{s:<w$}")).collect::<Vec<_>>().join(" | ").trim_end().to_string()
        };
        let mut out = vec![line(result.columns.iter().map(|c| c.name.as_str()).collect())];
        out.push(widths.iter().map(|w| "-".repeat(*w)).collect::<Vec<_>>().join("-+-"));
        for r in 0..rows {
            out.push(line((0..cols).map(|c| result.cell(r, c).unwrap_or("")).collect()));
        }
        out.push(format!("({rows} {})", if rows == 1 { "row" } else { "rows" }));
        out.join("\n")
    }
}
