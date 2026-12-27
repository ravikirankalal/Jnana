//! The keys and the pointer on closed cells: moving over the three sheets,
//! going between changes, finding a column, and the page's shortcuts.
//!
//! Not here: keys while a cell is open (`typing`), what a change does
//! (`change`).

use gpui_kit::{Context, KeyDownEvent, Window};
use jnana_ui::system::DraftSheet;

use super::grid::{self, At, Sheet};
use super::tab::EditSchemaTab;

impl EditSchemaTab {
    pub(super) fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.field_focused(window, cx) {
            return;
        }
        let stroke = &event.keystroke;
        let secondary = stroke.modifiers.secondary(cx);
        if secondary && stroke.key == "f" {
            self.open_find(window, cx);
            return cx.stop_propagation();
        }
        // The find field's own typing.
        if !self.focus.is_focused(window) {
            return;
        }
        let at = self.cursor.at;
        let says = self.cursor.says.take();
        if secondary {
            match stroke.key.as_str() {
                "backspace" | "delete" => self.drop_line(cx),
                "z" if stroke.modifiers.shift => self.redo(cx),
                "z" => self.undo(cx),
                "enter" => self.press_apply(cx),
                _ => {
                    self.cursor.says = says;
                    return;
                }
            }
        } else if let Some(by) = DraftSheet::moves(event) {
            self.reorder(by, cx);
        } else if stroke.modifiers.alt {
            match stroke.key.as_str() {
                "up" => self.next_change(false, cx),
                "down" => self.next_change(true, cx),
                _ => return,
            }
        } else {
            let toggle = matches!(at.sheet, Sheet::Columns) && matches!(at.cell, grid::KEY | grid::NOT_NULL);
            match stroke.key.as_str() {
                "up" => self.move_line(false, cx),
                "down" => self.move_line(true, cx),
                "left" => self.cursor.at.cell = at.cell.saturating_sub(1),
                "right" => self.cursor.at.cell = (at.cell + 1).min(grid::width(at.sheet) - 1),
                "enter" | "space" if toggle => self.turn(cx),
                "enter" | "f2" => {
                    self.cursor.says = says;
                    self.open(None, window, cx);
                }
                "backspace" | "delete" | "tab" => return,
                "escape" if self.applying.guard_open => self.applying.guard_open = false,
                "escape" => return,
                _ => match &stroke.key_char {
                    Some(typed) if !stroke.modifiers.control && !toggle => self.open(Some(typed.clone()), window, cx),
                    _ => return,
                },
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Up and down, from one sheet into the next.
    fn move_line(&mut self, down: bool, cx: &mut Context<Self>) {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return };
        let at = self.cursor.at;
        let count = |sheet| grid::count(draft, offer, sheet);
        let columns = count(Sheet::Columns);
        let next = match (at.sheet, down) {
            (sheet, true) if at.row + 1 < count(sheet) => Some(At { row: at.row + 1, ..at }),
            (_, false) if at.row > 0 => Some(At { row: at.row - 1, ..at }),
            (Sheet::Table, true) if columns > 0 => {
                let cell = if at.cell == grid::TABLE_NAME { grid::NAME } else { grid::COMMENT };
                Some(grid::at(Sheet::Columns, 0, cell))
            }
            (Sheet::Columns, true) if count(Sheet::Keys) > 0 => Some(grid::at(Sheet::Keys, 0, at.cell.min(grid::width(Sheet::Keys) - 1))),
            (Sheet::Columns, false) => {
                let cell = if at.cell == grid::COMMENT { grid::TABLE_COMMENT } else { grid::TABLE_NAME };
                Some(grid::at(Sheet::Table, 0, cell))
            }
            (Sheet::Keys, false) if columns > 0 => Some(grid::at(Sheet::Columns, columns - 1, at.cell)),
            _ => None,
        };
        if let Some(next) = next {
            self.cursor.at = next;
            cx.notify();
        }
    }

    /// ⌥↓ and ⌥↑.
    fn next_change(&mut self, down: bool, cx: &mut Context<Self>) {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return };
        let places = grid::changed_places(draft, offer, |line| self.state(line));
        let here = (self.cursor.at.sheet, self.cursor.at.row);
        let next = match down {
            true => places.iter().find(|at| (at.sheet, at.row) > here).or(places.first()),
            false => places.iter().rev().find(|at| (at.sheet, at.row) < here).or(places.last()),
        };
        if let Some(next) = next {
            self.cursor.at = *next;
            cx.notify();
        }
    }

    /// A cell was pressed.
    pub(super) fn press(&mut self, to: At, times: usize, window: &mut Window, cx: &mut Context<Self>) {
        // A click in the open field is the field's own; it brings the list.
        if self.cursor.field.is_some() && self.cursor.at == to {
            self.show_list(cx);
            return;
        }
        self.keep(cx);
        self.cursor.at = to;
        // A line may have gone with what was kept.
        self.settle();
        self.cursor.says = None;
        self.focus.focus(window, cx);
        if self.cursor.at.sheet == Sheet::Columns && matches!(to.cell, grid::KEY | grid::NOT_NULL) {
            self.turn(cx);
        } else if times > 1 {
            // The second click: the field and what it offers.
            self.open(None, window, cx);
            self.show_list(cx);
        }
        cx.notify();
    }

    /// To the cell a change was made in.
    pub(super) fn go(&mut self, to: At, window: &mut Window, cx: &mut Context<Self>) {
        self.keep(cx);
        self.cursor.at = to;
        self.settle();
        self.show_runs = false;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep(cx);
        self.show_runs = false;
        self.find.update(cx, |find, cx| find.show(window, cx));
        cx.notify();
    }

    /// What is looked for, in lower case; `None` while nothing is.
    pub(super) fn query(&self, cx: &gpui_kit::App) -> Option<String> {
        let typed = self.search.read(cx).value().trim().to_lowercase();
        (!typed.is_empty() && self.find.read(cx).is_open(cx)).then_some(typed)
    }

    /// The columns whose name holds what is looked for.
    pub(super) fn matches(&self, cx: &gpui_kit::App) -> Option<Vec<usize>> {
        let query = self.query(cx)?;
        let draft = self.draft.as_ref()?;
        let rows = draft.columns().iter().enumerate();
        Some(rows.filter(|(_, column)| column.value.name.to_lowercase().contains(&query)).map(|(row, _)| row).collect())
    }

    /// Selects the column found, which brings it into view.
    pub(super) fn find_column(&mut self, cx: &mut Context<Self>) {
        if let Some(rows) = self.matches(cx)
            && !rows.is_empty()
        {
            self.keep(cx);
            self.cursor.at = grid::at(Sheet::Columns, rows[self.found % rows.len()], grid::NAME);
        }
        cx.notify();
    }
}
