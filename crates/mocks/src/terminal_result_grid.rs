//! Phase 25: a Terminal block whose result is the same grid as the query
//! tab's and the table tab's, edge to edge, instead of printed text. Under
//! the first line and the statement: a thin bar (the row count at the left,
//! Grid | Raw at the right) and the grid across the whole block width, no
//! inset, no surface around it: the column headers (name and type, marks on
//! hover) over the rows with their row numbers, numbers right-aligned.
//! Raw is today's printed result; the choice belongs to that one result: switching it never changes the other results of the terminal.
//!
//! Not here: the grid's own behaviour (sort, filter, pin, copy: the grid
//! component's), the other Show-as formats (CSV, JSON, Summary: the bar's ⋯),
//! the prompt and the commit bar.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, rems};
use jnana_ui::system::{ColumnHeader, SegmentedChoice};
use jnana_ui::{AppIcon, tabular_figures};

use crate::terminal_line::head_and_statement;
use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "a Terminal block's result (any statement that returns rows)", opens: "Raw by default; the grid is one click away", new: true },
    EntryPoint { place: "Terminal › Show as (today's bar)", opens: "Table becomes Grid; Raw, CSV, TSV, JSON, Summary stay", new: false },
];

pub const GRID: Board = Board {
    id: "terminal-result-grid",
    phase: "25",
    title: "Terminal tab: the result as the query tab's grid",
    note: "One block with the result drawn by the same grid as the query tab and the table tab, across the full width of the block (no inset and no surface around it; the block's own padding stops at the statement). Between the statement and the grid, a thin bar: the row count at the left, Grid | Raw at the right. Raw is the default (the user's later call): it prints the result as the engine's client does; the board draws a result switched to Grid. The choice belongs to that one result (its own Grid | Raw switch) and is kept with it: switching it changes only that result, never the others in the terminal; every new result starts as Raw. The grid keeps what it has everywhere: column names with their types, sort, filter and pin marks on hover, row numbers, numbers right-aligned in the figures face. \
           NEW (the user's call: no scrolling inside a block, it makes moving through the terminal hard): a result shows at most its first 10 rows, and a last line, \"Show all 14 rows\", ends it; clicking the line opens every row in place and the block simply grows, so the only scrolling is the terminal's own. The board shows both states: the block as it arrives (10 of 14 rows, the line under them) and the same block after the click (all 14, no line). The limit is the same in Raw: the first 10 lines, then the same line. \
           Decisions for approval: (1) Raw is the default for any statement that returns rows; a statement with no rows (UPDATE without RETURNING, DDL) keeps its one line of text; (2) a result of 10 rows or fewer has no line at all; (3) after \"Show all\" there is no line to fold the rows back (say if you want one, e.g. \"Show first 10\"); (4) in a narrow tab the grid scrolls sideways as it does in the query tab (sideways only, never up and down); (5) the Show as menu keeps CSV, TSV, JSON and Summary behind the bar's ⋯ (not drawn here).",
    entry_points: OPENS,
    size: (760., 1000.),
    root: "terminal-result-grid",
    render: grid,
};

/// Column name, type, width in rem, right-aligned.
const COLUMNS: [(&str, &str, f32, bool); 3] = [("id", "bigint", 7., true), ("status", "text", 9., false), ("amount", "numeric(8,2)", 9., true)];
const ROWS: [[&str; 3]; 14] = [
    ["1042", "closed", "12.50"],
    ["1043", "closed", "8.00"],
    ["1051", "closed", "19.99"],
    ["1058", "closed", "4.25"],
    ["1060", "closed", "31.00"],
    ["1064", "closed", "7.75"],
    ["1071", "closed", "22.40"],
    ["1075", "closed", "5.00"],
    ["1082", "closed", "14.10"],
    ["1090", "closed", "9.99"],
    ["1093", "closed", "18.30"],
    ["1101", "closed", "6.60"],
    ["1107", "closed", "27.80"],
    ["1112", "closed", "3.45"],
];
/// Rows a block shows before "Show all".
const LIMIT: usize = 10;
/// The row-number column's width.
const NUMBERS_REMS: f32 = 2.5;

/// The grid of a block: `id` names its parts; `expanded` shows every row,
/// otherwise the first [`LIMIT`] and, under them, the "Show all" line.
fn grid_view(id: &'static str, expanded: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let total = ROWS.len();
    let shown = if expanded { total } else { LIMIT };
    let header = h_flex()
        .w_full()
        .border_t_1()
        .border_b_1()
        .border_color(theme.border)
        .bg(theme.title_bar)
        .child(div().flex_none().w(rems(NUMBERS_REMS)))
        .children(COLUMNS.iter().map(|(name, ty, width, _)| div().flex_none().w(rems(*width)).child(ColumnHeader::new(format!("{id}-col-{name}"), *name, *ty))));
    let body = v_flex().w_full().children(ROWS.iter().take(shown).enumerate().map(|(i, row)| {
        h_flex()
            .w_full()
            .border_b_1()
            .border_color(theme.border)
            .font_family(theme.mono_font_family.clone())
            .text_size(theme.mono_font_size)
            .font_features(tabular_figures())
            .child(div().flex_none().w(rems(NUMBERS_REMS)).flex().justify_end().px_2().py(rems(0.3)).text_color(theme.muted_foreground).child(format!("{}", i + 1)))
            .children(COLUMNS.iter().enumerate().map(|(c, (_, _, width, right))| {
                let cell = div().flex_none().w(rems(*width)).px_3().py(rems(0.3)).text_color(theme.foreground);
                (if *right { cell.flex().justify_end() } else { cell }).child(row[c])
            }))
    }));
    // The line that ends a limited result: it spans the block, sits on the
    // text line, and a click opens every row in place (no scrolling).
    let more = (!expanded).then(|| {
        let hidden = total - LIMIT;
        h_flex()
            .id(SharedString::from(format!("{id}-more")))
            .test_support()
            .role(Role::Label)
            .aria_label(format!("Show all {total} rows ({hidden} more)"))
            .w_full()
            .items_center()
            .gap_1p5()
            .px_4()
            .py(rems(0.3))
            .border_b_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(Icon::new(AppIcon::Expanded).small())
            .child(format!("Show all {total} rows"))
    });
    let label = if expanded { format!("Result grid, all {total} rows, columns id, status, amount") } else { format!("Result grid, first {LIMIT} of {total} rows, columns id, status, amount") };
    v_flex().id(SharedString::from(format!("{id}-grid"))).test_support().role(Role::Label).aria_label(label).w_full().child(header).child(body).children(more).into_any_element()
}

fn bar(id: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let total = ROWS.len();
    h_flex()
        .id(SharedString::from(format!("{id}-bar")))
        .test_support()
        .role(Role::Label)
        .aria_label(format!("Result bar: {total} rows, shown as Grid"))
        .w_full()
        .items_center()
        .justify_between()
        .px_4()
        .py_1()
        .child(div().id(SharedString::from(format!("{id}-count"))).test_support().role(Role::Label).aria_label(format!("{total} rows")).text_xs().text_color(theme.muted_foreground).child(format!("{total} rows")))
        .child(SegmentedChoice::new(format!("{id}-show-as"), 0, |_, _, _| {}).option("Grid").option("Raw"))
        .into_any_element()
}

/// One block: its head and statement, the bar and the grid, `expanded` or not.
fn block(id: &'static str, block_id: &'static str, expanded: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (first, statement) = head_and_statement(block_id, cx);
    v_flex()
        .w_full()
        .child(
            v_flex()
                .id(SharedString::from(format!("{id}-head")))
                .test_support()
                .role(Role::Label)
                .aria_label("Block: Close small refunds, then its statement")
                .w_full()
                .px_4()
                .pt(rems(0.6667))
                .gap(rems(0.2667))
                .border_t_1()
                .border_color(theme.border)
                .child(first)
                .child(statement),
        )
        .child(bar(id, cx))
        .child(grid_view(id, expanded, cx))
        .into_any_element()
}

/// Two states of the same block, one above the other: as it arrives (the
/// first ten rows, then the "Show all" line) and after that line is clicked
/// (every row, in place).
fn grid(_: &mut Window, cx: &mut App) -> AnyElement {
    v_flex().id(GRID.root).w_full().child(block("trg", "trg-block", false, cx)).child(div().h(rems(1.5))).child(block("trg-all", "trg-all-block", true, cx)).into_any_element()
}
