//! Board `schema-map` (an experiment): one table's columns and its related
//! tables on an isometric grid, in a tab of its own (docs/PHASE34.md). The
//! user decides by handling it in the Mocks window whether it is built, so
//! pointing at a column, choosing a table and scrolling a tall table's columns
//! work here.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: a block's faces are the app's own card and panel colours, the
//!   table in the middle with a little of the table tabs' emerald. Two hues with
//!   one meaning each: that emerald for a primary key and the lines that arrive at
//!   it, apricot for a foreign key and the lines that leave by it. The accent only
//!   for what the user points at or has chosen.
//! - Type: Inter throughout, at the app's table sizes; on the side faces it
//!   follows the face, on the top it is level.
//! - Form: round corners, seams instead of outlines between the layers, one
//!   make for every block. Everything stands on whole crossings of the grid.
//! - Layout: the table in the middle, what it points to on the right, what
//!   points to it on the left. Name and summary on top, column names left,
//!   types right.
//! - One idea: Jnana's own icon is a block of rows with one row lit. The
//!   column under the pointer is that row.
//!
//! Reviewed against the defaults it could fall into: boxes joined by curves on
//! a tilted canvas say nothing the flat ones don't, so direction has a meaning
//! here; a colour for each relation has to be looked up, so there are two,
//! each with its letters or its arrow head, and each related table says its
//! key in words.
//!
//! Not here: the map (`jnana_ui::system::SchemaMap`); the tab bar and the path
//! row are the app's, drawn here.

use gpui_kit::component::button::Button;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_ui::system::{Caption, EmptyState, IconButton, ListRow, MapColumn, MapRead, MapRelation, MapTable, SchemaMap, SectionHeader};
use jnana_ui::{ACTIVE_TAB_LINE, AppIcon, TAB_HEIGHT, TabKind, tab_close_button, tab_kind_icon, tab_label, tab_prefix};

use crate::{Board, EntryPoint};

pub const SCHEMA_MAP: Board = Board {
    id: "schema-map",
    phase: "34",
    title: "A table's schema, drawn on an isometric grid (an experiment)",
    note: "Works here: the pointer on a column (its row lights up), a click on a related table (its line and key columns stand out; in the 200 columns its column moves to the grid's plane), and the wheel, trackpad or keys over the 200 columns. Only drawn: the tabs, the buttons, the lists' rows, opening a table and finding a column.",
    entry_points: &[
        EntryPoint { place: "a table's right-click menu in the Database panel: \"Open schema\" (proposal)", opens: "the table's schema tab, the open one if there is one", new: true },
        EntryPoint { place: "a table tab's path row and right-click menu: \"Show schema\" (proposal)", opens: "the same", new: true },
        EntryPoint { place: "palette: \"Schema of orders\", and on a table's own row (proposal; no shortcut)", opens: "the same", new: true },
        EntryPoint { place: "the schema tab's path row: \"Show rows\" (proposal)", opens: "the table's own table tab", new: true },
        EntryPoint { place: "a click or Space on a related table (proposal)", opens: "nothing: it is chosen", new: true },
        EntryPoint { place: "a double click or ↵ on a related table, its row in the list (proposal)", opens: "that table's own schema tab", new: true },
        EntryPoint { place: "\"4 more tables\" (proposal)", opens: "the list, at that side's tables", new: true },
        EntryPoint { place: "the wheel over the columns; ↑ ↓, Page Up and Down, Home, End with the keyboard on them (proposal)", opens: "nothing: scrolls the columns of a table with more than 20", new: true },
        EntryPoint { place: "⌘F, or typing with the keyboard on the columns (proposal)", opens: "find a column", new: true },
        EntryPoint { place: "⌘[ and ⌘]", opens: "unchanged: the tabs visited", new: false },
        EntryPoint { place: "F2 and Rename in menus and the palette", opens: "off, as for a table tab", new: false },
    ],
    size: (1150., 3120.),
    root: "schema-map",
    render,
};

// ---------------------------------------------------------------------------
// The tables
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Key {
    No,
    Primary,
    Foreign,
}
use Key::{Foreign as FK, No, Primary as PK};

/// A column: its key, name and type.
type Col = (Key, &'static str, &'static str);
/// A related table and its keys: from column, to column.
type Rel = (&'static str, &'static [(&'static str, &'static str)]);

struct Table {
    name: &'static str,
    columns: &'static [Col],
    /// Tables it points to.
    out: &'static [Rel],
    /// Tables that point to it.
    into: &'static [Rel],
}

const ORDERS: Table = Table {
    name: "orders",
    columns: &[
        (PK, "id", "bigint"),
        (No, "customer_id", "bigint"),
        (No, "sold_by", "integer"),
        (No, "status", "text"),
        (No, "total", "numeric(10,2)"),
        (No, "placed_at", "timestamptz"),
        (No, "shipped_at", "timestamptz"),
        (No, "note", "text"),
    ],
    out: &[("customers", &[("customer_id", "id")]), ("employees", &[("sold_by", "id")])],
    into: &[("order_items", &[("order_id", "id")]), ("refunds", &[("order_id", "id")]), ("shipments", &[("order_id", "id")])],
};

/// Four out, eight in.
const PRODUCTS: Table = Table {
    name: "products",
    columns: &[
        (PK, "id", "bigint"),
        (No, "name", "text"),
        (No, "category_id", "integer"),
        (No, "brand_id", "integer"),
        (No, "supplier_id", "bigint"),
        (No, "tax_class", "text"),
        (No, "price", "numeric(10,2)"),
        (No, "weight_g", "integer"),
        (No, "is_active", "boolean"),
        (No, "created_at", "timestamptz"),
    ],
    out: &[
        ("categories", &[("category_id", "id")]),
        ("brands", &[("brand_id", "id")]),
        ("suppliers", &[("supplier_id", "id")]),
        ("tax_classes", &[("tax_class", "code")]),
    ],
    into: &[
        ("order_items", &[("product_id", "id")]),
        ("cart_lines", &[("product_id", "id")]),
        ("stock_levels", &[("product_id", "id")]),
        ("reviews", &[("product_id", "id")]),
        ("price_changes", &[("product_id", "id")]),
        ("product_images", &[("product_id", "id")]),
        ("bundle_parts", &[("product_id", "id")]),
        ("returns", &[("product_id", "id")]),
    ],
};

/// Two out, forty-one in: shown as the list.
const CUSTOMERS: Table = Table {
    name: "customers",
    columns: &[],
    out: &[("regions", &[("region_id", "id")]), ("employees", &[("manager_id", "id")])],
    into: &[
        ("orders", &[("customer_id", "id"), ("billed_to", "id")]),
        ("invoices", &[("customer_id", "id")]),
        ("payments", &[("customer_id", "id")]),
        ("addresses", &[("customer_id", "id")]),
        ("audit.logins", &[("customer_id", "id")]),
        ("carts", &[("customer_id", "id")]),
        ("chat_threads", &[("customer_id", "id")]),
        ("consents", &[("customer_id", "id")]),
        ("contacts", &[("customer_id", "id")]),
        ("contracts", &[("customer_id", "id")]),
        ("coupons", &[("customer_id", "id")]),
        ("credit_checks", &[("customer_id", "id")]),
        ("credit_notes", &[("customer_id", "id")]),
        ("deliveries", &[("customer_id", "id")]),
        ("devices", &[("customer_id", "id")]),
        ("discounts", &[("customer_id", "id")]),
        ("disputes", &[("customer_id", "id")]),
        ("documents", &[("customer_id", "id")]),
        ("emails_sent", &[("customer_id", "id")]),
        ("events", &[("customer_id", "id")]),
        ("exports", &[("requested_for", "id")]),
        ("favourites", &[("customer_id", "id")]),
        ("feedback", &[("customer_id", "id")]),
        ("gift_cards", &[("bought_by", "id")]),
        ("group_members", &[("customer_id", "id")]),
        ("loyalty_points", &[("customer_id", "id")]),
        ("notes", &[("customer_id", "id")]),
        ("notifications", &[("customer_id", "id")]),
        ("price_lists", &[("customer_id", "id")]),
        ("quotes", &[("customer_id", "id")]),
        ("referrals", &[("referred_by", "id")]),
        ("refunds", &[("customer_id", "id")]),
        ("reviews", &[("customer_id", "id")]),
        ("segments", &[("customer_id", "id")]),
        ("sessions", &[("customer_id", "id")]),
        ("statements", &[("customer_id", "id")]),
        ("subscriptions", &[("customer_id", "id")]),
        ("surveys", &[("customer_id", "id")]),
        ("tax_numbers", &[("customer_id", "id")]),
        ("tickets", &[("customer_id", "id")]),
        ("wishlists", &[("customer_id", "id")]),
    ],
};

/// A key to itself, and a table that points to it twice.
const EMPLOYEES: Table = Table {
    name: "employees",
    columns: &[(PK, "id", "integer"), (No, "name", "text"), (No, "manager_id", "integer"), (No, "title", "text"), (No, "hired_on", "date")],
    out: &[],
    into: &[("shift_swaps", &[("given_by", "id"), ("taken_by", "id")])],
};

const CURRENCIES: Table =
    Table { name: "currencies", columns: &[(PK, "code", "char(3)"), (No, "name", "text"), (No, "decimals", "smallint")], out: &[], into: &[] };

/// The related tables' own columns.
const RELATED: &[(&str, &[Col])] = &[
    ("customers", &[(PK, "id", "bigint"), (No, "name", "text"), (No, "email", "text"), (FK, "region_id", "integer"), (FK, "manager_id", "integer"), (No, "created_at", "timestamptz"), (No, "closed_at", "timestamptz")]),
    ("employees", &[(PK, "id", "integer"), (No, "name", "text"), (FK, "manager_id", "integer"), (No, "title", "text"), (No, "hired_on", "date")]),
    ("order_items", &[(PK, "id", "bigint"), (FK, "order_id", "bigint"), (FK, "product_id", "bigint"), (No, "quantity", "integer"), (No, "unit_price", "numeric(10,2)"), (No, "discount", "numeric(4,2)")]),
    ("refunds", &[(PK, "id", "bigint"), (FK, "order_id", "bigint"), (No, "amount", "numeric(8,2)"), (No, "reason", "text"), (No, "paid_at", "timestamptz")]),
    ("shipments", &[(PK, "id", "bigint"), (FK, "order_id", "bigint"), (No, "carrier", "text"), (No, "tracking", "text"), (No, "sent_at", "timestamptz"), (No, "arrived_at", "timestamptz")]),
    ("categories", &[(PK, "id", "integer"), (No, "name", "text"), (FK, "parent_id", "integer"), (No, "position", "smallint")]),
    ("brands", &[(PK, "id", "integer"), (No, "name", "text"), (No, "website", "text")]),
    ("suppliers", &[(PK, "id", "bigint"), (No, "legal_name", "text"), (No, "terms_days", "smallint"), (No, "credit_limit", "numeric(12,2)"), (No, "is_active", "boolean"), (No, "created_at", "timestamptz")]),
    ("tax_classes", &[(PK, "code", "text"), (No, "rate", "numeric(4,2)")]),
    ("cart_lines", &[(PK, "id", "bigint"), (FK, "cart_id", "bigint"), (FK, "product_id", "bigint"), (No, "quantity", "integer")]),
    ("stock_levels", &[(PK, "product_id", "bigint"), (PK, "warehouse", "text"), (No, "on_hand", "integer"), (No, "reserved", "integer"), (No, "counted_at", "timestamptz")]),
    ("reviews", &[(PK, "id", "bigint"), (FK, "product_id", "bigint"), (FK, "customer_id", "bigint"), (No, "stars", "smallint"), (No, "body", "text"), (No, "written_at", "timestamptz")]),
    ("shift_swaps", &[(PK, "id", "bigint"), (FK, "given_by", "integer"), (FK, "taken_by", "integer"), (No, "shift_on", "date"), (No, "approved", "boolean")]),
    ("cost_centres", &[(PK, "id", "bigint"), (No, "name", "text"), (FK, "owner_id", "integer"), (No, "opened_on", "date"), (No, "closed_on", "date")]),
    ("budget_notes", &[(PK, "id", "bigint"), (FK, "line_id", "bigint"), (No, "body", "text"), (No, "written_at", "timestamptz")]),
];

/// What `budget_lines` holds for each month.
static MONTHLY: [&str; 16] = [
    "budget", "actual", "forecast", "variance", "committed", "accrued", "invoiced", "paid", "tax", "freight", "credit", "rebate", "headcount", "hours", "rate", "adjusted",
];

// ---------------------------------------------------------------------------
// The parts
// ---------------------------------------------------------------------------

fn part(id: &str, what: &str) -> SharedString {
    SharedString::from(format!("{id}-{what}"))
}

fn column((key, name, type_name): &Col) -> MapColumn {
    let column = MapColumn::new(*name, *type_name);
    match key {
        PK => column.primary(),
        FK => column.foreign(),
        No => column,
    }
}

fn relation((name, keys): Rel) -> MapRelation {
    let columns = RELATED.iter().find(|(table, _)| *table == name).map_or(&[][..], |(_, columns)| *columns);
    keys.iter().fold(MapRelation::new(name).columns(columns.iter().map(column)), |relation, (from, to)| relation.key(*from, *to))
}

fn drawn(table: &Table) -> MapTable {
    let map = MapTable::new(table.name).columns(table.columns.iter().map(column));
    let map = table.out.iter().fold(map, |map, r| map.points_to(relation(*r)));
    table.into.iter().fold(map, |map, r| map.pointed_to_by(relation(*r)))
}

fn map(id: &'static str, table: &Table) -> SchemaMap {
    SchemaMap::new(id, drawn(table))
}

/// `budget_lines`: exactly 200 columns, its two foreign keys far apart.
fn budget_lines() -> MapTable {
    let months = |from: usize, to: usize| {
        (from..=to).flat_map(|m| MONTHLY.iter().map(move |what| MapColumn::new(format!("m{m:02}_{what}"), "numeric(14,2)")))
    };
    let first = [MapColumn::new("id", "bigint").primary(), MapColumn::new("cost_centre_id", "bigint"), MapColumn::new("year", "smallint")];
    let last = [("currency", "char(3)"), ("status", "text"), ("created_at", "timestamptz"), ("updated_at", "timestamptz")];
    MapTable::new("budget_lines")
        .columns(first)
        .columns(months(1, 6))
        .columns([MapColumn::new("reviewer_id", "integer")])
        .columns(months(7, 12))
        .columns(last.map(|(name, type_name)| MapColumn::new(name, type_name)))
        .points_to(relation(("cost_centres", &[("cost_centre_id", "id")])))
        .points_to(relation(("employees", &[("reviewer_id", "id")])))
        .pointed_to_by(relation(("budget_notes", &[("line_id", "id")])))
}

/// The related tables of one side, as rows.
fn rows(id: &str, relations: &[Rel]) -> Vec<AnyElement> {
    relations
        .iter()
        .enumerate()
        .map(|(n, (table, keys))| {
            let said = keys.iter().map(|(from, to)| format!("{from} → {to}")).collect::<Vec<_>>().join(", ");
            ListRow::new(part(id, &n.to_string()), *table).meta([said]).into_any_element()
        })
        .collect()
}

fn count(tables: usize) -> String {
    if tables == 1 { "1 table".into() } else { format!("{tables} tables") }
}

/// The map's content as a list: columns are in Table details already.
fn list(id: &'static str, table: &Table) -> AnyElement {
    v_flex()
        .id(id)
        .flex_1()
        .min_w_0()
        .child(SectionHeader::new(part(id, "out"), "Points to").meta(count(table.out.len())))
        .children(rows(&part(id, "out-row"), table.out))
        .child(SectionHeader::new(part(id, "in"), "Pointed to by").meta(count(table.into.len())))
        .children(rows(&part(id, "in-row"), table.into))
        .into_any_element()
}

/// A tab of the bar. Its kind is in its name, not in its icon alone.
fn tab(id: &'static str, icon: AppIcon, said: &'static str, front: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .id(id)
        .test_support()
        .role(Role::Tab)
        .aria_label(said)
        .aria_selected(front)
        .relative()
        .flex_none()
        .h(TAB_HEIGHT)
        .pr_2()
        .flex()
        .items_center()
        .child(tab_prefix(tab_kind_icon(icon, TabKind::Table, front, cx)))
        .child(div().flex_none().ml(rems(20. / 15.)).when(!front, |d| d.text_color(theme.muted_foreground)).child(tab_label("orders")))
        .when(front, |tab| {
            tab.child(div().flex_none().ml_1().child(tab_close_button(Button::new(part(id, "close")).accessibility_label("Close tab"), AppIcon::Close)))
                .child(div().absolute().bottom_0().left_0().right_0().h(ACTIVE_TAB_LINE).bg(theme.ring))
        })
        .into_any_element()
}

/// The two tabs of one table, the schema one in front, then its path row.
fn head(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let bar = h_flex()
        .w_full()
        .bg(theme.title_bar)
        .border_b_1()
        .border_color(theme.border)
        .child(tab("sm-tab-rows", AppIcon::Table, "orders, rows", false, cx))
        .child(tab("sm-tab-schema", AppIcon::SchemaMap, "orders, schema", true, cx));
    let path = h_flex()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .px_3()
        .gap_1()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .text_xs()
        .child(Label::new("shop / public /").id("sm-path").text_color(theme.muted_foreground))
        .child(Label::new("orders").id("sm-path-table"))
        .child(div().flex_1())
        .child(IconButton::in_bar("sm-find", AppIcon::Search, "Find a column"))
        .child(IconButton::in_bar("sm-list", AppIcon::TabList, "Show as a list"))
        .child(IconButton::in_bar("sm-rows", AppIcon::Table, "Show rows"));
    v_flex().w_full().child(bar).child(path).into_any_element()
}

fn section(id: &'static str, title: &'static str, meta: &'static str, content: AnyElement) -> AnyElement {
    let head = SectionHeader::new(id, title).when(!meta.is_empty(), |h| h.meta(meta));
    v_flex().min_w_0().child(head).child(content).into_any_element()
}

fn row(parts: impl IntoIterator<Item = AnyElement>) -> AnyElement {
    h_flex().w_full().items_start().gap_3().children(parts).into_any_element()
}

/// The map fills what holds it: the board's width, or `wide`.
fn pane(map: SchemaMap, wide: Option<f32>, tall: f32) -> AnyElement {
    div().flex_none().map(|d| if let Some(wide) = wide { d.w(rems(wide)) } else { d.w_full() }).h(rems(tall)).child(map).into_any_element()
}

/// The table went while its tab was open.
fn dropped() -> AnyElement {
    let state = EmptyState::new("sm-dropped", AppIcon::SchemaMap, "orders is no longer in shop.public")
        .description("It was dropped or renamed. The tab stays bound to orders and shows it again if it comes back.")
        .action("sm-dropped-look", "Look again", |_, _, _| {});
    v_flex().w_full().h(rems(14.)).items_center().justify_center().child(state).into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let orders = v_flex().w_full().border_1().border_color(cx.theme().border).child(head(cx)).child(pane(map("sm-orders", &ORDERS), None, 36.5));
    let many = div().id("sm-many-list").w_full().h(rems(35.)).overflow_y_scroll().child(list("sm-customers-list", &CUSTOMERS));
    v_flex()
        .id(SCHEMA_MAP.root)
        .w_full()
        .px_2()
        .pb_3()
        .gap_4()
        .child(section("sm-s1", "In its tab, beside the table's rows", "", orders.into_any_element()))
        .child(section("sm-s2", "12 related tables", "suppliers is chosen", pane(map("sm-products", &PRODUCTS).choosing("suppliers"), None, 49.5)))
        .child(row([
            section(
                "sm-s3",
                "200 columns",
                "employees is chosen, its column stands on the plane",
                pane(SchemaMap::new("sm-budget", budget_lines()).starts_at(94).choosing("employees"), Some(52.5), 36.5),
            ),
            div().flex_1().min_w_0().child(section("sm-s4", "43 related tables, as the list", "", many.into_any_element())).into_any_element(),
        ]))
        .child(row([
            section("sm-s5", "Points to itself, and two keys of one table", "", pane(SchemaMap::new("sm-employees", drawn(&EMPLOYEES).points_to_itself("manager_id", "id")), Some(52.5), 36.5)),
            v_flex()
                .flex_none()
                .gap_4()
                .child(section("sm-s6", "No relations", "", pane(map("sm-currencies", &CURRENCIES), Some(20.5), 20.5)))
                .child(section("sm-s8", "Keys still being read", "", pane(SchemaMap::new("sm-reading", drawn(&CURRENCIES).relations_read(MapRead::Reading)), Some(20.5), 20.5)))
                .into_any_element(),
        ]))
        .child(section("sm-s7", "The table was dropped", "", dropped()))
        .child(Caption::new("sm-foot", "A click beside the tables lets the choice go."))
        .test_support()
        .into_any_element()
}
