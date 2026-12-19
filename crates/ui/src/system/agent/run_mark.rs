//! RunMark: a code run in miniature (canvas component RunMark, phase 17):
//! the step rail's run band as a 12 × 6 pill in its tone, filled while the
//! run lives, a ring once it has ended.
//!
//! | State | Tone |
//! | --- | --- |
//! | running | Agent |
//! | waiting for you | Warning |
//! | completed (ended) | Success |
//! | stopped or released (ended) | Muted |
//! | stopped at a limit (ended) | Warning |
//! | error (ended) | Danger |

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::{
    AbsoluteLength, App, InteractiveElement as _, IntoElement, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, rems,
};

use crate::system::Tone;

#[derive(IntoElement)]
pub struct RunMark {
    id: SharedString,
    tone: Tone,
    ended: bool,
}

/// 12 × 6 px, its ring 1.5 px.
const WIDTH: f32 = 0.8;
const HEIGHT: f32 = 0.4;
const RING: f32 = 0.1;

impl RunMark {
    pub fn new(id: impl Into<SharedString>, tone: Tone) -> Self {
        Self { id: id.into(), tone, ended: false }
    }

    /// The run has ended: a ring, not a fill.
    pub fn ended(mut self, ended: bool) -> Self {
        self.ended = ended;
        self
    }

    /// What a screen reader hears.
    pub fn spoken(&self) -> &'static str {
        if self.ended { "Code run, ended" } else { "Code run, live" }
    }
}

impl RenderOnce for RunMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let fg = self.tone.fg(cx);
        div()
            .id(self.id.clone())
            .role(Role::Image)
            .aria_label(SharedString::from(self.spoken()))
            .test_support()
            .flex_none()
            .w(rems(WIDTH))
            .h(rems(HEIGHT))
            .rounded_full()
            .map(|mut d| {
                if self.ended {
                    let ring: AbsoluteLength = rems(RING).into();
                    let widths = &mut d.style().border_widths;
                    (widths.top, widths.right, widths.bottom, widths.left) = (Some(ring), Some(ring), Some(ring), Some(ring));
                    d.border_color(fg)
                } else {
                    d.bg(fg)
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn it_says_whether_the_run_lives(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            use gpui_kit::ParentElement as _;
            div().child(RunMark::new("live", Tone::Agent)).child(RunMark::new("over", Tone::Success).ended(true)).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("live").label(), Some("Code run, live"));
            assert_eq!(window.find("over").label(), Some("Code run, ended"));
            assert_eq!(window.find("live").role(), Some(Role::Image));
            let size = window.find("live").bounds().size;
            assert_eq!(size.width, size.height * 2., "a 12 × 6 pill");
        });
    }
}
