//! What an edit that ran does to the rows on show, in place: the changed rows
//! take the server's values where they are, with what they held before kept
//! for a rollback. Also what is remembered of such rows: the ones that can't
//! be edited (not found under their key), the ones the query no longer covers,
//! and, for paging, not to show a row twice.
//!
//! Not here: sending a step and reading the rows back (`crate::table_query`,
//! `jnana_db`), the open changes' marks (`edits`).

use std::collections::{BTreeSet, HashSet};

use super::*;

/// What is known of the changed rows, by data row.
#[derive(Debug, Default)]
pub(super) struct SavedRows {
    /// Rows the query's filters no longer match (they stay until it runs).
    off_filter: BTreeSet<usize>,
    /// Rows that may be out of the query's sort order.
    off_sort: BTreeSet<usize>,
    /// Rows the read back didn't find under their key.
    missing: BTreeSet<usize>,
    /// Rows showing what was typed, not what the server holds.
    typed: BTreeSet<usize>,
    /// Rows that can't be edited: their key or values aren't known.
    locked: BTreeSet<usize>,
    /// Rows updated since the fetch: a next page overlaps the rows held by as
    /// many, so none is skipped.
    moved: usize,
    /// The key's data columns, to drop from a page rows already held.
    keys: Vec<usize>,
    /// The keys of the rows held, once a page came after an edit. Kept, as a
    /// page arrives in many batches and a grid can hold a million rows.
    held: Option<HashSet<RowKey>>,
}

type RowKey = Vec<Option<Box<str>>>;

/// One row an edit changed, as the plan and the read back say.
pub(crate) struct SavedRowValues {
    pub row: usize,
    /// The values set, by data column.
    pub typed: Vec<(usize, Option<String>)>,
    /// The row as the server has it now, in the grid's column order.
    pub server: Option<Vec<Option<Box<str>>>>,
    /// The read back worked, but this row wasn't under its key.
    pub missing: bool,
    pub off_filter: bool,
    pub off_sort: bool,
    /// Inserted under a key the server didn't say: it can't be changed again.
    pub unkeyed: bool,
}

impl ResultsGrid {
    /// Puts the rows an action changed into the grid. Nothing moves or
    /// scrolls.
    pub(crate) fn apply_saved(table: &mut TableState<Self>, saved: Vec<SavedRowValues>, keys: Vec<usize>, cx: &mut Context<TableState<Self>>) {
        let grid = table.delegate_mut();
        let n = grid.columns.len().max(1);
        let rows = grid.cells.len() / n;
        grid.saved.keys = keys;
        grid.saved.held = None;
        for row in saved {
            let r = row.row;
            if r >= rows {
                continue;
            }
            // What the server wrote back may be longer than what was there.
            for (c, value) in row.server.iter().flatten().enumerate() {
                grid.note_temporal(c, value.as_deref());
            }
            for (c, value) in &row.typed {
                grid.note_temporal(*c, value.as_deref());
            }
            if let Some(edit) = grid.edit.as_mut() {
                edit.before.entry(r).or_insert_with(|| grid.cells[r * n..(r + 1) * n].to_vec());
            }
            let cells = Arc::make_mut(&mut grid.cells);
            match row.server {
                Some(server) if server.len() == n => {
                    for (cell, value) in cells[r * n..(r + 1) * n].iter_mut().zip(server) {
                        *cell = value;
                    }
                    grid.saved.typed.remove(&r);
                }
                _ => {
                    grid.saved.typed.insert(r);
                    for (c, value) in &row.typed {
                        if let Some(cell) = cells.get_mut(r * n + c) {
                            *cell = value.as_deref().map(Box::from);
                        }
                    }
                }
            }
            grid.saved.moved += 1;
            grid.saved.note(r, row.missing, row.off_filter, row.off_sort);
            if row.unkeyed {
                grid.saved.locked.insert(r);
            }
        }
        grid.revision += 1;
        grid.refresh_find();
        cx.notify();
    }

    /// Data row `row`'s values as they are now, to put back should the
    /// statement about to change them be undone.
    pub(crate) fn row_values(&self, row: usize) -> Option<Vec<Option<Box<str>>>> {
        let n = self.columns.len();
        self.cells.get(row * n..(row + 1) * n).map(<[_]>::to_vec)
    }

    /// Puts `values` back into data row `row`: the statement that changed it
    /// was undone, so nothing is known against it any more.
    pub(crate) fn put_back_row(&mut self, row: usize, values: &[Option<Box<str>>]) {
        let n = self.columns.len();
        if values.len() != n {
            return;
        }
        let Some(cells) = Arc::make_mut(&mut self.cells).get_mut(row * n..(row + 1) * n) else { return };
        cells.clone_from_slice(values);
        self.saved.forget(row);
        self.revision += 1;
        self.refresh_find();
    }

    /// Whether data row `row` can't be edited.
    pub(super) fn is_locked(&self, row: usize) -> bool {
        self.saved.locked.contains(&row) || self.is_closed(row)
    }

    /// Whether an edit of data row `row` could not find it: its key isn't
    /// known to lead to it.
    pub(crate) fn is_lost(&self, row: usize) -> bool {
        self.saved.locked.contains(&row)
    }

    /// Data row `row` can't be found by its key again.
    pub(super) fn lock_row(&mut self, row: usize) {
        self.saved.locked.insert(row);
    }

    /// This grid took over the changed rows of one run before: `keys` tell
    /// its rows apart, and `moved` of them may be met again in a next page.
    pub(super) fn carried_rows(&mut self, keys: Vec<usize>, moved: usize) {
        self.saved.keys = keys;
        self.saved.held = None;
        self.saved.moved += moved;
    }

    /// Rows a delete took: they count as moved, for the next page.
    pub(crate) fn count_deleted(&mut self, rows: usize) {
        self.saved.moved += rows;
        self.saved.held = None;
    }

    /// Rows updated since the fetch (a next page overlaps by these).
    pub(crate) fn moved_rows(&self) -> usize {
        self.saved.moved
    }

    /// The changed rows that are not as the query would show them, as view
    /// rows: off the filter, maybe out of order, not found again, showing
    /// what was typed, and ones that can't be edited.
    pub(crate) fn saved_row_lists(&self) -> [Vec<usize>; 5] {
        let SavedRows { off_filter, off_sort, missing, typed, locked, .. } = &self.saved;
        [off_filter, off_sort, missing, typed, locked].map(|set| {
            let mut rows: Vec<usize> = set.iter().filter_map(|r| self.view_row(*r)).collect();
            rows.sort_unstable();
            rows
        })
    }

    /// What to say of changed rows that are not as the query would show them.
    pub(crate) fn saved_note(&self) -> Option<String> {
        let rows = |n: usize, one: &str, many: &str| if n == 1 { format!("1 changed row {one}") } else { format!("{n} changed rows {many}") };
        let mut parts = Vec::new();
        let SavedRows { off_filter, off_sort, missing, .. } = &self.saved;
        if !off_filter.is_empty() {
            parts.push(rows(off_filter.len(), "no longer matches the filter", "no longer match the filter"));
        }
        if !off_sort.is_empty() {
            parts.push(rows(off_sort.len(), "may be out of the sort order", "may be out of the sort order"));
        }
        if !missing.is_empty() {
            parts.push(rows(missing.len(), "wasn’t found again and shows what you typed", "weren’t found again and show what you typed"));
        }
        if self.rows_not_in_results() > 0 {
            parts.push(rows(self.rows_not_in_results(), "isn’t in these results", "aren’t in these results"));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// `cells` of a next page without the rows already held, told by their
    /// key (only after an edit moved rows about).
    pub(super) fn without_held(&mut self, cells: Vec<Option<Box<str>>>) -> Vec<Option<Box<str>>> {
        let n = self.columns.len();
        let SavedRows { moved, keys, held, .. } = &mut self.saved;
        if *moved == 0 || n == 0 || keys.is_empty() || keys.iter().any(|k| *k >= n) {
            return cells;
        }
        let key = |row: &[Option<Box<str>>]| keys.iter().map(|k| row[*k].clone()).collect::<RowKey>();
        let held = held.get_or_insert_with(|| self.cells.chunks_exact(n).map(key).collect());
        let mut kept = Vec::with_capacity(cells.len());
        for row in cells.chunks_exact(n) {
            if held.insert(key(row)) {
                kept.extend_from_slice(row);
            }
        }
        kept
    }
}

impl SavedRows {
    /// The last edit of a row says where it stands.
    fn note(&mut self, row: usize, missing: bool, off_filter: bool, off_sort: bool) {
        for (set, is) in [(&mut self.missing, missing), (&mut self.off_filter, off_filter), (&mut self.off_sort, off_sort)] {
            if is {
                set.insert(row);
            } else {
                set.remove(&row);
            }
        }
        // Under a key that no longer finds it, an edit would miss.
        if missing {
            self.locked.insert(row);
        }
    }

    /// The row is as it was before it was changed.
    pub(super) fn forget(&mut self, row: usize) {
        for set in [&mut self.off_filter, &mut self.off_sort, &mut self.missing, &mut self.typed, &mut self.locked] {
            set.remove(&row);
        }
        self.held = None;
    }
}
