//! Board `edit-edges`: finding the changes of a scrolled grid: a button on
//! each edge that has changes past it, ticks beside the scrollbar, and the
//! strip for a column the user hid.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: the kinds' own; red when a delete is among them.
//! - Type and layout: small buttons on the data's edges, clear of the header,
//!   the pinned columns, "+ Add row" and the scrollbars.
//! - One idea: each edge says what is past it and takes you there.
//!
//! Reviewed against the defaults it could fall into: a minimap costs a column
//! of the grid; a list of changed rows is the diff table again.
//!
//! Not here: the buttons and ticks (`jnana_ui::system::EdgeJumps`); the strip
//! and rows (`edit_flow`).

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window, div, px, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{DiffKind, EdgeJumps, IconButton, SectionHeader};

use crate::edit_flow::{self, Line, PINNED, QUIET, Row, State, TABLE};
use crate::{Board, EntryPoint};

pub const EDIT_EDGES: Board = Board {
    id: "edit-edges",
    phase: "32",
    title: "Changes out of view, at the grid's edges",
    note: "Up and down count changed rows not wholly in view; left and right count, for the rows in view, the changed columns out of view; so no change is counted twice. Only what is not committed.",
    entry_points: &[
        EntryPoint { place: "a button on the grid's top or bottom edge (\"2 edits · 1 delete\")", opens: "the nearest changed row that way, its cell selected and scrolled into view; again, the next", new: true },
        EntryPoint { place: "a button on the grid's left or right edge (\"1\")", opens: "the nearest changed column that way, among the rows in view", new: true },
        EntryPoint { place: "⌥↓ and ⌥↑ (Alt off macOS) in edit mode, no cell being typed into; unbound in Jnana today", opens: "the next and previous change, row by row, then column by column; it wraps", new: true },
        EntryPoint { place: "the strip's \"1 in a hidden column\" (only then)", opens: "shows the column and goes to the change", new: true },
    ],
    size: (940., 3000.),
    root: "edit-edges",
    render,
};

/// Eight rows somewhere in a long table.
const MIDDLE: &[Line] = &[
    (Row::Plain, ["5412", "Ivo Brandt", "paid", "42.00"]),
    (Row::Edited, ["5413", "Jun Park", "packed", "77.50"]),
    (Row::Plain, ["5414", "Kai Lund", "paid", "19.90"]),
    (Row::Deleted, ["5415", "Mia Ortiz", "held", "230.00"]),
    (Row::Plain, ["5416", "Noa Weiss", "paid", "8.75"]),
    (Row::Edited, ["5417", "Omar Haddad", "shipped", "115.00"]),
    (Row::Plain, ["5418", "Pia Novak", "paid", "64.10"]),
    (Row::Plain, ["5419", "Ravi Sen", "new", "31.00"]),
];

/// A grid in a window on its table: the header, the rows of the window
/// (numbered from `first`), the scrollbars and "+ Add row", with the edge
/// buttons over the data alone.
fn scrolled(id: &'static str, view: &'static [Line], first: usize, width: f32, jumps: EdgeJumps, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let lines = view.iter().enumerate().map(|(at, row)| edit_flow::line(id, first + at, row, cx)).collect::<Vec<_>>();
    let thumb = || div().absolute().rounded_full().bg(theme.muted_foreground.opacity(0.4));
    let data = div()
        .relative()
        .w_full()
        .child(v_flex().w_full().children(lines))
        .child(div().absolute().top_0().bottom_0().left(rems(PINNED)).right(px(10.)).child(jumps.on_go(|_, _, _| {})))
        .child(thumb().right(px(2.)).top(rems(2.4)).w(px(6.)).h(rems(2.4)));
    let across = div().relative().w_full().h(px(10.)).child(thumb().left(rems(PINNED + 2.)).top(px(2.)).h(px(6.)).w(rems(7.)));
    let add = h_flex().w_full().px_1().py_0p5().child(IconButton::labelled(edit_flow::part(id, "add", 0), AppIcon::Add, "Add row"));
    v_flex().w(rems(width)).max_w_full().overflow_hidden().text_xs().child(edit_flow::header(id, cx)).child(data).child(across).child(add).into_any_element()
}

/// Forty changes in 1,200 rows: sixteen above the window, three in it,
/// twenty-one below.
fn forty() -> EdgeJumps {
    let above = (0..16).map(|i| (i * 23 + 9, if i % 8 == 5 { DiffKind::Delete } else { DiffKind::Edit }));
    let here = [(412, DiffKind::Edit), (414, DiffKind::Delete), (416, DiffKind::Edit)];
    let below = (0..21).map(|i| {
        let kind = match i {
            5 | 15 => DiffKind::Delete,
            17..=20 => DiffKind::Insert,
            _ => DiffKind::Edit,
        };
        (440 + i * 37, kind)
    });
    EdgeJumps::new("ee-forty-jumps").above(14, 0, 2).below(15, 4, 2).left(1).right(2).track(1200, above.chain(here).chain(below))
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let beyond = |id, title, state, view: &'static [Line], first, jumps| {
        edit_flow::frame(id, title, vec![edit_flow::strip(id, state, TABLE, false, cx), scrolled(id, view, first, 40., jumps, cx)], cx)
    };
    let narrow = v_flex()
        .w(rems(26.))
        .border_1()
        .border_color(cx.theme().border)
        .child(edit_flow::strip("ee-narrow", State::Waiting, TABLE, true, cx))
        .child(scrolled("ee-narrow-grid", MIDDLE, 411, 26., EdgeJumps::new("ee-narrow-jumps").below(1, 0, 1).right(2), cx));
    let column = v_flex()
        .w(px(900.))
        .flex_none()
        .gap_3()
        .child(beyond("ee-all", "Forty changes in 1,200 rows, past every edge", State::Big, MIDDLE, 411, forty()))
        .child(beyond(
            "ee-below",
            "Only below",
            State::Waiting,
            QUIET,
            0,
            EdgeJumps::new("ee-below-jumps").below(2, 0, 1).track(60, [(31, DiffKind::Edit), (40, DiffKind::Delete), (52, DiffKind::Edit)]),
        ))
        .child(beyond("ee-right", "Only to the right", State::Waiting, QUIET, 0, EdgeJumps::new("ee-right-jumps").right(1)))
        .child(beyond(
            "ee-end",
            "At the end of the table: nothing below",
            State::Waiting,
            MIDDLE,
            1192,
            EdgeJumps::new("ee-end-jumps").above(2, 0, 0).track(1200, [(310, DiffKind::Edit), (742, DiffKind::Edit), (1193, DiffKind::Edit), (1195, DiffKind::Delete), (1197, DiffKind::Edit)]),
        ))
        .child(beyond("ee-hidden", "A change in a column you hid", State::Hidden, QUIET, 0, EdgeJumps::new("ee-hidden-jumps")))
        .child(v_flex().w_full().child(SectionHeader::new("ee-narrow-title", "Narrow window")).child(narrow));
    v_flex()
        .id(EDIT_EDGES.root)
        .w_full()
        .p_3()
        .child(column)
        .test_support()
        .into_any_element()
}
