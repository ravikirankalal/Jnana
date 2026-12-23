//! What edit mode holds of the rows on show: each open change's mark over its
//! cell, what the database had committed in the rows the transaction changed,
//! the cells committed since (ticked), and the values typed and not yet taken.
//!
//! Not here: the order statements run in and what is kept
//! (`crate::table_query`), typing into a cell (`editing`), putting a step's
//! rows into the grid (`saved`), drawing the marks (`delegate`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use jnana_ui::system::EditLook;

use super::*;

/// An open change over one cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CellMark {
    /// The value shown in place of the row's; `None` shows the row's (the
    /// server's, once the change has run).
    pub typed: Option<Option<String>>,
    pub look: EditLook,
}

/// Edit mode, while it is on. Cells are (data row, data column).
#[derive(Debug, Default)]
pub(super) struct GridEdits {
    /// The primary key's data columns.
    pub(super) keys: Vec<usize>,
    pub(super) marks: BTreeMap<(usize, usize), CellMark>,
    /// The rows the open transaction changed, as they were committed.
    pub(super) before: BTreeMap<usize, Vec<Option<Box<str>>>>,
    pub(super) committed: BTreeSet<(usize, usize)>,
    /// Typed since the last [`ResultsGrid::take_typed`].
    pub(super) typed: Vec<(usize, usize, Option<String>)>,
}

impl ResultsGrid {
    /// Turns edit mode on with the table's key columns, or off (the app's
    /// table tab, and the boards).
    pub fn set_edit_mode(&mut self, keys: Option<Vec<usize>>) {
        self.edit = keys.map(|keys| GridEdits { keys, ..GridEdits::default() });
        self.editor = None;
        self.revision += 1;
    }

    pub fn is_editing(&self) -> bool {
        self.edit.is_some()
    }

    pub(crate) fn key_columns(&self) -> &[usize] {
        self.edit.as_ref().map_or(&[], |e| &e.keys)
    }

    /// The values typed since the last call, for the journal.
    pub(crate) fn take_typed(&mut self) -> Vec<(usize, usize, Option<String>)> {
        self.edit.as_mut().map(|e| std::mem::take(&mut e.typed)).unwrap_or_default()
    }

    /// The marks as the journal has them now.
    pub(crate) fn set_marks(&mut self, marks: BTreeMap<(usize, usize), CellMark>) {
        if let Some(edit) = self.edit.as_mut() {
            edit.marks = marks;
            self.revision += 1;
        }
    }

    pub(crate) fn mark(&self, row: usize, col: usize) -> Option<&CellMark> {
        self.edit.as_ref()?.marks.get(&(row, col))
    }

    /// Data row `row`'s marks, by column.
    pub(super) fn row_marks(&self, row: usize) -> impl Iterator<Item = &CellMark> {
        self.edit.iter().flat_map(move |e| e.marks.range((row, 0)..(row + 1, 0)).map(|(_, m)| m))
    }

    /// Every marked cell, in row then column order.
    pub(crate) fn marked_cells(&self) -> impl Iterator<Item = ((usize, usize), &CellMark)> {
        self.edit.iter().flat_map(|e| e.marks.iter().map(|(at, m)| (*at, m)))
    }

    /// Whether a change is open over any cell.
    pub(crate) fn has_marks(&self) -> bool {
        self.edit.as_ref().is_some_and(|e| !e.marks.is_empty())
    }

    pub(crate) fn is_committed(&self, row: usize, col: usize) -> bool {
        self.edit.as_ref().is_some_and(|e| e.committed.contains(&(row, col)))
    }

    pub(super) fn has_committed(&self, row: usize) -> bool {
        self.edit.as_ref().is_some_and(|e| e.committed.range((row, 0)..(row + 1, 0)).next().is_some())
    }

    /// What the database has committed in a cell, as far as the grid knows.
    pub(crate) fn committed_value(&self, row: usize, col: usize) -> Option<String> {
        match self.edit.as_ref().and_then(|e| e.before.get(&row)) {
            Some(before) => before.get(col).and_then(|v| v.as_deref()).map(str::to_string),
            None => self.cell(row, col).map(str::to_string),
        }
    }

    /// The transaction committed: what the rows hold is committed, and
    /// `cells` take their tick.
    pub(crate) fn commit_cells(&mut self, cells: &[(usize, usize)]) {
        if let Some(edit) = self.edit.as_mut() {
            edit.before.clear();
            edit.committed.extend(cells.iter().copied());
            self.revision += 1;
        }
    }

    /// The transaction is gone: the rows it changed are as they were before.
    pub(crate) fn restore_rows(&mut self) {
        let Some(edit) = self.edit.as_mut() else { return };
        let before = std::mem::take(&mut edit.before);
        if before.is_empty() {
            return;
        }
        let n = self.columns.len();
        let cells = Arc::make_mut(&mut self.cells);
        for (row, values) in &before {
            for (cell, value) in cells.iter_mut().skip(row * n).take(n).zip(values) {
                *cell = value.clone();
            }
        }
        for row in before.keys() {
            self.saved.forget(*row);
        }
        self.revision += 1;
        self.refresh_find();
    }
}
