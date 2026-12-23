//! LogBlock: one statement of a tab's Activity, composed from the parts the
//! Terminal tab's blocks are drawn from ([`super::log_parts`]): a head (who
//! ran it, the query's name and the agent's reason, when it finished, the
//! time taken, the outcome), a second line, the statement, and what came
//! back: the client's words, the error on a danger surface, or the result
//! bar over the grid with its "Show all" line. It has no prompt and takes no
//! input.
//!
//! Not here: where the blocks come from and their order (the screen that
//! lists them), the parts themselves (`log_parts`), the grid (the query
//! crate's, given as content), and a row of the Agent panel (`agent/`).

use std::rc::Rc;

use gpui_kit::{InteractiveElement as _, StatefulInteractiveElement as _};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, ElementId, FocusHandle, IntoElement, ParentElement as _, Pixels, RenderOnce, ScrollHandle, SharedString,
    Styled as _, Window, div, rems,
};

use crate::system::{
    AgentMark, BlockFrame, BlockHead, BlockLine, BlockOutcome, BlockTime, CappedLine, GridBox, MarkKind, NoRows, OnClick, OutputSurface, ResultBar, RowReveal,
    SegmentedChoice, ShowAllLine, StatementLines, StatementRow, Tone, WhoMark, YouMark,
};
use crate::sql_hl::{self, Styles};

/// Rows a result shows before its "Show all" line, unless the screen says
/// otherwise (`row_limit`): the Terminal tab's ten.
const ROW_LIMIT: usize = 10;
/// The most rows "Show all" draws, unless the screen keeps fewer (`row_cap`).
const ROW_CAP: usize = 500;

type OnView = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Fills a menu with a block's commands.
pub type BlockCommandMenu = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// Who ran a statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogActor {
    You,
    /// An agent, by its registered name.
    Agent(SharedString),
    /// Jnana's own statements.
    Jnana,
}

/// Where a block drawn as one unit says how many rows came back and offers
/// Grid | Raw (board `statement-unit`, two directions until one is chosen).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultAt {
    /// On the head's line, before the times.
    Head,
    /// On its own line under the statement.
    Line,
}

/// One statement of a log.
#[derive(IntoElement)]
pub struct LogBlock {
    id: SharedString,
    sql: SharedString,
    styles: Option<Rc<Styles>>,
    by: LogActor,
    who: Option<AnyElement>,
    name: Option<SharedString>,
    reason: Option<SharedString>,
    finished: Option<SharedString>,
    took: Option<SharedString>,
    outcome: Option<(MarkKind, SharedString)>,
    note: Option<SharedString>,
    running: Option<SharedString>,
    words: Vec<SharedString>,
    error: Vec<SharedString>,
    scroll: Option<ScrollHandle>,
    rows: Option<(usize, bool, OnView)>,
    grid: Option<(SharedString, Pixels, AnyElement)>,
    raw_text: Vec<SharedString>,
    show_all: Option<(usize, bool, OnClick)>,
    show_less: Option<OnClick>,
    less_from_bar: Option<OnClick>,
    show_all_focus: Option<FocusHandle>,
    capped: Option<SharedString>,
    row_limit: usize,
    row_cap: usize,
    unsent: bool,
    selected: bool,
    on_select: Option<OnClick>,
    offers: Vec<(SharedString, SharedString, OnClick)>,
    actions: Vec<(SharedString, OnClick)>,
    unit: Option<ResultAt>,
}

impl LogBlock {
    /// A block for `sql` (empty: a block with a head alone), run by you.
    pub fn new(id: impl Into<SharedString>, sql: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            sql: sql.into(),
            styles: None,
            by: LogActor::You,
            who: None,
            name: None,
            reason: None,
            finished: None,
            took: None,
            outcome: None,
            note: None,
            running: None,
            words: Vec::new(),
            error: Vec::new(),
            scroll: None,
            rows: None,
            grid: None,
            raw_text: Vec::new(),
            show_all: None,
            show_less: None,
            less_from_bar: None,
            show_all_focus: None,
            capped: None,
            row_limit: ROW_LIMIT,
            row_cap: ROW_CAP,
            unsent: false,
            selected: false,
            on_select: None,
            offers: Vec::new(),
            actions: Vec::new(),
            unit: None,
        }
    }

    /// Drawn as one unit on [`crate::system::UNIT_ROW`] rows, the result's
    /// count and switch at `result`. An agent's reason then has a line of its
    /// own, whole.
    pub fn unit(mut self, result: ResultAt) -> Self {
        self.unit = Some(result);
        self
    }

    /// The statement's syntax colours, when the screen has highlighted it.
    pub fn styles(mut self, styles: Rc<Styles>) -> Self {
        self.styles = Some(styles);
        self
    }

    pub fn by(mut self, by: LogActor) -> Self {
        self.by = by;
        self
    }

    /// The who mark, when the screen draws its own (an agent's opens its
    /// details).
    pub fn who(mut self, mark: impl IntoElement) -> Self {
        self.who = Some(mark.into_any_element());
        self
    }

    /// The query's name.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Why it ran (an agent's reason), after the name.
    pub fn reason(mut self, reason: impl Into<SharedString>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    /// When it finished ("14:30:21").
    pub fn finished(mut self, at: impl Into<SharedString>) -> Self {
        self.finished = Some(at.into());
        self
    }

    /// What the run took ("3.4 s"), or the ticking clock while it runs.
    pub fn took(mut self, took: impl Into<SharedString>) -> Self {
        self.took = Some(took.into());
        self
    }

    /// How it ended: the mark, and its word (hover and accessible name).
    pub fn outcome(mut self, kind: MarkKind, word: impl Into<SharedString>) -> Self {
        self.outcome = Some((kind, word.into()));
        self
    }

    /// The muted second line: who the agent is and its step, what you
    /// decided, why a statement wasn't sent.
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// The quiet line under a running statement: how to stop it.
    pub fn running(mut self, line: impl Into<SharedString>) -> Self {
        self.running = Some(line.into());
        self
    }

    /// A line of the client's output, as it printed it.
    pub fn line(mut self, line: impl Into<SharedString>) -> Self {
        self.words.push(line.into());
        self
    }

    /// A line of the server's error, on the danger surface.
    pub fn error_line(mut self, line: impl Into<SharedString>) -> Self {
        self.error.push(line.into());
        self
    }

    /// Keeps the output's sideways scroll across draws.
    pub fn scroll(mut self, scroll: &ScrollHandle) -> Self {
        self.scroll = Some(scroll.clone());
        self
    }

    /// The result bar: the row count and Grid | Raw (`raw` chosen or not).
    pub fn rows(mut self, rows: usize, raw: bool, on_view: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.rows = Some((rows, raw, Rc::new(on_view)));
        self
    }

    /// The result's grid, across the block's full width, `height` tall, heard
    /// as `said`.
    pub fn grid(mut self, said: impl Into<SharedString>, height: Pixels, grid: impl IntoElement) -> Self {
        self.grid = Some((said.into(), height, grid.into_any_element()));
        self
    }

    /// A line of the result shown as text (Raw).
    pub fn raw_line(mut self, line: impl Into<SharedString>) -> Self {
        self.raw_text.push(line.into());
        self
    }

    /// How many rows a result shows before its "Show all" line (10 unless
    /// said); the screen gives the grid the same number of rows.
    pub fn row_limit(mut self, rows: usize) -> Self {
        self.row_limit = rows;
        self
    }

    /// How many rows the screen keeps of the result: "Show all" offers no
    /// more than these (500 at most, and unless said).
    pub fn row_cap(mut self, rows: usize) -> Self {
        self.row_cap = rows.min(ROW_CAP);
        self
    }

    /// The result has `total` rows and is not opened out: past the row limit
    /// it ends in "Show all `total` rows", which `on_click` answers; `grid`
    /// says the rows are drawn as the grid.
    pub fn show_all(mut self, total: usize, grid: bool, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.show_all = Some((total, grid, Rc::new(on_click)));
        self
    }

    /// The result is opened out: "Show less" in its bar and under it, which
    /// `on_click` answers by going back to the row limit.
    pub fn show_less(mut self, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.show_less = Some(Rc::new(on_click));
        self
    }

    /// What the bar's "Show less" does where it differs from the line's
    /// (folding from the bar leaves the place alone). Needs [`Self::show_less`].
    pub fn show_less_from_bar(mut self, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.less_from_bar = Some(Rc::new(on_click));
        self
    }

    /// Makes the "Show all" line a tab stop on `focus`, which the screen can
    /// give it (a result just folded back).
    pub fn show_all_focus(mut self, focus: &FocusHandle) -> Self {
        self.show_all_focus = Some(focus.clone());
        self
    }

    /// The opened result is not drawn whole: what says so.
    pub fn capped(mut self, words: impl Into<SharedString>) -> Self {
        self.capped = Some(words.into());
        self
    }

    /// Never sent to the server: the statement is muted.
    pub fn unsent(mut self) -> Self {
        self.unsent = true;
        self
    }

    /// The chosen block: its fill.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_select(mut self, on_select: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(on_select));
        self
    }

    /// A button under the block that is there whether or not it is chosen
    /// ("Reconnect and run again").
    pub fn offer(mut self, id: impl Into<SharedString>, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.offers.push((id.into(), label.into(), Rc::new(on_click)));
        self
    }

    /// A command of the block ("Go to statement"), in its right-click menu.
    pub fn action(mut self, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.actions.push((label.into(), Rc::new(on_click)));
        self
    }

    /// The block's commands as a menu, for a screen that opens it itself
    /// (from the keyboard). `None` without any.
    pub fn command_menu(&self) -> Option<BlockCommandMenu> {
        if self.actions.is_empty() {
            return None;
        }
        let actions = self.actions.clone();
        Some(Rc::new(move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
            actions.iter().fold(menu, |menu, (label, run)| {
                let run = run.clone();
                menu.item(PopupMenuItem::new(label.clone()).on_click(move |e, window, cx| run(e, window, cx)))
            })
        }))
    }
}

/// The statement's lines in their syntax colours (muted when never sent).
fn statement_rows(sql: &str, styles: &Styles, unsent: bool) -> Vec<StatementRow> {
    let mut offset = 0;
    sql.split('\n')
        .map(|text| {
            let range = offset..offset + text.len();
            offset = range.end + 1;
            let text = if text.is_empty() { " ".to_string() } else { text.to_string() };
            if unsent {
                return StatementRow::Faded(text);
            }
            let highlights = if range.is_empty() { Vec::new() } else { sql_hl::slice(styles, range) };
            StatementRow::Typed { text, highlights }
        })
        .collect()
}

impl RenderOnce for LogBlock {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id.clone();
        let part = |name: &str| SharedString::from(format!("{id}-{name}"));
        let eid = |name: &str| ElementId::from(part(name));
        let commands = self.command_menu();

        let who = self.who.unwrap_or_else(|| {
            let (said, mark): (SharedString, AnyElement) = match &self.by {
                LogActor::You => ("You".into(), YouMark::new(part("you")).small().into_any_element()),
                LogActor::Agent(name) => (name.clone(), AgentMark::new(part("agent"), name.clone()).small().into_any_element()),
                LogActor::Jnana => ("Jnana".into(), AgentMark::new(part("jnana"), "Jnana").muted().small().into_any_element()),
            };
            WhoMark::new(eid("who"), said, mark).into_any_element()
        });
        let (unit, at_head) = (self.unit.is_some(), self.unit == Some(ResultAt::Head));
        let mut head = BlockHead::new(eid("head")).who(who);
        if unit {
            head = head.unit();
        }
        if let Some(name) = self.name {
            head = head.name(eid("name"), name);
        }
        // As one unit, an agent's reason has a line of its own below.
        let mut reason_line = None;
        if let Some(reason) = self.reason {
            if unit && matches!(self.by, LogActor::Agent(_)) {
                reason_line = Some(reason);
            } else {
                head = head.reason(Some(eid("reason")), reason);
            }
        }
        let limit = self.row_limit;
        let no_rows = matches!(self.rows, Some((0, ..)));
        let mut rows = self.rows;
        if at_head && let Some((count, raw, on_view)) = rows.take() {
            if let Some(fold) = self.show_less.clone() {
                let fold = self.less_from_bar.clone().unwrap_or(fold);
                let said = RowReveal { limit, cap: ROW_CAP }.show_less_words().1;
                head = head.command(Button::new(part("view-less")).ghost().xsmall().label("Show less").tooltip(said).on_click(move |e, window, cx| fold(e, window, cx)));
            }
            head = head.command(SegmentedChoice::new(part("view"), if raw { 1 } else { 0 }, move |ix, window, cx| on_view(ix, window, cx)).option("Grid").option("Raw").in_row());
            let words = SharedString::from(format!("{count} row{}", if count == 1 { "" } else { "s" }));
            head = head.command(
                div()
                    .id(eid("count"))
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    .aria_label(words.clone())
                    .flex_none()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(words),
            );
        }
        if let Some(at) = self.finished {
            head = head.time(BlockTime::finished(eid("at"), at));
        }
        if let Some(took) = self.took {
            head = head.time(BlockTime::taken(eid("took"), took));
        }
        head = head.outcome(match self.outcome {
            Some((kind, word)) => BlockOutcome::new(eid("outcome"), kind, word.clone(), word),
            None => BlockOutcome::none(),
        });

        let mut frame = BlockFrame::new(ElementId::from(self.id.clone())).selected(self.selected).head(head);
        if let Some(f) = self.on_select {
            frame = frame.on_select(move |e, window, cx| f(e, window, cx));
        }
        if unit {
            frame = frame.unit();
        }
        let line = |line: BlockLine| if unit { line.unit() } else { line };
        if let Some(reason) = reason_line {
            frame = frame.content(line(BlockLine::new(eid("reason"), reason).indented().labelled()));
        }
        if let Some(note) = self.note {
            frame = frame.content(line(BlockLine::new(eid("note"), note).indented().labelled()));
        }
        if !self.sql.is_empty() {
            let styles = self.styles.unwrap_or_else(|| Rc::new(sql_hl::highlights(&self.sql, cx.theme()).full_styles.clone()));
            let rows = statement_rows(&self.sql, &styles, self.unsent);
            let lines = StatementLines::new(rows).labelled(eid("sql"), self.sql.clone());
            frame = frame.content(if unit { lines.unit() } else { lines });
        }
        if let Some(running) = self.running {
            let running = BlockLine::new(eid("running"), running).labelled();
            frame = frame.content(line(if unit { running.indented() } else { running }));
        }
        if let Some((rows, raw, on_view)) = rows {
            let count = format!("{rows} row{}", if rows == 1 { "" } else { "s" });
            let mut bar = ResultBar::new(eid("bar"), part("view"), count, raw, move |ix, window, cx| on_view(ix, window, cx));
            if unit {
                bar = bar.unit();
            }
            if let Some(fold) = self.show_less.clone() {
                let fold = self.less_from_bar.clone().unwrap_or(fold);
                bar = bar.less(RowReveal { limit, cap: ROW_CAP }.show_less_words().1, move |e, window, cx| fold(e, window, cx));
            }
            frame = frame.content(bar);
        }
        if let Some((said, height, grid)) = self.grid {
            frame = frame.content(GridBox::new(eid("grid"), said, height, grid));
            if no_rows {
                let empty = NoRows::new(part("empty"));
                frame = frame.content(if unit { empty.unit() } else { empty });
            }
        }
        let scroll = self.scroll.unwrap_or_default();
        let surface = |name: &str, lines: Vec<SharedString>, tone: Option<Tone>| {
            let said = lines.join("\n");
            let rows: Vec<AnyElement> = lines.into_iter().map(|l| div().whitespace_nowrap().child(l).into_any_element()).collect();
            let read = gpui_kit::component::v_flex()
                .id(part(name))
                .test_support()
                .role(gpui_kit::Role::Label)
                .aria_label(said)
                .items_start()
                .children(rows)
                .into_any_element();
            let surface = OutputSurface::new(eid(&format!("{name}-content")), eid(&format!("{name}-x")), eid(&format!("{name}-bar")), part(&format!("{name}-group")), &scroll)
                .lines([read])
                .said_as(tone);
            if unit { surface.unit() } else { surface }
        };
        if !self.raw_text.is_empty() {
            frame = frame.content(surface("raw", self.raw_text, None));
        }
        if let Some((total, grid, on_click)) = self.show_all {
            let cap = self.row_cap;
            let reveal = RowReveal { limit, cap };
            if let Some(hidden) = reveal.hidden(total, false) {
                let words = reveal.show_all_words(total, hidden, grid, &format!("only the first {cap} are kept here"));
                let mut line = ShowAllLine::new(eid("show-all"), words, move |e, window, cx| on_click(e, window, cx));
                if let Some(focus) = &self.show_all_focus {
                    line = line.focus(focus);
                }
                frame = frame.content(if unit { line.unit() } else { line });
            }
        }
        if let Some(words) = self.capped {
            let capped = CappedLine::new(eid("capped"), words);
            frame = frame.content(if unit { capped.unit() } else { capped });
        }
        if let Some(fold) = self.show_less {
            let words = RowReveal { limit, cap: ROW_CAP }.show_less_words();
            let less = ShowAllLine::less(eid("show-less"), words, move |e, window, cx| fold(e, window, cx));
            frame = frame.content(if unit { less.unit() } else { less });
        }
        if !self.words.is_empty() {
            frame = frame.content(surface("output", self.words, None));
        }
        if !self.error.is_empty() {
            frame = frame.content(surface("error", self.error, Some(Tone::Danger)));
        }
        if !self.offers.is_empty() {
            frame = frame.content(h_flex().pl(rems(1.25)).pt(rems(0.2667)).gap_2().children(
                self.offers.into_iter().map(|(id, label, f)| Button::new(id).outline().xsmall().label(label).on_click(move |e, window, cx| f(e, window, cx))),
            ));
        }
        match commands {
            Some(commands) => frame.menu(move |menu, window, cx| commands(menu, window, cx)),
            None => frame,
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{AnyElement, TestAppContext};

    use super::*;
    use crate::system::harness;

    fn agent_block(selected: bool) -> AnyElement {
        LogBlock::new("log", "SELECT *\nFROM orders;")
            .by(LogActor::Agent("LedgerBot".into()))
            .name("Recent orders")
            .reason("to check what shipped")
            .note("LedgerBot, step 3")
            .finished("18:41:02")
            .took("4 ms")
            .outcome(MarkKind::Read, "Read")
            .rows(128, false, |_, _, _| {})
            .show_all(128, true, |_, _, _| {})
            .selected(selected)
            .action("Go to statement", |_, _, _| {})
            .into_any_element()
    }

    /// A block draws no commands, chosen or not: a right-click opens them.
    #[gpui_kit::test]
    fn a_blocks_commands_are_in_its_right_click_menu(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 760., 400., |_, _| agent_block(true));
        harness::look(cx, window, |window, _| assert!(window.try_find_by_label("Go to statement").is_none(), "no bar"));
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            window.right_click("log", cx);
        });
        harness::look(cx, window, |window, _| assert!(window.try_find_by_label("Go to statement").is_some()));
    }

    /// Who ran it, why, when, how it ended and what came back are all in the
    /// tree.
    #[gpui_kit::test]
    fn a_block_says_who_what_and_how_it_ended(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 760., 400., |_, _| agent_block(false));
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("log-who").label(), Some("LedgerBot"));
            assert_eq!(window.find("log-reason").label(), Some("to check what shipped"));
            assert_eq!(window.find("log-note").label(), Some("LedgerBot, step 3"));
            assert_eq!(window.find("log-at").label(), Some("finished at 18:41:02"));
            assert_eq!(window.find("log-outcome").label(), Some("Read"));
            assert_eq!(window.find("log-sql").label(), Some("SELECT *\nFROM orders;"));
            assert_eq!(window.find("log-bar").label(), Some("Result bar: 128 rows, shown as Grid"));
            assert_eq!(window.find("log-show-all").label(), Some("Show all 128 rows (118 more)"));
        });
    }

    /// An opened result says how to fold it, in its bar and under it.
    #[gpui_kit::test]
    fn an_opened_result_offers_show_less(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 760., 400., |_, _| {
            LogBlock::new("log", "SELECT 1;").rows(128, false, |_, _, _| {}).row_limit(5).show_less(|_, _, _| {}).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("log-show-less").label(), Some("Show less: the first 5 rows"));
            assert!(window.try_find("log-view-less").is_some(), "and in the bar");
            assert!(window.try_find("log-show-all").is_none());
        });
    }

    /// The bar's "Show less" can do something else than the line's, and the
    /// "Show all" line can be given the focus, which Enter then presses.
    #[gpui_kit::test]
    fn the_bar_folds_its_own_way_and_show_all_takes_the_focus(cx: &mut TestAppContext) {
        let from = Rc::new(std::cell::RefCell::new(Vec::new()));
        let (line, bar) = (from.clone(), from.clone());
        let opened = harness::mount_sized(cx, 760., 400., move |_, _| {
            let (line, bar) = (line.clone(), bar.clone());
            LogBlock::new("log", "SELECT 1;")
                .rows(128, false, |_, _, _| {})
                .show_less(move |_, _, _| line.borrow_mut().push("line"))
                .show_less_from_bar(move |_, _, _| bar.borrow_mut().push("bar"))
                .into_any_element()
        });
        harness::act(cx, opened, |window, cx| {
            window.render_frame(cx);
            window.click("log-view-less", cx);
            window.render_frame(cx);
            window.click("log-show-less", cx);
        });
        assert_eq!(*from.borrow(), ["bar", "line"]);

        let focus = cx.update(|cx| cx.focus_handle());
        let (asked, at) = (from.clone(), focus.clone());
        let folded = harness::mount_sized(cx, 760., 400., move |_, _| {
            let asked = asked.clone();
            LogBlock::new("log", "SELECT 1;").show_all(128, true, move |_, _, _| asked.borrow_mut().push("all")).show_all_focus(&at).into_any_element()
        });
        harness::act(cx, folded, move |window, cx| {
            window.render_frame(cx);
            window.focus(&focus, cx);
            window.render_frame(cx);
            window.press("enter", cx);
        });
        assert_eq!(from.borrow().last(), Some(&"all"));
    }

    /// The number of rows shown is the screen's: the line appears only past
    /// it, and counts from it.
    #[gpui_kit::test]
    fn the_show_all_line_follows_the_row_limit(cx: &mut TestAppContext) {
        let block = |limit: usize, total: usize| LogBlock::new("log", "SELECT 1;").row_limit(limit).show_all(total, true, |_, _, _| {}).into_any_element();
        let over = harness::mount_sized(cx, 760., 200., move |_, _| block(5, 8));
        harness::look(cx, over, |window, _| assert_eq!(window.find("log-show-all").label(), Some("Show all 8 rows (3 more)")));
        let within = harness::mount_sized(cx, 760., 200., move |_, _| block(10, 8));
        harness::look(cx, within, |window, _| assert!(window.try_find("log-show-all").is_none()));
    }

    /// A screen that keeps fewer rows than the result has never offers "all".
    #[gpui_kit::test]
    fn the_show_all_line_offers_only_the_rows_kept(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 760., 200., |_, _| LogBlock::new("log", "SELECT 1;").row_limit(5).row_cap(100).show_all(1000, true, |_, _, _| {}).into_any_element());
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("log-show-all").label(), Some("Show 100 of 1000 rows (95 more); the other 900 are not shown here, only the first 100 are kept here"));
        });
    }

    /// As one unit, either place for the result still says who, why, how
    /// many rows and Grid | Raw, and an opened one still folds.
    #[gpui_kit::test]
    fn a_unit_block_loses_nothing(cx: &mut TestAppContext) {
        for at in [ResultAt::Head, ResultAt::Line] {
            let window = harness::mount_sized(cx, 760., 400., move |_, _| {
                LogBlock::new("log", "SELECT 1;")
                    .by(LogActor::Agent("LedgerBot".into()))
                    .reason("to check what shipped")
                    .rows(128, false, |_, _, _| {})
                    .show_less(|_, _, _| {})
                    .unit(at)
                    .into_any_element()
            });
            harness::look(cx, window, |window, _| {
                assert_eq!(window.find("log-reason").label(), Some("to check what shipped"), "{at:?}");
                assert!(window.try_find("log-view-less").is_some() && window.try_find("log-show-less").is_some(), "{at:?}");
                let count = match at {
                    ResultAt::Head => "log-count",
                    ResultAt::Line => "log-bar",
                };
                assert!(window.find(count).label().is_some_and(|l| l.contains("128 rows")), "{at:?}");
                assert!(window.try_find("log-view-value").is_some(), "{at:?}: Grid | Raw");
            });
        }
    }

    #[gpui_kit::test]
    fn an_error_is_told_in_the_servers_words_and_an_offer_shows_unchosen(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 760., 300., |_, _| {
            LogBlock::new("log", "SELECT amout FROM refunds;")
                .outcome(MarkKind::Failed, "Failed")
                .error_line("ERROR:  column \"amout\" does not exist")
                .error_line("LINE 1: SELECT amout FROM refunds;")
                .offer("log-reconnect", "Reconnect", |_, _, _| {})
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("log-who").label(), Some("You"));
            assert_eq!(window.find("log-outcome").label(), Some("Failed"));
            assert_eq!(window.find("log-error").label(), Some("ERROR:  column \"amout\" does not exist\nLINE 1: SELECT amout FROM refunds;"));
            assert!(window.try_find_by_label("Reconnect").is_some());
        });
    }
}
