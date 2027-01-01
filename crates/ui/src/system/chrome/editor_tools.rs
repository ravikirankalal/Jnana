//! EditorTools: the few commands on an editor's text, in the editor's own top
//! right corner (board `editor-tools`): one line high, on the editor's ground,
//! with no frame. The ground runs on to the editor's edge, over the scrollbar's
//! lane for that one line, so that no piece of a long line shows right of them;
//! the pointer still gets the scrollbar there. They are there while the editor
//! has the keyboard and fade away when it leaves (at once with reduced motion).
//!
//! Text being typed wins: while the line with the caret reaches them they are
//! gone, until the caret leaves that line, or the pointer comes to the corner
//! for them; the next key sends them off again.
//!
//! A note about the text (the name a run gave a query) stands left of them,
//! with its own way to leave. Their room is kept while they are gone, so the
//! note never moves.
//!
//! A click leaves the keyboard in the editor, and Tab passes them by: by
//! keyboard the commands are in the menu bar, the palette and their shortcuts.
//!
//! Not here: what the commands do, whether the editor has the keyboard and
//! what its lines reach (the screen's), the note (given), and the find bar,
//! which takes this corner's place while it is open (the screen leaves these
//! out then).

use gpui_kit::base::{TestSupportExt as _, Transition, transition};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, RenderOnce, SharedString, Size, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px, relative, rems, size,
};

use crate::system::IconButton;

/// An inline button and the gap to the next, of Jnana's 15 px.
const BUTTON: f32 = 20.;
const GAP: f32 = 2.;
/// One line of code.
const LINE: f32 = 22.;
/// From the last command to the editor's right edge, in rems: the scrollbar's
/// lane.
const LANE: f32 = 1.;
/// Their distance from the editor's top, in pixels.
const TOP: f32 = 2.;

/// The pointer in the corner since the caret was at `at`.
#[derive(Default)]
struct Pointer {
    at: Option<usize>,
    here: bool,
}

#[derive(IntoElement)]
pub struct EditorTools {
    id: SharedString,
    here: bool,
    reached: Option<usize>,
    tools: Vec<IconButton>,
    note: Option<AnyElement>,
}

impl EditorTools {
    /// Lies over its parent, the positioned editor. `here`: the editor has
    /// the keyboard. The commands together are `{id}-tools`, in the tree only
    /// while they show.
    pub fn new(id: impl Into<SharedString>, here: bool) -> Self {
        Self { id: id.into(), here, reached: None, tools: Vec::new(), note: None }
    }

    /// What `tools` commands take of the editor's top right corner, from its
    /// right edge and its top: for the screen to tell whether a line of code
    /// reaches them.
    pub fn corner_reach(tools: usize, rem: Pixels) -> Size<Pixels> {
        let count = tools as f32;
        let width = (count * BUTTON + (count - 1.).max(0.) * GAP) / 15.;
        size(rems(LANE + width).to_pixels(rem), px(TOP) + rems(LINE / 15.).to_pixels(rem))
    }

    /// The line with the caret reaches them: the caret's place in the text,
    /// so that typing on is told from resting. `None`: it doesn't.
    pub fn reached(mut self, caret: Option<usize>) -> Self {
        self.reached = caret;
        self
    }

    /// One command, after the ones before it.
    pub fn tool(mut self, button: IconButton) -> Self {
        self.tools.push(button.keep_focus_in_place());
        self
    }

    /// What is said about the text here for a while.
    pub fn note(mut self, note: Option<impl IntoElement>) -> Self {
        self.note = note.map(IntoElement::into_any_element);
        self
    }
}

impl RenderOnce for EditorTools {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let part = |what: &str| SharedString::from(format!("{id}-{what}"));
        let pointer = window.use_keyed_state(part("pointer"), cx, |_, _| Pointer::default());
        if pointer.read(cx).at != self.reached {
            let at = self.reached;
            pointer.update(cx, |p, _| *p = Pointer { at, here: false });
        }
        let shown = self.here && (self.reached.is_none() || pointer.read(cx).here);
        let ground = cx.theme().background;
        let motion = cx.theme().motion_tokens();
        let easing = if shown { motion.easing_enter.clone() } else { motion.easing_exit.clone() };
        let fade = Transition::new(motion.duration_fast).easing(easing);
        let seen = transition(part("fade").to_string(), if shown { 1. } else { 0. }, fade, window, cx).clamp(0., 1.);

        let count = self.tools.len() as f32;
        let under = (seen > 0.).then(|| div().id(part("ground")).test_support().absolute().top_0().bottom_0().left_0().right(rems(-LANE)).bg(ground).opacity(seen));
        let tools = (seen > 0.).then(|| h_flex().id(part("tools")).test_support().relative().size_full().gap(rems(GAP / 15.)).items_center().opacity(seen).children(self.tools));
        let (on, off) = (pointer.clone(), pointer);
        let corner = div()
            .id(part("corner"))
            .test_support()
            .relative()
            .flex_none()
            .w(rems((count * BUTTON + (count - 1.).max(0.) * GAP) / 15.))
            .h(rems(LINE / 15.))
            .when(self.here, |corner| {
                corner
                    .on_mouse_move(move |_, window, cx| {
                        if !on.read(cx).here {
                            on.update(cx, |p, _| p.here = true);
                            window.refresh();
                        }
                    })
                    .on_hover(move |over, window, cx| {
                        if !over && off.read(cx).here {
                            off.update(cx, |p, _| p.here = false);
                            window.refresh();
                        }
                    })
            })
            // The keyboard stays in the editor.
            .when(seen > 0., |corner| corner.occlude().on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            }))
            .children(under)
            .children(tools);
        h_flex()
            .id(id.clone())
            .test_support()
            .absolute()
            .top(px(TOP))
            .right(rems(LANE))
            .max_w(relative(0.9))
            .gap_2()
            .items_start()
            .children(self.note.map(|note| div().min_w_0().child(note)))
            .child(corner)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyWindowHandle, TestAppContext};

    use super::*;
    use crate::AppIcon;
    use crate::system::harness;

    fn tools(here: bool, reached: Option<usize>) -> EditorTools {
        EditorTools::new("ed", here)
            .reached(reached)
            .tool(IconButton::new("format", AppIcon::Format, "Format SQL"))
            .tool(IconButton::new("wrap", AppIcon::WordWrap, "Word wrap").pressed(true))
            .tool(IconButton::new("find", AppIcon::Find, "Find in SQL"))
    }

    fn there(cx: &mut TestAppContext, window: AnyWindowHandle) -> bool {
        harness::look(cx, window, |_, _| {});
        harness::look(cx, window, |window, _| window.try_find("ed-tools").is_some())
    }

    /// There while the editor has the keyboard, gone without it (the harness
    /// has reduced motion: at once), and a note beside them stays put.
    #[gpui_kit::test]
    fn they_follow_the_keyboard_and_the_note_stays(cx: &mut TestAppContext) {
        let here = Rc::new(Cell::new(true));
        let seen = here.clone();
        let window = harness::mount_sized(cx, 600., 200., move |_, _| {
            let note = div().id("note").test_support().child("Named it Paid orders");
            div().relative().size_full().child(tools(seen.get(), None).note(Some(note))).into_any_element()
        });
        assert!(there(cx, window));
        let note = |cx: &mut TestAppContext| harness::look(cx, window, |window, _| window.find("note").bounds());
        let before = note(cx);
        harness::look(cx, window, |window, _| assert!(before.right() <= window.find("ed-tools").bounds().left()));
        here.set(false);
        assert!(!there(cx, window));
        assert_eq!(note(cx), before);
    }

    /// What the screen is told they take is where they stand, and the ground
    /// covers a long line from there to the editor's edge.
    #[gpui_kit::test]
    fn the_corner_reaches_where_it_says(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 600., 200., |_, _| div().id("editor").test_support().relative().size_full().child(tools(true, None)).into_any_element());
        assert!(there(cx, window));
        harness::look(cx, window, |window, _| {
            let (editor, corner) = (window.find("editor").bounds(), window.find("ed-corner").bounds());
            let reach = EditorTools::corner_reach(3, window.rem_size());
            assert!((editor.right() - reach.width - corner.left()).abs() <= px(0.5), "{corner:?} in {editor:?}, {reach:?}");
            assert!((editor.top() + reach.height - corner.bottom()).abs() <= px(0.5), "{corner:?}");
            let ground = window.find("ed-ground").bounds();
            assert!((ground.right() - editor.right()).abs() <= px(0.5) && (ground.left() - corner.left()).abs() <= px(0.5), "{ground:?} in {editor:?}");
        });
    }

    /// The caret's line reaches them: gone, until the pointer comes for them;
    /// typing on sends them off again.
    #[gpui_kit::test]
    fn the_line_typed_on_wins_over_them(cx: &mut TestAppContext) {
        let caret = Rc::new(Cell::new(Some(80)));
        let seen = caret.clone();
        let window = harness::mount_sized(cx, 600., 200., move |_, _| div().relative().size_full().child(tools(true, seen.get())).into_any_element());
        assert!(!there(cx, window));
        let corner = harness::look(cx, window, |window, _| window.find("ed-corner").bounds().center());
        let point = |cx: &mut TestAppContext, at| {
            gpui_kit::VisualTestContext::from_window(window, cx).simulate_mouse_move(at, None, Default::default());
        };
        point(cx, corner);
        assert!(there(cx, window), "the pointer comes for them");
        caret.set(Some(81));
        assert!(!there(cx, window), "a key was typed");
        caret.set(None);
        assert!(there(cx, window), "the caret left the line");
    }
}
