//! What sits around a query tab's results grid, and what it asks of it:
//!
//! - the query block of a table tab, above its output tabs, on one line: the
//!   table query read-only, then Filter (its popover holds what is set and
//!   the conditions), Limit and run (⌘0); dimmed with "Showing statement N ·
//!   Show table" while the grid shows your own results. Every change re-runs
//!   the table query;
//! - in a regular tab, pills sort and filter the fetched rows only ("on N
//!   fetched rows"), shown once there is something to show;
//! - find in results, paging (Load more, Load all), and edit mode: each
//!   edit runs as it is made, then Commit or Roll back.
//!
//! [`ResultsControls`] owns that state. The query tab holds one, hands it
//! each grid it shows ([`ResultsControls::attach`]) and draws its parts;
//! the controls reach back to the tab only through its public hooks
//! (`set_table_query_sql`, `run_table_query`), always deferred so they never
//! re-enter a tab that is being updated.
//!
//! This file owns the data: [`ResultsControls`], the grid on show, the stale
//! rows reasons, its constructor, accessors and `attach`. Behaviour lives in
//! the child modules, one responsibility each (an `impl ResultsControls` is
//! split across them); a new method goes in the child that owns its
//! responsibility.
//!
//! - query_bar: what sort, filter, group, Limit, find and Run do to the query
//! - filter_panel: the filter popover's conditions
//! - render: drawing the Edit toggle, query block, pills bar and paging line
//! - paging: Load more / Load all, the row-limit note
//! - edit_check: whether the table can be edited ([`EditAvailability`])
//! - edit_mode: edit mode on and off, and asking before changes are left
//! - edit_driver: running the edits one at a time, Commit and Roll back
//! - edit_rows: typed values into the journal, deleting and adding rows
//! - edit_undo: taking one change back
//! - edit_watch: typing keeps the transaction open; a slow statement is said
//! - edit_reread: the changes following their rows when the query runs again
//! - edit_diff: the open changes as the diff table, in the grid's place
//! - journal: the order edits run in, and what is kept when they fail
//! - edit_db: the journal's calls to the database, and their answers
//! - edit_view: the edit strip, the open line and the band
//! - edit_leave: the dialogs edit mode asks
//! - saved: the rows the server read back put into the grid, and what is said
//! - agent: an agent's filters, notes and reads in a table tab
//! - column_menu, views_ui: the column menu and the recent Views list
//! - held_rows: the rows' keyboard and chosen cell while a run replaces them
//! - keys: the table's foreign keys on its grid and in the line under it
//! - follow: following a key: the menu, where it goes and what the landing shows
//!
//! Not here: the grid itself (`crate::grid`), the edit's statements and
//! transaction (`jnana_db`), the tab that holds the controls (`crate::tab`).

use std::rc::Rc;


use gpui_kit::base::TestSupportExt as _;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::table::TableState;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Context, Entity, EventEmitter, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    WeakEntity, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_db::sql::{DEFAULT_TABLE_LIMIT, Filter, FilterKind, FilterOp, LIMIT_CHOICES, TableQuery, TableRef};
use jnana_db::{Column, Engine, Gated, LiteralStyle, MetaError, MetaRequest, MetaSlot, ObjectKind, Outcome, RunRequest, ValueKind};
use jnana_ui::AppIcon;
use jnana_ui::actions::QUERY_CONTEXT;
use jnana_ui::system::{BottomLine, Chip, Paging, SetLine, Tone};
use uuid::Uuid;

use crate::find::{FindBar, FindEvent};
use crate::grid::{EmptyNote, Fetch, GridRequest, ResultsGrid};
use crate::logic::compare_cells;
use crate::tab::QueryTab;

mod agent;
mod column_menu;
mod column_use;
mod edit_check;
mod edit_db;
mod edit_diff;
mod edit_driver;
mod edit_leave;
mod edit_mode;
mod edit_reread;
mod edit_rows;
mod edit_undo;
mod edit_watch;
#[cfg(any(test, feature = "test-support"))]
mod edit_stand_in;
mod edit_view;
mod filter_panel;
mod follow;
mod held_rows;
mod journal;
mod keys;
mod paging;
mod query_bar;
mod render;
mod saved;
mod views_ui;
pub use agent::{AfterSave, AgentAdded, AgentCard, AgentCell, AgentEdit, AgentEditRefusal, AgentFilter, AgentHeld, AgentOutcome, AgentRan, AgentRunRefused, AgentTicket, CardRow, EndedBy, LastEnd, PendingChange, PendingState, PlannedCell, PlannedDelete, PlannedEdit, PlannedRow, RefusedChange, TableRows, filter_op, not_null_error};
pub use edit_check::EditAvailability;
pub(crate) use edit_mode::Leaving;
#[cfg(any(test, feature = "test-support"))]
pub use edit_stand_in::StandInEdits;
use edit_check::TableMeta;
use filter_panel::{FilterPanel, FilterPanelEvent};
pub(crate) use paging::limit_note;
pub(crate) use query_bar::local_match;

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

/// "100", "1,000", "No limit".
fn limit_label(limit: Option<usize>) -> String {
    match limit {
        Some(n) => jnana_db::fmt::count(n as u64),
        None => "No limit".into(),
    }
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
    /// Whether "Load more" can fetch more.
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
    /// The table query last sent: what the grid on show holds (the bar goes
    /// back to it when a change waits for open edits to end).
    applied: TableQuery,
    /// The bar as column use was last counted from (`column_use`).
    last_counted: TableQuery,
/// `applied` was sent and nothing has refused, cancelled or failed it.
    ran: bool,
    /// The last table query sent was refused, cancelled or failed.
    load_failed: bool,
    /// A table tab's query line shows all of its lines.
    query_open: bool,
    /// The table query's SQL, kept until the query changes (the block is
    /// drawn with every frame of the tab).
    sql_shown: Option<(TableQuery, SharedString)>,
    /// The query the SQL last handed to the tab to run was composed from.
    composed: Option<(TableQuery, String)>,
    /// The edits, their transaction and what is in flight.
    edits: edit_driver::Driver,
    meta: TableMeta,
    shown: Option<Shown>,
    /// A table tab's grid last attached with the table query's rows: an open
    /// panel goes on from it to the grid that replaces it.
    panel_from: Option<Entity<TableState<ResultsGrid>>>,
    /// The rows' keyboard and chosen cell while a run replaces them.
    held_rows: Option<held_rows::HeldRows>,
    /// Edit mode is on (it stays on across a re-run of the table query).
    editing: bool,
    /// Where the keyboard was when the user turned edit mode on.
    came_from: Option<gpui_kit::FocusHandle>,
    find: Entity<FindBar>,
    filters: Entity<FilterPanel>,
    filters_open: bool,
    /// A table tab's Filter button: the keyboard goes back to it when its
    /// popover closes.
    filter_focus: gpui_kit::FocusHandle,
    /// "Load more" or "Load all" fetching.
    paging: Option<Task<()>>,
    /// Whether the page on its way is "Load all"'s.
    paging_all: bool,
    /// What the bottom line says of a page the user (or an agent) stopped.
    pub(crate) page_stopped: Option<String>,
    /// The fetch that ended early was the user's own cancel: the bottom line
    /// says "cancelled" for it, "stopped" for anything else.
    pub(crate) own_cancel: bool,
    /// Why the last changed rows weren't read back.
    unread: Option<SharedString>,
    /// The last edit check was replaced in the metadata queue by another
    /// table tab's (it runs again when this tab is in front).
    meta_superseded: bool,
    /// The edit check failed once and is being asked again.
    meta_asked_again: bool,
    /// An agent's note under the grid (phase 9c): its name and the note.
    agent_note: Option<(String, String)>,
    /// The table query as an agent last set it (17l): while the bar still
    /// shows it, its Filter button and chips carry the agent's tint.
    agent_set: Option<TableQuery>,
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
    /// Who hears a follow from the grid (`keys`).
    follow: Option<crate::grid::FollowHandler>,
    /// What an empty result of this query means (`keys::set_landing`).
    landing: Option<(TableQuery, EmptyNote)>,
    /// The filters a follow landed with: no recent view until they change.
    landed: Option<Vec<Filter>>,
    /// A landing's rows aren't in yet: its key cell is selected then, and
    /// the keyboard goes into the grid if the tab itself has it.
    arriving: bool,
    /// A follow (in a new tab: `true`) pressed before it could be done.
    follow_asked: Option<bool>,
    /// Followed to from another table of the trail.
    behind: bool,
    /// The table tab's own focus, to tell that the keyboard is there.
    tab_focus: Option<gpui_kit::FocusHandle>,
    /// The follow menu, open at a cell.
    follow_menu: Option<follow::OpenFollowMenu>,
    _meta_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ResultsControls {
    pub fn new(tab: WeakEntity<QueryTab>, connection: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let find = cx.new(|cx| FindBar::new(window, cx));
        let filters = cx.new(|_| FilterPanel::default());
        let subscriptions = vec![
            cx.subscribe_in(&find, window, Self::on_find_event),
            cx.subscribe_in(&filters, window, |this, _, event: &FilterPanelEvent, window, cx| match event {
                FilterPanelEvent::Apply { filters, any } => {
                    this.filters_open = false;
                    // Back to the button, before the popover would give the
                    // keyboard to where it was.
                    if this.table.is_some() {
                        this.filter_focus.focus(window, cx);
                    }
                    this.query.filters = filters.clone();
                    this.query.any = *any;
                    this.query_changed(window, cx);
                }
                // A table tab's applied condition goes at once, as its chip
                // did; a query tab's waits for Apply.
                FilterPanelEvent::Removed(filter) => {
                    if this.table.is_some()
                        && let Some(ix) = this.query.filters.iter().position(|f| f == filter)
                    {
                        this.remove_filter(ix, window, cx);
                    }
                }
            }),
            cx.observe_in(&jnana_connections::ForeignKeys::global(cx), window, |this, _, window, cx| this.keys_arrived(window, cx)),
        ];
        Self {
            tab,
            connection,
            table: None,
            query: TableQuery::default(),
            applied: TableQuery::default(),
            last_counted: TableQuery::default(),
            ran: false,
            load_failed: false,
            query_open: false,
            sql_shown: None,
            composed: None,
            edits: Default::default(),
            meta: TableMeta::Unknown,
            shown: None,
            panel_from: None,
            held_rows: None,
            editing: false,
            came_from: None,
            find,
            filters,
            filters_open: false,
            filter_focus: cx.focus_handle(),
            paging: None,
            paging_all: false,
            page_stopped: None,
            own_cancel: false,
            unread: None,
            meta_superseded: false,
            meta_asked_again: false,
            agent_note: None,
            agent_set: None,
            stale: None,
            views_open: false,
            views_menu: None,
            view_at: 0,
            pending_view: None,
            aggregates: Default::default(),
            column_menu: None,
            follow: None,
            landing: None,
            landed: None,
            arriving: false,
            follow_asked: None,
            behind: false,
            tab_focus: None,
            follow_menu: None,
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

    /// The tab is sending the table query to the server now.
    pub(crate) fn table_run_sent(&mut self, cx: &mut Context<Self>) {
        // Until it ends, no edit is sent ([`Self::read_done`]).
        self.edits.reading = true;
        // An edit check that failed (a server that didn't answer) is asked
        // again with the rows.
        if matches!(self.meta, TableMeta::Failed(_)) {
            self.meta = TableMeta::Unknown;
            self.meta_asked_again = false;
        }
        self.applied = self.query.clone();
        self.ran = true;
        self.load_failed = false;
        cx.notify();
    }

    /// The table query sent did not run: refused, cancelled or failed. Run
    /// keeps its "not yet run" dot.
    pub(crate) fn table_run_failed(&mut self, cx: &mut Context<Self>) {
        self.ran = false;
        self.load_failed = true;
        // The tab says what the load ran into; there is nothing to follow.
        self.follow_asked = None;
        cx.notify();
    }

    /// Whether the query shown has not been run (Run's dot).
    pub fn is_query_pending(&self) -> bool {
        !self.ran || self.query != self.applied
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
        self.seen_query();
        self.ran = false;
        self.load_failed = false;
        self.sql_shown = None;
        self.meta = TableMeta::Unknown;
        self.hear_follows(cx);
        cx.notify();
    }

    /// [`Self::table_sql`], written again only when the query has changed.
    fn shown_sql(&mut self, cx: &App) -> Option<SharedString> {
        let query = self.written(&self.query, cx);
        let table = self.table.as_ref()?;
        if let Some((shown, sql)) = &self.sql_shown
            && *shown == query
        {
            return Some(sql.clone());
        }
        let sql = SharedString::from(jnana_db::sql::table_query(table.engine, &table.target, &query));
        self.sql_shown = Some((query, sql.clone()));
        Some(sql)
    }

    /// How the session this tab's SQL goes to writes literals: the one the
    /// tab holds, else as the server said at sign-in, never another tab's.
    /// (Read from the registry alone: the tab may be in the middle of an
    /// update.)
    fn literal_style(&self, cx: &App) -> LiteralStyle {
        let Some(connection) = self.connection else { return LiteralStyle::default() };
        let registry = ConnectionRegistry::global(cx).read(cx);
        let held = registry.session_of(self.tab.entity_id()).filter(|k| k.connection == connection);
        registry.literal_style(connection, held)
    }

    /// Notes that `sql` was composed from the bar's query now, so that it
    /// can be written again once the tab has its session.
    pub(crate) fn note_composed(&mut self, sql: &str) {
        self.composed = Some((self.query.clone(), sql.to_string()));
    }

    /// `sql` as the session the tab now holds reads it. What is written so
    /// is what was composed from then on: sent again, it is written again.
    pub(crate) fn for_session(&mut self, sql: String, cx: &App) -> String {
        let (Some((query, composed)), Some(t)) = (&self.composed, &self.table) else { return sql };
        if *composed != sql {
            return sql;
        }
        let (query, rewritten) = (query.clone(), jnana_db::sql::table_query(t.engine, &t.target, &self.written(query, cx)));
        self.composed = Some((query, rewritten.clone()));
        rewritten
    }

    /// `query` with its literals to be written as that session reads them.
    fn written(&self, query: &TableQuery, cx: &App) -> TableQuery {
        TableQuery { style: self.literal_style(cx), ..query.clone() }
    }



    /// The query the rows on show came from, when the query line has been
    /// given another since, one that has brought no rows. `None` where the
    /// line and the rows agree.
    pub fn older_rows_query(&self, cx: &App) -> Option<TableQuery> {
        self.table.as_ref()?;
        let of = self.grid()?.read(cx).delegate().rows_of.clone()?;
        (of != self.query).then_some(of)
    }

    /// The SQL of the rows on show: the query line's, unless they are from
    /// before it ([`Self::older_rows_query`]).
    pub fn rows_sql(&self, cx: &App) -> Option<String> {
        let t = self.table.as_ref()?;
        let query = self.older_rows_query(cx).unwrap_or_else(|| self.query.clone());
        Some(jnana_db::sql::table_query(t.engine, &t.target, &self.written(&query, cx)))
    }

    /// Whether the last table query sent was refused, cancelled or failed.
    pub fn load_failed(&self) -> bool {
        self.load_failed
    }

    /// The table query's SQL; `None` in a regular tab.
    pub fn table_sql(&self, cx: &App) -> Option<String> {
        let t = self.table.as_ref()?;
        Some(jnana_db::sql::table_query(t.engine, &t.target, &self.written(&self.query, cx)))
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
        Some(crate::table_state::TableState::from_query(&self.query))
    }

    /// Puts a kept table query bar back, without running it (the tab runs
    /// it). The table query's SQL; `None` in a regular tab.
    pub fn apply_table_state(&mut self, state: &crate::table_state::TableState, cx: &mut Context<Self>) -> Option<String> {
        self.table.as_ref()?;
        self.query = state.to_query();
        self.seen_query();
        self.filters_open = false;
        cx.notify();
        self.table_sql(cx)
    }

    /// Another table of the trail takes the tab: what floats over this one
    /// closes, and a page on its way stops (`Some`: what to say of it).
    pub(crate) fn put_away(&mut self, cx: &mut Context<Self>) -> Option<String> {
        self.filters_open = false;
        self.views_open = false;
        self.views_menu = None;
        self.column_menu = None;
        // Leaving takes back a follow still waiting here.
        self.follow_asked = None;
        // Its counts stop with it.
        self.follow_menu = None;
        self.stop_page(&jnana_db::CancelledBy::User, cx)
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
        // The grid is attached when its columns arrive, with no rows yet, and
        // again when the run is over: whether the server has more is judged
        // by the rows there now, not by the observer having seen them arrive.
        let limit = if from_table && self.table.is_some() { self.applied.limit } else { self.query.limit };
        if let Some(shown) = self.shown.as_mut().filter(|s| s.table == table.downgrade()) {
            if !shown.paged {
                shown.has_more = more_on_server(table.read(cx).delegate(), shown.from_table, limit);
            }
            if from_table {
                self.land(table, window, cx);
            }
            return;
        }
        // The panel with a cell's whole value stays open over a re-run.
        if from_table
            && self.table.is_some()
            && let Some(old) = self.panel_from.replace(table.clone())
            && old != *table
        {
            // The keyboard goes with the rows, as noted when the run
            // started (`held_rows`).
            self.hand_over(&old, table, window, cx);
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
        // The rows are of the query sent, which a change made since (and not
        // run) no longer matches.
        let applied = if from_table && self.table.is_some() { self.applied.clone() } else { self.query.clone() };
        let server_sort = if from_table { applied.sorts.first().cloned() } else { None };
        let find = self.find.read(cx).is_open().then(|| self.find.read(cx).query(cx));
        // Why the table query's result is empty: its filters, or the table.
        let empty_note = match (&self.table, from_table) {
            (Some(_), true) if self.landing.as_ref().is_some_and(|(q, _)| *q == applied) => self.landing.as_ref().map(|(_, note)| note.clone()),
            (Some(t), true) if applied.filters.is_empty() => Some(EmptyNote::EmptyTable(t.target.name.clone())),
            (Some(t), true) => Some(EmptyNote::Filtered { filters: applied.filters.len(), table: t.target.name.clone() }),
            _ => None,
        };
        let of_table = from_table && self.table.is_some();
        table.update(cx, |t, cx| {
            let grid = t.delegate_mut();
            // Kept by the grid from its first rows: a later attach may find
            // another query in the line.
            if of_table && grid.rows_of.is_none() {
                grid.rows_of = Some(applied.clone());
            }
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
                grid.query_locally(local, cx);
            }
            grid.search(find.as_deref(), cx);
            cx.notify();
        });
        let limit = if from_table && self.table.is_some() { self.applied.limit } else { self.query.limit };
        let has_more = more_on_server(table.read(cx).delegate(), from_table, limit);
        let subscription = cx.observe(table, |this, table, cx| {
            // A streamed fetch grows the grid: keep "Load more" honest and
            // the find count current.
            let limit = this.applied.limit;
            if let Some(shown) = this.shown.as_mut()
                && !shown.paged
            {
                shown.has_more = more_on_server(table.read(cx).delegate(), shown.from_table, limit);
            }
            this.sync_find_label(cx);
            this.keep_selected_way(&table, cx);
            // A cell left with a new value: its statement is next.
            this.take_typed(cx);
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
            let engine = self.table.as_ref().map(|t| t.engine);
            let open = self.filters_open;
            self.filters.update(cx, |f, cx| f.arrive(columns, engine, open, window, cx));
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
        self.unread = None;
        self.apply_keys(cx);
        self.keep_selected_way(table, cx);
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
                self.land(table, window, cx);
            }
        }
        self.sync_find_label(cx);
        cx.notify();
    }

    fn grid(&self) -> Option<Entity<TableState<ResultsGrid>>> {
        self.shown.as_ref().and_then(|s| s.table.upgrade())
    }

    /// Whether the tab sends nothing now (a lost session that waits for
    /// Reconnect), in the words for it; the tab says so too. Asked before
    /// this grid's own work takes a session. Never while the tab is being
    /// updated. The tab is told once this update is over: its telling can
    /// reach back into these controls.
    fn held(&self, cx: &mut App) -> Option<&'static str> {
        let tab = self.tab.upgrade()?;
        let why = {
            let tab = tab.read(cx);
            tab.refuses_runs(cx)?;
            if tab.is_reconnecting() { "still reconnecting" } else { "choose Reconnect first" }
        };
        cx.defer(move |cx| {
            tab.update(cx, |tab, cx| {
                tab.hold_send(cx);
            })
        });
        Some(why)
    }

    /// This grid sends something of the tab's: the tab's bar stops saying
    /// nothing has run. Told once this update is over.
    fn ran_on_server(&self, cx: &mut App) {
        let tab = self.tab.clone();
        cx.defer(move |cx| _ = tab.update(cx, |tab, cx| tab.something_ran(cx)));
    }

    /// A query connection of the tab's connection for this grid's own work
    /// (paging, applying edits); `None` without a tab.
    fn acquire(&self, cx: &mut App) -> Option<Result<jnana_db::Acquire, jnana_db::AcquireError>> {
        let tab = self.tab.upgrade()?;
        Some(crate::tab::QueryTab::acquire_for(&tab, cx))
    }
}

/// Whether the server may hold more rows than `grid` does: a table query
/// that reached its limit or was stopped part-way, or a statement cut at the
/// row limit.
fn more_on_server(grid: &ResultsGrid, from_table: bool, limit: Option<usize>) -> bool {
    if from_table {
        grid.fetch() == Fetch::Stopped || limit.is_some_and(|l| grid.fetched_rows() >= l)
    } else {
        grid.truncated()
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
pub(crate) fn reveal(grid: &Entity<TableState<ResultsGrid>>, (row, col): (usize, usize), cx: &mut App) {
    grid.update(cx, |t, cx| {
        t.scroll_to_row(row, cx);
        ResultsGrid::show_column(t, col, cx);
    });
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
