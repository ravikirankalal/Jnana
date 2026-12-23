//! Board `result-tabs`: the row of Activity and result tabs, today's and two
//! proposed forms, in the states where today's fails.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Warning ink only for "new" and kept rows; the agent's
//!   own mark.
//! - Type: 13 px names, small muted figures.
//! - Layout: one 30 px row, Activity first; segments, not the boxed tabs and
//!   line of the editor's bar above. The receipt, Raw, Copy, Export and find
//!   leave the row for the line under the grid.
//! - One idea: every result is led by its statement's number, the number the
//!   editor's gutter already gives it. A shows the name beside it; B shows
//!   the number alone until chosen.
//!
//! Not here: the components (`jnana_ui::system`), the live rows (unchanged
//! until a direction is approved), the width policy (`tab_widths`; the names
//! here are cut by hand as it would cut them).

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{IconButton, ResultItem, ResultStrip, ResultTabs, SectionHeader};

use crate::{Board, EntryPoint};

pub const RESULT_TABS: Board = Board {
    id: "result-tabs",
    phase: "29",
    title: "Result tabs: today, and two ways to fix them",
    note: "Today, then A (names) and B (numbers) in the same states: two results, twenty, the same name twice, kept rows with more on the server, edits and an agent's result, a narrow pane, a table tab. Recommended: A.",
    entry_points: &[
        EntryPoint { place: "a result tab", opens: "that statement's grid", new: false },
        EntryPoint { place: "the Activity tab, ⌘J, palette \"Show activity\"", opens: "this tab's Activity", new: false },
        EntryPoint { place: "⌘↵ / ⌘⇧↵ / the gutter run mark", opens: "the last result's tab, scrolled into view", new: false },
        EntryPoint { place: "a count at either end of the row (‹ 6, 9 ›)", opens: "scrolls the results one page that way", new: true },
        EntryPoint { place: "resting the pointer on a result tab", opens: "its statement number, whole name, rows and who ran it", new: true },
    ],
    size: (1100., 1500.),
    root: "result-tabs",
    render,
};

const AGENT: &str = "LedgerBot";

#[derive(Clone, Copy)]
enum Form {
    Named,
    Numbered,
}

impl Form {
    fn strip(self, id: &'static str, selected: usize) -> ResultStrip {
        match self {
            Form::Named => ResultStrip::named(id, selected, |_, _, _| {}),
            Form::Numbered => ResultStrip::numbered(id, selected, |_, _, _| {}),
        }
    }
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

/// Today's row with everything it holds at its right end.
fn today_commands(id: &'static str) -> AnyElement {
    let part = |what: &str| SharedString::from(format!("{id}-{what}"));
    h_flex()
        .gap_1()
        .items_center()
        .child(div().text_xs().child("500 rows  12 ms"))
        .child(IconButton::labelled(part("raw"), AppIcon::RawText, "Raw"))
        .child(IconButton::labelled(part("copy"), AppIcon::Copy, "Copy"))
        .child(IconButton::labelled(part("export"), AppIcon::Export, "Export…"))
        .child(panel_buttons(id))
        .into_any_element()
}

fn today() -> AnyElement {
    let many = |id: &'static str, selected: usize| {
        (1..=20).fold(ResultTabs::new(id, selected, |_, _, _| {}).statements(24), |tabs, n| tabs.result(format!("Statement {n}"), 500))
    };
    v_flex()
        .w_full()
        .gap(rems(0.6))
        .child(many("rt-now-many", 20).trailing(today_commands("rt-now-many-end")))
        .child(
            ResultTabs::new("rt-now-long", 1, |_, _, _| {})
                .statements(9)
                .result("Open refunds by customer and region · from 18:42", 500)
                .result("Open refunds by customer and region", 500)
                .trailing(today_commands("rt-now-long-end")),
        )
        .child(narrow(many("rt-now-narrow", 1).trailing(today_commands("rt-now-narrow-end"))))
        .into_any_element()
}

/// The same states, in one direction.
fn direction(form: Form, ids: &'static [&'static str; 6]) -> AnyElement {
    let two = form
        .strip(ids[0], 2)
        .statements(9)
        .item(ResultItem::new(1, "Open refunds").rows(3))
        .item(ResultItem::new(2, "Refund totals").rows(2))
        .trailing(panel_buttons(ids[0]));
    // Twenty results, the fifteenth chosen: names fit six, numbers fit more.
    let (from, to, chosen) = match form {
        Form::Named => (12, 17, 4),
        Form::Numbered => (4, 18, 12),
    };
    let many = (from..=to)
        .fold(form.strip(ids[1], chosen).statements(24).running(), |row, n| row.item(ResultItem::new(n, format!("Statement {n}")).rows(40 + n)))
        .hidden(from - 1, 20 - to)
        .trailing(panel_buttons(ids[1]));
    let same = form
        .strip(ids[2], 1)
        .statements(9)
        .failed()
        .item(ResultItem::new(2, "Open refunds by…region").rows(500).more().as_of("18:42"))
        .item(ResultItem::new(5, "Open refunds by…region").rows(500).more().as_of("18:42"))
        .trailing(panel_buttons(ids[2]));
    let marked = form
        .strip(ids[3], 1)
        .statements(12)
        .unseen(2)
        .item(ResultItem::new(1, "Open refunds").rows(3).edits())
        .item(ResultItem::new(2, "Held orders").rows(128).agent(AGENT))
        .item(ResultItem::new(3, "Statement 3").rows(0))
        .item(ResultItem::view("Plan"))
        .trailing(panel_buttons(ids[3]));
    let small = form
        .strip(ids[4], 2)
        .statements(24)
        .item(ResultItem::new(14, "Refund totals").rows(2))
        .item(ResultItem::new(15, "Held orders").rows(128))
        .hidden(13, 5)
        .trailing(panel_buttons(ids[4]));
    let table = form.strip(ids[5], 1).statements(2).item(ResultItem::new(1, "Rows").rows(500).more()).trailing(panel_buttons(ids[5]));
    v_flex()
        .w_full()
        .gap(rems(0.6))
        .child(two)
        .child(under_grid(ids[0], "2 rows  8 ms"))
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
        .child(SectionHeader::new("rt-s1", "Today").meta("twenty results; one long name twice; narrow"))
        .child(today())
        .child(SectionHeader::new("rt-s2", "A: named tabs (recommended)").meta("two, twenty, same name, marks, narrow, table tab"))
        .child(direction(Form::Named, &["rt-a1", "rt-a2", "rt-a3", "rt-a4", "rt-a5", "rt-a6"]))
        .child(SectionHeader::new("rt-s3", "B: numbered tabs").meta("the same states"))
        .child(direction(Form::Numbered, &["rt-b1", "rt-b2", "rt-b3", "rt-b4", "rt-b5", "rt-b6"]))
        .test_support()
        .into_any_element()
}
