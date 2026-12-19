//! StatusDot: an 8 px state mark, filled or a ring (canvas component
//! StatusDot). A ring is a state that isn't live (Idle, Left). Always next
//! to words: the dot never carries a state alone.

use gpui_kit::{App, Hsla, IntoElement, RenderOnce, Styled as _, Window, div, prelude::FluentBuilder as _};

use crate::system::Tone;

#[derive(IntoElement)]
pub struct StatusDot {
    tone: Tone,
    ring: bool,
}

impl StatusDot {
    pub fn new(tone: Tone) -> Self {
        Self { tone, ring: false }
    }

    /// A ring instead of a filled dot: a state that isn't live.
    pub fn ring(mut self) -> Self {
        self.ring = true;
        self
    }

    /// The dot's colour and whether it is a ring.
    pub(crate) fn look(&self, cx: &App) -> (Hsla, bool) {
        (self.tone.fg(cx), self.ring)
    }
}

impl RenderOnce for StatusDot {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (color, ring) = self.look(cx);
        div().flex_none().size_2().rounded_full().map(|d| if ring { d.border_1().border_color(color) } else { d.bg(color) })
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{ParentElement as _, TestAppContext};

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn a_dot_takes_its_tones_colour_and_a_ring_is_hollow(cx: &mut TestAppContext) {
        harness::setup(cx);
        cx.update(|cx| {
            assert_eq!(StatusDot::new(Tone::Success).look(cx), (Tone::Success.fg(cx), false));
            assert_eq!(StatusDot::new(Tone::Warning).ring().look(cx), (Tone::Warning.fg(cx), true));
        });
        // It draws in a window.
        let window = harness::mount(cx, |_, _| gpui_kit::div().child(StatusDot::new(Tone::Muted).ring()).into_any_element());
        harness::look(cx, window, |_, _| {});
    }
}
