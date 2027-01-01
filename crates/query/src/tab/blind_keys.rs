//! What is pressed in a table tab while its rows aren't there (the chosen
//! cell's included) never changes them: after a letter typed then, letters,
//! Space, every key that changes data, ⌘Z and ⌘⇧Z do nothing until a pause,
//! a click, an arrow or Esc; and a key that changes data (↵, F2, ⌫ and
//! Delete, ⌘⇧N, paste), held
//! since then, does nothing on its repeats. ⌘↵ acts every time, except its
//! repeats once it has kept a text from the panel.
//!
//! A repeat is told by the key not having come up: the key event that says
//! so itself (`is_held`) reaches no one before a binding's action has run.
//!
//! macOS: AppKit sends a view no key-up while ⌘ is held. For a key held with
//! ⌘, ⌘ coming up is its release (a modifiers change does arrive).
//!
//! Not here: the arrows kept for the chosen cell while the rows load
//! (`table_tab`, `crate::table_query`'s `held_rows`), and a repeating letter
//! over a cell (`output_ui`, by `is_held`).

use std::time::{Duration, Instant};

use gpui_kit::{App, Context, Focusable as _, Keystroke, Modifiers, Subscription, Window};

use super::QueryTab;
use crate::grid::ResultsGrid;

/// A gap this long between letters ends the run of typing.
const PAUSE: Duration = Duration::from_secs(1);
/// A held key comes again within this (the longest delay before it repeats);
/// past it, its coming up went unheard.
const REPEAT_GAP: Duration = Duration::from_secs(2);

/// The key whose repeats do nothing: one at a time, as only the last key
/// pressed repeats.
pub(super) struct Held {
    key: String,
    /// Held with ⌘ (Ctrl off macOS).
    secondary: bool,
    /// When it last came down.
    last: Instant,
}

/// Whether a press of this key can change data in the rows.
fn changes_data(key: &Keystroke, secondary: bool) -> bool {
    match key.key.as_str() {
        "enter" => !secondary,
        "f2" | "backspace" | "delete" => true,
        "n" => secondary && key.modifiers.shift,
        "v" => secondary,
        "insert" => key.modifiers.shift,
        _ => false,
    }
}

impl QueryTab {
    /// Hears every key before it does anything, for the tab's life.
    pub(super) fn watch_blind_keys(cx: &mut Context<Self>) -> Subscription {
        let tab = cx.weak_entity();
        cx.intercept_keystrokes(move |event, window, cx| {
            _ = tab.update(cx, |tab, cx| tab.blind_key(&event.keystroke, window, cx));
        })
    }

    fn blind_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        if self.table.is_none() || !self.focus_handle.contains_focused(window, cx) {
            return;
        }
        let on_tab = self.focus_handle.is_focused(window);
        let rows = self.selected_table();
        let in_rows = rows.as_ref().is_some_and(|t| t.read(cx).focus_handle(cx).is_focused(window));
        // The executor's clock (a test's advances with it).
        let now: Instant = cx.background_executor().now();
        // The tab has the keyboard and the rows are still to come to it, or
        // they have it and the chosen cell's row isn't here.
        let away = (on_tab && (self.rows_under_way() || rows.as_ref().is_some_and(|t| t.read(cx).delegate().awaits_keys())))
            || (in_rows && rows.as_ref().is_some_and(|t| ResultsGrid::seeks_cell(t.read(cx))));
        let secondary = key.modifiers.secondary(cx);
        let run_or_keep = secondary && key.key == "enter";
        let held_again = self.held_key.as_ref().is_some_and(|held| {
            held.key == key.key && held.secondary == secondary && now.saturating_duration_since(held.last) < REPEAT_GAP
        });
        if held_again {
            if let Some(held) = self.held_key.as_mut() {
                held.last = now;
            }
            cx.stop_propagation();
            return;
        }
        // Any other key ends a hold. ⌘↵ is held only once it has kept a text
        // from the panel, so its repeats don't go on to run the query.
        let keeps = run_or_keep && !key.modifiers.shift && rows.as_ref().is_some_and(|t| t.read(cx).delegate().typing_in_panel());
        let holds = keeps || (away && changes_data(key, secondary));
        self.held_key = holds.then(|| Held { key: key.key.clone(), secondary, last: now });
        // In a text field (Find, a cell) the letters go where they are seen.
        if !on_tab && !in_rows {
            return;
        }
        let letter = !key.modifiers.platform
            && !key.modifiers.control
            && key.key_char.as_deref().is_some_and(|c| !c.chars().any(char::is_control));
        if away {
            if letter {
                self.typed_blind = Some(now);
            }
            return;
        }
        let Some(last) = self.typed_blind else { return };
        if now.saturating_duration_since(last) >= PAUSE || matches!(key.key.as_str(), "up" | "down" | "left" | "right" | "escape") {
            self.typed_blind = None;
        } else if letter
            || changes_data(key, secondary)
            || (secondary && key.key == "z")
            || (!key.modifiers.modified() && key.key == "space")
        {
            // Typing goes on: what would open or change a cell, or take a
            // change back, is part of it.
            self.typed_blind = Some(now);
            cx.stop_propagation();
        }
    }

    /// A key came up: its next coming down is a press.
    pub(super) fn key_released(&mut self, key: &str) {
        if self.held_key.as_ref().is_some_and(|held| held.key == key) {
            self.held_key = None;
        }
    }

    /// ⌘ came up: on macOS the only word that a key held with it did.
    pub(super) fn modifiers_released(&mut self, modifiers: Modifiers, cx: &App) {
        if !modifiers.secondary(cx) && self.held_key.as_ref().is_some_and(|held| held.secondary) {
            self.held_key = None;
        }
    }

    /// A click chooses anew: what is pressed after it is meant.
    pub(super) fn end_blind_typing(&mut self) {
        self.typed_blind = None;
        self.held_key = None;
    }
}
