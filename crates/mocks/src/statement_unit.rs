//! A statement and what came back as one compact unit (board
//! `statement-unit`), as built: in the Terminal and in Activity, and the same
//! query at SQL's one size in a table tab and a query tab.
//!
//! Design: no new colour or face. SQL is 12.5 px everywhere (the user's
//! choice). The one idea is a 22 px row, the height of a result row: the head,
//! each line of the statement, the grid's header and the result's last line
//! each take one. Inside a unit nothing is apart; between units, one hairline
//! with the same space above and below. No card. The last line holds "Show
//! all" or "Show less" at its left and, always at its right end, the row count
//! and Grid | Raw.
//!
//! Every block is the app's `LogBlock` and every grid its `ResultsGrid`.
//!
//! Not here: the grid (the query crate), the blocks' parts
//! (`jnana_ui::system`), the Terminal's prompt, margin, agent line and
//! Run-anyway question (its own views; drawn here from the shared parts only
//! to show their rhythm).

use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Size, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString, Styled as _, StyledText, TestSupportExt as _, Window,
    div, px, rems,
};
use jnana_db::{Column, ResultSet};
use jnana_query::ResultsGrid;
use jnana_ui::system::{
    AgentMark, BlockFrame, BlockHead, BlockOutcome, CommitBar, LogActor, LogBlock, MarkKind, QueryBar, SectionHeader, StatementLines, StatementRow, UNIT_ROW,
    WhoMark,
};

use crate::{Board, EntryPoint};

pub const STATEMENT_UNIT: Board = Board {
    id: "statement-unit",
    phase: "29",
    title: "A statement and its result as one unit",
    note: "A run as Activity and as the Terminal draw it, with the Terminal's agent typing, a commit waiting for you and the prompt at its foot. Each line is 22 px. A result ends on one line: \"Show all\" or \"Show less\" at its left, the row count and Grid | Raw at its right end; with neither, the right part stays in that corner, as for the three rows of the second block. An opened result, whose foot may be far down, folds from its head too. An agent's reason has a line of its own, never cut short. \
           SQL is 12.5 px everywhere, at one preference (Preferences › Editor › Font size): the blocks, the prompt, a table tab's query and a query tab's editor (below).",
    entry_points: &[
        EntryPoint { place: "a result's last line: Grid | Raw", opens: "the same switch, at the right end of the line (was: a bar over the grid)", new: false },
        EntryPoint { place: "an opened block's head: Show less", opens: "the same fold, without scrolling to the foot (was: in the bar)", new: false },
        EntryPoint { place: "a result's last line: Show all / Show less, its right-click menu, Rename, the agent's mark, Show them", opens: "unchanged, on 22 px lines", new: false },
    ],
    size: (1860., 2200.),
    root: "statement-unit",
    render,
};

const SELECT: &str = "SELECT id, status, total FROM orders WHERE status = 'held';";
const UPDATE: &str = "UPDATE refunds SET status = 'closed' WHERE amount < 20;";
const MULTI: &str = "SELECT status, count(*) AS refunds, sum(amount) AS total\nFROM refunds\nWHERE opened_on >= '2026-01-01'\nGROUP BY status;";
const REASON: &str = "to check nothing is stuck before closing the refunds that are under twenty";

/// The app's grid of the first `shown` orders, at its compact rows, and the
/// height of its box.
fn grid(id: SharedString, shown: usize, window: &mut Window, cx: &mut App) -> (Pixels, AnyElement) {
    let header = rems(UNIT_ROW).to_pixels(window.rem_size());
    let boxed = SharedString::from(format!("{id}-box"));
    let table = window.use_keyed_state(id, cx, |window, cx| {
        let cells = (0..shown).flat_map(|r| [(5001 + r * 3).to_string(), "held".to_string(), format!("{}.{:02}", 12 + (r * 37) % 480, (r * 29) % 100)].map(|v| Some(v.into()))).collect();
        let columns = [("id", "bigint"), ("status", "text"), ("total", "numeric(10,2)")].map(|(name, ty)| Column::new(name, ty)).to_vec();
        let grid = ResultsGrid::new(ResultSet { columns, cells, truncated: false }, window, cx);
        TableState::new(grid, window, cx).cell_selectable(true).row_selectable(true).row_header(false).col_selectable(false).sortable(true)
    });
    let element = DataTable::new(&table).with_size(Size::Size(px(22.))).stripe(false).bordered(false).header_row_height(header).accessibility_label("Result grid");
    (header + px(22.) * shown as f32, div().id(boxed).size_full().text_xs().child(element).into_any_element())
}

/// A SELECT with `shown` of `total` rows drawn.
fn select(id: &str, shown: usize, total: usize, window: &mut Window, cx: &mut App) -> LogBlock {
    let id = SharedString::from(id.to_string());
    let (height, table) = grid(SharedString::from(format!("{id}-grid")), shown, window, cx);
    LogBlock::new(id, SELECT)
        .name("Held orders")
        .finished("18:41:02")
        .took("9 ms")
        .outcome(MarkKind::Read, "Read")
        .rows(total, false, |_, _, _| {})
        .grid(format!("Result grid, {shown} of {total} rows"), height, table)
        .row_limit(5)
}

fn heading(id: &'static str, words: &'static str, meta: &'static str) -> AnyElement {
    SectionHeader::new(id, words).meta(meta).into_any_element()
}

/// The statements of one run.
fn run(part: &str, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let id = |name: &str| SharedString::from(format!("su-{part}-{name}"));
    let folded = select(&id("select"), 5, 12, window, cx).show_all(12, true, |_, _, _| {});
    let short = select(&id("short"), 3, 3, window, cx);
    let update = LogBlock::new(id("update"), UPDATE).finished("18:40:12").took("3.4 s").outcome(MarkKind::Committed, "Committed").line("UPDATE 41");
    let agent_grid = grid(id("agent-grid"), 5, window, cx);
    let agent = LogBlock::new(id("agent"), SELECT)
        .by(LogActor::Agent("LedgerBot".into()))
        .name("Held orders")
        .reason(REASON)
        .note("LedgerBot, step 7")
        .finished("18:41:09")
        .took("9 ms")
        .outcome(MarkKind::Read, "Read")
        .rows(128, false, |_, _, _| {})
        .grid("Result grid, first 5 of 128 rows", agent_grid.0, agent_grid.1)
        .row_limit(5)
        .show_all(128, true, |_, _, _| {});
    let error = LogBlock::new(id("error"), "SELECT id, amout FROM refunds;")
        .finished("18:41:20")
        .took("2 ms")
        .outcome(MarkKind::Failed, "Failed")
        .error_line("ERROR:  column \"amout\" does not exist")
        .error_line("LINE 1: SELECT id, amout FROM refunds;");
    let multi = LogBlock::new(id("multi"), MULTI).finished("18:42:07").took("8 ms").outcome(MarkKind::Read, "Read").line("(2 rows)");
    let opened = select(&id("opened"), 12, 12, window, cx).show_less(|_, _, _| {});
    let unsent = LogBlock::new(id("unsent"), "DELETE FROM refunds WHERE status = 'closed';")
        .unsent()
        .outcome(MarkKind::NotRun, "Not run")
        .note("Not sent: the run was stopped before its turn.");
    let running = LogBlock::new(id("running"), "SELECT customer_id, sum(total) FROM orders GROUP BY customer_id;")
        .took("0:14")
        .outcome(MarkKind::Running, "Running")
        .running("Still running · Esc cancels");
    [folded, short, update, error, agent, multi, opened, unsent, running].map(IntoElement::into_any_element).into()
}

/// A block of the Terminal's own, from the shared parts: an input line, and
/// over it who is at it.
fn input(id: &'static str, who: Option<(&'static str, &'static str)>, text: &'static str) -> BlockFrame {
    let part = |name: &str| SharedString::from(format!("{id}-{name}"));
    let mut block = BlockFrame::new(part("block"));
    if let Some((agent, doing)) = who {
        let mark = WhoMark::new(part("who"), agent, AgentMark::new(part("mark"), agent).small());
        block = block.head(BlockHead::new(part("head")).who(mark).name(part("name"), agent).reason(None, doing).outcome(BlockOutcome::none()));
    }
    block.content(StatementLines::new(vec![StatementRow::Typed { text: text.into(), highlights: Vec::new() }]))
}

/// What only the Terminal has, at its foot.
fn foot() -> Vec<AnyElement> {
    let waiting = CommitBar::new("su-commit", "LedgerBot is waiting for you to commit", "UPDATE 41 is not committed yet.")
        .prompt()
        .on_commit(|_, _, _| {})
        .on_roll_back(|_, _, _| {});
    vec![
        input("su-typing", Some(("LedgerBot", "typing")), "UPDATE refunds SET status = 'closed' WHERE am").into_any_element(),
        input("su-waits", None, UPDATE).content(waiting).into_any_element(),
        input("su-prompt", None, "select * from ref").into_any_element(),
    ]
}

/// A query tab's editor as words, its lines numbered, at SQL's size.
fn editor(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (size, line_height) = jnana_ui::system::sql_type(cx);
    let written: Vec<&'static str> = MULTI.lines().collect();
    let lines = crate::editor_tools::sql_lines(&written, cx).into_iter().enumerate().map(|(n, (line, styles))| {
        h_flex()
            .gap_3()
            .child(div().w(rems(1.5)).flex_none().text_right().text_color(theme.muted_foreground).child((n + 1).to_string()))
            .child(StyledText::new(line).with_highlights(styles))
    });
    v_flex()
        .id("su-editor")
        .test_support()
        .py_2()
        .font_family(theme.mono_font_family.clone())
        .text_size(size)
        .line_height(line_height)
        .text_color(theme.foreground)
        .children(lines)
        .into_any_element()
}

/// The same query at the same size in the other two places it shows.
fn elsewhere(cx: &App) -> AnyElement {
    let cell = |id: &'static str, words: &'static str, content: AnyElement| v_flex().flex_1().min_w_0().child(heading(id, words, "12.5 px")).child(content).into_any_element();
    let bar = QueryBar::new("su-bar", SELECT).limit(Some("1,000".into()), Vec::new(), |_, _, _| {}).run(false, |_, _, _| {});
    h_flex()
        .w_full()
        .items_start()
        .gap(rems(1.))
        .px(rems(1.))
        .pt(rems(1.5))
        .child(cell("su-h-table", "Table tab", bar.into_any_element()))
        .child(cell("su-h-editor", "Query tab", editor(cx)))
        .into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let terminal = run("t", window, cx);
    let activity = run("y", window, cx);
    let elsewhere = elsewhere(cx);
    let column = |id: &'static str, words: &'static str, meta: &'static str| v_flex().flex_1().min_w_0().child(heading(id, words, meta));
    v_flex()
        .id(STATEMENT_UNIT.root)
        .w_full()
        .pb(rems(1.))
        .child(
            h_flex()
                .w_full()
                .items_start()
                .gap(rems(1.))
                .px(rems(1.))
                .child(column("su-h-terminal", "Terminal", "a run, then what waits and the prompt").children(terminal).children(foot()))
                .child(column("su-h-activity", "Activity", "the same run").children(activity)),
        )
        .child(elsewhere)
        .test_support()
        .into_any_element()
}
