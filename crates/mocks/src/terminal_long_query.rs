//! Board `terminal-long-query`: a statement pages long folds in its block, as
//! a long result does (the user: "in the terminal tab, just like results, the
//! query should also get minified in cases where the query is really long …
//! If he's interested, he can expand").
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Danger only on the number of the line that failed.
//! - Type: none new; the line that opens it is the result's own.
//! - Layout: the first eight rows, then that line on the text line, under the
//!   code it belongs to. The result's stands at the block's left edge beside
//!   its count, with the result between the two.
//! - One idea: one pattern for both. "Show all 214 lines" is the statement,
//!   "Show all 128 rows" the result; they fold back with "Show fewer lines"
//!   and "Show less".
//!
//! Reviewed against the defaults it could fall into: a fade over the last line
//! says "more" but not how much; a small scrolling box inside the block is a
//! second scroll under the pointer; the last line under the fold is mostly
//! ");" and would part the fold's line from what it opens.
//!
//! Not here: the rule (`jnana_ui::system::StatementFold`), the statement and
//! its line (`StatementLines`, `ShowAllLine`), the grid (the query crate's) and
//! the prompt, which never folds.

use gpui_kit::component::{ActiveTheme as _, Sizable as _, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle, SharedString, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_ui::sql_hl::{highlights, slice};
use jnana_ui::system::{
    AgentMark, BlockFrame, BlockHead, BlockLine, BlockOutcome, BlockTime, GridBox, MarkKind, OutputSurface, ResultBar, RowReveal, SectionHeader, ShowAllLine, StatementFold,
    StatementLines, StatementRow, Tone, WhoMark, YouMark,
};

use crate::result_activity::grid;
use crate::{Board, EntryPoint};

pub const LONG_QUERY: Board = Board {
    id: "terminal-long-query",
    phase: "44",
    title: "Terminal tab: a long query folds, as its result does",
    note: "From 16 rows as drawn a statement shows its first 8 and \"Show all 214 lines\". The line that failed stays in sight with its number. It folds as soon as it is sent, so nothing moves when the result comes. Shown whole: a shorter one, one still typed, one waiting for your OK.",
    entry_points: &[
        EntryPoint { place: "\"Show all 214 lines\" under a folded query; a click, or ↵ or Space while it has the keyboard", opens: "the whole query, in place", new: true },
        EntryPoint { place: "\"Show fewer lines\" under an opened one", opens: "its first lines; the block's head comes into view, the keyboard goes to \"Show all\"", new: true },
        EntryPoint { place: "\"Show less\" on the block's head", opens: "folds what is open there: the result as today, the query too", new: false },
        EntryPoint { place: "the chosen block's menu (right click, ↵ or ⇧F10): \"Show all lines\" or \"Show fewer lines\", over the result's own", opens: "the same two, by keyboard", new: true },
        EntryPoint { place: "Copy statement, Copy both and Rename query… in that menu", opens: "unchanged: always the whole query", new: false },
        EntryPoint { place: "↑ at the prompt, ⌃R (search history)", opens: "unchanged: the whole query at the prompt, never folded", new: false },
        EntryPoint { place: "arriving at the block from the Agent panel", opens: "unchanged: the block, folded", new: false },
    ],
    size: (900., 4300.),
    root: "terminal-long-query",
    render,
};

/// The Terminal's rule for a result.
const ROWS: RowReveal = RowReveal { limit: 10, cap: 500 };
const COLUMNS: &[(&str, &str)] = &[("customer_id", "bigint"), ("orders", "bigint"), ("revenue", "numeric(12,2)")];
const RESULT: &[&[&str]] = &[
    &["118", "42", "8,120.50"],
    &["204", "39", "7,904.00"],
    &["87", "35", "7,310.25"],
    &["311", "31", "6,882.10"],
    &["52", "30", "6,540.00"],
    &["420", "28", "6,118.75"],
    &["19", "27", "5,990.40"],
    &["266", "25", "5,401.00"],
    &["178", "24", "5,288.60"],
    &["93", "22", "4,975.15"],
];
/// Characters in a row of a block this wide.
const WIDE: usize = 112;
/// The narrow pane, in px, and its characters.
const NARROW_PX: f32 = 430.;
const NARROW: usize = 50;

/// Twenty-four lines: folded elsewhere, opened here.
const TWENTY_FOUR: &str = "WITH monthly AS (
  SELECT
    o.customer_id,
    date_trunc('month', o.placed_at) AS month,
    count(*) AS orders,
    sum(o.total) AS revenue
  FROM public.orders o
  JOIN public.customers c ON c.id = o.customer_id
  WHERE o.status <> 'cancelled'
    AND c.country IN ('NL', 'BE', 'DE')
  GROUP BY o.customer_id, month
),
ranked AS (
  SELECT
    customer_id,
    orders,
    revenue,
    rank() OVER (PARTITION BY month ORDER BY revenue DESC) AS place
  FROM monthly
)
SELECT customer_id, orders, revenue
FROM ranked
WHERE place <= 10
ORDER BY revenue DESC;";
/// Twelve: nothing changes.
const TWELVE: &str = "SELECT
  c.country,
  count(*) AS orders,
  sum(o.total) AS revenue,
  avg(o.total) AS average,
  max(o.placed_at) AS latest
FROM public.orders o
JOIN public.customers c ON c.id = o.customer_id
WHERE o.status = 'paid'
GROUP BY c.country
ORDER BY revenue DESC
LIMIT 3;";

/// A report of 214 lines, a column for each week; the last line closes it.
/// Line 180 names a column that isn't there.
fn report() -> String {
    let mut lines = vec!["SELECT".to_string(), "  o.customer_id,".into(), "  count(*) AS orders,".into(), "  sum(o.total) AS revenue,".into()];
    for week in 1..=205 {
        let column = if lines.len() + 1 == 180 { "o.refund_total" } else { "o.total" };
        lines.push(format!("  sum({column}) FILTER (WHERE o.week = {week}) AS week_{week},"));
    }
    lines.extend(["  max(o.placed_at) AS latest", "FROM public.orders o", "WHERE o.status = 'paid'", "GROUP BY o.customer_id", "ORDER BY revenue DESC;"].map(String::from));
    lines.join("\n")
}

fn key(id: &str, what: &str) -> SharedString {
    format!("{id}-{what}").into()
}

/// A statement as a block draws it in a pane with `room` characters in a row.
pub(crate) fn statement(id: &str, sql: &str, room: usize, failed: Option<usize>, open: bool, cx: &App) -> StatementLines {
    let colours = highlights(sql, cx.theme());
    let mut start = 0;
    let rows = sql
        .split('\n')
        .map(|line| {
            let styles = slice(&colours.full_styles, start..start + line.len());
            start += line.len() + 1;
            StatementRow::Typed { text: line.to_string(), highlights: styles }
        })
        .collect();
    let lines = StatementLines::new(rows).labelled(key(id, "sql"), sql.to_string());
    match StatementFold::of(sql.split('\n').map(|line| line.chars().count()), room, failed) {
        Some(fold) if open => lines.opened(fold, ShowAllLine::less(key(id, "less-lines"), fold.show_less_words(), |_, _, _| {})),
        Some(fold) => lines.folded(fold, ShowAllLine::new(key(id, "all-lines"), fold.show_all_words(), |_, _, _| {})),
        None => lines,
    }
}

/// Who ran it, its name or the agent's reason, and how it ended.
struct Head {
    name: &'static str,
    agent: Option<&'static str>,
    took: Option<&'static str>,
    ended: (MarkKind, &'static str),
}

const READ: Head = Head { name: "Revenue per week", agent: None, took: Some("48 ms"), ended: (MarkKind::Read, "Read") };

fn block(id: &'static str, head: Head, statement: StatementLines) -> BlockFrame {
    let part = |what: &str| key(id, what);
    let who = match head.agent {
        Some(_) => WhoMark::new(part("who"), "LedgerBot", AgentMark::new(part("mark"), "LedgerBot").small()),
        None => WhoMark::new(part("who"), "You", YouMark::new(part("mark")).small()),
    };
    let (kind, word) = head.ended;
    let line = BlockHead::new(part("head")).who(who).name(part("name"), head.name);
    let line = match head.agent {
        Some(reason) => line.reason(Some(part("reason").into()), reason),
        None => line,
    };
    let line = match head.took {
        Some(took) => line.time(BlockTime::finished(part("at"), "18:41:02")).time(BlockTime::taken(part("took"), took)),
        None => line,
    };
    BlockFrame::new(part("block")).head(line.outcome(BlockOutcome::new(part("state"), kind, word, word))).content(statement)
}

/// The block's result: its first `shown` rows of `total`.
fn result(block: BlockFrame, id: &'static str, shown: usize, total: usize, window: &mut Window, cx: &mut App) -> BlockFrame {
    let (height, table) = grid(id, COLUMNS, &RESULT[..shown], window, cx);
    let bar = ResultBar::new(key(id, "bar"), key(id, "view"), jnana_db::fmt::counted(total as u64, "row"), false, |_, _, _| {});
    let bar = match ROWS.hidden(total, false) {
        Some(hidden) => bar.left(ShowAllLine::new(key(id, "all-rows"), ROWS.show_all_words(total, hidden, true, ""), |_, _, _| {})),
        None => bar,
    };
    block.content(GridBox::new(key(id, "grid"), "Result grid", height, table)).content(bar)
}

fn error(id: &'static str) -> OutputSurface {
    let lines = ["ERROR:  column o.refund_total does not exist", "LINE 180:   sum(o.refund_total) FILTER (WHERE o.week = 176) AS week_176,", "                ^"];
    OutputSurface::new(key(id, "output"), key(id, "x"), key(id, "x-bar"), key(id, "group"), &ScrollHandle::new())
        .lines(lines.map(|line| div().whitespace_nowrap().child(line).into_any_element()))
        .said_as(Some(Tone::Danger))
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let report = report();
    let endless = format!("SELECT * FROM public.orders WHERE id IN ({});", (5001..).map(|id: u32| id.to_string()).take(650).collect::<Vec<_>>().join(", "));
    let long = |id: &'static str, cx: &App| statement(id, &report, WIDE, None, false, cx);

    let folded = block("lq-folded", READ, long("lq-folded", cx));
    let folded = result(folded, "lq-folded", 10, 128, window, cx);
    let opened = block("lq-opened", Head { name: "Top customers per month", ..READ }, statement("lq-opened", TWENTY_FOUR, WIDE, None, true, cx));
    let opened = result(opened, "lq-opened", 3, 3, window, cx);
    let failed = Head { took: Some("3 ms"), ended: (MarkKind::Failed, "Failed"), ..READ };
    let failed = block("lq-failed", failed, statement("lq-failed", &report, WIDE, Some(179), false, cx)).content(error("lq-failed"));
    let sent = Head { agent: Some("To find the weeks the refunds report leaves out"), took: None, ended: (MarkKind::Running, "Running"), ..READ };
    let sent = block("lq-sent", sent, long("lq-sent", cx));
    let running = block("lq-running", Head { took: None, ended: (MarkKind::Running, "Running"), ..READ }, long("lq-running", cx))
        .content(BlockLine::new("lq-running-still", "Still running · ⌃C or Esc cancels"));
    let one = |id: &'static str, name: &'static str, sql: &'static str, cx: &App| {
        block(id, Head { name, took: Some("2 ms"), ended: (MarkKind::Ran, "Done"), ..READ }, statement(id, sql, WIDE, None, false, cx))
    };
    let before = one("lq-several-1", "Set the schema", "SET search_path TO public;", cx);
    let middle = result(block("lq-several-2", READ, long("lq-several-2", cx)), "lq-several-2", 3, 3, window, cx);
    let after = one("lq-several-3", "Back to the default", "RESET search_path;", cx);
    let ordinary = result(block("lq-ordinary", Head { name: "Revenue per country", ..READ }, statement("lq-ordinary", TWELVE, WIDE, None, false, cx)), "lq-ordinary", 3, 3, window, cx);
    let one_line = result(block("lq-endless", Head { name: "Orders by id", ..READ }, statement("lq-endless", &endless, WIDE, None, false, cx)), "lq-endless", 3, 3, window, cx);
    let narrow = result(block("lq-narrow", READ, statement("lq-narrow", &report, NARROW, None, false, cx)), "lq-narrow", 10, 128, window, cx);

    let theme = cx.theme();
    let state = |id: &'static str, title: &'static str, width: Option<f32>, blocks: Vec<BlockFrame>| {
        let pane = v_flex().w_full().when_some(width, |pane, width| pane.w(px(width)).border_r_1().border_color(theme.border)).children(blocks);
        v_flex().w_full().child(SectionHeader::new(id, title)).child(pane)
    };
    v_flex()
        .id(LONG_QUERY.root)
        .w_full()
        .pb(rems(1.))
        .bg(theme.background)
        .child(state("lq-h1", "A long query and its result, both folded", None, vec![folded]))
        .child(state("lq-h2", "Opened", None, vec![opened]))
        .child(state("lq-h3", "An error at line 180", None, vec![failed]))
        .child(state("lq-h4", "Just sent by an agent", None, vec![sent]))
        .child(state("lq-h5", "Running", None, vec![running]))
        .child(state("lq-h6", "Several statements in one input", None, vec![before, middle, after]))
        .child(state("lq-h7", "Twelve lines: as today", None, vec![ordinary]))
        .child(state("lq-h8", "One endless line", None, vec![one_line]))
        .child(state("lq-h9", "A narrow pane", Some(NARROW_PX), vec![narrow]))
        .test_support()
        .into_any_element()
}
