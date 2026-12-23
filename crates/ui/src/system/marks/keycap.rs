//! Keycap: one key, or one chord, drawn as a keycap (outlined, quiet ink,
//! small text). It takes a chord GPUI parses
//! (`secondary-enter`: ⌘⏎ on macOS, Ctrl+Enter elsewhere), the chord a
//! binding resolves to, or literal text (↑↓, esc). Used by the palette's
//! rows, the terminal's key row, Preferences' shortcut list and
//! [`crate::Shortcut`], in the "marks, dots, keycaps and tags" board.
//!
//! Not here: the editor's ghost-text key hint (`jnana_ui::GhostKey` in
//! `suggest.rs`: Tab or Enter drawn in ghost grey at the end of a
//! suggestion, a different thing with its own look); looking up which action is bound to what for a screen's own
//! list (the screen asks the window; [`Keycap::for_action`] only draws the
//! first binding), or a key's name in running text (a sentence says "Esc"
//! in words).

use gpui_kit::component::{ActiveTheme as _, kbd::Kbd};
use gpui_kit::{
    Action, App, IntoElement, KeyContext, Keystroke, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _,
    relative,
};

use crate::system::words;

#[derive(IntoElement)]
pub struct Keycap {
    text: SharedString,
    plain: bool,
    /// Where the keycap was built: part of its label's id, so one keycap in
    /// a button and another in an overlay never share an accessibility id.
    at: &'static std::panic::Location<'static>,
}

impl Keycap {
    /// A chord GPUI parses ("enter", "ctrl-r", "secondary-enter"). The word
    /// `secondary` is the platform's command key: ⌘ on macOS, Ctrl elsewhere,
    /// as the app's bindings resolve it. Text GPUI can't parse is drawn as
    /// it is, so a typo never draws nothing.
    #[track_caller]
    pub fn chord(chord: &'static str) -> Self {
        let (secondary, rest) = match chord.strip_prefix("secondary-") {
            Some(rest) => (true, rest),
            None => (false, chord),
        };
        match Keystroke::parse(rest) {
            Ok(mut keystroke) => {
                if secondary {
                    if cfg!(target_os = "macos") {
                        keystroke.modifiers.platform = true;
                    } else {
                        keystroke.modifiers.control = true;
                    }
                }
                Self::text(Kbd::format(&keystroke))
            }
            Err(_) => Self::text(chord.to_string()),
        }
    }

    /// What the cap reads, as drawn: for a row that says its shortcut.
    pub(crate) fn words(&self) -> &SharedString {
        &self.text
    }

    /// Literal text on the cap: "↑↓", "esc", a prefix.
    #[track_caller]
    pub fn text(text: impl Into<SharedString>) -> Self {
        Self { text: text.into(), plain: false, at: std::panic::Location::caller() }
    }

    /// The first key binding the window holds for an action (in a key
    /// context, if given), or `None` while it is unbound.
    #[track_caller]
    pub fn for_action(action: &dyn Action, context: Option<&str>, window: &Window) -> Option<Self> {
        let binding = match context.and_then(|c| KeyContext::parse(c).ok()) {
            Some(context) => window.highest_precedence_binding_for_action_in_context(action, context),
            None => window.highest_precedence_binding_for_action(action),
        }?;
        let key = binding.keystrokes().first()?;
        let keystroke = Keystroke { modifiers: *key.modifiers(), key: key.key().into(), key_char: None };
        Some(Self::text(Kbd::format(&keystroke)))
    }

    /// The keys as quiet text with no cap, for inside a button.
    pub fn plain(mut self) -> Self {
        self.plain = true;
        self
    }
}

impl RenderOnce for Keycap {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let plain = self.plain;
        div()
            .flex_none()
            .text_xs()
            .text_color(theme.muted_foreground)
            .line_height(relative(1.))
            .when(!plain, |cap| {
                cap.px_1().py_0p5().min_w_5().text_center().rounded(theme.radius * 0.5).border_1().border_color(theme.border).bg(theme.background)
            })
            .child(words(self.text.clone()).id(SharedString::from(format!("keycap-{}-{}:{}", self.text, self.at.file(), self.at.line()))))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::h_flex;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{InteractiveElement as _, TestAppContext, TestSupportExt as _};

    use super::*;
    use crate::system::harness;

    /// A chord is drawn as this platform writes it (the secondary key is ⌘
    /// on macOS, Ctrl elsewhere), literal text as given; the plain form
    /// draws the same words with no cap, so it is narrower.
    #[gpui_kit::test]
    fn a_chord_or_text_is_a_cap_and_plain_drops_the_cap(cx: &mut TestAppContext) {
        harness::setup(cx);
        let window = harness::mount(cx, |_, _| {
            let boxed = |id: &'static str, cap: Keycap| gpui_kit::div().id(id).test_support().child(cap);
            h_flex()
                .child(boxed("cap-secondary", Keycap::chord("secondary-enter")))
                .child(boxed("cap-plain", Keycap::chord("secondary-enter").plain()))
                .child(boxed("cap-text", Keycap::text("↑↓")))
                .child(boxed("cap-esc", Keycap::chord("escape")))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let words = harness::labels(window);
            let secondary = if cfg!(target_os = "macos") { "⌘⏎" } else { "Ctrl+Enter" };
            assert_eq!(words.iter().filter(|w| *w == secondary).count(), 2, "{words:?}");
            assert!(words.contains(&"↑↓".to_string()), "{words:?}");
            assert!(words.contains(&(if cfg!(target_os = "macos") { "⎋" } else { "Esc" }).to_string()), "{words:?}");
            assert!(window.find("cap-plain").bounds().size.width < window.find("cap-secondary").bounds().size.width, "no cap, no padding");
        });
    }
}
