//! The rows edit mode adds to the grid: empty ones after the fetched rows,
//! what was typed into each, the ones taken back out of view, and, once edit
//! mode ends, the deleted rows that leave it.
//!
//! A new row is an ordinary data row after the rows fetched when it was
//! added, so cells, marks and typing work as in any other.
//!
//! Not here: when a new row is sent (`crate::table_query`), the marks over it
//! (`edits`), drawing it (`delegate`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// The number the next new row takes, in any grid: the journal keeps the keys
/// of inserted rows by it across a query run again.
static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

#[derive(Debug, Default)]
pub(super) struct NewRows {
    /// By data row.
    pub(super) rows: BTreeMap<usize, NewRow>,
    /// Data rows the server's results don't count: added here, or kept for a
    /// change after a query run again (`carry`).
    pub(super) extra: BTreeSet<usize>,
    /// Rows held for a change that are not in the results, out of view.
    pub(super) off: BTreeSet<usize>,
    /// Such rows whose change is committed: out of view for good.
    left: BTreeSet<usize>,
    /// Fetched rows that left the view after their delete was committed.
    removed: usize,
}

#[derive(Debug)]
pub(super) struct NewRow {
    /// Its number in the journal, which a new key doesn't change.
    pub(super) id: usize,
    /// The columns a value was given for: what its insert writes.
    pub(super) given: BTreeSet<usize>,
    pub(super) committed: bool,
    /// Taken back: not shown.
    pub(super) dropped: bool,
}

impl NewRows {
    pub(super) fn len(&self) -> usize {
        self.extra.len()
    }

    /// Whether data row `row` is held out of view.
    pub(super) fn is_away(&self, row: usize) -> bool {
        self.off.contains(&row) || self.left.contains(&row)
    }

    /// Rows added that are not committed and still shown.
    pub(super) fn open(&self) -> usize {
        self.rows.iter().filter(|(row, r)| !r.committed && !r.dropped && !self.is_away(**row)).count()
    }

    /// The rows out of view are committed: none comes back.
    pub(super) fn leave_for_good(&mut self) {
        self.left.append(&mut self.off);
    }

    /// The transaction is gone: a row it had inserted is a new one again,
    /// which no result holds, so it shows. The rows to show.
    pub(super) fn show_new_again(&mut self) -> bool {
        let back: Vec<usize> = self.off.iter().copied().filter(|r| self.rows.get(r).is_some_and(|n| !n.committed)).collect();
        for row in &back {
            self.off.remove(row);
        }
        !back.is_empty()
    }
}

impl ResultsGrid {
    /// Adds an empty row after the rows on show; its number and data row.
    pub(crate) fn add_new_row(&mut self) -> (usize, usize) {
        let n = self.columns.len().max(1);
        let row = self.cells.len() / n;
        Arc::make_mut(&mut self.cells).extend(std::iter::repeat_with(|| None).take(n));
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        self.added.rows.insert(row, NewRow { id, given: BTreeSet::new(), committed: false, dropped: false });
        self.added.extra.insert(row);
        Arc::make_mut(&mut self.order).push(row);
        self.revision += 1;
        (id, row)
    }

    /// The number of the new row at data row `row`.
    pub(crate) fn new_row_id(&self, row: usize) -> Option<usize> {
        self.added.rows.get(&row).map(|r| r.id)
    }

    /// Where new row `id` is.
    pub(crate) fn new_row_at(&self, id: usize) -> Option<usize> {
        self.added.rows.iter().find(|(_, r)| r.id == id).map(|(row, _)| *row)
    }

    /// The numbers of the new rows shown.
    pub(crate) fn new_row_ids(&self) -> Vec<usize> {
        self.added.rows.values().filter(|r| !r.dropped).map(|r| r.id).collect()
    }

    /// Whether data row `row` is a new one that is not committed.
    pub(crate) fn is_new(&self, row: usize) -> bool {
        self.added.rows.get(&row).is_some_and(|r| !r.committed && !r.dropped)
    }

    /// Whether data row `row` was added and has since been committed.
    pub(crate) fn is_added(&self, row: usize) -> bool {
        self.added.rows.get(&row).is_some_and(|r| r.committed)
    }

    /// Whether a value was given for column `col` of new row `row`.
    pub(crate) fn is_given(&self, row: usize, col: usize) -> bool {
        self.added.rows.get(&row).is_some_and(|r| r.given.contains(&col))
    }

    /// Whether column `col` of new row `row` is left to the database, which
    /// has not filled it yet: "default", never NULL.
    pub(super) fn awaits_default(&self, row: usize, col: usize) -> bool {
        self.is_new(row) && !self.is_given(row, col) && self.row_mark(row).and_then(|m| m.insert) != Some(RowState::Ran)
    }

    /// What a cell with no value says.
    pub(super) fn no_value(&self, row: usize, col: usize) -> &'static str {
        if self.awaits_default(row, col) { "default" } else { "NULL" }
    }

    /// A value typed into a new row that is not inserted yet: it is the row's
    /// own, which its insert reads.
    pub(crate) fn set_new_value(&mut self, row: usize, col: usize, value: Option<String>) {
        let n = self.columns.len();
        let Some(new) = self.added.rows.get_mut(&row) else { return };
        if col >= n {
            return;
        }
        new.given.insert(col);
        self.note_temporal(col, value.as_deref());
        if let Some(cell) = Arc::make_mut(&mut self.cells).get_mut(row * n + col) {
            *cell = value.map(Box::from);
        }
        self.revision += 1;
        self.refresh_find();
    }

    /// Leaves column `col` of new row `row` to the database.
    pub(crate) fn leave_default(&mut self, row: usize, col: usize) {
        let n = self.columns.len();
        let Some(new) = self.added.rows.get_mut(&row) else { return };
        new.given.remove(&col);
        if let Some(cell) = Arc::make_mut(&mut self.cells).get_mut(row * n + col) {
            *cell = None;
        }
        self.revision += 1;
        self.refresh_find();
    }

    /// The columns given for new row `row`, with their values.
    pub(crate) fn given_values(&self, row: usize) -> Vec<(usize, Option<String>)> {
        let Some(new) = self.added.rows.get(&row) else { return Vec::new() };
        new.given.iter().map(|&c| (c, self.cell(row, c).map(str::to_string))).collect()
    }

    /// Takes the uncommitted new rows that `keep` doesn't want out of view.
    pub(crate) fn drop_new_rows(&mut self, keep: impl Fn(usize) -> bool) {
        let mut dropped = false;
        for row in self.added.rows.values_mut() {
            if !row.committed && !row.dropped && !keep(row.id) {
                row.dropped = true;
                dropped = true;
            }
        }
        if dropped {
            let gone = &self.added.rows;
            Arc::make_mut(&mut self.order).retain(|r| !gone.get(r).is_some_and(|n| n.dropped));
            self.picked.retain(|r| !gone.get(r).is_some_and(|n| n.dropped));
            self.revision += 1;
            self.refresh_find();
        }
    }

    /// [`Self::drop_new_rows`] in a grid on screen: a selection left past the
    /// last row goes to the last one.
    pub(crate) fn drop_new_shown(table: &mut TableState<Self>, keep: impl Fn(usize) -> bool, cx: &mut Context<TableState<Self>>) {
        table.delegate_mut().drop_new_rows(keep);
        let rows = table.delegate().table_rows();
        let past = |row: usize| row >= rows;
        let cell = table.selected_cell();
        if cell.is_some_and(|(r, _)| past(r)) || table.selected_row().is_some_and(past) {
            match (rows.checked_sub(1), cell) {
                (Some(last), Some((_, col))) => table.set_selected_cell(last, col, cx),
                (Some(last), None) => table.set_selected_row(last, cx),
                (None, _) => table.clear_selection(cx),
            }
        }
        cx.notify();
    }

    /// The rows added by `ids` are committed.
    pub(super) fn commit_new_rows(&mut self, ids: &[usize]) {
        for row in self.added.rows.values_mut() {
            if ids.contains(&row.id) {
                row.committed = true;
            }
        }
    }

    /// Takes committed deletes out of the view: edit mode ends.
    pub(super) fn remove_rows(&mut self, rows: &BTreeSet<usize>) {
        if rows.is_empty() {
            return;
        }
        self.added.removed += rows.iter().filter(|r| !self.added.extra.contains(r)).count();
        Arc::make_mut(&mut self.order).retain(|r| !rows.contains(r));
        self.revision += 1;
        self.refresh_find();
    }

    /// The rows a count says are here: the fetched ones not since deleted.
    pub(crate) fn listed_rows(&self) -> usize {
        self.fetched_rows().saturating_sub(self.added.removed)
    }

    /// New rows stay under the fetched ones, whatever sorted or arrived.
    pub(super) fn added_last(&mut self) {
        if self.added.rows.is_empty() {
            return;
        }
        let added = &self.added;
        let order = Arc::make_mut(&mut self.order);
        order.retain(|r| !added.rows.contains_key(r));
        order.extend(added.rows.iter().filter(|(row, n)| !n.dropped && !added.is_away(**row)).map(|(row, _)| *row));
    }
}
