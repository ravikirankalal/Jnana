//! What a file run is, as plain data: which part of the file a run starts
//! (`Which`), what one or more runs of a tab left (`FileRun`, its `Ran`
//! receipts) and how the user answered the tab's question (`Asked`).
//!
//! Not here: starting or waiting for a run (`segments.rs`), turning the data
//! into the agent's answer (`answer.rs`, `unsent.rs`, `confirm.rs`).
//! (Kept as one module: these types are one concept, a run's state.)

use serde_json::Value;

/// How the user answered the file tab's confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Asked {
    /// Run anyway: the statement ran.
    Confirmed,
    /// Cancel (Esc): it didn't run.
    Declined,
    /// Still open after the wait.
    Unanswered,
    /// No dialog: the user's Run it on the approval card, which showed
    /// the same question, answered it.
    OnCard,
}

/// What one or more runs of a file tab left: receipts in order, Messages,
/// the last result shown, the first error.
#[derive(Default)]
pub(super) struct FileRun {
    pub(super) timed_out: bool,
    /// One part's run (run_once): wait_ms ended while the tab still waited
    /// for its connection, so nothing of the part started.
    pub(super) waiting_for_connection: bool,
    /// One part's run (run_once): it waited for its connection and was then
    /// stopped (Esc) before it started; nothing of it was sent.
    pub(super) stopped_waiting: bool,
    /// A stop came before a part was run: why it, and all after it, was
    /// kept back.
    pub(super) halted: Option<&'static str>,
    pub(super) ran: Vec<Ran>,
    pub(super) shown_ix: usize,
    pub(super) result: Option<Value>,
    pub(super) error_text: Option<String>,
    pub(super) messages: Vec<Value>,
    pub(super) asked: Option<Asked>,
    /// The agent's COMMIT that Confirm commits held (not sent).
    pub(super) held: Option<jnana_query::HeldCommit>,
    /// The SQL*Plus command the run stopped at (not sent, nor anything
    /// after it).
    pub(super) sqlplus: Option<jnana_query::SqlPlusStop>,
    /// The user closed the tab (or disconnected) while this run went on.
    pub(super) left: Option<jnana_query::Left>,
    /// The last statement run ended by a cancel someone asked for: its
    /// error is no failure.
    pub(super) stopped: bool,
    /// The tab opened its own question after all (statement, 1-based, and
    /// the user's answer): never expected, said as it happened.
    pub(super) dialog: Option<(usize, Asked)>,
    /// The first statement (1-based) of the parts never sent, when the run
    /// stopped between them.
    pub(super) unsent: Option<usize>,
    /// The last statement (1-based) of the part still running when wait_ms
    /// ended: the statements after the slow one, up to here, still run.
    pub(super) part_end: Option<usize>,
    /// The part (first and last statement, 1-based) that was still waiting
    /// for its connection when wait_ms ended: none of it started. The tab
    /// runs it once the connection opens (nothing, if the connect fails
    /// or the user stops waiting); the parts after it are never sent.
    pub(super) connecting: Option<(usize, usize)>,
}

impl FileRun {
    /// Adds the next run's: its receipts after these, its result shown.
    /// Adds the next segment's run. A file run the tab stopped at a
    /// question keeps its earlier receipts and Messages on the tab, so what
    /// was already counted (the same file statement, the same message) is
    /// left out.
    pub(super) fn add(&mut self, next: FileRun) {
        self.timed_out |= next.timed_out;
        let shown = next.ran.get(next.shown_ix).map(|r| r.statement);
        // As the latest part that ran anything ended.
        if !next.ran.is_empty() {
            self.stopped = next.stopped;
        }
        let mut fresh = Vec::new();
        for r in next.ran {
            if r.statement.is_none() || !self.ran.iter().any(|old| old.statement == r.statement) {
                fresh.push(r);
            }
        }
        self.ran.extend(fresh);
        if next.result.is_some() {
            self.result = next.result;
            if let Some(ix) = shown.and_then(|s| self.ran.iter().rposition(|r| r.statement == s)) {
                self.shown_ix = ix;
            }
        }
        self.error_text = self.error_text.take().or(next.error_text);
        for m in next.messages {
            if !self.messages.contains(&m) {
                self.messages.push(m);
            }
        }
        self.asked = next.asked.or(self.asked);
        self.held = next.held.or(self.held.take());
        self.sqlplus = next.sqlplus.or(self.sqlplus.take());
        self.left = self.left.or(next.left);
    }
}

/// What a file run starts.
#[derive(Clone, Debug)]
pub(super) enum Which {
    Script,
    /// One statement (1-based).
    One(usize),
    /// Statements a..=b (1-based) in one go: the tab pauses at one it asks
    /// about, and goes on only on the user's yes. An agent's range holds
    /// none that asks ([`super::segments::plan_segments`]).
    Range(usize, usize),
    /// One statement sent with every reason the tab could ask about
    /// already answered: no question for an agent's statement.
    Answered(usize, Vec<jnana_db::Reason>),
}

/// One statement of a file run, as the tab's receipt tells it.
#[derive(Clone, Debug)]
pub(super) struct Ran {
    /// The file statement (0-based) it came from.
    pub(super) statement: Option<usize>,
    pub(super) sql: String,
    pub(super) elapsed_ms: u64,
    /// "pending", "rows", "affected" or "error".
    pub(super) body: &'static str,
    pub(super) rows: Option<usize>,
    pub(super) affected: Option<u64>,
    /// Its own error (each failed statement's, not only the first), as
    /// text without POSITION, and the position (0-based) in its SQL.
    pub(super) error_text: Option<String>,
    /// The error is Jnana's own cancel: typed, as no server worded it.
    pub(super) cancelled_here: bool,
    pub(super) position: Option<usize>,
    /// Its own result grid, cut as in run.
    pub(super) result: Option<Value>,
    /// What it printed (Oracle DBMS_OUTPUT) and the server's notices.
    pub(super) printed: Option<Value>,
}
