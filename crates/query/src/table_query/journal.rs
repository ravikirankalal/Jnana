//! The journal of a table tab's edits (docs/PHASE32.md): every change in the
//! order it was made, what has run, and the one step to send next, so that
//! statements go one at a time, Commit waits for them, and a failure keeps
//! every typed value as not run.
//!
//! Not here: sending a step and building its statements (`edit_mode`,
//! `jnana_db`), the values the grid shows (`crate::edit`), and drawing the
//! strip and bands (`render`).

use std::collections::BTreeSet;

/// An action's number: the savepoint set before it.
pub(crate) type ActionId = u32;

/// A row of the grid: a fetched one (its data row) or a new one (its own
/// number, which survives a rollback and a new key).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Target {
    Fetched(usize),
    New(usize),
}

/// One change, as the user (or an agent) made it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Change {
    /// A cell left with another value; `None` is NULL.
    Cell { row: Target, column: usize, value: Option<String> },
    Delete { row: Target },
    /// A new row left: its values are read from the grid when it is sent.
    Insert { new_id: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActionState {
    Waiting,
    Running,
    /// In the open transaction: not committed.
    Ran,
    /// Typed and kept, in no transaction.
    NotRun,
    /// The one the server refused. Not run either.
    Failed,
}

/// What one gesture did: a cell, a delete of forty rows, a paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Action {
    pub id: ActionId,
    pub changes: Vec<Change>,
    pub state: ActionState,
}

/// Why the transaction ended without the user asking. Every one but
/// `CommitUnknown` means it was rolled back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopCause {
    Refused,
    Deadlock,
    LockTimeout,
    ConnectionLost,
    /// The idle limit, or anything else that ended it from outside.
    Ended,
    Stopped,
    CommitRefused,
    CommitUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stop {
    pub cause: StopCause,
    /// The server's words; empty when it said nothing.
    pub words: String,
}

/// The one thing to send now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    /// Begin the transaction first when none is open.
    Run { action: ActionId, changes: Vec<Change> },
    Commit,
    RollBack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InFlight {
    Run(ActionId),
    Commit,
    RollBack,
}

/// Rows by the kind of change made to them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub edits: usize,
    pub inserts: usize,
    pub deletes: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Journal {
    actions: Vec<Action>,
    last_id: ActionId,
    in_flight: Option<InFlight>,
    commit_asked: bool,
    rollback_asked: bool,
    stop: Option<Stop>,
    counts: Counts,
}

impl Journal {
    /// Records one gesture. After a stop it is kept as not run.
    pub fn push(&mut self, changes: Vec<Change>) -> ActionId {
        self.last_id += 1;
        let state = if self.stop.is_some() { ActionState::NotRun } else { ActionState::Waiting };
        self.actions.push(Action { id: self.last_id, changes, state });
        self.recount();
        self.last_id
    }

    /// What to send now, if anything. The caller sends it and reports with
    /// [`Self::ran`], [`Self::committed`], [`Self::rolled_back`] or
    /// [`Self::failed`] before it gets another.
    pub fn take_step(&mut self) -> Option<Step> {
        if self.in_flight.is_some() {
            return None;
        }
        if self.rollback_asked {
            self.in_flight = Some(InFlight::RollBack);
            return Some(Step::RollBack);
        }
        if self.stop.is_some() {
            return None;
        }
        if let Some(action) = self.actions.iter_mut().find(|a| a.state == ActionState::Waiting) {
            action.state = ActionState::Running;
            self.in_flight = Some(InFlight::Run(action.id));
            return Some(Step::Run { action: action.id, changes: action.changes.clone() });
        }
        if self.commit_asked {
            if self.actions.iter().any(|a| a.state == ActionState::Ran) {
                self.in_flight = Some(InFlight::Commit);
                return Some(Step::Commit);
            }
            self.commit_asked = false;
        }
        None
    }

    /// The running action ran.
    pub fn ran(&mut self, id: ActionId) {
        if self.in_flight != Some(InFlight::Run(id)) {
            return;
        }
        self.in_flight = None;
        if let Some(action) = self.actions.iter_mut().find(|a| a.id == id) {
            action.state = ActionState::Ran;
        }
    }

    /// The COMMIT landed: what had run is written. Changes made since it was
    /// sent stay, for a transaction of their own.
    pub fn committed(&mut self) {
        if self.in_flight != Some(InFlight::Commit) {
            return;
        }
        self.in_flight = None;
        self.commit_asked = false;
        self.actions.retain(|a| a.state != ActionState::Ran);
        self.recount();
    }

    /// The user's Roll back landed: every change is gone.
    pub fn rolled_back(&mut self) {
        self.forget();
    }

    /// The step in flight failed, so the transaction is gone (or, after a
    /// lost COMMIT, may be written). Everything is kept as not run.
    pub fn failed(&mut self, stop: Stop) {
        let Some(sent) = self.in_flight.take() else { return };
        // The user had asked to roll back: it is rolled back, as asked.
        if self.rollback_asked {
            self.forget();
            return;
        }
        self.keep(stop, match sent {
            InFlight::Run(id) => Some(id),
            InFlight::Commit | InFlight::RollBack => None,
        });
    }

    /// The transaction ended from outside (the idle limit, a reconnect).
    /// With a step in flight its own answer says so instead.
    pub fn ended_elsewhere(&mut self, stop: Stop) {
        if self.in_flight.is_none() && self.actions.iter().any(|a| a.state == ActionState::Ran) {
            self.keep(stop, None);
        }
    }

    fn keep(&mut self, stop: Stop, refused: Option<ActionId>) {
        for action in &mut self.actions {
            action.state = if Some(action.id) == refused && stop.cause == StopCause::Refused { ActionState::Failed } else { ActionState::NotRun };
        }
        self.commit_asked = false;
        self.stop = Some(stop);
    }

    /// Run the kept changes again, in the order made, in a new transaction.
    pub fn run_again(&mut self) {
        if self.stop.take().is_none() {
            return;
        }
        for action in &mut self.actions {
            action.state = ActionState::Waiting;
        }
    }

    /// Drops one change that has not run. False when it has, or is running.
    pub fn drop_unrun(&mut self, id: ActionId) -> bool {
        let before = self.actions.len();
        self.actions.retain(|a| a.id != id || !matches!(a.state, ActionState::Waiting | ActionState::NotRun | ActionState::Failed));
        let dropped = self.actions.len() != before;
        if dropped {
            self.recount();
            if self.actions.is_empty() {
                self.stop = None;
            }
        }
        dropped
    }

    /// Forgets every change (rolled back, or the kept values given up).
    pub fn forget(&mut self) {
        let last_id = self.last_id;
        *self = Self { last_id, ..Self::default() };
    }

    /// Commit once everything on its way has run. False after a stop: there
    /// is nothing to commit.
    pub fn ask_commit(&mut self) -> bool {
        if self.stop.is_some() || self.rollback_asked || self.actions.is_empty() {
            return false;
        }
        self.commit_asked = true;
        true
    }

    /// Roll back once the statement in flight has answered. Nothing waiting
    /// is sent after this.
    pub fn ask_rollback(&mut self) {
        if !self.actions.is_empty() && self.in_flight != Some(InFlight::Commit) {
            self.commit_asked = false;
            self.rollback_asked = true;
        }
    }

    /// Nothing to lose and nothing open: a query may replace the rows.
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }

    pub fn actions(&self) -> &[Action] {
        &self.actions
    }

    pub fn stop(&self) -> Option<&Stop> {
        self.stop.as_ref()
    }

    pub fn is_committing(&self) -> bool {
        self.commit_asked
    }

    /// Changes not yet answered: waiting or running.
    pub fn on_their_way(&self) -> usize {
        self.actions.iter().filter(|a| matches!(a.state, ActionState::Waiting | ActionState::Running)).count()
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// Counted when the journal changes, never while drawing.
    fn recount(&mut self) {
        let (mut edited, mut inserted, mut deleted) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for change in self.actions.iter().flat_map(|a| &a.changes) {
            match change {
                Change::Cell { row, .. } => {
                    edited.insert(*row);
                }
                Change::Insert { new_id } => {
                    inserted.insert(Target::New(*new_id));
                }
                Change::Delete { row } => {
                    deleted.insert(*row);
                }
            }
        }
        inserted.retain(|r| !deleted.contains(r));
        edited.retain(|r| !deleted.contains(r) && !inserted.contains(r));
        self.counts = Counts { edits: edited.len(), inserts: inserted.len(), deletes: deleted.len() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(row: usize, value: &str) -> Vec<Change> {
        vec![Change::Cell { row: Target::Fetched(row), column: 2, value: Some(value.into()) }]
    }

    fn stop(cause: StopCause) -> Stop {
        Stop { cause, words: "ERROR: no".into() }
    }

    fn run(journal: &mut Journal) -> ActionId {
        match journal.take_step() {
            Some(Step::Run { action, .. }) => action,
            other => panic!("expected a statement, got {other:?}"),
        }
    }

    fn states(journal: &Journal) -> Vec<ActionState> {
        journal.actions().iter().map(|a| a.state).collect()
    }

    #[test]
    fn statements_go_one_at_a_time_and_commit_waits_for_them() {
        let mut j = Journal::default();
        let (a, b) = (j.push(cell(1, "x")), j.push(cell(2, "y")));
        assert_eq!(run(&mut j), a);
        assert_eq!(j.take_step(), None, "one in flight");
        assert!(j.ask_commit());
        j.ran(a);
        assert_eq!(run(&mut j), b, "what is on its way goes first");
        j.ran(b);
        assert_eq!(j.take_step(), Some(Step::Commit));
        // Typed while the COMMIT was out: not part of it.
        let c = j.push(cell(3, "z"));
        j.committed();
        assert_eq!(run(&mut j), c);
    }

    #[test]
    fn a_refusal_keeps_every_value_marks_one_and_stops_until_run_again() {
        let mut j = Journal::default();
        let a = j.push(cell(1, "x"));
        j.push(cell(2, "y"));
        j.push(cell(3, "z"));
        let first = run(&mut j);
        j.ran(first);
        run(&mut j);
        j.ask_commit();
        j.failed(stop(StopCause::Refused));
        assert_eq!(states(&j), [ActionState::NotRun, ActionState::Failed, ActionState::NotRun]);
        assert_eq!(j.counts(), Counts { edits: 3, inserts: 0, deletes: 0 }, "nothing typed is gone");
        assert!(!j.is_committing() && !j.ask_commit(), "nothing is committed after a failure");
        j.push(cell(4, "w"));
        assert_eq!(j.take_step(), None);
        j.run_again();
        assert_eq!(run(&mut j), a, "from the first, in order");
    }

    #[test]
    fn a_lost_connection_marks_no_cell_and_a_lost_commit_says_so() {
        let mut j = Journal::default();
        j.push(cell(1, "x"));
        run(&mut j);
        j.failed(stop(StopCause::ConnectionLost));
        assert_eq!(states(&j), [ActionState::NotRun]);
        j.run_again();
        let id = run(&mut j);
        j.ran(id);
        j.ask_commit();
        assert_eq!(j.take_step(), Some(Step::Commit));
        j.failed(stop(StopCause::CommitUnknown));
        assert_eq!(j.stop().map(|s| s.cause), Some(StopCause::CommitUnknown));
        assert_eq!(states(&j), [ActionState::NotRun], "kept, never shown as committed");
    }

    #[test]
    fn roll_back_waits_for_the_statement_in_flight_then_forgets() {
        let mut j = Journal::default();
        j.push(cell(1, "x"));
        j.push(cell(2, "y"));
        let id = run(&mut j);
        j.ask_rollback();
        assert_eq!(j.take_step(), None);
        j.ran(id);
        assert_eq!(j.take_step(), Some(Step::RollBack), "nothing more is sent first");
        j.rolled_back();
        assert!(j.is_empty());
        assert_eq!(j.take_step(), None);
    }

    #[test]
    fn a_rollback_from_outside_keeps_what_had_run() {
        let mut j = Journal::default();
        j.push(cell(1, "x"));
        let id = run(&mut j);
        j.ended_elsewhere(stop(StopCause::Ended));
        assert!(j.stop().is_none(), "the statement's own answer tells");
        j.ran(id);
        j.ended_elsewhere(stop(StopCause::Ended));
        assert_eq!(states(&j), [ActionState::NotRun]);
    }

    #[test]
    fn an_unrun_change_can_be_dropped_and_a_run_one_cannot() {
        let mut j = Journal::default();
        let a = j.push(cell(1, "x"));
        let b = j.push(cell(2, "y"));
        let id = run(&mut j);
        j.ran(id);
        assert!(!j.drop_unrun(a));
        assert!(j.drop_unrun(b));
        assert_eq!(j.counts().edits, 1);
    }

    #[test]
    fn rows_are_counted_once_by_what_happens_to_them() {
        let mut j = Journal::default();
        j.push(cell(1, "x"));
        j.push(cell(1, "y"));
        j.push(vec![Change::Insert { new_id: 1 }]);
        j.push(vec![Change::Cell { row: Target::New(1), column: 1, value: None }]);
        j.push(cell(5, "z"));
        j.push(vec![Change::Delete { row: Target::Fetched(5) }, Change::Delete { row: Target::Fetched(6) }]);
        assert_eq!(j.counts(), Counts { edits: 1, inserts: 1, deletes: 2 });
    }
}
