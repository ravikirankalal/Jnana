//! The table query run again with changes open (docs/PHASE32.md section 6):
//! it waits for the statement in flight, nothing more is sent while its rows
//! are on their way, and then each change follows its row, by primary key, to
//! the new result. The rows are read on the tab's connection, in the same
//! transaction, so what ran comes back as it is.
//!
//! Not here: finding the rows in the new grid (`crate::grid`), the run itself
//! (`crate::tab`), sending the steps (`edit_driver`).

use std::collections::BTreeMap;

use super::edit_rows::{Told, row_of, target_of};
use super::journal::{NewRow, Target};
use super::*;
use crate::grid::Held;

/// The run waiting for the statement in flight.
pub(super) type Again = (gpui_kit::AnyWindowHandle, Box<dyn FnOnce(&mut Window, &mut App)>);

impl ResultsControls {
    /// Whether the table query may run now. With a statement of an edit on its
    /// way it waits: false, and `again` is called once that has answered.
    pub(crate) fn may_read(&mut self, again: impl FnOnce(&mut Window, &mut App) + 'static, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // What is still being typed goes in first: the run replaces its field.
        self.close_cell(cx);
        if self.edits.journal.is_empty() || !self.edits.busy {
            return true;
        }
        self.edits.read_after = Some((window.window_handle(), Box::new(again)));
        cx.notify();
        false
    }

    /// Whether a run of the table query waits for an edit's statement.
    pub(crate) fn is_read_waiting(&self) -> bool {
        self.edits.read_after.is_some()
    }

    /// Starts the run that was waiting, now that nothing is in flight.
    pub(super) fn read_now(&mut self, cx: &mut Context<Self>) {
        if self.edits.busy {
            return;
        }
        let Some((window, again)) = self.edits.read_after.take() else { return };
        let me = cx.entity().downgrade();
        cx.defer(move |cx| {
            _ = window.update(cx, |_, window, cx| again(window, cx));
            // It didn't start after all: the changes go on.
            _ = me.update(cx, |this, cx| this.drive(cx));
        });
    }

    /// The run of the table query has ended, with rows or without: the
    /// changes follow theirs, and what was waiting is sent.
    pub(crate) fn read_done(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.edits.reading) {
            return;
        }
        self.want_keys(cx);
        // In flight now is only a Roll back: nothing will be left to carry.
        if !self.edits.busy {
            self.carry_changes(cx);
        }
        // The tab is in the middle of ending its run: sending reads it.
        let me = cx.entity().downgrade();
        cx.defer(move |cx| _ = me.update(cx, |this, cx| this.drive(cx)));
    }

    /// Moves the open changes from the grid they were made in to the one on
    /// show.
    fn carry_changes(&mut self, cx: &mut Context<Self>) {
        let (Some(old), Some(new)) = (self.edits.grid.clone(), self.grid()) else { return };
        if old == new || self.edits.journal.is_empty() || !self.editing {
            return;
        }
        let journal = &self.edits.journal;
        let (keys, held) = {
            let grid = old.read(cx).delegate();
            let mut held: BTreeMap<usize, Held> = BTreeMap::new();
            // New rows not committed, typed into or not.
            for id in grid.new_row_ids() {
                let Some(row) = grid.new_row_at(id).filter(|&r| grid.is_new(r)) else { continue };
                let kind = match journal.new_row(id) {
                    _ if journal.delete_ran(Target::New(id)) => Held::Unfindable,
                    NewRow::Inserted(Some(_)) => Held::InTable,
                    NewRow::Inserted(None) => Held::Unfindable,
                    NewRow::Unsent | NewRow::Running => Held::Draft,
                };
                held.insert(row, kind);
            }
            for target in journal.rows() {
                let Some(row) = row_of(grid, target) else { continue };
                let kind = if journal.delete_ran(target) || grid.is_lost(row) { Held::Unfindable } else { Held::InTable };
                held.entry(row).or_insert(kind);
            }
            (grid.key_columns().to_vec(), held)
        };
        let rules = self.column_rules(new.read(cx).delegate());
        let places = new.update(cx, |t, cx| {
            ResultsGrid::relayout(t, cx, |g| {
                g.set_edit_mode(Some(keys));
                g.set_rules(rules);
            });
            let places = t.delegate_mut().carry_from(old.read(cx).delegate(), &held);
            if places.is_none() {
                ResultsGrid::relayout(t, cx, |g| g.set_edit_mode(None));
            }
            cx.notify();
            places
        });
        let Some(places) = places else {
            self.edits.told = Some(Told::OtherColumns);
            cx.notify();
            return;
        };
        let targets: BTreeMap<Target, Target> = {
            let (from, to) = (old.read(cx).delegate(), new.read(cx).delegate());
            places.iter().map(|(&a, &b)| (target_of(from, a), target_of(to, b))).collect()
        };
        self.edits.journal.moved_rows(&targets);
        self.edits.move_snapshots(&places);
        self.edits.grid = Some(new);
        self.show_marks(cx);
        self.tab_changed(cx);
    }
}
