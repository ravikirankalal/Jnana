//! Phase 25: a Terminal block whose result is the same grid as the query
//! tab's and the table tab's, edge to edge, instead of printed text. Under
//! the first line and the statement: a thin bar (the row count at the left,
//! Grid | Raw at the right) and the grid across the whole block width, no
//! inset, no surface around it: the column headers (name and type, marks on
//! hover) over the rows with their row numbers, numbers right-aligned.
//! Raw is today's printed result; the choice is remembered per terminal.
//!
//! Not here: the grid's own behaviour (sort, filter, pin, copy: the grid
//! component's), the other Show-as formats (CSV, JSON, Summary: the bar's ⋯),
//! the prompt and the commit bar.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, Window, div, rems};
use jnana_ui::system::{ColumnHeader, SegmentedChoice};
use jnana_ui::tabular_figures;

use crate::terminal_line::head_and_statement;
use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "a Terminal block's result (any statement that returns rows)", opens: "the grid by default; Raw is one click away", new: true },
    EntryPoint { place: "Terminal › Show as (today's bar)", opens: "Table becomes Grid; Raw, CSV, TSV, JSON, Summary stay", new: false },
];

pub const GRID: Board = Board {
    id: "terminal-result-grid",
    phase: "25",
    title: "Terminal tab: the result as the query tab's grid",
    note: "One block with the result drawn by the same grid as the query tab and the table tab, across the full width of the block (no inset and no surface around it; the block's own padding stops at the statement). Between the statement and the grid, a thin bar: the row count at the left, Grid | Raw at the right. Grid is the default; Raw prints the result as the engine's client does, as today. The choice is remembered per terminal. The grid keeps what it has everywhere: column names with their types, sort, filter and pin marks on hover, row numbers, numbers right-aligned in the figures face. \
           Decisions for approval: (1) the grid is the default for any statement that returns rows; a statement with no rows (UPDATE without RETURNING, DDL) keeps its one line of text; (2) in a narrow tab the grid scrolls sideways as it does in the query tab; (3) the Show as menu keeps CSV, TSV, JSON and Summary behind the bar's ⋯ (not drawn here).",
    entry_points: OPENS,
    size: (760., 420.),
    root: "terminal-result-grid",
    render: grid,
};

/// Column name, type, width in rem, right-aligned.
const COLUMNS: [(&str, &str, f32, bool); 3] = [("id", "bigint", 7., true), ("status", "text", 9., false), ("amount", "numeric(8,2)", 9., true)];
const ROWS: [[&str; 3]; 3] = [["1042", "closed", "12.50"], ["1043", "closed", "8.00"], ["1051", "closed", "19.99"]];
/// The row-number column's width.
const NUMBERS_REMS: f32 = 2.5;

fn grid_view(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let header = h_flex()
        .w_full()
        .border_t_1()
        .border_b_1()
        .border_color(theme.border)
        .bg(theme.title_bar)
        .child(div().flex_none().w(rems(NUMBERS_REMS)))
        .children(COLUMNS.iter().map(|(name, ty, width, _)| div().flex_none().w(rems(*width)).child(ColumnHeader::new(format!("trg-col-{name}"), *name, *ty))));
    let body = v_flex().w_full().children(ROWS.iter().enumerate().map(|(i, row)| {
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
    v_flex().id("trg-grid").test_support().role(Role::Label).aria_label("Result grid, 3 rows, columns id, status, amount").w_full().child(header).child(body).into_any_element()
}

fn bar(cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .id("trg-bar")
        .test_support()
        .role(Role::Label)
        .aria_label("Result bar: 3 rows, shown as Grid")
        .w_full()
        .items_center()
        .justify_between()
        .px_4()
        .py_1()
        .child(div().id("trg-count").test_support().role(Role::Label).aria_label("3 rows").text_xs().text_color(theme.muted_foreground).child("3 rows"))
        .child(SegmentedChoice::new("trg-show-as", 0, |_, _, _| {}).option("Grid").option("Raw"))
        .into_any_element()
}

fn grid(_: &mut Window, cx: &mut App) -> AnyElement {
    let theme = cx.theme();
    let (first, statement) = head_and_statement("trg-block", cx);
    v_flex()
        .id(GRID.root)
        .w_full()
        .child(
            v_flex()
                .id("trg-head")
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
        .child(bar(cx))
        .child(grid_view(cx))
        .into_any_element()
}
