//! What an edit's changes are told as: once run, taken back or failed, and in
//! the step's title.
//!
//! Not here: running them (`edit`, `undo`), the changes still uncommitted
//! (`told`).

use gpui_kit::{App, Entity};
use jnana_query::{AgentAdded, PendingChange, PlannedEdit, QueryTab};
use serde_json::{Value, json};

use super::super::tab_state::RowKey;
use super::told::{new_name, object};

pub(super) const ALL_ROLLED_BACK: &str = "Everything in this transaction was rolled back; nothing is changed.";
/// Said after a failure, not after the user's Stop.
pub(super) const SEND_AGAIN: &str = "failed says why: fix that before sending any of undone again.";

/// Where a call's changes are once they ran, each found by its row's key:
/// never read by the place the row had when the call was planned.
pub(super) struct Ran {
    /// Per planned cell: what it holds (`None`: it couldn't be read back).
    pub(super) after: Vec<Option<Option<String>>>,
    /// Per planned cell, then per planned delete: the row's number now.
    pub(super) cell_rows: Vec<Option<usize>>,
    pub(super) delete_rows: Vec<Option<usize>>,
    pub(super) added: Vec<AgentAdded>,
    /// The rows shown are complete, so a row without a number isn't in them.
    pub(super) settled: bool,
}

/// A call's changes, a row each, with what they held and hold: the cells
/// changed, the rows deleted and the rows added. All carry the call's id,
/// which `undo` takes.
pub(super) fn changes_json(id: u32, plan: &PlannedEdit, ran: &Ran) -> Value {
    let id = format!("c{id}");
    let mut rows: Vec<(usize, Option<usize>, &RowKey, serde_json::Map<String, Value>, serde_json::Map<String, Value>)> = Vec::new();
    for ((cell, after), row) in plan.cells.iter().zip(&ran.after).zip(&ran.cell_rows) {
        let at = rows.iter().position(|r| r.0 == cell.row).unwrap_or_else(|| {
            rows.push((cell.row, *row, &cell.key, Default::default(), Default::default()));
            rows.len() - 1
        });
        rows[at].3.insert(cell.column.clone(), json!(cell.before));
        if let Some(after) = after {
            rows[at].4.insert(cell.column.clone(), json!(after));
        }
    }
    let updates = rows.into_iter().map(|(_, row, key, before, after)| json!({ "id": id, "kind": "update", "row": row, "key": object(key), "before": before, "after": after }));
    let deletes = plan.delete.iter().zip(&ran.delete_rows).map(|(d, row)| json!({ "id": id, "kind": "delete", "row": row, "key": object(&d.key), "before": object(&d.values) }));
    // A key the server didn't say is null: that row can't be changed again.
    let inserts = ran.added.iter().map(|a| {
        json!({ "id": id, "kind": "insert", "row": a.row, "added": new_name(a.id), "key": a.key.as_deref().map(object), "after": object(&a.values) })
    });
    let mut changes: Vec<Value> = updates.chain(deletes).chain(inserts).collect();
    if ran.settled {
        for change in changes.iter_mut().filter(|c| c["row"].is_null()) {
            change["in_results"] = json!(false);
        }
    }
    json!(changes)
}

/// The changes told as undone or taken back, numbered as their rows are now.
pub(super) fn renumbered(mut changes: Vec<PendingChange>, tab: &Entity<QueryTab>, cx: &App) -> Vec<PendingChange> {
    let controls = tab.read(cx).results_controls().read(cx);
    for change in &mut changes {
        change.row = controls.agent_row_of_key(&change.key, cx);
    }
    changes
}

/// What a call's changes are, for its step's title: "Edited 2 cells of t".
pub(super) fn edit_title(plan: &PlannedEdit, table: &str) -> String {
    let part = |n: usize, verb: &str, noun: &str| (n > 0).then(|| format!("{verb} {n} {noun}{}", if n == 1 { "" } else { "s" }));
    let rows = [part(plan.cells.len(), "edited", "cell"), part(plan.add.len(), "added", "row"), part(plan.delete.len(), "deleted", "row")];
    let mut said = rows.into_iter().flatten().collect::<Vec<_>>().join(", ");
    if let Some(first) = said.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    format!("{said} of {table}")
}
