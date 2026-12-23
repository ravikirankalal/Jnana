//! What a table tab is, from the outside (phase 22): opening one tied to a
//! table, its kept filters / sorts / limit, its table query and running it
//! (⌘0), when it first runs, and the controls around its grid.
//!
//! Not here: how a table tab is drawn ([`super::table_tab`]), the table
//! query bar itself (`crate::table_query`), running statements
//! ([`super::run`]).

use super::*;

impl QueryTab {
    /// A table tab on `connection`, tied to `target` for its whole life. Its
    /// table query runs at once (the grid's table query bar shows it). It has
    /// no editor (phase 22): the table's script, if any, stays in Scripts.
    pub fn new_table(connection: Uuid, target: TableTarget, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(Some(connection), String::new(), false, window, cx);
        this.make_table_tab(connection, target, cx);
        this.title = this.compute_title(cx);
        this.queue_table_run(window, cx);
        this
    }

    /// Runs the table query once the current update is done.
    pub(super) fn queue_table_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.table_run_queued = true;
        cx.defer_in(window, |this, window, cx| {
            this.table_run_queued = false;
            this.run_table_query(window, cx);
        });
    }

    /// A table tab's filters, sorts, limit and bar view, for the session to
    /// keep (14l); `None` for a regular query tab.
    pub fn table_state(&self, cx: &App) -> Option<crate::table_state::TableState> {
        self.table.as_ref()?;
        self.results_ui.read(cx).table_state()
    }

    /// Puts a kept [`crate::table_state::TableState`] back on a table tab and
    /// runs its table query once: a run that is already queued (a new tab's
    /// first run) or waits for the tab to be shown (a restored tab) picks the
    /// new query up instead of running twice. Nothing in a regular tab. A
    /// table query already running is not interrupted (as with any bar
    /// change while it runs); ⌘0 runs the restored query.
    pub fn set_table_state(&mut self, state: crate::table_state::TableState, window: &mut Window, cx: &mut Context<Self>) {
        if self.table.is_none() {
            return;
        }
        let Some(sql) = self.results_ui.update(cx, |c, cx| c.apply_table_state(&state, cx)) else { return };
        self.set_table_query_sql(sql, cx);
        if !self.table_run_queued && !self.run_when_shown {
            self.run_table_query(window, cx);
        }
    }

    /// The table a table tab is tied to; `None` for a regular query tab.
    pub fn table_target(&self) -> Option<&TableTarget> {
        self.table.as_ref().map(|t| &t.target)
    }

    pub fn is_table_tab(&self) -> bool {
        self.table.is_some()
    }

    /// A table tab's table query: what ⌘0 runs.
    pub fn table_query_sql(&self) -> Option<SharedString> {
        self.table.as_ref().map(|t| t.sql.clone())
    }

    /// Sets the SQL ⌘0 runs (the grid's table query bar, after a filter,
    /// sort or limit changed). Nothing in a regular tab.
    /// This crate's alone: a table tab's run reads this without the read-only
    /// transaction, so it only ever holds SQL composed from the table query.
    pub(crate) fn set_table_query_sql(&mut self, sql: impl Into<SharedString>, cx: &mut Context<Self>) {
        if let Some(table) = self.table.as_mut() {
            table.sql = sql.into();
            cx.notify();
        }
    }

    /// The table query is no longer in the editor, so it never has the
    /// cursor. Kept for callers of the phase 1 read-only line.
    #[doc(hidden)]
    pub fn is_table_query_active(&self) -> bool {
        false
    }

    /// The table the tab is about: a table tab's own table (schema-qualified),
    /// else the first one its SQL names, as written (possibly quoted).
    pub fn table(&self, cx: &App) -> Option<String> {
        if let Some(target) = self.table_target() {
            return Some(format!("{}.{}", target.schema(), target.name()));
        }
        crate::logic::first_table_name(&self.editor.read(cx).value())
    }

    /// Runs a table tab's table query (⌘0, and the hook the grid's table
    /// query bar calls); nothing in a regular tab.
    pub fn run_table_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.table.is_none() || self.run_when_shown {
            return;
        }
        // Nothing runs behind an open question (⌘↵ and ⌘0 reach here in a
        // table tab): a gate's yes or no, a stopped run's Continue, an
        // agent's delete card, a run waiting for a connection or a reconnect.
        if self.running.is_some()
            || self.is_paging(cx)
            || self.confirming.is_some()
            || self.confirm_stop.is_some()
            || self.delete_ask.is_some()
            || self.waiting.is_some()
            || self.awaiting_reconnect.is_some()
        {
            return;
        }
        // The new rows replace the grid: unsaved edits are never dropped
        // silently (⌘0, Show table, the statements list, an agent).
        if self.results_ui.read(cx).has_pending_changes(cx) {
            let tab = cx.entity().downgrade();
            self.results_ui.update(cx, |c, cx| {
                c.confirm_discard(
                    move |_, window, cx| {
                        let tab = tab.clone();
                        window.defer(cx, move |window, cx| {
                            _ = tab.update(cx, |tab, cx| tab.start(RunKind::Table, window, cx));
                        });
                    },
                    window,
                    cx,
                )
            });
            return;
        }
        self.start(RunKind::Table, window, cx);
    }

    /// Makes a table tab run its table query only when it is first shown
    /// (the window restores many at launch; each would read the server).
    pub fn run_when_shown(&mut self) {
        self.run_when_shown = self.table.is_some();
    }

    /// Whether the table query waits for the tab to be shown.
    pub fn waits_to_be_shown(&self) -> bool {
        self.run_when_shown
    }

    /// The table query bar, find, paging and edit mode around the grid: for
    /// headless tests, the automation driver and the agents' table tools,
    /// which ship in release builds.
    pub fn results_controls(&self) -> &Entity<crate::table_query::ResultsControls> {
        &self.results_ui
    }

    /// Whether the results shown came from the table query (not from the
    /// user's own SQL), so the grid can offer to edit them.
    pub fn results_from_table_query(&self) -> bool {
        self.run_kind == Some(RunKind::Table) && !self.outputs.is_empty()
    }

    /// The file statement (1-based) whose result is shown, when it is one.
    pub fn shown_statement_number(&self) -> Option<usize> {
        self.outputs.get(self.selected_output)?.statement.map(|ix| ix + 1)
    }
}
