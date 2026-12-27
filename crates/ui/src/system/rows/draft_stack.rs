//! DraftStack: the sheets of one definition under each other (board
//! `edit-schema`, phase 35), read as one table: each column is as wide as what
//! it holds, or as the user dragged it, and past the edge all of them scroll
//! sideways together. A selection that moves comes into view sideways too. The
//! first sheet has the room and scrolls; those after it take what they need,
//! up to two fifths.
//!
//! Not here: a sheet, its lines and its widths (`DraftSheet`), the name over
//! them (`DraftTitle`), the line under them (`BottomLine`).

use gpui_kit::component::v_flex;
use gpui_kit::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, point, px, relative, rems,
};

use crate::system::DraftSheet;

/// Where it is scrolled to, and the cell it was last scrolled for: its sheet,
/// line and heading.
struct View {
    scroll: ScrollHandle,
    selected: Option<(usize, usize, usize)>,
}

#[derive(IntoElement)]
pub struct DraftStack {
    id: SharedString,
    sheets: Vec<DraftSheet>,
}

impl DraftStack {
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), sheets: Vec::new() }
    }

    /// Under those before it.
    pub fn sheet(mut self, sheet: DraftSheet) -> Self {
        self.sheets.push(sheet);
        self
    }
}

impl RenderOnce for DraftStack {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let least = self.sheets.iter_mut().map(|sheet| sheet.fit(window, cx)).fold(0., f32::max);
        let view = window.use_keyed_state(SharedString::from(format!("{}-view", self.id)), cx, |_, _| View { scroll: ScrollHandle::new(), selected: None });
        let scroll = view.read(cx).scroll.clone();
        let selection = self.sheets.iter().enumerate().find_map(|(n, sheet)| sheet.selection().map(|((row, at), left, right)| ((n, row, at), left, right)));
        let room = scroll.bounds().size.width;
        if let Some((selected, left, right)) = selection.filter(|_| room > px(0.))
            && view.read(cx).selected != Some(selected)
        {
            let rem = window.rem_size();
            let (left, right, at) = (rems(left).to_pixels(rem), rems(right).to_pixels(rem), scroll.offset());
            // A cell wider than the room shows its start.
            if left < -at.x || right - left > room {
                scroll.set_offset(point(-left, at.y));
            } else if right > room - at.x {
                scroll.set_offset(point(room - right, at.y));
            }
            view.update(cx, |view, _| view.selected = Some(selected));
        }
        let sheets = self.sheets.into_iter().enumerate().map(|(n, sheet)| match n {
            0 => sheet.into_any_element(),
            _ => v_flex().w_full().min_h_0().max_h(relative(0.4)).flex_shrink_0().child(sheet).into_any_element(),
        });
        div()
            .id(self.id)
            .test_support()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .overflow_x_scroll()
            .track_scroll(&scroll)
            .child(v_flex().w_full().h_full().min_h_0().min_w(rems(least)).gap_4().children(sheets))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::{DraftCell, DraftRow, DraftWidth, DraftWidths, harness};

    fn sheet(id: &'static str, kind: &'static str) -> DraftSheet {
        let headings = vec![("Column", DraftWidth::Word), ("Type", DraftWidth::Word), ("Default", DraftWidth::Word), ("Comment", DraftWidth::Rest)];
        let cells = vec![DraftCell::text("placed_at"), DraftCell::text(kind), DraftCell::code("now()"), DraftCell::text("When the customer paid")];
        DraftSheet::new(id, headings, vec![DraftRow::new(cells)])
    }

    /// A column is as wide as its longest value; its edge, dragged, says
    /// otherwise, and that is kept.
    #[gpui_kit::test]
    fn columns_are_as_wide_as_what_they_hold(cx: &mut TestAppContext) {
        let widths = DraftWidths::default();
        let window = harness::mount_sized(cx, 1200., 300., move |_, _| {
            let long = sheet("long", "timestamp(6) with time zone").keeps(&widths);
            DraftStack::new("stack").sheet(long).sheet(sheet("short", "date")).into_any_element()
        });
        let wide = |cx: &mut TestAppContext, id: &'static str| harness::look(cx, window, |window, _| window.find(id).bounds().size.width);
        let (long, short) = (wide(cx, "long-cell-0-1"), wide(cx, "short-cell-0-1"));
        assert!(long > short + px(40.), "{long:?} and {short:?}");
        let edge = harness::look(cx, window, |window, _| window.find("long-edge-1").bounds().center());
        harness::act(cx, window, |window, cx| window.drag(edge, point(edge.x + px(60.), edge.y), cx));
        let now = wide(cx, "long-cell-0-1");
        assert!(now > long + px(50.) && now < long + px(70.), "from {long:?} to {now:?}");
        harness::look(cx, window, |window, _| assert!(window.try_find("short-edge-1").is_none(), "nothing keeps its widths"));
    }

    /// Too wide for the page, the sheets scroll as one, and a cell the
    /// selection goes to comes into view.
    #[gpui_kit::test]
    fn a_selected_cell_comes_into_view_sideways(cx: &mut TestAppContext) {
        let at = Rc::new(RefCell::new(0));
        let shown = at.clone();
        let window = harness::mount_sized(cx, 320., 300., move |_, _| {
            let first = sheet("first", "timestamp(6) with time zone").selected(0, *shown.borrow());
            DraftStack::new("stack").sheet(first).sheet(sheet("second", "date")).into_any_element()
        });
        let left = |cx: &mut TestAppContext, id: &'static str| harness::look(cx, window, |window, _| window.find(id).bounds().left());
        let (first, second) = (left(cx, "first-cell-0-0"), left(cx, "second-cell-0-0"));
        *at.borrow_mut() = 3;
        harness::look(cx, window, |_, _| {});
        harness::look(cx, window, |window, _| {
            let last = window.find("first-cell-0-3").bounds();
            assert!(last.left() >= px(0.) && last.right() <= px(321.), "{last:?}");
        });
        let moved = first - left(cx, "first-cell-0-0");
        assert!(moved > px(50.));
        assert_eq!(second - left(cx, "second-cell-0-0"), moved, "the other sheet with it");
        *at.borrow_mut() = 0;
        harness::look(cx, window, |_, _| {});
        assert_eq!(left(cx, "first-cell-0-0"), first);
    }
}
