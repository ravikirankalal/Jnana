//! MarkColumn: the 1 rem column a mark stands in (board "connections-rows",
//! 20 Dec 2026). Every mark of a list line (an engine, a table or view, a
//! folder) sits centred in one at the line's left, and the right-edge marks
//! (a state dot, a group's fold chevron) in one at its right, so marks of
//! different widths share one centre line and the names between them start
//! on one text line.
//!
//! Not here: the mark itself (an icon, a `StatusDot`: the caller's), the
//! row that holds the columns (`ListRow`, `GroupRow`) or the gap between a
//! column and the name (the row's).

use gpui_kit::{AnyElement, App, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div, rems};

/// One mark, centred in a column 1 rem wide.
#[derive(IntoElement)]
pub struct MarkColumn {
    content: AnyElement,
}

impl MarkColumn {
    /// `content` is the mark; an empty `div()` keeps the column's place for a
    /// line that has no mark there.
    pub fn new(content: impl IntoElement) -> Self {
        Self { content: content.into_any_element() }
    }
}

impl RenderOnce for MarkColumn {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().flex_none().w(rems(1.)).flex().justify_center().child(self.content)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::h_flex;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{InteractiveElement as _, TestAppContext, TestSupportExt as _, px};

    use super::*;
    use crate::system::harness;

    /// Marks of different widths stand on one centre line, and an empty
    /// column keeps the same width.
    #[gpui_kit::test]
    fn marks_of_different_widths_share_one_centre(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::v_flex()
                .child(h_flex().child(MarkColumn::new(div().id("narrow").test_support().w(px(4.)).h(px(4.)))).child(div().id("after-a").test_support().size(px(1.))))
                .child(h_flex().child(MarkColumn::new(div().id("wide").test_support().w(px(10.)).h(px(4.)))).child(div().id("after-b").test_support().size(px(1.))))
                .child(h_flex().child(MarkColumn::new(div())).child(div().id("after-c").test_support().size(px(1.))))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let centre = |id: &'static str| {
                let b = window.find(id).bounds();
                b.left() + b.size.width / 2.
            };
            assert_eq!(centre("narrow"), centre("wide"), "marks of any width are centred on one line");
            let (a, b, c) = (window.find("after-a").bounds().left(), window.find("after-b").bounds().left(), window.find("after-c").bounds().left());
            assert_eq!(a, b, "a column is as wide whatever it holds");
            assert_eq!(a, c, "an empty column keeps its place");
        });
    }
}
