//! The journal of a table tab's edits (docs/PHASE32.md): every change in the
//! order it was made, what has run, and the one step to send next, so that
//! statements go one at a time, Commit takes exactly what was there when it
//! was pressed, and a failure keeps every typed value as not run.
//!
//! Not here: sending a step and building its statements (`edit_driver`,
//! `jnana_db`), the values the grid shows (`crate::grid`), and drawing the
//! strip and band (`edit_view`).

use std::collections::{BTreeMap, BTreeSet};

/// An action's number: the savepoint set before it.
pub(crate) type ActionId = u32;

/// A row's primary key, as the server has it.
pub(crate) type Key = Vec<Option<String>>;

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
    /// A cell left with a value; `None` is NULL. `was`: what the database has
    /// committed there (for a new row, what its insert wrote).
    Cell { row: Target, column: usize, value: Option<String>, was: Option<String> },
    Delete { row: Target },
    /// A new row left: its values are read from the grid when it is sent.
    Insert { new_id: usize },
}

impl Change {
    fn row(&self) -> Target {
        match self {
            Change::Cell { row, .. } | Change::Delete { row } => *row,
            Change::Insert { new_id } => Target::New(*new_id),
        }
    }

    fn is_cell(&self, at: Target, col: usize) -> bool {
        matches!(self, Change::Cell { row, column, .. } if *row == at && *column == col)
    }

    /// Whether `later` rests on this change: the same cell, its row deleted,
    /// or anything done to the row this one inserted.
    fn under(&self, later: &Change) -> bool {
        match self {
            Change::Cell { row, column, .. } => later.is_cell(*row, *column) || matches!(later, Change::Delete { row: r } if r == row),
            Change::Delete { row } => later.row() == *row,
            Change::Insert { new_id } => later.row() == Target::New(*new_id),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActionState {
    /// A new row still being typed: not sent until the row is left.
    Open,
    /// A typed value its column can't take: kept and shown, never sent.
    Wrong,
    Waiting,
    Running,
    /// In the open transaction: not committed.
    Ran,
    /// Typed and kept, in no transaction.
    NotRun,
    /// The one the server refused. Not run either.
    Failed,
}

impl ActionState {
    /// Never sent, or sent and rolled back: free to change or drop.
    fn unsent(self) -> bool {
        matches!(self, ActionState::Open | ActionState::Wrong | ActionState::Waiting | ActionState::NotRun | ActionState::Failed)
    }
}

/// What one gesture did: a cell, a delete of forty rows, a paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Action {
    pub id: ActionId,
    pub changes: Vec<Change>,
    pub state: ActionState,
    /// The agent that made it; `None`: the user.
    pub by: Option<Author>,
    /// It ran, an earlier change was undone, and it runs again.
    pub replay: bool,
    /// It was in a COMMIT whose answer never came: it may be written.
    pub unknown: bool,
}

impl Action {
    /// Whether it changes a new row, whose key may be another one each time
    /// it is inserted.
    pub fn on_new_row(&self) -> bool {
        self.changes.iter().any(|c| matches!(c.row(), Target::New(_)))
    }
}

/// The agent behind an action: what Activity is told, and the session that
/// owns it (two sessions can carry one name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Author {
    pub note: jnana_db::AgentNote,
    pub session: String,
}

/// Where a new row's insert stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NewRow {
    /// Not in the database: its values are still only the grid's.
    Unsent,
    Running,
    /// Inserted (committed or not), under this key; `None` when the server
    /// didn't say it, so the row can't be changed again.
    Inserted(Option<Key>),
}

/// Why the transaction ended without the user asking. Every one but
/// `CommitUnknown` means it was rolled back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopCause {
    Refused,
    Deadlock,
    LockTimeout,
    ConnectionLost,
    /// The idle limit ran out.
    Idle,
    /// Ended some other way before the statement ran.
    Ended,
    /// The statement was never sent: what is open stays.
    NotSent,
    Stopped,
    CommitRefused,
    CommitUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stop {
    pub cause: StopCause,
    /// The server's words; empty when it said nothing.
    pub words: String,
    /// Why the session ended, when that is what stopped it.
    pub end: Option<jnana_db::SessionEnd>,
}

/// The one thing to send now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    /// Begin the transaction first when none is open.
    Run { action: ActionId, changes: Vec<Change> },
    Commit,
    RollBack,
    /// Take the transaction back to the savepoint before this action.
    Undo { savepoint: ActionId },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InFlight {
    Run(ActionId),
    Commit,
    RollBack,
    Undo(ActionId),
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
    /// The last action Commit takes, as it stood when pressed.
    commit_upto: Option<ActionId>,
    rollback_asked: bool,
    stop: Option<Stop>,
    /// The keys the server gave inserted rows, by their number.
    keys: BTreeMap<usize, Option<Key>>,
    counts: Counts,
    kept: usize,
    /// Agents' actions that failed and are gone, with why.
    dropped: BTreeMap<ActionId, Stop>,
    /// The session of the agent that asked for the COMMIT or ROLLBACK, and
    /// why that failed when the failure was only its own.
    ending: Option<String>,
    end_failed: Option<Stop>,
    /// Run actions to take back, and the ones the step in flight takes.
    undo: BTreeSet<ActionId>,
    undoing: BTreeSet<ActionId>,
    /// The user has undone something in this transaction, so it is no longer
    /// only an agent's.
    users_hand: bool,
}

impl Journal {
    /// Records one gesture, and returns its action; `None` when there is
    /// nothing to send. A new value replaces the unrun ones for its cell, a
    /// cell set back before it ran is dropped, a row deleted before it was
    /// inserted just goes. `keyed`: the server says a new row's key. After a
    /// stop the action is kept as not run.
    pub fn push(&mut self, changes: Vec<Change>, keyed: bool) -> Option<ActionId> {
        self.push_by(changes, keyed, None)
    }

    /// [`Self::push`] for the gesture of the agent `by` (`None`: the user's).
    pub fn push_by(&mut self, changes: Vec<Change>, keyed: bool, by: Option<Author>) -> Option<ActionId> {
        let mut accepted = Vec::with_capacity(changes.len());
        for change in changes {
            if self.accept(&change, keyed) {
                accepted.push(change);
            }
        }
        self.drop_empty();
        self.settle_stop();
        let id = (!accepted.is_empty()).then(|| {
            self.last_id += 1;
            let state = if self.stop.is_some() { ActionState::NotRun } else { ActionState::Waiting };
            self.actions.push(Action { id: self.last_id, changes: accepted, state, by, replay: false, unknown: false });
            self.last_id
        });
        self.recount();
        id
    }

    /// Makes room for `change` among the unrun ones; false when there is
    /// nothing to send for it.
    fn accept(&mut self, change: &Change, keyed: bool) -> bool {
        let row = change.row();
        if let Target::New(id) = row
            && !matches!(change, Change::Insert { .. })
        {
            match self.new_row(id) {
                NewRow::Unsent => {
                    // The insert reads the grid's values when it is sent; a
                    // deleted row is never inserted.
                    if matches!(change, Change::Delete { .. }) {
                        self.strip(|c| c.row() == row, ActionState::unsent);
                    } else {
                        // What was kept for this cell would overlay the new
                        // value, and run after it.
                        if let Change::Cell { column, .. } = change {
                            let column = *column;
                            self.strip(|c| c.is_cell(row, column), ActionState::unsent);
                        }
                        self.unmark(|c| c.row() == row);
                    }
                    return false;
                }
                NewRow::Running if !keyed => return false,
                NewRow::Inserted(None) => return false,
                NewRow::Running | NewRow::Inserted(Some(_)) => {}
            }
        }
        match change {
            Change::Cell { row, column, value, was } => {
                let (row, column) = (*row, *column);
                self.strip(|c| c.is_cell(row, column), |s| matches!(s, ActionState::NotRun | ActionState::Failed | ActionState::Wrong));
                // What the transaction will hold here without this change.
                let sent = self.last_value(row, column, |s| matches!(s, ActionState::Running | ActionState::Ran)).unwrap_or(was);
                if value == sent {
                    self.strip(|c| c.is_cell(row, column), |s| s == ActionState::Waiting);
                    return false;
                }
                // Already on its way or waiting with this value: once is enough.
                self.last_value(row, column, |_| true) != Some(value)
            }
            Change::Delete { row } => {
                let row = *row;
                self.strip(|c| c.row() == row && matches!(c, Change::Cell { .. }), |s| matches!(s, ActionState::NotRun | ActionState::Failed | ActionState::Wrong));
                !self.actions.iter().flat_map(|a| &a.changes).any(|c| *c == Change::Delete { row })
            }
            Change::Insert { new_id } => matches!(self.new_row(*new_id), NewRow::Unsent) && !self.actions.iter().flat_map(|a| &a.changes).any(|c| c == change),
        }
    }

    /// A cell's value its column can't take: kept in the cell's place (the
    /// value before it, sent or not, stays as it was) and never sent.
    pub fn push_wrong(&mut self, row: Target, column: usize, value: Option<String>, was: Option<String>) {
        self.strip(|c| c.is_cell(row, column), |s| matches!(s, ActionState::NotRun | ActionState::Failed | ActionState::Wrong));
        self.drop_empty();
        self.settle_stop();
        self.last_id += 1;
        let changes = vec![Change::Cell { row, column, value, was }];
        self.actions.push(Action { id: self.last_id, changes, state: ActionState::Wrong, by: None, replay: false, unknown: false });
        self.recount();
    }

    /// The first value its column can't take: the row, the column and the
    /// value.
    pub fn wrong(&self) -> Option<(Target, usize, Option<String>)> {
        self.actions.iter().filter(|a| a.state == ActionState::Wrong).flat_map(|a| &a.changes).find_map(|c| match c {
            Change::Cell { row, column, value, .. } => Some((*row, *column, value.clone())),
            _ => None,
        })
    }

    /// Gives up the values their columns can't take.
    pub fn drop_wrong(&mut self) {
        self.actions.retain(|a| a.state != ActionState::Wrong);
        self.recount();
    }

    /// A new row the user began to type: counted and asked about, not sent
    /// until [`Self::release`]. False when its insert is here already.
    pub fn push_open(&mut self, new_id: usize) -> bool {
        if self.has_insert(new_id) || !matches!(self.new_row(new_id), NewRow::Unsent) {
            return false;
        }
        self.last_id += 1;
        self.actions.push(Action { id: self.last_id, changes: vec![Change::Insert { new_id }], state: ActionState::Open, by: None, replay: false, unknown: false });
        self.recount();
        true
    }

    /// The row was left: its insert takes its place at the end, so actions
    /// stay in the order they run. After a stop it is kept as not run.
    pub fn release(&mut self, new_id: usize) -> bool {
        let insert = Change::Insert { new_id };
        let Some(at) = self.actions.iter().position(|a| a.state == ActionState::Open && a.changes.contains(&insert)) else { return false };
        let mut action = self.actions.remove(at);
        self.last_id += 1;
        action.id = self.last_id;
        action.state = if self.stop.is_some() { ActionState::NotRun } else { ActionState::Waiting };
        self.actions.push(action);
        self.recount();
        true
    }

    /// The new rows still being typed.
    pub fn open_rows(&self) -> Vec<usize> {
        self.actions
            .iter()
            .filter(|a| a.state == ActionState::Open)
            .flat_map(|a| &a.changes)
            .filter_map(|c| match c {
                Change::Insert { new_id } => Some(*new_id),
                _ => None,
            })
            .collect()
    }

    /// Whether new row `new_id`'s insert is here.
    pub fn has_insert(&self, new_id: usize) -> bool {
        self.actions.iter().any(|a| a.changes.contains(&Change::Insert { new_id }))
    }

    /// The latest value set for a cell by an action in a matching state.
    fn last_value(&self, row: Target, column: usize, state: impl Fn(ActionState) -> bool) -> Option<&Option<String>> {
        self.actions
            .iter()
            .filter(|a| state(a.state))
            .flat_map(|a| &a.changes)
            .filter_map(|c| match c {
                Change::Cell { row: r, column: col, value, .. } if *r == row && *col == column => Some(value),
                _ => None,
            })
            .next_back()
    }

    /// Removes matching changes from actions in a matching state; an action
    /// that loses its refused value is only not run.
    fn strip(&mut self, matching: impl Fn(&Change) -> bool, state: impl Fn(ActionState) -> bool) {
        for action in self.actions.iter_mut().filter(|a| state(a.state)) {
            let before = action.changes.len();
            action.changes.retain(|c| !matching(c));
            if action.changes.len() != before && action.state == ActionState::Failed {
                action.state = ActionState::NotRun;
            }
        }
    }

    /// The refused values matching were replaced in the grid.
    fn unmark(&mut self, matching: impl Fn(&Change) -> bool) {
        for action in &mut self.actions {
            if action.state == ActionState::Failed && action.changes.iter().any(&matching) {
                action.state = ActionState::NotRun;
            }
        }
    }

    fn drop_empty(&mut self) {
        self.actions.retain(|a| !a.changes.is_empty());
    }

    /// Nothing unrun is left: there is nothing to be stopped over, and what
    /// had run can be committed again.
    fn settle_stop(&mut self) {
        if !self.has_kept() {
            self.stop = None;
        }
    }

    /// Whether a change waits to be run or given up.
    fn has_kept(&self) -> bool {
        self.actions.iter().any(|a| matches!(a.state, ActionState::Waiting | ActionState::NotRun | ActionState::Failed))
    }

    pub fn new_row(&self, new_id: usize) -> NewRow {
        let insert = self.actions.iter().find(|a| a.changes.contains(&Change::Insert { new_id }));
        match (insert.map(|a| a.state), self.keys.get(&new_id)) {
            (Some(ActionState::Running), _) => NewRow::Running,
            (Some(ActionState::Ran) | None, Some(key)) => NewRow::Inserted(key.clone()),
            (Some(ActionState::Ran), None) => NewRow::Inserted(None),
            _ => NewRow::Unsent,
        }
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
        // Before anything else is sent: it would only be taken back with it.
        if let Some(step) = self.undo_next() {
            return Some(step);
        }
        if self.stop.is_some() {
            return None;
        }
        if let Some(upto) = self.commit_upto {
            if let Some(step) = self.run_next(upto) {
                return Some(step);
            }
            if self.actions.iter().any(|a| a.state == ActionState::Ran) {
                self.in_flight = Some(InFlight::Commit);
                return Some(Step::Commit);
            }
            // Everything it was to commit is gone.
            self.commit_upto = None;
        }
        self.run_next(ActionId::MAX)
    }

    /// The savepoint before the first run action asked to be taken back.
    fn undo_next(&mut self) -> Option<Step> {
        let actions = &self.actions;
        self.undo.retain(|id| actions.iter().any(|a| a.id == *id && matches!(a.state, ActionState::Running | ActionState::Ran)));
        let first = actions.iter().find(|a| a.state == ActionState::Ran && self.undo.contains(&a.id))?.id;
        self.undoing = self.undo.clone();
        self.in_flight = Some(InFlight::Undo(first));
        Some(Step::Undo { savepoint: first })
    }

    /// Takes back the actions `ids`: one not run is dropped, one that ran is
    /// rolled back to its savepoint next, and the ones after it run again.
    /// False, doing nothing, while a COMMIT or ROLLBACK is asked for.
    pub fn undo(&mut self, ids: &[ActionId]) -> bool {
        if self.commit_upto.is_some() || self.rollback_asked {
            return false;
        }
        let mut any = false;
        for &id in ids {
            if self.drop_unrun(id) {
                any = true;
            } else if self.actions.iter().any(|a| a.id == id && matches!(a.state, ActionState::Running | ActionState::Ran)) {
                self.undo.insert(id);
                any = true;
            }
        }
        any
    }

    /// The transaction is back at `savepoint`: the actions asked for are
    /// gone, and what ran after it waits to run again. The numbers of the new
    /// rows that went with it.
    pub fn undone(&mut self, savepoint: ActionId) -> Vec<usize> {
        if self.in_flight != Some(InFlight::Undo(savepoint)) {
            return Vec::new();
        }
        self.in_flight = None;
        let gone = std::mem::take(&mut self.undoing);
        let Some(from) = self.actions.iter().position(|a| a.id == savepoint) else { return Vec::new() };
        // Rows inserted since then are in no database until they run again.
        self.forget_keys_from(from);
        let state = if self.stop.is_some() { ActionState::NotRun } else { ActionState::Waiting };
        for action in self.actions.iter_mut().skip(from).filter(|a| a.state == ActionState::Ran) {
            action.state = state;
            action.replay = true;
        }
        let rows: Vec<usize> = self
            .actions
            .iter()
            .filter(|a| gone.contains(&a.id))
            .flat_map(|a| &a.changes)
            .filter_map(|c| match c {
                Change::Insert { new_id } => Some(*new_id),
                _ => None,
            })
            .collect();
        self.undo.retain(|id| !gone.contains(id));
        self.actions.retain(|a| !gone.contains(&a.id));
        for &new_id in &rows {
            self.strip(|c| c.row() == Target::New(new_id), |_| true);
        }
        self.drop_empty();
        // Asked while this was on its way: they are not sent again.
        for id in std::mem::take(&mut self.undo) {
            if !self.drop_unrun(id) {
                self.undo.insert(id);
            }
        }
        self.settle_stop();
        self.recount();
        rows
    }

    /// The run actions from place `from` on: the transaction no longer holds
    /// their inserts.
    fn forget_keys_from(&mut self, from: usize) {
        let open: BTreeSet<usize> = self
            .actions
            .iter()
            .skip(from)
            .filter(|a| matches!(a.state, ActionState::Ran | ActionState::Running))
            .flat_map(|a| &a.changes)
            .filter_map(|c| match c {
                Change::Insert { new_id } => Some(*new_id),
                _ => None,
            })
            .collect();
        self.keys.retain(|id, _| !open.contains(id));
    }

    /// The actions that ran from `savepoint` on, in the order run.
    pub fn ran_from(&self, savepoint: ActionId) -> Vec<ActionId> {
        self.actions.iter().skip_while(|a| a.id != savepoint).filter(|a| a.state == ActionState::Ran).map(|a| a.id).collect()
    }

    /// The actions with a change of this cell; with no `column`, of this row.
    pub fn touching(&self, row: Target, column: Option<usize>) -> Vec<ActionId> {
        self.ids(|c| match column {
            Some(column) => c.is_cell(row, column),
            None => c.row() == row,
        })
    }

    /// The actions that delete this row.
    pub fn deletes(&self, row: Target) -> Vec<ActionId> {
        self.ids(|c| *c == Change::Delete { row })
    }

    fn ids(&self, matching: impl Fn(&Change) -> bool) -> Vec<ActionId> {
        self.actions.iter().filter(|a| a.changes.iter().any(&matching)).map(|a| a.id).collect()
    }

    /// Whether someone other than its author has since changed something that
    /// action `id` made.
    pub fn built_on_by_others(&self, id: ActionId) -> bool {
        let Some(at) = self.actions.iter().position(|a| a.id == id) else { return false };
        let action = &self.actions[at];
        let session = |a: &Action| a.by.as_ref().map(|b| b.session.clone());
        self.actions[at + 1..].iter().filter(|later| session(later) != session(action)).any(|later| action.changes.iter().any(|c| later.changes.iter().any(|l| c.under(l))))
    }

    /// Every row a change is on.
    pub fn rows(&self) -> BTreeSet<Target> {
        self.actions.iter().flat_map(|a| &a.changes).map(Change::row).collect()
    }

    /// Whether the open transaction has deleted this row.
    pub fn delete_ran(&self, row: Target) -> bool {
        self.actions.iter().any(|a| a.state == ActionState::Ran && a.changes.contains(&Change::Delete { row }))
    }

    /// The rows are in another grid: each change follows its row.
    pub fn moved_rows(&mut self, places: &BTreeMap<Target, Target>) {
        for change in self.actions.iter_mut().flat_map(|a| &mut a.changes) {
            if let Change::Cell { row, .. } | Change::Delete { row } = change
                && let Some(to) = places.get(row)
            {
                *row = *to;
            }
        }
    }

    /// The transaction is closed, however it ended: nothing of it is the
    /// user's any more, so it holds nobody.
    pub fn transaction_closed(&mut self) {
        self.users_hand = false;
    }

    /// The user acted on this transaction by undoing something.
    pub fn note_users_hand(&mut self) {
        self.users_hand = true;
    }

    pub fn users_hand(&self) -> bool {
        self.users_hand
    }

    fn run_next(&mut self, upto: ActionId) -> Option<Step> {
        let action = self.actions.iter_mut().find(|a| a.state == ActionState::Waiting && a.id <= upto)?;
        action.state = ActionState::Running;
        self.in_flight = Some(InFlight::Run(action.id));
        Some(Step::Run { action: action.id, changes: action.changes.clone() })
    }

    /// The running action ran; `inserted` holds the key of each row it
    /// inserted.
    pub fn ran(&mut self, id: ActionId, inserted: Vec<(usize, Option<Key>)>) {
        if self.in_flight != Some(InFlight::Run(id)) {
            return;
        }
        self.in_flight = None;
        self.keys.extend(inserted);
        if let Some(action) = self.actions.iter_mut().find(|a| a.id == id) {
            action.state = ActionState::Ran;
        }
        self.recount();
    }

    /// The COMMIT landed: what had run is written. What came after the press
    /// stays, for a transaction of its own.
    pub fn committed(&mut self) {
        if self.in_flight != Some(InFlight::Commit) {
            return;
        }
        self.in_flight = None;
        self.commit_upto = None;
        self.users_hand = false;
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
        // An agent's own failure costs only the agent: nothing of the
        // user's is stopped by it. (A lost COMMIT is everyone's to know.)
        if stop.cause != StopCause::CommitUnknown
            && let Some(session) = self.only_the_agents(sent)
        {
            self.drop_agents(&session, sent, stop);
            return;
        }
        self.keep(stop, match sent {
            InFlight::Run(id) => Some(id),
            InFlight::Commit | InFlight::RollBack | InFlight::Undo(_) => None,
        });
    }

    /// The statement in flight was never sent: the transaction stands as it
    /// was. What ran stays run; the rest is kept, and nothing commits until
    /// the user has run it or rolled back.
    pub fn not_sent(&mut self, stop: Stop) {
        // An undo that was not sent undid nothing: the changes stay as run.
        if let Some(InFlight::Undo(_)) = self.in_flight {
            self.in_flight = None;
            self.undo.clear();
            self.undoing.clear();
            return;
        }
        // An agent's statement or COMMIT that was not sent is only the
        // agent's: the user's changes go on as they were.
        if let Some(sent) = self.in_flight {
            let agents = match sent {
                InFlight::Run(id) => self.session_of(id),
                InFlight::Commit | InFlight::RollBack => self.ending.clone(),
                InFlight::Undo(_) => None,
            };
            if agents.is_some() {
                self.in_flight = None;
                match sent {
                    InFlight::Run(id) => {
                        self.actions.retain(|a| a.id != id);
                        self.dropped.insert(id, stop);
                    }
                    InFlight::Commit | InFlight::RollBack => {
                        self.commit_upto = None;
                        self.rollback_asked = false;
                        self.ending = None;
                        self.end_failed = Some(stop);
                    }
                    InFlight::Undo(_) => {}
                }
                self.recount();
                return;
            }
        }
        match self.in_flight.take() {
            None | Some(InFlight::Undo(_)) => return,
            Some(InFlight::Run(_)) if self.rollback_asked => return,
            Some(InFlight::Run(_)) => {}
            // A COMMIT or ROLLBACK that wasn't sent is not sent again by
            // itself: the user presses it again.
            Some(InFlight::Commit | InFlight::RollBack) => self.rollback_asked = false,
        }
        for action in self.actions.iter_mut().filter(|a| !matches!(a.state, ActionState::Ran | ActionState::Open | ActionState::Wrong)) {
            action.state = ActionState::NotRun;
        }
        self.commit_upto = None;
        self.stop = Some(stop);
        self.recount();
    }

    /// The transaction ended from outside (the idle limit, a reconnect).
    /// With a step in flight its own answer says so instead.
    pub fn ended_elsewhere(&mut self, stop: Stop) {
        if self.in_flight.is_none() && self.actions.iter().any(|a| a.state == ActionState::Ran) {
            self.keep(stop, None);
        }
    }

    /// The user ended the transaction somewhere else (a guard's Commit or
    /// Roll back): what had run went with it; what hadn't is kept.
    pub fn ended_by_user(&mut self) {
        if self.in_flight.is_some() {
            return;
        }
        self.forget_open_keys();
        self.actions.retain(|a| a.state != ActionState::Ran);
        self.undo.clear();
        self.users_hand = false;
        self.commit_upto = None;
        self.rollback_asked = false;
        self.settle_stop();
        self.recount();
    }

    /// Gives up every change that hasn't run; what ran stays for Commit.
    pub fn forget_unrun(&mut self) {
        let ids: Vec<ActionId> = self.actions.iter().filter(|a| a.state.unsent()).map(|a| a.id).collect();
        for id in ids {
            self.drop_unrun(id);
        }
        self.settle_stop();
    }

    /// The session that made action `id`, when an agent did. One running
    /// again after an Undo is the undo's: its failure is everyone's to know.
    fn session_of(&self, id: ActionId) -> Option<String> {
        self.actions.iter().find(|a| a.id == id && !a.replay)?.by.as_ref().map(|b| b.session.clone())
    }

    /// The changes the undo in flight takes back.
    pub fn undoing_changes(&self) -> impl Iterator<Item = &Change> {
        self.actions.iter().filter(|a| self.undoing.contains(&a.id)).flat_map(|a| &a.changes)
    }

    /// The agent's session, when the step in flight was an agent's and the
    /// transaction it ran in held nothing of anyone else's.
    fn only_the_agents(&self, sent: InFlight) -> Option<String> {
        let session = match sent {
            InFlight::Run(id) => self.session_of(id)?,
            InFlight::Commit | InFlight::RollBack => self.ending.clone()?,
            InFlight::Undo(id) if !self.users_hand => self.session_of(id)?,
            InFlight::Undo(_) => return None,
        };
        let others = self.actions.iter().any(|a| a.state == ActionState::Ran && a.by.as_ref().is_none_or(|b| b.session != session));
        (!others).then_some(session)
    }

    /// The agent's transaction is gone: its actions go with it, and why is
    /// kept for it. Everyone else's stand as they were.
    fn drop_agents(&mut self, session: &str, sent: InFlight, stop: Stop) {
        self.forget_open_keys();
        self.actions.retain(|a| a.by.as_ref().is_none_or(|b| b.session != session));
        match sent {
            InFlight::Run(id) | InFlight::Undo(id) => {
                self.dropped.insert(id, stop);
            }
            InFlight::Commit | InFlight::RollBack => self.end_failed = Some(stop),
        }
        self.commit_upto = None;
        self.ending = None;
        self.recount();
    }

    /// The number of the newest action made so far, gone ones included.
    pub fn last_id(&self) -> ActionId {
        self.last_id
    }

    /// Why the agent's action `id` failed, when it is gone for that.
    pub fn dropped(&self, id: ActionId) -> Option<&Stop> {
        self.dropped.get(&id)
    }

    /// Why the agent's COMMIT or ROLLBACK failed, when only it was touched.
    pub fn end_failed(&self) -> Option<&Stop> {
        self.end_failed.as_ref()
    }

    /// [`Self::ask_commit`] or [`Self::ask_rollback`] by the agent `session`.
    pub fn ask_end_by(&mut self, commit: bool, session: &str) -> bool {
        if commit {
            if !self.ask_commit() {
                return false;
            }
        } else {
            self.ask_rollback();
        }
        self.ending = Some(session.to_string());
        self.end_failed = None;
        true
    }

    fn keep(&mut self, stop: Stop, refused: Option<ActionId>) {
        self.forget_open_keys();
        // A row still being typed, or a value never to be sent, was in no
        // transaction: it stays as it is.
        for action in self.actions.iter_mut().filter(|a| !matches!(a.state, ActionState::Open | ActionState::Wrong)) {
            action.unknown |= stop.cause == StopCause::CommitUnknown && action.state == ActionState::Ran;
            action.state = if Some(action.id) == refused && stop.cause == StopCause::Refused { ActionState::Failed } else { ActionState::NotRun };
        }
        self.commit_upto = None;
        self.users_hand = false;
        self.stop = Some(stop);
        // What the user had asked to take back is not kept to be run again.
        let mut asked = std::mem::take(&mut self.undo);
        asked.append(&mut self.undoing);
        for id in asked {
            self.drop_unrun(id);
        }
        self.recount();
    }

    /// Rows inserted in the transaction that is gone lose their keys.
    fn forget_open_keys(&mut self) {
        let open: BTreeSet<usize> = self
            .actions
            .iter()
            .filter(|a| matches!(a.state, ActionState::Ran | ActionState::Running))
            .flat_map(|a| &a.changes)
            .filter_map(|c| match c {
                Change::Insert { new_id } => Some(*new_id),
                _ => None,
            })
            .collect();
        self.keys.retain(|id, _| !open.contains(id));
    }

    /// Run the kept changes again, in the order made, in a new transaction.
    /// After a lost COMMIT they may be in the database already, so it runs
    /// only when the user was asked (`confirmed`). False when nothing ran.
    pub fn run_again(&mut self, confirmed: bool) -> bool {
        match &self.stop {
            None => return false,
            Some(stop) if stop.cause == StopCause::CommitUnknown && !confirmed => return false,
            Some(_) => {}
        }
        self.stop = None;
        for action in self.actions.iter_mut().filter(|a| a.state.unsent() && !matches!(a.state, ActionState::Open | ActionState::Wrong)) {
            action.state = ActionState::Waiting;
            action.unknown = false;
        }
        self.recount();
        true
    }

    /// Drops one action that has not run, with whatever depended on it. False
    /// when it has run or is running.
    pub fn drop_unrun(&mut self, id: ActionId) -> bool {
        let Some(at) = self.actions.iter().position(|a| a.id == id && a.state.unsent()) else { return false };
        let dropped = self.actions.remove(at);
        // Without its insert a new row has nothing to change.
        for change in &dropped.changes {
            if let Change::Insert { new_id } = change {
                let row = Target::New(*new_id);
                self.strip(|c| c.row() == row, ActionState::unsent);
            }
        }
        self.drop_empty();
        self.settle_stop();
        self.recount();
        true
    }

    /// Forgets every change (rolled back, or the kept values given up).
    /// Rows committed before keep their keys.
    pub fn forget(&mut self) {
        self.forget_open_keys();
        let (last_id, keys) = (self.last_id, std::mem::take(&mut self.keys));
        *self = Self { last_id, keys, ..Self::default() };
    }

    /// Commit what there is now, once it has run. False after a stop: there
    /// is nothing to commit.
    pub fn ask_commit(&mut self) -> bool {
        // Kept changes are run or given up first. A stop with none kept is a
        // COMMIT that was never sent: pressing again sends it.
        // A value that can't be sent would be left out unseen.
        if (self.stop.is_some() && self.has_kept()) || self.wrong().is_some() || self.rollback_asked || self.actions.is_empty() {
            return false;
        }
        self.stop = None;
        self.ending = None;
        self.commit_upto = Some(self.last_id);
        true
    }

    /// Roll back once the statement in flight has answered. Nothing waiting
    /// is sent after this.
    pub fn ask_rollback(&mut self) {
        if !self.actions.is_empty() && self.in_flight != Some(InFlight::Commit) {
            self.commit_upto = None;
            self.ending = None;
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

    pub fn rollback_asked(&self) -> bool {
        self.rollback_asked
    }

    pub fn is_committing(&self) -> bool {
        self.commit_upto.is_some()
    }

    /// Changes not yet answered: waiting or running.
    pub fn on_their_way(&self) -> usize {
        self.actions.iter().filter(|a| matches!(a.state, ActionState::Waiting | ActionState::Running)).count()
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// Changes run or running in the transaction, and changes that are in no
    /// database: kept, queued, or still being typed. For the ways out, which
    /// say what rolls back and what is lost.
    pub fn ran_and_not_run(&self) -> (usize, usize) {
        let count = |matching: fn(ActionState) -> bool| self.actions.iter().filter(|a| matching(a.state)).map(|a| a.changes.len()).sum::<usize>();
        let ran = count(|s| matches!(s, ActionState::Running | ActionState::Ran));
        let queued = count(|s| matches!(s, ActionState::Waiting | ActionState::Open | ActionState::Wrong));
        (ran, self.kept + queued)
    }

    /// Changes (a cell, a delete, a new row) kept and not run.
    pub fn kept(&self) -> usize {
        self.kept
    }

    /// Counted when the journal changes, never while drawing.
    fn recount(&mut self) {
        let (mut edited, mut inserted, mut deleted) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for change in self.actions.iter().flat_map(|a| &a.changes) {
            let set = match change {
                Change::Cell { .. } => &mut edited,
                Change::Insert { .. } => &mut inserted,
                Change::Delete { .. } => &mut deleted,
            };
            set.insert(change.row());
        }
        inserted.retain(|r| !deleted.contains(r));
        edited.retain(|r| !deleted.contains(r) && !inserted.contains(r));
        self.counts = Counts { edits: edited.len(), inserts: inserted.len(), deletes: deleted.len() };
        let kept: BTreeSet<(Target, Option<usize>)> = self
            .actions
            .iter()
            .filter(|a| matches!(a.state, ActionState::NotRun | ActionState::Failed))
            .flat_map(|a| &a.changes)
            .map(|c| match c {
                Change::Cell { row, column, .. } => (*row, Some(*column)),
                _ => (c.row(), None),
            })
            .collect();
        self.kept = kept.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(row: Target, column: usize, value: &str, was: &str) -> Change {
        Change::Cell { row, column, value: Some(value.into()), was: Some(was.into()) }
    }

    fn cell(row: usize, value: &str) -> Vec<Change> {
        vec![set(Target::Fetched(row), 2, value, "old")]
    }

    fn delete(row: Target) -> Vec<Change> {
        vec![Change::Delete { row }]
    }

    fn insert(new_id: usize) -> Vec<Change> {
        vec![Change::Insert { new_id }]
    }

    /// An agent's statement that is refused, or never sent, costs the agent
    /// alone: the user's change typed meanwhile goes on.
    #[test]
    fn an_agents_refusal_never_stops_the_users_changes() {
        for sent in [true, false] {
            let mut j = Journal::default();
            let note = jnana_db::AgentNote { name: "Bot".into(), ..Default::default() };
            let id = j.push_by(cell(1, "agent's"), true, Some(Author { note, session: "s1".into() })).expect("an action");
            assert!(matches!(j.take_step(), Some(Step::Run { .. })));
            j.push(cell(2, "mine"), true);
            let stop = Stop { cause: if sent { StopCause::Refused } else { StopCause::NotSent }, words: "no".into(), end: None };
            if sent { j.failed(stop) } else { j.not_sent(stop) }
            assert_eq!(j.dropped(id).map(|s| s.words.as_str()), Some("no"));
            assert!(j.stop().is_none(), "nothing of the user's is stopped");
            assert_eq!(j.actions().len(), 1);
            assert!(matches!(j.take_step(), Some(Step::Run { .. })), "the user's is sent next");
        }
    }

    fn push(journal: &mut Journal, changes: Vec<Change>) -> ActionId {
        journal.push(changes, true).expect("something to send")
    }

    fn stop(cause: StopCause) -> Stop {
        Stop { cause, words: "ERROR: no".into(), end: None }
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

    fn values(journal: &Journal) -> Vec<&str> {
        journal
            .actions()
            .iter()
            .flat_map(|a| &a.changes)
            .filter_map(|c| match c {
                Change::Cell { value, .. } => value.as_deref(),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn statements_go_one_at_a_time_and_commit_waits_for_them() {
        let mut j = Journal::default();
        let (a, b) = (push(&mut j, cell(1, "x")), push(&mut j, cell(2, "y")));
        assert_eq!(run(&mut j), a);
        assert_eq!(j.take_step(), None, "one in flight");
        assert!(j.ask_commit());
        j.ran(a, Vec::new());
        assert_eq!(run(&mut j), b, "what is on its way goes first");
        j.ran(b, Vec::new());
        assert_eq!(j.take_step(), Some(Step::Commit));
    }

    #[test]
    fn commit_takes_only_what_was_there_when_pressed() {
        let mut j = Journal::default();
        let a = push(&mut j, cell(1, "x"));
        assert!(j.ask_commit());
        let late = push(&mut j, delete(Target::Fetched(7)));
        assert_eq!(run(&mut j), a);
        j.ran(a, Vec::new());
        assert_eq!(j.take_step(), Some(Step::Commit), "the delete made after the press waits");
        j.committed();
        assert_eq!(run(&mut j), late, "in a transaction of its own");
        assert!(!j.is_committing());
    }

    #[test]
    fn a_refusal_keeps_every_value_marks_one_and_stops_until_run_again() {
        let mut j = Journal::default();
        let a = push(&mut j, cell(1, "x"));
        push(&mut j, cell(2, "y"));
        push(&mut j, cell(3, "z"));
        run(&mut j);
        j.ran(a, Vec::new());
        run(&mut j);
        j.ask_commit();
        j.failed(stop(StopCause::Refused));
        assert_eq!(states(&j), [ActionState::NotRun, ActionState::Failed, ActionState::NotRun]);
        assert_eq!(j.counts(), Counts { edits: 3, inserts: 0, deletes: 0 }, "nothing typed is gone");
        assert!(!j.is_committing() && !j.ask_commit(), "nothing is committed after a failure");
        push(&mut j, cell(4, "w"));
        assert_eq!(j.take_step(), None);
        assert!(j.run_again(false));
        assert_eq!(run(&mut j), a, "from the first, in order");
    }

    #[test]
    fn a_retyped_refused_value_replaces_the_bad_one() {
        let mut j = Journal::default();
        // A paste of two cells, refused.
        push(&mut j, vec![set(Target::Fetched(1), 2, "bad", "old"), set(Target::Fetched(2), 2, "fine", "old")]);
        run(&mut j);
        j.failed(stop(StopCause::Refused));
        push(&mut j, cell(1, "good"));
        assert_eq!(values(&j), ["fine", "good"], "the bad value is never sent again");
        assert_eq!(states(&j), [ActionState::NotRun, ActionState::NotRun]);
        // Typed back to what the database has: nothing for that cell at all.
        assert_eq!(j.push(cell(1, "old"), true), None);
        assert_eq!(values(&j), ["fine"]);
    }

    #[test]
    fn deleting_a_row_that_never_ran_drops_what_was_typed_for_it() {
        let mut j = Journal::default();
        push(&mut j, cell(1, "x"));
        push(&mut j, insert(1));
        run(&mut j);
        j.failed(stop(StopCause::Refused));
        push(&mut j, delete(Target::Fetched(1)));
        assert_eq!(j.push(delete(Target::New(1)), true), None, "never inserted: it just goes");
        assert_eq!(j.counts(), Counts { edits: 0, inserts: 0, deletes: 1 });
        assert_eq!(j.actions().len(), 1);
    }

    #[test]
    fn undoing_an_unrun_insert_takes_what_depended_on_it() {
        let mut j = Journal::default();
        let first = push(&mut j, cell(1, "x"));
        let new = push(&mut j, insert(1));
        run(&mut j);
        j.ran(first, Vec::new());
        run(&mut j);
        // Typed while the insert was on its way.
        push(&mut j, vec![set(Target::New(1), 1, "late", "")]);
        j.failed(stop(StopCause::Deadlock));
        assert!(j.drop_unrun(new));
        assert_eq!(values(&j), ["x"]);
        assert_eq!(j.counts(), Counts { edits: 1, inserts: 0, deletes: 0 });
    }

    #[test]
    fn a_lost_commit_runs_again_only_when_asked() {
        let mut j = Journal::default();
        let a = push(&mut j, insert(1));
        run(&mut j);
        j.ran(a, vec![(1, Some(vec![Some("9".into())]))]);
        j.ask_commit();
        assert_eq!(j.take_step(), Some(Step::Commit));
        j.failed(stop(StopCause::CommitUnknown));
        assert_eq!(states(&j), [ActionState::NotRun], "kept, never shown as committed");
        assert!(!j.run_again(false), "the row may be there already");
        assert_eq!(j.take_step(), None);
        assert!(j.run_again(true));
        assert_eq!(run(&mut j), a);
    }

    #[test]
    fn a_new_row_is_changed_by_the_key_the_server_gave_it() {
        let mut j = Journal::default();
        let a = push(&mut j, insert(1));
        assert_eq!(j.push(vec![set(Target::New(1), 1, "n", "")], true), None, "not inserted yet: the insert reads the grid");
        run(&mut j);
        j.ran(a, vec![(1, Some(vec![Some("9".into())]))]);
        assert_eq!(j.new_row(1), NewRow::Inserted(Some(vec![Some("9".into())])));
        push(&mut j, vec![set(Target::New(1), 1, "m", "n")]);
        assert_eq!(j.counts(), Counts { edits: 0, inserts: 1, deletes: 0 });
        // Rolled back: the row is in no database, its key is nothing.
        run(&mut j);
        j.failed(stop(StopCause::ConnectionLost));
        assert_eq!(j.new_row(1), NewRow::Unsent);
        assert!(j.run_again(false));
        assert_eq!(run(&mut j), a);
        // A server that doesn't say the key: the row can't be changed again.
        j.ran(a, vec![(1, None)]);
        assert_eq!(j.new_row(1), NewRow::Inserted(None));
        assert_eq!(j.push(vec![set(Target::New(1), 1, "o", "n")], true), None);
    }

    #[test]
    fn a_committed_new_row_keeps_its_key() {
        let mut j = Journal::default();
        let a = push(&mut j, insert(1));
        run(&mut j);
        j.ran(a, vec![(1, Some(vec![Some("9".into())]))]);
        j.ask_commit();
        j.take_step();
        j.committed();
        assert_eq!(j.new_row(1), NewRow::Inserted(Some(vec![Some("9".into())])));
        push(&mut j, vec![set(Target::New(1), 1, "m", "n")]);
        assert_eq!(j.counts(), Counts { edits: 1, inserts: 0, deletes: 0 });
    }

    #[test]
    fn a_cell_set_back_sends_nothing_before_it_ran_and_a_statement_after() {
        let mut j = Journal::default();
        push(&mut j, cell(1, "x"));
        assert_eq!(j.push(cell(1, "old"), true), None);
        assert!(j.is_empty(), "nothing at all");
        assert_eq!(j.push(cell(1, "old"), true), None, "an unchanged cell sends nothing");
        let a = push(&mut j, cell(1, "x"));
        run(&mut j);
        j.ran(a, Vec::new());
        push(&mut j, cell(1, "old"));
        assert_eq!(values(&j), ["x", "old"], "the transaction holds x: it takes a statement");
    }

    #[test]
    fn a_cell_edited_again_while_on_its_way_runs_after_it() {
        let mut j = Journal::default();
        let a = push(&mut j, cell(1, "x"));
        assert_eq!(run(&mut j), a);
        let b = push(&mut j, cell(1, "y"));
        assert_eq!(j.push(cell(1, "y"), true), None, "already waiting with that value");
        j.ran(a, Vec::new());
        assert_eq!(run(&mut j), b);
        assert_eq!(values(&j), ["x", "y"]);
    }

    #[test]
    fn a_statement_never_sent_leaves_what_ran_and_commits_nothing() {
        let mut j = Journal::default();
        let a = push(&mut j, cell(1, "x"));
        let b = push(&mut j, cell(2, "y"));
        run(&mut j);
        j.ran(a, Vec::new());
        run(&mut j);
        j.not_sent(stop(StopCause::Refused));
        assert_eq!(states(&j), [ActionState::Ran, ActionState::NotRun]);
        assert!(!j.ask_commit(), "not without the one the user thinks is in it");
        assert!(j.run_again(false));
        assert_eq!(run(&mut j), b, "what had run is not sent again");
    }

    #[test]
    fn dropping_the_kept_changes_lets_what_ran_commit() {
        let mut j = Journal::default();
        let a = push(&mut j, cell(1, "x"));
        let b = push(&mut j, cell(2, "y"));
        run(&mut j);
        j.ran(a, Vec::new());
        run(&mut j);
        j.not_sent(stop(StopCause::Refused));
        assert!(j.drop_unrun(b));
        assert!(j.stop().is_none(), "nothing kept: nothing to stop over");
        assert!(j.ask_commit());
        assert_eq!(j.take_step(), Some(Step::Commit));
    }

    #[test]
    fn roll_back_waits_for_the_statement_in_flight_then_forgets() {
        let mut j = Journal::default();
        push(&mut j, cell(1, "x"));
        push(&mut j, cell(2, "y"));
        let id = run(&mut j);
        j.ask_rollback();
        assert_eq!(j.take_step(), None);
        j.ran(id, Vec::new());
        assert_eq!(j.take_step(), Some(Step::RollBack), "nothing more is sent first");
        j.rolled_back();
        assert!(j.is_empty());
        assert_eq!(j.take_step(), None);
    }

    #[test]
    fn a_rollback_from_outside_keeps_what_had_run() {
        let mut j = Journal::default();
        push(&mut j, cell(1, "x"));
        let id = run(&mut j);
        j.ended_elsewhere(stop(StopCause::Ended));
        assert!(j.stop().is_none(), "the statement's own answer tells");
        j.ran(id, Vec::new());
        j.ended_elsewhere(stop(StopCause::Ended));
        assert_eq!(states(&j), [ActionState::NotRun]);
    }

    #[test]
    fn a_value_that_cant_fit_is_never_sent_and_stops_commit_only() {
        let mut j = Journal::default();
        let a = push(&mut j, cell(1, "x"));
        run(&mut j);
        j.ran(a, Vec::new());
        j.push_wrong(Target::Fetched(2), 2, Some("abc".into()), Some("1".into()));
        assert_eq!(j.take_step(), None, "nothing is sent for it, and nothing is rolled back");
        assert_eq!(states(&j), [ActionState::Ran, ActionState::Wrong]);
        assert!(!j.ask_commit(), "it would be left out unseen");
        // Retyped, it goes like any value.
        let b = push(&mut j, cell(2, "5"));
        assert_eq!(states(&j), [ActionState::Ran, ActionState::Waiting]);
        assert_eq!(run(&mut j), b);
    }

    #[test]
    fn a_new_row_is_sent_when_released_after_what_was_done_meanwhile() {
        let mut j = Journal::default();
        assert!(j.push_open(1));
        assert!(!j.push_open(1));
        assert_eq!(j.counts(), Counts { edits: 0, inserts: 1, deletes: 0 }, "counted while typed");
        assert_eq!(j.take_step(), None, "not sent yet");
        let a = push(&mut j, cell(1, "x"));
        assert!(j.release(1));
        assert_eq!(run(&mut j), a);
        j.ran(a, Vec::new());
        assert!(matches!(j.take_step(), Some(Step::Run { changes, .. }) if changes == insert(1)));
    }

    #[test]
    fn a_failure_leaves_a_row_still_typed_open() {
        let mut j = Journal::default();
        push(&mut j, cell(1, "x"));
        j.push_open(1);
        run(&mut j);
        j.failed(stop(StopCause::Refused));
        assert_eq!(states(&j), [ActionState::Failed, ActionState::Open]);
        assert!(j.run_again(false));
        assert_eq!(states(&j), [ActionState::Waiting, ActionState::Open]);
    }

    #[test]
    fn a_run_change_cannot_be_dropped() {
        let mut j = Journal::default();
        let a = push(&mut j, cell(1, "x"));
        let b = push(&mut j, cell(2, "y"));
        run(&mut j);
        j.ran(a, Vec::new());
        assert!(!j.drop_unrun(a));
        assert!(j.drop_unrun(b));
        assert_eq!(j.counts().edits, 1);
    }

    #[test]
    fn rows_are_counted_once_by_what_happens_to_them() {
        let mut j = Journal::default();
        push(&mut j, cell(1, "x"));
        push(&mut j, cell(1, "y"));
        push(&mut j, insert(1));
        push(&mut j, cell(5, "z"));
        push(&mut j, vec![Change::Delete { row: Target::Fetched(5) }, Change::Delete { row: Target::Fetched(6) }]);
        assert_eq!(j.counts(), Counts { edits: 1, inserts: 1, deletes: 2 });
    }
}
