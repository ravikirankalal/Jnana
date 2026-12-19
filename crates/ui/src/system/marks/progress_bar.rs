//! ProgressBar: a thin bar that says work is under way (the UI refactor of
//! 19 Dec 2026, from the query and table tabs' "Running" bar): the kit's
//! Progress at its extra-small size, named for screen readers. With no
//! value it slides (how long is unknown); with one it fills to that share.
//!
//! Not here: where the bar sits (the owner lays it over its pane's top
//! edge), a spinner beside words (the kit's Spinner), or a step's state
//! (`StateMark`).

use gpui_kit::component::Sizable as _;
use gpui_kit::component::progress::Progress;
use gpui_kit::{App, IntoElement, RenderOnce, SharedString, Window};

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
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let bar = Progress::new(self.id).xsmall().accessibility_label(self.label);
        match self.value {
            None => bar.loading(true),
            Some(fraction) => bar.value(fraction * 100.),
        }
    }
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
