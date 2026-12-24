//! AgentRun: a code run in the Agent panel, as one block (board
//! "agent-kinds-run"). Its head says what it is: the code mark in code cyan,
//! the run's reason, when it began, and under it "Run c85" with one outcome
//! mark per step (the strip, as the panel draws it today). Its steps hang
//! from the head, numbered, under one thin cyan rule down their left edge,
//! so a dozen entries read as one piece of work rather than a dozen
//! unrelated ones. The rule is the only new thing: the head, the strip and
//! the step numbers are the panel's own.
//!
//! The head ends in a chevron (down when the steps show, right when
//! `.collapsed()`), in the column of the other right-edge icons; collapsed,
//! only the head and its strip are drawn. Whether it is collapsed is the
//! caller's state; this draws it. With `.on_toggle(..)` the chevron is a real
//! button (focus, Enter/Space, imperative label); without, a static image
//! that says "12 steps, shown" or "3 steps, folded".
//!
//! The steps are [`AgentLine`]s with `.step(n)`; the run owns the head and
//! the fold, never the rows.
//!
//! Not here: the click and the remembered state (the panel), the rows
//! (`AgentLine`).

use std::rc::Rc;

use gpui_kit::base::{Button, TestSupportExt as _};
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::{App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems};

use crate::system::{AgentLine, MarkKind, StateMark};
use crate::{Accent, AppIcon};

#[derive(IntoElement)]
pub struct AgentRun {
    id: SharedString,
    run: SharedString,
    reason: SharedString,
    started: SharedString,
    strip: Vec<MarkKind>,
    end: Option<SharedString>,
    steps: Vec<AgentLine>,
    hairline: bool,
    collapsed: bool,
    on_toggle: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

impl AgentRun {
    /// `run` is the run's own name ("c85"); `reason` is the agent's.
    pub fn new(id: impl Into<SharedString>, run: impl Into<SharedString>, reason: impl Into<SharedString>, started: impl Into<SharedString>) -> Self {
        Self { id: id.into(), run: run.into(), reason: reason.into(), started: started.into(), strip: Vec::new(), end: None, steps: Vec::new(), hairline: false, collapsed: false, on_toggle: None }
    }

    /// The chevron becomes a button (focusable, Enter and Space, announced as
    /// "Collapse 12 steps" / "Expand 3 steps") that calls `toggle`; the run
    /// itself stays the caller's state. Without it the chevron is static and
    /// only says whether the steps are shown or folded.
    pub fn on_toggle(mut self, toggle: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(toggle));
        self
    }

    /// One outcome mark per step, in order.
    pub fn strip(mut self, strip: impl IntoIterator<Item = MarkKind>) -> Self {
        self.strip = strip.into_iter().collect();
        self
    }

    /// A muted word when the run ended early.
    pub fn end(mut self, end: impl Into<SharedString>) -> Self {
        self.end = Some(end.into());
        self
    }

    pub fn steps(mut self, steps: impl IntoIterator<Item = AgentLine>) -> Self {
        self.steps = steps.into_iter().collect();
        self
    }

    pub fn hairline(mut self) -> Self {
        self.hairline = true;
        self
    }

    /// The steps are folded away; the head's chevron points right.
    pub fn collapsed(mut self) -> Self {
        self.collapsed = true;
        self
    }
}

impl RenderOnce for AgentRun {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = self.id;
        let steps = self.steps.len();
        let noun = if steps == 1 { "step" } else { "steps" };
        let head = v_flex()
            .id(format!("{id}-head"))
            .test_support()
            .aria_label(if self.reason.trim().is_empty() { SharedString::from("Code run") } else { self.reason.clone() })
            .w_full()
            .px_3()
            .pt_2()
            .pb_0p5()
            .gap_0p5()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id(format!("{id}-code-mark"))
                            .role(Role::Image)
                            .test_support()
                            .aria_label("Code run")
                            .flex_none()
                            .w(rems(1.0))
                            .flex()
                            .justify_center()
                            .child(Icon::new(AppIcon::CodeRun).size(rems(0.875)).text_color(Accent::CodeBlock.color(cx))),
                    )
                    .child({
                        // The run's reason heads it, cut to the line and
                        // whole on hover; its steps don't repeat it.
                        let reason = self.reason.clone();
                        let line = div().id(format!("{id}-reason")).test_support().role(Role::Label).flex_1().min_w_0().truncate().text_xs();
                        if reason.trim().is_empty() {
                            line.aria_label("No reason given").text_color(theme.muted_foreground).child("No reason given")
                        } else {
                            line.aria_label(format!("Reason: {reason}")).font_weight(FontWeight::SEMIBOLD).child(reason.clone()).tooltip(move |window, cx| {
                                let whole = reason.clone();
                                gpui_kit::component::tooltip::Tooltip::element(move |_, _| div().max_w(rems(20.)).child(whole.clone())).build(window, cx)
                            })
                        }
                    })
                    .child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(self.started.clone()))
                    .child({
                        let chevron = Icon::new(if self.collapsed { AppIcon::Collapsed } else { AppIcon::Expanded }).size(rems(0.875)).text_color(theme.muted_foreground);
                        match self.on_toggle.clone() {
                            // A real control: the kit's base Button gives it
                            // focus, the keyboard and the button role.
                            Some(toggle) => Button::new(format!("{id}-toggle"))
                                .accessibility_label(if self.collapsed { format!("Expand {steps} {noun}") } else { format!("Collapse {steps} {noun}") })
                                .flex_none()
                                .w(rems(0.875))
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    toggle(window, cx);
                                })
                                .child(chevron)
                                .into_any_element(),
                            // Static (a board): it announces the state, not an
                            // action nobody can take.
                            None => div()
                                .id(format!("{id}-toggle"))
                                .role(Role::Image)
                                .test_support()
                                .aria_label(if self.collapsed { format!("{steps} {noun}, folded") } else { format!("{steps} {noun}, shown") })
                                .flex_none()
                                .w(rems(0.875))
                                .flex()
                                .justify_center()
                                .child(chevron)
                                .into_any_element(),
                        }
                    }),
            )
            .child(
                h_flex()
                    .id(format!("{id}-strip"))
                    .test_support()
                    .pl(rems(1.25))
                    .min_w_0()
                    .overflow_hidden()
                    .items_center()
                    .gap_0p5()
                    .text_xs()
                    .child(div().flex_none().mr_2().text_color(theme.muted_foreground).child(format!("Run {}", self.run)))
                    .children(self.strip.iter().map(|k| StateMark::new(*k).tight()))
                    .children(self.end.map(|e| div().flex_none().ml_2().text_color(theme.muted_foreground).child(e))),
            );
        v_flex()
            .id(id.clone())
            .test_support()
            .w_full()
            .when(self.hairline, |d| d.border_t_1().border_color(theme.border))
            .child(head)
            // The steps are not indented and have no rule: they share the
            // head's columns (mark, words, right edge), and the head's
            // weight and the strip say they belong to it.
            // Collapsed, the head and its strip stand alone: the strip still
            // says how each step went.
            .children((!self.collapsed).then(|| div().id(format!("{id}-steps")).test_support().w_full().children(self.steps)))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::{EntryKind, LineWho, harness};

    fn run() -> gpui_kit::AnyElement {
        AgentRun::new("run", "c85", "Fix refund totals", "15:22:05")
            .strip([MarkKind::Ran, MarkKind::Uncommitted])
            .steps([
                AgentLine::new("s1", EntryKind::Catalog, "Looked up the refunds columns", LineWho::Agent("LedgerBot".into()), "15:22:31").step(1),
                AgentLine::new("s2", EntryKind::Run, "Fix refund totals", LineWho::Agent("LedgerBot".into()), "15:22:40").step(2).writes(),
            ])
            .into_any_element()
    }

    /// Expanded, the head ends in a chevron offering to collapse and the steps
    /// show; collapsed, it offers to expand and only the head remains.
    #[gpui_kit::test]
    fn the_head_ends_in_a_chevron_and_a_collapsed_run_hides_its_steps(cx: &mut TestAppContext) {
        let open = harness::mount(cx, |_, _| run());
        harness::look(cx, open, |window, _| {
            assert_eq!(window.find("run-toggle").label(), Some("2 steps, shown"));
            assert_eq!(window.find("run-toggle").role(), Some(Role::Image), "no handler: not a button");
            assert!(window.try_find("s1").is_some() && window.try_find("run-steps").is_some());
        });
        let shut = harness::mount(cx, |_, _| {
            AgentRun::new("run", "c85", "Fix refund totals", "15:22:05")
                .collapsed()
                .steps([AgentLine::new("s1", EntryKind::Catalog, "Looked up the refunds columns", LineWho::Agent("LedgerBot".into()), "15:22:31").step(1)])
                .into_any_element()
        });
        harness::look(cx, shut, |window, _| {
            assert_eq!(window.find("run-toggle").label(), Some("1 step, folded"));
            assert!(window.try_find("s1").is_none() && window.try_find("run-steps").is_none(), "the steps are folded away");
            assert!(window.try_find("run-head").is_some());
        });
    }

    /// The head's reason is named as one; a run that gave none says so.
    #[gpui_kit::test]
    fn the_head_names_the_reason_or_says_there_is_none(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .child(AgentRun::new("run", "c85", "Fix refund totals", "15:22:05"))
                .child(AgentRun::new("bare", "c86", "", "15:23:00"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("run-reason").label(), Some("Reason: Fix refund totals"));
            assert_eq!(window.find("bare-reason").label(), Some("No reason given"));
        });
    }

    /// With a handler the chevron is a button with an imperative label, and a
    /// click calls the handler.
    #[gpui_kit::test]
    fn with_a_handler_the_chevron_is_a_button_that_toggles(cx: &mut TestAppContext) {
        let n = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = n.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            AgentRun::new("run", "c85", "Fix", "15:22:05").steps([AgentLine::new("s1", EntryKind::Catalog, "Looked", LineWho::You, "15:22:31").step(1)]).on_toggle(move |_, _| seen.set(seen.get() + 1)).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("run-toggle").label(), Some("Collapse 1 step"));
            assert_eq!(window.find("run-toggle").role(), Some(Role::Button));
        });
        harness::act(cx, window, |window, cx| window.click("run-toggle", cx));
        assert_eq!(n.get(), 1, "a click calls the handler");
    }

    /// The steps follow the head in order, on its own columns (not indented),
    /// with no number drawn and no who mark of their own.
    #[gpui_kit::test]
    fn the_steps_follow_the_head_on_its_columns_without_numbers_or_a_who_mark(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| run());
        harness::look(cx, window, |window, _| {
            let head = window.find("run-head").bounds();
            let s1 = window.find("s1").bounds();
            let s2 = window.find("s2").bounds();
            assert!(head.bottom() <= s1.top() + gpui_kit::px(1.) && s1.bottom() <= s2.top() + gpui_kit::px(1.), "head, step 1, step 2, in order");
            assert_eq!(s1.left(), head.left(), "the steps are not indented");
            assert_eq!(window.find("s1-kind").bounds().left(), window.find("run-code-mark").bounds().left(), "a step's kind mark stands in the code mark's column");
            assert!(window.try_find("s1-n").is_none() && window.try_find("s2-n").is_none(), "no step number is drawn");
            assert_eq!(window.find("s2-line").label(), Some("Step 2, at 15:22:40"));
            assert!(window.try_find("s1-who").is_none(), "the run's head says who, not each step");
            assert_eq!(window.find("run-code-mark").label(), Some("Code run"));
        });
    }
}
