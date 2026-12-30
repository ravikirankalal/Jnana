//! What the controls do with a step that ran: put the rows the server read
//! back into the grid without running the table query again, say what is not
//! as the query would show it, and keep paging from repeating or skipping
//! rows.
//!
//! Not here: sending the step (`edit_driver`), how the grid's rows change
//! (`crate::grid`), the reading back itself (`jnana_db`).

use super::edit_driver::Sent;
use super::*;
use crate::grid::SavedRowValues;
use jnana_db::AppliedEdits;

impl ResultsControls {
    /// Shows `applied` in the grid. `sent`: the plan's changes, in order.
    pub(super) fn show_applied(&mut self, sent: &[Sent], applied: AppliedEdits, cx: &mut Context<Self>) {
        let Some(grid) = self.edits.grid.clone() else { return };
        let deleted = sent.iter().filter(|s| matches!(s, Sent::Delete { .. })).count();
        let delegate = grid.read(cx).delegate();
        let columns = delegate.columns().to_vec();
        let same_columns = applied.columns.is_empty() || applied.columns.iter().eq(columns.iter().map(|c| &c.name));
        let unread = applied.unread.clone().or_else(|| (!same_columns).then(|| "the table’s columns have changed".to_string()));
        let keys = delegate.key_columns().to_vec();
        let rows: Vec<SavedRowValues> = sent
            .iter()
            .enumerate()
            .filter_map(|(change, sent)| {
                let (row, typed, inserted) = match sent {
                    Sent::Update { row, values } => (row, values, false),
                    Sent::Insert { row, values, .. } => (row, values, true),
                    Sent::Delete { .. } => return None,
                };
                let saved = applied.saved.iter().find(|s| s.change == change);
                let server = saved.and_then(|s| s.cells.clone()).filter(|_| unread.is_none());
                let missing = unread.is_none() && saved.is_some_and(|s| s.key.is_some()) && server.is_none();
                let key = saved.and_then(|s| s.key.as_ref());
                let unkeyed = inserted && key.is_none_or(|k| k.iter().any(Option::is_none));
                // Not read back: the key the server said is still the row's.
                let mut typed = typed.clone();
                if inserted && server.is_none() && let Some(key) = key {
                    for (column, value) in keys.iter().zip(key) {
                        typed.retain(|(c, _)| c != column);
                        typed.push((*column, value.clone()));
                    }
                }
                let off_filter = server.as_deref().is_some_and(|server| !self.still_matches(server, &columns));
                // A new row is under the others, wherever the sort would put it.
                let off_sort = !inserted
                    && self.applied.sorts.iter().any(|(name, _)| {
                        columns.iter().position(|c| c.name == *name).is_some_and(|c| {
                            let now = match &server {
                                Some(server) => server.get(c).and_then(|v| v.as_deref()),
                                None => typed.iter().find(|(tc, _)| *tc == c).map_or_else(|| delegate.cell(*row, c), |(_, v)| v.as_deref()),
                            };
                            // Two stand-ins are never the same value.
                            now != delegate.cell(*row, c) || now.is_some_and(jnana_db::is_stand_in)
                        })
                    });
                Some(SavedRowValues { row: *row, typed, server, missing, off_filter, off_sort, unkeyed })
            })
            .collect();
        if unread.is_some() {
            self.unread = unread.map(SharedString::from);
        }
        // Whether the server holds more was settled by the fetch.
        if let Some(shown) = self.shown.as_mut() {
            shown.paged = true;
        }
        grid.update(cx, |t, cx| {
            t.delegate_mut().count_deleted(deleted);
            ResultsGrid::apply_saved(t, rows, keys, cx);
        });
        self.sync_find_label(cx);
    }

    /// Whether a row as the server has it passes the filters its grid was
    /// fetched with.
    fn still_matches(&self, row: &[Option<Box<str>>], columns: &[Column]) -> bool {
        // Nothing can be told of a stand-in, so it isn't said to have left.
        let test = |f: &Filter| {
            columns.iter().position(|c| c.name == f.column).is_none_or(|c| {
                let value = row.get(c).and_then(|v| v.as_deref());
                value.is_some_and(jnana_db::is_stand_in) || local_match(f, value)
            })
        };
        let filters = &self.applied.filters;
        if filters.is_empty() {
            true
        } else if self.applied.any {
            filters.iter().any(test)
        } else {
            filters.iter().all(test)
        }
    }

    /// What the line under the rows says after an edit, when something is not
    /// as the query would show it.
    pub(super) fn saved_words(&self, cx: &App) -> Option<String> {
        let mut said = Vec::new();
        if let Some(why) = &self.unread {
            said.push(format!("Run, but not read back, so the rows show what you typed: {why}"));
        }
        said.extend(self.grid().and_then(|g| g.read(cx).delegate().saved_note()));
        // MySQL's repeatable read: others' commits since aren't seen.
        if let Some(at) = self.edits.as_of.as_ref().filter(|_| self.edits.txn.is_some() && self.table.as_ref().is_some_and(|t| t.engine == Engine::MySql)) {
            said.push(format!("Rows as of {at}, your changes included"));
        }
        (!said.is_empty()).then(|| said.join(" · "))
    }
}
