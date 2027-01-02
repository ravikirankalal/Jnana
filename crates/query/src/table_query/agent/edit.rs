//! One `table_edit` call in the grid (docs/PHASE32.md section 8): cells to
//! set, rows to add and rows to delete, checked together so that all of them
//! are made or none is, and made as one action of the agent's.
//!
//! Not here: when a call may run (the app's `agents::table_tools`), sending
//! the statements (`edit_driver`), the rules of rows the user adds and deletes
//! (`edit_rows`), the card's look (`table_card`).

use std::collections::BTreeMap;

use gpui_kit::{App, Context, Window};
use jnana_db::AgentNote;
use jnana_ui::system::DiffKind;

use super::{AgentOutcome, AgentRunRefused, CardRow, named, not_null_error, why};
use crate::grid::ResultsGrid;
use crate::table_query::edit_rows::{row_of, target_of};
use crate::table_query::journal::{ActionState, Author, Change, NewRow};
use crate::table_query::{EditAvailability, ResultsControls, TableMeta};

/// One cell an agent sets: a view row (0-based, as `agent_rows` numbers
/// them), a column and its value (`None` is NULL).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCell {
    pub row: usize,
    pub column: String,
    pub value: Option<String>,
}

/// One call's changes, as the agent asks for them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentEdit {
    pub cells: Vec<AgentCell>,
    /// New rows, each the columns it gives and their values.
    pub add: Vec<Vec<(String, Option<String>)>>,
    /// View rows to delete.
    pub delete: Vec<usize>,
}

/// A cell of a checked edit.
#[derive(Debug, Clone)]
pub struct PlannedCell {
    data_row: usize,
    col: usize,
    pub row: usize,
    pub column: String,
    pub key: Vec<(String, Option<String>)>,
    pub before: Option<String>,
    pub value: Option<String>,
}

/// A row a checked edit adds: data column, name and value.
#[derive(Debug, Clone)]
pub struct PlannedRow {
    given: Vec<(usize, String, Option<String>)>,
}

/// A row a checked edit deletes.
#[derive(Debug, Clone)]
pub struct PlannedDelete {
    data_row: usize,
    pub row: usize,
    pub key: Vec<(String, Option<String>)>,
    /// What the row held.
    pub values: Vec<(String, Option<String>)>,
}

/// A call's changes, checked.
#[derive(Debug, Clone, Default)]
pub struct PlannedEdit {
    pub cells: Vec<PlannedCell>,
    pub add: Vec<PlannedRow>,
    pub delete: Vec<PlannedDelete>,
}

/// What a call made: its action, and the numbers of the rows it added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRan {
    pub action: u32,
    pub added: Vec<usize>,
}

/// A row an agent's call added, as the tab has it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentAdded {
    /// Its number (`new3`).
    pub id: usize,
    pub row: Option<usize>,
    /// The key the server gave it; `None` when it didn't say.
    pub key: Option<Vec<(String, Option<String>)>>,
    /// The row as the server returned it when the key is known, and otherwise
    /// only the values the call gave.
    pub values: Vec<(String, Option<String>)>,
}

/// Why an edit can't be made: nothing of it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEditRefusal {
    pub message: String,
    /// The user's own values stand in the way.
    pub users: bool,
    /// The agent's own kept changes stand in the way.
    pub own_kept: bool,
}

fn refused(message: impl Into<String>) -> AgentEditRefusal {
    AgentEditRefusal { message: message.into(), users: false, own_kept: false }
}

fn theirs_stand(message: impl Into<String>) -> AgentEditRefusal {
    AgentEditRefusal { message: message.into(), users: true, own_kept: false }
}

/// What the tab keeps not run is the agent's own.
const OWN_KEPT: &str = "your own changes are kept in this tab, not run: table_rollback forgets them, then edit again";

/// Whether data row `row` of `g` is the one with `key`: how a row is found
/// again once the table query has moved it.
pub(super) fn holds(g: &ResultsGrid, row: usize, key: &[(String, Option<String>)]) -> bool {
    !key.is_empty()
        && key.iter().all(|(name, value)| {
            // A stand-in names no row: two of them are never the same value.
            value.as_deref().is_some_and(|v| !jnana_db::is_stand_in(v))
                && g.columns().iter().position(|c| c.name == *name).is_some_and(|col| g.committed_value(row, col).or_else(|| g.current_value(row, col)) == *value)
        })
}

impl ResultsControls {
    /// Checks a call by the agent `session`: all of it can be made, or none
    /// of it is.
    pub fn agent_plan_edit(&self, edit: &AgentEdit, session: &str, cx: &App) -> Result<PlannedEdit, AgentEditRefusal> {
        // Said as the toggle says it: "no primary key" only when that is the
        // check's answer.
        // The toggle's "Checking…" has no answer to come without a live
        // connection to read the columns on.
        if matches!(self.meta, TableMeta::Unknown) && self.connection.is_some_and(|id| jnana_connections::ConnectionRegistry::global(cx).read(cx).metadata(id).is_none()) {
            return Err(refused("this table's rows can't be edited now: its connection isn't live, so whether they can be edited couldn't be read"));
        }
        match self.edit_availability(cx) {
            EditAvailability::Enabled => {}
            EditAvailability::Disabled(why) => return Err(refused(format!("this table's rows can't be edited now. {why}"))),
            EditAvailability::FromQuery(_) => return Err(refused("the tab shows the results of the user's own statement, not the table's rows")),
            EditAvailability::Hidden => return Err(refused("this tab is not a table tab")),
        }
        let grid = self.grid().ok_or_else(|| refused("the tab shows no rows yet"))?;
        // While the rows are read again the open changes are on the old grid:
        // nothing is matched by position across the two.
        if !self.edits.journal.is_empty() && self.edits.grid.as_ref() != Some(&grid) {
            return Err(refused("the rows shown aren't the ones the open changes are on: read them again, and if it stays the user commits or rolls back first"));
        }
        let g = grid.read(cx).delegate();
        // The very cell, or row, the user is typing in: refused. Typing
        // elsewhere only makes the call wait ([`Self::agent_blocked`]).
        if let Some((typing_row, typing_col)) = g.typing_cell() {
            let on = |row: usize| g.data_row(row) == Some(typing_row);
            let cell = edit.cells.iter().any(|c| on(c.row) && g.columns().get(typing_col).is_some_and(|t| t.name.eq_ignore_ascii_case(&c.column)));
            if cell || edit.delete.iter().any(|&row| on(row)) {
                return Err(theirs_stand("the user is typing there now: tell them, rather than trying again"));
            }
        }
        if self.agent_own_kept(session) {
            return Err(AgentEditRefusal { message: OWN_KEPT.into(), users: false, own_kept: true });
        }
        if self.edits.journal.stop().is_some() {
            return Err(theirs_stand("changes are kept and not run in this tab; the user runs or forgets them first"));
        }
        let keys = self.key_columns(cx).ok_or_else(|| refused("this table has no primary key"))?;
        let theirs = self.agent_pending_changes(cx);
        let (required, generated): (&[String], &[String]) = match &self.meta {
            TableMeta::Ready { required, generated, .. } => (required, generated),
            _ => (&[], &[]),
        };
        let column_of = |name: &str| {
            g.columns()
                .iter()
                .position(|c| c.name.eq_ignore_ascii_case(name))
                .ok_or_else(|| refused(format!("no column {name} in the table")))
        };
        // A value the column can never take, said before anyone is asked.
        let fits = |col: usize, column: &str, value: Option<&str>| -> Result<(), AgentEditRefusal> {
            // What it read of a value not shown is not that value.
            if value.is_some_and(jnana_db::quotes_stand_in) {
                return Err(refused(format!("that is what {column} shows in place of a value that isn't shown, not the value")));
            }
            if generated.iter().any(|c| c.eq_ignore_ascii_case(column)) {
                return Err(refused(format!("{column} is computed by the server and can't be set")));
            }
            if value.is_none() && self.is_not_null(column) {
                return Err(refused(not_null_error(column)));
            }
            match g.misfit(col, value) {
                Some(why) => Err(refused(why)),
                None => Ok(()),
            }
        };
        let key_of = |data_row: usize| -> Vec<(String, Option<String>)> {
            keys.iter().map(|&k| (g.columns()[k].name.clone(), g.committed_value(data_row, k).or_else(|| g.current_value(data_row, k)))).collect()
        };
        // The data row of view row `row`, when the agent may change it.
        let changeable = |row: usize| -> Result<usize, AgentEditRefusal> {
            let data_row = g.data_row(row).ok_or_else(|| refused(format!("row {row} is past the rows shown (rows are 0-based)")))?;
            let on_row: Vec<_> = theirs.iter().filter(|p| p.row == Some(row)).collect();
            if on_row.iter().any(|p| p.session.as_deref() != Some(session) && p.kind != "update") {
                return Err(theirs_stand(format!("row {row} holds a change that isn't yours")));
            }
            if g.is_gone(data_row) || on_row.iter().any(|p| p.kind == "delete") {
                return Err(refused(format!("row {row} is deleted")));
            }
            if g.new_row_id(data_row).is_some_and(|id| g.is_new(data_row) && self.edits.journal.new_row(id) == NewRow::Unsent) {
                return Err(theirs_stand(format!("row {row} is still being added")));
            }
            if self.delete_blocked(g, target_of(g, data_row)) {
                return Err(refused(format!("row {row} can't be changed again: the server didn't say its key")));
            }
            let unshown = |c: usize| g.current_value(data_row, c).is_some_and(|v| jnana_db::is_stand_in(&v));
            if keys.iter().any(|&k| unshown(k)) {
                return Err(refused(format!("row {row}'s key isn't shown in full, so the row can't be named")));
            }
            Ok(data_row)
        };

        let mut plan = PlannedEdit::default();
        for cell in &edit.cells {
            let col = column_of(&cell.column)?;
            let column = g.columns()[col].name.clone();
            let data_row = changeable(cell.row)?;
            fits(col, &column, cell.value.as_deref())?;
            if g.current_value(data_row, col).is_some_and(|v| jnana_db::is_stand_in(&v)) {
                return Err(refused(format!("row {}, {column} holds a value Jnana can't show in full, so it can't be changed", cell.row)));
            }
            if theirs.iter().any(|p| p.row == Some(cell.row) && p.session.as_deref() != Some(session) && p.column.as_deref() == Some(column.as_str())) {
                return Err(theirs_stand(format!("row {}, {column} holds a change that isn't yours", cell.row)));
            }
            plan.cells.push(PlannedCell {
                data_row,
                col,
                row: cell.row,
                key: key_of(data_row),
                before: g.current_value(data_row, col),
                value: cell.value.clone(),
                column,
            });
        }
        for &row in &edit.delete {
            if plan.delete.iter().any(|d| d.row == row) {
                continue;
            }
            if plan.cells.iter().any(|c| c.row == row) {
                return Err(refused(format!("row {row} is both changed and deleted in this call")));
            }
            let data_row = changeable(row)?;
            // A delete takes the whole row, the user's cells with it.
            if theirs.iter().any(|p| p.row == Some(row) && p.session.as_deref() != Some(session)) {
                return Err(theirs_stand(format!("row {row} holds a change that isn't yours")));
            }
            let values: Vec<(String, Option<String>)> = g.columns().iter().enumerate().map(|(c, column)| (column.name.clone(), g.current_value(data_row, c))).collect();
            // A row can't be checked unchanged when a value of it isn't shown.
            if let Some((column, _)) = values.iter().find(|(_, v)| v.as_deref().is_some_and(jnana_db::is_stand_in)) {
                return Err(refused(format!("row {row}, {column} holds a value Jnana can't show in full, so the row can't be checked before a delete")));
            }
            plan.delete.push(PlannedDelete { data_row, row, key: key_of(data_row), values });
        }
        for row in &edit.add {
            let mut given: Vec<(usize, String, Option<String>)> = Vec::with_capacity(row.len());
            for (name, value) in row {
                let col = column_of(name)?;
                let column = g.columns()[col].name.clone();
                if given.iter().any(|(c, ..)| *c == col) {
                    return Err(refused(format!("a new row gives {column} twice")));
                }
                fits(col, &column, value.as_deref())?;
                given.push((col, column, value.clone()));
            }
            let lacking: Vec<&str> = required.iter().filter(|r| !given.iter().any(|(_, c, _)| c.eq_ignore_ascii_case(r))).map(String::as_str).collect();
            if !lacking.is_empty() {
                return Err(refused(format!("a new row needs a value for {}", lacking.join(", "))));
            }
            plan.add.push(PlannedRow { given });
        }
        Ok(plan)
    }

    /// What the card for `plan` shows: the columns, the key's, and each row.
    pub fn agent_card_rows(&self, plan: &PlannedEdit, cx: &App) -> (Vec<String>, Vec<usize>, Vec<CardRow>) {
        let Some(grid) = self.grid() else { return Default::default() };
        let g = grid.read(cx).delegate();
        let columns: Vec<String> = g.columns().iter().map(|c| c.name.clone()).collect();
        let now = |data_row: usize| (0..columns.len()).map(|c| g.current_value(data_row, c)).collect::<Vec<_>>();
        let mut edited: BTreeMap<usize, CardRow> = BTreeMap::new();
        for cell in &plan.cells {
            edited
                .entry(cell.row)
                .or_insert_with(|| CardRow { kind: DiffKind::Edit, values: now(cell.data_row), set: BTreeMap::new() })
                .set
                .insert(cell.col, cell.value.clone());
        }
        let mut rows: Vec<CardRow> = edited.into_values().collect();
        rows.extend(plan.delete.iter().map(|d| CardRow { kind: DiffKind::Delete, values: now(d.data_row), set: BTreeMap::new() }));
        rows.extend(plan.add.iter().map(|a| CardRow {
            kind: DiffKind::Insert,
            values: Vec::new(),
            set: a.given.iter().map(|(c, _, v)| (*c, v.clone())).collect(),
        }));
        (columns, self.key_columns(cx).unwrap_or_default(), rows)
    }

    /// Why `plan` can't be put into the grid as a whole, looked at before
    /// anything of it is set.
    fn agent_cannot_make(&self, g: &ResultsGrid, plan: &PlannedEdit) -> Option<String> {
        let gone = |row: usize, data_row: usize| {
            let closed = g.view_row(data_row) != Some(row)
                || g.is_gone(data_row)
                || g.row_mark(data_row).is_some_and(|m| m.delete.is_some())
                || self.delete_blocked(g, target_of(g, data_row));
            closed.then(|| format!("row {row} is no longer shown as it was"))
        };
        plan.cells
            .iter()
            .find_map(|c| gone(c.row, c.data_row).or_else(|| g.misfit(c.col, c.value.as_deref())))
            .or_else(|| plan.delete.iter().find_map(|d| gone(d.row, d.data_row)))
            .or_else(|| plan.add.iter().flat_map(|a| &a.given).find_map(|(c, _, v)| g.misfit(*c, v.as_deref())))
    }

    /// Makes a checked call as one action of `session`'s: edit mode comes on,
    /// the changes show at once and the statements go. `Ok(None)` when every
    /// value is already what its cell holds. Checked and made in one update,
    /// so the user can't come between: [`AgentRunRefused::Wait`] when their
    /// changes are there, nothing of the call made.
    pub fn agent_run_edit(
        &mut self,
        plan: &PlannedEdit,
        by: AgentNote,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<AgentRan>, AgentRunRefused> {
        if !self.editing {
            self.toggle_edit(window, cx);
        }
        let cannot = || AgentRunRefused::Cannot("edit mode can't be turned on in this tab".into());
        if !self.editing {
            return Err(cannot());
        }
        // What the user typed and nobody has taken yet is theirs first.
        self.take_typed(cx);
        if self.agent_blocked(session, cx) {
            return Err(AgentRunRefused::Wait);
        }
        let grid = self.grid().ok_or_else(cannot)?;
        if let Some(why) = self.agent_cannot_make(grid.read(cx).delegate(), plan) {
            return Err(AgentRunRefused::Cannot(format!("Nothing of this call was applied: {why}.")));
        }
        if self.edits.journal.is_empty() {
            self.edits.grid = Some(grid.clone());
        }
        let (changes, added) = grid.update(cx, |t, cx| {
            let g = t.delegate_mut();
            let (mut changes, mut added) = (Vec::new(), Vec::new());
            for cell in &plan.cells {
                let target = target_of(g, cell.data_row);
                // A row inserted in this transaction has nothing committed.
                let was = match g.is_new(cell.data_row) {
                    true => g.current_value(cell.data_row, cell.col),
                    false => g.committed_value(cell.data_row, cell.col),
                };
                if g.set_cell_value(cell.row, cell.col, cell.value.clone()) {
                    changes.push(Change::Cell { row: target, column: cell.col, value: cell.value.clone(), was });
                }
            }
            for delete in &plan.delete {
                changes.push(Change::Delete { row: target_of(g, delete.data_row) });
            }
            for new in &plan.add {
                let (id, row) = g.add_new_row();
                for (col, _, value) in &new.given {
                    g.set_new_value(row, *col, value.clone());
                }
                changes.push(Change::Insert { new_id: id });
                added.push(id);
            }
            // The journal is told here, with whose they are.
            _ = g.take_typed();
            cx.notify();
            (changes, added)
        });
        let author = Author { note: by.clone(), session: session.to_string() };
        let keyed = self.says_keys();
        let Some(action) = self.edits.journal.push_by(changes, keyed, Some(author)) else { return Ok(None) };
        self.agent_line_made(action, by);
        self.drive(cx);
        self.tab_changed(cx);
        cx.notify();
        Ok(Some(AgentRan { action, added }))
    }

    /// The shown row with `key`; `None` when the table query no longer
    /// returns it.
    pub fn agent_row_of_key(&self, key: &[(String, Option<String>)], cx: &App) -> Option<usize> {
        let grid = self.grid()?;
        let g = grid.read(cx).delegate();
        (0..g.row_count()).find(|&row| g.data_row(row).is_some_and(|d| holds(g, d, key)))
    }

    /// The data row with `key` in `g`, among the rows a change is on (some
    /// are not shown) and then the rows shown.
    fn data_row_with(&self, g: &ResultsGrid, key: &[(String, Option<String>)]) -> Option<usize> {
        let changed = self.edits.journal.rows().into_iter().filter_map(|t| row_of(g, t));
        let shown = (0..g.row_count()).filter_map(|row| g.data_row(row));
        changed.chain(shown).find(|&d| holds(g, d, key))
    }

    /// The value the cell of `cell` holds now, the server's once it ran,
    /// found by its row's key; `None` when the row can't be found (never
    /// another row's value). `Some(None)` is NULL.
    pub fn agent_value(&self, cell: &PlannedCell, cx: &App) -> Option<Option<String>> {
        [self.edits.grid.clone(), self.grid()].into_iter().flatten().find_map(|grid| {
            let g = grid.read(cx).delegate();
            let col = g.columns().iter().position(|c| c.name == cell.column)?;
            let row = self.data_row_with(g, &cell.key)?;
            Some(g.current_value(row, col).map(|v| crate::cut_for_agent(&g.columns()[col].type_name, v)))
        })
    }

    /// The view row of added row `id`, to name it by.
    pub fn agent_new_row(&self, id: usize, cx: &App) -> Option<usize> {
        let g = self.grid()?.read(cx).delegate();
        let row = g.new_row_at(id)?;
        g.view_row(row)
    }

    /// Added row `id` of `plan`'s `nth` addition, as it stands.
    pub fn agent_added(&self, id: usize, plan: &PlannedEdit, nth: usize, cx: &App) -> AgentAdded {
        let given = || -> Vec<(String, Option<String>)> {
            plan.add.get(nth).map(|a| a.given.iter().map(|(_, c, v)| (c.clone(), v.clone())).collect()).unwrap_or_default()
        };
        let Some(grid) = self.edits.grid.clone().or_else(|| self.grid()) else {
            return AgentAdded { id, row: None, key: None, values: given() };
        };
        let g = grid.read(cx).delegate();
        let key: Option<Vec<(String, Option<String>)>> = match self.edits.journal.new_row(id) {
            NewRow::Inserted(Some(values)) => Some(g.key_columns().iter().map(|&k| g.column_name(k).unwrap_or_default().to_string()).zip(values).collect()),
            _ => None,
        };
        let data_row = key.as_ref().and_then(|key| self.data_row_with(g, key).or_else(|| g.new_row_at(id)));
        let values = match data_row {
            Some(row) => g
                .columns()
                .iter()
                .enumerate()
                .map(|(c, column)| (column.name.clone(), g.current_value(row, c).map(|v| crate::cut_for_agent(&column.type_name, v))))
                .collect(),
            None => given(),
        };
        let row = match &key {
            Some(key) => self.agent_row_of_key(key, cx),
            None => self.agent_new_row(id, cx),
        };
        AgentAdded { id, row, key, values }
    }

    /// Takes back the agent `session`'s own changes `ids`, all or none: one
    /// not run is dropped, one that ran is rolled back to its savepoint and
    /// the later ones run again. The answer comes by
    /// [`Self::agent_undo_outcome`]; `Ok` holds the agent's changes as they
    /// were before.
    pub fn agent_undo(&mut self, ids: &[u32], by: AgentNote, session: &str, cx: &mut Context<Self>) -> Result<Vec<u32>, String> {
        // Taking back closes the open cell, which would send what the user is
        // typing.
        if self.agent_user_typing(cx) {
            return Err("the user is typing in this table".into());
        }
        if self.agent_own_kept(session) {
            return Err(OWN_KEPT.into());
        }
        if self.edits.journal.stop().is_some() {
            return Err("changes are kept and not run in this tab; the user runs or forgets them first".into());
        }
        if self.edits.journal.is_committing() {
            return Err("a COMMIT is under way".into());
        }
        let actions = self.edits.journal.actions();
        let ran = |state: ActionState| matches!(state, ActionState::Running | ActionState::Ran);
        let users = self.edits.journal.users_hand() || actions.iter().any(|a| a.by.is_none() && ran(a.state));
        for &id in ids {
            let Some(action) = actions.iter().find(|a| a.id == id) else {
                return Err(format!("c{id} is not an uncommitted change in this tab"));
            };
            match action.by.as_ref() {
                Some(by) if by.session == session => {}
                Some(by) => return Err(format!("c{id} is {}'s change, not yours", named(&by.note))),
                None => return Err(format!("c{id} is the user's change, not yours")),
            }
            if self.edits.journal.built_on_by_others(id) {
                return Err(format!("someone else has since changed what c{id} made, so it can't be taken back alone"));
            }
            if users && ran(action.state) {
                return Err(format!("the user has changes of their own in this transaction, so it is theirs: c{id} stays until they Commit, Roll back or Undo it"));
            }
        }
        let before: Vec<u32> = actions.iter().filter(|a| a.by.as_ref().is_some_and(|b| b.session == session)).map(|a| a.id).collect();
        // Oldest first: what was asked for after it is not run again.
        let mut ordered = ids.to_vec();
        ordered.sort_unstable();
        for id in ordered {
            if !self.undo_action(id, Some(by.clone()), cx) && self.edits.journal.actions().iter().any(|a| a.id == id) {
                return Err(format!("c{id} could not be taken back"));
            }
        }
        cx.notify();
        Ok(before)
    }

    /// How many of agent `session`'s changes the user's Undo took out of
    /// transaction `txn`, where that emptied and closed it.
    pub fn agent_changes_the_user_undid(&self, txn: jnana_db::TxnId, session: &str) -> usize {
        self.edits.emptied.as_ref().filter(|(id, _)| *id == txn).map_or(0, |(_, taken)| taken.iter().filter(|s| *s == session).count())
    }

    /// Where the undo of `ids` stands; `before` as [`Self::agent_undo`] gave.
    pub fn agent_undo_outcome(&self, ids: &[u32], before: &[u32]) -> AgentOutcome {
        let journal = &self.edits.journal;
        let failed = |stop: &crate::table_query::journal::Stop| AgentOutcome::Failed { why: why(stop.cause), words: stop.words.clone(), refused: self.edits.refused.clone() };
        if let Some(stop) = before.iter().find_map(|&id| journal.dropped(id)) {
            return failed(stop);
        }
        if self.edits.busy || journal.actions().iter().any(|a| matches!(a.state, ActionState::Waiting | ActionState::Running)) {
            return AgentOutcome::Sending;
        }
        if let Some(stop) = journal.stop() {
            return failed(stop);
        }
        if journal.actions().iter().any(|a| ids.contains(&a.id)) {
            return AgentOutcome::Failed { why: "not_sent", words: "the undo was not sent".into(), refused: None };
        }
        AgentOutcome::Done
    }

    /// The agent's changes among `before` that are no longer in the tab.
    pub fn agent_gone(&self, before: &[u32]) -> Vec<u32> {
        before.iter().copied().filter(|&id| !self.edits.journal.actions().iter().any(|a| a.id == id)).collect()
    }

    /// The user's Stop while `session`'s changes run again after an undo.
    pub fn agent_user_stop_replay(&mut self, session: &str, cx: &mut Context<Self>) -> bool {
        let running = self.edits.journal.actions().iter().any(|a| a.state == ActionState::Running && a.by.as_ref().is_some_and(|b| b.session == session));
        running && self.stop_running_edit(cx)
    }
}
