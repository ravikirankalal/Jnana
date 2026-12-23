//! Ending and replaying on a user session: the user's Commit and Rollback,
//! the COMMIT / ROLLBACK the session asks for, the reviewed grid edits that
//! run in one transaction (and the read of the saved rows after it), and the
//! replay of the settings a reconnect did not restore.
//!
//! Not here: the transaction state machine ([`crate::session`]), the gate
//! that approves the statements ([`super::gating`]), closing the session
//! (`user.rs`).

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
            let req = RunRequest { expect_epoch: req.expect_epoch.or(Some(epoch)), tab: req.tab, ..RunRequest::default() };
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
    /// to another session). Waits for a run of the session to finish.
    pub async fn commit(&self, txn: TxnId) -> Result<(), TxnError> {
        let _lock = self.run_lock.lock().await;
        // The strip's button, not a statement typed: Activity, not History.
        UNRECORDED.scope((), self.end_txn(txn, session::TxnEnd::Commit, Origin::User)).await
    }

    /// Rolls back transaction `txn` of this session (`ROLLBACK`).
    pub async fn rollback(&self, txn: TxnId) -> Result<(), TxnError> {
        let _lock = self.run_lock.lock().await;
        // The strip's button, not a statement typed: Activity, not History.
        UNRECORDED.scope((), self.end_txn(txn, session::TxnEnd::Rollback(RollbackCause::User), Origin::User)).await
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
            StreamOutcome::Unknown(_) if matches!(end, session::TxnEnd::Commit) => Err(TxnError::Failed(COMMIT_UNKNOWN.into())),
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

    /// Runs `plan` (the one the Review dialog showed) in one transaction of
    /// this session, with binds. Refused while the session has a
    /// transaction of its own; each step must change exactly one row (a
    /// MySQL update 0 or 1); any failure rolls everything back. Waits for a
    /// run of the session to finish.
    ///
    /// Once committed, the updated and inserted rows are read back by their
    /// keys in one SELECT on this session; a failure there leaves the edits
    /// committed and says why in [`AppliedEdits::unread`].
    pub async fn apply_edits(&self, plan: &sql::EditPlan) -> Result<AppliedEdits> {
        self.apply_edits_for(plan, None).await
    }

    /// [`UserSession::apply_edits`] from the tab tagged `tab` (see
    /// [`RunRequest::tab`]): every row it logs (the BEGIN, each step, the
    /// COMMIT or ROLLBACK) carries the tag.
    pub async fn apply_edits_for(&self, plan: &sql::EditPlan, tab: Option<u64>) -> Result<AppliedEdits> {
        let _lock = self.run_lock.lock().await;
        // In Activity, not in History: the user reviewed edits, not SQL.
        crate::RUN_TAB.scope(tab, UNRECORDED.scope((), self.apply_edits_in_transaction(plan))).await
    }

    /// The literal style of this session, for previews (MySQL: from
    /// `@@session.sql_mode`, read at connect).
    pub fn literal_style(&self) -> crate::engine::LiteralStyle {
        self.backend().literal_style()
    }

    async fn apply_edits_in_transaction(&self, plan: &sql::EditPlan) -> Result<AppliedEdits> {
        if plan.is_empty() {
            return Ok(AppliedEdits::default());
        }
        if plan.engine != self.engine() {
            anyhow::bail!("These changes were reviewed for another engine, so they were not applied.");
        }
        let texts = plan.texts();
        let approved = match self.gated_run(gate::Source::Generated, &texts, RunRequest::default()).await {
            Ok(epoch) => epoch,
            Err(GateStop::Refused(r)) => return Err(r.into()),
            Err(GateStop::Confirm(c)) => {
                jnana_report::fault(jnana_report::Fault::EditsAskedConfirmation);
                debug_assert!(false, "grid edits asked for a confirmation: {:?}", c.reasons);
                anyhow::bail!("These changes need a confirmation, so they were not applied.");
            }
        };
        // BEGIN, every edit and COMMIT on the session the gate approved: a
        // reconnect meanwhile refuses the rest rather than run it in
        // autocommit.
        APPROVED
            .scope(approved, async {
                let keys = self.send_edits(plan).await?;
                Ok::<_, anyhow::Error>(self.read_saved(plan, keys, false).await)
            })
            .await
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

    async fn send_edits(&self, plan: &sql::EditPlan) -> Result<SavedKeys> {
        if self.in_transaction() {
            anyhow::bail!(
                "A transaction is open on this connection. Commit or roll it back first, so these changes run on their own."
            );
        }
        let caps = plan.engine.capabilities();
        // Read before BEGIN, so it is no part of the transaction.
        let made = plan.engine == Engine::MySql && plan.steps.iter().any(|s| s.row_key.iter().any(Option::is_none));
        let auto = if made { self.auto_increment_column(&plan.target).await } else { None };
        let mut keys: SavedKeys = Vec::new();
        if caps.begins_explicitly
            && let Outcome::Error(e) | Outcome::Unknown(e) = self.run_one("BEGIN", 0, Origin::User, gate::Source::Generated).await.outcome
        {
            anyhow::bail!(e);
        }
        for step in &plan.steps {
            match self.run_edit_step(plan, step, auto.as_deref()).await {
                Ok(done) => keys.extend(done.saved),
                Err(failed) => {
                    self.roll_back_failed_apply().await;
                    anyhow::bail!(failed.error);
                }
            }
        }
        match self.run_one("COMMIT", 0, Origin::User, gate::Source::Generated).await.outcome {
            Outcome::Error(e) => {
                self.roll_back_failed_apply().await;
                anyhow::bail!(e);
            }
            Outcome::Unknown(e) => {
                self.roll_back_failed_apply().await;
                return Err(crate::CommitUnknown(e).into());
            }
            _ => {}
        }
        Ok(keys)
    }

    /// Runs one generated statement with its bound values (grid edits only),
    /// keeping at most `rows` of its result; also the AUTO_INCREMENT value
    /// its reply carried (0: none).
    async fn run_bound(&self, stmt: &BoundStatement, rows: usize) -> (StatementResult, u64) {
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
        // A RETURNING insert answers with its one row.
        let (result, insert_id) = self.run_bound(&step.statement, 1).await;
        let lost = matches!(result.outcome, Outcome::Unknown(_)) || matches!(result.error_kind, Some(ErrorKind::SessionLost | ErrorKind::OutcomeUnknown));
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
            return Err(StepFailure { error, lost });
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

    async fn roll_back_failed_apply(&self) {
        match self.snapshot().txn {
            Some(t) => {
                let _ = self.end_txn(t.id, session::TxnEnd::Rollback(RollbackCause::Failed), Origin::User).await;
            }
            None => {
                let _ = self.run_one("ROLLBACK", 0, Origin::User, gate::Source::Internal).await;
            }
        }
    }
}
