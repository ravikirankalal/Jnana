//! ExactText: a text shown as it is, line by line in the code face, in a
//! quiet box (board "crash-reports", phase 27): a report exactly as it was
//! sent. A long text scrolls inside the box, which never takes more than
//! two fifths of the window, so what follows it stays in reach.
//!
//! Not here: a command to run elsewhere, with its copy button (`CopyLine`),
//! or a change shown line against line (`agent/`'s `LineDiff`).

use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use crate::system::words;

/// One text.
#[derive(IntoElement)]
pub struct ExactText {
    id: SharedString,
    text: SharedString,
}

impl ExactText {
    /// Line `i` is `{id}-{i}`.
    pub fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self { id: id.into(), text: text.into() }
    }
}

impl RenderOnce for ExactText {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let id = self.id;
        let lines = self
            .text
            .lines()
            .enumerate()
            .map(|(i, line)| words(line.to_string()).id(SharedString::from(format!("{id}-{i}"))))
            .collect::<Vec<_>>();
        v_flex()
            .id(id.clone())
            .role(Role::Group)
            .test_support()
            .w_full()
            .min_w_0()
            .max_h(window.viewport_size().height * 0.4)
            .overflow_y_scroll()
            .p_3()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted)
            .text_xs()
            .text_color(theme.foreground)
            .font_family(theme.mono_font_family.clone())
            .children(lines)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn every_line_is_shown_as_written(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| ExactText::new("text", "{\n  \"a\": 1\n}").into_any_element());
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("text").is_some());
            assert_eq!(harness::labels(window), ["{", "  \"a\": 1", "}"]);
        });
    }
}
