//! Agent status and Release (Phase 14, canvas agent-status, approved
//! 9 Dec 2026): the pieces every surface draws the same way. The app
//! works out the status; the terminal and query tab strips show its chip
//! and offer "Release connection…" in their ⋯ menu.
//!
//! One dot per state, so status never rests on colour alone:
//!
//! | State | Dot | Colour |
//! | --- | --- | --- |
//! | Working | filled | primary |
//! | Active | filled | success |
//! | Waiting for you | filled | warning |
//! | Idle | ring | muted |
//! | Left but holding | ring | warning |

use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{AnyElement, App, ClickEvent, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div, rems};

/// Release's one icon, everywhere it appears (hold line, confirmation, ⋯
/// menu): Unplug, the opposite of the rail's Plug (Connections). Through
/// [`crate::AppIcon`], which bundles it (the kit's IconName::Unplug alone
/// drew an empty square: live retest 4).
pub const RELEASE_ICON: crate::AppIcon = crate::AppIcon::Release;

/// The ⋯ menu row's words.
pub const RELEASE_MENU_LABEL: &str = "Release connection…";

/// Where an agent's session stands, for its dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentTone {
    /// A step runs now.
    Working,
    /// Within 60 s of its last step.
    Active,
    /// A question, card or Commit of its waits for the user.
    Waiting,
    /// No step for 60 s or more.
    Idle,
    /// Its client left; it still holds the connection until its grace ends.
    Left,
    /// What it just did didn't all succeed: never drawn as a success.
    Trouble,
}

impl AgentTone {
    /// The dot's colour and whether it is a ring.
    pub fn dot(self, cx: &App) -> (Hsla, bool) {
        let theme = cx.theme();
        match self {
            AgentTone::Working => (theme.primary, false),
            AgentTone::Active => (theme.success, false),
            AgentTone::Waiting => (theme.warning, false),
            AgentTone::Idle => (theme.muted_foreground, true),
            AgentTone::Left => (theme.warning, true),
            AgentTone::Trouble => (theme.warning, false),
        }
    }
}

/// The strip's state chip: "Working · step 21", "Active · 4 s ago",
/// "Waiting for you", "Idle since 15:02", "Left · frees at 15:17".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentChip {
    pub tone: AgentTone,
    pub text: SharedString,
}

/// A state dot of `size` (rems): filled, or a 1 px ring.
pub fn agent_dot(tone: AgentTone, size: f32, cx: &App) -> AnyElement {
    // ST22: working is the one spinner, waiting the two still bars.
    match tone {
        AgentTone::Working => return crate::StateMark::new(crate::MarkKind::Running).tight().into_any_element(),
        AgentTone::Waiting => return crate::StateMark::new(crate::MarkKind::Waiting).tight().into_any_element(),
        // Its own icon, so it never reads as the success dot.
        AgentTone::Trouble => {
            return div()
                .id("agent-trouble")
                .test_support()
                .flex_none()
                .child(Icon::new(crate::AppIcon::Warning).xsmall().text_color(cx.theme().warning))
                .into_any_element();
        }
        _ => {}
    }
    let (color, ring) = tone.dot(cx);
    let dot = div().flex_none().size(rems(size)).rounded_full();
    if ring { dot.border_1().border_color(color) } else { dot.bg(color) }.into_any_element()
}

/// The chip as the strips draw it: a 6 px dot and the words on the
/// accent's faint tint, 22 px high, never wrapping.
pub fn agent_chip(chip: &AgentChip, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .flex_none()
        .h(rems(1.375))
        .px_2()
        .gap(rems(0.375))
        .rounded(theme.radius)
        .bg(if chip.tone == AgentTone::Trouble { theme.warning.opacity(0.14) } else { theme.primary.opacity(0.12) })
        .text_xs()
        .text_color(theme.foreground)
        .whitespace_nowrap()
        .child(agent_dot(chip.tone, 0.375, cx))
        .child(chip.text.clone())
        .into_any_element()
}

/// The ⋯ menu's "Release connection…" row (after a separator): the Unplug
/// icon (in the kit's icon column) and the words in the danger colour: a
/// `MenuRow`. `on_click` asks for the confirmation; it never releases by
/// itself.
pub fn release_menu_item(on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, cx: &App) -> PopupMenuItem {
    crate::system::MenuRow::new("agent-menu-release", RELEASE_MENU_LABEL).icon(RELEASE_ICON).danger().on_click(on_click).into_item(cx)
}

/// The hold line's tooltip and the confirmation's title:
/// "Release Local Postgres from Claude Code".
pub fn release_tooltip(connection: &str, agent: &str) -> String {
    format!("Release {connection} from {agent}")
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    #[gpui_kit::test]
    fn a_troubled_chip_carries_the_warning_and_no_success_dot(cx: &mut TestAppContext) {
        let window = crate::system::harness::mount(cx, |_, cx| {
            super::agent_chip(&super::AgentChip { tone: super::AgentTone::Trouble, text: "Code run c1 completed with errors".into() }, cx)
        });
        crate::system::harness::look(cx, window, |window, _| assert!(window.try_find("agent-trouble").is_some()));
    }

    #[test]
    fn the_tooltip_names_the_connection_and_agent() {
        assert_eq!(super::release_tooltip("Local Postgres", "Claude Code"), "Release Local Postgres from Claude Code");
    }
}
