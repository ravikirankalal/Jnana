//! AgentMark and YouMark: who ran it, as a bare glyph (phase 21 canvas, GL
//! board, the user's rule): no box, badge, border or fill behind it. An
//! agent is the sparkles glyph in the one agent colour (`Accent::Agent`,
//! violet), the user a person glyph in `Accent::You` (emerald); the name
//! beside the mark tells agents apart.
//! Both default to 16 px and follow the icons around them with
//! `.xsmall()` (12) or `.small()` (14).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Size, Sizable, h_flex};
use gpui_kit::{App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window};

use crate::system::Tone;
use crate::AppIcon;

/// The glyph's cell, as big as the glyph: 12, 14 or 16 px.
fn cell(size: Size) -> gpui_kit::Div {
    let d = h_flex().flex_none().justify_center().items_center();
    match size {
        Size::XSmall => d.size_3(),
        Size::Small => d.size_3p5(),
        Size::Size(px) => d.size(px),
        _ => d.size_4(),
    }
}

#[derive(IntoElement)]
pub struct AgentMark {
    id: SharedString,
    agent: SharedString,
    size: Size,
    muted: bool,
}

impl AgentMark {
    /// In the muted icon ink: no agent is live here (it left, or none is
    /// here; board AG, AGL3 and AGL8). Violet marks only a live agent.
    pub fn muted(mut self) -> Self {
        self.muted = true;
        self
    }

    /// `id` is unique per mark: its owner's id with a suffix (RailHead,
    /// EventRow and Legend derive it), never the agent's name alone, which
    /// two heads of one agent share.
    pub fn new(id: impl Into<SharedString>, agent: impl Into<SharedString>) -> Self {
        Self { id: id.into(), agent: agent.into(), size: Size::Medium, muted: false }
    }
}

impl Sizable for AgentMark {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
}

impl RenderOnce for AgentMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        // The bare bot glyph in the agent's violet: no square, border or fill.
        h_flex()
            .id(self.id.clone())
            .role(Role::Image)
            .aria_label(self.agent.clone())
            .test_support()
            .flex_none()
            .child(cell(self.size).child(Icon::new(AppIcon::Agent).with_size(self.size).text_color(if self.muted { cx.theme().muted_foreground } else { Tone::Agent.fg(cx) })))
    }
}

/// The user's mark: the bare person glyph in `Accent::You` (emerald).
#[derive(IntoElement)]
pub struct YouMark {
    id: SharedString,
    size: Size,
}

impl YouMark {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), size: Size::Medium }
    }
}

impl Sizable for YouMark {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
}

impl RenderOnce for YouMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let ink = crate::Accent::You.color(cx);
        h_flex()
            .id(self.id.clone())
            .role(Role::Image)
            .aria_label("You")
            .test_support()
            .flex_none()
            .child(cell(self.size).child(Icon::new(AppIcon::You).with_size(self.size).text_color(ink)))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px};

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

    /// The GL board: bare glyphs, as big as the icons around them (xsmall,
    /// small, medium: 0.75, 0.875 and 1 rem, so 12, 14 and 16 px at a 16 px
    /// rem and 11.25, 13.125 and 15 px at Jnana's 15 px base), the bot in
    /// violet and the person in emerald, so they tell apart by glyph and
    /// colour at every size, never by a box. Layout rounds to whole pixels.
    #[gpui_kit::test]
    fn both_marks_are_bare_glyphs_at_12_14_and_16(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            h_flex()
                .child(AgentMark::new("a12", "Claude Code").xsmall())
                .child(AgentMark::new("a14", "Claude Code").small())
                .child(AgentMark::new("a16", "Claude Code"))
                .child(YouMark::new("y12").xsmall())
                .child(YouMark::new("y14").small())
                .child(YouMark::new("y16"))
                .into_any_element()
        });
        harness::look(cx, window, |window, cx| {
            let rem = window.rem_size() / px(1.);
            for (id, side) in [("a12", 0.75), ("a14", 0.875), ("a16", 1.), ("y12", 0.75), ("y14", 0.875), ("y16", 1.)] {
                let b = window.find(id).bounds();
                let (w, h) = (b.size.width / px(1.), b.size.height / px(1.));
                let want = rem * side;
                assert!(
                    (w - want).abs() <= 0.5 && (h - want).abs() <= 0.5,
                    "{id}: the glyph's size ({want} px), no padding or badge; got {w} × {h}"
                );
            }
            assert_ne!(Tone::Agent.fg(cx), crate::Accent::You.color(cx), "violet agent, emerald person");
        });
    }
}
