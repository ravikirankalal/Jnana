//! ProgressBar: a thin bar that says work is under way (the UI refactor of
//! 19 Dec 2026, from the query and table tabs' "Running" bar): the kit's
//! Progress at its extra-small size, named for screen readers. With no
//! value it slides (how long is unknown); with one it fills to that share.
//!
//! Not here: where the bar sits (the owner lays it over its pane's top
//! edge), a spinner beside words (`Spinner`), or a step's state
//! (`StateMark`).

use std::time::Duration;

use gpui_kit::base::{Progress as BaseProgress, ProgressIndicator, ProgressTrack};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, Background, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, ease_in_out,
    prelude::FluentBuilder as _, px, relative,
};

use crate::system::ANIMATION_FPS;

/// The bar: indeterminate unless [`ProgressBar::value`] gives a share.
#[derive(IntoElement)]
pub struct ProgressBar {
    id: SharedString,
    label: SharedString,
    value: Option<f32>,
}

impl ProgressBar {
    /// `label` is what a screen reader says ("Running", "Scanning").
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), value: None }
    }

    /// How much is done, from 0 to 1: the bar fills to that share instead
    /// of sliding.
    pub fn value(mut self, fraction: f32) -> Self {
        self.value = Some(fraction.clamp(0., 1.));
        self
    }
}

impl RenderOnce for ProgressBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        match self.value {
            None => sliding(self.id, self.label, cx),
            Some(fraction) => Progress::new(self.id).xsmall().accessibility_label(self.label).value(fraction * 100.).into_any_element(),
        }
    }
}

/// The kit's indeterminate bar at its extra-small size, drawn here because
/// the kit's repeats at every screen frame.
fn sliding(id: SharedString, label: SharedString, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let bg: Background = theme.tokens.progress_bar.into();
    let radius = if theme.radius.is_zero() { px(0.) } else { px(2.) };
    let indicator = ProgressIndicator::new().absolute().top_0().left_0().h_full().bg(bg).rounded(radius);
    let indicator = if cx.reduce_motion() {
        indicator.left(relative(0.325)).right(relative(0.325)).into_any_element()
    } else {
        let slide = Animation::new(Duration::from_secs(1)).repeat().with_max_fps(ANIMATION_FPS);
        indicator
            .with_animation("progress-loading", slide, |bar, delta| {
                let start = relative(ease_in_out(((delta - 0.5) / 0.5).clamp(0., 1.)));
                let end = relative(ease_in_out(1.0 - delta));
                bar.when(delta > 0.5, |bar| bar.left(start)).right(end)
            })
            .into_any_element()
    };
    BaseProgress::new(id)
        .indeterminate(true)
        .accessibility_label(label)
        .w_full()
        .relative()
        .h(px(4.))
        .rounded(radius)
        .child(ProgressTrack::new().absolute().size_full().bg(bg.opacity(0.2)).rounded(radius))
        .child(indicator)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{ParentElement as _, TestAppContext};

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn a_bar_is_named_for_what_is_under_way(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::div()
                .child(ProgressBar::new("run-progress", "Running"))
                .child(ProgressBar::new("load-progress", "Loading").value(0.5))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("run-progress").label(), Some("Running"));
            assert_eq!(window.find("load-progress").label(), Some("Loading"));
        });
    }
}
