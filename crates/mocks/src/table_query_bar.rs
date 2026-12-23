//! Board `table-query-bar`: in a table tab the query bar moves above the
//! output tabs and is there whichever of Activity and the result is in front.
//! It edits the table's query, not a result.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Today's chips, the accent on Run, the warning dot for
//!   "not yet run".
//! - Type: unchanged (12 px chips, mono for names and values).
//! - Layout, top to bottom: path row (with the result's commands, only while
//!   the result is in front), query bar, Activity | Rows, then what is in
//!   front; the row count and loading more stay under the grid.
//! - One idea: place says what a control acts on. Above the tabs, the table's
//!   query; below them, the rows that came back.
//!
//! Reviewed against the defaults it could fall into: a labelled "Query"
//! header or a card around the bar would add chrome to say what the place
//! already says, so neither; the quieter option only takes a hairline away.
//!
//! Not here: the bar, the tab row, the blocks and the line under the rows
//! (`jnana_ui::system`), the grid (the query crate's `ResultsGrid`), the path
//! row (the app's; drawn here as words and its bar buttons).

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::system::{BottomLine, Chip, IconButton, LogBlock, MarkKind, Paging, QueryBar, ResultItem, ResultStrip, SectionHeader};
use jnana_ui::{AppIcon, ProgressBar};

use crate::result_activity::grid;
use crate::{Board, EntryPoint};

pub const TABLE_QUERY_BAR: Board = Board {
    id: "table-query-bar",
    phase: "30",
    title: "A table tab's query bar, above Activity | Rows",
    note: "The bar no longer sits inside the result: it is above the output tabs and edits the table's query. From the top: the result in front; Activity in front with the same bar; a filter changed and not yet run (its run was cancelled), Activity in front; running; a narrow window; no filters; the bar as SQL and while the grid shows your own statement; the quieter option (no line between bar and tabs).",
    entry_points: &[
        EntryPoint { place: "the bar's Filter button, a filter chip, its ×, Clear all", opens: "the filter popover, or removes; runs the table query. With Activity in front: Activity stays and gets the new entry", new: true },
        EntryPoint { place: "the bar's sort, group and hidden-columns chips", opens: "turns the sort, removes it, stops grouping, shows hidden columns. With Activity in front: Activity stays", new: true },
        EntryPoint { place: "the bar's Limit menu", opens: "the limit choices; runs the table query. With Activity in front: Activity stays", new: true },
        EntryPoint { place: "the bar's Views button and its list; ⌥⌘[ and ⌥⌘] (Alt+[ and Alt+] off macOS)", opens: "a recent view; runs the table query if its rows differ. With Activity in front: Activity stays (keys existed there; the button is new there)", new: false },
        EntryPoint { place: "the bar's Run; ⌘↵ and ⌘0; palette \"Run table\"", opens: "runs the table query. With Activity in front: Activity stays (today it moves you to the result). The button is new there", new: false },
        EntryPoint { place: "the bar's Pills | SQL switch and Copy query", opens: "the query as SQL, or copies it; nothing runs. With Activity in front: new there", new: true },
        EntryPoint { place: "\"Show table\" on the bar, after running a statement from the list", opens: "runs the table query. With Activity in front: Activity stays", new: false },
        EntryPoint { place: "a column header's ⌄ menu: Sort ascending / descending, Filter…, Group by / Stop grouping, Hide, Pin", opens: "changes the query (Filter… opens the bar's popover). Result in front only: the header is not there with Activity", new: false },
        EntryPoint { place: "a column header's sort and filter marks; right-click on the header", opens: "cycles the sort, opens the filter popover, the same menu. Result in front only", new: false },
        EntryPoint { place: "a cell's right-click menu: Filter by this value, Exclude this value", opens: "adds a filter and runs. Result in front only", new: false },
        EntryPoint { place: "an empty grid's \"Clear filters\"; double-click on a group's row", opens: "clears the filters; opens the group as a filter. Result in front only", new: false },
        EntryPoint { place: "⌘F (Ctrl+F); palette \"Find in results\"", opens: "result in front: find in the fetched rows. Activity in front: find in Activity (⌘F, as today)", new: false },
        EntryPoint { place: "Retry, where the grid was after a failed load", opens: "runs the table query again. Result in front only; Run on the bar does the same from Activity", new: false },
        EntryPoint { place: "an agent setting filters in the tab", opens: "the bar's chips in the agent's tint, seen with Activity in front too; never moves you off the tab", new: false },
    ],
    size: (1100., 3650.),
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
/// What the table held before the filter on total.
const OLD_ROWS: &[&[&str]] = &[
    &["5047", "held", "313.60", "2026-12-21"],
    &["5042", "held", "91.00", "2026-12-20"],
    &["5034", "held", "64.10", "2026-12-18"],
    &["5023", "held", "76.40", "2026-12-15"],
    &["5009", "held", "140.50", "2026-12-09"],
];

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
            .child(IconButton::in_bar(part(id, "copy"), AppIcon::Copy, "Copy"))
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

fn views(id: &'static str) -> IconButton {
    IconButton::in_bar(part(id, "views"), AppIcon::History, "Views")
}

fn filter(id: &'static str) -> IconButton {
    IconButton::labelled(part(id, "add"), AppIcon::Add, "Filter")
}

fn choices() -> Vec<SharedString> {
    ["100", "500", "1,000", "10,000", "No limit"].into_iter().map(SharedString::from).collect()
}

/// The bar with nothing set: the table's name.
fn plain(id: &'static str) -> QueryBar {
    QueryBar::new(part(id, "bar"))
        .views(views(id))
        .table("public.orders")
        .add(filter(id))
        .limit(Some("500".into()), choices(), |_, _, _| {})
        .run(false, |_, _, _| {})
        .on_switch(|_, _, _| {})
}

/// The bar with a filter on status, a second on total and the sort.
fn filtered(id: &'static str, pending: bool) -> QueryBar {
    QueryBar::new(part(id, "bar"))
        .views(views(id))
        .condition(Chip::new(part(id, "status"), "status").detail("=").value("'held'").on_click(|_, _, _| {}).removable(|_, _, _| {}))
        .condition(Chip::new(part(id, "total"), "total").detail(">").value("100").on_click(|_, _, _| {}).removable(|_, _, _| {}))
        .condition(Chip::new(part(id, "sort"), "placed_at").icon(AppIcon::SortDown).on_click(|_, _, _| {}).removable(|_, _, _| {}))
        .add(filter(id))
        .limit(Some("500".into()), choices(), |_, _, _| {})
        .on_clear(|_, _, _| {})
        .run(pending, |_, _, _| {})
        .on_switch(|_, _, _| {})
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

/// A statement of this tab's Activity.
fn read(id: &'static str, what: &str, sql: &'static str, at: &'static str) -> LogBlock {
    LogBlock::new(part(id, what), sql).name("orders").finished(at).took("12 ms").outcome(MarkKind::Read, "Read").line("500 rows")
}

const FIRST_SQL: &str = "SELECT * FROM public.orders LIMIT 500;";
const HELD_SQL: &str = "SELECT * FROM public.orders WHERE status = 'held' ORDER BY placed_at DESC LIMIT 500;";
const TOTAL_SQL: &str = "SELECT * FROM public.orders WHERE status = 'held' AND total > 100 ORDER BY placed_at DESC LIMIT 500;";

/// One table tab in a frame: path row, bar, tabs, what is in front.
fn tab(id: &'static str, front_is_result: bool, bar: QueryBar, strip: ResultStrip, body: AnyElement, running: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    // The id keeps one frame's line under the rows apart from the next's.
    v_flex()
        .id(part(id, "tab"))
        .w_full()
        .border_1()
        .border_color(theme.border)
        .child(path(id, front_is_result, cx))
        .child(bar)
        .child(strip)
        .child(
            div()
                .relative()
                .w_full()
                .h(rems(BODY))
                .overflow_hidden()
                .child(body)
                .children(running.then(|| div().absolute().top_0().left_0().right_0().child(ProgressBar::new(part(id, "progress"), "Running")))),
        )
        .into_any_element()
}

/// Activity: its blocks, newest at the bottom.
fn log(blocks: Vec<LogBlock>) -> AnyElement {
    v_flex().w_full().h_full().justify_end().children(blocks).into_any_element()
}

fn result_front(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tq-result";
    let body = result("tq-result-grid", ROWS, window, cx);
    tab(id, true, filtered(id, false), tabs(id, 1, 2), body, false, cx)
}

fn activity_front(id: &'static str, joined: bool, cx: &App) -> AnyElement {
    let body = log(vec![read(id, "a", HELD_SQL, "18:41:02"), read(id, "b", TOTAL_SQL, "18:42:07")]);
    let bar = filtered(id, false);
    let bar = if joined { bar.joined() } else { bar };
    tab(id, false, bar, tabs(id, 0, 3), body, false, cx)
}

/// A filter added, its run cancelled: the bar says it has not been run.
fn pending(cx: &App) -> AnyElement {
    let id = "tq-pending";
    let cancelled = LogBlock::new(part(id, "b"), TOTAL_SQL)
        .name("orders")
        .finished("18:42:19")
        .took("12.0 s")
        .outcome(MarkKind::NotRun, "Cancelled")
        .note("Stopped by you")
        .error_line("ERROR:  canceling statement due to user request");
    let body = log(vec![read(id, "a", HELD_SQL, "18:41:02"), cancelled]);
    tab(id, false, filtered(id, true), tabs(id, 0, 3), body, false, cx)
}

fn running(cx: &App) -> AnyElement {
    let id = "tq-running";
    let going = LogBlock::new(part(id, "b"), TOTAL_SQL).name("orders").took("0:04").outcome(MarkKind::Running, "Running").running("Still running · Esc cancels");
    let body = log(vec![read(id, "a", HELD_SQL, "18:41:02"), going]);
    tab(id, false, filtered(id, false), tabs(id, 0, 3).running(), body, true, cx)
}

fn narrow(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tq-narrow";
    let body = result("tq-narrow-grid", ROWS, window, cx);
    let bar = filtered(id, false)
        .condition(Chip::new(part(id, "group"), "region").lead("Grouped by").removable(|_, _, _| {}))
        .condition(Chip::new(part(id, "hidden"), "3 hidden").removable(|_, _, _| {}));
    let frame = tab(id, true, bar, tabs(id, 1, 2), body, false, cx);
    div().w(rems(36.)).child(frame).into_any_element()
}

fn none(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tq-none";
    let body = result("tq-none-grid", OLD_ROWS, window, cx);
    tab(id, true, plain(id), tabs(id, 1, 1), body, false, cx)
}

/// The bar's two other faces, on their own.
fn faces(cx: &App) -> AnyElement {
    let border = cx.theme().border;
    let sql = QueryBar::new("tq-sql-bar").views(views("tq-sql")).sql(TOTAL_SQL).run(false, |_, _, _| {}).on_switch(|_, _, _| {});
    let elsewhere = plain("tq-else").elsewhere("Showing statement 2", |_, _, _| {});
    v_flex().w_full().gap_2().border_1().border_color(border).child(sql).child(elsewhere).into_any_element()
}

fn quiet(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tq-quiet";
    let body = result("tq-quiet-grid", ROWS, window, cx);
    let first = tab(id, true, filtered(id, false).joined(), tabs(id, 1, 2), body, false, cx);
    let second = activity_front("tq-quiet-log", true, cx);
    v_flex().w_full().gap(rems(0.6)).child(first).child(second).into_any_element()
}

/// The first load of the tab, before any filter: only its entry.
fn first_load(cx: &App) -> AnyElement {
    let id = "tq-first";
    let body = log(vec![read(id, "a", FIRST_SQL, "18:40:55")]);
    tab(id, false, plain(id), tabs(id, 0, 1), body, false, cx)
}

fn section(id: &'static str, title: &'static str, meta: &'static str, content: AnyElement) -> AnyElement {
    v_flex().w_full().child(SectionHeader::new(id, title).meta(meta)).child(div().w_full().px_3().child(content)).into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let one = result_front(window, cx);
    let two = activity_front("tq-activity", false, cx);
    let three = pending(cx);
    let four = running(cx);
    let five = narrow(window, cx);
    let six = none(window, cx);
    let seven = first_load(cx);
    let eight = faces(cx);
    let nine = quiet(window, cx);
    v_flex()
        .id(TABLE_QUERY_BAR.root)
        .w_full()
        .gap(rems(0.6))
        .pb(rems(1.))
        .child(section("tq-s1", "Result in front", "filters, sort, limit", one))
        .child(section("tq-s2", "Activity in front", "the same bar", two))
        .child(section("tq-s3", "Changed, not yet run", "Activity in front", three))
        .child(section("tq-s4", "Running", "Activity stays in front", four))
        .child(section("tq-s5", "Narrow window", "the chips give way", five))
        .child(section("tq-s6", "No filters", "result in front", six))
        .child(section("tq-s7", "No filters", "Activity in front", seven))
        .child(section("tq-s8", "SQL, and your own statement's rows", "the bar alone", eight))
        .child(section("tq-s9", "Quieter option", "no line between bar and tabs", nine))
        .test_support()
        .into_any_element()
}
