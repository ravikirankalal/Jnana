//! Board `edge-sides`: where a grid being edited says that changed columns
//! are out of view to its side. Today the small button floats over the rows
//! and covers a cell's text at every width. On the line under the rows,
//! beside "Add row", it covers nothing, has room for words, and stands next
//! to the scrollbar that leads there. The two ends of the header row are
//! drawn too, with the headers that lose by it.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: the changes' own warning tone, on the button alone.
//! - Type: words instead of a lone number: "2 changes to the right".
//! - Layout: a line that is there anyway in edit mode.
//! - One idea: the rows are never covered.
//!
//! Reviewed against the defaults it could fall into: a column of the grid
//! kept free at each side moves every cell when the first change is made; a
//! button that shows only under the pointer is found by nobody.
//!
//! Not here: the buttons (`jnana_ui::system::SideJumps`, and `EdgeJumps` for
//! the rows above and below, which stay), or the grid (the query crate's,
//! drawn here).

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{ColumnHeader, EdgeJumps, EditLook, IconButton, SideJumps, SortMark};

use crate::connection_form::part;
use crate::{Board, EntryPoint};

pub const EDGE_SIDES: Board = Board {
    id: "edge-sides",
    phase: "40",
    title: "Changed columns out of view, on the line under the rows",
    note: "First three: the proposal, with long headers, a pinned column and a filter. Last: the ends of the header row, where the buttons cover a sorted column's marks and the last column's name.",
    entry_points: &[
        EntryPoint { place: "\"1 change to the left\", \"2 changes to the right\" beside \"Add row\", in edit mode", opens: "the nearest changed column that way, its cell selected and scrolled into view", new: true },
        EntryPoint { place: "the number on the grid's left or right edge", opens: "goes: the line under the rows says it", new: false },
        EntryPoint { place: "⌥↓ and ⌥↑ (Alt off macOS)", opens: "the next and previous change (unchanged)", new: false },
    ],
    size: (960., 1100.),
    root: "edge-sides",
    render,
};

/// The row number's and the pinned key's columns, in rem.
const NUMBER: f32 = 2.4;
const KEY: f32 = 5.;
/// The columns in view that scroll.
const COLUMNS: [(&str, &str, f32); 4] = [
    ("customer_reference_number", "varchar", 11.),
    ("status", "text", 8.),
    ("shipping_address_country_code", "char", 13.),
    ("total_including_tax", "numeric", 11.),
];
const ROWS: [[&str; 5]; 5] = [
    ["5412", "EX-2041-7731", "paid", "NL", "42.00"],
    ["5413", "EX-2041-7732", "packed", "DE", "77.50"],
    ["5414", "EX-2041-7740", "paid", "NL", "19.90"],
    ["5415", "EX-2041-7752", "held", "FR", "230.00"],
    ["5416", "EX-2041-7753", "paid", "NL", "8.75"],
];

fn at(id: &str, what: &str, n: usize) -> SharedString {
    format!("{id}-{what}-{n}").into()
}

/// The grid, its header, and `over` on the header of the columns that scroll.
fn grid(id: &'static str, over: Option<EdgeJumps>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let number = |shown: SharedString| h_flex().flex_none().w(rems(NUMBER)).pr(rems(0.6)).justify_end().text_color(theme.muted_foreground).child(shown);
    let pinned = || div().flex_none().w(rems(KEY)).h_full().border_r_1().border_color(theme.border);
    let headers = COLUMNS.iter().enumerate().map(|(n, (name, ty, width))| {
        let header = ColumnHeader::new(at(id, "head", n), *name, *ty);
        // The first is sorted and filtered: its marks stand at its left edge.
        let header = if n == 0 { header.sort(SortMark::Asc, |_, _| {}).filter(Some("customer_reference_number like 'EX%'".into()), |_, _| {}) } else { header };
        div().flex_none().h_full().w(rems(*width)).child(header)
    });
    let head = h_flex()
        .w_full()
        .h(rems(3.25))
        .bg(theme.table_head)
        .text_color(theme.table_head_foreground)
        .border_b_1()
        .border_color(theme.border)
        .child(number("#".into()))
        .child(pinned().child(ColumnHeader::new(at(id, "head-key", 0), "id", "bigint").pin(true, |_, _| {})))
        .child(div().relative().flex_1().min_w_0().h_full().overflow_hidden().child(h_flex().h_full().children(headers)).children(over));
    let rows = ROWS.iter().enumerate().map(|(row, values)| {
        let cells = COLUMNS.iter().enumerate().map(|(n, (_, _, width))| {
            // Changed: the status of rows 2 and 4; the rest is out of view.
            let look = (n == 1 && row % 2 == 1).then_some(EditLook::Ran);
            h_flex()
                .relative()
                .flex_none()
                .h_full()
                .w(rems(*width))
                .px_2()
                .items_center()
                .justify_end()
                .when_some(look.and_then(|l| l.ink(cx)), |c, ink| c.text_color(ink))
                .children(look.and_then(|l| l.wash(cx)))
                .child(values[n + 1])
        });
        h_flex()
            .w_full()
            .h(px(22.))
            .when(row % 2 == 1, |l| l.bg(theme.table_even))
            .child(number((row + 412).to_string().into()))
            .child(pinned().flex().items_center().justify_end().px_2().child(values[0]))
            .child(div().flex_1().min_w_0().h_full().overflow_hidden().child(h_flex().h_full().children(cells)))
    });
    let thumb = div().absolute().left(rems(NUMBER + KEY + 6.)).top(px(2.)).h(px(6.)).w(rems(9.)).rounded_full().bg(theme.muted_foreground.opacity(0.4));
    v_flex()
        .w_full()
        .overflow_hidden()
        .text_size(rems(0.8))
        .child(head)
        .children(rows)
        .child(div().relative().w_full().h(px(10.)).child(thumb))
        .into_any_element()
}

/// The line under the rows in edit mode.
fn under(id: &'static str, sides: Option<SideJumps>) -> AnyElement {
    h_flex()
        .w_full()
        .px_1()
        .py_0p5()
        .gap_2()
        .items_center()
        .child(IconButton::labelled(at(id, "add", 0), AppIcon::Add, "Add row"))
        .child(div().flex_1())
        .children(sides)
        .into_any_element()
}

fn tab(id: &'static str, width: f32, over: Option<EdgeJumps>, sides: Option<SideJumps>, cx: &App) -> AnyElement {
    v_flex().w(rems(width)).flex_none().overflow_hidden().border_1().border_color(cx.theme().border).child(grid(id, over, cx)).child(under(id, sides)).into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    let both = SideJumps::new("es-both-sides").left(1).right(2);
    let one = SideJumps::new("es-one-sides").right(1);
    let narrow = SideJumps::new("es-narrow-sides").left(1).right(2).narrow(true);
    let ends = EdgeJumps::new("es-ends-jumps").left(1).right(2);
    v_flex()
        .id(EDGE_SIDES.root)
        .w_full()
        .items_start()
        .bg(cx.theme().background)
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(1.2))
        .child(part("es-h-both", "Changes past both sides", tab("es-both", 56., None, Some(both), cx)))
        .child(part("es-h-one", "Only to the right", tab("es-one", 40., None, Some(one), cx)))
        .child(part("es-h-narrow", "Narrow", tab("es-narrow", 24., None, Some(narrow), cx)))
        .child(part("es-h-ends", "Compared: the ends of the header row", tab("es-ends", 40., Some(ends), None, cx)))
        .test_support()
        .into_any_element()
}
