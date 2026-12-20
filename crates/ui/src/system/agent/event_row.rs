//! EventRow: one entry of the agent's log (canvas component EventRow).
//! Every slot is optional and their order is fixed: under the head (icon,
//! who, what, the answer button, the time) come the place, the sentence,
//! what the server said (mono, muted), its own reason (muted, when not its
//! thread's), the quote, the stamp, the facts and the pointer; the exact
//! answer opens under them.
//! - Phase 23: a failed step shows the server's error as the server wrote
//!   it (`server`), in mono like the Activity row's, under Jnana's sentence.
//!
//! - Inside a thread (`rail`) the head names no actor: the thread's head
//!   already says who. Jnana, another agent and presence lines keep theirs.
//! - Outside a thread an agent leads with its mark (`mark`), so Codex never
//!   reads as Claude Code's.
//! - The answer button `{ }` is always in the tab order, labelled "Exact
//!   answer"; it shows on hover, on selection, on keyboard focus, and while
//!   open.
//! - The entry's accessible label is who and what, led by its step number
//!   when it has one ("Step 6: ran “Find late refunds”").
//! - Phase 17: a code run's step sits on the run's own line (`in_run`); an
//!   `edit_file` step shows its LineDiff under the sentence (`diff`); and
//!   what the agent was told opens as plain facts (`told`), never as JSON.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, FocusHandle, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, rems,
};

use serde_json::Value;

use crate::system::{AgentMark, AnswerFacts, Disclosure, FactList, IconButton, LineDiff, LinkButton, OnClick, PointerRow, Stamp, Tone, words};
use crate::AppIcon;

type OnToggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct EventRow {
    id: SharedString,
    icon: AppIcon,
    tone: Tone,
    actor: SharedString,
    actor_tone: Tone,
    text: SharedString,
    time: Option<SharedString>,
    place: Option<LinkButton>,
    sentence: Option<SharedString>,
    server: Vec<SharedString>,
    why: Option<SharedString>,
    quote: Option<SharedString>,
    stamp: Option<Stamp>,
    facts: Option<FactList>,
    pointer: Option<PointerRow>,
    answer: Vec<(SharedString, SharedString)>,
    answer_open: bool,
    on_answer: Option<OnToggle>,
    mark: Option<SharedString>,
    compact: bool,
    quiet: bool,
    rail: bool,
    rail_end: bool,
    selected: bool,
    step: Option<u32>,
    on_click: Option<OnClick>,
    run: Option<(RunPart, bool)>,
    diff: Option<LineDiff>,
    told: Option<(SharedString, Value)>,
}

/// Where a step sits on its code run's line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunPart {
    /// A step; the run's line goes on under it.
    Step,
    /// The run's last step: its line ends here.
    Last,
}

impl EventRow {
    /// `actor` "" inside a thread (its head names the agent).
    pub fn new(id: impl Into<SharedString>, icon: AppIcon, tone: Tone, actor: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon,
            tone,
            actor: actor.into(),
            actor_tone: Tone::Agent,
            text: text.into(),
            time: None,
            place: None,
            sentence: None,
            server: Vec::new(),
            why: None,
            quote: None,
            stamp: None,
            facts: None,
            pointer: None,
            answer: Vec::new(),
            answer_open: false,
            on_answer: None,
            mark: None,
            compact: false,
            quiet: false,
            rail: false,
            rail_end: false,
            selected: false,
            step: None,
            on_click: None,
            run: None,
            diff: None,
            told: None,
        }
    }

    /// A step of a code run, on the run's own line inside the thread (20 px
    /// in): the agent's line while the run lives, muted once it ended.
    /// Implies `rail`.
    pub fn in_run(mut self, part: RunPart, live: bool) -> Self {
        self.rail = true;
        self.run = Some((part, live));
        self
    }

    /// What an `edit_file` step changed, under the sentence.
    pub fn diff(mut self, diff: LineDiff) -> Self {
        self.diff = Some(diff);
        self
    }

    /// What `agent` was told (the answer itself): the answer button opens
    /// it as plain facts (AnswerFacts), never as JSON. Wins over `answer`.
    pub fn told(mut self, agent: &str, answer: &Value) -> Self {
        self.told = Some((SharedString::from(agent.to_string()), answer.clone()));
        self
    }

    /// The agent's step number: not drawn (the thread's head gives the
    /// range), but the entry's accessible label starts with it ("Step 6:
    /// ran “Find late refunds”").
    pub fn step(mut self, step: u32) -> Self {
        self.step = Some(step);
        self
    }

    /// The entry's accessible label: its step, who and what.
    fn spoken(&self) -> SharedString {
        let who = if self.actor.is_empty() { self.mark.clone().unwrap_or_default() } else { self.actor.clone() };
        let what = if who.is_empty() { self.text.to_string() } else { format!("{who} {}", self.text) };
        match self.step {
            Some(n) => format!("Step {n}: {what}").into(),
            None => what.into(),
        }
    }

    /// Who the actor is: Agent (default), Muted for Jnana, Normal for you.
    pub fn actor_tone(mut self, tone: Tone) -> Self {
        self.actor_tone = tone;
        self
    }

    pub fn time(mut self, time: impl Into<SharedString>) -> Self {
        self.time = Some(time.into());
        self
    }

    /// Where it happened ("Terminal 2 · block 6 ›").
    pub fn place(mut self, place: LinkButton) -> Self {
        self.place = Some(place);
        self
    }

    /// What happened, in one or two sentences.
    pub fn sentence(mut self, sentence: impl Into<SharedString>) -> Self {
        self.sentence = Some(sentence.into()).filter(|s: &SharedString| !s.is_empty());
        self
    }

    /// What the server said, one line each, as it said it ("ERROR: column
    /// “refund_at” does not exist", "LINE 1: …"): mono and muted under the
    /// sentence, which stays Jnana's own words. Blank lines are dropped.
    pub fn server(mut self, lines: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.server = lines.into_iter().map(Into::into).filter(|l: &SharedString| !l.trim().is_empty()).collect();
        self
    }

    /// The step's own reason, when it isn't its thread's ("Why: “…”"):
    /// a muted line under the sentence.
    pub fn why(mut self, why: impl Into<SharedString>) -> Self {
        self.why = Some(why.into()).filter(|s: &SharedString| !s.is_empty());
        self
    }

    /// A question the user answered, quoted once.
    pub fn quote(mut self, quote: impl Into<SharedString>) -> Self {
        self.quote = Some(quote.into()).filter(|s: &SharedString| !s.is_empty());
        self
    }

    /// What the user did about it.
    pub fn stamp(mut self, stamp: Stamp) -> Self {
        self.stamp = Some(stamp);
        self
    }

    pub fn facts(mut self, facts: FactList) -> Self {
        self.facts = Some(facts).filter(|f| !f.is_empty());
        self
    }

    /// Where the user is waited for. A waiting entry has no answer button.
    pub fn pointer(mut self, pointer: PointerRow) -> Self {
        self.pointer = Some(pointer);
        self
    }

    /// The exact answer the agent got, one (key, value) per field.
    pub fn answer(mut self, lines: impl IntoIterator<Item = (impl Into<SharedString>, impl Into<SharedString>)>) -> Self {
        self.answer = lines.into_iter().map(|(k, v)| (k.into(), v.into())).collect();
        self
    }

    /// Whether the exact answer is open under the entry.
    pub fn answer_open(mut self, open: bool) -> Self {
        self.answer_open = open;
        self
    }

    /// The answer button asks to open or close the answer.
    pub fn on_answer(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_answer = Some(Rc::new(handler));
        self
    }

    /// An agent outside a thread leads with its mark.
    pub fn mark(mut self, agent: impl Into<SharedString>) -> Self {
        self.mark = Some(agent.into());
        self
    }

    /// One quiet line, no body (reads, presence, catalog steps).
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// Its words in the muted colour.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// On its agent's thread line.
    pub fn rail(mut self) -> Self {
        self.rail = true;
        self
    }

    /// The last entry of a thread: the line ends here, with space after it.
    pub fn rail_end(mut self) -> Self {
        self.rail = true;
        self.rail_end = true;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Selects it (its tab to the front, its block shown).
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// The answer button's id ("{id}-answer").
    pub fn answer_id(id: &str) -> SharedString {
        format!("{id}-answer").into()
    }

    /// Whether it has an answer button: an answer, and nothing still
    /// waiting on the user.
    fn has_answer(&self) -> bool {
        (!self.answer.is_empty() || self.told.is_some()) && self.pointer.is_none()
    }
}

/// The body's indent: under the text, past the icon (22 px).
const BODY_INDENT: f32 = 1.4667;
/// The thread line's distance from the list's edge (13 px).
const RAIL_INSET: f32 = 0.8667;

impl RenderOnce for EventRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let spoken = self.spoken();
        let has_answer = self.has_answer();
        let answer_id = EventRow::answer_id(&self.id);
        let answer_focus: FocusHandle = window.use_keyed_state(SharedString::from(format!("{}-focus", self.id)), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let open = self.answer_open && has_answer;
        let show_answer = self.selected || open || answer_focus.is_focused(window);
        let group: SharedString = format!("{}-group", self.id).into();
        let (tint, faint) = (Tone::Agent.tint(cx), Tone::Agent.faint(cx));
        let rail = self.rail;
        let radius = theme.radius;

        let icon = div()
            .flex_none()
            .w(rems(0.9333))
            .h(rems(1.3333))
            .flex()
            .items_center()
            .justify_center()
            // On the thread's line, or on the run's line inside it.
            .when(rail, |d| d.ml(rems(if self.run.is_some() { -RAIL_INSET } else { -0.5333 })).bg(theme.sidebar).rounded_sm())
            .child(Icon::new(self.icon).small().text_color(self.tone.fg(cx)));
        let text_color = if self.quiet { theme.muted_foreground } else { theme.foreground };
        // Who and what are one line of text that wraps as a sentence
        // ("Jnana committed “Mark paid”", "Codex was refused"): the actor
        // is its first words, in its own weight and colour. Two labels
        // side by side wrapped as blocks, the text under the name.
        let line: AnyElement = if self.actor.is_empty() {
            words(self.text.clone()).min_w_0().text_color(text_color).into_any_element()
        } else {
            let full: SharedString = format!("{} {}", self.actor, self.text).into();
            let who = HighlightStyle { color: Some(self.actor_tone.fg(cx)), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
            div()
                .id(SharedString::from(format!("{}-what", self.id)))
                .role(Role::Label)
                .aria_value(full.clone())
                .test_support()
                .flex_1()
                .min_w_0()
                .line_height(rems(1.25))
                .text_color(text_color)
                .child(StyledText::new(full).with_highlights([(0..self.actor.len(), who)]))
                .into_any_element()
        };
        let what = h_flex()
            .flex_1()
            .min_w_0()
            .items_start()
            .gap_x_1()
            .children(self.mark.clone().map(|m| div().flex_none().pt_0p5().child(AgentMark::new(format!("{}-mark", self.id), m))))
            .child(line)
            .map(|d| if self.compact { d.text_xs() } else { d.text_sm() });
        let on_answer = self.on_answer.clone();
        let (answer_icon, answer_label): (AppIcon, SharedString) = match &self.told {
            Some((agent, _)) => (AppIcon::Told, AnswerFacts::caption_for(agent).into()),
            None => (AppIcon::Answer, "Exact answer".into()),
        };
        let answer_button = has_answer.then(|| {
            div().flex_none().when(!show_answer, |d| d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.))).child(
                IconButton::new(answer_id.clone(), answer_icon, answer_label.clone())
                    .tone(Tone::Muted)
                    .pressed(open)
                    .expanded(open)
                    .track_focus(&answer_focus)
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
            .child(icon)
            .child(what)
            .children(answer_button)
            .children(self.time.clone().map(|t| words(t).flex_none().text_xs().text_color(theme.muted_foreground)));

        let id = self.id.clone();
        let server = (!self.server.is_empty()).then(|| {
            v_flex()
                .id(SharedString::from(format!("{id}-server")))
                .w_full()
                .min_w_0()
                .gap_0p5()
                .text_xs()
                .font_family(theme.mono_font_family.clone())
                .text_color(theme.muted_foreground)
                .children(self.server.iter().enumerate().map(|(i, line)| words(line.clone()).id(SharedString::from(format!("{id}-server-{i}"))).whitespace_normal()))
        });
        let body = (!self.compact).then(|| {
            v_flex()
                .w_full()
                .min_w_0()
                .gap_0p5()
                .pl(rems(BODY_INDENT))
                // At its own width, at the text's start (a column child
                // stretches, and a button centres what it holds).
                .children(self.place.map(|p| h_flex().w_full().min_w_0().justify_start().child(p)))
                .children(self.sentence.map(|s| words(s).text_xs().text_color(theme.foreground)))
                .children(server)
                .children(self.why.map(|w| words(w).text_xs().text_color(theme.muted_foreground)))
                .children(self.quote.map(|q| words(q).pl_2().border_l_2().border_color(theme.border).text_xs().text_color(theme.foreground)))
                .children(self.diff)
                .children(self.stamp)
                .children(self.facts)
                .children(self.pointer)
        });
        let answer = open.then(|| {
            let disclosure = match &self.told {
                Some((agent, value)) => Disclosure::new(answer_id.clone(), answer_label.clone()).told(agent, value),
                None => Disclosure::new(answer_id.clone(), "Exact answer the agent got").lines(self.answer.clone()),
            };
            div().w_full().pl(rems(BODY_INDENT)).mt_0p5().child(disclosure.open(true).external_trigger())
        });

        let selected = self.selected;
        let on_click = self.on_click;
        let compact = self.compact;
        // The run's own line, 13 px into the row; the last step's stops at
        // its icon (the row's top padding and half a line).
        let run_line = self.run.map(|(part, live)| {
            let color = if live { Tone::Agent.line(cx) } else { Tone::Muted.line(cx) };
            div().absolute().top_0().left(rems(RAIL_INSET)).w(rems(0.1333)).bg(color).map(|d| match part {
                RunPart::Step => d.bottom_0(),
                RunPart::Last => d.h(rems(if compact { 0.9333 } else { 1.0667 })),
            })
        });
        let run_last = matches!(self.run, Some((RunPart::Last, _)));
        v_flex()
            .id(self.id.clone())
            .aria_label(spoken)
            .aria_selected(selected)
            .test_support()
            .group(group)
            // On a thread's line it is inset: full width plus the inset ran
            // past the panel's edge, clipping the time and links (QA D2).
            // It stretches to what is left instead.
            .when(!rail, |d| d.w_full())
            .min_w_0()
            .gap_0p5()
            .map(|d| if self.compact { d.py_1() } else { d.py_1p5() })
            .map(|d| if rail { d.ml(rems(RAIL_INSET)).pr_2().border_l_2().border_color(tint) } else { d.px_2() })
            .map(|d| if rail { d.rounded_tr(radius).rounded_br(radius) } else { d.rounded(radius) })
            .when(self.rail_end, |d| d.mb_3())
            .when(run_line.is_some(), |d| d.relative().pl(rems(1.3333)))
            .when(run_last && !self.rail_end, |d| d.mb_1p5())
            .map(|d| if selected { d.bg(tint) } else { d.hover(move |s| s.bg(faint)) })
            .when_some(on_click, |d, f| d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx)))
            .children(run_line)
            .child(head)
            .children(body)
            .children(answer)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    fn error_entry(open: bool) -> EventRow {
        EventRow::new("step-6", AppIcon::Error, Tone::Danger, "", "ran “Find late refunds”")
            .time("16:53:15")
            .place(LinkButton::new("step-6-where", AppIcon::Terminal, "Terminal 2").detail("· block 6"))
            .sentence("The server refused it: column “refund_at” does not exist. Nothing changed.")
            .why("Why: “find the late ones”")
            .facts(FactList::new("step-6-facts").fact_tone("Result", "Error 42703", Tone::Danger))
            .answer([("\"status\":", "\"error\","), ("\"sqlstate\":", "\"42703\"")])
            .answer_open(open)
            .step(6)
            .rail()
    }

    #[gpui_kit::test]
    fn an_entry_reads_in_the_fixed_order_and_its_answer_opens_in_place(cx: &mut TestAppContext) {
        let open = Rc::new(Cell::new(false));
        let selected = Rc::new(Cell::new(0));
        let (state, picks) = (open.clone(), selected.clone());
        let window = harness::mount(cx, move |_, _| {
            let (set, picks) = (state.clone(), picks.clone());
            error_entry(state.get()).on_answer(move |to, _, _| set.set(to)).on_click(move |_, _, _| picks.set(picks.get() + 1)).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            let at = |s: &str| labels.iter().position(|l| l == s).unwrap_or_else(|| panic!("{s} in {labels:?}"));
            assert!(at("ran “Find late refunds”") < at("Terminal 2"), "head before place");
            assert!(at("Terminal 2") < at("The server refused it: column “refund_at” does not exist. Nothing changed."), "place before sentence");
            assert!(at("The server refused it: column “refund_at” does not exist. Nothing changed.") < at("Why: “find the late ones”"), "sentence before its reason");
            assert!(at("Why: “find the late ones”") < at("Error 42703"), "its reason before the facts");
            assert_eq!(window.find("step-6").label(), Some("Step 6: ran “Find late refunds”"), "its number in its label");
            let button = window.find("step-6-answer");
            assert_eq!((button.label(), button.expanded()), (Some("Exact answer"), Some(false)));
            assert!(window.try_find("step-6-answer-lines").is_none(), "closed by default");
        });
        harness::act(cx, window, |window, cx| window.click("step-6-answer", cx));
        assert!(open.get(), "the button asks to open");
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("step-6-answer").expanded(), Some(true));
            assert_eq!(window.find("step-6-answer-lines").label(), Some("Exact answer the agent got"));
        });
        harness::act(cx, window, |window, cx| window.click("step-6", cx));
        assert!(selected.get() >= 1, "a click on the entry selects it");
    }

    /// Phase 17: a run's step with its diff opens what the agent was told
    /// as plain facts.
    #[gpui_kit::test]
    fn a_run_step_shows_its_diff_and_opens_plain_facts(cx: &mut TestAppContext) {
        use crate::system::DiffLine;
        let window = harness::mount(cx, |_, _| {
            EventRow::new("step-9", AppIcon::Write, Tone::Agent, "", "edited “report.sql”")
                .sentence("Changed 1 line.")
                .diff(LineDiff::new("step-9-diff", vec![DiffLine::removed("sum(total)"), DiffLine::added(5, "sum(total) filter (where paid)")]))
                .told("RaviBot", &serde_json::json!({"status": "done", "path": "report.sql"}))
                .answer_open(true)
                .in_run(RunPart::Last, true)
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("step-9-diff").label(), Some("Changed 1 line, replacing 1"));
            assert_eq!(window.find("step-9-answer").label(), Some("What RaviBot was told"));
            assert_eq!(window.find("step-9-answer-lines").label(), Some("What RaviBot was told"));
            let labels = harness::labels(window);
            assert!(labels.iter().any(|l| l == "Done"), "{labels:?}");
            assert!(!labels.iter().any(|l| l.contains("\"status\"")), "no JSON drawn: {labels:?}");
        });
    }

    /// Phase 23: a failed step says what happened in Jnana's words, then
    /// the server's error as the server wrote it, one line each, before the
    /// step's reason; blank lines are dropped, and a step without it has none.
    #[gpui_kit::test]
    fn a_failed_step_shows_the_server_s_words_under_the_sentence(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .child(
                    EventRow::new("step-4", AppIcon::Error, Tone::Danger, "", "ran statement 2 of “late.sql”")
                        .sentence("The server refused it. Nothing changed.")
                        .server(["ERROR:  column \"refund_at\" does not exist", "", "LINE 1: select refund_at from orders"])
                        .why("Why: “find the late ones”")
                        .rail(),
                )
                .child(EventRow::new("step-5", AppIcon::Run, Tone::Agent, "", "ran statement 3").sentence("3 rows.").rail())
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            // Words are a Label node, named by its value (the kit's Label).
            assert_eq!(window.find("step-4-server-0").value(), Some("ERROR:  column \"refund_at\" does not exist"));
            assert_eq!(window.find("step-4-server-1").value(), Some("LINE 1: select refund_at from orders"), "the blank line dropped");
            assert!(window.try_find("step-4-server-2").is_none());
            let labels = harness::labels(window);
            let at = |s: &str| labels.iter().position(|l| l == s).unwrap_or_else(|| panic!("{s} in {labels:?}"));
            assert!(at("The server refused it. Nothing changed.") < at("ERROR:  column \"refund_at\" does not exist"), "Jnana's sentence first");
            assert!(at("LINE 1: select refund_at from orders") < at("Why: “find the late ones”"), "the server's words before the reason");
            assert!(window.try_find("step-5-server").is_none(), "nothing for a step the server had no words for");
        });
    }

    #[gpui_kit::test]
    fn a_waiting_entry_points_and_has_no_answer_button(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            EventRow::new("step-7", AppIcon::Ask, Tone::Warning, "", "asks you a question")
                .time("16:55:02")
                .pointer(PointerRow::new("step-7-wait", "Waiting for you in Terminal 2"))
                .answer([("\"status\":", "\"waiting\"")])
                .rail_end()
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("step-7-answer").is_none(), "nothing to open while it waits");
            assert_eq!(window.find("step-7-wait").label(), Some("Waiting for you in Terminal 2"));
        });
    }

    #[gpui_kit::test]
    fn outside_a_thread_an_agent_leads_with_its_mark_and_name(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            EventRow::new("busy", AppIcon::Refused, Tone::Warning, "Codex", "was refused").mark("Codex").time("16:42:10").selected(true).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("busy-mark").label(), Some("Codex"));
            let labels = harness::labels(window);
            assert!(labels.iter().any(|l| l == "Codex was refused"), "who and what are one line: {labels:?}");
            assert!(!labels.iter().any(|l| l == "Codex" || l == "was refused"), "never a name on a line of its own: {labels:?}");
            assert!(harness::left_of(window, "busy-mark", "Codex was refused"), "the mark leads");
            assert_eq!(window.find("busy").selected(), Some(true));
            assert_eq!(window.find("busy").label(), Some("Codex was refused"), "no step: who and what");
        });
    }
}
