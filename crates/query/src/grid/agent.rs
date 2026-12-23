//! An agent's pending changes in the grid: whose each one is, and applying a
//! set of cells, added rows, deletions and take-backs whole or not at all,
//! never over the user's own.
//!
//! Not here: turning edit mode on and saying why not (`crate::table_query`),
//! the pending changes themselves (`crate::edit`), the user's own edits
//! (`editing`), drawing the agent's mark (`delegate`).

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::table_query::{AgentEditRefusal, AgentEdits, RowRef};

/// Whose each pending change is; a change absent here is the user's.
#[derive(Debug, Default)]
pub(super) struct AgentOwn {
    /// Edited cells of fetched rows: (data row, column).
    pub(super) cells: BTreeMap<(usize, usize), String>,
    /// Fetched rows marked for deletion.
    pub(super) deletes: BTreeMap<usize, String>,
    /// New rows, by their number.
    pub(super) added: BTreeMap<usize, String>,
    /// Cells of new rows the user set: theirs, also in an agent's row.
    pub(super) typed_over: BTreeSet<(usize, usize)>,
}

impl AgentOwn {
    pub(super) fn is_empty(&self) -> bool {
        self.cells.is_empty() && self.deletes.is_empty() && self.added.is_empty()
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

/// An agent's change, checked and ready.
enum Ready {
    Cell(usize, usize, Option<String>),
    NewCell(usize, usize, Option<String>),
    Add(Vec<(usize, Option<String>)>),
    Delete(usize),
    Restore(usize),
    Remove(usize),
}

impl ResultsGrid {
    /// Whose the pending value of a fetched cell is (`None`: the user's).
    pub(crate) fn cell_owner(&self, data_row: usize, col: usize) -> Option<&str> {
        self.agent.cells.get(&(data_row, col)).map(String::as_str)
    }

    pub(crate) fn delete_owner(&self, data_row: usize) -> Option<&str> {
        self.agent.deletes.get(&data_row).map(String::as_str)
    }

    /// Whose a new row's value is; `col` `None` asks about the row.
    pub(crate) fn new_owner(&self, id: usize, col: Option<usize>) -> Option<&str> {
        if col.is_some_and(|c| self.agent.typed_over.contains(&(id, c))) {
            return None;
        }
        self.agent.added.get(&id).map(String::as_str)
    }

    /// Whether a cell is being typed into now.
    pub(crate) fn is_typing(&self) -> bool {
        self.editor.is_some()
    }

    /// Agent `old` is called `new` now.
    pub(crate) fn rename_agent_changes(&mut self, old: &str, new: &str) {
        let own = &mut self.agent;
        for by in own.cells.values_mut().chain(own.deletes.values_mut()).chain(own.added.values_mut()) {
            if by == old {
                *by = new.to_string();
            }
        }
    }

    /// Forgets whose pending changes are whose (they were discarded).
    pub(crate) fn clear_agent_changes(&mut self) {
        self.agent.clear();
    }

    /// Applies `edits` as `by`'s unsaved changes, all of them or none; the
    /// numbers of the rows added. Needs edit mode. `required` are the
    /// columns a new row must give (NOT NULL, no default).
    pub(crate) fn agent_apply(
        &mut self,
        edits: AgentEdits,
        by: &str,
        not_null: &[String],
        required: &[String],
    ) -> Result<Vec<usize>, AgentEditRefusal> {
        let ready = self.agent_check(edits, by, not_null, required)?;
        let mut added = Vec::new();
        for change in ready {
            match change {
                Ready::Cell(r, c, value) => {
                    let original = self.cell(r, c).map(str::to_string);
                    let Some(session) = self.edit.as_mut() else { continue };
                    session.set_cell(r, c, value, original.as_deref());
                    if session.edited(r, c).is_some() {
                        self.agent.cells.insert((r, c), by.to_string());
                    } else {
                        self.agent.cells.remove(&(r, c));
                    }
                }
                Ready::NewCell(id, c, value) => {
                    let Some(session) = self.edit.as_mut() else { continue };
                    if let Some(ix) = session.new_index(id) {
                        session.set_new_value(ix, c, value, false);
                    }
                }
                Ready::Add(values) => {
                    let Some(session) = self.edit.as_mut() else { continue };
                    let ix = session.add_row();
                    for (c, value) in values {
                        session.set_new_value(ix, c, value, false);
                    }
                    if let Some(id) = session.new_id(ix) {
                        self.agent.added.insert(id, by.to_string());
                        added.push(id);
                    }
                }
                Ready::Delete(r) => {
                    let Some(session) = self.edit.as_mut() else { continue };
                    if !session.is_deleted(r) {
                        session.set_deleted(r, true);
                        self.agent.deletes.insert(r, by.to_string());
                    }
                }
                Ready::Restore(r) => {
                    let Some(session) = self.edit.as_mut() else { continue };
                    session.set_deleted(r, false);
                    self.agent.deletes.remove(&r);
                }
                Ready::Remove(id) => {
                    let Some(session) = self.edit.as_mut() else { continue };
                    if let Some(ix) = session.new_index(id) {
                        session.remove_new_row(ix);
                    }
                    self.agent.added.remove(&id);
                    self.agent.typed_over.retain(|(row, _)| *row != id);
                }
            }
        }
        self.revision += 1;
        Ok(added)
    }

    /// Every change of `edits` checked; the first thing wrong with what was
    /// asked, or every change of the user's it would touch.
    fn agent_check(&self, edits: AgentEdits, by: &str, not_null: &[String], required: &[String]) -> Result<Vec<Ready>, AgentEditRefusal> {
        let refuse = |message: String| AgentEditRefusal { users: false, message };
        let Some(session) = self.edit.as_ref() else { return Err(refuse("the table isn't in edit mode".into())) };
        let shown = self.order.len();
        let past = |row: usize| {
            let range = if shown == 0 { "the tab shows no rows".to_string() } else { format!("the rows are 0 to {}", shown - 1) };
            refuse(format!("row {row} is past the rows shown: {range}. To add a row use add: [{{\"column\": value}}]"))
        };
        let name = |c: usize| self.columns.get(c).map(|col| col.name.as_str()).unwrap_or_default();
        let column = |wanted: &str| {
            self.columns.iter().position(|c| c.name.eq_ignore_ascii_case(wanted)).ok_or_else(|| refuse(format!("no column {wanted} in the table")))
        };
        let null_check = |c: usize, value: &Option<String>| {
            if value.is_none() && not_null.iter().any(|n| n.eq_ignore_ascii_case(name(c))) {
                return Err(refuse(crate::not_null_error(name(c))));
            }
            Ok(())
        };
        let locked = |r: usize, row: usize| {
            if self.is_locked(r) {
                return Err(refuse(format!("row {row} was saved but its key or values aren't known: run the table query before changing it")));
            }
            Ok(())
        };
        let typing = self.editor.as_ref().map(|e| e.cell);
        let shown_value = |v: &Option<String>| v.as_ref().map_or_else(|| "NULL".to_string(), |s| format!("\"{s}\""));
        let whose = |owner: Option<&str>| owner.map_or_else(|| "the user".to_string(), str::to_string);
        if edits.cells.is_empty() && edits.add.is_empty() && edits.delete.is_empty() && edits.undo.is_empty() {
            return Err(refuse("nothing to change: give cells, add, delete or undo".into()));
        }
        let mut ready = Vec::new();
        // What the call would change that isn't `by`'s.
        let mut theirs: Vec<String> = Vec::new();
        let mut undone = BTreeSet::new();
        for row in &edits.undo {
            match *row {
                RowRef::Shown(row) => {
                    let Some(&r) = self.order.get(row) else { return Err(past(row)) };
                    if !session.is_deleted(r) {
                        return Err(refuse(format!(
                            "row {row} isn't marked for deletion, so there is nothing to undo; to take back a changed cell, set its old value with cells"
                        )));
                    }
                    if self.delete_owner(r) != Some(by) {
                        theirs.push(format!("row {row} is marked for deletion by {}", whose(self.delete_owner(r))));
                        continue;
                    }
                    undone.insert(RowRef::Shown(row));
                    ready.push(Ready::Restore(r));
                }
                RowRef::New(id) => {
                    let Some(ix) = session.new_index(id) else { return Err(refuse(format!("no new row new{id} is waiting"))) };
                    let touched = self.agent.typed_over.iter().any(|(row, _)| *row == id);
                    if self.agent.added.get(&id).map(String::as_str) != Some(by) {
                        theirs.push(format!("new{id} is a row added by {}", whose(self.new_owner(id, None))));
                        continue;
                    }
                    if touched || matches!(typing, Some(EditCell::New(i, _)) if i == ix) {
                        theirs.push(format!("new{id} holds values the user typed"));
                        continue;
                    }
                    undone.insert(RowRef::New(id));
                    ready.push(Ready::Remove(id));
                }
            }
        }
        for &row in &edits.delete {
            let Some(&r) = self.order.get(row) else { return Err(past(row)) };
            if undone.contains(&RowRef::Shown(row)) {
                return Err(refuse(format!("row {row} is in both undo and delete")));
            }
            locked(r, row)?;
            if session.is_deleted(r) {
                if self.delete_owner(r) != Some(by) {
                    theirs.push(format!("row {row} is already marked for deletion by {}", whose(self.delete_owner(r))));
                }
                continue;
            }
            if matches!(typing, Some(EditCell::Fetched(tr, _)) if tr == r) {
                theirs.push(format!("the user is typing in row {row} now"));
                continue;
            }
            let users: Vec<&str> =
                session.edited_cells().filter(|(er, c, _)| *er == r && self.cell_owner(r, *c) != Some(by)).map(|(_, c, _)| name(c)).collect();
            if !users.is_empty() {
                theirs.push(format!("row {row} holds unsaved changes of the user's ({})", users.join(", ")));
                continue;
            }
            ready.push(Ready::Delete(r));
        }
        for (row, wanted, value) in edits.cells {
            if undone.contains(&row) {
                return Err(refuse("a row is in both undo and cells".into()));
            }
            let c = column(&wanted)?;
            match row {
                RowRef::Shown(row) => {
                    let Some(&r) = self.order.get(row) else { return Err(past(row)) };
                    locked(r, row)?;
                    null_check(c, &value)?;
                    if edits.delete.contains(&row) {
                        return Err(refuse(format!("row {row} is in both delete and cells")));
                    }
                    if session.is_deleted(r) {
                        if self.delete_owner(r) == Some(by) {
                            return Err(refuse(format!("row {row} is marked for deletion: undo that first (undo: [{row}])")));
                        }
                        theirs.push(format!("row {row} is marked for deletion by {}", whose(self.delete_owner(r))));
                        continue;
                    }
                    if matches!(typing, Some(EditCell::Fetched(tr, tc)) if tr == r && tc == c) {
                        theirs.push(format!("the user is typing in row {row} {} now", name(c)));
                        continue;
                    }
                    if let Some(held) = session.edited(r, c)
                        && self.cell_owner(r, c) != Some(by)
                    {
                        theirs.push(format!("row {row} {} holds {}'s unsaved value {}", name(c), whose(self.cell_owner(r, c)), shown_value(held)));
                        continue;
                    }
                    ready.push(Ready::Cell(r, c, value));
                }
                RowRef::New(id) => {
                    let Some(ix) = session.new_index(id) else { return Err(refuse(format!("no new row new{id} is waiting"))) };
                    null_check(c, &value)?;
                    if self.new_owner(id, None) != Some(by) {
                        theirs.push(format!("new{id} is a row added by {}", whose(self.new_owner(id, None))));
                        continue;
                    }
                    if matches!(typing, Some(EditCell::New(i, tc)) if i == ix && tc == c) {
                        theirs.push(format!("the user is typing in new{id} {} now", name(c)));
                        continue;
                    }
                    if self.agent.typed_over.contains(&(id, c)) {
                        theirs.push(format!("new{id} {} holds a value the user typed", name(c)));
                        continue;
                    }
                    ready.push(Ready::NewCell(id, c, value));
                }
            }
        }
        for row in edits.add {
            let mut values: Vec<(usize, Option<String>)> = Vec::new();
            for (wanted, value) in row {
                let c = column(&wanted)?;
                null_check(c, &value)?;
                values.push((c, value));
            }
            let missing: Vec<&str> = required
                .iter()
                .filter(|n| !values.iter().any(|(c, _)| name(*c).eq_ignore_ascii_case(n)))
                .map(String::as_str)
                .collect();
            if !missing.is_empty() {
                return Err(refuse(format!("a new row needs {}: NOT NULL with no default", missing.join(", "))));
            }
            ready.push(Ready::Add(values));
        }
        if !theirs.is_empty() {
            return Err(AgentEditRefusal { users: true, message: theirs.join("; ") });
        }
        Ok(ready)
    }
}
