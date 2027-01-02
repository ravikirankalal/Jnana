//! LogBlock: one statement of a tab's Activity, composed from the parts the
//! Terminal tab's blocks are drawn from ([`super::log_parts`]): a head (who
//! ran it, the query's name, when it finished, the time taken, the outcome),
//! an agent's reason and a note on lines of their own, the statement, and
//! what came back: the client's words, the error on a danger surface, or the
//! grid over the result's last line ("Show all" or "Show less" at its left,
//! the row count and Grid | Raw at its right). An opened result folds from
//! its head too. It has no prompt and takes no input.
//!
//! Instead of opening out, a result can be opened in a tab (board
//! `activity-open`): [`LogBlock::opens`] ends the block in one line, the row
//! count and "Open". The rule, kept here so no screen can get it wrong: Open
//! stands only on a result with at least one row. A statement that returned
//! no rows (an UPDATE, a COMMIT, DDL, a SELECT of nothing), that failed, was
//! cancelled or refused, was not sent or is still running has no Open, no
//! menu item and nothing for Enter; nothing marks its absence. A write that
//! returns rows has a result like any other.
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
    ShowAllLine, Sight, StatementLines, StatementRow, Tone, UNIT_ROW, WhoMark, YouMark,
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

/// Opens a block's result in a tab.
pub type BlockOpen = Rc<dyn Fn(&mut Window, &mut App)>;

/// Who ran a statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogActor {
    You,
    /// An agent, by its registered name.
    Agent(SharedString),
    /// Jnana's own statements.
    Jnana,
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
    first: bool,
    selected: bool,
    on_select: Option<OnClick>,
    offers: Vec<(SharedString, SharedString, OnClick)>,
    actions: Vec<(SharedString, OnClick)>,
    opens: Option<(usize, BlockOpen)>,
    sight: Option<Sight>,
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
            first: false,
            selected: false,
            on_select: None,
            offers: Vec::new(),
            actions: Vec::new(),
            opens: None,
            sight: None,
        }
    }

    /// The lines of the statement, for [`crate::system::LinesInSight`].
    pub fn statement_len(&self) -> usize {
        self.sql.split('\n').count()
    }

    /// A very long statement: the runs of lines out of sight only hold their
    /// place.
    pub fn in_sight(mut self, sight: Sight) -> Self {
        self.sight = Some(sight);
        self
    }

    /// The result has `rows` rows and is read in a tab, never opened out
    /// here: its last line says the count and, when there is a row to open,
    /// "Open". It takes the place of the result bar and "Show all".
    pub fn opens(mut self, rows: usize, on_open: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.opens = Some((rows, Rc::new(on_open)));
        self
    }

    /// What "Open", the menu's "Open in a tab" and Enter on the chosen block
    /// do; `None` where the block has no Open (the rule in this module's
    /// header).
    pub fn opener(&self) -> Option<BlockOpen> {
        let (rows, open) = self.opens.as_ref()?;
        let ended_badly = matches!(self.outcome, Some((MarkKind::Failed | MarkKind::NotRun | MarkKind::Refused | MarkKind::Running, _)));
        let has_table = *rows > 0 && !self.unsent && self.running.is_none() && self.error.is_empty() && !ended_badly;
        has_table.then(|| open.clone())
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

    /// The first under the log's bar, whose line is its own line above.
    pub fn first(mut self, first: bool) -> Self {
        self.first = first;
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
        let open = self.opener();
        if self.actions.is_empty() && open.is_none() {
            return None;
        }
        let actions = self.actions.clone();
        Some(Rc::new(move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
            let menu = match open.clone() {
                Some(open) => menu.item(PopupMenuItem::new("Open in a tab").on_click(move |_, window, cx| open(window, cx))),
                None => menu,
            };
            actions.iter().fold(menu, |menu, (label, run)| {
                let run = run.clone();
                menu.item(PopupMenuItem::new(label.clone()).on_click(move |e, window, cx| run(e, window, cx)))
            })
        }))
    }
}

/// The statement's lines in their syntax colours (muted when never sent).
fn statement_rows(sql: &str, styles: &Styles, unsent: bool, sight: Option<&Sight>) -> Vec<StatementRow> {
    let mut offset = 0;
    sql.split('\n')
        .enumerate()
        .map(|(li, text)| {
            let range = offset..offset + text.len();
            offset = range.end + 1;
            // Out of sight: its place, and nothing built for it.
            if sight.is_some_and(|s| s.skips(li)) {
                return StatementRow::Faded(String::new());
            }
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
        let open = self.opener();
        let result_rows = self.opens.as_ref().map(|(rows, _)| *rows);

        let who = self.who.unwrap_or_else(|| {
            let (said, mark): (SharedString, AnyElement) = match &self.by {
                LogActor::You => ("You".into(), YouMark::new(part("you")).small().into_any_element()),
                LogActor::Agent(name) => (name.clone(), AgentMark::new(part("agent"), name.clone()).small().into_any_element()),
                LogActor::Jnana => ("Jnana".into(), AgentMark::new(part("jnana"), "Jnana").muted().small().into_any_element()),
            };
            WhoMark::new(eid("who"), said, mark).into_any_element()
        });
        let mut head = BlockHead::new(eid("head")).who(who);
        if let Some(name) = self.name {
            head = head.name(eid("name"), name);
        }
        // An agent's reason has a line of its own below, never cut short.
        let mut reason_line = None;
        if let Some(reason) = self.reason {
            if matches!(self.by, LogActor::Agent(_)) {
                reason_line = Some(reason);
            } else {
                head = head.reason(Some(eid("reason")), reason);
            }
        }
        let limit = self.row_limit;
        let no_rows = matches!(self.rows, Some((0, ..)));
        // An opened result's foot may be far down: its head folds it too.
        if self.rows.is_some()
            && let Some(fold) = self.less_from_bar.clone().or_else(|| self.show_less.clone())
            && self.show_less.is_some()
        {
            let said = RowReveal { limit, cap: ROW_CAP }.show_less_words().1;
            head = head.command(Button::new(part("view-less")).ghost().xsmall().label("Show less").tooltip(said).on_click(move |e, window, cx| fold(e, window, cx)));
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

        let mut frame = BlockFrame::new(ElementId::from(self.id.clone())).first(self.first).selected(self.selected).head(head);
        if let Some(f) = self.on_select {
            frame = frame.on_select(move |e, window, cx| f(e, window, cx));
        }
        if let Some(reason) = reason_line {
            frame = frame.content(BlockLine::new(eid("reason"), reason).indented().labelled());
        }
        if let Some(note) = self.note {
            frame = frame.content(BlockLine::new(eid("note"), note).indented().labelled());
        }
        if !self.sql.is_empty() {
            let styles = self.styles.unwrap_or_else(|| Rc::new(sql_hl::highlights(&self.sql, cx.theme()).full_styles.clone()));
            let rows = statement_rows(&self.sql, &styles, self.unsent, self.sight.as_ref());
            let mut lines = StatementLines::new(rows).labelled(eid("sql"), self.sql.clone());
            if let Some(sight) = self.sight {
                lines = lines.in_sight(sight);
            }
            frame = frame.content(lines);
        }
        if let Some(running) = self.running {
            frame = frame.content(BlockLine::new(eid("running"), running).labelled().indented());
        }
        if let Some((said, height, grid)) = self.grid {
            frame = frame.content(GridBox::new(eid("grid"), said, height, grid));
            if no_rows {
                frame = frame.content(NoRows::new(part("empty")));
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
            OutputSurface::new(eid(&format!("{name}-content")), eid(&format!("{name}-x")), eid(&format!("{name}-bar")), part(&format!("{name}-group")), &scroll)
                .lines([read])
                .said_as(tone)
        };
        if !self.raw_text.is_empty() {
            frame = frame.content(surface("raw", self.raw_text, None));
        }
        if let Some(words) = self.capped {
            frame = frame.content(CappedLine::new(eid("capped"), words));
        }
        // "Show all" or "Show less", at the left of the result's last line.
        let mut open_line = self.show_all.and_then(|(total, grid, on_click)| {
            let cap = self.row_cap;
            let reveal = RowReveal { limit, cap };
            let hidden = reveal.hidden(total, false)?;
            let words = reveal.show_all_words(total, hidden, grid, &format!("only the first {cap} are kept here"));
            let line = ShowAllLine::new(eid("show-all"), words, move |e, window, cx| on_click(e, window, cx));
            Some(match &self.show_all_focus {
                Some(focus) => line.focus(focus),
                None => line,
            })
        });
        if let Some(fold) = self.show_less {
            let words = RowReveal { limit, cap: ROW_CAP }.show_less_words();
            open_line = Some(ShowAllLine::less(eid("show-less"), words, move |e, window, cx| fold(e, window, cx)));
        }
        // A result read in a tab ends in its count and "Open", nothing else.
        if let Some(rows) = result_rows {
            let count = format!("{} row{}", jnana_db::fmt::count(rows as u64), if rows == 1 { "" } else { "s" });
            let said = count.clone();
            let line = h_flex()
                .h(rems(UNIT_ROW))
                .pl(rems(1.25))
                .gap_2()
                .items_center()
                .child(div().id(part("count")).test_support().role(gpui_kit::Role::Label).aria_label(said.clone()).text_xs().text_color(cx.theme().muted_foreground).child(said))
                .children(open.map(|open| {
                    Button::new(part("open"))
                        .outline()
                        .xsmall()
                        .label("Open")
                        .accessibility_label(format!("Open {count} in a tab"))
                        .on_click(move |_, window, cx| open(window, cx))
                }));
            frame = frame.content(line);
        }
        match self.rows.filter(|_| result_rows.is_none()) {
            Some((rows, raw, on_view)) => {
                let count = format!("{rows} row{}", if rows == 1 { "" } else { "s" });
                let mut bar = ResultBar::new(eid("bar"), part("view"), count, raw, move |ix, window, cx| on_view(ix, window, cx)).count_id(eid("count"));
                // No rows is said once, under the grid's header.
                if rows == 0 {
                    bar = bar.quiet();
                }
                if let Some(open) = open_line {
                    bar = bar.left(open);
                }
                frame = frame.content(bar);
            }
            None => {
                if let Some(open) = open_line.filter(|_| result_rows.is_none()) {
                    frame = frame.content(open);
                }
            }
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
            assert!(window.try_find("log-view-less").is_some(), "and on the head");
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

    /// The last line: "Show all" at its left, the count and Grid | Raw ending
    /// it, the switch still choosing; the head has no "Show less" until the
    /// result is opened, and an agent's reason has a line of its own.
    #[gpui_kit::test]
    fn a_result_ends_on_one_line_with_its_count_and_switch(cx: &mut TestAppContext) {
        let chosen = Rc::new(std::cell::Cell::new(9));
        let seen = chosen.clone();
        let window = harness::mount_sized(cx, 760., 400., move |_, _| {
            let seen = seen.clone();
            LogBlock::new("log", "SELECT 1;")
                .by(LogActor::Agent("LedgerBot".into()))
                .reason("to check what shipped")
                .rows(128, false, move |ix, _, _| seen.set(ix))
                .show_all(128, true, |_, _, _| {})
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (bar, all, count, switch) = (window.find("log-bar").bounds(), window.find("log-show-all").bounds(), window.find("log-count").bounds(), window.find("log-view-value").bounds());
            let near = |a: Pixels, b: Pixels| (a - b).abs() <= gpui_kit::px(1.);
            assert!(near(all.left(), bar.left()) && near(switch.right(), bar.right()), "{all:?} {switch:?} in {bar:?}");
            assert!(near(all.center().y, switch.center().y) && near(count.center().y, switch.center().y), "one row");
            assert!(all.right() <= count.right() && count.right() <= switch.left());
            assert_eq!(window.find("log-count").label(), Some("128 rows"));
            assert_eq!(window.find("log-reason").label(), Some("to check what shipped"));
            assert!(window.find("log-reason").bounds().top() >= window.find("log-head").bounds().bottom(), "on its own line");
            assert!(window.try_find("log-view-less").is_none(), "nothing to fold");
        });
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            // The second segment: Raw.
            let switch = window.find("log-view-value").bounds();
            window.click_at("log-view-value", gpui_kit::point(switch.size.width * 0.75, switch.size.height / 2.), cx);
        });
        assert_eq!(chosen.get(), 1, "Grid | Raw still chooses");
    }

    /// A result read in a tab: its count and Open, which the button and the
    /// menu both do; no Show all and no Grid | Raw. A write that returned
    /// rows has it too.
    #[gpui_kit::test]
    fn a_result_with_rows_opens_in_a_tab(cx: &mut TestAppContext) {
        let asked = Rc::new(std::cell::Cell::new(0));
        let seen = asked.clone();
        let window = harness::mount_sized(cx, 760., 400., move |_, _| {
            let seen = seen.clone();
            LogBlock::new("log", "DELETE FROM refunds RETURNING id;")
                .outcome(MarkKind::InTransaction, "In transaction")
                .rows(10_000, false, |_, _, _| {})
                .show_all(10_000, true, |_, _, _| {})
                .opens(10_000, move |_, _| seen.set(seen.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("log-count").label(), Some("10,000 rows"));
            assert!(window.try_find_by_label("Open 10,000 rows in a tab").is_some());
            assert!(window.try_find("log-bar").is_none() && window.try_find("log-show-all").is_none());
        });
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            window.click("log-open", cx);
        });
        assert_eq!(asked.get(), 1);
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            window.right_click("log", cx);
        });
        harness::look(cx, window, |window, _| assert!(window.try_find_by_label("Open in a tab").is_some()));
    }

    /// No rows to show, no Open: not on the line, not in the menu, not for
    /// Enter.
    #[test]
    fn only_a_result_with_rows_has_an_open() {
        let block = |rows: usize| LogBlock::new("log", "SELECT 1;").opens(rows, |_, _| {});
        assert!(block(1).opener().is_some() && block(1).command_menu().is_some());
        let none = [
            LogBlock::new("log", "COMMIT;").outcome(MarkKind::Committed, "Committed"),
            block(0),
            block(3).unsent(),
            block(3).running("Still running"),
            block(3).error_line("ERROR:  division by zero"),
            block(3).outcome(MarkKind::Failed, "Failed"),
            block(3).outcome(MarkKind::NotRun, "Cancelled"),
            block(3).outcome(MarkKind::Refused, "Refused"),
            block(3).outcome(MarkKind::Running, "Running"),
        ];
        for block in none {
            assert!(block.opener().is_none() && block.command_menu().is_none());
        }
    }

    /// A SELECT of nothing says "0 rows" and nothing beside it.
    #[gpui_kit::test]
    fn no_rows_is_a_count_alone(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 760., 200., |_, _| LogBlock::new("log", "SELECT 1 WHERE false;").opens(0, |_, _| {}).into_any_element());
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("log-count").label(), Some("0 rows"));
            assert!(window.try_find("log-open").is_none());
        });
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
