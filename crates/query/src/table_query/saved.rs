//! What the controls do with an applied Review: put the saved rows into the
//! grid on show without running the table query again, say what is not as the
//! query would show it, and keep paging from repeating or skipping rows.
//!
//! Not here: sending the plan (`edit_mode`), how the grid's rows change
//! (`crate::grid`), the reading back itself (`jnana_db`).

use std::collections::BTreeSet;

use super::*;
use crate::grid::SavedRowValues;
use jnana_db::{AppliedEdits, SavedRow};

impl ResultsControls {
    /// Shows `applied` in the grid the reviewed changes were made in. Call
    /// before the edit session is cleared.
    pub(super) fn show_saved(&mut self, applied: AppliedEdits, cx: &mut Context<Self>) {
        let Some((reviewed, session)) = self.reviewed.take() else { return };
        // Run again meanwhile: that grid's rows are newer than these.
        let Some(grid) = reviewed.upgrade().filter(|g| self.grid().as_ref() == Some(g)) else { return };
        // A page on its way was counted from the rows as they were.
        self.stop_page(cx);

        let delegate = grid.read(cx).delegate();
        let columns = delegate.columns().to_vec();
        let same_columns = applied.columns.is_empty() || applied.columns.iter().eq(columns.iter().map(|c| &c.name));
        let unread = applied.unread.clone().or_else(|| (!same_columns).then(|| "the table’s columns have changed".to_string()));
        let deleted: BTreeSet<usize> = session.deleted_rows().collect();
        let updated: BTreeSet<usize> = session.edited_cells().map(|(r, _, _)| r).filter(|r| !deleted.contains(r)).collect();

        // The plan's changes: updates, then deletes, then new rows.
        let found = |change: usize| applied.saved.iter().find(|s| s.change == change);
        let values = |row: Option<usize>, typed: Vec<(usize, Option<String>)>, saved: Option<&SavedRow>| {
            let key = saved.and_then(|s| s.key.clone());
            let server = saved.and_then(|s| s.cells.clone()).filter(|_| unread.is_none());
            let missing = unread.is_none() && key.is_some() && server.is_none();
            let old = |c: usize| row.and_then(|r| delegate.cell(r, c));
            let off_filter = server.as_deref().is_some_and(|server| !self.still_matches(server, &columns));
            // A new row is where it was added, not where the order has it.
            let off_sort = self.applied.sorts.iter().any(|(name, _)| {
                columns.iter().position(|c| c.name == *name).is_some_and(|c| {
                    let now = match &server {
                        Some(server) => server.get(c).and_then(|v| v.as_deref()),
                        None => typed.iter().find(|(tc, _)| *tc == c).map_or_else(|| old(c), |(_, v)| v.as_deref()),
                    };
                    row.is_none() || now != old(c)
                })
            });
            SavedRowValues { row, typed, key, server, missing, off_filter, off_sort }
        };
        let mut rows = Vec::new();
        for (i, &r) in updated.iter().enumerate() {
            let typed = session.edited_cells().filter(|(row, _, _)| *row == r).map(|(_, c, v)| (c, v.clone())).collect();
            rows.push(values(Some(r), typed, found(i)));
        }
        let first_new = updated.len() + deleted.len();
        for ix in 0..session.new_rows() {
            let typed = session.new_row_values(ix).map(|(c, v)| (c, v.clone())).collect();
            rows.push(values(None, typed, found(first_new + ix)));
        }
        self.unkeyed |= rows.iter().any(|r| r.row.is_none() && r.key.is_none());
        self.unread = unread.map(SharedString::from);
        // Whether the server holds more was settled by the fetch: the rows
        // added and deleted here don't change it.
        if let Some(shown) = self.shown.as_mut() {
            shown.paged = true;
        }
        let keys = session.key_columns().to_vec();
        let more = self.shows_paging();
        grid.update(cx, |t, cx| {
            // Every row held may be deleted with more on the server: then
            // the table is not empty.
            if more {
                t.delegate_mut().set_empty_note(None);
            }
            t.delegate_mut().cancel_edit();
            ResultsGrid::apply_saved(t, rows, &deleted, keys, cx);
        });
        self.sync_find_label(cx);
    }

    /// Whether a row as the server has it passes the filters its grid was
    /// fetched with.
    fn still_matches(&self, row: &[Option<Box<str>>], columns: &[Column]) -> bool {
        let test = |f: &Filter| {
            columns.iter().position(|c| c.name == f.column).is_none_or(|c| local_match(f, row.get(c).and_then(|v| v.as_deref())))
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

    /// What the line under the rows says after a save, when something is not
    /// as the query would show it.
    pub(super) fn saved_words(&self, cx: &App) -> Option<String> {
        let mut said = Vec::new();
        if let Some(why) = &self.unread {
            said.push(format!("Saved, but not read back, so the rows show what you typed: {why}"));
        }
        said.extend(self.grid().and_then(|g| g.read(cx).delegate().saved_note()));
        if self.unkeyed {
            said.push("A new row’s key is the server’s: Run to edit it and load more".to_string());
        }
        (!said.is_empty()).then(|| said.join(" · "))
    }
}
