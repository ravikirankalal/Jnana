//! ApplyBar: the bar over a draft's statements, which run all at once (board
//! `edit-schema`, phase 35): Copy SQL, Discard and the one button that runs
//! them, named for what it does, then one line that says what a failure would
//! leave behind. Where data is lost or the connection is Production the button
//! asks first. While they run it is Cancel. At the foot of the statements' panel
//! the line stands over the one button: read down, then decide.
//!
//! Not here: what will run (`ChangePlan`), changes that have run and wait for
//! a Commit (`EditStrip`, `CommitBar`), and when it may run (the screen).

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _};

use crate::AppIcon;
use crate::system::{CommitGuard, ConfirmPopover, OnClick, Tone, words};

type OnGuard = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ApplyBar {
    id: SharedString,
    action: SharedString,
    says: Option<(Tone, SharedString)>,
    ready: bool,
    empty: bool,
    loses: bool,
    running: bool,
    foot: bool,
    guard: Option<CommitGuard>,
    on_guard: Option<OnGuard>,
    on_apply: Option<OnClick>,
    on_discard: Option<OnClick>,
    on_copy: Option<OnClick>,
    on_stop: Option<OnClick>,
}

impl ApplyBar {
    /// `action`: what the button does ("Apply 4 changes", "Create table").
    /// Parts: `{id}-says`, `{id}-apply`, `{id}-discard`, `{id}-copy`,
    /// `{id}-stop`, `{id}-guard`.
    pub fn new(id: impl Into<SharedString>, action: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            action: action.into(),
            says: None,
            ready: true,
            empty: false,
            loses: false,
            running: false,
            foot: false,
            guard: None,
            on_guard: None,
            on_apply: None,
            on_discard: None,
            on_copy: None,
            on_stop: None,
        }
    }

    /// What a failure leaves behind, why it can't run now, or how far it is.
    pub fn says(mut self, tone: Tone, words: impl Into<SharedString>) -> Self {
        self.says = Some((tone, words.into()));
        self
    }

    /// Whether it can run now; [`Self::says`] has the reason when not.
    pub fn ready(mut self, ready: bool) -> Self {
        self.ready = ready;
        self
    }

    /// There is no statement: nothing to run, copy or discard.
    pub fn nothing_yet(mut self) -> Self {
        self.ready = false;
        self.empty = true;
        self
    }

    /// Values are deleted by it.
    pub fn loses_data(mut self) -> Self {
        self.loses = true;
        self
    }

    /// It is on its way: only Cancel is left.
    pub fn running(mut self) -> Self {
        self.running = true;
        self
    }

    /// It ends the statements' panel. Copy SQL is in the panel's head then and
    /// Discard in the page's bar (`DraftStatus`), so neither is here.
    pub fn foot(mut self) -> Self {
        self.foot = true;
        self
    }

    /// The button asks this first.
    pub fn guard(mut self, guard: CommitGuard) -> Self {
        self.guard = Some(guard);
        self
    }

    pub fn on_guard(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_guard = Some(Rc::new(handler));
        self
    }

    /// After the guard's answer where there is one.
    pub fn on_apply(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_apply = Some(Rc::new(handler));
        self
    }

    pub fn on_discard(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_discard = Some(Rc::new(handler));
        self
    }

    pub fn on_copy(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_copy = Some(Rc::new(handler));
        self
    }

    pub fn on_stop(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_stop = Some(Rc::new(handler));
        self
    }
}

/// A button that is drawn whether or not something listens, as on a board.
fn button(id: &SharedString, part: &str, label: impl Into<SharedString>, handler: Option<OnClick>) -> Button {
    Button::new(SharedString::from(format!("{id}-{part}"))).small().label(label.into()).on_click(move |event, window, cx| {
        if let Some(handler) = &handler {
            handler(event, window, cx);
        }
    })
}

impl RenderOnce for ApplyBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let border = cx.theme().border;
        let (id, foot) = (self.id, self.foot);
        let says = self.says.map(|(tone, text)| div().w_full().text_xs().text_color(tone.fg(cx)).child(words(text).id(SharedString::from(format!("{id}-says")))));
        let commands = if self.running {
            h_flex().w_full().justify_end().child(button(&id, "stop", "Cancel", self.on_stop).outline())
        } else {
            let (ready, loses) = (self.ready, self.loses);
            let styled = |apply: Button| {
                let apply = apply.disabled(!ready);
                if loses { apply.danger() } else { apply.primary() }
            };
            let apply = match self.guard {
                Some(guard) if ready => {
                    let trigger = styled(Button::new(SharedString::from(format!("{id}-apply"))).small().label(self.action.clone()));
                    let (on_guard, on_apply) = (self.on_guard, self.on_apply);
                    let mut popover = ConfirmPopover::with_button(SharedString::from(format!("{id}-guard")), guard.question, trigger)
                        .confirm(self.action, AppIcon::Warning)
                        .cancel("Keep editing")
                        .open(guard.open)
                        .on_open_change(move |open, window, cx| {
                            if let Some(on_guard) = &on_guard {
                                on_guard(open, window, cx);
                            }
                        })
                        .on_confirm(move |event, window, cx| {
                            if let Some(on_apply) = &on_apply {
                                on_apply(event, window, cx);
                            }
                        });
                    if foot {
                        popover = popover.over();
                    }
                    if let Some(strong) = guard.strong {
                        popover = popover.strong_line(strong);
                    }
                    if let Some(also) = guard.also {
                        popover = popover.line(also);
                    }
                    popover.into_any_element()
                }
                _ => styled(button(&id, "apply", self.action, self.on_apply)).into_any_element(),
            };
            h_flex()
                .w_full()
                .gap_1p5()
                .items_center()
                .when(!foot, |bar| bar.child(button(&id, "copy", "Copy SQL", self.on_copy).ghost().disabled(self.empty)))
                .child(div().flex_1())
                .when(!foot, |bar| bar.child(button(&id, "discard", "Discard", self.on_discard).ghost().disabled(self.empty)))
                .child(apply)
        };
        let bar = v_flex().id(id.clone()).test_support().flex_none().w_full().gap_2().px_3().py_2().border_color(border);
        match foot {
            true => bar.border_t_1().children(says).child(commands),
            false => bar.border_b_1().child(commands).children(says),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// Without a guard the button runs it; with one it asks, and only the
    /// answer does; not ready, nothing does; running, only Cancel is left.
    #[gpui_kit::test]
    fn the_button_does_what_it_says_and_asks_where_it_must(cx: &mut TestAppContext) {
        for (guarded, ready, running, expected) in
            [(false, true, false, vec!["apply"]), (true, true, false, vec!["ask"]), (false, false, false, vec![]), (false, true, true, vec!["stop"])]
        {
            let said = Rc::new(RefCell::new(Vec::new()));
            let seen = said.clone();
            let window = harness::mount_sized(cx, 400., 300., move |_, _| {
                let heard = |word: &'static str| {
                    let seen = seen.clone();
                    move |_: &ClickEvent, _: &mut Window, _: &mut App| seen.borrow_mut().push(word)
                };
                let asked = seen.clone();
                let mut bar = ApplyBar::new("bar", "Apply 2 changes")
                    .says(Tone::Muted, "All or nothing.")
                    .ready(ready)
                    .on_apply(heard("apply"))
                    .on_stop(heard("stop"))
                    .on_guard(move |_, _, _| asked.borrow_mut().push("ask"));
                if guarded {
                    bar = bar.loses_data().guard(CommitGuard { question: "Drop legacy_ref?".into(), strong: None, also: None, open: false });
                }
                if running {
                    bar = bar.running();
                }
                bar.into_any_element()
            });
            harness::act(cx, window, move |window, cx| window.click(if running { "bar-stop" } else { "bar-apply" }, cx));
            assert_eq!(*said.borrow(), expected, "guarded {guarded}, ready {ready}, running {running}");
            harness::look(cx, window, |window, _| assert_eq!(window.try_find("bar-discard").is_some(), !running));
        }
    }

    /// At a panel's foot only the button that runs it stands, under its words,
    /// and its question opens over it.
    #[gpui_kit::test]
    fn at_the_foot_the_question_opens_over_the_button(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 400., 400., |_, _| {
            let guard = CommitGuard { question: "Drop legacy_ref?".into(), strong: None, also: None, open: true };
            let bar = ApplyBar::new("bar", "Apply 2 changes").foot().says(Tone::Muted, "All or nothing.").guard(guard);
            v_flex().size_full().child(div().flex_1()).child(bar).into_any_element()
        });
        harness::look(cx, window, |_, _| {});
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("bar-copy").is_none() && window.try_find("bar-discard").is_none());
            let (says, apply, answer) = (window.find("bar-says").bounds(), window.find("bar-apply").bounds(), window.find("bar-guard-confirm").bounds());
            assert!(says.bottom() <= apply.top() && answer.bottom() <= apply.top(), "{says:?}, {answer:?}, {apply:?}");
        });
    }

    /// The whole way by presses at the middle of each button, as a screen
    /// reader's press arrives: the question opens, its buttons answer it.
    #[gpui_kit::test]
    fn the_question_is_opened_and_answered_by_presses(cx: &mut TestAppContext) {
        let open = Rc::new(RefCell::new(false));
        let applied = Rc::new(RefCell::new(0));
        let (shown, seen) = (open.clone(), applied.clone());
        let window = harness::mount_sized(cx, 500., 400., move |_, _| {
            let (set, seen) = (shown.clone(), seen.clone());
            ApplyBar::new("bar", "Apply 2 changes")
                .guard(CommitGuard { question: "Drop legacy_ref?".into(), strong: None, also: None, open: *shown.borrow() })
                .on_guard(move |open, _, _| *set.borrow_mut() = open)
                .on_apply(move |_, _, _| *seen.borrow_mut() += 1)
                .into_any_element()
        });
        for (button, applies) in [("bar-guard-cancel", 0), ("bar-guard-confirm", 1)] {
            *open.borrow_mut() = false;
            harness::act(cx, window, |window, cx| window.click("bar-apply", cx));
            assert!(*open.borrow(), "the question opens");
            harness::act(cx, window, |window, cx| window.click(button, cx));
            assert_eq!(*applied.borrow(), applies, "{button}");
        }
    }
}
