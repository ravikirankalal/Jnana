//! AgentMark: an agent's initials in the one agent colour (canvas
//! component AgentMark): "CC" for Claude Code, "Cx" for Codex. Agents are
//! told apart by their initials, not by a second colour.

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    App, FontWeight, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    InteractiveElement as _, rems,
};
use gpui_kit::base::TestSupportExt as _;

use super::{Tone, words};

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

/// The first letter of each of the first two words (Claude Code → CC), or
/// the first two letters of a one-word name (Codex → Co).
pub(crate) fn initials(agent: &str) -> String {
    let mut words = agent.split_whitespace();
    let first: Vec<char> = words.next().unwrap_or_default().chars().collect();
    match words.next().and_then(|w| w.chars().next()) {
        Some(second) => first.first().into_iter().chain(Some(&second)).flat_map(|c| c.to_uppercase()).collect(),
        None => {
            let head: String = first.first().into_iter().flat_map(|c| c.to_uppercase()).collect();
            let tail: String = first.get(1).into_iter().flat_map(|c| c.to_lowercase()).collect();
            head + &tail
        }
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
            .rounded(theme.radius * 0.5)
            .border_1()
            .border_color(Tone::Agent.line(cx))
            .bg(theme.sidebar)
            // 8.5 px initials: the mark is a 16 px glyph, not a line of text.
            .child(words(initials(&self.agent)).id(SharedString::from(format!("{}-initials", self.id))).text_size(rems(0.5667)).line_height(rems(1.)).font_weight(FontWeight::SEMIBOLD).text_color(Tone::Agent.fg(cx)))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[test]
    fn initials_tell_agents_apart() {
        assert_eq!(initials("Claude Code"), "CC");
        // As the canvas component computes it (its notes say "Cx").
        assert_eq!(initials("Codex"), "Co");
        assert_eq!(initials("gemini cli tool"), "GC");
        assert_eq!(initials("X"), "X");
        assert_eq!(initials(""), "");
    }

    #[gpui_kit::test]
    fn it_is_an_image_named_for_its_agent(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| AgentMark::new("head-mark", "Claude Code").into_any_element());
        harness::look(cx, window, |window, _| {
            let mark = window.find("head-mark");
            assert_eq!(mark.label(), Some("Claude Code"));
            assert_eq!(mark.role(), Some(Role::Image));
            assert_eq!(harness::labels(window), ["CC"]);
        });
    }
}
