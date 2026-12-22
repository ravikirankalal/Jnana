//! The Terminal tab: a result with no rows keeps its grid header, and the
//! row under the header says "No results found", centred (board
//! `terminal-zero-row`, 22 Dec 2026, the user's direction after the
//! one-line bar was turned down).
//!
//! What is claimed as the design is the message row: one quiet line, centred
//! on the block's width, halfway between the header and the next block. The grid's header above it is
//! the real grid (`jnana_query::ResultsGrid` in the kit's `DataTable`),
//! mounted with zero rows exactly as the terminal mounts it. Everything
//! else is openly meta scaffolding with the real words, drawn as inline
//! empty states (an icon and "(unchanged)") so it never looks like the
//! screen: the block's head and statement, the result bar ("0 rows",
//! Grid | Raw), a neighbour's grid and the Raw printed result.
//!
//! Not here: the block head and the result bar (`crates/terminal`,
//! unchanged), the grid and its header (the query crate's), the printed
//! result, and a write that affects 0 rows.

use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{Sizable as _, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_db::{Column, ResultSet};
use jnana_query::ResultsGrid;
use jnana_ui::AppIcon;
use jnana_ui::system::{Caption, EmptyState, SectionHeader, divider};

use crate::{Board, EntryPoint};

pub const ZERO_ROW: Board = Board {
    id: "terminal-zero-row",
    phase: "25",
    title: "Terminal tab: a result with no rows",
    note: "A statement that returns columns but no rows keeps today's shape: the result bar (\"0 rows\", Grid | Raw) and the grid's header row across the block. What changes is under the header, where the rows would be: one row with one message, centred, \"No results found\". Nothing else about the block changes. \
           What is the design here: the message row, drawn as it will be (the plain muted line, centred). The header above it is shown, and it is the real thing: the app's results grid (jnana_query::ResultsGrid in the kit's DataTable) mounted with zero rows, set up as the terminal sets up a block's grid and sized, as the terminal sizes it, to the header alone (2.5 rem); its setup is a copy of crates/app/src/terminal_grid.rs, and the planned board-vs-screen comparison would catch a drift between the two. The grid's own \"No rows\" body (an icon over the words) is switched off here (set_empty_state(false), which the terminal's grid will make too), because the terminal draws its own centred \"No results found\" row below the box. The code keeps the grid mounted for a zero-row result as today. The 14-column header scrolls sideways as the grid does. Everything else is openly meta scaffolding with its real words, drawn as inline empty states with an icon and \"(unchanged)\" so it can't be taken for the screen: each block's head and statement, the result bar, a neighbour's grid, the Raw printed result (in Raw there is no grid header, only the printed result). \
           Decisions for approval: \
           (1) The row is one line in the muted colour, 12 px, no icon, no surface, no hairline of its own, with the same space above it (from the header's bottom line) as below it (to the next block's hairline), 0.75 rem each: it reads as the line where the rows would be, not as a card or an illustration. In the terminal the space below is the block's own bottom padding, so the row adds only the space above. One message, no hint after it (the user asked for one message; the head's outcome icon already says the statement ran). \
           (2) It is centred on the block's visible width, not on the grid's full width: with 14 columns (and in the 430 px tab) the header scrolls sideways, but the message stays in view and does not scroll with it. \
           (3) In Raw there is no message row: the printed result already ends \"(0 rows)\", as the engine's client prints it. \
           (4) The query tab and the table tab say \"No rows\" in the same place (under the grid's header: \"No rows\" / \"The query ran and matched nothing. The columns it would return are above.\"; the table tab \"orders is empty\" or \"No rows match these filters\"). The terminal's words are the user's, \"No results found\"; decide whether the tabs should share one wording. \
           (5) A write that affects 0 rows (UPDATE 0) has no columns and keeps its own line in the engine client's words; not drawn, unchanged. \
           Rejected: the one-line bar (\"No rows · 3 columns: id, status, amount\", the bar alone): the user preferred to keep the grid's shape, so a zero-row result looks like every other result with its header, and only its body says it is empty. \
           For the code: the grid is still mounted for 0 rows, but its box is sized to 0 rows today (header only), which is why nothing showed under the header; the terminal adds the message's line and the space above it, drawn outside the grid's sideways scroll. Open in grid shows the query tab's own \"No rows\" under the same header. \
           Open question for the user: a transcript could find text in results; not part of this change. Today the terminal's only search is ⌃R over History (statements, their names and tables), never result text, so nothing here changes what can be found.",
    entry_points: &[
        EntryPoint { place: "your statement in a terminal (⌘↵, ⌘⇧↵) that returns no rows", opens: "the block with the header and the message row", new: false },
        EntryPoint { place: "an agent's statement in its terminal that returns no rows", opens: "its block with the header and the message row", new: false },
        EntryPoint { place: "a saved transcript reopened", opens: "its zero-row blocks the same way", new: false },
        EntryPoint { place: "the bar's Grid | Raw", opens: "Raw: the printed header, rule and (0 rows), no message row; Grid: the header and the message row", new: false },
        EntryPoint { place: "Show as by name, or an agent's show_as", opens: "the same; CSV, JSON or Summary of the empty result as today", new: false },
        EntryPoint { place: "the block's Copy and Export", opens: "the header line only, as today", new: false },
        EntryPoint { place: "the block's Open in grid", opens: "the query tab's grid with its own \"No rows\" under the header", new: false },
        EntryPoint { place: "⌃R History search", opens: "finds the statement, never its result (unchanged)", new: false },
    ],
    size: (760., 1500.),
    root: "terminal-zero-row",
    render: zero_row,
};

/// The block's inset, the terminal's (1 rem each side).
const INSET: f32 = 1.;
/// The space above and below the message: a terminal block's bottom padding,
/// which is the space below it in the app (a board's block has none).
const SPACE: f32 = 0.75;

/// A part of the block this change leaves as it is: openly meta, with the
/// words it carries.
fn unchanged(id: &'static str, icon: AppIcon, what: &'static str, words: &'static str) -> AnyElement {
    div().w_full().px(rems(INSET)).child(EmptyState::new(id, icon, what).description(words).inline()).into_any_element()
}

/// The design: the row under the header, one message, centred on the
/// block's width, with equal space above and below.
fn message_row(id: &'static str) -> AnyElement {
    div().w_full().py(rems(SPACE)).flex().justify_center().child(Caption::new(id, "No results found")).into_any_element()
}

fn head(id: &'static str, words: &'static str) -> AnyElement {
    unchanged(id, AppIcon::Terminal, "Block head and statement (unchanged)", words)
}

fn bar(id: &'static str, raw: bool) -> AnyElement {
    unchanged(id, AppIcon::Format, "Result bar (unchanged)", if raw { "0 rows · Grid | Raw, Raw chosen" } else { "0 rows · Grid | Raw, Grid chosen" })
}

/// The header's height, the terminal's: two lines, the name and its type.
const HEADER: f32 = 2.5;

/// The real grid with `columns` and no rows, set up as the terminal sets up
/// a block's grid, in a box exactly the header's height (the terminal sizes
/// a block's grid box to the rows it shows: none). The table's setup is a
/// copy of `crates/app/src/terminal_grid.rs` (`init`'s factory), plus
/// `set_empty_state(false)`, which that factory makes too once it adopts
/// this board; keep the two the same. The planned board-vs-screen
/// comparison would catch a drift.
fn header(id: &'static str, columns: &'static [(&'static str, &'static str)], window: &mut Window, cx: &mut App) -> AnyElement {
    let table = window.use_keyed_state(SharedString::from(id), cx, |window, cx| {
        let rows = ResultSet { columns: columns.iter().map(|(name, ty)| Column::new(*name, *ty)).collect(), cells: Vec::new(), truncated: false };
        let mut grid = ResultsGrid::new(rows, window, cx);
        // The grid's own "No rows" body (an icon over the words) is off: the
        // terminal draws its own centred "No results found" row below the box.
        grid.set_empty_state(false);
        TableState::new(grid, window, cx).cell_selectable(true).row_selectable(true).row_header(false).col_selectable(false).sortable(true)
    });
    let height = rems(HEADER).to_pixels(window.rem_size());
    div()
        .id(SharedString::from(format!("{id}-box")))
        .w_full()
        .h(rems(HEADER))
        .overflow_hidden()
        .child(DataTable::new(&table).small().stripe(false).bordered(false).header_row_height(height).accessibility_label("Result grid"))
        .into_any_element()
}

fn block(parts: Vec<AnyElement>) -> AnyElement {
    v_flex().w_full().gap_1().child(divider("")).children(parts).into_any_element()
}

const REFUNDS_HEAD: &str = "your mark · Find refunds over 500 · 18:42:07 · 6 ms · Read icon — over SELECT id, status, amount FROM refunds WHERE amount > 500;";
const REFUNDS_COLUMNS: &[(&str, &str)] = &[("id", "bigint"), ("status", "text"), ("amount", "numeric(8,2)")];
const ORDERS_HEAD: &str = "LedgerBot's mark · Look for orders on hold, to check nothing is stuck · 18:43:15 · 9 ms · Read icon — over SELECT * FROM orders WHERE status = 'held';";
const ORDERS_COLUMNS: &[(&str, &str)] = &[
    ("id", "bigint"),
    ("customer_id", "bigint"),
    ("status", "text"),
    ("placed_at", "timestamptz"),
    ("shipped_at", "timestamptz"),
    ("total", "numeric(10,2)"),
    ("currency", "char(3)"),
    ("channel", "text"),
    ("warehouse_id", "integer"),
    ("hold_reason", "text"),
    ("held_by", "text"),
    ("held_at", "timestamptz"),
    ("notes", "text"),
    ("updated_at", "timestamptz"),
];

/// The ids of one zero-row block's parts.
struct Ids {
    head: &'static str,
    bar: &'static str,
    header: &'static str,
    message: &'static str,
}

/// A zero-row block: the meta head and bar, then the real grid header with
/// the message row flush under it.
fn zero_block(ids: Ids, head_words: &'static str, columns: &'static [(&'static str, &'static str)], window: &mut Window, cx: &mut App) -> AnyElement {
    block(vec![
        head(ids.head, head_words),
        bar(ids.bar, false),
        v_flex().w_full().child(header(ids.header, columns, window, cx)).child(message_row(ids.message)).into_any_element(),
    ])
}

fn neighbour(head_id: &'static str, words: &'static str, bar_id: &'static str, grid_id: &'static str) -> AnyElement {
    block(vec![
        head(head_id, words),
        unchanged(bar_id, AppIcon::Format, "Result bar (unchanged)", "14 rows · Grid | Raw, Grid chosen"),
        unchanged(grid_id, AppIcon::Table, "The grid (unchanged)", "Its header, its first 10 of 14 rows, then \"Show all 14 rows\", as today."),
    ])
}

fn zero_row(window: &mut Window, cx: &mut App) -> AnyElement {
    let ids = |head, bar, header, message| Ids { head, bar, header, message };
    let zero = zero_block(ids("tzr-zero-head", "tzr-zero-bar", "tzr-zero-header", "tzr-zero-message"), REFUNDS_HEAD, REFUNDS_COLUMNS, window, cx);
    let agent = zero_block(ids("tzr-agent-head", "tzr-agent-bar", "tzr-agent-header", "tzr-agent-message"), ORDERS_HEAD, ORDERS_COLUMNS, window, cx);
    let narrow = zero_block(ids("tzr-narrow-head", "tzr-narrow-bar", "tzr-narrow-header", "tzr-narrow-message"), REFUNDS_HEAD, REFUNDS_COLUMNS, window, cx);
    let narrow_agent =
        zero_block(ids("tzr-narrow-agent-head", "tzr-narrow-agent-bar", "tzr-narrow-agent-header", "tzr-narrow-agent-message"), ORDERS_HEAD, ORDERS_COLUMNS, window, cx);
    v_flex()
        .id(ZERO_ROW.root)
        .w_full()
        .pb(rems(1.))
        .child(SectionHeader::new("tzr-s1", "Board state 1: in a terminal, between two results").meta("Grid"))
        .child(neighbour(
            "tzr-before-head",
            "your mark · Closed refunds · 18:41:50 · 8 ms · Read icon — over SELECT id, status, amount FROM refunds WHERE status = 'closed';",
            "tzr-before-bar",
            "tzr-before-grid",
        ))
        .child(zero)
        .child(neighbour(
            "tzr-after-head",
            "your mark · Open refunds · 18:42:31 · 7 ms · Read icon — over SELECT id, status, amount FROM refunds WHERE status = 'open';",
            "tzr-after-bar",
            "tzr-after-grid",
        ))
        .child(SectionHeader::new("tzr-s2", "Board state 2: an agent's statement, 14 columns").meta("Grid"))
        .child(agent)
        .child(SectionHeader::new("tzr-s3", "Board state 3: the zero-row block in Raw").meta("Raw: no message row"))
        .child(block(vec![
            head("tzr-raw-head", REFUNDS_HEAD),
            bar("tzr-raw-bar", true),
            unchanged("tzr-raw-printed", AppIcon::Format, "The printed result (unchanged)", "the header \" id | status | amount\" · the rule · \"(0 rows)\""),
        ]))
        .child(SectionHeader::new("tzr-s4", "Board state 4: a 430 px tab").meta("Grid"))
        .child(
            div()
                .w(rems(28.6667))
                .child(narrow)
                .child(narrow_agent),
        )
        .test_support()
        .into_any_element()
}
