//! Disclosure: text kept exactly as it was, shown on demand (canvas
//! component Disclosure; the agent's "Exact answer"). Wraps the kit's
//! Collapsible, with a quiet toggle (Collapsed / Expanded chevron) unless
//! the toggle lives elsewhere (EventRow's `{ }` button).
//!
//! The box shows one `key value` line per field, the value wrapping
//! within itself, in monospace.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::collapsible::Collapsible;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, StatefulInteractiveElement as _, SharedString, Styled as _, Window, prelude::FluentBuilder as _,
};

use serde_json::Value;

use crate::system::{AnswerFacts, words};
use crate::AppIcon;
use gpui_kit::base::TestSupportExt as _;

type OnToggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Disclosure {
    id: SharedString,
    label: SharedString,
    open: bool,
    lines: Vec<(SharedString, SharedString)>,
    own_trigger: bool,
    on_toggle: Option<OnToggle>,
    told: Option<(SharedString, Value)>,
}

impl Disclosure {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), open: false, lines: Vec::new(), own_trigger: true, on_toggle: None, told: None }
    }

    /// Phase 17: the content is what `agent` was told, as plain facts
    /// (AnswerFacts, with Copy exact answer), never the JSON lines. Wins
    /// over `lines`. The label should read "What RaviBot was told".
    pub fn told(mut self, agent: &str, answer: &Value) -> Self {
        self.told = Some((SharedString::from(agent.to_string()), answer.clone()));
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// The fields: (key, value) as they were sent.
    pub fn lines(mut self, lines: impl IntoIterator<Item = (impl Into<SharedString>, impl Into<SharedString>)>) -> Self {
        self.lines = lines.into_iter().map(|(k, v)| (k.into(), v.into())).collect();
        self
    }

    /// The toggle lives elsewhere (EventRow's answer button): only the box.
    pub fn external_trigger(mut self) -> Self {
        self.own_trigger = false;
        self
    }

    /// The toggle was clicked: the open state it asks for.
    pub fn on_toggle(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    /// The id of the box, for tests and for the caller's scrolling.
    pub fn box_id(id: &str) -> SharedString {
        format!("{id}-lines").into()
    }
}

impl RenderOnce for Disclosure {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let open = self.open;
        let toggle = self.own_trigger.then(|| {
            let chevron = if open { AppIcon::Expanded } else { AppIcon::Collapsed };
            Button::new(self.id.clone())
                .link()
                .xsmall()
                .icon(Icon::new(chevron).text_color(theme.muted_foreground))
                .accessibility_label(self.label.clone())
                .aria_expanded(open)
                .child(words(self.label.clone()).text_xs().text_color(theme.muted_foreground))
                .when_some(self.on_toggle.clone(), |b, f| b.on_click(move |_, w, cx| f(!open, w, cx)))
        });
        if let Some((agent, answer)) = &self.told {
            let facts = AnswerFacts::new(Disclosure::box_id(&self.id), agent, answer).caption(self.label.clone());
            return v_flex().w_full().gap_0p5().children(toggle).child(Collapsible::new().open(open).content(facts));
        }
        let lines = v_flex()
            .id(Disclosure::box_id(&self.id))
            .aria_label(self.label.clone())
            .test_support()
            .w_full()
            .px_2()
            .py_1p5()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .font_family(theme.mono_font_family.clone())
            .text_xs()
            .children(self.lines.into_iter().enumerate().map(|(i, (key, value))| {
                h_flex()
                    .w_full()
                    .items_start()
                    .gap_2()
                    .child(words(key).id(("key", i)).flex_none().whitespace_nowrap().text_color(theme.muted_foreground))
                    .child(words(value).id(("value", i)).flex_1().min_w_0().text_color(theme.foreground))
            }));
        v_flex().w_full().gap_0p5().children(toggle).child(Collapsible::new().open(open).content(lines))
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
    fn the_toggle_asks_to_open_and_the_box_shows_each_field(cx: &mut TestAppContext) {
        let open = Rc::new(Cell::new(false));
        let state = open.clone();
        let window = harness::mount(cx, move |_, _| {
            let set = state.clone();
            Disclosure::new("answer-6", "Exact answer")
                .open(state.get())
                .lines([("\"status\":", "\"error\","), ("\"sqlstate\":", "\"42703\"")])
                .on_toggle(move |to, _, _| set.set(to))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("answer-6").expanded(), Some(false));
            assert!(window.try_find("answer-6-lines").is_none_or(|b| !b.visible()), "closed: no box");
        });
        harness::act(cx, window, |window, cx| window.click("answer-6", cx));
        assert!(open.get(), "the toggle asked to open");
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("answer-6").expanded(), Some(true));
            assert!(window.find("answer-6-lines").visible());
            let labels = harness::labels(window);
            assert!(labels.ends_with(&["\"status\":".into(), "\"error\",".into(), "\"sqlstate\":".into(), "\"42703\"".into()]), "{labels:?}");
        });
    }

    #[gpui_kit::test]
    fn what_the_agent_was_told_opens_as_plain_facts(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            Disclosure::new("told-6", "What RaviBot was told").open(true).told("RaviBot", &serde_json::json!({"status": "error", "sqlstate": "42703"})).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("told-6").label(), Some("What RaviBot was told"));
            assert_eq!(window.find("told-6-lines").label(), Some("What RaviBot was told"));
            let labels = harness::labels(window);
            assert!(labels.ends_with(&["Status".into(), "Error".into(), "SQLSTATE".into(), "42703".into()]), "{labels:?}");
        });
    }

    #[gpui_kit::test]
    fn an_external_trigger_draws_only_the_box(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| Disclosure::new("answer-7", "Exact answer").open(true).external_trigger().lines([("\"step\":", "7")]).into_any_element());
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("answer-7").is_none(), "no toggle of its own");
            assert_eq!(window.find("answer-7-lines").label(), Some("Exact answer"));
        });
    }
}
