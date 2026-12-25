//! Board `activity-open`: results are never opened out in Activity; a result
//! with rows opens in a tab of its own. Three ways to say a result in
//! Activity (A, B, C), the row of tabs with opened ones, an opened result
//! kept only in part, and Open on a result already open or no longer kept.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Warning ink stays on "from 18:42" alone.
//! - Type: the block's own; the result's line in the small muted face.
//! - Layout: Activity is a record, one short block per statement; reading
//!   rows happens in tabs.
//! - One idea: a result's last line is its row count and Open. Nothing else
//!   changes, and where there is nothing to open nothing stands.
//!
//! Open stands only on a result with at least one row (`LogBlock`'s rule).
//! "Run again" on a partly kept result is for reads only: a write that
//! returned rows is never offered to run again from its tab.
//!
//! The Terminal tab is not touched.
//!
//! Not here: the components (`jnana_ui::system`), the live Activity (the
//! query crate's `log_ui`).

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{BottomLine, Caption, IconButton, LogBlock, MarkKind, ResultItem, ResultStrip, SectionHeader};

use crate::result_activity::grid;
use crate::{Board, EntryPoint};

pub const ACTIVITY_OPEN_RESULTS: Board = Board {
    id: "activity-open",
    phase: "29",
    title: "Activity keeps the record; a result opens in a tab",
    note: "No result is opened out in Activity: each one with rows offers Open, which puts it in a tab. A shows the first 5 rows; B shows no rows; C shows results of up to 5 rows and no rows of a larger one. An UPDATE, a COMMIT and a SELECT of nothing have no Open. Opened tabs stay until closed and say when they are from. The Terminal tab still opens results in place. Run again is offered for reads only.",
    entry_points: &[
        EntryPoint { place: "Open on a result's line", opens: "that result in a tab (there already: the tab is chosen)", new: true },
        EntryPoint { place: "Enter on the chosen block (today: its menu)", opens: "the same; a block with no Open keeps opening its menu, and Shift+F10 opens the menu on any", new: true },
        EntryPoint { place: "the block's menu, \"Open in a tab\"", opens: "the same; in place of Show all and Show less", new: true },
        EntryPoint { place: "the close button on an opened tab", opens: "closes it; the tab is not chosen first", new: true },
        EntryPoint { place: "a middle click on an opened tab", opens: "closes it", new: true },
        EntryPoint { place: "⌘W", opens: "unchanged: it closes the window's tab, never a result tab", new: false },
        EntryPoint { place: "Run again under a partly kept result", opens: "runs that read; its result arrives as the latest run's tabs", new: true },
    ],
    size: (1760., 1600.),
    root: "activity-open",
    render,
};

const COUNT_COLUMNS: &[(&str, &str)] = &[("count", "bigint")];
const COUNT_ROWS: &[&[&str]] = &[&["3"]];
const REFUND_COLUMNS: &[(&str, &str)] = &[("id", "bigint"), ("status", "text"), ("amount", "numeric(8,2)")];
const REFUND_ROWS: &[&[&str]] = &[&["1042", "open", "12.50"], &["1043", "open", "8.00"], &["1051", "open", "19.99"]];
const ORDER_COLUMNS: &[(&str, &str)] = &[("id", "bigint"), ("status", "text"), ("total", "numeric(10,2)")];
const ORDER_ROWS: &[&[&str]] = &[
    &["5001", "held", "88.00"],
    &["5004", "held", "12.00"],
    &["5009", "held", "140.50"],
    &["5012", "held", "9.99"],
    &["5017", "held", "55.25"],
];
const KEPT_ORDER_ROWS: &[&[&str]] = &[
    &["5001", "held", "88.00"],
    &["5004", "held", "12.00"],
    &["5009", "held", "140.50"],
    &["5012", "held", "9.99"],
    &["5017", "held", "55.25"],
    &["5020", "held", "31.00"],
    &["5023", "held", "7.40"],
    &["5031", "held", "62.10"],
];

/// The three ways for a result in Activity.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// The first five rows, then the line.
    FirstRows,
    /// The line alone.
    LineOnly,
    /// A small result in full, a larger one the line alone.
    SmallInFull,
}

/// A grid's id, columns and rows.
type Table = (&'static str, &'static [(&'static str, &'static str)], &'static [&'static [&'static str]]);

struct Ids {
    blocks: [&'static str; 6],
    grids: [&'static str; 3],
}

/// The six blocks, the same in each way.
fn blocks(way: Way, ids: Ids, window: &mut Window, cx: &mut App) -> AnyElement {
    let [count_id, three_id, many_id, none_id, update_id, commit_id] = ids.blocks;
    let [count_grid, three_grid, many_grid] = ids.grids;

    // A result with rows, `total` of them, `shown` in the block.
    let result = |block: LogBlock, total: usize, took: &'static str, shown: Table, window: &mut Window, cx: &mut App| {
        let in_full = match way {
            Way::FirstRows => true,
            Way::LineOnly => false,
            Way::SmallInFull => total <= 5,
        };
        let block = block.took(took).outcome(MarkKind::Read, "Read").opens(total, |_, _| {});
        // B's line carries the time; so does C's where it shows no rows.
        let block = if way == Way::LineOnly || !in_full { block.time_in_line() } else { block };
        if !in_full {
            return block;
        }
        let (id, columns, rows) = shown;
        let (height, table) = grid(id, columns, rows, window, cx);
        let said = if rows.len() < total { format!("Result grid, first {} of {total} rows", rows.len()) } else { format!("Result grid, {total} rows") };
        block.grid(said, height, table)
    };

    let count = result(
        LogBlock::new(count_id, "SELECT count(*) FROM refunds WHERE status = 'open';").finished("18:40:02"),
        1,
        "3 ms",
        (count_grid, COUNT_COLUMNS, COUNT_ROWS),
        window,
        cx,
    );
    let three = result(
        LogBlock::new(three_id, "SELECT id, status, amount FROM refunds WHERE status = 'open';").name("Open refunds").finished("18:40:10"),
        3,
        "6 ms",
        (three_grid, REFUND_COLUMNS, REFUND_ROWS),
        window,
        cx,
    );
    let many = result(
        LogBlock::new(many_id, "SELECT id, status, total FROM orders ORDER BY placed_at;").name("Orders").finished("18:40:31"),
        10_000,
        "214 ms",
        (many_grid, ORDER_COLUMNS, ORDER_ROWS),
        window,
        cx,
    );
    let none = LogBlock::new(none_id, "SELECT id FROM refunds WHERE amount < 0;")
        .finished("18:40:44")
        .took("2 ms")
        .outcome(MarkKind::Read, "Read")
        .opens(0, |_, _| {});
    let update = LogBlock::new(update_id, "UPDATE refunds SET status = 'closed'\nWHERE opened_on < '2026-01-01' AND amount < 20;")
        .name("Close small refunds")
        .finished("18:41:12")
        .took("3.4 s")
        .outcome(MarkKind::InTransaction, "In transaction")
        .line("UPDATE 41");
    let commit = LogBlock::new(commit_id, "COMMIT;").finished("18:41:20").took("5 ms").outcome(MarkKind::Committed, "Committed");

    v_flex().w_full().child(count).child(three).child(many).child(none).child(update).child(commit).into_any_element()
}

fn column(id: &'static str, letter: &'static str, meta: &'static str, body: AnyElement) -> AnyElement {
    v_flex().flex_1().min_w_0().child(SectionHeader::new(id, letter).meta(meta)).child(body).into_any_element()
}

fn ways(window: &mut Window, cx: &mut App) -> AnyElement {
    let a = blocks(
        Way::FirstRows,
        Ids { blocks: ["ao-a-count", "ao-a-three", "ao-a-many", "ao-a-none", "ao-a-update", "ao-a-commit"], grids: ["ao-a-g1", "ao-a-g3", "ao-a-gm"] },
        window,
        cx,
    );
    let b = blocks(
        Way::LineOnly,
        Ids { blocks: ["ao-b-count", "ao-b-three", "ao-b-many", "ao-b-none", "ao-b-update", "ao-b-commit"], grids: ["ao-b-g1", "ao-b-g3", "ao-b-gm"] },
        window,
        cx,
    );
    let c = blocks(
        Way::SmallInFull,
        Ids { blocks: ["ao-c-count", "ao-c-three", "ao-c-many", "ao-c-none", "ao-c-update", "ao-c-commit"], grids: ["ao-c-g1", "ao-c-g3", "ao-c-gm"] },
        window,
        cx,
    );
    h_flex()
        .w_full()
        .items_start()
        .gap(rems(1.6))
        .child(column("ao-a", "A", "first 5 rows", a))
        .child(column("ao-b", "B", "no rows", b))
        .child(column("ao-c", "C", "up to 5 rows in full", c))
        .into_any_element()
}

/// A row with the latest run's two tabs.
fn latest(id: &'static str, selected: usize) -> ResultStrip {
    ResultStrip::named(id, selected, |_, _, _| {})
        .on_close(|_, _, _| {})
        .statements(9)
        .item(ResultItem::new(1, "Open refunds").rows(3))
        .item(ResultItem::new(2, "Refund totals").rows(2))
}

/// The same with one tab of the latest run, for a column's width.
fn one_latest(id: &'static str, selected: usize) -> ResultStrip {
    ResultStrip::named(id, selected, |_, _, _| {})
        .on_close(|_, _, _| {})
        .statements(9)
        .item(ResultItem::new(1, "Open refunds").rows(3))
}

/// A tab opened from Activity.
fn opened(number: usize, name: &'static str, rows: usize, from: &'static str) -> ResultItem {
    ResultItem::new(number, name).rows(rows).as_of(from).closable()
}

fn tab_rows() -> AnyElement {
    let two = latest("ao-s1", 3).item(opened(4, "Held orders", 128, "18:42")).item(opened(7, "Count lines", 1, "18:30"));
    let more = latest("ao-s2", 4)
        .item(opened(4, "Held orders", 128, "18:42"))
        .item(opened(7, "Count lines", 1, "18:30"))
        .item(opened(3, "Orders", 500, "18:21").more())
        .hidden(0, 4);
    let narrow = ResultStrip::named("ao-s3", 1, |_, _, _| {})
        .on_close(|_, _, _| {})
        .statements(9)
        .item(opened(4, "Held orders", 128, "18:42"))
        .hidden(2, 3);
    v_flex()
        .w_full()
        .gap(rems(0.4))
        .child(Caption::new("ao-s1-c", "the latest run's two tabs, then two opened"))
        .child(two)
        .child(Caption::new("ao-s2-c", "more than fit"))
        .child(more)
        .child(Caption::new("ao-s3-c", "narrow window"))
        .child(div().w(rems(32.)).child(narrow))
        .into_any_element()
}

fn partly_kept(window: &mut Window, cx: &mut App) -> AnyElement {
    let strip = one_latest("ao-p", 2).item(opened(3, "Orders", 500, "18:42").more());
    let (height, table) = grid("ao-p-grid", ORDER_COLUMNS, KEPT_ORDER_ROWS, window, cx);
    let run = IconButton::labelled("ao-p-run", AppIcon::Run, "Run again").into_any_element();
    let line = BottomLine::new().count(Some("500 of 10,000 rows kept".into())).hint(Some("from 18:42".into())).end(Some(run));
    v_flex().w_full().child(strip).child(div().w_full().h(height).child(table)).child(line).into_any_element()
}

fn already_and_gone() -> AnyElement {
    let block = |id: &'static str| {
        LogBlock::new(id, "SELECT id, status, total FROM orders WHERE status = 'held';")
            .name("Held orders")
            .finished("18:42:05")
            .took("9 ms")
            .time_in_line()
            .outcome(MarkKind::Read, "Read")
            .opens(128, |_, _| {})
            .selected(true)
    };
    let tab = || opened(4, "Held orders", 128, "18:42");
    let gone = LogBlock::new("ao-gone", "SELECT id, status, amount FROM refunds;")
        .name("All refunds")
        .finished("17:02:40")
        .took("11 ms")
        .outcome(MarkKind::Read, "Read")
        .line("44 rows");
    v_flex()
        .w_full()
        .gap(rems(0.4))
        .child(Caption::new("ao-o1-c", "its tab is there already"))
        .child(one_latest("ao-o1", 0).item(tab()))
        .child(block("ao-o1-block"))
        .child(Caption::new("ao-o2-c", "after Open: that tab is chosen, no second one"))
        .child(one_latest("ao-o2", 2).item(tab()))
        .child(Caption::new("ao-o3-c", "rows no longer kept"))
        .child(gone)
        .into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let ways = ways(window, cx);
    let kept = partly_kept(window, cx);
    v_flex()
        .id(ACTIVITY_OPEN_RESULTS.root)
        .w_full()
        .px(rems(1.))
        .pb(rems(1.))
        .gap(rems(0.8))
        .child(ways)
        .child(SectionHeader::new("ao-tabs", "The row of tabs").meta("opened ones say when they are from and close"))
        .child(tab_rows())
        .child(
            h_flex()
                .w_full()
                .items_start()
                .gap(rems(1.6))
                .child(column("ao-kept", "Kept only in part", "an older result", kept))
                .child(column("ao-again", "Open again, or not kept", "Activity", already_and_gone())),
        )
        .test_support()
        .into_any_element()
}
