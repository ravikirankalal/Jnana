//! The session side of a query tab:
//!
//! - **Keep-alive.** A run that finds the session lost: the session
//!   reconnects once by itself and publishes it; the window routes that
//!   [`SessionNotice`] here, and it shows as one notice above the editor:
//!   "Reconnected to nfs-prod. Your last statement did not run; run it
//!   again." with Run again and Dismiss. Nothing re-runs on its own.
//! - **Production commits.** After a run on a connection that confirms
//!   commits, its writes are tied to the open transaction that
//!   [`Transactions`] projects from the session's events; the strip under the output bar offers Roll back and
//!   Commit with the auto-rollback countdown, and the gutter marks the
//!   statements waiting. DDL that MySQL and Oracle commit at once is asked
//!   about before it runs.
//! - **Held runs.** A tab restored at launch does not connect by itself: its
//!   table query waits until the window connects the connection.

use std::time::Instant;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use jnana_connections::{ConnStatus, Connections, SessionNotice};
use jnana_ui::AppIcon;

use super::{Message, OutputBody, QueryTab, RunKind, Tone};
use crate::txn::{self, RunWrites, TxEvent, Transactions};
use jnana_db::RollbackCause;

/// The user's Reconnect, waiting for the connection to say how it went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AwaitReconnect {
    /// Then send the failed run's statements again.
    pub run_again: bool,
}

/// The notice after a lost session was replaced.
pub(super) fn reconnected_text(name: &str) -> String {
    format!("Reconnected to {name}. Your last statement did not run; run it again.")
}

impl QueryTab {
    /// Holds (or releases) this tab's runs until its connection is open: a
    /// held tab never opens the session itself. The window holds the tabs
    /// it restores at launch and releases them when it connects.
    pub fn set_held(&mut self, held: bool, cx: &mut Context<Self>) {
        if self.held != held {
            self.held = held;
            cx.notify();
        }
    }

    /// Whether the tab waits for the window to connect its connection.
    pub fn is_held(&self) -> bool {
        self.held
    }

    /// The keep-alive notice shown above the editor, if any.
    pub fn session_notice(&self) -> Option<&SharedString> {
        self.notice.as_ref()
    }

    /// Says once, above the editor, that the session `name` was replaced
    /// and the last statement did not run.
    pub fn note_reconnected(&mut self, name: &str, cx: &mut Context<Self>) {
        self.notice = Some(reconnected_text(name).into());
        cx.notify();
    }

    /// Shows what the session said happened to it, routed here by the
    /// window: Jnana reconnected it after a loss (the notice above the
    /// editor), or could not (a message with Reconnect). A transaction the
    /// loss took with it is reported by [`Transactions`].
    pub fn apply_session_notice(&mut self, notice: &SessionNotice, cx: &mut Context<Self>) {
        let Some(id) = self.connection(cx) else { return };
        let during_run = self.running.is_some();
        match notice {
            SessionNotice::Reconnected { .. } => {
                if during_run {
                    self.run_notice = Some(true);
                }
                // Reconnected: the lost messages need no Reconnect any more.
                for m in &mut self.messages {
                    m.session_lost = false;
                }
                let name = Connections::global(cx).read(cx).profile(id).map(|p| p.display_name()).unwrap_or_default();
                self.note_reconnected(&name, cx);
            }
            SessionNotice::ReconnectFailed { message } => {
                if during_run {
                    self.run_notice = Some(false);
                }
                let mut m = Message::new(Tone::Error, "Couldn’t reconnect", Some(message.clone()));
                m.session_lost = true;
                self.messages.push(m);
                self.keep_one_reconnect();
            }
        }
        cx.notify();
    }

    /// Only the newest lost message offers Reconnect.
    fn keep_one_reconnect(&mut self) {
        let Some(last) = self.messages.iter().rposition(|m| m.session_lost) else { return };
        for m in &mut self.messages[..last] {
            m.session_lost = false;
        }
    }

    pub fn dismiss_session_notice(&mut self, cx: &mut Context<Self>) {
        if self.notice.take().is_some() {
            cx.notify();
        }
    }

    /// Run again: sends the statements of the run the lost session refused.
    pub fn run_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.notice = None;
        let kind = self.run_kind.unwrap_or(RunKind::Statement);
        match kind {
            // The file statements may have moved since; run what ran, as sent.
            RunKind::Script | RunKind::Statement | RunKind::Numbered(_) => {
                let (Some(id), Some(script)) = (self.connection(cx), self.last_script.clone()) else { return };
                let Some(connection) = Connections::global(cx).read(cx).connection(id) else { return };
                let row_limit = Connections::global(cx).read(cx).row_limit(cx);
                let total = jnana_db::sql::split_statements(&script, connection.engine()).len();
                let base = self.run_base;
                self.launch(script, total, kind, base, connection, row_limit, window, cx);
            }
            RunKind::Table => self.start(RunKind::Table, window, cx),
        }
        cx.notify();
    }

    /// Whether a run should wait instead of opening the session: the tab is
    /// held. A held tab keeps its table query pending (it runs once the
    /// window connects) but refuses the user's own SQL with a word.
    pub(super) fn hold_run(&mut self, kind: RunKind, id: uuid::Uuid, cx: &mut Context<Self>) -> bool {
        if !self.held {
            return false;
        }
        if kind == RunKind::Table {
            self.pending = Some(kind);
        } else {
            let name = Connections::global(cx).read(cx).profile(id).map(|p| p.display_name()).unwrap_or_default();
            self.show_problem(&format!("{name} isn’t connected"), Some("Connect it first: click its tab, or Connect in the window.".into()), cx);
        }
        cx.notify();
        true
    }

    /// The DDL in `statements` that commits at once and needs a yes first on
    /// this connection; `None` once confirmed for this run.
    pub(super) fn implicit_commit_check(&mut self, statements: &[String], cx: &Context<Self>) -> Option<(String, String)> {
        if std::mem::take(&mut self.ddl_confirmed) {
            return None;
        }
        let id = self.connection(cx)?;
        let profile = Connections::global(cx).read(cx).profile(id)?.clone();
        if !txn::confirms_commits(&profile) {
            return None;
        }
        let verb = statements.iter().find_map(|s| txn::implicit_commit(profile.engine, s))?;
        Some((verb, txn::connection_label(&profile)))
    }

    /// Asks about DDL that commits at once; Run starts the run again past
    /// the question.
    pub(super) fn confirm_ddl(&mut self, kind: RunKind, verb: String, label: String, window: &mut Window, cx: &mut Context<Self>) {
        let engine = self.engine(cx);
        let this = cx.entity().downgrade();
        txn::confirm_implicit_commit(&verb, engine, &label, window, cx, move |window, cx| {
            _ = this.update(cx, |this, cx| {
                this.ddl_confirmed = true;
                this.start_checked(kind, true, window, cx);
            });
        });
    }

    /// After a run: its lost message follows what the session said about
    /// its recovery (the notice may come before or after the run ends),
    /// and on a connection that confirms commits its writes are tied to the
    /// open transaction, for the gutter marks and the strip.
    pub(super) fn after_run(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.connection(cx) else { return };
        match self.run_notice.take() {
            Some(true) => {
                for m in &mut self.messages {
                    m.session_lost = false;
                }
            }
            Some(false) => self.keep_one_reconnect(),
            None => {}
        }
        let Some(profile) = Connections::global(cx).read(cx).profile(id).cloned() else { return };
        if !txn::confirms_commits(&profile) {
            return;
        }
        let mut run = RunWrites { tab: Some(cx.entity_id()), ..Default::default() };
        for output in &self.outputs {
            if !crate::classify_statement(&output.sql).is_change() {
                continue;
            }
            match &output.body {
                OutputBody::Affected(_) => {}
                // DELETE … RETURNING: the rows it returned are the rows it
                // changed (the session counts none).
                OutputBody::Rows(table) => run.returned_rows += table.read(cx).delegate().row_count() as u64,
                OutputBody::Error | OutputBody::Pending => continue,
            }
            run.statements.push(output.sql.clone());
            run.marks.extend(output.statement);
        }
        Transactions::ensure(cx).update(cx, |t, cx| t.record(id, run, cx));
    }

    /// The connection's status changed: the user's Reconnect ended, or not yet.
    pub(super) fn on_session_status(&mut self, id: uuid::Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wait) = self.awaiting_reconnect else { return };
        if self.connection(cx) != Some(id) {
            return;
        }
        let connections = Connections::global(cx).read(cx);
        match connections.status(id) {
            ConnStatus::Connected if !connections.is_lost(id) => {
                self.awaiting_reconnect = None;
                for m in &mut self.messages {
                    m.session_lost = false;
                }
                self.messages.push(Message::new(Tone::Success, "Reconnected", None));
                if wait.run_again && let Some(script) = self.last_script.clone() {
                    let connections = Connections::global(cx).read(cx);
                    if let Some(connection) = connections.connection(id) {
                        let row_limit = connections.row_limit(cx);
                        let total = jnana_db::sql::split_statements(&script, connection.engine()).len();
                        let kind = self.run_kind.unwrap_or(RunKind::Statement);
                        let base = self.run_base;
                        self.launch(script, total, kind, base, connection, row_limit, window, cx);
                    }
                }
                cx.notify();
            }
            ConnStatus::Failed(e) => {
                self.awaiting_reconnect = None;
                let mut message = Message::new(Tone::Error, "Couldn’t reconnect", Some(e));
                // The message's own Reconnect buttons stay for a manual retry.
                message.session_lost = true;
                self.messages.push(message);
                self.keep_one_reconnect();
                cx.notify();
            }
            _ => {}
        }
    }

    pub(super) fn on_tx_event(&mut self, event: &TxEvent, cx: &mut Context<Self>) {
        let marks = self.pending_commit_marks(cx);
        if marks != self.pending_marks {
            self.pending_marks = marks;
            cx.notify();
        }
        let mine = |id: &uuid::Uuid| self.connection(cx) == Some(*id);
        // Outcomes go to the tab whose writes they were, else to every tab
        // of the connection.
        let me = cx.entity_id();
        let for_me = |tab: &Option<gpui_kit::EntityId>| tab.is_none_or(|t| t == me);
        match event {
            TxEvent::Changed(id) if mine(id) => cx.notify(),
            TxEvent::Committed { connection, tab } if mine(connection) && for_me(tab) => {
                self.messages.push(Message::new(Tone::Success, "Committed", None));
                cx.notify();
            }
            TxEvent::RolledBack { connection, cause, tab } if mine(connection) && for_me(tab) => {
                let title = match cause {
                    RollbackCause::Timeout => "Rolled back: left open too long. Nothing was committed.",
                    RollbackCause::Server | RollbackCause::SessionLost => "The open transaction was rolled back by the server.",
                    RollbackCause::User | RollbackCause::Failed => "Rolled back. Nothing was committed.",
                };
                self.messages.push(Message::new(Tone::Info, title, None));
                cx.notify();
            }
            TxEvent::Gone(id) if mine(id) => {
                self.messages.push(Message::new(Tone::Info, jnana_db::TxnError::Gone.to_string(), None));
                cx.notify();
            }
            TxEvent::Failed { connection, message } if mine(connection) => {
                self.messages.push(Message::new(Tone::Error, "Couldn’t finish the transaction", Some(message.clone())));
                cx.notify();
            }
            _ => {}
        }
    }

    /// The statements (0-based) this tab's gutter marks as waiting for Commit.
    pub fn pending_commit_marks(&self, cx: &Context<Self>) -> Vec<usize> {
        let Some(id) = self.connection(cx) else { return Vec::new() };
        let Some(transactions) = Transactions::try_global(cx) else { return Vec::new() };
        match transactions.read(cx).pending(id) {
            Some(p) if p.tab() == Some(cx.entity_id()) => p.marks().to_vec(),
            _ => Vec::new(),
        }
    }

    /// The Production strip under the output bar: "Not committed yet. UPDATE
    /// changed 42 rows in nfs-prod (Production)." with Roll back, Commit and
    /// "Rolls back in 4:32 if left open".
    pub(super) fn render_commit_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.connection(cx)?;
        let transactions: Entity<Transactions> = Transactions::try_global(cx)?;
        let (txn_id, summary, remaining, busy) = {
            let t = transactions.read(cx);
            let pending = t.pending(id)?;
            let profile = Connections::global(cx).read(cx).profile(id)?;
            (pending.id(), pending.summary(&txn::connection_label(profile)), pending.remaining(Instant::now()), t.is_busy(id))
        };
        let theme = cx.theme().clone();
        let rollback = transactions.clone();
        let commit = transactions.clone();
        Some(
            h_flex()
                .id("commit-strip")
                .test_support()
                .role(gpui_kit::Role::Alert)
                .aria_label(SharedString::from(format!("Not committed yet. {summary}")))
                .flex_none()
                // 40px as drawn, on the 15px base.
                .h(rems(2.6667))
                .px_3()
                .gap_3()
                .text_xs()
                .text_color(theme.foreground)
                .bg(jnana_ui::tokens::warning_tint(cx))
                .border_b_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_2()
                        .child(Icon::new(AppIcon::Warning).small().text_color(theme.warning))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(gpui_kit::StyledText::new(SharedString::from(format!("Not committed yet. {summary}"))).with_highlights([(
                                    0.."Not committed yet.".len(),
                                    gpui_kit::HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() },
                                )])),
                        ),
                )
                .child(
                    h_flex()
                        .flex_none()
                        .gap_1p5()
                        .child(
                            Button::new("commit-strip-rollback")
                                .outline()
                                .small()
                                .label("Roll back")
                                .disabled(busy)
                                .on_click(move |_, _, cx| rollback.update(cx, |t, cx| t.rollback(id, txn_id, cx))),
                        )
                        .child(
                            txn::commit_button("commit-strip-commit")
                                .disabled(busy)
                                .on_click(move |_, _, cx| commit.update(cx, |t, cx| t.commit(id, txn_id, cx))),
                        ),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .id("commit-countdown")
                        .flex_none()
                        .text_color(theme.muted_foreground)
                        .children(remaining.map(|left| SharedString::from(txn::countdown_label(left)))),
                )
                .into_any_element(),
        )
    }

    /// The muted line under Messages while a commit is pending.
    pub(super) fn render_pending_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.connection(cx)?;
        let transactions = Transactions::try_global(cx)?;
        transactions.read(cx).pending(id)?;
        Some(
            div()
                .pt_2()
                .px_3()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("Transaction open. Nothing is committed until you choose Commit.")
                .into_any_element(),
        )
    }

    /// "Reconnected to nfs-prod. Your last statement did not run; run it
    /// again." above the editor, with Run again and Dismiss.
    pub(super) fn render_session_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = self.notice.clone()?;
        let theme = cx.theme().clone();
        Some(
            h_flex()
                .id("session-notice")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(text.clone())
                .flex_none()
                .justify_between()
                .gap_2()
                // 34px as drawn.
                .h(rems(2.2667))
                .pl_3()
                .pr_1p5()
                .text_xs()
                .text_color(theme.foreground)
                .bg(jnana_ui::tokens::primary_tint(cx))
                .border_b_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .min_w_0()
                        .gap_2()
                        .child(Icon::new(AppIcon::Reconnect).small().text_color(theme.primary))
                        .child(div().min_w_0().truncate().child(text)),
                )
                .child(
                    h_flex()
                        .flex_none()
                        .gap_1p5()
                        .child(
                            Button::new("session-notice-run")
                                .outline()
                                .small()
                                .label("Run again")
                                .on_click(cx.listener(|this, _, window, cx| this.run_again(window, cx))),
                        )
                        .child(
                            Button::new("session-notice-dismiss")
                                .ghost()
                                .xsmall()
                                .icon(AppIcon::Close)
                                .accessibility_label("Dismiss")
                                .on_click(cx.listener(|this, _, _, cx| this.dismiss_session_notice(cx))),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_says_nothing_ran() {
        assert_eq!(
            reconnected_text("nfs-prod"),
            "Reconnected to nfs-prod. Your last statement did not run; run it again."
        );
    }
}
