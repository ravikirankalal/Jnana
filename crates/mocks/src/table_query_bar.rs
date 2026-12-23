//! Board `table-query-bar`: a table tab's query, always shown read-only, with
//! its controls, above the output tabs. Two arrangements: A, the query in a
//! row of its own; B (recommended), the query and the controls as one block.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The query takes the editor's and the log's SQL colours:
//!   the one patch of colour in a table tab. Accent on Run, the warning dot
//!   for "not yet run".
//! - Type: the query in the code face, 12.5 px; chips unchanged.
//! - Layout, top to bottom: path row (with the result's commands, only while
//!   the result is in front), query, controls, Activity | Rows, what is in
//!   front.
//! - One idea: the query reads as the heading of the chips under it. No label,
//!   box or caret; one hairline, between the query's block and its rows.
//!
//! Reviewed against the defaults it could fall into: a "Query" label, a
//! bordered code box or a tinted panel would each read as a field to type in,
//! so none; the query shares no row with the path, which is the app's and is
//! already full while the result is in front.
//!
//! Not here: the query bar, the tab row, the blocks and the line under the
//! rows (`jnana_ui::system`), the grid (the query crate's `ResultsGrid`), the
//! path row (the app's; drawn here as words and its bar buttons).

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{BottomLine, Chip, IconButton, LogBlock, MarkKind, Paging, QueryBar, ResultItem, ResultStrip, SectionHeader};

use crate::result_activity::grid;
use crate::{Board, EntryPoint};

pub const TABLE_QUERY_BAR: Board = Board {
    id: "table-query-bar",
    phase: "30",
    title: "A table tab's query and filter bar, above Activity | Rows",
    note: "The query is always shown, read-only, and is what Run will send; there is no Pills | SQL switch. A: the query in a row of its own. B (recommended): query and filters as one block, with one line between the block and the tabs. Under B: a long query cut and opened, no filters, a narrow window, and the grid showing your own statement's rows.",
    entry_points: &[
        EntryPoint { place: "the query line", opens: "nothing to open: it shows the query, always, with Activity or the result in front; its text can be selected, the whole of it is in its tooltip", new: true },
        EntryPoint { place: "the chevron at the query line's end", opens: "the whole query on its lines; again: one line", new: true },
        EntryPoint { place: "Copy query, at the query line's end (no shortcut: ⌘⇧C copies results)", opens: "copies the query shown", new: false },
        EntryPoint { place: "\"Copy SQL\" in the tab's right-click menu and the title bar's ⋯ menu", opens: "copies the same query", new: false },
        EntryPoint { place: "\"Open as query\": the path row, the same two menus, the palette", opens: "the same query in a new query tab, not run", new: false },
        EntryPoint { place: "the bar's Filter button, a filter chip, its ×, Clear all", opens: "the filter popover, or removes; the query line changes and runs. With Activity in front: Activity stays", new: true },
        EntryPoint { place: "the bar's sort, group and hidden-columns chips", opens: "turns or removes the sort, stops grouping, shows hidden columns (the query does not change: it reads every column)", new: true },
        EntryPoint { place: "the bar's Limit menu", opens: "the limit choices. With Activity in front: Activity stays", new: true },
        EntryPoint { place: "the bar's Views button; ⌥⌘[ and ⌥⌘] (Alt+[ and Alt+] off macOS)", opens: "a recent view. With Activity in front: Activity stays", new: false },
        EntryPoint { place: "the bar's Run; ⌘↵ and ⌘0; palette \"Run table\"", opens: "runs the query shown. With Activity in front: Activity stays", new: false },
        EntryPoint { place: "\"Show table\" on the query line, after running a statement from the list", opens: "runs the query shown", new: false },
        EntryPoint { place: "a column header's ⌄ menu, marks and right-click; a cell's Filter by / Exclude this value; an empty grid's Clear filters; double-click on a group's row", opens: "changes the query and runs it. Result in front only", new: false },
        EntryPoint { place: "an agent changing filters in the tab", opens: "the query and the chips change in plain sight; never moves you off the tab", new: false },
    ],
    size: (1100., 3450.),
    root: "table-query-bar",
    render,
};

const COLUMNS: &[(&str, &str)] = &[("id", "bigint"), ("status", "text"), ("total", "numeric(10,2)"), ("placed_at", "date")];
const ROWS: &[&[&str]] = &[
    &["5047", "held", "313.60", "2026-12-21"],
    &["5042", "held", "291.00", "2026-12-20"],
    &["5034", "held", "164.10", "2026-12-18"],
    &["5023", "held", "176.40", "2026-12-15"],
    &["5009", "held", "140.50", "2026-12-09"],
];
/// The table with no filters.
const ALL_ROWS: &[&[&str]] = &[
    &["5001", "paid", "58.20", "2026-12-07"],
    &["5002", "shipped", "91.00", "2026-12-07"],
    &["5003", "held", "64.10", "2026-12-08"],
    &["5004", "paid", "212.75", "2026-12-08"],
    &["5005", "refunded", "18.90", "2026-12-08"],
];

const ALL_SQL: &str = "SELECT * FROM public.orders LIMIT 500;";
const HELD_SQL: &str = "SELECT * FROM public.orders WHERE status = 'held' ORDER BY placed_at DESC LIMIT 500;";
const TOTAL_SQL: &str = "SELECT * FROM public.orders WHERE status = 'held' AND total > 100 ORDER BY placed_at DESC LIMIT 500;";
const LONG_SQL: &str = "SELECT * FROM public.orders WHERE status = 'held' AND total > 100 AND shipping_region_code IN ('north', 'north-east', 'central') AND fulfilment_channel = 'marketplace' AND placed_at BETWEEN '2026-01-01' AND '2026-12-23' AND customer_reference_note ILIKE '%priority%' ORDER BY placed_at DESC LIMIT 500;";

/// The height of what is in front, the same for every state.
const BODY: f32 = 14.75;

fn part(id: &str, what: &str) -> SharedString {
    SharedString::from(format!("{id}-{what}"))
}

/// The path row; the result's commands are on it only with the result.
fn path(id: &'static str, result: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let commands = result.then(|| {
        h_flex()
            .gap_1()
            .items_center()
            .child(Label::new("12 ms").id(part(id, "took")).text_xs().font_family(theme.mono_font_family.clone()).text_color(theme.muted_foreground))
            .child(IconButton::in_bar(part(id, "edit"), AppIcon::Write, "Edit"))
            .child(IconButton::in_bar(part(id, "raw"), AppIcon::RawText, "Raw"))
            .child(IconButton::in_bar(part(id, "copy-rows"), AppIcon::Copy, "Copy"))
            .child(IconButton::in_bar(part(id, "export"), AppIcon::Export, "Export…"))
    });
    h_flex()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .px_3()
        .gap_2()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .child(Label::new("shop / public / orders").id(part(id, "path")).text_xs().text_color(theme.muted_foreground))
        .child(div().flex_1())
        .children(commands)
        .child(IconButton::in_bar(part(id, "as-query"), AppIcon::Query, "Open as query"))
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
        .add(IconButton::labelled(part(id, "add"), AppIcon::Add, "Filter"))
        .limit(Some("500".into()), choices(), |_, _, _| {})
        .run(false, |_, _, _| {})
}

/// A condition's chip, editable and removable.
fn chip(id: &str, column: &'static str, is: &'static str, value: &'static str) -> Chip {
    Chip::new(part(id, column), column).detail(is).value(value).on_click(|_, _, _| {}).removable(|_, _, _| {})
}

/// The bar with its conditions and sort.
fn conditions(id: &'static str, bar: QueryBar) -> QueryBar {
    bar.condition(chip(id, "status", "=", "'held'"))
        .condition(chip(id, "total", ">", "100"))
        .condition(Chip::new(part(id, "sort"), "placed_at").icon(AppIcon::SortDown).on_click(|_, _, _| {}).removable(|_, _, _| {}))
        .on_clear(|_, _, _| {})
}

/// The long query's further conditions.
fn more_conditions(id: &'static str, bar: QueryBar) -> QueryBar {
    conditions(id, bar)
        .condition(chip(id, "shipping_region_code", "in", "3 values"))
        .condition(chip(id, "fulfilment_channel", "=", "'marketplace'"))
        .condition(chip(id, "customer_reference_note", "contains", "'priority'"))
}

/// The output tabs; 0 is Activity.
fn tabs(id: &'static str, selected: usize, statements: usize) -> ResultStrip {
    ResultStrip::named(part(id, "tabs"), selected, |_, _, _| {}).statements(statements).item(ResultItem::new(1, "Rows").rows(500).more())
}

/// The grid with the line under it.
fn result(id: &'static str, rows: &'static [&'static [&'static str]], window: &mut Window, cx: &mut App) -> AnyElement {
    let (_, table) = grid(id, COLUMNS, rows, window, cx);
    let line = BottomLine::new()
        .count(Some("First 500 rows".into()))
        .paging(Paging::more("Load 1,000 more", |_, _, _| {}, None, |_, _, _| {}));
    v_flex().size_full().child(div().w_full().flex_1().min_h_0().child(table)).child(line).into_any_element()
}

/// A filter added, its run cancelled: Activity, its newest block at the bottom.
fn cancelled(id: &'static str) -> AnyElement {
    let read = LogBlock::new(part(id, "a"), HELD_SQL).name("orders").finished("18:41:02").took("12 ms").outcome(MarkKind::Read, "Read").line("500 rows");
    let stopped = LogBlock::new(part(id, "b"), TOTAL_SQL)
        .name("orders")
        .finished("18:42:19")
        .took("12.0 s")
        .outcome(MarkKind::NotRun, "Cancelled")
        .note("Stopped by you")
        .error_line("ERROR:  canceling statement due to user request");
    v_flex().w_full().h_full().justify_end().child(read).child(stopped).into_any_element()
}

/// One table tab in a frame: path row, query and controls, tabs, what is in
/// front.
fn tab(id: &'static str, front_is_result: bool, bar: QueryBar, strip: ResultStrip, body: AnyElement, cx: &App) -> AnyElement {
    let border = cx.theme().border;
    // The id keeps one frame's line under the rows apart from the next's.
    v_flex()
        .id(part(id, "tab"))
        .w_full()
        .border_1()
        .border_color(border)
        .child(path(id, front_is_result, cx))
        .child(bar)
        .child(strip)
        .child(div().w_full().h(rems(BODY)).overflow_hidden().child(body))
        .into_any_element()
}

/// Result in front, in either arrangement.
fn front(id: &'static str, grid_id: &'static str, apart: bool, window: &mut Window, cx: &mut App) -> AnyElement {
    let body = result(grid_id, ROWS, window, cx);
    let bar = conditions(id, plain(id, TOTAL_SQL));
    let bar = if apart { bar.apart() } else { bar };
    tab(id, true, bar, tabs(id, 1, 2), body, cx)
}

/// Activity in front, the changed query not yet run.
fn pending(id: &'static str, apart: bool, cx: &App) -> AnyElement {
    let bar = conditions(id, plain(id, TOTAL_SQL)).run(true, |_, _, _| {});
    let bar = if apart { bar.apart() } else { bar };
    tab(id, false, bar, tabs(id, 0, 3), cancelled(id), cx)
}

/// The long query, on one line or opened.
fn long(id: &'static str, grid_id: &'static str, open: bool, window: &mut Window, cx: &mut App) -> AnyElement {
    let body = result(grid_id, ROWS, window, cx);
    let bar = more_conditions(id, plain(id, LONG_SQL)).expand(open, |_, _, _| {});
    tab(id, true, bar, tabs(id, 1, 2), body, cx)
}

fn none(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tq-none";
    let body = result("tq-none-grid", ALL_ROWS, window, cx);
    tab(id, true, plain(id, ALL_SQL), tabs(id, 1, 1), body, cx)
}

fn narrow(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tq-narrow";
    let body = result("tq-narrow-grid", ROWS, window, cx);
    let bar = conditions(id, plain(id, TOTAL_SQL)).condition(Chip::new(part(id, "hidden"), "3 hidden").removable(|_, _, _| {}));
    div().w(rems(36.)).child(tab(id, true, bar, tabs(id, 1, 2), body, cx)).into_any_element()
}

/// The grid showing statement 2's rows.
fn statement(cx: &App) -> AnyElement {
    let border = cx.theme().border;
    let id = "tq-else";
    let bar = conditions(id, plain(id, TOTAL_SQL)).elsewhere("Showing statement 2", |_, _, _| {});
    div().w_full().border_1().border_color(border).child(bar).into_any_element()
}

fn section(id: &'static str, title: &'static str, meta: &'static str, content: AnyElement) -> AnyElement {
    v_flex().w_full().child(SectionHeader::new(id, title).meta(meta)).child(div().w_full().px_3().child(content)).into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let a_result = front("tq-a-result", "tq-a-grid", true, window, cx);
    let a_pending = pending("tq-a-pending", true, cx);
    let b_result = front("tq-result", "tq-result-grid", false, window, cx);
    let b_pending = pending("tq-pending", false, cx);
    let cut = long("tq-cut", "tq-cut-grid", false, window, cx);
    let opened = long("tq-open", "tq-open-grid", true, window, cx);
    let empty = none(window, cx);
    let small = narrow(window, cx);
    let other = statement(cx);
    v_flex()
        .id(TABLE_QUERY_BAR.root)
        .w_full()
        .gap(rems(0.6))
        .pb(rems(1.))
        .child(section("tq-s1", "A, a row of its own", "result in front", a_result))
        .child(section("tq-s2", "A, a row of its own", "Activity in front, not yet run", a_pending))
        .child(section("tq-s3", "B, one block (recommended)", "result in front", b_result))
        .child(section("tq-s4", "B", "Activity in front, not yet run", b_pending))
        .child(section("tq-s5", "B, a long query", "cut", cut))
        .child(section("tq-s6", "B, a long query", "opened", opened))
        .child(section("tq-s7", "B", "no filters", empty))
        .child(section("tq-s8", "B", "narrow window", small))
        .child(section("tq-s9", "B", "the grid shows your own statement", other))
        .test_support()
        .into_any_element()
}
