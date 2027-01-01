//! Board `table-query-bar`: a table tab's query and its controls on one line,
//! above the output tabs (the user: "I want to convert query container from 2
//! rows to 1 single row … The first history icon, then the text query left
//! aligned, and then filter button, limit button and run button right
//! aligned. Copy button is not required").
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The query has the editor's SQL colours; the accent is
//!   on Run and on the number of conditions; the warning dot for "not yet run".
//! - Type: the query in the code face, 12.5 px.
//! - Layout: one line, always as high: Views, the query, Filter, Limit, Run.
//! - One idea: the query is the line. It says what filters, sorts and limits
//!   the rows, so nothing beside it says it again.
//!
//! Reviewed against the defaults it could fall into: chips squeezed between
//! the query and the buttons repeat the WHERE next to it and leave no room for
//! either; an arrow always standing at the query's end is a mark for the rare
//! case; a query that opens in the line itself would move the buttons.
//!
//! Not here: the line (`jnana_ui::system::QueryBar`), what else is set
//! (`SetLine`), the tab row and the line under the rows; the grid is the query
//! crate's, and so are the filter popover's rows, drawn here.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, rems,
};
use jnana_ui::AppIcon;
use jnana_ui::system::{BottomLine, Chip, IconButton, LoadingRow, LogBlock, MarkKind, Paging, QueryBar, ResultItem, ResultStrip, SectionHeader, SegmentedChoice, SetLine};

use crate::edit_flow::{self, State};
use crate::result_activity::grid;
use crate::{Board, EntryPoint};

pub const TABLE_QUERY_BAR: Board = Board {
    id: "table-query-bar",
    phase: "42",
    title: "A table tab's query on one line",
    note: "Views, the query, Filter, Limit, Run. Filter carries the number of conditions; they, the sort, the grouping and hidden columns are removed in its popover. A cut query opens under the line: its arrow shows under the pointer. Narrow, the query gives way, then the words on the buttons.",
    entry_points: &[
        EntryPoint { place: "the query", opens: "nothing: it is read there, selected and copied with ⌘C; the whole of it is in its tooltip", new: false },
        EntryPoint { place: "the arrow over a cut query's end, under the pointer or reached with Tab", opens: "the whole query under the line; again: closed", new: true },
        EntryPoint { place: "Filter, its number the conditions set", opens: "the popover: what is sorted, grouped and hidden, each with its ×, Clear all, and the conditions, each with its ×", new: true },
        EntryPoint { place: "\"2 columns hidden\" on the line under the rows", opens: "nothing: it says so; Show hidden columns is in a header's menu and in Filter's popover", new: true },
        EntryPoint { place: "Copy query (the button)", opens: "goes: select the text, or Copy SQL in the tab's menus", new: false },
        EntryPoint { place: "\"Copy SQL\" in the tab's right-click menu and the title bar's ⋯ menu; \"Open as query\" there and in the palette", opens: "unchanged", new: false },
        EntryPoint { place: "Limit; Views; ⌥⌘[ and ⌥⌘] (Alt+[ and Alt+] off macOS)", opens: "unchanged", new: false },
        EntryPoint { place: "Run; ⌘↵ and ⌘0; palette \"Run table\"", opens: "runs the query shown. Its dot: not yet run, or how the last run ended", new: false },
        EntryPoint { place: "\"Show table\" before the query, after running a statement from the list", opens: "runs the query shown", new: false },
        EntryPoint { place: "a column header's ⌄ menu, marks and right-click; a cell's Filter by / Exclude this value; an empty grid's Clear filters; double-click on a group's row", opens: "changes the query and runs it, as today", new: false },
        EntryPoint { place: "an agent changing filters in the tab", opens: "the query changes in plain sight and Filter takes the agent's colour; never moves you off the tab", new: false },
    ],
    size: (1100., 3300.),
    root: "table-query-bar",
    render,
};

const COLUMNS: &[(&str, &str)] = &[("id", "bigint"), ("status", "text"), ("total", "numeric(10,2)"), ("placed_at", "date")];
const ROWS: &[&[&str]] = &[&["5047", "held", "313.60", "2026-12-21"], &["5042", "held", "291.00", "2026-12-20"], &["5034", "held", "164.10", "2026-12-18"]];
/// The table with no filters.
const ALL_ROWS: &[&[&str]] = &[&["5001", "paid", "58.20", "2026-12-07"], &["5002", "shipped", "91.00", "2026-12-07"], &["5003", "held", "64.10", "2026-12-08"]];

const ALL_SQL: &str = "SELECT * FROM public.orders LIMIT 500;";
const NO_LIMIT_SQL: &str = "SELECT * FROM public.orders;";
const VIEW_SQL: &str = "SELECT * FROM reporting.monthly_order_totals LIMIT 500;";
const HELD_SQL: &str = "SELECT * FROM public.orders WHERE status = 'held' ORDER BY placed_at DESC LIMIT 500;";
const TOTAL_SQL: &str = "SELECT * FROM public.orders WHERE status = 'held' AND total > 100 ORDER BY placed_at DESC LIMIT 500;";
const LONG_SQL: &str = "SELECT * FROM public.orders WHERE status = 'held' AND total > 100 AND shipping_region_code IN ('north', 'north-east', 'central') AND fulfilment_channel = 'marketplace' AND placed_at BETWEEN '2026-01-01' AND '2026-12-23' AND customer_reference_note ILIKE '%priority%' ORDER BY placed_at DESC LIMIT 500;";

/// The height of what is in front.
const BODY: f32 = 8.;

fn part(id: &str, what: &str) -> SharedString {
    SharedString::from(format!("{id}-{what}"))
}

/// The bar's Filter button, with `count` conditions, which `said` names; for
/// every board with a table's query.
pub(crate) fn filter_button(id: &'static str, count: usize, said: impl Into<SharedString>) -> impl FnOnce(bool) -> IconButton + 'static {
    let said = said.into();
    move |short| {
        let name = part(id, "filter");
        let button = if short { IconButton::in_bar(name, AppIcon::Filter, "Filter") } else { IconButton::labelled(name, AppIcon::Filter, "Filter") };
        let button = button.count(count);
        if said.is_empty() { button } else { button.named(format!("Filter, {said}")) }
    }
}

/// The path row.
fn path(id: &'static str, table: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .px_3()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .child(Label::new(format!("shop / {table}")).id(part(id, "path")).text_xs().text_color(theme.muted_foreground))
        .into_any_element()
}

fn choices() -> Vec<SharedString> {
    ["100", "500", "1,000", "10,000", "No limit"].into_iter().map(SharedString::from).collect()
}

/// The bar with nothing set.
fn plain(id: &'static str, sql: &'static str) -> QueryBar {
    QueryBar::new(part(id, "bar"), sql)
        .expand(false, |_, _, _| {})
        .views(IconButton::in_bar(part(id, "views"), AppIcon::History, "Views"))
        .filter(filter_button(id, 0, ""))
        .limit(Some("500".into()), choices(), |_, _, _| {})
        .run(false, |_, _, _| {})
}

/// The bar with two conditions and the sort.
fn two(id: &'static str) -> QueryBar {
    plain(id, TOTAL_SQL).filter(filter_button(id, 2, "2 conditions"))
}

/// The output tabs; 0 is Activity.
fn tabs(id: &'static str, selected: usize, statements: usize) -> ResultStrip {
    ResultStrip::named(part(id, "tabs"), selected, |_, _, _| {}).statements(statements).item(ResultItem::new(1, "Rows").rows(500).more())
}

fn line() -> BottomLine {
    BottomLine::new().count(Some("First 500 rows".into())).paging(Paging::more("Load 1,000 more", |_, _, _| {}, None, |_, _, _| {}))
}

/// The grid with the line under it.
fn result(id: &'static str, rows: &'static [&'static [&'static str]], line: BottomLine, window: &mut Window, cx: &mut App) -> AnyElement {
    let (_, table) = grid(id, COLUMNS, rows, window, cx);
    v_flex().size_full().child(div().w_full().flex_1().min_h_0().child(table)).child(line).into_any_element()
}

/// One table tab in a frame: path row, the query's line, tabs, what is in
/// front.
fn tab(id: &'static str, table: &'static str, bar: QueryBar, strip: ResultStrip, height: f32, body: AnyElement, cx: &App) -> AnyElement {
    let border = cx.theme().border;
    // The id keeps one frame's line under the rows apart from the next's.
    v_flex()
        .id(part(id, "tab"))
        .w_full()
        .border_1()
        .border_color(border)
        .child(path(id, table, cx))
        .child(bar)
        .child(strip)
        .child(div().w_full().h(rems(height)).overflow_hidden().child(body))
        .into_any_element()
}

const ORDERS: &str = "public / orders";

/// Two conditions, changed since the last run: Activity in front, that run's
/// block in it.
fn pending(cx: &App) -> AnyElement {
    let id = "tq-pending";
    let read = LogBlock::new(part(id, "a"), HELD_SQL).name("orders").finished("18:41:02").took("12 ms").outcome(MarkKind::Read, "Read").line("500 rows");
    let body = v_flex().size_full().justify_end().child(read).into_any_element();
    tab(id, ORDERS, two(id).run(true, |_, _, _| {}), tabs(id, 0, 2), BODY, body, cx)
}

/// The long query, cut or opened.
fn long(id: &'static str, grid_id: &'static str, open: bool, window: &mut Window, cx: &mut App) -> AnyElement {
    let body = result(grid_id, ROWS, line(), window, cx);
    let bar = plain(id, LONG_SQL).filter(filter_button(id, 6, "6 conditions")).expand(open, |_, _, _| {});
    tab(id, ORDERS, bar, tabs(id, 1, 2), BODY, body, cx)
}

/// A condition's row, as the filter popover draws it.
fn condition(id: &str, column: &'static str, is: &'static str, value: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let box_ = |words: &'static str, width: Option<f32>, mono: bool| {
        h_flex()
            .h(rems(1.8667))
            .px_2()
            .border_1()
            .border_color(theme.input)
            .rounded(theme.radius)
            .map(|b| match width {
                Some(width) => b.flex_none().w(rems(width)),
                None => b.flex_1().min_w_0(),
            })
            .when(mono, |b| b.font_family(theme.mono_font_family.clone()))
            .child(words)
    };
    h_flex()
        .w_full()
        .gap_2()
        .items_center()
        .child(box_(column, Some(12.), false))
        .child(box_(is, Some(8.6667), true))
        .child(box_(value, None, true))
        .child(IconButton::new(part(id, column), AppIcon::Close, "Remove condition"))
        .into_any_element()
}

/// Filter's popover, open under its button.
fn popover(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tq-popover";
    let rows = result("tq-popover-grid", ROWS, line().hint(Some("2 columns hidden".into())), window, cx);
    let theme = cx.theme();
    let set = SetLine::new(part(id, "set"), |_, _, _| {})
        .chip(Chip::new(part(id, "sort"), "placed_at").icon(AppIcon::SortDown).on_click(|_, _, _| {}).removable(|_, _, _| {}))
        .chip(Chip::new(part(id, "hidden"), "2 hidden").removable(|_, _, _| {}));
    let panel = v_flex()
        .w(rems(37.3))
        .p_3()
        .gap_2()
        .text_sm()
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius)
        .shadow_lg()
        .child(set)
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Where")
                .child(SegmentedChoice::new(part(id, "match"), 0, |_, _, _| {}).option("All of").option("Any of"))
                .child("these conditions"),
        )
        .child(condition(id, "status", "=", "held", cx))
        .child(condition(id, "total", ">", "100", cx))
        .child(
            h_flex()
                .pt_1()
                .justify_between()
                .items_center()
                .child(IconButton::labelled(part(id, "add-condition"), AppIcon::Add, "Add condition"))
                .child(Button::new(part(id, "apply")).primary().xsmall().label("Apply")),
        );
    let body = div().relative().size_full().child(rows).into_any_element();
    let framed = tab(id, ORDERS, two(id), tabs(id, 1, 2), 15., body, cx);
    // Under the button: past the path row and the query's line.
    div().relative().w_full().child(framed).child(div().absolute().top(rems(4.4)).right(rems(7.)).child(panel)).into_any_element()
}

fn running(cx: &App) -> AnyElement {
    let id = "tq-running";
    let body = v_flex().size_full().items_center().justify_center().child(LoadingRow::new("Waiting for the server…").id(part(id, "waiting"))).into_any_element();
    let strip = ResultStrip::named(part(id, "tabs"), 1, |_, _, _| {}).statements(3).item(ResultItem::new(1, "Rows"));
    tab(id, ORDERS, two(id), strip, BODY, body, cx)
}

fn editing(cx: &App) -> AnyElement {
    let id = "tq-edit";
    let body = v_flex()
        .size_full()
        .child(edit_flow::strip("tq-edit-strip", State::Waiting, edit_flow::TABLE, false, cx))
        .child(div().w_full().flex_1().min_h_0().overflow_hidden().child(edit_flow::rows("tq-edit-rows", edit_flow::QUIET, cx)))
        .into_any_element();
    tab(id, ORDERS, plain(id, ALL_SQL), tabs(id, 1, 7).item(ResultItem::new(2, "Held orders").rows(128).as_of("18:42").closable()), 11., body, cx)
}

fn section(id: &'static str, title: &'static str, meta: &'static str, content: AnyElement) -> AnyElement {
    v_flex().w_full().child(SectionHeader::new(id, title).meta(meta)).child(div().w_full().px_3().child(content)).into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let plain_rows = |id: &'static str, grid_id: &'static str, table: &'static str, bar: QueryBar, window: &mut Window, cx: &mut App| {
        let body = result(grid_id, ALL_ROWS, line(), window, cx);
        tab(id, table, bar, tabs(id, 1, 1), BODY, body, cx)
    };
    let short = plain_rows("tq-short", "tq-short-grid", ORDERS, plain("tq-short", ALL_SQL), window, cx);
    let cut = long("tq-cut", "tq-cut-grid", false, window, cx);
    let opened = long("tq-open", "tq-open-grid", true, window, cx);
    let changed = pending(cx);
    let filters = popover(window, cx);
    let waiting = running(cx);
    let endless = plain_rows("tq-endless", "tq-endless-grid", ORDERS, plain("tq-endless", NO_LIMIT_SQL).limit(None, choices(), |_, _, _| {}), window, cx);
    let edits = editing(cx);
    let view = plain_rows("tq-view", "tq-view-grid", "reporting / monthly_order_totals", plain("tq-view", VIEW_SQL), window, cx);
    let alone = |id: &'static str, width: f32, bar: QueryBar, cx: &App| {
        div().id(part(id, "alone")).w(rems(width)).max_w_full().border_1().border_color(cx.theme().border).child(bar).into_any_element()
    };
    let other = alone("tq-else", 71., two("tq-else").elsewhere("Showing statement 2", |_, _, _| {}), cx);
    let narrower = alone("tq-less", 44., two("tq-less"), cx);
    let narrow = alone("tq-narrow", 28., two("tq-narrow").run(true, |_, _, _| {}), cx);
    v_flex()
        .id(TABLE_QUERY_BAR.root)
        .w_full()
        .gap(rems(0.6))
        .pb(rems(1.))
        .child(section("tq-s1", "A short query", "nothing set", short))
        .child(section("tq-s2", "A long query", "cut", cut))
        .child(section("tq-s3", "A long query", "opened under the line", opened))
        .child(section("tq-s4", "Two conditions", "not yet run, Activity in front", changed))
        .child(section("tq-s5", "Filter's popover", "what is set, each removed on its own", filters))
        .child(section("tq-s6", "Running", "", waiting))
        .child(section("tq-s7", "No limit", "", endless))
        .child(section("tq-s8", "Edit mode", "its strip over the rows, the line unchanged", edits))
        .child(section("tq-s9", "A view in another schema", "", view))
        .child(section("tq-s10", "Your own statement", "the grid shows its rows", other))
        .child(section("tq-s11", "Narrower", "the query gives way", narrower))
        .child(section("tq-s12", "Narrow", "then the words on the buttons", narrow))
        .test_support()
        .into_any_element()
}
