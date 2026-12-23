//! Folding an opened result back, in the Terminal tab and in a tab's
//! Activity (board `result-collapse`): "Show all" gets its opposite, under
//! the rows and in the result bar, and so does "Show more" of a printed
//! result.
//!
//! Design: nothing new in colour or type. The one idea is that the line that
//! opened the result is the line that folds it: same place, same shape, the
//! chevron turned. The bar's "Show less" is there for a result too tall to
//! scroll to its foot.
//!
//! Not here: the blocks, the bar and the line themselves
//! (`jnana_ui::system`), the grid (the query crate's `ResultsGrid`).

use gpui_kit::component::{Sizable as _, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_ui::AppIcon;
use jnana_ui::system::{
    BlockFrame, BlockHead, BlockOutcome, BlockTime, CappedLine, GridBox, LogBlock, MarkKind, OutputSurface, ResultBar, RowReveal, SectionHeader, ShowAllLine,
    StatementLines, StatementRow, WhoMark, YouMark,
};

use crate::result_activity::{grid, unchanged};
use crate::{Board, EntryPoint};

/// The rows a result shows folded: the Terminal tab's ten, Activity's five.
const TERMINAL: RowReveal = RowReveal { limit: 10, cap: 500 };
const ACTIVITY_ROWS: usize = 5;

pub const RESULT_COLLAPSE: Board = Board {
    id: "result-collapse",
    phase: "29",
    title: "Folding an opened result back",
    note: "An opened result says \"Show less\" in two places: at the left of its last line, where \"Show all\" was, and on the block's head, for a result too tall to scroll to its foot. The last line's right end holds the row count and Grid | Raw. Both go back to the first 10 rows (5 in Activity). A printed result opened with \"Show more\" gets the same line under it, back to its first 200 lines. \
           Behaviour: the block stays where the eye is. Folded from the foot, when its head is above the view, the head comes to the top; folded from the head, nothing scrolls. Focus lands on the \"Show all\" line, so Enter or Space opens it again. The keyboard reaches the fold from the block's menu too (\"Show less\", after the copies), with the block chosen: Enter or Shift+F10. No new shortcut. A sort or a cell selection does not survive, as it does not survive \"Show all\" today: the grid is built again each way. A saved transcript reopens folded, as today. \
           From the top: Activity folded, then opened; the Terminal tab folded, then opened; a result over 500 rows, its two ends; a printed result opened.",
    entry_points: &[
        EntryPoint { place: "\"Show less\" under an opened result (Terminal tab, Activity)", opens: "the result folded to its first 10 rows (5 in Activity)", new: true },
        EntryPoint { place: "\"Show less\" on an opened block's head", opens: "the same, without scrolling to the foot", new: true },
        EntryPoint { place: "the chosen block's menu (right-click, Enter or Shift+F10): \"Show all rows\" / \"Show less\"", opens: "the same two, from the keyboard", new: true },
        EntryPoint { place: "\"Show less\" under a printed result opened with \"Show more\"", opens: "its first 200 lines", new: true },
        EntryPoint { place: "\"Show all N rows\" and \"Show more\"", opens: "the opened result, as today", new: false },
    ],
    size: (900., 3000.),
    root: "result-collapse",
    render,
};

const COLUMNS: &[(&str, &str)] = &[("id", "bigint"), ("status", "text"), ("total", "numeric(10,2)")];
const ROWS: &[&[&str]] = &[
    &["5001", "held", "88.00"],
    &["5004", "held", "12.00"],
    &["5009", "held", "140.50"],
    &["5012", "held", "9.99"],
    &["5017", "held", "55.25"],
    &["5020", "held", "31.00"],
    &["5023", "held", "76.40"],
    &["5031", "held", "18.00"],
    &["5034", "held", "64.10"],
    &["5040", "held", "22.75"],
    &["5042", "held", "91.00"],
    &["5047", "held", "13.60"],
];
const LAST_ROWS: &[&[&str]] = &[&["6810", "held", "44.00"], &["6812", "held", "7.50"], &["6819", "held", "120.00"]];

const SQL: &str = "SELECT id, status, total FROM orders WHERE status = 'held';";

/// An Activity block with `shown` rows of its twelve drawn.
fn logged(id: &'static str, grid_id: &'static str, shown: usize, window: &mut Window, cx: &mut App) -> LogBlock {
    let (height, table) = grid(grid_id, COLUMNS, &ROWS[..shown], window, cx);
    LogBlock::new(id, SQL)
        .name("Held orders")
        .finished("18:41:02")
        .took("9 ms")
        .outcome(MarkKind::Read, "Read")
        .rows(ROWS.len(), false, |_, _, _| {})
        .grid(format!("Result grid, {shown} of {} rows", ROWS.len()), height, table)
        .row_limit(ACTIVITY_ROWS)
}

/// A Terminal block's head and statement, from the shared parts.
fn typed(id: &'static str) -> BlockFrame {
    let part = |name: &str| gpui_kit::SharedString::from(format!("{id}-{name}"));
    BlockFrame::new(part("block"))
        .head(
            BlockHead::new(part("head"))
                .who(WhoMark::new(part("who"), "You", YouMark::new(part("you")).small()))
                .time(BlockTime::finished(part("at"), "18:41:02"))
                .time(BlockTime::taken(part("took"), "9 ms"))
                .outcome(BlockOutcome::new(part("state"), MarkKind::Read, "Read", "Read")),
        )
        .content(StatementLines::new(vec![StatementRow::Typed { text: SQL.into(), highlights: Vec::new() }]))
}

/// The Terminal's grid and the result's last line: `count` as said, `open`
/// the line at its left.
fn result(block: BlockFrame, id: &'static str, count: &'static str, open: Option<ShowAllLine>, rows: &'static [&'static [&'static str]], window: &mut Window, cx: &mut App) -> BlockFrame {
    let part = |name: &str| gpui_kit::SharedString::from(format!("{id}-{name}"));
    let (height, table) = grid(id, COLUMNS, rows, window, cx);
    let mut bar = ResultBar::new(part("bar"), part("view"), count, false, |_, _, _| {});
    if let Some(open) = open {
        bar = bar.left(open);
    }
    block.content(GridBox::new(part("grid"), "Result grid", height, table)).content(bar)
}

/// The line under an opened result.
fn less(id: &'static str) -> ShowAllLine {
    ShowAllLine::less(id, TERMINAL.show_less_words(), |_, _, _| {})
}

fn printed() -> AnyElement {
    let lines = [" id   | status | total", "------+--------+-------", " 6810 | held   |  44.00", " 6812 | held   |   7.50", " 6819 | held   | 120.00", "(812 rows)"];
    let scroll = ScrollHandle::new();
    let surface = OutputSurface::new("rc-printed-content", "rc-printed-x", "rc-printed-bar", "rc-printed-group", &scroll)
        .lines(lines.map(|l| div().whitespace_nowrap().child(l).into_any_element()));
    typed("rc-printed")
        .content(unchanged("rc-printed-above", AppIcon::Table, "The lines above (unchanged)", "All of them, once \"Show more\" has been pressed to the end."))
        .content(surface)
        .content(ShowAllLine::less("rc-printed-less", ("Show less".into(), "Show less: the first 200 lines".into()), |_, _, _| {}))
        .into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let folded = logged("rc-folded", "rc-grid-folded", ACTIVITY_ROWS, window, cx).show_all(ROWS.len(), true, |_, _, _| {});
    let opened = logged("rc-opened", "rc-grid-opened", ROWS.len(), window, cx).show_less(|_, _, _| {});
    let words = TERMINAL.show_all_words(ROWS.len(), ROWS.len() - TERMINAL.limit, true, "");
    let short = result(typed("rc-short"), "rc-short", "12 rows", Some(ShowAllLine::new("rc-short-all", words, |_, _, _| {})), &ROWS[..TERMINAL.limit], window, cx);
    let whole = result(typed("rc-whole"), "rc-whole", "12 rows", Some(less("rc-whole-less")), ROWS, window, cx);
    let count = "812 rows · first 500 shown, 312 not";
    let top = result(typed("rc-tall"), "rc-tall", count, None, &ROWS[..4], window, cx);
    let (height, last) = grid("rc-tall-end", COLUMNS, LAST_ROWS, window, cx);
    let foot = BlockFrame::new("rc-tall-foot")
        .content(GridBox::new("rc-tall-foot-grid", "Result grid, its last rows", height, last))
        .content(CappedLine::new("rc-tall-capped", "Showing the first 500 of 812 rows; the other 312 are not shown here. Copy the result to get all of them, or run it in a query tab."))
        .content(ResultBar::new("rc-tall-bar", "rc-tall-view", count, false, |_, _, _| {}).left(less("rc-tall-less")));
    v_flex()
        .id(RESULT_COLLAPSE.root)
        .w_full()
        .pb(rems(1.))
        .child(SectionHeader::new("rc-s1", "Activity, folded").meta("5 of 12 rows"))
        .child(folded)
        .child(SectionHeader::new("rc-s2", "Activity, opened").meta("Show less on the head and on the last line"))
        .child(opened)
        .child(SectionHeader::new("rc-s3", "Terminal tab, folded").meta("10 of 12 rows"))
        .child(short)
        .child(SectionHeader::new("rc-s4", "Terminal tab, opened"))
        .child(whole)
        .child(SectionHeader::new("rc-s5", "Over 500 rows, the top").meta("no need to reach the foot: Show less is on the head"))
        .child(top)
        .child(SectionHeader::new("rc-s6", "Over 500 rows, the foot").meta("after the 500th row"))
        .child(foot)
        .child(SectionHeader::new("rc-s7", "A printed result, opened"))
        .child(printed())
        .test_support()
        .into_any_element()
}
