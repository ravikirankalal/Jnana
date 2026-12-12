//! AgentMark and YouMark: who ran it, as a 16 px badge (master terminal
//! canvas, phase 19). An agent is a bot face in the one agent colour, on a
//! square badge; the user is a person on a round, neutral badge. No letter
//! initials: the name beside the mark tells agents apart.

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{App, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, InteractiveElement as _};
use gpui_kit::base::TestSupportExt as _;

use super::Tone;
use crate::AppIcon;

#[derive(IntoElement)]
pub struct AgentMark {
    id: SharedString,
    agent: SharedString,
}

impl AgentMark {
    /// `id` is unique per mark: its owner's id with a suffix (RailHead,
    /// EventRow and Legend derive it), never the agent's name alone, which
    /// two heads of one agent share.
    pub fn new(id: impl Into<SharedString>, agent: impl Into<SharedString>) -> Self {
        Self { id: id.into(), agent: agent.into() }
    }
}

impl RenderOnce for AgentMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        h_flex()
            .id(self.id.clone())
            .role(Role::Image)
            .aria_label(self.agent.clone())
            .test_support()
            .flex_none()
            .size_4()
            .justify_center()
            .items_center()
            .rounded(theme.radius * 0.5)
            .border_1()
            .border_color(Tone::Agent.line(cx))
            .bg(Tone::Agent.faint(cx))
            .child(Icon::new(AppIcon::Agent).xsmall().text_color(Tone::Agent.fg(cx)))
    }
}

/// The user's mark: a person on a round badge in neutral ink.
#[derive(IntoElement)]
pub struct YouMark {
    id: SharedString,
}

impl YouMark {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into() }
    }
}

impl RenderOnce for YouMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        h_flex()
            .id(self.id.clone())
            .role(Role::Image)
            .aria_label("You")
            .test_support()
            .flex_none()
            .size_4()
            .justify_center()
            .items_center()
            .rounded_full()
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted)
            .child(Icon::new(AppIcon::You).xsmall().text_color(theme.foreground))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn it_is_an_image_named_for_its_agent_with_no_letters(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| AgentMark::new("head-mark", "Claude Code").into_any_element());
        harness::look(cx, window, |window, _| {
            let mark = window.find("head-mark");
            assert_eq!(mark.label(), Some("Claude Code"));
            assert_eq!(mark.role(), Some(Role::Image));
            assert!(harness::labels(window).is_empty(), "a bot face, not initials");
        });
    }

    #[gpui_kit::test]
    fn the_user_s_mark_is_named_you(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| YouMark::new("you-mark").into_any_element());
        harness::look(cx, window, |window, _| {
            let mark = window.find("you-mark");
            assert_eq!(mark.label(), Some("You"));
            assert_eq!(mark.role(), Some(Role::Image));
        });
    }
}
