//! What sits around a query tab's results grid, and what it asks of it:
//!
//! - the table query bar of a table tab: the table query as pills or as SQL,
//!   run (⌘0), Limit, "+ Filter" and its popover, Clear all; dimmed with
//!   "Showing statement N · Show table" while the grid shows your own
//!   results. Every change re-runs the table query;
//! - in a regular tab the same pills sort and filter the fetched rows only
//!   ("on N fetched rows"), shown once there is something to show;
//! - find in results, paging (Load 100 more, Load all), and edit mode with
//!   its strip, Review and Done (see [`crate::edit`]).
//!
//! [`ResultsControls`] owns that state. The query tab holds one, hands it
//! each grid it shows ([`ResultsControls::attach`]) and draws its parts;
//! the controls reach back to the tab only through its public hooks
//! (`set_table_query_sql`, `run_table_query`), always deferred so they never
//! re-enter a tab that is being updated.

use std::rc::Rc;


use gpui_kit::base::TestSupportExt as _;

use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::table::TableState;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, Focusable as _, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    WeakEntity, Window, div, prelude::FluentBuilder as _, px, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_db::sql::{Filter, FilterKind, FilterOp, LIMIT_CHOICES, TableQuery, TableRef};
use jnana_db::{Column, Engine, Gated, MetaError, MetaRequest, MetaSlot, ObjectKind, Outcome, RunRequest, ValueKind};
use jnana_ui::AppIcon;
use jnana_ui::actions::{QUERY_CONTEXT, RunTableQuery};
use jnana_ui::system::{BottomLine, Paging};
use uuid::Uuid;

use crate::edit::{self, DoneChoice, EditSession, ReviewEvent, ReviewOutcome, ReviewPanel, ReviewResult};
use crate::find::{FindBar, FindEvent};
use crate::grid::{EmptyNote, GridRequest, ResultsGrid};
use crate::logic::compare_cells;
use crate::tab::QueryTab;

mod agent;
mod column_menu;
mod views_ui;
pub use agent::{AgentFilter, PendingChange, PendingKind, TableRows, filter_op, not_null_error};

/// Why what the grid holds is not what a reader would assume (phase 23).
/// Keeping rows on screen is only safe while nothing lets them pass for
/// current ones, so each reason has to say itself on the bottom line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StaleRows {
    /// The last run failed and these are an earlier run's rows, kept rather
    /// than thrown away (q23-run-failed): `at` is when they were read.
    LastRunFailed { at: SharedString },
    /// They were read inside a transaction the server rolled back, so what
    /// they showed never became true.
    RolledBack,
    /// Read inside a transaction whose COMMIT was on the wire when the
    /// session ended (phase 23, q23-transaction-unknown): they may be true
    /// and may not. The line says exactly that rather than picking one; its
    /// wording is the user's, approved with that board.
    CommitUnknown,
}

impl StaleRows {
    /// What the count becomes: "128 rows from 15:18", or the count alone
    /// when the hint carries it all.
    pub fn count(&self, rows: &str) -> SharedString {
        match self {
            StaleRows::LastRunFailed { at } => SharedString::from(format!("{rows} from {at}")),
            // Neither carries a time: rows that were never true have no
            // moment at which they were, and rows that may still be true
            // are not helped by one.
            StaleRows::RolledBack | StaleRows::CommitUnknown => SharedString::from(rows.to_string()),
        }
    }

    /// The words after it.
    pub fn hint(&self) -> SharedString {
        match self {
            StaleRows::LastRunFailed { .. } => "this run failed".into(),
            StaleRows::RolledBack => "read in a transaction that was rolled back".into(),
            StaleRows::CommitUnknown => "read in a transaction whose COMMIT may not have landed".into(),
        }
    }
}

#[cfg(test)]
mod stale_tests {
    use super::StaleRows;

    /// Both reasons say themselves on the line: kept rows carry the time
    /// they were true, rolled-back rows say they never were.
    #[test]
    fn stale_rows_never_pass_for_current_ones() {
        let failed = StaleRows::LastRunFailed { at: "15:18".into() };
        assert_eq!(failed.count("128 rows"), "128 rows from 15:18");
        assert_eq!(failed.hint(), "this run failed");
        // A rollback needs no time: the rows were never true, so there is
        // no moment at which they were.
        assert_eq!(StaleRows::RolledBack.count("128 rows"), "128 rows");
        assert_eq!(StaleRows::RolledBack.hint(), "read in a transaction that was rolled back");
        // Nobody knows whether these became true. The line says that, and
        // does not round it to either answer.
        assert_eq!(StaleRows::CommitUnknown.count("128 rows"), "128 rows");
        assert_eq!(StaleRows::CommitUnknown.hint(), "read in a transaction whose COMMIT may not have landed");
    }
}

/// Rows "Load 100 more" fetches.
const PAGE_ROWS: usize = 100;
/// Above this many rows, "Load all" asks first.
const LOAD_ALL_CONFIRM_ROWS: u64 = 100_000;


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

/// "Stopped at the 10,000-row limit" when the fetch stopped at the row
/// limit: the rows fetched, not those a local filter shows. Nothing while the
/// paging line offers more (it says the same).
pub(crate) fn limit_note(grid: &ResultsGrid, paging: bool) -> Option<String> {
    (grid.truncated() && !paging)
        .then(|| format!("Stopped at the {}-row limit", jnana_db::fmt::count(grid.fetched_rows() as u64)))
}

/// "100", "1,000", "No limit".
fn limit_label(limit: Option<usize>) -> String {
    match limit {
        Some(n) => jnana_db::fmt::count(n as u64),
        None => "No limit".into(),
    }
}

/// What is known about the table a table tab edits.
#[derive(Debug, Clone, PartialEq, Eq)]
enum TableMeta {
    Unknown,
    Loading,
    /// `bind_types`: the catalog's base type per column name, for the
    /// placeholders of bound edits (PostgreSQL; `None` elsewhere).
    Ready { is_view: bool, keys: Vec<String>, bind_types: Vec<(String, Option<String>)>, not_null: Vec<String> },
    Failed(String),
}

/// Whether, and why not, the Edit toggle can be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditAvailability {
    /// Not a table tab: no toggle.
    Hidden,
    Disabled(SharedString),
    /// The grid shows your own results; the table query (⌘0) shows the
    /// table's (the table's name).
    FromQuery(SharedString),
    Enabled,
}

/// A table tab's table.
#[derive(Debug, Clone)]
struct TableInfo {
    engine: Engine,
    target: TableRef,
}

/// The grid on show and where it came from.
struct Shown {
    table: WeakEntity<TableState<ResultsGrid>>,
    /// From the table query (not the editor's statements).
    from_table: bool,
    /// 0-based file statement of your own results.
    statement: Option<usize>,
    sql: String,
    engine: Engine,
    /// Whether "Load 100 more" can fetch more.
    has_more: bool,
    /// More rows were loaded: `has_more` follows the last page.
    paged: bool,
    _subscription: Subscription,
}

pub struct ResultsControls {
    tab: WeakEntity<QueryTab>,
    connection: Option<Uuid>,
    table: Option<TableInfo>,
    query: TableQuery,
    /// The table query last run: what the grid on show holds (the bar goes
    /// back to it when a change waits for unsaved edits).
    applied: TableQuery,
    /// How the last Review ended.
    last_review: Option<ReviewOutcome>,
    /// The bar shows the SQL instead of pills.
    sql_mode: bool,
    meta: TableMeta,
    shown: Option<Shown>,
    /// Edit mode is on (it stays on across a re-run of the table query).
    editing: bool,
    find: Entity<FindBar>,
    filters: Entity<FilterPanel>,
    filters_open: bool,
    /// "Load 100 more" or "Load all" fetching.
    paging: Option<Task<()>>,
    review: Option<Entity<ReviewPanel>>,
    /// The last edit check was replaced in the metadata queue by another
    /// table tab's (it runs again when this tab is in front).
    meta_superseded: bool,
    /// An agent's note under the grid (phase 9c): its name and the note.
    agent_note: Option<(String, String)>,
    /// The table query as an agent last set it (17l): while the bar still
    /// shows it, its pills carry the agent's tint.
    agent_set: Option<TableQuery>,
    /// What the bar says isn't what the grid shows (a failed or cancelled
    /// load): Run carries its "not yet run" dot (phase 22, TT7). The tab
    /// sets it before each frame.
    run_pending: bool,
    /// Why the rows in the grid are not to be read as current (phase 23).
    /// The tab sets it per frame.
    stale: Option<StaleRows>,
    /// The Views list is open (Q22-5).
    views_open: bool,
    views_menu: Option<Entity<views_ui::ViewsMenu>>,
    /// Which of the table's listed views the grid shows (0: the newest).
    view_at: usize,
    /// A view being shown whose columns go on when its rows arrive.
    pending_view: Option<crate::views::TableView>,
    /// Column values computing (Q22-6), by where they are kept.
    aggregates: std::collections::HashMap<String, column_menu::RunningAggregate>,
    /// A table tab's column menu, open under a header's ⌄.
    column_menu: Option<column_menu::OpenColumnMenu>,
    _meta_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// One latest-wins slot on the metadata lane shared by every table tab's
/// edit check: tabs passed on the way are replaced in the queue before
/// they read anything.
static EDIT_CHECK_SLOT: std::sync::LazyLock<MetaSlot> = std::sync::LazyLock::new(MetaSlot::new);

impl ResultsControls {
    pub fn new(tab: WeakEntity<QueryTab>, connection: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let find = cx.new(|cx| FindBar::new(window, cx));
        let filters = cx.new(|_| FilterPanel::default());
        let subscriptions = vec![
            cx.subscribe_in(&find, window, Self::on_find_event),
            cx.subscribe_in(&filters, window, |this, _, event: &FilterPanelEvent, window, cx| match event {
                FilterPanelEvent::Apply { filters, any } => {
                    this.filters_open = false;
                    this.query.filters = filters.clone();
                    this.query.any = *any;
                    this.query_changed(window, cx);
                }
            }),
        ];
        Self {
            tab,
            connection,
            table: None,
            query: TableQuery::default(),
            applied: TableQuery::default(),
            last_review: None,
            sql_mode: false,
            meta: TableMeta::Unknown,
            shown: None,
            editing: false,
            find,
            filters,
            filters_open: false,
            paging: None,
            review: None,
            meta_superseded: false,
            agent_note: None,
            agent_set: None,
            run_pending: false,
            stale: None,
            views_open: false,
            views_menu: None,
            view_at: 0,
            pending_view: None,
            aggregates: Default::default(),
            column_menu: None,
            _meta_task: None,
            _subscriptions: subscriptions,
        }
    }

    /// When the fetch that last put rows in the grid on show completed (a
    /// run of the table query, the user's or an agent's, a refresh, Load
    /// more or Load all, or the user's own statement), in local time. Every
    /// completed fetch moves it, the same rows again included. `None`
    /// while nothing is shown or its fetch hasn't completed yet.
    pub fn loaded_at(&self, cx: &App) -> Option<chrono::DateTime<chrono::Local>> {
        let grid = self.shown.as_ref()?.table.upgrade()?;
        grid.read(cx).delegate().loaded_at()
    }

    /// A fetch into `grid` completed: its rows are as of now.
    fn fetch_completed(grid: &Entity<TableState<ResultsGrid>>, cx: &mut App) {
        grid.update(cx, |t, _| t.delegate_mut().mark_loaded(chrono::Local::now()));
    }

    /// Test hook: the grid on show gets a completed fetch of the rows it
    /// already holds (a refresh that returned the same rows).
    #[cfg(any(test, feature = "test-support"))]
    pub fn refetch_same_rows_for_test(&mut self, cx: &mut Context<Self>) {
        if let Some(grid) = self.shown.as_ref().and_then(|s| s.table.upgrade()) {
            grid.update(cx, |t, _| {
                let cells = t.delegate().cells_for_test();
                let truncated = t.delegate().truncated();
                t.delegate_mut().replace_rows(cells, truncated);
            });
            Self::fetch_completed(&grid, cx);
        }
    }

    /// Whether Run shows its "not yet run" dot (the tab's last load failed
    /// or was cancelled).
    pub fn set_run_pending(&mut self, pending: bool) {
        self.run_pending = pending;
    }

    pub fn run_pending(&self) -> bool {
        self.run_pending
    }

    /// Why the rows the grid holds are not to be read as current, `None`
    /// once they are (phase 23).
    pub fn set_stale(&mut self, why: Option<StaleRows>) {
        self.stale = why;
    }

    pub fn stale(&self) -> Option<&StaleRows> {
        self.stale.as_ref()
    }


    /// Makes these the controls of a table tab on `target`.
    pub fn set_table(&mut self, engine: Engine, schema: &str, name: &str, cx: &mut Context<Self>) {
        self.table = Some(TableInfo { engine, target: TableRef::new(schema, name) });
        self.query = TableQuery::default();
        self.applied = TableQuery::default();
        self.meta = TableMeta::Unknown;
        cx.notify();
    }



    /// The table query's SQL; `None` in a regular tab.
    pub fn table_sql(&self) -> Option<String> {
        let t = self.table.as_ref()?;
        Some(jnana_db::sql::table_query(t.engine, &t.target, &self.query))
    }

    pub fn find_bar(&self) -> &Entity<FindBar> {
        &self.find
    }

    /// The filters, sorts and limit (a table tab's table query, or a regular
    /// tab's local query bar).
    pub fn query(&self) -> &TableQuery {
        &self.query
    }

    /// A table tab's table query bar as the session keeps it (14l); `None`
    /// in a regular tab.
    pub fn table_state(&self) -> Option<crate::table_state::TableState> {
        self.table.as_ref()?;
        Some(crate::table_state::TableState::from_query(&self.query, self.sql_mode))
    }

    /// Puts a kept table query bar back, without running it (the tab runs
    /// it). The table query's SQL; `None` in a regular tab.
    pub fn apply_table_state(&mut self, state: &crate::table_state::TableState, cx: &mut Context<Self>) -> Option<String> {
        self.table.as_ref()?;
        self.query = state.to_query();
        self.applied = self.query.clone();
        self.sql_mode = state.sql_view;
        self.filters_open = false;
        cx.notify();
        self.table_sql()
    }

    /// Edit mode is on.
    pub fn is_edit_mode(&self) -> bool {
        self.editing
    }

    // -----------------------------------------------------------------------
    // The grid on show
    // -----------------------------------------------------------------------

    /// Shows `table`: the result of the table query (`from_table`) or of the
    /// editor's statement `statement` (`sql` as run). Hooks the grid's
    /// header and menu requests up, and puts back what applies to it: the
    /// local sort and filter, the server's sort, find, edit mode.
    pub fn attach(
        &mut self,
        table: &Entity<TableState<ResultsGrid>>,
        from_table: bool,
        statement: Option<usize>,
        sql: String,
        engine: Engine,
        connection: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.connection != connection {
            self.connection = connection;
            self.meta = TableMeta::Unknown;
        }
        if self.shown.as_ref().is_some_and(|s| s.table == table.downgrade()) {
            return;
        }
        let me = cx.entity().downgrade();
        // Requests come from the grid's own handlers, while its table state
        // is being updated: handle them after that update ends.
        let handler: crate::grid::RequestHandler = Rc::new(move |request, window, cx| {
            let me = me.clone();
            window.defer(cx, move |window, cx| {
                _ = me.update(cx, |this, cx| this.on_grid_request(request, window, cx));
            });
        });
        let local = (self.table.is_none() && self.query.is_refined()).then(|| self.query.clone());
        let server_sort = if from_table { self.query.sorts.first().cloned() } else { None };
        let applied = self.query.clone();
        let find = self.find.read(cx).is_open().then(|| self.find.read(cx).query(cx));
        // Why the table query's result is empty: its filters, or the table.
        let empty_note = match (&self.table, from_table) {
            (Some(t), true) if self.query.filters.is_empty() => Some(EmptyNote::EmptyTable(t.target.name.clone())),
            (Some(t), true) => Some(EmptyNote::Filtered { filters: self.query.filters.len(), table: t.target.name.clone() }),
            _ => None,
        };
        table.update(cx, |t, cx| {
            let grid = t.delegate_mut();
            grid.set_request_handler(Some(handler));
            grid.set_empty_note(empty_note);
            if let Some((name, desc)) = server_sort {
                let c = grid.column_index(&name);
                grid.set_server_sort(c.map(|c| (c, desc)));
            }
            // A table tab's header marks: each filtered column's condition.
            if grid.header_marks().is_some() && from_table {
                grid.set_header_marks(Some(marks_for(&applied, grid)));
            }
            if local.is_some() {
                grid.set_local_query(local);
            }
            grid.set_find(find.as_deref());
            cx.notify();
        });
        let has_more = if from_table {
            let fetched = table.read(cx).delegate().fetched_rows();
            self.query.limit.is_some_and(|l| fetched >= l)
        } else {
            table.read(cx).delegate().truncated()
        };
        let subscription = cx.observe(table, |this, table, cx| {
            // A streamed fetch grows the grid: keep "Load more" honest and
            // the find count current.
            let limit = this.query.limit;
            if let Some(shown) = this.shown.as_mut()
                && !shown.paged
            {
                let grid = table.read(cx).delegate();
                shown.has_more =
                    if shown.from_table { limit.is_some_and(|l| grid.fetched_rows() >= l) } else { grid.truncated() };
            }
            this.sync_find_label(cx);
            // Pinned or hidden columns: the view on show follows (Q22-5).
            if this.table.is_some() && this.shown.as_ref().is_some_and(|s| s.from_table) {
                this.on_view_columns(cx);
            }
            cx.notify();
        });
        // Columns for the filter popover: those of the table query's result,
        // or of your own result in a regular tab.
        if from_table || self.table.is_none() {
            let columns = table.read(cx).delegate().columns().to_vec();
            self.filters.update(cx, |f, _| f.columns = columns);
        }
        self.shown = Some(Shown {
            table: table.downgrade(),
            from_table,
            statement,
            sql,
            engine,
            has_more,
            paged: false,
            _subscription: subscription,
        });
        self.paging = None;
        // Your own results end edit mode (`allow_user_run` asked first).
        if !from_table {
            self.editing = false;
        }
        // The edit check runs when the tab is in front (`check_in_front`).
        if from_table {
            if self.editing {
                self.start_editing(window, cx);
            }
            // A table tab's view: recorded, with a shown view's columns.
            if self.table.is_some() {
                self.on_view_loaded(table, cx);
            }
        }
        self.sync_find_label(cx);
        cx.notify();
    }

    fn grid(&self) -> Option<Entity<TableState<ResultsGrid>>> {
        self.shown.as_ref().and_then(|s| s.table.upgrade())
    }

    /// The grid's header and menus: sort, filter.
    fn on_grid_request(&mut self, request: GridRequest, window: &mut Window, cx: &mut Context<Self>) {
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
            // A group's rows: the grouping goes, its value becomes a filter.
            GridRequest::OpenGroup { column: c, value } => {
                let Some(col) = column(c, cx) else { return };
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
        let filter = match value {
            None => Filter::new(&col.name, &col.type_name, if exclude { FilterOp::IsNotNull } else { FilterOp::IsNull }, ""),
            Some(v) => Filter::new(&col.name, &col.type_name, if exclude { FilterOp::Ne } else { FilterOp::Eq }, v),
        };
        self.query.filters.push(filter);
        self.query_changed(window, cx);
    }

    /// The query changed: a table tab runs it again, a regular tab filters
    /// and sorts what it fetched.
    fn query_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.table {
            // Unsaved grid edits are never dropped silently: the bar goes
            // back to the query on show, and the change waits for Discard.
            Some(_) if self.pending_changes(cx) > 0 => {
                let wanted = std::mem::replace(&mut self.query, self.applied.clone());
                self.confirm_discard(
                    move |this, window, cx| {
                        this.query = wanted;
                        this.run_table(window, cx);
                    },
                    window,
                    cx,
                );
            }
            Some(_) => self.run_table(window, cx),
            None => {
                let local = Some(self.query.clone());
                if let Some(grid) = self.grid() {
                    grid.update(cx, |t, cx| {
                        t.delegate_mut().set_local_query(local);
                        cx.notify();
                    });
                }
            }
        }
        cx.notify();
    }

    /// Hands the table query to the tab and runs it (deferred: this may be
    /// called while the tab itself is being updated).
    pub fn run_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sql) = self.table_sql() else { return };
        self.applied = self.query.clone();
        let tab = self.tab.clone();
        window.defer(cx, move |window, cx| {
            _ = tab.update(cx, |tab, cx| {
                tab.set_table_query_sql(sql, cx);
                tab.run_table_query(window, cx);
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

    fn on_find_event(&mut self, _: &Entity<FindBar>, event: &FindEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid) = self.grid() else { return };
        match event {
            FindEvent::Changed(query) => {
                let query = query.clone();
                let at = grid.update(cx, |t, cx| {
                    t.delegate_mut().set_find(Some(&query));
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

    fn sync_find_label(&mut self, cx: &mut Context<Self>) {
        let label = self.grid().and_then(|g| g.read(cx).delegate().find_matches().and_then(|m| m.label()));
        self.find.update(cx, |f, cx| f.set_label(label, cx));
    }

    // -----------------------------------------------------------------------
    // The filter popover
    // -----------------------------------------------------------------------

    /// Opens "+ Filter" with the current conditions, plus a new one on
    /// `column` when given.
    pub fn open_filters(&mut self, column: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let filters = self.query.filters.clone();
        let any = self.query.any;
        self.filters.update(cx, |panel, cx| panel.load(&filters, any, column.as_deref(), window, cx));
        self.filters_open = true;
        cx.notify();
    }

    fn close_filters(&mut self, cx: &mut Context<Self>) {
        self.filters_open = false;
        cx.notify();
    }

    fn remove_filter(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.query.filters.len() {
            self.query.filters.remove(ix);
            self.query_changed(window, cx);
        }
    }

    fn clear_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.query_changed(window, cx);
    }

    fn set_limit(&mut self, limit: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if self.query.limit != limit {
            self.query.limit = limit;
            self.query_changed(window, cx);
        }
    }

    // -----------------------------------------------------------------------
    // Edit mode
    // -----------------------------------------------------------------------

    /// Called as the Edit toggle draws, which only a tab in front does: asks
    /// the metadata lane at once, in the slot all table tabs share.
    fn check_in_front(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.meta, TableMeta::Unknown) || !self.shown.as_ref().is_some_and(|s| s.from_table) {
            return;
        }
        self.ensure_meta(cx);
    }

    /// Where the edit check stands (test support): "idle", "loading",
    /// "superseded" (another table tab's check replaced it), or "started"
    /// (answered).
    #[cfg(any(test, feature = "test-support"))]
    pub fn edit_check_state(&self) -> &'static str {
        match &self.meta {
            TableMeta::Unknown if self.meta_superseded => "superseded",
            TableMeta::Unknown => "idle",
            TableMeta::Loading => "loading",
            _ => "started",
        }
    }

    /// Reads whether the table can be edited: a view, or a table without a
    /// primary key, cannot. Through the metadata scheduler (`Now`, the
    /// shared edit-check slot); a superseded read is asked again when the
    /// tab is in front.
    fn ensure_meta(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.meta, TableMeta::Unknown) {
            return;
        }
        let (Some(table), Some(id)) = (self.table.clone(), self.connection) else { return };
        let connections = ConnectionRegistry::global(cx);
        let Some(connection) = connections.read(cx).metadata(id) else { return };
        let snapshot_kind = jnana_connections::SchemaCatalog::global(cx)
            .read(cx)
            .snapshot(id)
            .and_then(|s| s.find(&table.target.schema, &table.target.name).map(|o| o.kind));
        self.meta = TableMeta::Loading;
        self.meta_superseded = false;
        let target = table.target.clone();
        let ticket = connection.list_columns(&target.schema, &target.name, MetaRequest::now(Some(*EDIT_CHECK_SLOT)));
        self._meta_task = Some(cx.spawn(async move |this, cx| {
            let result = ticket.await;
            _ = this.update(cx, |this, cx| {
                this.meta = match result {
                    Ok(columns) => TableMeta::Ready {
                        is_view: matches!(snapshot_kind, Some(ObjectKind::View | ObjectKind::MaterializedView)),
                        keys: columns.iter().filter(|c| c.primary_key).map(|c| c.name.clone()).collect(),
                        bind_types: columns.iter().map(|c| (c.name.clone(), c.bind_type.clone())).collect(),
                        not_null: columns.iter().filter(|c| !c.nullable).map(|c| c.name.clone()).collect(),
                    },
                    Err(MetaError::Superseded) => {
                        this.meta_superseded = true;
                        TableMeta::Unknown
                    }
                    Err(e) => TableMeta::Failed(e.to_string()),
                };
                cx.notify();
            });
        }));
    }

    /// A query connection of the tab's connection for this grid's own work
    /// (paging, applying edits); `None` without a tab.
    fn acquire(&self, cx: &mut App) -> Option<Result<jnana_db::Acquire, jnana_db::AcquireError>> {
        let tab = self.tab.upgrade()?;
        Some(crate::tab::QueryTab::acquire_for(&tab, cx))
    }

    /// The query connection whose state the tab shows (for literal styles).
    fn user_session(&self, cx: &App) -> Option<std::sync::Arc<jnana_db::UserSession>> {
        let key = self.tab.upgrade()?.read(cx).session_key_or_primary(cx)?;
        ConnectionRegistry::global(cx).read(cx).user_session(key)
    }

    /// The key columns' data columns in the grid on show, when every key
    /// column is there.
    fn key_columns(&self, cx: &App) -> Option<Vec<usize>> {
        let TableMeta::Ready { keys, .. } = &self.meta else { return None };
        let grid = self.grid()?;
        let grid = grid.read(cx).delegate();
        keys.iter().map(|k| grid.column_index(k)).collect()
    }

    /// Whether the Edit toggle shows, and whether it can be used.
    ///
    /// Disabled with its reason for a read-only connection, a view, a
    /// table without a primary key, or results that miss a key column.
    pub fn edit_availability(&self, cx: &App) -> EditAvailability {
        let Some(table) = &self.table else { return EditAvailability::Hidden };
        let name = table.target.display();
        if self.shown.as_ref().is_some_and(|s| !s.from_table) {
            return EditAvailability::FromQuery(name.into());
        }
        // A read-only connection refuses writes: say so before anything else.
        if let Some(reason) = self.connection.and_then(|id| read_only_reason(id, cx)) {
            return EditAvailability::Disabled(reason.into());
        }
        // Counts per value are not rows (Q22-4).
        if let Some(group) = &self.applied.group {
            return EditAvailability::Disabled(format!("Grouped by {group}: double-click a group to edit its rows.").into());
        }
        match &self.meta {
            TableMeta::Ready { is_view: true, .. } => {
                EditAvailability::Disabled(format!("{name} is a view and can’t be edited.").into())
            }
            TableMeta::Ready { keys, .. } if keys.is_empty() => {
                EditAvailability::Disabled(format!("{name} has no primary key, so rows can’t be edited safely.").into())
            }
            TableMeta::Ready { .. } if self.key_columns(cx).is_none() => EditAvailability::Disabled(
                format!("The results don’t include every primary key column of {name}.").into(),
            ),
            TableMeta::Ready { .. } => EditAvailability::Enabled,
            TableMeta::Failed(e) => EditAvailability::Disabled(format!("Couldn’t read the columns of {name}: {e}").into()),
            TableMeta::Unknown | TableMeta::Loading => {
                EditAvailability::Disabled(format!("Checking whether {name} can be edited…").into())
            }
        }
    }


    fn pending_changes(&self, cx: &App) -> usize {
        self.grid().and_then(|g| g.read(cx).delegate().edit_session().map(|s| s.change_count())).unwrap_or(0)
    }

    /// Unsaved grid edits (changed rows).
    pub fn has_pending_changes(&self, cx: &App) -> bool {
        self.pending_changes(cx) > 0
    }

    /// Before something re-runs the table query and so replaces the grid:
    /// with unsaved edits, asks "Discard N unsaved changes?" (Discard /
    /// Keep editing) and calls `then` only after Discard. Without any,
    /// calls `then` at once.
    pub fn confirm_discard(
        &mut self,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.pending_changes(cx);
        if count == 0 {
            then(self, window, cx);
            return;
        }
        let me = cx.entity().downgrade();
        let then = std::cell::Cell::new(Some(then));
        edit::open_discard_prompt(
            count,
            move |window, cx| {
                let Some(then) = then.take() else { return };
                _ = me.update(cx, |this, cx| {
                    this.discard(cx);
                    then(this, window, cx);
                });
            },
            window,
            cx,
        );
    }

    /// How the last Review ended (Applied, Discarded or Cancelled).
    pub fn last_review(&self) -> Option<&ReviewOutcome> {
        self.last_review.as_ref()
    }

    /// The Edit toggle (and ToggleEditMode): on when allowed; off asks first
    /// when changes are pending.
    pub fn toggle_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing {
            self.done(window, cx);
        } else if self.edit_availability(cx) == EditAvailability::Enabled {
            self.editing = true;
            self.start_editing(window, cx);
        }
        cx.notify();
    }

    fn start_editing(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(table), Some(keys), Some(grid)) = (self.table.clone(), self.key_columns(cx), self.grid()) else {
            self.editing = false;
            return;
        };
        if grid.read(cx).delegate().is_editing() {
            return;
        }
        grid.update(cx, |t, cx| {
            ResultsGrid::relayout(t, cx, |g| g.set_edit_session(Some(EditSession::new(table.target.clone(), keys))));
        });
    }

    fn stop_editing(&mut self, cx: &mut Context<Self>) {
        self.editing = false;
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| ResultsGrid::relayout(t, cx, |g| g.set_edit_session(None)));
        }
        cx.notify();
    }

    /// Before your own SQL runs: edit mode ends, at once without pending
    /// changes (true: run), else after the Done prompt (false: not now;
    /// Discard calls `again`).
    pub fn allow_user_run(
        &mut self,
        again: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.editing {
            return true;
        }
        let count = self.pending_changes(cx);
        if count == 0 {
            self.stop_editing(cx);
            return true;
        }
        let me = cx.entity().downgrade();
        edit::open_done_prompt(
            count,
            move |choice, window, cx| {
                _ = me.update(cx, |this, cx| match choice {
                    DoneChoice::Review => this.review(window, cx),
                    DoneChoice::Discard => {
                        this.discard(cx);
                        this.stop_editing(cx);
                    }
                });
                if choice == DoneChoice::Discard {
                    again(window, cx);
                }
            },
            window,
            cx,
        );
        false
    }

    /// Turns edit mode on over the grid on show, as if the table query's
    /// rows were shown and `keys` were the table's primary key (headless
    /// tests have no server to ask).
    #[cfg(any(test, feature = "test-support"))]
    pub fn edit_for_test(&mut self, keys: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.meta = TableMeta::Ready { is_view: false, keys, bind_types: Vec::new(), not_null: Vec::new() };
        if let Some(shown) = self.shown.as_mut() {
            shown.from_table = true;
        }
        self.toggle_edit(window, cx);
    }

    /// The table's NOT NULL columns, as the edit check would read them.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_not_null_for_test(&mut self, columns: Vec<String>) {
        if let TableMeta::Ready { not_null, .. } = &mut self.meta {
            *not_null = columns;
        }
    }

    /// Marks the first shown row for deletion (a pending change), for tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn delete_first_row_for_test(&mut self, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| {
                let row = t.delegate().data_row(0);
                if let (Some(row), Some(s)) = (row, t.delegate_mut().edit_session_mut()) {
                    s.set_deleted(row, true);
                }
                cx.notify();
            });
        }
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn is_editing(&self) -> bool {
        self.editing
    }

    /// Done: leaves edit mode, asking first when changes are pending.
    pub fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.pending_changes(cx);
        if count == 0 {
            self.stop_editing(cx);
            return;
        }
        let me = cx.entity().downgrade();
        edit::open_done_prompt(
            count,
            move |choice, window, cx| {
                _ = me.update(cx, |this, cx| match choice {
                    DoneChoice::Review => this.review(window, cx),
                    DoneChoice::Discard => {
                        this.discard(cx);
                        this.stop_editing(cx);
                    }
                });
            },
            window,
            cx,
        );
    }

    pub fn discard(&mut self, cx: &mut Context<Self>) {
        if self.pending_changes(cx) > 0 {
            self.last_review = Some(ReviewOutcome::new(ReviewResult::Discarded, 0));
        }
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| {
                let grid = t.delegate_mut();
                grid.cancel_edit();
                if let Some(s) = grid.edit_session_mut() {
                    s.discard();
                }
                cx.notify();
            });
        }
        cx.notify();
    }

    /// "+ Add row": a new row under the fetched ones, its first cell open
    /// for typing.
    pub fn add_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid) = self.grid() else { return };
        grid.update(cx, |t, cx| {
            if let Some(row) = t.delegate_mut().add_row(window, cx) {
                t.scroll_to_row(row, cx);
            }
            cx.notify();
        });
    }

    /// A double click in the grid: in edit mode, type into the cell.
    pub fn on_double_click(&mut self, row: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing {
            return;
        }
        let Some(grid) = self.grid() else { return };
        grid.update(cx, |t, cx| {
            t.delegate_mut().begin_edit(row, col, window, cx);
            cx.notify();
        });
    }

    /// The Review dialog's panel while it is open (test support, and the
    /// automation driver in debug builds).
    #[cfg(any(test, feature = "test-support", debug_assertions))]
    pub fn review_panel(&self) -> Option<Entity<ReviewPanel>> {
        self.review.clone()
    }

    /// Review: the plan that runs in one transaction on Apply.
    pub fn review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(table), Some(grid)) = (self.table.clone(), self.grid()) else { return };
        let (changes, columns, keys) = grid.update(cx, |t, cx| {
            t.delegate_mut().commit_edit(cx);
            let g = t.delegate();
            (g.edit_changes(), g.columns().to_vec(), g.edit_session().map(|s| s.key_columns().to_vec()).unwrap_or_default())
        });
        if changes.is_empty() {
            return;
        }
        // The plan is built once: what Review shows is what Apply runs. A
        // grid column with no catalog match keeps the grid's type, unbound.
        let bind_types = match &self.meta {
            TableMeta::Ready { bind_types, .. } => bind_types.clone(),
            _ => Vec::new(),
        };
        let edit_columns: Vec<jnana_db::sql::EditColumn> = columns
            .iter()
            .map(|c| {
                let bind_type = bind_types.iter().find(|(n, _)| *n == c.name).and_then(|(_, t)| t.clone());
                jnana_db::sql::EditColumn::new(c.name.clone(), c.type_name.clone(), bind_type)
            })
            .collect();
        let plan = jnana_db::sql::edit_plan(table.engine, &table.target, &edit_columns, &keys, &changes);
        let style = self.user_session(cx).map(|s| s.literal_style()).unwrap_or_default();
        let connection_name = self
            .connection
            .and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id).cloned())
            .map(|p| match p.environment {
                Some(env) => format!("{} ({})", p.display_name(), env.label()),
                None => p.display_name(),
            })
            .unwrap_or_default();
        let summary = format!(
            "{} to {} on {connection_name}, in one transaction. Values are sent separately from the SQL.",
            edit::changes_label(changes.len()),
            table.target.display()
        );
        let panel = cx.new(|_| ReviewPanel::new(table.engine, summary, plan, style));
        let sub = cx.subscribe_in(&panel, window, move |this, panel, event: &ReviewEvent, window, cx| match event {
            ReviewEvent::Apply => this.apply(panel.clone(), window, cx),
            ReviewEvent::Cancel => {
                if !panel.read(cx).is_applying() {
                    this.review = None;
                    this.last_review = Some(ReviewOutcome::new(ReviewResult::Cancelled, 0));
                    cx.notify();
                }
            }
        });
        self._subscriptions.push(sub);
        self.review = Some(panel.clone());
        edit::open_review(panel, window, cx);
    }

    /// Applies the plan the Review panel holds.
    fn apply(&mut self, panel: Entity<ReviewPanel>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = panel.read(cx).plan().cloned() else { return };
        // The probe of the headless tests: the plan Review showed is the one handed on.
        #[cfg(any(test, feature = "test-support"))]
        crate::tab::test_support::note_applied_plan(&plan);
        let acquire = match self.acquire(cx) {
            Some(Ok(acquire)) => acquire,
            _ => {
                panel.update(cx, |p, cx| p.set_error("The connection is closed. Reconnect, then apply again.", cx));
                return;
            }
        };
        let rows = self.pending_changes(cx);
        // Its statements show in the tab's own Activity.
        let tab_tag = Some(self.tab.entity_id().as_u64());
        panel.update(cx, |p, cx| p.set_applying(true, cx));
        cx.spawn_in(window, async move |this, cx| {
            // A query connection of the tab's (waiting while all are busy);
            // grid edits drain on it (no handle): a failure rolls them back.
            let result = match acquire.await {
                Ok(lease) => {
                    jnana_ui::on_tokio(cx, async move {
                        let r = lease.apply_edits_for(&plan, tab_tag).await;
                        drop(lease);
                        r
                    })
                    .await
                }
                Err(e) => Err(anyhow::anyhow!(e)),
            };
            _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(_) => {
                        window.close_dialog(cx);
                        this.review = None;
                        this.discard(cx);
                        this.last_review = Some(ReviewOutcome::new(ReviewResult::Applied, rows));
                        // Fresh rows, still in edit mode.
                        this.run_table(window, cx);
                    }
                    Err(e) => panel.update(cx, |p, cx| p.set_error(format!("{e:#}"), cx)),
                }
            });
        })
        .detach();
    }

    // -----------------------------------------------------------------------
    // Paging
    // -----------------------------------------------------------------------

    /// Whether the paging line shows: more rows can be fetched.
    pub fn shows_paging(&self) -> bool {
        self.shown.as_ref().is_some_and(|s| s.has_more && (s.from_table || jnana_db::gate::is_plain_read(&s.sql, s.engine)))
    }

    /// Fetch more (or all) for an agent's step: the runs log under `note`.
    /// Not when a fetch is already under way or there is nothing more.
    pub fn agent_fetch_more(&mut self, all: bool, note: jnana_db::AgentNote, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if self.paging.is_some() {
            return Err("rows are being fetched already".into());
        }
        if !self.shows_paging() {
            return Err("there are no more rows to fetch".into());
        }
        self.load_more(all, Some(note), window, cx);
        Ok(())
    }

    fn load_more(&mut self, all: bool, agent: Option<jnana_db::AgentNote>, window: &mut Window, cx: &mut Context<Self>) {
        if self.paging.is_some() {
            return;
        }
        let (Some(shown), Some(grid)) = (self.shown.as_ref(), self.grid()) else { return };
        let Some(Ok(acquire)) = self.acquire(cx) else { return };
        let fetched = grid.read(cx).delegate().fetched_rows();
        let from_table = shown.from_table;
        let stmt = shown.sql.trim().trim_end_matches(';').to_string();
        let table = self.table.clone();
        let query = self.query.clone();
        // What to run: the next page of the table query, or the statement
        // again with a larger row limit.
        let count_sql = match (&table, from_table) {
            (Some(t), true) => jnana_db::sql::table_count_query(t.engine, &t.target, &query),
            _ => format!("SELECT COUNT(*) FROM ({stmt}) jnana_rows"),
        };
        let page_sql = move |offset: usize, count: usize| match (&table, from_table) {
            (Some(t), true) => jnana_db::sql::table_query_page(t.engine, &t.target, &query, offset, count),
            _ => stmt.clone(),
        };
        let me = cx.entity().downgrade();
        let grid_weak = grid.downgrade();
        // An agent's paging logs under its name, like its other runs; the
        // user's own Fetch more stays the user's, even during its step.
        let tab_tag = Some(self.tab.entity_id().as_u64());
        let request = move || RunRequest { agent: agent.clone(), tab: tab_tag, ..RunRequest::default() };
        let task = cx.spawn_in(window, async move |this, cx| {
            // A query connection of the tab's, kept until the page's run has
            // started (the run then counts its own use).
            let Ok(lease) = acquire.await else {
                _ = this.update(cx, |this, cx| {
                    this.paging = None;
                    cx.notify();
                });
                return;
            };
            let connection: std::sync::Arc<jnana_db::UserSession> = (*lease).clone();
            let total = if all {
                // The handle lives as long as this task: dropping it cancels.
                let (_handle, done) = connection.start_script_unrecorded(&count_sql, 1, request());
                let r = done.await.unwrap_or(Gated::Ran(Vec::new()));
                match r.ran().unwrap_or_default().into_iter().next().map(|r| r.outcome) {
                    Some(Outcome::Rows(rs)) => rs.cell(0, 0).and_then(|v| v.parse::<u64>().ok()),
                    _ => None,
                }
            } else {
                None
            };
            // Load all with a known count fetches everything: nothing is left
            // after it (QA: the links stayed at 20,000 of 20,000).
            let everything = all && total.is_some();
            let run = {
                let me = me.clone();
                let grid_weak = grid_weak.clone();
                let connection = connection.clone();
                let request = request.clone();
                move |rows: usize, cx: &mut App| {
                    let _lease = &lease;
                    let (sql, offset, limit) = if from_table {
                        (page_sql(fetched, rows), fetched, rows)
                    } else {
                        (page_sql(0, 0), 0, fetched + rows)
                    };
                    let (handle, work) = connection.start_script_unrecorded(&sql, limit, request());
                    let me = me.clone();
                    let grid_weak = grid_weak.clone();
                    cx.spawn(async move |cx| {
                        let result = work.await.unwrap_or(Gated::Ran(Vec::new()));
                        drop(handle);
                        _ = me.update(cx, |this, cx| {
                            this.paging = None;
                            let Some(grid) = grid_weak.upgrade() else { return };
                            // Paging re-runs a plain read: the gate lets it go, or
                            // says why not (a lost session), as an error.
                            let outcome = match result {
                                Gated::Ran(results) => results.into_iter().next().map(|r| r.outcome),
                                Gated::Refused(refusal) => Some(Outcome::Error(refusal.message)),
                                Gated::NeedsConfirmation(_) => None,
                            };
                            match outcome {
                                Some(Outcome::Rows(rs)) => {
                                    let got = rs.row_count();
                                    let truncated = rs.truncated;
                                    grid.update(cx, |t, cx| {
                                        if offset > 0 {
                                            t.delegate_mut().append_rows(rs.cells, false);
                                        } else {
                                            t.delegate_mut().replace_rows(rs.cells, truncated);
                                        }
                                        cx.notify();
                                    });
                                    Self::fetch_completed(&grid, cx);
                                    if let Some(shown) = this.shown.as_mut() {
                                        shown.paged = true;
                                        shown.has_more = if from_table { got >= rows && !everything } else { truncated };
                                    }
                                }
                                Some(Outcome::Error(e) | Outcome::Unknown(e)) => {
                                    if let Some(window) = cx.active_window() {
                                        _ = window.update(cx, |_, window, cx| {
                                            window.push_notification(
                                                gpui_kit::component::notification::Notification::error(SharedString::from(
                                                    jnana_db::error::without_position(&e).into_owned(),
                                                )),
                                                cx,
                                            )
                                        });
                                    }
                                }
                                _ => {}
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
            };
            _ = this.update_in(cx, |this, window, cx| {
                let rows = match (all, total) {
                    (false, _) => PAGE_ROWS,
                    (true, Some(total)) => (total as usize).saturating_sub(if from_table { fetched } else { 0 }).max(1),
                    // The count failed: fetch up to the app's row limit.
                    (true, None) => ConnectionRegistry::global(cx).read(cx).row_limit(cx),
                };
                let rows = if !from_table && !all { PAGE_ROWS } else { rows };
                match total {
                    Some(total) if total > LOAD_ALL_CONFIRM_ROWS => {
                        this.paging = None;
                        cx.notify();
                        let me = cx.entity().downgrade();
                        let title = SharedString::from(format!("Load all {} rows?", jnana_db::fmt::count(total)));
                        let run = Rc::new(std::cell::RefCell::new(Some(run)));
                        window.open_alert_dialog(cx, move |dialog, _, _| {
                            let run = run.clone();
                            let me = me.clone();
                            dialog
                                .confirm()
                                .title(title.clone())
                                .description("Fetching this many rows takes a while and holds them all in memory.")
                                .ok_text("Load all")
                                .ok_variant(ButtonVariant::Primary)
                                .cancel_text("Cancel")
                                .on_ok(move |_, window, cx| {
                                    if let Some(run) = run.borrow_mut().take() {
                                        _ = me.update(cx, |this, cx| {
                                            this.paging = Some(Task::ready(()));
                                            cx.notify();
                                        });
                                        let _ = window;
                                        run(rows, cx);
                                    }
                                    true
                                })
                        });
                    }
                    _ => run(rows, &mut **cx),
                }
            });
        });
        self.paging = Some(task);
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Rendering
    // -----------------------------------------------------------------------

    /// The Edit toggle in the output bar, with its separator when `divider`
    /// (query tabs); `None` outside table results.
    pub fn render_edit_toggle(&mut self, divider: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.check_in_front(cx);
        let availability = self.edit_availability(cx);
        if availability == EditAvailability::Hidden {
            return None;
        }
        let theme = cx.theme();
        // Words of the tooltip, and the table query's key among them.
        let (enabled, before, after): (bool, String, Option<String>) = match &availability {
            _ if self.editing => (true, "Leave edit mode".into(), None),
            EditAvailability::FromQuery(name) => (
                false,
                "These results come from your query. Run the table query".into(),
                Some(format!("to edit {name}.")),
            ),
            EditAvailability::Disabled(reason) => (false, reason.to_string(), None),
            _ => (true, "Edit rows".into(), None),
        };
        // DS22 part 1: an icon button at rest; unavailable, it says why.
        let button = jnana_ui::IconButton::in_bar("edit-mode", AppIcon::Write, "Edit")
            .pressed(self.editing)
            .expanded(self.editing)
            .tooltip(if self.editing { "Leave edit mode" } else { "Edit rows" })
            .shortcut(Box::new(jnana_ui::actions::ToggleEditMode), Some(QUERY_CONTEXT))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_edit(window, cx)));
        let button = if enabled {
            button
        } else {
            let why = match after {
                Some(after) => format!("{before} {after}"),
                None => before,
            };
            button.disabled_because(why)
        };
        Some(
            h_flex()
                .items_center()
                .child(button)
                // A hairline between Edit and the result's commands (1 px by
                // design); a table tab's path row has its own divider.
                .when(divider, |row| row.child(div().mx_1().w(px(1.)).h(rems(1.0667)).bg(theme.border)))
                .into_any_element(),
        )
    }

    /// The edit strip and the table query bar, over the grid.
    pub fn render_above(&mut self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .flex_none()
            .w_full()
            .children(self.render_strip(cx))
            .children(self.render_bar(cx))
            .children(self.render_column_menu())
            .into_any_element()
    }

    fn render_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.editing {
            return None;
        }
        let target = self.table.as_ref()?.target.clone();
        let changes = self.pending_changes(cx);
        let me = cx.entity().downgrade();
        let (discard, review, done) = (me.clone(), me.clone(), me);
        Some(
            edit::render_strip(
                &target,
                changes,
                move |_, cx| {
                    _ = discard.update(cx, |this, cx| this.discard(cx));
                },
                move |window, cx| {
                    _ = review.update(cx, |this, cx| this.review(window, cx));
                },
                move |window, cx| {
                    _ = done.update(cx, |this, cx| this.done(window, cx));
                },
                cx,
            )
            .into_any_element(),
        )
    }

    /// The table query bar; in a regular tab only while it sorts or filters.
    fn render_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let is_table = self.table.is_some();
        // A regular tab shows it once it sorts or filters, or while "Filter…"
        // opens its popover.
        if !is_table && !self.query.is_refined() && !self.filters_open {
            return None;
        }
        let theme = cx.theme().clone();
        let user_statement = self.shown.as_ref().filter(|s| is_table && !s.from_table).map(|s| s.statement);
        let main = if self.sql_mode && is_table { self.render_sql(cx) } else { self.render_pills(cx) };
        Some(
            h_flex()
                .id("table-query-bar")
                .test_support()
                .flex_none()
                .w_full()
                .h(jnana_ui::BAR_HEIGHT)
                .gap_1p5()
                .pl_2()
                .pr(rems(0.4))
                .items_center()
                .border_b_1()
                .border_color(theme.border)
                .when_some(user_statement, |this, statement| {
                    this.child(
                        h_flex()
                            .id("showing-statement")
                            .flex_none()
                            .gap_1p5()
                            .pr_1p5()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(match statement {
                                Some(n) => format!("Showing statement {}", n + 1),
                                None => "Showing your results".to_string(),
                            })
                            .child("·")
                            .child(
                                Button::new("show-table")
                                    .ghost()
                                    .compact()
                                    .text_color(theme.primary)
                                    .xsmall()
                                    .label("Show table")
                                    .on_click(cx.listener(|this, _, window, cx| this.run_table(window, cx))),
                            )
                            .child(jnana_ui::Shortcut::new(Box::new(RunTableQuery), Some(QUERY_CONTEXT))),
                    )
                })
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1p5()
                        .items_center()
                        .when(user_statement.is_some(), |this| this.opacity(0.5))
                        .child(main),
                )
                .when(is_table, |this| this.child(self.render_bar_end(cx)))
                .into_any_element(),
        )
    }

    fn render_pills(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let is_table = self.table.is_some();
        let refined = self.query.is_refined();
        // Pills an agent set (17l) carry its tint while the bar still shows
        // its query; the user's own change makes them plain again.
        let pill_bg = if self.agent_pills() { jnana_ui::Tone::Agent.tint(cx) } else { theme.muted };
        let chip = |id: SharedString| {
            h_flex()
                .id(id)
                .test_support()
                .flex_none()
                .items_center()
                .h(rems(1.4667))
                .rounded(theme.radius)
                .bg(pill_bg)
                .text_xs()
        };
        let remove = |id: SharedString, label: SharedString| {
            Button::new(id).ghost().xsmall().icon(IconName::Close).accessibility_label(label).mr(rems(0.1333))
        };
        let mut row = h_flex().flex_1().min_w_0().gap_1p5().items_center().overflow_hidden();
        // Views at the bar's start (TT7).
        if is_table {
            row = row.children(self.render_views(cx));
        }
        if is_table && !refined {
            let name = self.table.as_ref().map(|t| t.target.display()).unwrap_or_default();
            let name = SharedString::from(name);
            row = row.child(
                div()
                    .id("table-name")
                    .test_support()
                    .aria_label(name.clone())
                    .px_1()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(name),
            );
        }
        for (ix, f) in self.query.filters.iter().enumerate() {
            let kind = f.kind();
            let op = f.op.label(kind);
            let column = f.column.clone();
            row = row.child(
                chip(format!("filter-chip-{ix}").into())
                    .child(
                        h_flex()
                            .id(("filter-chip-body", ix))
                            .gap_1()
                            .pl_2()
                            .pr(rems(0.1333))
                            .h_full()
                            .items_center()
                            .text_color(theme.foreground)
                            .tooltip(|window, cx| Tooltip::new("Edit filter").build(window, cx))
                            .on_click(cx.listener(|this, _, window, cx| this.open_filters(None, window, cx)))
                            .child(SharedString::from(f.column.clone()))
                            .child(div().text_color(theme.muted_foreground).child(op))
                            .when(f.op.takes_value(), |this| {
                                this.child(
                                    div()
                                        .font_family(theme.mono_font_family.clone())
                                        .text_color(theme.foreground)
                                        .child(SharedString::from(f.value_label())),
                                )
                            }),
                    )
                    .child(
                        remove(format!("remove-filter-{ix}").into(), format!("Remove filter on {column}").into())
                            .on_click(cx.listener(move |this, _, window, cx| this.remove_filter(ix, window, cx))),
                    ),
            );
        }
        if let Some((column, desc)) = self.query.sorts.first().cloned() {
            let sort_column = column.clone();
            row = row.child(
                chip("sort-chip".into())
                    .child(
                        h_flex()
                            .id("sort-chip-body")
                            .gap_1()
                            .pl_2()
                            .pr(rems(0.1333))
                            .h_full()
                            .items_center()
                            .text_color(theme.foreground)
                            .tooltip(move |window, cx| {
                                Tooltip::new(if desc { "Sorted descending" } else { "Sorted ascending" }).build(window, cx)
                            })
                            // Clicking the chip turns the direction around.
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.query.set_sort(&sort_column, Some(!desc));
                                this.query_changed(window, cx);
                            }))
                            .child(SharedString::from(column.clone()))
                            .child(
                                div()
                                    .text_color(theme.muted_foreground)
                                    .child(Icon::new(if desc { IconName::ArrowDown } else { IconName::ArrowUp }).xsmall()),
                            ),
                    )
                    .child(remove("remove-sort".into(), "Remove sort".into()).on_click(cx.listener(move |this, _, window, cx| {
                        this.query.set_sort(&column, None);
                        this.query_changed(window, cx);
                    }))),
            );
        }
        // Grouped (Q22-4): the count per value of one column.
        if let Some(group) = self.query.group.clone() {
            row = row.child(
                chip("group-chip".into())
                    .child(
                        h_flex()
                            .gap_1()
                            .pl_2()
                            .pr(rems(0.1333))
                            .h_full()
                            .items_center()
                            .text_color(theme.foreground)
                            .child(div().text_color(theme.muted_foreground).child("Grouped by"))
                            .child(SharedString::from(group.clone())),
                    )
                    .child(remove("remove-group".into(), "Stop grouping".into()).on_click(cx.listener(|this, _, window, cx| {
                        this.query.group = None;
                        this.query_changed(window, cx);
                    }))),
            );
        }
        // Hidden columns (Q22-4): how many, and × shows them all again.
        let hidden = self.grid().map(|g| g.read(cx).delegate().hidden_count()).unwrap_or(0);
        if is_table && hidden > 0 {
            row = row.child(
                chip("hidden-chip".into())
                    .child(
                        h_flex()
                            .pl_2()
                            .pr(rems(0.1333))
                            .h_full()
                            .items_center()
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(format!("{hidden} hidden"))),
                    )
                    .child(remove("show-hidden".into(), "Show hidden columns".into()).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(grid) = this.grid() {
                            grid.update(cx, |t, cx| ResultsGrid::relayout(t, cx, ResultsGrid::show_all_columns));
                        }
                    }))),
            );
        }
        let me = cx.entity().downgrade();
        let panel = self.filters.clone();
        let open = self.filters_open;
        row = row.child(
            Popover::new("add-filter-popover")
                .anchor(Anchor::TopLeft)
                .open(open)
                .on_open_change(move |open, window, cx| {
                    _ = me.update(cx, |this, cx| {
                        if *open {
                            this.open_filters(None, window, cx);
                        } else {
                            this.close_filters(cx);
                        }
                    });
                })
                .trigger(
                    Button::new("add-filter")
                        .ghost()
                        .xsmall()
                        .icon(AppIcon::Add)
                        .label("Filter")
                        .text_color(theme.muted_foreground)
                        .selected(open),
                )
                .content(move |_, _, _| panel.clone()),
        );
        if is_table {
            let me = cx.entity().downgrade();
            let current = self.query.limit;
            row = row.child(
                Button::new("table-limit")
                    .ghost()
                    .xsmall()
                    .bg(theme.muted)
                    .text_color(theme.muted_foreground)
                    .tooltip("Row limit")
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(if current.is_some() { "Limit" } else { "" })
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_color(theme.foreground)
                                    .child(limit_label(current)),
                            )
                            .child(Icon::new(IconName::ChevronDown).xsmall()),
                    )
                    .dropdown_menu(move |mut menu: PopupMenu, _, _| {
                        for limit in LIMIT_CHOICES {
                            let me = me.clone();
                            menu = menu.item(PopupMenuItem::new(limit_label(limit)).checked(limit == current).on_click(
                                move |_, window, cx| {
                                    _ = me.update(cx, |this, cx| this.set_limit(limit, window, cx));
                                },
                            ));
                        }
                        menu
                    }),
            );
        }
        row = row.child(div().flex_1());
        if !is_table && refined {
            let fetched = self.grid().map(|g| g.read(cx).delegate().fetched_rows()).unwrap_or(0);
            let note = SharedString::from(format!(
                "on {} fetched {}",
                jnana_db::fmt::count(fetched as u64),
                if fetched == 1 { "row" } else { "rows" }
            ));
            row = row.child(
                div()
                    .id("fetched-note")
                    .test_support()
                    .aria_label(note.clone())
                    .flex_none()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(note),
            );
        }
        if refined {
            row = row.child(
                Button::new("clear-table-query")
                    .ghost()
                    .xsmall()
                    .label("Clear all")
                    .tooltip("Clear filters and sort")
                    .on_click(cx.listener(|this, _, window, cx| this.clear_all(window, cx))),
            );
        }
        row.into_any_element()
    }

    fn render_sql(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(table) = &self.table else { return div().into_any_element() };
        let sql = self.table_sql().unwrap_or_default();
        let highlights = crate::edit::sql_highlights(&sql, table.engine, cx);
        let copy = sql.clone();
        let tip = SharedString::from(sql.clone());
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .items_center()
            .child(
                div()
                    .id("table-query-sql")
                    .flex_1()
                    .min_w_0()
                    .pl_1()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    // 12.5 px, as the board's bar.
                    .text_size(rems(0.8333))
                    .text_color(theme.foreground)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(gpui_kit::StyledText::new(SharedString::from(sql)).with_highlights(highlights)),
            )
            .child(
                jnana_ui::IconButton::in_bar("copy-table-query", AppIcon::Copy, "Copy query").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
            )
            .into_any_element()
    }

    /// Run, and the Pills / SQL switch.
    fn render_bar_end(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let sql_mode = self.sql_mode;
        let segment = |id: &'static str, label: &'static str, icon: gpui_kit::assets::IconName, on: bool| {
            Button::new(id)
                .ghost()
                .xsmall()
                .icon(icon)
                .accessibility_label(label)
                .tooltip(label)
                .selected(on)
                .when(on, |b| b.bg(theme.background).text_color(theme.foreground))
                .when(!on, |b| b.text_color(theme.muted_foreground))
        };
        h_flex()
            .flex_none()
            .gap_1()
            .items_center()
            .child(
                // The dot: what the bar says isn't what the grid shows (TT7).
                jnana_ui::IconButton::in_bar("run-table-query", AppIcon::Run, "Run")
                    .primary()
                    .dot(self.run_pending)
                    .tooltip(if self.run_pending { "Run, not yet run" } else { "Run" })
                    // ⌘↵ lives in the table tab's context (⌘0 in a query tab's).
                    .shortcut(Box::new(RunTableQuery), Some(jnana_ui::actions::TABLE_CONTEXT))
                    .on_click(cx.listener(|this, _, window, cx| this.run_table(window, cx))),
            )
            .child(
                h_flex()
                    .id("table-query-view")
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded(theme.radius)
                    .bg(theme.muted)
                    .child(
                        segment("table-query-pills", "Pills", gpui_kit::assets::IconName::Pill, !sql_mode)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sql_mode = false;
                                cx.notify();
                            })),
                    )
                    .child(segment("table-query-as-sql", "SQL", gpui_kit::assets::IconName::Code, sql_mode).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.sql_mode = true;
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element()
    }

    /// "+ Add row" under the rows in edit mode, then the paging line. A
    /// table tab gives the line's `end` (its Activity toggle, Q22-7) and
    /// always has the line.
    pub fn render_below(&mut self, end: Option<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let add_row = self.editing.then(|| {
            h_flex()
                .flex_none()
                .h(rems(2.1333))
                // Lines up with the first data column, past the row numbers and checkboxes.
                .pl(rems(4.6667))
                .items_center()
                .child(
                    Button::new("add-row")
                        .ghost()
                        .xsmall()
                        .icon(AppIcon::Add)
                        .label("Add row")
                        .text_color(theme.muted_foreground)
                        .on_click(cx.listener(|this, _, window, cx| this.add_row(window, cx))),
                )
        });
        // No grid (a load that failed, was refused or waits): no count and
        // nothing to load more of; the line keeps only its end (QA 7).
        let has_grid = self.grid().is_some();
        let grouped = has_grid && self.applied.group.is_some() && self.shown.as_ref().is_some_and(|s| s.from_table);
        let more = has_grid && self.shows_paging();
        let always = end.is_some();
        let paging = (more || grouped || always).then(|| {
            let rows = self.grid().map(|g| g.read(cx).delegate().fetched_rows()).unwrap_or(0);
            // "4 groups · double-click one to see its rows" (Q22-4).
            let count = has_grid.then(|| {
                let count = match (grouped, rows) {
                    (true, 1) => "1 group".to_string(),
                    (true, n) => format!("{} groups", jnana_db::fmt::count(n as u64)),
                    (false, 1) => "1 row".to_string(),
                    (false, n) => format!("{} rows", jnana_db::fmt::count(n as u64)),
                };
                // Rows that are not to be read as current say so here
                // (phase 23): keeping them on screen is only safe while
                // nothing lets them pass for fresh ones.
                match &self.stale {
                    Some(why) => why.count(&count),
                    None => SharedString::from(count),
                }
            });
            let hint = match (grouped, &self.stale) {
                (true, _) => Some(SharedString::from("double-click one to see its rows")),
                (false, Some(why)) => Some(why.hint()),
                (false, None) => None,
            };
            let paging = match (more, self.paging.is_some()) {
                (false, _) => Paging::None,
                (true, true) => Paging::Loading,
                (true, false) => {
                    let (on_more, on_all) = (cx.entity().downgrade(), cx.entity().downgrade());
                    Paging::more(
                        format!("Load {PAGE_ROWS} more"),
                        move |_, window, cx| {
                            _ = on_more.update(cx, |this, cx| this.load_more(false, None, window, cx));
                        },
                        Some("Asks first above 100,000 rows".into()),
                        move |_, window, cx| {
                            _ = on_all.update(cx, |this, cx| this.load_more(true, None, window, cx));
                        },
                    )
                }
            };
            BottomLine::new().count(count).hint(hint).paging(paging).end(end)
        });
        let note = self.render_agent_note(cx);
        v_flex().flex_none().w_full().children(note).children(add_row).children(paging).into_any_element()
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

    /// Whether `column` is NOT NULL, as the edit check read it (false until
    /// then).
    pub fn is_not_null(&self, column: &str) -> bool {
        match &self.meta {
            TableMeta::Ready { not_null, .. } => not_null.iter().any(|n| n.eq_ignore_ascii_case(column)),
            _ => false,
        }
    }

    /// Edit mode's "Set to NULL" for a cell; a fetched row's NOT NULL
    /// column is left as it is (the menu item is off for it).
    pub fn set_null(&mut self, row: usize, col: usize, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid() {
            let refused = {
                let g = grid.read(cx).delegate();
                g.data_row(row).is_some() && g.data_col(col).and_then(|c| g.columns().get(c)).is_some_and(|c| self.is_not_null(&c.name))
            };
            if refused {
                return;
            }
            grid.update(cx, |t, cx| {
                t.delegate_mut().set_cell_null(row, col);
                cx.notify();
            });
        }
    }
}

/// The header marks a table query gives its grid: each filtered column's
/// conditions ("qty >= 2", joined by "and" or "or"), the grouped column.
fn marks_for(query: &TableQuery, grid: &ResultsGrid) -> crate::grid::HeaderMarks {
    let mut filters: Vec<(usize, String)> = Vec::new();
    let join = if query.any { " or " } else { " and " };
    for f in &query.filters {
        let Some(c) = grid.column_index(&f.column) else { continue };
        let mut text = format!("{} {}", f.column, f.op.label(f.kind()));
        if f.op.takes_value() {
            text.push(' ');
            text.push_str(&f.value_label());
        }
        match filters.iter_mut().find(|(fc, _)| *fc == c) {
            Some((_, existing)) => {
                existing.push_str(join);
                existing.push_str(&text);
            }
            None => filters.push((c, text)),
        }
    }
    let group = query.group.as_deref().and_then(|g| grid.column_index(g));
    crate::grid::HeaderMarks { filters, group }
}

/// Scrolls to a match (its tint marks it; the selection stays put).
fn reveal(grid: &Entity<TableState<ResultsGrid>>, (row, col): (usize, usize), cx: &mut App) {
    grid.update(cx, |t, cx| {
        t.scroll_to_row(row, cx);
        t.scroll_to_col(col, cx);
    });
}

// ---------------------------------------------------------------------------
// The filter popover
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterPanelEvent {
    Apply { filters: Vec<Filter>, any: bool },
}

struct Condition {
    id: usize,
    /// Data column in `columns`.
    column: usize,
    op: FilterOp,
    value: Entity<InputState>,
    value2: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

/// "Where All of / Any of these conditions": one row per condition (typed
/// column, operators by type, value), "+ Add condition" and Apply.
#[derive(Default)]
pub struct FilterPanel {
    columns: Vec<Column>,
    conditions: Vec<Condition>,
    any: bool,
    next_id: usize,
    problem: Option<SharedString>,
}

impl EventEmitter<FilterPanelEvent> for FilterPanel {}

impl FilterPanel {
    /// Fills the panel from `filters`, adding a new condition on `add` (a
    /// column name) or, with no conditions at all, on the first column.
    pub fn load(&mut self, filters: &[Filter], any: bool, add: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.conditions.clear();
        self.any = any;
        self.problem = None;
        for f in filters {
            let column = self.columns.iter().position(|c| c.name == f.column).unwrap_or(0);
            self.push(column, f.op, &f.value, &f.value2, window, cx);
        }
        let add = add.and_then(|name| self.columns.iter().position(|c| c.name == name));
        if add.is_some() || self.conditions.is_empty() {
            self.add_condition(add.unwrap_or(0), window, cx);
        }
        cx.notify();
    }

    fn add_condition(&mut self, column: usize, window: &mut Window, cx: &mut Context<Self>) {
        let op = self.columns.get(column).map(|c| FilterKind::of(&c.type_name).default_op()).unwrap_or(FilterOp::Eq);
        self.push(column, op, "", "", window, cx);
        if let Some(c) = self.conditions.last() {
            c.value.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    fn push(&mut self, column: usize, op: FilterOp, value: &str, value2: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = |v: &str, window: &mut Window, cx: &mut Context<Self>| {
            let v = v.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder("Value").default_value(v))
        };
        let value = input(value, window, cx);
        let value2 = input(value2, window, cx);
        let on_enter = |this: &mut Self, _: &Entity<InputState>, e: &InputEvent, _: &mut Window, cx: &mut Context<Self>| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.apply(cx);
            }
        };
        let subscriptions = [cx.subscribe_in(&value, window, on_enter), cx.subscribe_in(&value2, window, on_enter)];
        self.next_id += 1;
        self.conditions.push(Condition { id: self.next_id, column, op, value, value2, _subscriptions: subscriptions });
    }

    fn kind(&self, column: usize) -> FilterKind {
        self.columns.get(column).map(|c| FilterKind::of(&c.type_name)).unwrap_or(FilterKind::Text)
    }

    /// The conditions as filters; the first problem stops Apply.
    fn collect(&self, cx: &App) -> Result<Vec<Filter>, String> {
        let mut out = Vec::with_capacity(self.conditions.len());
        for c in &self.conditions {
            let Some(col) = self.columns.get(c.column) else { continue };
            let f = Filter {
                column: col.name.clone(),
                type_name: col.type_name.clone(),
                op: c.op,
                value: c.value.read(cx).value().to_string(),
                value2: c.value2.read(cx).value().to_string(),
            };
            if let Some(problem) = f.problem() {
                return Err(problem);
            }
            out.push(f);
        }
        Ok(out)
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        match self.collect(cx) {
            Ok(filters) => {
                self.problem = None;
                cx.emit(FilterPanelEvent::Apply { filters, any: self.any });
            }
            Err(problem) => self.problem = Some(problem.into()),
        }
        cx.notify();
    }
}

impl Render for FilterPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let any = self.any;
        let segment = |id: &'static str, label: &'static str, on: bool| {
            Button::new(id)
                .ghost()
                .xsmall()
                .label(label)
                .selected(on)
                .when(on, |b| b.bg(theme.background).text_color(theme.foreground).font_weight(FontWeight::MEDIUM))
                .when(!on, |b| b.text_color(theme.muted_foreground))
        };
        let mut rows = v_flex().gap_2();
        for (ix, cond) in self.conditions.iter().enumerate() {
            let kind = self.kind(cond.column);
            let col_name = self.columns.get(cond.column).map(|c| c.name.clone()).unwrap_or_default();
            let me = cx.entity().downgrade();
            let columns: Vec<(String, &'static str)> =
                self.columns.iter().map(|c| (c.name.clone(), FilterKind::of(&c.type_name).glyph())).collect();
            let selected_col = cond.column;
            // 28 px controls, as the board's popover.
            let column_picker = Button::new(("filter-column", cond.id))
                .outline()
                .small()
                .h(rems(1.8667))
                .w(rems(12.))
                .accessibility_label("Column")
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .w(rems(1.0667))
                                .flex_none()
                                .font_family(theme.mono_font_family.clone())
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(kind.glyph()),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(SharedString::from(col_name)))
                        .child(Icon::new(IconName::ChevronDown).xsmall()),
                )
                .dropdown_menu(move |mut menu: PopupMenu, _, _| {
                    for (c, (name, glyph)) in columns.iter().enumerate() {
                        let me = me.clone();
                        menu = menu.item(
                            PopupMenuItem::new(format!("{glyph}  {name}")).checked(c == selected_col).on_click(move |_, _, cx| {
                                _ = me.update(cx, |this, cx| {
                                    let kind = this.kind(c);
                                    if let Some(cond) = this.conditions.get_mut(ix) {
                                        cond.column = c;
                                        if !kind.operators().contains(&Some(cond.op)) {
                                            cond.op = kind.default_op();
                                        }
                                    }
                                    cx.notify();
                                });
                            }),
                        );
                    }
                    menu.scrollable(true)
                });
            let me = cx.entity().downgrade();
            let current_op = cond.op;
            let op_picker = Button::new(("filter-op", cond.id))
                .outline()
                .small()
                .h(rems(1.8667))
                .w(rems(8.6667))
                .accessibility_label("Operator")
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .when(!current_op.is_word(kind), |d| d.font_family(theme.mono_font_family.clone()))
                                .child(current_op.label(kind)),
                        )
                        .child(Icon::new(IconName::ChevronDown).xsmall()),
                )
                .dropdown_menu(move |menu: PopupMenu, window, _| {
                    // 160 px, the check after the label, as the board's menu.
                    let mut menu =
                        menu.check_side(gpui_kit::component::Side::Right).min_w(rems(10.6667).to_pixels(window.rem_size()));
                    for op in kind.operators() {
                        match op {
                            None => menu = menu.separator(),
                            Some(op) => {
                                let op = *op;
                                let me = me.clone();
                                menu = menu.item(PopupMenuItem::new(op.label(kind)).checked(op == current_op).on_click(
                                    move |_, _, cx| {
                                        _ = me.update(cx, |this, cx| {
                                            if let Some(cond) = this.conditions.get_mut(ix) {
                                                cond.op = op;
                                            }
                                            cx.notify();
                                        });
                                    },
                                ));
                            }
                        }
                    }
                    menu
                });
            let value_input = |input: &Entity<InputState>, id: &'static str| {
                div().flex_1().min_w_0().child(
                    Input::new(input)
                        .id((id, cond.id))
                        .small()
                        .h(rems(1.8667))
                        .aria_label("Value")
                        .font_family(theme.mono_font_family.clone()),
                )
            };
            rows = rows.child(
                h_flex()
                    .id(("filter-condition", cond.id))
                    .gap_2()
                    .items_center()
                    .child(column_picker)
                    .child(op_picker)
                    .when(cond.op.takes_value(), |this| this.child(value_input(&cond.value, "filter-value")))
                    .when(cond.op == FilterOp::Between, |this| {
                        this.child(div().text_xs().text_color(theme.muted_foreground).child("and"))
                            .child(value_input(&cond.value2, "filter-value-2"))
                    })
                    .when(!cond.op.takes_value(), |this| this.child(div().flex_1()))
                    .child(
                        Button::new(("remove-condition", cond.id))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .accessibility_label("Remove condition")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if ix < this.conditions.len() {
                                    this.conditions.remove(ix);
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        v_flex()
            .id("filter-rows")
            // 560 px less the popover's padding, as the board's popover.
            .w(rems(35.7333))
            .gap_2()
            .child(
                h_flex()
                    .h(rems(1.8667))
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Where")
                    .child(
                        h_flex()
                            .id("filter-match")
                            .gap(px(2.))
                            .p(px(2.))
                            .rounded(theme.radius)
                            .bg(theme.muted)
                            .child(segment("filter-all", "All of", !any).on_click(cx.listener(|this, _, _, cx| {
                                this.any = false;
                                cx.notify();
                            })))
                            .child(segment("filter-any", "Any of", any).on_click(cx.listener(|this, _, _, cx| {
                                this.any = true;
                                cx.notify();
                            }))),
                    )
                    .child("these conditions"),
            )
            .child(rows)
            .when_some(self.problem.clone(), |this, problem| {
                this.child(div().id("filter-problem").text_xs().text_color(theme.danger).child(problem))
            })
            .child(
                h_flex()
                    .pt_1()
                    .justify_between()
                    .items_center()
                    .child(
                        Button::new("add-condition")
                            .ghost()
                            .xsmall()
                            .icon(AppIcon::Add)
                            .label("Add condition")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_condition(0, window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("apply-filters")
                            .primary()
                            .xsmall()
                            .label("Apply")
                            .disabled(self.columns.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(op: FilterOp, ty: &str, v: &str) -> Filter {
        Filter::new("c", ty, op, v)
    }

    #[test]
    fn local_matches_by_type() {
        assert!(local_match(&f(FilterOp::Gt, "int4", "9"), Some("10")), "numbers compare as numbers");
        assert!(!local_match(&f(FilterOp::Gt, "text", "9"), Some("10")), "text compares as text");
        assert!(local_match(&f(FilterOp::Eq, "numeric", "1.50"), Some("1.5")));
        assert!(local_match(&f(FilterOp::Contains, "text", "UND"), Some("refunded")));
        assert!(local_match(&f(FilterOp::StartsWith, "text", "ref"), Some("Refunded")));
        assert!(!local_match(&f(FilterOp::Eq, "text", "x"), None));
        assert!(local_match(&f(FilterOp::IsNull, "text", ""), None));
        assert!(local_match(&f(FilterOp::IsTrue, "bool", ""), Some("true")));
        let between = Filter { value2: "20".into(), ..f(FilterOp::Between, "int8", "10") };
        assert!(local_match(&between, Some("10")) && local_match(&between, Some("20")) && !local_match(&between, Some("21")));
    }

    #[test]
    fn local_filters_treat_null_as_sql_does_and_text_eq_exactly() {
        // NULL passes only IS NULL: not "≠ x", not "does not contain x".
        assert!(!local_match(&f(FilterOp::Ne, "text", "x"), None));
        assert!(!local_match(&f(FilterOp::NotContains, "text", "x"), None));
        assert!(!local_match(&f(FilterOp::IsNotNull, "text", ""), None));
        assert!(local_match(&f(FilterOp::IsNotNull, "text", ""), Some("")), "an empty string is a value");
        // "Filter by this value" on text is exact: case counts.
        assert!(local_match(&f(FilterOp::Eq, "text", "Paid"), Some("Paid")));
        assert!(!local_match(&f(FilterOp::Eq, "text", "Paid"), Some("paid")));
        assert!(local_match(&f(FilterOp::Ne, "text", "Paid"), Some("paid")));
        // The LIKE operators ignore case beyond ASCII.
        assert!(local_match(&f(FilterOp::EndsWith, "text", "STRASSE"), Some("Hauptstrasse")));
        assert!(local_match(&f(FilterOp::Contains, "text", "ÜB"), Some("über")));
        assert!(local_match(&f(FilterOp::NotContains, "text", "x"), Some("abc")));
        // Booleans as each engine prints them.
        assert!(local_match(&f(FilterOp::IsFalse, "bool", ""), Some("f")));
        assert!(local_match(&f(FilterOp::IsTrue, "tinyint", ""), Some("1")));
        assert!(!local_match(&f(FilterOp::IsTrue, "bool", ""), Some("false")));
        // Numbers by value, whatever their scale.
        assert!(local_match(&f(FilterOp::Le, "numeric", "10"), Some("9.999")));
        assert!(local_match(&f(FilterOp::Lt, "int8", "-1"), Some("-2")));
    }

    #[test]
    fn limit_labels() {
        assert_eq!(limit_label(Some(10_000)), "10,000");
        assert_eq!(limit_label(None), "No limit");
    }
}

/// Why rows can't be edited on connection `id`: "nfs-prod is read-only, so
/// rows can’t be edited." `None` when the connection allows writes.
pub(crate) fn read_only_reason(id: Uuid, cx: &App) -> Option<String> {
    let profile = ConnectionRegistry::global(cx).read(cx).profile(id)?;
    profile.read_only.then(|| format!("{} is read-only, so rows can’t be edited.", profile.display_name()))
}
