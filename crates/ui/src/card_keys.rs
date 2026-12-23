//! The keys of a card that lets an agent's statement through, wherever the
//! card stands: none until the user puts the keyboard on it (a click, or Tab
//! to one of its buttons); then ↵ answers and Esc declines, and clicking
//! elsewhere takes them away. A host never focuses a card it shows.
//!
//! A host keeps one [`CardKeys`], wraps its card with [`CardKeys::hold`],
//! handles [`CardAllow`] on an ancestor only while [`CardKeys::is_focused`],
//! declines on Esc only while [`CardKeys::has_focus`], and draws each key's
//! hint only while that is true.
//!
//! Not here: what a card shows and what answering it does (the terminal's
//! write card and Run box, the query tab's delete card).

use gpui_kit::{
    App, Div, FocusHandle, InteractiveElement as _, MouseButton, MouseDownEvent, Window, actions,
};

actions!(
    agent_card,
    [
        /// ↵ with the keyboard on a waiting card.
        CardAllow,
    ]
);

/// The key context of a waiting card itself, so its keys work nowhere else.
pub const CARD_CONTEXT: &str = "AgentCard";

/// One card's claim on the keyboard.
#[derive(Clone)]
pub struct CardKeys(FocusHandle);

impl CardKeys {
    pub fn new(cx: &App) -> Self {
        Self(cx.focus_handle())
    }

    /// `card` as a place the keyboard can be put. A click focuses it (a
    /// field or button inside keeps its own focus), tells the host through
    /// `taken`, and goes no further.
    pub fn hold(&self, card: Div, taken: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static) -> Div {
        let focus = self.0.clone();
        card.track_focus(&self.0).key_context(CARD_CONTEXT).on_mouse_down(MouseButton::Left, move |event, window, cx| {
            if !focus.contains_focused(window, cx) {
                window.focus(&focus, cx);
            }
            taken(event, window, cx);
            cx.stop_propagation();
        })
    }

    /// The keyboard is on the card or something in it: Esc is its decline.
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.0.contains_focused(window, cx)
    }

    /// The keyboard is on the card itself: ↵ answers it (a focused button
    /// inside answers for itself).
    pub fn is_focused(&self, window: &Window) -> bool {
        self.0.is_focused(window)
    }

    /// The card's own focus, for a host or a test to put the keyboard there.
    pub fn handle(&self) -> &FocusHandle {
        &self.0
    }
}
