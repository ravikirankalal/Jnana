//! Running the edits as they are made: what the grid was typed into goes to
//! the journal, the journal's next step is sent on the tab's own query
//! connection, one at a time, and its answer is put into the grid. Also the
//! user's Commit, Roll back, Run again and Forget them, an Undo's rollback to
//! its savepoint with the rows put back, and a transaction ended from outside.
//!
//! Not here: the order of steps and what is kept (`journal`), the calls and
//! what an answer means to the journal (`edit_db`), the rows an answer changes
//! (`saved`), taking typed values, deleting and adding rows (`edit_rows`),
//! turning edit mode on and off and leaving it (`edit_mode`), drawing the
//! strip and band (`edit_view`).
//!
//! A step's task is never dropped: dropping a statement in flight would roll
//! its transaction back unsaid. Roll back asks the server to stop it instead.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use jnana_connections::SessionKey;
use jnana_db::sql::{EditColumn, EditPlan, RowChange};
use jnana_db::{AppliedEdits, EditBy, EditFailure, EditFailureKind, TxnId, UserSession};
use jnana_ui::system::EditLook;

use super::edit_db::{Call, EditDb, Reply, SessionDb, inserted_keys, settle};
use super::edit_rows::{Told, row_of};
use super::journal::{ActionId, ActionState, Change, Journal, NewRow, Step, Stop, StopCause};
use super::*;
use crate::esc_stops::EscStops;
use crate::grid::{CellMark, RowMark, RowState};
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
    pub(super) db: Option<Arc<dyn EditDb>>,
    /// A step is in flight.
    pub(super) busy: bool,
    /// Roll back was pressed: the statement in flight is to be stopped.
    stop_asked: bool,
    /// The statement's stop was an agent's Stop, not the user's cancel.
    pub(super) stopped_by_agent: bool,
    /// The agent, by its registered name, whose own call the stop on its way
    /// is; `None`: a person's press (which alone may give the connection
    /// up).
    pub(super) agents_press: Option<std::sync::Arc<str>>,
    /// The changes of the statement plan in flight, in its order.
    sent: Vec<Sent>,
    /// "Row 5003, total": the statement the server refused.
    pub(super) refused: Option<String>,
    /// What the band says about a row no statement was sent for.
    pub(super) told: Option<Told>,
    /// New rows the user sends as they are, lacking a column.
    pub(super) anyway: BTreeSet<usize>,
    /// The diff table is chosen on the strip.
    pub(super) diff: bool,
    /// Commit's question is open at its button.
    pub(super) guard_open: bool,
    /// The agent waiting on this transaction.
    pub(super) waiter: Option<SharedString>,
    pub(super) after: Option<(gpui_kit::AnyWindowHandle, After)>,
    /// The stand-in for the session (headless tests).
    pub(super) stand_in: Option<Arc<dyn EditDb>>,
    /// An agent's card, and who asked to end the transaction.
    pub(super) agent: super::agent::AgentWork,
    /// What the rows each action changed held before it, for its Undo.
    snapshots: BTreeMap<ActionId, Vec<RowValues>>,
    /// The agent whose undo is asked for; `None`: the user's.
    pub(super) undo_by: Option<jnana_db::AgentNote>,
    /// The same for the undo sent last: it says who emptied a transaction.
    undone_by: Option<jnana_db::AgentNote>,
    /// The sessions of the agents' changes the user's Undo took out of this
    /// transaction, one for each change.
    taken: Vec<String>,
    /// The transaction an Undo emptied after the user's had taken agents'
    /// changes from it, and its [`Self::taken`].
    pub(super) emptied: Option<(TxnId, Vec<String>)>,
    /// The table query is on its way: nothing is sent meanwhile.
    pub(super) reading: bool,
    /// It waits for the statement in flight.
    pub(super) read_after: Option<super::edit_reread::Again>,
    /// When this transaction first read the rows (MySQL reads them as of then).
    pub(super) as_of: Option<String>,
    /// The number of the statement sent last.
    pub(super) step: u64,
    /// The statement in flight is slow; true when it waits for a lock.
    pub(super) slow: Option<bool>,
    /// Its time limit passed and it was left running: the words for that.
    pub(super) past_limit: Option<Arc<str>>,
    /// The COMMIT or ROLLBACK at the server, by where it went.
    pub(super) ending: Option<Arc<dyn EditDb>>,
    /// Where that end stands for Esc.
    pub(super) esc: EscStops,
    /// Why the cancel of it couldn't be sent.
    pub(super) stop_failed: Option<String>,
    /// The open field's changes seen, and when typing last kept the
    /// transaction open.
    pub(super) strokes: u64,
    pub(super) kept_at: Option<std::time::Instant>,
    /// Run again, asked for while the connection was down.
    pub(super) reconnecting: bool,
    /// What the last Commit wrote (rows changed or added, rows deleted), said
    /// under the rows until the next edit.
    pub(super) committed_said: Option<(usize, usize)>,
}

impl Driver {
    /// The kept rows are in another grid, at other places.
    pub(super) fn move_snapshots(&mut self, places: &BTreeMap<usize, usize>) {
        for (row, _) in self.snapshots.values_mut().flatten() {
            if let Some(at) = places.get(row) {
                *row = *at;
            }
        }
    }
}

/// A data row and its values.
type RowValues = (usize, Vec<Option<Box<str>>>);

/// One change of the plan in flight, by its row in the grid.
pub(super) enum Sent {
    Update { row: usize, values: Vec<(usize, Option<String>)> },
    Delete { row: usize },
    Insert { row: usize, id: usize, values: Vec<(usize, Option<String>)> },
}

/// What a COMMIT writes: the cells that take their tick, the rows deleted and
/// the numbers of the new rows.
#[derive(Default)]
struct Done {
    cells: Vec<(usize, usize)>,
    deleted: Vec<usize>,
    added: Vec<usize>,
}

/// Where a step is sent.
enum Way {
    Ready(Arc<dyn EditDb>),
    Pool(jnana_db::Acquire, Uuid),
}

fn not_run(error: impl Into<String>) -> EditFailure {
    EditFailure { kind: EditFailureKind::NotRun, error: error.into(), change: None, end: None }
}

pub(super) async fn call<T: Send + 'static>(db: &Arc<dyn EditDb>, work: Call<T>, cx: &gpui_kit::AsyncApp) -> Result<T, EditFailure> {
    if db.on_database_runtime() { jnana_ui::on_tokio(cx, work).await } else { work.await }
}

/// What came back for the step in flight.
enum Answer {
    Ran(ActionId, Result<AppliedEdits, EditFailure>),
    Committed(Result<(), EditFailure>),
    RolledBack(Result<(), EditFailure>),
    Undone(ActionId, Result<(), EditFailure>),
    /// The transaction that was left with no change in it is closed.
    Closed,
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

    /// Takes what was typed into the grid and the new rows left, and sends
    /// what is next. Called as the grid changes.
    pub(super) fn take_typed(&mut self, cx: &mut Context<Self>) {
        self.keep_awake(cx);
        let typed = self.journal_typed(cx);
        let left = self.release_left_rows(cx);
        if typed || left {
            self.drive(cx);
        }
    }

    /// Sends what is next, if nothing is in flight.
    pub(super) fn drive(&mut self, cx: &mut Context<Self>) {
        while !self.edits.busy {
            // While the rows are read again only a Roll back is sent: what ran
            // meanwhile would not be in them.
            if (self.edits.reading || self.edits.read_after.is_some()) && !self.edits.journal.rollback_asked() {
                break;
            }
            match self.edits.journal.take_step() {
                Some(Step::Run { action, changes }) => self.send_run(action, changes, cx),
                Some(Step::Commit) => self.send_end(true, cx),
                Some(Step::RollBack) => self.send_end(false, cx),
                Some(Step::Undo { savepoint }) => self.send_undo(savepoint, cx),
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
        let mut updates: BTreeMap<usize, Vec<(usize, Option<String>)>> = BTreeMap::new();
        let (mut deletes, mut inserts) = (Vec::new(), Vec::new());
        for change in changes {
            match change {
                Change::Cell { row, column, value, .. } => {
                    if let Some(row) = row_of(grid, *row) {
                        updates.entry(row).or_default().push((*column, value.clone()));
                    }
                }
                Change::Delete { row } => deletes.extend(row_of(grid, *row)),
                Change::Insert { new_id } => inserts.extend(grid.new_row_at(*new_id).map(|row| (row, *new_id))),
            }
        }
        let keys = grid.key_columns().to_vec();
        let key = |row: usize| -> Vec<Option<String>> { keys.iter().map(|&k| grid.cell(row, k).map(str::to_string)).collect() };
        let (mut row_changes, mut sent) = (Vec::new(), Vec::new());
        for (row, values) in updates {
            row_changes.push(RowChange::Update { key: key(row), values: values.clone() });
            sent.push(Sent::Update { row, values });
        }
        for row in deletes {
            row_changes.push(RowChange::Delete { key: key(row) });
            sent.push(Sent::Delete { row });
        }
        for (row, id) in inserts {
            let values = grid.given_values(row);
            row_changes.push(RowChange::Insert { values: values.clone() });
            sent.push(Sent::Insert { row, id, values });
        }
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
        self.edits.sent = sent;
        plan.map_err(|e| e.message())
    }

    fn way(&self, cx: &mut Context<Self>) -> Result<Way, String> {
        // A change typed or run again while Reconnect is awaited is not sent:
        // it is kept, and only the user's Run again sends it.
        if let Some(why) = self.held(cx) {
            return Err(why.into());
        }
        // The tab is read as the app's way reads it, stand-in or not: a test
        // must meet what the app would.
        #[cfg(any(test, feature = "test-support"))]
        if let Some(tab) = self.tab.upgrade() {
            _ = tab.read(cx).connection(cx);
        }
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
        self.edits.step += 1;
        self.edits.stopped_by_agent = false;
        self.edits.agents_press = None;
        let plan = match self.plan_for(&changes, cx) {
            Ok(plan) => plan,
            // A value that can't be bound: nothing is sent, and what had run
            // stays in the transaction.
            Err(words) => {
                self.answered(Answer::Ran(action, Err(not_run(words))), cx);
                return;
            }
        };
        // With no statement to send, "ran" would be a lie.
        if plan.is_empty() {
            self.answered(Answer::Ran(action, Err(not_run("The rows are no longer on show."))), cx);
            return;
        }
        self.tab_changed(cx);
        let done = self.edits.journal.actions().iter().find(|a| a.id == action);
        let replay = done.is_some_and(|a| a.replay);
        // An agent's change running again is the agent's. One of a new row may
        // carry another key now, which only the user's own call passes: it
        // still says whose change it is.
        let note = done.and_then(|a| a.by.as_ref().map(|b| b.note.clone()));
        let (agent, replay_of) = match done.is_some_and(|a| a.replay && a.on_new_row()) {
            true => (None, note),
            false => (note, None),
        };
        let by = EditBy { tab: Some(self.tab.entity_id().as_u64()), agent, replay, replay_of };
        let open = self.edits.txn.map(|t| t.id);
        cx.spawn(async move |this, cx| {
            // The connection is asked for from here: a step may be sent while
            // the tab, which it is read from, is being updated.
            let way = match this.update(cx, |this, cx| this.way(cx)) {
                Ok(Ok(way)) => way,
                Ok(Err(words)) => {
                    _ = this.update(cx, |this, cx| this.answered(Answer::Ran(action, Err(not_run(words))), cx));
                    return;
                }
                Err(_) => return,
            };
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
        if self.edits.txn.is_none_or(|open| open.id != id) {
            self.edits.taken.clear();
        }
        self.edits.txn = Some(OpenEdits { id, key });
        self.edits.db = Some(db);
        self.ran_on_server(cx);
        if self.edits.stop_asked {
            self.stop_statement(cx);
        }
        self.watch_step(self.edits.step, cx);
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
        self.edits.agent.end_actor = self.edits.agent.ending_for();
        let by = EditBy { tab: Some(self.tab.entity_id().as_u64()), agent: self.edits.agent.ender.take(), ..Default::default() };
        if by.agent.is_none() {
            jnana_connections::acts::by_user(self.tab.entity_id(), jnana_connections::acts::Did::Ended, cx);
        }
        self.tab_changed(cx);
        self.end_sent(db.clone(), cx);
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

    fn send_undo(&mut self, savepoint: ActionId, cx: &mut Context<Self>) {
        self.edits.busy = true;
        let (Some(open), Some(db)) = (self.edits.txn, self.edits.db.clone()) else {
            self.answered(Answer::Undone(savepoint, Err(not_run("No transaction is open."))), cx);
            return;
        };
        let what = super::edit_undo::undo_words(self.edits.journal.undoing_changes());
        self.edits.undone_by = self.edits.undo_by.take();
        let by = EditBy { tab: Some(self.tab.entity_id().as_u64()), agent: self.edits.undone_by.clone(), ..Default::default() };
        self.tab_changed(cx);
        cx.spawn(async move |this, cx| {
            let answer = Answer::Undone(savepoint, call(&db, db.undo(open.id, savepoint, what, by), cx).await);
            _ = this.update(cx, |this, cx| this.answered(answer, cx));
        })
        .detach();
    }

    /// With every change taken back there is nothing left to commit: the
    /// transaction is closed, so it holds no lock. What is typed meanwhile
    /// waits its turn, and runs in a new one.
    pub(super) fn close_empty(&mut self, cx: &mut Context<Self>) {
        if !self.edits.journal.is_empty() || self.edits.busy {
            return;
        }
        let (Some(open), Some(db)) = (self.edits.txn, self.edits.db.clone()) else { return };
        self.edits.busy = true;
        self.end_sent(db.clone(), cx);
        self.gone(cx);
        self.note_end("rolled_back", super::agent::EndedBy::Jnana, Some("undone"), 0);
        // Whose undo emptied it says whose the end is: an agent's own undo
        // is never its loss. A change the user's Undo took before is, also
        // where an agent's undo then emptied it.
        let agent = self.edits.undone_by.take();
        let taken = std::mem::take(&mut self.edits.taken);
        if !taken.is_empty() {
            self.edits.emptied = Some((open.id, taken));
        }
        let by = EditBy { tab: Some(self.tab.entity_id().as_u64()), agent, ..Default::default() };
        cx.spawn(async move |this, cx| {
            _ = call(&db, db.roll_back(open.id, by), cx).await;
            _ = this.update(cx, |this, cx| this.answered(Answer::Closed, cx));
        })
        .detach();
    }

    /// Keeps what the rows of `sent` hold, before the server's values of
    /// action `action` are put over them.
    fn keep_rows(&mut self, action: ActionId, sent: &[Sent], cx: &App) {
        let Some(grid) = &self.edits.grid else { return };
        let grid = grid.read(cx).delegate();
        let rows: Vec<RowValues> = sent
            .iter()
            .filter_map(|s| match s {
                Sent::Update { row, .. } | Sent::Insert { row, .. } => Some(*row),
                Sent::Delete { .. } => None,
            })
            .filter_map(|row| Some((row, grid.row_values(row)?)))
            .collect();
        self.edits.snapshots.insert(action, rows);
    }

    /// The rows as they were at `savepoint`: what ran from there on is put
    /// back, the latest first.
    fn put_back_from(&mut self, savepoint: ActionId, cx: &mut Context<Self>) {
        let ran = self.edits.journal.ran_from(savepoint);
        let rows: Vec<RowValues> = ran.iter().rev().filter_map(|id| self.edits.snapshots.remove(id)).flatten().collect();
        if let Some(grid) = &self.edits.grid {
            grid.update(cx, |t, cx| {
                for (row, values) in &rows {
                    t.delegate_mut().put_back_row(*row, values);
                }
                cx.notify();
            });
        }
    }

    /// Cancels the edit statement running on the server.
    fn stop_statement(&mut self, cx: &mut Context<Self>) {
        let (Some(open), Some(db)) = (self.edits.txn, self.edits.db.clone()) else { return };
        // The key's state is taken here, at the press.
        let press = jnana_db::StopPress::now();
        cx.spawn(async move |this, cx| {
            // Who asked is settled once the caller is done.
            let agent = this.update(cx, |this, _| this.edits.agents_press.clone()).ok().flatten();
            // A stop that can't go is said; the band keeps its Stop.
            if let Err(failure) = call(&db, Box::pin(press.carried(db.stop(open.id, agent))), cx).await {
                _ = this.update(cx, |this, cx| {
                    if this.edits.busy {
                        this.edits.stop_failed = Some(crate::esc_stops::told(this.edits.stop_failed.as_deref(), failure.error));
                        cx.notify();
                        this.tab_changed(cx);
                    }
                });
            }
        })
        .detach();
    }

    fn answered(&mut self, answer: Answer, cx: &mut Context<Self>) {
        // Typed meanwhile: in the journal before the marks are made again.
        self.journal_typed(cx);
        self.edits.busy = false;
        self.edits.stop_asked = false;
        self.edits.slow = None;
        self.edits.past_limit = None;
        self.edits.ending = None;
        self.edits.esc = EscStops::default();
        self.edits.stop_failed = None;
        match answer {
            Answer::Ran(action, Ok(applied)) => {
                let sent = std::mem::take(&mut self.edits.sent);
                let inserts: Vec<(usize, usize)> = sent
                    .iter()
                    .enumerate()
                    .filter_map(|(change, s)| match s {
                        Sent::Insert { id, .. } => Some((change, *id)),
                        _ => None,
                    })
                    .collect();
                let inserted = inserted_keys(&inserts, &applied);
                self.edits.as_of.get_or_insert_with(|| chrono::Local::now().format("%H:%M").to_string());
                self.keep_rows(action, &sent, cx);
                self.show_applied(&sent, applied, cx);
                settle(&mut self.edits.journal, Reply::Ran { action, inserted });
            }
            Answer::Committed(Ok(())) => {
                let done = self.done_by_commit(cx);
                let (rows, by) = (self.open_rows_changed(), self.end_asker());
                self.note_end("committed", by, None, rows);
                settle(&mut self.edits.journal, Reply::Committed);
                self.committed_rows(done, cx);
            }
            Answer::RolledBack(result) => match result {
                Ok(()) => {
                    let (rows, by) = (self.open_rows_changed(), self.end_asker());
                    // With nothing open it was only kept values given up.
                    if self.edits.txn.is_some() {
                        self.note_end("rolled_back", by, None, rows);
                    }
                    settle(&mut self.edits.journal, Reply::RolledBack);
                    self.gone(cx);
                    self.drop_unjournaled_rows(cx);
                }
                Err(failure) => self.failed(failure, cx),
            },
            Answer::Ran(_, Err(failure)) | Answer::Committed(Err(failure)) => self.failed(failure, cx),
            Answer::Undone(savepoint, Ok(())) => {
                self.put_back_from(savepoint, cx);
                let agents: Vec<(ActionId, String)> =
                    self.edits.journal.actions().iter().filter_map(|a| a.by.as_ref().map(|by| (a.id, by.session.clone()))).collect();
                let rows = self.edits.journal.undone(savepoint);
                if self.edits.undone_by.is_none() {
                    let left = self.edits.journal.actions();
                    self.edits.taken.extend(agents.into_iter().filter(|(id, _)| !left.iter().any(|a| a.id == *id)).map(|(_, session)| session));
                }
                self.drop_rows(&rows, cx);
                self.close_empty(cx);
            }
            Answer::Undone(_, Err(failure)) => {
                let not_sent = failure.kind == EditFailureKind::NotRun;
                self.failed(failure, cx);
                if not_sent {
                    self.edits.told = Some(Told::NotUndone);
                }
            }
            Answer::Closed => {}
        }
        self.drive(cx);
        self.settled(cx);
        self.tab_changed(cx);
        self.read_now(cx);
    }

    /// The step in flight failed: said, and, when the transaction went with
    /// it, the rows are as they were.
    fn failed(&mut self, failure: EditFailure, cx: &mut Context<Self>) {
        // Only the statement the server named: never a guessed row.
        let refused = failure.change.and_then(|i| self.edits.sent.get(i)).and_then(|sent| self.row_words(sent, cx));
        self.edits.refused = refused;
        let at = failure.change.and_then(|i| self.edits.sent.get(i)).map(|sent| match sent {
            Sent::Update { row, values } => ("update", Some(*row), values.first().map(|(c, _)| *c).filter(|_| values.len() == 1), values.first().and_then(|(_, v)| v.clone()).filter(|_| values.len() == 1)),
            Sent::Delete { row } => ("delete", Some(*row), None, None),
            Sent::Insert { .. } => ("insert", None, None, None),
        });
        self.note_refused(at, cx);
        let kind = failure.kind;
        let nothing_sent = kind == EditFailureKind::NotRun;
        let rows = self.open_rows_changed();
        let had_txn = self.edits.txn.is_some();
        // The agents' calls as they stood, to tell what became of them. A
        // failure under the user's own Roll back is that Roll back.
        let asked_back = self.edits.journal.rollback_asked();
        let calls = self.agent_calls_open();
        let server = failure.error.clone();
        let cut = jnana_db::commit_cut_by(failure.end.as_ref());
        settle(&mut self.edits.journal, Reply::Failed(failure));
        if !asked_back {
            self.agent_calls_failed(calls, kind, &server, cut);
        }
        if !self.edits.journal.actions().iter().any(|a| a.state == ActionState::Ran) {
            if had_txn {
                self.note_failed_end(kind, rows);
            }
            if nothing_sent {
                self.undo_open(cx);
            }
            self.gone(cx);
        }
        // A rollback the user had asked for: the new rows go with it.
        if self.edits.journal.is_empty() {
            self.drop_unjournaled_rows(cx);
        }
        if self.edits.journal.stop().is_some() {
            // What was waiting on these changes ending doesn't happen.
            self.edits.after = None;
        }
    }

    /// "Row 5003, total".
    fn row_words(&self, sent: &Sent, cx: &App) -> Option<String> {
        let grid = self.edits.grid.as_ref()?.read(cx).delegate();
        let key = |row: usize| {
            let key: Vec<String> = grid.key_columns().iter().map(|&k| grid.committed_value(row, k).map_or_else(|| "NULL".into(), |v| jnana_db::stand_in_words(&v).to_string())).collect();
            format!("Row {}", key.join(", "))
        };
        Some(match sent {
            Sent::Update { row, values } => {
                let columns: Vec<&str> = values.iter().filter_map(|(c, _)| grid.column_name(*c)).collect();
                format!("{}, {}", key(*row), columns.join(", "))
            }
            Sent::Delete { row } => format!("{}, delete", key(*row)),
            Sent::Insert { .. } => "The new row".to_string(),
        })
    }

    /// The transaction is gone, its changes with it.
    fn gone(&mut self, cx: &mut Context<Self>) {
        self.edits.txn = None;
        self.edits.db = None;
        // The user's Undo that emptied it must not go on holding an agent.
        self.edits.journal.transaction_closed();
        self.edits.snapshots.clear();
        self.edits.as_of = None;
        if let Some(grid) = &self.edits.grid {
            grid.update(cx, |t, cx| {
                t.delegate_mut().restore_rows();
                cx.notify();
            });
        }
    }

    /// What the changes that have run will have written once committed.
    fn done_by_commit(&self, cx: &App) -> Done {
        let mut done = Done::default();
        let Some(grid) = &self.edits.grid else { return done };
        let grid = grid.read(cx).delegate();
        for change in self.edits.journal.actions().iter().filter(|a| a.state == ActionState::Ran).flat_map(|a| &a.changes) {
            match change {
                Change::Cell { row, column, .. } => done.cells.extend(row_of(grid, *row).map(|row| (row, *column))),
                Change::Delete { row } => done.deleted.extend(row_of(grid, *row)),
                Change::Insert { new_id } => done.added.push(*new_id),
            }
        }
        done
    }

    /// The COMMIT landed: the rows as they are, are committed.
    fn committed_rows(&mut self, done: Done, cx: &mut Context<Self>) {
        self.edits.txn = None;
        self.edits.db = None;
        self.edits.snapshots.clear();
        self.edits.as_of = None;
        self.edits.refused = None;
        let deleted: BTreeSet<usize> = done.deleted.iter().copied().collect();
        let changed: BTreeSet<usize> = done.cells.iter().map(|(row, _)| *row).filter(|row| !deleted.contains(row)).collect();
        let said = (changed.len() + done.added.len(), deleted.len());
        self.edits.committed_said = (said != (0, 0)).then_some(said);
        // Each column whose cells were changed, once. A new row has all of
        // them, which would say nothing.
        if let Some(grid) = &self.edits.grid {
            let grid = grid.read(cx).delegate();
            let written: BTreeSet<usize> = done.cells.iter().filter(|(row, _)| !deleted.contains(row)).map(|(_, column)| *column).collect();
            let names: Vec<String> = written.into_iter().filter_map(|column| grid.column_name(column).map(str::to_string)).collect();
            self.use_columns(&names, cx);
        }
        if let Some(grid) = &self.edits.grid {
            grid.update(cx, |t, cx| {
                t.delegate_mut().commit_cells(&done.cells, &done.deleted, &done.added);
                cx.notify();
            });
        }
    }

    /// Nothing is left open: what waited for that goes on.
    pub(super) fn settled(&mut self, cx: &mut Context<Self>) {
        if !self.edits.journal.is_empty() || self.edits.busy {
            return;
        }
        self.edits.refused = None;
        self.edits.guard_open = false;
        // Nothing left to list: the grid is back.
        self.edits.diff = false;
        if let Some((window, after)) = self.edits.after.take() {
            let me = cx.entity().downgrade();
            cx.defer(move |cx| {
                _ = window.update(cx, |_, window, cx| {
                    _ = me.update(cx, |this, cx| after(this, window, cx));
                });
            });
        }
    }

    /// The marks over the grid's cells and rows, made again from the journal.
    pub(super) fn show_marks(&mut self, cx: &mut Context<Self>) {
        let keyed = self.says_keys();
        if let Some(grid) = &self.edits.grid {
            let journal = &self.edits.journal;
            grid.update(cx, |t, cx| {
                let delegate = t.delegate_mut();
                let mut marks = BTreeMap::new();
                let mut rows: BTreeMap<usize, RowMark> = BTreeMap::new();
                let mut agents: BTreeMap<usize, SharedString> = BTreeMap::new();
                // Whose value each cell holds: the last to have set it.
                let mut agent_cells: BTreeMap<(usize, usize), SharedString> = BTreeMap::new();
                for action in journal.actions() {
                    let author = action.by.as_ref().map(|by| SharedString::from(by.note.agent_name.as_deref().unwrap_or(&by.note.name).to_string()));
                    for change in &action.changes {
                        let cells: Vec<(usize, usize)> = match change {
                            Change::Cell { row, column, .. } => row_of(delegate, *row).map(|row| (row, *column)).into_iter().collect(),
                            Change::Insert { new_id } if author.is_some() => {
                                delegate.new_row_at(*new_id).map(|row| delegate.given_values(row).into_iter().map(|(c, _)| (row, c)).collect()).unwrap_or_default()
                            }
                            _ => Vec::new(),
                        };
                        for cell in cells {
                            match &author {
                                Some(name) => agent_cells.insert(cell, name.clone()),
                                None => agent_cells.remove(&cell),
                            };
                        }
                    }
                    if let Some(by) = &action.by {
                        let name = SharedString::from(by.note.agent_name.as_deref().unwrap_or(&by.note.name).to_string());
                        for change in &action.changes {
                            let row = match change {
                                Change::Cell { row, .. } | Change::Delete { row } => row_of(delegate, *row),
                                Change::Insert { new_id } => delegate.new_row_at(*new_id),
                            };
                            agents.extend(row.map(|row| (row, name.clone())));
                        }
                    }
                    let row_state = match action.state {
                        ActionState::Open | ActionState::Wrong => None,
                        ActionState::Waiting | ActionState::Running => Some(RowState::OnItsWay),
                        ActionState::Ran => Some(RowState::Ran),
                        ActionState::NotRun if action.unknown => Some(RowState::Unknown),
                        ActionState::NotRun => Some(RowState::NotRun),
                        ActionState::Failed => Some(RowState::Refused),
                    };
                    for change in &action.changes {
                        match change {
                            Change::Cell { row, column, value, .. } => {
                                let Some(row) = row_of(delegate, *row) else { continue };
                                let (typed, look) = match action.state {
                                    ActionState::Open | ActionState::Waiting | ActionState::Running => (Some(value.clone()), EditLook::OnItsWay),
                                    ActionState::Ran => (None, EditLook::Ran),
                                    ActionState::NotRun => (Some(value.clone()), EditLook::NotRun),
                                    ActionState::Failed | ActionState::Wrong => (Some(value.clone()), EditLook::Refused),
                                };
                                marks.insert((row, *column), CellMark { typed, look, unknown: action.unknown });
                            }
                            Change::Delete { row } => {
                                if let Some(row) = row_of(delegate, *row) {
                                    let mark = rows.entry(row).or_default();
                                    mark.delete = row_state;
                                    // What an Undo of this one would also take.
                                    mark.delete_with = action.changes.len() - 1;
                                }
                            }
                            Change::Insert { new_id } => {
                                if let Some(row) = delegate.new_row_at(*new_id) {
                                    rows.entry(row).or_default().insert = row_state;
                                }
                            }
                        }
                    }
                }
                // Where the server says no key as it inserts, nothing more can
                // be typed into a row on its way.
                let frozen: BTreeSet<usize> = delegate
                    .new_row_ids()
                    .into_iter()
                    .filter(|&id| !keyed && journal.new_row(id) == NewRow::Running)
                    .filter_map(|id| delegate.new_row_at(id))
                    .collect();
                // A row out of view with no change left on it comes back.
                let held: BTreeSet<usize> = journal.rows().into_iter().filter_map(|row| row_of(delegate, row)).collect();
                delegate.show_unheld(&held);
                delegate.set_marks(marks);
                delegate.set_agent_rows(agents, agent_cells);
                delegate.set_row_marks(rows, frozen);
                cx.notify();
            });
        }
        // The next edit: what failed has been seen, and the count of the last
        // Commit is past.
        if let Some(newest) = self.edits.journal.actions().iter().map(|a| a.id).max() {
            self.edits.committed_said = None;
            self.edits.agent.next_edit(newest);
        }
        if self.edits.journal.is_empty() && !self.edits.busy {
            self.edits.grid = None;
        }
        cx.notify();
    }

    /// The tab draws the rail's mark, the Commit bar and the result's mark
    /// from what is here.
    pub(super) fn tab_changed(&self, cx: &mut Context<Self>) {
        let tab = self.tab.clone();
        cx.defer(move |cx| _ = tab.update(cx, |_, cx| cx.notify()));
    }

    /// Commit what has been changed, once it has run.
    pub fn commit_edits(&mut self, cx: &mut Context<Self>) {
        self.close_cell(cx);
        self.edits.guard_open = false;
        self.edits.agent.ender = None;
        // No COMMIT is left waiting to go by itself after Reconnect: the
        // press is dropped, and what was changed stays.
        if self.held(cx).is_some() {
            self.edits.after = None;
            cx.notify();
            return;
        }
        // The new rows still being typed go in first. One that lacks a value
        // stops the Commit: it would be left out unseen.
        let open = self.edits.journal.open_rows();
        if let Some(&id) = open.iter().find(|&&id| self.held_back(id, cx).is_some()) {
            self.edits.told = Some(Told::Missing(id));
            self.edits.after = None;
            cx.notify();
            return;
        }
        // Nor is a value its column can't take left out unseen.
        if self.edits.journal.wrong().is_some() {
            self.edits.told = Some(Told::Wrong);
            self.edits.after = None;
            cx.notify();
            return;
        }
        for id in open {
            self.edits.journal.release(id);
        }
        if self.edits.journal.ask_commit() {
            self.drive(cx);
        }
    }

    /// Cancels the edit statement on its way, asking nothing else: the server
    /// rolls the transaction back and every value is kept. False when none is
    /// (a COMMIT is never cancelled). For the Stop of an agent's action: the
    /// person's own, unless the caller says it is the agent's.
    pub(super) fn stop_running_edit(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.edits.busy || self.edits.journal.is_committing() {
            return false;
        }
        self.edits.agents_press = None;
        self.edits.stopped_by_agent = true;
        self.edits.stop_asked = true;
        self.stop_statement(cx);
        true
    }

    /// Whether a COMMIT is on its way: at the server, or going as soon as the
    /// statement before it answers.
    pub(crate) fn is_committing_edits(&self) -> bool {
        self.edits.journal.is_committing()
    }

    /// Whether a COMMIT or ROLLBACK of the grid's is at the server.
    pub(crate) fn is_ending_edits(&self) -> bool {
        self.edits.ending.is_some()
    }

    /// A COMMIT or ROLLBACK went to `db`: timed, for what Esc may do
    /// ([`EscStops`]).
    fn end_sent(&mut self, db: Arc<dyn EditDb>, cx: &mut Context<Self>) {
        let breaks = db.cancels_by_break();
        let informs = db.stop_only_informs();
        self.edits.ending = Some(db);
        self.edits.esc = EscStops::default();
        self.edits.stop_failed = None;
        self.edits.step += 1;
        self.esc_after(jnana_db::limits::STOP_END.get(), move |esc| esc.waited(breaks, informs), cx);
    }

    /// Moves the end under way on, `wait` from now.
    fn esc_after(&mut self, wait: std::time::Duration, on: impl FnOnce(&mut EscStops) + 'static, cx: &mut Context<Self>) {
        let step = self.edits.step;
        let wait = cx.background_executor().timer(wait);
        cx.spawn(async move |this, cx| {
            wait.await;
            _ = this.update(cx, |this, cx| {
                if this.edits.step == step && this.edits.ending.is_some() {
                    on(&mut this.edits.esc);
                    cx.notify();
                    this.tab_changed(cx);
                }
            });
        })
        .detach();
    }

    /// Esc while the grid's COMMIT or ROLLBACK is at the server: the key is
    /// taken, and is the user's Stop when [`EscStops`] says so. False when
    /// none is under way.
    pub(crate) fn stop_edit_end(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(db) = self.edits.ending.clone() else { return false };
        let breaking = self.edits.esc == EscStops::Break;
        if !self.edits.esc.press() {
            return true;
        }
        let step = self.edits.step;
        let press = jnana_db::StopPress::now();
        cx.spawn(async move |this, cx| {
            let sent = call(&db, Box::pin(press.carried(db.stop_end())), cx).await;
            _ = this.update(cx, |this, cx| {
                if this.edits.step != step || this.edits.ending.is_none() {
                    return;
                }
                match sent {
                    // Timed from when the break went.
                    Ok(()) if breaking => this.esc_after(jnana_db::limits::BREAK_ANSWER.get(), EscStops::break_unanswered, cx),
                    Ok(()) => {}
                    Err(failure) => {
                        // A break that didn't go: the next Esc is heard again.
                        this.edits.esc.break_failed();
                        this.edits.stop_failed = Some(crate::esc_stops::told(this.edits.stop_failed.as_deref(), failure.error));
                        cx.notify();
                        this.tab_changed(cx);
                    }
                }
            });
        })
        .detach();
        cx.notify();
        self.tab_changed(cx);
        true
    }

    /// Whether there is a slow statement to stop: what the band's button and
    /// Esc both ask.
    pub(crate) fn can_stop_slow(&self) -> bool {
        self.edits.busy && (self.edits.slow.is_some() || self.edits.past_limit.is_some())
    }

    /// The slow statement's Stop: it is cancelled, the server rolls back and
    /// every value is kept, a Commit pressed meanwhile with them.
    pub(crate) fn stop_slow(&mut self, cx: &mut Context<Self>) {
        if self.can_stop_slow() {
            self.edits.stopped_by_agent = false;
            self.edits.agents_press = None;
            self.edits.stop_asked = true;
            self.stop_statement(cx);
        }
    }

    /// Roll everything back. A statement still running is stopped.
    pub fn roll_back_edits(&mut self, cx: &mut Context<Self>) {
        self.roll_back_as(None, cx);
    }

    /// [`Self::roll_back_edits`], asked for by `agent` (its own stop), so the
    /// session records whose rollback it is.
    pub(super) fn roll_back_as(&mut self, agent: Option<jnana_db::AgentNote>, cx: &mut Context<Self>) {
        // What is being typed goes with the rest, on the user's word.
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, _| t.delegate_mut().cancel_edit());
        }
        self.take_typed(cx);
        self.edits.agent.ender = agent;
        self.edits.journal.ask_rollback();
        if self.edits.busy && !self.edits.journal.is_committing() {
            self.edits.stopped_by_agent = false;
            self.edits.agents_press = None;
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
        // After a lost session the button reads "Reconnect and run again":
        // where Reconnect is awaited, pressing it is the user's choosing it.
        // A plain "Run again" stays held.
        if self.edits.journal.stop().is_some_and(|s| s.cause == StopCause::ConnectionLost)
            && let Some(tab) = self.tab.upgrade()
            && { let tab = tab.read(cx); tab.waits_for_users_reconnect(cx) && !tab.is_reconnecting() }
        {
            window.defer(cx, move |window, cx| tab.update(cx, |tab, cx| tab.reconnect_then_run_edits(window, cx)));
            return;
        }
        if self.held(cx).is_some() {
            return;
        }
        if let Some(stop) = self.edits.journal.stop().filter(|s| s.cause == StopCause::CommitUnknown) {
            let cut = jnana_db::commit_cut_by(stop.end.as_ref());
            let me = cx.entity().downgrade();
            edit_leave::open_run_again(
                cut,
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
        // Asked again: the session may have gone while the question was up.
        if self.held(cx).is_some() {
            return;
        }
        // A connection that is down is brought back first: nothing is sent
        // into it, and the changes stay kept.
        if self.edits.stand_in.is_none()
            && self.edits.journal.stop().is_some_and(|s| s.cause == StopCause::ConnectionLost)
            && let Some(id) = self.connection
            && ConnectionRegistry::global(cx).read(cx).connection(id).is_none()
        {
            ConnectionRegistry::global(cx).update(cx, |c, cx| c.connect(id, jnana_connections::Asked::ByItself, cx));
            self.edits.reconnecting = true;
            cx.notify();
            return;
        }
        self.edits.reconnecting = false;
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
        self.edits.told = None;
        self.drop_unjournaled_rows(cx);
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
        // Why its session ended, where that is how it ended.
        let session = match event {
            TxEvent::RolledBack { connection, .. } | TxEvent::OutcomeUnknown { connection, .. } => Some(*connection),
            _ => None,
        };
        let end = session.and_then(|k| ConnectionRegistry::global(cx).read(cx).user_session(k)).and_then(|s| s.edit_end(open.id));
        let stop = |cause| Stop { cause, words: String::new(), end: end.clone() };
        match event {
            TxEvent::Committed { connection, txn, .. } if ours(connection, txn) => {
                let done = self.done_by_commit(cx);
                if !self.edits.busy {
                    let rows = self.open_rows_changed();
                    self.note_end("committed", super::agent::EndedBy::User, None, rows);
                }
                self.edits.journal.ended_by_user();
                self.committed_rows(done, cx);
            }
            TxEvent::RolledBack { connection, txn, cause, .. } if ours(connection, txn) => {
                // A step on its way says it itself, when it answers.
                if !self.edits.busy {
                    let rows = self.open_rows_changed();
                    match cause {
                        jnana_db::RollbackCause::User => self.note_end("rolled_back", super::agent::EndedBy::User, None, rows),
                        jnana_db::RollbackCause::Timeout => self.note_end("rolled_back", super::agent::EndedBy::Jnana, Some("idle"), rows),
                        jnana_db::RollbackCause::SessionLost => self.note_failed_end(EditFailureKind::ConnectionLost, rows),
                        _ => self.note_failed_end(EditFailureKind::Ended, rows),
                    }
                }
                match cause {
                    jnana_db::RollbackCause::User => self.edits.journal.ended_by_user(),
                    jnana_db::RollbackCause::Timeout => self.edits.journal.ended_elsewhere(stop(StopCause::Idle)),
                    jnana_db::RollbackCause::SessionLost => self.edits.journal.ended_elsewhere(stop(StopCause::ConnectionLost)),
                    _ => self.edits.journal.ended_elsewhere(stop(StopCause::Ended)),
                }
                if !self.edits.busy {
                    self.gone(cx);
                    if matches!(cause, jnana_db::RollbackCause::User) {
                        self.drop_unjournaled_rows(cx);
                    }
                }
            }
            TxEvent::OutcomeUnknown { connection, txn, .. } if ours(connection, txn) => {
                if !self.edits.busy {
                    let rows = self.open_rows_changed();
                    self.note_failed_end(EditFailureKind::CommitUnknown, rows);
                }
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
