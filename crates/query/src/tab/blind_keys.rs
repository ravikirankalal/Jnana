//! What is typed in a table tab while its rows aren't there never runs on
//! into a cell: after a letter typed then, letters do nothing once the rows
//! are here, until a pause, a click or a key that is no letter.
//!
//! Not here: the arrows kept for the chosen cell while the rows load
//! (`table_tab`, `crate::table_query`'s `held_rows`).

use std::time::{Duration, Instant};

use gpui_kit::{Context, Focusable as _, Keystroke, Subscription, Window};

use super::QueryTab;

/// A gap this long between letters ends the run of typing.
const PAUSE: Duration = Duration::from_secs(1);

impl QueryTab {
    /// Hears every key before it does anything, for the tab's life.
    pub(super) fn watch_blind_keys(cx: &mut Context<Self>) -> Subscription {
        let tab = cx.weak_entity();
        cx.intercept_keystrokes(move |event, window, cx| {
            _ = tab.update(cx, |tab, cx| tab.blind_key(&event.keystroke, window, cx));
        })
    }

    fn blind_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        if self.table.is_none() {
            return;
        }
        let on_tab = self.focus_handle.is_focused(window);
        let rows = self.selected_table();
        let in_rows = rows.as_ref().is_some_and(|t| t.read(cx).focus_handle(cx).is_focused(window));
        // In a text field (Find, a cell) the letters go where they are seen.
        if !on_tab && !in_rows {
            return;
        }
        let letter = !key.modifiers.platform
            && !key.modifiers.control
            && key.key_char.as_deref().is_some_and(|c| !c.chars().any(char::is_control));
        // The executor's clock (a test's advances with it).
        let now: Instant = cx.background_executor().now();
        // The tab has the keyboard and the rows are still to come to it.
        let away = on_tab && (self.rows_under_way() || rows.as_ref().is_some_and(|t| t.read(cx).delegate().awaits_keys()));
        if away {
            if letter {
                self.typed_blind = Some(now);
            }
            return;
        }
        match self.typed_blind {
            Some(last) if letter && now.saturating_duration_since(last) < PAUSE => {
                self.typed_blind = Some(now);
                cx.stop_propagation();
            }
            _ => self.typed_blind = None,
        }
    }

    /// A click chooses anew: what is typed after it is meant.
    pub(super) fn end_blind_typing(&mut self) {
        self.typed_blind = None;
    }
}
