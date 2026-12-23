//! LogBlock: one statement of a log as the Terminal tab draws it (boards
//! `terminal-line`, `terminal-result-grid`; phase 29 board `result-activity`):
//! a head line (who ran it, the query's name and the agent's reason, then
//! packed right the time it finished, the time taken and the outcome as an
//! icon), a muted second line, the statement behind a faint `❯`, and what
//! came back: the client's words, the error on a danger surface, or the
//! result bar (row count, Grid | Raw) over the grid and its "Show all" line.
//! It has no prompt and takes no input.
//!
//! Not here: where the blocks come from and their order (the screen that
//! lists them), the grid itself (the query crate's, given as content), the
//! transaction line down the left edge (`crates/terminal`), and a row of the
//! Agent panel (`agent/`).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::system::{AgentMark, MarkKind, OnClick, SegmentedChoice, StateMark, Tone, YouMark, tabular_figures};
use crate::{Accent, AppIcon, sql_hl};

/// The Terminal tab's faces and sizes (font option B, `tab/view.rs`).
const UI_FACE: &str = "Inter";
const MONO_FACE: &str = "JetBrains Mono";

/// Rows a result shows before its "Show all" line, unless the screen says
/// otherwise (`row_limit`): the Terminal tab's ten.
const ROW_LIMIT: usize = 10;

type OnView = Rc<dyn Fn(usize, &mut Window, &mut App)>;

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
    by: LogActor,
    name: Option<SharedString>,
    reason: Option<SharedString>,
    finished: Option<SharedString>,
    took: Option<SharedString>,
    outcome: Option<(MarkKind, SharedString)>,
    note: Option<SharedString>,
    running: Option<SharedString>,
    words: Vec<SharedString>,
    error: Vec<SharedString>,
    rows: Option<(usize, bool, Option<OnView>)>,
    grid: Option<AnyElement>,
    show_all: Option<(usize, OnClick)>,
    row_limit: usize,
    unsent: bool,
    selected: bool,
    on_select: Option<OnClick>,
    actions: Vec<(SharedString, SharedString, OnClick)>,
}

impl LogBlock {
    /// A block for `sql` (empty: a block with a head alone), run by you.
    pub fn new(id: impl Into<SharedString>, sql: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            sql: sql.into(),
            by: LogActor::You,
            name: None,
            reason: None,
            finished: None,
            took: None,
            outcome: None,
            note: None,
            running: None,
            words: Vec::new(),
            error: Vec::new(),
            rows: None,
            grid: None,
            show_all: None,
            row_limit: ROW_LIMIT,
            unsent: false,
            selected: false,
            on_select: None,
            actions: Vec::new(),
        }
    }

    pub fn by(mut self, by: LogActor) -> Self {
        self.by = by;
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

    /// The result bar: the row count and Grid | Raw (`raw` chosen or not).
    pub fn rows(mut self, rows: usize, raw: bool, on_view: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.rows = Some((rows, raw, Some(Rc::new(on_view))));
        self
    }

    /// The result's grid, across the block's full width.
    pub fn grid(mut self, grid: impl IntoElement) -> Self {
        self.grid = Some(grid.into_any_element());
        self
    }

    /// How many rows a result shows before its "Show all" line (10 unless
    /// said); the screen gives the grid the same number of rows.
    pub fn row_limit(mut self, rows: usize) -> Self {
        self.row_limit = rows;
        self
    }

    /// The result has `total` rows and is not opened out: past the row limit
    /// it ends in "Show all `total` rows", which `on_click` answers.
    pub fn show_all(mut self, total: usize, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.show_all = Some((total, Rc::new(on_click)));
        self
    }

    /// Never sent to the server: the statement is muted.
    pub fn unsent(mut self) -> Self {
        self.unsent = true;
        self
    }

    /// The chosen block: its fill, and its actions at the top right.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_select(mut self, on_select: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(on_select));
        self
    }

    /// A command of the selected block ("Go to statement").
    pub fn action(mut self, id: impl Into<SharedString>, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.actions.push((id.into(), label.into(), Rc::new(on_click)));
        self
    }
}

impl RenderOnce for LogBlock {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = self.id.clone();
        let part = |name: &str| SharedString::from(format!("{id}-{name}"));
        // The editor's line-number grey, as the terminal's ❯ and rules.
        let rule = theme.highlight_theme.style.editor_line_number.unwrap_or(theme.muted_foreground);
        let time = |name: &str, said: String, shown: SharedString| {
            div()
                .id(part(name))
                .test_support()
                .role(Role::Label)
                .aria_label(said)
                .flex_none()
                .font_family(MONO_FACE)
                .text_size(rems(0.6875))
                .font_features(tabular_figures())
                .child(shown)
        };

        let who_said: SharedString = match &self.by {
            LogActor::You => "You".into(),
            LogActor::Agent(name) => name.clone(),
            LogActor::Jnana => "Jnana".into(),
        };
        let who = match &self.by {
            LogActor::You => YouMark::new(part("you")).small().into_any_element(),
            LogActor::Agent(name) => AgentMark::new(part("agent"), name.clone()).small().into_any_element(),
            LogActor::Jnana => AgentMark::new(part("jnana"), "Jnana").muted().small().into_any_element(),
        };

        let head = h_flex()
            .id(part("head"))
            .test_support()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_1()
            .line_height(rems(1.3333))
            .child(div().id(part("who")).test_support().role(Role::Image).aria_label(who_said).flex_none().min_w(rems(1.)).flex().justify_center().child(who))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(rems(0.8))
                    .whitespace_nowrap()
                    .children(self.name.clone().map(|name| {
                        div()
                            .id(part("name"))
                            .test_support()
                            .role(Role::Label)
                            .aria_label(name.clone())
                            .flex_none()
                            .max_w_full()
                            .truncate()
                            .font_family(UI_FACE)
                            .text_size(rems(0.875))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(name)
                    }))
                    .children(self.reason.clone().map(|reason| {
                        div()
                            .id(part("reason"))
                            .test_support()
                            .role(Role::Label)
                            .aria_label(reason.clone())
                            .min_w_0()
                            .truncate()
                            .font_family(UI_FACE)
                            .text_size(rems(0.8125))
                            .text_color(theme.muted_foreground)
                            .child(reason)
                    })),
            )
            .children(self.finished.map(|at| time("at", format!("finished at {at}"), at).text_color(theme.muted_foreground)))
            .children(self.took.map(|took| time("took", format!("took {took}"), took).text_color(Accent::RunTime.color(cx))))
            .child(match self.outcome {
                Some((kind, word)) => {
                    let tip = word.clone();
                    div()
                        .id(part("outcome"))
                        .test_support()
                        .role(Role::Image)
                        .aria_label(word)
                        .flex_none()
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                        .child(StateMark::new(kind).tight())
                        .into_any_element()
                }
                None => StateMark::new(MarkKind::Filler).tight().into_any_element(),
            });

        // A line in the meta face, starting on the text line.
        let meta = |name: &str, words: SharedString| {
            div()
                .id(part(name))
                .test_support()
                .role(Role::Label)
                .aria_label(words.clone())
                .w_full()
                .pl(rems(1.25))
                .font_family(theme.font_family.clone())
                .text_size(rems(0.8))
                .line_height(rems(1.2))
                .text_color(theme.muted_foreground)
                .child(words)
        };

        let size = theme.mono_font_size * (14. / 13.);
        let statement = (!self.sql.is_empty()).then(|| {
            let styles = sql_hl::highlights(&self.sql, &theme);
            let mut offset = 0;
            v_flex()
                .id(part("sql"))
                .test_support()
                .role(Role::Label)
                .aria_label(self.sql.clone())
                .w_full()
                .font_family(theme.mono_font_family.clone())
                .text_size(size)
                .line_height(size * (22. / 14.))
                .children(self.sql.split('\n').enumerate().map(|(i, text)| {
                    let range = offset..offset + text.len();
                    offset = range.end + 1;
                    let shown = StyledText::new(if text.is_empty() { " ".to_string() } else { text.to_string() });
                    let shown = if self.unsent || text.is_empty() { shown } else { shown.with_highlights(sql_hl::slice(&styles.full_styles, range)) };
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap_1()
                        .text_color(if self.unsent { theme.muted_foreground } else { theme.foreground })
                        .child(div().flex_none().w(rems(1.)).flex().justify_center().text_color(rule).child(if i == 0 { "❯" } else { "" }))
                        .child(div().flex_1().min_w_0().whitespace_normal().child(shown))
                }))
        });

        let result_size = theme.mono_font_size * (12.5 / 13.);
        let printed = |name: &str, lines: Vec<SharedString>| {
            v_flex()
                .id(part(name))
                .test_support()
                .role(Role::Label)
                .aria_label(lines.join("\n"))
                .w_full()
                .items_start()
                .font_family(MONO_FACE)
                .text_size(result_size)
                .line_height(result_size * (20. / 13.))
                .text_color(theme.foreground)
                .children(lines.into_iter().map(|l| div().whitespace_nowrap().child(l)))
        };
        // Plain text for the client's words; only an error keeps a surface.
        let words = (!self.words.is_empty()).then(|| printed("output", self.words).pl(rems(1.25)).py(rems(0.2)));
        let error = (!self.error.is_empty()).then(|| {
            printed("error", self.error)
                .mt(rems(0.4))
                .pl(rems(1.1833))
                .pr_3()
                .py(rems(0.4))
                .rounded(rems(0.4))
                .border_1()
                .border_color(Tone::Danger.line(cx))
                .bg(Tone::Danger.faint(cx))
                .overflow_hidden()
        });

        let bar = self.rows.map(|(rows, raw, on_view)| {
            let count = format!("{rows} row{}", if rows == 1 { "" } else { "s" });
            h_flex()
                .id(part("bar"))
                .test_support()
                .role(Role::Label)
                .aria_label(format!("Result bar: {count}, shown as {}", if raw { "Raw" } else { "Grid" }))
                .ml(rems(-1.))
                .mr(rems(-1.))
                .mt(rems(0.4))
                .px_4()
                .py_1()
                .items_center()
                .justify_between()
                .child(div().text_xs().text_color(theme.muted_foreground).child(count))
                .child(
                    SegmentedChoice::new(part("view"), if raw { 1 } else { 0 }, move |ix, window, cx| {
                        if let Some(f) = &on_view {
                            f(ix, window, cx);
                        }
                    })
                    .option("Grid")
                    .option("Raw"),
                )
        });
        let grid = self.grid.map(|grid| div().ml(rems(-1.)).mr(rems(-1.)).child(grid));
        let limit = self.row_limit;
        let show_all = self.show_all.filter(|(total, _)| *total > limit).map(|(total, on_click)| {
            let words = format!("Show all {total} rows");
            h_flex()
                .id(part("show-all"))
                .test_support()
                .role(Role::Button)
                .aria_label(format!("{words} ({} more)", total - limit))
                .ml(rems(-1.))
                .mr(rems(-1.))
                .px_4()
                .py(rems(0.3))
                .items_center()
                .gap_1p5()
                .text_xs()
                .text_color(theme.muted_foreground)
                .hover(|s| s.text_color(theme.foreground))
                .child(Icon::new(AppIcon::Expanded).small())
                .child(words)
                .on_click(move |e, window, cx| on_click(e, window, cx))
        });

        let actions = (self.selected && !self.actions.is_empty()).then(|| {
            h_flex()
                .absolute()
                .top(rems(0.4))
                .right(rems(0.6667))
                .gap(rems(0.1333))
                .p(rems(0.1333))
                .rounded(theme.radius_lg)
                .bg(theme.popover)
                .border_1()
                .border_color(theme.border)
                .children(self.actions.into_iter().map(|(id, label, f)| Button::new(id).ghost().xsmall().label(label).on_click(move |e, window, cx| f(e, window, cx))))
        });

        v_flex()
            .id(self.id.clone())
            .test_support()
            .relative()
            .w_full()
            .px_4()
            .pt(rems(0.6667))
            .pb(rems(0.75))
            .border_t_1()
            .border_color(theme.border)
            .when(self.selected, |d| d.bg(theme.muted))
            .when_some(self.on_select, |d, f| d.on_click(move |e, window, cx| f(e, window, cx)))
            .child(v_flex().w_full().pb(rems(0.2667)).gap(rems(0.1333)).child(head).children(self.note.map(|n| meta("note", n))))
            .children(statement)
            .children(self.running.map(|r| meta("running", r).pt(rems(0.2667))))
            .children(bar)
            .children(grid)
            .children(show_all)
            .children(words)
            .children(error)
            .children(actions)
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
            .show_all(128, |_, _, _| {})
            .selected(selected)
            .action("log-go", "Go to statement", |_, _, _| {})
            .into_any_element()
    }

    /// Who ran it, why, when, how it ended and what came back are all in the
    /// tree; the block's commands show only while it is chosen.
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
            assert!(window.try_find_by_label("Go to statement").is_none(), "not chosen");
        });
        let chosen = harness::mount_sized(cx, 760., 400., |_, _| agent_block(true));
        harness::look(cx, chosen, |window, _| {
            assert!(window.try_find_by_label("Go to statement").is_some());
        });
    }

    /// The number of rows shown is the screen's: the line appears only past
    /// it, and counts from it.
    #[gpui_kit::test]
    fn the_show_all_line_follows_the_row_limit(cx: &mut TestAppContext) {
        let block = |limit: usize, total: usize| LogBlock::new("log", "SELECT 1;").row_limit(limit).show_all(total, |_, _, _| {}).into_any_element();
        let over = harness::mount_sized(cx, 760., 200., move |_, _| block(5, 8));
        harness::look(cx, over, |window, _| assert_eq!(window.find("log-show-all").label(), Some("Show all 8 rows (3 more)")));
        let within = harness::mount_sized(cx, 760., 200., move |_, _| block(10, 8));
        harness::look(cx, within, |window, _| assert!(window.try_find("log-show-all").is_none()));
    }

    #[gpui_kit::test]
    fn an_error_is_told_in_the_servers_words(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 760., 300., |_, _| {
            LogBlock::new("log", "SELECT amout FROM refunds;")
                .outcome(MarkKind::Failed, "Failed")
                .error_line("ERROR:  column \"amout\" does not exist")
                .error_line("LINE 1: SELECT amout FROM refunds;")
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("log-who").label(), Some("You"));
            assert_eq!(window.find("log-outcome").label(), Some("Failed"));
            assert_eq!(window.find("log-error").label(), Some("ERROR:  column \"amout\" does not exist\nLINE 1: SELECT amout FROM refunds;"));
        });
    }
}
