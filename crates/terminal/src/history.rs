//! History in a terminal: ↑/↓ on an empty prompt step through this tab's
//! inputs; ⌃R searches the app's History (every statement any tab ran),
//! for this connection or all of them.

use jnana_db::HistoryEntry;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// This tab's inputs, oldest first, and where ↑/↓ is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recall {
    inputs: Vec<String>,
    /// Index into `inputs` while stepping; `None` at the fresh prompt.
    #[serde(skip)]
    at: Option<usize>,
}

/// Inputs kept per tab.
const KEEP: usize = 500;

impl Recall {
    pub fn push(&mut self, input: &str) {
        let input = input.trim_end().to_string();
        self.at = None;
        if input.trim().is_empty() || self.inputs.last() == Some(&input) {
            return;
        }
        self.inputs.push(input);
        if self.inputs.len() > KEEP {
            self.inputs.remove(0);
        }
    }

    pub fn len(&self) -> usize {
        self.inputs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inputs.is_empty()
    }

    /// The input one older (↑); `None` past the oldest.
    pub fn older(&mut self) -> Option<&str> {
        let next = match self.at {
            None => self.inputs.len().checked_sub(1)?,
            Some(0) => return self.inputs.first().map(String::as_str),
            Some(i) => i - 1,
        };
        self.at = Some(next);
        self.inputs.get(next).map(String::as_str)
    }

    /// The input one newer (↓); past the newest, the fresh prompt ("").
    pub fn newer(&mut self) -> Option<&str> {
        let i = self.at?;
        if i + 1 >= self.inputs.len() {
            self.at = None;
            return Some("");
        }
        self.at = Some(i + 1);
        self.inputs.get(i + 1).map(String::as_str)
    }

    /// Whether ↑/↓ is stepping (the prompt shows a recalled input).
    pub fn is_stepping(&self) -> bool {
        self.at.is_some()
    }

    pub fn reset(&mut self) {
        self.at = None;
    }
}

/// Which History ⌃R searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    ThisConnection,
    AllConnections,
}

/// Statements matching `query` (every word, any case), newest first, each
/// once; `this` keeps only one connection's.
pub fn search(entries: &[HistoryEntry], query: &str, this: Option<Uuid>, limit: usize) -> Vec<HistoryEntry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut seen = std::collections::HashSet::new();
    entries
        .iter()
        .filter(|e| this.is_none_or(|c| e.connection == c))
        .filter(|e| {
            let sql = e.sql.to_lowercase();
            words.iter().all(|w| sql.contains(w.as_str()))
        })
        .filter(|e| seen.insert(e.sql.trim().to_string()))
        .take(limit)
        .cloned()
        .collect()
}

/// Byte ranges of `sql` that match a word of `query`, for highlighting.
pub fn hits(sql: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let lower = sql.to_lowercase();
    // Lowercasing can change lengths outside ASCII; highlight only when it didn't.
    if lower.len() != sql.len() {
        return Vec::new();
    }
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for w in query.split_whitespace().map(str::to_lowercase) {
        let mut from = 0;
        while let Some(i) = lower[from..].find(&w) {
            out.push(from + i..from + i + w.len());
            from += i + w.len().max(1);
        }
    }
    out.sort_by_key(|r| r.start);
    let mut merged: Vec<std::ops::Range<usize>> = Vec::new();
    for r in out {
        match merged.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_and_down_step_through_this_tabs_inputs() {
        let mut r = Recall::default();
        r.push("select 1;");
        r.push("select 2;");
        r.push("select 2;");
        assert_eq!(r.len(), 2);
        assert_eq!(r.older(), Some("select 2;"));
        assert_eq!(r.older(), Some("select 1;"));
        assert_eq!(r.older(), Some("select 1;"));
        assert_eq!(r.newer(), Some("select 2;"));
        assert_eq!(r.newer(), Some(""));
        assert_eq!(r.newer(), None);
    }

    fn entry(connection: Uuid, sql: &str) -> HistoryEntry {
        HistoryEntry {
            at: chrono::Local::now(),
            connection,
            sql: sql.into(),
            elapsed: std::time::Duration::ZERO,
            summary: String::new(),
            ok: true,
            file: None,
        }
    }

    #[test]
    fn search_this_connection_or_all() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let entries = vec![entry(a, "select * from orders"), entry(b, "SELECT count(*) FROM orders"), entry(a, "select * from orders")];
        assert_eq!(search(&entries, "orders", Some(a), 10).len(), 1);
        assert_eq!(search(&entries, "ORDERS select", None, 10).len(), 2);
        assert_eq!(hits("select * from orders", "orders sel"), vec![0..3, 14..20]);
    }
}
