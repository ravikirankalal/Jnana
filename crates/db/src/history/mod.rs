//! Query and result history (phase 7): `history.db`, a SQLite file in the
//! config directory (0600 on Unix).
//!
//! - **Queries.** A query is its connection plus its normalised text
//!   ([`normalize`], [`QueryKey`]): the same query run from two files is one
//!   query with one history. Its display text is its most recent original text.
//! - **Runs.** Every run of a user statement, with its source ([`RunSource`]),
//!   time, elapsed time, rows, outcome and what happened to its result
//!   ([`ResultState`]).
//! - **Results.** A read's result within the limits ([`HistoryLimits`]) is
//!   kept once per distinct content, globally: keyed by the SHA-256 of its
//!   canonical encoding (column names and types, and rows), with the bytes
//!   compared before a stored copy is shared, zstd-compressed, and reference
//!   counted. A result is deleted only when no run points at it.
//! - **Limits.** Runs beyond [`HistoryLimits::max_runs`] are pruned oldest
//!   first; past [`HistoryLimits::max_total_result_bytes`] (stored bytes,
//!   each result counted once) the least recently used results are removed
//!   from every run that kept them (those runs say [`ResultState::Pruned`]).
//!
//! Writes go to a background thread that commits them in batches; reads use
//! their own connection (WAL), through indexes, and never load everything.
//! `history.jsonl` (the store before phase 7) is imported once.

mod codec;
mod diff;
mod columns;
mod identity;
mod moves;
mod shape;
mod tables;
mod writer;

#[cfg(test)]
mod tests;

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context as _, Result};
use chrono::{DateTime, Local};
use parking_lot::Mutex;
use rusqlite::OptionalExtension as _;
use rusqlite::types::Value;
use serde::{Deserialize, Serialize};

use crate::store::create_private_dir;
use crate::{Engine, ResultSet, StatementClass};

pub use codec::CapturedResult;

/// Sizes of the result encoding, for the sink's capture (see `stream.rs`).
pub(crate) fn codec_header_bytes() -> usize {
    codec::HEADER_BYTES
}

pub(crate) fn codec_column_bytes(c: &crate::Column) -> usize {
    codec::column_bytes(c)
}

pub(crate) fn codec_cell_bytes(cell: &Option<Box<str>>) -> usize {
    codec::cell_bytes(cell)
}
pub use diff::{CellChange, ColumnDiff, ResultDiff, RowChange, diff_results, diff_results_by};
pub use identity::{QueryKey, normalize};
pub use moves::MovedHistory;
pub(crate) use identity::{NormWord, norm_words};
pub use columns::columns_used;
pub use tables::tables_used;
pub use shape::{ColumnShape, KeyRule, ResultShape, RunError, change_summary, command_tag, pretty_number};
pub(crate) use shape::{key_rule, single_table};

/// The SQLite file, in the config directory.
pub const HISTORY_DB: &str = "history.db";
/// The most entries the compatibility reads ([`History::recent`],
/// [`History::search`]) return: the old in-memory history's cap.
pub const DEFAULT_CAP: usize = 5_000;

// ---------------------------------------------------------------------------
// Limits
// ---------------------------------------------------------------------------

/// What History keeps (Preferences). Missing fields load as their defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryLimits {
    /// Runs kept; the oldest are pruned first.
    pub max_runs: u64,
    /// A result with more rows is not kept ("too large to keep").
    pub max_result_rows: usize,
    /// A result whose encoding is larger is not kept.
    pub max_result_bytes: usize,
    /// Stored (compressed) bytes of all results, each distinct result counted
    /// once; past it the least recently used results are removed.
    pub max_total_result_bytes: u64,
}

impl Default for HistoryLimits {
    fn default() -> Self {
        Self {
            max_runs: 100_000,
            max_result_rows: 100,
            max_result_bytes: 1024 * 1024,
            max_total_result_bytes: 500 * 1024 * 1024,
        }
    }
}

// ---------------------------------------------------------------------------
// Records
// ---------------------------------------------------------------------------

/// Where a run came from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum RunSource {
    /// A script file's tab.
    File(PathBuf),
    /// A scratch file.
    Scratch(PathBuf),
    /// A query tab without a file.
    QueryTab { title: String },
    /// A terminal tab.
    Terminal { title: String },
    /// The command palette.
    Palette,
    /// A statement brought over from another tool (phase 11d: DBeaver's
    /// scripts). Imports are not runs: an imported statement is a query
    /// with no run ([`QuerySummary::imported`]); this names where it came
    /// from for labels and filters.
    Imported { from: String, path: Option<PathBuf>, line: Option<u32> },
    /// Not known (history imported from before phase 7, or a caller that
    /// did not say).
    #[default]
    Unknown,
}

/// [`RunSource`] without its detail: the history tab's source filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SourceKind {
    File,
    Scratch,
    QueryTab,
    Terminal,
    Palette,
    /// Imported from another tool, not run in Jnana yet.
    Imported,
    Unknown,
}

impl SourceKind {
    pub const ALL: [SourceKind; 7] = [
        SourceKind::File,
        SourceKind::Scratch,
        SourceKind::QueryTab,
        SourceKind::Terminal,
        SourceKind::Palette,
        SourceKind::Imported,
        SourceKind::Unknown,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SourceKind::File => "File",
            SourceKind::Scratch => "Scratch",
            SourceKind::QueryTab => "Query tab",
            SourceKind::Terminal => "Terminal",
            SourceKind::Palette => "Palette",
            // Where it came from is shown only while importing (phase 11f).
            SourceKind::Imported => "Not run yet",
            SourceKind::Unknown => "Unknown",
        }
    }

    fn code(self) -> i64 {
        match self {
            SourceKind::Unknown => 0,
            SourceKind::File => 1,
            SourceKind::Scratch => 2,
            SourceKind::QueryTab => 3,
            SourceKind::Terminal => 4,
            SourceKind::Palette => 5,
            SourceKind::Imported => 6,
        }
    }
}

impl RunSource {
    pub fn kind(&self) -> SourceKind {
        match self {
            RunSource::File(_) => SourceKind::File,
            RunSource::Scratch(_) => SourceKind::Scratch,
            RunSource::QueryTab { .. } => SourceKind::QueryTab,
            RunSource::Terminal { .. } => SourceKind::Terminal,
            RunSource::Palette => SourceKind::Palette,
            RunSource::Imported { .. } => SourceKind::Imported,
            RunSource::Unknown => SourceKind::Unknown,
        }
    }

    /// "daily.sql", "Query 3", "Terminal 1", "Palette".
    pub fn label(&self) -> String {
        match self {
            RunSource::File(p) | RunSource::Scratch(p) => {
                p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
            }
            RunSource::QueryTab { title } | RunSource::Terminal { title } => title.clone(),
            RunSource::Palette => "Palette".into(),
            RunSource::Imported { path: Some(p), .. } => {
                p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Not run yet".into())
            }
            RunSource::Imported { path: None, .. } => "Not run yet".into(),
            RunSource::Unknown => "Unknown".into(),
        }
    }

    /// The file it ran from (a script or scratch file, or an imported script).
    pub fn path(&self) -> Option<&Path> {
        match self {
            RunSource::File(p) | RunSource::Scratch(p) => Some(p),
            RunSource::Imported { path, .. } => path.as_deref(),
            _ => None,
        }
    }

    fn detail(&self) -> Option<String> {
        match self {
            RunSource::File(p) | RunSource::Scratch(p) => Some(p.to_string_lossy().into_owned()),
            RunSource::QueryTab { title } | RunSource::Terminal { title } => Some(title.clone()),
            // "DBeaver\n/path/to/a.sql\n12": tool, file, line.
            RunSource::Imported { from, path, line } => Some(format!(
                "{from}\n{}\n{}",
                path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
                line.map(|l| l.to_string()).unwrap_or_default()
            )),
            RunSource::Palette | RunSource::Unknown => None,
        }
    }

    fn from_stored(code: i64, detail: Option<String>) -> Self {
        let d = detail.unwrap_or_default();
        match code {
            1 => RunSource::File(PathBuf::from(d)),
            2 => RunSource::Scratch(PathBuf::from(d)),
            3 => RunSource::QueryTab { title: d },
            4 => RunSource::Terminal { title: d },
            5 => RunSource::Palette,
            6 => {
                let mut parts = d.splitn(3, '\n');
                let from = parts.next().unwrap_or_default().to_string();
                let path = parts.next().filter(|p| !p.is_empty()).map(PathBuf::from);
                let line = parts.next().and_then(|l| l.parse().ok());
                RunSource::Imported { from, path, line }
            }
            _ => RunSource::Unknown,
        }
    }
}

/// A stored run's id (newer runs have larger ids).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct HistoryRunId(pub i64);

/// A stored result's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ResultId(pub i64);

/// What happened to a run's result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ResultState {
    /// Kept (possibly shared with other runs of any query).
    Kept(ResultId),
    /// More rows or bytes than the limits.
    TooLarge,
    /// The fetch stopped at the row limit (or was stopped), so the whole
    /// result was never seen.
    Incomplete,
    /// Not a read (a write, DDL, a session or transaction statement), or it
    /// failed: only the run is kept.
    #[default]
    NotRead,
    /// The connection's switch was off.
    Off,
    /// Given up to the total result budget.
    Pruned,
    /// Could not be stored.
    Unavailable,
}

impl ResultState {
    /// What the history tab says instead of a grid (`None` when kept).
    pub fn label(self) -> Option<&'static str> {
        match self {
            ResultState::Kept(_) => None,
            ResultState::TooLarge => Some("Result too large to keep"),
            ResultState::Incomplete => Some("Result not kept: the fetch stopped at the row limit"),
            ResultState::NotRead => Some("No result kept for this statement"),
            ResultState::Off => Some("Results are not kept for this connection"),
            ResultState::Pruned => Some("Result removed to stay within the history size limit"),
            ResultState::Unavailable => Some("Result could not be kept"),
        }
    }

    pub fn result(self) -> Option<ResultId> {
        match self {
            ResultState::Kept(id) => Some(id),
            _ => None,
        }
    }

    fn code(self) -> i64 {
        match self {
            ResultState::NotRead => 0,
            ResultState::Kept(_) => 1,
            ResultState::TooLarge => 2,
            ResultState::Incomplete => 3,
            ResultState::Off => 4,
            ResultState::Pruned => 5,
            ResultState::Unavailable => 6,
        }
    }

    fn from_stored(code: i64, id: Option<i64>) -> Self {
        match (code, id) {
            (_, Some(id)) => ResultState::Kept(ResultId(id)),
            (2, _) => ResultState::TooLarge,
            (3, _) => ResultState::Incomplete,
            (4, _) => ResultState::Off,
            (5, _) => ResultState::Pruned,
            (6, _) => ResultState::Unavailable,
            _ => ResultState::NotRead,
        }
    }
}

const PRUNED_CODE: i64 = 5;

fn class_code(c: StatementClass) -> i64 {
    match c {
        StatementClass::Read => 0,
        StatementClass::Write => 1,
        StatementClass::Ddl => 2,
        StatementClass::Transaction => 3,
        StatementClass::Session => 4,
    }
}

fn class_from(code: i64) -> Option<StatementClass> {
    Some(match code {
        0 => StatementClass::Read,
        1 => StatementClass::Write,
        2 => StatementClass::Ddl,
        3 => StatementClass::Transaction,
        4 => StatementClass::Session,
        _ => return None,
    })
}

/// Who gave a query its name (phase 12).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NamedBy {
    /// Made by Jnana from the SQL.
    Jnana,
    /// Typed or kept by the user.
    User,
    /// An AI agent, by the name it gave ("Claude Code").
    Agent(String),
}

impl NamedBy {
    /// As stored: "jnana", "user", or the agent's name.
    pub fn as_text(&self) -> &str {
        match self {
            NamedBy::Jnana => "jnana",
            NamedBy::User => "user",
            NamedBy::Agent(name) => name,
        }
    }

    /// From its stored text.
    pub fn from_text(s: &str) -> Self {
        match s {
            "jnana" => NamedBy::Jnana,
            "user" => NamedBy::User,
            other => NamedBy::Agent(other.to_string()),
        }
    }
}

/// Who last wrote a name on a connection, and the (normalised) SQL it
/// named then ([`History::name_record`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameRecord {
    pub by: NamedBy,
    /// The normalised SQL it named.
    pub sql: String,
    pub at: DateTime<Local>,
}

/// One query's entry (Recent, the palette, the history tab's header).
#[derive(Debug, Clone, PartialEq)]
pub struct QuerySummary {
    pub key: QueryKey,
    pub connection: uuid::Uuid,
    /// The most recent original text.
    pub text: String,
    pub first_run: DateTime<Local>,
    pub last_run: DateTime<Local>,
    /// Runs kept; 0 for a query only imported (not run in Jnana yet).
    pub run_count: u64,
    pub last_ok: bool,
    /// The source of its latest run, or [`SourceKind::Imported`] when it
    /// has no run or the import is newer.
    pub source_kind: SourceKind,
    /// Where it was imported from; stays after the query is run.
    pub imported: Option<ImportedFrom>,
    /// Its name (phase 12): the latest named run's, or the latest name
    /// record for this text, whichever is newer.
    pub name: Option<String>,
    pub named_by: Option<NamedBy>,
}

/// Where an imported query came from (phase 11d).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedFrom {
    /// The tool: "DBeaver".
    pub from: String,
    /// The script it was in.
    pub path: Option<PathBuf>,
    /// Its first line in the script (1-based).
    pub line: Option<u32>,
    /// The script's modification time when it was imported.
    pub at: DateTime<Local>,
}

impl ImportedFrom {
    /// "Not run yet": where it came from is shown only while importing.
    pub fn label(&self) -> String {
        "Not run yet".into()
    }

    /// As a [`RunSource`], for code that labels sources.
    pub fn source(&self) -> RunSource {
        RunSource::Imported { from: self.from.clone(), path: self.path.clone(), line: self.line }
    }
}

/// A statement to import ([`History::import_statements`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportedStatement {
    pub connection: uuid::Uuid,
    /// The connection's engine, so the statement is the same query as the
    /// same text run in Jnana later (`None`: guessed from the text).
    pub engine: Option<Engine>,
    pub sql: String,
    pub path: Option<PathBuf>,
    pub line: Option<u32>,
    /// The script's modification time.
    pub at: DateTime<Local>,
}

/// A table a connection's queries use ([`History::often_used_tables`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OftenUsed {
    pub schema: Option<String>,
    pub table: String,
    /// Runs in the window, plus one per imported statement.
    pub uses: u64,
}

/// One run. `Default` lets callers build one with `..Default::default()`,
/// so fields added later do not break them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RunRecord {
    pub id: HistoryRunId,
    pub query: QueryKey,
    pub connection: uuid::Uuid,
    pub at: DateTime<Local>,
    pub source: RunSource,
    /// By the safety classifier; `None` for history imported from before
    /// phase 7.
    pub class: Option<StatementClass>,
    pub elapsed: Duration,
    /// Rows returned or affected.
    pub rows: Option<u64>,
    pub ok: bool,
    /// "12 rows", "3 affected" or the error's first line.
    pub summary: String,
    pub result: ResultState,
    /// Its result's shape, recorded whether or not the rows were kept.
    pub shape: ResultShape,
    /// Its result's columns (empty when no rows were read).
    pub columns: Vec<ColumnShape>,
    /// "SELECT 12", "UPDATE 412", "CREATE TABLE", "CALL".
    pub command: Option<String>,
    /// Rows a write affected.
    pub affected: Option<u64>,
    /// The error, verbatim, when it failed.
    pub error: Option<RunError>,
    /// How its rows are matched with another run's (Compare).
    pub key: KeyRule,
    /// What changed from the query's previous kept result ("count 1,502 →
    /// 1,616", "3 changed, 1 added", "No change"); `None` when this run kept
    /// no result or none came before it.
    pub change: Option<String>,
    /// The query's name when it ran (phase 12), who gave it, and the name
    /// it replaced when this run renamed the query.
    pub name: Option<String>,
    pub named_by: Option<NamedBy>,
    pub name_was: Option<String>,
    /// The reason an agent gave for this run (phase 12); `None` for the
    /// user's own runs.
    pub reason: Option<String>,
    /// The name the agent's session had registered when this ran (phase
    /// 17h, decision 33); `None` for the user's own runs and older rows.
    pub agent_name: Option<String>,
    /// The code run and step that sent it (phase 17f): `code_run`,
    /// `code_step`, `code_sha`, `code_saved`. `None` outside code runs.
    pub code: Option<crate::agents::code_runs::CodeStepRef>,
}

/// What a run produced, as recorded.
#[derive(Debug, Clone, Default)]
pub enum Capture {
    /// A complete read result (kept if within the limits).
    Result(CapturedResult),
    TooLarge,
    Incomplete,
    #[default]
    NotRead,
    Off,
}

/// A run to record ([`History::record_run`]; the db layer records user
/// statements itself). `Default` lets callers build one with
/// `..Default::default()`, so fields added later do not break them.
#[derive(Debug, Clone, Default)]
pub struct NewRun {
    pub connection: uuid::Uuid,
    /// The rules to normalise `sql` by (`None`: guessed from the text).
    pub engine: Option<Engine>,
    pub sql: String,
    pub at: DateTime<Local>,
    pub source: RunSource,
    pub class: Option<StatementClass>,
    pub elapsed: Duration,
    pub rows: Option<u64>,
    pub ok: bool,
    pub summary: String,
    pub capture: Capture,
    /// The result's columns when rows were read (empty: taken from a
    /// captured result, else no rows were read).
    pub columns: Vec<ColumnShape>,
    /// See [`RunRecord::command`]; `None`: derived from `sql` and `rows`.
    pub command: Option<String>,
    pub affected: Option<u64>,
    /// The full error text when it failed (`None`: `summary`).
    pub error: Option<String>,
    /// See [`RunRecord::key`]; `None`: the first column.
    pub key: KeyRule,
    /// See [`RunRecord::name`]. A run with a name and `named_by` also
    /// records who wrote the name ([`History::name_record`]).
    pub name: Option<String>,
    pub named_by: Option<NamedBy>,
    pub name_was: Option<String>,
    /// The reason an agent gave for this run (phase 12); `None` for the
    /// user's own runs.
    pub reason: Option<String>,
    /// See [`RunRecord::agent_name`].
    pub agent_name: Option<String>,
    /// See [`RunRecord::code`].
    pub code: Option<crate::agents::code_runs::CodeStepRef>,
}

/// A change of a connection's Keep results switch ([`History::keep_results_changes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeepResultsChange {
    pub at: DateTime<Local>,
    pub keep: bool,
}

/// The history tab's filters. The default shows every run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunFilter {
    /// `None`: every source.
    pub sources: Option<Vec<SourceKind>>,
    /// Runs at or after.
    pub since: Option<DateTime<Local>>,
    /// Runs before.
    pub until: Option<DateTime<Local>>,
    pub status: StatusFilter,
    /// Every word in the query's text or the run's name (old or new),
    /// case-insensitive (phase 12).
    pub text: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StatusFilter {
    #[default]
    All,
    Ok,
    Error,
}

/// One page of a query's runs, newest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunPage {
    pub runs: Vec<RunRecord>,
    /// Pass as `before` for the next page; `None` on the last page.
    pub next: Option<HistoryRunId>,
}

/// The run's neighbours with the same result: "Same result as N runs, from – to".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Streak {
    /// Runs in the streak, the run itself included.
    pub count: u64,
    pub first: HistoryRunId,
    pub last: HistoryRunId,
    pub from: DateTime<Local>,
    pub to: DateTime<Local>,
}

/// Consecutive runs of a listing with the same kept result ([`group_runs`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunGroup {
    /// Indexes into the listing.
    pub runs: Range<usize>,
    /// The shared result (`None`: a run without one, never grouped).
    pub result: Option<ResultId>,
    pub count: usize,
    /// The oldest and newest run's time.
    pub from: DateTime<Local>,
    pub to: DateTime<Local>,
}

/// Groups consecutive runs of `runs` (in listing order) that kept the same
/// result. Runs without a kept result are groups of one.
pub fn group_runs(runs: &[RunRecord]) -> Vec<RunGroup> {
    let mut out: Vec<RunGroup> = Vec::new();
    for (i, r) in runs.iter().enumerate() {
        let result = r.result.result();
        if let Some(g) = out.last_mut()
            && result.is_some()
            && g.result == result
        {
            g.runs.end = i + 1;
            g.count += 1;
            g.from = g.from.min(r.at);
            g.to = g.to.max(r.at);
            continue;
        }
        out.push(RunGroup { runs: i..i + 1, result, count: 1, from: r.at, to: r.at });
    }
    out
}

// ---------------------------------------------------------------------------
// The old entry (history.jsonl), still the shape of the compatibility reads
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub at: chrono::DateTime<chrono::Local>,
    /// `ConnectionProfile::id` of the connection it ran on.
    pub connection: uuid::Uuid,
    pub sql: String,
    #[serde(with = "millis")]
    pub elapsed: Duration,
    /// Short outcome, e.g. "200 rows", "3 affected" or the error message.
    pub summary: String,
    pub ok: bool,
    /// The script file the statement ran from, when its tab had one.
    /// Absent in entries written before it was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
}

mod millis {
    use std::time::Duration;

    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(d: &Duration, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_f64(d.as_secs_f64() * 1000.0)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Duration, D::Error> {
        let ms = f64::deserialize(d)?;
        Ok(Duration::from_secs_f64(ms.max(0.0) / 1000.0))
    }
}

impl HistoryEntry {
    fn into_run(self) -> NewRun {
        NewRun {
            connection: self.connection,
            engine: None,
            sql: self.sql,
            at: self.at,
            source: self.file.map(RunSource::File).unwrap_or(RunSource::Unknown),
            class: None,
            elapsed: self.elapsed,
            rows: None,
            ok: self.ok,
            summary: self.summary,
            capture: Capture::NotRead,
            ..Default::default()
        }
    }
}

// ---------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------

/// What the store and its writer share.
pub(crate) struct Inner {
    limits: Mutex<HistoryLimits>,
    changes: tokio::sync::watch::Sender<u64>,
}

/// The query history. Thread-safe; share it as `Arc<History>` and hand it to
/// [`crate::Connection::set_history`] so user statements are recorded.
pub struct History {
    dir: PathBuf,
    read: Mutex<rusqlite::Connection>,
    tx: Mutex<Option<mpsc::Sender<writer::Msg>>>,
    inner: Arc<Inner>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// Takes run ids from the file's shared counter (runs are numbered when
    /// queued; other processes may use the same file).
    ids: Mutex<rusqlite::Connection>,
    /// Only when the file's counter can't be read: the next id after the
    /// highest this process has seen.
    next_id: std::sync::atomic::AtomicI64,
    /// Each connection's queries for suggestions (phase 13), kept until
    /// History changes.
    suggest: crate::suggest::Cache,
}

impl std::fmt::Debug for History {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("History").field("path", &self.path()).finish()
    }
}

impl Drop for History {
    fn drop(&mut self) {
        // Closing the channel lets the writer commit what is queued and stop.
        drop(self.tx.lock().take());
        if let Some(t) = self.thread.lock().take() {
            let _ = t.join();
        }
    }
}

fn micros(t: DateTime<Local>) -> i64 {
    t.timestamp_micros()
}

fn local(us: i64) -> DateTime<Local> {
    DateTime::from_timestamp_micros(us).unwrap_or_default().with_timezone(&Local)
}

const RUN_COLUMNS: &str = "r.id, q.key, q.connection, r.at, r.source_kind, r.source_detail, r.class, r.elapsed_us, \
     r.rows, r.ok, r.summary, r.result_state, r.result_id, r.shape, r.columns, r.command, r.affected, r.error_text, \
     r.key_rule, r.change, r.name, r.named_by, r.name_was, r.reason, r.agent_name, r.code_run, r.code_step, r.code_sha, \
     r.code_saved";

/// A row's code reference: all of run, step and sha, or none.
fn code_step_of(run: Option<String>, step: Option<i64>, sha: Option<String>, saved: Option<String>) -> Option<crate::agents::code_runs::CodeStepRef> {
    use crate::agents::code_runs::{CodeSha, CodeStepRef, RunId};
    Some(CodeStepRef {
        run: RunId::parse(&run?)?,
        step: u32::try_from(step?).ok()?,
        sha: CodeSha::parse(&sha?)?,
        saved,
    })
}

fn key_of(b: Vec<u8>) -> QueryKey {
    let mut k = [0u8; 16];
    let n = b.len().min(16);
    k[..n].copy_from_slice(&b[..n]);
    QueryKey(k)
}

fn uuid_of(b: Vec<u8>) -> uuid::Uuid {
    uuid::Uuid::from_slice(&b).unwrap_or_default()
}

fn run_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RunRecord> {
    let class: Option<i64> = row.get(6)?;
    let rows: Option<i64> = row.get(8)?;
    Ok(RunRecord {
        id: HistoryRunId(row.get(0)?),
        query: key_of(row.get(1)?),
        connection: uuid_of(row.get(2)?),
        at: local(row.get(3)?),
        source: RunSource::from_stored(row.get(4)?, row.get(5)?),
        class: class.and_then(class_from),
        elapsed: Duration::from_micros(row.get::<_, i64>(7)?.max(0) as u64),
        rows: rows.map(|n| n.max(0) as u64),
        ok: row.get(9)?,
        summary: row.get(10)?,
        result: ResultState::from_stored(row.get(11)?, row.get(12)?),
        shape: ResultShape::from_code(row.get(13)?),
        columns: shape::decode_columns(row.get(14)?),
        command: row.get(15)?,
        affected: row.get::<_, Option<i64>>(16)?.map(|n| n.max(0) as u64),
        error: row.get::<_, Option<String>>(17)?.map(|t| RunError::parse(&t)),
        key: shape::decode_key(row.get(18)?),
        change: row.get(19)?,
        name: row.get(20)?,
        named_by: row.get::<_, Option<String>>(21)?.map(|b| NamedBy::from_text(&b)),
        name_was: row.get(22)?,
        reason: row.get(23)?,
        agent_name: row.get(24)?,
        code: code_step_of(row.get(25)?, row.get(26)?, row.get(27)?, row.get(28)?),
    })
}

const QUERY_COLUMNS: &str = "q.key, q.connection, q.text, q.first_run, q.last_run, q.run_count, q.last_ok, \
     q.imported_from, q.imported_path, q.imported_line, q.imported_at, \
     (SELECT r.source_kind FROM runs r WHERE r.query_id = q.id ORDER BY r.id DESC LIMIT 1), \
     (SELECT r.source_detail FROM runs r WHERE r.query_id = q.id ORDER BY r.id DESC LIMIT 1), \
     (SELECT max(r.at) FROM runs r WHERE r.query_id = q.id), \
     (SELECT r.name FROM runs r WHERE r.query_id = q.id AND r.name IS NOT NULL ORDER BY r.id DESC LIMIT 1), \
     (SELECT r.named_by FROM runs r WHERE r.query_id = q.id AND r.name IS NOT NULL ORDER BY r.id DESC LIMIT 1), \
     (SELECT r.at FROM runs r WHERE r.query_id = q.id AND r.name IS NOT NULL ORDER BY r.id DESC LIMIT 1), \
     (SELECT n.name FROM names n WHERE n.key = q.key ORDER BY n.at DESC LIMIT 1), \
     (SELECT n.named_by FROM names n WHERE n.key = q.key ORDER BY n.at DESC LIMIT 1), \
     (SELECT n.at FROM names n WHERE n.key = q.key ORDER BY n.at DESC LIMIT 1)";

fn query_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<QuerySummary> {
    let run_count = row.get::<_, i64>(5)?.max(0) as u64;
    let imported = match row.get::<_, Option<String>>(7)? {
        Some(from) => Some(ImportedFrom {
            from,
            path: row.get::<_, Option<String>>(8)?.map(PathBuf::from),
            line: row.get::<_, Option<i64>>(9)?.and_then(|l| u32::try_from(l).ok()),
            at: local(row.get::<_, Option<i64>>(10)?.unwrap_or_default()),
        }),
        None => None,
    };
    let last_kind: Option<i64> = row.get(11)?;
    let last_detail: Option<String> = row.get(12)?;
    let last_run_at: Option<i64> = row.get(13)?;
    // The newer of the latest named run and the latest name record.
    let run_name: Option<(String, Option<String>, i64)> =
        row.get::<_, Option<String>>(14)?.map(|n| Ok::<_, rusqlite::Error>((n, row.get(15)?, row.get::<_, Option<i64>>(16)?.unwrap_or(0)))).transpose()?;
    let rec_name: Option<(String, Option<String>, i64)> =
        row.get::<_, Option<String>>(17)?.map(|n| Ok::<_, rusqlite::Error>((n, row.get(18)?, row.get::<_, Option<i64>>(19)?.unwrap_or(0)))).transpose()?;
    let (name, named_by) = match (run_name, rec_name) {
        (Some(r), Some(n)) => {
            let (name, by, _) = if n.2 > r.2 { n } else { r };
            (Some(name), by)
        }
        (Some((name, by, _)), None) | (None, Some((name, by, _))) => (Some(name), by),
        (None, None) => (None, None),
    };
    let named_by = name.as_ref().map(|_| NamedBy::from_text(named_by.as_deref().unwrap_or("jnana")));
    let source_kind = match (&imported, last_kind) {
        (Some(_), None) => SourceKind::Imported,
        (Some(i), Some(_)) if last_run_at.is_some_and(|at| micros(i.at) > at) => SourceKind::Imported,
        (_, Some(code)) => RunSource::from_stored(code, last_detail).kind(),
        (None, None) => SourceKind::Unknown,
    };
    Ok(QuerySummary {
        key: key_of(row.get(0)?),
        connection: uuid_of(row.get(1)?),
        text: row.get(2)?,
        first_run: local(row.get(3)?),
        last_run: local(row.get(4)?),
        run_count,
        last_ok: row.get(6)?,
        source_kind,
        imported,
        name,
        named_by,
    })
}

/// The filter's conditions on `runs` (unqualified columns), appended to `params`.
fn filter_sql(filter: &RunFilter, params: &mut Vec<Value>) -> String {
    let mut sql = String::new();
    if let Some(sources) = &filter.sources {
        if sources.is_empty() {
            sql.push_str(" AND 0");
        } else {
            let codes: Vec<String> = sources.iter().map(|s| s.code().to_string()).collect();
            sql.push_str(&format!(" AND source_kind IN ({})", codes.join(",")));
        }
    }
    if let Some(since) = filter.since {
        params.push(Value::Integer(micros(since)));
        sql.push_str(&format!(" AND at >= ?{}", params.len()));
    }
    if let Some(until) = filter.until {
        params.push(Value::Integer(micros(until)));
        sql.push_str(&format!(" AND at < ?{}", params.len()));
    }
    match filter.status {
        StatusFilter::All => {}
        StatusFilter::Ok => sql.push_str(" AND ok = 1"),
        StatusFilter::Error => sql.push_str(" AND ok = 0"),
    }
    // Each word in the query's text, or the run's name, new or old.
    for w in filter.text.as_deref().unwrap_or_default().split_whitespace() {
        params.push(Value::Text(w.to_lowercase()));
        let n = params.len();
        sql.push_str(&format!(
            " AND (instr(lower(coalesce(name, '')), ?{n}) > 0 OR instr(lower(coalesce(name_was, '')), ?{n}) > 0 \
              OR instr(lower((SELECT qt.text FROM queries qt WHERE qt.id = query_id)), ?{n}) > 0)"
        ));
    }
    sql
}

/// Conditions on `q` matching every word of `text` (case-insensitive
/// substrings): trigram full-text for words of 3 characters or more, a
/// scan for shorter ones. `None` when `text` has no words.
fn text_condition(text: &str, params: &mut Vec<Value>) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return None;
    }
    let mut sql = String::new();
    for w in words {
        // The query's name, in any of its runs (new or old) or its name
        // records (phase 12).
        params.push(Value::Text(w.to_lowercase()));
        let lower = params.len();
        let names = format!(
            "EXISTS (SELECT 1 FROM runs r WHERE r.query_id = q.id AND (instr(lower(coalesce(r.name, '')), ?{lower}) > 0 \
               OR instr(lower(coalesce(r.name_was, '')), ?{lower}) > 0)) \
             OR EXISTS (SELECT 1 FROM names n WHERE n.key = q.key AND instr(lower(n.name), ?{lower}) > 0)"
        );
        if w.chars().count() >= 3 {
            params.push(Value::Text(format!("\"{}\"", w.replace('"', "\"\""))));
            sql.push_str(&format!(" AND (q.id IN (SELECT rowid FROM queries_fts WHERE queries_fts MATCH ?{}) OR {names})", params.len()));
        } else {
            sql.push_str(&format!(" AND (instr(lower(q.text), ?{lower}) > 0 OR {names})"));
        }
    }
    Some(sql)
}

impl History {
    /// Opens (creating if needed) `dir/history.db` and starts its writer,
    /// which first imports `dir/history.jsonl` once.
    pub fn open(dir: &Path, limits: HistoryLimits) -> Result<Self> {
        create_private_dir(dir)?;
        let path = dir.join(HISTORY_DB);
        let write = writer::open_db(&path)?;
        let read = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .with_context(|| format!("opening {}", path.display()))?;
        read.busy_timeout(Duration::from_secs(5))?;
        read.pragma_update(None, "query_only", true)?;
        let (changes, _) = tokio::sync::watch::channel(0u64);
        let inner = Arc::new(Inner { limits: Mutex::new(limits), changes });
        let (tx, rx) = mpsc::channel();
        let ids = writer::open_ids(&path)?;
        let (thread, last_id) = writer::spawn(write, dir.to_path_buf(), inner.clone(), rx)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            read: Mutex::new(read),
            tx: Mutex::new(Some(tx)),
            inner,
            thread: Mutex::new(Some(thread)),
            ids: Mutex::new(ids),
            next_id: std::sync::atomic::AtomicI64::new(last_id + 1),
            suggest: crate::suggest::Cache::default(),
        })
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join(HISTORY_DB)
    }

    pub fn limits(&self) -> HistoryLimits {
        *self.inner.limits.lock()
    }

    /// Applies new limits; pruning to them happens in the background.
    pub fn set_limits(&self, limits: HistoryLimits) {
        *self.inner.limits.lock() = limits;
        self.send(writer::Msg::Prune);
    }

    /// A generation counter bumped after every committed batch of writes.
    pub fn changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.changes.subscribe()
    }

    fn send(&self, msg: writer::Msg) -> bool {
        match self.tx.lock().as_ref() {
            Some(tx) => tx.send(msg).is_ok(),
            None => false,
        }
    }

    /// Queues a run (written in the background); its id, readable once the
    /// write is committed ([`History::flush`], [`History::changes`]).
    pub fn record_run(&self, run: NewRun) -> HistoryRunId {
        let id = self.reserve_run_id();
        self.record_run_as(id, run);
        id
    }

    /// An id for a run recorded later with [`History::record_run_as`].
    /// Taken from the file's counter, so two processes sharing the file
    /// (the app and an automation instance, parallel tests) never hand
    /// out the same id and lose a run to the clash.
    pub(crate) fn reserve_run_id(&self) -> HistoryRunId {
        use std::sync::atomic::Ordering::SeqCst;
        match writer::take_run_id(&self.ids.lock()) {
            Ok(id) => {
                self.next_id.fetch_max(id + 1, SeqCst);
                HistoryRunId(id)
            }
            Err(e) => {
                log::warn!("history: taking a run id: {e:#}");
                HistoryRunId(self.next_id.fetch_add(1, SeqCst))
            }
        }
    }

    pub(crate) fn record_run_as(&self, id: HistoryRunId, run: NewRun) {
        self.send(writer::Msg::Run(Box::new(run), id.0));
    }

    /// Records that `connection`'s Keep results switch is now `keep` (a
    /// marker on its timeline; nothing when it already was).
    pub fn record_keep_results(&self, connection: uuid::Uuid, keep: bool) {
        self.send(writer::Msg::KeepResults { connection, at: micros(Local::now()), keep });
    }

    /// Records that `by` wrote `name` on `connection` for `sql` (written in
    /// the background, like runs). `engine`: the rules `sql` is normalised
    /// by (`None`: guessed from the text). Replaces the name's earlier
    /// record.
    pub fn record_name(&self, connection: uuid::Uuid, engine: Option<Engine>, sql: &str, name: &str, by: NamedBy) {
        if name.trim().is_empty() {
            return;
        }
        self.send(writer::Msg::Name(writer::NameRow {
            connection,
            engine,
            sql: sql.to_string(),
            name: name.trim().to_string(),
            by: by.as_text().to_string(),
            at: micros(Local::now()),
        }));
    }

    /// Who last wrote `name` on `connection`, and the normalised SQL it
    /// named then; `None` when no one did (as far as History knows).
    pub fn name_record(&self, connection: uuid::Uuid, name: &str) -> Result<Option<NameRecord>> {
        let db = self.read.lock();
        Ok(db
            .prepare_cached("SELECT named_by, sql, at FROM names WHERE connection = ?1 AND name = ?2")?
            .query_row(rusqlite::params![connection.as_bytes().as_slice(), name.trim()], |r| {
                Ok(NameRecord { by: NamedBy::from_text(&r.get::<_, String>(0)?), sql: r.get(1)?, at: local(r.get(2)?) })
            })
            .optional()?)
    }

    /// Waits until every run queued before it is committed.
    pub fn flush(&self) {
        let (tx, rx) = mpsc::sync_channel(1);
        if self.send(writer::Msg::Flush(tx)) {
            let _ = rx.recv();
        }
    }

    // -- Queries ------------------------------------------------------------

    /// History rows of this connection whose normalised SQL starts with the
    /// statement typed so far (same normalisation as "the same query"), each
    /// cut to the end of the current clause, or the line when the clause
    /// doesn't end there. Deduplicated, ranked by recency and runs.
    ///
    /// `typed` is the statement from its start to the caret. The first call
    /// after History changes reads the connection's latest
    /// [`crate::suggest::POOL_MAX`] queries; later calls work in memory.
    /// Call it off the UI thread (after the input debounce).
    pub fn continuations(&self, connection: uuid::Uuid, typed: &str, engine: Engine, limit: usize) -> Result<Vec<crate::suggest::Continuation>> {
        let pool = self.suggest_pool(connection)?;
        Ok(crate::suggest::continuations(&pool, typed, engine, limit, chrono::Utc::now()))
    }

    /// Whole queries of this connection fuzzily matching `typed`, ranked as
    /// ⌘Y Queries ranks them (by name, else by SQL at half the score; then
    /// the most recently run). Empty `typed` gives the most recent ones.
    /// Same cache as [`History::continuations`]; call it off the UI thread.
    pub fn recent_matching(&self, connection: uuid::Uuid, typed: &str, limit: usize) -> Result<Vec<crate::suggest::RecentQuery>> {
        let pool = self.suggest_pool(connection)?;
        Ok(crate::suggest::recent_matching(pool.rows(), typed, limit))
    }

    /// What the suggestion caches compare to see a change: this handle's
    /// write counter and the file's `data_version`, which moves when any
    /// other connection commits (another History handle or process clearing
    /// or adding runs), so their writes refresh the caches too.
    fn suggest_generation(&self) -> u64 {
        let own = *self.inner.changes.borrow();
        let file: i64 = self.read.lock().query_row("PRAGMA data_version", [], |r| r.get(0)).unwrap_or(0);
        own.wrapping_shl(32) ^ (file as u64)
    }

    fn suggest_pool(&self, connection: uuid::Uuid) -> Result<Arc<crate::suggest::Pool>> {
        // Taken before reading, so a write committed meanwhile reloads next time.
        let generation = self.suggest_generation();
        self.suggest.pool(connection, generation, || self.suggest_rows(connection, crate::suggest::POOL_MAX))
    }

    /// The connection's queries for suggestions, newest first: only runs
    /// that succeeded count (a statement that failed, e.g. on a table that
    /// doesn't exist, is never suggested), so a query with no successful
    /// run is left out; one imported and never run stays, counted once.
    /// "Never run" is no run kept and `last_ok` still set: a failed run
    /// clears `last_ok`, which outlives the run's pruning, so an import
    /// whose failed runs were pruned stays out.
    fn suggest_rows(&self, connection: uuid::Uuid, limit: usize) -> Result<Vec<crate::suggest::Row>> {
        let db = self.read.lock();
        let sql = format!(
            "SELECT * FROM (SELECT {QUERY_COLUMNS}, \
             (SELECT count(*) FROM runs r WHERE r.query_id = q.id AND r.ok) AS ok_n, \
             (SELECT max(r.at) FROM runs r WHERE r.query_id = q.id AND r.ok) AS ok_at, \
             q.run_count AS rc, q.last_run AS lr, q.last_ok AS lo \
             FROM queries q WHERE q.connection = ?1) \
             WHERE ok_n > 0 OR (rc = 0 AND lo) ORDER BY coalesce(ok_at, lr) DESC LIMIT ?2"
        );
        let mut stmt = db.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params![connection.as_bytes().as_slice(), limit.min(i64::MAX as usize) as i64], |row| {
            let q = query_from_row(row)?;
            let ok_runs: i64 = row.get(20)?;
            let ok_at: Option<i64> = row.get(21)?;
            Ok(crate::suggest::Row {
                text: q.text,
                name: q.name,
                named_by: q.named_by,
                run_count: ok_runs.clamp(0, u32::MAX as i64) as u32,
                last_run: ok_at.map(local).unwrap_or(q.last_run).with_timezone(&chrono::Utc),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn query(&self, key: QueryKey) -> Result<Option<QuerySummary>> {
        let db = self.read.lock();
        let sql = format!("SELECT {QUERY_COLUMNS} FROM queries q WHERE q.key = ?1");
        Ok(db.prepare_cached(&sql)?.query_row([key.0.as_slice()], query_from_row).optional()?)
    }

    /// Queries by their last run, newest first (Recent, the palette).
    pub fn recent_queries(&self, connection: Option<uuid::Uuid>, limit: usize) -> Result<Vec<QuerySummary>> {
        let db = self.read.lock();
        let mut params = vec![Value::Integer(limit.min(i64::MAX as usize) as i64)];
        let mut sql = format!("SELECT {QUERY_COLUMNS} FROM queries q");
        if let Some(c) = connection {
            params.push(Value::Blob(c.as_bytes().to_vec()));
            sql.push_str(" WHERE q.connection = ?2");
        }
        sql.push_str(" ORDER BY q.last_run DESC LIMIT ?1");
        let mut stmt = db.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params), query_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Queries whose text contains every word of `text` (case-insensitive),
    /// by their last run, newest first.
    pub fn search_queries(&self, text: &str, connection: Option<uuid::Uuid>, limit: usize) -> Result<Vec<QuerySummary>> {
        let mut params = vec![Value::Integer(limit.min(i64::MAX as usize) as i64)];
        let Some(cond) = text_condition(text, &mut params) else { return self.recent_queries(connection, limit) };
        let mut sql = format!("SELECT {QUERY_COLUMNS} FROM queries q WHERE 1{cond}");
        if let Some(c) = connection {
            params.push(Value::Blob(c.as_bytes().to_vec()));
            sql.push_str(&format!(" AND q.connection = ?{}", params.len()));
        }
        sql.push_str(" ORDER BY q.last_run DESC LIMIT ?1");
        let db = self.read.lock();
        let mut stmt = db.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params), query_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // -- Runs ---------------------------------------------------------------

    fn query_id(db: &rusqlite::Connection, key: QueryKey) -> Result<Option<i64>> {
        Ok(db.prepare_cached("SELECT id FROM queries WHERE key = ?1")?.query_row([key.0.as_slice()], |r| r.get(0)).optional()?)
    }

    /// A query's runs matching `filter`, newest first: `limit` of them older
    /// than `before` (`None`: from the newest).
    pub fn runs(&self, key: QueryKey, filter: &RunFilter, before: Option<HistoryRunId>, limit: usize) -> Result<RunPage> {
        let db = self.read.lock();
        let Some(qid) = Self::query_id(&db, key)? else { return Ok(RunPage::default()) };
        let mut params = vec![Value::Integer(qid), Value::Integer(before.map_or(i64::MAX, |b| b.0))];
        let cond = filter_sql(filter, &mut params);
        params.push(Value::Integer(limit.saturating_add(1).min(i64::MAX as usize) as i64));
        let sql = format!(
            "SELECT {RUN_COLUMNS} FROM runs r JOIN queries q ON q.id = r.query_id \
             WHERE r.query_id = ?1 AND r.id < ?2{cond} ORDER BY r.id DESC LIMIT ?{}",
            params.len()
        );
        let mut stmt = db.prepare_cached(&sql)?;
        let mut runs: Vec<RunRecord> =
            stmt.query_map(rusqlite::params_from_iter(params), run_from_row)?.collect::<rusqlite::Result<_>>()?;
        let next = if runs.len() > limit {
            runs.truncate(limit);
            runs.last().map(|r| r.id)
        } else {
            None
        };
        Ok(RunPage { runs, next })
    }

    /// How many of a query's runs match `filter`.
    pub fn count_runs(&self, key: QueryKey, filter: &RunFilter) -> Result<u64> {
        let db = self.read.lock();
        let Some(qid) = Self::query_id(&db, key)? else { return Ok(0) };
        let mut params = vec![Value::Integer(qid)];
        let cond = filter_sql(filter, &mut params);
        let sql = format!("SELECT count(*) FROM runs WHERE query_id = ?1{cond}");
        let n: i64 = db.prepare_cached(&sql)?.query_row(rusqlite::params_from_iter(params), |r| r.get(0))?;
        Ok(n.max(0) as u64)
    }

    pub fn run(&self, id: HistoryRunId) -> Result<Option<RunRecord>> {
        let db = self.read.lock();
        let sql = format!("SELECT {RUN_COLUMNS} FROM runs r JOIN queries q ON q.id = r.query_id WHERE r.id = ?1");
        Ok(db.prepare_cached(&sql)?.query_row([id.0], run_from_row).optional()?)
    }

    /// The consecutive runs around `run` (among the query's runs matching
    /// `filter`) that kept the same result. A run without a kept result is a
    /// streak of one.
    pub fn result_streak(&self, run: HistoryRunId, filter: &RunFilter) -> Result<Option<Streak>> {
        let db = self.read.lock();
        let found: Option<(i64, i64, Option<i64>)> = db
            .prepare_cached("SELECT query_id, at, result_id FROM runs WHERE id = ?1")?
            .query_row([run.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        let Some((qid, at, result)) = found else { return Ok(None) };
        let Some(result) = result else {
            return Ok(Some(Streak { count: 1, first: run, last: run, from: local(at), to: local(at) }));
        };
        let mut params = vec![Value::Integer(qid), Value::Integer(run.0), Value::Integer(result)];
        let cond = filter_sql(filter, &mut params);
        let prev: Option<i64> = db
            .prepare_cached(&format!(
                "SELECT max(id) FROM runs WHERE query_id = ?1 AND id < ?2 AND result_id IS NOT ?3{cond}"
            ))?
            .query_row(rusqlite::params_from_iter(params.iter()), |r| r.get(0))?;
        let next: Option<i64> = db
            .prepare_cached(&format!(
                "SELECT min(id) FROM runs WHERE query_id = ?1 AND id > ?2 AND result_id IS NOT ?3{cond}"
            ))?
            .query_row(rusqlite::params_from_iter(params.iter()), |r| r.get(0))?;
        params[1] = Value::Integer(prev.unwrap_or(-1));
        params[2] = Value::Integer(next.unwrap_or(i64::MAX));
        let (count, first, last, from, to): (i64, i64, i64, i64, i64) = db
            .prepare_cached(&format!(
                "SELECT count(*), min(id), max(id), min(at), max(at) FROM runs \
                 WHERE query_id = ?1 AND id > ?2 AND id < ?3{cond}"
            ))?
            .query_row(rusqlite::params_from_iter(params), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
        if count == 0 {
            // The run itself does not match the filter.
            return Ok(Some(Streak { count: 1, first: run, last: run, from: local(at), to: local(at) }));
        }
        Ok(Some(Streak { count: count as u64, first: HistoryRunId(first), last: HistoryRunId(last), from: local(from), to: local(to) }))
    }

    // -- Results ------------------------------------------------------------

    /// A stored result.
    pub fn result(&self, id: ResultId) -> Result<Option<ResultSet>> {
        let row: Option<(Vec<u8>, i64)> = {
            let db = self.read.lock();
            db.prepare_cached("SELECT data, size FROM results WHERE id = ?1")?
                .query_row([id.0], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?
        };
        let Some((data, size)) = row else { return Ok(None) };
        Ok(Some(codec::decode(&codec::decompress(&data, size.max(0) as usize)?)?))
    }

    /// The result a run kept, if any.
    pub fn run_result(&self, id: HistoryRunId) -> Result<Option<ResultSet>> {
        match self.run(id)?.and_then(|r| r.result.result()) {
            Some(rid) => self.result(rid),
            None => Ok(None),
        }
    }

    /// The diff of two runs' kept results (`None` when either kept none),
    /// rows matched by the newer run's recorded key rule.
    pub fn diff_runs(&self, old: HistoryRunId, new: HistoryRunId) -> Result<Option<ResultDiff>> {
        let (Some(a), Some(b)) = (self.run_result(old)?, self.run_result(new)?) else { return Ok(None) };
        let key = self.run(new)?.map(|r| r.key).unwrap_or_default();
        Ok(Some(diff_results_by(&a, &b, &key)))
    }

    /// How many distinct results a query's runs kept ("48 runs, 3 results
    /// kept").
    pub fn kept_results(&self, key: QueryKey) -> Result<u64> {
        let db = self.read.lock();
        let Some(qid) = Self::query_id(&db, key)? else { return Ok(0) };
        let n: i64 = db
            .prepare_cached("SELECT count(DISTINCT result_id) FROM runs WHERE query_id = ?1 AND result_id IS NOT NULL")?
            .query_row([qid], |r| r.get(0))?;
        Ok(n.max(0) as u64)
    }

    /// The values of a cell query's runs matching `filter`, oldest first
    /// (the cell compare's trend), read without decompressing results: each
    /// run whose result was one row of one column and was kept when it ran
    /// (the value stays after the result is pruned). `None`: NULL.
    pub fn cell_series(&self, key: QueryKey, filter: &RunFilter) -> Result<Vec<(HistoryRunId, DateTime<Local>, Option<String>)>> {
        let db = self.read.lock();
        let Some(qid) = Self::query_id(&db, key)? else { return Ok(Vec::new()) };
        let mut params = vec![Value::Integer(qid), Value::Integer(ResultShape::Cell.code())];
        let cond = filter_sql(filter, &mut params);
        let sql = format!(
            "SELECT id, at, cell FROM runs WHERE query_id = ?1 AND shape = ?2 AND cell_kept = 1{cond} ORDER BY id"
        );
        let mut stmt = db.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params), |r| {
            Ok((HistoryRunId(r.get(0)?), local(r.get(1)?), r.get::<_, Option<String>>(2)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The changes of `connection`'s Keep results switch between `since`
    /// and `until` (`None`: open), oldest first: markers on the timeline.
    pub fn keep_results_changes(
        &self,
        connection: uuid::Uuid,
        since: Option<DateTime<Local>>,
        until: Option<DateTime<Local>>,
    ) -> Result<Vec<KeepResultsChange>> {
        let db = self.read.lock();
        let mut stmt = db.prepare_cached(
            "SELECT at, keep FROM keep_results_log WHERE connection = ?1 AND at >= ?2 AND at < ?3 ORDER BY at, id",
        )?;
        let rows = stmt.query_map(
            rusqlite::params![
                connection.as_bytes().as_slice(),
                since.map_or(i64::MIN, micros),
                until.map_or(i64::MAX, micros)
            ],
            |r| Ok(KeepResultsChange { at: local(r.get(0)?), keep: r.get(1)? }),
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Distinct results stored and their stored bytes.
    pub fn result_usage(&self) -> Result<(u64, u64)> {
        let db = self.read.lock();
        let (n, bytes): (i64, i64) =
            db.query_row("SELECT count(*), coalesce(sum(stored), 0) FROM results", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok((n.max(0) as u64, bytes.max(0) as u64))
    }

    /// The code runs and code hashes kept runs point to (phase 17f), for
    /// [`crate::CodeStore::prune`]: a record a kept row names is never
    /// pruned. Reads what is written (call [`History::flush`] first to
    /// include queued runs).
    pub fn code_refs(&self) -> Result<crate::agents::code_runs::CodeRefs> {
        use crate::agents::code_runs::{CodeSha, RunId};
        let db = self.read.lock();
        let mut refs = crate::agents::code_runs::CodeRefs::default();
        let mut stmt =
            db.prepare("SELECT DISTINCT code_run, code_sha FROM runs WHERE code_run IS NOT NULL OR code_sha IS NOT NULL")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)))?;
        for row in rows {
            let (run, sha) = row?;
            if let Some(run) = run.as_deref().and_then(RunId::parse) {
                refs.runs.insert(run);
            }
            if let Some(sha) = sha.as_deref().and_then(CodeSha::parse) {
                refs.shas.insert(sha);
            }
        }
        Ok(refs)
    }

    /// When the oldest kept run ran; `None` when none is kept.
    pub fn oldest_run_at(&self) -> Result<Option<DateTime<Local>>> {
        let db = self.read.lock();
        let at: Option<i64> = db.query_row("SELECT min(at) FROM runs", [], |r| r.get(0))?;
        Ok(at.map(local))
    }

    // -- The old API ----------------------------------------------------------

    /// Runs kept.
    pub fn len(&self) -> usize {
        let db = self.read.lock();
        db.query_row("SELECT count(*) FROM runs", [], |r| r.get::<_, i64>(0)).map(|n| n.max(0) as usize).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Queues an entry in the old shape (no result, source from its file).
    pub fn record(&self, entry: HistoryEntry) -> Result<()> {
        self.record_run(entry.into_run());
        Ok(())
    }

    fn entries(&self, cond: &str, params: Vec<Value>, limit: usize) -> Result<Vec<HistoryEntry>> {
        let db = self.read.lock();
        let mut params = params;
        params.push(Value::Integer(limit.min(DEFAULT_CAP) as i64));
        let sql = format!(
            "SELECT r.at, q.connection, q.text, r.elapsed_us, r.summary, r.ok, r.source_kind, r.source_detail \
             FROM runs r JOIN queries q ON q.id = r.query_id WHERE 1{cond} ORDER BY r.id DESC LIMIT ?{}",
            params.len()
        );
        let mut stmt = db.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(params), |row| {
            let source = RunSource::from_stored(row.get(6)?, row.get(7)?);
            Ok(HistoryEntry {
                at: local(row.get(0)?),
                connection: uuid_of(row.get(1)?),
                sql: row.get(2)?,
                elapsed: Duration::from_micros(row.get::<_, i64>(3)?.max(0) as u64),
                summary: row.get(4)?,
                ok: row.get(5)?,
                file: source.path().map(Path::to_path_buf),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Runs newest first (at most [`DEFAULT_CAP`]), optionally only one
    /// connection's. `sql` is the query's display text.
    pub fn recent(&self, connection: Option<uuid::Uuid>, limit: usize) -> Vec<HistoryEntry> {
        let (cond, params) = match connection {
            Some(c) => (" AND q.connection = ?1", vec![Value::Blob(c.as_bytes().to_vec())]),
            None => ("", vec![]),
        };
        self.entries(cond, params, limit).unwrap_or_else(|e| {
            log::warn!("history: {e:#}");
            Vec::new()
        })
    }

    /// Runs whose query contains every whitespace-separated word of `query`
    /// (case-insensitive), newest first (at most [`DEFAULT_CAP`]).
    pub fn search(&self, query: &str) -> Vec<HistoryEntry> {
        let mut params = Vec::new();
        let cond = text_condition(query, &mut params).unwrap_or_default();
        self.entries(&cond, params, DEFAULT_CAP).unwrap_or_else(|e| {
            log::warn!("history: {e:#}");
            Vec::new()
        })
    }

    // -- Imports (phase 11d) --------------------------------------------------

    /// Adds statements as known queries with no run ("not run in Jnana
    /// yet"), marked as imported `from` (a query that already exists only
    /// gets the mark, if it has none). Same text on the same connection is
    /// one query; returns how many were new. Waits until committed.
    pub fn import_statements(&self, from: &str, statements: Vec<ImportedStatement>) -> Result<usize> {
        let (tx, rx) = mpsc::sync_channel(1);
        if !self.send(writer::Msg::Import { from: from.to_string(), statements, ack: tx }) {
            anyhow::bail!("the history writer stopped");
        }
        rx.recv().context("the history writer stopped")?
    }

    /// Undo of an import: removes the queries imported `from` on
    /// `connection` that still have no run, and the mark from those that
    /// were run since. Returns how many queries were removed. Waits until
    /// committed.
    pub fn remove_imported(&self, from: &str, connection: uuid::Uuid) -> Result<usize> {
        let (tx, rx) = mpsc::sync_channel(1);
        if !self.send(writer::Msg::RemoveImported { from: from.to_string(), connection, ack: tx }) {
            anyhow::bail!("the history writer stopped");
        }
        rx.recv().context("the history writer stopped")?
    }

    /// Tables the connection's queries use, most used first: each run in
    /// the last `days` days counts once for every table its query names,
    /// and an imported statement counts once. Read with the SQL lexer
    /// ([`tables_used`]); the most recent 5,000 queries are looked at.
    pub fn often_used_tables(&self, connection: uuid::Uuid, days: u32, limit: usize) -> Result<Vec<OftenUsed>> {
        let since = micros(Local::now() - chrono::Duration::days(i64::from(days)));
        let rows: Vec<(String, i64, bool)> = {
            let db = self.read.lock();
            let mut stmt = db.prepare_cached(
                "SELECT q.text, (SELECT count(*) FROM runs r WHERE r.query_id = q.id AND r.at >= ?2), q.imported_from IS NOT NULL \
                 FROM queries q WHERE q.connection = ?1 ORDER BY q.last_run DESC LIMIT 5000",
            )?;
            let rows = stmt.query_map(rusqlite::params![connection.as_bytes().as_slice(), since], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        Ok(tables::rank(rows.into_iter().map(|(text, runs, imported)| (text, runs.max(0) as u64 + u64::from(imported))), limit))
    }

    /// Columns this connection's queries name on `table` (phase 13), most
    /// used first: from the select list, WHERE / HAVING, SET and GROUP BY /
    /// ORDER BY ([`columns_used`]); `o.status` counts for the table `o`
    /// stands for, and a bare column only when its statement names one
    /// table. Each run in the last `days` days counts once per column its
    /// query names, an imported statement once. `table` may be qualified
    /// (`shop.orders`); it is compared without case and without schema.
    /// Columns are spelled as in the most recent query naming them; match
    /// them to the catalog without case.
    ///
    /// The connection's counts are worked out once per History change (and
    /// at most every 10 minutes for the `days` window); call it off the UI
    /// thread.
    pub fn often_used_columns(&self, connection: uuid::Uuid, table: &str, days: u32, limit: usize) -> Result<Vec<(String, u32)>> {
        let generation = self.suggest_generation();
        let all = self.suggest.columns(connection, days, generation, || {
            let since = micros(Local::now() - chrono::Duration::days(i64::from(days)));
            let rows: Vec<(String, i64, bool)> = {
                let db = self.read.lock();
                let mut stmt = db.prepare_cached(
                    // Successful runs only: a failed statement's columns may not exist.
                    "SELECT q.text, (SELECT count(*) FROM runs r WHERE r.query_id = q.id AND r.at >= ?2 AND r.ok), \
                     q.imported_from IS NOT NULL AND q.run_count = 0 AND q.last_ok \
                     FROM queries q WHERE q.connection = ?1 ORDER BY q.last_run DESC LIMIT 5000",
                )?;
                let rows = stmt.query_map(rusqlite::params![connection.as_bytes().as_slice(), since], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            Ok(columns::rank(rows.into_iter().map(|(text, runs, imported)| (text, runs.max(0) as u64 + u64::from(imported)))))
        })?;
        let name = table.rsplit('.').next().unwrap_or(table).trim_matches(|c| c == '"' || c == '`').to_lowercase();
        let mut cols = all.get(&name).cloned().unwrap_or_default();
        cols.truncate(limit);
        Ok(cols)
    }

    /// Forgets everything (see [`History::clear_all`]).
    pub fn clear(&self) -> Result<()> {
        self.clear_all()
    }

    /// "Clear history…" › All: every query, run, result and Keep results
    /// marker. Waits until it is committed.
    pub fn clear_all(&self) -> Result<()> {
        self.clear_where(None)
    }

    /// "Clear history…" › one connection: its queries, runs and Keep
    /// results markers; a result goes only when no other connection's run
    /// still points at it. Waits until it is committed.
    pub fn clear_connection(&self, connection: uuid::Uuid) -> Result<()> {
        self.clear_where(Some(connection))
    }

    /// A connection merge (phase 15a): `from`'s queries, runs, kept results,
    /// names and Keep results log become `to`'s, in one transaction. Query
    /// keys include the connection, so moved queries are rehashed; one the
    /// kept connection already had merges with it (its runs join, the run
    /// counts add up, its name stays). `engine` is the two connections'
    /// engine (their keys were made by its rules). Waits until committed;
    /// the result is what [`History::undo_move`] splits back.
    pub fn move_connection(&self, from: uuid::Uuid, to: uuid::Uuid, engine: crate::Engine) -> Result<MovedHistory> {
        let (tx, rx) = mpsc::sync_channel(1);
        if !self.send(writer::Msg::Move { from, to, engine, ack: tx }) {
            anyhow::bail!("the history writer stopped");
        }
        rx.recv().context("the history writer stopped")?
    }

    /// Undo of [`History::move_connection`]: the moved queries, runs, names
    /// and log rows are `from`'s again. Runs made on the kept connection
    /// since stay with it.
    pub fn undo_move(&self, moved: &MovedHistory) -> Result<()> {
        let (tx, rx) = mpsc::sync_channel(1);
        if !self.send(writer::Msg::UndoMove(Box::new(moved.clone()), tx)) {
            anyhow::bail!("the history writer stopped");
        }
        rx.recv().context("the history writer stopped")?
    }

    fn clear_where(&self, connection: Option<uuid::Uuid>) -> Result<()> {
        let (tx, rx) = mpsc::sync_channel(1);
        if !self.send(writer::Msg::Clear(connection, tx)) {
            anyhow::bail!("the history writer stopped");
        }
        rx.recv().context("the history writer stopped")?
    }
}
