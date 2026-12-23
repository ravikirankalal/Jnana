//! Ending and replaying on a user session: the user's Commit and Rollback,
//! the COMMIT / ROLLBACK the session asks for, the reviewed grid edits that
//! run in one transaction, and the replay of the settings a reconnect did
//! not restore.
//!
//! Not here: the transaction state machine ([`crate::session`]), the gate
//! that approves the statements ([`super::gating`]), closing the session
//! (`user.rs`).

use super::*;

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
    async fn end_txn(&self, txn: TxnId, end: session::TxnEnd, origin: Origin) -> Result<(), TxnError> {
        let input = match end {
            session::TxnEnd::Commit => session::Input::Commit { txn },
            session::TxnEnd::Rollback(cause) => session::Input::Rollback { txn, cause },
        };
        let applied = self.actor.apply(input);
        if let Some(epoch) = applied.lost {
            return Err(TxnError::Lost { txn, epoch });
        }
        if applied.gone {
            return Err(TxnError::Gone);
        }
        self.send_end(txn, end, origin).await
    }

    /// Sends the COMMIT / ROLLBACK that ends `txn`, once the session asked
    /// for it (a command above, or its automatic rollback).
    pub(crate) async fn send_end(&self, txn: TxnId, end: session::TxnEnd, origin: Origin) -> Result<(), TxnError> {
        let stmt = match end {
            session::TxnEnd::Commit => "COMMIT",
            session::TxnEnd::Rollback(_) => "ROLLBACK",
        };
        let mut sink = stream::Sink::collect(0);
        let r = self.exec(Stmt::from(stmt), &mut sink, origin, gate::Source::Internal, session::Purpose::End { txn, end }).await;
        match r.outcome {
            StreamOutcome::Unknown(_) if matches!(end, session::TxnEnd::Commit) => Err(TxnError::Failed(COMMIT_UNKNOWN.into())),
            StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => Err(TxnError::Failed(e)),
            _ if r.end_gone => Err(TxnError::Gone),
            _ => Ok(()),
        }
    }

    /// Runs `plan` (the one the Review dialog showed) in one transaction of
    /// this session, with binds. Refused while the session has a
    /// transaction of its own; each step must change exactly one row (a
    /// MySQL update 0 or 1); any failure rolls everything back. Waits for a
    /// run of the session to finish.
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
            return Ok(AppliedEdits { statements: 0 });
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
        APPROVED.scope(approved, self.send_edits(plan)).await?;
        Ok(AppliedEdits { statements: plan.steps.len() })
    }

    async fn send_edits(&self, plan: &sql::EditPlan) -> Result<()> {
        if self.in_transaction() {
            anyhow::bail!(
                "A transaction is open on this connection. Commit or roll it back first, so these changes run on their own."
            );
        }
        let caps = plan.engine.capabilities();
        if caps.begins_explicitly
            && let Outcome::Error(e) | Outcome::Unknown(e) = self.run_one("BEGIN", 0, Origin::User, gate::Source::Generated).await.outcome
        {
            anyhow::bail!(e);
        }
        for step in &plan.steps {
            let problem = match self.run_bound(&step.statement).await.outcome {
                Outcome::Error(e) | Outcome::Unknown(e) => Some(e),
                Outcome::Affected(n) => match step.verb {
                    "INSERT" => None,
                    "UPDATE" if n == 0 && caps.counts_changed_rows => None,
                    _ if n == 1 => None,
                    verb if n == 0 => Some(format!("{verb} matched no row: it was changed or deleted since it was fetched.")),
                    verb => Some(format!("{verb} matched {n} rows instead of one.")),
                },
                Outcome::Rows(_) => None,
            };
            if let Some(problem) = problem {
                self.roll_back_edits().await;
                anyhow::bail!(problem);
            }
        }
        if let Outcome::Error(e) | Outcome::Unknown(e) = self.run_one("COMMIT", 0, Origin::User, gate::Source::Generated).await.outcome {
            self.roll_back_edits().await;
            anyhow::bail!(e);
        }
        Ok(())
    }

    /// Runs one generated statement with its bound values (grid edits only).
    async fn run_bound(&self, stmt: &crate::bind::BoundStatement) -> StatementResult {
        let mut sink = stream::Sink::collect(0);
        let r = self.exec(Stmt::from(stmt), &mut sink, Origin::User, gate::Source::Generated, session::Purpose::Statement).await;
        let warnings = sink.warnings();
        let outcome = match r.outcome {
            StreamOutcome::Rows { .. } => Outcome::Rows(sink.into_result_set()),
            StreamOutcome::Affected(n) => Outcome::Affected(n),
            StreamOutcome::Error(e) => Outcome::Error(e),
            StreamOutcome::Unknown(e) => Outcome::Unknown(e),
        };
        StatementResult { sql: stmt.sql.clone(), outcome, elapsed: r.elapsed, error_kind: r.kind, note: r.note, kind: self.engine().dialect().statement_kind(&stmt.sql), warnings, sent: None }
    }

    async fn roll_back_edits(&self) {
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
