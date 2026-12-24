//! SavedMark: what a grid draws for changes committed in the edit session
//! still open (board `saved-rows`). The colour is the kind of change, as
//! before the Commit (edit warning, add success, delete danger); the tick
//! says committed. An edited cell has the tick beside its value and no fill;
//! an added or deleted row has it by the row number; a row with a committed
//! edit has a 2 px bar at its left edge, so it is found when that cell is
//! scrolled away.
//!
//! No fill is the point: a change not yet committed is a filled cell without a
//! tick, a committed one an empty cell with one, which holds without telling
//! amber apart. The name is from when these rows were "saved".
//!
//! Not here: the looks of uncommitted changes (`EditLook`), find and the
//! agent's bar (the grid's own), and which cells and rows were committed (the
//! grid).

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::AppIcon;
use crate::system::{Tone, words};

enum Part {
    Bar,
    Cell { value: AnyElement, numeric: bool },
    Number { row: usize, deleted: bool },
}

#[derive(IntoElement)]
pub struct SavedMark {
    id: SharedString,
    part: Part,
}

impl SavedMark {
    /// The bar down the left edge of a row with a committed edit. Its parent
    /// is positioned.
    pub fn bar(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), part: Part::Bar }
    }

    /// A committed edit: the cell showing `value`, filling its positioned parent.
    /// The tick stands after the value; a value too long is cut before it.
    /// Parts: `{id}-value`, `{id}-tick`.
    pub fn cell(id: impl Into<SharedString>, value: impl IntoElement) -> Self {
        Self { id: id.into(), part: Part::Cell { value: value.into_any_element(), numeric: false } }
    }

    /// The number column of a row the Commit added.
    pub fn added(id: impl Into<SharedString>, row: usize) -> Self {
        Self { id: id.into(), part: Part::Number { row, deleted: false } }
    }

    /// The number column of a row the Commit deleted.
    pub fn deleted(id: impl Into<SharedString>, row: usize) -> Self {
        Self { id: id.into(), part: Part::Number { row, deleted: true } }
    }

    /// A cell holding a number: its value is at the right, the tick before it.
    pub fn numeric(mut self) -> Self {
        if let Part::Cell { numeric, .. } = &mut self.part {
            *numeric = true;
        }
        self
    }
}

impl RenderOnce for SavedMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let tick = |tone: Tone, cx: &App| div().flex_none().text_color(tone.fg(cx)).child(Icon::new(AppIcon::Success).xsmall());
        match self.part {
            Part::Bar => div()
                .id(id)
                .test_support()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .w(px(2.))
                .bg(Tone::Warning.fg(cx))
                .into_any_element(),
            Part::Cell { value, numeric } => {
                let tick = tick(Tone::Warning, cx).id(SharedString::from(format!("{id}-tick"))).test_support().aria_label("committed edit");
                let value = div()
                    .id(SharedString::from(format!("{id}-value")))
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(numeric, |value| value.text_right())
                    .child(value);
                let (before, after) = if numeric { (Some(tick), None) } else { (None, Some(tick)) };
                h_flex()
                    .id(id)
                    .test_support()
                    .absolute()
                    .inset_0()
                    .px_2()
                    .gap_1()
                    .items_center()
                    .children(before)
                    .child(value)
                    .children(after)
                    .into_any_element()
            }
            Part::Number { row, deleted } => {
                let (tone, kind) = if deleted { (Tone::Danger, "deleted") } else { (Tone::Success, "added") };
                h_flex()
                    .id(id)
                    .test_support()
                    .aria_label(format!("Row {row}, {kind}"))
                    .gap_0p5()
                    .items_center()
                    .child(tick(tone, cx))
                    .child(
                        div()
                            .when(deleted, |n| n.line_through().text_color(cx.theme().muted_foreground))
                            .child(words(row.to_string())),
                    )
                    .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::v_flex;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, rems};

    use super::*;
    use crate::system::harness;

    /// The tick is beside the value, never over it, on the free side; the
    /// marks name the kind of change.
    #[gpui_kit::test]
    fn it_marks_committed_cells_and_rows_by_shape_as_well_as_colour(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 300., 140., |_, _| {
            let boxed = || div().relative().w(px(90.)).h(rems(1.4));
            v_flex()
                .child(boxed().child(SavedMark::cell("text", "gift wrap, leave at the door")))
                .child(boxed().child(SavedMark::cell("number", "1234567890.00").numeric()))
                .child(boxed().child(SavedMark::bar("bar")))
                .child(SavedMark::added("new", 10))
                .child(SavedMark::deleted("gone", 6))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let bounds = |id: &'static str| window.find(id).bounds();
            assert!(bounds("text-value").right() <= bounds("text-tick").left(), "cut before the tick");
            assert!(bounds("text-tick").right() <= bounds("text").right(), "the tick stays in the cell");
            assert!(bounds("number-tick").right() <= bounds("number-value").left(), "before a number");
            assert_eq!(window.find("text-tick").label(), Some("committed edit"));
            assert_eq!(bounds("bar").size.width, px(2.));
            assert_eq!(window.find("new").label(), Some("Row 10, added"));
            assert_eq!(window.find("gone").label(), Some("Row 6, deleted"));
        });
    }
}
