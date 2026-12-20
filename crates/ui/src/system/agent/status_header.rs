//! StatusHeader: the top of the Agent page (canvas component StatusHeader).
//! The heading and its connection; one status row (a spinner while the
//! agent works, else a dot in the status's tone), its title and what it
//! is on (plain, or a link to where it is waiting); an optional action
//! (Stop); then the step rail, the hold line, the always-allowed chip and,
//! when the agent left, the finished terminals' line.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, ClickEvent, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, rems};

use crate::system::{AgentDetails, AllowChip, HoldLine, LinkButton, OnClick, RunBand, RunMark, StatusDot, StepRail, Tone, words};
use crate::AppIcon;

enum Sub {
    Plain(SharedString),
    /// A plain line in a tone: a run that completed with steps that
    /// didn't end done (Phase 18 QA, bug 5).
    Toned(SharedString, Tone),
    Link(LinkButton),
}

type Action = (SharedString, SharedString, OnClick);

#[derive(IntoElement)]
pub struct StatusHeader {
    id: SharedString,
    heading: SharedString,
    context: SharedString,
    tone: Tone,
    title: SharedString,
    ring: bool,
    working: bool,
    sub: Option<Sub>,
    action: Option<Action>,
    rail: Option<StepRail>,
    hold: Option<HoldLine>,
    allow: Option<AllowChip>,
    finished: Option<(SharedString, Action)>,
    run: bool,
    rail_run: Option<RunBand>,
    agent: Option<AgentDetails>,
}

/// The status mark's box (12 × 20 px), so the title lines up with or
/// without a spinner.
const MARK_W: f32 = 0.8;
const MARK_H: f32 = 1.3333;
/// The rail sits under the title, past the status mark (20 px).
const UNDER_TITLE: f32 = 1.3333;
/// The finished terminals' words keep this much room beside their button;
/// with less, the button wraps under them.
const FINISHED_MIN_W: f32 = 10.0;

impl StatusHeader {
    /// "Agent", "Shop". `id` is unique per header; its words derive theirs
    /// from it.
    pub fn new(id: impl Into<SharedString>, heading: impl Into<SharedString>, context: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            heading: heading.into(),
            context: context.into(),
            tone: Tone::Muted,
            title: SharedString::default(),
            ring: false,
            working: false,
            sub: None,
            action: None,
            rail: None,
            hold: None,
            allow: None,
            finished: None,
            run: false,
            rail_run: None,
            agent: None,
        }
    }

    /// Whose status it is: the agent's mark and name, before the title,
    /// opening its details.
    pub fn agent(mut self, agent: AgentDetails) -> Self {
        self.agent = Some(agent);
        self
    }

    /// The status is a code run: its RunMark, in the status's tone, in
    /// place of the dot (a spinner, while working, still wins).
    pub fn run(mut self, run: bool) -> Self {
        self.run = run;
        self
    }

    /// The code run's band on the step rail.
    pub fn rail_run(mut self, band: RunBand) -> Self {
        self.rail_run = Some(band);
        self
    }

    /// What the agent is doing, in the tone of its state.
    pub fn status(mut self, tone: Tone, title: impl Into<SharedString>) -> Self {
        self.tone = tone;
        self.title = title.into();
        self
    }

    /// Present but not active (idle, left): the dot is a ring.
    pub fn ring(mut self) -> Self {
        self.ring = true;
        self
    }

    /// Working now: a spinner instead of the dot.
    pub fn working(mut self) -> Self {
        self.working = true;
        self
    }

    /// What it is on, as plain words ("Quiet 6 min").
    pub fn sub(mut self, sub: impl Into<SharedString>) -> Self {
        let sub: SharedString = sub.into();
        self.sub = (!sub.is_empty()).then_some(Sub::Plain(sub));
        self
    }

    /// Where it waits for the user ("Step 7 · a question in Terminal 2 ›").
    /// The line under the title in `tone` (Warning: "Code run c36
    /// completed · 4 steps (3 done, 1 failed)").
    pub fn sub_toned(mut self, sub: impl Into<SharedString>, tone: Tone) -> Self {
        let sub: SharedString = sub.into();
        self.sub = (!sub.is_empty()).then_some(Sub::Toned(sub, tone));
        self
    }

    pub fn sub_link(mut self, link: LinkButton) -> Self {
        self.sub = Some(Sub::Link(link));
        self
    }

    /// The one thing to do from here (Stop).
    pub fn action(mut self, id: impl Into<SharedString>, label: impl Into<SharedString>, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.action = Some((id.into(), label.into(), Rc::new(handler)));
        self
    }

    pub fn rail(mut self, rail: StepRail) -> Self {
        self.rail = Some(rail);
        self
    }

    pub fn hold(mut self, hold: HoldLine) -> Self {
        self.hold = Some(hold);
        self
    }

    pub fn allow(mut self, allow: AllowChip) -> Self {
        self.allow = Some(allow);
        self
    }

    /// The agent left: what is still open, and the action that closes it.
    pub fn finished(
        mut self,
        text: impl Into<SharedString>,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.finished = Some((text.into(), (id.into(), label.into(), Rc::new(handler))));
        self
    }
}

fn action_button((id, label, handler): Action) -> Button {
    Button::new(id).outline().small().label(label).on_click(move |e, w, cx| handler(e, w, cx))
}

impl RenderOnce for StatusHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = |part: &str| SharedString::from(format!("{}-{part}", self.id));
        let mark = div().flex_none().w(rems(MARK_W)).h(rems(MARK_H)).flex().items_center().justify_center().map(|d| {
            if self.working {
                // ST22: the one spinner, steel blue.
                d.child(crate::system::StateMark::new(crate::system::MarkKind::Running).tight())
            } else if self.run {
                d.child(RunMark::new(id("run-mark"), self.tone))
            } else {
                d.child(StatusDot::new(self.tone).when(self.ring, StatusDot::ring))
            }
        });
        let sub = self.sub.map(|sub| match sub {
            Sub::Plain(text) => words(text).id(id("sub")).text_xs().text_color(theme.muted_foreground).into_any_element(),
            Sub::Toned(text, tone) => words(text).id(id("sub")).text_xs().text_color(tone.fg(cx)).into_any_element(),
            Sub::Link(link) => link.into_any_element(),
        });
        v_flex()
            .w_full()
            .gap_2()
            .px(rems(0.9333))
            .py_3()
            .border_b_1()
            .border_color(theme.border)
            .text_sm()
            .child(
                h_flex()
                    .items_baseline()
                    .gap_1p5()
                    .child(words(self.heading).id(id("heading")).font_weight(FontWeight::SEMIBOLD))
                    .child(words(self.context).id(id("context")).min_w_0().truncate().text_xs().text_color(theme.muted_foreground)),
            )
            .child(
                h_flex()
                    .items_start()
                    .gap_2()
                    .child(mark)
                    .child(
                        v_flex().flex_1().min_w_0().items_start().child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap_1p5()
                                .children(self.agent.map(|agent| div().flex_none().child(agent)))
                                .child(words(self.title).id(id("title")).min_w_0().font_weight(FontWeight::MEDIUM)),
                        )
                        .children(sub),
                    )
                    .children(self.action.map(action_button)),
            )
            .children(self.rail.map(|rail| div().pl(rems(UNDER_TITLE)).child(match self.rail_run {
                Some(band) => rail.run(band),
                None => rail,
            })))
            .children(self.hold)
            .children(self.allow.map(|allow| h_flex().child(allow)))
            .children(self.finished.map(|(text, action)| {
                // One line that truncates; in a narrow panel the button
                // wraps under it (QA, phase 18: the words had no width left
                // beside the button and ran down the panel a letter a line).
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(rems(FINISHED_MIN_W))
                            .items_center()
                            .gap_2()
                            .child(Icon::new(AppIcon::Terminal).small().flex_none().text_color(theme.muted_foreground))
                            .child(words(text).id(id("finished")).flex_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground)),
                    )
                    .child(action_button(action).flex_none())
            }))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use chrono::Local;
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn waiting_points_to_where_and_stop_reaches_its_handler(cx: &mut TestAppContext) {
        let stops = Rc::new(Cell::new(0));
        let seen = stops.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            let mut slots = vec![0u8; crate::system::RAIL_SLOTS];
            slots[29] = 1;
            StatusHeader::new("status", "Agent", "Shop")
                .status(Tone::Warning, "Claude Code is waiting for you")
                .sub_link(LinkButton::new("waits-in", AppIcon::Terminal, "Step 7 · a question in Terminal 2"))
                .action("agent-stop", "Stop", move |_, _, _| seen.set(seen.get() + 1))
                .rail(StepRail::new("agent-rail", &slots, Local::now()).label("Waiting 20 s"))
                .hold(HoldLine::new("hold", "Holds Shop since 16:40", "1 terminal, nothing else open"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            for want in ["Agent", "Shop", "Claude Code is waiting for you", "Waiting 20 s", "Holds Shop since 16:40"] {
                assert!(labels.iter().any(|l| l == want), "{want} in {labels:?}");
            }
            assert_eq!(window.find("waits-in").label(), Some("Step 7 · a question in Terminal 2"));
            assert_eq!(window.find("agent-rail").label(), Some("1 step in the last 10 minutes, newest on the right"));
        });
        harness::act(cx, window, |window, cx| window.click("agent-stop", cx));
        assert_eq!(stops.get(), 1);
    }

    #[gpui_kit::test]
    fn a_code_run_shows_its_mark_and_its_band(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            let now = Local::now();
            let mut slots = vec![0u8; crate::system::RAIL_SLOTS];
            slots[29] = 2;
            StatusHeader::new("status", "Agent", "Shop")
                .status(Tone::Agent, "Running code · 7 steps")
                .run(true)
                .action("run-stop", "Stop code run", |_, _, _| {})
                .rail(StepRail::new("agent-rail", &slots, now))
                .rail_run(RunBand { start: now - chrono::Duration::seconds(50), end: None, waits: Vec::new() })
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("status-run-mark").label(), Some("Code run, live"));
            assert_eq!(window.find("agent-rail").label(), Some("2 steps in the last 10 minutes, newest on the right; a code run is live"));
        });
    }

    #[gpui_kit::test]
    fn the_agent_leads_the_title_and_opens_its_details(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            StatusHeader::new("status", "Agent", "Shop")
                .status(Tone::Agent, "Running code · 7 steps")
                .agent(AgentDetails::new("head-agent", "RaviBot").program("Claude Code", "/usr/local/bin/claude").session("as_7f3a91c2"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("head-agent-trigger").label(), Some("About RaviBot"));
            assert!(harness::left_of(window, "head-agent-trigger", "Running code · 7 steps"), "before the title");
        });
        harness::act(cx, window, |window, cx| window.click("head-agent-trigger", cx));
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            assert!(labels.iter().any(|l| l == "as_7f3a91c2"), "its details open: {labels:?}");
        });
    }

    #[gpui_kit::test]
    fn after_the_agent_left_it_offers_to_close_its_terminals(cx: &mut TestAppContext) {
        let closes = Rc::new(Cell::new(0));
        let seen = closes.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            StatusHeader::new("status", "Agent", "Shop")
                .status(Tone::Warning, "Claude Code left")
                .ring()
                .sub("")
                .finished("2 agent terminals finished", "close-finished", "Close finished agent terminals", move |_, _, _| seen.set(seen.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            assert!(labels.starts_with(&["Agent".into(), "Shop".into(), "Claude Code left".into(), "2 agent terminals finished".into()]), "{labels:?}");
            assert!(window.try_find("agent-stop").is_none());
        });
        harness::act(cx, window, |window, cx| window.click("close-finished", cx));
        assert_eq!(closes.get(), 1);
    }
}
