//! Settling a `run_file` step after its answer: a step that answered while
//! its statements still ran (or the file still waited for the connection) is
//! given its final word when the tab's run ends.
//!
//! Not here: the run itself or its answer (`run_file.rs`), or the words of
//! what was not sent (`unsent.rs`).

use gpui_kit::{AsyncApp, Entity};
use jnana_query::{QueryTab, Tone};
use uuid::Uuid;

use super::WAITING_OUTCOME;
use crate::agent_steps::AgentSteps;

/// A run_file step that answered while its statements still ran ("still
/// running") is settled when the tab's run ends: stopped, failed or done.
/// Its word was written once, at the answer, so the step's spinner in the
/// Agent panel never stopped (QA run 24, q24-d6). Only that step, only
/// once, and only while it still says it is running: a later run in the
/// tab is that run's own step.
///
/// The same for a step that answered while its file still waited for the
/// connection ("waiting for the connection"): it settles once the tab
/// neither waits nor runs. A connect that failed has no tab change event of
/// its own, so that wait is followed by the tab's notifications too.
pub(super) fn settle_when_ended(file: &Entity<QueryTab>, ix: usize, after: u64, slow: Option<String>, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let Some(connection) = file.read(cx).connection(cx) else { return };
        let end = Settle { tab: file.entity_id().as_u64(), connection, ix, after, slow };
        // Replaced by the user's press: over, whatever the tab does for them.
        let busy = |f: &QueryTab| !f.agent_wait_replaced() && (f.is_running() || f.is_waiting_for_connection());
        if !busy(file.read(cx)) {
            end.settle(never_sent(file.read(cx)), cx);
            return;
        }
        let done = std::rc::Rc::new(std::cell::Cell::new(false));
        let (on_end, on_notify, on_close) = (end.clone(), end.clone(), end);
        let (seen, seen_notify, seen_close) = (done.clone(), done.clone(), done);
        cx.subscribe(file, move |file, e: &jnana_query::QueryTabEvent, cx| {
            if seen.get() || !matches!(e, jnana_query::QueryTabEvent::RunningChanged) || busy(file.read(cx)) {
                return;
            }
            seen.set(true);
            on_end.settle(never_sent(file.read(cx)), cx);
        })
        .detach();
        if file.read(cx).is_waiting_for_connection() {
            cx.observe(file, move |file, cx| {
                if seen_notify.get() || busy(file.read(cx)) {
                    return;
                }
                seen_notify.set(true);
                on_notify.settle(never_sent(file.read(cx)), cx);
            })
            .detach();
        }
        // The tab closed before its run said it ended: settle on what was
        // logged, which may be nothing (then "outcome unknown").
        cx.observe_release(file, move |_, cx| {
            if !seen_close.replace(true) {
                on_close.settle(None, cx);
            }
        })
        .detach();
    });
}

/// The user's press took the place of the run while it waited.
const REPLACED: &str = "not run: the user ran something here";

/// Why the tab says nothing was sent, when it does: the file changed under
/// the card, or Jnana couldn't connect (its connect row with the driver's
/// error, `show_driver_problem`, not "Reconnecting…").
fn never_sent(f: &QueryTab) -> Option<&'static str> {
    if f.agent_wait_replaced() {
        return Some(REPLACED);
    }
    if f.off_card() {
        return Some("not run: the file changed");
    }
    let connect = f.messages().iter().any(|m| m.tone == Tone::Error) && f.not_sent_notes().iter().any(|n| n.key == "connect" && !n.not_run);
    connect.then_some("couldn't connect")
}

/// What [`settle_when_ended`] needs to settle one step.
#[derive(Clone)]
struct Settle {
    /// The tab's id, as its Activity rows carry it.
    tab: u64,
    connection: Uuid,
    /// The step's entry.
    ix: usize,
    /// The log's last seq before the run began.
    after: u64,
    /// The statement still running when the answer went.
    slow: Option<String>,
}

impl Settle {
    /// The word the step ends on, from the tab's statements logged since
    /// the run began: a stop first (a cancel ends the statement with the
    /// server's cancel error, which is no failure), then an error, and
    /// "done" only when the statement that was still running is among
    /// them. With no such evidence (the tab closed, the session was lost
    /// and nothing was logged) it claims nothing: "outcome unknown", which
    /// still ends the spinner.
    /// `never_sent`: why the tab says nothing was sent, which with nothing
    /// logged is the word, not "unknown".
    fn settle(&self, never_sent: Option<&'static str>, cx: &mut gpui_kit::App) {
        let ended: Vec<jnana_db::ActivityEntry> = jnana_connections::StatementLog::try_global(cx)
            .map(|l| l.read(cx).activity().since(self.after).into_iter().filter(|e| e.tab == Some(self.tab)).collect())
            .unwrap_or_default();
        // The logged SQL may carry the statement's name line, or lack its
        // trailing semicolon, so a row containing the statement counts.
        // (Never the other way: a guard's short "ROLLBACK" would match.)
        let slow_ended = self
            .slow
            .as_deref()
            .map(|s| s.trim().trim_end_matches(';').trim())
            .filter(|s| !s.is_empty())
            .is_some_and(|s| ended.iter().any(|e| e.sql.contains(s)));
        // Replaced: what is logged since is the user's own.
        let outcome = if never_sent == Some(REPLACED) {
            REPLACED
        } else if ended.iter().any(|e| e.cancelled_by.is_some() || jnana_activity::groups::cancelled(e)) {
            "stopped"
        } else if ended.iter().any(|e| e.status.is_err()) {
            "failed"
        } else if slow_ended {
            "done"
        } else {
            never_sent.filter(|_| ended.is_empty()).unwrap_or("outcome unknown")
        };
        let (connection, ix) = (self.connection, self.ix);
        let Some(steps) = AgentSteps::try_global(cx) else { return };
        steps.update(cx, |s, cx| {
            if s.entries(connection).get(ix).is_some_and(|e| matches!(e.outcome.as_deref(), Some("still running" | WAITING_OUTCOME))) {
                s.update(connection, ix, |e| e.outcome = Some(outcome.to_string()), cx);
            }
        });
    }
}
