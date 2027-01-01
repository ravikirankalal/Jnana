//! Typing into a cell in edit mode: opening the field, keeping or dropping
//! what was typed, NULL, and the rows an agent marked.
//!
//! Not here: what edit mode holds of the changes (`edits`), the order they
//! run in (`crate::table_query`), drawing the cells (`delegate`).

use jnana_ui::system::EditLook;

use super::excerpt::excerpt;
use super::field::MOST_ROWS;
use super::*;

/// A cell being typed into: data row, data column.
pub(super) type EditCell = (usize, usize);

/// The cell being typed into, as the line under the rows tells it.
pub(crate) struct Typing {
    /// Why the column can't take what is typed.
    pub misfit: Option<String>,
    pub changed: bool,
    /// The committed value as a sentence quotes it; `None` is NULL.
    pub was: Option<String>,
    /// The cell already holds something else than that.
    pub moved: bool,
    pub empty: bool,
    pub not_null: bool,
    /// In a new row, and whether a value was given for it.
    pub new: bool,
    pub given: bool,
    /// The field holds several lines.
    pub lines: bool,
    /// ↵ is a new line there ([`ResultsGrid::enter_breaks`]).
    pub enter_breaks: bool,
    /// The field is the panel's.
    pub panel: bool,
    /// The agent that set the value the cell holds.
    pub agent: Option<SharedString>,
}

/// What the keys do while the panel is typed into, as its header and the
/// line under the rows say it: one truth, from `enter_breaks`.
pub(crate) fn panel_keys(enter_breaks: bool) -> (&'static str, &'static str) {
    match (enter_breaks, cfg!(target_os = "macos")) {
        (true, true) => ("↵ new line · ⌘↵ keep · Esc drop", "↵ line · ⌘↵ keep · Esc"),
        (true, false) => ("Enter new line · Ctrl+Enter keep · Esc drop", "Enter line · Ctrl+Enter keep · Esc"),
        (false, true) => ("↵ keep · Esc drop", "↵ keep · Esc"),
        (false, false) => ("Enter keep · Esc drop", "Enter keep · Esc"),
    }
}

pub(super) struct CellEditor {
    pub(super) cell: EditCell,
    /// The field is in the panel under the rows, not in the cell: a value of
    /// several lines or too long for it.
    pub(super) panel: bool,
    /// The field's text as it was filled with the cell's value (NULL: empty).
    opened: String,
    /// A keystroke or a paste changed the field.
    pub(super) touched: bool,
    pub(super) field: Field,
    pub(super) subscription: Subscription,
    /// What drawing needs of the field's text, taken once each time it
    /// changes: a frame never copies a long value.
    pub(super) read: Read,
    /// The most rows a field of several lines grows to.
    pub(super) rows: std::cell::Cell<usize>,
    /// Where its cell was last drawn.
    pub(super) at: std::rc::Rc<std::cell::Cell<Option<gpui_kit::Bounds<Pixels>>>>,
}

/// What is known of an open field's text.
#[derive(Default)]
pub(super) struct Read {
    pub(super) empty: bool,
    /// It differs from what the field was filled with.
    differs: bool,
    /// Why the column can't take it; unset again when new rules arrive.
    pub(super) misfit: std::cell::OnceCell<Option<String>>,
    /// The start of its first lines, as far as a field's width is measured.
    pub(super) measured: SharedString,
    /// Its lines, counted to a field's most rows.
    pub(super) lines: usize,
    /// Its characters, for the panel's header.
    pub(super) chars: usize,
}

/// Lines of a value measured for the field's width, and characters of each.
const MEASURED_LINES: usize = 20;
const MEASURED_CHARS: usize = 80;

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

    /// Whether the open cell's field has the keyboard.
    pub(crate) fn field_focused(&self, window: &Window, cx: &App) -> bool {
        self.editor.as_ref().is_some_and(|e| e.field.is_focused(window, cx))
    }

    /// Whether the selection has moved off the cell typed into. Its field
    /// keeps what it holds only on losing the keyboard, which a window that
    /// isn't active never says.
    pub(crate) fn left_open_cell(table: &TableState<Self>) -> bool {
        let grid = table.delegate();
        if grid.editor.is_none() {
            return false;
        }
        let open = grid.editor_position();
        match table.selected_cell() {
            Some(at) => open != Some(at),
            None => table.selected_row().is_some_and(|row| open.map(|(r, _)| r) != Some(row)),
        }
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
        self.begin_edit_with(row, table_col, false, window, cx);
    }

    /// [`Self::begin_edit`]. A value too long to open by itself is not opened
    /// unless `all`: the panel reads it and offers it. True for that.
    pub(crate) fn begin_edit_with(
        &mut self,
        row: usize,
        table_col: usize,
        all: bool,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> bool {
        self.commit_edit(cx);
        let Some(c) = self.data_col(table_col) else { return false };
        if self.edit.is_none() {
            return false;
        }
        let Some(&r) = self.order.get(row) else { return false };
        if self.is_locked(r) || self.rule(c).generated {
            return false;
        }
        // A marker typed over would be written as if it were the value.
        if crate::formats::unshown(&self.columns[c], self.current_ref(r, c)) {
            return false;
        }
        if !all && self.paneled && self.current_ref(r, c).is_some_and(super::whole::too_long) {
            self.keep_whole_open(window, cx);
            return true;
        }
        let text = self.current_value(r, c).unwrap_or_default();
        let panel = self.paneled && super::field::wants_panel(&text);
        let (field, subscription) = if panel { Self::new_panel_field(text, window, cx) } else { Self::new_field(text, window, cx) };
        if panel {
            self.keep_whole_open(window, cx);
            if let super::field::Field::Lines(area) = &field {
                self.wrap_as_read(area, window, cx);
            }
        }
        let opened = field.value(cx);
        self.left_behind = None;
        self.editor = Some(CellEditor {
            panel,
            cell: (r, c),
            opened,
            touched: false,
            field,
            subscription,
            read: Read::default(),
            rows: std::cell::Cell::new(MOST_ROWS),
            at: Default::default(),
        });
        self.read_field(cx);
        false
    }

    /// Reads the open field's text once, for what the frames after it say.
    pub(super) fn read_field(&mut self, cx: &App) {
        let Some(editor) = self.editor.as_ref() else { return };
        // The field's own text, not a copy of it: a long one, each key.
        let text = match &editor.field {
            super::field::Field::Line(input) => input.read(cx).text(),
            super::field::Field::Lines(area) => area.read(cx).text(),
        };
        // Only a cell is as wide as its value.
        let (mut measured, mut lines) = (String::new(), 1);
        if !editor.panel {
            let (mut in_line, mut taken) = (0, 1);
            for ch in text.chars() {
                if ch == '\n' || ch == '\r' {
                    lines += usize::from(ch == '\n');
                    taken += 1;
                    if taken > MEASURED_LINES {
                        break;
                    }
                    measured.push('\n');
                    in_line = 0;
                } else if in_line < MEASURED_CHARS {
                    measured.push(ch);
                    in_line += 1;
                }
            }
        }
        let read = Read {
            empty: text.len() == 0,
            differs: *text != *editor.opened.as_str(),
            // Judged when asked (see `typing`), where the column can refuse.
            misfit: Default::default(),
            measured: measured.into(),
            lines: lines.min(MEASURED_LINES),
            chars: text.len_chars(),
        };
        if let Some(editor) = self.editor.as_mut() {
            editor.read = read;
        }
    }

    /// Keeps what was typed into the cell being edited. A cell nothing was
    /// typed or pasted into keeps its value, whatever its field holds.
    pub fn commit_edit(&mut self, cx: &App) {
        let Some(editor) = self.editor.take() else { return };
        if !editor.touched {
            return;
        }
        let text = editor.field.value(cx);
        if let Some(value) = typed_value(Some(&editor.opened), &text) {
            self.set_edit_value(editor.cell, Some(value));
        }
    }

    /// Drops what was typed into the cell being edited.
    pub fn cancel_edit(&mut self) {
        self.editor = None;
    }

    /// Whether the open cell's field is the panel's.
    pub(crate) fn typing_in_panel(&self) -> bool {
        self.editor.as_ref().is_some_and(|e| e.panel)
    }

    /// The field typed into in the panel.
    pub(crate) fn panel_area(&self) -> Option<Entity<gpui_kit::component::input::TextareaState>> {
        match &self.editor.as_ref().filter(|e| e.panel)?.field {
            super::field::Field::Lines(area) => Some(area.clone()),
            super::field::Field::Line(_) => None,
        }
    }

    /// Whether ↵ in the open field is a new line: in the panel, for a value
    /// that can hold one (a number, a date, true/false or bytes can't).
    pub(crate) fn enter_breaks(&self) -> bool {
        self.editor.as_ref().is_some_and(|e| {
            e.panel && !matches!(self.columns[e.cell.1].kind, ValueKind::Number | ValueKind::Temporal | ValueKind::Bool | ValueKind::Binary)
        })
    }

    /// The line end ↵ types: the value's own.
    pub(super) fn line_break(&self) -> &'static str {
        match self.editor.as_ref().is_some_and(|e| e.opened.contains("\r\n")) {
            true => "\r\n",
            false => "\n",
        }
    }

    /// Keeps what was typed (⌘↵), the keyboard in the rows on that cell.
    pub(super) fn keep_on_cell(table: &mut TableState<Self>, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        let at = table.delegate().editor_position();
        table.delegate_mut().commit_edit(cx);
        if let Some((row, col)) = at {
            table.set_selected_cell(row, col, cx);
        }
        table.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// The characters of what is typed, counted when it changed.
    pub(crate) fn typed_chars(&self) -> Option<(usize, usize)> {
        self.editor.as_ref().map(|e| (e.read.chars, e.cell.1))
    }

    /// Opens the cell at table row and column for typing, selects it and
    /// brings it into view; false when it takes no typing.
    pub(crate) fn open_at(table: &mut TableState<Self>, row: usize, col: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) -> bool {
        // Too long to open by itself: chosen all the same, for the panel to
        // read, with the keyboard in the rows.
        let long = table.delegate_mut().begin_edit_with(row, col, false, window, cx);
        if !long && !table.delegate().is_typing() {
            return false;
        }
        table.set_selected_cell(row, col, cx);
        table.scroll_to_row(row, cx);
        Self::show_column(table, col, cx);
        if long {
            table.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
        true
    }

    /// Opens the selected cell with `text` in place of its value: a character
    /// typed on a selected cell.
    pub(crate) fn type_over(table: &mut TableState<Self>, text: &str, window: &mut Window, cx: &mut Context<TableState<Self>>) -> bool {
        // A cell scrolled away from takes it at its end instead.
        if let Some(taken) = Self::type_on(table, text, window, cx) {
            return taken;
        }
        let Some((row, col)) = table.selected_cell() else { return false };
        if !Self::open_at(table, row, col, window, cx) {
            return false;
        }
        // No field: too long to open, and the letter is no new value of it.
        let Some(editor) = table.delegate_mut().editor.as_mut() else { return true };
        // "Type to replace", of any value: one of several lines too, and a
        // long one that opened with nothing selected. Esc brings it back.
        editor.touched = true;
        let field = editor.field.clone();
        field.select_all(window, cx);
        field.replace(text.to_string(), window, cx);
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
        let checked = editor.touched || self.mark(row, col).is_some();
        let new = self.is_new(row);
        let was = self.committed_ref(row, col);
        Some(Typing {
            lines: editor.field.is_lines(),
            enter_breaks: self.enter_breaks(),
            panel: editor.panel,
            misfit: (checked && self.rule(col).takes != Takes::Any)
                .then(|| editor.read.misfit.get_or_init(|| self.misfit(col, Some(&editor.field.value(cx)))).clone())
                .flatten(),
            changed: (editor.touched && editor.read.differs) || self.mark(row, col).is_some(),
            moved: was != self.current_ref(row, col),
            was: was.map(|was| excerpt(jnana_db::stand_in_words(was))),
            empty: editor.read.empty,
            new,
            given: new && self.is_given(row, col),
            not_null: self.rule(col).not_null,
            agent: self.agent_of_cell(row, col).cloned(),
        })
    }

    /// What a data cell shows: what is typed for it, else the row's value.
    pub(crate) fn current_value(&self, row: usize, col: usize) -> Option<String> {
        self.current_ref(row, col).map(str::to_string)
    }

    /// [`Self::current_value`], not copied.
    pub(super) fn current_ref(&self, row: usize, col: usize) -> Option<&str> {
        match self.mark(row, col).and_then(|m| m.typed.as_ref()) {
            Some(typed) => typed.as_deref(),
            None => self.cell(row, col),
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
        edit.agents_committed.remove(&row);
        edit.typed.push((row, col, value.clone()));
        edit.marks.insert(cell, CellMark { typed: Some(value), look: EditLook::OnItsWay, unknown: false });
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
