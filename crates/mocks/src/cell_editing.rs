//! Board `cell-editing`: a table tab's cell while it is selected and while it
//! is typed into, in edit mode, at 22 px rows. The keys are in the entry
//! points.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Accent ring for the cell typed into, the grid's own
//!   thin ring for the selected one, amber for changed, danger for a value the
//!   column can't take.
//! - Type: the grid's own; opening a cell changes neither font nor place.
//! - Layout: the grid and the line under it, which holds the old value and the
//!   keys that matter.
//! - One idea: the cell is the field. No box inside a box: the value stays
//!   where it was and only the ring says it can be typed into.
//!
//! Reviewed against the defaults it could fall into: an input with its own
//! border and padding (today's) shifts the text and reads as a popup; a
//! floating editor hides the row being edited; a help panel for the keys is
//! read once.
//!
//! Not here: the open cell's look (`jnana_ui::system::OpenCell`), the line
//! (`BottomLine`); the grid is the query crate's, drawn here.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_ui::system::{BottomLine, OpenCell, SectionHeader};

use crate::{Board, EntryPoint};

pub const CELL_EDITING: Board = Board {
    id: "cell-editing",
    phase: "31",
    title: "Typing into a cell, and moving to the next one",
    note: "The open cell is the field: its value does not move. The line under the rows says what it was and the keys that matter. A long value grows over its neighbours; NULL and a new row's default are offered in the field.",
    entry_points: &[
        EntryPoint { place: "double click on a cell", opens: "the cell, its value selected", new: false },
        EntryPoint { place: "Enter or F2 on a selected cell (F2 is Rename tab outside the grid)", opens: "the cell, its value selected", new: true },
        EntryPoint { place: "a character typed on a selected cell", opens: "the cell, the value replaced by it", new: true },
        EntryPoint { place: "arrows on a selected cell (Home, End, Page keys as today)", opens: "nothing: moves the selection; plain Delete and Backspace do nothing", new: false },
        EntryPoint { place: "⌘⌫ or ⌘Delete (Ctrl off macOS) on a selected cell", opens: "nothing: marks its row (or the ticked rows) for deletion, undone on the row", new: true },
        EntryPoint { place: "the same keys while typing", opens: "nothing for the grid, also in an empty field: they are the field's (⌘⌫ deletes to the line's start; Ctrl+Backspace the word before)", new: false },
        EntryPoint { place: "Tab, Shift+Tab while typing", opens: "keeps, opens the cell right, left", new: false },
        EntryPoint { place: "Enter, Shift+Enter, Down, Up while typing", opens: "keeps, opens the cell below, above; at the last row keeps and leaves it selected", new: true },
        EntryPoint { place: "Esc while typing", opens: "drops what was typed, leaves the cell selected", new: false },
        EntryPoint { place: "⌘⇧N (Ctrl+Shift+N off macOS), or the field's \"NULL\"", opens: "sets NULL", new: true },
        EntryPoint { place: "the field's \"default\" in a new row", opens: "leaves the column to the database", new: true },
        EntryPoint { place: "\"+ Add row\"", opens: "the new row's first cell", new: false },
        EntryPoint { place: "a row's right-click \"Set to NULL\"", opens: "sets NULL", new: false },
    ],
    size: (1320., 1040.),
    root: "cell-editing",
    render,
};

/// id, customer, status, qty, note.
const NAMES: [&str; 5] = ["id", "customer", "status", "qty", "note"];
const WIDTHS: [f32; 6] = [3., 4.5, 8., 6., 5., 9.];

/// Text columns are at the left, numbers at the right.
fn numeric(column: usize) -> bool {
    matches!(column, 0 | 3)
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Plain,
    Selected,
    Changed,
    /// Open, as it was.
    Open,
    /// Open with a new value.
    OpenChanged,
    /// Open on NULL: the field is empty.
    OpenNull,
    /// Open with a value the column can't take.
    OpenWrong,
    /// Open on a value an agent set.
    OpenAgent,
    /// A new row's cell left to the database.
    Default,
    OpenDefault,
    Null,
}

type Cell = (&'static str, Look);

const P: Look = Look::Plain;

/// A grid row; `new` is a row not committed yet.
struct Row {
    new: bool,
    cells: [Cell; 5],
}

const fn row(cells: [Cell; 5]) -> Row {
    Row { new: false, cells }
}

const FIRST: Row = row([("5001", P), ("Asha Rao", P), ("paid", P), ("2", P), ("gift", P)]);
const THIRD: Row = row([("5003", P), ("Chen Wei", P), ("held", P), ("1", P), ("", Look::Null)]);

fn part(id: &str, what: &str, n: usize) -> SharedString {
    SharedString::from(format!("{id}-{what}-{n}"))
}

/// The value as the grid draws it: NULL and default in italics.
fn shown(value: &'static str, look: Look, cx: &App) -> gpui_kit::Div {
    let muted = cx.theme().muted_foreground;
    match look {
        Look::Null | Look::OpenNull => div().italic().text_color(muted).child("NULL"),
        Look::Default | Look::OpenDefault => div().italic().text_color(muted).child("default"),
        _ => div().child(value),
    }
}

/// The text with its caret, as a field draws it.
fn typing(value: &'static str, look: Look, right: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let caret = div().w(px(1.)).h(rems(0.9)).bg(theme.foreground);
    let line = h_flex().items_center().when(right, |l| l.justify_end());
    match look {
        // An empty field says what an empty value would mean.
        Look::OpenNull | Look::OpenDefault => line.child(caret).child(shown(value, look, cx)),
        _ => line.child(value).child(caret),
    }
    .into_any_element()
}

fn open(id: SharedString, column: usize, (value, look): Cell, new: bool, cx: &App) -> OpenCell {
    let mut cell = OpenCell::new(id, typing(value, look, numeric(column), cx));
    if numeric(column) {
        cell = cell.numeric();
    }
    cell = match look {
        Look::OpenChanged => cell.changed(),
        Look::OpenWrong => cell.changed().wrong(),
        Look::OpenAgent => cell.changed().agent(),
        _ => cell,
    };
    if matches!(look, Look::OpenNull | Look::OpenDefault) {
        cell = cell.offer("NULL", |_, _, _| {});
        if new {
            cell = cell.offer("default", |_, _, _| {});
        }
    }
    cell
}

fn line(id: &'static str, at: usize, row: &Row, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let number = if row.new {
        div().text_color(theme.success).child("+")
    } else {
        div().text_color(theme.muted_foreground).child(SharedString::from((at + 1).to_string()))
    };
    let mut line = h_flex()
        .w_full()
        .h(px(22.))
        .border_b_1()
        .border_color(theme.table_row_border)
        .when(row.new, |l| l.bg(theme.success.opacity(0.13)))
        .child(h_flex().flex_none().w(rems(WIDTHS[0])).px_2().justify_end().child(number));
    let mut over = None;
    for (column, &(value, look)) in row.cells.iter().enumerate() {
        let at_column = at * 10 + column;
        let is_open = matches!(look, Look::Open | Look::OpenChanged | Look::OpenNull | Look::OpenWrong | Look::OpenAgent | Look::OpenDefault);
        let mut cell = h_flex()
            .relative()
            .flex_none()
            .h_full()
            .w(rems(WIDTHS[column + 1]))
            .px_2()
            .items_center()
            .when(numeric(column), |c| c.justify_end().font_family(theme.mono_font_family.clone()))
            .when(look == Look::Changed, |c| c.bg(theme.warning.opacity(0.16)))
            .child(shown(value, look, cx).when(is_open, |d| d.invisible()));
        if look == Look::Selected {
            cell = cell.child(div().absolute().inset_0().bg(theme.tokens.table_active).border_1().border_color(theme.table_active_border)).child(
                div().absolute().inset_0().px_2().flex().items_center().when(numeric(column), |d| d.justify_end()).child(shown(value, look, cx)),
            );
        }
        if is_open {
            // Drawn over the row once its cells are, so it can grow over them.
            over = Some((column, open(part(id, "open", at_column), column, (value, look), row.new, cx)));
        }
        line = line.child(cell);
    }
    let Some((column, open)) = over else { return line.into_any_element() };
    let left: f32 = WIDTHS[..=column].iter().sum();
    div()
        .relative()
        .w_full()
        .child(line)
        .child(
            div()
                .absolute()
                .top_0()
                .h(px(21.))
                .left(rems(left))
                .w(rems(WIDTHS[column + 1]))
                .when(numeric(column), |d| d.font_family(theme.mono_font_family.clone()))
                .child(open),
        )
        .into_any_element()
}

/// A state: its title, the header, the rows and the line under them.
fn state(id: &'static str, title: &'static str, rows: &[Row], hint: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let mut header = h_flex()
        .w_full()
        .h(px(28.))
        .bg(theme.table_head)
        .border_b_1()
        .border_color(theme.border)
        .text_color(theme.table_head_foreground)
        .child(h_flex().flex_none().w(rems(WIDTHS[0])).px_2().justify_end().child("#"));
    for (column, name) in NAMES.into_iter().enumerate() {
        header = header.child(h_flex().flex_none().w(rems(WIDTHS[column + 1])).px_2().when(numeric(column), |c| c.justify_end()).child(name));
    }
    let lines = rows.iter().enumerate().map(|(at, row)| line(id, at, row, cx)).collect::<Vec<_>>();
    let grid = v_flex()
        .w_full()
        .overflow_hidden()
        .border_1()
        .border_color(theme.border)
        .child(v_flex().w_full().text_xs().child(header).children(lines))
        .child(BottomLine::new().count(Some("3 rows".into())).hint(Some(hint.into())));
    // The id keeps one state's line under the rows apart from the next's.
    v_flex().id(id).w_full().child(SectionHeader::new(part(id, "title", 0), title)).child(grid).into_any_element()
}

fn middle(cells: [Cell; 5]) -> [Row; 3] {
    [FIRST, row(cells), THIRD]
}

const KEYS: &str = "Tab right · ↵ below · Esc undo";

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let base = |status: Look, value: &'static str| middle([("5002", P), ("Ben Ito", P), (value, status), ("3", P), ("", Look::Null)]);
    let long = middle([("5002", P), ("Benedetta Ito-Marchetti, Gate 4", Look::OpenChanged), ("paid", P), ("3", P), ("", Look::Null)]);
    let null = middle([("5002", P), ("Ben Ito", P), ("paid", P), ("3", P), ("", Look::OpenNull)]);
    let number = middle([("5002", P), ("Ben Ito", P), ("paid", P), ("1250000000000", Look::OpenChanged), ("", Look::Null)]);
    let wrong = middle([("5002", P), ("Ben Ito", P), ("paid", P), ("abc", Look::OpenWrong), ("", Look::Null)]);
    let agent = middle([("5002", P), ("Ben Ito", P), ("refunded", Look::OpenAgent), ("3", P), ("", Look::Null)]);
    let new = [
        FIRST,
        THIRD,
        Row { new: true, cells: [("", Look::Default), ("Lia Moss", P), ("new", P), ("", Look::OpenDefault), ("", Look::Default)] },
    ];
    let last = [FIRST, THIRD, row([("5004", P), ("Dana Cruz", P), ("shipped", Look::Changed), ("4", Look::Selected), ("", Look::Null)])];
    let states = [
        state("ce-selected", "Selected", &base(Look::Selected, "paid"), "↵ edit · type to replace · arrows move", cx),
        state("ce-open", "Open, unchanged", &base(Look::Open, "paid"), KEYS, cx),
        state("ce-changed", "Open, being changed", &base(Look::OpenChanged, "shipped"), "was paid · Tab right · ↵ below · Esc undo", cx),
        state("ce-long", "A long value", &long, "was Ben Ito · Tab right · ↵ below · Esc undo", cx),
        state("ce-null", "NULL, open", &null, "NULL now; typing nothing keeps it · ⌘⇧N NULL · Esc undo", cx),
        state("ce-number", "A number, open", &number, "was 3 · Tab right · ↵ below · Esc undo", cx),
        state("ce-wrong", "A value the column can't take", &wrong, "qty is a whole number: “abc” won’t commit · was 3 · Esc undo", cx),
        state("ce-agent", "An agent's value, opened", &agent, "was paid, set by the agent · Tab right · ↵ below · Esc keeps its value", cx),
        state("ce-new", "A new row being filled", &new, "default: the database fills it · Tab right · ↵ below · Esc undo", cx),
        state("ce-last", "Last row, after ↵", &last, "↵ edit · type to replace · arrows move", cx),
    ];
    let narrow = state("ce-narrow", "Narrow window: the line shortened", &base(Look::OpenChanged, "shipped"), "was paid · Tab → · ↵ ↓ · Esc", cx);
    let mut left = v_flex().w(px(640.)).flex_none().gap_2();
    let mut right = v_flex().w(px(640.)).flex_none().gap_2();
    for (n, state) in states.into_iter().enumerate() {
        if n % 2 == 0 {
            left = left.child(state);
        } else {
            right = right.child(state);
        }
    }
    h_flex()
        .id(CELL_EDITING.root)
        .w_full()
        .p_3()
        .gap_4()
        .items_start()
        .child(left)
        .child(right.child(div().w(rems(28.)).child(narrow)))
        .test_support()
        .into_any_element()
}
