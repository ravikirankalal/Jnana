//! The keys and the pointer on closed cells: moving over the three sheets,
//! going between changes, finding a column, and the page's shortcuts.
//!
//! Not here: keys while a cell is open (`typing`), what a change does
//! (`change`).

use gpui_kit::{Context, KeyDownEvent, Window};
use jnana_ui::system::DraftSheet;

use super::grid::{self, At, Sheet, Tab};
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
        if self.esc_cancels(event, cx) {
            return;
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
                // Held down it is one press: it never shows and sends.
                "enter" if event.is_held => {}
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
                "space" if toggle => self.turn(cx),
                "enter" if toggle => self.move_line(true, cx),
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

    /// Esc while a change runs (or waits for its session): the Cancel
    /// button. Held down it is one press.
    pub(super) fn esc_cancels(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if event.keystroke.key != "escape" || event.keystroke.modifiers.modified() || !self.is_applying() {
            return false;
        }
        cx.stop_propagation();
        if !event.is_held {
            self.stop(cx);
        }
        true
    }

    /// Up and down, from one sheet into the next.
    fn move_line(&mut self, down: bool, cx: &mut Context<Self>) {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return };
        let (at, front) = (self.cursor.at, Sheet::Keys(self.front));
        let count = |sheet| grid::count(draft, offer, sheet);
        let columns = count(Sheet::Columns);
        let next = match (at.sheet, down) {
            (sheet, true) if at.row + 1 < count(sheet) => Some(At { row: at.row + 1, ..at }),
            (_, false) if at.row > 0 => Some(At { row: at.row - 1, ..at }),
            (Sheet::Table, true) if columns > 0 => {
                let cell = if at.cell == grid::TABLE_NAME { grid::NAME } else { grid::COMMENT };
                Some(grid::at(Sheet::Columns, 0, cell))
            }
            (Sheet::Columns, true) if count(front) > 0 => Some(grid::at(front, 0, at.cell.min(grid::width(front) - 1))),
            (Sheet::Columns, false) => {
                let cell = if at.cell == grid::COMMENT { grid::TABLE_COMMENT } else { grid::TABLE_NAME };
                Some(grid::at(Sheet::Table, 0, cell))
            }
            (Sheet::Keys(_), false) if columns > 0 => Some(grid::at(Sheet::Columns, columns - 1, grid::NAME)),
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
        let again = self.cursor.at == to && self.focus.is_focused(window);
        self.keep(cx);
        self.cursor.at = to;
        if let Sheet::Keys(tab) = to.sheet {
            self.front = tab;
        }
        // A line may have gone with what was kept.
        self.settle();
        self.cursor.says = None;
        self.applying.guard_open = false;
        self.focus.focus(window, cx);
        // `times` is none for a press that only opens the line's menu. The
        // primary key isn't lost to a click that only meant the line.
        let boxed = self.cursor.at.sheet == Sheet::Columns && matches!(to.cell, grid::KEY | grid::NOT_NULL);
        if boxed {
            if times > 0 && (to.cell == grid::NOT_NULL || again) {
                self.turn(cx);
            }
        } else if times > 1 {
            // The second click: the field and what it offers.
            self.open(None, window, cx);
            self.show_list(cx);
        }
        cx.notify();
    }

    /// Another tab comes forward: its first line, where it has one.
    pub(super) fn show_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.keep(cx);
        self.front = tab;
        let has_lines = matches!((&self.draft, &self.reading.offer), (Some(draft), Some(offer)) if grid::count(draft, offer, Sheet::Keys(tab)) > 0);
        if matches!(self.cursor.at.sheet, Sheet::Keys(_)) || has_lines {
            self.cursor.at = grid::at(Sheet::Keys(tab), 0, grid::OVER);
        }
        self.settle();
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// To the cell a change was made in.
    pub(super) fn go(&mut self, to: At, window: &mut Window, cx: &mut Context<Self>) {
        // Its tab comes forward, and its line into view with the selection.
        self.press(to, 0, window, cx);
    }

    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep(cx);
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
