//! The journal's way to the database: the calls an edit transaction takes
//! ([`EditDb`], a session in the app, a stand-in in tests) and what each
//! answer does to the journal ([`settle`]).
//!
//! Not here: the order of statements and what is kept (`journal`), building
//! a step's plan from the grid and starting the task (`edit_driver`), the
//! calls themselves (`jnana_db`).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use jnana_db::sql::EditPlan;
use jnana_db::{AppliedEdits, BlockedBy, Connection, EditBy, EditFailure, EditFailureKind, TxnId, UserSession};

use super::journal::{ActionId, Journal, Key, Stop, StopCause};

pub(crate) type Call<T> = Pin<Box<dyn Future<Output = Result<T, EditFailure>> + Send>>;

/// An edit transaction on one query connection. `savepoint` is the action's
/// number.
pub(crate) trait EditDb: Send + Sync + 'static {
    fn begin(&self, by: EditBy) -> Call<TxnId>;
    fn run(&self, txn: TxnId, plan: EditPlan, savepoint: ActionId, by: EditBy) -> Call<AppliedEdits>;
    fn commit(&self, txn: TxnId, by: EditBy) -> Call<()>;
    fn roll_back(&self, txn: TxnId, by: EditBy) -> Call<()>;
    /// Takes `txn` back to the savepoint set before action `savepoint`.
    /// `what` names what is undone, for Activity.
    fn undo(&self, txn: TxnId, savepoint: ActionId, what: String, by: EditBy) -> Call<()>;
    /// Cancels the edit statement running in `txn`; it then fails.
    fn stop(&self, txn: TxnId, agent: Option<Arc<str>>) -> Call<()>;
    /// The user's Stop of the COMMIT or ROLLBACK under way.
    fn stop_end(&self) -> Call<()>;
    /// Whether that cancel is Oracle's break.
    fn cancels_by_break(&self) -> bool;
    /// Whether a first Stop only says that the server can't be told.
    fn stop_only_informs(&self) -> bool {
        false
    }
    /// Starts the idle limit of `txn` again; nothing is sent.
    fn keep_open(&self, txn: TxnId);
    /// Whether the statement running waits for another session's lock, asked
    /// on `connection`. False when the server can't say.
    fn blocked(&self, connection: Option<Arc<Connection>>) -> Call<bool>;
    /// What to say of a statement waiting or running past its time limit
    /// ([`UserSession::waiting_words`]).
    fn past_limit(&self) -> Option<Arc<str>> {
        None
    }
    /// Whether its futures need the database runtime (a stand-in's don't).
    fn on_database_runtime(&self) -> bool {
        true
    }
}

/// The app's: the tab's own query connection.
pub(crate) struct SessionDb(pub Arc<UserSession>);

impl EditDb for SessionDb {
    fn begin(&self, by: EditBy) -> Call<TxnId> {
        let session = self.0.clone();
        Box::pin(async move { session.begin_edits(by).await })
    }

    fn run(&self, txn: TxnId, plan: EditPlan, savepoint: ActionId, by: EditBy) -> Call<AppliedEdits> {
        let session = self.0.clone();
        Box::pin(async move { session.run_edits(txn, &plan, Some(savepoint), by).await })
    }

    fn commit(&self, txn: TxnId, by: EditBy) -> Call<()> {
        let session = self.0.clone();
        Box::pin(async move { session.commit_edits(txn, by).await })
    }

    fn roll_back(&self, txn: TxnId, by: EditBy) -> Call<()> {
        let session = self.0.clone();
        Box::pin(async move { session.roll_back_edits(txn, by).await })
    }

    fn undo(&self, txn: TxnId, savepoint: ActionId, what: String, by: EditBy) -> Call<()> {
        let session = self.0.clone();
        Box::pin(async move { session.undo_to(txn, savepoint, &what, by).await })
    }

    fn stop(&self, txn: TxnId, agent: Option<Arc<str>>) -> Call<()> {
        let session = self.0.clone();
        Box::pin(async move {
            let by = match agent {
                Some(name) => jnana_db::CancelledBy::Agent(name),
                None => jnana_db::CancelledBy::User,
            };
            match session.stop_edits_by(txn, by).await {
                Ok(()) | Err(jnana_db::CancelError::NotRunning | jnana_db::CancelError::TooSoon { first: false, .. }) => Ok(()),
                // The band's button, which Esc presses too.
                Err(e) => Err(EditFailure { kind: EditFailureKind::NotRun, error: e.naming("“Cancel and roll back”"), change: None, end: None }),
            }
        })
    }

    fn stop_end(&self) -> Call<()> {
        let session = self.0.clone();
        Box::pin(async move {
            match session.stop().await {
                // Answered meanwhile: the answer says how it ended.
                Ok(()) | Err(jnana_db::CancelError::NotRunning | jnana_db::CancelError::TooSoon { first: false, .. }) => Ok(()),
                // A COMMIT or ROLLBACK has no button: Esc.
                Err(e) => Err(EditFailure { kind: EditFailureKind::NotRun, error: e.naming("Esc"), change: None, end: None }),
            }
        })
    }

    fn cancels_by_break(&self) -> bool {
        self.0.cancels_by_break()
    }

    fn stop_only_informs(&self) -> bool {
        self.0.stop_only_informs()
    }

    fn keep_open(&self, txn: TxnId) {
        self.0.keep_open(txn);
    }

    fn blocked(&self, connection: Option<Arc<Connection>>) -> Call<bool> {
        let session = self.0.clone();
        Box::pin(async move {
            Ok(match connection {
                Some(connection) => matches!(connection.blocked_by(&session).await, BlockedBy::Ids(_) | BlockedBy::Waiting),
                None => false,
            })
        })
    }

    fn past_limit(&self) -> Option<Arc<str>> {
        self.0.waiting_words()
    }
}

/// What came back for the step in flight.
#[derive(Debug)]
pub(crate) enum Reply {
    /// The action ran; `inserted` holds each new row's number and key.
    Ran { action: ActionId, inserted: Vec<(usize, Option<Key>)> },
    Committed,
    RolledBack,
    Failed(EditFailure),
}

/// The key of each inserted row, from what was read back. `inserts`: the
/// plan's inserts as (index among its changes, the row's number).
pub(crate) fn inserted_keys(inserts: &[(usize, usize)], applied: &AppliedEdits) -> Vec<(usize, Option<Key>)> {
    inserts.iter().map(|&(change, new_id)| (new_id, applied.saved.iter().find(|s| s.change == change).and_then(|s| s.key.clone()))).collect()
}

/// Tells the journal what happened.
pub(crate) fn settle(journal: &mut Journal, reply: Reply) {
    match reply {
        Reply::Ran { action, inserted } => journal.ran(action, inserted),
        Reply::Committed => journal.committed(),
        Reply::RolledBack => journal.rolled_back(),
        Reply::Failed(failure) => {
            let stop = |cause| Stop { cause, words: failure.error.clone(), end: failure.end.clone() };
            match failure.kind {
                // Nothing was sent: what is open stays.
                EditFailureKind::NotRun => journal.not_sent(stop(StopCause::NotSent)),
                EditFailureKind::Refused => journal.failed(stop(StopCause::Refused)),
                EditFailureKind::Deadlock => journal.failed(stop(StopCause::Deadlock)),
                EditFailureKind::LockTimeout => journal.failed(stop(StopCause::LockTimeout)),
                EditFailureKind::ConnectionLost => journal.failed(stop(StopCause::ConnectionLost)),
                EditFailureKind::Ended => journal.failed(stop(StopCause::Ended)),
                EditFailureKind::Stopped => journal.failed(stop(StopCause::Stopped)),
                EditFailureKind::CommitRefused => journal.failed(stop(StopCause::CommitRefused)),
                EditFailureKind::CommitUnknown => journal.failed(stop(StopCause::CommitUnknown)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use jnana_db::SavedRow;

    use super::*;
    use crate::table_query::journal::{ActionState, Change, Step, Target};

    fn journal_running() -> Journal {
        let mut j = Journal::default();
        j.push(vec![Change::Cell { row: Target::Fetched(1), column: 2, value: Some("x".into()), was: Some("y".into()) }], true);
        assert!(matches!(j.take_step(), Some(Step::Run { .. })));
        j
    }

    fn failure(kind: EditFailureKind) -> Reply {
        Reply::Failed(EditFailure { kind, error: "words".into(), change: None, end: None })
    }

    #[test]
    fn a_failure_is_kept_with_the_servers_words() {
        for (kind, cause, state) in [
            (EditFailureKind::Refused, StopCause::Refused, ActionState::Failed),
            (EditFailureKind::Deadlock, StopCause::Deadlock, ActionState::NotRun),
            (EditFailureKind::ConnectionLost, StopCause::ConnectionLost, ActionState::NotRun),
            (EditFailureKind::NotRun, StopCause::NotSent, ActionState::NotRun),
        ] {
            let mut j = journal_running();
            settle(&mut j, failure(kind));
            let stop = j.stop().expect("stopped");
            assert_eq!((stop.cause, stop.words.as_str()), (cause, "words"), "{kind:?}");
            assert_eq!(j.actions()[0].state, state, "{kind:?}");
        }
    }

    #[test]
    fn inserted_rows_are_told_their_keys() {
        let applied = AppliedEdits { saved: vec![SavedRow { change: 1, key: Some(vec![Some("7".into())]), cells: None }], ..Default::default() };
        assert_eq!(inserted_keys(&[(1, 3), (2, 4)], &applied), [(3, Some(vec![Some("7".into())])), (4, None)]);
    }
}
