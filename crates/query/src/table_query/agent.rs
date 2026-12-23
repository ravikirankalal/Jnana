//! An agent in a table tab (phase 9c, board "The agent in a table tab"): it
//! uses the tab's own filter, sort and limit, marks rows with a note, and
//! edits cells in edit mode. Its edits wait as unsaved changes, like the
//! user's, and are written only when the user applies them in Review.

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{AnyElement, App, Context, FontWeight, IntoElement as _, ParentElement as _, Styled as _, Window, div, rems};
use jnana_db::sql::{Filter, FilterOp};

use super::{EditAvailability, ResultsControls};
use crate::grid::Fetch;

/// One filter, as an agent gives it.
#[derive(Debug, Clone)]
pub struct AgentFilter {
    pub column: String,
    pub op: FilterOp,
    pub value: String,
    pub value2: String,
}

/// The rows a table tab shows, for an agent.
#[derive(Debug, Clone)]
pub struct TableRows {
    pub columns: Vec<String>,
    /// Each column's type, as the server names it.
    pub types: Vec<String>,
    /// The primary key's columns (empty until the edit check has read
    /// them, and for a table without one).
    pub keys: Vec<String>,
    /// Per column: NOT NULL (all false until the edit check has read them).
    pub not_null: Vec<bool>,
    /// View rows, in the order shown, with unsaved edits applied; `None`
    /// is NULL.
    pub rows: Vec<Vec<Option<String>>>,
    /// Per row in `rows`: it has unsaved changes (edited or marked for
    /// deletion).
    pub pending: Vec<bool>,
    /// Rows shown in all (more than `rows` when cut).
    pub shown: usize,
    /// The server had more than the limit fetched.
    pub truncated: bool,
    /// Rows are still arriving: these are the ones that have.
    pub still_loading: bool,
    /// The load was stopped part-way: these are only the rows that had come.
    pub stopped_early: bool,
    /// What the empty state says when no rows show.
    pub empty: Option<String>,
}

/// What an unsaved change does to a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingKind {
    /// A cell of a fetched row was edited.
    Update,
    /// A fetched row is marked for deletion (`column` is `None`).
    Delete,
    /// A new row's value (`row` is past the fetched rows; `old` is `None`).
    Insert,
}

/// One unsaved change in the grid, for an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingChange {
    pub kind: PendingKind,
    /// The view row (0-based, as `agent_rows` numbers them); new rows
    /// follow the shown ones. `None` for a deleted row that the local
    /// filter hides.
    pub row: Option<usize>,
    /// The column; `None` for a deleted row.
    pub column: Option<String>,
    /// The value fetched (`None` is NULL).
    pub old: Option<String>,
    /// The value that would be written (`None` is NULL).
    pub new: Option<String>,
}

/// The refusal of NULL in a NOT NULL column: "email is NOT NULL".
pub fn not_null_error(column: &str) -> String {
    format!("{column} is NOT NULL")
}

/// A filter operator from a word ("=", "contains", "is_null"…).
pub fn filter_op(word: &str) -> Option<FilterOp> {
    Some(match word.trim().to_lowercase().replace([' ', '-'], "_").as_str() {
        "=" | "==" | "eq" => FilterOp::Eq,
        "!=" | "<>" | "ne" => FilterOp::Ne,
        ">" | "gt" => FilterOp::Gt,
        "<" | "lt" => FilterOp::Lt,
        ">=" | "ge" => FilterOp::Ge,
        "<=" | "le" => FilterOp::Le,
        "between" => FilterOp::Between,
        "contains" => FilterOp::Contains,
        "not_contains" => FilterOp::NotContains,
        "starts_with" => FilterOp::StartsWith,
        "ends_with" => FilterOp::EndsWith,
        "is_true" => FilterOp::IsTrue,
        "is_false" => FilterOp::IsFalse,
        "is_null" => FilterOp::IsNull,
        "is_not_null" => FilterOp::IsNotNull,
        _ => return None,
    })
}

impl ResultsControls {
    /// Sets the table query (filters, sorts, limit) and runs it, as the
    /// filter popover and the header's sort do. `None` keeps that part.
    pub fn agent_query(
        &mut self,
        filters: Option<(Vec<AgentFilter>, bool)>,
        sorts: Option<Vec<(String, bool)>>,
        limit: Option<Option<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.table.is_none() {
            return Err("not a table tab".into());
        }
        // Running the query again replaces the grid and with it any unsaved
        // edits: never behind the user's back.
        let pending = self.pending_changes(cx);
        if pending > 0 {
            return Err(format!(
                "{} unsaved {} in the grid; ask the user to apply them in Review or discard them first",
                pending,
                if pending == 1 { "change" } else { "changes" }
            ));
        }
        let types: Vec<(String, String)> = self
            .grid()
            .map(|g| g.read(cx).delegate().columns().iter().map(|c| (c.name.clone(), c.type_name.clone())).collect())
            .unwrap_or_default();
        let type_of = |c: &str| types.iter().find(|(n, _)| n.eq_ignore_ascii_case(c)).map(|(_, t)| t.clone());
        if let Some((filters, any)) = filters {
            let mut built = Vec::new();
            for f in filters {
                let ty = type_of(&f.column).ok_or_else(|| format!("no column {} in the table", f.column))?;
                let mut filter = Filter::new(f.column, ty, f.op, f.value);
                filter.value2 = f.value2;
                built.push(filter);
            }
            self.query.filters = built;
            self.query.any = any;
        }
        if let Some(sorts) = sorts {
            if let Some((bad, _)) = sorts.iter().find(|(c, _)| type_of(c).is_none()) {
                return Err(format!("no column {bad} in the table"));
            }
            self.query.sorts = sorts;
        }
        if let Some(limit) = limit {
            self.query.limit = limit;
        }
        self.agent_note = None;
        self.agent_set = Some(self.query.clone());
        self.query_changed(window, cx);
        Ok(())
    }

    /// Whether the bar's pills are the agent's (17l): it set the table
    /// query and the user hasn't changed it since.
    pub fn agent_pills(&self) -> bool {
        self.agent_set.as_ref().is_some_and(|q| *q == self.query && q.is_refined())
    }

    /// Whether the grid shows the table query's rows (not the user's own
    /// statement's), so the agent can filter, mark and edit them.
    pub fn agent_ready(&self) -> bool {
        self.shown.as_ref().is_some_and(|s| s.from_table && s.table.upgrade().is_some())
    }

    /// Shows the table's rows again (⌘0).
    pub fn agent_show_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_table(window, cx);
    }

    /// Whether the check that the table can be edited is still running.
    pub fn agent_edit_check_pending(&self) -> bool {
        matches!(self.meta, super::TableMeta::Unknown | super::TableMeta::Loading)
    }

    /// The rows on show, at most `max`.
    pub fn agent_rows(&self, max: usize, cx: &App) -> Option<TableRows> {
        let grid = self.grid()?;
        let g = grid.read(cx).delegate();
        let columns: Vec<String> = g.columns().iter().map(|c| c.name.clone()).collect();
        let types: Vec<String> = g.columns().iter().map(|c| c.type_name.clone()).collect();
        let (keys, not_null_names) = match &self.meta {
            super::TableMeta::Ready { keys, not_null, .. } => (keys.clone(), not_null.clone()),
            _ => (Vec::new(), Vec::new()),
        };
        let not_null = columns.iter().map(|c| not_null_names.iter().any(|n| n.eq_ignore_ascii_case(c))).collect();
        let shown = g.row_count();
        let n = shown.min(max);
        let rows = (0..n).map(|r| (0..columns.len()).map(|c| g.shown_value(r, c)).collect()).collect();
        let pending = (0..n)
            .map(|r| g.data_row(r).zip(g.edit_session()).is_some_and(|(d, s)| s.row_changed(d)))
            .collect();
        let empty = (shown == 0).then(|| g.empty_text().title);
        // Live QA (12 Dec): a table tab showing 100 of 250 rows said
        // truncated: false. The grid's flag is only the row cap; the limit
        // leaving more to page through is the paging line's.
        let still_loading = g.fetch() == Fetch::Arriving || self.is_paging();
        let stopped_early = g.fetch() == Fetch::Stopped;
        let truncated = g.truncated() || still_loading || self.shows_paging();
        Some(TableRows { columns, types, keys, not_null, rows, pending, shown, truncated, still_loading, stopped_early, empty })
    }

    /// Every unsaved change in the grid: edited cells (old and new value),
    /// rows marked for deletion and new rows' values. Empty outside edit
    /// mode.
    pub fn agent_pending_changes(&self, cx: &App) -> Vec<PendingChange> {
        let Some(grid) = self.grid() else { return Vec::new() };
        let g = grid.read(cx).delegate();
        let Some(session) = g.edit_session() else { return Vec::new() };
        let name = |c: usize| g.columns().get(c).map(|col| col.name.clone());
        let mut out = Vec::new();
        for (row, c, new) in session.edited_cells() {
            if session.is_deleted(row) {
                continue;
            }
            out.push(PendingChange {
                kind: PendingKind::Update,
                row: g.view_row(row),
                column: name(c),
                old: g.cell(row, c).map(str::to_string),
                new: new.clone(),
            });
        }
        for row in session.deleted_rows() {
            out.push(PendingChange { kind: PendingKind::Delete, row: g.view_row(row), column: None, old: None, new: None });
        }
        let first_new = g.row_count();
        for ix in 0..session.new_rows() {
            for (c, value) in session.new_row_values(ix) {
                out.push(PendingChange { kind: PendingKind::Insert, row: Some(first_new + ix), column: name(c), old: None, new: value.clone() });
            }
        }
        out
    }

    /// How the last Review ended (see [`crate::ReviewOutcome`]).
    pub fn agent_last_review(&self) -> Option<crate::ReviewOutcome> {
        self.last_review().cloned()
    }

    /// The agent `old` was renamed `new`: its note under the grid says so.
    pub fn rename_agent_note(&mut self, old: &str, new: &str, cx: &mut Context<Self>) {
        if let Some((by, _)) = self.agent_note.as_mut().filter(|(by, _)| by == old) {
            *by = new.to_string();
            cx.notify();
        }
    }

    /// Marks shown rows (0-based) and puts a note under the grid; empty
    /// rows and no note clear them.
    pub fn agent_mark(&mut self, rows: &[usize], note: Option<(String, String)>, cx: &mut Context<Self>) -> Result<(), String> {
        let grid = self.grid().ok_or("the tab shows no rows yet")?;
        let shown = grid.read(cx).delegate().row_count();
        if let Some(bad) = rows.iter().find(|r| **r >= shown) {
            return Err(format!("the tab shows {shown} rows; row {bad} is past them (rows are 0-based)"));
        }
        grid.update(cx, |t, cx| {
            t.delegate_mut().set_marked(rows);
            if let Some(first) = rows.first() {
                t.scroll_to_row(*first, cx);
            }
            cx.notify();
        });
        self.agent_note = note;
        cx.notify();
        Ok(())
    }

    /// Sets cells (shown row, column, value; `None` is NULL) as unsaved
    /// edits, turning edit mode on. The count of changes waiting.
    pub fn agent_edit(&mut self, cells: Vec<(usize, String, Option<String>)>, window: &mut Window, cx: &mut Context<Self>) -> Result<usize, String> {
        match self.edit_availability(cx) {
            EditAvailability::Enabled => {}
            EditAvailability::Disabled(why) | EditAvailability::FromQuery(why) => return Err(why.to_string()),
            EditAvailability::Hidden => return Err("not a table tab".into()),
        }
        if !self.editing {
            self.editing = true;
            self.start_editing(window, cx);
        }
        let grid = self.grid().ok_or("the tab shows no rows yet")?;
        let shown = grid.read(cx).delegate().row_count();
        let columns: Vec<String> = grid.read(cx).delegate().columns().iter().map(|c| c.name.clone()).collect();
        let not_null: Vec<String> = match &self.meta {
            super::TableMeta::Ready { not_null, .. } => not_null.clone(),
            _ => Vec::new(),
        };
        let mut resolved = Vec::new();
        for (row, column, value) in cells {
            if row >= shown {
                return Err(format!("the tab shows {shown} rows; row {row} is past them (rows are 0-based)"));
            }
            let c = columns.iter().position(|n| n.eq_ignore_ascii_case(&column)).ok_or_else(|| format!("no column {column} in the table"))?;
            if grid.read(cx).delegate().is_locked_row(row) {
                return Err(format!("row {row} was saved but its key or values aren't known: run the table query before editing it"));
            }
            if value.is_none() && not_null.iter().any(|n| n.eq_ignore_ascii_case(&columns[c])) {
                return Err(not_null_error(&columns[c]));
            }
            resolved.push((row, c, value));
        }
        grid.update(cx, |t, cx| {
            for (row, c, value) in resolved {
                t.delegate_mut().set_agent_cell_value(row, c, value);
            }
            cx.notify();
        });
        cx.notify();
        Ok(self.pending_changes(cx))
    }

    /// Unsaved changes in the grid.
    pub fn agent_pending(&self, cx: &App) -> usize {
        self.pending_changes(cx)
    }

    /// Opens Review for the user, who applies the changes (or not).
    pub fn agent_review(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if self.pending_changes(cx) == 0 {
            return Err("there are no unsaved changes to review".into());
        }
        self.review(window, cx);
        Ok(())
    }

    pub(super) fn render_agent_note(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (by, note) = self.agent_note.as_ref()?;
        let theme = cx.theme();
        Some(
            h_flex()
                .flex_none()
                .items_start()
                .gap(rems(0.375))
                .mx_3()
                .my_1p5()
                .px_3()
                .py_1()
                .rounded(theme.radius)
                .bg(jnana_ui::Tone::Agent.faint(cx))
                .text_size(rems(0.8))
                .child(
                    h_flex()
                        .flex_none()
                        .gap(rems(0.25))
                        .items_center()
                        .text_color(theme.primary)
                        .font_weight(FontWeight::SEMIBOLD)
                        // The agent's mark opens its AgentDetails, as in Activity.
                        .child(jnana_ui::agent_details("table-agent-note-details", by, cx).trigger(jnana_ui::AgentTrigger::Mark))
                        .child(by.clone()),
                )
                .child(div().min_w_0().child(note.clone()))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::filter_op;
    use jnana_db::sql::FilterOp;

    #[test]
    fn filter_words() {
        assert_eq!(filter_op(">="), Some(FilterOp::Ge));
        assert_eq!(filter_op("is null"), Some(FilterOp::IsNull));
        assert_eq!(filter_op("starts-with"), Some(FilterOp::StartsWith));
        assert_eq!(filter_op("like"), None);
    }
}
