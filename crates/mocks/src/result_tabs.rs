//! Board `result-tabs`: the row of Activity and named result tabs, in the
//! states it has to hold.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The accent's filled count for what Activity holds
//!   unread, with no word; warning ink only for kept rows; the agent's own
//!   mark.
//! - Type: 13 px names, small muted figures.
//! - Layout: one 30 px row, Activity first; segments, not the boxed tabs and
//!   line of the editor's bar above. The receipt, Raw, Copy, Export and find
//!   leave the row for the line under the grid.
//! - One idea: every result is led by its statement's number, the number the
//!   editor's gutter already gives it, with its name beside it.
//!
//! Not here: the components (`jnana_ui::system`), the live row (the query
//! crate's `output_tabs`, which also cuts long names; here they are cut by
//! hand).

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{IconButton, ResultItem, ResultStrip, SectionHeader};

use crate::{Board, EntryPoint};

pub const RESULT_TABS: Board = Board {
    id: "result-tabs",
    phase: "29",
    title: "Result tabs",
    note: "Two results, twenty, the same name twice, kept rows with more on the server, edits and an agent's result, a narrow pane, a table tab.",
    entry_points: &[
        EntryPoint { place: "a result tab", opens: "that statement's grid", new: false },
        EntryPoint { place: "the Activity tab, ⌘J, palette \"Show activity\"", opens: "this tab's Activity", new: false },
        EntryPoint { place: "⌘↵ / ⌘⇧↵ / the gutter run mark", opens: "the last result's tab, scrolled into view", new: false },
        EntryPoint { place: "⌘F in the grid", opens: "find, on the line under the results", new: false },
        EntryPoint { place: "← → on the row", opens: "moves between Activity and the results; Enter chooses", new: true },
        EntryPoint { place: "a count at either end of the row (‹ 6, 9 ›)", opens: "scrolls the results one page that way", new: true },
        EntryPoint { place: "resting the pointer on a result tab", opens: "its statement number, whole name, rows and who ran it", new: true },
    ],
    size: (1100., 700.),
    root: "result-tabs",
    render,
};

const AGENT: &str = "LedgerBot";

fn strip(id: &'static str, selected: usize) -> ResultStrip {
    ResultStrip::named(id, selected, |_, _, _| {})
}

/// The panel's two buttons that stay on the row.
fn panel_buttons(id: &'static str) -> AnyElement {
    let part = |what: &str| SharedString::from(format!("{id}-{what}"));
    h_flex()
        .gap_0p5()
        .child(IconButton::new(part("max"), AppIcon::Maximize, "Maximize panel"))
        .child(IconButton::new(part("hide"), AppIcon::Expanded, "Hide panel"))
        .into_any_element()
}

/// The line under the grid, where the receipt and commands go.
fn under_grid(id: &'static str, said: &'static str) -> AnyElement {
    let part = |what: &str| SharedString::from(format!("{id}-{what}"));
    h_flex()
        .w_full()
        .px_2()
        .gap_2()
        .items_center()
        .child(div().flex_1().text_xs().child(said))
        .child(IconButton::labelled(part("raw"), AppIcon::RawText, "Raw"))
        .child(IconButton::labelled(part("copy"), AppIcon::Copy, "Copy"))
        .child(IconButton::labelled(part("export"), AppIcon::Export, "Export…"))
        .into_any_element()
}

fn narrow(row: impl IntoElement) -> AnyElement {
    div().w(rems(28.)).child(row).into_any_element()
}

fn states() -> AnyElement {
    let two = strip("rt-a1", 2)
        .statements(9)
        .item(ResultItem::new(1, "Open refunds").rows(3))
        .item(ResultItem::new(2, "Refund totals").rows(2))
        .trailing(panel_buttons("rt-a1"));
    // Twenty results, the fifteenth chosen: names fit six.
    let many = (12..=17)
        .fold(strip("rt-a2", 4).statements(24).running(), |row, n| row.item(ResultItem::new(n, format!("Statement {n}")).rows(40 + n)))
        .hidden(11, 3)
        .trailing(panel_buttons("rt-a2"));
    let same = strip("rt-a3", 1)
        .statements(9)
        .unseen(12)
        .failed()
        .item(ResultItem::new(2, "Open refunds by…region").rows(500).more().as_of("18:42"))
        .item(ResultItem::new(5, "Open refunds by…region").rows(500).more().as_of("18:42"))
        .trailing(panel_buttons("rt-a3"));
    let marked = strip("rt-a4", 1)
        .statements(12)
        .unseen(2)
        .item(ResultItem::new(1, "Open refunds").rows(3).edits())
        .item(ResultItem::new(2, "Held orders").rows(128).agent(AGENT))
        .item(ResultItem::new(3, "Statement 3").rows(0))
        .item(ResultItem::view("Plan"))
        .trailing(panel_buttons("rt-a4"));
    let small = strip("rt-a5", 2)
        .statements(24)
        .item(ResultItem::new(14, "Refund totals").rows(2))
        .item(ResultItem::new(15, "Held orders").rows(128))
        .hidden(13, 5)
        .trailing(panel_buttons("rt-a5"));
    let table = strip("rt-a6", 1).statements(2).item(ResultItem::new(1, "Rows").rows(500).more()).trailing(panel_buttons("rt-a6"));
    v_flex()
        .w_full()
        .gap(rems(0.6))
        .child(two)
        .child(under_grid("rt-a1", "2 rows  8 ms"))
        .child(many)
        .child(same)
        .child(marked)
        .child(narrow(small))
        .child(table)
        .into_any_element()
}

fn render(_: &mut Window, _: &mut App) -> AnyElement {
    v_flex()
        .id(RESULT_TABS.root)
        .w_full()
        .gap(rems(0.4))
        .pb(rems(1.))
        .child(SectionHeader::new("rt-s", "Named tabs").meta("two, twenty, same name, marks, narrow, table tab"))
        .child(states())
        .test_support()
        .into_any_element()
}
