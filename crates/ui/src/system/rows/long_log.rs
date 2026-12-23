//! How a long log of blocks stays cheap and where it stays while it grows,
//! shared by the Terminal tab's transcript and a tab's Activity: which
//! blocks are far enough out of view to be drawn as spacers, the spacer
//! itself, and the follow-the-foot rule.
//!
//! The screen says which blocks are always drawn, and gives each spacer its
//! id.
//!
//! Not here: what a block is drawn from ([`super::log_parts`]), when a
//! screen scrolls on purpose (its own).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::rc::Rc;

use gpui_kit::base::{ElementExt as _, TestSupportExt as _};
use gpui_kit::{AnyElement, ElementId, EntityId, InteractiveElement as _, IntoElement as _, Pixels, ScrollHandle, Styled as _, div, px};

/// Whether a view that ended the last frame here follows what is appended
/// below: only from its foot, within `line` of it, as a terminal does.
/// Scrolled up to read, it stays put.
pub fn follows(offset: Pixels, max: Pixels, line: Pixels) -> bool {
    max + offset <= line
}

/// The blocks to draw as spacers this frame, with the height each had last
/// frame: those wholly more than a viewport above or below what shows.
/// `items` is each block's key and its child index in the scroll container
/// last frame. Never one in `keep`, nor one in `seen` (found on screen as a
/// spacer last frame).
///
/// The scroll container records each block's bounds before its scroll offset
/// applies, so they are shifted by the offset before they are compared with
/// the viewport.
pub fn offscreen_spacers<K: Clone + Eq + Hash>(
    scroll: &ScrollHandle,
    items: &[(K, usize)],
    seen: &HashSet<K>,
    keep: &[Option<K>],
) -> HashMap<K, Pixels> {
    let mut out = HashMap::new();
    let view = scroll.bounds();
    if view.size.height <= px(0.) {
        return out;
    }
    let (top, bottom) = (view.top() - view.size.height, view.bottom() + view.size.height);
    let shift = scroll.offset().y;
    for (key, item) in items {
        if keep.iter().any(|k| k.as_ref() == Some(key)) || seen.contains(key) {
            continue;
        }
        let Some(b) = scroll.bounds_for_item(*item) else { continue };
        if b.size.height > px(0.) && (b.bottom() + shift < top || b.top() + shift > bottom) {
            out.insert(key.clone(), b.size.height);
        }
    }
    out
}

/// A block's place while it is out of view. It is checked again where it is
/// painted: a jump, a resize or a header that changed height since the
/// bounds it was chosen from can bring it on screen. Then it goes into
/// `seen` and asks `tab` for one more frame, which draws it in full, so an
/// idle view never keeps a blank where a block should be. `asking` is told
/// when a frame is asked for.
pub fn spacer<K: Clone + Eq + Hash + 'static>(
    id: impl Into<ElementId>,
    key: K,
    height: Pixels,
    scroll: &ScrollHandle,
    seen: &Rc<RefCell<HashSet<K>>>,
    tab: EntityId,
    asking: impl Fn(&K) + 'static,
) -> AnyElement {
    let (scroll, seen) = (scroll.clone(), seen.clone());
    div()
        .id(id.into())
        .test_support()
        .w_full()
        .h(height)
        .flex_none()
        .on_prepaint(move |bounds, window, _| {
            let view = scroll.bounds();
            if bounds.bottom() > view.top() && bounds.top() < view.bottom() {
                let mut seen = seen.borrow_mut();
                if seen.is_empty() {
                    asking(&key);
                    window.on_next_frame(move |_, cx| cx.notify(tab));
                }
                seen.insert(key.clone());
            }
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Context, IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, TestAppContext, Window};

    use super::*;
    use crate::system::harness;

    struct Log {
        scroll: ScrollHandle,
        items: Vec<(u64, usize)>,
        seen: Rc<RefCell<HashSet<u64>>>,
    }

    impl Render for Log {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let spacers = offscreen_spacers(&self.scroll, &self.items, &self.seen.borrow(), &[Some(39)]);
            self.seen.borrow_mut().clear();
            self.items = (0..40).map(|n| (n, n as usize)).collect();
            let tab = cx.entity_id();
            let blocks: Vec<AnyElement> = (0..40u64)
                .map(|n| match spacers.get(&n) {
                    Some(h) => spacer(("spacer", n), n, *h, &self.scroll, &self.seen, tab, |_| {}),
                    None => div().id(("block", n)).test_support().flex_none().h(px(400.)).into_any_element(),
                })
                .collect();
            div().id("log").size_full().flex().flex_col().overflow_y_scroll().track_scroll(&self.scroll).children(blocks)
        }
    }

    #[test]
    fn only_a_view_at_its_foot_follows() {
        assert!(follows(px(0.), px(0.), px(2.)), "shorter than the view");
        assert!(follows(px(-400.), px(400.), px(2.)), "at the foot");
        assert!(!follows(px(-300.), px(400.), px(2.)), "scrolled up to read");
    }

    #[gpui_kit::test]
    fn blocks_far_out_of_view_are_spacers_and_none_on_screen_is_blank(cx: &mut TestAppContext) {
        harness::setup(cx);
        let (log, cx) = cx.add_window_view(|_, _| Log { scroll: ScrollHandle::new(), items: Vec::new(), seen: Default::default() });
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.render_frame(cx);
        });
        let spacer = |window: &Window, n: u64| window.try_find(ElementId::NamedInteger("spacer".into(), n)).is_some();
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(spacer(window, 30) && spacer(window, 38), "far below the top: spacers");
            assert!(!spacer(window, 0), "in view: drawn");
            assert!(!spacer(window, 39), "kept: drawn");
        });
        // A jump to the foot: what was a spacer there is drawn.
        log.update(cx, |log, cx| {
            log.scroll.scroll_to_bottom();
            cx.notify();
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            if window.simulate_next_frame(cx) > 0 {
                window.render_frame(cx);
            }
            window.render_frame(cx);
            assert!(!spacer(window, 38), "in view after the jump: drawn");
            assert!(spacer(window, 0), "now far above: a spacer");
        });
    }
}
