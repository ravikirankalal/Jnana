//! How a long log of blocks stays cheap and where it stays while it grows,
//! shared by the Terminal tab's transcript and a tab's Activity: which
//! blocks are far enough out of view to be drawn as spacers, the spacer
//! itself, a drawn block's grid that is not drawn while none of it shows
//! ([`WhenSeen`]), the follow-the-foot rule, and keeping the place when a
//! block gets shorter ([`fold_in_place`]).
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
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, EntityId, FocusHandle, GlobalElementId, InspectorElementId, InteractiveElement as _,
    IntoElement, LayoutId, ParentElement as _, Pixels, ScrollHandle, Style, Styled as _, Window, div, point, px, relative, size,
};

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

/// Call before block `of` gets shorter (an opened result folded back):
///
/// - the blocks within a view of it go into `seen`, so the next frame draws
///   them in full where they move up into view, never as blank spacers;
/// - with `head_to_top` (folded from its foot), a head above the view comes
///   to the top; otherwise nothing scrolls;
/// - `line`, the folded result's "Show all" line, gets the focus once the
///   press, or the menu that asked for it, is done with it.
#[allow(clippy::too_many_arguments)]
pub fn fold_in_place<K: Clone + Eq + Hash>(
    scroll: &ScrollHandle,
    items: &[(K, usize)],
    of: &K,
    seen: &mut HashSet<K>,
    head_to_top: bool,
    line: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let line = line.clone();
    // Twice: a menu hands the focus back in an effect of its own, queued
    // after the click that runs this.
    window.defer(cx, move |window, cx| window.defer(cx, move |window, cx| window.focus(&line, cx)));
    let Some(at) = items.iter().position(|(key, _)| key == of) else { return };
    let view = scroll.bounds();
    let mut near = |side: &mut dyn Iterator<Item = &(K, usize)>| {
        let mut covered = px(0.);
        for (key, item) in side {
            seen.insert(key.clone());
            covered += scroll.bounds_for_item(*item).map_or(px(0.), |b| b.size.height);
            if covered > view.size.height {
                break;
            }
        }
    };
    near(&mut items[at + 1..].iter());
    near(&mut items[..at].iter().rev());
    if head_to_top && let Some(b) = scroll.bounds_for_item(items[at].1) {
        // Bounds are recorded before the offset applies.
        let offset = scroll.offset();
        if b.top() + offset.y < view.top() {
            scroll.set_offset(point(offset.x, view.top() - b.top()));
        }
    }
}

/// Content that fills a box of a known height (a result's grid) and is laid
/// out and painted only while some of that place shows. It is judged where it
/// is this frame, after the scroll, so nothing on screen is ever blank and no
/// extra frame is asked for; the box around it keeps the height.
pub struct WhenSeen {
    content: Option<AnyElement>,
    keep: bool,
}

impl WhenSeen {
    pub fn new(content: impl IntoElement) -> Self {
        Self { content: Some(content.into_any_element()), keep: false }
    }

    /// Draw it even where it can't be seen: it holds the keyboard, a
    /// selection or an editor, or has never been drawn.
    pub fn keep(mut self, keep: bool) -> Self {
        self.keep = keep;
        self
    }
}

impl Element for WhenSeen {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size = size(relative(1.).into(), relative(1.).into());
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let seen = window.content_mask().bounds.intersect(&bounds);
        if !self.keep && (seen.size.width <= px(0.) || seen.size.height <= px(0.)) {
            return None;
        }
        let mut content = div().w(bounds.size.width).h(bounds.size.height).child(self.content.take()?).into_any_element();
        content.layout_as_root(size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::Definite(bounds.size.height)), window, cx);
        content.prepaint_at(bounds.origin, window, cx);
        Some(content)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        content: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(content) = content {
            content.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Context, IntoElement, Render,StatefulInteractiveElement as _, TestAppContext, Window};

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

    struct Held {
        scroll: ScrollHandle,
    }

    impl Render for Held {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let boxes = (0..40u64).map(|n| div().flex_none().h(px(400.)).child(WhenSeen::new(div().id(("held", n)).test_support().size_full()).keep(n == 30)));
            div().id("log").size_full().flex().flex_col().overflow_y_scroll().track_scroll(&self.scroll).children(boxes)
        }
    }

    /// What shows is drawn in the very frame it comes to show; what doesn't
    /// is left out, unless it is to be kept.
    #[gpui_kit::test]
    fn what_cannot_be_seen_is_not_drawn_and_what_can_never_waits(cx: &mut TestAppContext) {
        harness::setup(cx);
        let (held, cx) = cx.add_window_view(|_, _| Held { scroll: ScrollHandle::new() });
        let drawn = |window: &Window, n: u64| window.try_find(ElementId::NamedInteger("held".into(), n)).is_some();
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(drawn(window, 0), "in view");
            assert!(!drawn(window, 20), "far below");
            assert!(drawn(window, 30), "kept");
        });
        held.update(cx, |held, cx| {
            held.scroll.set_offset(gpui_kit::point(px(0.), px(-8000.)));
            cx.notify();
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(drawn(window, 20), "in view at once after a jump");
            assert!(!drawn(window, 0), "now above");
        });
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
