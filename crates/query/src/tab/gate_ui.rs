//! The policy gate's answers in a query tab (phase 4, step 2.2).
//!
//! The session decides what needs a yes and what is refused
//! ([`jnana_db::gate`]); the tab only shows it:
//!
//! - **A confirmation.** The run comes back unsent with its reasons and a
//!   token. The tab asks with the dialog of the most important reason (an
//!   UPDATE or DELETE without WHERE, DDL that commits at once, EXPLAIN
//!   ANALYZE of a write) and, on yes, sends the same run again with the
//!   token. The token is bound to the statements, so an edit in between
//!   asks again.
//! - **A refusal.** Nothing of the run was sent: one Messages entry with the
//!   reason, the statement and "Nothing in this run was sent."
//! - **The session the user saw.** A run on a connection with an open
//!   transaction names the session and transaction it continues, so a run
//!   that would land on a fresh session after a loss is refused instead of
//!   committing on its own.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::{App, Context, SharedString, Window};
use jnana_connections::ConnectionRegistry;
use jnana_db::{ConfirmToken, Confirmation, Reason, Refusal, RefuseReason, RunRequest};

use super::{OutputKind, QueryTab};
use crate::messages;
use crate::txn;

/// A reason's question: title, description and the yes button's label.
pub(crate) fn reason_text(reason: &Reason) -> (String, String, &'static str) {
    match reason {
        Reason::UnboundedWrite { verb, table } => (
            match table {
                Some(t) => format!("Run {verb} on every row of {t}?"),
                None => format!("Run {verb} on every row?"),
            },
            "The statement has no WHERE clause, so it changes the whole table.".into(),
            "Run anyway",
        ),
        Reason::ImplicitCommit { verb, engine } => (txn::implicit_commit_title(verb, *engine), String::new(), "Run"),
        Reason::AnalyzeRuns { verb } => (
            format!("Run {verb} to measure its plan?"),
            "Explain analyze executes the statement on the server, with its effects.".into(),
            "Explain analyze",
        ),
    }
}

/// The description of a question with more than one reason: the first
/// reason's, then each other reason as a sentence.
pub(crate) fn description(reasons: &[Reason]) -> String {
    let mut lines: Vec<String> = Vec::new();
    for (i, reason) in reasons.iter().enumerate() {
        let (title, desc, _) = reason_text(reason);
        if i == 0 {
            if !desc.is_empty() {
                lines.push(desc);
            }
        } else {
            lines.push(title);
        }
    }
    lines.join(" ")
}

impl QueryTab {
    /// The request for a new run: on a connection with an open transaction,
    /// the session and transaction the user sees, so a run that would land
    /// on a newer session is refused ([`RefuseReason::SessionReplaced`]).
    pub(super) fn run_request(&self, cx: &App) -> RunRequest {
        // Only the connection the tab holds: a transaction on any other is
        // another tab's.
        // History remembers the file the run came from, so a recent query
        // can open in it again.
        let source_file = self.file_path().map(Path::to_path_buf);
        let Some(key) = self.session_key(cx) else { return RunRequest { source_file, ..RunRequest::default() } };
        match ConnectionRegistry::global(cx).read(cx).txn(key) {
            Some(t) => RunRequest { expect_epoch: Some(t.epoch), expect_txn: Some(t.id), source_file, ..RunRequest::default() },
            None => RunRequest { source_file, ..RunRequest::default() },
        }
    }

    /// Asks the question of `confirmation`; on yes, `run` gets the token to
    /// send the same run again with. Cancel sends nothing.
    pub(super) fn ask_confirmation(
        &mut self,
        confirmation: Confirmation,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl Fn(ConfirmToken, &mut Window, &mut App) + 'static,
    ) {
        let Confirmation { reasons, token } = confirmation;
        // The dialog's handlers may be called more than once; the token
        // goes out once.
        let token = Rc::new(Cell::new(Some(token)));
        let fire: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
            if let Some(t) = token.take() {
                run(t, window, cx);
            }
        });
        match reasons.first() {
            Some(Reason::ImplicitCommit { verb, engine }) => {
                let label = self
                    .connection(cx)
                    .and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id).map(txn::connection_label))
                    .unwrap_or_default();
                let fire = fire.clone();
                txn::confirm_implicit_commit(verb, *engine, &label, window, cx, move |window, cx| fire(window, cx));
            }
            Some(top) => {
                let (title, _, ok) = reason_text(top);
                let title = SharedString::from(title);
                let desc = SharedString::from(description(&reasons));
                window.open_alert_dialog(cx, move |dialog, _, _| {
                    let fire = fire.clone();
                    dialog
                        .confirm()
                        .title(title.clone())
                        .description(desc.clone())
                        .ok_text(ok)
                        .ok_variant(ButtonVariant::Danger)
                        .cancel_text("Cancel")
                        .on_ok(move |_, window, cx| {
                            fire(window, cx);
                            true
                        })
                });
            }
            // A confirmation always has a reason; with none there is
            // nothing to ask.
            None => fire(window, cx),
        }
    }

    /// Shows a refused run in Messages: nothing of it was sent.
    pub(super) fn show_refusal(&mut self, refusal: &Refusal, cx: &mut Context<Self>) {
        self.messages.push(messages::for_refusal(refusal));
        if refusal.reason == RefuseReason::SessionLost {
            self.keep_one_reconnect();
        }
        self.output_kind = OutputKind::Messages;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::Engine;

    #[test]
    fn questions_per_reason() {
        let unbounded = Reason::UnboundedWrite { verb: "DELETE".into(), table: Some("orders".into()) };
        assert_eq!(reason_text(&unbounded).0, "Run DELETE on every row of orders?");
        let analyze = Reason::AnalyzeRuns { verb: "UPDATE".into() };
        assert_eq!(reason_text(&analyze).0, "Run UPDATE to measure its plan?");
        let ddl = Reason::ImplicitCommit { verb: "ALTER TABLE".into(), engine: Engine::Oracle };
        assert_eq!(reason_text(&ddl).0, "ALTER TABLE commits immediately on Oracle and can’t be rolled back.");
        assert_eq!(
            description(&[unbounded, ddl]),
            "The statement has no WHERE clause, so it changes the whole table. ALTER TABLE commits immediately on Oracle and can’t be rolled back."
        );
    }
}
