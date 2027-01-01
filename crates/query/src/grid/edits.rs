//! What edit mode holds of the rows on show: each open change's mark over its
//! cell or row, what the database had committed in the rows the transaction
//! changed, the cells and deletes committed since, and the values typed and
//! not yet taken.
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
    /// Drawn as kept, and said differently: its COMMIT may have gone through.
    pub unknown: bool,
}

/// Where a row's delete or insert stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowState {
    /// Run in the open transaction, not committed.
    Ran,
    OnItsWay,
    /// Kept, in no transaction.
    NotRun,
    Refused,
    /// Kept, and its COMMIT may or may not have gone through.
    Unknown,
}

/// What is open over a whole row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RowMark {
    pub delete: Option<RowState>,
    pub insert: Option<RowState>,
    /// The other changes the delete's action holds, which its Undo takes too.
    pub delete_with: usize,
}

/// The changed columns out of view to the grid's sides, as its last frame
/// found them: how many, and where each side's button goes (a data row and
/// column). The line under the rows says it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Sides {
    pub left: usize,
    pub right: usize,
    pub to_left: Option<(usize, Option<usize>)>,
    pub to_right: Option<(usize, Option<usize>)>,
    /// The grid has no room for the whole words.
    pub narrow: bool,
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
    pub(super) row_marks: BTreeMap<usize, RowMark>,
    /// Rows whose delete is committed: they stay, struck, until edit mode
    /// ends.
    pub(super) gone: BTreeSet<usize>,
    /// Rows an agent has a change in, with its name: not committed yet, and
    /// committed since (both marked by the row number).
    pub(super) agents: BTreeMap<usize, SharedString>,
    pub(super) agents_committed: BTreeMap<usize, SharedString>,
    /// The cells an agent set, likewise.
    pub(super) agent_cells: BTreeMap<(usize, usize), SharedString>,
    pub(super) agent_cells_committed: BTreeMap<(usize, usize), SharedString>,
    /// What each column can take, by data column.
    pub(super) rules: Vec<ColumnRule>,
    /// New rows that can't be typed into (their key isn't known).
    pub(super) frozen: BTreeSet<usize>,
    /// Typed since the last [`ResultsGrid::take_typed`].
    pub(super) typed: Vec<(usize, usize, Option<String>)>,
    /// Changes of an open field so far: the user is here.
    pub(super) strokes: u64,
    pub(super) sides: Sides,
}

impl ResultsGrid {
    /// Turns edit mode on with the table's key columns, or off (the app's
    /// table tab, and the boards).
    pub fn set_edit_mode(&mut self, keys: Option<Vec<usize>>) {
        if keys.is_none()
            && let Some(edit) = self.edit.take()
        {
            // Committed deletes leave, and new rows nothing was made of.
            self.remove_rows(&edit.gone);
            self.drop_new_rows(|_| false);
            self.picked.clear();
            self.unticked = None;
        }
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

    pub(crate) fn sides(&self) -> Sides {
        self.edit.as_ref().map_or_else(Sides::default, |e| e.sides)
    }

    /// Nothing the grid draws follows from it: no new revision.
    pub(crate) fn set_sides(&mut self, sides: Sides) {
        if let Some(edit) = self.edit.as_mut() {
            edit.sides = sides;
        }
    }

    /// How often an open field has changed; it moves as the user types.
    pub(crate) fn strokes(&self) -> u64 {
        self.edit.as_ref().map_or(0, |e| e.strokes)
    }

    /// An open field changed.
    pub(super) fn typed_in_field(&mut self) {
        if let Some(edit) = self.edit.as_mut() {
            edit.strokes += 1;
        }
    }

    /// The marks as the journal has them now.
    pub(crate) fn set_marks(&mut self, marks: BTreeMap<(usize, usize), CellMark>) {
        if let Some(edit) = self.edit.as_mut() {
            edit.marks = marks;
            self.revision += 1;
        }
    }

    /// The rows' marks and the rows that take no typing, as the journal has
    /// them now.
    pub(crate) fn set_row_marks(&mut self, marks: BTreeMap<usize, RowMark>, frozen: BTreeSet<usize>) {
        if let Some(edit) = self.edit.as_mut() {
            self.picked.retain(|r| marks.get(r).is_none_or(|m| m.delete.is_none()));
            edit.row_marks = marks;
            edit.frozen = frozen;
            self.revision += 1;
        }
    }

    /// The rows agents' open changes are in, as the journal has them now.
    pub(crate) fn set_agent_rows(&mut self, rows: BTreeMap<usize, SharedString>, cells: BTreeMap<(usize, usize), SharedString>) {
        if let Some(edit) = self.edit.as_mut() {
            edit.agents = rows;
            edit.agent_cells = cells;
        }
    }

    /// The agent whose value cell `row`, `col` holds: its open change, or
    /// what it committed and nothing has changed since.
    pub(crate) fn agent_of_cell(&self, row: usize, col: usize) -> Option<&SharedString> {
        let edit = self.edit.as_ref()?;
        edit.agent_cells.get(&(row, col)).or_else(|| edit.agent_cells_committed.get(&(row, col)).filter(|_| !edit.marks.contains_key(&(row, col))))
    }

    /// The agent whose change data row `row` shows.
    pub(crate) fn agent_of(&self, row: usize) -> Option<&SharedString> {
        let edit = self.edit.as_ref()?;
        edit.agents.get(&row).or_else(|| edit.agents_committed.get(&row))
    }

    pub(crate) fn row_mark(&self, row: usize) -> Option<RowMark> {
        self.edit.as_ref()?.row_marks.get(&row).copied()
    }

    /// The rows still shown from a commit: how many changed (ticked) and how
    /// many were deleted (struck).
    pub(crate) fn committed_shown(&self) -> (usize, usize) {
        let Some(edit) = &self.edit else { return (0, 0) };
        let changed: BTreeSet<usize> = edit.committed.iter().map(|(row, _)| *row).filter(|row| !edit.gone.contains(row)).collect();
        (changed.len(), edit.gone.len())
    }

    /// Whether data row `row`'s delete is committed.
    pub(crate) fn is_gone(&self, row: usize) -> bool {
        self.edit.as_ref().is_some_and(|e| e.gone.contains(&row))
    }

    /// Rows with no checkbox, counted without going through the rows.
    pub(super) fn untickable(&self) -> usize {
        let here = |r: &usize| !self.added.is_away(*r);
        let marked = self.edit.as_ref().map_or(0, |e| {
            e.gone.iter().filter(|r| here(r)).count() + e.row_marks.iter().filter(|(r, m)| m.delete.is_some() && !e.gone.contains(*r) && here(r)).count()
        });
        marked + self.added.open()
    }

    /// Whether edit mode keeps typing out of data row `row`: it is deleted,
    /// or its key isn't known.
    pub(super) fn is_closed(&self, row: usize) -> bool {
        self.edit.as_ref().is_some_and(|e| e.gone.contains(&row) || e.frozen.contains(&row) || e.row_marks.get(&row).is_some_and(|m| m.delete.is_some()))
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
        self.committed_ref(row, col).map(str::to_string)
    }

    /// [`Self::committed_value`], not copied.
    pub(super) fn committed_ref(&self, row: usize, col: usize) -> Option<&str> {
        match self.edit.as_ref().and_then(|e| e.before.get(&row)) {
            Some(before) => before.get(col).and_then(|v| v.as_deref()),
            None => self.cell(row, col),
        }
    }

    /// The transaction committed: what the rows hold is committed, `cells`
    /// take their tick, the `deleted` rows are gone and the new rows `added`
    /// are in the table.
    pub(crate) fn commit_cells(&mut self, cells: &[(usize, usize)], deleted: &[usize], added: &[usize]) {
        self.commit_new_rows(added);
        self.added.leave_for_good();
        if let Some(edit) = self.edit.as_mut() {
            edit.before.clear();
            edit.committed.extend(cells.iter().copied());
            edit.gone.extend(deleted.iter().copied());
            for row in deleted {
                edit.row_marks.remove(row);
            }
            let inserted: BTreeSet<usize> = self.added.rows.iter().filter(|(_, n)| added.contains(&n.id)).map(|(&row, _)| row).collect();
            let written = |row: usize| deleted.contains(&row) || inserted.contains(&row) || cells.iter().any(|(r, _)| *r == row);
            let agents: Vec<(usize, SharedString)> = edit.agents.iter().filter(|(row, _)| written(**row)).map(|(&row, name)| (row, name.clone())).collect();
            edit.agents_committed.extend(agents);
            // The last to have set a committed cell is whose it is.
            for cell in cells {
                match edit.agent_cells.get(cell) {
                    Some(name) => edit.agent_cells_committed.insert(*cell, name.clone()),
                    None => edit.agent_cells_committed.remove(cell),
                };
            }
            self.revision += 1;
        }
    }

    /// The transaction is gone: the rows it changed are as they were before.
    pub(crate) fn restore_rows(&mut self) {
        if self.added.show_new_again() {
            self.added_last();
            self.revision += 1;
        }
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
