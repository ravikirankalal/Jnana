//! SideJumps: the changed columns of a grid that are out of view to its left
//! and right, each side a small button that goes to the nearest (board
//! "edge-sides"). It stands on the line under the rows, beside "Add row",
//! where it covers no cell, no header and no pinned column at any width. A
//! side with nothing past it draws nothing.
//!
//! Not here: the changed rows above and below, over the rows' own edges
//! (`EdgeJumps`), a change in a hidden column (`EditStrip`), or which columns
//! are out of view and going to one (the grid).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::h_flex;
use gpui_kit::{App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window};

use crate::AppIcon;
use crate::system::{Edge, IconButton, Tone};

type OnGo = Rc<dyn Fn(Edge, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct SideJumps {
    id: SharedString,
    left: usize,
    right: usize,
    narrow: bool,
    on_go: Option<OnGo>,
}

impl SideJumps {
    /// The buttons are `{id}-left` and `{id}-right`.
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), left: 0, right: 0, narrow: false, on_go: None }
    }

    /// Changed columns, of the rows in view, out of view to the left.
    pub fn left(mut self, columns: usize) -> Self {
        self.left = columns;
        self
    }

    /// Changed columns, of the rows in view, out of view to the right.
    pub fn right(mut self, columns: usize) -> Self {
        self.right = columns;
        self
    }

    /// The grid is narrow: the words are short, the names stay whole.
    pub fn narrow(mut self, narrow: bool) -> Self {
        self.narrow = narrow;
        self
    }

    /// A button asks to go to the nearest change past its side
    /// ([`Edge::Left`] or [`Edge::Right`]).
    pub fn on_go(mut self, handler: impl Fn(Edge, &mut Window, &mut App) + 'static) -> Self {
        self.on_go = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for SideJumps {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self { id, left, right, narrow, on_go } = self;
        let side = |edge: Edge, columns: usize| {
            (columns > 0).then(|| {
                let (icon, way) = if edge == Edge::Left { (AppIcon::Back, "left") } else { (AppIcon::Forward, "right") };
                let noun = if columns == 1 { "change" } else { "changes" };
                let said = if narrow { format!("{columns} {way}") } else { format!("{columns} {noun} to the {way}") };
                let name = format!("Go to the next change to the {way}: {columns} changed {}", if columns == 1 { "column" } else { "columns" });
                let on_go = on_go.clone();
                IconButton::labelled(format!("{id}-{way}"), icon, said).tone(Tone::Warning).tooltip(name.clone()).named(name).on_click(move |_, window, cx| {
                    if let Some(go) = &on_go {
                        go(edge, window, cx);
                    }
                })
            })
        };
        let (left, right) = (side(Edge::Left, left), side(Edge::Right, right));
        h_flex().id(id.clone()).test_support().flex_none().gap_1().children(left).children(right)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn each_side_says_what_is_past_it_and_goes_there(cx: &mut TestAppContext) {
        let gone = Rc::new(Cell::new(None));
        let seen = gone.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            SideJumps::new("sides").left(1).right(2).on_go(move |edge, _, _| seen.set(Some(edge))).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("sides-left").label(), Some("Go to the next change to the left: 1 changed column"));
            assert_eq!(window.find("sides-right").label(), Some("Go to the next change to the right: 2 changed columns"));
        });
        harness::act(cx, window, |window, cx| window.click("sides-right", cx));
        assert_eq!(gone.get(), Some(Edge::Right));
        harness::act(cx, window, |window, cx| window.click("sides-left", cx));
        assert_eq!(gone.get(), Some(Edge::Left));
    }

    #[gpui_kit::test]
    fn a_side_with_nothing_past_it_draws_nothing(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| SideJumps::new("sides").right(1).narrow(true).into_any_element());
        harness::look(cx, window, |window, _| assert!(window.try_find("sides-left").is_none() && window.try_find("sides-right").is_some()));
    }
}
