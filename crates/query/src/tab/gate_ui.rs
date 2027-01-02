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
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Context, SharedString, Window};
use jnana_connections::ConnectionRegistry;
use jnana_db::{ConfirmToken, Confirmation, Reason, Refusal, RefuseReason, RunRequest};
use jnana_ui::system::{DialogWords, Question as _, YesOrNo};

use super::{ConfirmAnswer, QueryTab, QueryTabEvent};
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

/// The question a query tab asks for `reasons` (its title, description and
/// yes button), so another place asking the same thing (an agent's
/// approval card) uses the same words. The reasons in the order the gate
/// gives them; `None` without one.
pub fn confirmation_question(reasons: &[Reason]) -> Option<(String, String, &'static str)> {
    let (title, _, ok) = reason_text(reasons.first()?);
    Some((title, description(reasons), ok))
}

/// The no button of the tab's confirmation.
pub const CONFIRM_CANCEL: &str = "Cancel";

/// The buttons the tab's confirmation for `reasons` shows, in the words on
/// screen, for telling an agent what the user is asked: "Run anyway or
/// Cancel". `None` without a reason.
pub fn confirmation_buttons(reasons: &[Reason]) -> Option<String> {
    let (_, _, ok) = reason_text(reasons.first()?);
    Some(format!("{ok} or {CONFIRM_CANCEL}"))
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
        // History remembers where the run came from (file or
        // tab), so a recent query can open there again.
        let base = self.source_request();
        let Some(key) = self.session_key(cx) else { return base };
        match ConnectionRegistry::global(cx).read(cx).txn(key) {
            Some(t) => RunRequest { expect_epoch: Some(t.epoch), expect_txn: Some(t.id), ..base },
            None => base,
        }
    }

    /// Asks the question of `confirmation`; on yes, `run` gets the token to
    /// send the same run again with. Cancel (or Esc) sends nothing and calls
    /// `cancelled`.
    pub(super) fn ask_confirmation(
        &mut self,
        confirmation: Confirmation,
        window: &mut Window,
        cx: &mut Context<Self>,
        cancelled: impl Fn(&mut Window, &mut App) + 'static,
        run: impl Fn(ConfirmToken, &mut Window, &mut App) + 'static,
    ) {
        let Confirmation { reasons, token } = confirmation;
        // Open for agents until answered (the caller may have said which
        // statement it asks about).
        if self.confirming.is_none() {
            let sql = self.last_script.as_deref().map(super::run::shown_script).unwrap_or_default();
            self.confirming = Some(super::ConfirmInfo { statement: None, sql, reasons: reasons.clone() });
        }
        cx.emit(QueryTabEvent::ConfirmOpened);
        let me = cx.entity().downgrade();
        let me_too = me.clone();
        let cancelled: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
            _ = me_too.update(cx, |tab, cx| {
                jnana_connections::acts::by_user(cx.entity_id(), jnana_connections::acts::Did::Denied, cx);
                tab.answer_confirmation(ConfirmAnswer::Cancelled, cx)
            });
            cancelled(window, cx);
        });
        // The dialog's handlers may be called more than once; the token
        // goes out once.
        let token = Rc::new(Cell::new(Some(token)));
        let spent = token.clone();
        let fire: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
            if let Some(t) = token.take() {
                _ = me.update(cx, |tab, cx| {
                    jnana_connections::acts::by_user(cx.entity_id(), jnana_connections::acts::Did::Allowed, cx);
                    tab.answer_confirmation(ConfirmAnswer::RunAnyway, cx)
                });
                run(t, window, cx);
            }
        });
        // Cancel, Esc: once, and only while the token is unspent.
        let cancel: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |window, cx| {
            if spent.take().is_some() {
                cancelled(window, cx);
            }
        });
        match reasons.first() {
            Some(Reason::ImplicitCommit { verb, engine }) => {
                let label = self
                    .connection(cx)
                    .and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id).map(txn::connection_label))
                    .unwrap_or_default();
                let (fire, cancel) = (fire.clone(), cancel.clone());
                // What is open on the session the run goes to, else what the
                // script will have opened by then.
                let open = self.session_key(cx).and_then(|key| ConnectionRegistry::global(cx).read(cx).txn(key).map(|t| (t.writes.len(), t.uncounted())));
                let open = open.or_else(|| {
                    let confirms = ConnectionRegistry::global(cx).read(cx).profile(self.connection(cx)?)?.confirms_commits();
                    let statements = jnana_db::sql::split_statements_in(self.last_script.as_deref()?, *engine, self.server_settings(cx));
                    jnana_db::gate::open_when_asked(None, &statements, *engine, confirms, verb)
                });
                txn::confirm_implicit_commit_or_cancel(
                    verb,
                    *engine,
                    &label,
                    open,
                    window,
                    cx,
                    move |window, cx| fire(window, cx),
                    move |window, cx| cancel(window, cx),
                );
            }
            Some(top) => {
                let (title, _, ok) = reason_text(top);
                let title = SharedString::from(title);
                let desc = SharedString::from(description(&reasons));
                window.open_alert_dialog(cx, move |dialog, _, _| {
                    let fire = fire.clone();
                    let cancel = cancel.clone();
                    let no = cancel.clone();
                    dialog
                        .title(DialogWords::new("confirm-title", title.clone()))
                        .description(DialogWords::new("confirm-text", desc.clone()))
                        .question(
                            YesOrNo::new(ok)
                                .dangerous()
                                .no(CONFIRM_CANCEL)
                                .on_yes(move |_, window, cx| fire(window, cx))
                                .on_no(move |_, window, cx| no(window, cx)),
                        )
                        // Esc.
                        .on_cancel(move |_, window, cx| {
                            cancel(window, cx);
                            true
                        })
                });
            }
            // A confirmation always has a reason; with none there is
            // nothing to ask.
            None => window.defer(cx, move |window, cx| fire(window, cx)),
        }
    }

    /// A run came back asking `confirmation` about `statement` (a file
    /// statement, 0-based; `None` for several or a selection): an answer
    /// given before for it ([`QueryTab::run_statement_confirmed`]) sends it
    /// at once; else the question opens ([`QueryTab::confirming`]) and yes
    /// sends it. `send` sends the run again with the token.
    pub(super) fn gate_asks(
        &mut self,
        confirmation: Confirmation,
        statement: Option<usize>,
        sql: String,
        send: Rc<dyn Fn(&mut Self, ConfirmToken, &mut Window, &mut Context<Self>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answered = self
            .preconfirmed
            .take()
            .is_some_and(|(ix, reasons)| statement == Some(ix) && confirmation.reasons.iter().all(|r| reasons.contains(r)));
        if answered {
            self.answer_confirmation(ConfirmAnswer::AnsweredBefore, cx);
            self.append_outputs = self.adds_to_the_run();
            send(self, confirmation.token, window, cx);
            return;
        }
        self.confirming = Some(super::ConfirmInfo { statement, sql, reasons: confirmation.reasons.clone() });
        let this = cx.entity().downgrade();
        let declined = this.clone();
        let cancelled = move |_: &mut Window, cx: &mut App| {
            _ = declined.update(cx, |this, cx| this.decline_confirmation(cx));
        };
        self.ask_confirmation(confirmation, window, cx, cancelled, move |token, window, cx| {
            let send = send.clone();
            _ = this.update(cx, |this, cx| {
                if this.running.is_some() {
                    return;
                }
                this.append_outputs = this.adds_to_the_run();
                send(this, token, window, cx);
            });
        });
    }

    /// Whether the statement just answered adds its results to earlier
    /// ones: it is one of a file run's parts.
    fn adds_to_the_run(&self) -> bool {
        self.stmt_offset > 0 || self.confirm_stop.is_some_and(|s| !s.prefix)
    }

    /// The confirmation was answered: it closes for agents, and the answer
    /// is kept ([`QueryTab::confirm_answer`]).
    pub(super) fn answer_confirmation(&mut self, answer: ConfirmAnswer, cx: &mut Context<Self>) {
        self.confirming = None;
        self.confirm_answer = Some(answer);
        cx.emit(QueryTabEvent::ConfirmAnswered(answer));
        cx.notify();
    }

    /// The tab's connection goes: a confirmation that waits is declined,
    /// nothing of it sent.
    pub fn withdraw_confirmation(&mut self, cx: &mut Context<Self>) {
        if self.confirming.is_some() {
            jnana_connections::acts::unanswered(cx.entity_id(), cx);
            self.decline_confirmation(cx);
        }
    }

    /// Cancel (or Esc) on the confirmation: nothing of the run was sent.
    /// A file run that stopped at it says what wasn't run.
    pub(super) fn decline_confirmation(&mut self, cx: &mut Context<Self>) {
        self.append_outputs = false;
        // The connection kept for the answer goes back (with nothing sent
        // on it, it is pinned only by what it already held).
        self.confirm_lease = None;
        if let Some(stop) = self.confirm_stop.take()
            && !stop.prefix
        {
            self.messages.push(messages::stopped_at_confirmation(stop.at + 1, stop.rest));
            // Nothing of it reached the server: the tab's own Activity says
            // so, where there is no run row to say it (phase 23).
            let sql = self.statement_sql(stop.at, cx);
            self.push_not_sent(super::not_sent::stopped_at_confirmation(stop.at + 1, stop.rest).statement(sql), cx);
            // Then one row per statement that was still waiting its turn, so
            // the user sees which they were, not only how many.
            self.push_not_run_after(stop.at, stop.rest, super::not_sent::Unsent::Confirmation, cx);
        }
        self.stmt_offset = 0;
        // An agent's COMMIT after it was held back too.
        self.tell_held_commit(cx);
        // A SQL*Plus command further on was never reached.
        self.end_sqlplus(Some(super::not_sent::Unsent::Confirmation), cx);
        self.move_when_idle(cx);
        cx.emit(QueryTabEvent::RunningChanged);
        cx.notify();
    }

    /// Shows a refused run: nothing of it was sent. The user reads it as a
    /// block in the tab's Activity, which comes forward on it; the agent
    /// reads the same words through `messages` (phase 23).
    pub(super) fn show_refusal(&mut self, refusal: &Refusal, cx: &mut Context<Self>) {
        let mut message = messages::for_refusal(refusal);
        // Earlier parts of this file run were sent: say only what is so.
        if self.stmt_offset > 0 && !matches!(refusal.reason, RefuseReason::SessionReplaced { .. }) {
            message.note = Some(messages::NOTHING_MORE_SENT.into());
        }
        // The gate refused it: it was never sent, so it is the tab's own
        // row, never a row in the statement log (phase 23).
        let note = message.note.clone().unwrap_or_else(|| messages::NOTHING_SENT.to_string());
        self.push_not_sent(super::not_sent::for_refusal(refusal, &note), cx);
        self.messages.push(message);
        self.txn_gone |= refusal.reason == RefuseReason::TxnGone;
        if refusal.reason == RefuseReason::SessionLost {
            self.keep_one_reconnect();
        }
        cx.notify();
    }

    /// The gate refused a part of `total` statements: its refusal is shown,
    /// and every statement behind the refused one is listed as not run,
    /// those of a file run's later parts too (phase 23). Without this they
    /// would be listed nowhere, since no statement *failed*.
    pub(super) fn stop_at_refusal(&mut self, refusal: &Refusal, total: usize, cx: &mut Context<Self>) {
        self.show_refusal(refusal, cx);
        let beyond = self.confirm_stop.take().map_or(0, |s| if s.prefix { s.rest + 1 } else { s.rest });
        if let Some(base) = self.run_base {
            let ran = self.outputs.len().saturating_sub(self.stmt_offset);
            self.push_not_run_after(base + ran, total.saturating_sub(ran + 1) + beyond, super::not_sent::Unsent::Refused, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::Engine;

    #[test]
    fn the_agent_is_told_the_buttons_on_screen() {
        let unbounded = Reason::UnboundedWrite { verb: "DELETE".into(), table: Some("orders".into()) };
        assert_eq!(confirmation_buttons(&[unbounded]).as_deref(), Some("Run anyway or Cancel"));
        assert_eq!(confirmation_buttons(&[]), None);
    }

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
