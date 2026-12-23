//! What the pointer and scrolling say of a grid: whether the pointer is at it
//! (at once when it moves over it or presses, not while the grid moves in its
//! log, again once it has rested there) and whether its own rows or columns
//! are scrolling (until they have rested).
//!
//! Not here: what else keeps a grid live and what live means
//! ([`super`]), drawing the still grid (`crate::grid`).

use std::time::Duration;

use gpui_kit::{
    App, Bounds, Context, DispatchPhase, Entity, HitboxBehavior, IntoElement, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Styled as _, Task, Window, canvas,
};

/// How long a grid must stay put.
const REST: Duration = Duration::from_millis(150);

#[derive(Default)]
pub(super) struct Pointing {
    on: bool,
    /// Its rows or columns were scrolled and have not rested yet.
    scrolling: bool,
    /// A button pressed on it is still down: a scrollbar being dragged.
    held: bool,
    /// A press on it was let go since it was last drawn: a scroll the table
    /// made for that click (to show a half-hidden cell) is not a scrolling
    /// grid.
    pub(super) clicked: bool,
    /// A block's grid that holds the keyboard or a selection, as last drawn:
    /// it must be told when its log moves it, to be still all the same.
    pub(super) used: bool,
    /// Its log moved it while `used`, and it has not rested yet.
    carried: bool,
    /// Where the grid was when it was last drawn, and what of it showed.
    at: Option<(Point<Pixels>, Bounds<Pixels>)>,
    /// The one timer, restarted each time the grid moves or scrolls.
    rest: Option<Task<()>>,
}

impl Pointing {
    pub(super) fn on(&self) -> bool {
        self.on
    }

    pub(super) fn scrolling(&self) -> bool {
        self.scrolling
    }

    pub(super) fn carried(&self) -> bool {
        self.carried
    }

    /// The pointer is at the grid, or is not: decided now, and any scrolling
    /// is over.
    pub(super) fn set(&mut self, on: bool, cx: &mut Context<Self>) {
        self.rest = None;
        if self.rested(on) {
            cx.notify();
        }
    }

    /// Nothing moves any more and the pointer is `on` or off: whether that
    /// changed anything.
    fn rested(&mut self, on: bool) -> bool {
        let scrolled = std::mem::replace(&mut self.scrolling, false);
        let carried = std::mem::replace(&mut self.carried, false);
        std::mem::replace(&mut self.on, on) != on || scrolled || carried
    }

    /// The grid's scroll offset changed since it was drawn. Not a drag of
    /// its scrollbar, which only the live table can follow. Says nothing: the
    /// grid is being drawn.
    pub(super) fn scrolled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.held {
            return;
        }
        self.scrolling = true;
        self.settle(window, cx);
    }

    /// The grid was drawn at `bounds`, `seen` of it showing. If it moved,
    /// nobody is at it until it has stayed there for [`REST`].
    fn placed(&mut self, bounds: Bounds<Pixels>, seen: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        // The origin too: a grid taller than the view moves in its log
        // without what shows of it changing.
        let at = (bounds.origin, seen);
        if self.at == Some(at) {
            return;
        }
        let moved = self.at.replace(at).is_some_and(|(origin, _)| origin != bounds.origin);
        let carried = moved && self.used && !std::mem::replace(&mut self.carried, true);
        if std::mem::replace(&mut self.on, false) || carried {
            // A frame is being drawn: tell of it in the next.
            let id = cx.entity_id();
            window.on_next_frame(move |_, cx| cx.notify(id));
        }
        self.rest = None;
        if self.scrolling || self.carried || seen.contains(&window.mouse_position()) {
            self.settle(window, cx);
        }
    }

    /// Once rested: nothing scrolls, and the pointer is at the grid if it is
    /// over it.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rest = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(REST).await;
            _ = this.update_in(cx, |this, window, cx| {
                let on = this.at.is_some_and(|(_, seen)| seen.contains(&window.mouse_position()));
                if this.rested(on) {
                    cx.notify();
                }
            });
        }));
    }
}

/// The listener to lay over a grid: it follows the pointer for `state`.
pub(super) fn follow(state: &Entity<Pointing>) -> impl IntoElement {
    let (placed, heard) = (state.clone(), state.clone());
    canvas(
        move |bounds, window: &mut Window, cx: &mut App| {
            let seen = window.content_mask().bounds.intersect(&bounds);
            placed.update(cx, |p, cx| p.placed(bounds, seen, window, cx));
            window.insert_hitbox(bounds, HitboxBehavior::Normal)
        },
        move |_, hitbox, window, _| {
            let (state, pressed, released) = (heard.clone(), heard.clone(), heard.clone());
            let over = hitbox.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && over.is_hovered(window) {
                    pressed.update(cx, |p, cx| {
                        p.held = true;
                        p.set(true, cx);
                    });
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    released.update(cx, |p, _| p.clicked |= std::mem::replace(&mut p.held, false));
                }
            });
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                // A drag keeps what the press found.
                if phase == DispatchPhase::Capture && e.pressed_button.is_none() {
                    let on = hitbox.is_hovered(window);
                    state.update(cx, |p, cx| {
                        p.held = false;
                        p.set(on, cx);
                    });
                }
            });
            window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    heard.update(cx, |p, cx| p.set(false, cx));
                }
            });
        },
    )
    .absolute()
    .size_full()
    .top_0()
    .left_0()
}
