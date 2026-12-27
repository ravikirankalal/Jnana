//! The open cell: opening it, what is typed and offered, keeping or dropping
//! it, and Enter, Tab, Esc and the arrows while it is open, as in the grid.
//!
//! Not here: the keys on a closed cell (`keys`), what is offered (`offers`),
//! writing the value into the draft (`commit`).

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{App, AppContext as _, Context, Entity, Focusable as _, SharedString, Subscription, Window};
use jnana_db::alter::DraftLine;

use super::commit;
use super::grid::{self, At, Sheet, Takes};
use super::offers::{self, Choice};
use super::tab::EditSchemaTab;

/// The cell being typed into.
pub(super) struct Field {
    pub input: Entity<InputState>,
    /// Its text is the user's, not the cell's any more.
    typed: bool,
    listed: bool,
    pub lit: Option<usize>,
    /// What the cell held when it opened.
    had: String,
    _heard: Subscription,
}

/// Where the keyboard is and what it is doing there.
pub(super) struct Cursor {
    pub at: At,
    pub field: Option<Field>,
    /// Why something at a cell wasn't done.
    pub says: Option<(At, String)>,
    /// A new line that is added only once it has a name (a key: columns).
    pub pending: Option<DraftLine>,
}

impl Default for Cursor {
    fn default() -> Self {
        Self { at: grid::at(Sheet::Columns, 0, grid::NAME), field: None, says: None, pending: None }
    }
}

impl Cursor {
    pub(super) fn close(&mut self) {
        self.field = None;
    }
}

/// The cells of a line that are typed into, in the order Tab takes them.
fn tab_cells(sheet: Sheet) -> &'static [usize] {
    match sheet {
        Sheet::Table => &[grid::TABLE_NAME, grid::TABLE_COMMENT],
        Sheet::Columns => &[grid::NAME, grid::KIND, grid::DEFAULT, grid::TARGET, grid::COMMENT],
        Sheet::Keys => &[grid::OVER, grid::KEY_TARGET, grid::ON_DELETE, grid::KEY_NAME],
    }
}

impl EditSchemaTab {
    /// The text of the cell at `at`.
    pub(super) fn text_at(&self, at: At) -> String {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return String::new() };
        match grid::line(draft, offer, at) {
            Some(DraftLine::Table) if at.cell == grid::TABLE_NAME => draft.name().to_string(),
            Some(DraftLine::Table) => draft.comment().unwrap_or_default().to_string(),
            Some(DraftLine::Column(id)) => grid::column_text(draft, offer, id, at.cell),
            Some(DraftLine::Key(id)) => draft.key(id).map(|key| grid::key_text(draft, key, at.cell)).unwrap_or_default(),
            None => String::new(),
        }
    }

    /// Opens the selected cell, holding `typed` in place of its value.
    pub(super) fn open(&mut self, typed: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.cursor.at;
        if !self.editable() {
            return;
        }
        let listed = match (&self.draft, &self.reading.offer) {
            (Some(draft), Some(offer)) => match grid::takes(draft, offer, at) {
                Takes::Typed { listed } => listed,
                Takes::Toggle => return,
                Takes::Nothing(why) => {
                    self.cursor.says = why.map(|why| (at, why));
                    return cx.notify();
                }
            },
            _ => return,
        };
        // Why this cell's last text wasn't kept stays said over it.
        self.cursor.says.take_if(|(cell, _)| *cell != at);
        let had = self.text_at(at);
        let shown = if typed.is_none() { had.clone() } else { String::new() };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(shown));
        let heard = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => this.heard(cx),
            InputEvent::Blur => _ = this.keep(cx),
            _ => {}
        });
        self.cursor.field = Some(Field { input: input.clone(), typed: false, listed, lit: None, had, _heard: heard });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            match typed {
                // Typed in, so that the caret stands after it.
                Some(typed) => input.replace(SharedString::from(typed), window, cx),
                None => input.select_all(window, cx),
            }
        });
        cx.notify();
    }

    /// The text changed: the list follows it, its best match lit.
    fn heard(&mut self, cx: &mut Context<Self>) {
        let Some(field) = &mut self.cursor.field else { return };
        field.typed = true;
        field.listed = true;
        let typed = field.input.read(cx).value().trim().to_lowercase();
        let offered = self.offers(cx);
        let columns = self.cursor.at.sheet == Sheet::Keys && self.cursor.at.cell == grid::OVER;
        let part = if columns { offers::last_part(&typed).1.to_string() } else { typed };
        let best = match part.is_empty() || offered.is_empty() {
            true => None,
            false => offered.iter().position(|choice| choice.label.to_lowercase() == part).or(Some(0)),
        };
        if let Some(field) = &mut self.cursor.field {
            field.lit = best;
        }
        cx.notify();
    }

    /// What the open cell can be filled with, as far as it is typed.
    pub(super) fn offers(&self, cx: &App) -> Vec<Choice> {
        let (Some(draft), Some(offer), Some(field)) = (&self.draft, &self.reading.offer, self.cursor.field.as_ref().filter(|field| field.listed)) else {
            return Vec::new();
        };
        // A column's type and target are asked for only where the cell lists.
        if matches!(grid::takes(draft, offer, self.cursor.at), Takes::Typed { listed: false }) {
            return Vec::new();
        }
        let typed = if field.typed { field.input.read(cx).value().trim().to_lowercase() } else { String::new() };
        offers::choices(draft, offer, &self.reading.targets, self.cursor.at, &typed)
    }

    /// Fills the field with an entry; the list goes. `true`: that is all of
    /// it, to be kept. An entry that needs a length or digits keeps the field
    /// open with that part selected.
    fn take(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(label) = self.offers(cx).into_iter().nth(ix).map(|choice| choice.label) else { return false };
        let columns = self.cursor.at.sheet == Sheet::Keys && self.cursor.at.cell == grid::OVER;
        let Some(field) = &mut self.cursor.field else { return false };
        let label = if columns {
            let value = field.input.read(cx).value();
            let before = offers::last_part(&value).0.trim_end().to_string();
            if before.is_empty() { label } else { format!("{before} {label}") }
        } else {
            label
        };
        (field.typed, field.listed, field.lit) = (true, false, None);
        let to_type = offers::to_type(&label);
        field.input.clone().update(cx, |input, cx| {
            input.set_value(SharedString::from(label), window, cx);
            if let Some(part) = to_type.clone() {
                input.set_selected_range(part, cx);
            }
        });
        cx.notify();
        to_type.is_none()
    }

    /// A click on an entry takes and keeps it.
    pub(super) fn pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.take(ix, window, cx) {
            self.keep(cx);
            self.focus.focus(window, cx);
        }
    }

    fn lit(&self) -> Option<usize> {
        self.cursor.field.as_ref().filter(|field| field.listed).and_then(|field| field.lit)
    }

    /// Keeps what was typed; `false` where that can't be, which the cell then
    /// says. A new line left without what makes it one goes again.
    pub(super) fn keep(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(field) = self.cursor.field.take() else { return true };
        cx.notify();
        let value = field.input.read(cx).value().trim().to_string();
        let at = self.cursor.at;
        // Said again below if it still can't be kept.
        self.cursor.says.take_if(|(cell, _)| *cell == at);
        if !self.editable() {
            return true;
        }
        if self.cursor.pending.is_some() {
            // Adding it and filling it are one change, already in history.
            let (Some(draft), Some(offer)) = (&mut self.draft, &self.reading.offer) else { return true };
            let written = match value.is_empty() {
                true => Ok(()),
                false => commit::write(draft, offer, &self.reading.targets, at, &field.had, &value),
            };
            if let Err(why) = written {
                self.cursor.says = Some((at, why));
                return false;
            }
            if !self.forget_pending() {
                self.moved_on(cx);
            }
            return true;
        }
        if value == field.had {
            return true;
        }
        let (Some(draft), Some(offer)) = (&mut self.draft, &self.reading.offer) else { return true };
        let before = draft.clone();
        if let Err(why) = commit::write(draft, offer, &self.reading.targets, at, &field.had, &value) {
            self.cursor.says = Some((at, why));
            return false;
        }
        if *draft != before {
            self.history.push(before);
            self.moved_on(cx);
        }
        true
    }

    /// Esc: closes the list alone; without one, drops what was typed.
    pub(super) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choosing = !self.offers(cx).is_empty();
        if let Some(field) = self.cursor.field.as_mut().filter(|_| choosing) {
            (field.listed, field.lit) = (false, None);
        } else {
            self.cursor.field = None;
            self.forget_pending();
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    /// How many lines the selected sheet has.
    fn lines_of_sheet(&self) -> usize {
        match (&self.draft, &self.reading.offer) {
            (Some(draft), Some(offer)) => grid::count(draft, offer, self.cursor.at.sheet),
            _ => 0,
        }
    }

    /// The next line down (or up) of the sheet that can be typed into.
    pub(super) fn next_line(&self, down: bool) -> Option<usize> {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return None };
        let at = self.cursor.at;
        let count = grid::count(draft, offer, at.sheet);
        let mut lines: Box<dyn Iterator<Item = usize>> = if down { Box::new(at.row + 1..count) } else { Box::new((0..at.row).rev()) };
        lines.find(|row| match grid::line(draft, offer, grid::at(at.sheet, *row, 0)) {
            Some(DraftLine::Column(id)) => draft.column(id).is_some_and(|column| !column.dropped),
            Some(DraftLine::Key(id)) => draft.key(id).is_some_and(|key| !key.dropped),
            _ => true,
        })
    }

    /// Enter while typing: takes the lit entry, keeps, and opens the cell
    /// below, or a new column after the last.
    pub(super) fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(lit) = self.lit()
            && !self.take(lit, window, cx)
        {
            return;
        }
        self.step(true, true, window, cx);
    }

    fn step(&mut self, down: bool, adds: bool, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.lines_of_sheet();
        let kept = self.keep(cx);
        self.focus.focus(window, cx);
        // A new line that went again: the keyboard stays.
        if !kept || self.lines_of_sheet() < lines {
            return;
        }
        let sheet = self.cursor.at.sheet;
        if let Some(row) = self.next_line(down) {
            self.cursor.at.row = row;
            self.open(None, window, cx);
        } else if down && sheet == Sheet::Table {
            self.cursor.at = grid::at(Sheet::Columns, 0, grid::NAME);
        } else if adds && down && sheet == Sheet::Columns && self.add_column().is_some() {
            self.open(None, window, cx);
        }
    }

    /// An arrow while typing: moves in the list, else to the line beside.
    pub(super) fn arrow(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.offers(cx).len();
        let Some(field) = self.cursor.field.as_mut().filter(|_| count > 0) else { return self.step(down, false, window, cx) };
        field.lit = Some(match (field.lit, down) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(lit), true) => (lit + 1) % count,
            (Some(lit), false) => (lit + count - 1) % count,
        });
        cx.notify();
    }

    /// Tab while typing: the next cell that is typed into, on the next line
    /// after the last one; past the sheet's end the field closes.
    pub(super) fn aside(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(lit) = self.lit()
            && !self.take(lit, window, cx)
        {
            return;
        }
        let lines = self.lines_of_sheet();
        let kept = self.keep(cx);
        self.focus.focus(window, cx);
        if !kept || self.lines_of_sheet() < lines {
            return;
        }
        let at = self.cursor.at;
        let cells: Vec<usize> = tab_cells(at.sheet)
            .iter()
            .copied()
            .filter(|cell| {
                let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return false };
                matches!(grid::takes(draft, offer, grid::at(at.sheet, at.row, *cell)), Takes::Typed { .. })
            })
            .collect();
        let beside = match back {
            true => cells.iter().rev().copied().find(|cell| *cell < at.cell),
            false => cells.iter().copied().find(|cell| *cell > at.cell),
        };
        self.cursor.at = match (beside, self.next_line(!back)) {
            (Some(cell), _) => At { cell, ..at },
            (None, Some(row)) => {
                let order = tab_cells(at.sheet);
                At { row, cell: if back { order[order.len() - 1] } else { order[0] }, ..at }
            }
            // From the table's line on into its columns.
            (None, None) if at.sheet == Sheet::Table && !back => grid::at(Sheet::Columns, 0, grid::NAME),
            (None, None) => return,
        };
        self.open(None, window, cx);
    }

    /// The field has the keyboard while it is open.
    pub(super) fn field_focused(&self, window: &Window, cx: &App) -> bool {
        self.cursor.field.as_ref().is_some_and(|field| field.input.focus_handle(cx).is_focused(window))
    }
}
