//! Phase 29: a tab's Activity moves from the docked panel to a tab beside
//! the results, and reads as the Terminal tab does: one `LogBlock` per
//! statement, oldest first, newest at the bottom, with no prompt. Activity
//! is pinned at the left of the tab row (`ResultStrip`), one tab per result
//! set after it.
//!
//! Design: the Terminal tab's approved type and colours as they are; the one
//! thing new is the tab row, where the Activity tab carries the run's state
//! so it is seen from a result tab too.
//!
//! Not here: the blocks and the tab row themselves (`jnana_ui::system`), the
//! grid (the query crate's `ResultsGrid`), the query bar and bottom line of a
//! table tab (unchanged, drawn as inline empty states), and the Agent panel.

use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{Sizable as _, Size, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString, Styled as _, TestSupportExt as _, Window, div, px, rems};
use jnana_db::{Column, ResultSet};
use jnana_query::ResultsGrid;
use jnana_ui::AppIcon;
use jnana_ui::system::{EmptyState, LogActor, LogBlock, MarkKind, ResultItem, ResultStrip, SectionHeader, UNIT_ROW};

use crate::{Board, EntryPoint};

/// The registered name of the agent on this board.
const AGENT: &str = "LedgerBot";

/// Rows a result shows in Activity before "Show all" (the Terminal tab: 10).
const ACTIVITY_ROWS: usize = 5;

pub const RESULT_ACTIVITY: Board = Board {
    id: "result-activity",
    phase: "29",
    title: "Activity as a tab beside the results, read like a Terminal",
    note: "A tab's Activity is no longer docked under the grid: it is the first tab of the output, pinned at the left, and each result set of the last run has its own tab after it. Activity reads as the Terminal tab does (same block: who, name, reason, when, how long, outcome icon; statement; result or error), newest at the bottom, with no prompt. One difference: a result shows its first 5 rows here (the Terminal tab: 10), then the same \"Show all\" line. From the top: Activity while the third statement of a run is still going (the two finished results already have their tabs); a result tab chosen; the tab row quiet, running and after a failure; a table tab (Activity and its one result); an Activity with nothing in it. The Agent panel is unchanged.",
    entry_points: &[
        EntryPoint { place: "⌘J and the palette's \"Show activity\"", opens: "the Activity tab (again: back to the result tab you were on); was: open or close the docked panel", new: false },
        EntryPoint { place: "the Activity tab itself", opens: "this tab's Activity; replaces the bottom line's Activity toggle", new: true },
        EntryPoint { place: "⌘↵ / ⌘⇧↵ / the gutter run mark, rows returned", opens: "the last result's tab; Activity records each statement", new: false },
        EntryPoint { place: "a run that fails, is refused, is not sent or returns no rows", opens: "the Activity tab, on its newest block", new: true },
        EntryPoint { place: "a result tab", opens: "that statement's grid", new: true },
        EntryPoint { place: "a block's right-click menu (chosen: also ↵ or Shift+F10), \"Go to statement\"", opens: "the statement in the editor (table tab: the query bar's SQL)", new: true },
        EntryPoint { place: "the same menu, its Copy items", opens: "copies the statement, the result or both, as the Terminal tab's menu does", new: false },
        EntryPoint { place: "agent: run_file / run in a tab", opens: "its blocks in this tab's Activity, under its mark and name; never steals your tab", new: false },
        EntryPoint { place: "⌘F with Activity in front", opens: "find in the log's statements", new: true },
    ],
    size: (1180., 2360.),
    root: "result-activity",
    render,
};

/// The real grid with rows, sized to them.
pub(crate) fn grid(id: &'static str, columns: &'static [(&'static str, &'static str)], rows: &'static [&'static [&'static str]], window: &mut Window, cx: &mut App) -> (Pixels, AnyElement) {
    let table = window.use_keyed_state(SharedString::from(id), cx, |window, cx| {
        let cells = rows.iter().flat_map(|r| r.iter().map(|v| Some((*v).into()))).collect();
        let set = ResultSet { columns: columns.iter().map(|(name, ty)| Column::new(*name, *ty)).collect(), cells, truncated: false };
        let grid = ResultsGrid::new(set, window, cx);
        TableState::new(grid, window, cx).cell_selectable(true).row_selectable(true).row_header(false).col_selectable(false).sortable(true)
    });
    // As a block holds it: a one-line header and compact rows, 22 px each.
    let header = rems(UNIT_ROW).to_pixels(window.rem_size());
    let height = header + px(22.) * rows.len() as f32;
    let element = DataTable::new(&table).with_size(Size::Size(px(22.))).stripe(false).bordered(false).header_row_height(header).accessibility_label("Result grid");
    (height, div().size_full().text_xs().child(element).into_any_element())
}

const REFUND_COLUMNS: &[(&str, &str)] = &[("id", "bigint"), ("status", "text"), ("amount", "numeric(8,2)")];
const REFUND_ROWS: &[&[&str]] = &[&["1042", "open", "12.50"], &["1043", "open", "8.00"], &["1051", "open", "19.99"]];
const TOTAL_COLUMNS: &[(&str, &str)] = &[("status", "text"), ("refunds", "bigint"), ("total", "numeric(10,2)")];
const TOTAL_ROWS: &[&[&str]] = &[&["closed", "41", "612.40"], &["open", "3", "40.49"]];
const ORDER_COLUMNS: &[(&str, &str)] = &[("id", "bigint"), ("status", "text"), ("total", "numeric(10,2)")];
const ORDER_ROWS: &[&[&str]] = &[
    &["5001", "held", "88.00"],
    &["5004", "held", "12.00"],
    &["5009", "held", "140.50"],
    &["5012", "held", "9.99"],
    &["5017", "held", "55.25"],
];

/// The grid on its own, as a result tab shows it.
fn sized((height, grid): (Pixels, AnyElement)) -> AnyElement {
    div().w_full().h(height).child(grid).into_any_element()
}

/// What stands where the screen keeps something as it is.
pub(crate) fn unchanged(id: &'static str, icon: AppIcon, what: &'static str, words: &'static str) -> AnyElement {
    div().w_full().px(rems(1.)).py(rems(0.3)).child(EmptyState::new(id, icon, what).description(words).inline()).into_any_element()
}

/// Activity in front, the third statement of a run still going.
fn activity(window: &mut Window, cx: &mut App) -> AnyElement {
    let open = grid("ra-log-open", REFUND_COLUMNS, REFUND_ROWS, window, cx);
    let orders = grid("ra-log-orders", ORDER_COLUMNS, ORDER_ROWS, window, cx);
    v_flex()
        .w_full()
        .child(
            ResultStrip::named("ra-tabs", 0, |_, _, _| {})
                .statements(9)
                .running()
                .item(ResultItem::new(1, "Open refunds").rows(3))
                .item(ResultItem::new(2, "Refund totals").rows(2)),
        )
        .child(
            LogBlock::new("ra-reads", "")
                .by(LogActor::Jnana)
                .name("Jnana read the catalog")
                .reason("6 statements, hidden")
                .finished("18:38:50")
                .outcome(MarkKind::Ran, "Ran")
                .action("Show them", |_, _, _| {}),
        )
        .child(
            LogBlock::new("ra-error", "SELECT id, amout FROM refunds WHERE status = 'open';")
                .name("Open refunds")
                .finished("18:39:02")
                .took("2 ms")
                .outcome(MarkKind::Failed, "Failed")
                .error_line("ERROR:  column \"amout\" does not exist")
                .error_line("LINE 1: SELECT id, amout FROM refunds WHERE status = 'open';")
                .error_line("                   ^")
                .error_line("HINT:  Perhaps you meant to reference the column \"refunds.amount\"."),
        )
        .child(
            LogBlock::new("ra-write", "UPDATE refunds SET status = 'closed'\nWHERE opened_on < '2026-01-01' AND amount < 20;")
                .name("Close small refunds")
                .finished("18:40:12")
                .took("3.4 s")
                .outcome(MarkKind::Committed, "Committed")
                .line("UPDATE 41"),
        )
        .child(
            LogBlock::new("ra-agent", "SELECT id, status, total FROM orders WHERE status = 'held';")
                .by(LogActor::Agent(AGENT.into()))
                .name("Held orders")
                .reason("to check nothing is stuck before closing refunds")
                .note("LedgerBot, step 7")
                .finished("18:41:02")
                .took("9 ms")
                .outcome(MarkKind::Read, "Read")
                .rows(128, false, |_, _, _| {})
                .grid("Result grid, first 5 of 128 rows", orders.0, orders.1)
                .row_limit(ACTIVITY_ROWS)
                .show_all(128, true, |_, _, _| {}),
        )
        .child(
            LogBlock::new("ra-cancelled", "SELECT pg_sleep(60), count(*) FROM ledger_lines;")
                .name("Count ledger lines")
                .finished("18:41:30")
                .took("12.0 s")
                .outcome(MarkKind::NotRun, "Cancelled")
                .note("Cancelled by you")
                .error_line("ERROR:  canceling statement due to user request"),
        )
        .child(
            LogBlock::new("ra-not-run", "DELETE FROM refunds WHERE status = 'closed';")
                .unsent()
                .outcome(MarkKind::NotRun, "Not run")
                .note("Not sent: the run was stopped before its turn."),
        )
        .child(
            LogBlock::new("ra-first", "SELECT id, status, amount FROM refunds WHERE status = 'open';")
                .name("Open refunds")
                .finished("18:42:07")
                .took("6 ms")
                .outcome(MarkKind::Read, "Read")
                .rows(REFUND_ROWS.len(), false, |_, _, _| {})
                .grid("Result grid, 3 rows", open.0, open.1)
                .selected(true)
                .action("Go to statement", |_, _, _| {})
                .action("Copy statement", |_, _, _| {}),
        )
        .child(
            LogBlock::new("ra-second", "SELECT status, count(*) AS refunds, sum(amount) AS total\nFROM refunds GROUP BY status;")
                .name("Refund totals")
                .finished("18:42:07")
                .took("8 ms")
                .outcome(MarkKind::Read, "Read")
                // Its own switch turned to Raw: the client's printed result.
                .rows(2, true, |_, _, _| {})
                .line(" status | refunds | total")
                .line("--------+---------+--------")
                .line(" closed |      41 | 612.40")
                .line(" open   |       3 |  40.49")
                .line("(2 rows)"),
        )
        .child(
            LogBlock::new("ra-running", "SELECT customer_id, sum(total) FROM orders GROUP BY customer_id;")
                .name("Totals by customer")
                .took("0:14")
                .outcome(MarkKind::Running, "Running")
                .running("Still running · Esc cancels"),
        )
        .into_any_element()
}

/// The second result of that run in front.
fn result(window: &mut Window, cx: &mut App) -> AnyElement {
    v_flex()
        .w_full()
        .child(
            ResultStrip::named("ra-result-tabs", 2, |_, _, _| {})
                .statements(10)
                .item(ResultItem::new(1, "Open refunds").rows(3))
                .item(ResultItem::new(2, "Refund totals").rows(2)),
        )
        .child(sized(grid("ra-totals", TOTAL_COLUMNS, TOTAL_ROWS, window, cx)))
        .child(unchanged("ra-result-line", AppIcon::Table, "Line under the result", "2 rows, the time, Raw, Copy and Export (board result-tabs)."))
        .into_any_element()
}

fn states() -> AnyElement {
    v_flex()
        .w_full()
        .gap(rems(0.6))
        .child(ResultStrip::named("ra-quiet", 1, |_, _, _| {}).statements(9).item(ResultItem::new(1, "Open refunds").rows(3)))
        .child(ResultStrip::named("ra-busy", 1, |_, _, _| {}).statements(9).running().item(ResultItem::new(1, "Open refunds").rows(3)))
        .child(ResultStrip::named("ra-failed", 1, |_, _, _| {}).statements(10).failed().item(ResultItem::new(1, "Open refunds").rows(3).as_of("18:42")))
        .into_any_element()
}

fn table_tab(window: &mut Window, cx: &mut App) -> AnyElement {
    v_flex()
        .w_full()
        .child(ResultStrip::named("ra-table-tabs", 1, |_, _, _| {}).statements(2).item(ResultItem::new(1, "Rows").rows(3)))
        .child(unchanged("ra-table-bar", AppIcon::Filter, "Path and query bar (unchanged)", "shop.public.refunds, Views, Pills or SQL, Run"))
        .child(sized(grid("ra-table", REFUND_COLUMNS, REFUND_ROWS, window, cx)))
        .child(unchanged("ra-table-line", AppIcon::Table, "Bottom line (unchanged)", "3 rows, paging; the Activity toggle at its right end is gone"))
        .into_any_element()
}

fn empty() -> AnyElement {
    v_flex()
        .w_full()
        .child(ResultStrip::named("ra-empty-tabs", 0, |_, _, _| {}))
        .child(
            div()
                .w_full()
                .h(rems(12.))
                .child(EmptyState::new("ra-empty", AppIcon::Activity, "Nothing has run in this tab").description("Statements this tab sends, yours and an agent's, appear here.")),
        )
        .into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let activity = activity(window, cx);
    let result = result(window, cx);
    let table = table_tab(window, cx);
    v_flex()
        .id(RESULT_ACTIVITY.root)
        .w_full()
        .pb(rems(1.))
        .child(SectionHeader::new("ra-s1", "Query tab, Activity").meta("two results ready, the third statement running"))
        .child(activity)
        .child(SectionHeader::new("ra-s2", "Query tab, a result").meta("Refund totals"))
        .child(result)
        .child(SectionHeader::new("ra-s3", "The tab row").meta("quiet, running, after a failure"))
        .child(states())
        .child(SectionHeader::new("ra-s4", "Table tab").meta("Activity and one result"))
        .child(table)
        .child(SectionHeader::new("ra-s5", "Nothing run yet"))
        .child(empty())
        .test_support()
        .into_any_element()
}
