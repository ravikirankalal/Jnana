//! A query tab: the SQL editor over the output (the results grid, and the
//! plan after an Explain), running statements on the tab's connection.
//!
//! The output area (phase 29) is a row of tabs: this tab's Activity, pinned
//! at the left, and one tab per result of the last run. Everything that used
//! to be a message is a block in Activity, under the run that produced it or
//! as one of the tab's own rows ([`not_sent`]).
//!
//! This file owns the tab's data: [`QueryTab`] and the small types around it,
//! and its constructor. Behaviour lives in the child modules, one
//! responsibility each (an `impl QueryTab` is split across them); keep it
//! that way — a new method goes in the child that owns its responsibility,
//! a new responsibility gets a new child, and nothing but data and `new`
//! comes back here.
//!
//! - run: starting, launching and finishing a run, and what a run sends
//! - run_commands: the run / cancel commands, confirmation state, held COMMIT
//! - lease: the held query connection, waiting for one, schema, Reconnect
//! - explain: Explain and the Plan output
//! - results_ui: the shown result: select, receipts, cell menu, Copy, Raw, Export
//! - output_ui: drawing the output bar, receipt, Raw view and results body
//! - render: the tab's `Render`, `Focusable` and its key actions
//! - editor_sync: title, statements and text marks, registry events, problems
//! - editor_tools_ui: Format, Wrap and Find in the editor's corner
//! - tab_api / table_api: the tab's accessors for the app, and a table tab's
//! - agent_ui, agent_work, names_ui, gate_ui, session_ui, file_tab, gutter,
//!   ghost, history_ui, statements_dialog, log, log_ui, output_tabs, not_sent,
//!   waiting, sqlplus,
//!   table_tab: one feature each, as their own headers say
//! - blind_keys: what is typed while a table tab's rows aren't there
//! - trail: the tables a table tab went through by foreign key
//!
//! Not here: the results grid (`crate::grid`), the table query bar
//! (`crate::table_query`), the database (`jnana_db`).

use gpui_kit::base::TestSupportExt as _;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::base::SelectableText;
use gpui_kit::component::input::{
    Editor, EditorState, Enter as InputEnter, Escape as InputEscape, GutterDecoration, GutterDecorationCollection, IndentInline,
    InputEvent, MoveDown, MoveEnd, MoveRight, MoveToNextWord, MoveUp, RangeDecoration, RangeDecorationCollection,
    RangeDecorationStyle, TextDecoration, TextDecorationCollection,
};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::table::{DataTable, TableEvent, TableState};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    Anchor,
    App, AppContext as _, ClipboardItem, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, anchored,
    deferred, div, prelude::FluentBuilder as _, px, relative, rems,
};
use jnana_connections::{ConnStatus, ConnectionRegistry, RegistryEvent, SessionKey};
use jnana_db::{
    AcquireError, CancelPath, CancelUnavailable, CancelledBy, Engine, Epoch, ErrorKind, Gated, Plan, ResultSet, RunHandle, RunRequest, StreamEvent, StreamOutcome,
    Lease, TxnId, UserSession, fmt,
};
use jnana_ui::{AppIcon, AppPrefs, OutputDock, PaneLayout, ProgressBar, Shortcut};
use jnana_ui::system::{EmptyState, LoadingRow};
use jnana_ui::actions::{
    CancelRun, CopyCell, CopyResults, CopyRow, DockOutput, ExplainAnalyze, ExplainStatement, FormatSql, MaximizeOutput,
    NewConnection, NewTableTab, OpenPalette, OpenStatements, QUERY_CONTEXT, RESULTS_CONTEXT, RunScript, RunStatement, RunStatementN, RunTableQuery,
    ShowHistory, ShowSuggestions, ShowWholeValue, TogglePinColumn, ToggleOutput, ToggleRawResults,
};
use uuid::Uuid;

use crate::grid::{BACKGROUND_ROWS, Fetch, ResultsGrid};
use crate::complete::SqlCompletions;
use crate::export::ExportFormat;
use crate::formats::{FormatOptions, ResultRows, TextFormat};
use crate::plan::PlanGrid;
use crate::logic::{derive_title, export_table_name, extra_keyword_ranges, quoted_ident_ranges};
use crate::sql_layout::format_sql;
use crate::messages::{self, Message, Tone};
use crate::pins;
use crate::file::ScriptFile;
use crate::statements::Statements;
use crate::suggest::Key;

mod agent_ui;
pub use agent_ui::LineEdit;
mod agent_work;
pub use agent_work::{AgentTableOpened, CodeRunStep, DeleteAnswer, DeleteRefusal};
mod file_tab;
mod gate_ui;
pub use gate_ui::{confirmation_buttons, confirmation_question, CONFIRM_CANCEL};
mod gutter;
mod history_ui;
use history_ui::editor_context_menu;
mod session_ui;
pub use gutter::GutterBadge;
pub use session_ui::{LostStrip, NotRestored, Replay};
mod ghost;
mod names_ui;
pub use names_ui::AgentNameOutcome;
mod statements_dialog;
mod log;
mod log_ui;
mod log_view;
mod opened;
mod output_tabs;
pub(crate) mod not_sent;
mod blind_keys;
mod table_tab;
mod waiting;
mod editor_sync;
mod editor_tools_ui;
mod explain;
mod card;
pub use card::CardSql;
mod lease;
pub use lease::Left;
mod output_ui;
use output_ui::{empty_state, loading_state, split_duration};
#[cfg(test)]
use output_ui::running_label;
mod render;
mod results_ui;
use results_ui::{CopyScope, RawKey, selected_rows};
#[cfg(test)]
use results_ui::file_stem;
mod run;
#[cfg(any(test, feature = "test-support"))]
use run::run_text;
mod run_commands;
mod sqlplus;
pub use sqlplus::SqlPlusStop;
mod tab_api;
mod table_api;
mod trail;
pub use trail::TableStop;
pub(crate) use trail::condition;
#[cfg(test)]
mod trail_tests;
#[cfg(test)]
mod edit_tests;
#[cfg(test)]
mod column_use_tests;
#[cfg(test)]
mod opened_tests;
#[cfg(test)]
mod ui_tests;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod cell_tab_tests;
#[cfg(test)]
mod long_cell_tests;
#[cfg(test)]
mod whole_value_tests;
#[cfg(test)]
mod edge_tests;

/// Numbers "Query N" titles across the app's tabs.
static NEXT_QUERY_NUMBER: AtomicUsize = AtomicUsize::new(1);

/// How often the elapsed time of a running statement is redrawn.
const TICK: Duration = Duration::from_millis(100);

/// What an empty editor says (the run shortcut in the platform's words).
const EMPTY_EDITOR_HINT: &str = if cfg!(target_os = "macos") {
    "Write a query. ⌘↵ runs the statement at the cursor."
} else {
    "Write a query. Ctrl+Enter runs the statement at the cursor."
};

/// What an agent is told when it tries to edit a table tab's SQL (phase 22:
/// a table tab has no editor; its one query is the bar's).
pub const TABLE_TAB_HAS_NO_EDITOR: &str =
    "A table tab has no SQL editor: its query is the table query bar's. Open a query tab to write SQL.";

/// The key context of a table tab (phase 22): its bindings (⌘↵ runs the
/// table query, ⌘F finds in results, ⌥⌘[ ⌥⌘] step through views) win over
/// the query tab's.
const TABLE_TAB_CONTEXT: &str = jnana_ui::actions::TABLE_CONTEXT;

/// How long the Copy button says what it copied.
const COPIED_FOR: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryTabEvent {
    TitleChanged,
    RunningChanged,
    /// 1-based line and column of the editor's cursor.
    CursorMoved { line: usize, col: usize },
    /// The tab got a file, or another one (first save, Save As).
    FileChanged,
    /// The file's save state changed (the unsaved dot, the bars).
    SaveStateChanged,
    /// The tab started or stopped waiting for a query connection (every
    /// one of its connection's is busy).
    WaitingChanged,
    /// The waiting panel's Show connections: the window opens the
    /// connection's Connections popover.
    ShowConnections(Uuid),
    /// A tab link in the waiting panel: the window brings that tab to the
    /// front.
    ShowTab(gpui_kit::EntityId),
    /// The agent strip's Step chip: the window shows that step on the
    /// Agent page.
    ShowAgentStep(u32),
    /// The tab's confirmation opened ([`QueryTab::confirming`]): a window
    /// with one open blocks agents.
    ConfirmOpened,
    /// The user answered it (or an earlier answer covered it).
    ConfirmAnswered(ConfirmAnswer),
    /// The agent strip's allowance chip: open the switches per kind for
    /// `agent` on `connection`.
    OpenAllowances { connection: Uuid, agent: Option<String> },
    /// The agent strip's ⋯ › Show on the Agent page, with no step to show.
    ShowOnAgentPage,
    /// The agent strip's ⋯ › Release connection…: the app opens the Agent
    /// page with its confirmation and releases there. The tab does nothing
    /// else.
    RequestRelease { connection: Uuid },
    /// The strip's Stop code run during a code run's step (17l): the app
    /// stops run `run` ("c20") as the status header's Stop does.
    StopCodeRun { run: String },
    /// The strip's Stop while an agent's call waits or runs in this table
    /// tab: the app stops it, whatever it is waiting for.
    StopAgentCall,
    /// A table tab shows another table of its trail
    /// ([`QueryTab::table_target`]).
    StopChanged,
    /// A key was followed into a new tab: the app opens `target`'s own,
    /// filtered by `filters`, and hands `note` to its controls
    /// (`ResultsControls::set_landing`, after the filters).
    OpenFollowed {
        target: TableTarget,
        filters: Vec<jnana_db::sql::Filter>,
        said: SharedString,
        note: Option<crate::grid::EmptyNote>,
    },
    /// An agent's delete card opened in this tab ([`QueryTab::ask_delete`]):
    /// Needs you counts it.
    DeleteAsked,
    /// The user (or the app) answered the delete card.
    DeleteAnswered(DeleteAnswer),
    /// The tab's file went to the Trash on the user's Delete: the app
    /// does what it does for a script trashed in the Scripts view (its
    /// tabs keep their text, the Scripts tree follows).
    FileTrashed(PathBuf),
}

/// Which output the lower pane shows.
///
/// Activity is not one of these: it is in front of the output or not
/// ([`QueryTab::activity_front`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    Results,
    /// Shown once a plan has been explained.
    Plan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RunKind {
    /// The selection, else the statement at the cursor (⌘↵).
    Statement,
    /// Statement `n` of the file (0-based): ⌘1–⌘9, the gutter, the
    /// Statements dialog.
    Numbered(usize),
    /// The whole file (⌘⇧↵).
    Script,
    /// File statements `first..=last` (0-based) in one run.
    Range(usize, usize),
    /// The table query of a table tab (⌘0, the grid's table query bar).
    Table,
}

/// A file run at a statement the gate asks about: `at` (0-based) and the
/// `rest` after it. The statements before it run first, then it alone
/// behind the question; on yes the rest follow, asking again at the next
/// one that needs it. Cancel leaves it and the rest not run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ConfirmStop {
    at: usize,
    rest: usize,
    /// The statements before `at` are running (the question comes next).
    prefix: bool,
}

impl ConfirmStop {
    /// What of the run hasn't reached the server: from which statement, and
    /// how many. `running`: a part of it is at the server now.
    fn unsent(self, running: bool) -> (usize, usize) {
        if running && !self.prefix { (self.at + 1, self.rest) } else { (self.at, self.rest + 1) }
    }
}

/// An agent's own COMMIT (or END) that Confirm commits held back
/// ([`QueryTab::held_commit`]): it wasn't sent, and neither were the
/// statements after it; the transaction waits for the user's Commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldCommit {
    /// The file statement (0-based) that commits.
    pub statement: usize,
    /// Its SQL.
    pub sql: String,
    /// How many statements of the run come after it (none of them ran).
    pub rest: usize,
    /// Messages says so (once, when the run ends).
    told: bool,
}

/// What the tab's open confirmation asks about ([`QueryTab::confirming`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmInfo {
    /// The file statement (0-based) it asks about; `None` for a selection
    /// or a run of several statements.
    pub statement: Option<usize>,
    /// The SQL the question is about (the run as sent).
    pub sql: String,
    pub reasons: Vec<jnana_db::Reason>,
}

/// How the user answered a tab's confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmAnswer {
    /// Run anyway (or Run): the run was sent with the token.
    RunAnyway,
    /// Cancel or Esc: nothing of the run was sent.
    Cancelled,
    /// An answer given before ([`QueryTab::run_statement_confirmed`])
    /// covered it; the tab didn't ask.
    AnsweredBefore,
}

/// One statement's output as its receipt tells it ([`QueryTab::output_receipts`]).
#[derive(Debug, Clone, PartialEq)]
pub struct OutputReceipt {
    pub sql: String,
    /// The file statement (0-based) it came from; `None` for a selection or
    /// the table query.
    pub statement: Option<usize>,
    pub elapsed: Duration,
    /// "pending", "rows", "affected" or "error".
    pub body: &'static str,
    /// Rows shown, for a result with rows.
    pub rows: Option<usize>,
    pub affected: Option<u64>,
    /// A failed statement's error as the server gave it, parsed (message,
    /// SQLSTATE, code, position in the statement).
    pub error: Option<jnana_db::error::DbError>,
    /// The same error as text to show (without PostgreSQL's "POSITION: n" line).
    pub error_text: Option<String>,
    /// The error is Jnana's own cancel ([`jnana_db::ErrorKind::Cancelled`]),
    /// not the server's words.
    pub cancelled_here: bool,
    /// The result grid, for a result with rows.
    pub grid: Option<Entity<TableState<ResultsGrid>>>,
    /// The result sets after `grid`'s (MariaDB's CALL), in order.
    pub more: Vec<Entity<TableState<ResultsGrid>>>,
    /// What the server said while it ran, in order: PostgreSQL notices,
    /// MySQL warnings, Oracle DBMS_OUTPUT lines (severity `OUTPUT`).
    pub notices: Vec<jnana_db::Notice>,
    /// Just the DBMS_OUTPUT lines (Oracle), in order.
    pub output: Vec<String>,
}

/// A table of a table tab (schema and name, as the server spells them): the
/// one it is tied to for its whole life, or one its trail went on to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TableTarget {
    schema: SharedString,
    name: SharedString,
}

impl TableTarget {
    pub fn new(schema: impl Into<SharedString>, name: impl Into<SharedString>) -> Self {
        Self { schema: schema.into(), name: name.into() }
    }

    pub fn schema(&self) -> &SharedString {
        &self.schema
    }

    pub fn name(&self) -> &SharedString {
        &self.name
    }
}

/// A table tab's table and its table query: `SELECT * FROM <table> LIMIT
/// 100;` until the grid's table query bar sets another. It runs when the tab
/// opens and with ⌘0 from anywhere in the tab; it is not in the editor.
struct TableTab {
    target: TableTarget,
    sql: SharedString,
}

/// One statement's output.
struct StatementOutput {
    sql: String,
    /// The file statement (0-based) it came from; `None` for a selection or
    /// the table query.
    statement: Option<usize>,
    /// The query's name when it ran: its result tab's, once the file holds
    /// something else at that place.
    name: Option<String>,
    engine: Engine,
    elapsed: Duration,
    /// Read, write or DDL, as the session classified it at exec time
    /// (`None` until the statement is done).
    kind: Option<jnana_db::StatementKind>,
    body: OutputBody,
    /// The result sets after `body`'s, each with a result tab of its own
    /// (MariaDB's CALL).
    more: Vec<Entity<TableState<ResultsGrid>>>,
    /// The server's error text, for a failed statement (with PostgreSQL's
    /// "POSITION: n" line; see [`jnana_db::error`]).
    error: Option<String>,
    /// The error is the answer to a cancel someone asked for (the user, an
    /// agent, Jnana), not a failure: a server's own timeout is not one.
    stopped: bool,
    /// The error is Jnana's own cancel: typed, as no server worded it.
    cancelled_here: bool,
    /// What the server said while it ran: notices, warnings, DBMS_OUTPUT.
    notices: Vec<jnana_db::Notice>,
    /// The agent that ran it (`None`: the user), as its result tab marks it.
    agent: Option<String>,
}

impl StatementOutput {
    /// The grid of result `set` (0: the first), if the statement has it.
    fn table(&self, set: usize) -> Option<&Entity<TableState<ResultsGrid>>> {
        match (set.checked_sub(1), &self.body) {
            (Some(later), _) => self.more.get(later),
            (None, OutputBody::Rows(table)) => Some(table),
            (None, _) => None,
        }
    }
}

enum OutputBody {
    /// Sent to the server; nothing back yet.
    Pending,
    Rows(Entity<TableState<ResultsGrid>>),
    Affected(u64),
    Error,
}

/// A run as sent, to send again with a confirmation's token.
#[derive(Clone)]
struct Relaunch {
    script: String,
    total: usize,
    kind: RunKind,
    base: Option<usize>,
    session: Arc<UserSession>,
    row_limit: usize,
    expect_epoch: Option<Epoch>,
    expect_txn: Option<TxnId>,
    /// Where the run came from, so the run sent again after a yes keeps it.
    source: Option<jnana_db::history::RunSource>,
}

/// The tab's run: it owns its `RunHandle`, so dropping the run (closing
/// the tab, changing its connection) cancels it, then lets it drain.
struct Running {
    /// The engine of the session it runs on.
    engine: Engine,
    handle: Option<RunHandle>,
    /// The table tab's stop it was started on: its events go there
    /// (0 in a query tab).
    stop: u64,
    cancelling: bool,
    /// Oracle's break went unanswered long enough that another Stop ends the
    /// wait.
    stop_again: bool,
    /// Tells the run whose cancel was asked for from a later one.
    asked: usize,
    /// What a Cancel of it was last answered, where the server didn't take
    /// it: what stopping again would cost, or why the press didn't count.
    /// Stands in the running line.
    told: Option<String>,
    /// The query connection the tab holds for the run: until it ends, and
    /// through a confirmation it comes back with (the run is sent again on
    /// the same connection, whose transaction must stay the tab's).
    lease: Option<Lease>,
    _task: Task<()>,
    _ticker: Task<()>,
}

/// A run waiting for a query connection of `connection`: every one is busy
/// (or one is being opened for it). Dropping it leaves the queue.
pub(crate) struct Waiting {
    pub(crate) connection: Uuid,
    pub(crate) since: std::time::Instant,
    /// The file statement (0-based) the run starts at, for the panel's hint.
    pub(crate) statement: Option<usize>,
    pub(crate) _task: Task<()>,
    pub(crate) _ticker: Task<()>,
}

/// The last explained plan.
struct PlanView {
    table: Entity<TableState<PlanGrid>>,
    raw: SharedString,
    analyzed: bool,
    planning_ms: Option<f64>,
    execution_ms: Option<f64>,
    show_raw: bool,
}

struct OpenMenu {
    menu: Entity<PopupMenu>,
    position: Point<Pixels>,
    _subscription: Subscription,
}

/// How much room the output panel takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelSize {
    Normal,
    Maximized,
    /// Only the panel's tab row shows.
    Collapsed,
}

pub struct QueryTab {
    /// A table tab's table and its table query; `None` in a regular tab.
    /// The one on show: this and the fields its stop owns are swapped by
    /// [`trail`].
    table: Option<TableTab>,
    /// The tables gone through by foreign key.
    trail: trail::TableTrail,
    /// Redraws the tab with the controls of a followed table.
    controls_sub: Option<Subscription>,
    /// The table on show was gone back to: the line says when its rows are
    /// from.
    came_back: bool,
    /// The editor's statements, numbered from 1 (kept in step with the text).
    statements: Statements,
    /// The statement ⌘↵ runs: the one at the cursor.
    cursor_statement: Option<usize>,
    /// The stretch the gutter band was last set to.
    band_set: Option<std::ops::Range<usize>>,
    /// The tint down the gutter beside the cursor's statement.
    gutter_band: GutterDecorationCollection,
    /// The statement whose gutter badge is under the pointer.
    gutter_hover: Option<usize>,
    /// What the running (else the last) run was.
    run_kind: Option<RunKind>,
    /// The file statement the run's first statement is; `None` for a
    /// selection or the table query.
    run_base: Option<usize>,
    /// The last run was the whole file and nothing was typed since: the
    /// gutter keeps its ✓ and ✗.
    file_marks: bool,
    /// A file run at a statement the gate asks about ([`ConfirmStop`]).
    confirm_stop: Option<ConfirmStop>,
    /// The statements of a file run that asks, as they read when it was
    /// started, up to its last: it goes on only while they still do.
    file_run_sql: Vec<String>,
    /// The next run adds its results after the last run's (the next part of
    /// a file run that asks, after the ones before it).
    append_outputs: bool,
    /// Where this run's statement 0 is in `outputs`.
    stmt_offset: usize,
    /// The tab's confirmation dialog is open: what it asks about.
    confirming: Option<ConfirmInfo>,
    /// How the user answered the last confirmation of this tab.
    confirm_answer: Option<ConfirmAnswer>,
    /// An answer already given elsewhere (an agent's approval card) for
    /// the next run of one file statement; used once.
    preconfirmed: Option<(usize, Vec<jnana_db::Reason>)>,
    /// The script file the tab is backed by: its path, save state, autosave
    /// and watcher. `None` until a first edit creates it (or never, for a
    /// tab that asks where to save).
    file: Option<ScriptFile>,
    /// The tab's file went to the Trash: the text is unsaved work that only
    /// ⌘S (or Save all) writes again; autosave never recreates the file.
    file_detached: bool,
    /// Where the next run comes from instead of the tab (a palette run):
    /// kept while the run waits for a connection, cleared once it is sent.
    next_run_source: Option<jnana_db::history::RunSource>,
    /// The window the tab lives in, to reload text the watcher reports.
    window_handle: gpui_kit::AnyWindowHandle,
    /// What each run asked for (the SQL of a table query, else the kind), so
    /// headless tests can see a run that has no database to reach.
    #[cfg(any(test, feature = "test-support"))]
    run_requests: Vec<String>,
    /// Plays the statement a file run stopped at instead of running it
    /// (headless tests have no database).
    #[cfg(any(test, feature = "test-support"))]
    test_continue: Option<Box<dyn FnOnce(&mut Self, usize, &mut Window, &mut Context<Self>)>>,
    /// Answers this tab's runs instead of a database (see
    /// [`QueryTab::simulate`]).
    #[cfg(any(test, feature = "test-support"))]
    simulated: Option<test_support::SimulatedRuns>,
    /// Simulated runs name their queries first, as real ones do (see
    /// [`QueryTab::simulate_naming`]).
    #[cfg(any(test, feature = "test-support"))]
    simulated_names: bool,
    /// How long a simulated run's rows take to arrive (at once unless set),
    /// and whether its columns come ahead of them.
    #[cfg(any(test, feature = "test-support"))]
    simulated_late: Option<(std::time::Duration, bool)>,
    /// A late simulated run's rows are still to come.
    #[cfg(any(test, feature = "test-support"))]
    simulated_due: bool,
    /// Keeps keyboard focus in the tab while the editor is hidden (output
    /// maximized), so the tab's and the window's shortcuts keep working.
    focus_handle: FocusHandle,
    /// When a letter was last typed that had no rows to go to.
    typed_blind: Option<std::time::Instant>,
    /// A key still held whose repeats do nothing.
    held_key: Option<blind_keys::Held>,
    /// The tab's own entity id: who borrows from the connection pool.
    me: gpui_kit::EntityId,
    /// A run waiting for a query connection.
    pub(crate) waiting: Option<Waiting>,
    /// The connection the wait was granted, for the action that waited
    /// (taken as soon as it runs again).
    granted: Option<(Uuid, Lease)>,
    /// Who started the current (or last) run: `None` the user, else the
    /// agent's name (its strip's). Its writes, its questions and its
    /// commits are answered by that one's Always allow.
    run_by: Option<String>,
    /// The current (or last) run is one you started: it is never tagged
    /// with an agent's note, though the agent's step is here.
    run_by_you: bool,
    /// An agent's reason was just given: the press that follows is its own
    /// ([`Self::set_next_run_reason`]).
    reason_is_new: bool,
    /// Your press took the place of an agent's run that waited for its
    /// connection.
    agent_wait_replaced: bool,
    /// The table query on its way (or shown last) is one you asked for, so
    /// an agent's note here never tags it.
    table_run_yours: bool,
    /// The agent's own COMMIT in the current (or last) run that waits for
    /// the user's Commit (others' writes are in its transaction).
    held_commit: Option<HeldCommit>,
    /// The SQL*Plus command the current run stops at ([`sqlplus`]).
    sqlplus_stop: Option<SqlPlusStop>,
    /// The statements from the first that couldn't be read from the file
    /// (its number, their texts), left out of the current run.
    unread_rest: Option<(usize, Vec<String>)>,
    /// What the user did that cut the last run short with the tab
    /// ([`lease`]).
    left: Option<Left>,
    /// The agent whose own COMMIT in the current run is sent on a
    /// connection that confirms commits: the Committed line names it.
    commit_allowed_for: Option<String>,
    /// Whose the open transaction is, noted as each run starts
    /// ([`QueryTab::users_txn_open`]): an agent's run started with none
    /// open, and you ran something into one since.
    agents_txn: bool,
    users_ran: bool,
    /// The agent waiting for the user's Commit or Roll back on this tab's
    /// transaction, and its step ([`QueryTab::set_commit_waiter`]).
    commit_waiter: Option<(SharedString, Option<SharedString>)>,
    /// Who wrote the open transaction, as last seen: a rollback Jnana makes
    /// by itself (time ran out, the session ended) names an agent's writes.
    txn_writers: Vec<Option<String>>,
    /// The query connection of a run that came back asking for a yes,
    /// kept until it is answered: yes sends the run again on it.
    confirm_lease: Option<Lease>,
    /// The statements an agent's allowed run was shown for on its card, until
    /// it is sent ([`CardSql`]).
    card: Option<CardSql>,
    /// The last run held to a card wasn't sent: the file had changed.
    off_card: bool,
    /// The query connection the tab's last run (or Explain) went to.
    last_session: Option<SessionKey>,
    /// This tab's Activity: what its runs sent, and their results (phase 29).
    log: log::TabLog,
    /// What draws it, cached ([`log_view`]).
    log_view: Entity<log_view::LogView>,
    /// Activity is in front of the results, in the output area.
    activity_front: bool,
    /// The rows had the keyboard when Activity took it.
    activity_took_rows: bool,
    /// What the row of output tabs remembers between frames ([`output_tabs`]).
    tab_row: output_tabs::TabRow,
    /// The result tabs opened from Activity.
    opened: opened::OpenedTabs,
    /// How many times a cancel has been asked for, counted the moment
    /// [`Self::cancel_by`] is entered. The request itself hops to a tokio
    /// thread (`jnana_ui::on_tokio`), which is outside gpui's deterministic
    /// test scheduler, so a headless test cannot observe whether a cancel
    /// reached the server — only whether the tab set one going. That is the
    /// question Esc raises, so this counter is what the Esc tests assert on.
    cancel_requests: usize,
    /// The running Explain's handle (dropping it cancels the Explain).
    explain_run: Option<RunHandle>,
    connection: Option<Uuid>,
    number: usize,
    title: SharedString,
    editor: Entity<EditorState>,
    cursor: (usize, usize),
    output_kind: OutputKind,
    /// How much room the output panel takes under the editor.
    panel: PanelSize,
    outputs: Vec<StatementOutput>,
    selected_output: usize,
    /// Which of the selected statement's result sets is shown (0: the first).
    selected_set: usize,
    /// The rows of the last run that returned any, kept while a later run
    /// failed without rows of its own (phase 23, q23-run-failed). The grid
    /// goes on showing them rather than throwing away what the user was
    /// reading; `stale` says they are not this run's, and the bottom line
    /// says when they are from so they can never pass for fresh ones.
    kept: Option<StatementOutput>,
    /// When the rows the grid shows landed ("15:18").
    rows_at: Option<SharedString>,
    /// The grid shows [`Self::kept`], not this run's output.
    stale: bool,
    /// The rows in the grid were read inside a transaction the server
    /// rolled back (phase 23): what they showed never became true, and the
    /// bottom line has to say so for as long as they are on screen.
    rows_rolled_back: bool,
    /// The rows were read inside a transaction whose COMMIT was on the wire
    /// when the session ended (phase 23): they may be true and may not.
    rows_commit_unknown: bool,
    /// What this tab has to say, **for the agent**. Since phase 23 it is no
    /// longer drawn anywhere: the user reads Activity instead. It
    /// is not dead state — `agents/file_tools.rs` builds a tool's answer
    /// from it and `automation/query.rs` exports it, so this is how an
    /// agent is told what happened.
    ///
    /// That makes it a duty rather than a leftover: anything written to the
    /// Activity is written here too, and in the same words. If the two drift,
    /// the agent is told something the user cannot see — which is the one
    /// failure this whole phase exists to remove. Add to both, never one.
    messages: Vec<Message>,
    /// The tab's own rows in its Activity: what this run never sent
    /// (phase 23). Never written to the statement log; see [`not_sent`].
    not_sent: Vec<not_sent::NotSentRow>,
    running: Option<Running>,
    /// A run asked for before the connection was open; starts once it is.
    pending: Option<RunKind>,
    context_menu: Option<OpenMenu>,
    /// Where the last right-click in the results landed (captured before the
    /// grid handles it), to place the cell menu.
    right_click_at: Rc<Cell<Point<Pixels>>>,
    table_subscription: Option<Subscription>,
    exporting: bool,
    /// Marks the statement (or selection) last sent to the server.
    ran_range: RangeDecorationCollection,
    /// What the agent is about to change or run, or just wrote (phase 9b).
    agent_range: RangeDecorationCollection,
    /// The text as the agent left it: an edit event with this text is its
    /// own, and keeps the tint.
    agent_text: Option<String>,
    /// The text as Jnana or an agent wrote a query's name into it, or as a
    /// quiet reload put it there: the change event that carries it is not the
    /// user's typing.
    written_text: Option<String>,
    /// Counts the editor's texts: a reader that keeps something of the text
    /// looks again only when this has moved.
    text_revision: u64,
    /// Keyword colour for clauses the SQL grammar misses (Oracle FETCH FIRST…).
    keyword_marks: TextDecorationCollection,
    plan: Option<PlanView>,
    /// An EXPLAIN in flight.
    explaining: Option<Task<()>>,
    /// The text last sent, for "Reconnect and run again".
    last_script: Option<String>,
    /// The names the last run sent, sent again when it is relaunched
    /// after a reconnect.
    last_run_names: Vec<jnana_db::gate::RunName>,
    /// Suggestions in the editor (13b): grey text, the list, their keys.
    suggest: ghost::EditorSuggest,
    /// A name the user gave the tab; replaces the title derived from its SQL.
    custom_title: Option<SharedString>,
    /// Long lines wrap in the editor.
    word_wrap: bool,
    /// The Results output shows the selected result as text.
    raw: bool,
    raw_format: TextFormat,
    raw_wrap: bool,
    /// The read-only text view, made the first time Raw is shown.
    raw_editor: Option<Entity<EditorState>>,
    raw_key: Option<RawKey>,
    /// Bytes of the text the Raw view shows.
    raw_bytes: usize,
    /// A large Raw text or copy being written off the window's thread; a
    /// newer one replaces it.
    raw_work: Option<gpui_kit::Task<()>>,
    copy_work: Option<gpui_kit::Task<()>>,
    /// The format Copy and ⇧⌘C use: the last one chosen.
    copy_format: TextFormat,
    /// Copy takes the selected rows when there are any ("Selected rows"),
    /// else every fetched row.
    copy_selected: bool,
    copy_header: bool,
    copy_null_as_empty: bool,
    /// "Copied 12 rows as TSV", shown on the Copy button for a moment.
    copied: Option<(SharedString, Task<()>)>,
    /// The table query bar, find, paging and edit mode around the results
    /// grid (see `table_query.rs`).
    results_ui: Entity<crate::table_query::ResultsControls>,
    /// "Reconnected to nfs-prod. Your last statement did not run; run it
    /// again." above the editor, until dismissed or run again.
    notice: Option<SharedString>,
    /// The user's Reconnect, until the connection says how it went.
    awaiting_reconnect: Option<session_ui::AwaitReconnect>,
    /// What the session said during the current run about its recovery
    /// (`true`: reconnected), so the run's lost message can follow it.
    run_notice: Option<bool>,
    /// What the session lost, shown under the output bar (3.0a, 3.0d).
    lost_strip: Option<session_ui::LostStrip>,
    /// The server says the running statement waits for another session's
    /// lock; asked while it runs by `lock_watch`.
    lock_wait: bool,
    lock_watch: Option<Task<()>>,
    /// The running statement's time limit passed and it was left running:
    /// the words for that; looked for by `limit_watch`.
    past_limit: Option<Arc<str>>,
    limit_watch: Option<Task<()>>,
    /// Run was pressed while a statement ran: the running line says why
    /// nothing started.
    run_ignored: bool,
    /// The note under the editor after a run that named its query (phase 12).
    name_note: Option<names_ui::NameNote>,
    /// The editor is too narrow for the note to float over it
    /// ([`names_ui::FLOATS_FROM`]), as last drawn.
    editor_narrow: bool,
    /// The line with the caret reaches the editor's tools, as last measured.
    tools_reached: bool,
    /// The reason an agent gave for the next run (MCP run_file), kept with
    /// its names in History; cleared by that run.
    next_run_reason: Option<String>,
    /// Settings and temporary tables a fresh session did not restore,
    /// with Replay (3.0c).
    not_restored: Option<session_ui::NotRestored>,
    /// An agent working here (phase 9b).
    agent_strip: Option<agent_ui::AgentStrip>,
    /// The program that agent runs in, which Always allow is kept under.
    agent_program: Option<String>,
    /// The agent's state on its strip ("Active · 4 s ago"), pushed by the app.
    agent_chip: Option<jnana_ui::AgentChip>,
    /// The agent holds the tab's connection (the app says): ⋯ offers Release.
    agent_holds: bool,
    /// An agent's call here can be stopped (the app says): the strip offers
    /// Stop.
    agent_stop: bool,
    /// A merge of duplicate connections (from, to) waiting for this tab's
    /// run to end (phase 15g).
    moving_to: Option<(Uuid, Uuid)>,
    /// "Now on Ledger, which is read only: the two saved copies were
    /// merged." above the editor until dismissed (phase 15c).
    merge_note: Option<SharedString>,
    /// The merge note was shown once already.
    merge_note_told: bool,
    /// After a release, the agent and the time it let go ("Claude Code",
    /// "15:20"): the strip then says the file is the user's again, in
    /// [`jnana_ui::system::released_text`]'s words.
    released: Option<(String, String)>,
    /// The statement the last lost session had in flight, as it said.
    lost_in_flight: Option<jnana_db::InFlight>,
    /// Writes of the transaction the last lost session took with it.
    lost_writes: Option<(usize, u64)>,
    /// Temporary tables the last lost session took with it.
    lost_temp: Vec<String>,
    /// And the settings of the user's it had.
    lost_settings: Vec<String>,
    /// What the strip said was lost, while it says a reconnect failed.
    lost_before: Option<session_ui::LostStrip>,
    /// What was lost before the loss the strip names.
    lost_earlier: Vec<session_ui::Earlier>,
    /// A run was pressed and not sent: the strip says so.
    not_run_asked: bool,
    /// The server answered a statement of this run with an error: proof of a
    /// session.
    server_answered: bool,
    /// The last loss cut only the table's own load: a read, so nothing was
    /// changed.
    lost_read: bool,
    /// The tab's own Reconnect under way; dropping it leaves the pool's line.
    reconnect_task: Option<gpui_kit::Task<()>>,
    /// Statements of the current (or last) run that reached the server.
    run_sent: usize,
    /// The run's table query was never sent: the session was found lost.
    table_unread: bool,
    /// The table query on its way is the one sent again after that, so it is
    /// not sent a third time.
    table_reread: bool,
    /// Restored at launch: runs wait for the window to connect.
    held: bool,
    /// A restored table tab: its table query runs when the tab is first
    /// drawn (comes to the front), so tabs never looked at run nothing.
    run_when_shown: bool,
    /// A table query run is deferred and not started yet (a new table tab's
    /// first run, or a restored one's on first show); it reads the table
    /// query's SQL when it starts, so [`Self::set_table_state`] needn't run.
    table_run_queued: bool,
    /// File statements (0-based) whose writes wait for Commit: the gutter's
    /// pending marks.
    pending_marks: Vec<usize>,
    /// An agent opened this untitled tab (`open_file` with no path, 17l):
    /// no file is made on its own; a save needs a path.
    agent_untitled: bool,
    /// The code run step the agent's strip names (17l).
    code_run: Option<CodeRunStep>,
    /// An agent's delete card, waiting for the user (17l).
    delete_ask: Option<agent_work::DeleteAsk>,
    /// When the user last changed the text (not the agent): "typing".
    last_user_edit: Option<std::time::Instant>,
    /// The agent (its name, reason, code run and step) the tab's runs
    /// carry into Activity and History while an agent's step runs here.
    agent_note: Option<jnana_db::AgentNote>,
    /// An agent's file run: the transaction it builds on, and whether the
    /// session refused a part because that one was gone.
    needs_txn: Option<TxnId>,
    txn_gone: bool,
    /// The agent whose call the next table query runs for (`open_table`, a
    /// reload for a read); taken by that run, or dropped when the call ends
    /// with none on its way.
    agent_table_run: Option<jnana_db::AgentNote>,
    /// Who each table query this tab ran was for (test support).
    #[cfg(any(test, feature = "test-support"))]
    table_run_agents: Vec<Option<jnana_db::AgentNote>>,
    /// A delete card that closed while the strip still asked: the strip's
    /// question then, and what happened, which the strip says instead.
    delete_ended: Option<(String, String)>,
    /// When the code run began, for the strip's live "N steps · 56 s",
    /// and the once-a-second repaint while it shows.
    code_run_started: Option<std::time::Instant>,
    code_run_tick: Option<Task<()>>,
    /// The run waits for the user somewhere (a card in another tab,
    /// a dialog): the strip says "Waiting for your OK", not "Running code".
    code_run_waiting: bool,
    /// The step an ended code run was on: the strip's Step chip keeps it
    /// until the agent's next step here.
    last_run_step: Option<u32>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<QueryTabEvent> for QueryTab {}

impl QueryTab {
    pub fn new(connection: Option<Uuid>, sql: String, run_now: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let gutter_width = gutter::strip_width(window);
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .line_number(true)
                .placeholder(EMPTY_EDITOR_HINT)
                // SQL reads by its lines; Word wrap in the location row turns it on.
                .soft_wrap(false)
                // The statement gutter replaces fold chevrons (none on the boards).
                .folding(false)
                // The statement badges' strip, before the line numbers.
                .gutter_decorations_width(gutter_width)
                .default_value(sql.clone())
        });
        // Words for the suggestions (13b), asked directly: the kit's own
        // completion menu is not used.
        let completions = Rc::new(SqlCompletions::new(cx.weak_entity()));
        let (ran_range, agent_range, keyword_marks, gutter_band, strike) = editor.update(cx, |editor, cx| {
            (
                editor.create_range_decorations_collection(Vec::new(), cx),
                editor.create_range_decorations_collection(Vec::new(), cx),
                editor.create_decorations_collection(Vec::new(), cx),
                // Reserves the strip even while no statement is marked, so
                // the text never shifts.
                editor.create_gutter_decorations_collection(Vec::new(), cx),
                editor.create_decorations_collection(Vec::new(), cx),
            )
        });
        let connections = ConnectionRegistry::global(cx);
        let transactions = crate::txn::Transactions::ensure(cx);
        let subscriptions = vec![
            cx.subscribe(&transactions, |this, _, event: &crate::txn::TxEvent, cx| this.on_tx_event(event, cx)),
            cx.subscribe_in(&editor, window, |this, _, event: &InputEvent, window, cx| {
                // A completion list must not outlive focus: it would float
                // over dialogs and the palette.
                if matches!(event, InputEvent::Blur) {
                    this.dismiss_completions(cx);
                    this.clear_suggestions(cx);
                }
                if matches!(event, InputEvent::Change) {
                    // Typing or pasting is done in a focused editor; an
                    // agent's own text, and a reload from disk, are not it.
                    let written = this.written_text.take();
                    let text = this.editor.read(cx).value();
                    let by_another = [this.agent_text.as_deref(), written.as_deref()].contains(&Some(text.as_ref()));
                    if gpui_kit::Focusable::focus_handle(this.editor.read(cx), cx).is_focused(window) && !by_another {
                        jnana_connections::acts::by_user(cx.entity_id(), jnana_connections::acts::Did::Edited, cx);
                    }
                    let typed_at = this.last_user_edit;
                    this.on_text_edited(window, cx);
                    // Nor is it the user typing there.
                    if by_another {
                        this.last_user_edit = typed_at;
                    }
                    this.suggest_after_edit(window, cx);
                }
            }),
            cx.observe(&editor, |this, editor, cx| {
                let p = editor.read(cx).cursor_position();
                let cursor = (p.line as usize + 1, p.character as usize + 1);
                if cursor != this.cursor {
                    this.cursor = cursor;
                    cx.emit(QueryTabEvent::CursorMoved { line: cursor.0, col: cursor.1 });
                }
                this.sync_cursor_statement(cx);
            }),
            cx.subscribe_in(&connections, window, Self::on_connections_event),
            // The editor keeps its completion list open across a blur (it
            // emits no Blur while a menu is open), so close it here: a dialog
            // or the palette taking focus must not have the list float above it.
            // The suggestions too (phase 13): hidden while unfocused, and gone
            // rather than back on refocus.
            cx.on_focus_out(&editor.focus_handle(cx), window, |this, _, _, cx| this.on_editor_focus_out(cx)),
            // The editor's font size is a preference; redraw when it changes.
            cx.observe_global::<AppPrefs>(|_, cx| cx.notify()),
            // History cleared: its rows shown in the suggestions go too.
            cx.observe_global::<jnana_ui::HistoryCleared>(|this, cx| this.on_history_cleared(cx)),
        ];
        let number = NEXT_QUERY_NUMBER.fetch_add(1, Ordering::Relaxed);
        let tab = cx.weak_entity();
        let results_ui = cx.new(|cx| crate::table_query::ResultsControls::new(tab, connection, window, cx));
        let results_sub = cx.observe(&results_ui, |_, _, cx| cx.notify());
        let this_tab = cx.entity();
        let log_view = cx.new(|cx| log_view::LogView::new(&this_tab, cx));
        let mut this = Self {
            table: None,
            trail: Default::default(),
            controls_sub: None,
            came_back: false,
            statements: Statements::default(),
            cursor_statement: None,
            band_set: None,
            gutter_band,
            gutter_hover: None,
            run_kind: None,
            run_base: None,
            file_marks: false,
            confirm_stop: None,
            file_run_sql: Vec::new(),
            append_outputs: false,
            stmt_offset: 0,
            confirming: None,
            confirm_answer: None,
            preconfirmed: None,
            file: None,
            file_detached: false,
            next_run_source: None,
            window_handle: window.window_handle(),
            #[cfg(any(test, feature = "test-support"))]
            run_requests: Vec::new(),
            #[cfg(any(test, feature = "test-support"))]
            test_continue: None,
            #[cfg(any(test, feature = "test-support"))]
            simulated: None,
            #[cfg(any(test, feature = "test-support"))]
            simulated_names: false,
            #[cfg(any(test, feature = "test-support"))]
            simulated_late: None,
            #[cfg(any(test, feature = "test-support"))]
            simulated_due: false,
            connection,
            number,
            title: SharedString::default(),
            editor,
            cursor: (1, 1),
            output_kind: OutputKind::Results,
            panel: PanelSize::Normal,
            outputs: Vec::new(),
            selected_output: 0,
            selected_set: 0,
            kept: None,
            rows_at: None,
            stale: false,
            rows_rolled_back: false,
            rows_commit_unknown: false,
            messages: Vec::new(),
            not_sent: Vec::new(),
            running: None,
            pending: None,
            context_menu: None,
            right_click_at: Rc::new(Cell::new(Point::default())),
            table_subscription: None,
            exporting: false,
            ran_range,
            agent_range,
            agent_text: None,
            written_text: None,
            text_revision: 0,
            keyword_marks,
            plan: None,
            explaining: None,
            me: cx.entity_id(),
            waiting: None,
            granted: None,
            confirm_lease: None,
            card: None,
            off_card: false,
            run_by: None,
            run_by_you: false,
            reason_is_new: false,
            agent_wait_replaced: false,
            table_run_yours: false,
            held_commit: None,
            sqlplus_stop: None,
            unread_rest: None,
            left: None,
            commit_allowed_for: None,
            agents_txn: false,
            users_ran: false,
            commit_waiter: None,
            txn_writers: Vec::new(),
            last_session: None,
            log: log::TabLog::new(cx),
            log_view,
            activity_front: false,
            activity_took_rows: false,
            tab_row: Default::default(),
            opened: Default::default(),
            cancel_requests: 0,
            explain_run: None,
            last_script: None,
            last_run_names: Vec::new(),
            suggest: ghost::EditorSuggest::new(completions, strike),
            custom_title: None,
            word_wrap: false,
            raw: false,
            raw_format: TextFormat::TextTable,
            raw_wrap: false,
            raw_editor: None,
            raw_key: None,
            raw_bytes: 0,
            raw_work: None,
            copy_work: None,
            copy_format: TextFormat::Tsv,
            copy_selected: true,
            copy_header: true,
            copy_null_as_empty: false,
            copied: None,
            focus_handle: cx.focus_handle(),
            results_ui,
            notice: None,
            awaiting_reconnect: None,
            run_notice: None,
            lost_strip: None,
            lock_wait: false,
            lock_watch: None,
            past_limit: None,
            limit_watch: None,
            run_ignored: false,
            name_note: None,
            editor_narrow: false,
            tools_reached: false,
            next_run_reason: None,
            not_restored: None,
            agent_strip: None,
            agent_program: None,
            agent_chip: None,
            agent_holds: false,
            agent_stop: false,
            moving_to: None,
            merge_note: None,
            merge_note_told: false,
            released: None,
            lost_in_flight: None,
            lost_writes: None,
            lost_temp: Vec::new(),
            lost_settings: Vec::new(),
            lost_before: None,
            lost_earlier: Vec::new(),
            reconnect_task: None,
            not_run_asked: false,
            server_answered: false,
            lost_read: false,
            run_sent: 0,
            table_unread: false,
            table_reread: false,
            held: false,
            run_when_shown: false,
            table_run_queued: false,
            pending_marks: Vec::new(),
            agent_untitled: false,
            code_run: None,
            delete_ask: None,
            last_user_edit: None,
            agent_note: None,
            needs_txn: None,
            txn_gone: false,
            agent_table_run: None,
            #[cfg(any(test, feature = "test-support"))]
            table_run_agents: Vec::new(),
            delete_ended: None,
            code_run_started: None,
            code_run_tick: None,
            code_run_waiting: false,
            last_run_step: None,
            typed_blind: None,
            held_key: None,
            _subscriptions: subscriptions.into_iter().chain([results_sub, Self::watch_blind_keys(cx)]).collect(),
        };
        this.title = this.compute_title(cx);
        this.refresh_text_marks(cx);
        if run_now {
            cx.defer_in(window, |this, window, cx| this.run_script(window, cx));
        }
        this
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_sends_the_selection_else_the_cursor_statement_and_a_script_the_file() {
        let text = "SELECT 1;\nSELECT 2;\nUPDATE t SET a = 1;";
        let none = |_: usize| None;
        // ⌘↵ with the cursor in the second statement: that one only.
        let (ran, script) = run_text(RunKind::Statement, text, 13..13, 13, Engine::Postgres, none);
        assert!(script.trim_end_matches(';').trim() == "SELECT 2", "{script:?}");
        assert_eq!(&text[ran.unwrap()], script);
        // A selection wins over the cursor, even across statements.
        let (ran, script) = run_text(RunKind::Statement, text, 0..19, 13, Engine::Postgres, none);
        assert_eq!((ran, script.as_str()), (Some(0..19), "SELECT 1;\nSELECT 2;"));
        // ⌘⇧↵: the whole file, with no range marked.
        let (ran, script) = run_text(RunKind::Script, text, 0..5, 3, Engine::Postgres, none);
        assert_eq!((ran, script.as_str()), (None, text));
        // A numbered run takes the file statement's range.
        let (ran, script) = run_text(RunKind::Numbered(2), text, 0..5, 3, Engine::Postgres, |ix| (ix == 2).then_some(20..39));
        assert_eq!((ran, script.as_str()), (Some(20..39), "UPDATE t SET a = 1;"));
        // No such statement: nothing to send.
        assert_eq!(run_text(RunKind::Numbered(9), text, 0..0, 0, Engine::Postgres, none), (None, String::new()));
    }

    #[test]
    fn durations_split_into_figure_and_unit() {
        assert_eq!(split_duration("12.4 ms"), ("12.4".to_string(), "ms"));
        assert_eq!(split_duration("1.82 s"), ("1.82".to_string(), "s"));
        assert_eq!(split_duration("2 min 05 s"), ("2 min 05 s".to_string(), ""));
    }

    #[test]
    fn file_stems_are_safe() {
        assert_eq!(file_stem("public.customers"), "public.customers");
        assert_eq!(file_stem("a/b: c?"), "a-b- c-");
        assert_eq!(file_stem("  "), "results");
    }

    #[test]
    fn the_running_label_names_the_statement() {
        assert_eq!(running_label(false, Some(3)), "Running statement 3…");
        assert_eq!(running_label(false, None), "Running…");
        assert_eq!(running_label(true, Some(3)), "Cancelling…");
    }
}
