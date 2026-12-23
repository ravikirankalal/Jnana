//! Whether the pointer is at a grid: at once when it moves over it, not while
//! the grid moves (its log scrolling), and again once it has rested there.
//!
//! Not here: what else keeps a grid live and what live means
//! ([`super`]), drawing the still grid (`crate::grid`).

use std::time::Duration;

use gpui_kit::{
    App, Bounds, Context, DispatchPhase, Entity, HitboxBehavior, IntoElement, MouseExitEvent, MouseMoveEvent, Pixels, Styled as _, Task, Window, canvas,
};

/// How long a grid must stay put under the pointer.
const REST: Duration = Duration::from_millis(150);

#[derive(Default)]
pub(super) struct Pointing {
    on: bool,
    /// Where the grid showed when it was last drawn.
    at: Option<Bounds<Pixels>>,
    /// The one timer, restarted each time the grid moves.
    rest: Option<Task<()>>,
}

impl Pointing {
    pub(super) fn on(&self) -> bool {
        self.on
    }

    /// The pointer is at the grid, or is not: decided now.
    pub(super) fn set(&mut self, on: bool, cx: &mut Context<Self>) {
        self.rest = None;
        if self.on != on {
            self.on = on;
            cx.notify();
        }
    }

    /// The grid was drawn at `seen`. If it moved, nobody is at it until it
    /// has stayed there for [`REST`].
    fn placed(&mut self, seen: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.at == Some(seen) {
            return;
        }
        self.at = Some(seen);
        if std::mem::replace(&mut self.on, false) {
            // A frame is being drawn: tell of it in the next.
            let id = cx.entity_id();
            window.on_next_frame(move |_, cx| cx.notify(id));
        }
        self.rest = seen.contains(&window.mouse_position()).then(|| {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(REST).await;
                _ = this.update_in(cx, |this, window, cx| {
                    if this.at.is_some_and(|at| at.contains(&window.mouse_position())) && !this.on {
                        this.on = true;
                        cx.notify();
                    }
                });
            })
        });
    }
}

/// The listener to lay over a grid: it follows the pointer for `state`.
pub(super) fn follow(state: &Entity<Pointing>) -> impl IntoElement {
    let (placed, heard) = (state.clone(), state.clone());
    canvas(
        move |bounds, window: &mut Window, cx: &mut App| {
            let seen = window.content_mask().bounds.intersect(&bounds);
            placed.update(cx, |p, cx| p.placed(seen, window, cx));
            window.insert_hitbox(bounds, HitboxBehavior::Normal)
        },
        move |_, hitbox, window, _| {
            let state = heard.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                // A drag keeps what the press found.
                if phase == DispatchPhase::Capture && e.pressed_button.is_none() {
                    let on = hitbox.is_hovered(window);
                    state.update(cx, |p, cx| p.set(on, cx));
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
