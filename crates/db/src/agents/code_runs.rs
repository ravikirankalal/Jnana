//! Code mode's store (docs/PHASE17.md, "Debug reference" and "Saved code"):
//! what ran and what agents saved, under `<config dir>/agent-code/`.
//!
//! - **Run records.** The code of each run, kept once per distinct code by
//!   its SHA-256 ([`CodeSha`]) in `runs/<sha>.js` (at most
//!   [`MAX_CODE_BYTES`]), and an index of runs, `runs.jsonl` ([`RunEntry`]:
//!   run id, session, client, agent name, reason, start, end, outcome, sha).
//!   Activity and history rows point here through `code_run` and
//!   `code_sha`; [`CodeStore::prune`] follows Activity's retention and never
//!   drops a record a kept row still points to. Clearing saved code never
//!   touches run records.
//! - **Saved code.** One JSON file per name ([`SavedCode`]), at most
//!   [`MAX_CODE_BYTES`] each and [`MAX_SAVED`] pieces; saving under an
//!   existing name replaces it.
//!
//! Nothing here knows about JavaScript or agents beyond names and text: any
//! later scripted feature can keep its runs and saved pieces the same way.
//! Thread-safe; clone it freely (clones share one index).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context as _, Result};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::store::{create_private_dir, write_atomic};

/// The folder in the config directory.
pub const CODE_DIR: &str = "agent-code";
/// The run records' code files, in [`CODE_DIR`].
pub const RUNS_DIR: &str = "runs";
/// The index of runs, in [`CODE_DIR`].
pub const RUNS_INDEX: &str = "runs.jsonl";
/// The most bytes (UTF-8) one piece of code may have: a run's code or a
/// saved piece.
pub const MAX_CODE_BYTES: usize = 64 * 1024;
/// The most saved pieces.
pub const MAX_SAVED: usize = 200;
/// The longest name of saved code, in characters.
pub const MAX_NAME_CHARS: usize = 100;
/// The longest description of saved code, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 1_000;

// ---------------------------------------------------------------------------
// Ids
// ---------------------------------------------------------------------------

/// The SHA-256 of a piece of code (its UTF-8 bytes, as given), in lowercase
/// hex: the `code_sha` of Activity and history rows.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CodeSha(String);

impl CodeSha {
    pub fn of(code: &str) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let d = ring::digest::digest(&ring::digest::SHA256, code.as_bytes());
        let mut s = String::with_capacity(64);
        for b in d.as_ref() {
            s.push(HEX[(b >> 4) as usize] as char);
            s.push(HEX[(b & 0xf) as usize] as char);
        }
        Self(s)
    }

    /// A stored hash: 64 hex digits (upper case is folded).
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        (s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| Self(s.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The first 12 digits, for logs.
    pub fn short(&self) -> &str {
        &self.0[..12]
    }
}

impl std::fmt::Display for CodeSha {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for CodeSha {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        Self::parse(&s).ok_or_else(|| format!("not a SHA-256: {s:?}"))
    }
}

impl From<CodeSha> for String {
    fn from(s: CodeSha) -> String {
        s.0
    }
}

/// A run's id, unique across agent sessions and across Jnana's restarts:
/// `c1`, `c2`, … numbered by the store from its index. Written and read as
/// that text (the `code_run` of rows, `run` in answers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RunId(pub u64);

impl RunId {
    /// `c12` (or `12`) as a run id.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let digits = s.strip_prefix('c').unwrap_or(s);
        (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then(|| digits.parse().ok().map(RunId)).flatten()
    }
}

impl std::fmt::Display for RunId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "c{}", self.0)
    }
}

impl Serialize for RunId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for RunId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        RunId::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("not a run id: {s:?}")))
    }
}

/// Where a statement came from inside a code run: what Activity and
/// history rows carry (`code_run`, `code_step`, `code_sha`, `code_saved`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeStepRef {
    /// `code_run`.
    pub run: RunId,
    /// `code_step`: the step's number in the run, from 1.
    pub step: u32,
    /// `code_sha`: the code that made the call; inside saved code run by
    /// `codemode.run`, the saved code's own hash.
    pub sha: CodeSha,
    /// `code_saved`: the saved code's name, for a call made inside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved: Option<String>,
}

// ---------------------------------------------------------------------------
// Run records
// ---------------------------------------------------------------------------

/// Who stopped a run (`stopped` with `by`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoppedBy {
    /// The user's Stop code run.
    User,
    /// A limit (code time, whole run, memory, steps).
    Limit,
    /// The agent left (its client disconnected). Stored as `agent_left`.
    AgentLeft,
    /// A run stored before [`StoppedBy::AgentStopped`] and
    /// [`StoppedBy::AgentLeft`] existed (as `agent`): stopped from the
    /// agent's side, but the record doesn't say whether the agent stopped
    /// it or its client left. Shown as plain "Stopped". Read, never written
    /// for a new stop.
    #[serde(rename = "agent")]
    AgentLegacy,
    /// Jnana quit while it ran.
    Jnana,
    /// The user released the connection.
    Released,
    /// The agent stopped its own run (`stop { run }`), still connected.
    AgentStopped,
    /// A value a later build wrote that this one doesn't know: the run was
    /// stopped, by someone this build can't name, so it says only that.
    /// Read only, never written. Without it such a line would not parse,
    /// be skipped, and the run's begin line would make it look unfinished,
    /// then "stopped by Jnana" at the next start.
    #[serde(other)]
    Unknown,
}

/// How a run ended. `paused` is not an end: a paused run has no outcome yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RunOutcome {
    Completed,
    Error {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    Stopped {
        by: StoppedBy,
        /// The limit hit, in words ("Steps: 200"), when `by` is a limit.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
}

/// One line of `runs.jsonl`: a run as last written. A run's begin and its
/// end are two lines; the later one wins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunEntry {
    pub run: RunId,
    /// The agent session's id (its token or session id, as the app keeps it).
    pub session: String,
    /// The client's program name ("Claude Code").
    pub client: String,
    /// The name the session registered ("RaviBot"), when it had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
    pub reason: String,
    pub start: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<RunOutcome>,
    pub sha: CodeSha,
}

impl RunEntry {
    pub fn is_ended(&self) -> bool {
        self.end.is_some()
    }
}

/// A run to begin ([`CodeStore::begin_run`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRun<'a> {
    pub session: &'a str,
    pub client: &'a str,
    pub agent_name: Option<&'a str>,
    pub reason: &'a str,
    /// The run's code; stored by hash ([`CodeStore::record_code`]).
    pub code: &'a str,
    pub start: DateTime<Utc>,
}

/// What a code store refuses to record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeError {
    /// The code is longer than [`MAX_CODE_BYTES`].
    TooLarge { bytes: usize },
    /// The run is not in the index.
    UnknownRun(RunId),
    /// The run has already ended.
    AlreadyEnded(RunId),
    /// Reading or writing the files failed.
    Io(String),
}

impl std::fmt::Display for CodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodeError::TooLarge { bytes } => {
                write!(f, "The code is {} KB; at most {} KB is allowed.", bytes.div_ceil(1024), MAX_CODE_BYTES / 1024)
            }
            CodeError::UnknownRun(id) => write!(f, "There is no code run {id}."),
            CodeError::AlreadyEnded(id) => write!(f, "Code run {id} has already ended."),
            CodeError::Io(e) => write!(f, "The code store could not be written: {e}"),
        }
    }
}

impl std::error::Error for CodeError {}

impl From<anyhow::Error> for CodeError {
    fn from(e: anyhow::Error) -> Self {
        CodeError::Io(format!("{e:#}"))
    }
}

/// What kept Activity and history rows point to: a record they name is
/// never pruned ([`CodeStore::prune`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodeRefs {
    pub runs: HashSet<RunId>,
    pub shas: HashSet<CodeSha>,
}

impl CodeRefs {
    pub fn add(&mut self, step: &CodeStepRef) {
        self.runs.insert(step.run);
        self.shas.insert(step.sha.clone());
    }

    pub fn extend(&mut self, other: CodeRefs) {
        self.runs.extend(other.runs);
        self.shas.extend(other.shas);
    }
}

/// What [`CodeStore::prune`] removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pruned {
    pub runs: usize,
    pub code_files: usize,
}

// ---------------------------------------------------------------------------
// Saved code
// ---------------------------------------------------------------------------

/// A saved piece of code: `<config dir>/agent-code/<file>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedCode {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub code: String,
    /// The client's name that saved it ("Claude Code").
    pub saved_by: String,
    pub saved_at: DateTime<Utc>,
    /// Times `codemode.run` ran it.
    #[serde(default)]
    pub uses: u64,
}

impl SavedCode {
    pub fn sha(&self) -> CodeSha {
        CodeSha::of(&self.code)
    }
}

/// Saving replaced an existing piece or added one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    Added,
    Replaced,
}

/// Why saved code was not saved. Its `Display` is the message `codemode.save`
/// throws, with the hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// A blank name.
    EmptyName,
    /// A name longer than [`MAX_NAME_CHARS`] or with control characters.
    BadName,
    /// A description longer than [`MAX_DESCRIPTION_CHARS`].
    DescriptionTooLong,
    /// More than [`MAX_CODE_BYTES`].
    TooLarge { bytes: usize },
    /// [`MAX_SAVED`] pieces are saved and the name is new.
    Full { count: usize },
    Io(String),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::EmptyName => f.write_str("Give the code a name."),
            SaveError::BadName => {
                write!(f, "A name is at most {MAX_NAME_CHARS} characters, without line breaks or control characters.")
            }
            SaveError::DescriptionTooLong => write!(f, "A description is at most {MAX_DESCRIPTION_CHARS} characters."),
            SaveError::TooLarge { bytes } => write!(
                f,
                "The code is {} KB; saved code is at most {} KB. Save a smaller piece.",
                bytes.div_ceil(1024),
                MAX_CODE_BYTES / 1024
            ),
            SaveError::Full { count } => write!(
                f,
                "{count} pieces of code are saved, the most there can be. Save under an existing name to replace it, or drop older code."
            ),
            SaveError::Io(e) => write!(f, "The code could not be saved: {e}"),
        }
    }
}

impl std::error::Error for SaveError {}

/// A name as kept: trimmed. `None` when it breaks the rule.
fn checked_name(name: &str) -> Result<&str, SaveError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(SaveError::EmptyName);
    }
    if name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(SaveError::BadName);
    }
    Ok(name)
}

/// The file of saved code `name`: a readable slug plus a hash of the exact
/// name, so names differing only in case or punctuation never share a file.
fn saved_file_name(name: &str) -> String {
    let mut slug: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    slug.truncate(40);
    let hash = CodeSha::of(name);
    if slug.is_empty() { format!("{}.json", &hash.as_str()[..16]) } else { format!("{slug}-{}.json", &hash.as_str()[..16]) }
}

// ---------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Index {
    /// Runs by id, as last written.
    runs: BTreeMap<RunId, RunEntry>,
    /// The highest run number ever handed out (also those pruned).
    last: u64,
    /// Lines in the file, to know when compacting pays.
    lines: usize,
    /// The file ends inside a line (a write cut short): the next append
    /// starts a new line first.
    torn: bool,
}

struct Inner {
    dir: PathBuf,
    index: Mutex<Index>,
    /// Serialises saved-code writes (count checks, replace).
    saving: Mutex<()>,
}

/// Code mode's files: run records and saved code, in one directory.
#[derive(Clone)]
pub struct CodeStore {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for CodeStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeStore").field("dir", &self.inner.dir).finish()
    }
}

/// `meta` line of `runs.jsonl` keeping the highest run number across
/// pruning (written when compacting).
#[derive(Serialize, Deserialize)]
struct LastLine {
    last_run: u64,
}

impl CodeStore {
    /// The store in `<config dir>/agent-code/` ([`CODE_DIR`]).
    pub fn in_config_dir(config_dir: &Path) -> Result<Self> {
        Self::open(config_dir.join(CODE_DIR))
    }

    /// The store in `dir` (created on first write). Reads the index; lines it
    /// cannot read are skipped (logged), so one torn line never loses the
    /// others.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        let mut index = Index::default();
        let path = dir.join(RUNS_INDEX);
        match fs::read_to_string(&path) {
            Ok(text) => {
                index.torn = !text.is_empty() && !text.ends_with('\n');
                for line in text.lines().filter(|l| !l.trim().is_empty()) {
                    index.lines += 1;
                    if let Ok(e) = serde_json::from_str::<RunEntry>(line) {
                        index.last = index.last.max(e.run.0);
                        index.runs.insert(e.run, e);
                    } else if let Ok(l) = serde_json::from_str::<LastLine>(line) {
                        index.last = index.last.max(l.last_run);
                    } else {
                        log::warn!("agent code: skipping an unreadable line of {}", path.display());
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        }
        Ok(Self { inner: Arc::new(Inner { dir, index: Mutex::new(index), saving: Mutex::new(()) }) })
    }

    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    fn runs_dir(&self) -> PathBuf {
        self.inner.dir.join(RUNS_DIR)
    }

    /// The path of the code with hash `sha` (whether or not it is stored).
    pub fn code_path(&self, sha: &CodeSha) -> PathBuf {
        self.runs_dir().join(format!("{sha}.js"))
    }

    // -- Run records --------------------------------------------------------

    /// Keeps `code` by its hash (once per distinct code) and returns it.
    pub fn record_code(&self, code: &str) -> Result<CodeSha, CodeError> {
        if code.len() > MAX_CODE_BYTES {
            return Err(CodeError::TooLarge { bytes: code.len() });
        }
        let sha = CodeSha::of(code);
        if !self.code_path(&sha).is_file() {
            write_atomic(&self.runs_dir(), &format!("{sha}.js"), code.as_bytes())?;
        }
        Ok(sha)
    }

    /// The code with hash `sha`, if kept.
    pub fn code(&self, sha: &CodeSha) -> Option<String> {
        fs::read_to_string(self.code_path(sha)).ok()
    }

    /// Records the code and the run's start, and numbers the run.
    pub fn begin_run(&self, run: NewRun<'_>) -> Result<RunEntry, CodeError> {
        let sha = self.record_code(run.code)?;
        let mut index = self.inner.index.lock();
        let id = RunId(index.last + 1);
        let entry = RunEntry {
            run: id,
            session: run.session.to_string(),
            client: run.client.to_string(),
            agent_name: run.agent_name.map(str::trim).filter(|n| !n.is_empty()).map(str::to_string),
            reason: run.reason.trim().to_string(),
            start: run.start,
            end: None,
            outcome: None,
            sha,
        };
        self.append(&mut index, &entry)?;
        index.last = id.0;
        index.runs.insert(id, entry.clone());
        Ok(entry)
    }

    /// Records how run `id` ended.
    pub fn end_run(&self, id: RunId, outcome: RunOutcome, at: DateTime<Utc>) -> Result<RunEntry, CodeError> {
        let mut index = self.inner.index.lock();
        let Some(mut entry) = index.runs.get(&id).cloned() else { return Err(CodeError::UnknownRun(id)) };
        if entry.is_ended() {
            return Err(CodeError::AlreadyEnded(id));
        }
        entry.end = Some(at.max(entry.start));
        entry.outcome = Some(outcome);
        self.append(&mut index, &entry)?;
        index.runs.insert(id, entry.clone());
        Ok(entry)
    }

    /// Ends every run still open as stopped by Jnana (decision 13): call it
    /// once at start, before any run begins. Returns the runs it ended.
    pub fn end_unfinished(&self, at: DateTime<Utc>) -> Result<Vec<RunEntry>, CodeError> {
        let open: Vec<RunId> = self.inner.index.lock().runs.values().filter(|e| !e.is_ended()).map(|e| e.run).collect();
        let mut ended = Vec::with_capacity(open.len());
        for id in open {
            match self.end_run(id, RunOutcome::Stopped { by: StoppedBy::Jnana, detail: None }, at) {
                Ok(e) => ended.push(e),
                Err(CodeError::AlreadyEnded(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(ended)
    }

    /// Run `id`, as last recorded.
    pub fn run(&self, id: RunId) -> Option<RunEntry> {
        self.inner.index.lock().runs.get(&id).cloned()
    }

    /// Every run kept, oldest first.
    pub fn runs(&self) -> Vec<RunEntry> {
        self.inner.index.lock().runs.values().cloned().collect()
    }

    /// Drops run records older than `retain_until` (ended before it) that no
    /// kept row points to (`kept`), then the code files nothing points to
    /// any more (no run, no kept row, no saved code). Open runs are never
    /// dropped. Rewrites the index compactly.
    pub fn prune(&self, retain_until: DateTime<Utc>, kept: &CodeRefs) -> Result<Pruned, CodeError> {
        let mut pruned = Pruned::default();
        let mut index = self.inner.index.lock();
        let before = index.runs.len();
        index.runs.retain(|id, e| match e.end {
            None => true,
            Some(end) => end >= retain_until || kept.runs.contains(id) || kept.shas.contains(&e.sha),
        });
        pruned.runs = before - index.runs.len();
        if pruned.runs > 0 || index.lines > index.runs.len() * 2 + 16 {
            self.compact(&mut index)?;
        }
        let mut wanted: HashSet<CodeSha> = index.runs.values().map(|e| e.sha.clone()).collect();
        drop(index);
        wanted.extend(kept.shas.iter().cloned());
        // Saved code's own hash stays resolvable while it is saved.
        wanted.extend(self.list().iter().map(SavedCode::sha));
        if let Ok(files) = fs::read_dir(self.runs_dir()) {
            for f in files.flatten() {
                let name = f.file_name();
                let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".js")) else { continue };
                let Some(sha) = CodeSha::parse(stem) else { continue };
                if !wanted.contains(&sha) && fs::remove_file(f.path()).is_ok() {
                    pruned.code_files += 1;
                }
            }
        }
        Ok(pruned)
    }

    fn append(&self, index: &mut Index, entry: &RunEntry) -> Result<(), CodeError> {
        create_private_dir(&self.inner.dir)?;
        let path = self.inner.dir.join(RUNS_INDEX);
        let mut line = if index.torn { vec![b'\n'] } else { Vec::new() };
        line.extend(serde_json::to_vec(entry).map_err(|e| CodeError::Io(e.to_string()))?);
        line.push(b'\n');
        let mut opts = fs::OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let mut file = opts.open(&path).map_err(|e| CodeError::Io(format!("opening {}: {e}", path.display())))?;
        file.write_all(&line).map_err(|e| CodeError::Io(format!("writing {}: {e}", path.display())))?;
        index.lines += 1;
        index.torn = false;
        Ok(())
    }

    fn compact(&self, index: &mut Index) -> Result<(), CodeError> {
        let mut out = serde_json::to_vec(&LastLine { last_run: index.last }).map_err(|e| CodeError::Io(e.to_string()))?;
        out.push(b'\n');
        for e in index.runs.values() {
            out.extend(serde_json::to_vec(e).map_err(|e| CodeError::Io(e.to_string()))?);
            out.push(b'\n');
        }
        write_atomic(&self.inner.dir, RUNS_INDEX, &out)?;
        index.lines = index.runs.len() + 1;
        index.torn = false;
        Ok(())
    }

    // -- Saved code ---------------------------------------------------------

    /// Saves `code` as `name` (trimmed), replacing a piece of that name.
    pub fn save(&self, name: &str, description: &str, code: &str, saved_by: &str, at: DateTime<Utc>) -> Result<Saved, SaveError> {
        let name = checked_name(name)?;
        let description = description.trim();
        if description.chars().count() > MAX_DESCRIPTION_CHARS {
            return Err(SaveError::DescriptionTooLong);
        }
        if code.len() > MAX_CODE_BYTES {
            return Err(SaveError::TooLarge { bytes: code.len() });
        }
        let _saving = self.inner.saving.lock();
        let file = saved_file_name(name);
        let replaced = self.read_saved(&self.inner.dir.join(&file)).is_some_and(|s| s.name == name);
        if !replaced {
            let count = self.count();
            if count >= MAX_SAVED {
                return Err(SaveError::Full { count });
            }
        }
        let piece = SavedCode {
            name: name.to_string(),
            description: description.to_string(),
            code: code.to_string(),
            saved_by: saved_by.trim().to_string(),
            saved_at: at,
            uses: 0,
        };
        self.write_saved(&file, &piece).map_err(|e| SaveError::Io(format!("{e:#}")))?;
        Ok(if replaced { Saved::Replaced } else { Saved::Added })
    }

    /// Saved code `name` (trimmed, exact).
    pub fn get(&self, name: &str) -> Option<SavedCode> {
        let name = name.trim();
        self.read_saved(&self.inner.dir.join(saved_file_name(name))).filter(|s| s.name == name)
    }

    /// Counts a use of saved code `name` (`codemode.run`) and returns it.
    pub fn mark_used(&self, name: &str) -> Option<SavedCode> {
        let _saving = self.inner.saving.lock();
        let mut piece = self.get(name)?;
        piece.uses += 1;
        if let Err(e) = self.write_saved(&saved_file_name(&piece.name), &piece) {
            log::warn!("agent code: counting a use of {:?}: {e:#}", piece.name);
        }
        Some(piece)
    }

    /// Removes saved code `name`. False when there was none.
    pub fn remove(&self, name: &str) -> bool {
        let _saving = self.inner.saving.lock();
        if self.get(name).is_none() {
            return false;
        }
        fs::remove_file(self.inner.dir.join(saved_file_name(name.trim()))).is_ok()
    }

    /// Every saved piece, by name.
    pub fn list(&self) -> Vec<SavedCode> {
        let mut out: Vec<SavedCode> = self.saved_files().iter().filter_map(|p| self.read_saved(p)).collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// How many pieces are saved (Preferences: "Agents saved 4 pieces of code").
    pub fn count(&self) -> usize {
        self.saved_files().len()
    }

    /// Removes all saved code (Preferences › Clear). Run records stay, so
    /// old rows keep resolving. Returns how many were removed.
    pub fn clear_saved(&self) -> usize {
        let _saving = self.inner.saving.lock();
        self.saved_files().iter().filter(|p| fs::remove_file(p).is_ok()).count()
    }

    fn saved_files(&self) -> Vec<PathBuf> {
        let Ok(dir) = fs::read_dir(&self.inner.dir) else { return Vec::new() };
        dir.flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "json"))
            .filter(|p| !p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.')))
            .collect()
    }

    fn read_saved(&self, path: &Path) -> Option<SavedCode> {
        let bytes = fs::read(path).ok()?;
        serde_json::from_slice(&bytes).map_err(|e| log::warn!("agent code: skipping {}: {e}", path.display())).ok()
    }

    fn write_saved(&self, file: &str, piece: &SavedCode) -> Result<()> {
        let mut json = serde_json::to_vec_pretty(piece)?;
        json.push(b'\n');
        write_atomic(&self.inner.dir, file, &json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn temp() -> Dir {
        Dir(std::env::temp_dir().join(format!("jnana-code-test-{}", uuid::Uuid::new_v4().simple())))
    }
    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }
    fn new_run<'a>(code: &'a str, at: &str) -> NewRun<'a> {
        NewRun { session: "s1", client: "Claude Code", agent_name: Some("RaviBot"), reason: "Table sizes", code, start: t(at) }
    }

    #[test]
    fn sha_is_sha256_hex_and_round_trips() {
        let s = CodeSha::of("");
        assert_eq!(s.as_str(), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(CodeSha::parse(&s.as_str().to_uppercase()), Some(s.clone()));
        assert_eq!(CodeSha::parse("abc"), None);
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<CodeSha>(&json).unwrap(), s);
        assert!(serde_json::from_str::<CodeSha>("\"nope\"").is_err());
    }

    #[test]
    fn run_ids_read_and_write_as_c_numbers() {
        assert_eq!(RunId(3).to_string(), "c3");
        assert_eq!(RunId::parse("c3"), Some(RunId(3)));
        assert_eq!(RunId::parse("3"), Some(RunId(3)));
        assert_eq!(RunId::parse("c"), None);
        assert_eq!(RunId::parse("cx"), None);
        assert_eq!(serde_json::to_string(&RunId(12)).unwrap(), "\"c12\"");
    }

    #[test]
    fn code_is_kept_once_per_distinct_code() {
        let d = temp();
        let s = CodeStore::open(&d.0).unwrap();
        let a = s.record_code("return 1").unwrap();
        let b = s.record_code("return 1").unwrap();
        assert_eq!(a, b);
        assert_eq!(fs::read_dir(d.0.join(RUNS_DIR)).unwrap().count(), 1);
        assert_eq!(s.code(&a).as_deref(), Some("return 1"));
        let big = "x".repeat(MAX_CODE_BYTES + 1);
        assert_eq!(s.record_code(&big), Err(CodeError::TooLarge { bytes: MAX_CODE_BYTES + 1 }));
        assert!(s.record_code(&"x".repeat(MAX_CODE_BYTES)).is_ok());
    }

    #[test]
    fn runs_are_numbered_ended_and_survive_a_reopen() {
        let d = temp();
        let s = CodeStore::open(&d.0).unwrap();
        let r1 = s.begin_run(new_run("return 1", "2026-12-11T10:00:00Z")).unwrap();
        let r2 = s.begin_run(NewRun { session: "s2", ..new_run("return 1", "2026-12-11T10:00:01Z") }).unwrap();
        assert_eq!((r1.run, r2.run), (RunId(1), RunId(2)));
        assert_eq!(r1.sha, r2.sha);
        assert_eq!(r1.agent_name.as_deref(), Some("RaviBot"));
        let ended = s.end_run(r1.run, RunOutcome::Completed, t("2026-12-11T10:00:05Z")).unwrap();
        assert_eq!(ended.outcome, Some(RunOutcome::Completed));
        assert_eq!(s.end_run(r1.run, RunOutcome::Completed, t("2026-12-11T10:00:06Z")), Err(CodeError::AlreadyEnded(r1.run)));
        assert_eq!(s.end_run(RunId(9), RunOutcome::Completed, t("2026-12-11T10:00:06Z")), Err(CodeError::UnknownRun(RunId(9))));

        let s = CodeStore::open(&d.0).unwrap();
        assert_eq!(s.run(r1.run).unwrap().outcome, Some(RunOutcome::Completed));
        assert!(!s.run(r2.run).unwrap().is_ended());
        // Jnana quit while r2 ran (decision 13).
        let quit = s.end_unfinished(t("2026-12-11T11:00:00Z")).unwrap();
        assert_eq!(quit.len(), 1);
        assert_eq!(quit[0].outcome, Some(RunOutcome::Stopped { by: StoppedBy::Jnana, detail: None }));
        let r3 = s.begin_run(new_run("return 2", "2026-12-11T11:00:01Z")).unwrap();
        assert_eq!(r3.run, RunId(3));
    }

    #[test]
    fn outcomes_are_written_as_status_and_by() {
        let o = RunOutcome::Stopped { by: StoppedBy::Limit, detail: Some("Steps: 200".into()) };
        let json = serde_json::to_string(&o).unwrap();
        assert_eq!(json, r#"{"status":"stopped","by":"limit","detail":"Steps: 200"}"#);
        assert_eq!(serde_json::from_str::<RunOutcome>(&json).unwrap(), o);
        assert_eq!(serde_json::to_string(&RunOutcome::Completed).unwrap(), r#"{"status":"completed"}"#);
    }

    #[test]
    fn who_stopped_a_run_survives_a_reopen_and_an_unknown_value_reads_as_stopped() {
        let d = temp();
        let s = CodeStore::open(&d.0).unwrap();
        let mine = s.begin_run(new_run("return 1", "2026-12-11T10:00:00Z")).unwrap();
        let left = s.begin_run(new_run("return 2", "2026-12-11T10:00:01Z")).unwrap();
        let old = s.begin_run(new_run("return 3", "2026-12-11T10:00:02Z")).unwrap();
        let later = s.begin_run(new_run("return 4", "2026-12-11T10:00:03Z")).unwrap();
        let stopped = |by| RunOutcome::Stopped { by, detail: None };
        s.end_run(mine.run, stopped(StoppedBy::AgentStopped), t("2026-12-11T10:00:05Z")).unwrap();
        s.end_run(left.run, stopped(StoppedBy::AgentLeft), t("2026-12-11T10:00:06Z")).unwrap();
        assert_eq!(serde_json::to_string(&StoppedBy::AgentStopped).unwrap(), r#""agent_stopped""#);
        assert_eq!(serde_json::to_string(&StoppedBy::AgentLeft).unwrap(), r#""agent_left""#);

        // Lines as an older build wrote them ("agent") and as a later build
        // might ("teleported"), ending runs `old` and `later`.
        let path = d.0.join(RUNS_INDEX);
        let mut text = std::fs::read_to_string(&path).unwrap();
        let left_line = text.lines().last().unwrap().to_string();
        let as_run = |line: &str, run: RunId, by: &str| {
            line.replace(&format!(r#""run":"{}""#, left.run), &format!(r#""run":"{run}""#))
                .replace(r#""by":"agent_left""#, &format!(r#""by":"{by}""#))
        };
        for (run, by) in [(old.run, "agent"), (later.run, "teleported")] {
            let line = as_run(&left_line, run, by);
            assert!(line.contains(&format!(r#""by":"{by}""#)) && line.contains(&format!(r#""run":"{run}""#)), "{line}");
            text.push_str(&line);
            text.push('\n');
        }
        std::fs::write(&path, text).unwrap();

        // Reopened: each reads back as itself, and none looks unfinished
        // (so none is rewritten as Jnana's stop at start).
        let s = CodeStore::open(&d.0).unwrap();
        assert_eq!(s.run(mine.run).unwrap().outcome, Some(stopped(StoppedBy::AgentStopped)));
        assert_eq!(s.run(left.run).unwrap().outcome, Some(stopped(StoppedBy::AgentLeft)));
        assert_eq!(s.run(old.run).unwrap().outcome, Some(stopped(StoppedBy::AgentLegacy)), "old \"agent\": the legacy value");
        assert_eq!(s.run(later.run).unwrap().outcome, Some(stopped(StoppedBy::Unknown)), "a later build's value");
        assert!(s.end_unfinished(t("2026-12-11T11:00:00Z")).unwrap().is_empty(), "nothing looks unfinished");
        let s = CodeStore::open(&d.0).unwrap();
        assert_eq!(s.run(old.run).unwrap().outcome, Some(stopped(StoppedBy::AgentLegacy)), "not rewritten");
        assert_eq!(s.run(later.run).unwrap().outcome, Some(stopped(StoppedBy::Unknown)), "not rewritten");
        assert_eq!(serde_json::from_str::<StoppedBy>(r#""agent""#).unwrap(), StoppedBy::AgentLegacy);
    }

    #[test]
    fn a_torn_line_skips_only_itself() {
        let d = temp();
        let s = CodeStore::open(&d.0).unwrap();
        s.begin_run(new_run("return 1", "2026-12-11T10:00:00Z")).unwrap();
        let mut f = fs::OpenOptions::new().append(true).open(d.0.join(RUNS_INDEX)).unwrap();
        f.write_all(b"{\"run\":\"c2\",\"sess").unwrap();
        drop(f);
        let s = CodeStore::open(&d.0).unwrap();
        assert_eq!(s.runs().len(), 1);
        // The next run starts on a line of its own.
        let r = s.begin_run(new_run("return 2", "2026-12-11T10:00:01Z")).unwrap();
        let s = CodeStore::open(&d.0).unwrap();
        assert_eq!(s.run(r.run), Some(r));
    }

    #[test]
    fn pruning_keeps_what_rows_point_to_and_open_runs() {
        let d = temp();
        let s = CodeStore::open(&d.0).unwrap();
        let old = s.begin_run(new_run("return 'old'", "2026-12-01T10:00:00Z")).unwrap();
        s.end_run(old.run, RunOutcome::Completed, t("2026-12-01T10:00:01Z")).unwrap();
        let pointed = s.begin_run(new_run("return 'pointed'", "2026-12-01T10:00:00Z")).unwrap();
        s.end_run(pointed.run, RunOutcome::Error { message: Some("boom".into()) }, t("2026-12-01T10:00:01Z")).unwrap();
        let open = s.begin_run(new_run("return 'open'", "2026-12-01T10:00:00Z")).unwrap();
        let recent = s.begin_run(new_run("return 'recent'", "2026-12-10T10:00:00Z")).unwrap();
        s.end_run(recent.run, RunOutcome::Completed, t("2026-12-10T10:00:01Z")).unwrap();
        s.save("Kept", "", "return 'saved'", "Claude Code", t("2026-12-01T09:00:00Z")).unwrap();
        let saved_sha = s.record_code("return 'saved'").unwrap();

        let mut kept = CodeRefs::default();
        kept.runs.insert(pointed.run);
        let p = s.prune(t("2026-12-05T00:00:00Z"), &kept).unwrap();
        assert_eq!(p, Pruned { runs: 1, code_files: 1 });
        assert!(s.run(old.run).is_none());
        assert!(s.code(&old.sha).is_none());
        for id in [pointed.run, open.run, recent.run] {
            assert!(s.run(id).is_some(), "{id} kept");
        }
        assert!(s.code(&saved_sha).is_some(), "saved code's hash stays");

        // The pruned run's number is never handed out again.
        let s = CodeStore::open(&d.0).unwrap();
        assert_eq!(s.runs().len(), 3);
        let next = s.begin_run(new_run("return 5", "2026-12-11T10:00:00Z")).unwrap();
        assert_eq!(next.run, RunId(5));
        // A row pointing by sha alone keeps its run too.
        let mut by_sha = CodeRefs::default();
        by_sha.shas.insert(recent.sha.clone());
        s.prune(t("2027-01-01T00:00:00Z"), &by_sha).unwrap();
        assert!(s.run(recent.run).is_some());
        assert!(s.run(pointed.run).is_none());
        assert!(s.run(open.run).is_some(), "open runs never go");
    }

    #[test]
    fn saved_code_saves_replaces_lists_and_counts_uses() {
        let d = temp();
        let s = CodeStore::open(&d.0).unwrap();
        assert_eq!(s.count(), 0);
        let at = t("2026-12-11T10:00:00Z");
        assert_eq!(s.save(" Table sizes ", "Sizes of every table", "return 1", "Claude Code", at), Ok(Saved::Added));
        assert_eq!(s.save("table sizes", "", "return 2", "Cursor", at), Ok(Saved::Added), "names differ by case");
        assert_eq!(s.save("Table sizes", "Sizes", "return 3", "Cursor", at), Ok(Saved::Replaced));
        assert_eq!(s.count(), 2);
        let got = s.get("Table sizes").unwrap();
        assert_eq!((got.code.as_str(), got.saved_by.as_str(), got.description.as_str()), ("return 3", "Cursor", "Sizes"));
        assert_eq!(got.sha(), CodeSha::of("return 3"));
        assert_eq!(s.mark_used("Table sizes").unwrap().uses, 1);
        assert_eq!(s.mark_used("Table sizes").unwrap().uses, 2);
        assert!(s.mark_used("Nope").is_none());
        assert_eq!(s.list().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Table sizes", "table sizes"]);
        assert!(s.remove("table sizes"));
        assert!(!s.remove("table sizes"));
        assert_eq!(s.count(), 1);
    }

    #[test]
    fn saving_refuses_bad_names_large_code_and_a_full_store() {
        let d = temp();
        let s = CodeStore::open(&d.0).unwrap();
        let at = t("2026-12-11T10:00:00Z");
        assert_eq!(s.save("  ", "", "1", "c", at), Err(SaveError::EmptyName));
        assert_eq!(s.save("a\nb", "", "1", "c", at), Err(SaveError::BadName));
        assert_eq!(s.save(&"n".repeat(MAX_NAME_CHARS + 1), "", "1", "c", at), Err(SaveError::BadName));
        assert_eq!(s.save("n", &"d".repeat(MAX_DESCRIPTION_CHARS + 1), "1", "c", at), Err(SaveError::DescriptionTooLong));
        let big = "x".repeat(MAX_CODE_BYTES + 1);
        assert_eq!(s.save("n", "", &big, "c", at), Err(SaveError::TooLarge { bytes: MAX_CODE_BYTES + 1 }));
        for i in 0..MAX_SAVED {
            s.save(&format!("piece {i}"), "", "1", "c", at).unwrap();
        }
        let full = s.save("one more", "", "1", "c", at).unwrap_err();
        assert_eq!(full, SaveError::Full { count: MAX_SAVED });
        assert!(full.to_string().contains("existing name"), "{full}");
        assert_eq!(s.save("piece 7", "", "2", "c", at), Ok(Saved::Replaced), "replacing works when full");
    }

    #[test]
    fn clearing_saved_code_keeps_run_records() {
        let d = temp();
        let s = CodeStore::open(&d.0).unwrap();
        let at = t("2026-12-11T10:00:00Z");
        s.save("A", "", "return 'a'", "c", at).unwrap();
        s.save("B", "", "return 'b'", "c", at).unwrap();
        let r = s.begin_run(new_run("return 'a'", "2026-12-11T10:00:00Z")).unwrap();
        assert_eq!(s.clear_saved(), 2);
        assert_eq!(s.count(), 0);
        assert!(s.run(r.run).is_some());
        assert_eq!(s.code(&r.sha).as_deref(), Some("return 'a'"));
        assert!(d.0.join(RUNS_INDEX).is_file());
    }
}
