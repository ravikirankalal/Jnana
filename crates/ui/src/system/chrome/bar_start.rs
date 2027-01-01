//! BarStart: what stands in the title bar before its tabs (board
//! "tabs-from-panel"): the room of the window's own buttons, then the few
//! controls that belong to the window (the sidebar toggle, Back, Forward).
//! Over an open left panel it is exactly as wide as what lies under it, and
//! ends in the panel's own border line, carried up through the bar: the tabs
//! start where the documents do. With no panel it is as wide as its controls.
//!
//! The controls never move with the panel: they keep their place at the
//! window's edge, and the rest is empty bar, which drags the window.
//!
//! Not here: the tabs and the bar's right end (the workspace's tab row), the
//! line under the bar and its height (the kit's `TitleBar`), where the
//! panel's line is now (the split that is dragged) and what the controls do.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px};

use crate::system::IconButton;

/// What macOS's three window buttons take at the bar's start: bar geometry,
/// the kit's own inset.
const WINDOW_BUTTONS: Pixels = px(80.);
/// The panel's border line: the hairline its resize handle draws, which is
/// the first pixel past the panel.
const LINE: Pixels = px(1.);

#[derive(IntoElement)]
pub struct BarStart {
    id: SharedString,
    window_buttons: bool,
    panel_line: Option<Pixels>,
    controls: Vec<IconButton>,
}

impl BarStart {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), window_buttons: false, panel_line: None, controls: Vec::new() }
    }

    /// The window's own buttons stand here (macOS, not in full screen). With
    /// none, the first control stands on the rail's centre line.
    pub fn window_buttons(mut self, here: bool) -> Self {
        self.window_buttons = here;
        self
    }

    /// The left panel is open and its border line stands here, from the
    /// window's left edge: measured, never chosen. `None`: no panel.
    pub fn panel_line(mut self, at: Option<Pixels>) -> Self {
        self.panel_line = at;
        self
    }

    /// One of the window's controls, after the ones before it.
    pub fn control(mut self, button: IconButton) -> Self {
        self.controls.push(button);
        self
    }
}

impl RenderOnce for BarStart {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let line = cx.theme().border;
        let mut controls = self.controls.into_iter();
        let first = controls.next();
        h_flex()
            .id(self.id)
            .test_support()
            .flex_none()
            .h_full()
            .items_center()
            .gap_0p5()
            .map(|start| {
                if self.window_buttons {
                    start.pl(WINDOW_BUTTONS).children(first)
                } else {
                    start.child(h_flex().flex_none().w(crate::RAIL_WIDTH).justify_center().children(first))
                }
            })
            .children(controls)
            .map(|start| match self.panel_line {
                // The line is this piece's last pixel, inside its width.
                Some(at) => start.w(at + LINE).border_r_1().border_color(line),
                None => start.child(div().flex_none().w_1p5()),
            })
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Bounds, TestAppContext};

    use super::*;
    use crate::AppIcon;
    use crate::system::harness;

    /// Where the bar's pieces stand: the toggle, Forward and what follows.
    fn places(cx: &mut TestAppContext, window_buttons: bool, line: Option<f32>) -> [Bounds<Pixels>; 3] {
        let window = harness::mount_sized(cx, 900., 60., move |_, _| {
            h_flex()
                .w_full()
                .h(crate::TITLE_BAR_HEIGHT)
                .child(
                    BarStart::new("start")
                        .window_buttons(window_buttons)
                        .panel_line(line.map(px))
                        .control(IconButton::in_title_bar("toggle", AppIcon::Sidebar, "Hide sidebar"))
                        .control(IconButton::in_title_bar("back", AppIcon::Back, "Back"))
                        .control(IconButton::in_title_bar("forward", AppIcon::Forward, "Forward")),
                )
                .child(div().id("tabs").test_support().flex_1().h_full())
                .into_any_element()
        });
        harness::look(cx, window, |window, _| ["toggle", "forward", "tabs"].map(|id| window.find(id).bounds()))
    }

    #[gpui_kit::test]
    fn the_tabs_start_right_after_the_panels_line_at_any_width(cx: &mut TestAppContext) {
        let mut toggles = Vec::new();
        for line in [232., 291.5, 438.] {
            let [toggle, forward, tabs] = places(cx, true, Some(line));
            assert!((tabs.left() - px(line + 1.)).abs() <= px(0.5), "the line at {line}: the tabs start at {:?}", tabs.left());
            assert!(forward.right() < px(line), "the line at {line}: the controls end before it, at {:?}", forward.right());
            toggles.push(toggle.left());
        }
        assert!(toggles.iter().all(|x| *x == toggles[0]), "the controls stay where they are: {toggles:?}");
        assert!(toggles[0] >= WINDOW_BUTTONS, "clear of the window's buttons");
    }

    #[gpui_kit::test]
    fn with_no_panel_the_tabs_follow_the_controls(cx: &mut TestAppContext) {
        let [_, forward, tabs] = places(cx, true, None);
        let gap = tabs.left() - forward.right();
        assert!(gap > px(0.) && gap < px(16.), "right after Forward: {gap:?}");
    }

    #[gpui_kit::test]
    fn without_window_buttons_the_toggle_stands_over_the_rail(cx: &mut TestAppContext) {
        for line in [None, Some(291.)] {
            let [toggle, ..] = places(cx, false, line);
            let centre = toggle.left() + toggle.size.width / 2.;
            assert!((centre - crate::RAIL_WIDTH / 2.).abs() <= px(0.5), "on the rail's centre line: {centre:?}");
        }
    }
}
