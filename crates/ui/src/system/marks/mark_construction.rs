//! MarkConstruction: the Jnana mark drawn large under its construction
//! lines, to judge the drawing by eye: the three isometric axes, the cube's
//! hexagon, each row's edges carried across, and the face all three would
//! share if they were equal (board "rail-mark").
//!
//! Not here: the mark itself or which drawing it is (`BrandMark`,
//! `MarkLines`).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder, Pixels, Point, RenderOnce, SharedString, Styled as _,
    TestSupportExt as _, Window, canvas, div, point, px, rems,
};

use crate::mark_travel::row_edges;
use crate::{BrandMark, MarkLines};

/// Points in the drawing's own units: the asset's `viewBox` is
/// `37.933 24 180.133 208`.
type Pt = (f32, f32);

const BOX: (f32, f32, f32, f32) = (37.933, 24., 180.133, 208.);
/// The hexagon, clockwise from the top.
const HEXAGON: [Pt; 6] = [(128., 24.), (218.067, 76.), (218.067, 180.), (128., 232.), (37.933, 180.), (37.933, 76.)];
/// The face all three share when they are equal: the top, the left, the right.
const EQUAL_FACES: [[Pt; 4]; 3] = [
    [(128., 27.46), (209.82, 74.70), (128., 121.94), (46.18, 74.70)],
    [(40.93, 83.79), (122.75, 131.03), (122.75, 225.50), (40.93, 178.27)],
    [(215.07, 83.79), (133.25, 131.03), (133.25, 225.50), (215.07, 178.27)],
];

#[derive(IntoElement)]
pub struct MarkConstruction {
    id: SharedString,
    lines: MarkLines,
}

impl MarkConstruction {
    pub fn new(id: impl Into<SharedString>, lines: MarkLines) -> Self {
        Self { id: id.into(), lines }
    }
}

impl RenderOnce for MarkConstruction {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let rem = window.rem_size();
        let (height, margin) = (rems(20.).to_pixels(rem), rems(1.5).to_pixels(rem));
        let scale = f32::from(height) / BOX.3;
        let width = px(BOX.2 * scale);
        let lines = self.lines;
        let guides = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let origin = point(bounds.origin.x + margin, bounds.origin.y + margin);
                let at = |p: Pt| -> Point<Pixels> { point(origin.x + px((p.0 - BOX.0) * scale), origin.y + px((p.1 - BOX.1) * scale)) };
                let mut stroke = |from: Pt, to: Pt, color| {
                    let mut path = PathBuilder::stroke(px(1.));
                    path.move_to(at(from));
                    path.line_to(at(to));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                };
                let (grid, face) = (cx.theme().muted_foreground.opacity(0.55), cx.theme().warning);
                // The axes, through the centre and past the hexagon.
                for (dx, dy) in [(0., 1.), (0.866, 0.5), (0.866, -0.5)] {
                    stroke((128. - dx * 112., 128. - dy * 112.), (128. + dx * 112., 128. + dy * 112.), grid);
                }
                for i in 0..6 {
                    stroke(HEXAGON[i], HEXAGON[(i + 1) % 6], grid);
                }
                // Each row edge, carried across both sides along its slope.
                for y in row_edges(lines) {
                    let slope = |x: f32| y + (x - 40.93) * 0.577_35;
                    stroke((37.933, slope(37.933)), (128., slope(128.)), grid);
                    stroke((218.067, slope(37.933)), (128., slope(128.)), grid);
                }
                for corners in EQUAL_FACES {
                    for i in 0..4 {
                        stroke(corners[i], corners[(i + 1) % 4], face);
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        let mark = BrandMark::new(SharedString::from(format!("{}-mark", self.id)), height).lines(lines);
        div()
            .id(self.id)
            .test_support()
            .flex_none()
            .relative()
            .w(width + margin * 2.)
            .h(height + margin * 2.)
            .child(div().absolute().top(margin).left(margin).child(mark))
            .child(guides)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// The mark sits inside the construction's margin, large and whole.
    #[gpui_kit::test]
    fn the_mark_is_drawn_large_inside_its_guides(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| MarkConstruction::new("plan", MarkLines::Even).into_any_element());
        harness::look(cx, window, |window, _| {
            let (frame, mark) = (window.find("plan").bounds(), window.find("plan-mark").bounds());
            assert!(mark.size.height >= px(250.), "large enough to judge: {mark:?}");
            assert!(mark.left() > frame.left() && mark.right() < frame.right() && mark.top() > frame.top() && mark.bottom() < frame.bottom());
        });
    }
}
