//! Typing into a cell in edit mode: opening the field, keeping or dropping
//! what was typed, NULL, and the rows an agent marked.
//!
//! Not here: what edit mode holds of the changes (`edits`), the order they
//! run in (`crate::table_query`), drawing the cells (`delegate`).

use jnana_ui::system::EditLook;

use super::*;

/// A cell being typed into: data row, data column.
pub(super) type EditCell = (usize, usize);

/// The cell being typed into, as the line under the rows tells it.
pub(crate) struct Typing {
    /// Why the column can't take what is typed.
    pub misfit: Option<String>,
    pub changed: bool,
    pub was: Option<String>,
    pub empty: bool,
    pub not_null: bool,
    /// In a new row, and whether a value was given for it.
    pub new: bool,
    pub given: bool,
}

pub(super) struct CellEditor {
    pub(super) cell: EditCell,
    /// The field's text as it was filled with the cell's value (NULL: empty;
    /// a single-line field drops newlines and tabs, so this is what it holds,
    /// not the value).
    opened: String,
    /// A keystroke or a paste changed the field.
    touched: bool,
    pub(super) input: Entity<InputState>,
    _subscription: Subscription,
}

/// What typing into a cell changed: `None` when the text is what the field
/// was filled with (a NULL opened and closed stays NULL, never `''`).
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

    /// The data row the user is at: typing into it, or the one selected.
    pub(crate) fn current_row(table: &TableState<Self>) -> Option<usize> {
        let grid = table.delegate();
        match &grid.editor {
            Some(editor) => Some(editor.cell.0),
            None => table.selected_cell().map(|(row, _)| row).or_else(|| table.selected_row()).and_then(|row| grid.data_row(row)),
        }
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
        if self.is_locked(r) || self.rule(c).generated {
            return;
        }
        let text = self.current_value(r, c);
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text.unwrap_or_default()));
        let opened = input.read(cx).value().to_string();
        let subscription = cx.subscribe_in(&input, window, |table, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                if let Some(editor) = table.delegate_mut().editor.as_mut() {
                    editor.touched = true;
                }
            }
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
        self.editor = Some(CellEditor { cell: (r, c), opened, touched: false, input, _subscription: subscription });
    }

    /// Keeps what was typed into the cell being edited. A cell nothing was
    /// typed or pasted into keeps its value, whatever its field holds.
    pub fn commit_edit(&mut self, cx: &App) {
        let Some(editor) = self.editor.take() else { return };
        if !editor.touched {
            return;
        }
        let text = editor.input.read(cx).value().to_string();
        if let Some(value) = typed_value(Some(&editor.opened), &text) {
            self.set_edit_value(editor.cell, Some(value));
        }
    }

    /// Drops what was typed into the cell being edited.
    pub fn cancel_edit(&mut self) {
        self.editor = None;
    }

    /// Opens the cell at table row and column for typing, selects it and
    /// brings it into view; false when it takes no typing.
    pub(crate) fn open_at(table: &mut TableState<Self>, row: usize, col: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) -> bool {
        table.delegate_mut().begin_edit(row, col, window, cx);
        if !table.delegate().is_typing() {
            return false;
        }
        table.set_selected_cell(row, col, cx);
        table.scroll_to_row(row, cx);
        table.scroll_to_col(col, cx);
        cx.notify();
        true
    }

    /// Opens the selected cell with `text` in place of its value: a character
    /// typed on a selected cell.
    pub(crate) fn type_over(table: &mut TableState<Self>, text: &str, window: &mut Window, cx: &mut Context<TableState<Self>>) -> bool {
        let Some((row, col)) = table.selected_cell() else { return false };
        if !Self::open_at(table, row, col, window, cx) {
            return false;
        }
        let Some(editor) = table.delegate_mut().editor.as_mut() else { return false };
        editor.touched = true;
        let text = SharedString::from(text.to_string());
        editor.input.update(cx, |input, cx| input.replace(text, window, cx));
        true
    }

    /// NULL for the cell typed into, else the selected one; the field closes.
    pub(crate) fn null_here(table: &mut TableState<Self>, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        let Some((row, col)) = table.delegate().editor_position().or_else(|| table.selected_cell()) else { return };
        if table.delegate().is_typing() {
            table.delegate_mut().cancel_edit();
            table.focus_handle(cx).focus(window, cx);
        }
        table.delegate_mut().set_cell_null(row, col);
        cx.notify();
    }

    /// "default" for a cell of a new row: the database fills it.
    pub(crate) fn default_here(table: &mut TableState<Self>, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        let Some((row, col)) = table.delegate().editor_position() else { return };
        table.delegate_mut().cancel_edit();
        table.focus_handle(cx).focus(window, cx);
        let grid = table.delegate_mut();
        if let (Some(row), Some(col)) = (grid.data_row(row), grid.data_col(col)) {
            grid.leave_default(row, col);
        }
        cx.notify();
    }

    /// The cell being typed into, for the line under the rows: what its
    /// column can't take of it, the value committed there, and whether it is
    /// empty.
    pub(crate) fn typing(&self, cx: &App) -> Option<Typing> {
        let editor = self.editor.as_ref()?;
        let (row, col) = editor.cell;
        let text = editor.input.read(cx).value().to_string();
        let checked = editor.touched || self.mark(row, col).is_some();
        let new = self.is_new(row);
        Some(Typing {
            misfit: checked.then(|| self.misfit(col, Some(&text))).flatten(),
            changed: (editor.touched && text != editor.opened) || self.mark(row, col).is_some(),
            was: self.committed_value(row, col),
            empty: text.is_empty(),
            new,
            given: new && self.is_given(row, col),
            not_null: self.rule(col).not_null,
        })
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
        // A new row's untouched cell takes the column's default, so NULL
        // said of it is a value.
        let said = self.is_new(row) && !self.is_given(row, col) && value.is_none();
        if self.is_locked(row) || self.rule(col).generated || (self.current_value(row, col) == value && !said) {
            return;
        }
        // NULL where the column takes none isn't offered for a row of the
        // table; a new row may hold it until it is sent.
        if value.is_none() && self.rule(col).not_null && !self.is_new(row) {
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
