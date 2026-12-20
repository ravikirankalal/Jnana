//! FormField: a label above its control (the UI refactor of 19 Dec 2026,
//! from the connection dialog's field helpers): the label 12 px medium,
//! with an optional muted suffix ("Database (optional)"); under the
//! control, an optional message in a tone (what is wrong with the value)
//! and optional hints (12 px, muted), 6 px apart. Used by the connection
//! dialog's pages and its Start panel.
//!
//! An error with a way out (board "dialog-fields-pages", 20 Dec 2026): `error`
//! gives the title (danger, medium) and what to do (ink), then `fix` (the one
//! button that corrects it and retries) and `quiet_action`s (Copy details)
//! under them. The actions are drawn only while there is an error; the
//! owner decides whether the error or the hints show (an error replaces the
//! "Was: ..." line of an edited value by not passing it).
//!
//! Not here: a setting with its control on the right (`SettingRow`), the
//! control's own danger border (the owner's input), the connect attempt that
//! produced the error (the dialog's), or a row of several controls under one
//! label (the owner composes it).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, phi, prelude::FluentBuilder as _, rems,
};

use crate::system::{OnClick, Tone, words};

/// One labelled control.
#[derive(IntoElement)]
pub struct FormField {
    label: SharedString,
    suffix: Option<SharedString>,
    control: Option<AnyElement>,
    message: Option<(Tone, SharedString)>,
    error: Option<(SharedString, SharedString)>,
    fix: Option<(SharedString, OnClick)>,
    quiet: Vec<(SharedString, OnClick)>,
    hints: Vec<SharedString>,
}

impl FormField {
    /// `label` names the control ("Host"); its words derive the parts' ids
    /// ("{label}-label", "{label}-suffix", "{label}-message",
    /// "{label}-hint-{n}").
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), suffix: None, control: None, message: None, error: None, fix: None, quiet: Vec::new(), hints: Vec::new() }
    }

    /// What went wrong with the value, and what to do about it: `title` in
    /// danger ("Can't reach db.prod.internal:5432."), `body` in ink ("Are you
    /// on the VPN?"; empty draws nothing). An empty title draws no error.
    /// Ids: "{label}-error", "{label}-error-body".
    pub fn error(mut self, title: impl Into<SharedString>, body: impl Into<SharedString>) -> Self {
        self.error = Some((title.into(), body.into())).filter(|(t, _)| !t.is_empty());
        self
    }

    /// The one button that corrects the error and tries again ("Use port
    /// 5433 and retry"). Drawn only with an `error`. Id "{label}-fix".
    pub fn fix(mut self, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.fix = Some((label.into(), std::rc::Rc::new(on_click)));
        self
    }

    /// A quiet text button after the fix ("Copy details", then "Copied").
    /// Drawn only with an `error`. Ids "{label}-action-{n}".
    pub fn quiet_action(mut self, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.quiet.push((label.into(), std::rc::Rc::new(on_click)));
        self
    }

    /// Muted words after the label ("(optional)", "schema").
    pub fn suffix(mut self, text: impl Into<SharedString>) -> Self {
        self.suffix = Some(text.into()).filter(|t: &SharedString| !t.is_empty());
        self
    }

    /// Help under the control. A second hint goes under the first; empty
    /// words draw nothing.
    pub fn hint(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        if !text.is_empty() {
            self.hints.push(text);
        }
        self
    }

    /// What the value means, right under the control (Danger: "Enter the
    /// server's host name or address."); empty words draw nothing.
    pub fn message(mut self, tone: Tone, text: impl Into<SharedString>) -> Self {
        self.message = Some((tone, text.into())).filter(|(_, t)| !t.is_empty());
        self
    }

    /// The control under the label.
    pub fn child(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }
}

impl RenderOnce for FormField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let key = self.label.clone();
        let part = |name: &str| SharedString::from(format!("{key}-{name}"));
        // The field's words keep the line height text inherits (the
        // window's default), so a field draws as the dialog's plain text
        // did; a Label would otherwise set its own.
        let label = words(self.label).id(part("label")).text_xs().line_height(phi()).font_weight(FontWeight::MEDIUM);
        let head = match self.suffix {
            None => label.into_any_element(),
            Some(suffix) => h_flex()
                .gap_1()
                .child(label)
                .child(words(suffix).id(part("suffix")).text_xs().line_height(phi()).font_weight(FontWeight::NORMAL).text_color(muted))
                .into_any_element(),
        };
        let message = self.message.map(|(tone, text)| words(text).id(part("message")).text_xs().line_height(phi()).text_color(tone.fg(cx)));
        let hints = self
            .hints
            .into_iter()
            .enumerate()
            .map(|(n, hint)| words(hint).id(part(&format!("hint-{n}"))).text_xs().line_height(phi()).text_color(muted));
        let error = self.error.map(|(title, body)| {
            let (fix, quiet) = (self.fix, self.quiet);
            let has_actions = fix.is_some() || !quiet.is_empty();
            let link = Tone::Agent.fg(cx);
            let fix = fix.map(|(text, on_click)| {
                Button::new(part("fix")).outline().xsmall().label(text).on_click(move |e, w, cx| on_click(e, w, cx))
            });
            let quiet = quiet.into_iter().enumerate().map(|(n, (text, on_click))| {
                Button::new(part(&format!("action-{n}"))).ghost().xsmall().label(text).text_color(link).on_click(move |e, w, cx| on_click(e, w, cx))
            });
            v_flex()
                .gap(rems(2. / 15.))
                .child(words(title).id(part("error")).text_xs().line_height(phi()).font_weight(FontWeight::MEDIUM).text_color(Tone::Danger.fg(cx)))
                .when(!body.is_empty(), |col| col.child(words(body).id(part("error-body")).text_xs().line_height(phi()).text_color(Tone::Normal.fg(cx))))
                .when(has_actions, |col| col.child(h_flex().gap(rems(10. / 15.)).pt(rems(2. / 15.)).children(fix).children(quiet)))
        });
        v_flex().gap(rems(6. / 15.)).min_w_0().child(head).children(self.control).children(message).children(error).children(hints)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn a_field_draws_its_label_suffix_message_and_hints_in_order(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .child(
                    FormField::new("Database")
                        .suffix("(optional)")
                        .child(gpui_kit::div().child("control"))
                        .message(Tone::Danger, "No such database.")
                        .hint("From the host.")
                        .hint("Was: shop"),
                )
                .child(FormField::new("User").hint("").message(Tone::Danger, ""))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["Database", "(optional)", "No such database.", "From the host.", "Was: shop", "User"], "empty words draw nothing");
        });
    }

    #[gpui_kit::test]
    fn an_error_draws_its_words_then_its_actions_and_a_click_reaches_the_owner(cx: &mut TestAppContext) {
        use std::cell::Cell;
        use std::rc::Rc;

        use gpui_kit::test::TestWindowExt as _;

        let clicks = Rc::new(Cell::new((0, 0)));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let (fix, copy) = (seen.clone(), seen.clone());
            v_flex()
                .child(
                    FormField::new("Host")
                        .child(gpui_kit::div().child("control"))
                        .error("Can't reach db:5432.", "Are you on the VPN?")
                        .fix("Use port 5433 and retry", move |_, _, _| fix.set((fix.get().0 + 1, fix.get().1)))
                        .quiet_action("Copy details", move |_, _, _| copy.set((copy.get().0, copy.get().1 + 1)))
                        .hint("Was: localhost"),
                )
                .child(FormField::new("User").fix("Retry", |_, _, _| {}).quiet_action("Copy details", |_, _, _| {}))
                .child(FormField::new("Port").error("", "ignored").fix("Retry", |_, _, _| {}))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(
                harness::labels(window),
                ["Host", "Can't reach db:5432.", "Are you on the VPN?", "Was: localhost", "User", "Port"],
                "the error sits above the hints; actions without an error, and an error without a title, draw nothing"
            );
            assert!(window.try_find("Host-fix").is_some() && window.try_find("Host-action-0").is_some(), "both actions are drawn under the error");
            assert!(window.try_find("User-fix").is_none() && window.try_find("User-action-0").is_none(), "no error, no actions");
            assert!(window.try_find("Port-fix").is_none(), "an empty title is no error");
        });
        harness::act(cx, window, |window, cx| {
            window.click("Host-fix", cx);
            window.click("Host-action-0", cx);
            window.click("Host-action-0", cx);
        });
        assert_eq!(clicks.get(), (1, 2));
    }

    #[gpui_kit::test]
    fn the_suffix_follows_the_label_on_its_line(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| FormField::new("Opens in").suffix("schema").into_any_element());
        harness::look(cx, window, |window, _| {
            assert!(harness::left_of(window, "Opens in-label", "schema"));
        });
    }
}
