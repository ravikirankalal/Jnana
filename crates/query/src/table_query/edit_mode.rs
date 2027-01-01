//! Edit mode of a table tab's grid: turning it on and off, opening a cell,
//! and leaving it (Done, your own SQL, closing the tab) while changes
//! are open, which always asks first.
//!
//! Not here: whether the table can be edited at all (`edit_check`), running
//! the changes and ending the transaction (`edit_driver`), the question's
//! dialog (`edit_leave`), and drawing the strip and toggle (`edit_view`,
//! `render`).

use super::edit_driver::After;
use super::edit_leave::{self, Choice, Question};
use super::*;
use crate::grid::{ColumnRule, Takes};

/// A cell whose value could not be shown takes no typing, and says so when
/// it is opened; true for one. `row` and `col` are the table's.
fn says_unshown(grid: &Entity<TableState<ResultsGrid>>, row: usize, col: usize, window: &mut Window, cx: &mut App) -> bool {
    let delegate = grid.read(cx).delegate();
    let unshown = delegate.data_col(col).is_some_and(|c| delegate.unshown_in(row, Some(c)) > 0);
    if unshown {
        let words = "This value couldn’t be shown, so it can’t be edited here. Change it with SQL.";
        window.push_notification(gpui_kit::component::notification::Notification::warning(words), cx);
    }
    unshown
}

/// What leaving would do, for the question's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Leaving {
    EditMode,
    Query,
    Tab,
    /// For another table of the tab's trail.
    Table,
}

impl Leaving {
    fn words(self) -> &'static str {
        match self {
            Leaving::EditMode => "leaving edit mode",
            Leaving::Query => "running your SQL",
            Leaving::Tab => "closing the tab",
            Leaving::Table => "leaving this table",
        }
    }
}

impl ResultsControls {
    /// Rows with an open change.
    pub(super) fn pending_changes(&self) -> usize {
        let counts = self.edits.journal.counts();
        counts.edits + counts.inserts + counts.deletes
    }

    /// Changes that are not committed: run in the open transaction, on their
    /// way, or kept.
    pub fn has_pending_changes(&self, _: &App) -> bool {
        !self.edits.journal.is_empty()
    }

    /// Changes run in the open transaction, not committed, and changes that
    /// haven't run (kept, queued or still typed).
    pub fn uncommitted_changes(&self) -> (usize, usize) {
        self.edits.journal.ran_and_not_run()
    }

    /// Calls `then` once no change is open: at once without any, else after
    /// the user's answer (Commit, Roll back or Forget them), once that has
    /// happened. Keep editing drops `then`.
    pub(crate) fn confirm_leave(
        &mut self,
        leaving: Leaving,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_cell(cx);
        if self.edits.journal.is_empty() {
            then(self, window, cx);
            return;
        }
        let counts = self.edits.journal.counts();
        let (ran, kept) = self.uncommitted_changes();
        let n = self.pending_changes();
        let changes = |n: usize| if n == 1 { "1 change".to_string() } else { format!("{} changes", jnana_db::fmt::count(n as u64)) };
        let question = if self.edits.journal.stop().is_none() {
            Question {
                title: format!("Commit {} before {}?", changes(n), leaving.words()),
                counts: Some((counts.edits, counts.inserts, counts.deletes)),
                offers: &[Choice::RollBack, Choice::Commit],
            }
        } else if ran > 0 {
            Question { title: format!("{} not committed. Roll back before {}?", changes(ran + kept), leaving.words()), counts: None, offers: &[Choice::RollBack] }
        } else {
            let have = if kept == 1 { "hasn’t" } else { "haven’t" };
            Question { title: format!("Forget {} that {have} run?", changes(kept)), counts: None, offers: &[Choice::Forget] }
        };
        let me = cx.entity().downgrade();
        let then: std::cell::Cell<Option<After>> = std::cell::Cell::new(Some(Box::new(then)));
        edit_leave::open(
            question,
            move |choice, window, cx| {
                let Some(then) = then.take() else { return };
                _ = me.update(cx, |this, cx| {
                    this.edits.after = Some((window.window_handle(), then));
                    match choice {
                        Choice::Commit => this.commit_edits(cx),
                        Choice::RollBack => this.roll_back_edits(cx),
                        Choice::Forget => this.forget_kept_edits(cx),
                    }
                });
            },
            window,
            cx,
        );
    }

    /// The Edit toggle (and ToggleEditMode): on when allowed; off asks first
    /// when changes are open.
    pub fn toggle_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing {
            self.done(window, cx);
        } else if self.edit_availability(cx) == EditAvailability::Enabled {
            self.editing = true;
            self.edits.agent.forget_ended_lines();
            self.edits.committed_said = None;
            self.start_editing(window, cx);
        }
        cx.notify();
    }

    /// Edit mode as the user turns it (the button, ⌘K, the View menu, its
    /// key): on, the keyboard goes into the grid; off, back where it was.
    pub fn user_toggle_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was = self.editing;
        let from = window.focused(cx);
        self.toggle_edit(window, cx);
        if !was && self.editing {
            self.came_from = from;
            let tab = self.tab.clone();
            // After the tab is free again, and after a menu gave the keys back.
            window.defer(cx, move |window, cx| {
                _ = tab.update(cx, |tab, cx| tab.focus_edit_grid(window, cx));
            });
        }
    }

    /// The keyboard goes back where it was, if it is still in the grid once
    /// any question has closed.
    fn give_keyboard_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(to), Some(grid)) = (self.came_from.take(), self.grid()) else { return };
        window.defer(cx, move |window, cx| {
            if grid.focus_handle(cx).contains_focused(window, cx) {
                to.focus(window, cx);
            }
        });
    }

    pub(super) fn start_editing(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(keys), Some(grid)) = (self.key_columns(cx), self.grid()) else {
            self.editing = false;
            return;
        };
        // Open changes belong to the rows they were made in.
        if grid.read(cx).delegate().is_editing() || self.edits.grid.as_ref().is_some_and(|g| *g != grid) {
            return;
        }
        let rules = self.column_rules(grid.read(cx).delegate());
        grid.update(cx, |t, cx| {
            ResultsGrid::relayout(t, cx, |g| {
                g.set_edit_mode(Some(keys));
                g.set_rules(rules);
            });
        });
    }

    /// What each of the grid's columns can take, as the edit check read the
    /// table.
    pub(super) fn column_rules(&self, grid: &ResultsGrid) -> Vec<ColumnRule> {
        let (Some(table), TableMeta::Ready { not_null, generated, .. }) = (&self.table, &self.meta) else { return Vec::new() };
        let has = |names: &[String], name: &str| names.iter().any(|n| n.eq_ignore_ascii_case(name));
        grid.columns()
            .iter()
            .map(|c| ColumnRule { takes: Takes::of(table.engine, &c.type_name), not_null: has(not_null, &c.name), generated: has(generated, &c.name) })
            .collect()
    }

    pub(super) fn stop_editing(&mut self, cx: &mut Context<Self>) {
        self.editing = false;
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| ResultsGrid::relayout(t, cx, |g| g.set_edit_mode(None)));
        }
        cx.notify();
    }

    /// Before your own SQL runs: edit mode ends, at once without open
    /// changes (true: run), else after the question (false: not now; `again`
    /// is called once they are ended).
    pub fn allow_user_run(&mut self, again: impl Fn(&mut Window, &mut App) + 'static, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.editing {
            return true;
        }
        self.close_cell(cx);
        if self.edits.journal.is_empty() {
            self.stop_editing(cx);
            return true;
        }
        self.confirm_leave(
            Leaving::Query,
            move |this, window, cx| {
                this.stop_editing(cx);
                window.defer(cx, move |window, cx| again(window, cx));
            },
            window,
            cx,
        );
        false
    }

    /// Done: leaves edit mode, asking first when changes are open.
    pub fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_leave(
            Leaving::EditMode,
            |this, window, cx| {
                this.stop_editing(cx);
                this.give_keyboard_back(window, cx);
            },
            window,
            cx,
        );
    }

    /// Turns edit mode on over the grid on show, as if the table query's
    /// rows were shown and `keys` were the table's primary key (headless
    /// tests have no server to ask).
    #[cfg(any(test, feature = "test-support"))]
    pub fn edit_for_test(&mut self, keys: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.meta = TableMeta::Ready { is_view: false, keys, bind_types: Vec::new(), not_null: Vec::new(), required: Vec::new(), generated: Vec::new() };
        if let Some(shown) = self.shown.as_mut() {
            shown.from_table = true;
        }
        self.toggle_edit(window, cx);
    }

    /// The table's NOT NULL columns, as the edit check would read them.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_not_null_for_test(&mut self, columns: Vec<String>, cx: &mut Context<Self>) {
        if let TableMeta::Ready { not_null, .. } = &mut self.meta {
            *not_null = columns;
        }
        // Edit mode is on: the grid takes the rule too.
        if let Some(grid) = self.grid() {
            let rules = self.column_rules(grid.read(cx).delegate());
            grid.update(cx, |t, cx| {
                t.delegate_mut().set_rules(rules);
                cx.notify();
            });
        }
    }

    /// The columns a new row needs a value for, as the edit check would read
    /// them.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_required_for_test(&mut self, columns: Vec<String>) {
        if let TableMeta::Ready { required, .. } = &mut self.meta {
            *required = columns;
        }
    }

    /// The user sets a shown cell (data column), as typing into it would.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_cell_for_test(&mut self, row: usize, col: usize, value: &str, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| {
                t.delegate_mut().set_cell_value(row, col, Some(value.to_string()));
                cx.notify();
            });
        }
    }

    /// The user starts typing into the cell at a shown row and data column.
    #[cfg(any(test, feature = "test-support"))]
    pub fn begin_typing_for_test(&mut self, row: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| {
                // Past the row numbers.
                let table_col = t.delegate().lead() + col;
                t.delegate_mut().begin_edit(row, table_col, window, cx);
                cx.notify();
            });
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn is_editing(&self) -> bool {
        self.editing
    }

    /// A double click in the grid: in edit mode, type into the cell.
    pub fn on_double_click(&mut self, row: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing {
            return;
        }
        let Some(grid) = self.grid() else { return };
        if says_unshown(&grid, row, col, window, cx) {
            return;
        }
        grid.update(cx, |t, cx| {
            let long = t.delegate_mut().begin_edit_with(row, col, false, window, cx);
            if long {
                // The panel reads the chosen cell.
                t.set_selected_cell(row, col, cx);
            } else if t.delegate().is_typing() {
                // A column half out of view comes in whole, so the open cell
                // and what is typed into it are inside the grid.
                ResultsGrid::show_column(t, col, cx);
            }
            cx.notify();
        });
    }

    /// The grid, while it is in edit mode and has the keyboard itself (not a
    /// cell's field).
    fn grid_with_keys(&self, window: &Window, cx: &App) -> Option<Entity<TableState<ResultsGrid>>> {
        let grid = self.grid().filter(|_| self.editing)?;
        grid.read(cx).focus_handle(cx).is_focused(window).then_some(grid)
    }

    /// ↵ or F2 on the selected cell. False when this is not edit mode, so the
    /// key means what it does elsewhere.
    pub(crate) fn edit_selected_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.editing {
            return false;
        }
        if let Some(grid) = self.grid_with_keys(window, cx)
            && let Some((row, col)) = grid.read(cx).selected_cell()
            && !says_unshown(&grid, row, col, window, cx)
        {
            grid.update(cx, |t, cx| {
                ResultsGrid::open_at(t, row, col, window, cx);
            });
        }
        true
    }

    /// A key typed on the selected cell: a character opens it with that in
    /// place of its value. True when the key was taken.
    pub(crate) fn type_over_cell(&mut self, key: &gpui_kit::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let held = key.modifiers;
        if held.control || held.alt || held.platform || held.function {
            return false;
        }
        let Some(text) = key.key_char.as_deref().filter(|t| !t.chars().any(char::is_control)) else { return false };
        let Some(grid) = self.grid_with_keys(window, cx) else { return false };
        if let Some((row, col)) = grid.read(cx).selected_cell()
            && says_unshown(&grid, row, col, window, cx)
        {
            return true;
        }
        grid.update(cx, |t, cx| ResultsGrid::type_over(t, text, window, cx))
    }

    /// ⌥↓ and ⌥↑ with the grid focused: the next or previous change. False
    /// when this is not edit mode's grid with the keyboard.
    pub(crate) fn step_change(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(grid) = self.grid_with_keys(window, cx) else { return false };
        grid.update(cx, |t, cx| ResultsGrid::step_change(t, forward, window, cx));
        true
    }

    /// ⌘⇧N: NULL for the cell typed into, else the selected one.
    pub(crate) fn set_null_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid) = self.grid().filter(|_| self.editing) else { return };
        grid.update(cx, |t, cx| ResultsGrid::null_here(t, window, cx));
    }

    /// Edit mode's "Set to NULL" for a cell; a NOT NULL column is left as it
    /// is (the menu item is off for it).
    pub fn set_null(&mut self, row: usize, col: usize, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid() {
            let refused = {
                let g = grid.read(cx).delegate();
                g.data_row(row).is_some() && g.data_col(col).and_then(|c| g.columns().get(c)).is_some_and(|c| self.is_not_null(&c.name))
            };
            if refused {
                return;
            }
            grid.update(cx, |t, cx| {
                t.delegate_mut().set_cell_null(row, col);
                cx.notify();
            });
        }
    }
}
