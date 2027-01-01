//! "Table | Diff table" (board `edit-flow`): the open changes as the library's
//! `DiffTable` in the grid's place, only the rows changed and the columns that
//! change after the key, and the way back from one of its cells.
//!
//! Not here: the changes themselves (`journal`), the switch on the strip
//! (`edit_view`), the table (`jnana_ui::system::DiffTable`).

use std::collections::{BTreeMap, BTreeSet};

use jnana_ui::system::{DiffCell, DiffKind, DiffRow, DiffTable};

use super::edit_rows::row_of;
use super::journal::{ActionState, Change, Target};
use super::*;

/// What is open over one row.
#[derive(Default)]
struct Changed {
    deleted: bool,
    inserted: bool,
    /// The server refused something of it.
    refused: bool,
    columns: BTreeSet<usize>,
    /// The agent whose change it is, when an agent made one.
    agent: Option<String>,
    /// The user made one.
    mine: bool,
    /// The rows of the actions over this one: an Undo takes them all.
    with: BTreeSet<usize>,
}

impl ResultsControls {
    /// Whether the diff table is in the grid's place.
    pub(crate) fn shows_diff(&self) -> bool {
        self.editing && self.edits.diff && !self.edits.journal.is_empty()
    }

    /// The changed rows in the order first changed: edits, then new rows,
    /// then deletes.
    fn changed_rows(&self, grid: &ResultsGrid) -> Vec<(usize, Changed)> {
        let mut rows: BTreeMap<usize, Changed> = BTreeMap::new();
        let mut order = Vec::new();
        for action in self.edits.journal.actions() {
            let by = action.by.as_ref().map(|a| a.note.agent_name.as_deref().unwrap_or(&a.note.name).to_string());
            // A delete of many rows, or an agent's call: one Undo for all.
            let touched: BTreeSet<usize> = action
                .changes
                .iter()
                .filter_map(|c| match c {
                    Change::Cell { row, .. } | Change::Delete { row } => row_of(grid, *row),
                    Change::Insert { new_id } => grid.new_row_at(*new_id),
                })
                .collect();
            for change in &action.changes {
                let (target, column) = match change {
                    Change::Cell { row, column, .. } => (*row, Some(*column)),
                    Change::Delete { row } => (*row, None),
                    Change::Insert { new_id } => (Target::New(*new_id), None),
                };
                let Some(row) = row_of(grid, target) else { continue };
                let entry = rows.entry(row).or_insert_with(|| {
                    order.push(row);
                    Changed::default()
                });
                match change {
                    Change::Cell { .. } => entry.columns.extend(column),
                    Change::Delete { .. } => entry.deleted = true,
                    Change::Insert { .. } => {
                        entry.inserted = true;
                        entry.columns.extend(grid.given_values(row).into_iter().map(|(c, _)| c));
                    }
                }
                if touched.len() > 1 {
                    entry.with.extend(touched.iter().copied().filter(|r| *r != row));
                }
                entry.refused |= action.state == ActionState::Failed;
                match &by {
                    Some(by) => entry.agent = Some(by.clone()),
                    None => entry.mine = true,
                }
            }
        }
        let mut changed: Vec<(usize, Changed)> = order.into_iter().filter_map(|row| Some((row, rows.remove(&row)?))).collect();
        // A stable sort keeps the order made within each kind.
        changed.sort_by_key(|(_, c)| if c.deleted { 2 } else { usize::from(c.inserted) });
        changed
    }

    /// The diff table of what is open.
    pub(crate) fn render_diff(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.shows_diff() {
            return None;
        }
        let grid_entity = self.edits.grid.clone()?;
        let grid = grid_entity.read(cx).delegate();
        let changed = self.changed_rows(grid);
        let keys = grid.key_columns().to_vec();
        // The columns that change, in the table's order; the key stands first.
        // A row to delete sets none, so the first few others are shown to
        // know it by, as on the write card.
        let mut shown: BTreeSet<usize> = changed.iter().flat_map(|(_, c)| c.columns.iter().copied()).filter(|c| !keys.contains(c)).collect();
        if changed.iter().any(|(_, c)| c.deleted) {
            shown.extend((0..grid.columns().len()).filter(|c| !keys.contains(c)).take(super::agent::RECOGNISE));
        }
        let columns: Vec<usize> = shown.into_iter().collect();
        let name = |c: usize| SharedString::from(grid.column_name(c).unwrap_or_default().to_string());
        let mut names = vec![SharedString::from(keys.iter().map(|&k| name(k).to_string()).collect::<Vec<_>>().join(", "))];
        names.extend(columns.iter().map(|&c| name(c)));
        let by_agents = changed.iter().any(|(_, c)| c.agent.is_some());
        let shared = |v: Option<String>| v.map(|v| SharedString::from(jnana_db::stand_in_words(&v).to_string()));
        let mut table = DiffTable::new("edit-diff", names);
        for (row, change) in &changed {
            let row = *row;
            let kind = match () {
                _ if change.deleted => DiffKind::Delete,
                _ if change.inserted => DiffKind::Insert,
                _ => DiffKind::Edit,
            };
            let new_row = grid.is_new(row);
            let key_said: Vec<Option<String>> = keys
                .iter()
                .map(|&k| if new_row { grid.cell(row, k).map(str::to_string) } else { grid.committed_value(row, k) })
                .collect();
            let key = match key_said.iter().all(Option::is_none) {
                true if new_row => DiffCell::Default,
                _ => DiffCell::Same(Some(
                    key_said.into_iter().map(|v| v.map_or_else(|| "NULL".into(), |v| jnana_db::stand_in_words(&v).to_string())).collect::<Vec<_>>().join(", ").into(),
                )),
            };
            let mut cells = vec![key];
            cells.extend(columns.iter().map(|&c| {
                let now = grid.current_value(row, c);
                match kind {
                    DiffKind::Delete => DiffCell::Same(shared(grid.committed_value(row, c))),
                    DiffKind::Insert if grid.is_given(row, c) => DiffCell::Set(shared(now)),
                    DiffKind::Insert => DiffCell::Default,
                    DiffKind::Edit if change.columns.contains(&c) => DiffCell::Edit { old: shared(grid.committed_value(row, c)), new: shared(now) },
                    DiffKind::Edit => DiffCell::Same(shared(now)),
                }
            }));
            let mut diff = DiffRow::new(kind, cells);
            if by_agents {
                diff = diff.by(match (&change.agent, change.mine) {
                    (Some(agent), false) => agent.clone(),
                    (Some(agent), true) => format!("You, {agent}"),
                    (None, _) => "You".to_string(),
                });
            }
            if change.refused {
                diff = diff.failed();
            }
            if !change.with.is_empty() {
                let more = jnana_db::fmt::count(change.with.len() as u64);
                let rows = if change.with.len() == 1 { "row" } else { "rows" };
                let what = match kind {
                    DiffKind::Delete => "delete",
                    DiffKind::Insert => "insert",
                    DiffKind::Edit => "edit",
                };
                diff = diff.undo_label(format!("Undo this {what}, and what changed {more} other {rows} with it"));
            }
            table = table.row(diff);
        }
        // A cell takes you back to it in the grid.
        let places: Vec<usize> = changed.iter().map(|(row, _)| *row).collect();
        let me = cx.entity().downgrade();
        let (undoer, undone) = (me.clone(), places.clone());
        // Nothing is undone once Commit is pressed.
        if !self.edits.journal.is_committing() {
            table = table.on_undo(move |at, _, cx| {
                if let Some(&row) = undone.get(at) {
                    _ = undoer.update(cx, |this, cx| this.undo_row(row, cx));
                }
            });
        }
        let table = table.on_cell(move |at, column, window, cx| {
            let Some(&row) = places.get(at) else { return };
            // The first column is the key.
            let column = column.checked_sub(1).and_then(|c| columns.get(c).copied());
            _ = me.update(cx, |this, cx| this.back_to(row, column, window, cx));
        });
        Some(div().w_full().p_2().child(table).into_any_element())
    }

    /// Back in the grid at data row `row` (and data column `column`).
    fn back_to(&mut self, row: usize, column: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.edits.diff = false;
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| {
                let delegate = t.delegate();
                let Some(view) = delegate.view_row(row) else { return };
                let col = column.and_then(|c| delegate.table_col(c)).unwrap_or(delegate.lead());
                t.set_selected_cell(view, col, cx);
                t.scroll_to_row(view, cx);
                ResultsGrid::show_column(t, col, cx);
                t.focus_handle(cx).focus(window, cx);
                cx.notify();
            });
        }
        cx.notify();
        self.tab_changed(cx);
    }

    /// Changes in columns the user hid, which scrolling can't reach.
    pub(super) fn hidden_edits(&self, cx: &App) -> usize {
        let Some(grid) = self.edits.grid.as_ref() else { return 0 };
        let grid = grid.read(cx).delegate();
        if grid.hidden_count() == 0 {
            return 0;
        }
        let places = grid.places();
        grid.hidden_columns().into_iter().map(|c| places.changes_in(c)).sum()
    }

    /// "n in a hidden column": the columns holding a change come back, and the
    /// grid goes to the first of them.
    pub(super) fn show_hidden_columns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| {
                let delegate = t.delegate();
                let Some((row, col)) = delegate.first_hidden_change() else { return };
                let places = delegate.places();
                ResultsGrid::relayout(t, cx, |g| g.show_columns(|c| places.changes_in(c) == 0));
                ResultsGrid::go_to(t, row, Some(col), window, cx);
            });
        }
        cx.notify();
    }
}
