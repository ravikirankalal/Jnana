//! Whole rows in edit mode: the typed values going into the journal, deleting
//! the rows ticked or selected, adding a row, and sending a new row's insert
//! when the row is left.
//!
//! Not here: running the journal's steps (`edit_driver`), the order rules
//! (`journal`), how the grid holds new and deleted rows (`crate::grid`).

use super::journal::{Change, NewRow, Target};
use super::*;

/// Something the user was told about a row, shown in the band.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Told {
    /// This new row lacks a value it needs, or holds one its column can't
    /// take.
    Missing(usize),
    /// Commit found a value its column can't take.
    Wrong,
    /// This many rows can't be deleted: their keys aren't known.
    Unkeyed(usize),
    /// An Undo that was not sent: the change is as it was.
    NotUndone,
    /// Undo was asked for after Commit was pressed.
    Committing,
    /// The query gave other columns: the changes can't be marked in its rows.
    OtherColumns,
}

/// How the journal names data row `row`.
pub(super) fn target_of(grid: &ResultsGrid, row: usize) -> Target {
    grid.new_row_id(row).map_or(Target::Fetched(row), Target::New)
}

/// Where the journal's row is in the grid.
pub(super) fn row_of(grid: &ResultsGrid, target: Target) -> Option<usize> {
    match target {
        Target::Fetched(row) => Some(row),
        Target::New(id) => grid.new_row_at(id),
    }
}

impl ResultsControls {
    /// Whether the server says a new row's key as it inserts it.
    pub(super) fn says_keys(&self) -> bool {
        self.table.as_ref().is_some_and(|t| t.engine == Engine::Postgres)
    }

    /// The values typed into the grid since last asked, each an action of its
    /// own (a new row's go into the row, which its insert reads).
    pub(super) fn journal_typed(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(grid) = self.grid() else { return false };
        let typed = grid.update(cx, |t, _| t.delegate_mut().take_typed());
        if typed.is_empty() {
            return false;
        }
        if self.edits.journal.is_empty() {
            self.edits.grid = Some(grid.clone());
        }
        let keyed = self.says_keys();
        for (row, column, value) in typed {
            let target = target_of(grid.read(cx).delegate(), row);
            if let Target::New(id) = target
                && matches!(self.edits.journal.new_row(id), NewRow::Unsent)
            {
                grid.update(cx, |t, cx| {
                    t.delegate_mut().set_new_value(row, column, value.clone());
                    cx.notify();
                });
                // Drops what was kept for this cell.
                self.edits.journal.push(vec![Change::Cell { row: target, column, value, was: None }], keyed);
                self.edits.journal.push_open(id);
                continue;
            }
            let delegate = grid.read(cx).delegate();
            // A row inserted in this transaction has nothing committed: what
            // it holds now is what a value is compared with.
            let was = match delegate.is_new(row) {
                true => delegate.cell(row, column).map(str::to_string),
                false => delegate.committed_value(row, column),
            };
            // A value its column can't take is never sent: a statement that
            // failed would roll back what already ran.
            if delegate.misfit(column, value.as_deref()).is_some() {
                self.edits.journal.push_wrong(target, column, value, was);
                continue;
            }
            self.edits.journal.push(vec![Change::Cell { row: target, column, value, was }], keyed);
        }
        true
    }

    /// Sends the insert of each new row the user has left, when it has what
    /// it needs.
    pub(super) fn release_left_rows(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.edits.journal.open_rows();
        if open.is_empty() {
            return false;
        }
        let Some(grid) = self.edits.grid.clone() else { return false };
        let (current, typing) = {
            let table = grid.read(cx);
            (ResultsGrid::current_row(table), table.delegate().is_typing())
        };
        let mut released = false;
        for id in open {
            let at = grid.read(cx).delegate().new_row_at(id);
            if at == current || (current.is_none() && typing) {
                continue;
            }
            if self.held_back(id, cx).is_some() {
                if self.edits.told != Some(Told::Missing(id)) {
                    self.edits.told = Some(Told::Missing(id));
                    cx.notify();
                }
                continue;
            }
            released |= self.edits.journal.release(id);
        }
        released
    }

    /// Why new row `id` is not sent yet, and whether the user may send it as
    /// it is (a column with no default may be filled by a trigger; a value
    /// its column can't take is refused whatever fills the others).
    pub(super) fn held_back(&self, id: usize, cx: &App) -> Option<(String, bool)> {
        let grid = self.edits.grid.as_ref()?.read(cx).delegate();
        let row = grid.new_row_at(id)?;
        let unfit = grid.given_values(row).into_iter().find_map(|(c, v)| grid.misfit(c, v.as_deref()));
        if let Some(unfit) = unfit {
            return Some((format!("The new row is not added yet: {unfit}."), false));
        }
        if self.edits.anyway.contains(&id) {
            return None;
        }
        self.missing_in(id, cx).map(|words| (words, true))
    }

    /// "Add it anyway": the row goes as it is.
    pub(super) fn add_anyway(&mut self, id: usize, cx: &mut Context<Self>) {
        self.edits.anyway.insert(id);
        self.edits.told = None;
        self.edits.journal.release(id);
        self.drive(cx);
        cx.notify();
    }

    /// Gives up the values their columns can't take.
    pub(super) fn drop_wrong(&mut self, cx: &mut Context<Self>) {
        self.edits.journal.drop_wrong();
        self.edits.told = None;
        self.drive(cx);
        self.settled(cx);
        self.tab_changed(cx);
    }

    /// The columns new row `id` has no value for and needs one.
    fn missing_in(&self, id: usize, cx: &App) -> Option<String> {
        let TableMeta::Ready { required, .. } = &self.meta else { return None };
        let grid = self.edits.grid.as_ref()?.read(cx).delegate();
        let row = grid.new_row_at(id)?;
        let lacking: Vec<&str> = required
            .iter()
            .filter(|name| grid.column_index(name).is_some_and(|c| !grid.is_given(row, c) || grid.cell(row, c).is_none()))
            .map(String::as_str)
            .collect();
        let has = if lacking.len() == 1 { "has no default and needs a value" } else { "have no default and need values" };
        (!lacking.is_empty()).then(|| format!("The new row is not added yet: {} {has}.", lacking.join(", ")))
    }

    /// Adds a new row holding `values`; its number. The journal has nothing of
    /// it until a value is typed or its insert is pushed.
    pub(super) fn add_row(&mut self, values: Vec<(usize, Option<String>)>, cx: &mut Context<Self>) -> Option<usize> {
        let grid = self.grid()?;
        if !grid.read(cx).delegate().is_editing() {
            return None;
        }
        if self.edits.journal.is_empty() {
            self.edits.grid = Some(grid.clone());
        }
        Some(grid.update(cx, |t, cx| {
            let grid = t.delegate_mut();
            let (id, row) = grid.add_new_row();
            for (column, value) in values {
                grid.set_new_value(row, column, value);
            }
            cx.notify();
            id
        }))
    }

    /// "Add row": a new row, typing into its first cell.
    pub fn add_row_and_type(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_cell(cx);
        let Some(id) = self.add_row(Vec::new(), cx) else { return };
        let Some(grid) = self.grid() else { return };
        grid.update(cx, |t, cx| {
            let Some(row) = t.delegate().new_row_at(id).and_then(|r| t.delegate().view_row(r)) else { return };
            // The first cell that takes typing.
            let lead = t.delegate().lead();
            for col in lead..lead + t.delegate().columns().len() {
                if ResultsGrid::open_at(t, row, col, window, cx) {
                    break;
                }
            }
        });
    }

    /// Deletes the ticked rows, or the row of the selected cell. Never while a
    /// cell is being typed into.
    pub fn delete_selected(&mut self, cx: &mut Context<Self>) {
        if !self.editing {
            return;
        }
        let Some(grid) = self.grid() else { return };
        let rows: Vec<Target> = {
            let table = grid.read(cx);
            let delegate = table.delegate();
            if delegate.is_typing() {
                return;
            }
            let mut rows = delegate.ticked();
            if rows.is_empty() {
                rows.extend(ResultsGrid::current_row(table));
            }
            rows.into_iter().map(|row| target_of(delegate, row)).collect()
        };
        self.delete_rows(&rows, cx);
    }

    /// Deletes `rows` as one action. A new row not yet inserted just goes.
    pub(super) fn delete_rows(&mut self, rows: &[Target], cx: &mut Context<Self>) {
        let Some(grid) = self.grid() else { return };
        if !grid.read(cx).delegate().is_editing() {
            return;
        }
        if self.edits.journal.is_empty() {
            self.edits.grid = Some(grid.clone());
        }
        let keyed = self.says_keys();
        let (mut changes, mut drafts, mut unkeyed) = (Vec::new(), Vec::new(), 0);
        for &target in rows {
            let delegate = grid.read(cx).delegate();
            let Some(row) = row_of(delegate, target) else { continue };
            if delegate.is_gone(row) {
                continue;
            }
            if self.delete_blocked(delegate, target) {
                unkeyed += 1;
                continue;
            }
            if let Target::New(id) = target
                && self.edits.journal.new_row(id) == NewRow::Unsent
            {
                drafts.push(id);
            }
            changes.push(Change::Delete { row: target });
        }
        self.edits.told = (unkeyed > 0).then_some(Told::Unkeyed(unkeyed));
        self.edits.journal.push(changes, keyed);
        grid.update(cx, |t, cx| {
            let delegate = t.delegate_mut();
            delegate.clear_picked();
            delegate.drop_new_rows(|id| !drafts.contains(&id));
            cx.notify();
        });
        self.drive(cx);
        self.settled(cx);
        self.tab_changed(cx);
    }

    /// Whether `target` can't be deleted: nothing is known to find it by.
    pub(super) fn delete_blocked(&self, grid: &ResultsGrid, target: Target) -> bool {
        match target {
            Target::New(id) => match self.edits.journal.new_row(id) {
                NewRow::Inserted(None) => true,
                NewRow::Running => !self.says_keys(),
                NewRow::Inserted(Some(_)) | NewRow::Unsent => false,
            },
            Target::Fetched(row) => grid.is_lost(row),
        }
    }

    /// Clears the ticks ("Clear selection").
    pub(super) fn clear_ticks(&mut self, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| {
                t.delegate_mut().clear_picked();
                cx.notify();
            });
        }
    }

    /// Drops the new rows the journal no longer holds.
    pub(super) fn drop_unjournaled_rows(&mut self, cx: &mut Context<Self>) {
        let Some(grid) = self.edits.grid.clone().or_else(|| self.grid()) else { return };
        let journal = &self.edits.journal;
        grid.update(cx, |t, cx| {
            t.delegate_mut().drop_new_rows(|id| journal.has_insert(id));
            cx.notify();
        });
    }
}
