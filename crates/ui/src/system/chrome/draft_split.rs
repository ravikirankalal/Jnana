//! DraftSplit: a page's main part over a smaller one that stays at its foot
//! (board `edit-schema`, phase 35: a table's columns over its keys and
//! indexes). The lower part has a quarter of the height until its edge is
//! dragged; a double click on the edge goes back to that. Neither pushes the
//! other: each keeps its place and scrolls by itself, and in a low window the
//! lower one gives way first, down to its first line.
//!
//! Not here: a tab's Activity under its grid, which opens and closes
//! (`DockedSplit`), what the parts show (given), and keeping the share for the
//! next start (the screen, with [`DraftShare`]).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, DragMoveEvent, EmptyView, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, relative, rems,
};

/// The lower part's share when none is kept.
const QUARTER: f32 = 0.25;
/// What the upper part keeps (its title, a head and a few lines) and the lower
/// one (its tabs), in rem.
const UPPER_LEAST: f32 = 14.;
const LOWER_LEAST: f32 = 2.7;
/// One ↑ or ↓ on the edge.
const STEP: f32 = 0.02;

/// How much of the height the lower part has, as the user made it. The screen
/// keeps it, so it stays while another tab is in front.
#[derive(Clone, Default)]
pub struct DraftShare(Rc<Cell<Option<f32>>>);

impl DraftShare {
    /// As it was when the app was last open; `None`, or no share at all, is
    /// the quarter.
    pub fn kept(share: Option<f32>) -> Self {
        Self(Rc::new(Cell::new(share.filter(|share| share.is_finite()).map(|share| share.clamp(0., 1.)))))
    }

    /// What the user made it, to be kept; `None` while it is the quarter.
    pub fn share(&self) -> Option<f32> {
        self.0.get()
    }

    fn get(&self) -> f32 {
        self.0.get().unwrap_or(QUARTER)
    }
}

/// The edge on its way.
#[derive(Clone)]
struct DragEdge(SharedString);

#[derive(IntoElement)]
pub struct DraftSplit {
    id: SharedString,
    upper: AnyElement,
    lower: AnyElement,
    share: DraftShare,
}

impl DraftSplit {
    /// Parts: `{id}-upper`, `{id}-lower`, `{id}-edge`.
    pub fn new(id: impl Into<SharedString>, upper: impl IntoElement, lower: impl IntoElement, share: &DraftShare) -> Self {
        Self { id: id.into(), upper: upper.into_any_element(), lower: lower.into_any_element(), share: share.clone() }
    }
}

impl RenderOnce for DraftSplit {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (id, share) = (self.id, self.share);
        let focus = window.use_keyed_state(SharedString::from(format!("{id}-edge-focus")), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let focused = focus.is_focused(window);
        let theme = cx.theme();
        let (line, hover) = (if focused { theme.ring } else { theme.border }, theme.primary);
        let (keyed, reset, dragged, whole) = (share.clone(), share.clone(), share.clone(), id.clone());
        let set = |share: &DraftShare, to: Option<f32>, window: &mut Window| {
            share.0.set(to.map(|to| to.clamp(0., 1.)));
            window.refresh();
        };
        let part = |part: &str| SharedString::from(format!("{id}-{part}"));
        let edge = div()
            .id(part("edge"))
            .test_support()
            .group(part("edge"))
            .flex_none()
            .w_full()
            .h(rems(0.8))
            .flex()
            .items_center()
            .cursor_row_resize()
            .track_focus(&focus)
            .tab_stop(true)
            .aria_label("Height of the lower part")
            .on_click(move |event, window, _| {
                if event.click_count() > 1 {
                    set(&reset, None, window);
                }
            })
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let by = match event.keystroke.key.as_str() {
                    "up" => STEP,
                    "down" => -STEP,
                    _ => return,
                };
                cx.stop_propagation();
                set(&keyed, Some(keyed.get() + by), window);
            })
            .on_drag(DragEdge(id.clone()), |_, _, _, cx| cx.new(|_| EmptyView))
            .child(div().w_full().h_px().bg(line).group_hover(part("edge"), move |line| line.bg(hover)));
        div()
            .id(id.clone())
            .test_support()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .on_drag_move(move |event: &DragMoveEvent<DragEdge>, window, cx| {
                if event.drag(cx).0 != whole {
                    return;
                }
                let (page, rem) = (event.bounds, window.rem_size());
                let height = page.size.height;
                let least = rems(LOWER_LEAST).to_pixels(rem) / height;
                let most = (1. - rems(UPPER_LEAST).to_pixels(rem) / height).max(least);
                set(&dragged, Some(((page.bottom() - event.event.position.y) / height).clamp(least, most)), window);
            })
            .child(div().id(part("upper")).test_support().flex().flex_col().flex_1().min_h(rems(UPPER_LEAST)).w_full().overflow_hidden().child(self.upper))
            .child(edge)
            .child(
                div()
                    .id(part("lower"))
                    .test_support()
                    .flex()
                    .flex_col()
                    .h(relative(share.get()))
                    .min_h(rems(LOWER_LEAST))
                    .w_full()
                    .overflow_hidden()
                    .when(share.get() <= 0., |lower| lower.h(rems(LOWER_LEAST)))
                    .child(self.lower),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, point, px};

    use super::*;
    use crate::system::harness;

    /// A quarter below, wherever the upper part ends; its edge makes it more,
    /// a double click a quarter again; low, the lower part gives way first.
    #[gpui_kit::test]
    fn the_lower_part_has_a_quarter_until_its_edge_is_dragged(cx: &mut TestAppContext) {
        let share = DraftShare::kept(None);
        let kept = share.clone();
        let height = Rc::new(RefCell::new(800.));
        let shown = height.clone();
        let window = harness::mount_sized(cx, 600., 800., move |_, _| {
            let split = DraftSplit::new("split", div().h(px(3_000.)), div().h(px(40.)), &share);
            div().w_full().h(px(*shown.borrow())).child(split).into_any_element()
        });
        let lower = |cx: &mut TestAppContext| harness::look(cx, window, |window, _| f32::from(window.find("split-lower").bounds().size.height));
        assert!((lower(cx) - 200.).abs() < 2., "{}", lower(cx));
        let edge = harness::look(cx, window, |window, _| window.find("split-edge").bounds().center());
        harness::act(cx, window, |window, cx| window.drag(edge, point(edge.x, edge.y - px(100.)), cx));
        assert!((lower(cx) - 300.).abs() < 12., "{}", lower(cx));
        assert_eq!(DraftShare::kept(kept.share()).share(), kept.share(), "it can be kept");
        assert!(kept.share().is_some());
        harness::act(cx, window, |window, cx| window.double_click("split-edge", cx));
        assert_eq!(kept.share(), None);
        assert!((lower(cx) - 200.).abs() < 2., "{}", lower(cx));
        *height.borrow_mut() = 270.;
        let (upper, low) = (harness::look(cx, window, |window, _| f32::from(window.find("split-upper").bounds().size.height)), lower(cx));
        assert!(upper >= 209. && low < 60., "{upper} and {low}");
    }
}
