//! ErrorNote: an error with a way out, drawn in place (board
//! "error-note", 20 Dec 2026, drawn from the connection dialog's field
//! error): the title in danger and medium, what to do in ink, then `fix`
//! (the one button that corrects it and retries) and `quiet_action`s
//! ("Copy details", then "Copied"). A `FormField` draws its error with it;
//! an error that belongs to no field (the connection dialog's checklist) is
//! this on its own. What is wrong but loses nothing (a saved connection that
//! couldn't be read and is kept, board "unread-connections") has its title in
//! the warning tone.
//!
//! Not here: the label and control above a field's error (`FormField`), a
//! status that is not a failure (`Caption`, `StateMark`), the failure itself
//! or the retry it triggers (the owner's).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::{App, ClickEvent, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, phi, prelude::FluentBuilder as _, rems};

use crate::system::{OnClick, Tone, said_aloud, words};

/// One error, its words and its actions.
#[derive(IntoElement)]
pub struct ErrorNote {
    key: SharedString,
    title: SharedString,
    body: SharedString,
    fix: Option<(SharedString, OnClick)>,
    quiet: Vec<(SharedString, OnClick)>,
    clamped: bool,
    tone: Tone,
    announced: bool,
}

impl ErrorNote {
    /// `key` prefixes the ids: "{key}-error", "{key}-error-body",
    /// "{key}-fix", "{key}-action-{n}".
    pub fn new(key: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { key: key.into(), title: title.into(), body: SharedString::default(), fix: None, quiet: Vec::new(), clamped: false, tone: Tone::Danger, announced: false }
    }

    /// A screen reader says the title and body by itself when the note appears
    /// and when its words change, wherever the focus is: for a note nothing
    /// else leads to.
    pub fn announced(mut self) -> Self {
        self.announced = true;
        self
    }

    /// How bad it is: danger unless said; warning where nothing is lost.
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// For a band of a fixed height (board "connection-form"): two lines, the
    /// title and the body each cut with an ellipsis, and the actions at the
    /// right, 24 px tall. The owner offers the whole text ("Copy details").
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
        let clamped = self.clamped;
        let fix = self.fix.map(|(text, on_click)| {
            let button = Button::new(part("fix")).outline().xsmall().label(text).on_click(move |e, w, cx| on_click(e, w, cx));
            button.when(clamped, |b| b.h(rems(1.6)))
        });
        // With no fix before it, the first quiet button is pulled back by its
        // own padding so that its words stand on the title's edge.
        let pull = fix.is_none() && !clamped;
        let quiet = self.quiet.into_iter().enumerate().map(|(n, (text, on_click))| {
            let button = Button::new(part(&format!("action-{n}"))).ghost().xsmall().label(text).text_color(link).on_click(move |e, w, cx| on_click(e, w, cx));
            button.when(clamped, |b| b.h(rems(1.6))).when(pull && n == 0, |b| b.ml(rems(-0.25)))
        });
        let body = self.body;
        let said = self.announced.then(|| {
            let words = if body.is_empty() { self.title.to_string() } else { format!("{}. {body}", self.title) };
            said_aloud(part("said"), words)
        });
        let title = words(self.title).id(part("error")).text_xs().line_height(phi()).font_weight(FontWeight::MEDIUM).text_color(self.tone.fg(cx));
        let text = v_flex()
            // `said_aloud` stands in a positioned parent.
            .relative()
            .children(said)
            .min_w_0()
            .gap(rems(2. / 15.))
            .child(title.when(clamped, |t| t.truncate()))
            .when(!body.is_empty(), |col| {
                let body = words(body).id(part("error-body")).text_xs().line_height(phi()).text_color(Tone::Normal.fg(cx));
                col.child(body.when(clamped, |b| b.truncate()))
            });
        let actions = has_actions.then(|| h_flex().flex_none().gap(rems(10. / 15.)).children(fix).children(quiet));
        if clamped {
            h_flex().w_full().min_w_0().gap_3().items_center().child(text.flex_1()).children(actions).into_any_element()
        } else {
            text.children(actions.map(|row| row.pt(rems(2. / 15.)))).into_any_element()
        }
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

    /// A clamped note with a long body is shorter than the same note unclamped,
    /// and its actions stand at the right of its words.
    #[gpui_kit::test]
    fn a_clamped_note_keeps_a_long_error_to_its_place(cx: &mut TestAppContext) {
        use gpui_kit::component::v_flex;
        use gpui_kit::{InteractiveElement as _, TestSupportExt as _, px};

        let window = harness::mount(cx, |_, _| {
            let long = "Nothing answers on port 6543 and the server did not say why. ".repeat(12);
            let boxed = |id: &'static str, note: ErrorNote| gpui_kit::div().id(id).test_support().w_full().child(note);
            v_flex()
                .w(px(360.))
                .child(boxed("free", ErrorNote::new("a", "Can't reach db:6543.").body(long.clone())))
                .child(boxed("cut", ErrorNote::new("b", "Can't reach db:6543.").body(long).clamped().fix("Retry", |_, _, _| {})))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.find("cut").bounds().size.height < window.find("free").bounds().size.height, "kept to two lines");
            let (words, fix) = (window.find("b-error-body").bounds(), window.find("b-fix").bounds());
            assert!(fix.left() >= words.right() && fix.top() < words.bottom(), "the fix is at the right of the words");
        });
    }

    /// A warning without a fix stands where an error would, and its quiet
    /// actions are there.
    #[gpui_kit::test]
    fn a_warning_can_have_quiet_actions_alone(cx: &mut TestAppContext) {
        let hidden = Rc::new(Cell::new(false));
        let window = harness::mount(cx, {
            let hidden = hidden.clone();
            move |_, _| {
                let hide = hidden.clone();
                ErrorNote::new("kept", "Billing couldn’t be read")
                    .tone(Tone::Warning)
                    .body("It is kept.")
                    .quiet_action("Reveal in Finder", |_, _, _| {})
                    .quiet_action("Hide", move |_, _, _| hide.set(true))
                    .into_any_element()
            }
        });
        harness::act(cx, window, |window, cx| {
            assert_eq!(harness::labels(window)[..2], ["Billing couldn’t be read", "It is kept."]);
            assert!(window.try_find("kept-fix").is_none());
            window.click("kept-action-1", cx);
        });
        assert!(hidden.get());
    }

    /// With no fix, the first quiet button starts its own padding left of the
    /// title, so its words stand on the title's edge; after a fix it stays.
    #[gpui_kit::test]
    fn a_first_quiet_button_stands_on_the_texts_edge(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::div()
                .child(ErrorNote::new("kept", "Billing couldn’t be read").quiet_action("Hide", |_, _, _| {}))
                .child(ErrorNote::new("full", "Not saved").fix("Try again", |_, _, _| {}).quiet_action("Hide", |_, _, _| {}))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let pad = rems(0.25).to_pixels(window.rem_size());
            let edge = window.find("kept-error").bounds().left();
            // The window lays out on whole device pixels (2x): half a pixel off is the same place.
            let button = window.find("kept-action-0").bounds().left();
            assert!((button - (edge - pad)).abs() <= gpui_kit::px(0.5), "{button:?}, the title at {edge:?}");
            assert_eq!(window.find("full-fix").bounds().left(), edge, "the fix is on the edge as before");
            assert!(window.find("full-action-0").bounds().left() > window.find("full-fix").bounds().right());
        });
    }

    /// An announced note is said by itself; another one isn't.
    #[gpui_kit::test]
    fn an_announced_note_says_its_words(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::div()
                .child(ErrorNote::new("told", "Not saved").body("The disk is full.").announced())
                .child(ErrorNote::new("quiet", "Timed out."))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("told-said").value().unwrap_or_default(), "Not saved. The disk is full.");
            assert!(window.try_find("quiet-said").is_none());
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
