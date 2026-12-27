//! DraftStatus: a draft that waits, said in its page's own bar (board
//! `edit-schema`, phase 35): how many changes, how many the server will
//! refuse, Discard, and the way to what would run. It never runs anything: that
//! button stands with the statements (`ApplyBar`), so nobody sends what isn't
//! in sight. While they run it says how far they are and offers Stop.
//!
//! Not here: the statements (`ChangePlan`), running them (`ApplyBar`), changes
//! that ran and wait for a Commit (`EditStrip`).

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, TestSupportExt as _, Window};

use crate::AppIcon;
use crate::system::{OnClick, Tone, words};

#[derive(IntoElement)]
pub struct DraftStatus {
    id: SharedString,
    says: SharedString,
    refusal: Option<(SharedString, OnClick)>,
    review: Option<(SharedString, OnClick)>,
    on_discard: Option<OnClick>,
    on_stop: Option<OnClick>,
}

impl DraftStatus {
    /// `says`: "3 changes", or how far they are ("Running 2 of 4"). Parts:
    /// `{id}-says`, `{id}-refusal`, `{id}-discard`, `{id}-review`,
    /// `{id}-stop`.
    pub fn new(id: impl Into<SharedString>, says: impl Into<SharedString>) -> Self {
        Self { id: id.into(), says: says.into(), refusal: None, review: None, on_discard: None, on_stop: None }
    }

    /// What is known to fail ("1 will be refused"); a press goes to it.
    pub fn refusal(mut self, words: impl Into<SharedString>, on_go: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.refusal = Some((words.into(), Rc::new(on_go)));
        self
    }

    /// The way to the statements while they are out of sight ("Review SQL").
    pub fn review(mut self, label: impl Into<SharedString>, on_review: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.review = Some((label.into(), Rc::new(on_review)));
        self
    }

    pub fn on_discard(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_discard = Some(Rc::new(handler));
        self
    }

    /// They run: Stop is all that is left to do.
    pub fn on_stop(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_stop = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for DraftStatus {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let button = |part: &str, label: SharedString, handler: OnClick| {
            Button::new(SharedString::from(format!("{id}-{part}"))).xsmall().label(label).on_click(move |event, window, cx| handler(event, window, cx))
        };
        let warning = Tone::Warning.fg(cx);
        let refusal = self.refusal.map(|(words, on_go)| button("refusal", words, on_go).ghost().icon(Icon::new(AppIcon::Warning).text_color(warning)).text_color(warning));
        h_flex()
            .id(id.clone())
            .test_support()
            .flex_none()
            .gap_1p5()
            .items_center()
            .text_xs()
            .text_color(cx.theme().foreground)
            .child(words(self.says).id(SharedString::from(format!("{id}-says"))))
            .children(refusal)
            .children(self.on_discard.map(|on_discard| button("discard", "Discard".into(), on_discard).ghost()))
            .children(self.review.map(|(label, on_review)| button("review", label, on_review).primary()))
            .children(self.on_stop.map(|on_stop| button("stop", "Stop".into(), on_stop).outline()))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// Each of its words and buttons does its own thing, and none applies.
    #[gpui_kit::test]
    fn it_leads_to_the_statements_and_to_what_will_fail(cx: &mut TestAppContext) {
        let told = Rc::new(RefCell::new(Vec::new()));
        let seen = told.clone();
        let window = harness::mount_sized(cx, 600., 60., move |_, _| {
            let heard = |word: &'static str| {
                let seen = seen.clone();
                move |_: &ClickEvent, _: &mut Window, _: &mut App| seen.borrow_mut().push(word)
            };
            DraftStatus::new("draft", "3 changes")
                .refusal("1 will be refused", heard("refusal"))
                .on_discard(heard("discard"))
                .review("Review SQL", heard("review"))
                .into_any_element()
        });
        for part in ["draft-refusal", "draft-discard", "draft-review"] {
            harness::act(cx, window, |window, cx| window.click(part, cx));
        }
        assert_eq!(*told.borrow(), ["refusal", "discard", "review"]);
        harness::look(cx, window, |window, _| {
            assert!(harness::labels(window).iter().any(|label| label == "3 changes"));
            assert!(window.try_find("draft-stop").is_none());
        });
    }
}
