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
                // Jnana's own COMMIT on its own block is Autocommitted, as
                // when it joins the write's block.
                let ends = b.statements.iter().any(|s| is_txn_end(s));
                ends.then_some(match end.committed {
                    true if b.jnanas_commit() => TxnState::Autocommitted,
                    true => TxnState::Committed,
                    false => TxnState::RolledBack,
                })
            }
            // An agent's write committed by Autocommit (Jnana's COMMIT on
            // Allow or on the agent's Autocommit) is Autocommitted. A COMMIT
            // someone sent is Committed: yours (live QA, 13 Dec: an older
            // agent write in your transaction), or the agent's own (QA Run 3,
            // C10/D6: with its Autocommit off it wrote, then sent `commit;`).
            // Never inside a transaction the agent began itself (canvas P14).
            Some(end) if end.committed && b.run_by == RunBy::Agent && committed_by_jnana(end) && !in_begun_txn(b) => Some(TxnState::Autocommitted),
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

/// The index of block `id` in `blocks`: the block with that id, else the
/// one it was folded into (canvas P12–P14: a joined BEGIN or end keeps
/// resolving, for Activity's links, annotate, show_as…).
pub fn find_block(blocks: &[Block], id: u64) -> Option<usize> {
    blocks.iter().position(|b| b.id == id).or_else(|| blocks.iter().position(|b| b.folded.contains(&id)))
}

/// Whether Jnana sent the COMMIT that ended the transaction ("Jnana", "Jnana,
/// on Qa19Bot's Autocommit", "Jnana, for Qa19Bot", "Jnana, under Always
/// allow …"): Autocommit's, not a COMMIT the user or the agent sent.
fn committed_by_jnana(end: &TxnEnd) -> bool {
    end.by.as_deref().is_some_and(|by| by == "Jnana" || by.starts_with("Jnana,") || by.starts_with("Jnana "))
}

/// Whether block `b` ran inside a transaction begun on purpose: one was
/// open at its prompt, or it holds the BEGIN itself (sent with it, or
/// joined to it).
fn in_begun_txn(b: &Block) -> bool {
    b.at.as_ref().is_some_and(|a| !a.txn.is_idle()) || b.statements.iter().any(|s| begins_txn(s.trim(), jnana_db::Engine::Postgres))
}

/// The transaction line's tone (phase 18 board TransactionLine, TL1–TL14):
/// ochre wherever it wrote, open or committed, however it was allowed; red
/// when it can't commit or failed; rose once rolled back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineTone {
    /// Open: ochre, its start dot a hollow ring.
    Open,
    /// Committed or autocommitted: ochre, solid dots.
    Saved,
    /// Can't commit, or a write failed: red.
    Failed,
    /// Rolled back (or a dry run): rose at 70 %.
    RolledBack,
}

/// One block's piece of its transaction's line (TL1–TL14): the line runs
/// unbroken from the block that opened the transaction to the one that
/// ended it, through reads and cards; 3 px on writes, 1.5 px on the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxnSeg {
    pub tone: LineTone,
    /// A write: the thick stretch.
    pub write: bool,
    /// This write failed (red, inside a transaction that still committed).
    pub failed: bool,
    /// The start dot: the transaction's first block.
    pub start: bool,
    /// The end dot: its last block, once it ended.
    pub end: bool,
    /// The transaction is still open: its start dot is a hollow ring and
    /// the line runs on into the prompt.
    pub open: bool,
    /// Its number in the tab ("transaction 1"); `None` for a write that is
    /// its own transaction (autocommitted, a dry run, a failed write).
    pub txn: Option<usize>,
    /// Which span: the index of its first block, unique in the tab.
    pub span: usize,
    /// What it says to assistive tech (TL14).
    pub label: String,
}

/// Every block's piece of the transaction line, and the open
/// transaction's number and tone for the prompt's tail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TxnLines {
    pub segs: Vec<Option<TxnSeg>>,
    /// The open transaction's number and tone, when one runs into the prompt.
    pub open: Option<(usize, LineTone)>,
    /// The number the next transaction gets (the prompt's, when the open
    /// one has no block yet).
    pub next: usize,
}

/// The transaction line over `blocks` (TL1–TL14): `states` is each block's
/// [`txn_state`], `now` the transaction at the prompt. A span starts at a
/// block whose prompt had no transaction (BEGIN, the first write, an
/// autocommitted write) and ends at the block after which none is open
/// (COMMIT, ROLLBACK, Jnana's rollback, an autocommitted write by itself).
/// Reads outside a transaction have no line; an agent's note never breaks
/// one.
pub fn txn_lines(blocks: &[Block], states: &[(Option<TxnState>, Option<WriteBar>)], now: TxnShown, engine: jnana_db::Engine) -> TxnLines {
    let at_open = |b: &Block| b.at.as_ref().is_some_and(|a| !a.txn.is_idle());
    let member = |i: usize| !blocks[i].agent_note && (states[i].1.is_some() || at_open(&blocks[i]));
    // Whether a transaction is still open after block `i`.
    let open_after = |i: usize| match (i + 1..blocks.len()).find(|&j| !blocks[j].agent_note) {
        Some(j) => at_open(&blocks[j]),
        None => !now.is_idle(),
    };
    let mut groups: Vec<(Vec<usize>, bool)> = Vec::new();
    let mut current: Option<Vec<usize>> = None;
    for i in 0..blocks.len() {
        if blocks[i].agent_note {
            continue;
        }
        if !member(i) {
            if let Some(g) = current.take() {
                groups.push((g, false));
            }
            continue;
        }
        match current.as_mut() {
            Some(g) if at_open(&blocks[i]) => g.push(i),
            _ => {
                if let Some(g) = current.take() {
                    groups.push((g, false));
                }
                current = Some(vec![i]);
            }
        }
        if !open_after(i) {
            groups.extend(current.take().map(|g| (g, false)));
        }
    }
    groups.extend(current.take().map(|g| (g, true)));

    let mut out = TxnLines { segs: vec![None; blocks.len()], open: None, next: 1 };
    for (g, open) in groups {
        let is_write = |i: usize| blocks[i].writes(engine) && matches!(states[i].1, Some(WriteBar::Wrote | WriteBar::RolledBack | WriteBar::Failed));
        let write_failed = |i: usize| is_write(i) && matches!(states[i].0, Some(TxnState::Failed | TxnState::CantCommit));
        let rolled_back = g.iter().any(|&i| blocks[i].txn_end.as_ref().is_some_and(|e| !e.committed) || matches!(states[i].1, Some(WriteBar::RolledBack | WriteBar::Span(SpanTone::RolledBack))));
        let committed = g.iter().any(|&i| blocks[i].txn_end.as_ref().is_some_and(|e| e.committed));
        let failed = g.iter().any(|&i| write_failed(i) || matches!(states[i].1, Some(WriteBar::Span(SpanTone::Failed)))) || (open && now == TxnShown::Failed);
        let tone = if rolled_back {
            LineTone::RolledBack
        } else if committed {
            LineTone::Saved
        } else if failed {
            LineTone::Failed
        } else if open {
            LineTone::Open
        } else {
            LineTone::Saved
        };
        let begins = |i: usize| blocks[i].statements.iter().any(|s| begins_txn(s.trim(), engine));
        let own = g.len() == 1 && !open && !begins(g[0]);
        let txn = (!own).then(|| {
            out.next += 1;
            out.next - 1
        });
        if open {
            out.open = txn.map(|n| (n, tone));
        }
        let writes = g.iter().filter(|&&i| is_write(i)).count();
        let last = g.len() - 1;
        let mut nth = 0;
        for (k, &i) in g.iter().enumerate() {
            let write = is_write(i);
            nth += usize::from(write);
            let failed = write_failed(i);
            let end = k == last && !open;
            let label = match txn {
                None => match (failed, tone) {
                    (true, _) | (_, LineTone::Failed) => "Write, failed".to_string(),
                    (_, LineTone::RolledBack) => "Write, rolled back".to_string(),
                    _ => "Write, autocommitted".to_string(),
                },
                Some(n) => {
                    let state = match tone {
                        _ if failed => "failed",
                        LineTone::Open => "uncommitted",
                        LineTone::Saved => "committed",
                        LineTone::RolledBack => "rolled back",
                        LineTone::Failed => "can\u{2019}t commit",
                    };
                    let ends = end && blocks[i].statements.iter().any(|s| is_txn_end(s));
                    let count = if writes == 1 { "1 write".to_string() } else { format!("{writes} writes") };
                    if write {
                        format!("Write {nth} of {writes} in transaction {n}, {state}{}", if ends { ", ends it" } else { "" })
                    } else if begins(i) && k == 0 {
                        format!("Starts transaction {n}")
                    } else if end {
                        let how = match tone {
                            LineTone::RolledBack => "rolled back",
                            LineTone::Failed => "failed",
                            _ => "committed",
                        };
                        format!("Ends transaction {n}, {how}, {count}")
                    } else {
                        let state = match tone {
                            LineTone::Open => "open",
                            LineTone::Saved => "committed",
                            LineTone::RolledBack => "rolled back",
                            LineTone::Failed => "failed",
                        };
                        format!("Read in transaction {n}, {state}")
                    }
                }
            };
            out.segs[i] = Some(TxnSeg { tone, write, failed, start: k == 0, end, open, txn, span: g[0], label });
        }
    }
    out
}

/// Canvas P11 (13 Dec): whether a block's body fades because its
/// transaction rolled back. Every block of it (BEGIN, reads, writes, the
/// ROLLBACK itself), so undone data never looks live; `bar` is its side bar
/// from [`txn_state`]. Committed transactions don't fade.
pub fn fades(b: &Block, bar: Option<WriteBar>) -> bool {
    matches!(bar, Some(WriteBar::RolledBack | WriteBar::Span(SpanTone::RolledBack))) || (b.mark == Mark::Ok && b.txn_end.as_ref().is_some_and(|e| !e.committed))
}

/// BEGIN (alone, WORK, TRANSACTION, ISOLATION…) or START TRANSACTION: a
/// statement that opens a transaction on purpose. Never on Oracle, where
/// BEGIN opens a PL/SQL block.
fn begins_txn(statement: &str, engine: jnana_db::Engine) -> bool {
    if engine == jnana_db::Engine::Oracle {
        return false;
    }
    let words: Vec<String> = statement.split_whitespace().take(2).map(|w| w.trim_end_matches(';').to_ascii_uppercase()).collect();
    match (words.first().map(String::as_str), words.get(1).map(String::as_str)) {
        (Some("BEGIN"), None | Some("" | "WORK" | "TRANSACTION" | "ISOLATION" | "READ")) => true,
        (Some("START"), Some("TRANSACTION")) => true,
        _ => false,
    }
}

/// Who a block's one-write transaction belongs to, for joining it (canvas
/// P12–P14): you, or one agent by its name.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Owner {
    You,
    Agent(String),
}

/// A finished block that can be part of a joined one-write transaction,
/// and whose it is: never a failure, a dry run, a denied or note block,
/// one Jnana added to or sent, the settings sheet's, or one already joined.
fn owner(b: &Block) -> Option<Owner> {
    if b.mark != Mark::Ok || b.from_settings || b.denied || b.agent_note || !b.joined.is_empty() {
        return None;
    }
    match (b.run_by, b.agent.as_ref()) {
        (RunBy::You | RunBy::Assisted, None) => Some(Owner::You),
        (RunBy::Agent, Some(a)) if !a.dry_run && a.added.is_empty() && a.sent_by.is_none() => Some(Owner::Agent(a.shown_name().to_string())),
        _ => None,
    }
}

impl Owner {
    fn line_by(&self) -> LineBy {
        match self {
            Owner::You => LineBy::User,
            Owner::Agent(_) => LineBy::Agent,
        }
    }
}

/// The note after a joined BEGIN: "typed by you · 17:41:58", "sent by
/// Qa19Bot · 17:41:58".
fn begin_note(owner: &Owner, at: Option<chrono::DateTime<chrono::Local>>) -> String {
    let who = match owner {
        Owner::You => "typed by you".to_string(),
        Owner::Agent(name) => format!("sent by {name}"),
    };
    match at {
        Some(t) => format!("{who} · {}", t.format("%H:%M:%S")),
        None => who,
    }
}

/// Canvas P12–P14, TX4: the one-write transaction (yours, or one agent's)
/// that ends right after block index `upto` (exclusive): its write's index,
/// its BEGIN block's when one was sent just before it, and whose it is. The
/// write block holds exactly one write, or a BEGIN and one write sent
/// together. `None` for anything else, which stays as separate blocks: a
/// failure, a read or a second write in between, a BEGIN with no write,
/// someone else's block in between, a write already joined.
///
/// `last_write` (QA P20-9, the user's rule for a COMMIT or ROLLBACK): the
/// transaction may hold earlier writes too; the end joins the block of the
/// last write when it directly follows it, nothing run between, typed in
/// the same entry or the next. Jnana's own rollback (TX4) keeps the
/// one-write rule.
fn one_write_txn(blocks: &[Block], upto: usize, engine: jnana_db::Engine, last_write: bool) -> Option<(Option<usize>, usize, Owner)> {
    let idle_at = |b: &Block| b.at.as_ref().is_some_and(|a| a.txn.is_idle());
    let w = upto.checked_sub(1)?;
    let write = blocks.get(w)?;
    let who = owner(write)?;
    let writes = |s: &String| jnana_db::safety::is_write(s, engine);
    match write.statements.as_slice() {
        // The write opened it (Confirm commits on), or a BEGIN before it.
        [one] if writes(one) => {}
        // A BEGIN and the write sent together (an agent's `begin; update …`).
        [begin, one] if begins_txn(begin.trim(), engine) && writes(one) => return idle_at(write).then_some((None, w, who)),
        _ => return None,
    }
    if idle_at(write) {
        return Some((None, w, who));
    }
    let begin = w.checked_sub(1).and_then(|b| blocks.get(b));
    let one_begin = |begin: &Block| matches!(begin.statements.as_slice(), [s] if begins_txn(s.trim(), engine));
    if let Some(begin) = begin
        && owner(begin).as_ref() == Some(&who)
        && idle_at(begin)
        && one_begin(begin)
    {
        return Some((Some(w - 1), w, who));
    }
    // A later write of an open transaction: its end joins it, with no
    // BEGIN to fold (that sits with the first write).
    last_write.then_some((None, w, who))
}

/// For a write block that holds its own BEGIN (sent with it): that BEGIN's
/// input line, joined muted with `note`.
fn join_inline_begin(write: &mut Block, engine: jnana_db::Engine, who: &Owner) {
    let Some(begin) = write.statements.first().filter(|s| write.statements.len() == 2 && begins_txn(s.trim(), engine)).cloned() else { return };
    // Only when it is a line of its own in the input (its note after it).
    if write.input.lines().any(|l| l.trim() == begin.trim()) {
        let note = begin_note(who, write.finished);
        write.joined.insert(0, JoinedLine { sql: begin.trim().to_string(), note, by: who.line_by() });
    }
}

/// Folds the end of a one-write transaction (the block at `end_ix`, your
/// COMMIT or ROLLBACK, typed or the Commit bar's) into its write's block:
/// its SQL becomes the write's last input line (`note` after it), its
/// statement and output follow the write's, and a BEGIN you typed just
/// before the write joins as its first line ("typed by you · its time"). The
/// write keeps its margin (who, time, run time). Returns the joined
/// block's id and the ids of the blocks folded into it; `None` (nothing
/// changed) when it isn't such a transaction.
pub fn join_txn_end(blocks: &mut Vec<Block>, end_ix: usize, note: &str, engine: jnana_db::Engine) -> Option<(u64, Vec<u64>)> {
    let end = blocks.get(end_ix)?;
    let open_at = end.at.as_ref().is_some_and(|a| !a.txn.is_idle());
    if !open_at || end.statements.len() != 1 || !is_txn_end(&end.statements[0]) {
        return None;
    }
    let end_owner = owner(end)?;
    let (begin, w, who) = one_write_txn(blocks, end_ix, engine, true)?;
    // The same hands began, wrote and ended it (you, or that one agent).
    if who != end_owner {
        return None;
    }
    let end = blocks.remove(end_ix);
    let mut folded = vec![end.id];
    join_inline_begin(&mut blocks[w], engine, &who);
    let write = &mut blocks[w];
    write.input = format!("{}\n{}", write.input.trim_end(), end.input.trim());
    write.statements.extend(end.statements);
    write.lines.extend(end.lines);
    write.ran_as.extend(end.ran_as);
    write.joined.push(JoinedLine { sql: end.input.trim().to_string(), note: note.to_string(), by: who.line_by() });
    if end.txn_end.is_some() {
        write.txn_end = end.txn_end;
    }
    write.folded.push(end.id);
    if let Some(b) = begin {
        folded.push(fold_begin(blocks, b, &who));
        return Some((blocks[b].id, folded));
    }
    Some((blocks[w].id, folded))
}

/// Folds the BEGIN block at `b` into the write block after it (its first
/// line, "typed by you · its time" or "sent by … · its time"); the BEGIN's id.
fn fold_begin(blocks: &mut Vec<Block>, b: usize, who: &Owner) -> u64 {
    let begin = blocks.remove(b);
    let write = &mut blocks[b];
    write.folded.push(begin.id);
    write.input = format!("{}\n{}", begin.input.trim(), write.input);
    write.statements.insert(0, begin.statements[0].clone());
    let mut lines = begin.lines;
    lines.append(&mut write.lines);
    write.lines = lines;
    write.joined.insert(0, JoinedLine { sql: begin.input.trim().to_string(), note: begin_note(who, begin.finished), by: who.line_by() });
    // The transaction opened at the BEGIN's prompt.
    write.at = begin.at;
    begin.id
}

/// TX4: Jnana's own rollback (Auto-rollback, a lost session) of a
/// one-write transaction of yours, the last block(s): `ROLLBACK;` joins the
/// write as a faded last line, `note` after it ("rolled back by Jnana ·
/// left open 5 minutes · 17:47:00"), with a BEGIN you typed before it as its first
/// line. Not one of its statements (you didn't send it). The joined
/// block's id and the BEGIN's id when it folded one.
pub fn join_jnana_rollback(blocks: &mut Vec<Block>, note: &str, out: Vec<Line>, engine: jnana_db::Engine) -> Option<(u64, Option<u64>)> {
    let (begin, w, who) = one_write_txn(blocks, blocks.len(), engine, false)?;
    join_inline_begin(&mut blocks[w], engine, &who);
    let write = &mut blocks[w];
    write.input = format!("{}\nROLLBACK;", write.input.trim_end());
    // QA Run 3, B9: its result follows the write's, as a typed or the
    // bar's ROLLBACK's does (`out`: the client's own words for it).
    write.lines.extend(out);
    write.joined.push(JoinedLine { sql: "ROLLBACK;".into(), note: note.to_string(), by: LineBy::Jnana });
    match begin {
        Some(b) => {
            let folded = fold_begin(blocks, b, &who);
            Some((blocks[b].id, Some(folded)))
        }
        None => Some((blocks[w].id, None)),
    }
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
mod timing_tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Run 8: 40 ms on the server, 24 s in all: the tooltip says where
    /// the rest went, by name and size.
    #[test]
    fn a_long_wait_says_where_it_went() {
        let t = RunTiming { server: Some(ms(40)), before_send: ms(10), answered: ms(24_140), rows: 7000, held: None };
        assert_eq!(t.words(ms(24_300)).as_deref(), Some("40 ms on the server · 24.1 s fetching 7,000 rows"));
        let t = RunTiming { server: Some(ms(40)), before_send: ms(5), answered: ms(60), rows: 7000, held: None };
        assert_eq!(t.words(ms(3_065)).as_deref(), Some("40 ms on the server · 3.0 s showing the rows"));
        let t = RunTiming { server: Some(ms(40)), before_send: ms(2_000), answered: ms(45), rows: 1, held: None };
        assert_eq!(t.words(ms(2_050)).as_deref(), Some("40 ms on the server · 2.0 s before it was sent"));
    }

    /// Run 9: a call the app held while you had Preferences open: the
    /// hold comes first, and is part of the wait.
    #[test]
    fn a_held_call_says_what_it_waited_for() {
        let held = Some((ms(7_300), "to close Preferences".to_string()));
        let t = RunTiming { server: Some(ms(6)), before_send: ms(1), answered: ms(8), rows: 3, held: held.clone() };
        assert_eq!(t.words(ms(7_312)).as_deref(), Some("7.3 s waiting for you to close Preferences · 6 ms on the server"));
        let t = RunTiming { server: Some(ms(6)), before_send: ms(1), answered: ms(2_008), rows: 7000, held };
        assert_eq!(t.words(ms(9_312)).as_deref(), Some("7.3 s waiting for you to close Preferences · 6 ms on the server · 2.0 s fetching 7,000 rows"));
        let t = RunTiming { held: Some((ms(7_300), "waiting for you to close Preferences".into())), ..RunTiming::default() };
        assert_eq!(t.words(ms(7_300)).as_deref(), Some("7.3 s waiting for you to close Preferences"), "no server time (a client command): the hold alone");
    }

    /// When the server's time is the wait, or nothing reached the server,
    /// there is nothing to add.
    #[test]
    fn a_wait_that_is_the_server_s_time_adds_nothing() {
        let t = RunTiming { server: Some(ms(40)), before_send: ms(1), answered: ms(42), rows: 3, held: None };
        assert_eq!(t.words(ms(48)), None);
        assert_eq!(RunTiming::default().words(ms(5_000)), None, "a client command: its time is the wait");
        assert_eq!(grouped(7000), "7,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(grouped(999), "999");
    }

    /// The server's time is kept with the block and read back.
    #[test]
    fn a_block_keeps_its_server_time() {
        let mut b = Block::new(1, "shop=#".into(), "select 1;".into());
        b.elapsed = ms(24_300);
        b.server = Some(ms(40));
        b.took = Some("40 ms on the server · 24.1 s fetching 7,000 rows".into());
        let back: Block = serde_json::from_str(&serde_json::to_string(&b).expect("saves")).expect("reads");
        assert_eq!((back.elapsed, back.server, back.took), (ms(24_300), Some(ms(40)), b.took.clone()));
        let old: Block = serde_json::from_str(&serde_json::to_string(&Block::new(2, "p".into(), "x".into())).expect("saves")).expect("reads");
        assert_eq!(old.server, None);
    }
}

#[cfg(test)]
mod join_tests {
    use super::*;
    use jnana_db::Engine;

    const PG: Engine = Engine::Postgres;

    /// A finished block of yours: `sql`, the transaction at its prompt
    /// (`open`), its output tag.
    fn blk(id: u64, sql: &str, open: bool, tag: &str) -> Block {
        let mut b = Block::new(id, "shop=>".into(), sql.into());
        b.mark = Mark::Ok;
        b.statements = vec![sql.into()];
        b.lines = vec![Line::out(tag)];
        b.at = Some(BlockAt { user: "u".into(), database: "shop".into(), schema: None, txn: if open { TxnShown::Open { writes: 1, uncounted: false } } else { TxnShown::Idle } });
        b
    }

    fn ended(mut blocks: Vec<Block>, committed: bool) -> Vec<Block> {
        let end = TxnEnd { committed, at: "17:42".into(), by: Some("you".into()) };
        for b in &mut blocks {
            b.txn_end = Some(end.clone());
        }
        blocks
    }

    /// The bar's Commit: highlighted (yours), its comment in the copy.
    #[test]
    fn a_joined_commit_copies_with_its_comment() {
        let mut blocks = ended(vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "commit;", true, "COMMIT")], true);
        join_txn_end(&mut blocks, 1, "your Commit · 16:12:40", PG).expect("joined");
        let b = &blocks[0];
        let n = b.line_note(1, "commit;").expect("noted");
        assert_eq!((n.by, n.faded()), (LineBy::User, false));
        assert!(b.line_note(0, "update t set a = 1 where id = 1;").is_none());
        assert_eq!(b.copy(CopyPart::Statement), "update t set a = 1 where id = 1;\ncommit;  -- your Commit · 16:12:40");
        assert!(b.copy(CopyPart::Both(CopyFormat::Text)).starts_with("update t set a = 1 where id = 1;\ncommit;  -- your Commit · 16:12:40\n\n"));
    }

    /// Lines Jnana sent for an agent say what it did, and fade.
    #[test]
    fn jnanas_lines_for_an_agent_say_what_it_did() {
        let mut b = agent(blk(1, "update t set a = 1 where id = 1;\nCOMMIT;", false, "UPDATE 1"), "Qa19Bot");
        b.agent.as_mut().unwrap().added = vec!["COMMIT;".into()];
        let n = b.line_note(1, "COMMIT;").expect("noted");
        assert_eq!((n.note.as_str(), n.by, n.faded()), ("committed by Jnana", LineBy::Jnana, true));
        assert_eq!(b.copy(CopyPart::Statement), "update t set a = 1 where id = 1;\nCOMMIT;  -- committed by Jnana");
        // Under the agent's Autocommit: the reason and when.
        b.finished = Some(chrono::Local::now());
        let at = b.finished.unwrap().format("%H:%M:%S").to_string();
        b.agent.as_mut().unwrap().autocommit = Some(true);
        assert_eq!(b.line_note(1, "COMMIT;").unwrap().note, format!("committed by Jnana · Autocommit · {at}"));
        assert_eq!(b.copy(CopyPart::Statement), format!("update t set a = 1 where id = 1;\nCOMMIT;  -- committed by Jnana · Autocommit · {at}"));
        assert_eq!(autocommit_end_by("Qa19Bot"), "Jnana, on Qa19Bot's Autocommit");
        assert!(!b.agent.as_ref().unwrap().manual_commit());

        let mut dry = agent(blk(2, "BEGIN;\ndelete from t where id = 2;\nROLLBACK;", false, "DELETE 1"), "Qa19Bot");
        dry.agent.as_mut().unwrap().dry_run = true;
        assert_eq!(dry.input_with_notes(), "BEGIN;  -- dry run by Jnana\ndelete from t where id = 2;\nROLLBACK;  -- rolled back by Jnana");
        assert!(dry.line_note(1, "delete from t where id = 2;").is_none(), "the agent's own statement has no comment");
        assert_eq!(jnana_line_note("SELECT * FROM t WHERE id = 2;", true), "dry run by Jnana");
        assert_eq!(jnana_line_note("ROLLBACK TO SAVEPOINT jnana_dry;", true), "rolled back by Jnana");
    }

    /// Phase 19: with its Autocommit off, the agent's write left its own
    /// transaction open; its COMMIT joins the write as one block, highlighted
    /// ("sent by"), and no Jnana COMMIT is in it.
    #[test]
    fn a_manual_commit_agents_commit_joins_its_write() {
        let mut write = agent(blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), "Qa19Bot");
        write.agent.as_mut().unwrap().autocommit = Some(false);
        let mut commit = agent(blk(2, "COMMIT;", true, "COMMIT"), "Qa19Bot");
        commit.agent.as_mut().unwrap().autocommit = Some(false);
        let mut blocks = ended(vec![write, commit], true);
        assert_eq!(join_txn_end(&mut blocks, 1, "sent by Qa19Bot · 16:31:00", PG), Some((1, vec![2])));
        let b = &blocks[0];
        let n = b.line_note(1, "COMMIT;").expect("noted");
        assert_eq!((n.by, n.faded()), (LineBy::Agent, false));
        assert_eq!(b.copy(CopyPart::Statement), "update t set a = 1 where id = 1;\nCOMMIT;  -- sent by Qa19Bot · 16:31:00");
        assert!(b.agent.as_ref().unwrap().manual_commit());
        assert_eq!(txn_state(b, b.writes(PG), TxnShown::Idle).0, Some(TxnState::Committed));
    }

    /// A folded block's id still finds a block: the one it was folded into.
    #[test]
    fn a_folded_id_finds_the_block_it_joined() {
        let mut blocks = ended(vec![blk(1, "select 1;", false, "1 row"), blk(2, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(3, "COMMIT;", true, "COMMIT")], true);
        assert_eq!(join_txn_end(&mut blocks, 2, "your Commit · 17:42:05", PG), Some((2, vec![3])));
        assert_eq!(find_block(&blocks, 1), Some(0));
        assert_eq!(find_block(&blocks, 2), Some(1));
        assert_eq!(find_block(&blocks, 3), Some(1), "the folded COMMIT resolves to the write's block");
        assert_eq!(find_block(&blocks, 4), None);
    }

    /// Autocommit unticked: the write, then the bar's Commit: one block.
    #[test]
    fn the_bars_commit_joins_the_one_write() {
        let mut blocks = ended(vec![blk(1, "update t set a = a + 1 where id = 1;", false, "UPDATE 1"), blk(2, "COMMIT;", true, "COMMIT")], true);
        assert_eq!(join_txn_end(&mut blocks, 1, "your Commit · 17:42:05", PG), Some((1, vec![2])));
        assert_eq!(blocks.len(), 1);
        let b = &blocks[0];
        assert_eq!(b.input, "update t set a = a + 1 where id = 1;\nCOMMIT;");
        assert_eq!(b.statements.len(), 2, "the COMMIT is one of its statements");
        assert_eq!(b.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["UPDATE 1", "COMMIT"]);
        assert_eq!(b.joined_line("COMMIT;").map(|j| j.note.as_str()), Some("your Commit · 17:42:05"));
        assert!(b.joined_line("update t set a = a + 1 where id = 1;").is_none());
        assert_eq!(txn_state(b, b.writes(PG), TxnShown::Idle).0, Some(TxnState::Committed));
        assert!(!fades(b, txn_state(b, true, TxnShown::Idle).1), "committed: never faded");
    }

    /// Live check: the waiting bar's Roll back ends the one write as one
    /// block, `ROLLBACK;  -- your Roll back · time`, highlighted (yours).
    #[test]
    fn the_bars_roll_back_joins_the_one_write() {
        let mut blocks = ended(vec![blk(1, "update t set a = 4 where id = 4;", false, "UPDATE 1"), blk(2, "ROLLBACK;", true, "ROLLBACK")], false);
        assert_eq!(join_txn_end(&mut blocks, 1, "your Roll back · 19:05:58", PG), Some((1, vec![2])));
        assert_eq!(blocks.len(), 1);
        let b = &blocks[0];
        assert_eq!(b.copy(CopyPart::Statement), "update t set a = 4 where id = 4;\nROLLBACK;  -- your Roll back · 19:05:58");
        assert!(b.line_note(1, "ROLLBACK;").is_some_and(|n| n.by == LineBy::User && !n.faded()));
        assert_eq!(txn_state(b, b.writes(PG), TxnShown::Idle).0, Some(TxnState::RolledBack));
    }

    /// A typed ROLLBACK joins too, and the block reads Rolled back, faded.
    #[test]
    fn a_typed_rollback_joins_and_fades() {
        let mut blocks = ended(vec![blk(4, "delete from t where id = 9;", false, "DELETE 1"), blk(5, "rollback;", true, "ROLLBACK")], false);
        assert_eq!(join_txn_end(&mut blocks, 1, "typed by you · 17:43:00", PG), Some((4, vec![5])));
        let b = &blocks[0];
        assert_eq!(b.joined[0].note, "typed by you · 17:43:00");
        assert_eq!(b.joined[0].by, LineBy::User);
        assert_eq!(b.input_with_notes(), "delete from t where id = 9;\nrollback;  -- typed by you · 17:43:00");
        let (state, bar) = txn_state(b, b.writes(PG), TxnShown::Idle);
        assert_eq!((state, bar), (Some(TxnState::RolledBack), Some(WriteBar::RolledBack)));
        assert!(fades(b, bar));
    }

    /// Autocommit ticked: a typed BEGIN, one write, its end: one block.
    #[test]
    fn begin_write_commit_join_as_one_block() {
        let mut begin = blk(7, "begin;", false, "BEGIN");
        begin.finished = Some(chrono::Local::now());
        let mut blocks = ended(vec![blk(6, "select 1;", false, "1 row"), begin, blk(8, "update t set a = 2 where id = 1;", true, "UPDATE 1"), blk(9, "commit;", true, "COMMIT")], true);
        blocks[0].txn_end = None;
        assert_eq!(join_txn_end(&mut blocks, 3, "your Commit · 17:44:00", PG), Some((8, vec![9, 7])));
        assert_eq!(blocks.iter().map(|b| b.id).collect::<Vec<_>>(), [6, 8]);
        let b = &blocks[1];
        assert_eq!(b.input, "begin;\nupdate t set a = 2 where id = 1;\ncommit;");
        assert_eq!(b.statements, ["begin;", "update t set a = 2 where id = 1;", "commit;"]);
        assert_eq!(b.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["BEGIN", "UPDATE 1", "COMMIT"]);
        assert!(b.joined[0].note.starts_with("typed by you · "), "{}", b.joined[0].note);
        assert_eq!(b.joined[1].sql, "commit;");
        assert!(b.at.as_ref().is_some_and(|a| a.txn.is_idle()), "it opened at the BEGIN's prompt");
        assert_eq!(txn_state(b, b.writes(PG), TxnShown::Idle).0, Some(TxnState::Committed));
    }

    /// TX4: Jnana's own rollback after one write joins as a muted line,
    /// never one of the statements the user sent.
    #[test]
    fn jnanas_auto_rollback_joins_the_one_write() {
        let mut blocks = ended(vec![blk(3, "update t set a = 3 where id = 1;", false, "UPDATE 1")], false);
        let note = "rolled back by Jnana · left open 5 minutes · 17:47:00";
        assert_eq!(join_jnana_rollback(&mut blocks, note, vec![Line::out("ROLLBACK")], PG), Some((3, None)));
        let b = &blocks[0];
        assert_eq!(b.input, "update t set a = 3 where id = 1;\nROLLBACK;");
        // QA Run 3, B9: the output says UPDATE 1, then ROLLBACK.
        assert_eq!(b.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["UPDATE 1", "ROLLBACK"]);
        assert_eq!(b.statements.len(), 1, "the user didn't send it");
        assert!(b.joined_line("ROLLBACK;").is_some_and(|j| j.by == LineBy::Jnana && j.note == note));
        assert!(b.line_note(1, "ROLLBACK;").is_some_and(|n| n.faded()), "Jnana's own: faded");
        assert_eq!(b.copy(CopyPart::Statement), "update t set a = 3 where id = 1;\nROLLBACK;  -- rolled back by Jnana · left open 5 minutes · 17:47:00");
        assert_eq!(txn_state(b, b.writes(PG), TxnShown::Idle).0, Some(TxnState::RolledBack));
        // With a typed BEGIN before it, that joins too.
        let mut blocks = ended(vec![blk(1, "begin;", false, "BEGIN"), blk(2, "update t set a = 3 where id = 1;", true, "UPDATE 1")], false);
        assert_eq!(join_jnana_rollback(&mut blocks, note, vec![Line::out("ROLLBACK")], PG), Some((2, Some(1))));
        assert_eq!(blocks[0].input, "begin;\nupdate t set a = 3 where id = 1;\nROLLBACK;");
    }

    /// QA P20-9 (the user's rule): a COMMIT or ROLLBACK that directly
    /// follows the transaction's last write joins that write's block,
    /// however many writes came before it; the earlier writes and a BEGIN
    /// stay their own blocks.
    #[test]
    fn an_end_joins_the_last_write_whatever_came_before() {
        let mut two = vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "update t set a = 2 where id = 2;", true, "UPDATE 1"), blk(3, "commit;", true, "COMMIT")];
        assert_eq!(join_txn_end(&mut two, 2, "your Commit · 23:27:51", PG), Some((2, vec![3])));
        assert_eq!(two.len(), 2, "the first write keeps its block");
        assert_eq!(two[1].input, "update t set a = 2 where id = 2;\ncommit;");
        let mut begun = vec![blk(1, "begin;", false, "BEGIN"), blk(2, "update t set a = 1 where id = 1;", true, "UPDATE 1"), blk(3, "update t set a = 2 where id = 2;", true, "UPDATE 1"), blk(4, "rollback;", true, "ROLLBACK")];
        assert_eq!(join_txn_end(&mut begun, 3, "your Roll back · 23:28:00", PG), Some((3, vec![4])));
        assert_eq!(begun.len(), 3, "the BEGIN stays with the first write's place");
        assert!(begun[2].joined_line("rollback;").is_some());
    }

    /// Anything else stays as separate blocks: a read or nothing between.
    #[test]
    fn an_end_after_anything_but_a_write_never_joins() {
        let cases: Vec<(&str, Vec<Block>)> = vec![
            ("a read in between", vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "select * from t;", true, "1 row"), blk(3, "commit;", true, "COMMIT")]),
            ("BEGIN with nothing", vec![blk(1, "begin;", false, "BEGIN"), blk(2, "commit;", true, "COMMIT")]),
            ("a read after two writes", vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "update t set a = 2 where id = 2;", true, "UPDATE 1"), blk(3, "select 1;", true, "1 row"), blk(4, "commit;", true, "COMMIT")]),
        ];
        for (why, mut blocks) in cases {
            let before = blocks.clone();
            let end = blocks.len() - 1;
            assert_eq!(join_txn_end(&mut blocks, end, "typed", PG), None, "{why}");
            assert_eq!(blocks, before, "{why}: nothing changed");
        }
        // A failed write.
        let mut failed = vec![blk(1, "update t set a = 'x' where id = 1;", false, "ERROR"), blk(2, "rollback;", true, "ROLLBACK")];
        failed[0].mark = Mark::Error;
        assert_eq!(join_txn_end(&mut failed, 1, "typed", PG), None, "a failure");
        // An agent's write.
        let mut agent = vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "commit;", true, "COMMIT")];
        agent[0].run_by = RunBy::Agent;
        assert_eq!(join_txn_end(&mut agent, 1, "typed", PG), None, "an agent's block");
        // The end isn't a COMMIT or ROLLBACK (a savepoint's rollback).
        let mut to = vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "rollback to savepoint a;", true, "ROLLBACK")];
        assert_eq!(join_txn_end(&mut to, 1, "typed", PG), None);
        // Autocommit ticked, no BEGIN: the write committed by itself.
        let mut idle = vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "commit;", false, "WARNING")];
        assert_eq!(join_txn_end(&mut idle, 1, "typed", PG), None, "no transaction was open at the COMMIT");
        // Jnana's rollback after two writes stays apart.
        let mut two = vec![blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), blk(2, "update t set a = 2 where id = 2;", true, "UPDATE 1")];
        assert_eq!(join_jnana_rollback(&mut two, "by Jnana", Vec::new(), PG), None);
    }

    /// `blk`, sent by agent `name`.
    fn agent(mut b: Block, name: &str) -> Block {
        b.run_by = RunBy::Agent;
        b.agent = Some(BlockAgent {
            name: "Claude Code".into(),
            reason: "r".into(),
            step: None,
            from_history: false,
            dry_run: false,
            approved: None,
            added: Vec::new(),
            always_allowed: None,
            sent_by: None,
            code_run: None,
            display: Some(name.into()),
            autocommit: None,
        });
        b
    }

    /// Canvas P14: the agent's BEGIN, one write, then its own COMMIT in a
    /// later run: one agent block, Committed (never Autocommitted), and a
    /// reader after the COMMIT's old number still finds it.
    #[test]
    fn an_agents_begin_write_commit_join_as_one_block() {
        let mut blocks = ended(
            vec![
                agent(blk(1, "begin;", false, "BEGIN"), "Qa19Bot"),
                agent(blk(2, "update jnana_tt set amount = amount + 1 where id = 2;", true, "UPDATE 1"), "Qa19Bot"),
                agent(blk(3, "commit;", true, "COMMIT"), "Qa19Bot"),
            ],
            true,
        );
        for b in &mut blocks {
            b.txn_end.as_mut().unwrap().by = Some("Qa19Bot".into());
        }
        assert_eq!(join_txn_end(&mut blocks, 2, "sent by Qa19Bot · 17:50:00", PG), Some((2, vec![3, 1])));
        assert_eq!(blocks.len(), 1);
        let b = &blocks[0];
        assert_eq!(b.run_by, RunBy::Agent);
        assert_eq!(b.input, "begin;\nupdate jnana_tt set amount = amount + 1 where id = 2;\ncommit;");
        assert!(b.joined[0].note.starts_with("sent by Qa19Bot"), "{}", b.joined[0].note);
        assert_eq!(b.joined[1].note, "sent by Qa19Bot · 17:50:00");
        assert_eq!(txn_state(b, b.writes(PG), TxnShown::Idle).0, Some(TxnState::Committed), "its own transaction: Committed");
        assert!(b.since(2), "the COMMIT's run (after block 2) answers with this block");
        assert!(!b.since(3));
        // BEGIN sent with the write in one input, then the COMMIT.
        let mut blocks = vec![
            agent(blk(4, "begin;\nupdate t set a = 1 where id = 1;", false, "BEGIN\nUPDATE 1"), "Qa19Bot"),
            agent(blk(5, "commit;", true, "COMMIT"), "Qa19Bot"),
        ];
        blocks[0].statements = vec!["begin;".into(), "update t set a = 1 where id = 1;".into()];
        assert_eq!(join_txn_end(&mut blocks, 1, "sent by Qa19Bot · 17:51:00", PG), Some((4, vec![5])));
        assert_eq!(blocks[0].joined.iter().map(|j| j.sql.as_str()).collect::<Vec<_>>(), ["begin;", "commit;"]);
        // Before its COMMIT, its write is Uncommitted.
        let open = agent(blk(6, "update t set a = 1 where id = 1;", true, "UPDATE 1"), "Qa19Bot");
        assert_eq!(txn_state(&open, true, TxnShown::Open { writes: 1, uncounted: false }).0, Some(TxnState::Uncommitted));
    }

    /// The agent's own ROLLBACK joins too, faded.
    #[test]
    fn an_agents_begin_write_rollback_join_and_fade() {
        let mut blocks = ended(
            vec![
                agent(blk(1, "begin;", false, "BEGIN"), "Qa19Bot"),
                agent(blk(2, "delete from t where id = 9;", true, "DELETE 1"), "Qa19Bot"),
                agent(blk(3, "rollback;", true, "ROLLBACK"), "Qa19Bot"),
            ],
            false,
        );
        assert_eq!(join_txn_end(&mut blocks, 2, "sent by Qa19Bot · 17:52:00", PG), Some((2, vec![3, 1])));
        let (state, bar) = txn_state(&blocks[0], true, TxnShown::Idle);
        assert_eq!(state, Some(TxnState::RolledBack));
        assert!(fades(&blocks[0], bar));
    }

    /// An agent's end joins its own last write (P20-9: whatever came
    /// before); your block in between, or your end of its transaction, or a
    /// dry run: separate blocks.
    #[test]
    fn an_agents_end_joins_only_its_own_last_write() {
        let mut two = vec![
            agent(blk(1, "begin;", false, "BEGIN"), "Qa19Bot"),
            agent(blk(2, "update t set a = 1 where id = 1;", true, "UPDATE 1"), "Qa19Bot"),
            agent(blk(3, "update t set a = 2 where id = 2;", true, "UPDATE 1"), "Qa19Bot"),
            agent(blk(4, "commit;", true, "COMMIT"), "Qa19Bot"),
        ];
        assert_eq!(join_txn_end(&mut two, 3, "x", PG), Some((3, vec![4])), "two writes: the last one");
        let mut yours_between = vec![agent(blk(1, "begin;", false, "BEGIN"), "Qa19Bot"), blk(2, "update t set a = 1 where id = 1;", true, "UPDATE 1"), agent(blk(3, "commit;", true, "COMMIT"), "Qa19Bot")];
        assert_eq!(join_txn_end(&mut yours_between, 2, "x", PG), None, "your write in its transaction");
        let mut you_end = vec![agent(blk(1, "begin;", false, "BEGIN"), "Qa19Bot"), agent(blk(2, "update t set a = 1 where id = 1;", true, "UPDATE 1"), "Qa19Bot"), blk(3, "commit;", true, "COMMIT")];
        assert_eq!(join_txn_end(&mut you_end, 2, "x", PG), None, "you ended the agent's transaction");
        let mut dry = vec![agent(blk(1, "update t set a = 1 where id = 1;", false, "UPDATE 1"), "Qa19Bot"), agent(blk(2, "rollback;", true, "ROLLBACK"), "Qa19Bot")];
        dry[0].agent.as_mut().unwrap().dry_run = true;
        assert_eq!(join_txn_end(&mut dry, 1, "x", PG), None, "a dry run");
    }

    /// QA build 5 (c136): the COMMIT Jnana added after an agent's write,
    /// alone on its block because a read sat between, is Autocommitted
    /// (never Committed) and is Jnana's commit; the agent's own `commit;`
    /// stays Committed.
    #[test]
    fn jnanas_lone_commit_block_is_autocommitted() {
        let mut jnana = agent(blk(3, "COMMIT;", true, "COMMIT"), "Qa20Bot");
        jnana.agent.as_mut().unwrap().added = vec!["COMMIT;".into()];
        jnana.txn_end = Some(TxnEnd { committed: true, at: "23:16".into(), by: Some(autocommit_end_by("Qa20Bot")) });
        assert!(jnana.jnanas_commit());
        assert_eq!(txn_state(&jnana, false, TxnShown::Idle).0, Some(TxnState::Autocommitted));
        let mut own = agent(blk(4, "commit;", true, "COMMIT"), "Qa20Bot");
        own.txn_end = Some(TxnEnd { committed: true, at: "23:17".into(), by: Some("Qa20Bot".into()) });
        assert!(!own.jnanas_commit(), "the agent sent it");
        assert_eq!(txn_state(&own, false, TxnShown::Idle).0, Some(TxnState::Committed));
    }

    /// TX4 for an agent: Jnana's automatic rollback after its one write.
    #[test]
    fn jnanas_auto_rollback_joins_an_agents_one_write() {
        let mut blocks = ended(vec![agent(blk(1, "begin;", false, "BEGIN"), "Qa19Bot"), agent(blk(2, "update t set a = 1 where id = 1;", true, "UPDATE 1"), "Qa19Bot")], false);
        assert_eq!(join_jnana_rollback(&mut blocks, "rolled back by Jnana · left open 5 minutes · 17:57:00", vec![Line::out("ROLLBACK")], PG), Some((2, Some(1))));
        let b = &blocks[0];
        assert_eq!(b.input, "begin;\nupdate t set a = 1 where id = 1;\nROLLBACK;");
        // QA Run 3, B9: its result follows the write's, as a typed end's.
        let out: Vec<&str> = b.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(out.last(), Some(&"ROLLBACK"), "{out:?}");
        assert!(out.contains(&"UPDATE 1"), "{out:?}");
        assert!(b.joined[0].note.starts_with("sent by Qa19Bot"));
        assert_eq!(b.joined[0].by, LineBy::Agent);
        assert!(!b.line_note(0, "begin;").unwrap().faded(), "the agent's own BEGIN: highlighted");
        assert_eq!(b.joined[1].by, LineBy::Jnana);
        assert_eq!(txn_state(b, true, TxnShown::Idle).0, Some(TxnState::RolledBack));
    }

    /// Canvas P11: every block of a rolled-back transaction fades; a
    /// committed one never does.
    #[test]
    fn a_rolled_back_transaction_fades_every_block() {
        let rolled = ended(vec![blk(1, "begin;", false, "BEGIN"), blk(2, "select 1;", true, "1 row"), blk(3, "update t set a = 1 where id = 1;", true, "UPDATE 1"), blk(4, "rollback;", true, "ROLLBACK")], false);
        for b in &rolled {
            let (_, bar) = txn_state(b, b.writes(PG), TxnShown::Idle);
            assert!(fades(b, bar), "{}", b.input);
        }
        let committed = ended(vec![blk(1, "begin;", false, "BEGIN"), blk(2, "select 1;", true, "1 row"), blk(3, "commit;", true, "COMMIT")], true);
        for b in &committed {
            let (_, bar) = txn_state(b, b.writes(PG), TxnShown::Idle);
            assert!(!fades(b, bar), "{}", b.input);
        }
        // Outside any transaction: never.
        let plain = blk(9, "select 1;", false, "1 row");
        assert!(!fades(&plain, None));
    }

    /// KNOWN GAP, pinned for the later "outcome unknown" phase
    /// (docs/PHASE23.md, Deferred); not the intended display. The session
    /// is lost while the user's COMMIT runs: the COMMIT may or may not have
    /// landed, no TxnEnded reaches the terminal (db publishes no
    /// TxnRolledBack for it, phase 23), and the transaction is gone (`now`
    /// Idle). Required today: no block reads Committed or Rolled back.
    /// Pinned (the gap): the write keeps "○ Uncommitted" for a transaction
    /// that no longer exists, and the COMMIT reads Failed. When the later
    /// phase lands, replace the pinned half with "Outcome unknown".
    #[test]
    fn a_commit_lost_mid_flight_is_neither_committed_nor_rolled_back_known_gap() {
        let begin = blk(1, "begin;", false, "BEGIN");
        let write = blk(2, "insert into t values (1);", true, "INSERT 0 1");
        let mut commit = blk(3, "commit;", true, "");
        commit.mark = Mark::Error;
        commit.lines = vec![Line::new(LineKind::Error, "The connection to Shop was lost while the statement ran: it may or may not have run.")];
        let blocks = vec![begin, write, commit];
        let states: Vec<_> = blocks.iter().zip(rails(&blocks, TxnShown::Idle)).map(|(b, (_, after))| txn_state(b, b.writes(PG), after)).collect();
        for (b, (state, bar)) in blocks.iter().zip(&states) {
            assert!(!matches!(state, Some(TxnState::Committed | TxnState::Autocommitted | TxnState::RolledBack)), "{}: {state:?}", b.input);
            assert!(!matches!(bar, Some(WriteBar::RolledBack | WriteBar::Span(SpanTone::RolledBack))), "{}: {bar:?}", b.input);
        }
        // The gap, as it is today (not correct; see above).
        assert_eq!(states[1].0, Some(TxnState::Uncommitted), "the write: {:?}", states);
        assert_eq!(states[2].0, Some(TxnState::Failed), "the COMMIT: {:?}", states);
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
        b.agent = Some(BlockAgent { name: "Claude Code".into(), reason: "r".into(), step: None, from_history: false, dry_run: false, approved: None, added: Vec::new(), always_allowed: None, sent_by: None, code_run: None, display: None, autocommit: None });
        assert_eq!(b.by(), RunBy::Agent);
        assert_eq!(b.agent.as_ref().unwrap().shown_name(), "Claude Code", "a block from before 17i shows the program");
        b.agent.as_mut().unwrap().display = Some("RaviBot".into());
        assert_eq!(b.agent.as_ref().unwrap().shown_name(), "RaviBot");
        let back: Block = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back.agent.as_ref().map(|a| (a.name.as_str(), a.shown_name())), Some(("Claude Code", "RaviBot")), "the key and the name are both kept");
        b.run_by = RunBy::Assisted;
        assert_eq!(b.by(), RunBy::Assisted);
        // Board AN8: the faded attribution line, never part of its SQL.
        b.finished = Some(chrono::Local::now());
        let note = b.assisted_note().expect("an assisted block says who wrote it");
        assert!(note.starts_with("-- written by RaviBot · run by you · "), "by its registered name: {note}");
        assert!(!b.copy(CopyPart::Statement).contains("written by"), "Copy leaves it out");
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
        b.agent = Some(BlockAgent { name: "RaviBot".into(), reason: "r".into(), step: Some(263), from_history: false, dry_run: false, approved: None, added: Vec::new(), always_allowed: None, sent_by: None, code_run: Some(tag.clone()), display: None, autocommit: None });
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

    /// C2 (the user's call): with Autocommit ticked, a write (yours or an
    /// agent's) ends with "-- committed by Autocommit · its time"; reads,
    /// failures, a transaction someone ended and old blocks get none, and
    /// the line is never part of the block's SQL.
    #[test]
    fn an_autocommitted_write_ends_with_its_comment_line() {
        const PG: jnana_db::Engine = jnana_db::Engine::Postgres;
        let at = chrono::Local::now();
        let mk = |sql: &str, mark: Mark| {
            let mut b = Block::new(1, String::new(), sql.into());
            b.statements = sql.split_inclusive(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            b.mark = mark;
            b.finished = Some(at);
            b.autocommit = true;
            b
        };
        let state = |b: &Block| txn_state(b, b.writes(PG), TxnShown::Idle).0;
        let line = format!("-- committed by Autocommit · {}", at.format("%H:%M:%S"));
        let update = mk("update t set a = 1 where id = 1;", Mark::Ok);
        assert_eq!(update.autocommit_note(state(&update), update.writes(PG)), Some(line.clone()), "your write");
        let mut agent = update.clone();
        agent.run_by = RunBy::Agent;
        agent.agent = Some(BlockAgent { name: "Qa21Bot".into(), reason: "r".into(), step: None, from_history: false, dry_run: false, approved: None, added: Vec::new(), always_allowed: None, sent_by: None, code_run: None, display: None, autocommit: None });
        assert_eq!(agent.autocommit_note(state(&agent), agent.writes(PG)), Some(line.clone()), "the agent's write alike");
        let several = mk("select 1; update t set a = 2; select 2;", Mark::Ok);
        assert_eq!(several.autocommit_note(state(&several), several.writes(PG)), Some(line.clone()), "one line for an entry with a write");
        let select = mk("select 1;", Mark::Ok);
        assert_eq!(select.autocommit_note(state(&select), select.writes(PG)), None, "a read: none");
        let failed = mk("update t set a = 1;", Mark::Error);
        assert_eq!(failed.autocommit_note(state(&failed), failed.writes(PG)), None, "a failed write: none");
        let mut old = update.clone();
        old.autocommit = false;
        assert_eq!(old.autocommit_note(state(&old), old.writes(PG)), None, "Autocommit unticked, or saved before: none");
        let open = TxnShown::Open { writes: 1, uncounted: false };
        assert_eq!(update.autocommit_note(txn_state(&update, true, open).0, true), None, "in an open transaction: none");
        // Never SQL: Copy statement is the input as sent.
        assert_eq!(update.copy(CopyPart::Statement), "update t set a = 1 where id = 1;");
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
        agent.txn_end.as_mut().unwrap().by = Some(autocommit_end_by("Qa19Bot"));
        assert_eq!(txn_state(&agent, true, TxnShown::Idle).0, Some(Autocommitted), "Jnana's COMMIT on its Autocommit");
        // QA Run 3, C10/D6: Autocommit off, it wrote, then sent `commit;`
        // itself: Committed, never Autocommitted.
        agent.txn_end.as_mut().unwrap().by = Some("Qa19Bot".into());
        assert_eq!(txn_state(&agent, true, TxnShown::Idle).0, Some(Committed), "the agent's own COMMIT");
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

/// The transaction line (phase 18 board TransactionLine, TL1–TL14).
#[cfg(test)]
mod line_tests {
    use super::*;
    use jnana_db::Engine;

    const PG: Engine = Engine::Postgres;
    const OPEN: TxnShown = TxnShown::Open { writes: 1, uncounted: false };

    /// A finished block of yours: `sql`, whether a transaction was open
    /// at its prompt.
    fn blk(id: u64, sql: &str, open: bool) -> Block {
        let mut b = Block::new(id, "shop=>".into(), sql.into());
        b.mark = Mark::Ok;
        b.statements = vec![sql.into()];
        b.at = Some(BlockAt { user: "u".into(), database: "shop".into(), schema: None, txn: if open { OPEN } else { TxnShown::Idle } });
        b
    }

    /// Marks `blocks` as one transaction that ended (as the tab does).
    fn ended(blocks: &mut [Block], committed: bool, by: &str) {
        for b in blocks {
            b.txn_end = Some(TxnEnd { committed, at: "17:42".into(), by: Some(by.into()) });
        }
    }

    /// As the tab reads it: each block's state from the transaction after it.
    fn lines(blocks: &[Block], now: TxnShown) -> TxnLines {
        let at = |j: usize| blocks.get(j).map_or(now, |b| b.at.as_ref().map_or(TxnShown::Idle, |a| a.txn));
        let states: Vec<_> = blocks.iter().enumerate().map(|(i, b)| txn_state(b, b.writes(PG), at(i + 1))).collect();
        txn_lines(blocks, &states, now, PG)
    }

    fn seg(l: &TxnLines, i: usize) -> &TxnSeg {
        l.segs[i].as_ref().unwrap_or_else(|| panic!("block {i} has a piece: {:?}", l.segs))
    }

    #[test]
    fn one_span_runs_unbroken_through_a_read() {
        let mut b = vec![blk(1, "begin;", false), blk(2, "update t set a = 1;", true), blk(3, "select * from t;", true), blk(4, "update t set a = 2;", true), blk(5, "commit;", true)];
        ended(&mut b, true, "you");
        let l = lines(&b, TxnShown::Idle);
        assert!(l.segs.iter().all(Option::is_some), "every block carries the line: {:?}", l.segs);
        assert!(l.segs.iter().flatten().all(|s| s.span == 0 && s.txn == Some(1) && s.tone == LineTone::Saved));
        let flags: Vec<_> = l.segs.iter().flatten().map(|s| (s.start, s.end, s.write)).collect();
        assert_eq!(flags, [(true, false, false), (false, false, true), (false, false, false), (false, false, true), (false, true, false)]);
        // TL14.
        let labels: Vec<_> = l.segs.iter().flatten().map(|s| s.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Starts transaction 1",
                "Write 1 of 2 in transaction 1, committed",
                "Read in transaction 1, committed",
                "Write 2 of 2 in transaction 1, committed",
                "Ends transaction 1, committed, 2 writes"
            ]
        );
        assert!(!l.segs.iter().flatten().any(|s| s.open), "solid once it ended");
        assert_eq!(l.open, None, "no tail");
    }

    #[test]
    fn an_open_span_has_a_ring_no_end_and_runs_into_the_prompt() {
        let b = vec![blk(1, "begin;", false), blk(2, "update t set a = 1;", true), blk(3, "select 1;", true)];
        let l = lines(&b, OPEN);
        assert!(l.segs.iter().flatten().all(|s| s.open && s.tone == LineTone::Open));
        assert!(seg(&l, 0).start && !seg(&l, 2).end, "a start ring, no end dot");
        assert_eq!(l.open, Some((1, LineTone::Open)), "the prompt's tail");
        assert_eq!(seg(&l, 1).label, "Write 1 of 1 in transaction 1, uncommitted");
        assert_eq!(seg(&l, 2).label, "Read in transaction 1, open");
        // Aborted (PostgreSQL): red, still running into the prompt.
        let l = lines(&b, TxnShown::Failed);
        assert_eq!(l.open, Some((1, LineTone::Failed)));
    }

    #[test]
    fn every_state_has_its_tone() {
        // Autocommitted (yours, or an agent's under Always allow): its own
        // one-block span, ochre.
        let l = lines(&[blk(1, "update t set a = 1;", false)], TxnShown::Idle);
        let s = seg(&l, 0);
        assert_eq!((s.tone, s.write, s.start, s.end, s.txn, s.label.as_str()), (LineTone::Saved, true, true, true, None, "Write, autocommitted"));
        let mut allowed = blk(1, "update t set a = 1;\nCOMMIT;", false);
        allowed.run_by = RunBy::Agent;
        ended(std::slice::from_mut(&mut allowed), true, "Jnana, under Always allow commits for Claude Code");
        let l = lines(&[allowed], TxnShown::Idle);
        assert_eq!((seg(&l, 0).tone, seg(&l, 0).write), (LineTone::Saved, true), "always allowed: ochre");
        // Rolled back: rose.
        let mut b = vec![blk(1, "begin;", false), blk(2, "update t set a = 1;", true), blk(3, "rollback;", true)];
        ended(&mut b, false, "you");
        let l = lines(&b, TxnShown::Idle);
        assert!(l.segs.iter().flatten().all(|s| s.tone == LineTone::RolledBack));
        assert_eq!(seg(&l, 2).label, "Ends transaction 1, rolled back, 1 write");
        // A write that failed by itself: red, its own span.
        let mut failed = blk(1, "update t set a = 1/0;", false);
        failed.mark = Mark::Error;
        let l = lines(&[failed], TxnShown::Idle);
        assert_eq!((seg(&l, 0).tone, seg(&l, 0).label.as_str()), (LineTone::Failed, "Write, failed"));
        // Reads outside a transaction have no line.
        assert_eq!(lines(&[blk(1, "select 1;", false)], TxnShown::Idle).segs, [None]);
    }

    #[test]
    fn two_transactions_in_a_row_are_two_spans() {
        let mut a = vec![blk(1, "begin;", false), blk(2, "update t set a = 1;", true), blk(3, "commit;", true)];
        ended(&mut a, true, "you");
        let mut b = vec![blk(4, "begin;", false), blk(5, "delete from t where a = 1;", true), blk(6, "commit;", true)];
        ended(&mut b, true, "you");
        a.extend(b);
        a.push(blk(7, "update t set a = 3;", false));
        let l = lines(&a, TxnShown::Idle);
        assert!(seg(&l, 2).end && seg(&l, 3).start, "an end dot, then the next start dot");
        assert_ne!(seg(&l, 2).span, seg(&l, 3).span);
        assert_eq!((seg(&l, 3).txn, seg(&l, 5).label.as_str()), (Some(2), "Ends transaction 2, committed, 1 write"));
        assert_eq!((seg(&l, 6).txn, seg(&l, 6).start, seg(&l, 6).end), (None, true, true), "then an autocommitted write by itself");
    }
}
