//! A terminal's blocks: one per input, its statement and output, with a
//! gutter mark (decision 4). Plain data, serialised to keep a terminal's
//! blocks across restarts (decision 8), free of UI so the copy formats and
//! paging are tested on their own.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::prompt::TxnShown;

/// How a block ended, shown in its gutter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mark {
    /// Still running.
    Running,
    Ok,
    Error,
    /// Not sent: a program, a fixed connection, an unsupported command.
    Refused,
    /// Esc or ⌃C stopped it.
    Cancelled,
}

/// What an output line is, for its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineKind {
    /// The engine's own text (results, row counts).
    Out,
    /// Jnana's quieter remarks ("Nothing was sent to nfs-prod.").
    Muted,
    Error,
    /// Why a command was refused.
    Refused,
    /// A note worth reading (a warning on Production).
    Note,
    /// A statement of a file being run ("1 of 2   SELECT …").
    Statement,
}

/// One line of output; `link` makes it open a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub kind: LineKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<PathBuf>,
    /// How it is drawn beyond its kind's colour (variant D).
    #[serde(default, skip_serializing_if = "Look::is_plain")]
    pub look: Look,
    /// A result line's parts: headings, rules, NULLs, values by type.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<Span>,
    /// Drawn only: not in the block's text (Copy, tee / SPOOL files).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shown_only: bool,
}

impl Line {
    pub fn new(kind: LineKind, text: impl Into<String>) -> Self {
        Self { kind, text: text.into(), link: None, look: Look::Plain, spans: Vec::new(), shown_only: false }
    }

    pub fn out(text: impl Into<String>) -> Self {
        Self::new(LineKind::Out, text)
    }

    pub fn muted(text: impl Into<String>) -> Self {
        Self::new(LineKind::Muted, text)
    }

    pub fn linked(kind: LineKind, text: impl Into<String>, path: PathBuf) -> Self {
        Self { link: Some(path), ..Self::new(kind, text) }
    }

    pub fn with_look(mut self, look: Look) -> Self {
        self.look = look;
        self
    }
}

/// How a line is drawn (canvas 6.14, variant D). Its text is unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Look {
    #[default]
    Plain,
    /// psql's `---+---` under the headings: a hairline under them, at the
    /// table's width, instead of a row.
    HeaderRule,
    /// A rule row of the client's own (mysql `+---+`, SQL*Plus dashes): at
    /// half height, its characters kept.
    Border,
    /// A message with a label (`NOTICE:  `, `Warning (Code 1365): `): its
    /// first `len` bytes in `tone`, semibold.
    Label { len: usize, tone: LabelTone },
    /// DBMS_OUTPUT: a faint bar at its left.
    ServerOutput,
    /// "Ran as: …" and its continuation lines: muted italic.
    RanAs,
    /// The statement inside an error, after `prefix` bytes (psql's
    /// `LINE 1: `), plain after its muted prefix (phase 18, board Errors).
    ErrorStatement { prefix: usize },
    /// The caret under the error's place: danger, semibold.
    Caret,
}

impl Look {
    pub fn is_plain(&self) -> bool {
        *self == Look::Plain
    }
}

/// A message label's tone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LabelTone {
    /// NOTICE, INFO, a mysql Note: primary.
    Notice,
    /// WARNING, a mysql Warning: warning.
    Warning,
    /// An error label among messages: danger.
    Error,
    /// DETAIL, HINT, CONTEXT: muted.
    Detail,
}

/// What a part of a result line is (from the console's formatted lines).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub range: std::ops::Range<usize>,
    pub kind: SpanKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpanKind {
    Header,
    Rule,
    Null,
    Text,
    Number,
    Bool,
    Temporal,
    Json,
    Binary,
    Uuid,
    Other,
}

/// A result as text cells, kept for copy and Open in grid.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    pub columns: Vec<String>,
    /// Row-major; `None` is NULL.
    pub rows: Vec<Vec<Option<String>>>,
}

impl Table {
    pub fn from_result(r: &jnana_db::ResultSet) -> Self {
        let columns = r.columns.iter().map(|c| c.name.clone()).collect();
        let rows = (0..r.row_count()).map(|i| r.row(i).iter().map(|c| c.as_deref().map(str::to_string)).collect()).collect();
        Self { columns, rows }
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
                for row in &self.rows {
                    match row.get(i).and_then(|v| v.as_deref()) {
                        Some(v) => {
                            seen.insert(v);
                        }
                        None => nulls += 1,
                    }
                }
                ColumnSummary { name: name.clone(), distinct: seen.len(), nulls }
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
        let cols = self.columns.iter().map(|c| ident(c)).collect::<Vec<_>>().join(", ");
        self.rows
            .iter()
            .map(|row| {
                let vals = row.iter().map(|v| v.as_deref().map_or_else(|| "NULL".to_string(), |v| format!("'{}'", v.replace('\'', "''")))).collect::<Vec<_>>().join(", ");
                format!("INSERT INTO {table} ({cols}) VALUES ({vals});")
            })
            .collect::<Vec<_>>()
            .join("\n")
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

/// Lines a block shows before "Show more"; each click adds as many.
pub const PAGE_LINES: usize = 200;

/// One statement and its output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub id: u64,
    /// The plain native prompt it ran at ("nfs=>").
    pub prompt: String,
    /// What was typed.
    pub input: String,
    pub mark: Mark,
    pub lines: Vec<Line>,
    /// The last result, for Copy result and Open in grid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<Table>,
    /// The statements it sent (Copy statement, Open in grid).
    #[serde(default)]
    pub statements: Vec<String>,
    #[serde(with = "millis", default)]
    pub elapsed: Duration,
    /// When it finished ("14:30:21").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<chrono::DateTime<chrono::Local>>,
    /// Lines shown (paging inside the block).
    #[serde(skip, default = "page")]
    pub shown: usize,
    /// Run from the terminal's settings sheet, not typed: it says so at its
    /// right ("Terminal settings · 14:07:01") and its gutter mark is primary.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_settings: bool,
    /// Who and where it ran, and the transaction around it: its dim
    /// prompt pills and the gutter's transaction rail. `None` in blocks
    /// saved before them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<BlockAt>,
    /// An agent's terminal (docs/AGENTS.md): the agent's name and the reason
    /// it gave for this input, shown above it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<BlockAgent>,
    /// Who ran it (phase 9). Blocks saved before it read as `You`; see
    /// [`Block::by`] for the agent's and the settings sheet's.
    #[serde(default, skip_serializing_if = "RunBy::is_you")]
    pub run_by: RunBy,
    /// Result rows the agent highlighted (0-based, in result order).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub highlight: Vec<usize>,
    /// The agent's note under the block's output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Who wrote the note (the agent's name): notes can sit on the user's
    /// own runs, so they say whose they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_by: Option<String>,
    /// How its result shows (phase 9b, board "Results in the form that
    /// fits"): the client's table, or the rows as CSV, JSON, a summary…
    #[serde(default, skip_serializing_if = "ShowAs::is_table")]
    pub show_as: ShowAs,
    /// Rows each write statement changed, in order (phase 10): the card's
    /// "Would update 3 rows" and the run's "Changed 3 rows".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affected: Vec<Affected>,
    /// The query's name (phase 12d, board TerminalRules): the agent's, the
    /// `-- jnana:` line typed above it, or Jnana's from the SQL. `None` for
    /// commands, transaction control, a statement under another comment,
    /// and blocks saved before names. `read_terminal` returns it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<BlockName>,
    /// The database's error, parsed (SQLSTATE, code, DETAIL, HINT), when a
    /// statement of the block failed: agents read the SQLSTATE the
    /// psql-style lines leave out. Not saved (`DbError` has no Deserialize).
    #[serde(skip)]
    pub db_error: Option<jnana_db::DbError>,
    /// The statements db rewrote before sending, with what it sent
    /// (`statements` keeps them as typed).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ran_as: Vec<RanAs>,
    /// Jnana's question this block ran past without asking, because the
    /// user always allows it (the muted line it shows): "Run without
    /// asking · DROP is always allowed for Claude Code's schema changes ·
    /// since 17:20". The agent's answer says `by: "always_allow"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_past: Option<String>,
    /// How the transaction this block ran in ended (every block from the
    /// one that opened it to the one that ended it): its rail turns to
    /// the outcome's tone, and a write block says it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub txn_end: Option<TxnEnd>,
    /// A note line of the agent's, not a run (17, saved-code steps such as
    /// "Saved code 'Table sizes' for reuse"): no input, nothing sent. Its
    /// text is the agent's reason; drawn as the agent line alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent_note: bool,
    /// An agent's statement the user denied on its card (live QA, 13 Dec):
    /// never sent, drawn struck through with "Not run" in the margin, the
    /// "you chose Deny" line under it. No side bar, no transaction state.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub denied: bool,
}

/// A block's query name and who gave it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockName {
    pub text: String,
    pub by: NameBy,
    /// The name before the user renamed it on the block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
}

impl BlockName {
    pub fn new(text: impl Into<String>, by: NameBy) -> Self {
        Self { text: text.into(), by, was: None }
    }
}

/// Who named a query (History's `named_by`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameBy {
    /// Made by Jnana from the SQL.
    Jnana,
    /// Typed as `-- jnana:` above the statement, or renamed on the block.
    User,
    /// An agent's name (its MCP `name`), with the agent's name.
    Agent(String),
}

impl NameBy {
    /// The word agents read (`named_by` in `read_terminal`): `jnana`,
    /// `user`, or the agent's name.
    pub fn word(&self) -> &str {
        match self {
            NameBy::Jnana => "jnana",
            NameBy::User => "user",
            NameBy::Agent(name) => name,
        }
    }
}

/// A statement of a block that db rewrote before sending (Oracle's LIMIT as
/// FETCH FIRST, a bind block): as typed, and as sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RanAs {
    pub statement: String,
    pub sent: String,
}

/// One write statement of a block and the rows it changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Affected {
    pub statement: String,
    pub rows: u64,
}

/// The rows a write statement changed, from its outcome: the count it
/// reported, or the rows it returned (a write with RETURNING); `None` for
/// a read or a failure.
pub fn rows_changed_by(outcome: &jnana_db::Outcome, sql: &str, engine: jnana_db::Engine) -> Option<u64> {
    // QA pass 2: a procedural block (DO, CALL, an anonymous PL/SQL block)
    // reports no row count (its tag is "DO", "CALL"; the driver says 0),
    // so it never says "Changed 0 rows" for what it changed.
    if runs_code(sql) {
        return None;
    }
    let n = match outcome {
        jnana_db::Outcome::Affected(n) => *n,
        jnana_db::Outcome::Rows(rows) => rows.row_count() as u64,
        _ => return None,
    };
    matches!(jnana_db::safety::classify(sql, engine), jnana_db::StatementClass::Write).then_some(n)
}

/// A statement that runs server-side code, whose own tag carries no row
/// count: `DO`, `CALL`, `EXEC`/`EXECUTE`, or an anonymous `BEGIN … END` /
/// `DECLARE …` block (not a transaction's bare `BEGIN;`).
fn runs_code(sql: &str) -> bool {
    let words: Vec<String> = sql
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("--"))
        .flat_map(|l| l.split_whitespace())
        .take(2)
        .map(|w| w.trim_end_matches(';').to_ascii_uppercase())
        .collect();
    match words.first().map(String::as_str) {
        Some("DO" | "CALL" | "EXEC" | "EXECUTE" | "DECLARE") => true,
        // BEGIN alone (BEGIN;, BEGIN TRANSACTION / WORK) starts a transaction.
        Some("BEGIN") => {
            let alone = sql.split_whitespace().next().is_some_and(|w| w.ends_with(';'));
            !alone && words.len() > 1 && !matches!(words[1].as_str(), "" | "TRANSACTION" | "WORK" | "ISOLATION" | "READ")
        }
        _ => false,
    }
}

impl Block {
    /// Rows its writes changed in all; `None` when no write reported a
    /// count.
    pub fn rows_changed(&self) -> Option<u64> {
        (!self.affected.is_empty()).then(|| self.affected.iter().map(|a| a.rows).sum())
    }
}

/// How a block's result shows. Every form but `Table` is drawn from the
/// result's rows ([`Table`]), so it needs a block that returned rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShowAs {
    /// As the engine's client prints it.
    #[default]
    Table,
    Csv,
    Tsv,
    /// Values separated by `|`, unaligned (psql `\a`).
    Raw,
    Json,
    /// Per column: distinct values and NULLs.
    Summary,
}

impl ShowAs {
    /// The order of the Show as bar.
    pub const ALL: [ShowAs; 6] = [ShowAs::Table, ShowAs::Csv, ShowAs::Tsv, ShowAs::Raw, ShowAs::Json, ShowAs::Summary];

    pub fn is_table(&self) -> bool {
        *self == ShowAs::Table
    }

    pub fn label(self) -> &'static str {
        match self {
            ShowAs::Table => "Table",
            ShowAs::Csv => "CSV",
            ShowAs::Tsv => "TSV",
            ShowAs::Raw => "Raw",
            ShowAs::Json => "JSON",
            ShowAs::Summary => "Summary",
        }
    }

    /// From a word, any case ("csv", "Summary").
    pub fn parse(word: &str) -> Option<ShowAs> {
        Self::ALL.into_iter().find(|f| f.label().eq_ignore_ascii_case(word.trim()))
    }
}

/// One column of a summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnSummary {
    pub name: String,
    pub distinct: usize,
    pub nulls: usize,
}

/// Who ran a block (phase 9, docs/PHASE9.md decision 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunBy {
    /// The user typed it.
    #[default]
    You,
    /// The agent ran it, with its access.
    Agent,
    /// The user ran what the agent put in the prompt (ask to run).
    Assisted,
    /// Jnana ran it for the user (the settings sheet).
    Jnana,
}

impl RunBy {
    pub const ALL: [RunBy; 4] = [RunBy::You, RunBy::Agent, RunBy::Assisted, RunBy::Jnana];

    pub fn is_you(&self) -> bool {
        *self == RunBy::You
    }

    /// The word agents use (`by` in the tools' JSON).
    pub fn word(self) -> &'static str {
        match self {
            RunBy::You => "you",
            RunBy::Agent => "agent",
            RunBy::Assisted => "assisted",
            RunBy::Jnana => "jnana",
        }
    }

    pub fn from_word(word: &str) -> Option<RunBy> {
        RunBy::ALL.into_iter().find(|b| b.word() == word)
    }

    /// The short label (⌃R filter, Activity), with the agent's name.
    pub fn label(self, agent: &str) -> String {
        match self {
            RunBy::You => "You".into(),
            RunBy::Agent => agent.to_string(),
            RunBy::Assisted => format!("You + {}", agent.split_whitespace().next().unwrap_or(agent)),
            RunBy::Jnana => "Jnana".into(),
        }
    }
}

/// Who ran a block for an agent, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockAgent {
    pub name: String,
    pub reason: String,
    /// The agent's step this block belongs to (the Step chip).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    /// The agent recalled the input from history (⌃R).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_history: bool,
    /// A dry run: Jnana's transaction around the agent's write, rolled
    /// back (issue #85). Drawn dashed and grey, never like a run.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
    /// A write the user approved: how ("approved by you", "you typed
    /// shop-pg"). Drawn with the Ran tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved: Option<String>,
    /// Input lines Jnana added around the agent's statement (the dry run's
    /// BEGIN, preview SELECT and ROLLBACK): drawn faint, "added by Jnana".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    /// A write that ran without asking because the user always allows it
    /// ("Always allowed · Claude Code's edits since 16:58"): the head
    /// draws the Always allowed tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub always_allowed: Option<String>,
    /// Jnana sent it for the agent, not the agent itself: the automatic
    /// COMMIT under its Always allow commits ("Jnana, under Always allow
    /// commits for Claude Code").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_by: Option<String>,
    /// The gate's reasons the user already answered Run anyway to on the
    /// agent's card: the run goes past exactly that question. Not saved.
    #[serde(skip)]
    pub confirmed: Option<Vec<jnana_db::Reason>>,
    /// The agent's code run this block is a step of (phase 17d): its agent
    /// line ends "· code run c4, step 6". Kept with the block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_run: Option<CodeRunStep>,
    /// The agent's registered name when the block was made ("RaviBot",
    /// 17i), shown in place of `name` (the program's, which stays the key).
    /// Kept with the block; a rename of the same session relabels it (one
    /// session, one name: `TerminalTab::set_agent_identity`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}

impl BlockAgent {
    /// The name the block shows: its registered name, else the program's.
    pub fn shown_name(&self) -> &str {
        self.display.as_deref().filter(|d| !d.is_empty()).unwrap_or(&self.name)
    }
}

/// A step of an agent's code run (phase 17d, decision 16): the run's id
/// ("c4") and the step's number within it (1-based). The Agent page's own
/// step number is [`BlockAgent::step`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeRunStep {
    pub run: String,
    pub step: u32,
}

impl CodeRunStep {
    pub fn new(run: impl Into<String>, step: u32) -> Self {
        Self { run: run.into(), step }
    }

    /// "code run c4, step 6": the end of a step's agent line.
    pub fn label(&self) -> String {
        format!("code run {}, step {}", self.run, self.step)
    }

    /// "c4 · step 6": the step in a block's margin (phase 18).
    pub fn margin_label(&self) -> String {
        format!("{} · step {}", self.run, self.step)
    }

    /// A step's label: inside a code run only the run's numbers ("code run
    /// c4, step 6"), never the page's step beside them (one number pair);
    /// "Step 263" for a step outside a run.
    pub fn step_label(run: Option<&Self>, step: Option<u32>) -> Option<String> {
        match (run, step) {
            (Some(run), _) => Some(run.label()),
            (None, Some(n)) => Some(format!("Step {n}")),
            (None, None) => None,
        }
    }
}

/// Where a block ran (its prompt) and the transaction at its prompt. The
/// transaction after it is the next block's (or the terminal's now).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BlockAt {
    pub user: String,
    pub database: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    #[serde(default)]
    pub txn: TxnShown,
}

/// How a transaction ended, kept on its blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TxnEnd {
    pub committed: bool,
    /// "17:43".
    pub at: String,
    /// Who ended it: "you", the agent's name, "Jnana", or `None` when it
    /// was rolled back automatically (time out, lost session, the server).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

impl Block {
    /// Who sent it when Jnana did for the agent ("Jnana, under Always
    /// allow commits for Claude Code"): the automatic COMMIT.
    pub fn sent_by(&self) -> Option<&str> {
        self.agent.as_ref().and_then(|a| a.sent_by.as_deref())
    }

    /// The line under a write block saying how its transaction ended
    /// ("Saved · committed 17:42 · by Jnana, under Always allow commits
    /// for Claude Code"), once it ended.
    pub fn txn_line(&self) -> Option<String> {
        self.txn_end.as_ref().map(TxnEnd::line)
    }

    /// Whether one of the block's statements writes (`engine`'s rules).
    pub fn writes(&self, engine: jnana_db::Engine) -> bool {
        self.statements.iter().any(|s| jnana_db::safety::is_write(s, engine))
    }
}

impl TxnEnd {
    /// The line under a write block of that transaction: "Saved ·
    /// committed 17:42 · by you", "Rolled back at 17:43 · by you · nothing
    /// from it was saved", "Rolled back at 15:58 · automatically · …".
    pub fn line(&self) -> String {
        let by = match &self.by {
            Some(b) => format!("by {b}"),
            None => "automatically".to_string(),
        };
        if self.committed {
            format!("Saved · committed {} · {by}", self.at)
        } else {
            format!("Rolled back at {} · {by} · nothing from it was saved", self.at)
        }
    }
}

/// The blocks of the transaction that just ended, by index: from the last
/// block back to the one that opened it (the first whose prompt had no
/// transaction), skipping none in between. Empty when the last block's
/// prompt and every one before it show no transaction and it isn't one
/// (nothing to mark).
pub fn txn_span(blocks: &[Block]) -> std::ops::Range<usize> {
    let open = |b: &Block| b.at.as_ref().is_some_and(|a| !a.txn.is_idle());
    let Some(last) = blocks.len().checked_sub(1) else { return 0..0 };
    let mut start = last;
    while open(&blocks[start]) && start > 0 && blocks[start - 1].txn_end.is_none() {
        start -= 1;
        if !open(&blocks[start]) {
            break;
        }
    }
    start..blocks.len()
}

/// The gutter's transaction rail of each block: the transaction at its
/// prompt (the rail above its first line's middle) and after it (below):
/// the next block's, the terminal's `now` for the last one. A rail runs
/// from the statement that opened a transaction to the one that ended it.
pub fn rails(blocks: &[Block], now: TxnShown) -> Vec<(TxnShown, TxnShown)> {
    let at = |b: &Block| b.at.as_ref().map_or(TxnShown::Idle, |a| a.txn);
    blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (at(b), blocks.get(i + 1).map_or(now, at)))
        .collect()
}

/// The transaction state a finished block's margin says (phase 19, board
/// "Query statuses"). Running, waiting, refused, cancelled and not run come
/// from the block's [`Mark`] instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxnState {
    /// ○ A write inside the open transaction (ochre).
    Uncommitted,
    /// ✓ A write whose transaction committed.
    Committed,
    /// ✓ It committed by itself: outside a transaction, or an agent's write
    /// on Allow (its own transaction).
    Autocommitted,
    /// ↺ Its transaction rolled back, or it was a dry run (rose).
    RolledBack,
    /// × It failed.
    Failed,
    /// × A write before the statement that failed its transaction
    /// (PostgreSQL): it can't be committed now.
    CantCommit,
    /// ○ A read inside the open transaction: it sees the uncommitted writes.
    InTransaction,
}

impl TxnState {
    /// The margin's words.
    pub fn words(self) -> &'static str {
        match self {
            TxnState::Uncommitted => "Uncommitted",
            TxnState::Committed => "Committed",
            TxnState::Autocommitted => "Autocommitted",
            TxnState::RolledBack => "Rolled back",
            TxnState::Failed => "Failed",
            TxnState::CantCommit => "Can\u{2019}t commit",
            TxnState::InTransaction => "In transaction",
        }
    }

    /// Its glyph: ○, ✓, ↺ or ×.
    pub fn glyph(self) -> &'static str {
        match self {
            TxnState::Uncommitted | TxnState::InTransaction => "○",
            TxnState::Committed | TxnState::Autocommitted => "✓",
            TxnState::RolledBack => "↺",
            TxnState::Failed | TxnState::CantCommit => "×",
        }
    }
}

/// The write's side bar at the margin's edge (phase 19): every write keeps
/// one, for good; reads have none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteBar {
    /// Ochre: it wrote (open, committed or autocommitted).
    Wrote,
    /// Rose: its transaction rolled back (the body is drawn at 0.6).
    RolledBack,
    /// Red: it failed and changed nothing, or can't be committed.
    Failed,
    /// Live QA (13 Dec, the user's call): not a write, but inside a
    /// transaction (its BEGIN, a read in it, the COMMIT or ROLLBACK that
    /// ended it): the bar runs on through it in the transaction's tone, so
    /// the transaction reads as one bracket. Never greyed.
    Span(SpanTone),
}

/// The tone of a [`WriteBar::Span`]: the transaction's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanTone {
    /// Open, or committed: ochre, as its writes.
    Wrote,
    /// Rolled back: rose.
    RolledBack,
    /// Aborted by an error: red.
    Failed,
}

/// What a finished block's margin says, and its side bar: `writes`, whether
/// one of its statements writes; `after`, the transaction just after it
/// ([`rails`]' second value). `None` for a state its [`Mark`] tells
/// (running, refused…), a client command that sent nothing, and a read whose
/// transaction has ended (its In transaction line goes).
pub fn txn_state(b: &Block, writes: bool, after: TxnShown) -> (Option<TxnState>, Option<WriteBar>) {
    let bar = |s: TxnState| match s {
        _ if !writes => None,
        TxnState::RolledBack => Some(WriteBar::RolledBack),
        TxnState::Failed | TxnState::CantCommit => Some(WriteBar::Failed),
        _ => Some(WriteBar::Wrote),
    };
    let state = match b.mark {
        Mark::Error => Some(TxnState::Failed),
        Mark::Ok if b.agent.as_ref().is_some_and(|a| a.dry_run) => Some(TxnState::RolledBack),
        Mark::Ok if b.statements.is_empty() => None,
        Mark::Ok => match &b.txn_end {
            Some(end) if !writes => {
                // A read's line goes with its transaction; the statement
                // that ended it says how.
                let ends = b.statements.iter().any(|s| is_txn_end(s));
                ends.then_some(if end.committed { TxnState::Committed } else { TxnState::RolledBack })
            }
            // An agent's write committed on Allow (Jnana's COMMIT or its own)
            // is Autocommitted; one your Commit saved says Committed (live
            // QA, 13 Dec: an older agent write in your transaction).
            Some(end) if end.committed && b.run_by == RunBy::Agent && end.by.as_deref() != Some("you") => Some(TxnState::Autocommitted),
            Some(end) if end.committed => Some(TxnState::Committed),
            Some(_) => Some(TxnState::RolledBack),
            None => match after {
                TxnShown::Open { .. } if writes => Some(TxnState::Uncommitted),
                TxnShown::Failed if writes => Some(TxnState::CantCommit),
                TxnShown::Open { .. } | TxnShown::Failed => Some(TxnState::InTransaction),
                TxnShown::Idle => Some(TxnState::Autocommitted),
            },
        },
        Mark::Running | Mark::Refused | Mark::Cancelled => None,
    };
    let span = if writes || b.agent.as_ref().is_some_and(|a| a.dry_run) || !matches!(b.mark, Mark::Ok | Mark::Error) || b.statements.is_empty() {
        None
    } else {
        match (&b.txn_end, after) {
            (Some(end), _) => Some(WriteBar::Span(if end.committed { SpanTone::Wrote } else { SpanTone::RolledBack })),
            (None, TxnShown::Open { .. }) => Some(WriteBar::Span(SpanTone::Wrote)),
            (None, TxnShown::Failed) => Some(WriteBar::Span(SpanTone::Failed)),
            (None, TxnShown::Idle) => None,
        }
    };
    (state, state.and_then(bar).or(span))
}

/// COMMIT, ROLLBACK, END or ABORT (not ROLLBACK TO a savepoint).
fn is_txn_end(statement: &str) -> bool {
    let s = statement.trim().trim_end_matches(';').trim().to_ascii_uppercase();
    let first = s.split_whitespace().next().unwrap_or_default();
    matches!(first, "COMMIT" | "END" | "ABORT") || (first == "ROLLBACK" && !s.contains(" TO "))
}

/// A part of an output line drawn fainter than the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Faint {
    /// A NULL as the client prints it: `(null)`, or mysql's `NULL`.
    Null,
    /// A table rule: a column separator, or a whole line of rules.
    Rule,
}

/// The byte ranges of `text` (an output line) to draw muted: NULLs and the
/// table's rules, so `(null)` can't be mistaken for a value and the grid
/// recedes behind the data (decision 14).
pub fn faint_ranges(text: &str) -> Vec<(std::ops::Range<usize>, Faint)> {
    const RULES: &[char] = &['-', '+', '─', '┼', '│', '|', '═', '╪', '┬', '┴', '├', '┤', '┌', '┐', '└', '┘', '*'];
    let trimmed = text.trim();
    if !trimmed.is_empty() && trimmed.chars().all(|c| RULES.contains(&c) || c == ' ') && trimmed.chars().any(|c| c != '*' && c != ' ') {
        return vec![(0..text.len(), Faint::Rule)];
    }
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let word = |i: usize| i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_');
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        if rest.starts_with("(null)") {
            out.push((i..i + 6, Faint::Null));
            i += 6;
        } else if rest.starts_with("NULL") && (i == 0 || !word(i - 1)) && !word(i + 4) {
            out.push((i..i + 4, Faint::Null));
            i += 4;
        } else if let Some(c) = rest.chars().next() {
            if c == '│' || c == '|' {
                out.push((i..i + c.len_utf8(), Faint::Rule));
            }
            i += c.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn page() -> usize {
    PAGE_LINES
}

/// A result's footer line ("(3 rows)", "3 rows in set (0.00 sec)").
fn is_footer(text: &str) -> bool {
    let t = text.trim();
    (t.starts_with('(') && t.ends_with(')') && t.contains("row")) || t.contains(" in set") || t.ends_with("selected.")
}

impl Block {
    pub fn new(id: u64, prompt: String, input: String) -> Self {
        Self {
            id,
            prompt,
            input,
            mark: Mark::Running,
            lines: Vec::new(),
            table: None,
            statements: Vec::new(),
            elapsed: Duration::ZERO,
            finished: None,
            shown: PAGE_LINES,
            from_settings: false,
            at: None,
            agent: None,
            run_by: RunBy::You,
            highlight: Vec::new(),
            note: None,
            note_by: None,
            show_as: ShowAs::Table,
            affected: Vec::new(),
            name: None,
            db_error: None,
            ran_as: Vec::new(),
            allowed_past: None,
            txn_end: None,
            agent_note: false,
            denied: false,
        }
    }

    /// Notes what db sent for statement `r` when it rewrote it.
    pub fn record_sent(&mut self, r: &jnana_db::StatementResult) {
        if let Some(sent) = r.sent.as_ref().filter(|s| s.trim() != r.sql.trim()) {
            self.ran_as.push(RanAs { statement: r.sql.clone(), sent: sent.clone() });
        }
    }

    /// Keeps the database's error when the statement failed. The block's
    /// first failure stays: after it PostgreSQL fails every statement of
    /// the aborted transaction with 25P02, which would hide the cause (a
    /// dry run's duplicate key, 23505).
    pub fn record_error(&mut self, r: &jnana_db::StatementResult, engine: jnana_db::Engine) {
        if self.db_error.is_none() {
            self.db_error = r.db_error(engine);
        }
    }

    /// The query's name, if it has one (`read_terminal`).
    pub fn name(&self) -> Option<&str> {
        self.name.as_ref().map(|n| n.text.as_str())
    }

    /// The result as text in `show_as` (CSV, TSV, Raw, JSON); `None` for
    /// the table, the summary, or a block without rows.
    pub fn shown_text(&self) -> Option<String> {
        let t = self.table.as_ref()?;
        Some(match self.show_as {
            ShowAs::Csv => t.to_csv(),
            ShowAs::Tsv => t.to_tsv(),
            ShowAs::Raw => t.to_raw(),
            ShowAs::Json => t.to_json(),
            ShowAs::Table | ShowAs::Summary => return None,
        })
    }

    /// Who ran it: the stored kind, or for blocks saved before phase 9 the
    /// agent's (it carries a reason) or Jnana's (the settings sheet's).
    pub fn by(&self) -> RunBy {
        match self.run_by {
            RunBy::You if self.agent.is_some() => RunBy::Agent,
            RunBy::You if self.from_settings => RunBy::Jnana,
            by => by,
        }
    }

    /// A short outcome for lists (the Agent page): "3 rows", "error",
    /// "not sent", "running".
    pub fn outcome_word(&self) -> String {
        match self.mark {
            Mark::Running => "running".into(),
            Mark::Error => "error".into(),
            Mark::Refused => "not sent".into(),
            Mark::Cancelled if self.denied => "not run · you chose Deny".into(),
            Mark::Cancelled => "stopped".into(),
            Mark::Ok => self
                .lines
                .iter()
                .rev()
                .map(|l| l.text.trim())
                .find(|t| is_footer(t) || t.starts_with("UPDATE ") || t.starts_with("INSERT ") || t.starts_with("DELETE "))
                .map(|t| {
                    let t = t.trim_start_matches('(').trim_end_matches(')');
                    t.split(" in set").next().unwrap_or(t).to_string()
                })
                .unwrap_or_else(|| "done".into()),
        }
    }

    /// The indices into `lines` of the result's data rows, in order: the
    /// lines after the heading rule (psql's `---+---`, or the client's
    /// second border), up to the footer or a blank line. Empty when the
    /// block shows no result table.
    pub fn data_rows(&self) -> Vec<usize> {
        let mut borders = 0;
        let start = self.lines.iter().position(|l| match l.look {
            Look::HeaderRule => true,
            Look::Border => {
                borders += 1;
                borders == 2
            }
            _ => false,
        });
        let Some(start) = start else { return Vec::new() };
        self.lines
            .iter()
            .enumerate()
            .skip(start + 1)
            .take_while(|(_, l)| l.kind == LineKind::Out && !l.text.trim().is_empty() && !is_footer(&l.text))
            .filter(|(_, l)| l.look != Look::Border)
            .map(|(i, _)| i)
            .collect()
    }

    pub fn is_running(&self) -> bool {
        self.mark == Mark::Running
    }

    /// The lines on screen now, and how many more are hidden.
    pub fn visible(&self) -> (&[Line], usize) {
        let n = self.shown.min(self.lines.len());
        (&self.lines[..n], self.lines.len() - n)
    }

    pub fn show_more(&mut self) {
        self.shown = self.shown.saturating_add(PAGE_LINES);
    }

    /// The output as the block shows it (every line, not only the page).
    pub fn output_text(&self) -> String {
        self.lines.iter().filter(|l| !l.shown_only).map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    /// What Copy puts on the clipboard.
    pub fn copy(&self, part: CopyPart) -> String {
        self.copy_with(part, true)
    }

    /// Whether it has a result to copy: a table, or output lines.
    pub fn has_result(&self) -> bool {
        self.table.is_some() || self.lines.iter().any(|l| !l.shown_only)
    }

    /// The table a result's INSERTs go into: the name after the last
    /// statement's FROM, else "result".
    pub fn insert_table(&self) -> String {
        let sql = self.statements.last().map(String::as_str).unwrap_or(&self.input);
        let words: Vec<&str> = sql.split_whitespace().collect();
        words
            .iter()
            .position(|w| w.eq_ignore_ascii_case("from"))
            .and_then(|i| words.get(i + 1))
            .map(|w| w.trim_end_matches([';', ',', ')']).to_string())
            .filter(|w| !w.is_empty() && !w.starts_with('('))
            .unwrap_or_else(|| "result".into())
    }

    /// Copy, with or without TSV's and CSV's header line.
    pub fn copy_with(&self, part: CopyPart, header: bool) -> String {
        let trim = |text: String, f: CopyFormat| if header || !f.takes_header() { text } else { Table::without_header(text) };
        let result = |format: CopyFormat| match (format, &self.table) {
            (CopyFormat::Text, _) | (_, None) => self.output_text(),
            (CopyFormat::Tsv, Some(t)) => trim(t.to_tsv(), format),
            (CopyFormat::Csv, Some(t)) => trim(t.to_csv(), format),
            (CopyFormat::Markdown, Some(t)) => t.to_markdown(),
            (CopyFormat::Json, Some(t)) => t.to_json(),
            (CopyFormat::SqlInsert, Some(t)) => t.to_insert(&self.insert_table()),
        };
        match part {
            CopyPart::Statement => self.input.trim().to_string(),
            CopyPart::Result(f) => result(f),
            CopyPart::Both(f) => format!("{}\n\n{}", self.input.trim(), result(f)),
        }
    }

    /// The files it read or wrote, in order, once each.
    pub fn files(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for l in &self.lines {
            if let Some(p) = &l.link
                && !out.contains(p)
            {
                out.push(p.clone());
            }
        }
        out
    }
}

/// The block before (`up`) or after the selected one; from none, the last.
pub fn step_selection(selected: Option<usize>, len: usize, up: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match (selected, up) {
        (None, _) => len - 1,
        (Some(i), true) => i.saturating_sub(1),
        (Some(i), false) => (i + 1).min(len - 1),
    })
}

mod millis {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(d: &Duration, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u64(d.as_millis() as u64)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Duration, D::Error> {
        Ok(Duration::from_millis(u64::deserialize(d)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(sql: &str, outcome: jnana_db::Outcome) -> jnana_db::StatementResult {
        jnana_db::StatementResult {
            sql: sql.into(),
            outcome,
            elapsed: Duration::ZERO,
            error_kind: None,
            note: None,
            kind: jnana_db::StatementKind::Read,
            warnings: 0,
            sent: None,
        }
    }

    #[test]
    fn a_rewritten_statement_keeps_what_was_sent_for_the_agent() {
        let mut b = Block::new(1, "SQL>".into(), "SELECT id FROM jnana_o LIMIT 1;".into());
        let typed = "SELECT id FROM jnana_o LIMIT 1";
        let sent = "SELECT id FROM jnana_o FETCH FIRST 1 ROWS ONLY";
        b.record_sent(&jnana_db::StatementResult { sent: Some(sent.into()), ..result(typed, jnana_db::Outcome::Affected(0)) });
        // Sent as typed (or no rewrite): nothing to note.
        b.record_sent(&result("SELECT 1 FROM dual", jnana_db::Outcome::Affected(0)));
        b.record_sent(&jnana_db::StatementResult { sent: Some("SELECT 2 FROM dual".into()), ..result("SELECT 2 FROM dual", jnana_db::Outcome::Affected(0)) });
        assert_eq!(b.ran_as, vec![RanAs { statement: typed.into(), sent: sent.into() }]);
        assert_eq!(b.agent_output(200).ran_as, b.ran_as, "the agent's answer carries it");
        // Saved and read back with the block.
        let back: Block = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back.ran_as, b.ran_as);
    }

    #[test]
    fn a_dry_run_keeps_the_duplicate_key_not_the_aborted_transaction() {
        let pg = jnana_db::Engine::Postgres;
        let mut b = Block::new(1, "shop=#".into(), "dry run".into());
        let ok = |sql: &str| result(sql, jnana_db::Outcome::Affected(1));
        let aborted = "ERROR 25P02: current transaction is aborted, commands ignored until end of transaction block";
        for r in [
            ok("SAVEPOINT jnana_dry"),
            ok("INSERT INTO t VALUES (1)"),
            result(
                "INSERT INTO t VALUES (1)",
                jnana_db::Outcome::Error("ERROR 23505: duplicate key value violates unique constraint \"t_pkey\"\nDETAIL: Key (id)=(1) already exists.".into()),
            ),
            result("INSERT INTO t VALUES (2)", jnana_db::Outcome::Error(aborted.into())),
            result("UPDATE t SET id = 3", jnana_db::Outcome::Error(aborted.into())),
            ok("ROLLBACK TO SAVEPOINT jnana_dry"),
        ] {
            b.record_error(&r, pg);
        }
        let e = b.db_error.expect("the failure is kept");
        assert_eq!(e.sqlstate.as_deref(), Some("23505"));
        assert_eq!(e.detail.as_deref(), Some("Key (id)=(1) already exists."));
    }

    #[test]
    fn a_failed_postgres_statement_keeps_its_sqlstate() {
        let pg = jnana_db::Engine::Postgres;
        let mut b = Block::new(1, "shop=>".into(), "SELECT * FROM nope;".into());
        let failed = result(
            "SELECT * FROM nope",
            jnana_db::Outcome::Error("ERROR 42P01: relation \"nope\" does not exist\nHINT: Check the schema.".into()),
        );
        b.record_error(&failed, pg);
        let e = b.db_error.as_ref().expect("the error is kept");
        assert_eq!(e.sqlstate.as_deref(), Some("42P01"));
        assert_eq!(e.hint.as_deref(), Some("Check the schema."));
        // A later statement that ran keeps the error; nothing is saved.
        b.record_error(&result("SELECT 1", jnana_db::Outcome::Affected(0)), pg);
        assert_eq!(b.db_error.as_ref().and_then(|e| e.sqlstate.as_deref()), Some("42P01"));
        // The driver's position line isn't part of what's kept as text.
        let mut c = Block::new(2, "shop=>".into(), "SELECT nope;".into());
        c.record_error(&result("SELECT nope", jnana_db::Outcome::Error("ERROR 42703: column \"nope\" does not exist\nPOSITION: 8".into())), pg);
        let e = c.db_error.expect("kept");
        assert_eq!(e.message, "column \"nope\" does not exist");
        assert_eq!(e.position, Some(7));
        // A later failure doesn't replace the first.
        b.record_error(&result("SELECT 2", jnana_db::Outcome::Error("ERROR 22012: division by zero".into())), pg);
        assert_eq!(b.db_error.as_ref().and_then(|e| e.sqlstate.as_deref()), Some("42P01"));
        let saved = serde_json::to_string(&b).unwrap();
        assert!(!saved.contains("42P01"));
        let back: Block = serde_json::from_str(&saved).unwrap();
        assert_eq!(back.db_error, None);
    }

    #[test]
    fn a_write_s_returned_rows_are_the_rows_it_changed() {
        let pg = jnana_db::Engine::Postgres;
        let returned = || {
            jnana_db::Outcome::Rows(jnana_db::ResultSet {
                columns: vec![jnana_db::Column::new("id", "int4")],
                cells: vec![Some("2".into()), Some("4".into())],
                truncated: false,
            })
        };
        let update = "UPDATE t SET status = 'paid' WHERE id IN (2, 4) RETURNING id";
        assert_eq!(rows_changed_by(&returned(), update, pg), Some(2));
        assert_eq!(rows_changed_by(&jnana_db::Outcome::Affected(3), "DELETE FROM t", pg), Some(3));
        assert_eq!(rows_changed_by(&returned(), "SELECT id FROM t", pg), None, "a read changes nothing");
        // QA pass 2: code blocks report no count; never "Changed 0 rows".
        let zero = jnana_db::Outcome::Affected(0);
        assert_eq!(rows_changed_by(&zero, "DO $$ BEGIN UPDATE t SET x = 1; END $$;", pg), None);
        assert_eq!(rows_changed_by(&zero, "call refresh_totals();", pg), None);
        assert_eq!(rows_changed_by(&zero, "BEGIN\n  UPDATE t SET x = 1;\nEND;", jnana_db::Engine::Oracle), None);
        assert!(!super::runs_code("BEGIN;"), "a transaction's BEGIN is not code");
        assert!(!super::runs_code("begin transaction;"));
    }

    #[test]
    fn a_transaction_s_blocks_keep_how_it_ended() {
        let at = |id: u64, open: bool| {
            let mut b = Block::new(id, "shop=>".into(), String::new());
            b.at = Some(BlockAt { txn: if open { TxnShown::Open { writes: 1, uncounted: false } } else { TxnShown::Idle }, ..Default::default() });
            b
        };
        // SELECT, UPDATE (opens it), ROLLBACK (inside): the UPDATE and the
        // ROLLBACK are its blocks.
        let blocks = vec![at(1, false), at(2, false), at(3, true)];
        assert_eq!(txn_span(&blocks), 1..3);
        // Rolled back automatically right after the write: the write alone.
        assert_eq!(txn_span(&blocks[..2]), 1..2);
        // BEGIN, UPDATE, SELECT, COMMIT: back to the BEGIN.
        let blocks = vec![at(1, false), at(2, true), at(3, true), at(4, true)];
        assert_eq!(txn_span(&blocks), 0..4);
        // Never back into a transaction that already ended.
        let mut blocks = vec![at(1, true), at(2, true)];
        blocks[0].txn_end = Some(TxnEnd { committed: true, at: "17:40".into(), by: None });
        assert_eq!(txn_span(&blocks), 1..2);
        assert_eq!(txn_span(&[]), 0..0);
        let you = |committed| TxnEnd { committed, at: "17:43".into(), by: Some("you".into()) };
        assert_eq!(you(false).line(), "Rolled back at 17:43 · by you · nothing from it was saved");
        assert_eq!(you(true).line(), "Saved · committed 17:43 · by you");
        assert_eq!(TxnEnd { committed: false, at: "15:58".into(), by: None }.line(), "Rolled back at 15:58 · automatically · nothing from it was saved");
        // Jnana's automatic COMMIT under the agent's allowance credits Jnana.
        let mut write = at(1, true);
        write.txn_end = Some(TxnEnd { committed: true, at: "17:44".into(), by: Some("Jnana, under Always allow commits for Claude Code".into()) });
        assert_eq!(write.txn_line().as_deref(), Some("Saved · committed 17:44 · by Jnana, under Always allow commits for Claude Code"));
        assert_eq!(at(2, false).txn_line(), None);
        assert_eq!(write.sent_by(), None);
    }

    #[test]
    fn data_rows_skip_headings_rules_and_footer() {
        let mut b = Block::new(1, "shop=>".into(), "SELECT".into());
        let out = |t: &str| Line { kind: LineKind::Out, text: t.into(), link: None, look: Look::Plain, spans: vec![], shown_only: false };
        b.lines = vec![out(" a | b"), Line { look: Look::HeaderRule, ..out("---+---") }, out(" 1 | x"), out(" 2 | y"), out("(2 rows)")];
        assert_eq!(b.data_rows(), vec![2, 3]);
        let border = |t: &str| Line { look: Look::Border, ..out(t) };
        b.lines = vec![border("+---+"), out("| a |"), border("+---+"), out("| 1 |"), border("+---+"), out("1 row in set (0.00 sec)")];
        assert_eq!(b.data_rows(), vec![3]);
    }

    #[test]
    fn old_blocks_read_their_kind() {
        let mut b = Block::new(1, String::new(), String::new());
        assert_eq!(b.by(), RunBy::You);
        b.from_settings = true;
        assert_eq!(b.by(), RunBy::Jnana);
        b.agent = Some(BlockAgent { name: "Claude Code".into(), reason: "r".into(), step: None, from_history: false, dry_run: false, approved: None, added: Vec::new(), always_allowed: None, sent_by: None, confirmed: None, code_run: None, display: None });
        assert_eq!(b.by(), RunBy::Agent);
        assert_eq!(b.agent.as_ref().unwrap().shown_name(), "Claude Code", "a block from before 17i shows the program");
        b.agent.as_mut().unwrap().display = Some("RaviBot".into());
        assert_eq!(b.agent.as_ref().unwrap().shown_name(), "RaviBot");
        let back: Block = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back.agent.as_ref().map(|a| (a.name.as_str(), a.shown_name())), Some(("Claude Code", "RaviBot")), "the key and the name are both kept");
        b.run_by = RunBy::Assisted;
        assert_eq!(b.by(), RunBy::Assisted);
        assert_eq!(RunBy::from_word("assisted"), Some(RunBy::Assisted));
        assert_eq!(RunBy::Assisted.label("Claude Code"), "You + Claude");
    }

    #[test]
    fn a_code_run_step_says_its_run_s_numbers_and_is_kept_with_its_block() {
        let tag = super::CodeRunStep::new("c4", 6);
        assert_eq!(tag.label(), "code run c4, step 6");
        assert_eq!(tag.margin_label(), "c4 · step 6", "phase 18: the margin's short form");
        assert_eq!(super::CodeRunStep::step_label(Some(&tag), Some(263)).as_deref(), Some("code run c4, step 6"), "one number pair");
        assert_eq!(super::CodeRunStep::step_label(None, Some(263)).as_deref(), Some("Step 263"));
        assert_eq!(super::CodeRunStep::step_label(None, None), None);
        let mut b = Block::new(3, "p".into(), "select 1;".into());
        b.agent = Some(BlockAgent { name: "RaviBot".into(), reason: "r".into(), step: Some(263), from_history: false, dry_run: false, approved: None, added: Vec::new(), always_allowed: None, sent_by: None, confirmed: None, code_run: Some(tag.clone()), display: None });
        let back: Block = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back.agent.and_then(|a| a.code_run), Some(tag));
        // Blocks saved before 17d read with no run.
        b.agent.as_mut().unwrap().code_run = None;
        let json = serde_json::to_string(&b).unwrap();
        assert!(!json.contains("code_run"), "{json}");
        let old: Block = serde_json::from_str(&json).unwrap();
        assert_eq!(old.agent.and_then(|a| a.code_run), None);
    }

    #[test]
    fn names_are_kept_and_old_blocks_have_none() {
        let old: Block = serde_json::from_str(r#"{"id":1,"prompt":"p","input":"select 1;","mark":"Ok","lines":[]}"#).unwrap();
        assert_eq!(old.name, None);
        let mut b = Block::new(2, "p".into(), "select 1;".into());
        b.name = Some(BlockName { was: Some("Old".into()), ..BlockName::new("Orders this week", NameBy::Agent("Claude Code".into())) });
        let back: Block = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back.name, b.name);
        assert_eq!(back.name(), Some("Orders this week"));
        assert_eq!(NameBy::Agent("Claude Code".into()).word(), "Claude Code");
        assert_eq!((NameBy::Jnana.word(), NameBy::User.word()), ("jnana", "user"));
    }

    fn table() -> Table {
        Table {
            columns: vec!["id".into(), "name".into()],
            rows: vec![vec![Some("1".into()), Some("a, \"b\"".into())], vec![Some("2".into()), None]],
        }
    }

    #[test]
    fn nulls_and_rules_are_faint() {
        let text = |s: &str| faint_ranges(s).into_iter().map(|(r, f)| (s[r].to_string(), f)).collect::<Vec<_>>();
        assert_eq!(text(" 199871 │ (null) │ pending"), [("│".into(), Faint::Rule), ("(null)".into(), Faint::Null), ("│".into(), Faint::Rule)]);
        assert_eq!(text("| 3381 | NULL | Pune |").iter().filter(|(_, f)| *f == Faint::Null).count(), 1);
        assert!(text("NULLABLE NOT_NULL").is_empty(), "only the word NULL");
        assert_eq!(text("-------- ----------"), [("-------- ----------".into(), Faint::Rule)]);
        assert_eq!(text("────────┼────"), [("────────┼────".into(), Faint::Rule)]);
        assert!(text("-- vertical output: on (--vertical)").is_empty());
    }

    #[test]
    fn copy_formats() {
        let t = table();
        assert_eq!(t.to_tsv(), "id\tname\n1\ta, \"b\"\n2\t");
        assert_eq!(t.to_csv(), "id,name\n1,\"a, \"\"b\"\"\"\n2,");
        assert_eq!(t.to_markdown(), "| id | name |\n| --- | --- |\n| 1 | a, \"b\" |\n| 2 | NULL |");
    }

    #[test]
    fn copy_parts() {
        let mut b = Block::new(1, "nfs=>".into(), "select 1;\n".into());
        b.lines = vec![Line::out(" ?column? "), Line::out("(1 row)")];
        b.table = Some(table());
        assert_eq!(b.copy(CopyPart::Statement), "select 1;");
        assert_eq!(b.copy(CopyPart::Result(CopyFormat::Text)), " ?column? \n(1 row)");
        assert!(b.copy(CopyPart::Both(CopyFormat::Csv)).starts_with("select 1;\n\nid,name"));
    }

    #[test]
    fn paging_inside_a_block() {
        let mut b = Block::new(1, String::new(), String::new());
        b.lines = (0..450).map(|i| Line::out(i.to_string())).collect();
        assert_eq!(b.visible().0.len(), PAGE_LINES);
        assert_eq!(b.visible().1, 250);
        b.show_more();
        b.show_more();
        assert_eq!(b.visible().1, 0);
    }

    #[test]
    fn the_rail_runs_from_the_opening_statement_to_the_end() {
        let open = TxnShown::Open { writes: 1, uncounted: false };
        let mk = |id: u64, txn: TxnShown| {
            let mut b = Block::new(id, String::new(), String::new());
            b.at = Some(BlockAt { txn, ..Default::default() });
            b
        };
        // BEGIN, UPDATE, a failing statement, ROLLBACK, SELECT.
        let blocks = vec![mk(1, TxnShown::Idle), mk(2, open), mk(3, open), mk(4, TxnShown::Failed), mk(5, TxnShown::Idle)];
        assert_eq!(
            rails(&blocks, TxnShown::Idle),
            [
                (TxnShown::Idle, open),
                (open, open),
                (open, TxnShown::Failed),
                (TxnShown::Failed, TxnShown::Idle),
                (TxnShown::Idle, TxnShown::Idle)
            ]
        );
        // The last block takes the terminal's transaction now; old blocks have none.
        let old = Block::new(6, String::new(), String::new());
        assert_eq!(rails(&[old], open), [(TxnShown::Idle, open)]);
    }

    #[test]
    fn statuses_follow_the_write_and_its_transaction() {
        // Phase 19, board "Query statuses".
        let open = TxnShown::Open { writes: 1, uncounted: false };
        let mk = |sql: &str, mark: Mark| {
            let mut b = Block::new(1, String::new(), sql.into());
            b.statements = vec![sql.into()];
            b.mark = mark;
            b
        };
        let update = mk("update t set a = 1", Mark::Ok);
        let select = mk("select 1", Mark::Ok);
        use TxnState::*;
        // Outside a transaction both autocommit; only the write has a bar.
        assert_eq!(txn_state(&update, true, TxnShown::Idle), (Some(Autocommitted), Some(WriteBar::Wrote)));
        assert_eq!(txn_state(&select, false, TxnShown::Idle), (Some(Autocommitted), None));
        // Inside your open transaction.
        assert_eq!(txn_state(&update, true, open), (Some(Uncommitted), Some(WriteBar::Wrote)));
        // 13 Dec: a read inside it carries the transaction's bar (no state word change).
        assert_eq!(txn_state(&select, false, open), (Some(InTransaction), Some(WriteBar::Span(SpanTone::Wrote))));
        assert_eq!(txn_state(&mk("begin", Mark::Ok), false, open).1, Some(WriteBar::Span(SpanTone::Wrote)), "BEGIN opens the bracket");
        assert_eq!(txn_state(&mk("select x", Mark::Error), false, TxnShown::Failed).1, Some(WriteBar::Span(SpanTone::Failed)));
        // PostgreSQL aborted it: earlier writes can't commit.
        assert_eq!(txn_state(&update, true, TxnShown::Failed), (Some(CantCommit), Some(WriteBar::Failed)));
        // Failed: a write keeps its bar, red.
        assert_eq!(txn_state(&mk("update t set a = 1", Mark::Error), true, open), (Some(Failed), Some(WriteBar::Failed)));
        assert_eq!(txn_state(&mk("select x", Mark::Error), false, TxnShown::Idle), (Some(Failed), None));
        // Ended: committed by you, rolled back, an agent's own commit.
        let ended = |b: &Block, committed: bool| {
            let mut b = b.clone();
            b.txn_end = Some(TxnEnd { committed, at: "17:43".into(), by: Some("you".into()) });
            b
        };
        assert_eq!(txn_state(&ended(&update, true), true, TxnShown::Idle), (Some(Committed), Some(WriteBar::Wrote)));
        assert_eq!(txn_state(&ended(&update, false), true, TxnShown::Idle), (Some(RolledBack), Some(WriteBar::RolledBack)));
        let mut agent = ended(&update, true);
        agent.run_by = RunBy::Agent;
        // Live QA (13 Dec): saved by your Commit, it says Committed.
        assert_eq!(txn_state(&agent, true, TxnShown::Idle).0, Some(Committed));
        agent.txn_end.as_mut().unwrap().by = Some("Jnana".into());
        assert_eq!(txn_state(&agent, true, TxnShown::Idle).0, Some(Autocommitted), "committed on Allow");
        // A read's In transaction line goes; COMMIT and ROLLBACK say how it ended.
        // 13 Dec: the bar stays on it, in the outcome's tone, through COMMIT or ROLLBACK.
        assert_eq!(txn_state(&ended(&select, true), false, TxnShown::Idle), (None, Some(WriteBar::Span(SpanTone::Wrote))));
        assert_eq!(txn_state(&ended(&mk("commit", Mark::Ok), true), false, TxnShown::Idle), (Some(Committed), Some(WriteBar::Span(SpanTone::Wrote))));
        assert_eq!(txn_state(&ended(&mk("rollback;", Mark::Ok), false), false, TxnShown::Idle), (Some(RolledBack), Some(WriteBar::Span(SpanTone::RolledBack))));
        // Outside a transaction a read has none.
        assert_eq!(txn_state(&select, false, TxnShown::Idle).1, None);
        // States the mark tells, and a client command that sent nothing.
        assert_eq!(txn_state(&mk("select 1", Mark::Running), false, open), (None, None));
        assert_eq!(txn_state(&Block::new(2, String::new(), "\\dt".into()), false, TxnShown::Idle), (None, None));
    }

    #[test]
    fn the_copy_formats_and_the_header_toggle() {
        // Phase 19: the result's copy split button.
        let mut b = Block::new(1, String::new(), "select id, note from orders where id < 3;".into());
        b.statements = vec![b.input.clone()];
        b.table = Some(Table { columns: vec!["id".into(), "note".into()], rows: vec![vec![Some("1".into()), Some("it's".into())], vec![Some("2".into()), None]] });
        let r = |f| CopyPart::Result(f);
        assert_eq!(CopyFormat::default(), CopyFormat::Tsv, "TSV is the default");
        assert_eq!(b.copy_with(r(CopyFormat::Tsv), true), "id\tnote\n1\tit's\n2\t");
        assert_eq!(b.copy_with(r(CopyFormat::Tsv), false), "1\tit's\n2\t", "without the header row");
        assert_eq!(b.copy_with(r(CopyFormat::Csv), false), "1,it's\n2,");
        assert_eq!(
            b.copy_with(r(CopyFormat::SqlInsert), true),
            "INSERT INTO orders (id, note) VALUES ('1', 'it''s');\nINSERT INTO orders (id, note) VALUES ('2', NULL);"
        );
        assert!(b.copy_with(r(CopyFormat::Json), false).contains("\"note\": null"), "JSON names its columns either way");
        assert!(b.copy_with(r(CopyFormat::Markdown), false).starts_with("| id | note |"), "a Markdown table keeps its header");
        assert_eq!(CopyFormat::ALL.len(), 6);
    }

    #[test]
    fn only_a_whole_rollback_ends_a_transaction() {
        assert!(is_txn_end("COMMIT"));
        assert!(is_txn_end(" rollback ; "));
        assert!(is_txn_end("end"));
        assert!(!is_txn_end("rollback to savepoint a"));
        assert!(!is_txn_end("begin"));
    }

    #[test]
    fn block_navigation() {
        assert_eq!(step_selection(None, 3, true), Some(2));
        assert_eq!(step_selection(Some(0), 3, true), Some(0));
        assert_eq!(step_selection(Some(1), 3, false), Some(2));
        assert_eq!(step_selection(Some(2), 3, false), Some(2));
        assert_eq!(step_selection(None, 0, true), None);
    }
}

#[cfg(test)]
mod show_as_tests {
    use super::*;

    fn t() -> Table {
        Table { columns: vec!["id".into(), "c".into()], rows: vec![vec![Some("1".into()), None], vec![Some("2".into()), Some("DE".into())], vec![Some("2".into()), None]] }
    }

    #[test]
    fn forms_of_a_result() {
        assert_eq!(t().to_raw(), "id|c\n1|\n2|DE\n2|");
        let json: serde_json::Value = serde_json::from_str(&t().to_json()).unwrap();
        assert_eq!(json[0]["c"], serde_json::Value::Null);
        assert_eq!(json[1]["c"], "DE");
        let s = t().summary();
        assert_eq!((s[0].distinct, s[0].nulls), (2, 0));
        assert_eq!((s[1].distinct, s[1].nulls), (1, 2));
        assert_eq!(ShowAs::parse("json"), Some(ShowAs::Json));
    }
}
