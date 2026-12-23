//! A statement and what came back as one compact unit (board
//! `statement-unit`), in the Terminal and in Activity: today's block beside two
//! directions for the new one, then a run of blocks in the recommended one.
//!
//! Design: no new colour or face. The query is as large as the result and a
//! table tab's query, 12.5 px (the user's choice), here and in the query tab's
//! editor, drawn as words beside a table tab. The one idea is a 22 px row,
//! the height of a result row already: the head, each line of the statement,
//! the grid's header and its "Show all" line each take one. Inside a unit
//! nothing is apart; between units, one hairline with the same space above and
//! below. No card.
//!
//! "Today" is the shipped `LogBlock`; A and B are the same parts asked for
//! `unit`, which goes when the chosen direction becomes the parts' only look.
//! Every grid is the app's (`jnana_query::ResultsGrid`) at its compact rows.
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
    AgentMark, BlockFrame, BlockHead, BlockOutcome, CommitBar, LogActor, LogBlock, MarkKind, QueryBar, ResultAt, SectionHeader, StatementLines, StatementRow,
    UNIT_ROW, WhoMark,
};

use crate::{Board, EntryPoint};

pub const STATEMENT_UNIT: Board = Board {
    id: "statement-unit",
    phase: "29",
    title: "A statement and its result as one unit",
    note: "Top: one SELECT with 5 rows and one UPDATE, today, in A and in B. A (recommended): the row count and Grid | Raw sit on the head's line, beside the time and the outcome, and the result bar is gone. B: they keep a line of their own, 22 px, under the statement. Heights of the SELECT block with its Show all line at the 15 px rem, column types off (the default): today 288 px, A 211 px, B 233 px; the UPDATE: 94 px today, 79 px in both. \
           In both directions an agent's reason has a line of its own, never cut short; a status word, a running line, errors, Show all and Show less each take 22 px rows; no words are dropped. \
           Below: a run in A, as Activity and as the Terminal draw it, with the Terminal's agent typing, a commit waiting for you and the prompt at its foot. The prompt has the same tighter space around it. \
           The query is 12.5 px everywhere, as in a table tab today: in A and B, at the prompt (all 14 px today) and in a query tab's editor (13 px today); the second row shows a table tab and a query tab beside today's editor.",
    entry_points: &[
        EntryPoint { place: "a block's result bar: Grid | Raw", opens: "the same switch, on the head's line (A) or on the 22 px result line (B)", new: false },
        EntryPoint { place: "a block's result bar: Show less", opens: "the same fold, beside Grid | Raw in its new place; the line under the rows stays", new: false },
        EntryPoint { place: "a block's Show all / Show less line, its right-click menu, Rename, the agent's mark, Show them", opens: "unchanged, on 22 px lines", new: false },
    ],
    size: (1860., 2720.),
    root: "statement-unit",
    render,
};

const SELECT: &str = "SELECT id, status, total FROM orders WHERE status = 'held';";
const UPDATE: &str = "UPDATE refunds SET status = 'closed' WHERE amount < 20;";
const MULTI: &str = "SELECT status, count(*) AS refunds, sum(amount) AS total\nFROM refunds\nWHERE opened_on >= '2026-01-01'\nGROUP BY status;";
const REASON: &str = "to check nothing is stuck before closing the refunds that are under twenty";

#[derive(Clone, Copy)]
enum Look {
    Today,
    Unit(ResultAt),
}

impl Look {
    fn key(self) -> &'static str {
        match self {
            Look::Today => "now",
            Look::Unit(ResultAt::Head) => "a",
            Look::Unit(ResultAt::Line) => "b",
        }
    }

    /// The grid's header: two lines' room today, one row in a unit.
    fn header(self, window: &Window) -> Pixels {
        match self {
            Look::Today => rems(2.5).to_pixels(window.rem_size()),
            Look::Unit(_) => rems(UNIT_ROW).to_pixels(window.rem_size()),
        }
    }

    fn of(self, block: LogBlock) -> LogBlock {
        match self {
            Look::Today => block,
            Look::Unit(at) => block.unit(at),
        }
    }
}

/// The app's grid of the first `shown` orders, at its compact rows, and the
/// height of its box.
fn grid(id: SharedString, look: Look, shown: usize, window: &mut Window, cx: &mut App) -> (Pixels, AnyElement) {
    let header = look.header(window);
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

/// A SELECT with `shown` rows of twelve.
fn select(part: &str, look: Look, shown: usize, window: &mut Window, cx: &mut App) -> LogBlock {
    let id = SharedString::from(format!("su-{part}-{}", look.key()));
    let (height, table) = grid(SharedString::from(format!("{id}-grid")), look, shown, window, cx);
    let block = LogBlock::new(id, SELECT)
        .name("Held orders")
        .finished("18:41:02")
        .took("9 ms")
        .outcome(MarkKind::Read, "Read")
        .rows(12, false, |_, _, _| {})
        .grid(format!("Result grid, {shown} of 12 rows"), height, table)
        .row_limit(5);
    look.of(block)
}

fn update(part: &str, look: Look) -> LogBlock {
    let block = LogBlock::new(SharedString::from(format!("su-{part}-{}", look.key())), UPDATE)
        .finished("18:40:12")
        .took("3.4 s")
        .outcome(MarkKind::Committed, "Committed")
        .line("UPDATE 41");
    look.of(block)
}

fn heading(id: &'static str, words: &'static str, meta: &'static str) -> AnyElement {
    SectionHeader::new(id, words).meta(meta).into_any_element()
}

/// The same two statements, today and in both directions.
fn compared(window: &mut Window, cx: &mut App) -> AnyElement {
    let columns = [
        (Look::Today, "su-h-now", "Today", "288 px, 94 px"),
        (Look::Unit(ResultAt::Head), "su-h-a", "A: count and switch on the head (recommended)", "211 px, 79 px"),
        (Look::Unit(ResultAt::Line), "su-h-b", "B: a result line of its own", "233 px, 79 px"),
    ]
    .map(|(look, id, words, meta)| {
        let block = select("one", look, 5, window, cx).show_all(12, true, |_, _, _| {});
        v_flex().flex_1().min_w_0().child(heading(id, words, meta)).child(block).child(update("two", look)).into_any_element()
    });
    h_flex().w_full().items_start().gap(rems(1.)).px(rems(1.)).children(columns).into_any_element()
}

/// The statements of one run, in A.
fn run(part: &str, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    let look = Look::Unit(ResultAt::Head);
    let id = |name: &str| SharedString::from(format!("su-{part}-{name}"));
    let agent_grid = grid(id("agent-grid"), look, 5, window, cx);
    let opened = select(&format!("{part}-opened"), look, 12, window, cx).show_less(|_, _, _| {});
    let folded = select(&format!("{part}-select"), look, 5, window, cx).show_all(12, true, |_, _, _| {});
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
    let running = LogBlock::new(id("running"), "SELECT customer_id, sum(total) FROM orders GROUP BY customer_id;")
        .took("0:14")
        .outcome(MarkKind::Running, "Running")
        .running("Still running · Esc cancels");
    let unsent = LogBlock::new(id("unsent"), "DELETE FROM refunds WHERE status = 'closed';")
        .unsent()
        .outcome(MarkKind::NotRun, "Not run")
        .note("Not sent: the run was stopped before its turn.");
    [folded, update(&format!("{part}-update"), look), look.of(error), look.of(agent), look.of(multi), opened, look.of(unsent), look.of(running)]
        .map(IntoElement::into_any_element)
        .into()
}

/// A block of the Terminal's own, from the shared parts: an input line, and
/// over it who is at it.
fn input(id: &'static str, who: Option<(&'static str, &'static str)>, text: &'static str) -> BlockFrame {
    let part = |name: &str| SharedString::from(format!("{id}-{name}"));
    let mut block = BlockFrame::new(part("block")).unit();
    if let Some((agent, doing)) = who {
        let mark = WhoMark::new(part("who"), agent, AgentMark::new(part("mark"), agent).small());
        block = block.head(BlockHead::new(part("head")).unit().who(mark).name(part("name"), agent).reason(None, doing).outcome(BlockOutcome::none()));
    }
    block.content(StatementLines::new(vec![StatementRow::Typed { text: text.into(), highlights: Vec::new() }]).unit())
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

/// A query tab's editor as words, its lines numbered, in text of `size`.
fn editor(id: &'static str, size: f32, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let lines = MULTI.lines().enumerate().map(|(n, line)| {
        let styles = jnana_ui::sql_hl::highlights(line, theme).full_styles.clone();
        h_flex()
            .gap_3()
            .child(div().w(rems(1.5)).flex_none().text_right().text_color(theme.muted_foreground).child((n + 1).to_string()))
            .child(StyledText::new(line.to_string()).with_highlights(styles))
    });
    v_flex()
        .id(id)
        .test_support()
        .py_2()
        .font_family(theme.mono_font_family.clone())
        .text_size(px(size))
        .line_height(px(size * 1.6))
        .text_color(theme.foreground)
        .children(lines)
        .into_any_element()
}

/// The same query at the same size in the other two places it shows.
fn elsewhere(cx: &App) -> AnyElement {
    let cell = |id: &'static str, words: &'static str, meta: &'static str, content: AnyElement| {
        v_flex().flex_1().min_w_0().child(heading(id, words, meta)).child(content).into_any_element()
    };
    let bar = QueryBar::new("su-bar", SELECT).limit(Some("1,000".into()), Vec::new(), |_, _, _| {}).run(false, |_, _, _| {});
    h_flex()
        .w_full()
        .items_start()
        .gap(rems(1.))
        .px(rems(1.))
        .pt(rems(1.5))
        .child(cell("su-h-table", "Table tab", "12.5 px, as today", bar.into_any_element()))
        .child(cell("su-h-editor", "Query tab", "12.5 px", editor("su-editor", 12.5, cx)))
        .child(cell("su-h-editor-now", "Query tab today", "13 px", editor("su-editor-now", 13., cx)))
        .into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let compared = compared(window, cx);
    let elsewhere = elsewhere(cx);
    let terminal = run("t", window, cx);
    let activity = run("y", window, cx);
    let column = |id: &'static str, words: &'static str, meta: &'static str| v_flex().flex_1().min_w_0().child(heading(id, words, meta));
    v_flex()
        .id(STATEMENT_UNIT.root)
        .w_full()
        .pb(rems(1.))
        .child(compared)
        .child(elsewhere)
        .child(
            h_flex()
                .w_full()
                .items_start()
                .gap(rems(1.))
                .px(rems(1.))
                .pt(rems(1.5))
                .child(column("su-h-terminal", "Terminal, in A", "a run, then what waits and the prompt").children(terminal).children(foot()))
                .child(column("su-h-activity", "Activity, in A", "the same run").children(activity)),
        )
        .test_support()
        .into_any_element()
}
