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
    search_named(entries, query, this, limit, |_| None)
}

/// [`search`] that also finds runs by text beside their SQL (phase 12d:
/// the query's name, the tables it names): each word in that text or the
/// SQL. `name_of` gives a statement's text beside its SQL.
pub fn search_named<'a>(entries: &[HistoryEntry], query: &str, this: Option<Uuid>, limit: usize, name_of: impl Fn(&str) -> Option<&'a str>) -> Vec<HistoryEntry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut seen = std::collections::HashSet::new();
    entries
        .iter()
        .filter(|e| this.is_none_or(|c| e.connection == c))
        .filter(|e| {
            let text = match name_of(&e.sql) {
                Some(name) => format!("{}\n{}", name.to_lowercase(), e.sql.to_lowercase()),
                None => e.sql.to_lowercase(),
            };
            words.iter().all(|w| text.contains(w.as_str()))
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

    #[test]
    fn recall_keeps_real_inputs_and_forgets_where_it_was() {
        let mut r = Recall::default();
        assert_eq!(r.older(), None);
        assert_eq!(r.newer(), None);
        r.push("   ");
        r.push("select 1;   \n");
        assert_eq!((r.len(), r.older()), (1, Some("select 1;")));
        assert!(r.is_stepping());
        // A new input ends the stepping; the next ↑ starts from the newest.
        r.push("select 2;");
        assert!(!r.is_stepping());
        assert_eq!(r.older(), Some("select 2;"));
        // Saved without the stepping position.
        let back: Recall = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert!(!back.is_stepping() && back.len() == 2);
        // At most KEEP inputs, the oldest dropped first.
        for i in 0..KEEP + 10 {
            r.push(&format!("select {i};"));
        }
        assert_eq!(r.len(), KEEP);
        r.reset();
        assert_eq!(r.older(), Some(format!("select {};", KEEP + 9).as_str()));
    }

    #[test]
    fn search_finds_runs_by_name() {
        let a = Uuid::new_v4();
        let entries = vec![entry(a, "select c.full_name, count(*) from refunds r join customers c on c.id = r.customer_id group by 1 having count(*) > 2"), entry(a, "select * from payments")];
        let name_of = |sql: &str| sql.contains("refunds").then_some("Customers with more than two refunds");
        assert_eq!(search_named(&entries, "two refunds", None, 10, name_of).len(), 1, "words of the name");
        assert_eq!(search_named(&entries, "customers having", None, 10, name_of).len(), 1, "name and SQL together");
        assert_eq!(search_named(&entries, "payments", None, 10, name_of).len(), 1, "unnamed runs by their SQL");
        assert!(search(&entries, "two refunds", None, 10).is_empty(), "without names, the SQL only");
    }

    #[test]
    fn search_is_newest_first_capped_and_highlights_safely() {
        let a = Uuid::new_v4();
        let entries: Vec<_> = (0..5).map(|i| entry(a, &format!("select {i} from t"))).collect();
        let found = search(&entries, "", None, 3);
        assert_eq!(found.iter().map(|e| e.sql.as_str()).collect::<Vec<_>>(), ["select 0 from t", "select 1 from t", "select 2 from t"]);
        // The same statement with other surrounding whitespace is one.
        let twice = vec![entry(a, "select 1"), entry(a, "  select 1\n")];
        assert_eq!(search(&twice, "select", None, 10).len(), 1);
        // Overlapping words merge; text whose lowercase changes length gets no highlight.
        assert_eq!(hits("selection", "sel select"), vec![0..6]);
        assert_eq!(hits("SELECT 'İ'", "select"), Vec::<std::ops::Range<usize>>::new());
        assert_eq!(hits("select 'é'", "é"), vec![8..10]);
    }
}
