//! HiddenTabsChip: the count of tabs lying out of view at one end of the
//! tab strip ("‹ 2" on the left, "3 ›" on the right), a neutral [`Chip`] that
//! scrolls the strip one page toward it when clicked. Its words are the
//! count and an arrow; its accessible name and tooltip say what it counts
//! ("3 more tabs to the right"). Used by the tab strip and the
//! `tabs-overflow` board (option B). [`hidden_tabs`] counts them for any
//! strip from its scroll handle. Laid over the title bar's tabs it stands on
//! a margin of the bar's own ground, flush with the strip's edge, so no
//! sliver of the tab cut there shows beside it.
//!
//! Not here: scrolling (the click handler's), when to count again (the
//! strip's) and where the chip sits (the strip's edge). A side with nothing
//! hidden draws no chip: the caller leaves it out.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, ScrollHandle, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px, rems};

/// How many of a strip's `tabs` are not whole in view: `(left, right)`. A
/// tab cut by an edge counts. From the strip's real scroll offset and the
/// tabs' laid-out places (which are the unscrolled ones, so the offset is
/// added), never from what was last drawn.
pub fn hidden_tabs(scroll: &ScrollHandle, tabs: usize) -> (usize, usize) {
    let view = scroll.bounds();
    if view.size.width <= px(0.) {
        return (0, 0);
    }
    // An offset left over from a narrower strip (the window grew, tabs
    // closed) must not count tabs as hidden in a strip that now holds them
    // all: it is held between the strip's start and its end.
    let (dx, slack) = (scroll.offset().x.clamp(-scroll.max_offset().x, px(0.)), px(0.5));
    let (mut left, mut right) = (0, 0);
    for ix in 0..tabs {
        let Some(tab) = scroll.bounds_for_item(ix) else { continue };
        if tab.left() + dx < view.left() - slack {
            left += 1;
        } else if tab.right() + dx > view.right() + slack {
            right += 1;
        }
    }
    (left, right)
}

use crate::system::Chip;

/// Which end of the strip the hidden tabs lie at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripSide {
    Left,
    Right,
}

impl StripSide {
    fn word(self) -> &'static str {
        match self {
            StripSide::Left => "left",
            StripSide::Right => "right",
        }
    }
}

#[derive(IntoElement)]
pub struct HiddenTabsChip {
    id: SharedString,
    side: StripSide,
    count: usize,
    over_tabs: bool,
    on_click: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
}

impl HiddenTabsChip {
    /// `count` tabs are not fully in view at `side`. `id` names the chip, as
    /// [`Chip`]'s does.
    pub fn new(id: impl Into<SharedString>, side: StripSide, count: usize) -> Self {
        Self { id: id.into(), side, count, over_tabs: false, on_click: None }
    }

    /// The chip lies over the title bar's tabs, at the strip's edge: it
    /// hides what is cut there.
    pub fn over_tabs(mut self) -> Self {
        self.over_tabs = true;
        self
    }

    /// What a click does: the strip scrolls one page toward this side.
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    /// "3 more tabs to the right": the chip's name and tooltip.
    pub fn words(side: StripSide, count: usize) -> String {
        format!("{count} more {} to the {}", if count == 1 { "tab" } else { "tabs" }, side.word())
    }
}

impl RenderOnce for HiddenTabsChip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (ground, edge) = (cx.theme().title_bar, SharedString::from(format!("{}-edge", self.id)));
        let shown = match self.side {
            StripSide::Left => format!("\u{2039} {}", self.count),
            StripSide::Right => format!("{} \u{203A}", self.count),
        };
        let said = Self::words(self.side, self.count);
        let chip = Chip::new(self.id, shown).spoken(said.clone()).tooltip(said);
        let chip = match self.on_click {
            Some(handler) => chip.on_click(move |e, w, cx| handler(e, w, cx)),
            None => chip,
        };
        let over = self.over_tabs;
        div().id(edge).test_support().flex_none().when(over, |d| d.p(rems(0.25)).bg(ground)).child(chip)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::component::h_flex;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{ParentElement as _, Styled as _, TestAppContext};

    use super::*;
    use crate::system::harness;

    /// The words are the count and an arrow, the name says what it counts,
    /// and a click reaches the handler.
    #[gpui_kit::test]
    fn it_shows_a_count_names_what_it_counts_and_acts(cx: &mut TestAppContext) {
        let clicked = Rc::new(Cell::new(0));
        let seen = clicked.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            h_flex()
                .w(px(360.))
                .gap(px(8.))
                .child(HiddenTabsChip::new("hidden-left", StripSide::Left, 2).over_tabs().on_click(move |_, _, _| seen.set(seen.get() + 1)))
                .child(HiddenTabsChip::new("hidden-right", StripSide::Right, 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["\u{2039} 2", "1 \u{203A}"]);
            assert_eq!(window.find("hidden-left-body").label(), Some("2 more tabs to the left"));
            assert_eq!(window.find("hidden-right-body").label(), Some("1 more tab to the right"));
            // Its ground reaches round it, so the edge it lies on is clean.
            let (edge, chip) = (window.find("hidden-left-edge").bounds(), window.find("hidden-left-body").bounds());
            assert!(edge.left() < chip.left() && edge.right() > chip.right(), "{edge:?} round {chip:?}");
        });
        harness::act(cx, window, |window, cx| window.click("hidden-left-body", cx));
        assert_eq!(clicked.get(), 1, "a click reaches the handler");
    }
}
