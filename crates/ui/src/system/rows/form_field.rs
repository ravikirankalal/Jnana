//! FormField: a label above its control (the UI refactor of 19 Dec 2026,
//! from the connection dialog's field helpers): the label 12 px medium,
//! with an optional muted suffix ("Database (optional)"); under the
//! control, an optional message in a tone (what is wrong with the value)
//! and optional hints (12 px, muted), 6 px apart. Used by the connection
//! dialog's pages and its Start panel.
//!
//! Not here: a setting with its control on the right (`SettingRow`), an
//! inline error with actions (the dialog's own `inline_error`), or a row
//! of several controls under one label (the owner composes it).

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, phi, rems};

use crate::system::{Tone, words};

/// One labelled control.
#[derive(IntoElement)]
pub struct FormField {
    label: SharedString,
    suffix: Option<SharedString>,
    control: Option<AnyElement>,
    message: Option<(Tone, SharedString)>,
    hints: Vec<SharedString>,
}

impl FormField {
    /// `label` names the control ("Host"); its words derive the parts' ids
    /// ("{label}-label", "{label}-suffix", "{label}-message",
    /// "{label}-hint-{n}").
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), suffix: None, control: None, message: None, hints: Vec::new() }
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
        v_flex().gap(rems(6. / 15.)).min_w_0().child(head).children(self.control).children(message).children(hints)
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
    fn the_suffix_follows_the_label_on_its_line(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| FormField::new("Opens in").suffix("schema").into_any_element());
        harness::look(cx, window, |window, _| {
            assert!(harness::left_of(window, "Opens in-label", "schema"));
        });
    }
}
