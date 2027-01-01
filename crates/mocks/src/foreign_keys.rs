//! Board `foreign-keys`: following a foreign key in a table tab's rows, out to
//! the row it points to and in to the rows that point here, in the same tab,
//! with the way back in words (docs/PHASE33.md).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. A key column's target is ink on the muted type line;
//!   the arrow is a ghost button. Accent stays on Run and active marks.
//! - Type: the grid's own; the trail in the small interface face.
//! - Layout: the tab as it is. The trail takes one line over the query, and
//!   only once a key has been followed.
//! - One idea: the trail. Wandering stays in one tab, and every table on the
//!   way is one click behind, as it was left.
//!
//! Reviewed against the defaults it could fall into: an arrow in every key
//! cell repeats one fact a thousand times, so the header says it once and only
//! the cell under the pointer or the selection offers the way; links in blue
//! would make data read as a web page; a tab for each table buries the bar; a
//! side panel for the related row takes the room the rows need.
//!
//! Not here: the trail, the header and the menu's rows (`jnana_ui::system`);
//! the grid is the query crate's and the path row the app's, drawn here.

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_ui::AppIcon;
use jnana_ui::system::{
    BottomLine, Caption, Chip, ColumnHeader, EmptyState, ErrorNote, IconButton, LoadingRow, MenuRow, QueryBar, ResultItem, ResultStrip, SectionHeader, Trail,
    TrailStop, divider,
};

use crate::{Board, EntryPoint};

pub const FOREIGN_KEYS: Board = Board {
    id: "foreign-keys",
    phase: "33",
    title: "Following a foreign key, and the way back",
    note: "A key column's header says where it leads. Following stays in the tab; the trail over the query names each table on the way. Counts only when asked for.",
    entry_points: &[
        EntryPoint { place: "the arrow in a key cell, under the pointer or selected", opens: "the row it points to, in this tab", new: true },
        EntryPoint { place: "⌥↵ (Alt+Enter off macOS) on a selected key cell", opens: "the same", new: true },
        EntryPoint { place: "⌥↵ on any other cell; ⌄ in a key other tables point to", opens: "the menu: where this row leads and the rows that point to it", new: true },
        EntryPoint { place: "⌥⇧↵ (Alt+Shift+Enter), or a middle click on the arrow", opens: "the same rows in a new tab", new: true },
        EntryPoint { place: "right-click on a cell: \"Go to customers id = 118\", \"Go to it in a new tab\", \"Rows that point here…\"", opens: "the same three", new: true },
        EntryPoint { place: "palette and menu bar (View): \"Follow foreign key\"", opens: "as ⌥↵", new: true },
        EntryPoint { place: "the menu's \"Count rows\"", opens: "one count for each table, in Activity", new: true },
        EntryPoint { place: "a table in the trail", opens: "that table as it was left; nothing runs", new: true },
        EntryPoint { place: "⌘[ and ⌘], the title bar's Back and Forward (Alt+← and Alt+→ off macOS, ⌃- and ⌃⇧- on it)", opens: "the trail's previous and next table first, then the previous and next tab as today", new: true },
        EntryPoint { place: "a click on a cell; a double click; ↵ and F2", opens: "unchanged: selects; types into it in edit mode", new: false },
        EntryPoint { place: "⌘ or Shift with a click on a row", opens: "unchanged: picks rows, so neither follows", new: false },
        EntryPoint { place: "the landing's filter chip and its ×", opens: "unchanged: the filter's popover; × shows every row", new: false },
    ],
    size: (1180., 2600.),
    root: "foreign-keys",
    render,
};

// ---------------------------------------------------------------------------
// The shop's rows
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Col {
    name: &'static str,
    ty: &'static str,
    /// The table it leads to, and that said in full.
    to: Option<(&'static str, &'static str)>,
    width: f32,
}

const fn col(name: &'static str, ty: &'static str, width: f32) -> Col {
    Col { name, ty, to: None, width }
}

const fn key(name: &'static str, ty: &'static str, width: f32, table: &'static str, said: &'static str) -> Col {
    Col { name, ty, to: Some((table, said)), width }
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Plain,
    /// Changed, not committed.
    Changed,
    /// A key with the pointer on it.
    Pointed,
    /// A key, selected.
    Key,
    /// Selected, and other tables point to it.
    PointedTo,
    /// NULL, selected.
    Null,
}

type Cell = (&'static str, Look);

const P: Look = Look::Plain;

const ORDERS: &[Col] = &[
    col("id", "bigint", 7.),
    key("customer_id", "bigint", 13., "customers", "customer_id points to customers.id"),
    key("sold_by", "integer", 13., "employees", "sold_by points to employees.id"),
    col("status", "text", 9.),
    col("total", "numeric(10,2)", 10.),
    col("placed_at", "date", 9.),
];
const ORDER_ROWS: &[&[Cell]] = &[
    &[("5003", P), ("118", P), ("7", P), ("held", P), ("64.10", P), ("2026-12-08", P)],
    &[("5009", P), ("204", P), ("7", P), ("held", P), ("140.50", P), ("2026-12-09", P)],
    &[("5023", P), ("118", P), ("NULL", P), ("held", P), ("176.40", P), ("2026-12-15", P)],
    &[("5034", P), ("87", P), ("12", P), ("held", P), ("164.10", P), ("2026-12-18", P)],
    &[("5042", P), ("311", P), ("9", P), ("held", P), ("291.00", P), ("2026-12-20", P)],
];

/// The same table in half the width.
const ORDERS_HALF: &[Col] = &[
    col("id", "bigint", 4.8),
    key("customer_id", "bigint", 12., "customers", "customer_id points to customers.id"),
    key("sold_by", "integer", 12., "employees", "sold_by points to employees.id"),
    col("status", "text", 5.6),
];

const CUSTOMERS: &[Col] = &[
    col("id", "bigint", 8.),
    col("name", "text", 11.),
    col("email", "text", 15.),
    key("region_id", "integer", 13., "regions", "region_id points to regions.id"),
    col("created_at", "date", 9.),
];
const CUSTOMER: &[&[Cell]] = &[&[("118", Look::PointedTo), ("Asha Rao", P), ("asha@example.com", P), ("4", P), ("2025-03-14", P)]];

const CUSTOMERS_NARROW: &[Col] = &[
    col("id", "bigint", 6.),
    col("name", "text", 9.),
    col("email", "text", 11.6),
    key("region_id", "integer", 11.6, "regions", "region_id points to regions.id"),
];
const CUSTOMER_NARROW: &[&[Cell]] = &[&[("118", Look::PointedTo), ("Asha Rao", P), ("asha@example.com", P), ("4", P)]];

// ---------------------------------------------------------------------------
// The tab's parts
// ---------------------------------------------------------------------------

fn part(id: &str, what: &str) -> SharedString {
    SharedString::from(format!("{id}-{what}"))
}

fn cell(id: SharedString, column: &Col, (value, look): Cell, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let selected = matches!(look, Look::Key | Look::PointedTo | Look::Null);
    let null = value == "NULL";
    let way = match look {
        Look::Pointed | Look::Key => column.to.map(|(table, _)| (AppIcon::Follow, format!("Go to {table} id = {value}"))),
        Look::PointedTo => Some((AppIcon::Expanded, format!("Rows that point to {value}…"))),
        _ => None,
    };
    h_flex()
        .relative()
        .flex_none()
        .h_full()
        .w(rems(column.width))
        .pr(rems(0.6))
        // The value stays where it is; only its left end gives way.
        .pl(rems(if way.is_some() { 1.6 } else { 0.6 }))
        .justify_end()
        .font_family(theme.mono_font_family.clone())
        .when(look == Look::Changed, |c| c.bg(theme.warning.opacity(0.16)))
        .when(selected, |c| c.child(div().absolute().inset_0().bg(theme.tokens.table_active).border_1().border_color(theme.table_active_border)))
        .child(div().relative().min_w_0().truncate().when(null, |v| v.italic().text_color(theme.muted_foreground)).child(value))
        .children(way.map(|(icon, label)| {
            div().absolute().left(rems(0.15)).top_0().bottom_0().flex().items_center().child(IconButton::new(part(&id, "way"), icon, label))
        }))
        .into_any_element()
}

/// The grid: a table tab's headers, `rows` at 22 px, `filtered` the column the
/// table query filters on and its condition.
fn grid(id: &'static str, columns: &[Col], rows: &[&[Cell]], filtered: Option<(&'static str, &'static str)>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let number = |shown: SharedString| h_flex().flex_none().w(rems(2.4)).pr(rems(0.6)).justify_end().text_color(theme.muted_foreground).child(shown);
    let header = columns.iter().map(|c| {
        let condition = filtered.filter(|(name, _)| *name == c.name).map(|(_, condition)| SharedString::from(condition));
        let header = ColumnHeader::new(part(id, c.name), c.name, c.ty).filter(condition, |_, _| {});
        let header = match c.to {
            Some((table, said)) => header.points_to(table, said),
            None => header,
        };
        div().flex_none().h_full().w(rems(c.width)).child(header)
    });
    let lines = rows.iter().enumerate().map(|(at, row)| {
        h_flex()
            .w_full()
            .h(px(22.))
            .when(at % 2 == 1, |l| l.bg(theme.table_even))
            .child(number((at + 1).to_string().into()))
            .children(row.iter().zip(columns).enumerate().map(|(n, (value, column))| cell(part(id, &format!("{at}-{n}")), column, *value, cx)))
    });
    v_flex()
        .id(id)
        .w_full()
        .overflow_hidden()
        .text_size(rems(0.8))
        .child(
            h_flex()
                .w_full()
                .h(rems(3.25))
                .bg(theme.table_head)
                .text_color(theme.table_head_foreground)
                .border_b_1()
                .border_color(theme.border)
                .child(number("#".into()))
                .children(header),
        )
        .children(lines)
        .into_any_element()
}

/// The path row, drawn as words and its bar buttons.
fn path(id: &'static str, table: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .px_3()
        .gap_1()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .text_xs()
        .child(Label::new("shop / public /").id(part(id, "path")).text_color(theme.muted_foreground))
        .child(Label::new(table).id(part(id, "path-table")))
        .child(div().flex_1())
        .child(IconButton::in_bar(part(id, "edit"), AppIcon::Write, "Edit"))
        .child(IconButton::in_bar(part(id, "raw"), AppIcon::RawText, "Raw"))
        .child(IconButton::in_bar(part(id, "copy-rows"), AppIcon::Copy, "Copy"))
        .child(IconButton::in_bar(part(id, "export"), AppIcon::Export, "Export…"))
        .child(IconButton::in_bar(part(id, "as-query"), AppIcon::Query, "Open as query"))
        .into_any_element()
}

/// The query with its one condition.
fn query(id: &'static str, sql: &'static str, column: &'static str, value: &'static str) -> QueryBar {
    let choices = ["100", "500", "1,000", "10,000", "No limit"].into_iter().map(SharedString::from).collect();
    QueryBar::new(part(id, "bar"), sql)
        .expand(false, |_, _, _| {})
        .views(IconButton::in_bar(part(id, "views"), AppIcon::History, "Views"))
        .condition(Chip::new(part(id, "filter"), column).detail("=").value(value).on_click(|_, _, _| {}).removable(|_, _, _| {}))
        .add(IconButton::labelled(part(id, "add"), AppIcon::Add, "Filter"))
        .limit(Some("1,000".into()), choices, |_, _, _| {})
        .on_clear(|_, _, _| {})
        .run(false, |_, _, _| {})
}

fn line(count: &'static str, hint: &'static str, short: &'static str) -> BottomLine {
    BottomLine::new()
        .count(Some(count.into()))
        .hint((!hint.is_empty()).then(|| hint.into()))
        .short_hint((!short.is_empty()).then(|| short.into()))
}

fn strip(id: &'static str, statements: usize, rows: usize) -> ResultStrip {
    ResultStrip::named(part(id, "tabs"), 1, |_, _, _| {}).statements(statements).item(ResultItem::new(1, "Rows").rows(rows))
}

fn framed(id: &'static str, parts: impl IntoIterator<Item = AnyElement>, cx: &App) -> AnyElement {
    v_flex().id(part(id, "frame")).w_full().overflow_hidden().border_1().border_color(cx.theme().border).children(parts).into_any_element()
}

// ---------------------------------------------------------------------------
// The states
// ---------------------------------------------------------------------------

const HELD_SQL: &str = "SELECT * FROM public.orders WHERE status = 'held' LIMIT 1000;";
const CUSTOMER_SQL: &str = "SELECT * FROM public.customers WHERE id = 118 LIMIT 1000;";

fn held() -> TrailStop {
    TrailStop::new("orders").rows("status = 'held'")
}

fn customer() -> TrailStop {
    TrailStop::new("customers").rows("id = 118")
}

fn refunds() -> TrailStop {
    TrailStop::new("refunds").rows("customer_id = 118")
}

fn go(_: usize, _: &mut Window, _: &mut App) {}

fn at_rest(cx: &App) -> AnyElement {
    let id = "fk-rest";
    let parts = [
        path(id, "orders", cx),
        query(id, HELD_SQL, "status", "'held'").into_any_element(),
        strip(id, 1, 5).into_any_element(),
        grid("fk-rest-grid", ORDERS, ORDER_ROWS, Some(("status", "status = 'held'")), cx),
        line("5 rows", "", "").into_any_element(),
    ];
    framed(id, parts, cx)
}

fn followed(cx: &App) -> AnyElement {
    let id = "fk-landed";
    let parts = [
        path(id, "customers", cx),
        Trail::new("fk-landed-trail", 1, go).stop(held()).stop(customer()).into_any_element(),
        query(id, CUSTOMER_SQL, "id", "118").into_any_element(),
        strip(id, 2, 1).into_any_element(),
        grid("fk-landed-grid", CUSTOMERS, CUSTOMER, Some(("id", "id = 118")), cx),
        line("1 row", "⌥↵ rows that point here", "").into_any_element(),
    ];
    framed(id, parts, cx)
}

fn narrow(cx: &App) -> AnyElement {
    let id = "fk-narrow";
    let trail = Trail::new("fk-narrow-trail", 4, go)
        .stop(held())
        .stop(TrailStop::new("order_items").rows("order_id = 5003"))
        .stop(TrailStop::new("products").rows("id = 42"))
        .stop(TrailStop::new("product_reviews").rows("product_id = 42"))
        .stop(customer());
    let parts = [
        path(id, "customers", cx),
        trail.into_any_element(),
        query(id, CUSTOMER_SQL, "id", "118").into_any_element(),
        strip(id, 5, 1).into_any_element(),
        grid("fk-narrow-grid", CUSTOMERS_NARROW, CUSTOMER_NARROW, Some(("id", "id = 118")), cx),
        line("1 row", "⌥↵ rows that point here", "⌥↵ rows").into_any_element(),
    ];
    div().w(rems(36.)).child(framed(id, parts, cx)).into_any_element()
}

/// A few rows of orders, the middle one's cells as given, and the line under
/// them.
fn rows_state(id: &'static str, grid_id: &'static str, middle: [Cell; 4], said: BottomLine, cx: &App) -> AnyElement {
    let above: &[Cell] = &[("5003", P), ("87", P), ("7", P), ("held", P)];
    let below: &[Cell] = &[("5034", P), ("311", P), ("12", P), ("held", P)];
    framed(id, [grid(grid_id, ORDERS_HALF, &[above, &middle, below], None, cx), said.into_any_element()], cx)
}

fn pointer(cx: &App) -> AnyElement {
    let row = [("5009", P), ("118", Look::Pointed), ("7", P), ("held", P)];
    rows_state("fk-hover", "fk-hover-grid", row, line("5 rows", "", ""), cx)
}

fn selected(cx: &App) -> AnyElement {
    let row = [("5009", P), ("118", Look::Key), ("7", P), ("held", P)];
    rows_state("fk-key", "fk-key-grid", row, line("5 rows", "⌥↵ customers id = 118 · ⌥⇧↵ in a new tab", "⌥↵ customers"), cx)
}

fn null(cx: &App) -> AnyElement {
    let row = [("5023", P), ("118", P), ("NULL", Look::Null), ("held", P)];
    rows_state("fk-null", "fk-null-grid", row, line("5 rows", "NULL points to no row", ""), cx)
}

fn changed(cx: &App) -> AnyElement {
    let row = [("5009", P), ("118", Look::Key), ("7", P), ("paid", Look::Changed)];
    let said = line("5 rows", "↵ edit · ⌥↵ customers id = 118, in a new tab: this one has changes open", "↵ edit · ⌥↵ in a new tab");
    rows_state("fk-changed", "fk-changed-grid", row, said, cx)
}

/// The menu's surface.
fn menu(id: &'static str, rows: impl IntoIterator<Item = AnyElement>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id(id)
        .w(rems(18.))
        .p_1()
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius_lg)
        .shadow_md()
        .children(rows)
        .into_any_element()
}

fn heading(id: SharedString, text: &'static str) -> AnyElement {
    SectionHeader::new(id, text).into_any_element()
}

fn item(id: SharedString, label: &'static str, hint: &'static str) -> MenuRow {
    MenuRow::new(id, label).hint(hint).on_click(|_, _, _| {})
}

/// An order's menu: both directions.
fn both_ways(cx: &App) -> AnyElement {
    let id = "fk-menu-order";
    let rows = [
        heading(part(id, "out"), "This row points to"),
        item(part(id, "c"), "customers id = 118", "customer_id").highlighted(true).into_any_element(),
        item(part(id, "e"), "employees id = 7", "sold_by").into_any_element(),
        divider("").into_any_element(),
        heading(part(id, "in"), "Rows that point to it"),
        item(part(id, "i"), "order_items by order_id", "").into_any_element(),
        item(part(id, "r"), "refunds by order_id", "").into_any_element(),
        item(part(id, "s"), "shipments by order_id", "").into_any_element(),
        divider("").into_any_element(),
        item(part(id, "n"), "Count rows", "").into_any_element(),
    ];
    menu(id, rows, cx)
}

/// A customer's menu: two keys of one table, a table in another schema, the
/// counts as they come.
fn counting(cx: &App) -> AnyElement {
    let id = "fk-menu-customer";
    let rows = [
        heading(part(id, "out"), "This row points to"),
        item(part(id, "g"), "regions id = 4", "region_id").into_any_element(),
        divider("").into_any_element(),
        heading(part(id, "in"), "Rows that point to it"),
        item(part(id, "o"), "orders by customer_id", "12 rows").highlighted(true).into_any_element(),
        item(part(id, "b"), "orders by billed_to", "0 rows").into_any_element(),
        item(part(id, "r"), "refunds by customer_id", "counting…").into_any_element(),
        item(part(id, "l"), "audit.logins by customer_id", "waiting").into_any_element(),
        divider("").into_any_element(),
        item(part(id, "n"), "Stop counting", "").into_any_element(),
    ];
    menu(id, rows, cx)
}

fn reading(cx: &App) -> AnyElement {
    let id = "fk-menu-reading";
    let rows = [
        heading(part(id, "out"), "This row points to"),
        item(part(id, "g"), "regions id = 4", "region_id").highlighted(true).into_any_element(),
        divider("").into_any_element(),
        heading(part(id, "in"), "Rows that point to it"),
        item(part(id, "o"), "orders by customer_id", "").into_any_element(),
        LoadingRow::new("Looking in other schemas…").id(part(id, "wait")).into_any_element(),
    ];
    menu(id, rows, cx)
}

fn no_keys(cx: &App) -> AnyElement {
    let id = "fk-menu-none";
    let state = EmptyState::new(part(id, "state"), AppIcon::Follow, "No foreign keys found")
        .description("The database declares none on stock_log, and none that point to it.")
        .inline();
    menu(id, [state.into_any_element()], cx)
}

fn captioned(id: &'static str, caption: &'static str, content: AnyElement) -> AnyElement {
    v_flex().id(id).flex_none().gap_1().child(Caption::new(part(id, "caption"), caption)).child(content).into_any_element()
}

fn menus(cx: &App) -> AnyElement {
    let short = v_flex()
        .gap_4()
        .child(captioned("fk-m3", "other schemas still being read", reading(cx)))
        .child(captioned("fk-m4", "a table with no keys", no_keys(cx)));
    h_flex()
        .w_full()
        .items_start()
        .gap_4()
        .child(captioned("fk-m1", "an order", both_ways(cx)))
        .child(captioned("fk-m2", "a customer, being counted", counting(cx)))
        .child(short)
        .into_any_element()
}

fn trails() -> AnyElement {
    let line = |id: &'static str, caption: &'static str, trail: Trail| captioned(id, caption, trail.into_any_element());
    v_flex()
        .w_full()
        .gap_1()
        .child(line("fk-t1", "three tables on", Trail::new("fk-t1-trail", 2, go).stop(held()).stop(customer()).stop(refunds())))
        .child(line("fk-t2", "gone back one", Trail::new("fk-t2-trail", 1, go).stop(held()).stop(customer()).stop(refunds())))
        .child(line(
            "fk-t3",
            "a table that points to itself",
            Trail::new("fk-t3-trail", 2, go)
                .stop(TrailStop::new("employees"))
                .stop(TrailStop::new("employees").rows("id = 7"))
                .stop(TrailStop::new("employees").rows("id = 2")),
        ))
        .child(line(
            "fk-t4",
            "a key of two columns, another schema, a filter added since",
            Trail::new("fk-t4-trail", 2, go)
                .stop(TrailStop::new("shipment_lines").rows("shipment_id = 90"))
                .stop(TrailStop::new("order_items").rows("order_id = 5003 and line_no = 2"))
                .stop(TrailStop::new("audit.item_changes").rows("3 filters")),
        ))
        .into_any_element()
}

/// The row a key points to, not there.
fn missing(cx: &App) -> AnyElement {
    let id = "fk-missing";
    let state = EmptyState::new("fk-missing-state", AppIcon::Table, "No customers row with id = 118")
        .description("The order points to it. It may be deleted, or hidden from you.")
        .action("fk-missing-back", "Back to orders", |_, _, _| {});
    let parts = [
        Trail::new("fk-missing-trail", 1, go).stop(held()).stop(customer()).into_any_element(),
        v_flex().w_full().h(rems(13.)).items_center().justify_center().child(state).into_any_element(),
        line("0 rows", "", "").into_any_element(),
    ];
    framed(id, parts, cx)
}

/// A table the user may not read.
fn refused(cx: &App) -> AnyElement {
    let id = "fk-refused";
    let note = ErrorNote::new("fk-refused", "Couldn’t load customers")
        .body("ERROR:  permission denied for table customers")
        .fix("Retry", |_, _, _| {})
        .quiet_action("Copy error", |_, _, _| {});
    let parts = [
        Trail::new("fk-refused-trail", 1, go).stop(held()).stop(customer()).into_any_element(),
        v_flex().w_full().h(rems(13.)).px_4().py_3().child(note).into_any_element(),
    ];
    framed(id, parts, cx)
}

// ---------------------------------------------------------------------------
// The board
// ---------------------------------------------------------------------------

fn section(id: &'static str, title: &'static str, meta: &'static str, content: AnyElement) -> AnyElement {
    let head = SectionHeader::new(id, title).when(!meta.is_empty(), |h| h.meta(meta));
    v_flex().flex_1().min_w_0().child(head).child(content).into_any_element()
}

fn pair(left: AnyElement, right: AnyElement) -> AnyElement {
    h_flex().w_full().items_start().gap_4().child(left).child(right).into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    v_flex()
        .id(FOREIGN_KEYS.root)
        .w_full()
        .px_4()
        .pb_4()
        .gap(rems(0.6))
        .child(section("fk-s1", "At rest", "the headers say where the keys lead", at_rest(cx)))
        .child(pair(
            section("fk-s2", "The pointer on a key", "", pointer(cx)),
            section("fk-s3", "A key selected", "by keyboard or click", selected(cx)),
        ))
        .child(pair(section("fk-s4", "NULL selected", "", null(cx)), section("fk-s5", "With a change not committed", "edit mode", changed(cx))))
        .child(section("fk-s6", "Followed", "the trail is the way back", followed(cx)))
        .child(section("fk-s7", "Where a row leads", "both directions", menus(cx)))
        .child(section("fk-s8", "The trail", "", trails()))
        .child(pair(
            section("fk-s9", "The row isn’t there", "", missing(cx)),
            section("fk-s10", "A table you can’t read", "", refused(cx)),
        ))
        .child(section("fk-s11", "The smallest window", "five tables on", narrow(cx)))
        .test_support()
        .into_any_element()
}
