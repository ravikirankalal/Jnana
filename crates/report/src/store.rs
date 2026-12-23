//! The files under `<folder>/reports/`: the answer and the installation's
//! random id (`state.json`), reports waiting to be sent (`waiting/`, at most
//! 20), the ones sent, exactly as sent (`sent/`), and a marker for every run
//! that hasn't quit (`running/`).
//!
//! Not here: deciding what to keep or send (`reporter.rs`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::event::{Facts, Kind, What};

const MAX_WAITING: usize = 20;
const MAX_SENT: usize = 100;

/// A report not sent yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub id: Uuid,
    pub at: DateTime<Utc>,
    /// The process that wrote it.
    pub pid: u32,
    /// For a panic: whether it ended Jnana. Unknown until the next launch.
    pub fatal: Option<bool>,
    /// The copy of Jnana it happened in (not the one that sends it).
    pub facts: Facts,
    pub what: What,
}

/// A report that was sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    pub id: Uuid,
    pub kind: Kind,
    pub sent_at: DateTime<Utc>,
    /// Exactly what was sent.
    pub text: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(folder: &Path) -> Self {
        Self { root: folder.join("reports") }
    }

    fn state(&self) -> Value {
        fs::read_to_string(self.root.join("state.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}))
    }

    pub fn consent(&self) -> Option<bool> {
        self.state()["consent"].as_bool()
    }

    pub fn set_consent(&self, yes: bool) -> io::Result<()> {
        let mut state = self.state();
        state["consent"] = json!(yes);
        write(&self.root.join("state.json"), &state.to_string())
    }

    /// The random id, made and saved the first time it is needed.
    pub fn install_id(&self) -> String {
        let mut state = self.state();
        if let Some(id) = state["install"].as_str() {
            return id.to_string();
        }
        let id = Uuid::new_v4().to_string();
        state["install"] = json!(id);
        if let Err(e) = write(&self.root.join("state.json"), &state.to_string()) {
            log::warn!("report: couldn't save the installation id: {e}");
        }
        id
    }

    /// Oldest first.
    pub fn waiting(&self) -> Vec<Waiting> {
        let mut all: Vec<Waiting> = read_all(&self.root.join("waiting"));
        all.sort_by_key(|w| (w.at, w.id));
        all
    }

    pub fn put_waiting(&self, report: &Waiting) -> io::Result<()> {
        write_json(&self.root.join("waiting").join(name(report.id)), report)?;
        let all = self.waiting();
        for old in all.iter().take(all.len().saturating_sub(MAX_WAITING)) {
            self.remove_waiting(old.id);
        }
        Ok(())
    }

    pub fn remove_waiting(&self, id: Uuid) {
        remove(&self.root.join("waiting").join(name(id)));
    }

    /// Newest first.
    pub fn sent(&self) -> Vec<Sent> {
        let mut all: Vec<Sent> = read_all(&self.root.join("sent"));
        all.sort_by_key(|s| (std::cmp::Reverse(s.sent_at), s.id));
        all
    }

    pub fn put_sent(&self, report: &Sent) -> io::Result<()> {
        write_json(&self.root.join("sent").join(name(report.id)), report)?;
        for old in self.sent().iter().skip(MAX_SENT) {
            remove(&self.root.join("sent").join(name(old.id)));
        }
        Ok(())
    }

    pub fn mark_running(&self, pid: u32, at: DateTime<Utc>) -> io::Result<()> {
        write(&self.root.join("running").join(format!("{pid}.json")), &json!({ "pid": pid, "at": at }).to_string())
    }

    pub fn unmark(&self, pid: u32) {
        remove(&self.root.join("running").join(format!("{pid}.json")));
    }

    /// The runs that never said they quit: (process, when it started).
    pub fn marked(&self) -> Vec<(u32, DateTime<Utc>)> {
        let marks: Vec<Value> = read_all(&self.root.join("running"));
        marks
            .iter()
            .filter_map(|m| {
                let pid = u32::try_from(m["pid"].as_u64()?).ok()?;
                Some((pid, serde_json::from_value(m["at"].clone()).ok()?))
            })
            .collect()
    }
}

fn name(id: Uuid) -> String {
    format!("{}.json", id.simple())
}

fn write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let part = path.with_extension("part");
    fs::write(&part, text)?;
    fs::rename(&part, path)
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    write(path, &serde_json::to_string(value).map_err(io::Error::other)?)
}

/// Every readable `.json` file of `folder`; an unreadable one is skipped.
fn read_all<T: serde::de::DeserializeOwned>(folder: &Path) -> Vec<T> {
    let Ok(entries) = fs::read_dir(folder) else { return Vec::new() };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| serde_json::from_str(&fs::read_to_string(p).ok()?).ok())
        .collect()
}

fn remove(path: &Path) {
    if let Err(e) = fs::remove_file(path)
        && e.kind() != io::ErrorKind::NotFound
    {
        log::warn!("report: couldn't remove {}: {e}", path.display());
    }
}
