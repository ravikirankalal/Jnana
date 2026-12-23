//! Typing into a cell in edit mode: opening the field, keeping or dropping
//! what was typed, NULL, and the rows an agent marked.
//!
//! Not here: what edit mode holds of the changes (`edits`), the order they
//! run in (`crate::table_query`), drawing the cells (`delegate`).

use jnana_ui::system::EditLook;

use super::*;

/// A cell being typed into: data row, data column.
pub(super) type EditCell = (usize, usize);

pub(super) struct CellEditor {
    pub(super) cell: EditCell,
    /// What the cell held when typing started (`None`: NULL).
    initial: Option<String>,
    pub(super) input: Entity<InputState>,
    _subscription: Subscription,
}

/// What typing into a cell changed: `None` when the text is what the cell
/// started with (an untouched NULL stays as it was, never `''`).
pub(super) fn typed_value(initial: Option<&str>, text: &str) -> Option<String> {
    (text != initial.unwrap_or_default()).then(|| text.to_string())
}

impl ResultsGrid {
    /// Rows picked or a cell being typed into: the user is at this grid.
    pub(crate) fn has_input(&self) -> bool {
        self.editor.is_some() || self.has_picked_rows()
    }

    /// Whether a cell is being typed into now.
    pub(crate) fn is_typing(&self) -> bool {
        self.editor.is_some()
    }

    /// The rows the table draws.
    pub(super) fn table_rows(&self) -> usize {
        self.order.len()
    }

    /// Starts typing into the cell at a table row and column (a double click).
    pub fn begin_edit(&mut self, row: usize, table_col: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        self.commit_edit(cx);
        let Some(c) = self.data_col(table_col) else { return };
        if self.edit.is_none() {
            return;
        }
        let Some(&r) = self.order.get(row) else { return };
        if self.is_locked(r) {
            return;
        }
        let text = self.current_value(r, c);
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
        self.editor = Some(CellEditor { cell: (r, c), initial, input, _subscription: subscription });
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

    /// What a data cell shows: what is typed for it, else the row's value.
    pub(crate) fn current_value(&self, row: usize, col: usize) -> Option<String> {
        match self.mark(row, col).and_then(|m| m.typed.as_ref()) {
            Some(typed) => typed.clone(),
            None => self.cell(row, col).map(str::to_string),
        }
    }

    /// A value the user gave a cell: kept for the journal to take, and shown
    /// at once. A value the cell already shows changes nothing.
    pub(super) fn set_edit_value(&mut self, cell: EditCell, value: Option<String>) {
        let (row, col) = cell;
        if self.is_locked(row) || self.current_value(row, col) == value {
            return;
        }
        let Some(edit) = self.edit.as_mut() else { return };
        edit.committed.remove(&cell);
        edit.typed.push((row, col, value.clone()));
        edit.marks.insert(cell, CellMark { typed: Some(value), look: EditLook::OnItsWay });
        self.revision += 1;
    }

    /// Marks shown rows (view rows) for the user: an agent's highlight.
    pub fn set_marked(&mut self, rows: &[usize]) {
        self.marked = rows.iter().filter_map(|r| self.order.get(*r).copied()).collect();
        self.revision += 1;
    }

    /// Sets a shown row's cell (data column `c`), as typing into it would;
    /// `None` is NULL. Needs edit mode.
    pub fn set_cell_value(&mut self, row: usize, c: usize, value: Option<String>) -> bool {
        if self.edit.is_none() || c >= self.columns.len() {
            return false;
        }
        let Some(&r) = self.order.get(row) else { return false };
        if self.is_locked(r) {
            return false;
        }
        self.set_edit_value((r, c), value);
        true
    }

    /// Whether shown row `row` is one an agent marked.
    pub fn is_marked(&self, row: usize) -> bool {
        self.order.get(row).is_some_and(|r| self.marked.contains(r))
    }

    /// Sets the cell at a table row and column to NULL.
    pub fn set_cell_null(&mut self, row: usize, table_col: usize) {
        let Some(c) = self.data_col(table_col) else { return };
        if let Some(&r) = self.order.get(row) {
            self.set_edit_value((r, c), None);
        }
    }
}
