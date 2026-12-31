//! The record of the scripts a bringing has copied, written by the copier
//! itself as each one lands, and the end of the copying at quit: a script
//! noted here is never copied again, edited or deleted since.
//!
//! Not here: copying a script (`jnana_scripts::import`), nor which
//! connections are brought (`crate::discovery`).

use std::collections::{HashMap, HashSet};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, TryLockError};
use std::time::{Duration, Instant};

use uuid::Uuid;

/// One line a script, added to its end: nothing written before is rewritten,
/// so that a kill loses at most the line being added. Not synced to disk.
const FILE: &str = "discovery-copied.txt";

/// The longest a quit waits for the script being copied to be noted. Copying
/// one takes milliseconds; a disk that hangs doesn't keep Jnana open.
const QUIT_WAIT: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Shared {
    path: Option<PathBuf>,
    stopped: AtomicBool,
    /// Held by a copier over one script and its line.
    gate: RwLock<()>,
    /// Lines added since Jnana started.
    lines: AtomicU64,
    /// The scripts in, by connection, whose bringing is not noted yet.
    copied: Mutex<HashMap<Uuid, HashSet<String>>>,
}

/// Cheap to clone: every clone is the same record. The default keeps no file.
#[derive(Clone, Default)]
pub struct CopyLog(Arc<Shared>);

impl CopyLog {
    /// The record in `dir`, with `kept` (from the state file) and what a
    /// quit or a kill left in it, but for the connections that are `done`.
    pub(crate) fn new(dir: Option<&std::path::Path>, mut kept: HashMap<Uuid, HashSet<String>>, done: impl Fn(Uuid) -> bool) -> Self {
        let path = dir.map(|d| d.join(FILE));
        let text = path.as_ref().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
        for (id, name) in String::from_utf8_lossy(&text).lines().filter_map(|line| line.split_once('\t')) {
            if let Ok(id) = Uuid::parse_str(id)
                && !done(id)
            {
                kept.entry(id).or_default().insert(name.to_string());
            }
        }
        Self(Arc::new(Shared { path, copied: Mutex::new(kept), ..Shared::default() }))
    }

    fn copied_map(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, HashSet<String>>> {
        self.0.copied.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The scripts in for `id`.
    pub(crate) fn copied(&self, id: Uuid) -> HashSet<String> {
        self.copied_map().get(&id).cloned().unwrap_or_default()
    }

    /// `id`'s bringing is noted as done: its scripts need no record.
    pub(crate) fn forget(&self, id: Uuid) {
        self.copied_map().remove(&id);
    }

    /// Every script in, for the state file.
    pub(crate) fn all(&self) -> Vec<(Uuid, String)> {
        let mut all: Vec<(Uuid, String)> =
            self.copied_map().iter().flat_map(|(id, scripts)| scripts.iter().map(|s| (*id, s.clone()))).collect();
        all.sort();
        all
    }

    /// Copies the script `name` of connection `id` with `copy` and notes it
    /// once it is there. `None`, with nothing started, when Jnana is
    /// quitting. Off the window's thread.
    pub fn copy<T, E>(&self, id: Uuid, name: &str, copy: impl FnOnce() -> Result<T, E>) -> Option<Result<T, E>> {
        if self.0.stopped.load(Ordering::SeqCst) {
            return None;
        }
        let _one = self.0.gate.read().unwrap_or_else(|e| e.into_inner());
        if self.0.stopped.load(Ordering::SeqCst) {
            return None;
        }
        let result = copy();
        if result.is_ok() {
            self.note(id, name);
        }
        Some(result)
    }

    fn note(&self, id: Uuid, name: &str) {
        let name = name.replace(['\n', '\r'], " ");
        let line = format!("{id}\t{name}\n");
        self.copied_map().entry(id).or_default().insert(name);
        let Some(path) = &self.0.path else { return };
        match add_line(path, &line) {
            Ok(()) => {
                self.0.lines.fetch_add(1, Ordering::SeqCst);
            }
            Err(e) => log::warn!("discovery: couldn't note a copied script: {e}"),
        }
    }

    /// No script is started from here on, and the ones being copied are
    /// waited for, at most [`QUIT_WAIT`].
    pub fn stop(&self) {
        self.0.stopped.store(true, Ordering::SeqCst);
        let until = Instant::now() + QUIT_WAIT;
        while matches!(self.0.gate.try_write(), Err(TryLockError::WouldBlock)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// How many lines this run has added, for [`Self::clear`].
    pub(crate) fn lines(&self) -> u64 {
        self.0.lines.load(Ordering::SeqCst)
    }

    /// Removes the record, once what it holds is kept elsewhere, unless a
    /// line was added since `lines`. With a copy under way it stays, for the
    /// next time: the caller holds the state file's turn, and a disk that
    /// hangs must not hold it up.
    pub(crate) fn clear(&self, lines: u64) {
        let Some(path) = &self.0.path else { return };
        let _all = match self.0.gate.try_write() {
            Ok(all) => all,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        if self.lines() == lines
            && let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!("discovery: couldn't clear the record of copied scripts: {e}");
        }
    }
}

/// Adds `line` to the end of the file, on a line of its own even after one
/// that a kill or a full disk cut short.
fn add_line(path: &std::path::Path, line: &str) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new().create(true).read(true).append(true).open(path)?;
    let mut last = [b'\n'];
    // Fails on an empty file, which needs no break.
    if file.seek(SeekFrom::End(-1)).is_ok() {
        file.read_exact(&mut last)?;
    }
    let line = if last == [b'\n'] { line.to_string() } else { format!("\n{line}") };
    file.write_all(line.as_bytes())
}
