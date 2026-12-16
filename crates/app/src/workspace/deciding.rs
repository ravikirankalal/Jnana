//! The user is deciding (the user's rule, 16 Dec: "Agent should not be able
//! to perform any action outside the preferences window when and until it
//! is open. The same applies for any other overlay panel or prompt."):
//! while Preferences, any dialog or sheet (the palette, the connection
//! dialog, a merge, a confirmation), the Connections popover, or a prompt
//! waiting for the user (a write card, a Run box, a Run anyway question,
//! the first connect's Allow) is open, no agent action starts anywhere. One
//! check, [`Workspace::user_is_deciding`], which every tool path asks. The
//! Commit bar is not a prompt: it holds nothing.

use gpui_kit::{App, Entity, Window};

use super::Workspace;

/// What the user is deciding, in words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deciding {
    /// What is open: "Preferences is open", "a write card is waiting in
    /// Terminal 2".
    pub what: String,
    /// The agent's waiting words (Line 2, the status bar, the Agent panel):
    /// "Waiting for you to close Preferences", "Waiting for your answer in
    /// Terminal 2".
    pub waiting: String,
}

impl Deciding {
    fn answer_in(what: String, place: &str) -> Self {
        Self { what, waiting: format!("Waiting for your answer in {place}") }
    }

    fn close(what: String, name: &str) -> Self {
        Self { what, waiting: format!("Waiting for you to close {name}") }
    }
}

impl Workspace {
    /// What the user is deciding in this window now, if anything: the one
    /// check every agent tool asks before it starts.
    pub fn user_is_deciding(this: &Entity<Self>, window: &mut Window, cx: &mut App) -> Option<Deciding> {
        if let Some(d) = Self::prompt_waiting(this, cx) {
            return Some(d);
        }
        if let Some(name) = first_connect_asking(cx) {
            return Some(Deciding { what: format!("Jnana is asking whether to allow {name}"), waiting: format!("Waiting for your answer to Allow {name}") });
        }
        if this.read(cx).pool_popover.is_some() {
            return Some(Deciding::close("the Connections popover is open".into(), "the Connections popover"));
        }
        // Preferences, the palette, the connection dialog, a merge, any
        // confirmation: a kit dialog or sheet.
        if super::overlay_open(window, cx) {
            return Some(if crate::preferences::preferences_open(cx) {
                Deciding::close("Preferences is open".into(), "Preferences")
            } else {
                Deciding::close("a dialog is open in Jnana".into(), "the dialog")
            });
        }
        None
    }

    /// A prompt in one of this window's tabs that waits for the user.
    fn prompt_waiting(this: &Entity<Self>, cx: &App) -> Option<Deciding> {
        let ws = this.read(cx);
        for tab in ws.terminal_tabs() {
            let t = tab.read(cx);
            let place = t.title().to_string();
            if t.confirming() {
                return Some(Deciding::answer_in(format!("Jnana's question (Run anyway, or Esc) is waiting in {place}"), &place));
            }
            // A write held by the user's open transaction has no card.
            if t.awaits_approval() && !t.holds_write() {
                return Some(Deciding::answer_in(format!("a write card is waiting in {place}"), &place));
            }
            if t.ask().is_some() {
                return Some(Deciding::answer_in(format!("a Run box is waiting in {place}"), &place));
            }
        }
        for tab in ws.query_tabs() {
            let q = tab.read(cx);
            if q.confirming().is_some() {
                let place = q.title().to_string();
                return Some(Deciding::answer_in(format!("Jnana's question (Run anyway, or Esc) is waiting in {place}"), &place));
            }
        }
        None
    }
}

/// The agent the first connect's "Allow … to use Jnana?" asks about, while
/// it is up.
fn first_connect_asking(cx: &App) -> Option<String> {
    let asks = cx.try_global::<crate::agents::asks::Asks>()?;
    let key = asks.asking().next()?;
    Some(key.strip_prefix("client:").unwrap_or(key).split('\n').next().unwrap_or_default().to_string())
}
