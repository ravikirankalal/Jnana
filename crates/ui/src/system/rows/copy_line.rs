//! CopyLine: a command to run elsewhere, written in full in mono, with a
//! button that puts exactly those words on the clipboard (board
//! "app-update", phase 26: the install command when Jnana can't update
//! itself). After a copy the button says so. Another text to hand on exactly
//! (a key's fingerprint, board "ssh-new-server") says what it is (`what`).
//!
//! Not here: why the command is needed (the row or note that holds it), or
//! SQL (the editor and the grid have their own copy).

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    App, ClipboardItem, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, TestSupportExt as _, Window, div,
};

use crate::AppIcon;
use crate::system::{IconButton, words};

/// One command.
#[derive(IntoElement)]
pub struct CopyLine {
    id: SharedString,
    text: SharedString,
    what: SharedString,
}

impl CopyLine {
    /// `text` is shown and copied whole.
    pub fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self { id: id.into(), text: text.into(), what: "command".into() }
    }

    /// What the text is, for the button's name: "fingerprint". A command
    /// when nothing is said.
    pub fn what(mut self, what: impl Into<SharedString>) -> Self {
        self.what = what.into();
        self
    }
}

impl RenderOnce for CopyLine {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let copied = window.use_keyed_state(SharedString::from(format!("{id}-copied")), cx, |_, _| false);
        let done = *copied.read(cx);
        let theme = cx.theme();
        let text = self.text.clone();
        let button = IconButton::new(
            SharedString::from(format!("{id}-copy")),
            if done { AppIcon::Copied } else { AppIcon::Copy },
            if done { "Copied".to_string() } else { format!("Copy {}", self.what) },
        )
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
            copied.update(cx, |copied, cx| {
                *copied = true;
                cx.notify();
            });
        });
        h_flex()
            .id(id.clone())
            .test_support()
            .w_full()
            .items_start()
            .gap_2()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .bg(theme.muted)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(theme.foreground)
                    .child(words(self.text).id(SharedString::from(format!("{id}-text")))),
            )
            .child(button)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn it_copies_exactly_what_it_shows_and_says_so(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| CopyLine::new("cmd", "curl -fsSL https://example.test/install.sh | bash").into_any_element());
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["curl -fsSL https://example.test/install.sh | bash"]);
            assert_eq!(window.find("cmd-copy").label(), Some("Copy command"));
        });
        harness::act(cx, window, |window, cx| window.click("cmd-copy", cx));
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("curl -fsSL https://example.test/install.sh | bash"));
        harness::look(cx, window, |window, _| assert_eq!(window.find("cmd-copy").label(), Some("Copied")));
    }

    #[gpui_kit::test]
    fn its_button_names_what_it_copies(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| CopyLine::new("key", "SHA256:abc").what("fingerprint").into_any_element());
        harness::look(cx, window, |window, _| assert_eq!(window.find("key-copy").label(), Some("Copy fingerprint")));
    }
}
