//! Board `table-result-bar`: a table tab whose result's commands stand on the
//! result's own tab bar, with no button in a bar that grows under the pointer
//! and no arrow on a query that has nothing more to show.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new, and less of it: Open as query keeps its magenta, Copy
//!   is green for the moment after it copied, Edit is filled while it is on.
//! - Type: unchanged. Names of commands leave the bars for their tooltips.
//! - Layout, top to bottom: where you are (the path) and what is about the
//!   table (Show schema, Open as query); what is asked (query, filters, Run);
//!   the results' tabs and, at their right end, what acts on the one in
//!   front; its rows; and under them what is true of them (count, time, find).
//! - One idea: a command stands on the edge of the thing it changes. Reading
//!   down the tab, each bar speaks only about what is directly under it.
//!
//! Reviewed against the defaults it could fall into: a second toolbar under
//! the tabs would cost a row, so none; a hairline between Edit and the rest
//! would mark a difference the icons already show, so none; the run time is a
//! fact and no command, so it goes under the rows, where a query tab has it,
//! and not between the tabs and the buttons.
//!
//! Right to left the commands never change place: Edit is the leftmost, so
//! where there is no Edit (rows kept from Activity) nothing else moves.
//!
//! The query tab's states stand first ([`query_tab`]): there the panel's own
//! buttons follow the commands.
//!
//! Not here: the bars, the strip while editing and the line under the rows
//! (`jnana_ui::system`), the grid (the query crate's `ResultsGrid`), the edited
//! rows (the board `edit-flow`), the path row (the app's; drawn here as words
//! and its bar buttons), the find field (unchanged, under the rows).

use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::actions::{CopyResults, QUERY_CONTEXT, ToggleEditMode, ToggleRawResults};
use jnana_ui::system::{BottomLine, Chip, ErrorNote, IconButton, LogBlock, MarkKind, Paging, QueryBar, ResultItem, ResultStrip, SectionHeader, Tone};
use jnana_ui::{Accent, AppIcon};

use crate::edit_flow::{self, State};
use crate::result_activity::grid;
use crate::{Board, EntryPoint};

mod query_tab;

pub const TABLE_RESULT_BAR: Board = Board {
    id: "table-result-bar",
    phase: "36",
    title: "Query and table tabs: the result's commands on the result's tab bar",
    note: "First the query tab: the same four commands, then a line, then the panel's own buttons; under them the table tab, as approved. Edit, Raw, Copy and Export stand at the right end of the result's tabs; the top bar keeps Show schema and Open as query. No button grows under the pointer: its name and key are in its tooltip. The query's arrow is there only while there is more to show.",
    entry_points: &[
        EntryPoint { place: "Edit at the right end of the result's tabs; the palette and the View menu (no key of its own)", opens: "edit mode, its strip directly under the button; again: leaves it. Moved from the path row", new: false },
        EntryPoint { place: "Raw at the right end of the result's tabs; ⌘⇧R; palette \"Show raw results\"", opens: "the raw text in the grid's place; again: the grid. Moved from the path row", new: false },
        EntryPoint { place: "Copy at the right end of the result's tabs; ⌘⇧C; palette \"Copy results\"", opens: "nothing: copies as last chosen, turns into a tick, and the line under the rows says what was copied. Moved from the path row", new: false },
        EntryPoint { place: "the ▾ beside Copy", opens: "the Copy as menu: which rows, the format, column names, NULLs. Moved from the path row", new: false },
        EntryPoint { place: "Export… at the right end of the result's tabs", opens: "the formats. Moved from the path row", new: false },
        EntryPoint { place: "⌘F anywhere in the tab", opens: "find, on the line under the rows, as in a query tab. It opened in the path row before", new: false },
        EntryPoint { place: "a query tab: Edit, Raw, Copy, ▾ and Export… at the right end of the result's tabs; same keys", opens: "as in a table tab. Moved from the line under the result", new: false },
        EntryPoint { place: "a query tab's ⋯ (Panel options), where the bar is narrow", opens: "the commands there is no room for, then where the panel docks", new: true },
        EntryPoint { place: "Show schema in the path row", opens: "the table's schema tab", new: false },
        EntryPoint { place: "Open as query in the path row; the tab's menu; the palette", opens: "the query in a new query tab, not run", new: false },
        EntryPoint { place: "the arrow at the query line's end, only while the query is cut or has several lines", opens: "the whole query on its lines; again: one line", new: false },
    ],
    size: (1380., 6000.),
    root: "table-result-bar",
    render,
};

const COLUMNS: &[(&str, &str)] = &[("id", "bigint"), ("customer", "text"), ("status", "text"), ("total", "numeric(10,2)"), ("placed_at", "date")];
const ALL_ROWS: &[&[&str]] = &[
    &["5001", "Asha Rao", "paid", "58.20", "2026-12-07"],
    &["5002", "Ben Ito", "shipped", "91.00", "2026-12-07"],
    &["5003", "Chen Wei", "held", "313.60", "2026-12-08"],
    &["5004", "Dana Cruz", "paid", "12.40", "2026-12-08"],
    &["5005", "Eli Noor", "refunded", "18.90", "2026-12-08"],
];
const HELD_ROWS: &[&[&str]] = &[
    &["5047", "Ines Falk", "held", "313.60", "2026-12-21"],
    &["5042", "Omar Said", "held", "291.00", "2026-12-20"],
    &["5034", "Ruth Bell", "held", "164.10", "2026-12-18"],
    &["5023", "Theo Lind", "held", "176.40", "2026-12-15"],
];

const ALL_SQL: &str = "SELECT * FROM public.orders LIMIT 500;";
const HELD_SQL: &str = "SELECT * FROM public.orders WHERE status = 'held' ORDER BY placed_at DESC LIMIT 500;";
const VIEW_SQL: &str = "SELECT * FROM public.paid_orders LIMIT 500;";
const LONG_SQL: &str = "SELECT * FROM public.orders WHERE status = 'held' AND total > 100 AND shipping_region_code IN ('north', 'north-east', 'central') AND fulfilment_channel = 'marketplace' AND placed_at BETWEEN '2026-01-01' AND '2026-12-23' AND customer_reference_note ILIKE '%priority%' ORDER BY placed_at DESC LIMIT 500;";

/// The height of what is in front (rem): five rows and the line under them.
const BODY: f32 = 11.;
/// While editing: the strip and the seven rows of the board `edit-flow`.
const EDIT_BODY: f32 = 17.;
/// A narrow pane.
const NARROW: f32 = 28.;

fn part(id: &str, what: &str) -> SharedString {
    SharedString::from(format!("{id}-{what}"))
}

/// The path row: where you are, and what is about the table.
fn path(id: &'static str, table: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .pl_3()
        .pr_1p5()
        .gap_1()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .child(Label::new(format!("shop / public / {table}")).id(part(id, "path")).text_sm().text_color(theme.muted_foreground))
        .child(div().flex_1())
        .child(IconButton::in_bar_end(part(id, "schema"), AppIcon::SchemaMap, "Show schema").on_click(|_, _, _| {}))
        .child(
            IconButton::in_bar_end(part(id, "as-query"), AppIcon::Query, "Open as query")
                .hue(Accent::TabQuery)
                .tooltip("Open as query · the table query in a new query tab, not run")
                .on_click(|_, _, _| {}),
        )
        .into_any_element()
}

/// Edit on the result in front.
#[derive(Clone, Copy)]
enum Edit {
    /// Its rows can be edited.
    Off,
    /// They are being edited.
    On,
    /// They can't, and why.
    Cannot(&'static str),
    /// Rows kept from Activity: read only by nature, so no button.
    None,
}

/// What acts on the result in front, at the right end of its tabs.
fn commands(id: &'static str, edit: Edit, copied: Option<&'static str>) -> AnyElement {
    command_row(id, edit, copied, true)
}

/// The commands, or without `all` the two that stay longest where the bar is
/// narrow: Edit and Copy.
fn command_row(id: &'static str, edit: Edit, copied: Option<&'static str>, all: bool) -> AnyElement {
    let button = || IconButton::in_bar_end(part(id, "edit"), AppIcon::Write, "Edit").shortcut(Box::new(ToggleEditMode), Some(QUERY_CONTEXT)).on_click(|_, _, _| {});
    let edit = match edit {
        Edit::Off => Some(button().tooltip("Edit rows").pressed(false)),
        Edit::On => Some(button().tooltip("Leave edit mode").pressed(true)),
        Edit::Cannot(why) => Some(button().disabled_because(why)),
        Edit::None => None,
    };
    let copy = match copied {
        Some(what) => IconButton::in_bar_end(part(id, "copy"), AppIcon::Copied, what).tone(Tone::Success).on_click(|_, _, _| {}),
        None => IconButton::in_bar_end(part(id, "copy"), AppIcon::Copy, "Copy").shortcut(Box::new(CopyResults), Some(QUERY_CONTEXT)).on_click(|_, _, _| {}),
    };
    h_flex()
        .gap_1()
        .items_center()
        .children(edit)
        .children(all.then(|| {
            IconButton::in_bar_end(part(id, "raw"), AppIcon::RawText, "Raw")
                .tooltip("Show raw results")
                .pressed(false)
                .shortcut(Box::new(ToggleRawResults), Some(QUERY_CONTEXT))
                .on_click(|_, _, _| {})
        }))
        .child(copy)
        .child(IconButton::menu_part(part(id, "copy-as"), "Copy as…", |menu, _, _| {
            menu.label("Copy as").item(PopupMenuItem::new("TSV")).item(PopupMenuItem::new("CSV").checked(true)).item(PopupMenuItem::new("JSON"))
        }))
        .children(all.then(|| {
            IconButton::in_bar_end(part(id, "export"), AppIcon::Export, "Export…")
                .dropdown_menu(|menu, _, _| menu.item(PopupMenuItem::new("CSV file")).item(PopupMenuItem::new("JSON file")))
        }))
        .into_any_element()
}

/// The table's query and controls. `open`: whether the whole query was asked
/// for; the arrow answers here as in the app.
fn query(id: &'static str, sql: &'static str, open: bool, window: &mut Window, cx: &mut App) -> QueryBar {
    let asked = window.use_keyed_state(part(id, "open"), cx, |_, _| open);
    let now = *asked.read(cx);
    let choices = ["100", "500", "1,000", "10,000", "No limit"].into_iter().map(SharedString::from).collect();
    QueryBar::new(part(id, "bar"), sql)
        .expand(now, move |open, _, cx| {
            asked.update(cx, |asked, cx| {
                *asked = open;
                cx.notify();
            });
        })
        .views(IconButton::in_bar_end(part(id, "views"), AppIcon::History, "Views"))
        .add(IconButton::labelled(part(id, "add"), AppIcon::Add, "Filter"))
        .limit(Some("500".into()), choices, |_, _, _| {})
        .run(false, |_, _, _| {})
}

fn chip(id: &str, column: &'static str, is: &'static str, value: &'static str) -> Chip {
    Chip::new(part(id, column), column).detail(is).value(value).on_click(|_, _, _| {}).removable(|_, _, _| {})
}

/// One condition and the sort.
fn held(id: &'static str, bar: QueryBar) -> QueryBar {
    bar.condition(chip(id, "status", "=", "'held'"))
        .condition(Chip::new(part(id, "sort"), "placed_at").icon(AppIcon::SortDown).on_click(|_, _, _| {}).removable(|_, _, _| {}))
        .on_clear(|_, _, _| {})
}

/// The long query's conditions.
fn many(id: &'static str, bar: QueryBar) -> QueryBar {
    held(id, bar)
        .condition(chip(id, "total", ">", "100"))
        .condition(chip(id, "shipping_region_code", "in", "3 values"))
        .condition(chip(id, "fulfilment_channel", "=", "'marketplace'"))
        .condition(chip(id, "customer_reference_note", "contains", "'priority'"))
}

fn tabs(id: &'static str, selected: usize, statements: usize) -> ResultStrip {
    ResultStrip::named(part(id, "tabs"), selected, |_, _, _| {}).on_close(|_, _, _| {}).statements(statements)
}

/// The table's own rows.
fn rows_tab() -> ResultItem {
    ResultItem::new(1, "Rows").rows(500).more()
}

/// The table's own rows' line: how many, how long they took, and more.
fn line() -> BottomLine {
    BottomLine::new()
        .count(Some("First 500 rows".into()))
        .hint(Some("12 ms".into()))
        .paging(Paging::more("Load 1,000 more", |_, _, _| {}, None, |_, _, _| {}))
}

/// The grid with the line under it.
fn result(grid_id: &'static str, rows: &'static [&'static [&'static str]], line: BottomLine, window: &mut Window, cx: &mut App) -> AnyElement {
    let (_, table) = grid(grid_id, COLUMNS, rows, window, cx);
    v_flex().size_full().child(div().w_full().flex_1().min_h_0().child(table)).child(line).into_any_element()
}

/// One table tab: the path, the query, the results' tabs, what is in front.
fn tab(id: &'static str, table: &'static str, bar: QueryBar, strip: ResultStrip, height: f32, body: AnyElement, cx: &App) -> AnyElement {
    v_flex()
        // A scope of its own: nothing in one state clashes with another.
        .id(part(id, "tab"))
        .w_full()
        .border_1()
        .border_color(cx.theme().border)
        .child(path(id, table, cx))
        .child(bar)
        .child(strip)
        .child(div().w_full().h(rems(height)).overflow_hidden().child(body))
        .into_any_element()
}

fn at_rest(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tr-rest";
    let bar = query(id, ALL_SQL, false, window, cx);
    let body = result("tr-rest-grid", ALL_ROWS, line(), window, cx);
    tab(id, "orders", bar, tabs(id, 1, 1).item(rows_tab()).trailing(commands(id, Edit::Off, None)), BODY, body, cx)
}

/// Rows opened from Activity beside the table's own: in front, the commands
/// are theirs, and there is no Edit.
fn several(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tr-several";
    let bar = held(id, query(id, HELD_SQL, false, window, cx));
    let under = BottomLine::new().count(Some("128 rows".into())).hint(Some("from 18:42".into()));
    let body = result("tr-several-grid", HELD_ROWS, under, window, cx);
    let strip = tabs(id, 2, 6)
        .item(rows_tab())
        .item(ResultItem::new(3, "Held orders").rows(128).as_of("18:42").closable())
        .item(ResultItem::new(5, "Refund totals").rows(2).as_of("18:51").closable())
        .trailing(commands(id, Edit::None, None));
    tab(id, "orders", bar, strip, BODY, body, cx)
}

/// Just copied: a tick in Copy's place, the words under the rows.
fn copied(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tr-copied";
    let what = "Copied 500 rows as CSV";
    let bar = query(id, ALL_SQL, false, window, cx);
    let said = Label::new(what).id(part(id, "said")).text_xs().text_color(Tone::Success.fg(cx)).into_any_element();
    let body = result("tr-copied-grid", ALL_ROWS, line().end(Some(said)), window, cx);
    tab(id, "orders", bar, tabs(id, 1, 1).item(rows_tab()).trailing(commands(id, Edit::Off, Some(what))), BODY, body, cx)
}

/// Edit is on: its strip stands directly under it.
fn editing(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tr-edit";
    let bar = query(id, ALL_SQL, false, window, cx);
    let body = v_flex()
        .size_full()
        .child(edit_flow::strip("tr-edit-strip", State::Waiting, edit_flow::TABLE, false, cx))
        .child(div().w_full().flex_1().min_h_0().overflow_hidden().child(edit_flow::rows("tr-edit-rows", edit_flow::WAITING, cx)))
        .child(line())
        .into_any_element();
    let strip = tabs(id, 1, 7).item(rows_tab().edits()).trailing(commands(id, Edit::On, None));
    tab(id, "orders", bar, strip, EDIT_BODY, body, cx)
}

/// A view's rows: Edit stays in its place, faint, its reason in the tooltip.
fn view(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tr-view";
    let bar = query(id, VIEW_SQL, false, window, cx);
    let body = result("tr-view-grid", ALL_ROWS, line(), window, cx);
    let why = Edit::Cannot("paid_orders is a view and can’t be edited.");
    tab(id, "paid_orders", bar, tabs(id, 1, 1).item(rows_tab()).trailing(commands(id, why, None)), BODY, body, cx)
}

/// Activity in front: no result, so nothing to act on.
fn activity(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tr-activity";
    let bar = held(id, query(id, HELD_SQL, false, window, cx));
    let read = |n: &'static str, sql: &'static str, at: &'static str, rows: &'static str| {
        LogBlock::new(part(id, n), sql).name("orders").finished(at).took("12 ms").outcome(MarkKind::Read, "Read").line(rows)
    };
    let body = v_flex()
        .size_full()
        .justify_end()
        .child(read("a", ALL_SQL, "18:40:51", "500 rows"))
        .child(read("b", HELD_SQL, "18:41:02", "128 rows"))
        .into_any_element();
    tab(id, "orders", bar, tabs(id, 0, 2).item(rows_tab()), BODY, body, cx)
}

/// The load failed: no rows, no tab for them and no commands; Retry and Copy
/// error stand with the error.
fn failed(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tr-failed";
    let bar = query(id, ALL_SQL, false, window, cx).run(true, |_, _, _| {});
    let note = ErrorNote::new(id, "Couldn’t load orders")
        .body("ERROR:  permission denied for table orders")
        .fix("Retry", |_, _, _| {})
        .quiet_action("Copy error", |_, _, _| {});
    let body = v_flex().size_full().px_4().py_3().child(note).into_any_element();
    // None of its tabs is in front: the error stands in the grid's place.
    tab(id, "orders", bar, tabs(id, usize::MAX, 1).failed(), BODY, body, cx)
}

/// A query longer than its line; the arrow opens it.
fn long(id: &'static str, grid_id: &'static str, open: bool, window: &mut Window, cx: &mut App) -> AnyElement {
    let bar = many(id, query(id, LONG_SQL, open, window, cx));
    let body = result(grid_id, HELD_ROWS, line(), window, cx);
    tab(id, "orders", bar, tabs(id, 1, 2).item(rows_tab()).trailing(commands(id, Edit::Off, None)), BODY, body, cx)
}

/// A narrow pane: the tabs out of view are counted, the commands stay whole.
fn narrow(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tr-narrow";
    let bar = held(id, query(id, HELD_SQL, false, window, cx));
    let body = result("tr-narrow-grid", HELD_ROWS, line(), window, cx);
    let strip = tabs(id, 1, 6).item(rows_tab()).hidden(0, 2).trailing(commands(id, Edit::Off, None));
    div().w(rems(NARROW)).child(tab(id, "orders", bar, strip, BODY, body, cx)).into_any_element()
}

fn section(id: &'static str, title: &'static str, meta: &'static str, content: AnyElement) -> AnyElement {
    v_flex().w_full().child(SectionHeader::new(id, title).meta(meta)).child(div().w_full().px_3().child(content)).into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let rest = at_rest(window, cx);
    let tabs = several(window, cx);
    let edit = editing(window, cx);
    let done = copied(window, cx);
    let read_only = view(window, cx);
    let log = activity(window, cx);
    let error = failed(window, cx);
    let shut = long("tr-shut", "tr-shut-grid", false, window, cx);
    let open = long("tr-open", "tr-open-grid", true, window, cx);
    let small = narrow(window, cx);
    let query_tabs = query_tab::states(window, cx);
    v_flex()
        .id(TABLE_RESULT_BAR.root)
        .w_full()
        .gap(rems(0.6))
        .pb(rems(1.))
        .child(SectionHeader::new("tr-query", "Query tab").large())
        .children(query_tabs)
        .child(SectionHeader::new("tr-table", "Table tab").large())
        .child(section("tr-s1", "At rest", "the query on one line", rest))
        .child(section("tr-s2", "Several results", "rows opened from Activity in front", tabs))
        .child(section("tr-s3", "Editing", "six changes, not committed", edit))
        .child(section("tr-s4", "Just copied", "a tick in Copy’s place", done))
        .child(section("tr-s5", "A view", "its rows can’t be edited", read_only))
        .child(section("tr-s6", "Activity in front", "no result to act on", log))
        .child(section("tr-s7", "The load failed", "permission denied", error))
        .child(section("tr-s8", "A longer query", "cut", shut))
        .child(section("tr-s9", "A longer query", "opened", open))
        .child(section("tr-s10", "Narrow", "two tabs out of view", small))
        .test_support()
        .into_any_element()
}
