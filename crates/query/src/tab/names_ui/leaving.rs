//! How long the note after a run stays: it goes by itself [`STAYS`] after it
//! was first drawn, and the time stands still while the pointer is over it or
//! the keyboard is on one of its buttons.
//!
//! Not here: what the note says, does and looks like ([`super`]).

use std::time::Duration;

use gpui_kit::{Context, FocusHandle, Subscription, Task, Window};

use super::QueryTab;

const STAYS: Duration = Duration::from_secs(6);

/// A note's own time. It goes with the note, so an old note's time never
/// takes a newer one away.
pub(super) struct Time {
    /// Around the note: its buttons have the keyboard inside it.
    pub(super) focus: FocusHandle,
    pointer: bool,
    keyboard: bool,
    /// The note has been drawn: a tab behind keeps its note waiting.
    seen: bool,
    /// Running while the note has been seen and nothing holds it.
    left: Option<Task<()>>,
    _keys: [Subscription; 2],
}

impl Time {
    /// A new note's time: it starts when the note is first drawn.
    pub(super) fn new(window: &mut Window, cx: &mut Context<QueryTab>) -> Self {
        let focus = cx.focus_handle();
        let _keys = [
            cx.on_focus_in(&focus, window, |this, window, cx| this.hold_name_note(None, Some(true), window, cx)),
            cx.on_focus_out(&focus, window, |this, _, window, cx| this.hold_name_note(None, Some(false), window, cx)),
        ];
        Self { focus, pointer: false, keyboard: false, seen: false, left: None, _keys }
    }

    /// Whether a frame with the note in it has something to tell: that it is
    /// seen, or that a pointer it was held by may have left it unheard.
    pub(super) fn wants_telling(&self) -> (bool, bool) {
        (!self.seen, self.pointer)
    }

    fn run(window: &mut Window, cx: &mut Context<QueryTab>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(STAYS).await;
            _ = this.update(cx, |this, cx| {
                this.name_note = None;
                cx.notify();
            });
        })
    }
}

impl QueryTab {
    /// The note stands in front of the person.
    pub(super) fn name_note_seen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(note) = self.name_note.as_mut() {
            note.time.seen = true;
        }
        self.hold_name_note(None, None, window, cx);
    }

    /// The pointer or the keyboard came to the note or left it (`None`: as it
    /// was). Held, its time stops; let go, it starts again.
    pub(super) fn hold_name_note(&mut self, pointer: Option<bool>, keyboard: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(time) = self.name_note.as_mut().map(|note| &mut note.time) else { return };
        time.pointer = pointer.unwrap_or(time.pointer);
        time.keyboard = keyboard.unwrap_or(time.keyboard);
        if time.pointer || time.keyboard {
            time.left = None;
        } else if time.seen && time.left.is_none() {
            time.left = Some(Time::run(window, cx));
        }
    }
}
