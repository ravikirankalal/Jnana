//! The terminal's name: the one its user (or its agent) gave, else the one
//! the shell numbers it with. A given name is kept with the saved blocks, and
//! the shell's naming never overwrites it.
//!
//! Not here: the numbering (the app's `workspace/terminal_ui.rs`), query names
//! on blocks (`naming`), writing the file (`outcome`).

use gpui_kit::{Context, SharedString};

use super::{TerminalEvent, TerminalTab};
use crate::store::TabName;

/// The longest name a terminal takes, in characters.
pub const MAX_TAB_NAME: usize = 60;

impl TerminalTab {
    /// What the terminal is called everywhere.
    pub fn title(&self) -> SharedString {
        self.given.as_ref().map_or_else(|| self.title.clone(), |n| n.text.clone())
    }

    /// The name the shell gave it, under any given one.
    pub fn jnana_title(&self) -> SharedString {
        self.title.clone()
    }

    /// The shell numbers a connection's terminals ("Terminal 2"). A given
    /// name stays on show over it.
    pub fn set_title(&mut self, title: SharedString, cx: &mut Context<Self>) {
        if self.title != title {
            self.title = title;
            cx.emit(TerminalEvent::TitleChanged);
            cx.notify();
        }
    }

    pub fn given_name(&self) -> Option<&TabName> {
        self.given.as_ref()
    }

    /// The terminal passes to another agent: a name the last one gave ends,
    /// as it says nothing of the new one's work. The user's stays.
    pub fn end_agent_name(&mut self, cx: &mut Context<Self>) {
        if self.given.as_ref().is_some_and(|n| n.agent.is_some()) {
            self.set_given_name("", None, cx);
        }
    }

    /// Names the terminal for `agent` (`None`: its user), on one line and no
    /// longer than [`MAX_TAB_NAME`]. A blank name goes back to the shell's.
    pub fn set_given_name(&mut self, name: &str, agent: Option<String>, cx: &mut Context<Self>) {
        let text: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_TAB_NAME).collect();
        self.given = (!text.is_empty()).then(|| TabName { text: text.into(), agent });
        self.save(cx);
        cx.emit(TerminalEvent::TitleChanged);
        cx.notify();
    }
}
