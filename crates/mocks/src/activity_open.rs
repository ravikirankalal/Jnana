//! Board `activity-open`: a result is never opened out in Activity. It shows
//! its first five rows, its row count and Open, which puts it in a tab (the
//! user chose this of three ways). With it: the row of tabs with opened
//! ones, an opened result kept only in part, and Open on a result already
//! open or no longer kept.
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
//! Not here: the components (`jnana_ui::system`), the live Activity and its
//! opened tabs (the query crate's `log_ui` and `opened`).

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_db::console::{Console, ConsoleDefaults, LineRole};
use jnana_db::{Column, Engine, Outcome, ResultSet, StatementKind, StatementResult};
use jnana_ui::AppIcon;
use jnana_ui::system::{BottomLine, Caption, IconButton, LogBlock, MarkKind, ResultItem, ResultStrip, SectionHeader};

use crate::result_activity::grid;
use crate::{Board, EntryPoint};

pub const ACTIVITY_OPEN_RESULTS: Board = Board {
    id: "activity-open",
    phase: "29",
    title: "Activity keeps the record; a result opens in a tab",
    note: "No result is opened out in Activity: it shows its first 5 rows as the engine's client prints them (without the client's count line), its count and Open, which puts it in a tab, where the grid is. An UPDATE, a COMMIT and a SELECT of nothing have no Open. Opened tabs stay until closed and say when they are from. The Terminal tab still opens results in place. Run again is offered for reads only.",
    entry_points: &[
        EntryPoint { place: "Open on a result's line", opens: "that result in a tab (there already: the tab is chosen)", new: true },
        EntryPoint { place: "Enter on the chosen block (today: its menu)", opens: "the same; a block with no Open keeps opening its menu, and Shift+F10 opens the menu on any", new: true },
        EntryPoint { place: "the block's menu, \"Open in a tab\"", opens: "the same; in place of Show all and Show less", new: true },
        EntryPoint { place: "the close button on an opened tab", opens: "closes it; the tab is not chosen first", new: true },
        EntryPoint { place: "a middle click on an opened tab", opens: "closes it", new: true },
        EntryPoint { place: "⌘W", opens: "unchanged: it closes the window's tab, never a result tab", new: false },
        EntryPoint { place: "Run again under a partly kept result", opens: "runs that read; its result arrives as the latest run's tabs", new: true },
    ],
    size: (1400., 1500.),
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

/// A result's columns and rows.
type Table = (&'static [(&'static str, &'static str)], &'static [&'static [&'static str]]);

/// A read of `total` rows: the first of them as the client prints them
/// (without its count line), then the block's count and Open.
fn result(mut block: LogBlock, total: usize, took: &'static str, shown: Table) -> LogBlock {
    let (columns, rows) = shown;
    let result = StatementResult {
        sql: String::new(),
        outcome: Outcome::Rows(ResultSet {
            columns: columns.iter().map(|(name, ty)| Column::new(*name, *ty)).collect(),
            cells: rows.iter().flat_map(|r| r.iter().map(|v| Some((*v).into()))).collect(),
            truncated: false,
        }),
        elapsed: Default::default(),
        error_kind: None,
        note: None,
        kind: StatementKind::Read,
        warnings: 0,
        sent: None,
    };
    let client = Console::new_with(Engine::Postgres, &ConsoleDefaults::jnana(Engine::Postgres)).formatter();
    for line in client.format_lines(&result, false).into_iter().filter(|l| l.role != LineRole::Footer) {
        block = block.raw_line(line.text);
    }
    block.took(took).outcome(MarkKind::Read, "Read").opens(total, |_, _| {})
}

/// Activity: results with rows, then the statements that have no Open.
fn activity() -> AnyElement {
    let count = result(
        LogBlock::new("ao-count", "SELECT count(*) FROM refunds WHERE status = 'open';").finished("18:40:02"),
        1,
        "3 ms",
        (COUNT_COLUMNS, COUNT_ROWS),
    );
    let three = result(
        LogBlock::new("ao-three", "SELECT id, status, amount FROM refunds WHERE status = 'open';").name("Open refunds").finished("18:40:10"),
        3,
        "6 ms",
        (REFUND_COLUMNS, REFUND_ROWS),
    );
    let many = result(
        LogBlock::new("ao-many", "SELECT id, status, total FROM orders ORDER BY placed_at;").name("Orders").finished("18:40:31"),
        10_000,
        "214 ms",
        (ORDER_COLUMNS, ORDER_ROWS),
    );
    let none = LogBlock::new("ao-none", "SELECT id FROM refunds WHERE amount < 0;")
        .finished("18:40:44")
        .took("2 ms")
        .outcome(MarkKind::Read, "Read")
        .opens(0, |_, _| {});
    let update = LogBlock::new("ao-update", "UPDATE refunds SET status = 'closed'\nWHERE opened_on < '2026-01-01' AND amount < 20;")
        .name("Close small refunds")
        .finished("18:41:12")
        .took("3.4 s")
        .outcome(MarkKind::InTransaction, "In transaction")
        .line("UPDATE 41");
    let commit = LogBlock::new("ao-commit", "COMMIT;").finished("18:41:20").took("5 ms").outcome(MarkKind::Committed, "Committed");

    v_flex().w_full().child(count).child(three).child(many).child(none).child(update).child(commit).into_any_element()
}

fn column(id: &'static str, title: &'static str, meta: &'static str, body: AnyElement) -> AnyElement {
    v_flex().flex_1().min_w_0().child(SectionHeader::new(id, title).meta(meta)).child(body).into_any_element()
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
    let block = result(
        LogBlock::new("ao-o1-block", "SELECT id, status, total FROM orders WHERE status = 'held';").name("Held orders").finished("18:42:05"),
        128,
        "9 ms",
        (ORDER_COLUMNS, ORDER_ROWS),
    )
    .selected(true);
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
        .child(block)
        .child(Caption::new("ao-o2-c", "after Open: that tab is chosen, no second one"))
        .child(one_latest("ao-o2", 2).item(tab()))
        .child(Caption::new("ao-o3-c", "rows no longer kept"))
        .child(gone)
        .into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let record = activity();
    let again = already_and_gone();
    let kept = partly_kept(window, cx);
    v_flex()
        .id(ACTIVITY_OPEN_RESULTS.root)
        .w_full()
        .px(rems(1.))
        .pb(rems(1.))
        .gap(rems(0.8))
        .child(
            h_flex()
                .w_full()
                .items_start()
                .gap(rems(1.6))
                .child(column("ao-record", "Activity", "first 5 rows, then Open", record))
                .child(column("ao-again", "Open again, or not kept", "Activity", again)),
        )
        .child(SectionHeader::new("ao-tabs", "The row of tabs").meta("opened ones say when they are from and close"))
        .child(tab_rows())
        .child(SectionHeader::new("ao-kept", "Kept only in part").meta("an older result"))
        .child(kept)
        .test_support()
        .into_any_element()
}
