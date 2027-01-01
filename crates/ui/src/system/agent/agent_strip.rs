//! AgentStrip: the strip above a tab's editor while an agent works in it
//! (phase 23, lifted from the query tab's strip, canvas Agent status): the
//! agent's mark (it opens AgentDetails), its registered name, what it is
//! doing in a sentence that wraps, its state chip ("Working · step 21"),
//! what it is always allowed, a Step button, Stop while a call of its can
//! be stopped, and the caller's ⋯; a code run's row under it. After a release the strip gives way to "Yours ·
//! Claude Code released this file at 15:20. Its edits stay; …" on the
//! chrome, with nothing to click.
//!
//! Ids derive from the caller's `id` ("query-agent"): `{id}-strip`,
//! `{id}-details`, `{id}-strip-text`, `{id}-allowed`, `{id}-step`,
//! `{id}-stop`, `{id}-released`.

use std::rc::Rc;

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, px, rems,
};

use crate::system::{AgentTrigger, OnClick, Tone, bar_high, words};
use crate::AgentChip;

/// The strip after a release, in words.
pub fn released_text(agent: &str, at: &str) -> String {
    format!("{agent} released this file at {at}. Its edits stay; undo them with {}.", crate::system_keys("⌘Z", "Ctrl+Z"))
}

#[derive(IntoElement)]
pub struct AgentStrip {
    id: SharedString,
    agent: SharedString,
    text: SharedString,
    chip: Option<AgentChip>,
    allowed: Option<(SharedString, OnClick)>,
    step: Option<(SharedString, OnClick)>,
    stop: Option<OnClick>,
    more: Option<AnyElement>,
    run: Option<AnyElement>,
    released: Option<SharedString>,
}

impl AgentStrip {
    /// `agent` (its registered name) works here, doing `text`.
    pub fn new(id: impl Into<SharedString>, agent: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self { id: id.into(), agent: agent.into(), text: text.into(), chip: None, allowed: None, step: None, stop: None, more: None, run: None, released: None }
    }

    /// "Stop", while a call of the agent's here waits or runs: the user can
    /// always stop an agent.
    pub fn stop(mut self, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.stop = Some(Rc::new(on_click));
        self
    }

    /// After the user released the connection from `agent` at `at`: the
    /// strip says the file is the user's again.
    pub fn released(id: impl Into<SharedString>, agent: &str, at: &str) -> Self {
        let mut strip = Self::new(id, agent.to_string(), String::new());
        strip.released = Some(released_text(agent, at).into());
        strip
    }

    /// Its state ("Working · step 21", "Waiting for you", "Left · frees at
    /// 15:17").
    pub fn chip(mut self, chip: Option<AgentChip>) -> Self {
        self.chip = chip;
        self
    }

    /// What it is always allowed ("Claude Code: writes"); the chip opens
    /// its switches.
    pub fn allowed(mut self, words: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.allowed = Some((words.into(), Rc::new(on_click)));
        self
    }

    /// "Step 7": opens the step on the Agent page.
    pub fn step(mut self, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.step = Some((label.into(), Rc::new(on_click)));
        self
    }

    /// The caller's ⋯ (its menu is the caller's: Show on the Agent page,
    /// Release connection…).
    pub fn more(mut self, more: impl IntoElement) -> Self {
        self.more = Some(more.into_any_element());
        self
    }

    /// The second row while a code run lives (its RunMark, time, Stop).
    pub fn run(mut self, run: Option<AnyElement>) -> Self {
        self.run = run;
        self
    }
}

impl RenderOnce for AgentStrip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = self.id.clone();
        let part = move |p: &str| SharedString::from(format!("{id}-{p}"));
        if let Some(text) = self.released {
            return h_flex()
                .id(part("released"))
                .test_support()
                .flex_none()
                .w_full()
                .h(crate::BAR_HEIGHT)
                .px_3()
                .gap_2()
                .items_center()
                .text_size(rems(0.8667))
                .text_color(theme.foreground)
                .bg(theme.tab_bar)
                .border_b_1()
                .border_color(theme.border)
                .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(words("Yours").id(part("yours"))))
                .child(div().flex_1().min_w_0().truncate().child(words(text).id(part("released-text"))))
                .into_any_element();
        }
        let agent = Tone::Agent;
        let allowed = self.allowed.map(|(text, on_click)| {
            div()
                .id(part("allowed"))
                .test_support()
                .flex_none()
                .h(rems(1.4667))
                .px_2()
                .flex()
                .items_center()
                .rounded(theme.radius)
                .border_1()
                .text_size(rems(0.8))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .border_color(agent.line(cx))
                .bg(agent.tint(cx))
                .text_color(agent.fg(cx))
                .hover(|s| s.opacity(0.85))
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Change what this agent is always allowed").build(window, cx))
                .child(text)
                .on_click(move |e, w, cx| on_click(e, w, cx))
        });
        let step = self.step.map(|(label, on_click)| Button::new(part("step")).outline().xsmall().label(label).on_click(move |e, w, cx| on_click(e, w, cx)));
        let stop = self.stop.map(|on_click| {
            Button::new(part("stop"))
                .outline()
                .xsmall()
                .label("Stop")
                .tooltip("Stop the agent's change. A statement already running is cancelled, which rolls the transaction back and keeps every value.")
                .on_click(move |e, w, cx| on_click(e, w, cx))
        });
        // The hairline is the strip's: the first line makes up a bar with it.
        let first = bar_high(h_flex())
            .w_full()
            .min_h(crate::BAR_HEIGHT - px(1.))
            .gap_2()
            .items_center()
            // The agent's mark opens its AgentDetails, as in Activity.
            .child(crate::agent_details(part("details"), &self.agent, cx).trigger(AgentTrigger::Mark))
            .child(div().flex_none().text_color(agent.fg(cx)).font_weight(FontWeight::SEMIBOLD).child(words(self.agent.clone()).id(part("name"))))
            // The whole sentence: it wraps rather than cutting off what the
            // user should know ("Its edits are undone with ⌘Z").
            .child(div().id(part("strip-text")).test_support().flex_1().min_w_0().whitespace_normal().child(words(self.text).id(part("text"))))
            .children(self.chip.as_ref().map(|c| crate::agent_status::agent_chip(c, cx)))
            .children(allowed)
            .children(step)
            .children(stop)
            .children(self.more);
        v_flex()
            .id(part("strip"))
            .test_support()
            .flex_none()
            .w_full()
            .px_3()
            .text_size(rems(0.8))
            .text_color(theme.foreground)
            .bg(agent.faint(cx))
            .border_b_1()
            .border_color(theme.border)
            .child(first)
            .children(self.run)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn one_line_of_it_is_a_bar_high(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 120., |_, _| AgentStrip::new("query-agent", "Qa32Bot", "is working in this tab.").into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(window.find("query-agent-strip").bounds().size.height, crate::BAR_HEIGHT));
    }

    #[gpui_kit::test]
    fn it_names_the_agent_and_its_step(cx: &mut TestAppContext) {
        let steps = Rc::new(Cell::new(0));
        let s = steps.clone();
        let window = harness::mount(cx, move |_, _| {
            let s = s.clone();
            AgentStrip::new("query-agent", "Qa32Bot", "is working in this tab with you. Its edits are undone with ⌘Z.")
                .step("Step 7", move |_, _, _| s.set(s.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            assert!(labels.contains(&"Qa32Bot".to_string()) && labels.iter().any(|l| l.starts_with("is working")), "{labels:?}");
            assert!(window.try_find("query-agent-strip").is_some());
        });
        harness::act(cx, window, |window, cx| window.click("query-agent-step", cx));
        assert_eq!(steps.get(), 1);
    }

    #[gpui_kit::test]
    fn stop_is_offered_only_when_given(cx: &mut TestAppContext) {
        let stops = Rc::new(Cell::new(0));
        let s = stops.clone();
        let window = harness::mount(cx, move |_, _| {
            let s = s.clone();
            AgentStrip::new("query-agent", "Qa32Bot", "is editing a table.").stop(move |_, _, _| s.set(s.get() + 1)).into_any_element()
        });
        harness::act(cx, window, |window, cx| window.click("query-agent-stop", cx));
        assert_eq!(stops.get(), 1);
        let window = harness::mount(cx, |_, _| AgentStrip::new("query-agent", "Qa32Bot", "is here.").into_any_element());
        harness::look(cx, window, |window, _| assert!(window.try_find("query-agent-stop").is_none()));
    }

    #[gpui_kit::test]
    fn released_it_is_yours_with_nothing_to_click(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| AgentStrip::released("query-agent", "Claude Code", "15:20").into_any_element());
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("query-agent-released").is_some() && window.try_find("query-agent-strip").is_none());
            let undo = crate::system_keys("⌘Z", "Ctrl+Z");
            assert_eq!(harness::labels(window), ["Yours".to_string(), format!("Claude Code released this file at 15:20. Its edits stay; undo them with {undo}.")]);
        });
    }
}
