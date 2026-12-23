//! What an applied Review does to the rows on show, in place: updated rows
//! take their saved values where they are, deleted rows leave, new rows stay
//! where they were added as ordinary rows. Also what is remembered of saved
//! rows: the ones that can't be edited (their key or values are unknown),
//! the ones the query no longer covers, and, for paging, not to show a row
//! twice.
//!
//! Not here: sending the plan and reading the saved rows back
//! (`crate::table_query`, `jnana_db`), pending changes (`editing`).

use std::collections::{BTreeSet, HashSet};

use super::*;

/// What is known of the saved rows, by data row.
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
    /// Rows updated or added since the fetch: a next page overlaps the rows
    /// held by as many, so none is skipped.
    moved: usize,
    /// The key's data columns, to drop from a page rows already held.
    keys: Vec<usize>,
    /// The keys of the rows held, once a page came after a save. Kept, as a
    /// page arrives in many batches and a grid can hold a million rows.
    held: Option<HashSet<RowKey>>,
}

type RowKey = Vec<Option<Box<str>>>;

/// One saved row, as the Review's changes and the read back say.
pub(crate) struct SavedRowValues {
    /// The data row updated; `None` for a new row.
    pub row: Option<usize>,
    /// The values set, by data column (for a new row, the ones typed).
    pub typed: Vec<(usize, Option<String>)>,
    /// The key, by key column, where the server gave or the user typed it.
    pub key: Option<Vec<Option<String>>>,
    /// The row as the server has it now, in the grid's column order.
    pub server: Option<Vec<Option<Box<str>>>>,
    /// The read back worked, but this row wasn't under its key.
    pub missing: bool,
    pub off_filter: bool,
    pub off_sort: bool,
}

impl ResultsGrid {
    /// Puts the applied changes into the rows: `saved` (new rows in the order
    /// added) and the data rows `deleted`. Call with the edit session still
    /// holding the new rows, and discard it after. Selection goes with its
    /// row; nothing scrolls.
    pub(crate) fn apply_saved(
        table: &mut TableState<Self>,
        saved: Vec<SavedRowValues>,
        deleted: &BTreeSet<usize>,
        keys: Vec<usize>,
        cx: &mut Context<TableState<Self>>,
    ) {
        let row_selection = table.selected_row();
        let cell_selection = table.selected_cell();
        let grid = table.delegate_mut();
        let n = grid.columns.len().max(1);
        let old_shown = grid.order.clone();
        let old_rows = grid.cells.len() / n;
        grid.saved.keys = keys;
        grid.saved.held = None;

        // Updated rows, where they are.
        let mut added = Vec::new();
        for row in saved {
            let Some(r) = row.row.filter(|r| *r < old_rows) else {
                if row.row.is_none() {
                    added.push(row);
                }
                continue;
            };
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
        }

        // Deleted rows leave; the rows after them move up.
        let mut at = vec![None; old_rows];
        let mut kept = 0;
        for (r, to) in at.iter_mut().enumerate() {
            if !deleted.contains(&r) {
                *to = Some(kept);
                kept += 1;
            }
        }
        if kept != old_rows {
            let cells = Arc::make_mut(&mut grid.cells);
            let mut r = 0;
            let mut i = 0;
            cells.retain(|_| {
                let keep = at[r].is_some();
                i += 1;
                if i == n {
                    i = 0;
                    r += 1;
                }
                keep
            });
        }
        let map = |set: &BTreeSet<usize>| set.iter().filter_map(|r| at.get(*r).copied().flatten()).collect::<BTreeSet<_>>();
        grid.picked = map(&grid.picked);
        grid.marked = map(&grid.marked);
        grid.saved.off_filter = map(&grid.saved.off_filter);
        grid.saved.off_sort = map(&grid.saved.off_sort);
        grid.saved.missing = map(&grid.saved.missing);
        grid.saved.locked = map(&grid.saved.locked);
        grid.anchor = grid.anchor.and_then(|r| at.get(r).copied().flatten());
        grid.agent.clear();
        grid.saved.typed = map(&grid.saved.typed);
        let mut order: Vec<usize> = old_shown.iter().filter_map(|r| at.get(*r).copied().flatten()).collect();
        let first_new = order.len();

        // New rows stay under the ones that were there.
        for row in added {
            let r = kept;
            kept += 1;
            let mut values: Vec<Option<Box<str>>> = vec![None; n];
            let known = match row.server {
                Some(server) if server.len() == n => {
                    values = server;
                    true
                }
                _ => {
                    for (c, value) in &row.typed {
                        if let Some(cell) = values.get_mut(*c) {
                            *cell = value.as_deref().map(Box::from);
                        }
                    }
                    if let Some(key) = &row.key {
                        for (c, value) in grid.saved.keys.iter().zip(key) {
                            if let Some(cell) = values.get_mut(*c) {
                                *cell = value.as_deref().map(Box::from);
                            }
                        }
                    }
                    false
                }
            };
            Arc::make_mut(&mut grid.cells).extend(values);
            order.push(r);
            grid.saved.moved += 1;
            grid.saved.note(r, row.missing, row.off_filter, row.off_sort);
            // Its other columns are not what the server holds.
            if !known {
                grid.saved.typed.insert(r);
            }
            if !known || row.key.is_none() {
                grid.saved.locked.insert(r);
            }
        }
        if grid.compact.is_none() && kept > 0 {
            grid.compact = Some(kept > COMPACT_OVER);
        }
        grid.order = Arc::new(order);
        grid.revision += 1;
        grid.refresh_find();

        // Where a selected view row is now.
        let old_len = old_shown.len();
        let now = |view: usize| match old_shown.get(view) {
            Some(r) => at.get(*r).copied().flatten().and_then(|r| grid.order.iter().position(|x| *x == r)),
            None => Some(first_new + (view - old_len)).filter(|v| *v < grid.order.len()),
        };
        let row_now = row_selection.map(&now);
        let cell_now = cell_selection.map(|(row, col)| now(row).map(|row| (row, col)));
        match (row_now, cell_now) {
            (_, Some(Some((row, col)))) => table.set_selected_cell(row, col, cx),
            (Some(Some(row)), _) => table.set_selected_row(row, cx),
            (Some(None), _) | (_, Some(None)) => table.clear_selection(cx),
            (None, None) => {}
        }
        cx.notify();
    }

    /// Whether data row `row` can't be edited or deleted.
    pub(super) fn is_locked(&self, row: usize) -> bool {
        self.saved.locked.contains(&row)
    }

    /// Rows updated or added since the fetch (a next page overlaps by these).
    pub(crate) fn moved_rows(&self) -> usize {
        self.saved.moved
    }

    /// The saved rows that are not as the query would show them, as view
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

    /// What to say of saved rows that are not as the query would show them.
    pub(crate) fn saved_note(&self) -> Option<String> {
        let rows = |n: usize, one: &str, many: &str| if n == 1 { format!("1 saved row {one}") } else { format!("{n} saved rows {many}") };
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
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// `cells` of a next page without the rows already held, told by their
    /// key (only after a save moved rows about).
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
    /// The last save of a row says where it stands.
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
}
