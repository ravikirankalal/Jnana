//! Persistent query history: every statement the user runs, appended as one
//! JSON line to `history.jsonl` in the config directory (0600 on Unix).
//!
//! The file is capped at [`DEFAULT_CAP`] entries: it is compacted when opened,
//! and again whenever appends overshoot the cap by 10%.

use std::collections::VecDeque;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::store::{HISTORY_FILE, create_private_dir, write_atomic};

pub const DEFAULT_CAP: usize = 5_000;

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

/// The query history. Thread-safe; share it as `Arc<History>` and hand it to
/// [`crate::Connection::set_history`] so statements are recorded automatically.
pub struct History {
    dir: PathBuf,
    cap: usize,
    /// Oldest first.
    entries: Mutex<VecDeque<HistoryEntry>>,
}

impl std::fmt::Debug for History {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("History").field("path", &self.path()).field("len", &self.len()).finish()
    }
}

impl History {
    /// Loads `dir/history.jsonl` (missing is empty; unreadable lines are
    /// skipped) and compacts it to the newest `cap` entries if needed.
    pub fn open(dir: &Path, cap: usize) -> Result<Self> {
        let path = dir.join(HISTORY_FILE);
        let mut entries = VecDeque::new();
        let mut dirty = false;
        match fs::read_to_string(&path) {
            Ok(text) => {
                for line in text.lines().filter(|l| !l.trim().is_empty()) {
                    match serde_json::from_str::<HistoryEntry>(line) {
                        Ok(e) => entries.push_back(e),
                        Err(_) => dirty = true,
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        }
        while entries.len() > cap {
            entries.pop_front();
            dirty = true;
        }
        let history = Self { dir: dir.to_path_buf(), cap, entries: Mutex::new(entries) };
        if dirty {
            history.rewrite(&history.entries.lock())?;
        }
        Ok(history)
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join(HISTORY_FILE)
    }

    pub fn len(&self) -> usize {
        self.entries.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Appends an entry to memory and the file.
    pub fn record(&self, entry: HistoryEntry) -> Result<()> {
        let mut entries = self.entries.lock();
        let line = serde_json::to_string(&entry)?;
        entries.push_back(entry);
        if entries.len() > self.cap + self.cap / 10 {
            while entries.len() > self.cap {
                entries.pop_front();
            }
            return self.rewrite(&entries);
        }
        create_private_dir(&self.dir)?;
        let mut opts = fs::OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let path = self.path();
        let mut file = opts.open(&path).with_context(|| format!("opening {}", path.display()))?;
        file.write_all(format!("{line}\n").as_bytes())?;
        Ok(())
    }

    /// Newest first, optionally only one connection's.
    pub fn recent(&self, connection: Option<uuid::Uuid>, limit: usize) -> Vec<HistoryEntry> {
        self.entries
            .lock()
            .iter()
            .rev()
            .filter(|e| connection.is_none_or(|c| e.connection == c))
            .take(limit)
            .cloned()
            .collect()
    }

    /// Entries whose SQL contains every whitespace-separated word of `query`
    /// (case-insensitive), newest first.
    pub fn search(&self, query: &str) -> Vec<HistoryEntry> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.entries
            .lock()
            .iter()
            .rev()
            .filter(|e| {
                let sql = e.sql.to_lowercase();
                words.iter().all(|w| sql.contains(w.as_str()))
            })
            .cloned()
            .collect()
    }

    /// Forgets everything, in memory and on disk.
    pub fn clear(&self) -> Result<()> {
        let mut entries = self.entries.lock();
        entries.clear();
        self.rewrite(&entries)
    }

    fn rewrite(&self, entries: &VecDeque<HistoryEntry>) -> Result<()> {
        let mut out = Vec::with_capacity(entries.len() * 128);
        for e in entries {
            serde_json::to_writer(&mut out, e)?;
            out.push(b'\n');
        }
        write_atomic(&self.dir, HISTORY_FILE, &out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        std::env::temp_dir().join(format!("jnana-history-test-{}", uuid::Uuid::new_v4().simple()))
    }

    fn entry(conn: uuid::Uuid, sql: &str) -> HistoryEntry {
        HistoryEntry {
            at: chrono::Local::now(),
            connection: conn,
            sql: sql.into(),
            elapsed: Duration::from_micros(12_400),
            summary: "1 row".into(),
            ok: true,
            file: None,
        }
    }

    #[test]
    fn the_source_file_is_kept_and_old_entries_still_load() {
        let old = r#"{"at":"2026-11-30T19:40:13.850665748Z","connection":"d4f4cd21-ba42-40bb-b503-b0d862925102","sql":"SELECT 1","elapsed":2.25,"summary":"1 row","ok":true}"#;
        let e: HistoryEntry = serde_json::from_str(old).expect("an entry without a file loads");
        assert_eq!(e.file, None);
        assert!(!serde_json::to_string(&e).unwrap().contains("file"), "no file, no key");
        let mut with = entry(uuid::Uuid::new_v4(), "SELECT 2");
        with.file = Some(PathBuf::from("/scripts/shop/daily.sql"));
        let back: HistoryEntry = serde_json::from_str(&serde_json::to_string(&with).unwrap()).unwrap();
        assert_eq!(back.file, with.file);
    }

    fn lines(dir: &Path) -> usize {
        fs::read_to_string(dir.join(HISTORY_FILE)).unwrap().lines().count()
    }

    #[test]
    fn records_persists_and_queries() {
        let dir = temp_dir();
        let (a, b) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        let h = History::open(&dir, 100).unwrap();
        assert!(h.is_empty());
        h.record(entry(a, "SELECT * FROM orders")).unwrap();
        h.record(entry(b, "select count(*) from customers")).unwrap();
        h.record(entry(a, "UPDATE orders SET status = 'x'")).unwrap();

        let h = History::open(&dir, 100).unwrap();
        assert_eq!(h.len(), 3);
        let recent = h.recent(None, 2);
        assert_eq!(recent[0].sql, "UPDATE orders SET status = 'x'");
        assert_eq!(recent[1].connection, b);
        assert_eq!(h.recent(Some(a), 10).len(), 2);
        assert_eq!(h.recent(Some(a), 10)[0].elapsed, Duration::from_micros(12_400));
        assert_eq!(h.search("ORDERS").len(), 2);
        assert_eq!(h.search("count customers").len(), 1);
        assert_eq!(h.search("nothing").len(), 0);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(h.path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        h.clear().unwrap();
        assert!(History::open(&dir, 100).unwrap().is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn caps_and_compacts() {
        let dir = temp_dir();
        let conn = uuid::Uuid::new_v4();
        {
            // A large cap writes everything, then reopening with a small cap compacts.
            let h = History::open(&dir, 1_000).unwrap();
            for i in 0..50 {
                h.record(entry(conn, &format!("SELECT {i}"))).unwrap();
            }
        }
        assert_eq!(lines(&dir), 50);
        let h = History::open(&dir, 20).unwrap();
        assert_eq!(h.len(), 20);
        assert_eq!(lines(&dir), 20, "compacted on open");
        assert_eq!(h.recent(None, 1)[0].sql, "SELECT 49");
        assert_eq!(h.recent(None, 100).last().unwrap().sql, "SELECT 30");

        // Appends overshoot by at most 10% before compacting again.
        for i in 50..80 {
            h.record(entry(conn, &format!("SELECT {i}"))).unwrap();
            assert!(lines(&dir) <= 22, "file grew to {}", lines(&dir));
        }
        assert!(h.len() <= 22);
        assert_eq!(h.recent(None, 1)[0].sql, "SELECT 79");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn skips_corrupt_lines() {
        let dir = temp_dir();
        create_private_dir(&dir).unwrap();
        let good = serde_json::to_string(&entry(uuid::Uuid::new_v4(), "SELECT 1")).unwrap();
        fs::write(dir.join(HISTORY_FILE), format!("{good}\n{{broken\n{good}\n")).unwrap();
        let h = History::open(&dir, 100).unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!(lines(&dir), 2, "rewritten without the broken line");
        fs::remove_dir_all(&dir).unwrap();
    }
}
