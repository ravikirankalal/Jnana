//! Edit mode in the grid: the edit session's pending changes, typing into a
//! cell, new rows, NULL, rows marked for deletion, and the cells and rows an
//! agent set or marked.
//!
//! Not here: the edit plan, Review and Apply ([`crate::edit`],
//! `crate::table_query`), drawing the cells and the checkboxes (`delegate`).

use super::*;

/// A cell being typed into in edit mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EditCell {
    /// A fetched cell: data row, data column.
    Fetched(usize, usize),
    /// A new row's cell: new-row index, data column.
    New(usize, usize),
}

pub(super) struct CellEditor {
    pub(super) cell: EditCell,
    /// What the cell held when typing started (`None`: NULL or a default).
    initial: Option<String>,
    pub(super) input: Entity<InputState>,
    _subscription: Subscription,
}

/// What typing into a cell changed: `None` when the text is what the cell
/// started with (an untouched NULL or default stays as it was, never `''`).
pub(super) fn typed_value(initial: Option<&str>, text: &str) -> Option<String> {
    (text != initial.unwrap_or_default()).then(|| text.to_string())
}

impl ResultsGrid {
    /// Rows picked or a cell being typed into: the user is at this grid.
    pub(crate) fn has_input(&self) -> bool {
        self.editor.is_some() || self.has_picked_rows()
    }

    pub fn is_editing(&self) -> bool {
        self.edit.is_some()
    }

    pub fn edit_session(&self) -> Option<&EditSession> {
        self.edit.as_ref()
    }

    pub fn edit_session_mut(&mut self) -> Option<&mut EditSession> {
        self.edit.as_mut()
    }

    /// Starts (with a session) or ends edit mode. Lay the table out again
    /// with [`Self::relayout`]: the checkbox column comes and goes.
    pub fn set_edit_session(&mut self, session: Option<EditSession>) {
        self.edit = session;
        self.editor = None;
        // Applied or discarded: no pending change is the agent's any more.
        self.agent.clear();
    }

    /// The rows the table draws: the shown rows, then the new ones.
    pub(super) fn table_rows(&self) -> usize {
        self.order.len() + self.edit.as_ref().map_or(0, |e| e.new_rows())
    }

    /// The pending changes as statements' input, keys read from the fetched rows.
    pub fn edit_changes(&self) -> Vec<RowChange> {
        let Some(session) = &self.edit else { return Vec::new() };
        session.changes(|row| session.key_columns().iter().map(|c| self.cell(row, *c).map(str::to_string)).collect())
    }

    /// Adds a new row and starts typing into its first shown column.
    pub fn add_row(&mut self, window: &mut Window, cx: &mut Context<TableState<Self>>) -> Option<usize> {
        let ix = self.edit.as_mut()?.add_row();
        let row = self.order.len() + ix;
        let col = self.lead();
        self.begin_edit(row, col, window, cx);
        Some(row)
    }

    /// Starts typing into the cell at a table row and column (a double click).
    pub fn begin_edit(&mut self, row: usize, table_col: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        self.commit_edit(cx);
        let Some(c) = self.data_col(table_col) else { return };
        let Some(session) = &self.edit else { return };
        let (cell, text) = match self.order.get(row) {
            Some(&r) => {
                if session.is_deleted(r) || self.is_locked(r) {
                    return;
                }
                let text = match session.edited(r, c) {
                    Some(v) => v.clone(),
                    None => self.cell(r, c).map(str::to_string),
                };
                (EditCell::Fetched(r, c), text)
            }
            None => {
                let ix = row - self.order.len();
                if ix >= session.new_rows() {
                    return;
                }
                (EditCell::New(ix, c), session.new_value(ix, c).cloned().flatten())
            }
        };
        let initial = text.clone();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text.unwrap_or_default()));
        let subscription = cx.subscribe_in(&input, window, |table, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                table.delegate_mut().commit_edit(cx);
                table.focus_handle(cx).focus(window, cx);
                cx.notify();
            }
            InputEvent::Blur => {
                table.delegate_mut().commit_edit(cx);
                cx.notify();
            }
            _ => {}
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.editor = Some(CellEditor { cell, initial, input, _subscription: subscription });
    }

    /// Keeps what was typed into the cell being edited.
    pub fn commit_edit(&mut self, cx: &App) {
        let Some(editor) = self.editor.take() else { return };
        let text = editor.input.read(cx).value().to_string();
        if let Some(value) = typed_value(editor.initial.as_deref(), &text) {
            self.set_edit_value(editor.cell, Some(value));
        }
    }

    /// Drops what was typed into the cell being edited.
    pub fn cancel_edit(&mut self) {
        self.editor = None;
    }

    pub(super) fn set_edit_value(&mut self, cell: EditCell, value: Option<String>) {
        let original = match cell {
            EditCell::Fetched(r, _) if self.is_locked(r) => return,
            EditCell::Fetched(r, c) => self.cell(r, c).map(str::to_string),
            EditCell::New(..) => None,
        };
        let Some(session) = self.edit.as_mut() else { return };
        // Set here, it is the user's (an agent's goes through `agent`).
        match cell {
            EditCell::Fetched(r, c) => {
                self.agent.cells.remove(&(r, c));
            }
            EditCell::New(ix, c) => {
                if let Some(id) = session.new_id(ix) {
                    self.agent.typed_over.insert((id, c));
                }
            }
        }
        match cell {
            EditCell::Fetched(r, c) => session.set_cell(r, c, value, original.as_deref()),
            EditCell::New(ix, c) => session.set_new_value(ix, c, value, false),
        }
        self.revision += 1;
    }

    /// Marks shown rows (view rows) for the user: an agent's highlight.
    pub fn set_marked(&mut self, rows: &[usize]) {
        self.marked = rows.iter().filter_map(|r| self.order.get(*r).copied()).collect();
        self.revision += 1;
    }

    /// Sets a shown row's cell (data column `c`) as an edit, as typing
    /// into it would; `None` is NULL. Needs edit mode.
    pub fn set_cell_value(&mut self, row: usize, c: usize, value: Option<String>) -> bool {
        if self.edit.is_none() || c >= self.columns.len() {
            return false;
        }
        let Some(&r) = self.order.get(row) else { return false };
        if self.is_locked(r) {
            return false;
        }
        self.set_edit_value(EditCell::Fetched(r, c), value);
        true
    }

    /// Whether shown row `row` is one an agent marked.
    pub fn is_marked(&self, row: usize) -> bool {
        self.order.get(row).is_some_and(|r| self.marked.contains(r))
    }

    /// Sets the cell at a table row and column to NULL (or a new row's
    /// cell back to its default).
    pub fn set_cell_null(&mut self, row: usize, table_col: usize) {
        let Some(c) = self.data_col(table_col) else { return };
        match self.order.get(row) {
            Some(&r) => self.set_edit_value(EditCell::Fetched(r, c), None),
            None => {
                let ix = row - self.order.len();
                if let Some(session) = self.edit.as_mut() {
                    session.set_new_value(ix, c, None, true);
                    if let Some(id) = session.new_id(ix) {
                        self.agent.typed_over.insert((id, c));
                    }
                }
            }
        }
    }

    /// Marks every shown row for deletion, or none.
    pub(super) fn set_all_deleted(&mut self, deleted: bool) {
        let rows: Vec<usize> = self.order.iter().copied().filter(|r| !self.is_locked(*r)).collect();
        if let Some(session) = self.edit.as_mut() {
            for r in rows {
                // Ticked or cleared by the user: theirs, unless it stays as
                // it was.
                if session.is_deleted(r) != deleted {
                    self.agent.deletes.remove(&r);
                }
                session.set_deleted(r, deleted);
            }
        }
    }

    pub(super) fn all_deleted(&self) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|s| !self.order.is_empty() && self.order.iter().all(|r| s.is_deleted(*r) || self.is_locked(*r)))
    }
}
