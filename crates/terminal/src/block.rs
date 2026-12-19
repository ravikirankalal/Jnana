//! A terminal's blocks: one per input, its statement and output, with a
//! gutter mark (decision 4). Plain data, serialised to keep a terminal's
//! blocks across restarts (decision 8), free of UI so the copy formats and
//! paging are tested on their own.
//!
//! Single responsibility: the block as data (its lines, marks, agent facts,
//! copy formats, paging, run timing). Children own one concept each:
//! - `transaction`: a transaction as its blocks show it (span, rails, margin
//!   state, write bar, the transaction line, joining BEGIN/end into a write);
//! - `join_tests`, `line_tests`, `tests`: the headless tests (joins, the
//!   transaction line, everything else).
//!
//! Not here: the live transaction's bookkeeping (`tab.rs`), drawing
//! (`tab/view.rs`), the prompt's `TxnShown` (`prompt.rs`).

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
    /// Run 8: what the user waited, from ↵ (an agent's: from when it was
    /// sent) to its last line on screen. Never only the server's time.
    #[serde(with = "millis", default)]
    pub elapsed: Duration,
    /// The server's own time for its statements (what Activity and the db
    /// log measure; fetching included), when one reached the server. The
    /// answers give it as `server_ms` beside `elapsed_ms`.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_millis")]
    pub server: Option<Duration>,
    /// Where the wait went, for the time's tooltip ("40 ms on the server ·
    /// 24.1 s fetching 7,000 rows"); `None` when there is nothing to add.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub took: Option<String>,
    /// Run 9: how long the app held the agent's call before it ran here
    /// (the user had a dialog open); part of `elapsed`.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_millis")]
    pub held: Option<Duration>,
    /// Run 8: a statement an agent asked you to run that you changed
    /// before Run: "edited and run by you".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edited: bool,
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
    /// Canvas P12–P14, TX4: the transaction control folded into this block,
    /// a one-write transaction of yours read as one block (its BEGIN, the
    /// COMMIT or ROLLBACK that ended it). Each is one of the input's lines,
    /// drawn muted with its note. Empty in blocks saved before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joined: Vec<JoinedLine>,
    /// The ids of the blocks folded into this one (its BEGIN's, its end's):
    /// a reader of the blocks after one of them still finds this block
    /// ([`Block::since`]), so the run that ended it answers with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folded: Vec<u64>,
    /// It ran with the terminal's Autocommit ticked: the session committed
    /// each statement by itself, and Jnana sent no COMMIT. A write that
    /// ends so draws [`Block::autocommit_note`] under its query. False in
    /// blocks saved before it (they get no such line).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub autocommit: bool,
    /// What the user decided on the card that asked about this agent's
    /// statement (boards WC, AN, 16 Dec): "Allowed · 18:40", "Always
    /// allowed · 18:41", "Denied · 18:42", "Not run · no answer". The card
    /// goes once answered and keeps nothing; the margin says this instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided: Option<String>,
}

/// A transaction-control line folded into a one-write block: its SQL as
/// the input shows it, and the note after it ("your Commit · 17:42:05",
/// "typed by you · 17:41:58", "rolled back by Jnana · left open 5 minutes ·
/// 17:47:00").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinedLine {
    pub sql: String,
    pub note: String,
    /// Who sent it. Jnana's own rollback (Auto-rollback, a lost session)
    /// was never sent by you, so it is not in the block's statements.
    #[serde(default)]
    pub by: LineBy,
}

/// Who sent a line of a block's query that isn't one of its own
/// statements (a joined BEGIN or end, a line Jnana added): you or an agent
/// on purpose (drawn as SQL), or Jnana on its own (drawn faded).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineBy {
    #[default]
    User,
    Agent,
    Jnana,
}

impl LineBy {
    /// "user", "agent", "jnana".
    pub fn word(self) -> &'static str {
        match self {
            LineBy::User => "user",
            LineBy::Agent => "agent",
            LineBy::Jnana => "jnana",
        }
    }
}

/// The `-- who · when` comment after a line of a block's query: its note
/// and who sent the line (canvas P8, P12–P14, P25, TX4, WR4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineNote {
    pub note: String,
    pub by: LineBy,
}

impl LineNote {
    /// Faded (muted, whole line) only when Jnana sent it on its own.
    pub fn faded(&self) -> bool {
        self.by == LineBy::Jnana
    }
}

/// The comment a noted line ends with: two spaces, `-- `, the note.
pub fn line_comment(note: &str) -> String {
    format!("  -- {note}")
}

/// What Jnana did with a line it sent for an agent, as its comment says:
/// "committed by Jnana" (its COMMIT after an allowed write), "rolled back
/// by Jnana" (a dry run's ROLLBACK, or ROLLBACK TO its savepoint), "dry
/// run by Jnana" (a dry run's BEGIN, preview SELECT, savepoint), else
/// "sent by Jnana".
pub fn jnana_line_note(text: &str, dry_run: bool) -> &'static str {
    let first = text.trim().trim_end_matches(';').split_whitespace().next().unwrap_or_default().to_ascii_uppercase();
    match first.as_str() {
        "COMMIT" => "committed by Jnana",
        "ROLLBACK" => "rolled back by Jnana",
        _ if dry_run => "dry run by Jnana",
        _ => "sent by Jnana",
    }
}

/// A line Jnana adds around a dry run: BEGIN, START TRANSACTION, ROLLBACK.
pub(crate) fn is_dry_run_wrapper(line: &str) -> bool {
    matches!(line.trim().trim_end_matches(';').to_uppercase().as_str(), "BEGIN" | "START TRANSACTION" | "ROLLBACK")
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
    /// BEGIN, preview SELECT and ROLLBACK, the COMMIT after an allowed
    /// write): drawn faded, with what Jnana did ([`jnana_line_note`]).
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
    /// The agent's Autocommit mode in this terminal when it ran (phase 19,
    /// canvas P8, P25, WR1–WR2): on, Jnana commits each write (its COMMIT
    /// says "committed by Jnana · Autocommit"); off, a write leaves the
    /// agent's own transaction open for it to end. `None` in blocks saved
    /// before it, and on the user's runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autocommit: Option<bool>,
}

/// Who ended a transaction by Jnana's COMMIT after the agent's write, under
/// the agent's Autocommit: "Jnana, on Qa19Bot's Autocommit".
pub fn autocommit_end_by(agent: &str) -> String {
    format!("Jnana, on {agent}'s Autocommit")
}

impl BlockAgent {
    /// It ran with the agent's Autocommit off: its write left the agent's
    /// own transaction open.
    pub fn manual_commit(&self) -> bool {
        self.autocommit == Some(false)
    }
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

mod transaction;
pub use transaction::{
    fades, find_block, join_jnana_rollback, join_txn_end, rails, txn_lines, txn_span, txn_state, LineTone, SpanTone, TxnLines, TxnSeg, TxnState, WriteBar,
};
#[cfg(test)]
use transaction::is_txn_end;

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
            server: None,
            took: None,
            held: None,
            edited: false,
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
            txn_end: None,
            agent_note: false,
            denied: false,
            joined: Vec::new(),
            folded: Vec::new(),
            autocommit: false,
            decided: None,
        }
    }

    /// The faded attribution line of a statement the agent asked you to
    /// run (board AN8): "-- written by Qa21Bot · run by you · 18:47:09",
    /// under the query, above its Autocommit line. Never part of its SQL
    /// (Copy leaves it out). None for every other block.
    pub fn assisted_note(&self) -> Option<String> {
        if self.run_by != RunBy::Assisted {
            return None;
        }
        let name = self.agent.as_ref()?.shown_name().to_string();
        // Run 8: changed in the prompt before Run: it says so.
        let ran = if self.edited { "edited and run by you" } else { "run by you" };
        Some(match self.finished {
            Some(at) => format!("-- written by {name} · {ran} · {}", at.format("%H:%M:%S")),
            None => format!("-- written by {name} · {ran}"),
        })
    }

    /// Whether the block is new since block `id` (a run's blocks after its
    /// start): its own id is later, or one folded into it is.
    pub fn since(&self, id: u64) -> bool {
        self.id > id || self.folded.iter().any(|f| *f > id)
    }

    /// The joined line `text` is (a line of its input), if it is one.
    pub fn joined_line(&self, text: &str) -> Option<&JoinedLine> {
        let t = text.trim();
        if t.is_empty() {
            return None;
        }
        self.joined.iter().find(|j| j.sql.trim() == t)
    }

    /// The `-- who · when` note on input line `li` (`text`), when it isn't
    /// one of the statements sent as typed: a joined BEGIN or end (its
    /// note, by whoever sent it), a line Jnana added for an agent (the
    /// COMMIT after an allowed write, a dry run's BEGIN, preview SELECT and
    /// ROLLBACK, and inside a transaction its savepoint lines).
    pub fn line_note(&self, li: usize, text: &str) -> Option<LineNote> {
        if let Some(j) = self.joined_line(text) {
            return Some(LineNote { note: j.note.clone(), by: j.by });
        }
        let agent = self.agent.as_ref()?;
        let last = self.input.split('\n').count().saturating_sub(1);
        let added = !text.trim().is_empty() && agent.added.iter().any(|l| l.trim() == text.trim());
        let wraps = agent.dry_run && (((li == 0 || li == last) && is_dry_run_wrapper(text)) || crate::tab::dry_undo::is_savepoint_line(text));
        if !(added || wraps) {
            return None;
        }
        let what = jnana_line_note(text, agent.dry_run);
        // Its COMMIT after the agent's write: why and when, like its
        // rollback ("committed by Jnana · Autocommit · 15:12:31").
        let note = match (what, agent.autocommit) {
            ("committed by Jnana", Some(true)) => match self.finished {
                Some(at) => format!("{what} · Autocommit · {}", at.format("%H:%M:%S")),
                None => format!("{what} · Autocommit"),
            },
            _ => what.to_string(),
        };
        Some(LineNote { note, by: LineBy::Jnana })
    }

    /// The comment-only end line of a write the session autocommitted
    /// (the terminal's Autocommit ticked, so no COMMIT was sent):
    /// "-- committed by Autocommit · 18:40:12", at its finish time. Drawn
    /// faded under the query where a joined COMMIT would be, for your
    /// writes and an agent's alike; never part of its SQL (Copy, the
    /// agent's answers). `state` and `writes` as the margin has them
    /// ([`txn_state`], [`Block::writes`]). None for reads, failures, a
    /// transaction someone ended (its own end line), a dry run, and blocks
    /// saved before the flag.
    pub fn autocommit_note(&self, state: Option<TxnState>, writes: bool) -> Option<String> {
        let jnana_lines = self.agent.as_ref().is_some_and(|a| a.dry_run || !a.added.is_empty());
        let shows = self.autocommit
            && writes
            && self.mark == Mark::Ok
            && state == Some(TxnState::Autocommitted)
            && self.txn_end.is_none()
            && self.joined.is_empty()
            && !jnana_lines;
        if !shows {
            return None;
        }
        Some(match self.finished {
            Some(at) => format!("-- committed by Autocommit · {}", at.format("%H:%M:%S")),
            None => "-- committed by Autocommit".to_string(),
        })
    }

    /// The input as the block draws it: each noted line followed by its
    /// `-- who · when` comment (Copy statement, so it pastes as runnable
    /// SQL; canvas P8, P12–P14, P25).
    pub fn input_with_notes(&self) -> String {
        self.input
            .split('\n')
            .enumerate()
            .map(|(li, text)| match self.line_note(li, text) {
                Some(n) => format!("{}{}", text.trim_end(), line_comment(&n.note)),
                None => text.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\n")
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

    /// Whether this block is only the COMMIT Jnana added after an agent's
    /// write (its Autocommit, or the user's Allow), alone because a read
    /// sat between it and the write (QA build 5: c136's `update …;
    /// select …;`). It is Autocommitted and named "Commit".
    pub fn jnanas_commit(&self) -> bool {
        let commit = |s: &str| s.trim().trim_end_matches(';').trim().eq_ignore_ascii_case("COMMIT");
        self.run_by == RunBy::Agent
            && self.agent.as_ref().is_some_and(|a| a.added.iter().any(|s| commit(s)))
            && !self.statements.is_empty()
            && self.statements.iter().all(|s| commit(s))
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
            CopyPart::Statement => self.input_with_notes().trim().to_string(),
            CopyPart::Result(f) => result(f),
            CopyPart::Both(f) => format!("{}\n\n{}", self.input_with_notes().trim(), result(f)),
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

mod opt_millis {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(d: &Option<Duration>, s: S) -> Result<S::Ok, S::Error> {
        match d {
            Some(d) => s.serialize_some(&(d.as_millis() as u64)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Duration>, D::Error> {
        Ok(Option::<u64>::deserialize(d)?.map(Duration::from_millis))
    }
}

/// Run 8: where a run's wait went, measured by the tab: the server's own
/// time, the wait before its first statement was sent (the connection,
/// opening a session), the time from each send to its answer arriving
/// (the server's, then fetching and decoding the rows), and the rest
/// (taking the rows in and showing them).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunTiming {
    pub server: Option<Duration>,
    pub before_send: Duration,
    pub answered: Duration,
    pub rows: usize,
    /// Run 9: the app held the agent's call this long before it came
    /// here, and why ("to close Preferences"); part of the wait.
    pub held: Option<(Duration, String)>,
}

/// A part of the wait worth naming: at least 0.5 s, or a quarter of it.
fn worth_naming(part: Duration, waited: Duration) -> bool {
    part >= Duration::from_millis(500) || (part >= Duration::from_millis(50) && part.as_secs_f64() >= waited.as_secs_f64() / 4.)
}

/// "7,000": thousands with commas.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl RunTiming {
    /// The time tooltip's words when the wait (`waited`) was more than the
    /// server's time: "40 ms on the server · 24.1 s fetching 7,000 rows ·
    /// 1.2 s showing them". `None` when the server's time is the wait (or
    /// nothing reached the server and nothing else is worth saying).
    pub fn words(&self, waited: Duration) -> Option<String> {
        // Run 9: a hold before the call comes first: "7.3 s waiting for
        // you to close Preferences".
        let held = self.held.as_ref().filter(|(d, _)| worth_naming(*d, waited)).map(|(d, why)| {
            let why = why.trim();
            let why = why.strip_prefix("waiting ").unwrap_or(why);
            let why = if why.starts_with("for ") { why.to_string() } else { format!("for you {why}") };
            format!("{} waiting {why}", crate::prompt::duration(*d))
        });
        let ran = waited.saturating_sub(self.held.as_ref().map(|(d, _)| *d).unwrap_or_default());
        let Some(server) = self.server else { return held };
        let gap = ran.saturating_sub(server);
        if !worth_naming(gap, waited) {
            return held.map(|h| format!("{h} · {} on the server", crate::prompt::duration(server)));
        }
        let waited = ran;
        let rows = match self.rows {
            0 => String::new(),
            1 => " 1 row".to_string(),
            n => format!(" {} rows", grouped(n)),
        };
        let fetching = self.answered.saturating_sub(server);
        let showing = waited.saturating_sub(self.before_send).saturating_sub(self.answered);
        let mut parts: Vec<String> = held.into_iter().collect();
        parts.push(format!("{} on the server", crate::prompt::duration(server)));
        if worth_naming(self.before_send, waited) {
            parts.push(format!("{} before it was sent", crate::prompt::duration(self.before_send)));
        }
        if worth_naming(fetching, waited) {
            parts.push(format!("{} fetching{rows}", crate::prompt::duration(fetching)));
        }
        if worth_naming(showing, waited) {
            let what = if self.rows > 0 { "showing the rows" } else { "showing the result" };
            parts.push(format!("{} {what}", crate::prompt::duration(showing)));
        }
        Some(parts.join(" · "))
    }
}

#[cfg(test)]
mod join_tests;
#[cfg(test)]
mod line_tests;
#[cfg(test)]
mod tests;

