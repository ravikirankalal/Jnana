//! The edit transaction of a table tab's grid (docs/PHASE32.md): one
//! transaction that each edit runs in as it is made, behind a savepoint when
//! asked, until COMMIT or ROLLBACK. Any failure rolls all of it back, and an
//! agent's edit never runs in a transaction holding the user's changes.
//!
//! Not here: one step's statement with its row-count check, and the read of
//! the saved rows (`transactions`), the plan
//! (`crate::sql::edits`), the session's transaction model (`crate::session`).

use super::*;
use crate::bind::Bind;
use crate::{AgentNote, DbError};

/// Who an edit is for: the tab its Activity rows are tagged with, and the
/// agent when it is an agent's. A tab's number alone is the user's.
#[derive(Debug, Clone, Default)]
pub struct EditBy {
    pub tab: Option<u64>,
    pub agent: Option<AgentNote>,
    /// Jnana is running again, after its own undo, a change that undo took
    /// back with it. Only Jnana's undo sets it, never a tool's arguments, and
    /// [`UserSession::run_edits`] believes it only for a plan it saw run and
    /// then rolled back in this same transaction.
    pub replay: bool,
    /// Jnana is running an agent's change again, after an undo, as the
    /// user's own call (it is no longer the statement that ran, so it can't
    /// be a replay). Only Activity reads it: the statements and the line
    /// above them are listed under this agent, never as the user's. It
    /// permits nothing; leave [`Self::agent`] empty with it.
    pub replay_of: Option<AgentNote>,
}

impl EditBy {
    /// Whose statements this call's are.
    fn who(&self) -> gate::Who {
        self.agent.clone().map_or(gate::Who::You, |note| gate::Who::Agent(Some(note)))
    }
}

impl From<Option<u64>> for EditBy {
    fn from(tab: Option<u64>) -> Self {
        Self { tab, agent: None, replay: false, replay_of: None }
    }
}

/// Why an edit transaction's call failed.
///
/// [`EditFailureKind::NotRun`]: nothing was sent, and whatever is open stays
/// as it was. [`EditFailureKind::CommitUnknown`]: the changes may or may not
/// be written. Every other kind: the transaction is rolled back (or had
/// already ended), and nothing of it is changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditFailureKind {
    NotRun,
    Refused,
    Deadlock,
    LockTimeout,
    ConnectionLost,
    /// The transaction was no longer the one named: rolled back while idle,
    /// lost to a reconnect, or ended by someone.
    Ended,
    Stopped,
    CommitRefused,
    CommitUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditFailure {
    pub kind: EditFailureKind,
    /// The server's words, or Jnana's when nothing reached the server.
    pub error: String,
    /// The change the failed statement was made from
    /// ([`crate::sql::EditStep::change`]).
    pub change: Option<usize>,
    /// Why the session ended, when the failure is its loss or a COMMIT it
    /// cut off.
    pub end: Option<session::SessionEnd>,
}

impl EditFailure {
    fn new(kind: EditFailureKind, error: impl Into<String>) -> Self {
        Self { kind, error: error.into(), change: None, end: None }
    }
}

impl std::fmt::Display for EditFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.error)
    }
}

impl std::error::Error for EditFailure {}

/// What the session keeps about its edit transaction.
#[derive(Debug, Default)]
pub(super) struct EditState {
    /// The edit transaction and whether it holds a change of the user's.
    open: Option<(TxnId, bool)>,
    /// A stop was asked for: nothing more runs in it.
    stopped: Option<TxnId>,
    /// An agent asked for that stop.
    stopped_by_agent: bool,
    /// An action of it is running now.
    running: Option<TxnId>,
    /// What has run in it, in order, each with its savepoint.
    ran: Vec<(Option<u32>, sql::EditPlan)>,
    /// What an undo rolled back, each of which may run once more.
    undone: Vec<sql::EditPlan>,
    /// The last edit transaction begun, and the epoch it began in: kept past
    /// its end, to say why its session was lost.
    began: Option<(TxnId, Epoch)>,
}

const FOREIGN_TXN: &str = "A transaction is open on this connection. Commit or roll it back first, so these changes run on their own.";
const USERS_CHANGES: &str = "The user has changes of their own in this transaction, so it is theirs: nothing was run.";
const ENDED: &str = "The transaction these changes ran in has ended.";
const STOPPED: &str = "Stopped.";
const GONE_ROW: &str = "UPDATE matched no row: it was changed or deleted since it was fetched.";

/// One action or undo under way. Dropped before it is done (its tab closed,
/// its task cancelled), part of it may have run: the transaction is marked so
/// that nothing of it can be committed, and is rolled back. (A tab that goes
/// also hands its connection back to the pool, which closes one holding a
/// transaction.)
struct Running<'a> {
    session: &'a UserSession,
    txn: TxnId,
    by: EditBy,
    done: bool,
}

impl<'a> Running<'a> {
    fn start(session: &'a UserSession, txn: TxnId, by: EditBy) -> Self {
        session.edits.lock().running = Some(txn);
        Self { session, txn, by, done: false }
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut edits = self.session.edits.lock();
        edits.running = None;
        if self.done {
            return;
        }
        edits.stopped = Some(self.txn);
        edits.stopped_by_agent = false;
        drop(edits);
        let (txn, by) = (self.txn, std::mem::take(&mut self.by));
        if let Some(session) = self.session.shared.session(self.session.id) {
            crate::runtime().spawn(async move {
                let _lock = session.run_lock.lock().await;
                // Cut off by what closed its tab or cancelled its task:
                // the person's doing.
                session.stoppable(crate::as_run_for(by.who(), by.tab,UNRECORDED.scope((), session.undo_all(txn, RollbackCause::User)))).await;
            });
        }
    }
}

/// The name of the savepoint numbered `n`.
fn savepoint_name(n: u32) -> String {
    format!("jnana_{n}")
}

/// What a failed statement's error means.
fn kind_of(engine: Engine, error: &str, lost: bool) -> EditFailureKind {
    if lost {
        return EditFailureKind::ConnectionLost;
    }
    let parsed = DbError::parse(engine, error);
    let code = parsed.code.as_deref().unwrap_or_default();
    match (engine, code) {
        (Engine::Postgres, "40P01") | (Engine::MySql, "1213") | (Engine::Oracle, "ORA-00060") => EditFailureKind::Deadlock,
        (Engine::Postgres, "55P03") | (Engine::MySql, "1205") | (Engine::Oracle, "ORA-00054" | "ORA-30006") => EditFailureKind::LockTimeout,
        (Engine::MySql, "1317") | (Engine::Oracle, "ORA-01013") => EditFailureKind::Stopped,
        (Engine::Postgres, "57014") if parsed.message.contains("user request") => EditFailureKind::Stopped,
        _ => EditFailureKind::Refused,
    }
}

impl UserSession {
    /// Opens the edit transaction (BEGIN; Oracle opens it with the first
    /// edit), or names the one already open. Refused ([`EditFailureKind::NotRun`])
    /// while a transaction that isn't an edit's is open, and to an agent
    /// while the edit transaction holds the user's changes.
    pub async fn begin_edits(&self, by: impl Into<EditBy>) -> Result<TxnId, EditFailure> {
        let by = by.into();
        let agent = by.agent.is_some();
        let _lock = self.run_lock.lock().await;
        // One Jnana didn't know of is no edit's: its BEGIN would commit it.
        self.adopt_unseen_txn().await;
        if let Some(open) = self.snapshot().txn {
            return match self.edits.lock().open {
                Some((id, users)) if id == open.id && !(agent && users) => Ok(id),
                Some((id, _)) if id == open.id => Err(EditFailure::new(EditFailureKind::NotRun, USERS_CHANGES)),
                _ => Err(EditFailure::new(EditFailureKind::NotRun, FOREIGN_TXN)),
            };
        }
        let begin = async {
            let approved = self.approve_edits(&["BEGIN".to_string()]).await?;
            APPROVED
                .scope(approved, async {
                    if self.engine().capabilities().begins_explicitly {
                        let r = self.run_one("BEGIN", 0, Origin::User, gate::Source::Generated).await;
                        if let Outcome::Error(e) = r.outcome {
                            return Err(EditFailure::new(EditFailureKind::Refused, e));
                        }
                        if let Outcome::Unknown(e) = r.outcome {
                            return Err(self.told_end(EditFailure::new(EditFailureKind::ConnectionLost, e)));
                        }
                    } else {
                        self.actor.apply(session::Input::RunBy { by: self.run_party(), marks: false, wrote: false, unsure: false, setting: false });
                        self.actor.apply(session::Input::BeginImplicit);
                    }
                    let opened = self.snapshot().txn.map(|t| (t.id, t.epoch));
                    if opened.is_some() {
                        self.edits.lock().began = opened;
                    }
                    opened.map(|(id, _)| id).ok_or_else(|| self.told_end(EditFailure::new(EditFailureKind::ConnectionLost, SESSION_LOST)))
                })
                .await
        };
        let id = self.stoppable(crate::as_run_for(by.who(), by.tab,UNRECORDED.scope((), begin))).await?;
        {
            let mut edits = self.edits.lock();
            edits.open = Some((id, false));
            edits.ran.clear();
            edits.undone.clear();
        }
        Ok(id)
    }

    /// Runs `plan`, one action, in edit transaction `txn`, behind savepoint
    /// `savepoint` when given: each step's row count is checked, and the
    /// updated and inserted rows are read back inside the transaction. On
    /// any failure the whole transaction has been rolled back before this
    /// returns.
    ///
    /// An agent's edit is refused while the transaction holds the user's
    /// changes, except a replay ([`EditBy::replay`]) of exactly a plan that
    /// ran in this transaction and that [`Self::undo_to`] has since rolled
    /// back: it was there, among the user's changes, before their Undo.
    pub async fn run_edits(&self, txn: TxnId, plan: &sql::EditPlan, savepoint: Option<u32>, by: impl Into<EditBy>) -> Result<AppliedEdits, EditFailure> {
        let by = by.into();
        let agent = by.agent.is_some();
        let _lock = self.run_lock.lock().await;
        let replay = by.replay && self.edits.lock().undone.contains(plan);
        self.check_edit_txn(txn, agent && !replay)?;
        if by.replay && self.snapshot().txn.is_some_and(|t| t.aborted()) {
            return Err(EditFailure::new(EditFailureKind::NotRun, "A statement in the transaction had failed, so nothing is run in it again."));
        }
        if plan.engine != self.engine() {
            return Err(EditFailure::new(EditFailureKind::NotRun, "These changes were made for another engine, so they were not run."));
        }
        if !agent {
            self.edits.lock().open = Some((txn, true));
        }
        let mut running = Running::start(self, txn, by.clone());
        if replay {
            let mut edits = self.edits.lock();
            if let Some(at) = edits.undone.iter().position(|p| p == plan) {
                edits.undone.remove(at);
            }
        }
        // Listed in Activity beside its statements, under their author.
        let line = match &by.replay_of {
            Some(of) => Some(format!("-- Running again after an undo: {}'s change", of.agent_name.as_deref().unwrap_or(&of.name)).replace(['\r', '\n'], " ")),
            None => replay.then(|| "-- Running again after an undo".to_string()),
        };
        // Whom Activity names; what may run was decided by `by.agent` above.
        let listed = by.agent.or(by.replay_of);
        // A change run again after the user's Undo stays its author's.
        let who = listed.clone().map_or(gate::Who::You, |note| gate::Who::Agent(Some(note)));
        let action = async {
            if let Some(line) = &line {
                self.tracer.record(Origin::User, line, Instant::now(), Ok("re-run".into()));
            }
            let result = self.edit_action(txn, plan, savepoint).await;
            if result.is_ok() {
                self.edits.lock().ran.push((savepoint, plan.clone()));
            }
            if let Err(failure) = &result
                && failure.kind != EditFailureKind::Ended
            {
                let cause = if failure.kind == EditFailureKind::Stopped { self.stop_cause(txn) } else { RollbackCause::Failed };
                self.undo_all(txn, cause).await;
            }
            result
        };
        let result = self.stoppable(crate::as_run_for(who, by.tab, crate::as_run_of(listed, by.tab, UNRECORDED.scope((), action)))).await;
        running.done = true;
        result
    }

    /// Takes transaction `txn` back to savepoint `savepoint`: what ran after
    /// it is undone, and the rows it locked before it stay locked. Activity
    /// lists it as "Undone: {what}".
    pub async fn undo_to(&self, txn: TxnId, savepoint: u32, what: &str, by: impl Into<EditBy>) -> Result<(), EditFailure> {
        let by = by.into();
        let agent = by.agent.is_some();
        let _lock = self.run_lock.lock().await;
        self.check_edit_txn(txn, agent)?;
        let mut running = Running::start(self, txn, by.clone());
        let undo = async {
            if self.stopped(txn) {
                self.undo_all(txn, self.stop_cause(txn)).await;
                return Err(EditFailure::new(EditFailureKind::Stopped, STOPPED));
            }
            let result = self.savepoint_statement(format!("ROLLBACK TO SAVEPOINT {}", savepoint_name(savepoint))).await;
            if result.is_err() {
                self.undo_all(txn, RollbackCause::Failed).await;
            } else {
                {
                    let mut edits = self.edits.lock();
                    if let Some(at) = edits.ran.iter().position(|(s, _)| *s == Some(savepoint)) {
                        let gone = edits.ran.split_off(at);
                        edits.undone.extend(gone.into_iter().map(|(_, plan)| plan));
                    }
                }
                let line = format!("-- Undone: {}", what.replace(['\r', '\n'], " "));
                self.tracer.record(Origin::User, &line, Instant::now(), Ok("undone".into()));
            }
            result
        };
        let result = self.stoppable(crate::as_run_for(by.who(), by.tab,UNRECORDED.scope((), undo))).await;
        running.done = true;
        result
    }

    /// Commits edit transaction `txn`.
    pub async fn commit_edits(&self, txn: TxnId, by: impl Into<EditBy>) -> Result<(), EditFailure> {
        let by = by.into();
        let agent = by.agent.is_some();
        let _lock = self.run_lock.lock().await;
        self.check_edit_txn(txn, agent)?;
        let commit = async {
            // A stop, or a call that was dropped part-way: never committed.
            if self.stopped(txn) {
                self.undo_all(txn, self.stop_cause(txn)).await;
                return Err(EditFailure::new(EditFailureKind::Stopped, STOPPED));
            }
            // PostgreSQL answers a COMMIT of an aborted block with ROLLBACK:
            // never read as committed.
            if self.snapshot().txn.is_some_and(|t| t.aborted()) {
                self.undo_all(txn, RollbackCause::Failed).await;
                return Err(EditFailure::new(EditFailureKind::Refused, "A statement in the transaction had failed, so it was rolled back."));
            }
            let waited = self.answered_to_commit().await;
            if waited == Waited::Stopped {
                return Err(EditFailure::new(EditFailureKind::NotRun, STOPPED));
            }
            if waited == Waited::Gone || self.closing.load(Ordering::SeqCst) {
                // Gone has its Activity line already.
                let why = match waited {
                    Waited::Ready => self.commit_not_sent(),
                    _ => outstanding::gone_unsent(&self.profile().display_name()),
                };
                return Err(EditFailure::new(EditFailureKind::NotRun, why));
            }
            match self.ask_to_end(txn, session::TxnEnd::Commit) {
                Ok(()) => {}
                Err(TxnError::Gone) => return Err(EditFailure::new(EditFailureKind::Ended, ENDED)),
                Err(e) => return Err(self.told_end(EditFailure::new(EditFailureKind::ConnectionLost, e.to_string()))),
            }
            // Told by the outcome itself, never by its words.
            let r = self.exec_end(txn, session::TxnEnd::Commit, Origin::User).await;
            match r.outcome {
                StreamOutcome::Unknown(e) if e.starts_with(crate::results::COMMIT_UNSURE) => {
                    Err(self.told_end(EditFailure::new(EditFailureKind::CommitUnknown, e)))
                }
                StreamOutcome::Unknown(e) => {
                    let end = self.snapshot().ended;
                    Err(self.told_end(EditFailure::new(EditFailureKind::CommitUnknown, crate::CommitUnknown { error: e, end }.to_string())))
                }
                StreamOutcome::Error(e) => {
                    self.undo_all(txn, RollbackCause::Failed).await;
                    Err(EditFailure::new(EditFailureKind::CommitRefused, crate::error::without_position(&e).into_owned()))
                }
                _ if r.end_gone => Err(EditFailure::new(EditFailureKind::Ended, ENDED)),
                _ => Ok(()),
            }
        };
        self.stoppable(crate::as_run_for(by.who(), by.tab,UNRECORDED.scope((), commit))).await
    }

    /// Rolls edit transaction `txn` back.
    pub async fn roll_back_edits(&self, txn: TxnId, by: impl Into<EditBy>) -> Result<(), EditFailure> {
        let by = by.into();
        let agent = by.agent.is_some();
        let _lock = self.run_lock.lock().await;
        // With every action undone there is nothing of the user's left to
        // lose: an agent's undo that emptied it closes it, as its own.
        let holds = !self.edits.lock().ran.is_empty();
        self.check_edit_txn_owner(txn, agent && holds)?;
        // Who asked is what the end is told as.
        let cause = if agent { RollbackCause::Agent } else { RollbackCause::User };
        self.stoppable(crate::as_run_for(by.who(), by.tab,UNRECORDED.scope((), self.undo_all(txn, cause)))).await;
        Ok(())
    }

    /// Stop: nothing more runs in edit transaction `txn`, and the statement
    /// running now is cancelled on the server. The action that was running
    /// (or the next one asked for) rolls everything back and fails as
    /// [`EditFailureKind::Stopped`].
    pub async fn stop_edits(&self, txn: TxnId) -> Result<(), CancelError> {
        self.stop_edits_by(txn, crate::CancelledBy::User).await
    }

    /// [`UserSession::stop_edits`], asked for by `by`.
    pub async fn stop_edits_by(&self, txn: TxnId, by: crate::CancelledBy) -> Result<(), CancelError> {
        let running = {
            let mut edits = self.edits.lock();
            edits.stopped = Some(txn);
            edits.stopped_by_agent = matches!(by, crate::CancelledBy::Agent(_));
            edits.running == Some(txn)
        };
        // Only the edit's own statement: cancelling a read in the same
        // transaction would abort it on PostgreSQL.
        match running {
            true => self.stop_by(by).await,
            false => Ok(()),
        }
    }

    fn stopped(&self, txn: TxnId) -> bool {
        self.edits.lock().stopped == Some(txn)
    }

    /// Whose stop rolls `txn` back.
    fn stop_cause(&self, txn: TxnId) -> RollbackCause {
        let edits = self.edits.lock();
        if edits.stopped == Some(txn) && edits.stopped_by_agent { RollbackCause::Agent } else { RollbackCause::User }
    }

    /// Whether `txn` is the open transaction and is this caller's to use.
    fn check_edit_txn(&self, txn: TxnId, agent: bool) -> Result<(), EditFailure> {
        // A cut connection's transaction has ended: say that.
        self.notice_cut();
        if self.snapshot().txn.is_none_or(|t| t.id != txn) {
            return Err(EditFailure::new(EditFailureKind::Ended, ENDED));
        }
        self.check_edit_txn_owner(txn, agent)
    }

    fn check_edit_txn_owner(&self, txn: TxnId, agent: bool) -> Result<(), EditFailure> {
        match self.edits.lock().open {
            Some((id, users)) if id == txn && !(agent && users) => Ok(()),
            Some((id, _)) if id == txn => Err(EditFailure::new(EditFailureKind::NotRun, USERS_CHANGES)),
            _ => Err(EditFailure::new(EditFailureKind::NotRun, FOREIGN_TXN)),
        }
    }

    /// The gate's approval of `texts`, or its refusal.
    async fn approve_edits(&self, texts: &[String]) -> Result<Epoch, EditFailure> {
        match self.gated_run(gate::Source::Generated, texts, RunRequest::of(gate::Who::Jnana(None))).await {
            Ok(epoch) => Ok(epoch),
            Err(GateStop::Refused(r)) => Err(EditFailure::new(EditFailureKind::Refused, r.message)),
            Err(GateStop::Confirm(c)) => {
                jnana_report::fault(jnana_report::Fault::EditsAskedConfirmation);
                debug_assert!(false, "grid edits asked for a confirmation: {:?}", c.reasons);
                Err(EditFailure::new(EditFailureKind::Refused, "These changes need a confirmation, so they were not run."))
            }
        }
    }

    /// Fails when `txn` is no longer the open transaction: the next statement
    /// would open another one unseen.
    fn still(&self, txn: TxnId) -> Result<(), EditFailure> {
        match self.snapshot().txn {
            Some(t) if t.id == txn => Ok(()),
            _ => Err(EditFailure::new(EditFailureKind::Ended, ENDED)),
        }
    }

    async fn edit_action(&self, txn: TxnId, plan: &sql::EditPlan, savepoint: Option<u32>) -> Result<AppliedEdits, EditFailure> {
        let stop = || EditFailure::new(EditFailureKind::Stopped, STOPPED);
        if self.stopped(txn) {
            return Err(stop());
        }
        if plan.is_empty() {
            return Ok(AppliedEdits::default());
        }
        let approved = self.approve_edits(&plan.texts()).await?;
        APPROVED
            .scope(approved, async {
                let made = plan.engine == Engine::MySql && plan.steps.iter().any(|s| s.row_key.iter().any(Option::is_none));
                let auto = if made { self.auto_increment_column(&plan.target).await } else { None };
                if let Some(n) = savepoint {
                    self.still(txn)?;
                    self.savepoint_statement(format!("SAVEPOINT {}", savepoint_name(n))).await?;
                }
                let mut keys: Vec<(usize, Option<Vec<Bind>>)> = Vec::new();
                let mut unchanged = Vec::new();
                for step in &plan.steps {
                    if self.stopped(txn) {
                        return Err(stop());
                    }
                    self.still(txn)?;
                    match self.run_edit_step(plan, step, auto.as_deref()).await {
                        Ok(done) => {
                            keys.extend(done.saved);
                            if done.unchanged {
                                unchanged.push(step.change);
                            }
                        }
                        Err(failed) => {
                            let mut kind = kind_of(plan.engine, &failed.error, failed.lost);
                            if self.stopped(txn) || failed.cancelled {
                                kind = EditFailureKind::Stopped;
                            }
                            let error = crate::error::without_position(&failed.error).into_owned();
                            // A batch can't say which of its rows.
                            return Err(self.told_end(EditFailure { kind, error, change: (step.rows == 1).then_some(step.change), end: None }));
                        }
                    }
                    self.still(txn)?;
                }
                // On PostgreSQL the read is behind a savepoint of its own
                // (`exec`), so a failed one never costs the edits.
                // Where a row count can't say a row is gone (MySQL counts
                // changed rows), the read must see the rows as they are now.
                let applied = self.read_saved(plan, keys, plan.engine.capabilities().counts_changed_rows).await;
                if self.stopped(txn) {
                    return Err(stop());
                }
                self.still(txn)?;
                // An UPDATE that changed nothing and whose row isn't there
                // did not do what was asked.
                if let Some(change) = unchanged.into_iter().find(|c| {
                    applied.unread.is_some() || applied.saved.iter().any(|s| s.change == *c && s.cells.is_none())
                }) {
                    return Err(EditFailure { kind: EditFailureKind::Refused, error: GONE_ROW.into(), change: Some(change), end: None });
                }
                Ok(applied)
            })
            .await
    }

    /// Whether a statement now runs in the open edit transaction.
    pub(super) fn in_edit_txn(&self) -> bool {
        let open = self.snapshot().txn.map(|t| t.id);
        let edit = self.edits.lock().open.map(|(id, _)| id);
        open.is_some() && open == edit
    }

    /// Sends a savepoint statement: in the session's counts, not listed in
    /// Activity unless it fails.
    async fn savepoint_statement(&self, stmt: String) -> Result<(), EditFailure> {
        let r = UNLISTED.scope((), self.run_one(&stmt, 0, Origin::User, gate::Source::Internal)).await;
        match r.outcome {
            Outcome::Error(e) if r.error_kind == Some(crate::ErrorKind::Cancelled) => Err(EditFailure::new(EditFailureKind::Stopped, e)),
            Outcome::Error(e) => Err(EditFailure::new(kind_of(self.engine(), &e, false), e)),
            Outcome::Unknown(e) => Err(self.told_end(EditFailure::new(EditFailureKind::ConnectionLost, e))),
            _ => Ok(()),
        }
    }

    /// Why the session that edit transaction `txn` ran in was lost, still
    /// known after a reconnect has replaced it.
    pub fn edit_end(&self, txn: TxnId) -> Option<session::SessionEnd> {
        let began = self.edits.lock().began.filter(|(id, _)| *id == txn);
        match began {
            Some((_, epoch)) => self.end_of(epoch),
            None => self.snapshot().ended,
        }
    }

    /// Why the server session of `epoch` was lost: as the statement that
    /// found it so kept it, else as the session says while that epoch is
    /// still its own (the loss noticed by no statement).
    fn end_of(&self, epoch: Epoch) -> Option<session::SessionEnd> {
        self.last_end(epoch).or_else(|| {
            let now = self.snapshot();
            (now.epoch == epoch).then_some(now.ended).flatten()
        })
    }

    /// `failure`, with why the session ended when its end is what it tells.
    fn told_end(&self, mut failure: EditFailure) -> EditFailure {
        if matches!(failure.kind, EditFailureKind::ConnectionLost | EditFailureKind::CommitUnknown) {
            let began = self.edits.lock().began;
            failure.end = self.snapshot().ended.or_else(|| began.and_then(|(_, epoch)| self.end_of(epoch)));
        }
        failure
    }

    /// Rolls `txn` back if it is still open. Should the ROLLBACK leave it
    /// open, the connection is dropped, which makes the server roll it back:
    /// nothing of it was committed, so nothing of it is changed.
    async fn undo_all(&self, txn: TxnId, cause: RollbackCause) {
        let open = |s: &Self| s.snapshot().txn.is_some_and(|t| t.id == txn);
        if open(self) {
            let _ = self.end_txn(txn, session::TxnEnd::Rollback(cause), Origin::User).await;
        }
        if open(self) {
            self.abort_outstanding();
            let _ = tokio::time::timeout(Duration::from_secs(2), self.backend().close()).await;
            let _ = self.set_aside(String::new(), session::SessionEnd::SetAside(None));
        }
    }
}
