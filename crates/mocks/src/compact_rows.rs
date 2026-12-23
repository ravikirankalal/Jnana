//! Compact result rows (board `compact-rows`): a long result, and every
//! result in Activity, drawn with shorter rows so more of them show at once.
//! Two heights to choose from, A (26 px) and B (22 px), beside today's 30 px.
//!
//! Design: no new colour, type or control. The one idea is the comparison
//! itself: frames of one height side by side, so the gain is read as rows.
//! Headers keep their height; only the body rows change.
//!
//! Every grid is the app's (`jnana_query::ResultsGrid` in the kit's
//! `DataTable`), so what does not fit shows as it would, not as drawn by
//! hand. Neither height is in the app yet: the delegate's padding is still
//! the small table's on tinted cells, and B is the kit's custom size, which
//! brings the medium size's 4/8 padding.
//!
//! Not here: the grid (the query crate), Activity's blocks
//! (`jnana_ui::system`), the Terminal tab (the same mounted grid as
//! Activity, so it would look the same).

use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{Sizable as _, Size, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_db::sql::TableRef;
use jnana_db::{Column, ResultSet};
use jnana_query::{EditSession, ResultsGrid};
use jnana_ui::system::{Caption, LogBlock, MarkKind, SectionHeader};

use crate::{Board, EntryPoint};

pub const COMPACT_ROWS: Board = Board {
    id: "compact-rows",
    phase: "29",
    title: "Compact rows for long results and for Activity",
    note: "Today every result row is 30 px. A is 26 px, the kit's own xsmall size; B is 22 px. Headers keep their height. The row counts are the frame's body (660 px) over the row height: 22 today, 25 with A, 30 with B. \
           Rule proposed: a result whose first rows are more than 50 is compact. It is decided once, when those rows arrive (the first chunk is up to 100 rows), and nothing afterwards changes it: not Load more, more streamed chunks, a sort or a local filter, so no row moves under the pointer. A table tab's Load more follows a full page of 100, so it is already compact by then. A new run, refresh or server filter decides again. 50 and not 100: at 50 rows today's grid already scrolls more than twice over, and a full page is exactly 100, a brittle edge. Activity's results are compact whatever their count, at the same one height; the 5 shown rows stay 5. No preference for now. \
           What does not fit. A: text cells shrink from 13 px to 11 px (the kit's xsmall text), below the 12 px numbers beside them. B: the cell editor's 24 px field is cut by the 21 px inside the row; text cells have 13 px of height inside the kit's 4 px top and bottom padding, too little for a 19 px line; and the row is a 22 px pointer target, under the usual 24 px. In both, a tinted cell (edited, find hit) still pads by the small table's 6 px, so its text sits 2 px off its column; the app change fixes that. \
           From the top: a 120-row result; the cell states (selected, two picked rows, a marked row, an edited cell, a cell being typed into); an 8-row result, unchanged; Activity with 5 rows shown; Activity with Show all open.",
    entry_points: &[
        EntryPoint { place: "no place: automatic when a result's first rows are more than 50 (query and table tabs)", opens: "the same grid with compact rows", new: false },
        EntryPoint { place: "no place: every result in a tab's Activity (and the Terminal tab, if confirmed)", opens: "compact rows, whatever the count", new: false },
    ],
    size: (1920., 2700.),
    root: "compact-rows",
    render,
};

/// A row height: today's, and the two on offer. Long results and Activity
/// take the same one.
#[derive(Clone, Copy)]
enum Rows {
    Today,
    A,
    B,
}

impl Rows {
    const ALL: [Self; 3] = [Self::Today, Self::A, Self::B];

    fn key(self) -> &'static str {
        match self {
            Self::Today => "now",
            Self::A => "a",
            Self::B => "b",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Today => "Today, 30 px",
            Self::A => "A, 26 px",
            Self::B => "B, 22 px",
        }
    }

    fn height(self) -> f32 {
        match self {
            Self::Today => 30.,
            Self::A => 26.,
            Self::B => 22.,
        }
    }

    fn size(self) -> Size {
        match self {
            Self::Today => Size::Small,
            Self::A => Size::XSmall,
            Self::B => Size::Size(px(self.height())),
        }
    }
}

/// A query tab's header without types, at the 15 px rem.
const HEADER: f32 = 30.;
/// The body of the tall frames.
const BODY: f32 = 660.;
/// One frame's width; three stand side by side.
const WIDTH: f32 = 620.;

const ORDERS: &[(&str, &str)] = &[("id", "bigint"), ("placed_at", "timestamptz"), ("status", "text"), ("total", "numeric(10,2)"), ("note", "text")];
const SUMMARY: &[(&str, &str)] = &[("id", "bigint"), ("status", "text"), ("total", "numeric(10,2)")];

const STATUSES: [&str; 5] = ["paid", "shipped", "held", "refunded", "pending"];
const NOTES: [&str; 3] = ["gift wrap", "call before delivery", "leave at the desk"];
const LONG_NOTE: &str = "Customer asked for the parcel to be held at the depot until Friday and released only against the order email";

/// The `column` of made-up order `row`; `None` is NULL.
fn value(column: &str, row: usize) -> Option<String> {
    match column {
        "id" => Some((5001 + row * 3).to_string()),
        "placed_at" => Some(format!("2026-11-{:02} {:02}:{:02}:07+00", 1 + row / 9, 8 + row % 11, (row * 7) % 60)),
        "status" => Some(STATUSES[row % STATUSES.len()].to_string()),
        "total" => Some(format!("{}.{:02}", 12 + (row * 37) % 480, (row * 29) % 100)),
        _ if row == 2 => Some(LONG_NOTE.to_string()),
        _ if row % 4 == 1 => None,
        _ => Some(NOTES[row % NOTES.len()].to_string()),
    }
}

fn orders(columns: &[(&str, &str)], rows: usize) -> ResultSet {
    let cells = (0..rows).flat_map(|row| columns.iter().map(move |(name, _)| value(name, row).map(Into::into))).collect();
    ResultSet { columns: columns.iter().map(|(name, ty)| Column::new(*name, *ty)).collect(), cells, truncated: false }
}

/// The real grid of `rows` rows at `density`, filling its box, with a
/// `header` this tall. `states` puts it in edit mode with every cell state.
fn grid(id: SharedString, density: Rows, columns: &'static [(&'static str, &'static str)], rows: usize, header: Pixels, states: bool, window: &mut Window, cx: &mut App) -> AnyElement {
    // Each grid under its own id: the kit's table always calls itself "table".
    let boxed = SharedString::from(format!("{id}-box"));
    let table = window.use_keyed_state(id, cx, |window, cx| {
        let mut grid = ResultsGrid::new(orders(columns, rows), window, cx);
        if states {
            grid.set_edit_session(Some(EditSession::new(TableRef::new("public", "orders"), vec![0])));
            // Two picked rows: a click, then ⌘-click.
            grid.click_row(2, false, false);
            grid.click_row(3, false, true);
            grid.set_marked(&[4]);
            grid.set_cell_value(5, 2, Some("shipped".into()));
        }
        let mut table = TableState::new(grid, window, cx).cell_selectable(true).row_selectable(true).row_header(false).col_selectable(false).sortable(true);
        if states {
            // Edit mode leads with the row number and the checkbox.
            table.set_selected_cell(1, 4, cx);
            table.delegate_mut().begin_edit(6, 5, window, cx);
            // Only one field can hold the focus, and a blur ends the edit:
            // let go before any of them is drawn, so all three stay open.
            window.blur(cx);
        }
        table
    });
    let element = DataTable::new(&table).with_size(density.size()).stripe(false).bordered(false).header_row_height(header).accessibility_label("Result grid");
    div()
        .id(boxed)
        .size_full()
        // The kit's custom size sets no text size of its own.
        .when(matches!(density, Rows::B), |this| this.text_xs())
        .child(element)
        .into_any_element()
}

/// A query tab's grid in a box of `height` px.
fn framed(part: &str, density: Rows, rows: usize, height: f32, states: bool, window: &mut Window, cx: &mut App) -> AnyElement {
    let id = SharedString::from(format!("cr-{part}-{}", density.key()));
    let grid = grid(id, density, ORDERS, rows, px(HEADER), states, window, cx);
    div().w_full().h(px(height)).overflow_hidden().child(grid).into_any_element()
}

/// One column of a comparison: its heading over its content.
fn column(part: &str, density: Rows, meta: String, content: AnyElement) -> AnyElement {
    let id = SharedString::from(format!("cr-{part}-{}-head", density.key()));
    v_flex().flex_none().w(px(WIDTH)).child(SectionHeader::new(id, density.name()).meta(meta)).child(content).into_any_element()
}

fn side_by_side(columns: Vec<AnyElement>) -> AnyElement {
    h_flex().w_full().items_start().gap(rems(1.)).px(rems(1.)).children(columns).into_any_element()
}

/// 120 rows in frames of one height.
fn long(window: &mut Window, cx: &mut App) -> AnyElement {
    let columns = Rows::ALL
        .into_iter()
        .map(|d| {
            let meta = format!("{} whole rows of 120", (BODY / d.height()) as usize);
            column("long", d, meta, framed("long", d, 120, HEADER + BODY, false, window, cx))
        })
        .collect();
    side_by_side(columns)
}

/// The same eight rows in edit mode, with every state a row or cell takes.
fn states(window: &mut Window, cx: &mut App) -> AnyElement {
    let columns = Rows::ALL.into_iter().map(|d| column("states", d, "8 rows, edit mode".into(), framed("states", d, 8, HEADER + 8. * 30., true, window, cx))).collect();
    side_by_side(columns)
}

/// An Activity block showing `shown` rows of `total`, its box sized as the
/// app sizes a block's grid: the one-line header and the rows.
fn block(part: &str, density: Rows, shown: usize, total: usize, window: &mut Window, cx: &mut App) -> LogBlock {
    let id = SharedString::from(format!("cr-{part}-{}", density.key()));
    let header = rems(jnana_ui::system::UNIT_ROW).to_pixels(window.rem_size());
    let height = header + px(density.height()) * shown as f32;
    let grid = grid(SharedString::from(format!("{id}-grid")), density, SUMMARY, shown, header, false, window, cx);
    LogBlock::new(id, "SELECT id, status, total FROM orders ORDER BY placed_at;")
        .name("Orders by date")
        .finished("18:41:02")
        .took("9 ms")
        .outcome(MarkKind::Read, "Read")
        .rows(total, false, |_, _, _| {})
        .grid(format!("Result grid, {shown} of {total} rows"), height, grid)
}

/// How much shorter a grid of `rows` rows is than today's, in words.
fn shorter(density: Rows, rows: usize) -> String {
    match density {
        Rows::Today => format!("{rows} rows shown"),
        _ => format!("{} px shorter", (Rows::Today.height() - density.height()) as usize * rows),
    }
}

fn folded(window: &mut Window, cx: &mut App) -> AnyElement {
    let columns = Rows::ALL
        .into_iter()
        .map(|d| {
            let block = block("folded", d, 5, 120, window, cx).row_limit(5).show_all(120, true, |_, _, _| {});
            column("folded", d, shorter(d, 5), block.into_any_element())
        })
        .collect();
    side_by_side(columns)
}

fn opened(window: &mut Window, cx: &mut App) -> AnyElement {
    let columns = Rows::ALL
        .into_iter()
        .map(|d| {
            let block = block("opened", d, 20, 20, window, cx).row_limit(5).show_less(|_, _, _| {});
            column("opened", d, shorter(d, 20), block.into_any_element())
        })
        .collect();
    side_by_side(columns)
}

fn title(id: &'static str, words: &'static str, caption_id: &'static str, caption: &'static str) -> AnyElement {
    v_flex()
        .w_full()
        .pt(rems(1.))
        .child(SectionHeader::new(id, words).large())
        .child(div().px(rems(1.)).child(Caption::new(caption_id, caption)))
        .into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let long = long(window, cx);
    let states = states(window, cx);
    let short = side_by_side(vec![column("short", Rows::Today, "8 rows: not compact".into(), framed("short", Rows::Today, 8, HEADER + 8. * 30., false, window, cx))]);
    let folded = folded(window, cx);
    let opened = opened(window, cx);
    v_flex()
        .id(COMPACT_ROWS.root)
        .w_full()
        .pb(rems(1.))
        .child(title("cr-s1", "A long result", "cr-c1", "Query and table tabs, frames of one height."))
        .child(long)
        .child(title("cr-s2", "Cell states", "cr-c2", "Selected (row 2), picked (rows 3 and 4), marked (row 5), edited (row 6), being typed into (row 7)."))
        .child(states)
        .child(title("cr-s3", "A short result", "cr-c3", "50 rows or fewer keep today's rows."))
        .child(short)
        .child(title("cr-s4", "Activity, 5 rows shown", "cr-c4", "Always compact."))
        .child(folded)
        .child(title("cr-s5", "Activity, Show all", "cr-c5", "20 rows, all open."))
        .child(opened)
        .test_support()
        .into_any_element()
}
