//! Ending and replaying on a user session: the user's Commit and Rollback,
//! the COMMIT / ROLLBACK the session asks for, one step of a grid edit and
//! the read of the saved rows, and the replay of the settings a reconnect did
//! not restore.
//!
//! Not here: the grid's edit transaction (`edit_txn`), the transaction state
//! machine ([`crate::session`]), the gate that approves the statements
//! ([`super::gating`]), closing the session (`user.rs`).

use super::*;
use crate::SavedRow;
use crate::bind::{Bind, BoundStatement};

/// Each updated or inserted row's change and its whole key, if it is known.
type SavedKeys = Vec<(usize, Option<Vec<Bind>>)>;

/// What one step of an edit plan did.
pub(super) struct StepDone {
    /// The change and the row's key after it; `None` for a DELETE.
    pub(super) saved: Option<(usize, Option<Vec<Bind>>)>,
    /// An UPDATE that changed no row on an engine that counts changed rows:
    /// the row is as asked already, or gone. Only a read of it can tell.
    pub(super) unchanged: bool,
}

/// Why one step of an edit plan did not do what it was made to.
pub(super) struct StepFailure {
    pub(super) error: String,
    /// The link went while it ran: whether it ran is not known.
    pub(super) lost: bool,
    /// Jnana stopped it itself ([`ErrorKind::Cancelled`]).
    pub(super) cancelled: bool,
}

impl UserSession {
    /// Runs the user's session settings the last reconnect did not restore
    /// again, each through the gate as generated SQL. Refused as a whole
    /// when the session moved past `epoch`. Clears `not_restored` once done.
    pub async fn replay_settings(&self, epoch: Epoch, req: RunRequest) -> Gated<Vec<StatementResult>> {
        let _lock = self.run_lock.lock().await;
        let snap = self.snapshot();
        let name = self.profile().display_name();
        let first = snap.not_restored.first().cloned().unwrap_or_default();
        if snap.epoch != epoch {
            let reason = RefuseReason::SessionReplaced { expected: epoch, current: snap.epoch };
            return Gated::Refused(Refusal { reason, statement: first, message: gate::session_replaced_message(&name, None) });
        }
        let mut results = Vec::with_capacity(snap.not_restored.len());
        for stmt in snap.not_restored {
            let req = RunRequest { expect_epoch: req.expect_epoch.or(Some(epoch)), tab: req.tab, ..RunRequest::of(req.who.clone()) };
            let tab = req.tab;
            match self.gated_run(gate::Source::Generated, std::slice::from_ref(&stmt), req).await {
                Ok(approved) => results.push(
                    crate::RUN_TAB
                        .scope(
                            tab,
                            APPROVED.scope(approved, UNRECORDED.scope((), self.run_one(&stmt, 0, Origin::User, gate::Source::Generated))),
                        )
                        .await,
                ),
                Err(GateStop::Refused(r)) if matches!(r.reason, RefuseReason::SessionReplaced { .. } | RefuseReason::SessionLost) => {
                    return Gated::Refused(r);
                }
                Err(GateStop::Refused(r)) => results.push(StatementResult {
                    kind: self.engine().dialect().statement_kind(&stmt),
                    sql: stmt,
                    outcome: Outcome::Error(r.message),
                    elapsed: Duration::ZERO,
                    error_kind: Some(ErrorKind::Refused),
                    note: None,
                    warnings: 0,
                    sent: None,
                }),
                // Settings never need a question; a bug if they do.
                Err(GateStop::Confirm(c)) => {
                    jnana_report::fault(jnana_report::Fault::ReplayAskedConfirmation);
                    debug_assert!(false, "a replayed setting asked for a confirmation: {:?}", c.reasons);
                    results.push(StatementResult {
                        kind: self.engine().dialect().statement_kind(&stmt),
                        sql: stmt,
                        outcome: Outcome::Error("This setting needs a confirmation, so it was not run.".into()),
                        elapsed: Duration::ZERO,
                        error_kind: Some(ErrorKind::Refused),
                        note: None,
                        warnings: 0,
                        sent: None,
                    });
                }
            }
        }
        self.actor.apply(session::Input::ReplayedSettings { epoch });
        Gated::Ran(results)
    }

    /// The user dismissed the settings `epoch`'s reconnect did not restore.
    pub fn dismiss_not_restored(&self, epoch: Epoch) {
        self.actor.apply(session::Input::DismissNotRestored { epoch });
    }

    // -----------------------------------------------------------------------
    // Transactions
    // -----------------------------------------------------------------------

    /// Commits transaction `txn` of this session (`COMMIT`, logged as a
    /// user statement). [`TxnError::Gone`], with nothing sent, when `txn` is
    /// not this session's open transaction (it ended, is ending, or belongs
    /// to another session). Waits for a run of the session to finish. It has
    /// no time limit: [`UserSession::stop`] ends the wait.
    pub async fn commit(&self, txn: TxnId) -> Result<(), TxnError> {
        let _lock = self.run_lock.lock().await;
        // The strip's button, not a statement typed: Activity, not History.
        self.ending_safely("committing", self.stoppable(UNRECORDED.scope((), self.end_txn(txn, session::TxnEnd::Commit, Origin::User)))).await
    }

    /// `work`, a COMMIT or ROLLBACK; a fault of Jnana's own in it sets the
    /// connection aside and comes back as a failure.
    async fn ending_safely(&self, doing: &str, work: impl Future<Output = Result<(), TxnError>>) -> Result<(), TxnError> {
        crate::contained(doing, Box::pin(work)).await.unwrap_or_else(|said| {
            let end = session::SessionEnd::SetAside(Some(said.clone()));
            Err(TxnError::Failed(self.set_aside(said, end)))
        })
    }

    /// Rolls back transaction `txn` of this session (`ROLLBACK`).
    pub async fn rollback(&self, txn: TxnId) -> Result<(), TxnError> {
        let _lock = self.run_lock.lock().await;
        // The strip's button, not a statement typed: Activity, not History.
        let end = session::TxnEnd::Rollback(RollbackCause::User);
        self.ending_safely("rolling back", self.stoppable(UNRECORDED.scope((), self.end_txn(txn, end, Origin::User)))).await
    }

    /// [`UserSession::rollback`] asked for someone: an agent's is judged under
    /// the run lock, once what ran before it is in, and is refused where
    /// something of the person's is in the transaction (a change, a lock, a
    /// setting, aborted or not): only their own press takes that back.
    pub async fn rollback_for(&self, txn: TxnId, who: &gate::Who) -> Result<(), TxnError> {
        let _lock = self.run_lock.lock().await;
        let agents = matches!(who, gate::Who::Agent(_));
        if agents && self.snapshot().txn.is_some_and(|t| t.id == txn && session::persons_stake(&t.writes)) {
            return Err(TxnError::Failed(super::NEEDS_WORD.to_string()));
        }
        let end = session::TxnEnd::Rollback(RollbackCause::User);
        self.ending_safely("rolling back", self.stoppable(UNRECORDED.scope((), self.end_txn(txn, end, Origin::User)))).await
    }

    /// Starts `txn`'s automatic-rollback countdown again; nothing is sent to
    /// the server, and the new deadline is published. The user's control
    /// only: no agent tool calls it. False when there was nothing to keep
    /// (see [`session::Input::KeepOpen`]).
    pub fn keep_open(&self, txn: TxnId) -> bool {
        !self.actor.apply(session::Input::KeepOpen { txn }).gone
    }

    /// Asks the session to end `txn`, then sends the statement. The caller
    /// holds the run lock.
    pub(super) async fn end_txn(&self, txn: TxnId, end: session::TxnEnd, origin: Origin) -> Result<(), TxnError> {
        // Waited for before the session is told it is ending.
        let waited = match end {
            session::TxnEnd::Commit => self.answered_to_commit().await,
            session::TxnEnd::Rollback(_) => self.answered().await,
        };
        if waited == Waited::Stopped {
            return Err(TxnError::Failed("No longer waiting: nothing was sent, and the transaction is still open.".into()));
        }
        // Its connection is being closed or was replaced: nothing is sent,
        // also by one that only got its turn now.
        if waited == Waited::Gone || self.closing.load(Ordering::SeqCst) {
            // Gone has its Activity line already.
            let why = match (waited, end) {
                (Waited::Ready, session::TxnEnd::Commit) => self.commit_not_sent(),
                _ => outstanding::gone_unsent(&self.profile().display_name()),
            };
            return Err(TxnError::Failed(why));
        }
        self.settle_before_end(matches!(end, session::TxnEnd::Commit)).await.map_err(|unsettled| match unsettled {
            super::UnsettledEnd::NotSent(why) | super::UnsettledEnd::Unanswered(why) => TxnError::Failed(why),
            super::UnsettledEnd::Taken(why) => TxnError::Unknown(why),
        })?;
        self.ask_to_end(txn, end)?;
        self.send_end(txn, end, origin).await
    }

    /// Asks the session to end `txn`: `Ok` when the statement may be sent.
    pub(super) fn ask_to_end(&self, txn: TxnId, end: session::TxnEnd) -> Result<(), TxnError> {
        let input = match end {
            session::TxnEnd::Commit => session::Input::Commit { txn },
            session::TxnEnd::Rollback(cause) => session::Input::Rollback { txn, cause },
        };
        // A COMMIT on a cut connection is told lost, not asked for.
        self.notice_cut();
        let applied = self.actor.apply(input);
        if let Some(epoch) = applied.lost {
            return Err(TxnError::Lost { txn, epoch });
        }
        if applied.gone {
            return Err(TxnError::Gone);
        }
        Ok(())
    }

    /// Sends the COMMIT / ROLLBACK that ends `txn`, once the session asked
    /// for it (a command above, or its automatic rollback).
    pub(crate) async fn send_end(&self, txn: TxnId, end: session::TxnEnd, origin: Origin) -> Result<(), TxnError> {
        let r = self.exec_end(txn, end, origin).await;
        match r.outcome {
            StreamOutcome::Unknown(e) if matches!(end, session::TxnEnd::Commit) => {
                let unsure = e.starts_with(crate::results::COMMIT_UNSURE);
                Err(TxnError::Failed(if unsure { e } else { crate::results::unknown_commit_words(self.snapshot().ended.as_ref()) }))
            }
            StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => Err(TxnError::Failed(e)),
            _ if r.end_gone => Err(TxnError::Gone),
            _ => Ok(()),
        }
    }

    /// The COMMIT / ROLLBACK of `txn` itself, with what became of it.
    pub(super) async fn exec_end(&self, txn: TxnId, end: session::TxnEnd, origin: Origin) -> Executed {
        let stmt = match end {
            session::TxnEnd::Commit => "COMMIT",
            session::TxnEnd::Rollback(_) => "ROLLBACK",
        };
        let mut sink = stream::Sink::collect(0);
        self.exec(Stmt::from(stmt), &mut sink, origin, gate::Source::Internal, session::Purpose::End { txn, end }).await
    }

    /// How the server reads this session's text, when it has said: for a
    /// check made outside a run, which must judge as the run will.
    pub fn server_settings(&self) -> Option<crate::sql::ServerSettings> {
        self.backend().server_settings()
    }

    /// The literal style of this session, for previews (MySQL: from
    /// `@@session.sql_mode`, read at connect).
    pub fn literal_style(&self) -> crate::engine::LiteralStyle {
        self.backend().literal_style()
    }

    /// The saved rows as the server has them, read by their keys. `current`:
    /// inside a transaction on MySQL or MariaDB, past its snapshot.
    pub(super) async fn read_saved(&self, plan: &sql::EditPlan, keys: SavedKeys, current: bool) -> AppliedEdits {
        let mut applied = AppliedEdits {
            statements: plan.steps.len(),
            saved: keys
                .iter()
                .map(|(change, key)| SavedRow { change: *change, key: key.as_ref().map(|k| k.iter().map(|b| b.value.clone()).collect()), cells: None })
                .collect(),
            columns: Vec::new(),
            unread: None,
        };
        let known: Vec<(usize, Vec<Bind>)> = keys.into_iter().filter_map(|(change, key)| Some((change, key?))).collect();
        if known.is_empty() {
            return applied;
        }
        let style = self.literal_style();
        let sql = if current { plan.read_back_current(&known, style) } else { plan.read_back(&known, style) };
        let read = BoundStatement { sql, binds: Vec::new() };
        match self.run_bound(&read, known.len() + 1).await.0.outcome {
            Outcome::Rows(rs) => {
                let width = rs.columns.len();
                // The first column is `jnana_row`, the change's index.
                applied.columns = rs.columns.iter().skip(1).map(|c| c.name.clone()).collect();
                for row in rs.cells.chunks(width.max(1)) {
                    let Some(change) = row.first().and_then(|c| c.as_deref()).and_then(|c| c.parse::<usize>().ok()) else { continue };
                    if let Some(saved) = applied.saved.iter_mut().find(|s| s.change == change) {
                        saved.cells = Some(row[1..].to_vec());
                    }
                }
            }
            Outcome::Error(e) | Outcome::Unknown(e) => applied.unread = Some(e),
            Outcome::Affected(_) => applied.unread = Some("the server returned no rows".into()),
        }
        applied
    }

    /// MySQL and MariaDB: the table's AUTO_INCREMENT column, whose value an
    /// INSERT's reply carries.
    pub(super) async fn auto_increment_column(&self, table: &sql::TableRef) -> Option<String> {
        let literal = |s: &str| crate::sql::quote_literal(s, Engine::MySql);
        let text = format!(
            "SELECT COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = {} AND TABLE_NAME = {} AND EXTRA LIKE '%auto_increment%'",
            literal(&table.schema),
            literal(&table.name)
        );
        match self.run_one(&text, 1, Origin::Internal, gate::Source::Internal).await.outcome {
            Outcome::Rows(rs) => rs.cell(0, 0).map(str::to_string),
            _ => None,
        }
    }

    /// Runs one generated statement with its bound values (grid edits only),
    /// keeping at most `rows` of its result; also the AUTO_INCREMENT value
    /// its reply carried (0: none).
    pub(super) async fn run_bound(&self, stmt: &BoundStatement, rows: usize) -> (StatementResult, u64) {
        let mut sink = stream::Sink::collect(rows);
        let r = self.exec(Stmt::from(stmt), &mut sink, Origin::User, gate::Source::Generated, session::Purpose::Statement).await;
        let warnings = sink.warnings();
        let insert_id = sink.insert_id();
        let outcome = match r.outcome {
            StreamOutcome::Rows { .. } => Outcome::Rows(sink.into_result_set()),
            StreamOutcome::Affected(n) => Outcome::Affected(n),
            StreamOutcome::Error(e) => Outcome::Error(e),
            StreamOutcome::Unknown(e) => Outcome::Unknown(e),
        };
        let result = StatementResult { sql: stmt.sql.clone(), outcome, elapsed: r.elapsed, error_kind: r.kind, note: r.note, kind: self.engine().dialect().statement_kind(&stmt.sql), warnings, sent: None };
        (result, insert_id)
    }

    /// Runs step `step` of `plan` and checks it changed its row (a batched
    /// DELETE: its rows). `auto`: MySQL's AUTO_INCREMENT column.
    pub(super) async fn run_edit_step(&self, plan: &sql::EditPlan, step: &sql::EditStep, auto: Option<&str>) -> Result<StepDone, StepFailure> {
        let caps = plan.engine.capabilities();
        match self.names_two_moments(plan, step).await {
            Ok(None) => {}
            Ok(Some(error)) | Err(error) => return Err(StepFailure { error, lost: false, cancelled: false }),
        }
        // A RETURNING insert answers with its one row.
        let (result, insert_id) = self.run_bound(&step.statement, 1).await;
        let lost = matches!(result.outcome, Outcome::Unknown(_)) || matches!(result.error_kind, Some(ErrorKind::SessionLost | ErrorKind::OutcomeUnknown));
        let cancelled = result.error_kind == Some(ErrorKind::Cancelled);
        let mut row_key = step.row_key.clone();
        let unchanged = step.verb == "UPDATE" && caps.counts_changed_rows && matches!(result.outcome, Outcome::Affected(0));
        let problem = match result.outcome {
            Outcome::Error(e) | Outcome::Unknown(e) => Some(e),
            Outcome::Affected(n) => match step.verb {
                "INSERT" => None,
                "UPDATE" if n == 0 && caps.counts_changed_rows => None,
                _ if n == step.rows as u64 => None,
                verb if step.rows > 1 => {
                    Some(format!("{verb} matched {n} rows instead of {}: some were changed or deleted since they were fetched.", step.rows))
                }
                verb if n == 0 => Some(format!("{verb} matched no row: it was changed or deleted since it was fetched.")),
                verb => Some(format!("{verb} matched {n} rows instead of one.")),
            },
            Outcome::Rows(rs) => {
                for ((key, column), cell) in row_key.iter_mut().zip(&plan.key_columns).zip(&rs.cells) {
                    *key = Some(Bind { value: cell.as_deref().map(str::to_string), ..column.clone() });
                }
                None
            }
        };
        if let Some(error) = problem {
            return Err(StepFailure { error, lost, cancelled });
        }
        if insert_id > 0 {
            for (key, column) in row_key.iter_mut().zip(&plan.key_columns) {
                if key.is_none() && auto.is_some_and(|a| a.eq_ignore_ascii_case(&column.column)) {
                    *key = Some(Bind { value: Some(insert_id.to_string()), ..column.clone() });
                }
            }
        }
        Ok(StepDone { saved: (step.verb != "DELETE").then(|| (step.change, row_key.into_iter().collect())), unchanged })
    }
}
