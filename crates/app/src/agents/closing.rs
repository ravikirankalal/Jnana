//! A connection the user takes away (Close connection, End session, Delete):
//! every question an agent waits at there is answered at once, nothing of it
//! runs, and a call still waiting or running can ask why
//! ([`gone_since`]). The one place for it.
//!
//! Not here: closing one terminal or tab (`workspace/terminal_ui.rs`),
//! Release (`workspace/agent_status_ui.rs`), or the words of each call's
//! answer (the module that waits).

use std::collections::HashMap;
use std::time::Instant;

use gpui_kit::{App, Entity, Window};
use jnana_query::QueryTab;
use jnana_terminal::TerminalTab;
use uuid::Uuid;

/// How the connection went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gone {
    Closed,
    Ended,
    Deleted,
}

impl Gone {
    /// Why nothing more happens there, as a sentence's end.
    pub(crate) fn why(self) -> &'static str {
        match self {
            Gone::Closed => "the user closed the connection",
            Gone::Ended => "the user ended the connection's session",
            Gone::Deleted => "the user deleted the connection",
        }
    }
}

/// Whether `why` is one of [`Gone::why`]'s.
pub(super) fn is_gone(why: &str) -> bool {
    [Gone::Closed, Gone::Ended, Gone::Deleted].iter().any(|g| g.why() == why)
}

#[derive(Default)]
struct Book(HashMap<Uuid, (Instant, Gone)>);
impl gpui_kit::Global for Book {}

/// How `connection` was taken away since `since`, if it was.
pub(super) fn gone_since(connection: Uuid, since: Instant, cx: &App) -> Option<Gone> {
    cx.try_global::<Book>()?.0.get(&connection).filter(|(at, _)| *at >= since).map(|(_, gone)| *gone)
}

/// `connection` goes (`gone`), with `terminals` and `files` on it: answers
/// every question waiting there. Called before anything there is closed or
/// cancelled.
pub(crate) fn connection_gone(connection: Uuid, gone: Gone, terminals: &[Entity<TerminalTab>], files: &[Entity<QueryTab>], window: &mut Window, cx: &mut App) {
    cx.default_global::<Book>().0.insert(connection, (Instant::now(), gone));
    let why = gone.why();
    for tab in terminals {
        // The write card, or a write held for the user's Commit.
        super::approval::cancel_approvals(tab, why, cx);
        tab.update(cx, |t, cx| {
            // A rollback that follows is the user's, not the last runner's.
            if gone != Gone::Ended {
                t.note_closed_by_user();
            }
            // A statement put in the prompt for the user to run.
            t.withdraw_ask(why, window, cx);
            // Jnana's own question (Run anyway).
            if t.confirming() {
                t.dismiss_confirm(cx);
            }
        });
    }
    for file in files {
        file.update(cx, |f, cx| {
            f.cancel_delete_ask(cx);
            f.withdraw_confirmation(cx);
        });
    }
}
