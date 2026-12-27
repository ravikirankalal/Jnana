//! Board `table-details`: the panel at the right as it could be, with a table
//! that can be switched at any time and the columns used most on top.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Keys in olive and apricot, types in their families'
//!   hues, a table or view in its tab's: what the Edit schema tab, the schema
//!   map and the tab bar already say.
//! - Type: the name of a column is the one strong word of its line; its type
//!   is in the code face and smaller; all else is quiet.
//! - Layout, top to bottom: which table (its name is the button that changes
//!   it), why it is shown while that isn't plain, three places instead of
//!   four, the content, what is known of the column in hand, the size.
//! - One idea: the panel can be walked. A foreign key shows where it leads and
//!   goes there, in the panel, while the work beside it stays; one press on
//!   "Follow tabs" comes back.
//!
//! Reviewed against the defaults it could fall into: a card for every column
//! would show six where the list shows twenty, so lines, and the one in hand
//! told whole at the foot; "not null" on every line says nothing, so only
//! "null" is said; nothing here can be changed, so nothing looks like a field
//! but the filter.
//!
//! Not here: the pane (`pane`), its tables (`data`), the tab beside it.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, px, rems};
use jnana_ui::system::SectionHeader;

use crate::{Board, EntryPoint};

mod data;
mod pane;

use pane::{Front, Pane, Place, Read, Start};

pub const TABLE_DETAILS: Board = Board {
    id: "table-details",
    phase: "38",
    title: "Table details: switch the table, find a column, follow a key",
    note: "The name at the top opens the list of tables. A foreign key leads to its table inside the panel; Follow tabs comes back. From 12 columns there is a filter and \"Frequently used and pinned\"; a pinned column brings the section to any table. Both headings fold. Press a column to see all of it at the foot.",
    entry_points: &[
        EntryPoint { place: "the table's name at the panel's top", opens: "the list of this connection's tables and views, the keyboard in its field", new: true },
        EntryPoint { place: "⌘⇧I; palette \"Choose a table for the details\"", opens: "the panel if it is closed, with that list open", new: true },
        EntryPoint { place: "the arrow and table after a foreign key column, or on a line of Keys & indexes", opens: "that table in the panel", new: true },
        EntryPoint { place: "Follow tabs, while the panel stays on a chosen table", opens: "the table of the tab in front again", new: true },
        EntryPoint { place: "Open rows at the panel's top, while its table isn't the tab in front", opens: "its table tab, the open one if there is one", new: true },
        EntryPoint { place: "⌘I; the button at the title bar's end; the View menu", opens: "the panel, on the table of the tab in front", new: false },
        EntryPoint { place: "\"Table details\" in the ⋯ menu of a table in the Database panel", opens: "the panel on that table; it stays there", new: false },
        EntryPoint { place: "the filter over the columns; ⌘F with the keyboard in the panel", opens: "the columns whose name has it", new: true },
        EntryPoint { place: "\"Frequently used and pinned\", \"All columns\"", opens: "each folds and unfolds its section; remembered", new: true },
        EntryPoint { place: "the pin on a column's line, and Pin column in its menu", opens: "pins the column to the top; a pinned one's pin unpins it", new: true },
        EntryPoint { place: "double-click on a column", opens: "inserts its name in a query tab, else Edit schema on it", new: false },
        EntryPoint { place: "Go to tab, with a query tab in front", opens: "the last table tab", new: false },
    ],
    size: (1380., 3200.),
    root: "table-details",
    render,
};

/// The panel's widths: the least, the usual and the most.
const LEAST: f32 = 262.;
const USUAL: f32 = 390.;
const MOST: f32 = 562.;

const ORDERS: Front = Front::Table("orders");
const QUERY: Front = Front::Query("orders");

fn state(id: &'static str, title: &'static str, width: f32, height: f32, start: Start, window: &mut Window, cx: &mut App) -> AnyElement {
    let pane = window.use_keyed_state(SharedString::from(id), cx, |window, cx| Pane::new(id, start, window, cx));
    let border = cx.theme().border;
    v_flex()
        .flex_none()
        .w(px(width))
        .child(SectionHeader::new(SharedString::from(format!("{id}-title")), title))
        .child(div().w_full().h(rems(height)).overflow_hidden().border_1().border_color(border).child(pane))
        .into_any_element()
}

fn line(states: Vec<AnyElement>) -> AnyElement {
    h_flex().w_full().px_3().gap_4().items_start().children(states).into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let of = Start::new;
    let first = vec![
        state("td-first", "A table tab in front", USUAL, 36., Start { selected: Some("status"), ..of("orders", ORDERS) }, window, cx),
        state("td-list", "Choosing another table", USUAL, 36., Start { choosing: Some(""), ..of("orders", ORDERS) }, window, cx),
        state("td-kept", "customers chosen, a query tab in front", USUAL, 36., Start { selected: Some("email"), ..of("customers", QUERY) }, window, cx),
    ];
    let many = vec![
        state("td-forty", "40 columns, Frequently used folded", USUAL, 28., Start { folded: true, ..of("shipments", Front::Table("shipments")) }, window, cx),
        state("td-hundreds", "200 columns", USUAL, 28., of("sensor_readings", Front::Table("sensor_readings")), window, cx),
        state("td-found", "Finding a column", USUAL, 28., Start { find: "cost", ..of("shipments", Front::Table("shipments")) }, window, cx),
    ];
    let pinned = vec![
        state("td-pinned", "Two columns pinned", USUAL, 28., Start { pinned: &["note", "status"], selected: Some("note"), ..of("orders", ORDERS) }, window, cx),
        state("td-pinned-few", "A pin on a table of six", LEAST, 28., Start { pinned: &["is_active"], ..of("customers", Front::Table("customers")) }, window, cx),
        state("td-all-folded", "All columns folded", USUAL, 28., Start { all_folded: true, pinned: &["note"], ..of("orders", ORDERS) }, window, cx),
    ];
    let widths = vec![
        state("td-least", "Narrowest", LEAST, 28., Start { selected: Some("customer_id"), ..of("orders", ORDERS) }, window, cx),
        state("td-other", "Another table than the tab’s", LEAST, 28., of("shipments", ORDERS), window, cx),
        state("td-most", "Widest", MOST, 28., Start { selected: Some("shipping_address"), ..of("orders", QUERY) }, window, cx),
    ];
    let parts = vec![
        state("td-keys", "Keys & indexes", USUAL, 28., Start { place: Place::Keys, ..of("orders", ORDERS) }, window, cx),
        state("td-ddl", "DDL", USUAL, 28., Start { place: Place::Ddl, ..of("orders", ORDERS) }, window, cx),
        state("td-view", "A view", USUAL, 28., of("order_totals", Front::Table("order_totals")), window, cx),
    ];
    let find = vec![
        state("td-typed", "A name typed", USUAL, 24., Start { choosing: Some("ref"), ..of("orders", ORDERS) }, window, cx),
        state("td-none", "No such table", USUAL, 24., Start { choosing: Some("invoice"), ..of("orders", ORDERS) }, window, cx),
        state("td-keys-least", "Keys & indexes, narrowest", LEAST, 24., Start { place: Place::Keys, ..of("orders", ORDERS) }, window, cx),
    ];
    let messages = vec![
        state("td-reading", "Reading", LEAST, 13., Start { read: Read::Loading, ..of("orders", ORDERS) }, window, cx),
        state("td-failed", "Failed", LEAST, 13., Start { read: Read::Failed, ..of("orders", ORDERS) }, window, cx),
        state("td-offline", "Not connected", LEAST, 13., Start { read: Read::NotConnected, ..of("orders", ORDERS) }, window, cx),
        state("td-gone", "Dropped since", LEAST, 13., Start { read: Read::Gone, ..of("refund_reasons", ORDERS) }, window, cx),
        state("td-nothing", "No table yet", LEAST, 13., Start { read: Read::Nothing, ..of("orders", ORDERS) }, window, cx),
    ];
    v_flex()
        .id(TABLE_DETAILS.root)
        .w_full()
        .gap(rems(0.6))
        .pb(rems(1.))
        .children([first, many, pinned, widths, parts, find].map(line))
        .child(h_flex().w_full().px_3().gap_2().items_start().children(messages))
        .test_support()
        .into_any_element()
}
