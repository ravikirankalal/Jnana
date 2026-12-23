//! Running the edits as they are made: what the grid was typed into goes to
//! the journal, the journal's next step is sent on the tab's own query
//! connection, one at a time, and its answer is put into the grid. Also the
//! user's Commit, Roll back, Run again and Forget them, and a transaction
//! ended from outside.
//!
//! Not here: the order of steps and what is kept (`journal`), the calls and
//! what an answer means to the journal (`edit_db`), the rows an answer changes
//! (`saved`), turning edit mode on and off and leaving it (`edit_mode`),
//! drawing the strip and band (`edit_view`).
//!
//! A step's task is never dropped: dropping a statement in flight would roll
//! its transaction back unsaid. Roll back asks the server to stop it instead.

use std::collections::BTreeMap;
use std::sync::Arc;

use jnana_connections::SessionKey;
use jnana_db::sql::{EditColumn, EditPlan, RowChange};
use jnana_db::{AppliedEdits, EditBy, EditFailure, EditFailureKind, TxnId, UserSession};
use jnana_ui::system::EditLook;

use super::edit_db::{Call, EditDb, Reply, SessionDb, settle};
use super::journal::{ActionId, ActionState, Change, Journal, Step, Stop, StopCause, Target};
use super::*;
use crate::grid::CellMark;
use crate::txn::TxEvent;

/// The edit transaction that is open, and the query connection it is on
/// (`None` with a stand-in).
#[derive(Debug, Clone, Copy)]
pub(super) struct OpenEdits {
    pub(super) id: TxnId,
    pub(super) key: Option<SessionKey>,
}

/// What to do once no change is left open.
pub(super) type After = Box<dyn FnOnce(&mut ResultsControls, &mut Window, &mut Context<ResultsControls>)>;

#[derive(Default)]
pub(super) struct Driver {
    pub(super) journal: Journal,
    /// The grid the journal's rows are of, held while it has any.
    pub(super) grid: Option<Entity<TableState<ResultsGrid>>>,
    pub(super) txn: Option<OpenEdits>,
    /// The open transaction's way to the database.
    db: Option<Arc<dyn EditDb>>,
    /// A step is in flight.
    pub(super) busy: bool,
    /// Roll back was pressed: the statement in flight is to be stopped.
    stop_asked: bool,
    /// The rows of the statement plan in flight, each with its columns, in
    /// the order of the plan's changes.
    sent: Vec<(usize, Vec<(usize, Option<String>)>)>,
    /// "Row 5003, total": the statement the server refused.
    pub(super) refused: Option<String>,
    /// Commit's question is open at its button.
    pub(super) guard_open: bool,
    /// The agent waiting on this transaction.
    pub(super) waiter: Option<SharedString>,
    pub(super) after: Option<(gpui_kit::AnyWindowHandle, After)>,
    /// The stand-in for the session (headless tests).
    pub(super) stand_in: Option<Arc<dyn EditDb>>,
    /// An agent's card, and who asked to end the transaction.
    pub(super) agent: super::agent::AgentWork,
}

/// Where a step is sent.
enum Way {
    Ready(Arc<dyn EditDb>),
    Pool(jnana_db::Acquire, Uuid),
}

fn not_run(error: impl Into<String>) -> EditFailure {
    EditFailure { kind: EditFailureKind::NotRun, error: error.into(), change: None }
}

async fn call<T: Send + 'static>(db: &Arc<dyn EditDb>, work: Call<T>, cx: &gpui_kit::AsyncApp) -> Result<T, EditFailure> {
    if db.on_database_runtime() { jnana_ui::on_tokio(cx, work).await } else { work.await }
}

/// What came back for the step in flight.
enum Answer {
    Ran(ActionId, Result<AppliedEdits, EditFailure>),
    Committed(Result<(), EditFailure>),
    RolledBack(Result<(), EditFailure>),
}

impl ResultsControls {
    /// Keeps what is being typed into a cell, and takes it to the journal.
    pub(crate) fn close_cell(&mut self, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid()
            && grid.read(cx).delegate().is_typing()
        {
            grid.update(cx, |t, cx| {
                t.delegate_mut().commit_edit(cx);
                cx.notify();
            });
        }
        self.take_typed(cx);
    }

    /// The values typed into the grid since last asked: each an action of its
    /// own, and the next step is sent.
    pub(super) fn take_typed(&mut self, cx: &mut Context<Self>) {
        let Some(grid) = self.grid() else { return };
        let typed = grid.update(cx, |t, _| t.delegate_mut().take_typed());
        if typed.is_empty() {
            return;
        }
        if self.edits.journal.is_empty() {
            self.edits.grid = Some(grid.clone());
        }
        for (row, column, value) in typed {
            let was = grid.read(cx).delegate().committed_value(row, column);
            self.edits.journal.push(vec![Change::Cell { row: Target::Fetched(row), column, value, was }], false);
        }
        self.drive(cx);
    }

    /// Sends what is next, if nothing is in flight.
    pub(super) fn drive(&mut self, cx: &mut Context<Self>) {
        while !self.edits.busy {
            match self.edits.journal.take_step() {
                Some(Step::Run { action, changes }) => self.send_run(action, changes, cx),
                Some(Step::Commit) => self.send_end(true, cx),
                Some(Step::RollBack) => self.send_end(false, cx),
                None => break,
            }
        }
        self.show_marks(cx);
    }

    /// The statements of one action, with each row found by the key it has in
    /// the transaction now.
    fn plan_for(&mut self, changes: &[Change], cx: &App) -> Result<EditPlan, String> {
        let (Some(table), Some(grid)) = (self.table.as_ref(), self.edits.grid.as_ref()) else {
            return Err("The rows are no longer on show.".into());
        };
        let grid = grid.read(cx).delegate();
        let mut rows: BTreeMap<usize, Vec<(usize, Option<String>)>> = BTreeMap::new();
        for change in changes {
            if let Change::Cell { row: Target::Fetched(row), column, value, .. } = change {
                rows.entry(*row).or_default().push((*column, value.clone()));
            }
        }
        let keys = grid.key_columns().to_vec();
        let row_changes: Vec<RowChange> = rows
            .iter()
            .map(|(row, values)| RowChange::Update {
                key: keys.iter().map(|&k| grid.cell(*row, k).map(str::to_string)).collect(),
                values: values.clone(),
            })
            .collect();
        // A grid column with no catalog match keeps the grid's type, unbound.
        let bind_types = match &self.meta {
            TableMeta::Ready { bind_types, .. } => bind_types.as_slice(),
            _ => &[],
        };
        let columns: Vec<EditColumn> = grid
            .columns()
            .iter()
            .map(|c| {
                let bind_type = bind_types.iter().find(|(n, _)| *n == c.name).and_then(|(_, t)| t.clone());
                EditColumn::new(c.name.clone(), c.type_name.clone(), bind_type)
            })
            .collect();
        let plan = jnana_db::sql::edit_plan(table.engine, &table.target, &columns, &keys, &row_changes);
        self.edits.sent = rows.into_iter().collect();
        plan.map_err(|e| match e {
            jnana_db::BindError::NotANumber { column, .. } => format!("{column} needs a number."),
        })
    }

    fn way(&self, cx: &mut Context<Self>) -> Result<Way, String> {
        if let Some(db) = &self.edits.stand_in {
            return Ok(Way::Ready(db.clone()));
        }
        match (self.acquire(cx), self.connection) {
            (Some(Ok(acquire)), Some(connection)) => Ok(Way::Pool(acquire, connection)),
            _ => Err("The connection is closed.".into()),
        }
    }

    fn send_run(&mut self, action: ActionId, changes: Vec<Change>, cx: &mut Context<Self>) {
        self.edits.busy = true;
        let plan = match self.plan_for(&changes, cx) {
            Ok(plan) => plan,
            // A value that can't be bound: refused before anything is sent,
            // and the transaction is rolled back as for any refused edit.
            Err(words) => {
                self.undo_open(cx);
                let change = Some(0);
                self.answered(Answer::Ran(action, Err(EditFailure { kind: EditFailureKind::Refused, error: words, change })), cx);
                return;
            }
        };
        let way = match self.way(cx) {
            Ok(way) => way,
            Err(words) => {
                self.answered(Answer::Ran(action, Err(not_run(words))), cx);
                return;
            }
        };
        self.tab_changed(cx);
        let agent = self.edits.journal.actions().iter().find(|a| a.id == action).and_then(|a| a.by.clone());
        let by = EditBy { tab: Some(self.tab.entity_id().as_u64()), agent };
        let open = self.edits.txn.map(|t| t.id);
        cx.spawn(async move |this, cx| {
            // The lease is held until the statement has answered; the open
            // transaction then keeps the connection the tab's.
            let (db, key, lease) = match way {
                Way::Ready(db) => (db, None, None),
                Way::Pool(acquire, connection) => match acquire.await {
                    Ok(lease) => {
                        let session: Arc<UserSession> = (*lease).clone();
                        let key = SessionKey::new(connection, session.id);
                        (Arc::new(SessionDb(session)) as Arc<dyn EditDb>, Some(key), Some(lease))
                    }
                    Err(e) => {
                        _ = this.update(cx, |this, cx| this.answered(Answer::Ran(action, Err(not_run(e.to_string()))), cx));
                        return;
                    }
                },
            };
            let txn = match open {
                Some(txn) => txn,
                None => match call(&db, db.begin(by.clone()), cx).await {
                    Ok(txn) => txn,
                    Err(failure) => {
                        _ = this.update(cx, |this, cx| this.answered(Answer::Ran(action, Err(failure)), cx));
                        return;
                    }
                },
            };
            if this.update(cx, |this, cx| this.began(txn, key, db.clone(), cx)).is_err() {
                return;
            }
            let result = call(&db, db.run(txn, plan, action, by), cx).await;
            drop(lease);
            _ = this.update(cx, |this, cx| this.answered(Answer::Ran(action, result), cx));
        })
        .detach();
    }

    fn began(&mut self, id: TxnId, key: Option<SessionKey>, db: Arc<dyn EditDb>, cx: &mut Context<Self>) {
        self.edits.txn = Some(OpenEdits { id, key });
        self.edits.db = Some(db);
        if self.edits.stop_asked {
            self.stop_statement(cx);
        }
        cx.notify();
        self.tab_changed(cx);
    }

    fn send_end(&mut self, commit: bool, cx: &mut Context<Self>) {
        self.edits.busy = true;
        let (Some(open), Some(db)) = (self.edits.txn, self.edits.db.clone()) else {
            // Nothing is open: a rollback of kept changes, which were never run.
            let answer = if commit { Answer::Committed(Err(not_run("No transaction is open."))) } else { Answer::RolledBack(Ok(())) };
            self.answered(answer, cx);
            return;
        };
        let by = EditBy { tab: Some(self.tab.entity_id().as_u64()), agent: self.edits.agent.ender.take() };
        self.tab_changed(cx);
        cx.spawn(async move |this, cx| {
            let answer = if commit {
                Answer::Committed(call(&db, db.commit(open.id, by), cx).await)
            } else {
                Answer::RolledBack(call(&db, db.roll_back(open.id, by), cx).await)
            };
            _ = this.update(cx, |this, cx| this.answered(answer, cx));
        })
        .detach();
    }

    /// Rolls back the open transaction without waiting for it.
    fn undo_open(&mut self, cx: &mut Context<Self>) {
        let (Some(open), Some(db)) = (self.edits.txn.take(), self.edits.db.take()) else { return };
        let by = EditBy::from(Some(self.tab.entity_id().as_u64()));
        cx.spawn(async move |_, cx| _ = call(&db, db.roll_back(open.id, by), cx).await).detach();
    }

    /// Cancels the edit statement running on the server.
    fn stop_statement(&mut self, cx: &mut Context<Self>) {
        let (Some(open), Some(db)) = (self.edits.txn, self.edits.db.clone()) else { return };
        cx.spawn(async move |_, cx| _ = call(&db, db.stop(open.id), cx).await).detach();
    }

    fn answered(&mut self, answer: Answer, cx: &mut Context<Self>) {
        // Typed meanwhile: in the journal before the marks are made again.
        let typed = self.grid().map(|g| g.update(cx, |t, _| t.delegate_mut().take_typed())).unwrap_or_default();
        self.edits.busy = false;
        self.edits.stop_asked = false;
        for (row, column, value) in typed {
            let Some(grid) = self.grid() else { break };
            let was = grid.read(cx).delegate().committed_value(row, column);
            self.edits.journal.push(vec![Change::Cell { row: Target::Fetched(row), column, value, was }], false);
        }
        match answer {
            Answer::Ran(action, Ok(applied)) => {
                let sent = std::mem::take(&mut self.edits.sent);
                self.show_applied(&sent, applied, cx);
                settle(&mut self.edits.journal, Reply::Ran { action, inserted: Vec::new() });
            }
            Answer::Committed(Ok(())) => {
                let cells = self.ran_cells();
                settle(&mut self.edits.journal, Reply::Committed);
                self.committed_rows(&cells, cx);
            }
            Answer::RolledBack(result) => match result {
                Ok(()) => {
                    settle(&mut self.edits.journal, Reply::RolledBack);
                    self.gone(cx);
                }
                Err(failure) => self.failed(failure, cx),
            },
            Answer::Ran(_, Err(failure)) | Answer::Committed(Err(failure)) => self.failed(failure, cx),
        }
        self.drive(cx);
        self.settled(cx);
        self.tab_changed(cx);
    }

    /// The step in flight failed: said, and, when the transaction went with
    /// it, the rows are as they were.
    fn failed(&mut self, failure: EditFailure, cx: &mut Context<Self>) {
        // Only the statement the server named: never a guessed row.
        let refused = failure.change.and_then(|i| self.edits.sent.get(i)).and_then(|(row, values)| self.row_words(*row, values, cx));
        self.edits.refused = refused;
        let nothing_sent = failure.kind == EditFailureKind::NotRun;
        settle(&mut self.edits.journal, Reply::Failed(failure));
        if !self.edits.journal.actions().iter().any(|a| a.state == ActionState::Ran) {
            if nothing_sent {
                self.undo_open(cx);
            }
            self.gone(cx);
        }
        if self.edits.journal.stop().is_some() {
            // What was waiting on these changes ending doesn't happen.
            self.edits.after = None;
        }
    }

    /// "Row 5003, total".
    fn row_words(&self, row: usize, values: &[(usize, Option<String>)], cx: &App) -> Option<String> {
        let grid = self.edits.grid.as_ref()?.read(cx).delegate();
        let key: Vec<String> = grid.key_columns().iter().map(|&k| grid.committed_value(row, k).unwrap_or_else(|| "NULL".into())).collect();
        let columns: Vec<&str> = values.iter().filter_map(|(c, _)| grid.column_name(*c)).collect();
        Some(format!("Row {}, {}", key.join(", "), columns.join(", ")))
    }

    /// The transaction is gone, its changes with it.
    fn gone(&mut self, cx: &mut Context<Self>) {
        self.edits.txn = None;
        self.edits.db = None;
        if let Some(grid) = &self.edits.grid {
            grid.update(cx, |t, cx| {
                t.delegate_mut().restore_rows();
                cx.notify();
            });
        }
    }

    /// The cells whose changes have run.
    fn ran_cells(&self) -> Vec<(usize, usize)> {
        self.edits
            .journal
            .actions()
            .iter()
            .filter(|a| a.state == ActionState::Ran)
            .flat_map(|a| &a.changes)
            .filter_map(|c| match c {
                Change::Cell { row: Target::Fetched(row), column, .. } => Some((*row, *column)),
                _ => None,
            })
            .collect()
    }

    /// The COMMIT landed: the rows as they are, are committed.
    fn committed_rows(&mut self, cells: &[(usize, usize)], cx: &mut Context<Self>) {
        self.edits.txn = None;
        self.edits.db = None;
        self.edits.refused = None;
        if let Some(grid) = &self.edits.grid {
            grid.update(cx, |t, cx| {
                t.delegate_mut().commit_cells(cells);
                cx.notify();
            });
        }
    }

    /// Nothing is left open: what waited for that goes on.
    fn settled(&mut self, cx: &mut Context<Self>) {
        if !self.edits.journal.is_empty() || self.edits.busy {
            return;
        }
        self.edits.refused = None;
        self.edits.guard_open = false;
        if let Some((window, after)) = self.edits.after.take() {
            let me = cx.entity().downgrade();
            cx.defer(move |cx| {
                _ = window.update(cx, |_, window, cx| {
                    _ = me.update(cx, |this, cx| after(this, window, cx));
                });
            });
        }
    }

    /// The marks over the grid's cells, made again from the journal.
    fn show_marks(&mut self, cx: &mut Context<Self>) {
        let mut marks = BTreeMap::new();
        for action in self.edits.journal.actions() {
            for change in &action.changes {
                let Change::Cell { row: Target::Fetched(row), column, value, .. } = change else { continue };
                let (typed, look) = match action.state {
                    ActionState::Waiting | ActionState::Running => (Some(value.clone()), EditLook::OnItsWay),
                    ActionState::Ran => (None, EditLook::Ran),
                    ActionState::NotRun => (Some(value.clone()), EditLook::NotRun),
                    ActionState::Failed => (Some(value.clone()), EditLook::Refused),
                };
                marks.insert((*row, *column), CellMark { typed, look });
            }
        }
        if let Some(grid) = &self.edits.grid {
            grid.update(cx, |t, cx| {
                t.delegate_mut().set_marks(marks);
                cx.notify();
            });
        }
        if self.edits.journal.is_empty() && !self.edits.busy {
            self.edits.grid = None;
        }
        cx.notify();
    }

    /// The tab draws the rail's mark, the Commit bar and the result's mark
    /// from what is here.
    fn tab_changed(&self, cx: &mut Context<Self>) {
        let tab = self.tab.clone();
        cx.defer(move |cx| _ = tab.update(cx, |_, cx| cx.notify()));
    }

    /// Commit what has been changed, once it has run.
    pub fn commit_edits(&mut self, cx: &mut Context<Self>) {
        self.close_cell(cx);
        self.edits.guard_open = false;
        self.edits.agent.ender = None;
        if self.edits.journal.ask_commit() {
            self.drive(cx);
        }
    }

    /// Roll everything back. A statement still running is stopped.
    pub fn roll_back_edits(&mut self, cx: &mut Context<Self>) {
        // What is being typed goes with the rest, on the user's word.
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, _| t.delegate_mut().cancel_edit());
        }
        self.take_typed(cx);
        self.edits.agent.ender = None;
        self.edits.journal.ask_rollback();
        if self.edits.busy && !self.edits.journal.is_committing() {
            self.edits.stop_asked = true;
            self.stop_statement(cx);
        }
        self.drive(cx);
        self.settled(cx);
    }

    /// Rolls back and forgets every change, then calls `then`: for a tab
    /// that is going on the user's word.
    pub(crate) fn roll_back_then(&mut self, then: impl FnOnce(&mut Window, &mut App) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        if self.edits.journal.is_empty() {
            then(window, cx);
            return;
        }
        let after: After = Box::new(move |_: &mut Self, window: &mut Window, cx: &mut Context<Self>| then(window, cx));
        self.edits.after = Some((window.window_handle(), after));
        self.roll_back_edits(cx);
    }

    /// Run the kept changes again. After a lost COMMIT it asks first.
    pub fn run_edits_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edits.journal.stop().is_some_and(|s| s.cause == StopCause::CommitUnknown) {
            let me = cx.entity().downgrade();
            edit_leave::open_run_again(
                move |_, cx| _ = me.update(cx, |this, cx| this.run_again_now(true, cx)),
                window,
                cx,
            );
            return;
        }
        self.run_again_now(false, cx);
    }

    fn run_again_now(&mut self, confirmed: bool, cx: &mut Context<Self>) {
        self.close_cell(cx);
        if self.edits.journal.run_again(confirmed) {
            self.edits.refused = None;
            self.drive(cx);
        }
    }

    /// Gives up the kept changes; what has run stays for Commit.
    pub fn forget_kept_edits(&mut self, cx: &mut Context<Self>) {
        if self.edits.busy {
            return;
        }
        self.edits.journal.forget_unrun();
        self.edits.refused = None;
        if self.edits.journal.is_empty() {
            self.undo_open(cx);
        }
        self.drive(cx);
        self.settled(cx);
        self.tab_changed(cx);
    }

    /// The session said a transaction ended without this grid's asking: the
    /// idle limit, the server, a lost session, or the user's Commit or Roll
    /// back somewhere else.
    pub(crate) fn edit_txn_event(&mut self, event: &TxEvent, cx: &mut Context<Self>) {
        let Some(open) = self.edits.txn else { return };
        let ours = |connection: &SessionKey, txn: &TxnId| *txn == open.id && open.key.is_none_or(|k| k == *connection);
        let stop = |cause| Stop { cause, words: String::new() };
        match event {
            TxEvent::Committed { connection, txn, .. } if ours(connection, txn) => {
                let cells = self.ran_cells();
                self.edits.journal.ended_by_user();
                self.committed_rows(&cells, cx);
            }
            TxEvent::RolledBack { connection, txn, cause, .. } if ours(connection, txn) => {
                match cause {
                    jnana_db::RollbackCause::User => self.edits.journal.ended_by_user(),
                    jnana_db::RollbackCause::Timeout => self.edits.journal.ended_elsewhere(stop(StopCause::Idle)),
                    jnana_db::RollbackCause::SessionLost => self.edits.journal.ended_elsewhere(stop(StopCause::ConnectionLost)),
                    _ => self.edits.journal.ended_elsewhere(stop(StopCause::Ended)),
                }
                if !self.edits.busy {
                    self.gone(cx);
                }
            }
            TxEvent::OutcomeUnknown { connection, txn, .. } if ours(connection, txn) => {
                self.edits.journal.ended_elsewhere(stop(StopCause::CommitUnknown));
                if !self.edits.busy {
                    self.gone(cx);
                }
            }
            _ => return,
        }
        self.drive(cx);
        self.settled(cx);
        self.tab_changed(cx);
    }

    /// Whether the grid opened transaction `txn` on `key`, so the tab shows
    /// no Commit bar of its own for it.
    pub(crate) fn edits_own_txn(&self, key: SessionKey, txn: TxnId) -> bool {
        match self.edits.txn {
            Some(open) => open.id == txn && open.key.is_none_or(|k| k == key),
            // Its BEGIN is on the way.
            None => self.edits.busy,
        }
    }

    /// Whether an edit's statement, COMMIT or ROLLBACK is at the server.
    pub(crate) fn is_sending_edits(&self) -> bool {
        self.edits.busy
    }

    /// The agent waiting for this tab's Commit or Roll back, if one is.
    pub(crate) fn set_commit_waiter(&mut self, agent: Option<SharedString>) {
        self.edits.waiter = agent;
    }

    /// Headless tests: `db` answers in place of the session.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_edit_stand_in_for_test(&mut self, db: &super::StandInEdits) {
        self.edits.stand_in = Some(Arc::new(db.clone()));
    }
}
