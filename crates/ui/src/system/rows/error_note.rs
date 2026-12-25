//! ErrorNote: an error with a way out, drawn in place (board
//! "error-note", 20 Dec 2026, drawn from the connection dialog's field
//! error): the title in danger and medium, what to do in ink, then `fix`
//! (the one button that corrects it and retries) and `quiet_action`s
//! ("Copy details", then "Copied"). A `FormField` draws its error with it;
//! an error that belongs to no field (the connection dialog's checklist) is
//! this on its own.
//!
//! Not here: the label and control above a field's error (`FormField`), a
//! status that is not a failure (`Caption`, `StateMark`), the failure itself
//! or the retry it triggers (the owner's).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::{App, ClickEvent, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, phi, prelude::FluentBuilder as _, rems};

use crate::system::{OnClick, Tone, words};

/// One error, its words and its actions.
#[derive(IntoElement)]
pub struct ErrorNote {
    key: SharedString,
    title: SharedString,
    body: SharedString,
    fix: Option<(SharedString, OnClick)>,
    quiet: Vec<(SharedString, OnClick)>,
    clamped: bool,
}

impl ErrorNote {
    /// `key` prefixes the ids: "{key}-error", "{key}-error-body",
    /// "{key}-fix", "{key}-action-{n}".
    pub fn new(key: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { key: key.into(), title: title.into(), body: SharedString::default(), fix: None, quiet: Vec::new(), clamped: false }
    }

    /// For a place of a fixed height (board "connection-form"): the title
    /// keeps to one line and the body to two, each cut with an ellipsis, so
    /// the actions stay where they are. The owner offers the whole text
    /// ("Copy details").
    pub fn clamped(mut self) -> Self {
        self.clamped = true;
        self
    }

    /// What to do about it, in ink. Empty draws nothing.
    pub fn body(mut self, body: impl Into<SharedString>) -> Self {
        self.body = body.into();
        self
    }

    /// The one button that corrects the error and tries again.
    pub fn fix(mut self, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.fix = Some((label.into(), std::rc::Rc::new(on_click)));
        self
    }

    /// A quiet text button after the fix.
    pub fn quiet_action(mut self, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.quiet.push((label.into(), std::rc::Rc::new(on_click)));
        self
    }
}

impl RenderOnce for ErrorNote {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = self.key;
        let part = |name: &str| SharedString::from(format!("{key}-{name}"));
        let has_actions = self.fix.is_some() || !self.quiet.is_empty();
        let link = Tone::Agent.fg(cx);
        let fix = self.fix.map(|(text, on_click)| Button::new(part("fix")).outline().xsmall().label(text).on_click(move |e, w, cx| on_click(e, w, cx)));
        let quiet = self.quiet.into_iter().enumerate().map(|(n, (text, on_click))| {
            Button::new(part(&format!("action-{n}"))).ghost().xsmall().label(text).text_color(link).on_click(move |e, w, cx| on_click(e, w, cx))
        });
        let body = self.body;
        let clamped = self.clamped;
        let title = words(self.title).id(part("error")).text_xs().line_height(phi()).font_weight(FontWeight::MEDIUM).text_color(Tone::Danger.fg(cx));
        v_flex()
            .min_w_0()
            .gap(rems(2. / 15.))
            .child(title.when(clamped, |t| t.truncate()))
            .when(!body.is_empty(), |col| {
                let body = words(body).id(part("error-body")).text_xs().line_height(phi()).text_color(Tone::Normal.fg(cx));
                col.child(body.when(clamped, |b| b.line_clamp(2).text_ellipsis()))
            })
            .when(has_actions, |col| col.child(h_flex().gap(rems(10. / 15.)).pt(rems(2. / 15.)).children(fix).children(quiet)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// A clamped note with a long body is shorter than the same note unclamped.
    #[gpui_kit::test]
    fn a_clamped_note_keeps_a_long_error_to_its_place(cx: &mut TestAppContext) {
        use gpui_kit::component::v_flex;
        use gpui_kit::{InteractiveElement as _, TestSupportExt as _, px};

        let window = harness::mount(cx, |_, _| {
            let long = "Nothing answers on port 6543 and the server did not say why. ".repeat(12);
            let boxed = |id: &'static str, note: ErrorNote| gpui_kit::div().id(id).test_support().w_full().child(note);
            v_flex()
                .w(px(240.))
                .child(boxed("free", ErrorNote::new("a", "Can't reach db:6543.").body(long.clone())))
                .child(boxed("cut", ErrorNote::new("b", "Can't reach db:6543.").body(long).clamped()))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.find("cut").bounds().size.height < window.find("free").bounds().size.height, "clamped to two lines of body");
        });
    }

    /// Words first, then the actions; a click on either reaches the owner;
    /// no body and no actions draw nothing extra.
    #[gpui_kit::test]
    fn an_error_note_draws_its_words_then_its_actions(cx: &mut TestAppContext) {
        let seen = Rc::new(Cell::new((0, 0)));
        let window = harness::mount(cx, {
            let seen = seen.clone();
            move |_, _| {
                let (fix, copy) = (seen.clone(), seen.clone());
                gpui_kit::div()
                    .child(
                        ErrorNote::new("checklist", "Can't reach db:5432.")
                            .body("Are you on the VPN?")
                            .fix("Use port 5433 and retry", move |_, _, _| fix.set((fix.get().0 + 1, fix.get().1)))
                            .quiet_action("Copy details", move |_, _, _| copy.set((copy.get().0, copy.get().1 + 1))),
                    )
                    .child(ErrorNote::new("bare", "Timed out."))
                    .into_any_element()
            }
        });
        harness::act(cx, window, |window, cx| {
            assert!(window.try_find("checklist-error").is_some() && window.try_find("checklist-error-body").is_some());
            assert!(window.try_find("checklist-fix").is_some() && window.try_find("checklist-action-0").is_some());
            assert!(window.try_find("bare-error").is_some());
            assert!(window.try_find("bare-error-body").is_none() && window.try_find("bare-fix").is_none() && window.try_find("bare-action-0").is_none());
            window.click("checklist-fix", cx);
            window.click("checklist-action-0", cx);
        });
        assert_eq!(seen.get(), (1, 1), "each button reached the owner once");
    }
}
