//! The first state of board `edit-schema`, which can be used: the columns are
//! edited with the keys of the grid and the SQL follows. Only what it takes to
//! judge the editing by hand: PostgreSQL, columns alone, nothing checked.
//!
//! Not here: how it looks (`jnana_ui::system`), the other states (the parent),
//! and the page's real SQL and rules, which docs/PHASE35.md gives to the db
//! and schema crates.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{Enter, Escape, IndentInline, Input, InputEvent, InputState, OutdentInline};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _,
};
use jnana_ui::system::{ApplyBar, ChangePlan, DiffKind, DraftCell, DraftRow, OpenCell, PlanStep, Tone};

use super::{ALL_OR_NOTHING, BEGIN, COMMIT, ORDERS, REST, Runs, Sheets, TYPING, column_sheet, default_cell, key_sheet, keys, nothing, page, part, path, table_sheet};

const ID: &str = "es-live-page";

/// The cells of a column, as the sheet has them.
const NAME: usize = 1;
const KIND: usize = 2;
const NOT_NULL: usize = 3;
const DEFAULT: usize = 4;
const TARGET: usize = 5;
const COMMENT: usize = 6;
/// Those that are typed into, in the order Tab takes them.
const TYPED: [usize; 5] = [NAME, KIND, DEFAULT, TARGET, COMMENT];

#[derive(Clone, Default)]
struct Col {
    /// By the cells' numbers; the two marks are empty.
    text: [String; 7],
    not_null: bool,
    /// Its place in the table as the server has it; `None` for a new one.
    was: Option<usize>,
    dropped: bool,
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

pub(super) struct Live {
    cols: Vec<Col>,
    /// What the columns were before each change, the last at the end.
    before: Vec<Vec<Col>>,
    at: (usize, usize),
    field: Option<(Entity<InputState>, Subscription)>,
    focus: FocusHandle,
}

impl Live {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Self { cols: table(), before: Vec::new(), at: (0, NAME), field: None, focus: cx.focus_handle() }
    }

    fn change(&mut self, cx: &mut Context<Self>, with: impl FnOnce(&mut Vec<Col>)) {
        self.before.push(self.cols.clone());
        with(&mut self.cols);
        self.at.0 = self.at.0.min(self.cols.len().saturating_sub(1));
        cx.notify();
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(before) = self.before.pop() {
            self.cols = before;
            self.at.0 = self.at.0.min(self.cols.len().saturating_sub(1));
            cx.notify();
        }
    }

    /// Opens the selected cell, holding `typed` in place of its value.
    fn open(&mut self, typed: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let (row, cell) = self.at;
        let Some(col) = self.cols.get(row).filter(|col| !col.dropped && TYPED.contains(&cell)) else { return };
        let all = typed.is_none();
        let text = typed.unwrap_or_else(|| col.text[cell].clone());
        let end = text.clone();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(if all { text } else { String::new() }));
        let heard = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Blur) {
                this.keep(cx);
            }
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            if all {
                input.select_all(window, cx);
            } else {
                // Typed in, so that the caret stands after it.
                input.replace(SharedString::from(end), window, cx);
            }
        });
        self.field = Some((input, heard));
        cx.notify();
    }

    /// Keeps what was typed. A new column left without a name goes again.
    fn keep(&mut self, cx: &mut Context<Self>) {
        let Some((input, _)) = self.field.take() else { return };
        let value = input.read(cx).value().trim().to_string();
        let (row, cell) = self.at;
        let Some(col) = self.cols.get(row) else { return };
        if col.was.is_none() && cell == NAME && value.is_empty() {
            self.change(cx, |cols| _ = cols.remove(row));
        } else if col.text[cell] != value && !(cell == NAME && value.is_empty()) {
            self.change(cx, |cols| cols[row].text[cell] = value);
        }
        cx.notify();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep(cx);
        self.change(cx, |cols| cols.push(Col { text: ["", "", "text", "", "", "", ""].map(String::from), ..Col::default() }));
        self.at = (self.cols.len() - 1, NAME);
        self.open(None, window, cx);
    }

    /// Enter while typing: the cell below, or a new column after the last.
    fn below(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.cols.len();
        self.keep(cx);
        if self.cols.len() < count {
            self.focus.focus(window, cx);
        } else if self.at.0 + 1 < count {
            self.at.0 += 1;
            self.focus.focus(window, cx);
            self.open(None, window, cx);
        } else {
            self.add(window, cx);
        }
    }

    /// Tab while typing: the next cell that is typed into.
    fn aside(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.keep(cx);
        self.focus.focus(window, cx);
        let here = TYPED.iter().position(|cell| *cell == self.at.1).unwrap_or(0);
        let next = if back { here.checked_sub(1) } else { Some(here + 1) };
        if let Some(cell) = next.and_then(|next| TYPED.get(next)) {
            self.at.1 = *cell;
            self.open(None, window, cx);
        }
        cx.notify();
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

    /// NOT NULL on or off; a key's column always has it.
    fn turn(&mut self, cx: &mut Context<Self>) {
        let row = self.at.0;
        if row > 0 && self.cols.get(row).is_some_and(|col| !col.dropped) {
            self.change(cx, |cols| cols[row].not_null = !cols[row].not_null);
        }
    }

    fn drop_column(&mut self, cx: &mut Context<Self>) {
        let row = self.at.0;
        match self.cols.get(row) {
            Some(col) if col.was.is_none() => self.change(cx, |cols| _ = cols.remove(row)),
            Some(_) if row > 0 => self.change(cx, |cols| cols[row].dropped = true),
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

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.field.is_some() {
            return;
        }
        let stroke = &event.keystroke;
        let (row, cell) = self.at;
        if stroke.modifiers.secondary(cx) {
            match stroke.key.as_str() {
                "backspace" | "delete" => self.drop_column(cx),
                "z" => self.undo(cx),
                _ => return,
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

    fn rows(&self) -> Vec<DraftRow> {
        self.cols
            .iter()
            .enumerate()
            .map(|(row, col)| {
                let had = col.was.map(|was| table().swap_remove(was));
                let changed = |cell: usize, shown: DraftCell| match &had {
                    Some(had) if had.text[cell] != col.text[cell] => shown.was(had.text[cell].clone()),
                    _ => shown,
                };
                let tick = DraftCell::tick(col.not_null);
                let tick = match &had {
                    Some(had) if had.not_null != col.not_null => tick.was(if had.not_null { "yes" } else { "no" }),
                    _ => tick,
                };
                let line = DraftRow::new(vec![
                    DraftCell::key(row == 0),
                    changed(NAME, DraftCell::text(col.text[NAME].clone())),
                    changed(KIND, DraftCell::text(col.text[KIND].clone())),
                    tick,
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

    fn runs(&self, cx: &mut Context<Self>) -> Runs {
        let (steps, changes) = steps(&self.cols);
        if steps.is_empty() {
            return nothing(ID);
        }
        let statements = steps.len();
        let bar = ApplyBar::new(part(ID, "bar"), if changes == 1 { "Apply 1 change".to_string() } else { format!("Apply {changes} changes") })
            .says(Tone::Muted, ALL_OR_NOTHING)
            .on_discard(cx.listener(|this, _, _, cx| {
                this.field = None;
                this.change(cx, |cols| *cols = table());
            }));
        Runs {
            count: if statements == 1 { "1 statement".into() } else { format!("{statements} statements").into() },
            bar: if self.cols.iter().any(|col| col.dropped) { bar.loses_data() } else { bar },
            plan: ChangePlan::new(part(ID, "plan"), steps).within(BEGIN, COMMIT),
        }
    }
}

/// `table.column` as `table (column)`.
fn referred(target: &str) -> String {
    match target.rsplit_once('.') {
        Some((table, column)) => format!("{table} ({column})"),
        None => target.to_string(),
    }
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The statements of the draft, and how many changes they make: renames, then
/// the other changes in one, keys, comments, and what deletes values last.
fn steps(cols: &[Col]) -> (Vec<PlanStep>, usize) {
    let had = table();
    let mut changes = 0;
    let (mut renames, mut keys, mut comments, mut drops) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut clauses, mut does) = (Vec::new(), Vec::new());
    let alter = |clause: String| format!("ALTER TABLE public.orders\n  {clause};");
    for col in cols {
        let name = &col.text[NAME];
        let old = col.was.map(|was| &had[was]);
        if col.dropped {
            changes += 1;
            drops.push(
                PlanStep::new(alter(format!("DROP COLUMN {name}")))
                    .does(DiffKind::Delete, format!("Drop {name}"))
                    .warns(Tone::Danger, "Deletes its values in about 48,200 rows. After COMMIT they can't be brought back."),
            );
            continue;
        }
        let before = |cell: usize| old.map(|old| old.text[cell].as_str()).unwrap_or_default();
        let differs = |cell: usize| before(cell) != col.text[cell];
        match old {
            None => {
                changes += 1;
                let default = if col.text[DEFAULT].is_empty() { String::new() } else { format!(" DEFAULT {}", col.text[DEFAULT]) };
                let not_null = if col.not_null { " NOT NULL" } else { "" };
                clauses.push(format!("ADD COLUMN {name} {}{not_null}{default}", col.text[KIND]));
                does.push((DiffKind::Insert, format!("Add {name}")));
            }
            Some(old) => {
                if differs(NAME) {
                    changes += 1;
                    let from = before(NAME);
                    renames.push(PlanStep::new(alter(format!("RENAME COLUMN {from} TO {name}"))).does(DiffKind::Edit, format!("Rename {from} to {name}")));
                }
                let mut set = |clause: String, words: String| {
                    changes += 1;
                    clauses.push(format!("ALTER COLUMN {name} {clause}"));
                    does.push((DiffKind::Edit, words));
                };
                if differs(KIND) {
                    set(format!("TYPE {}", col.text[KIND]), format!("Change {name} from {} to {}", before(KIND), col.text[KIND]));
                }
                if old.not_null != col.not_null {
                    let (clause, words) = if col.not_null { ("SET", "Require a value in") } else { ("DROP", "Allow no value in") };
                    set(format!("{clause} NOT NULL"), format!("{words} {name}"));
                }
                if differs(DEFAULT) {
                    let value = &col.text[DEFAULT];
                    if value.is_empty() {
                        set("DROP DEFAULT".into(), format!("Remove the default of {name}"));
                    } else {
                        set(format!("SET DEFAULT {value}"), format!("Set the default of {name} to {value}"));
                    }
                }
            }
        }
        if differs(TARGET) {
            let (from, to) = (before(TARGET), &col.text[TARGET]);
            if !from.is_empty() {
                changes += 1;
                let key = PlanStep::new(alter(format!("DROP CONSTRAINT orders_{}_fkey", before(NAME))));
                keys.push(key.does(DiffKind::Delete, format!("Stop pointing {name} to {from}")));
            }
            if !to.is_empty() {
                changes += 1;
                let key = PlanStep::new(alter(format!("ADD FOREIGN KEY ({name})\n  REFERENCES {}", referred(to))));
                keys.push(key.does(DiffKind::Insert, format!("Point {name} to {to}")));
            }
        }
        if differs(COMMENT) {
            changes += 1;
            let comment = PlanStep::new(format!("COMMENT ON COLUMN public.orders.{name}\n  IS {};", quoted(&col.text[COMMENT])));
            comments.push(comment.does(DiffKind::Edit, format!("Change the comment of {name}")));
        }
    }
    let mut steps = renames;
    if !clauses.is_empty() {
        let step = PlanStep::new(alter(clauses.join(",\n  ")));
        steps.push(does.into_iter().fold(step, |step, (kind, words)| step.does(kind, words)));
    }
    steps.extend(keys);
    steps.extend(comments);
    steps.extend(drops);
    (steps, changes)
}

impl Render for Live {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (row, cell) = self.at;
        let this = cx.entity().downgrade();
        let (on_cell, on_undo, on_add) = (this.clone(), this.clone(), this);
        let mut columns = column_sheet(ID, self.rows())
            .selected(row, cell)
            .on_cell(move |row, cell, times, window, cx| _ = on_cell.update(cx, |this, cx| this.press(row, cell, times, window, cx)))
            .on_undo(move |row, _, cx| _ = on_undo.update(cx, |this, cx| this.take_back(row, cx)))
            .on_add(move |_, window, cx| _ = on_add.update(cx, |this, cx| this.add(window, cx)));
        if let Some((input, _)) = &self.field {
            let input = input.clone();
            columns = columns.open(row, cell, move |_, _: &mut App| {
                let field = Input::new(&input).appearance(false).bordered(false).xsmall().px_0().w_full();
                OpenCell::new("es-live-open", field).into_any_element()
            });
        }
        let runs = self.runs(cx);
        let changes = self.cols.len();
        let sheets = Sheets {
            table: table_sheet(ID, DraftCell::text("orders"), "One line per checkout"),
            columns,
            keys: key_sheet(ID, keys()),
            count: if changes == 1 { "1 column".into() } else { format!("{changes} columns").into() },
            hint: if self.field.is_some() { TYPING } else { REST }.into(),
        };
        div()
            .id("es-live")
            .w_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .when(self.field.is_some(), |d| {
                d.capture_action(cx.listener(|this, _: &Enter, window, cx| {
                    cx.stop_propagation();
                    this.below(window, cx);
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
                    this.field = None;
                    this.focus.focus(window, cx);
                    cx.notify();
                }))
            })
            .child(page(ID, path(ID, "orders", false, cx), 45.0,sheets, runs, cx))
    }
}
