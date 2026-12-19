//! RunHead: the head of a code run inside an agent's thread (canvas
//! component RunHead, phase 17). It sits on the thread line like an entry:
//! its RunMark on the line, the run's reason, then what it covers (meta),
//! its outcome in its tone and, while it waits for the user, where. Its
//! steps (EventRow `in_run`) hang from it on the run's own line.
//!
//! Live, its background is its tone's faint; selected, the agent's tint.
//! What the agent was told opens under it as AnswerFacts from its answer
//! button. Like every entry of the log it holds no button that acts: Stop
//! code run is the StatusHeader's action and the strip's.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, ClickEvent, FocusHandle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems,
};
use serde_json::Value;

use crate::system::{AnswerFacts, IconButton, OnClick, PointerRow, RunMark, Tone, words};
use crate::AppIcon;

type OnToggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct RunHead {
    id: SharedString,
    reason: SharedString,
    tone: Tone,
    ended: bool,
    meta: Option<SharedString>,
    outcome: Option<SharedString>,
    pointer: Option<PointerRow>,
    time: Option<SharedString>,
    told: Option<(SharedString, Value)>,
    answer_open: bool,
    on_answer: Option<OnToggle>,
    selected: bool,
    on_click: Option<OnClick>,
}

/// The thread line's distance from the list's edge (13 px), as EventRow's.
const RAIL_INSET: f32 = 0.8667;
/// The mark's box (14 × 20 px), centred on the thread line.
const MARK_W: f32 = 0.9333;
const MARK_H: f32 = 1.3333;
const ON_LINE: f32 = 0.5333;
/// The body's indent, past the mark (14 px).
const BODY_INDENT: f32 = 0.9333;

impl RunHead {
    /// `reason` is the run's reason, as the agent gave it. `tone` is the
    /// run's state, as RunMark's.
    pub fn new(id: impl Into<SharedString>, reason: impl Into<SharedString>, tone: Tone) -> Self {
        Self {
            id: id.into(),
            reason: reason.into(),
            tone,
            ended: false,
            meta: None,
            outcome: None,
            pointer: None,
            time: None,
            told: None,
            answer_open: false,
            on_answer: None,
            selected: false,
            on_click: None,
        }
    }

    pub fn ended(mut self, ended: bool) -> Self {
        self.ended = ended;
        self
    }

    /// What it covers ("code run c4 · steps 258–263 · 56 s").
    pub fn meta(mut self, meta: impl Into<SharedString>) -> Self {
        self.meta = Some(meta.into()).filter(|m: &SharedString| !m.is_empty());
        self
    }

    /// How it stands or ended ("Running code · step 6", "Stopped by you ·
    /// 7 done, the rest not run"), in its tone.
    pub fn outcome(mut self, outcome: impl Into<SharedString>) -> Self {
        self.outcome = Some(outcome.into()).filter(|o: &SharedString| !o.is_empty());
        self
    }

    /// Where it waits for the user.
    pub fn pointer(mut self, pointer: PointerRow) -> Self {
        self.pointer = Some(pointer);
        self
    }

    pub fn time(mut self, time: impl Into<SharedString>) -> Self {
        self.time = Some(time.into());
        self
    }

    /// What `agent` was told about the run (its answer), shown as plain
    /// facts when open.
    pub fn told(mut self, agent: &str, answer: &Value) -> Self {
        self.told = Some((SharedString::from(agent.to_string()), answer.clone()));
        self
    }

    pub fn answer_open(mut self, open: bool) -> Self {
        self.answer_open = open;
        self
    }

    /// The answer button asks to open or close what the agent was told.
    pub fn on_answer(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_answer = Some(Rc::new(handler));
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Selects it (its steps, its terminal).
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// The answer button's id ("{id}-answer"); what it opens is
    /// "{id}-answer-facts".
    pub fn answer_id(id: &str) -> SharedString {
        format!("{id}-answer").into()
    }
}

impl RenderOnce for RunHead {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = |part: &str| SharedString::from(format!("{}-{part}", self.id));
        let answer_id = RunHead::answer_id(&self.id);
        let focus: FocusHandle = window.use_keyed_state(id("focus"), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let has_answer = self.told.is_some() && self.pointer.is_none();
        let open = self.answer_open && has_answer;
        let show_answer = self.selected || open || focus.is_focused(window);
        let group = id("group");
        let (selected, live) = (self.selected, !self.ended);
        let (agent_tint, agent_faint, tone_faint) = (Tone::Agent.tint(cx), Tone::Agent.faint(cx), self.tone.faint(cx));
        let radius = theme.radius;

        // On the thread line, over the line: chrome under the row's own tint.
        let mark_tint = if selected { Some(agent_tint) } else if live { Some(tone_faint) } else { None };
        let mark = div()
            .flex_none()
            .w(rems(MARK_W))
            .h(rems(MARK_H))
            .ml(rems(-ON_LINE))
            .bg(theme.sidebar)
            .child(
                h_flex()
                    .size_full()
                    .justify_center()
                    .when_some(mark_tint, |d, tint| d.bg(tint))
                    .child(RunMark::new(id("mark"), self.tone).ended(self.ended)),
            );
        let on_answer = self.on_answer.clone();
        let agent = self.told.as_ref().map(|(a, _)| a.to_string()).unwrap_or_default();
        let caption = AnswerFacts::caption_for(&agent);
        let answer_button = has_answer.then(|| {
            div().flex_none().when(!show_answer, |d| d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.))).child(
                IconButton::new(answer_id.clone(), AppIcon::Told, caption.clone())
                    .tone(Tone::Muted)
                    .pressed(open)
                    .expanded(open)
                    .track_focus(&focus)
                    .on_click(move |_, window, cx| {
                        if let Some(toggle) = &on_answer {
                            toggle(!open, window, cx);
                        }
                    }),
            )
        });
        let head = h_flex()
            .w_full()
            .items_start()
            .gap_2()
            .child(mark)
            .child(words(self.reason.clone()).id(id("reason")).flex_1().min_w_0().text_sm().font_weight(FontWeight::SEMIBOLD))
            .children(answer_button)
            .children(self.time.map(|t| words(t).id(id("time")).flex_none().text_xs().text_color(theme.muted_foreground)));
        let body = v_flex()
            .w_full()
            .min_w_0()
            .gap_0p5()
            .pl(rems(BODY_INDENT))
            .children(self.meta.map(|m| words(m).id(id("meta")).text_xs().text_color(theme.muted_foreground)))
            .children(self.outcome.map(|o| words(o).id(id("outcome")).min_w_0().text_xs().font_weight(FontWeight::MEDIUM).text_color(self.tone.fg(cx))))
            .children(self.pointer);
        let answer = open.then(|| self.told.as_ref().map(|(agent, value)| div().w_full().pl(rems(BODY_INDENT)).mt_0p5().child(AnswerFacts::new(format!("{answer_id}-facts"), agent, value)))).flatten();
        let on_click = self.on_click;
        v_flex()
            .id(self.id.clone())
            .role(Role::Group)
            .aria_label(SharedString::from(format!("Code run: {}", self.reason)))
            .aria_selected(selected)
            .test_support()
            .group(group)
            .ml(rems(RAIL_INSET))
            .min_w_0()
            .gap_0p5()
            .pt_1p5()
            .pb_1()
            .pr_2()
            .border_l_2()
            .border_color(agent_tint)
            .rounded_tr(radius)
            .rounded_br(radius)
            .map(|d| {
                if selected {
                    d.bg(agent_tint)
                } else if live {
                    d.bg(tone_faint)
                } else {
                    d.hover(move |s| s.bg(agent_faint))
                }
            })
            .when_some(on_click, |d, f| d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx)))
            .child(head)
            .child(body)
            .children(answer)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;
    use serde_json::json;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn a_run_reads_reason_meta_outcome_and_opens_what_the_agent_was_told(cx: &mut TestAppContext) {
        let open = Rc::new(Cell::new(false));
        let picks = Rc::new(Cell::new(0));
        let (state, seen) = (open.clone(), picks.clone());
        let window = harness::mount(cx, move |_, _| {
            let (set, seen) = (state.clone(), seen.clone());
            RunHead::new("run-c4", "Expire stale pending orders that were never paid", Tone::Muted)
                .ended(true)
                .meta("code run c4 · steps 258–263 · 56 s")
                .outcome("Stopped by you · 7 done, the rest not run")
                .time("15:11:25")
                .told("RaviBot", &json!({"status": "stopped", "run": "c4", "by": "user"}))
                .answer_open(state.get())
                .on_answer(move |to, _, _| set.set(to))
                .on_click(move |_, _, _| seen.set(seen.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(
                harness::labels(window),
                ["Expire stale pending orders that were never paid", "15:11:25", "code run c4 · steps 258–263 · 56 s", "Stopped by you · 7 done, the rest not run"]
            );
            assert_eq!(window.find("run-c4").label(), Some("Code run: Expire stale pending orders that were never paid"));
            assert_eq!(window.find("run-c4-mark").label(), Some("Code run, ended"));
            let button = window.find("run-c4-answer");
            assert_eq!((button.label(), button.expanded()), (Some("What RaviBot was told"), Some(false)));
        });
        harness::act(cx, window, |window, cx| window.click("run-c4-answer", cx));
        assert!(open.get(), "the button asks to open");
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("run-c4-answer-facts").label(), Some("What RaviBot was told"));
            assert!(harness::labels(window).contains(&"Stopped".to_string()), "plain facts, not JSON");
        });
        harness::act(cx, window, |window, cx| window.click("run-c4-reason", cx));
        assert!(picks.get() >= 1, "a click selects it");
    }

    #[gpui_kit::test]
    fn a_waiting_run_points_and_has_no_answer_button(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            RunHead::new("run-c5", "Mark late refunds", Tone::Warning)
                .outcome("Waiting for your OK · step 3")
                .pointer(PointerRow::new("run-c5-wait", "Waiting for your OK in Terminal 1"))
                .told("RaviBot", &json!({"status": "paused"}))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("run-c5-answer").is_none());
            assert_eq!(window.find("run-c5-mark").label(), Some("Code run, live"));
            assert_eq!(window.find("run-c5-wait").label(), Some("Waiting for your OK in Terminal 1"));
        });
    }
}
