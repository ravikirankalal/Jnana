//! The first state of board `edit-schema`, which can be used: the columns are
//! edited with the keys of the grid, types and keys are chosen from a list,
//! and the SQL follows. Only what it takes to judge the editing by hand:
//! PostgreSQL, columns alone, a few types and tables to choose from.
//!
//! Not here: how it looks (`jnana_ui::system`), the other states (the parent),
//! and the page's real SQL and rules, which docs/PHASE35.md gives to the db
//! and schema crates.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Enter, Escape, IndentInline, Input, InputEvent, InputState, MoveDown, MoveUp, OutdentInline};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _,
};
use jnana_db::sql::quote_ident_standard as named;
use jnana_ui::system::{ApplyBar, ChangePlan, DiffKind, DraftCell, DraftRow, OpenCell, PickList, PlanStep, Tone};

use super::{ALL_OR_NOTHING, BEGIN, COMMIT, ORDERS, REST, Runs, Sheets, TYPING, column_sheet, default_cell, key_sheet, nothing, page, part, path, table_sheet};

const ID: &str = "es-live-page";
const TABLE: &str = "public.orders";

/// The cells of a column, as the sheet has them.
const NAME: usize = 1;
const KIND: usize = 2;
const NOT_NULL: usize = 3;
const DEFAULT: usize = 4;
const TARGET: usize = 5;
const COMMENT: usize = 6;
/// Those that are typed into, in the order Tab takes them.
const TYPED: [usize; 5] = [NAME, KIND, DEFAULT, TARGET, COMMENT];

/// A few of the server's types.
const TYPES: [(&str, &str); 17] = [
    ("text", "any length"),
    ("integer", "whole, to 2 billion"),
    ("bigint", "whole, larger"),
    ("smallint", "whole, to 32,767"),
    ("numeric", "exact; numeric(10,2) for money"),
    ("double precision", "approximate"),
    ("boolean", "true or false"),
    ("date", "a day"),
    ("time", "a time of day"),
    ("timestamptz", "a moment, with time zone"),
    ("timestamp", "date and time, no zone"),
    ("interval", "a length of time"),
    ("uuid", "a unique id"),
    ("jsonb", "JSON, searchable"),
    ("varchar", "text, any length"),
    ("varchar(n)", "text, n characters at most"),
    ("char(n)", "exactly n characters"),
];
/// Ends an entry that isn't whole until a number is typed for it.
const NUMBER: &str = "(n)";

/// Columns a key can point to, of the schema's other tables.
const TARGETS: [(&str, &str, &str); 7] = [
    ("customers.id", "bigint", "primary key"),
    ("couriers.id", "bigint", "primary key"),
    ("courier_contracts.id", "bigint", "primary key"),
    ("products.id", "bigint", "primary key"),
    ("courier_zones.code", "text", "unique"),
    ("customers.email", "text", "unique"),
    ("currencies.code", "char(3)", "primary key"),
];

/// What fits under a cell; typing finds the others.
const OFFERED: usize = 8;
const CHOOSING: &str = "↑ ↓ choose · ↵ take it · Esc close the list";

#[derive(Clone, Default)]
struct Col {
    /// By the cells' numbers; the two marks are empty.
    text: [String; 7],
    not_null: bool,
    /// Its place in the table as the server has it; `None` for a new one.
    was: Option<usize>,
    dropped: bool,
}

impl Col {
    /// Just added, and not named yet.
    fn is_nameless(&self) -> bool {
        self.was.is_none() && self.text[NAME].is_empty()
    }
}

/// The table as the server has it.
fn table() -> Vec<Col> {
    let col = |(was, (name, kind, not_null, default, target, comment)): (usize, super::Col)| Col {
        text: ["", name, kind, "", default, target, comment].map(String::from),
        not_null,
        was: Some(was),
        dropped: false,
    };
    ORDERS.into_iter().enumerate().map(col).collect()
}

/// The cell being typed into, and what is offered under it.
struct Field {
    input: Entity<InputState>,
    /// Its text is the user's, not the cell's any more.
    typed: bool,
    listed: bool,
    lit: Option<usize>,
    _heard: Subscription,
}

/// An entry of the list under a cell.
struct Offer {
    group: String,
    label: String,
    detail: String,
}

/// A cell: its line and its heading.
type At = (usize, usize);

pub(super) struct Live {
    cols: Vec<Col>,
    /// What the columns were before each change, and after each one taken
    /// back; the nearest at the end.
    before: Vec<Vec<Col>>,
    after: Vec<Vec<Col>>,
    at: At,
    field: Option<Field>,
    /// Why something at a cell wasn't done.
    says: Option<(At, String)>,
    focus: FocusHandle,
}

impl Live {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Self { cols: table(), before: Vec::new(), after: Vec::new(), at: (0, NAME), field: None, says: None, focus: cx.focus_handle() }
    }

    fn change(&mut self, cx: &mut Context<Self>, with: impl FnOnce(&mut Vec<Col>)) {
        self.before.push(self.cols.clone());
        self.after.clear();
        self.says = None;
        with(&mut self.cols);
        self.settle(cx);
    }

    /// The selection stays on a line that is there.
    fn settle(&mut self, cx: &mut Context<Self>) {
        self.at.0 = self.at.0.min(self.cols.len().saturating_sub(1));
        cx.notify();
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(before) = self.before.pop() {
            self.after.push(std::mem::replace(&mut self.cols, before));
            self.settle(cx);
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(after) = self.after.pop() {
            self.before.push(std::mem::replace(&mut self.cols, after));
            self.settle(cx);
        }
    }

    // --- typing -------------------------------------------------------------

    /// Opens the selected cell, holding `typed` in place of its value.
    fn open(&mut self, typed: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let (row, cell) = self.at;
        let Some(col) = self.cols.get(row).filter(|_| TYPED.contains(&cell)) else { return };
        if col.dropped {
            self.says = Some((self.at, format!("{} is to be dropped. ⌘Z or the button at its end takes that back.", col.text[NAME])));
            return cx.notify();
        }
        self.says = None;
        let shown = if typed.is_none() { col.text[cell].clone() } else { String::new() };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(shown));
        let heard = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => this.heard(cx),
            InputEvent::Blur => _ = this.keep(cx),
            _ => {}
        });
        let listed = cell == KIND || cell == TARGET;
        self.field = Some(Field { input: input.clone(), typed: false, listed, lit: None, _heard: heard });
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
        let cell = self.at.1;
        let Some(field) = &mut self.field else { return };
        field.typed = true;
        field.listed = cell == KIND || cell == TARGET;
        let typed = field.input.read(cx).value().trim().to_lowercase();
        let offers = self.offers(cx);
        let best = if typed.is_empty() { None } else { offers.iter().position(|offer| offer.label == typed).or((!offers.is_empty()).then_some(0)) };
        if let Some(field) = &mut self.field {
            field.lit = best;
        }
        cx.notify();
    }

    /// What the open cell can be filled with, as far as it is typed.
    fn offers(&self, cx: &App) -> Vec<Offer> {
        let (row, cell) = self.at;
        let (Some(field), Some(col)) = (self.field.as_ref().filter(|field| field.listed), self.cols.get(row)) else { return Vec::new() };
        let typed = if field.typed { field.input.read(cx).value().trim().to_lowercase() } else { String::new() };
        let offer = |group: &str, label: &str, detail: &str| Offer { group: group.into(), label: label.into(), detail: detail.into() };
        let mut offers: Vec<Offer> = Vec::new();
        if cell == KIND {
            for (at, other) in self.cols.iter().enumerate() {
                let kind = &other.text[KIND];
                if at != row && !other.dropped && !kind.is_empty() && offers.iter().all(|offer| offer.label != *kind) {
                    offers.push(offer("In this table", kind, &other.text[NAME]));
                }
            }
            let others: Vec<Offer> = TYPES.iter().filter(|(name, _)| offers.iter().all(|offer| offer.label != *name)).map(|(name, words)| offer("Types", name, words)).collect();
            offers.extend(others);
            offers.retain(|offer| offer.label.starts_with(&typed));
        } else {
            let (alike, others): (Vec<_>, Vec<_>) = TARGETS.iter().partition(|(_, kind, _)| *kind == col.text[KIND]);
            let group = format!("{}, like {}", col.text[KIND], col.text[NAME]);
            offers.extend(alike.into_iter().map(|(column, _, key)| offer(&group, column, key)));
            offers.extend(others.into_iter().map(|(column, kind, key)| offer("Another type", column, &format!("{kind}, {key}"))));
            offers.retain(|offer| offer.label.contains(&typed));
        }
        offers.truncate(OFFERED);
        offers
    }

    /// Fills the field with the lit entry, where there is one. `false` for one
    /// that isn't whole yet: the field stays, what is to be typed selected.
    fn take(&mut self, lit: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(label) = lit.and_then(|lit| self.offers(cx).into_iter().nth(lit)).map(|offer| offer.label) else { return true };
        let Some(field) = &mut self.field else { return true };
        (field.typed, field.listed, field.lit) = (true, false, None);
        let whole = !label.ends_with(NUMBER);
        let number = label.len().saturating_sub(2)..label.len().saturating_sub(1);
        field.input.clone().update(cx, |input, cx| {
            input.set_value(SharedString::from(label), window, cx);
            if !whole {
                input.set_selected_range(number, cx);
            }
        });
        cx.notify();
        whole
    }

    /// A click on an entry takes it and keeps it.
    fn pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.take(Some(ix), window, cx) {
            self.keep(cx);
            self.focus.focus(window, cx);
        }
    }

    fn lit(&self) -> Option<usize> {
        self.field.as_ref().filter(|field| field.listed).and_then(|field| field.lit)
    }

    /// Keeps what was typed; `false` where that can't be, which the cell then
    /// says. A new column left without a name goes again.
    fn keep(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(field) = self.field.take() else { return true };
        let value = field.input.read(cx).value().trim().to_string();
        cx.notify();
        let (row, cell) = self.at;
        let Some(col) = self.cols.get_mut(row) else { return true };
        let had = col.text[cell].clone();
        if cell == NAME && col.is_nameless() {
            if value.is_empty() {
                self.forget_nameless(cx);
            } else {
                // Adding it and naming it are one change.
                col.text[NAME] = value;
            }
            return true;
        }
        let wrong = match cell {
            _ if had == value => return true,
            NAME if value.is_empty() => Some(format!("A column needs a name, so it is {had} again.")),
            KIND if value.is_empty() => Some(format!("A column needs a type, so it is {had} again.")),
            KIND if value.ends_with(NUMBER) => Some(format!("{value} needs a number for n, so it is {had} again.")),
            TARGET if !value.is_empty() && TARGETS.iter().all(|(column, ..)| *column != value) => {
                Some(format!("No key can point to “{value}”: it isn’t a table’s primary key or a unique column."))
            }
            _ => None,
        };
        if let Some(wrong) = wrong {
            self.says = Some((self.at, wrong));
            return false;
        }
        self.change(cx, |cols| cols[row].text[cell] = value);
        true
    }

    /// Takes away a column that never got a name, as if it was never added.
    fn forget_nameless(&mut self, cx: &mut Context<Self>) {
        if self.cols.last().is_some_and(Col::is_nameless) {
            self.cols.pop();
            self.before.pop();
            self.settle(cx);
        }
    }

    /// Esc: closes the list alone; without one, drops what was typed.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choosing = !self.offers(cx).is_empty();
        if let Some(field) = self.field.as_mut().filter(|_| choosing) {
            (field.listed, field.lit) = (false, None);
        } else {
            self.field = None;
            self.forget_nameless(cx);
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    // --- moving -------------------------------------------------------------

    /// The next line down (or up) that can be typed into.
    fn next_line(&self, down: bool) -> Option<usize> {
        let mut lines: Box<dyn Iterator<Item = usize>> = if down { Box::new(self.at.0 + 1..self.cols.len()) } else { Box::new((0..self.at.0).rev()) };
        lines.find(|row| !self.cols[*row].dropped)
    }

    /// Enter while typing: takes the lit entry, keeps it, and opens the cell
    /// below, as in the grid, or a new column after the last.
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.take(self.lit(), window, cx) {
            self.step(true, true, window, cx);
        }
    }

    fn step(&mut self, down: bool, adds: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.cols.len();
        let kept = self.keep(cx);
        self.focus.focus(window, cx);
        if !kept || self.cols.len() < count {
            return;
        }
        if let Some(row) = self.next_line(down) {
            self.at.0 = row;
            self.open(None, window, cx);
        } else if adds {
            self.add(window, cx);
        }
    }

    /// An arrow while typing: moves in the list, else to the line beside.
    fn arrow(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.offers(cx).len();
        let Some(field) = self.field.as_mut().filter(|_| count > 0) else { return self.step(down, false, window, cx) };
        field.lit = Some(match (field.lit, down) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(lit), true) => (lit + 1) % count,
            (Some(lit), false) => (lit + count - 1) % count,
        });
        cx.notify();
    }

    /// Tab while typing: the next cell that is typed into, on the next line
    /// after the last one; past the sheet's end the field closes, as in the
    /// grid.
    fn aside(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.take(self.lit(), window, cx) {
            return;
        }
        let count = self.cols.len();
        let kept = self.keep(cx);
        self.focus.focus(window, cx);
        if !kept || self.cols.len() < count {
            return;
        }
        let here = TYPED.iter().position(|cell| *cell == self.at.1).unwrap_or(0);
        let beside = if back { here.checked_sub(1) } else { Some(here + 1).filter(|at| *at < TYPED.len()) };
        self.at = match (beside, self.next_line(!back)) {
            (Some(cell), _) => (self.at.0, TYPED[cell]),
            (None, Some(row)) => (row, TYPED[if back { TYPED.len() - 1 } else { 0 }]),
            (None, None) => return,
        };
        self.open(None, window, cx);
    }

    fn press(&mut self, row: usize, cell: usize, times: usize, window: &mut Window, cx: &mut Context<Self>) {
        // A click in the open field is the field's own.
        if self.field.is_some() && self.at == (row, cell) {
            return;
        }
        self.keep(cx);
        // A line may have gone with what was kept.
        if row >= self.cols.len() {
            return;
        }
        self.at = (row, cell);
        self.focus.focus(window, cx);
        if cell == NOT_NULL {
            self.turn(cx);
        } else if times > 1 {
            self.open(None, window, cx);
        }
        cx.notify();
    }

    /// To the cell a change was made in.
    fn go(&mut self, at: At, window: &mut Window, cx: &mut Context<Self>) {
        self.keep(cx);
        self.at = at;
        self.focus.focus(window, cx);
        self.settle(cx);
    }

    // --- changing -----------------------------------------------------------

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.keep(cx) {
            return;
        }
        self.change(cx, |cols| cols.push(Col { text: ["", "", "text", "", "", "", ""].map(String::from), ..Col::default() }));
        self.at = (self.cols.len() - 1, NAME);
        self.open(None, window, cx);
    }

    /// NOT NULL on or off; a key's column always has it.
    fn turn(&mut self, cx: &mut Context<Self>) {
        let row = self.at.0;
        match self.cols.get(row) {
            Some(col) if col.was == Some(0) => self.says = Some((self.at, "A primary key is always not null.".into())),
            Some(col) if !col.dropped => self.change(cx, |cols| cols[row].not_null = !cols[row].not_null),
            _ => {}
        }
        cx.notify();
    }

    /// A dropped column is dropped as the server has it: what else was changed
    /// in it is gone from the draft.
    fn drop_column(&mut self, cx: &mut Context<Self>) {
        let row = self.at.0;
        match self.cols.get(row).map(|col| (col.was, col.dropped)) {
            Some((None, _)) => self.change(cx, |cols| _ = cols.remove(row)),
            Some((Some(was), false)) => self.change(cx, |cols| cols[row] = Col { dropped: true, ..table().swap_remove(was) }),
            _ => {}
        }
    }

    /// Takes back all that was changed in a line.
    fn take_back(&mut self, row: usize, cx: &mut Context<Self>) {
        self.keep(cx);
        match self.cols.get(row).map(|col| col.was) {
            Some(Some(was)) => self.change(cx, |cols| cols[row] = table().swap_remove(was)),
            Some(None) => self.change(cx, |cols| _ = cols.remove(row)),
            None => {}
        }
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        self.field = None;
        self.forget_nameless(cx);
        self.change(cx, |cols| *cols = table());
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.field.is_some() {
            return;
        }
        let stroke = &event.keystroke;
        let (row, cell) = self.at;
        let says = self.says.take();
        if stroke.modifiers.secondary(cx) {
            match stroke.key.as_str() {
                "backspace" | "delete" => self.drop_column(cx),
                "z" if stroke.modifiers.shift => self.redo(cx),
                "z" => self.undo(cx),
                _ => {
                    self.says = says;
                    return;
                }
            }
        } else {
            match stroke.key.as_str() {
                "up" => self.at.0 = row.saturating_sub(1),
                "down" => self.at.0 = (row + 1).min(self.cols.len().saturating_sub(1)),
                "left" => self.at.1 = cell.saturating_sub(1),
                "right" => self.at.1 = (cell + 1).min(COMMENT),
                "enter" | "space" if cell == NOT_NULL => self.turn(cx),
                "enter" | "f2" => self.open(None, window, cx),
                "backspace" | "delete" | "tab" | "escape" => return,
                _ => match &stroke.key_char {
                    Some(typed) if !stroke.modifiers.alt && !stroke.modifiers.control => self.open(Some(typed.clone()), window, cx),
                    _ => return,
                },
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    // --- drawing ------------------------------------------------------------

    fn rows(&self) -> Vec<DraftRow> {
        self.cols
            .iter()
            .enumerate()
            .map(|(row, col)| {
                let had = col.was.map(|was| table().swap_remove(was));
                let noted = |cell: usize, shown: DraftCell| match &self.says {
                    Some((at, why)) if *at == (row, cell) => shown.wrong(why.clone()),
                    _ => shown,
                };
                let changed = |cell: usize, shown: DraftCell| {
                    let shown = match &had {
                        Some(had) if had.text[cell] != col.text[cell] => shown.was(had.text[cell].clone()),
                        _ => shown,
                    };
                    noted(cell, shown)
                };
                let tick = DraftCell::tick(col.not_null);
                let tick = match &had {
                    Some(had) if had.not_null != col.not_null => tick.was(if had.not_null { "yes" } else { "no" }),
                    _ => tick,
                };
                let line = DraftRow::new(vec![
                    DraftCell::key(col.was == Some(0)),
                    changed(NAME, DraftCell::text(col.text[NAME].clone())),
                    changed(KIND, DraftCell::text(col.text[KIND].clone())),
                    noted(NOT_NULL, tick),
                    changed(DEFAULT, default_cell(&col.text[DEFAULT])),
                    changed(TARGET, DraftCell::target(col.text[TARGET].clone())),
                    changed(COMMENT, DraftCell::text(col.text[COMMENT].clone())),
                ]);
                match &had {
                    None => line.added(),
                    Some(_) if col.dropped => line.dropped(),
                    Some(had) if had.text != col.text || had.not_null != col.not_null => line.changed(),
                    _ => line,
                }
            })
            .collect()
    }

    /// The keys and indexes, which follow their columns.
    fn keys(&self) -> Vec<DraftRow> {
        let line = |kind: &'static str, over: DraftCell, target: DraftCell, on_delete: &'static str, name: String| {
            DraftRow::new(vec![DraftCell::text(kind), over, target, DraftCell::text(on_delete), DraftCell::text(name)])
        };
        let had = table();
        let mut rows = Vec::new();
        for col in &self.cols {
            let name = || DraftCell::text(col.text[NAME].clone());
            let first = col.was.map(|was| had[was].text[NAME].clone()).unwrap_or_else(|| col.text[NAME].clone());
            let gone = |row: DraftRow| if col.dropped { row.dropped() } else { row };
            match first.as_str() {
                "id" => rows.push(gone(line("Primary key", name(), DraftCell::empty(), "", "orders_pkey".into()))),
                "placed_at" => rows.push(gone(line("Index", name(), DraftCell::empty(), "", "orders_placed_at_idx".into()))),
                "total" => rows.push(gone(line("Check", DraftCell::code(format!("{} >= 0", col.text[NAME])), DraftCell::empty(), "", "orders_total_check".into()))),
                _ => {}
            }
            let (from, to) = (col.was.map(|was| had[was].text[TARGET].clone()).unwrap_or_default(), &col.text[TARGET]);
            if from.is_empty() && to.is_empty() {
                continue;
            }
            let key = |target: DraftCell| line("Foreign key", name(), target, "refuse", format!("orders_{first}_fkey"));
            rows.push(if col.dropped || to.is_empty() {
                key(DraftCell::target(from)).dropped()
            } else if from.is_empty() {
                key(DraftCell::target(to.clone())).added()
            } else if from != *to {
                key(DraftCell::target(to.clone()).was(from)).changed()
            } else {
                key(DraftCell::target(from))
            });
        }
        rows
    }

    fn runs(&self, cx: &mut Context<Self>) -> Runs {
        let made = statements(&self.cols);
        if made.is_empty() {
            return nothing(ID);
        }
        let statements = made.len();
        let (steps, places): (Vec<PlanStep>, Vec<Vec<At>>) = made.into_iter().unzip();
        let changes = places.iter().map(Vec::len).sum::<usize>();
        let bar = ApplyBar::new(part(ID, "bar"), if changes == 1 { "Apply 1 change".to_string() } else { format!("Apply {changes} changes") })
            .says(Tone::Muted, ALL_OR_NOTHING)
            .on_discard(cx.listener(|this, _, _, cx| this.discard(cx)));
        let on_go = cx.entity().downgrade();
        Runs {
            count: if statements == 1 { "1 statement".into() } else { format!("{statements} statements").into() },
            bar: if self.cols.iter().any(|col| col.dropped) { bar.loses_data() } else { bar },
            plan: ChangePlan::new(part(ID, "plan"), steps).within(BEGIN, COMMIT).on_go(move |step, change, window, cx| {
                if let Some(at) = places.get(step).and_then(|places| places.get(change)).copied() {
                    _ = on_go.update(cx, |this, cx| this.go(at, window, cx));
                }
            }),
        }
    }
}

/// `table.column` as the schema's `table (column)`.
fn referred(target: &str) -> String {
    match target.rsplit_once('.') {
        Some((table, column)) => format!("public.{} ({})", named(table), named(column)),
        None => target.to_string(),
    }
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The statements of the draft, each with the cells its changes were made in:
/// renames, then the other changes in one, keys, comments, and what deletes
/// values last.
fn statements(cols: &[Col]) -> Vec<(PlanStep, Vec<At>)> {
    let had = table();
    let (mut renames, mut keys, mut comments, mut drops) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut clauses, mut does, mut places) = (Vec::new(), Vec::new(), Vec::new());
    let alter = |clause: String| format!("ALTER TABLE {TABLE}\n  {clause};");
    for (row, col) in cols.iter().enumerate().filter(|(_, col)| !col.is_nameless()) {
        let (name, sql_name) = (&col.text[NAME], named(&col.text[NAME]));
        let old = col.was.map(|was| &had[was]);
        if col.dropped {
            let mut step = PlanStep::new(alter(format!("DROP COLUMN {sql_name}")))
                .does(DiffKind::Delete, format!("Drop {name}"))
                .warns(Tone::Danger, "Deletes its values in about 48,200 rows. After COMMIT they can't be brought back.");
            if col.was == Some(0) {
                step = step.warns(Tone::Danger, "The primary key goes with it. Without one, rows of this table can't be edited in Jnana.");
            }
            drops.push((step, vec![(row, NAME)]));
            continue;
        }
        let before = |cell: usize| old.map(|old| old.text[cell].as_str()).unwrap_or_default();
        let differs = |cell: usize| before(cell) != col.text[cell];
        match old {
            None => {
                let default = if col.text[DEFAULT].is_empty() { String::new() } else { format!(" DEFAULT {}", col.text[DEFAULT]) };
                let not_null = if col.not_null { " NOT NULL" } else { "" };
                clauses.push(format!("ADD COLUMN {sql_name} {}{not_null}{default}", col.text[KIND]));
                does.push((DiffKind::Insert, format!("Add {name}")));
                places.push((row, NAME));
            }
            Some(old) => {
                if differs(NAME) {
                    let from = before(NAME);
                    let step = PlanStep::new(alter(format!("RENAME COLUMN {} TO {sql_name}", named(from))));
                    renames.push((step.does(DiffKind::Edit, format!("Rename {from} to {name}")), vec![(row, NAME)]));
                }
                let mut set = |cell: usize, clause: String, words: String| {
                    clauses.push(format!("ALTER COLUMN {sql_name} {clause}"));
                    does.push((DiffKind::Edit, words));
                    places.push((row, cell));
                };
                if differs(KIND) {
                    set(KIND, format!("TYPE {}", col.text[KIND]), format!("Change {name} from {} to {}", before(KIND), col.text[KIND]));
                }
                if old.not_null != col.not_null {
                    let (clause, words) = if col.not_null { ("SET", "Require a value in") } else { ("DROP", "Allow no value in") };
                    set(NOT_NULL, format!("{clause} NOT NULL"), format!("{words} {name}"));
                }
                if differs(DEFAULT) {
                    let value = &col.text[DEFAULT];
                    if value.is_empty() {
                        set(DEFAULT, "DROP DEFAULT".into(), format!("Remove the default of {name}"));
                    } else {
                        set(DEFAULT, format!("SET DEFAULT {value}"), format!("Set the default of {name} to {value}"));
                    }
                }
            }
        }
        if differs(TARGET) {
            let (from, to) = (before(TARGET), &col.text[TARGET]);
            if !from.is_empty() {
                let step = PlanStep::new(alter(format!("DROP CONSTRAINT {}", named(&format!("orders_{}_fkey", before(NAME))))));
                keys.push((step.does(DiffKind::Delete, format!("Stop pointing {name} to {from}")), vec![(row, TARGET)]));
            }
            if !to.is_empty() {
                let step = PlanStep::new(alter(format!("ADD FOREIGN KEY ({sql_name})\n  REFERENCES {}", referred(to))));
                keys.push((step.does(DiffKind::Insert, format!("Point {name} to {to}")), vec![(row, TARGET)]));
            }
        }
        if differs(COMMENT) {
            let comment = &col.text[COMMENT];
            let value = if comment.is_empty() { "NULL".to_string() } else { quoted(comment) };
            let step = PlanStep::new(format!("COMMENT ON COLUMN {TABLE}.{sql_name}\n  IS {value};"));
            comments.push((step.does(DiffKind::Edit, format!("Change the comment of {name}")), vec![(row, COMMENT)]));
        }
    }
    let mut made = renames;
    if !clauses.is_empty() {
        let step = PlanStep::new(alter(clauses.join(",\n  ")));
        made.push((does.into_iter().fold(step, |step, (kind, words)| step.does(kind, words)), places));
    }
    made.extend(keys);
    made.extend(comments);
    made.extend(drops);
    made
}

impl Render for Live {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (row, cell) = self.at;
        let this = cx.entity().downgrade();
        let (on_cell, on_undo, on_add) = (this.clone(), this.clone(), this.clone());
        let mut columns = column_sheet(ID, self.rows())
            .selected(row, cell)
            .on_cell(move |row, cell, times, window, cx| _ = on_cell.update(cx, |this, cx| this.press(row, cell, times, window, cx)))
            .on_undo(move |row, _, cx| _ = on_undo.update(cx, |this, cx| this.take_back(row, cx)))
            .on_add(move |_, window, cx| _ = on_add.update(cx, |this, cx| this.add(window, cx)));
        let offers = self.offers(cx);
        let choosing = !offers.is_empty();
        if let Some(field) = &self.field {
            let (input, lit) = (field.input.clone(), field.lit);
            columns = columns.open(row, cell, move |_, _: &mut App| {
                let field = Input::new(&input).appearance(false).bordered(false).xsmall().px_0().w_full();
                OpenCell::new("es-live-open", field).into_any_element()
            });
            if choosing {
                let note = if cell == KIND { "Any other type can be typed." } else { "Only columns a key can point to are listed." };
                columns = columns.beneath(move |_, _: &mut App| {
                    let this = this.clone();
                    let mut list = PickList::new("es-live-list").lit(lit).note(note);
                    let mut group = "";
                    for offer in &offers {
                        if offer.group != group {
                            group = &offer.group;
                            list = list.heading(group.to_string());
                        }
                        list = list.item(offer.label.clone(), offer.detail.clone());
                    }
                    list.on_pick(move |ix, window, cx| _ = this.update(cx, |this, cx| this.pick(ix, window, cx))).into_any_element()
                });
            }
        }
        let runs = self.runs(cx);
        let count = self.cols.len();
        let hint: SharedString = match &self.says {
            Some((_, why)) => why.clone().into(),
            None if choosing => CHOOSING.into(),
            None if self.field.is_some() => TYPING.into(),
            None => REST.into(),
        };
        let sheets = Sheets {
            table: table_sheet(ID, DraftCell::text("orders"), "One line per checkout"),
            columns,
            keys: key_sheet(ID, self.keys()),
            count: if count == 1 { "1 column".into() } else { format!("{count} columns").into() },
            hint,
        };
        div()
            .id("es-live")
            .w_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .when(self.field.is_some(), |d| {
                d.capture_action(cx.listener(|this, _: &Enter, window, cx| {
                    cx.stop_propagation();
                    this.enter(window, cx);
                }))
                .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                    cx.stop_propagation();
                    this.arrow(true, window, cx);
                }))
                .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                    cx.stop_propagation();
                    this.arrow(false, window, cx);
                }))
                .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                    cx.stop_propagation();
                    this.aside(false, window, cx);
                }))
                .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                    cx.stop_propagation();
                    this.aside(true, window, cx);
                }))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.escape(window, cx);
                }))
            })
            .child(page(ID, path(ID, "orders", false, cx), 45.0, sheets, runs, cx))
    }
}
