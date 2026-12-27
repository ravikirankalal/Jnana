//! ChangePlan: the statements a draft runs as, in their order (board
//! `edit-schema`, phase 35). Each says in words what it does, then is shown
//! exactly as it will be sent, then what it costs or loses where that is
//! true. The same list is the plan before, the progress while it runs and the
//! report afterwards: each statement takes its state in place, and one the
//! server refused opens with the server's words. The one that runs, waits or
//! fails comes into view by itself, once; scrolling away is the user's. What
//! goes before and after (BEGIN, COMMIT) is shown too, quietly, or folded into
//! one line that opens. The change selected on the page is lit, in words and in
//! its SQL.
//!
//! Not here: the draft (`DraftSheet`), applying it (`ApplyBar`), statements
//! that were run and are kept as a log (`LogBlock`), steps with no statement
//! (`StepLog`), and making the SQL (the db crate).

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, TestSupportExt as _, Window, combine_highlights, div, prelude::FluentBuilder as _, rems,
};

use crate::AppIcon;
use crate::system::{DiffKind, EmptyState, ErrorNote, MarkKind, OnClick, StateMark, Tone, said_aloud, words};

/// The margin that holds a statement's number or state, in rem.
const MARGIN: f32 = 1.9;

/// One statement.
pub struct PlanStep {
    sql: SharedString,
    does: Vec<(DiffKind, SharedString)>,
    warns: Vec<(Tone, SharedString)>,
    state: Option<MarkKind>,
    /// What holds it up, or why its end isn't known.
    meanwhile: Option<SharedString>,
    /// What the server remarked while it ran.
    remarks: Vec<SharedString>,
    refused: Option<(SharedString, SharedString)>,
    fix: Option<(SharedString, OnClick)>,
    lit: Option<(usize, Range<usize>)>,
}

impl PlanStep {
    /// `sql`: exactly what is sent.
    pub fn new(sql: impl Into<SharedString>) -> Self {
        Self { sql: sql.into(), does: Vec::new(), warns: Vec::new(), state: None, meanwhile: None, remarks: Vec::new(), refused: None, fix: None, lit: None }
    }

    /// The change among its [`Self::does`] that is selected on the page, and
    /// the bytes of its SQL that make it.
    pub fn lit(mut self, change: usize, sql: Range<usize>) -> Self {
        self.lit = Some((change, sql));
        self
    }

    /// A change of the draft it makes ("Rename note to customer_note").
    pub fn does(mut self, kind: DiffKind, words: impl Into<SharedString>) -> Self {
        self.does.push((kind, words.into()));
        self
    }

    /// What it costs or loses, in plain words: danger for data that goes,
    /// warning for a wait or a likely refusal. Only what is known to be true.
    pub fn warns(mut self, tone: Tone, words: impl Into<SharedString>) -> Self {
        self.warns.push((tone, words.into()));
        self
    }

    /// How far it got: `Running`, `Uncommitted` (run, and still undone by a
    /// failure after it), `Committed`, `RolledBack`, `NotRun`. The others have
    /// words of their own: [`Self::waits`], [`Self::refused`],
    /// [`Self::unknown`].
    pub fn state(mut self, state: MarkKind) -> Self {
        self.state = Some(state);
        self
    }

    /// What the server remarked while it ran, in its own words ("NOTICE: …",
    /// "Note 1071: …"): neither a warning of Jnana's nor a refusal. One call
    /// for each remark.
    pub fn said(mut self, words: impl Into<SharedString>) -> Self {
        self.remarks.push(words.into());
        self
    }

    /// Sent, and held up: by what, and what that means for others ("Waiting
    /// for another session's lock on orders. New queries on it wait too.").
    pub fn waits(mut self, words: impl Into<SharedString>) -> Self {
        self.state = Some(MarkKind::Waiting);
        self.meanwhile = Some(words.into());
        self
    }

    /// Sent, and no answer came: why, and what happens now ("The connection
    /// dropped. It may or may not have run; orders is read again to see.").
    pub fn unknown(mut self, words: impl Into<SharedString>) -> Self {
        self.state = Some(MarkKind::Filler);
        self.meanwhile = Some(words.into());
        self
    }

    /// The server's own words, and what they mean here.
    pub fn refused(mut self, said: impl Into<SharedString>, means: impl Into<SharedString>) -> Self {
        self.state = Some(MarkKind::Failed);
        self.refused = Some((said.into(), means.into()));
        self
    }

    /// The way to what stands in its way ("Show those rows"), whether it was
    /// refused already or is only warned of. Parts: `{id}-refused-{n}-fix`,
    /// `{id}-fix-{n}`.
    pub fn fix(mut self, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.fix = Some((label.into(), Rc::new(on_click)));
        self
    }
}

type OnGo = Rc<dyn Fn(usize, usize, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ChangePlan {
    id: SharedString,
    steps: Vec<PlanStep>,
    before: Option<SharedString>,
    after: Option<SharedString>,
    folded: Option<SharedString>,
    nothing: (SharedString, SharedString),
    on_go: Option<OnGo>,
}

impl ChangePlan {
    /// Parts: `{id}-step-{n}`, `{id}-sql-{n}`, `{id}-does-{n}-{m}`,
    /// `{id}-frame`, `{id}-before`, `{id}-after`.
    pub fn new(id: impl Into<SharedString>, steps: Vec<PlanStep>) -> Self {
        Self { id: id.into(), steps, before: None, after: None, folded: None, nothing: ("Nothing to run".into(), SharedString::default()), on_go: None }
    }

    /// What is sent before the first and after the last statement.
    pub fn within(mut self, before: impl Into<SharedString>, after: impl Into<SharedString>) -> Self {
        self.before = Some(before.into()).filter(|sql: &SharedString| !sql.is_empty());
        self.after = Some(after.into()).filter(|sql: &SharedString| !sql.is_empty());
        self
    }

    /// Those are one line that names them ("BEGIN, 10 s lock limit, COMMIT"),
    /// and are shown whole once it is pressed.
    pub fn folded(mut self, words: impl Into<SharedString>) -> Self {
        self.folded = Some(words.into());
        self
    }

    /// Said while there is no statement.
    pub fn nothing(mut self, title: impl Into<SharedString>, words: impl Into<SharedString>) -> Self {
        self.nothing = (title.into(), words.into());
        self
    }

    /// A change was pressed: its statement and its place in it. The screen
    /// goes to the cell it was made in.
    pub fn on_go(mut self, handler: impl Fn(usize, usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_go = Some(Rc::new(handler));
        self
    }
}

/// SQL as it is sent, in its colours, `lit` where a change is selected;
/// `quiet` for what goes around it.
fn code(id: SharedString, sql: SharedString, lit: Option<Range<usize>>, quiet: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let text = if quiet {
        StyledText::new(sql.clone())
    } else {
        let lit = lit.filter(|lit| sql.get(lit.clone()).is_some());
        let light = HighlightStyle { background_color: Some(theme.table_active), ..Default::default() };
        let styles = crate::sql_hl::highlights(&sql, theme).full_styles.clone();
        StyledText::new(sql.clone()).with_highlights(combine_highlights(styles, lit.map(|lit| (lit, light))).collect::<Vec<_>>())
    };
    div()
        .id(id)
        .test_support()
        .role(Role::Label)
        // A screen reader takes a label's words from its value.
        .aria_value(sql)
        .w_full()
        .min_w_0()
        .whitespace_normal()
        .font_family(theme.mono_font_family.clone())
        .text_color(if quiet { theme.muted_foreground } else { theme.foreground })
        .child(text)
        .into_any_element()
}

fn state_words(state: MarkKind) -> &'static str {
    match state {
        MarkKind::Running => "running",
        MarkKind::Failed => "failed",
        MarkKind::NotRun => "not run",
        MarkKind::RolledBack => "undone",
        MarkKind::Uncommitted | MarkKind::InTransaction => "run, not final yet",
        MarkKind::Waiting => "waiting",
        MarkKind::Filler => "not known whether it ran",
        _ => "done",
    }
}

impl PlanStep {
    /// "Statement 2 of 3, failed: Drop legacy_ref".
    fn named(&self, n: usize, count: usize) -> String {
        let does = self.does.iter().map(|(_, words)| words.to_string()).collect::<Vec<_>>().join(", ");
        match self.state {
            Some(state) => format!("Statement {} of {count}, {}: {does}", n + 1, state_words(state)),
            None => format!("Statement {} of {count}: {does}", n + 1),
        }
    }
}

/// The statement the user must know of first: one that failed, else one whose
/// end isn't known, that waits, or that runs.
fn in_question(steps: &[PlanStep]) -> Option<usize> {
    let first = |state: MarkKind| steps.iter().position(|step| step.state == Some(state));
    [MarkKind::Failed, MarkKind::Filler, MarkKind::Waiting, MarkKind::Running].into_iter().find_map(first)
}

/// Where the list is scrolled to, the statement and the selected change it
/// last went to, and whether what goes around them is opened.
struct Follows {
    scroll: ScrollHandle,
    step: Option<usize>,
    lit: Option<(usize, usize)>,
    opened: bool,
}

/// The server's words and what they mean, as sentences: no full stop is added
/// after words that end a sentence or a quote.
fn followed(said: &str, means: &str) -> String {
    let said = said.trim_end();
    let stop = if said.ends_with(['.', '!', '?', '"', '”']) { "" } else { "." };
    if means.is_empty() { format!("{said}{stop}") } else { format!("{said}{stop} {means}") }
}

/// The one thing worth saying aloud about how far the statements got; `None`
/// while they are only a plan.
fn news(steps: &[PlanStep]) -> Option<String> {
    let count = steps.len();
    if let Some(n) = in_question(steps) {
        let step = &steps[n];
        let more = step.refused.as_ref().map(|(said, means)| followed(said, means)).or_else(|| step.meanwhile.as_ref().map(|words| words.to_string()));
        return Some(more.map_or_else(|| step.named(n, count), |more| format!("{}. {more}", step.named(n, count))));
    }
    let last = steps.iter().rposition(|step| step.state.is_some())?;
    let words = state_words(steps[last].state?);
    let all = steps.iter().all(|step| step.state.is_some_and(|state| state_words(state) == words));
    Some(if all { format!("All statements: {words}.") } else { steps[last].named(last, count) })
}

fn draw(id: &SharedString, n: usize, count: usize, step: PlanStep, on_go: &Option<OnGo>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let part = |part: &str| SharedString::from(format!("{id}-{part}-{n}"));
    let said = step.named(n, count);
    let margin = h_flex().flex_none().w(rems(MARGIN)).h(rems(1.2)).justify_center().text_color(theme.muted_foreground);
    let margin = match step.state {
        Some(state) => margin.child(StateMark::new(state).tight()),
        None => margin.child((n + 1).to_string()),
    };
    let (lit, sql_lit) = step.lit.unzip();
    let does = step.does.into_iter().enumerate().map(|(m, (kind, text))| {
        let (icon, tone, _) = kind.mark();
        let go = on_go.clone();
        h_flex()
            .id(SharedString::from(format!("{id}-does-{n}-{m}")))
            .test_support()
            .gap_1p5()
            .items_center()
            .role(Role::Button)
            .aria_label(text.clone())
            .aria_selected(lit == Some(m))
            .when(lit == Some(m), |line| line.bg(theme.table_active))
            .when_some(go, |line, go| line.cursor_pointer().hover(|s| s.underline()).on_click(move |_, window, cx| go(n, m, window, cx)))
            .child(div().flex_none().text_color(tone.fg(cx)).child(Icon::new(icon).xsmall()))
            .child(div().min_w_0().child(words(text).id("words")))
    });
    let warning = |part: String, tone: Tone, text: SharedString| {
        h_flex()
            .gap_1p5()
            .items_start()
            .text_color(tone.fg(cx))
            .child(div().flex_none().pt(rems(0.1)).child(Icon::new(AppIcon::Warning).xsmall()))
            .child(div().min_w_0().child(words(text).id(SharedString::from(part))))
    };
    let remarks = step.remarks.into_iter().enumerate().map(|(m, text)| {
        div()
            .id(SharedString::from(format!("{id}-said-{n}-{m}")))
            .test_support()
            .role(Role::Label)
            .aria_value(format!("The server says: {text}"))
            .w_full()
            .min_w_0()
            .text_color(theme.muted_foreground)
            .child(text)
    });
    let meanwhile = step.meanwhile.map(|text| warning(format!("{id}-meanwhile-{n}"), Tone::Warning, text));
    let warns = step.warns.into_iter().enumerate().map(|(m, (tone, text))| warning(format!("{id}-warns-{n}-{m}"), tone, text));
    // One way out: at the refusal where there is one, else under the warnings.
    let mut fix = step.fix;
    let refused = step.refused.map(|(title, body)| {
        let note = ErrorNote::new(part("refused"), title).body(body);
        match fix.take() {
            Some((label, on_click)) => note.fix(label, move |e, window, cx| on_click(e, window, cx)),
            None => note,
        }
    });
    let fix = fix.map(|(label, on_click)| {
        let button = Button::new(part("fix")).outline().xsmall().label(label).on_click(move |e, window, cx| on_click(e, window, cx));
        h_flex().w_full().child(button)
    });
    h_flex()
        .id(part("step"))
        .test_support()
        .role(Role::Group)
        .aria_label(said)
        .w_full()
        .items_start()
        .py_3()
        .pr_3()
        .border_b_1()
        .border_color(theme.border)
        .child(margin)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(v_flex().gap_1().text_sm().children(does))
                .child(code(part("sql"), step.sql, sql_lit, false, cx))
                .children(remarks)
                .children(meanwhile)
                .children(warns)
                .children(refused)
                .children(fix),
        )
        .into_any_element()
}

impl RenderOnce for ChangePlan {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let follows = window.use_keyed_state(SharedString::from(format!("{id}-follows")), cx, |_, _| Follows { scroll: ScrollHandle::new(), step: None, lit: None, opened: false });
        let (scroll, step) = (follows.read(cx).scroll.clone(), in_question(&self.steps));
        let opened = self.folded.is_none() || follows.read(cx).opened;
        let (before, after) = (self.before.filter(|_| opened), self.after.filter(|_| opened));
        let news = news(&self.steps);
        // Among the children: the words said aloud come first, then the line
        // that opens what goes around, then what is sent before.
        let above = usize::from(news.is_some()) + usize::from(self.folded.is_some()) + usize::from(before.is_some());
        let lit = self.steps.iter().enumerate().find_map(|(n, step)| step.lit.as_ref().map(|(m, _)| (n, *m)));
        let (went, showed) = (follows.read(cx).step, follows.read(cx).lit);
        if went != step || showed != lit {
            if let Some(to) = step.filter(|_| went != step).or(lit.filter(|_| showed != lit).map(|(n, _)| n)) {
                scroll.scroll_to_item(above + to);
            }
            follows.update(cx, |follows, _| (follows.step, follows.lit) = (step, lit));
        }
        let frame = self.folded.map(|words| {
            let (follows, muted) = (follows.clone(), cx.theme().muted_foreground);
            let chevron = if opened { AppIcon::Expanded } else { AppIcon::Collapsed };
            let button = Button::new(SharedString::from(format!("{id}-frame"))).ghost().xsmall().text_color(muted).icon(Icon::new(chevron).text_color(muted));
            let button = button.label(words).aria_expanded(opened).on_click(move |_, _, cx| {
                follows.update(cx, |follows, cx| {
                    follows.opened = !follows.opened;
                    cx.notify();
                })
            });
            h_flex().w_full().px_1().py_1().border_b_1().border_color(cx.theme().border).child(button)
        });
        let cx: &App = cx;
        let border = cx.theme().border;
        let body = v_flex().id(id.clone()).test_support().size_full().min_h_0().overflow_y_scroll().track_scroll(&scroll).text_xs();
        if self.steps.is_empty() {
            let (title, text) = self.nothing;
            let state = EmptyState::new(SharedString::from(format!("{id}-nothing")), AppIcon::Write, title).description(text);
            return body.items_center().justify_center().p_4().child(state);
        }
        let count = self.steps.len();
        let news = news.map(|news| said_aloud(format!("{id}-news"), news));
        let around = |part: &str, sql: SharedString| {
            div().w_full().py_1p5().pl(rems(MARGIN)).pr_3().border_b_1().border_color(border).child(code(SharedString::from(format!("{id}-{part}")), sql, None, true, cx))
        };
        let before = before.map(|sql| around("before", sql));
        let after = after.map(|sql| around("after", sql));
        let steps: Vec<AnyElement> = self.steps.into_iter().enumerate().map(|(n, step)| draw(&id, n, count, step, &self.on_go, cx)).collect();
        body.relative().children(news).children(frame).children(before).children(steps).children(after)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{ScrollDelta, TestAppContext, point, px};

    use super::*;
    use crate::system::harness;

    const DROP: &str = "ALTER TABLE public.orders\n  DROP COLUMN legacy_ref;";

    /// The plan holds the exact SQL and what it loses; a change leads back to
    /// where it was made.
    #[gpui_kit::test]
    fn a_plan_says_what_runs_word_for_word(cx: &mut TestAppContext) {
        let went = Rc::new(RefCell::new(Vec::new()));
        let seen = went.clone();
        let window = harness::mount_sized(cx, 400., 600., move |_, _| {
            let seen = seen.clone();
            let steps = vec![
                PlanStep::new("ALTER TABLE a ADD b text;").does(DiffKind::Insert, "Add b").does(DiffKind::Edit, "Change c"),
                PlanStep::new(DROP).does(DiffKind::Delete, "Drop legacy_ref").warns(Tone::Danger, "Its values are deleted."),
            ];
            ChangePlan::new("plan", steps).within("BEGIN;", "COMMIT;").on_go(move |n, m, _, _| seen.borrow_mut().push((n, m))).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("plan-sql-1").value(), Some(DROP));
            assert!(harness::labels(window).iter().any(|said| said == DROP), "the SQL is in what is read out");
            assert_eq!(window.find("plan-step-0").label(), Some("Statement 1 of 2: Add b, Change c"));
            assert!(window.try_find("plan-before").is_some() && window.try_find("plan-after").is_some());
            assert!(harness::labels(window).iter().any(|label| label == "Its values are deleted."));
        });
        harness::act(cx, window, |window, cx| window.click("plan-does-0-1", cx));
        assert_eq!(*went.borrow(), [(0, 1)]);
    }

    /// What goes around the statements is one line until it is pressed, and the
    /// change selected on the page is told apart from its neighbours.
    #[gpui_kit::test]
    fn the_frame_opens_and_the_selected_change_is_lit(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 400., 600., |_, _| {
            let sql = "ALTER TABLE a\n  ADD b text,\n  DROP COLUMN c;";
            let step = PlanStep::new(sql).does(DiffKind::Insert, "Add b").does(DiffKind::Delete, "Drop c").lit(1, 30..43);
            ChangePlan::new("plan", vec![step]).within("BEGIN;", "COMMIT;").folded("BEGIN, COMMIT").into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("plan-before").is_none() && window.try_find("plan-after").is_none());
            assert_eq!((window.find("plan-does-0-0").selected(), window.find("plan-does-0-1").selected()), (Some(false), Some(true)));
        });
        harness::act(cx, window, |window, cx| window.click("plan-frame", cx));
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("plan-before").value(), Some("BEGIN;"));
            assert_eq!(window.find("plan-after").value(), Some("COMMIT;"));
        });
    }

    /// Afterwards the same list is the report: done, refused with the
    /// server's words, and not run are each said.
    #[gpui_kit::test]
    fn after_a_failure_each_statement_says_how_far_it_got(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 400., 600., |_, _| {
            let step = |words: &'static str| PlanStep::new("ALTER TABLE a;").does(DiffKind::Insert, words);
            let steps = vec![step("Add b").state(MarkKind::Committed), step("Add a key").refused("Cannot add foreign key constraint", "3 rows point nowhere."), step("Add i").state(MarkKind::NotRun)];
            ChangePlan::new("plan", steps).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let said = |n: usize| window.find(SharedString::from(format!("plan-step-{n}"))).label().unwrap_or_default().to_string();
            assert_eq!(said(0), "Statement 1 of 3, done: Add b");
            assert_eq!(said(1), "Statement 2 of 3, failed: Add a key");
            assert_eq!(said(2), "Statement 3 of 3, not run: Add i");
            assert!(harness::labels(window).iter().any(|label| label == "Cannot add foreign key constraint"));
        });
    }

    /// The server's remarks stand under their statement in its words, told
    /// apart from Jnana's own warnings, and are read out as the server's.
    #[gpui_kit::test]
    fn what_the_server_remarked_is_read_as_its_own(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 400., 600., |_, _| {
            let step = PlanStep::new("DROP INDEX a;").does(DiffKind::Delete, "Drop a").state(MarkKind::Committed);
            let step = step.said("NOTICE: index \"a\" does not exist, skipping").said("NOTICE: done");
            ChangePlan::new("plan", vec![step]).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("plan-said-0-0").value(), Some("The server says: NOTICE: index \"a\" does not exist, skipping"));
            assert_eq!(window.find("plan-said-0-1").value(), Some("The server says: NOTICE: done"));
            assert!(window.find("plan-said-0-0").bounds().top() >= window.find("plan-sql-0").bounds().bottom());
            assert!(window.try_find("plan-warns-0-0").is_none(), "no warning");
        });
    }

    /// The way to the rows in question is offered at a warning as at a refusal.
    #[gpui_kit::test]
    fn a_warning_has_its_way_out_too(cx: &mut TestAppContext) {
        let went = Rc::new(RefCell::new(0));
        let seen = went.clone();
        let window = harness::mount_sized(cx, 400., 600., move |_, _| {
            let step = || {
                let seen = seen.clone();
                PlanStep::new("ALTER TABLE a;").does(DiffKind::Edit, "Require b").fix("Show those rows", move |_, _, _| *seen.borrow_mut() += 1)
            };
            let steps = vec![step().warns(Tone::Warning, "212 rows have no b."), step().refused("b has nulls", "212 rows have no b.")];
            ChangePlan::new("plan", steps).into_any_element()
        });
        harness::act(cx, window, |window, cx| window.click("plan-fix-0", cx));
        harness::act(cx, window, |window, cx| window.click("plan-refused-1-fix", cx));
        assert_eq!(*went.borrow(), 2);
        harness::look(cx, window, |window, _| assert!(window.try_find("plan-fix-1").is_none(), "once each"));
    }

    /// The statement that failed comes into view, and stays the user's to
    /// scroll away from.
    #[gpui_kit::test]
    fn a_failed_statement_comes_into_view(cx: &mut TestAppContext) {
        let failed = Rc::new(RefCell::new(false));
        let shown = failed.clone();
        let window = harness::mount_sized(cx, 400., 200., move |_, _| {
            let steps = (0..12).map(|n| {
                let step = PlanStep::new("ALTER TABLE a;").does(DiffKind::Insert, format!("Add c{n}"));
                if n == 9 && *shown.borrow() { step.refused("No", "Not that one.") } else { step }
            });
            ChangePlan::new("plan", steps.collect()).within("BEGIN;", "COMMIT;").into_any_element()
        });
        let in_view = |cx: &mut TestAppContext, n: usize| {
            harness::look(cx, window, |window, _| {
                let (list, step) = (window.find("plan").bounds(), window.find(SharedString::from(format!("plan-step-{n}"))).bounds());
                step.top() >= list.top() - px(1.) && step.bottom() <= list.bottom() + px(1.)
            })
        };
        assert!(in_view(cx, 0) && !in_view(cx, 9));
        *failed.borrow_mut() = true;
        in_view(cx, 9);
        assert!(in_view(cx, 9));
        harness::act(cx, window, |window, cx| window.scroll("plan-step-9", ScrollDelta::Pixels(point(px(0.), px(2_000.))), cx));
        in_view(cx, 0);
        assert!(in_view(cx, 0), "it doesn't hold the user there");
    }

    /// A plan says nothing by itself; once it runs, each change of state is
    /// said once: the words stay the same until the next.
    #[gpui_kit::test]
    fn each_change_of_state_is_said_aloud(cx: &mut TestAppContext) {
        use std::cell::Cell;
        let at = Rc::new(Cell::new(0));
        let shown = at.clone();
        let window = harness::mount_sized(cx, 400., 600., move |_, _| {
            let first = PlanStep::new("ALTER TABLE a;").does(DiffKind::Insert, "Add b");
            let second = PlanStep::new("ALTER TABLE a;").does(DiffKind::Delete, "Drop c");
            let steps = match shown.get() {
                0 => vec![first, second],
                1 => vec![first.state(MarkKind::Running), second],
                2 => vec![first.waits("Waiting for another session's lock."), second],
                3 => vec![first.state(MarkKind::Uncommitted), second.state(MarkKind::Running)],
                4 => vec![first.state(MarkKind::Uncommitted), second.unknown("The connection dropped.")],
                5 => vec![first.state(MarkKind::RolledBack), second.refused("It is used", "A view reads it.")],
                _ => vec![first.state(MarkKind::Committed), second.state(MarkKind::Committed)],
            };
            ChangePlan::new("plan", steps).into_any_element()
        });
        for (n, said) in [
            None,
            Some("Statement 1 of 2, running: Add b"),
            Some("Statement 1 of 2, waiting: Add b. Waiting for another session's lock."),
            Some("Statement 2 of 2, running: Drop c"),
            Some("Statement 2 of 2, not known whether it ran: Drop c. The connection dropped."),
            Some("Statement 2 of 2, failed: Drop c. It is used. A view reads it."),
            Some("All statements: done."),
        ]
        .into_iter()
        .enumerate()
        {
            at.set(n);
            harness::look(cx, window, |window, _| {
                assert_eq!(window.try_find("plan-news").and_then(|news| news.value().map(str::to_string)).as_deref(), said);
                assert_eq!(window.try_find("plan-meanwhile-0").is_some(), n == 2, "a wait is seen as well");
            });
        }
    }

    #[gpui_kit::test]
    fn with_nothing_to_run_it_says_so(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| ChangePlan::new("plan", Vec::new()).nothing("Nothing to run", "Change a cell.").into_any_element());
        harness::look(cx, window, |window, _| assert!(harness::labels(window).iter().any(|label| label == "Nothing to run")));
    }
}
