//! Undo of one change (docs/PHASE32.md section 4): which actions a gesture
//! takes back (a struck row's Undo, a cell's by key or menu, a row of the diff
//! table, an agent's own), and asking the journal for it. A change not run is
//! dropped; one that ran is rolled back to its savepoint and the later ones
//! run again.
//!
//! Not here: the order of that and what runs again (`journal`), sending the
//! rollback and putting the rows back (`edit_driver`), the buttons themselves
//! (`crate::grid`, `jnana_ui::system`).

use super::edit_rows::{Told, target_of};
use super::journal::{ActionId, ActionState, Change, Target};
use super::*;

/// What an undo takes back, for Activity: "delete of 2 rows".
pub(super) fn undo_words<'a>(changes: impl Iterator<Item = &'a Change>) -> String {
    let (mut cells, mut deletes, mut inserts) = (0_usize, 0_usize, 0_usize);
    for change in changes {
        match change {
            Change::Cell { .. } => cells += 1,
            Change::Delete { .. } => deletes += 1,
            Change::Insert { .. } => inserts += 1,
        }
    }
    let of = |n: usize, one: &str, many: &str| if n == 1 { format!("{one} 1 {many}") } else { format!("{one} {} {many}s", jnana_db::fmt::count(n as u64)) };
    let parts: Vec<String> = [(cells, "edit of", "cell"), (deletes, "delete of", "row"), (inserts, "insert of", "row")]
        .into_iter()
        .filter(|(n, ..)| *n > 0)
        .map(|(n, one, many)| of(n, one, many))
        .collect();
    parts.join(", ")
}

impl ResultsControls {
    /// Undo of the delete of data row `row` (its Undo button, or the key on a
    /// struck row). A delete of several rows is one change, undone whole.
    pub(super) fn undo_delete(&mut self, row: usize, cx: &mut Context<Self>) -> bool {
        let Some(grid) = self.grid() else { return false };
        let target = target_of(grid.read(cx).delegate(), row);
        let ids = self.edits.journal.deletes(target);
        self.take_back(ids, None, cx)
    }

    /// Undo of everything open over data row `row`: its delete, else its
    /// edits and, for a new row, the row itself.
    pub(super) fn undo_row(&mut self, row: usize, cx: &mut Context<Self>) -> bool {
        let Some(grid) = self.grid() else { return false };
        let target = target_of(grid.read(cx).delegate(), row);
        let mut ids = self.edits.journal.deletes(target);
        if ids.is_empty() {
            ids = self.edits.journal.touching(target, None);
        }
        self.take_back(ids, None, cx)
    }

    /// Undo of what is open over one cell: the delete of its row, else the
    /// cell's edits, else, in a new row, the row.
    pub(super) fn undo_cell(&mut self, row: usize, column: Option<usize>, cx: &mut Context<Self>) -> bool {
        let ids = self.cell_ids(row, column, cx);
        self.take_back(ids, None, cx)
    }

    /// The actions an Undo on a cell takes back.
    fn cell_ids(&self, row: usize, column: Option<usize>, cx: &App) -> Vec<ActionId> {
        let Some(grid) = self.grid() else { return Vec::new() };
        let target = target_of(grid.read(cx).delegate(), row);
        let mut ids = self.edits.journal.deletes(target);
        if let (true, Some(column)) = (ids.is_empty(), column) {
            ids = self.edits.journal.touching(target, Some(column));
        }
        if ids.is_empty() && matches!(target, Target::New(_)) {
            ids = self.edits.journal.touching(target, None);
        }
        ids
    }

    /// The data row and column at a shown row and table column.
    fn data_at(&self, row: usize, col: usize, cx: &App) -> Option<(usize, Option<usize>)> {
        let grid = self.grid().filter(|_| self.editing)?;
        let grid = grid.read(cx).delegate();
        Some((grid.data_row(row)?, grid.data_col(col)))
    }

    /// Whether the cell's menu offers Undo change.
    pub(crate) fn can_undo_at(&self, row: usize, col: usize, cx: &App) -> bool {
        self.data_at(row, col, cx).is_some_and(|(row, column)| !self.cell_ids(row, column, cx).is_empty())
    }

    /// The cell menu's Undo change (a shown row, a table column).
    pub(crate) fn undo_at(&mut self, row: usize, col: usize, cx: &mut Context<Self>) {
        if let Some((row, column)) = self.data_at(row, col, cx) {
            self.undo_cell(row, column, cx);
        }
    }

    /// ⌘Z (Ctrl elsewhere) on the selected cell of the grid. False when there
    /// is nothing to undo there, so the key goes on.
    pub(crate) fn undo_selected(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(grid) = self.grid().filter(|_| self.editing) else { return false };
        let (row, column) = {
            let table = grid.read(cx);
            let delegate = table.delegate();
            if delegate.is_typing() {
                return false;
            }
            let Some(row) = ResultsGrid::current_row(table) else { return false };
            (row, table.selected_cell().and_then(|(_, col)| delegate.data_col(col)))
        };
        self.undo_cell(row, column, cx)
    }

    /// Undo of action `id`. `by`: the agent undoing its own, `None` the user.
    /// False, doing nothing, for an unknown action and while a Commit is under
    /// way; for an agent also when someone else has changed what the action
    /// made, or the user has run changes of their own in the transaction.
    // TODO: no caller until the agents' `undo` lands (table_query::agent).
    #[allow(dead_code)]
    pub(crate) fn undo_action(&mut self, id: ActionId, by: Option<jnana_db::AgentNote>, cx: &mut Context<Self>) -> bool {
        let actions = self.edits.journal.actions();
        if !actions.iter().any(|a| a.id == id) {
            return false;
        }
        if by.is_some() {
            let run = actions.iter().any(|a| a.id == id && matches!(a.state, ActionState::Running | ActionState::Ran));
            let users = self.edits.journal.users_hand() || actions.iter().any(|a| a.by.is_none() && matches!(a.state, ActionState::Running | ActionState::Ran));
            if self.edits.journal.built_on_by_others(id) || (run && users) {
                return false;
            }
        }
        self.take_back(vec![id], by, cx)
    }

    /// Takes back the actions `ids`, for the user (`by`: `None`) or an agent.
    fn take_back(&mut self, ids: Vec<ActionId>, by: Option<jnana_db::AgentNote>, cx: &mut Context<Self>) -> bool {
        if ids.is_empty() {
            return false;
        }
        // What is being typed elsewhere is kept, and goes in first.
        self.close_cell(cx);
        let rows: Vec<usize> = self
            .edits
            .journal
            .actions()
            .iter()
            .filter(|a| ids.contains(&a.id))
            .flat_map(|a| &a.changes)
            .filter_map(|c| match c {
                Change::Insert { new_id } => Some(*new_id),
                _ => None,
            })
            .collect();
        if !self.edits.journal.undo(&ids) {
            let committing = self.edits.journal.is_committing();
            if committing {
                self.edits.told = Some(Told::Committing);
                cx.notify();
            }
            // The key was Undo's either way.
            return committing;
        }
        if by.is_none() && self.edits.txn.is_some() {
            self.edits.journal.note_users_hand();
        }
        self.edits.undo_by = by;
        self.edits.told = None;
        // New rows that were never inserted are gone at once.
        let dropped: Vec<usize> = rows.into_iter().filter(|&id| !self.edits.journal.has_insert(id)).collect();
        self.drop_rows(&dropped, cx);
        if !self.edits.journal.actions().iter().any(|a| a.state == ActionState::Failed) {
            self.edits.refused = None;
        }
        self.close_empty(cx);
        self.drive(cx);
        self.settled(cx);
        self.tab_changed(cx);
        true
    }

    /// Takes the new rows `ids` out of the grid.
    pub(super) fn drop_rows(&mut self, ids: &[usize], cx: &mut Context<Self>) {
        let Some(grid) = self.edits.grid.clone().filter(|_| !ids.is_empty()) else { return };
        grid.update(cx, |t, cx| {
            t.delegate_mut().drop_new_rows(|id| !ids.contains(&id));
            cx.notify();
        });
    }
}
