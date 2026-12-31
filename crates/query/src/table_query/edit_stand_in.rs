//! The stand-in for the session that headless tests edit against: it records
//! the calls made, answers at once or holds its answers until told, and fails
//! what it is told to.
//!
//! Not here: the calls' meaning (`edit_db`), the session itself (`jnana_db`).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use jnana_db::sql::EditPlan;
use jnana_db::{AppliedEdits, EditBy, EditFailure, EditFailureKind, LiteralStyle, SavedRow, SessionEnd, TxnId};

use super::edit_db::{Call, EditDb};
use super::journal::ActionId;

#[derive(Default)]
struct State {
    calls: Vec<String>,
    /// How many of the "stop" calls were an agent's.
    agents_stops: usize,
    held: bool,
    waiting: VecDeque<tokio::sync::oneshot::Sender<()>>,
    fail: Vec<(&'static str, EditFailureKind, String)>,
    server: VecDeque<Vec<String>>,
    txn: u64,
    locked: bool,
    past_limit: Option<Arc<str>>,
    breaks: bool,
    informs: bool,
    ended: Option<SessionEnd>,
}

/// The statements of a literal script, each on one line: its own line breaks
/// become spaces, those inside a quoted value stay.
fn statements_of(script: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut statement = String::new();
    for line in script.lines() {
        if !statement.is_empty() {
            statement.push(if statement.matches('\'').count() % 2 == 1 { '\n' } else { ' ' });
        }
        statement.push_str(line);
        if line.ends_with(';') && statement.matches('\'').count() % 2 == 0 {
            statements.push(std::mem::take(&mut statement));
        }
    }
    statements
}

fn is_statement(line: &str) -> bool {
    ["UPDATE", "DELETE", "INSERT"].iter().any(|verb| line.starts_with(verb))
}

/// A clone shares what it was told and what it saw.
#[derive(Clone, Default)]
pub struct StandInEdits(Arc<Mutex<State>>);

impl StandInEdits {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The calls made, oldest first: "begin", each statement as literal SQL,
    /// "commit", "roll back", "stop".
    pub fn calls(&self) -> Vec<String> {
        self.state().calls.clone()
    }

    /// How many stops were an agent's own.
    pub fn agents_stops(&self) -> usize {
        self.state().agents_stops
    }

    /// The statements run, oldest first.
    pub fn statements(&self) -> Vec<String> {
        self.calls().into_iter().filter(|c| is_statement(c)).collect()
    }

    /// Calls from now on wait for [`Self::release`].
    pub fn hold(&self) {
        self.state().held = true;
    }

    /// Answers the call that has waited longest.
    pub fn release(&self) {
        if let Some(waiting) = self.state().waiting.pop_front() {
            _ = waiting.send(());
        }
    }

    /// Answers every waiting call, and holds no more.
    pub fn release_all(&self) {
        let waiting = {
            let mut state = self.state();
            state.held = false;
            std::mem::take(&mut state.waiting)
        };
        for waiting in waiting {
            _ = waiting.send(());
        }
    }

    /// The next `call` ("run", "undo" or "commit") fails as `kind`, in
    /// `words`.
    pub fn fail_next(&self, call: &'static str, kind: EditFailureKind, words: &str) {
        self.state().fail.push((call, kind, words.to_string()));
    }

    /// The failures from now on come with a session that ended as `end`.
    pub fn session_ends(&self, end: SessionEnd) {
        self.state().ended = Some(end);
    }

    /// Cancels as Oracle does, by a break.
    pub fn cancel_by_break(&self) {
        self.state().breaks = true;
    }

    /// A user who may not cancel: the first stop only says so.
    pub fn may_not_cancel(&self) {
        self.state().informs = true;
    }

    /// Asked who a slow statement waits for: another session.
    pub fn lock_rows(&self) {
        self.state().locked = true;
    }

    /// The statement running passed its time limit and was left running.
    pub fn pass_time_limit(&self, words: &str) {
        self.state().past_limit = Some(words.into());
    }

    /// The row the next statement reads back, every column.
    pub fn answer_row(&self, cells: &[&str]) {
        self.state().server.push_back(cells.iter().map(|c| c.to_string()).collect());
    }

    fn answer<T: Send + 'static>(&self, call: &'static str, said: Vec<String>, value: T) -> Call<T> {
        let mut state = self.state();
        state.calls.extend(said);
        let failure = state.fail.iter().position(|f| f.0 == call).map(|i| state.fail.remove(i));
        let gate = state.held.then(|| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            state.waiting.push_back(tx);
            rx
        });
        let end = state.ended.clone();
        Box::pin(async move {
            if let Some(gate) = gate {
                _ = gate.await;
            }
            match failure {
                Some((_, kind, error)) => Err(EditFailure { kind, error, change: (call == "run").then_some(0), end }),
                None => Ok(value),
            }
        })
    }
}

/// A call as recorded: the user's as it is, an agent's with its name.
fn said(call: &str, by: &EditBy) -> String {
    match &by.agent {
        Some(agent) => format!("{call} for {}", agent.agent_name.as_deref().unwrap_or(&agent.name)),
        None => call.to_string(),
    }
}

impl EditDb for StandInEdits {
    fn begin(&self, by: EditBy) -> Call<TxnId> {
        let txn = {
            let mut state = self.state();
            state.txn += 1;
            state.txn
        };
        self.answer("begin", vec![said("begin", &by)], TxnId::for_test(txn))
    }

    fn run(&self, _: TxnId, plan: EditPlan, _: ActionId, _: EditBy) -> Call<AppliedEdits> {
        let said = statements_of(&plan.literal_script(LiteralStyle::default())).into_iter().filter(|s| is_statement(s)).collect();
        let row = self.state().server.pop_front();
        let applied = AppliedEdits {
            saved: row
                .into_iter()
                .map(|cells| SavedRow { change: 0, key: cells.first().map(|k| vec![Some(k.clone())]), cells: Some(cells.iter().map(|c| Some(Box::from(c.as_str()))).collect()) })
                .collect(),
            ..Default::default()
        };
        self.answer("run", said, applied)
    }

    fn commit(&self, _: TxnId, by: EditBy) -> Call<()> {
        self.answer("commit", vec![said("commit", &by)], ())
    }

    fn roll_back(&self, _: TxnId, by: EditBy) -> Call<()> {
        self.answer("roll back", vec![said("roll back", &by)], ())
    }

    fn undo(&self, _: TxnId, savepoint: ActionId, what: String, by: EditBy) -> Call<()> {
        self.answer("undo", vec![said(&format!("undo to {savepoint}: {what}"), &by)], ())
    }

    fn stop(&self, _: TxnId, agent: Option<std::sync::Arc<str>>) -> Call<()> {
        if agent.is_some() {
            self.state().agents_stops += 1;
        }
        self.answer("stop", vec!["stop".into()], ())
    }

    // Answered at once, also while the COMMIT is held.
    fn stop_end(&self) -> Call<()> {
        let mut state = self.state();
        state.calls.push("stop end".into());
        let failure = state.fail.iter().position(|f| f.0 == "stop end").map(|i| state.fail.remove(i));
        Box::pin(async move {
            match failure {
                Some((_, kind, error)) => Err(EditFailure { kind, error, change: None, end: None }),
                None => Ok(()),
            }
        })
    }

    fn cancels_by_break(&self) -> bool {
        self.state().breaks
    }

    fn stop_only_informs(&self) -> bool {
        self.state().informs
    }

    fn keep_open(&self, _: TxnId) {
        self.state().calls.push("keep open".into());
    }

    // Answered at once, also while the statements are held.
    fn past_limit(&self) -> Option<Arc<str>> {
        self.state().past_limit.clone()
    }

    fn blocked(&self, _: Option<Arc<jnana_db::Connection>>) -> Call<bool> {
        let locked = self.state().locked;
        Box::pin(async move { Ok(locked) })
    }

    fn on_database_runtime(&self) -> bool {
        false
    }
}
