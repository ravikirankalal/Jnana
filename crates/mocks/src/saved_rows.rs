//! Board `saved-rows`: a table tab in edit mode after Apply, its saved rows
//! still marked until Done. Two options for the mark, on the same rows: A,
//! the bar and a soft tint behind each changed cell; B, the bar and a fainter
//! tint behind the whole row.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Success green for saved, always weaker than an
//!   unsaved new row's green; amber, red and the agent's violet keep their
//!   meanings.
//! - Type: the grid's own; numbers in the code face.
//! - Layout: the edit strip, the grid at 22 px rows, the line under the rows,
//!   which says in words what the tick means.
//! - One idea: saved is a shape first (the bar, the tick by the row number)
//!   and a colour second. An unsaved new row has "+", a saved one a tick.
//!
//! Reviewed against the defaults it could fall into: a solid green cell reads
//! as "selected" or "new", and a toast would be gone while the rows still
//! need telling apart; so neither.
//!
//! The grid here stands in for the query crate's `ResultsGrid`, with today's
//! looks copied from it and the saved marks from `jnana_ui::system`.
//!
//! Not here: the saved marks themselves (`jnana_ui::system::SavedMark`), the
//! line under the rows (`BottomLine`); the edit strip is the query crate's,
//! drawn here as words and buttons.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_ui::Tone;
use jnana_ui::system::{BottomLine, SavedMark, SectionHeader};

use crate::{Board, EntryPoint};

pub const SAVED_ROWS: Board = Board {
    id: "saved-rows",
    phase: "31",
    title: "Saved rows stay marked until Done",
    note: "The same eleven rows twice: plain, saved (one cell, two cells, then edited again), an unsaved row, one marked for deletion, a selected saved row, one an agent had edited, a find match on a saved cell, a saved new row and an unsaved new one. A: bar and changed cells. B: bar and whole row.",
    entry_points: &[
        EntryPoint { place: "Review › Apply (the strip's Review; an agent's table_review, the user applying)", opens: "the saved rows carry the mark", new: true },
        EntryPoint { place: "a second Apply in the same edit session", opens: "its rows join the marked ones", new: true },
        EntryPoint { place: "the strip's Done, the path row's Edit toggle, palette \"Edit rows\" (no key)", opens: "leaving edit mode takes the marks with it", new: false },
        EntryPoint { place: "Run, a filter, a sort, a Views row", opens: "new rows, so no marks", new: false },
        EntryPoint { place: "Load more, Load all", opens: "the marked rows stay marked; the ones loaded are plain", new: false },
        EntryPoint { place: "⌘F in the rows", opens: "a match tints over the mark; the bar and tick stay", new: false },
    ],
    size: (1100., 900.),
    root: "saved-rows",
    render,
};

/// What a cell holds.
#[derive(Clone, Copy, PartialEq)]
enum Cell {
    Plain,
    /// Changed and not applied (today's amber).
    Unsaved,
    Saved,
    /// Saved, and an agent had set it: the agent's 2 px bar stays on the cell.
    SavedByAgent,
    /// A saved cell that find is on.
    SavedFound,
}

#[derive(Clone, Copy, PartialEq)]
enum Row {
    Plain,
    Saved,
    /// Marked for deletion (today's red).
    Deleted,
    /// A new row, not applied (today's green and "+").
    Unsaved,
    /// A saved row that is also the selected one.
    Selected,
}

type Line = (Row, usize, [(&'static str, Cell); 4]);

const P: Cell = Cell::Plain;
const S: Cell = Cell::Saved;

const ROWS: &[Line] = &[
    (Row::Plain, 1, [("5001", P), ("Asha Rao", P), ("paid", P), ("58.20", P)]),
    (Row::Saved, 2, [("5002", P), ("Ben Ito", P), ("shipped", S), ("91.00", P)]),
    (Row::Saved, 3, [("5003", P), ("Chen Wei", P), ("held", S), ("313.60", S)]),
    (Row::Saved, 4, [("5004", P), ("Dana Cruz", S), ("paid", P), ("99.00", Cell::Unsaved)]),
    (Row::Plain, 5, [("5005", P), ("Eli Noor", P), ("refunded", Cell::Unsaved), ("18.90", P)]),
    (Row::Deleted, 6, [("5006", P), ("Farid Ali", P), ("held", P), ("24.00", P)]),
    (Row::Selected, 7, [("5007", P), ("Gita Sen", P), ("shipped", S), ("140.50", P)]),
    (Row::Saved, 8, [("5008", P), ("Hugo Blanc", P), ("paid", P), ("77.25", Cell::SavedByAgent)]),
    (Row::Saved, 9, [("5009", P), ("Inés Vega", Cell::SavedFound), ("held", P), ("12.00", P)]),
    // A saved new row has no changed cells to tint: all of them tinted would
    // read as the green row still waiting.
    (Row::Saved, 10, [("5010", P), ("Jun Park", P), ("new", P), ("45.00", P)]),
    (Row::Unsaved, 11, [("5011", P), ("Kai Lund", P), ("new", P), ("30.00", P)]),
];

/// The columns' widths (rem): number, checkbox, then the data.
const WIDTHS: [f32; 6] = [3.6, 2.2, 6., 11., 9., 8.];

fn part(id: &str, what: &str, n: usize) -> SharedString {
    SharedString::from(format!("{id}-{what}-{n}"))
}

/// The strip over the grid while editing, as the app draws it: four changes
/// wait (two edited cells, a deletion, a new row).
fn strip(id: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .w_full()
        .h(rems(2.2667))
        .justify_between()
        .pl_3()
        .pr(rems(0.4))
        .text_xs()
        .bg(theme.primary.opacity(0.16))
        .border_b_1()
        .border_color(theme.border)
        .child("Editing public.orders. Changes are reviewed before they run.")
        .child(
            h_flex()
                .gap_1p5()
                .items_center()
                .child(div().pr_1().font_weight(FontWeight::MEDIUM).child("4 changes"))
                .child(Button::new(part(id, "discard", 0)).ghost().xsmall().label("Discard"))
                .child(Button::new(part(id, "review", 0)).primary().xsmall().label("Review"))
                .child(div().mx_1().w(px(1.)).h(rems(1.0667)).bg(theme.border))
                .child(Button::new(part(id, "done", 0)).outline().xsmall().label("Done")),
        )
        .into_any_element()
}

fn cell_box(column: usize) -> gpui_kit::Div {
    h_flex().relative().flex_none().h_full().w(rems(WIDTHS[column])).px_2().items_center()
}

fn header(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let mut row = h_flex().w_full().h(px(28.)).bg(theme.table_head).border_b_1().border_color(theme.border).text_color(theme.table_head_foreground);
    for (column, name) in ["#", "", "id", "customer", "status", "total"].into_iter().enumerate() {
        row = row.child(cell_box(column).when(column != 3 && column != 4, |c| c.justify_end()).child(name));
    }
    row.into_any_element()
}

/// One row. `whole`: option B, the row tinted rather than its cells.
fn line(id: &'static str, whole: bool, at: usize, (row, number, cells): &Line, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (row, number) = (*row, *number);
    let saved = matches!(row, Row::Saved | Row::Selected);
    let tint = match row {
        Row::Deleted => Some(theme.danger.opacity(0.13)),
        Row::Unsaved => Some(theme.success.opacity(0.13)),
        Row::Selected => Some(theme.table_active),
        _ if at % 2 == 1 => Some(theme.table_even),
        _ => None,
    };
    let number = match row {
        Row::Unsaved => div().text_color(theme.success).child("+").into_any_element(),
        _ if saved => SavedMark::number(part(id, "number", at), number).into_any_element(),
        _ => div().text_color(theme.muted_foreground).child(SharedString::from(number.to_string())).into_any_element(),
    };
    let checkbox = (row != Row::Unsaved).then(|| Checkbox::new(part(id, "delete", at)).checked(row == Row::Deleted));
    let mut line = h_flex()
        .relative()
        .w_full()
        .h(px(22.))
        .border_b_1()
        .border_color(theme.table_row_border)
        .children(tint.map(|tint| div().absolute().inset_0().bg(tint)))
        .children((whole && saved).then(|| SavedMark::row(part(id, "row", at))))
        .child(cell_box(0).justify_end().child(number))
        .child(cell_box(1).justify_center().children(checkbox));
    for (i, (value, kind)) in cells.iter().enumerate() {
        let column = i + 2;
        let kind = *kind;
        let by_agent = kind == Cell::SavedByAgent;
        let cell = cell_box(column)
            .when(column != 3 && column != 4, |c| c.justify_end())
            .when(column != 3, |c| c.font_family(theme.mono_font_family.clone()))
            .when(row == Row::Deleted, |c| c.line_through().text_color(theme.muted_foreground))
            .when(kind == Cell::Unsaved, |c| c.bg(theme.warning.opacity(0.16)))
            .when(kind == Cell::SavedFound, |c| c.bg(theme.warning.opacity(0.5)))
            .children((!whole && saved && matches!(kind, Cell::Saved | Cell::SavedByAgent)).then(|| SavedMark::cell(part(id, "cell", at * 10 + i))))
            .children(by_agent.then(|| div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(Tone::Agent.fg(cx))))
            .child(SharedString::from(*value));
        line = line.child(cell);
    }
    // Over the cells, so no tint hides it.
    line.children(saved.then(|| SavedMark::bar(part(id, "bar", at)))).into_any_element()
}

/// The strip, the grid and the line under it, with option A's or B's mark.
fn tab(id: &'static str, whole: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let rows = ROWS.iter().enumerate().map(|(at, row)| line(id, whole, at, row, cx)).collect::<Vec<_>>();
    v_flex()
        .id(id)
        .w_full()
        .border_1()
        .border_color(theme.border)
        .child(strip(id, cx))
        .child(v_flex().w_full().text_xs().child(header(cx)).children(rows))
        .child(BottomLine::new().count(Some("10 rows".into())).hint(Some("7 rows saved, ticked until Done".into())))
        .into_any_element()
}

fn section(id: &'static str, title: &'static str, meta: &'static str, content: AnyElement) -> AnyElement {
    v_flex().w_full().child(SectionHeader::new(id, title).meta(meta)).child(div().w_full().px_3().child(content)).into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let a = tab("saved-a", false, cx);
    let b = tab("saved-b", true, cx);
    v_flex()
        .id(SAVED_ROWS.root)
        .w_full()
        .gap(rems(0.6))
        .pb(rems(1.))
        .child(section("saved-s1", "A (recommended)", "bar, tick and the changed cells", a))
        .child(section("saved-s2", "B", "bar, tick and the whole row", b))
        .test_support()
        .into_any_element()
}
