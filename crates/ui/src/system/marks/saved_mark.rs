//! SavedMark: what a grid draws on a row that was saved in the edit session
//! still open (board `saved-rows`): the 2 px bar at the row's left edge, the
//! soft tint behind a changed cell (or a fainter one behind the whole row),
//! and the row's number with a tick, so it isn't said by colour alone.
//!
//! Success green, and always weaker than a new unsaved row's green: saved
//! never reads as waiting.
//!
//! Not here: the unsaved, deleted and agent looks (the grid's own), and
//! which rows were saved (the grid).

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use crate::AppIcon;
use crate::system::{Tone, words};
use crate::system::tone::Strength;

enum Part {
    Bar,
    Cell,
    Row,
    Number(usize),
}

#[derive(IntoElement)]
pub struct SavedMark {
    id: SharedString,
    part: Part,
}

impl SavedMark {
    /// The bar down the row's left edge. Its parent is positioned.
    pub fn bar(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), part: Part::Bar }
    }

    /// The tint behind a changed cell, filling its positioned parent; draw it
    /// before the cell's words.
    pub fn cell(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), part: Part::Cell }
    }

    /// The fainter tint behind a whole saved row, filling its parent.
    pub fn row(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), part: Part::Row }
    }

    /// The row's number with a tick, in the number column.
    pub fn number(id: impl Into<SharedString>, row: usize) -> Self {
        Self { id: id.into(), part: Part::Number(row) }
    }
}

impl RenderOnce for SavedMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let success = Tone::Success.fg(cx);
        let faint = Strength::Faint.alpha(cx.theme());
        match self.part {
            Part::Number(row) => h_flex()
                .id(self.id)
                .test_support()
                .aria_label(format!("Row {row}, saved"))
                .gap_0p5()
                .items_center()
                .text_color(success)
                .child(Icon::new(AppIcon::Success).xsmall())
                .child(words(row.to_string()))
                .into_any_element(),
            part => div()
                .id(self.id)
                .test_support()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .when(matches!(part, Part::Bar), |mark| mark.w(px(2.)).bg(success))
                .when(matches!(part, Part::Cell), |mark| mark.right_0().bg(success.opacity(faint)))
                .when(matches!(part, Part::Row), |mark| mark.right_0().bg(success.opacity(faint * 0.6)))
                .into_any_element(),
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

    /// The bar is a 2 px edge, the tints fill their row, and the number says
    /// "saved" to a screen reader.
    #[gpui_kit::test]
    fn it_marks_a_saved_row_by_shape_as_well_as_colour(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 300., 100., |_, _| {
            v_flex()
                .child(div().relative().w(px(200.)).h(rems(1.4)).child(SavedMark::bar("bar")).child(SavedMark::cell("cell")))
                .child(div().relative().w(px(200.)).h(rems(1.4)).child(SavedMark::row("row")).child(SavedMark::number("number", 7)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("bar").bounds().size.width, px(2.));
            assert_eq!(window.find("cell").bounds().size.width, px(200.));
            assert_eq!(window.find("row").bounds().size.width, px(200.));
            assert_eq!(window.find("number").label(), Some("Row 7, saved"));
        });
    }
}
