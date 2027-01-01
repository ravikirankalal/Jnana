//! SetLine: what else shapes a table's rows besides its conditions, at the
//! head of the filter popover (board `table-query-bar`): the sort, the
//! grouping, the hidden columns, each a chip that can be removed, and Clear
//! all at the line's end for these and the conditions together.
//!
//! Not here: the conditions and their rows (the popover's, in the query
//! crate), the button that opens it (`QueryBar`'s Filter), and what removing
//! or clearing does (the handlers').

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::{App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div};

use crate::system::{Chip, OnClick};

#[derive(IntoElement)]
pub struct SetLine {
    id: SharedString,
    chips: Vec<Chip>,
    on_clear: OnClick,
}

impl SetLine {
    /// Clear all is `{id}-clear`. The caller draws the line only while
    /// something is set.
    pub fn new(id: impl Into<SharedString>, on_clear: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), chips: Vec::new(), on_clear: Rc::new(on_clear) }
    }

    /// The sort, the grouping or the hidden columns.
    pub fn chip(mut self, chip: Chip) -> Self {
        self.chips.push(chip);
        self
    }
}

impl RenderOnce for SetLine {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_clear = self.on_clear;
        let clear = Button::new(SharedString::from(format!("{}-clear", self.id)))
            .ghost()
            .xsmall()
            .flex_none()
            .label("Clear all")
            .tooltip("Clear conditions, sort and grouping")
            .on_click(move |e, window, cx| on_clear(e, window, cx));
        h_flex()
            .id(self.id)
            .test_support()
            .w_full()
            .gap_2()
            .items_start()
            .child(h_flex().flex_1().min_w_0().flex_wrap().gap_1p5().children(self.chips))
            .child(clear)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn the_chips_wrap_and_clear_all_stays_at_the_end(cx: &mut TestAppContext) {
        let cleared = Rc::new(Cell::new(0));
        let seen = cleared.clone();
        let window = harness::mount_sized(cx, 320., 200., move |_, _| {
            let seen = seen.clone();
            let chip = |id: &'static str, words: &'static str| Chip::new(id, words).removable(|_, _, _| {});
            SetLine::new("set", move |_, _, _| seen.set(seen.get() + 1))
                .chip(chip("sort", "placed_at"))
                .chip(chip("group", "shipping_region_code"))
                .chip(chip("hidden", "3 hidden"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (line, clear) = (window.find("set").bounds(), window.find("set-clear").bounds());
            assert!(clear.right() <= line.right() && clear.left() > line.left());
            assert!(harness::labels(window).iter().any(|w| w == "3 hidden"));
        });
        harness::act(cx, window, |window, cx| window.click("set-clear", cx));
        assert_eq!(cleared.get(), 1);
    }
}
