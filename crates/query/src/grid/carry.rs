//! Open changes across a query run again: the rows they are on, taken from the
//! grid they were made in to the grid of the new result, found by primary key
//! and by nothing else. A row the result doesn't hold is kept out of view
//! until a page brings it or no change is left on it.
//!
//! Not here: which rows carry a change and what each is
//! (`crate::table_query`), the marks drawn over them (`edits`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::new_rows::NewRow;
use super::*;

/// Where the database has a row that holds a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    /// There, under the key its cells hold.
    InTable,
    /// Deleted by the open transaction, or under no key that is known.
    Unfindable,
    /// A new row that is not inserted.
    Draft,
}

type RowKey = Vec<Option<Box<str>>>;

fn key_of(cells: &[Option<Box<str>>], width: usize, keys: &[usize], row: usize) -> RowKey {
    keys.iter().map(|k| cells[row * width + k].clone()).collect()
}

impl ResultsGrid {
    /// Takes the rows `held` (data rows of `old`) into this grid, which is in
    /// edit mode. Where each is now, by its row in `old`; `None`, taking
    /// nothing, when this result's columns are not the ones `old` had.
    pub(crate) fn carry_from(&mut self, old: &ResultsGrid, held: &BTreeMap<usize, Held>) -> Option<BTreeMap<usize, usize>> {
        let width = self.columns.len();
        let keys = old.key_columns().to_vec();
        let same = width == old.columns.len() && self.columns.iter().zip(&old.columns).all(|(a, b)| a.name == b.name);
        if !same || width == 0 || keys.is_empty() || keys.iter().any(|&k| k >= width) || self.edit.is_none() {
            return None;
        }
        let fetched = self.cells.len() / width;
        let wanted: HashSet<RowKey> = held.iter().filter(|(_, h)| **h == Held::InTable).map(|(&r, _)| key_of(&old.cells, width, &keys, r)).collect();
        let mut found: HashMap<RowKey, usize> = HashMap::new();
        if !wanted.is_empty() {
            for row in 0..fetched {
                // A stand-in is no key: two of them are never the same row.
                if keys.iter().any(|&k| self.cell(row, k).is_some_and(jnana_db::is_stand_in)) {
                    continue;
                }
                let key = key_of(&self.cells, width, &keys, row);
                if wanted.contains(&key) {
                    found.insert(key, row);
                }
            }
        }
        let (mut places, mut shown_again, mut matched) = (BTreeMap::new(), Vec::new(), 0);
        for (&row, &kind) in held {
            let new = old.added.rows.get(&row).filter(|n| !n.committed);
            // Matched once: a key leads to one row.
            let at = match kind {
                Held::InTable => found.remove(&key_of(&old.cells, width, &keys, row)),
                Held::Unfindable | Held::Draft => None,
            };
            let at = match at {
                Some(at) => {
                    matched += 1;
                    at
                }
                None => {
                    let at = self.cells.len() / width;
                    let Some(values) = old.row_values(row) else { continue };
                    self.note_temporal_rows(&values);
                    Arc::make_mut(&mut self.cells).extend(values);
                    self.added.extra.insert(at);
                    if kind == Held::Draft {
                        shown_again.push(at);
                    } else {
                        self.added.off.insert(at);
                    }
                    at
                }
            };
            if let Some(new) = new {
                self.added.rows.insert(at, NewRow { id: new.id, given: new.given.clone(), committed: false, dropped: false });
            }
            if let Some(before) = old.edit.as_ref().and_then(|e| e.before.get(&row))
                && let Some(edit) = self.edit.as_mut()
            {
                edit.before.insert(at, before.clone());
            }
            if old.is_lost(row) {
                self.lock_row(at);
            }
            places.insert(row, at);
        }
        Arc::make_mut(&mut self.order).extend(shown_again);
        // The rows told apart here were counted by the server: a next page
        // overlaps by as many.
        self.carried_rows(keys, matched);
        self.added_last();
        self.revision += 1;
        self.refresh_find();
        Some(places)
    }

    /// The changed rows held that are not in these results.
    pub(crate) fn rows_not_in_results(&self) -> usize {
        self.added.off.len()
    }

    /// Rows out of view that no change is held on any more come back: what
    /// they held is what the table has again.
    pub(crate) fn show_unheld(&mut self, held: &BTreeSet<usize>) {
        let back: Vec<usize> = self.added.off.iter().copied().filter(|r| !held.contains(r)).collect();
        if back.is_empty() {
            return;
        }
        for row in back {
            self.added.off.remove(&row);
            // A row of the table is one of the server's again.
            if !self.added.rows.contains_key(&row) {
                self.added.extra.remove(&row);
            }
            Arc::make_mut(&mut self.order).push(row);
        }
        self.added_last();
        self.revision += 1;
        self.refresh_find();
    }

    /// `cells` of a next page without the rows held out of view: each takes
    /// its place back, so its change stays on it.
    pub(super) fn claim_off(&mut self, cells: Vec<Option<Box<str>>>) -> Vec<Option<Box<str>>> {
        let width = self.columns.len();
        let keys = self.key_columns().to_vec();
        if self.added.off.is_empty() || width == 0 || keys.is_empty() {
            return cells;
        }
        let mut off: HashMap<RowKey, usize> = self.added.off.iter().map(|&r| (key_of(&self.cells, width, &keys, r), r)).collect();
        let mut rest = Vec::with_capacity(cells.len());
        for row in cells.chunks_exact(width) {
            let key: RowKey = keys.iter().map(|&k| row[k].clone()).collect();
            let Some(at) = off.remove(&key) else {
                rest.extend_from_slice(row);
                continue;
            };
            self.note_temporal_rows(row);
            if let Some(held) = Arc::make_mut(&mut self.cells).get_mut(at * width..(at + 1) * width) {
                held.clone_from_slice(row);
            }
            self.added.off.remove(&at);
            self.added.extra.remove(&at);
            Arc::make_mut(&mut self.order).push(at);
        }
        rest
    }
}
