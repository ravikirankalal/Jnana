//! StepLog: work of several steps, shown step by step as it happens and to be
//! read afterwards (boards "connection-form" and "start-view"): how a
//! connection was made (reach the server, each SSH host, TLS, sign in, open
//! the database), and the places Jnana reads for connections. One line per
//! step: a mark, its name, what came of it, and at the end its time or its
//! count.
//!
//! Two kinds, by how the steps hang together:
//! - `chain`: each step needs the one before it. When one has failed, the
//!   steps still waiting are never left looking pending: they become one line,
//!   "Not tried: TLS, Open shop". A failure has at most three lines beside its
//!   own, so that the log fits a place of a fixed height; earlier steps that
//!   went through then fold into one line with their time.
//! - `apart`: each step stands alone (a place that can't be read stops no
//!   other). Every step keeps its line, under a `heading` where there are
//!   groups.
//!
//! The step that failed opens under its own line: what to do, with the one fix
//! beside it, and what the server said. So does one that asks the user
//! something (`asking`, board "ssh-new-server": a new server's key, a code),
//! with the button that opens the question, and one under way whose program
//! says something meanwhile. Every state has its own mark and its
//! own spoken word, never colour alone. A step that took a second or more has
//! its time in ink: that is where the time went. A line is 1.25 rem.
//!
//! Not here: the frame and the line above the steps (the outcome, progress,
//! Stop, Copy details, folding: the owner's; `ScanStrip` for a scan), the
//! words of an error, an error with no steps (`ErrorNote`), a statement's
//! state (`StateMark`), the log of statements (`LogBlock`) or an agent's steps
//! (`StepRail`).

use std::time::Duration;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, rems,
};
use jnana_db::fmt::duration;

use crate::AppIcon;
use crate::system::{MarkColumn, MarkKind, OnClick, Spinner, StateMark, StatusDot, Tone, tabular_figures, words};

/// Every line's height.
const LINE: f32 = 1.25;
/// How many lines a chain's failure has beside its own.
const BESIDE_FAILURE: usize = 3;
/// From here on a step's time is worth a look.
const LONG: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Passed,
    Nothing,
    LeftOut,
    Running,
    Asking,
    Waiting,
    NotTried,
    Failed,
}

/// One step and how it stands.
pub struct LogStep {
    label: SharedString,
    state: State,
    detail: SharedString,
    end: SharedString,
    time: Option<Duration>,
    help: SharedString,
    said: Option<(SharedString, SharedString)>,
    fix: Option<(SharedString, OnClick)>,
}

impl LogStep {
    fn new(label: impl Into<SharedString>, state: State) -> Self {
        Self { label: label.into(), state, detail: SharedString::default(), end: SharedString::default(), time: None, help: SharedString::default(), said: None, fix: None }
    }

    /// It went through, and something came of it.
    pub fn passed(label: impl Into<SharedString>) -> Self {
        Self::new(label, State::Passed)
    }

    /// It went through and there was nothing (a client that isn't installed).
    pub fn nothing(label: impl Into<SharedString>) -> Self {
        Self::new(label, State::Nothing)
    }

    /// It isn't part of this run: it is switched off.
    pub fn left_out(label: impl Into<SharedString>) -> Self {
        Self::new(label, State::LeftOut)
    }

    /// It is under way.
    pub fn running(label: impl Into<SharedString>) -> Self {
        Self::new(label, State::Running)
    }

    /// It waits for the user's answer, and no time runs meanwhile. Its `fix`
    /// is the button that opens the question.
    pub fn asking(label: impl Into<SharedString>) -> Self {
        Self::new(label, State::Asking)
    }

    /// Its turn comes later. In a chain with a failure it is said to be not
    /// tried.
    pub fn waiting(label: impl Into<SharedString>) -> Self {
        Self::new(label, State::Waiting)
    }

    /// The work ended before its turn (the user stopped it).
    pub fn not_tried(label: impl Into<SharedString>) -> Self {
        Self::new(label, State::NotTried)
    }

    /// It failed.
    pub fn failed(label: impl Into<SharedString>) -> Self {
        Self::new(label, State::Failed)
    }

    /// A few words beside the name: what came of it ("Encrypted", "Password
    /// refused") or what it waits for.
    pub fn detail(mut self, words: impl Into<SharedString>) -> Self {
        self.detail = words.into();
        self
    }

    /// A word at the line's end: a count, "Not installed".
    pub fn end(mut self, words: impl Into<SharedString>) -> Self {
        self.end = words.into();
        self
    }

    /// How long it took, or has taken so far, at the line's end. Of a step
    /// under way it is said in whole seconds, from the first one on.
    pub fn time(mut self, time: Duration) -> Self {
        self.time = Some(time);
        self
    }

    /// Under a step that failed, asks or is under way: what to do about it,
    /// two lines at most.
    pub fn help(mut self, words: impl Into<SharedString>) -> Self {
        self.help = words.into();
        self
    }

    /// Under the same steps: the message as it came, and whose it is ("The
    /// server said"). One line; the owner's Copy details has it whole. The
    /// owner takes any password out first. An empty message draws nothing.
    pub fn said(mut self, who: impl Into<SharedString>, message: impl Into<SharedString>) -> Self {
        self.said = Some((who.into(), message.into())).filter(|(_, message)| !message.trim().is_empty());
        self
    }

    /// Beside a failed step: the one thing that corrects it; beside one that
    /// asks: what opens the question.
    pub fn fix(mut self, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.fix = Some((label.into(), std::rc::Rc::new(on_click)));
        self
    }

    /// The time in words, and whether it is long.
    fn took(&self) -> Option<(SharedString, bool)> {
        let time = self.time?;
        if self.state != State::Running {
            return Some((duration(time).into(), time >= LONG));
        }
        // It ticks: whole seconds.
        (time >= LONG).then(|| (format!("{} s", time.as_secs()).into(), true))
    }

    /// The state in a word, for a screen reader.
    fn spoken(&self) -> &'static str {
        match self.state {
            State::Passed => "done",
            State::Nothing => "nothing there",
            State::LeftOut => "left out",
            State::Running => "under way",
            State::Asking => "waiting for you",
            State::Waiting => "waiting",
            State::NotTried => "not tried",
            State::Failed => "failed",
        }
    }
}

/// The steps, in order.
#[derive(IntoElement)]
pub struct StepLog {
    id: SharedString,
    label: SharedString,
    chain: bool,
    /// A step, and the heading over it when it is the first of its group.
    steps: Vec<(Option<SharedString>, LogStep)>,
    heading: Option<SharedString>,
}

impl StepLog {
    /// Steps that each need the one before. `label` names the log for a screen
    /// reader. Ids come from `id`: a step's line is `{id}-{n}` (its place, from
    /// 0), the folded ones `{id}-before`, the untried ones `{id}-not-tried`;
    /// under a failed step `{id}-{n}-help`, `-said` and `-fix`.
    pub fn chain(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), chain: true, steps: Vec::new(), heading: None }
    }

    /// Steps that stand alone. The ids are `chain`'s.
    pub fn apart(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { chain: false, ..Self::chain(id, label) }
    }

    /// A heading over the steps that follow (its id is its first step's, and
    /// `-heading`).
    pub fn heading(mut self, words: impl Into<SharedString>) -> Self {
        self.heading = Some(words.into());
        self
    }

    /// The next step.
    pub fn step(mut self, step: LogStep) -> Self {
        self.steps.push((self.heading.take(), step));
        self
    }
}

/// What one line shows.
struct Line {
    id: SharedString,
    mark: AnyElement,
    label: SharedString,
    ink: Tone,
    strong: bool,
    detail: SharedString,
    end: SharedString,
    /// The ink of the detail and the end.
    said_ink: Tone,
    time: Option<(SharedString, bool)>,
    /// The state in words, for a screen reader; empty when the label says it.
    spoken: &'static str,
    /// The label is never cut: it takes the lines it needs.
    wraps: bool,
}

impl Line {
    /// A quiet line that stands for several steps. Their names are all it
    /// says, so it wraps and cuts none.
    fn several(id: SharedString, mark: AnyElement, label: String) -> Self {
        Self { id, mark, label: label.into(), ink: Tone::Muted, strong: false, detail: SharedString::default(), end: SharedString::default(), said_ink: Tone::Muted, time: None, spoken: "", wraps: true }
    }

    fn draw(self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (ink, muted, mono) = (theme.foreground, theme.muted_foreground, theme.mono_font_family.clone());
        let id = self.id;
        let part = |name: &str| SharedString::from(format!("{id}-{name}"));
        let mut said = self.label.to_string();
        let time_words: &str = self.time.as_ref().map_or("", |(time, _)| time.as_str());
        for words in [self.spoken, self.detail.as_str(), self.end.as_str(), time_words] {
            if !words.is_empty() {
                said.push_str(", ");
                said.push_str(words);
            }
        }
        let said_ink = self.said_ink.fg(cx);
        h_flex()
            .id(id.clone())
            .test_support()
            .role(Role::ListItem)
            .aria_label(said)
            .w_full()
            .min_w_0()
            .map(|d| if self.wraps { d.min_h(rems(LINE)).items_start() } else { d.h(rems(LINE)).items_center() })
            .gap_1p5()
            // The mark stands by the first line.
            .child(div().flex().flex_none().h(rems(LINE)).items_center().child(MarkColumn::new(self.mark)))
            .child(
                words(self.label)
                    .id(part("label"))
                    .min_w_0()
                    .map(|l| if self.wraps { l.flex_1() } else { l.truncate() })
                    .text_sm()
                    .text_color(self.ink.fg(cx))
                    .when(self.strong, |l| l.font_weight(FontWeight::MEDIUM)),
            )
            .when(!self.detail.is_empty(), |d| d.child(words(self.detail).id(part("detail")).min_w_0().truncate().text_xs().text_color(said_ink)))
            .when(!self.wraps, |d| d.child(div().flex_1()))
            .when(!self.end.is_empty(), |d| d.child(words(self.end).id(part("end")).flex_none().text_xs().text_color(said_ink)))
            .children(self.time.map(|(time, long)| {
                words(time)
                    .id(part("time"))
                    .flex_none()
                    .font_family(mono)
                    .font_features(tabular_figures())
                    .text_xs()
                    .text_color(if long { ink } else { muted })
            }))
            .into_any_element()
    }
}

fn icon(icon: AppIcon, tone: Tone, cx: &App) -> AnyElement {
    Icon::new(icon).xsmall().text_color(tone.fg(cx)).into_any_element()
}

fn mark(state: State, cx: &App) -> AnyElement {
    match state {
        State::Passed => icon(AppIcon::Success, Tone::Success, cx),
        State::Nothing => StateMark::new(MarkKind::Ran).tight().into_any_element(),
        State::LeftOut | State::NotTried => StateMark::new(MarkKind::NotRun).tight().into_any_element(),
        State::Running => Spinner::new().xsmall().primary().into_any_element(),
        State::Asking => StateMark::new(MarkKind::Waiting).tight().into_any_element(),
        State::Waiting => StatusDot::new(Tone::Muted).ring().into_any_element(),
        State::Failed => icon(AppIcon::Error, Tone::Danger, cx),
    }
}

/// What a step opens to, on its label's line.
fn beneath(id: &str, help: SharedString, said: Option<(SharedString, SharedString)>, fix: Option<(SharedString, OnClick)>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let part = |name: &str| SharedString::from(format!("{id}-{name}"));
    let fix = fix.map(|(label, on_click)| Button::new(part("fix")).outline().xsmall().h(rems(1.6)).label(label).on_click(move |e, w, cx| on_click(e, w, cx)));
    let said = said.map(|(who, message)| {
        h_flex()
            .w_full()
            .min_w_0()
            .gap_1p5()
            .items_center()
            .child(words(format!("{who}:")).id(part("said-by")).flex_none().text_xs().text_color(theme.muted_foreground))
            .child(words(message).id(part("said")).min_w_0().truncate().text_xs().font_family(theme.mono_font_family.clone()).text_color(theme.foreground))
    });
    // With nothing to say and nothing to press, no line for it.
    let help = (!help.is_empty() || fix.is_some()).then(|| {
        h_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .items_start()
            .child(words(help).id(part("help")).flex_1().min_w_0().line_clamp(2).text_xs().text_color(theme.foreground))
            .children(fix)
    });
    v_flex().w_full().pl(rems(1.375)).children(help).children(said).into_any_element()
}

impl RenderOnce for StepLog {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let cx: &App = cx;
        let id = self.id;
        let part = |name: &str| SharedString::from(format!("{id}-{name}"));
        let failed = self.chain && self.steps.iter().any(|(_, s)| s.state == State::Failed);

        // After a chain's failure nothing waits any more.
        let untried: Vec<&str> = self.steps.iter().filter(|(_, s)| failed && s.state == State::Waiting).map(|(_, s)| s.label.as_str()).collect();
        let last = (!untried.is_empty()).then(|| Line::several(part("not-tried"), mark(State::NotTried, cx), format!("Not tried: {}", untried.join(", "))).draw(cx));

        // Before it, as many as there is room for: the latest ones whole.
        let before = self.steps.iter().take_while(|(_, s)| s.state != State::Failed).count();
        let room = BESIDE_FAILURE - usize::from(last.is_some());
        let folded = if failed && before > room { before + 1 - room } else { 0 };
        let first = (folded > 0).then(|| {
            let took: Duration = self.steps.iter().take(folded).filter_map(|(_, s)| s.time).sum();
            // A step left out didn't go through: it is named, not counted.
            let out: Vec<&str> = self.steps.iter().take(folded).filter(|(_, s)| s.state == State::LeftOut).map(|(_, s)| s.label.as_str()).collect();
            let through = folded - out.len();
            let mut said = format!("The first {through} {} went through", if through == 1 { "step" } else { "steps" });
            if !out.is_empty() {
                said.push_str(&format!(", without {}", out.join(", ")));
            }
            let mut line = Line::several(part("before"), icon(AppIcon::Success, Tone::Success, cx), said);
            line.time = (took > Duration::ZERO).then(|| (duration(took).into(), took >= LONG));
            line.draw(cx)
        });

        let mut lines: Vec<AnyElement> = first.into_iter().collect();
        for (ix, (heading, step)) in self.steps.into_iter().enumerate().skip(folded) {
            if failed && step.state == State::Waiting {
                continue;
            }
            let line_id = part(&ix.to_string());
            if let Some(heading) = heading {
                lines.push(
                    div()
                        .w_full()
                        .when(!lines.is_empty(), |d| d.pt_1())
                        .child(words(heading).id(SharedString::from(format!("{line_id}-heading"))).truncate().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().muted_foreground))
                        .into_any_element(),
                );
            }
            let state = step.state;
            let (time, spoken) = (step.took(), step.spoken());
            lines.push(
                Line {
                    id: line_id.clone(),
                    mark: mark(state, cx),
                    label: step.label,
                    ink: if matches!(state, State::Passed | State::Running | State::Asking | State::Failed) { Tone::Normal } else { Tone::Muted },
                    strong: matches!(state, State::Running | State::Asking | State::Failed),
                    detail: step.detail,
                    end: step.end,
                    said_ink: match state {
                        State::Failed => Tone::Danger,
                        State::Asking => Tone::Warning,
                        _ => Tone::Muted,
                    },
                    time,
                    spoken,
                    wraps: false,
                }
                .draw(cx),
            );
            let opens = matches!(state, State::Failed | State::Asking | State::Running);
            if opens && (!step.help.is_empty() || step.said.is_some() || step.fix.is_some()) {
                lines.push(beneath(&line_id, step.help, step.said, step.fix, cx));
            }
        }
        lines.extend(last);
        v_flex().id(id.clone()).test_support().role(Role::List).aria_label(self.label).w_full().children(lines)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px};

    use super::*;
    use crate::system::harness;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[gpui_kit::test]
    fn work_under_way_says_each_steps_state(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 660., 300., |_, _| {
            StepLog::chain("log", "Steps of the connection")
                .step(LogStep::passed("Reach db:5432").detail("found the address in 1.9 s").time(ms(2100)))
                .step(LogStep::left_out("TLS").detail("Off, so not encrypted"))
                .step(LogStep::running("Sign in as app").time(ms(6200)))
                .step(LogStep::waiting("Open shop"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("log").label(), Some("Steps of the connection"));
            assert_eq!(window.find("log-0").label(), Some("Reach db:5432, done, found the address in 1.9 s, 2.10 s"));
            assert_eq!(window.find("log-1").label(), Some("TLS, left out, Off, so not encrypted"));
            assert_eq!(window.find("log-2").label(), Some("Sign in as app, under way, 6 s"));
            assert_eq!(window.find("log-3").label(), Some("Open shop, waiting"));
            assert!(window.try_find("log-not-tried").is_none(), "nothing failed yet");
        });
    }

    #[gpui_kit::test]
    fn a_step_that_asks_offers_its_question_and_the_rest_still_waits(cx: &mut TestAppContext) {
        let opened = Rc::new(Cell::new(0));
        let seen = opened.clone();
        let window = harness::mount_sized(cx, 660., 300., move |_, _| {
            let seen = seen.clone();
            StepLog::chain("log", "Steps")
                .step(LogStep::running("Run nc").help("Finish signing in.").said("nc said", "open the page"))
                .step(LogStep::asking("SSH bastion").detail("New server").help("Nothing was sent yet.").fix("Answer…", move |_, _, _| seen.set(seen.get() + 1)))
                .step(LogStep::waiting("Tunnel"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("log-1").label(), Some("SSH bastion, waiting for you, New server"));
            assert_eq!(window.find("log-2").label(), Some("Tunnel, waiting"), "nothing failed");
            let words = harness::labels(window);
            assert!(words.contains(&"open the page".to_string()), "{words:?}");
            assert!(window.find("log-1-help").bounds().top() >= window.find("log-1").bounds().bottom());
        });
        harness::act(cx, window, |window, cx| window.click("log-1-fix", cx));
        assert_eq!(opened.get(), 1);
    }

    #[gpui_kit::test]
    fn in_a_chain_a_failure_opens_under_its_step_and_the_rest_was_not_tried(cx: &mut TestAppContext) {
        let fixed = Rc::new(Cell::new(0));
        let seen = fixed.clone();
        let window = harness::mount_sized(cx, 660., 300., move |_, _| {
            let seen = seen.clone();
            StepLog::chain("log", "Steps")
                .step(LogStep::passed("Reach db:5432").time(ms(12)))
                .step(
                    LogStep::failed("TLS")
                        .detail("Encryption required")
                        .time(ms(8))
                        .help("Turn on TLS and Jnana connects again.")
                        .said("The server said", "FATAL: no encryption")
                        .fix("Turn on TLS and retry", move |_, _, _| seen.set(seen.get() + 1)),
                )
                .step(LogStep::waiting("Sign in as app"))
                .step(LogStep::waiting("Open shop"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let words = harness::labels(window);
            for said in ["Encryption required", "Turn on TLS and Jnana connects again.", "The server said:", "FATAL: no encryption", "Not tried: Sign in as app, Open shop"] {
                assert!(words.contains(&said.to_string()), "{said} in {words:?}");
            }
            assert_eq!(window.find("log-1").label(), Some("TLS, failed, Encryption required, 8.00 ms"));
            assert!(window.try_find("log-2").is_none() && window.try_find("log-3").is_none(), "no step is left looking pending");
            assert!(window.find("log-1-help").bounds().top() >= window.find("log-1").bounds().bottom(), "the help is under its step");
            assert!(window.find("log-not-tried").bounds().top() >= window.find("log-1-said").bounds().bottom(), "the untried ones come last");
        });
        harness::act(cx, window, |window, cx| window.click("log-1-fix", cx));
        assert_eq!(fixed.get(), 1);
    }

    #[gpui_kit::test]
    fn the_steps_not_tried_wrap_and_none_is_cut(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 255., 300., |_, _| {
            StepLog::chain("log", "Steps")
                .step(LogStep::failed("Run cloudflared").detail("Not found"))
                .step(LogStep::waiting("SSH dana@bastion.example.com"))
                .step(LogStep::waiting("Tunnel to db.example.com:5432"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (line, label) = (window.find("log-not-tried").bounds(), window.find("log-not-tried-label").bounds());
            assert!(label.size.height > window.find("log-0").bounds().size.height, "more than one line: {label:?}");
            assert!(label.right() <= px(255.5) && label.bottom() <= line.bottom() + px(0.5), "{label:?} in {line:?}");
        });
    }

    #[gpui_kit::test]
    fn before_a_failure_a_long_chain_folds_and_keeps_its_time(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 660., 300., |_, _| {
            let mut log = StepLog::chain("log", "Steps");
            for n in 0..6 {
                log = log.step(LogStep::passed(format!("Step {n}")).time(ms(100)));
            }
            log.step(LogStep::failed("Open shop").detail("Not found").time(ms(9)).help("Check the name.").said("The server said", "")).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("log-before").label(), Some("The first 4 steps went through, 400 ms"));
            assert!(window.try_find("log-3").is_none(), "folded");
            assert!(window.try_find("log-4").is_some() && window.try_find("log-5").is_some(), "the latest ones are whole");
            assert!(window.try_find("log-6-said").is_none(), "an empty message draws nothing");
            assert!(window.find("log").bounds().size.height <= px(131.5), "no taller than seven lines: {:?}", window.find("log").bounds().size.height);
        });
    }

    #[gpui_kit::test]
    fn a_folded_step_that_was_left_out_is_named_not_counted(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 660., 300., |_, _| {
            let mut log = StepLog::chain("log", "Steps").step(LogStep::passed("Reach db:22")).step(LogStep::left_out("TLS"));
            for n in 0..3 {
                log = log.step(LogStep::passed(format!("Step {n}")));
            }
            log.step(LogStep::failed("Open shop").detail("Not found")).into_any_element()
        });
        harness::look(cx, window, |window, _| assert_eq!(window.find("log-before").label(), Some("The first 2 steps went through, without TLS")));
    }

    /// Steps that stand alone keep every line, whatever became of another.
    #[gpui_kit::test]
    fn apart_every_step_keeps_its_line_under_its_heading(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 255., 400., |_, _| {
            StepLog::apart("log", "Places Jnana reads")
                .heading("SQL clients")
                .step(LogStep::passed("DBeaver").end("2"))
                .step(LogStep::failed("DataGrip and JetBrains IDEs and more of them").end("Can't be read"))
                .step(LogStep::nothing("pgAdmin 4").end("Not installed"))
                .heading("Running here")
                .step(LogStep::waiting("Ports"))
                .step(LogStep::not_tried("SSH").end("not read"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("log-0").label(), Some("DBeaver, done, 2"));
            assert_eq!(window.find("log-2").label(), Some("pgAdmin 4, nothing there, Not installed"));
            assert_eq!(window.find("log-3").label(), Some("Ports, waiting"), "it still has its turn");
            assert_eq!(window.find("log-4").label(), Some("SSH, not tried, not read"));
            assert!(window.try_find("log-not-tried").is_none());
            let (heading, ports) = (window.find("log-3-heading").bounds(), window.find("log-3").bounds());
            assert!(heading.top() >= window.find("log-2").bounds().bottom() && heading.bottom() <= ports.top() + px(0.5), "a heading stands over its group");
            assert_eq!(window.find("log-0").bounds().size.height, ports.size.height, "every step is one line");
            let (long, end) = (window.find("log-1-label").bounds(), window.find("log-1-end").bounds());
            assert!(long.right() <= end.left() && end.right() <= px(255.5), "a long name gives way to the end: {long:?} {end:?}");
        });
    }
}
