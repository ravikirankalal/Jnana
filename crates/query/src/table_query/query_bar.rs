//! What the table query bar and the grid's header and cell menus do to the
//! query: sort, filter (value, popover, remove, Clear all), group, Limit, run
//! the table query, find in results, and the local filter of fetched rows in
//! a regular tab.
//!
//! Not here: drawing the bar (`render`), the filter popover's rows
//! (`filter_panel`), the grid's own state ([`crate::grid`]).

use super::*;

/// Whether `value` passes `filter`, for sorting and filtering fetched rows
/// in a regular tab: numbers and dates compare as such, text matches are
/// case-insensitive for the LIKE operators, NULL matches only the null
/// operators.
pub(crate) fn local_match(filter: &Filter, value: Option<&str>) -> bool {
    let kind = ValueKind::from_type_name(&filter.type_name);
    let cmp = |v: &str, other: &str| compare_cells(Some(v), Some(other), kind);
    let lower = |s: &str| s.to_lowercase();
    match (filter.op, value) {
        (FilterOp::IsNull, v) => v.is_none(),
        (FilterOp::IsNotNull, v) => v.is_some(),
        (_, None) => false,
        (FilterOp::Eq, Some(v)) => cmp(v, &filter.value).is_eq(),
        (FilterOp::Ne, Some(v)) => !cmp(v, &filter.value).is_eq(),
        (FilterOp::Gt, Some(v)) => cmp(v, &filter.value).is_gt(),
        (FilterOp::Lt, Some(v)) => cmp(v, &filter.value).is_lt(),
        (FilterOp::Ge, Some(v)) => cmp(v, &filter.value).is_ge(),
        (FilterOp::Le, Some(v)) => cmp(v, &filter.value).is_le(),
        (FilterOp::Between, Some(v)) => cmp(v, &filter.value).is_ge() && cmp(v, &filter.value2).is_le(),
        (FilterOp::Contains, Some(v)) => lower(v).contains(&lower(&filter.value)),
        (FilterOp::NotContains, Some(v)) => !lower(v).contains(&lower(&filter.value)),
        (FilterOp::StartsWith, Some(v)) => lower(v).starts_with(&lower(&filter.value)),
        (FilterOp::EndsWith, Some(v)) => lower(v).ends_with(&lower(&filter.value)),
        (FilterOp::IsTrue, Some(v)) => matches!(v.to_ascii_lowercase().as_str(), "true" | "t" | "1"),
        (FilterOp::IsFalse, Some(v)) => matches!(v.to_ascii_lowercase().as_str(), "false" | "f" | "0"),
    }
}

/// A cell that only stands in for its value can't be compared with: said, and
/// no filter is made.
fn refused_as_filter(col: &Column, value: Option<&str>, window: &mut Window, cx: &mut App) -> bool {
    if !crate::formats::unshown(col, value) {
        return false;
    }
    let words = format!("{} holds a value Jnana can't show in full, so it can't be used as a filter.", col.name);
    window.push_notification(gpui_kit::component::notification::Notification::warning(words), cx);
    true
}

impl ResultsControls {
    /// The grid's header and menus: sort, filter.
    pub(super) fn on_grid_request(&mut self, request: GridRequest, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid) = self.grid() else { return };
        let column = |c: usize, cx: &App| grid.read(cx).delegate().columns().get(c).cloned();
        match request {
            GridRequest::CycleSort(c) => {
                let Some(col) = column(c, cx) else { return };
                let next = match self.query.sort_of(&col.name) {
                    None => Some(false),
                    Some(false) => Some(true),
                    Some(true) => None,
                };
                self.query.set_sort(&col.name, next);
                self.query_changed(window, cx);
            }
            GridRequest::Sort(c, desc) => {
                let Some(col) = column(c, cx) else { return };
                self.query.set_sort(&col.name, desc);
                self.query_changed(window, cx);
            }
            GridRequest::Filter(c) => self.open_filters(column(c, cx).map(|col| col.name), window, cx),
            GridRequest::FilterValue { column: c, value, exclude } => {
                let Some(col) = column(c, cx) else { return };
                self.filter_by_value(&col, value, exclude, window, cx);
            }
            GridRequest::ClearFilters => {
                self.query.filters.clear();
                self.query_changed(window, cx);
            }
            GridRequest::Group(c) => {
                self.query.group = match c {
                    Some(c) => match column(c, cx) {
                        Some(col) => Some(col.name),
                        None => return,
                    },
                    None => None,
                };
                self.query_changed(window, cx);
            }
            GridRequest::OpenColumnMenu { column: c, at } => self.open_column_menu(c, at, window, cx),
            GridRequest::UndoDelete { row } => _ = self.undo_delete(row, cx),
            // A group's rows: the grouping goes, its value becomes a filter.
            GridRequest::OpenGroup { column: c, value } => {
                let Some(col) = column(c, cx) else { return };
                if refused_as_filter(&col, value.as_deref(), window, cx) {
                    return;
                }
                self.query.group = None;
                let filter = match value {
                    None => Filter::new(&col.name, &col.type_name, FilterOp::IsNull, ""),
                    Some(v) => Filter::new(&col.name, &col.type_name, FilterOp::Eq, v),
                };
                self.query.filters.push(filter);
                self.query_changed(window, cx);
            }
        }
    }

    /// "Filter by this value" / "Exclude this value".
    pub fn filter_by_value(&mut self, col: &Column, value: Option<String>, exclude: bool, window: &mut Window, cx: &mut Context<Self>) {
        if refused_as_filter(col, value.as_deref(), window, cx) {
            return;
        }
        let filter = match value {
            None => Filter::new(&col.name, &col.type_name, if exclude { FilterOp::IsNotNull } else { FilterOp::IsNull }, ""),
            Some(v) => Filter::new(&col.name, &col.type_name, if exclude { FilterOp::Ne } else { FilterOp::Eq }, v),
        };
        self.query.filters.push(filter);
        self.query_changed(window, cx);
    }

    /// The query changed: a table tab runs it again, a regular tab filters
    /// and sorts what it fetched.
    pub(super) fn query_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.table {
            // Open changes are kept: they follow their rows (`edit_reread`).
            Some(_) => {
                // Not the query an agent just set: the user's own change.
                let yours = self.agent_set.as_ref() != Some(&self.query);
                if yours {
                    jnana_connections::acts::by_user(self.tab.entity_id(), jnana_connections::acts::Did::Queried, cx);
                }
                self.count_query_use(cx);
                self.run_table_for(yours, window, cx);
            }
            None => {
                let local = Some(self.query.clone());
                if let Some(grid) = self.grid() {
                    grid.update(cx, |t, cx| {
                        t.delegate_mut().query_locally(local, cx);
                        cx.notify();
                    });
                }
            }
        }
        cx.notify();
    }

    /// Hands the table query to the tab and runs it (deferred: this may be
    /// called while the tab itself is being updated). The tab gets the query
    /// even when it refuses to run it (paging, an open question, a run), so
    /// that ⌘↵, Copy SQL and Open as query are about the query shown; it says
    /// itself when it sends it ([`Self::table_run_sent`]).
    pub fn run_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_table_for(true, window, cx);
    }

    /// [`Self::run_table`], saying whether you asked or an agent did.
    pub(super) fn run_table_for(&mut self, yours: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = self.table_sql(cx) else { return };
        self.note_composed(&sql);
        let tab = self.tab.clone();
        let me = cx.entity_id();
        cx.notify();
        window.defer(cx, move |window, cx| {
            _ = tab.update(cx, |tab, cx| {
                // The tab went to another table of its trail: this query is
                // not the one to run there.
                if tab.results_controls().entity_id() != me {
                    return;
                }
                tab.set_table_query_sql(sql, cx);
                tab.run_table_as(Some(yours), window, cx);
            });
        });
    }

    // -----------------------------------------------------------------------
    // Find
    // -----------------------------------------------------------------------

    /// ⌘F in the grid: opens find (or selects its text again).
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.update(cx, |f, cx| f.open(window, cx));
    }

    pub(super) fn on_find_event(&mut self, _: &Entity<FindBar>, event: &FindEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid) = self.grid() else {
            // Closed while the rows load: the keyboard is the tab's again,
            // and goes on to the rows with them.
            if *event == FindEvent::Closed
                && let Some(tab) = self.tab.upgrade()
            {
                gpui_kit::Focusable::focus_handle(tab.read(cx), cx).focus(window, cx);
                cx.notify();
            }
            return;
        };
        match event {
            FindEvent::Changed(query) => {
                let query = query.clone();
                let at = grid.update(cx, |t, cx| {
                    t.delegate_mut().search(Some(&query), cx);
                    cx.notify();
                    t.delegate().find_current()
                });
                if let Some(at) = at {
                    reveal(&grid, at, cx);
                }
            }
            FindEvent::Next | FindEvent::Previous => {
                let forward = *event == FindEvent::Next;
                if let Some(at) = grid.update(cx, |t, _| t.delegate_mut().find_step(forward)) {
                    reveal(&grid, at, cx);
                }
            }
            FindEvent::Closed => {
                grid.update(cx, |t, cx| {
                    t.delegate_mut().set_find(None);
                    cx.notify();
                });
                grid.read(cx).focus_handle(cx).focus(window, cx);
            }
        }
        self.sync_find_label(cx);
        cx.notify();
    }

    pub(super) fn sync_find_label(&mut self, cx: &mut Context<Self>) {
        let label = self.grid().and_then(|g| g.read(cx).delegate().find_matches().and_then(|m| m.label()));
        self.find.update(cx, |f, cx| f.set_label(label, cx));
    }

    // -----------------------------------------------------------------------
    // The filter popover
    // -----------------------------------------------------------------------

    /// Opens the filter popover with the current conditions, plus a new one on
    /// `column` when given.
    pub fn open_filters(&mut self, column: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let filters = self.query.filters.clone();
        let any = self.query.any;
        self.filters.update(cx, |panel, cx| panel.load(&filters, any, column.as_deref(), window, cx));
        self.filters_open = true;
        cx.notify();
    }

    pub(super) fn close_filters(&mut self, cx: &mut Context<Self>) {
        self.filters_open = false;
        cx.notify();
    }

    pub(super) fn remove_filter(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.query.filters.len() {
            self.query.filters.remove(ix);
            self.query_changed(window, cx);
        }
    }

    /// The automation driver's click on "Clear all".
    #[cfg(debug_assertions)]
    pub fn press_clear_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_all(window, cx);
    }

    pub(super) fn clear_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.query_changed(window, cx);
    }

    pub(super) fn set_limit(&mut self, limit: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if self.query.limit != limit {
            self.query.limit = limit;
            self.query_changed(window, cx);
        }
    }

    /// The cell menu's filter items for a fetched cell (Filter by this
    /// value, Exclude this value), and Set to NULL in edit mode.
    pub fn cell_menu(
        controls: WeakEntity<Self>,
        menu: PopupMenu,
        column: Option<Column>,
        value: Option<String>,
    ) -> PopupMenu {
        let Some(column) = column else { return menu };
        let by = controls.clone();
        let (col_by, value_by) = (column.clone(), value.clone());
        let mut menu = menu
            .item(PopupMenuItem::new("Filter by this value").on_click(move |_, window, cx| {
                _ = by.update(cx, |this, cx| this.filter_by_value(&col_by, value_by.clone(), false, window, cx));
            }))
            .item(PopupMenuItem::new("Exclude this value").on_click(move |_, window, cx| {
                _ = controls.update(cx, |this, cx| this.filter_by_value(&column, value.clone(), true, window, cx));
            }));
        menu = menu.separator();
        menu
    }
}
