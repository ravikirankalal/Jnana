//! The stand-in for the session that headless tests edit against: it records
//! the calls made, answers at once or holds its answers until told, and fails
//! what it is told to.
//!
//! Not here: the calls' meaning (`edit_db`), the session itself (`jnana_db`).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use jnana_db::sql::EditPlan;
use jnana_db::{AppliedEdits, EditFailure, EditFailureKind, LiteralStyle, SavedRow, TxnId};

use super::edit_db::{Call, EditDb};
use super::journal::ActionId;

#[derive(Default)]
struct State {
    calls: Vec<String>,
    held: bool,
    waiting: VecDeque<tokio::sync::oneshot::Sender<()>>,
    fail: Vec<(&'static str, EditFailureKind, String)>,
    server: VecDeque<Vec<String>>,
    txn: u64,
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

    /// The statements run, oldest first.
    pub fn statements(&self) -> Vec<String> {
        self.calls().into_iter().filter(|c| c.starts_with("UPDATE")).collect()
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

    /// The next `call` ("run" or "commit") fails as `kind`, in `words`.
    pub fn fail_next(&self, call: &'static str, kind: EditFailureKind, words: &str) {
        self.state().fail.push((call, kind, words.to_string()));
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
        Box::pin(async move {
            if let Some(gate) = gate {
                _ = gate.await;
            }
            match failure {
                Some((_, kind, error)) => Err(EditFailure { kind, error, change: (call == "run").then_some(0) }),
                None => Ok(value),
            }
        })
    }
}

impl EditDb for StandInEdits {
    fn begin(&self, _: Option<u64>) -> Call<TxnId> {
        let txn = {
            let mut state = self.state();
            state.txn += 1;
            state.txn
        };
        self.answer("begin", vec!["begin".into()], TxnId::for_test(txn))
    }

    fn run(&self, _: TxnId, plan: EditPlan, _: ActionId, _: Option<u64>) -> Call<AppliedEdits> {
        let said = plan
            .literal_script(LiteralStyle::default())
            .lines()
            .filter(|l| l.starts_with("UPDATE"))
            .map(str::to_string)
            .collect();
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

    fn commit(&self, _: TxnId, _: Option<u64>) -> Call<()> {
        self.answer("commit", vec!["commit".into()], ())
    }

    fn roll_back(&self, _: TxnId, _: Option<u64>) -> Call<()> {
        self.answer("roll back", vec!["roll back".into()], ())
    }

    fn stop(&self, _: TxnId) -> Call<()> {
        self.answer("stop", vec!["stop".into()], ())
    }

    fn on_database_runtime(&self) -> bool {
        false
    }
}
