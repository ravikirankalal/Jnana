//! A query tab: the SQL editor over the output (the results grid, and the
//! plan after an Explain), running statements on the tab's connection.
//!
//! Phase 23 took away the Messages and Activity destinations: this tab's
//! Activity is the panel docked under the grid, in the table tab's corner,
//! and everything that used to be a message is a row in it — under the run
//! that produced it, or as one of the tab's own rows ([`not_sent`]).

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
use gpui_kit::component::progress::Progress;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::table::{DataTable, TableEvent, TableState};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    Anchor, FontWeight,
    App, AppContext as _, ClipboardItem, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, anchored,
    deferred, div, prelude::FluentBuilder as _, px, relative, rems,
};
use jnana_connections::{ConnStatus, ConnectionRegistry, RegistryEvent, SessionKey};
use jnana_db::{
    AcquireError, CancelPath, CancelUnavailable, CancelledBy, Engine, Epoch, ErrorKind, Gated, Plan, ResultSet, RunHandle, RunRequest, StreamEvent, StreamOutcome,
    Lease, TxnId, UserSession, fmt,
};
use jnana_ui::{AppIcon, AppPrefs, OutputDock, PaneLayout, Shortcut};
use jnana_ui::actions::{
    CancelRun, CopyCell, CopyResults, CopyRow, DockOutput, ExplainAnalyze, ExplainStatement, FormatSql, MaximizeOutput,
    NewConnection, OpenPalette, OpenStatements, QUERY_CONTEXT, RESULTS_CONTEXT, RunScript, RunStatement, RunStatementN, RunTableQuery,
    ShowHistory, ShowSuggestions, TogglePinColumn, ToggleOutput, ToggleRawResults,
};
use uuid::Uuid;

use crate::grid::ResultsGrid;
use crate::complete::SqlCompletions;
use crate::export::ExportFormat;
use crate::formats::{FormatOptions, ResultRows, TextFormat};
use crate::plan::PlanGrid;
use crate::logic::{RunTally, StepMark, derive_title, export_table_name, extra_keyword_ranges, format_sql, quoted_ident_ranges};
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
pub use history_ui::ShowStatementHistory;
mod session_ui;
pub use gutter::GutterBadge;
pub use session_ui::{LostStrip, NotRestored, Replay};
mod ghost;
mod names_ui;
pub use names_ui::AgentNameOutcome;
mod statements_dialog;
mod docked;
pub(crate) mod not_sent;
mod table_tab;
mod waiting;
#[cfg(test)]
mod ui_tests;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

/// Numbers "Query N" titles across the app's tabs.
static NEXT_QUERY_NUMBER: AtomicUsize = AtomicUsize::new(1);

/// How often the elapsed time of a running statement is redrawn.
const TICK: Duration = Duration::from_millis(100);

/// Rows a table tab's table query fetches.
const TABLE_QUERY_LIMIT: usize = 100;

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

/// Height of one statement row in the opened "Ran n statements" list (rem).
const RUN_STEP_HEIGHT: f32 = 1.625;
/// Statement rows the opened list shows before it scrolls, so the grid
/// below keeps its room.
const RUN_STEPS_VISIBLE: f32 = 8.;

/// The SQL editor's rows: 20 px for the default 13 px font, in proportion
/// for other sizes.
const EDITOR_LINE_HEIGHT: f32 = 20. / 13.;

/// Which rows a copy takes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CopyScope {
    /// The Copy menu's choice: the selected rows when there are any, unless
    /// "All fetched rows" was picked.
    Remembered,
    Selected,
}

/// What the Raw view last showed, to know when to make its text again.
#[derive(Clone, PartialEq, Eq)]
struct RawKey {
    table: gpui_kit::EntityId,
    revision: u64,
    rows: usize,
    format: TextFormat,
    options: FormatOptions,
}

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
    /// "Show result history" ([`ShowStatementHistory`]): the window opens the run
    /// history of `key` (the statement at the cursor, or the shown result's)
    /// on `connection`; `sql` is that statement, for a history with no runs.
    ShowHistory { connection: Uuid, key: jnana_db::history::QueryKey, sql: String },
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
/// Phase 23 emptied `Messages` and removed it, with `Activity`: what the
/// server said sits under the run that produced it in this tab's docked
/// Activity, what was never sent has its own rows there, and a
/// transaction's end has a row of its own ([`not_sent`]). The docked panel
/// *is* this tab's Activity, in the table tab's corner, so neither needs a
/// destination any more.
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

/// A file run stopped at statement `at` (0-based), which the gate asks
/// about: the statements before it ran first; `rest` after it never run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ConfirmStop {
    at: usize,
    rest: usize,
    /// The statements before `at` are running (the question comes next).
    prefix: bool,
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

/// What a run of `kind` sends from the editor's `text`: the range it marks
/// (none for the whole file) and the script. ⌘↵ sends the selection when
/// there is one, else the statement at the cursor; `numbered` gives a file
/// statement's range.
fn run_text(
    kind: RunKind,
    text: &str,
    selection: std::ops::Range<usize>,
    cursor: usize,
    engine: Engine,
    numbered: impl Fn(usize) -> Option<std::ops::Range<usize>>,
) -> (Option<std::ops::Range<usize>>, String) {
    let ran = match kind {
        RunKind::Statement if !selection.is_empty() => Some(selection),
        RunKind::Statement => jnana_db::sql::statement_at(text, cursor, engine),
        RunKind::Numbered(ix) => numbered(ix),
        RunKind::Range(first, last) => numbered(first).zip(numbered(last)).map(|(a, b)| a.start..b.end),
        RunKind::Script | RunKind::Table => None,
    };
    let script = match (kind, &ran) {
        (RunKind::Script | RunKind::Table, _) => text.to_string(),
        (_, Some(range)) => text.get(range.clone()).unwrap_or_default().to_string(),
        (_, None) => String::new(),
    };
    (ran, script)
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
    /// The result grid, for a result with rows.
    pub grid: Option<Entity<TableState<ResultsGrid>>>,
    /// What the server said while it ran, in order: PostgreSQL notices,
    /// MySQL warnings, Oracle DBMS_OUTPUT lines (severity `OUTPUT`).
    pub notices: Vec<jnana_db::Notice>,
    /// Just the DBMS_OUTPUT lines (Oracle), in order.
    pub output: Vec<String>,
}

/// The table a table tab is tied to for its whole life (schema and name, as
/// the server spells them), whatever SQL is typed below its table query.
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
    engine: Engine,
    elapsed: Duration,
    /// Read, write or DDL, as the session classified it at exec time
    /// (`None` until the statement is done).
    kind: Option<jnana_db::StatementKind>,
    body: OutputBody,
    /// The server's error text, for a failed statement (with PostgreSQL's
    /// "POSITION: n" line; see [`jnana_db::error`]).
    error: Option<String>,
    /// What the server said while it ran: notices, warnings, DBMS_OUTPUT.
    notices: Vec<jnana_db::Notice>,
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
    /// The connection can't cancel: Cancel is off, Esc does nothing.
    cancel_off: bool,
    cancelling: bool,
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
    table: Option<TableTab>,
    /// The editor's statements, numbered from 1 (kept in step with the text).
    statements: Statements,
    /// The statement ⌘↵ runs: the one at the cursor.
    cursor_statement: Option<usize>,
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
    /// A file run that stops at the first statement the gate asks about:
    /// what runs before it, it alone behind the question, then nothing.
    confirm_stop: Option<ConfirmStop>,
    /// The next run adds its results after the last run's (the statement a
    /// file run stopped at, after the ones before it).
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
    /// The tab is its connection's scratch tab (the workspace says so when it
    /// makes one): History records its runs as scratch runs.
    scratch: bool,
    /// Where the next run comes from instead of the tab (a palette run):
    /// kept while the run waits for a connection, cleared once it is sent.
    next_run_source: Option<jnana_db::history::RunSource>,
    /// Runs History holds of the shown result's statement (the receipt's
    /// History button), and the read of it under way.
    history_count: Option<(jnana_db::history::QueryKey, u64)>,
    history_count_task: Option<Task<()>>,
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
    /// Keeps keyboard focus in the tab while the editor is hidden (output
    /// maximized), so the tab's and the window's shortcuts keep working.
    focus_handle: FocusHandle,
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
    /// The agent's own COMMIT in the current (or last) run that waits for
    /// the user's Commit (others' writes are in its transaction).
    held_commit: Option<HeldCommit>,
    /// The agent whose own COMMIT in the current run is sent on a
    /// connection that confirms commits: the Committed line names it.
    commit_allowed_for: Option<String>,
    /// The agent waiting for the user's Commit or Roll back on this tab's
    /// transaction, and its step ([`QueryTab::set_commit_waiter`]).
    commit_waiter: Option<(SharedString, Option<SharedString>)>,
    /// Who wrote the open transaction, as last seen: a rollback Jnana makes
    /// by itself (time ran out, the session ended) names an agent's writes.
    txn_writers: Vec<Option<String>>,
    /// The query connection of a run that came back asking for a yes,
    /// kept until it is answered: yes sends the run again on it.
    confirm_lease: Option<Lease>,
    /// The query connection the tab's last run (or Explain) went to.
    last_session: Option<SessionKey>,
    /// A table tab's own Activity, docked under the grid while open.
    docked: Option<jnana_ui::panes::ActivityPane>,
    /// The log, so the tab draws again when its Activity count changes.
    _docked_log: Option<Subscription>,
    docked_seen: usize,
    /// How each transaction this tab's runs wrote in ended, so the panel can
    /// mark their rows (phase 23). Shared with the pane's own closure.
    txn_endings: docked::TxnEndings,
    docked_open: bool,
    docked_focus: FocusHandle,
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
    /// longer drawn anywhere: the user reads the docked panel instead. It
    /// is not dead state — `agents/file_tools.rs` builds a tool's answer
    /// from it and `automation/query.rs` exports it, so this is how an
    /// agent is told what happened.
    ///
    /// That makes it a duty rather than a leftover: anything written to the
    /// panel is written here too, and in the same words. If the two drift,
    /// the agent is told something the user cannot see — which is the one
    /// failure this whole phase exists to remove. Add to both, never one.
    messages: Vec<Message>,
    /// The tab's own rows in its docked Activity: what this run never sent
    /// (phase 23). Never written to the statement log; see [`not_sent`].
    not_sent: Vec<not_sent::NotSentRow>,
    /// The Activity pane the shell registered (none in a bare test app).
    activity: Option<jnana_ui::panes::ActivityPane>,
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
    /// The status row over the output is open to its statements.
    steps_open: bool,
    /// Statements the last run was asked to send.
    run_total: usize,
    /// The Results output shows the selected result as text.
    raw: bool,
    raw_format: TextFormat,
    raw_wrap: bool,
    /// The read-only text view, made the first time Raw is shown.
    raw_editor: Option<Entity<EditorState>>,
    raw_key: Option<RawKey>,
    /// Bytes of the text the Raw view shows.
    raw_bytes: usize,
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
    /// The note under the editor after a run that named its query (phase 12).
    name_note: Option<names_ui::NameNote>,
    /// The reason an agent gave for the next run (MCP run_file), kept with
    /// its names in History; cleared by that run.
    next_run_reason: Option<String>,
    /// Settings and temporary tables a fresh session did not restore,
    /// with Replay (3.0c).
    not_restored: Option<session_ui::NotRestored>,
    /// An agent working here (phase 9b).
    agent_strip: Option<agent_ui::AgentStrip>,
    /// The agent's state on its strip ("Active · 4 s ago"), pushed by the app.
    agent_chip: Option<jnana_ui::AgentChip>,
    /// The agent holds the tab's connection (the app says): ⋯ offers Release.
    agent_holds: bool,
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
    /// Statements of the current (or last) run that reached the server.
    run_sent: usize,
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
    /// A delete card that closed while the strip still asked: the strip's
    /// question then, and what happened, which the strip says instead.
    delete_ended: Option<(String, String)>,
    /// When the code run began, for the strip's live "N steps · 56 s",
    /// and the once-a-second repaint while it shows.
    code_run_started: Option<std::time::Instant>,
    code_run_tick: Option<Task<()>>,
    /// The run waits for the user somewhere (a card in another tab,
    /// Review): the strip says "Waiting for your OK", not "Running code".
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
        let activity = jnana_ui::panes::activity(window, cx);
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
                    this.on_text_edited(window, cx);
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
            // The Activity tab's count reads the log: redrawn when it grows.
            cx.subscribe(&jnana_connections::StatementLog::global(cx), |this, _, _: &jnana_connections::LogEvent, cx| {
                if this.activity.is_some() {
                    cx.notify();
                }
            }),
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
        let mut this = Self {
            table: None,
            statements: Statements::default(),
            cursor_statement: None,
            gutter_band,
            gutter_hover: None,
            run_kind: None,
            run_base: None,
            file_marks: false,
            confirm_stop: None,
            append_outputs: false,
            stmt_offset: 0,
            confirming: None,
            confirm_answer: None,
            preconfirmed: None,
            file: None,
            file_detached: false,
            scratch: false,
            next_run_source: None,
            history_count: None,
            history_count_task: None,
            window_handle: window.window_handle(),
            #[cfg(any(test, feature = "test-support"))]
            run_requests: Vec::new(),
            #[cfg(any(test, feature = "test-support"))]
            test_continue: None,
            #[cfg(any(test, feature = "test-support"))]
            simulated: None,
            connection,
            number,
            title: SharedString::default(),
            editor,
            cursor: (1, 1),
            output_kind: OutputKind::Results,
            panel: PanelSize::Normal,
            outputs: Vec::new(),
            selected_output: 0,
            kept: None,
            rows_at: None,
            stale: false,
            rows_rolled_back: false,
            rows_commit_unknown: false,
            messages: Vec::new(),
            not_sent: Vec::new(),
            activity,
            running: None,
            pending: None,
            context_menu: None,
            right_click_at: Rc::new(Cell::new(Point::default())),
            table_subscription: None,
            exporting: false,
            ran_range,
            agent_range,
            agent_text: None,
            keyword_marks,
            plan: None,
            explaining: None,
            me: cx.entity_id(),
            waiting: None,
            granted: None,
            confirm_lease: None,
            run_by: None,
            held_commit: None,
            commit_allowed_for: None,
            commit_waiter: None,
            txn_writers: Vec::new(),
            last_session: None,
            docked: None,
            _docked_log: None,
            docked_seen: 0,
            txn_endings: Default::default(),
            docked_open: false,
            cancel_requests: 0,
            docked_focus: cx.focus_handle(),
            explain_run: None,
            last_script: None,
            last_run_names: Vec::new(),
            suggest: ghost::EditorSuggest::new(completions, strike),
            custom_title: None,
            word_wrap: false,
            steps_open: false,
            run_total: 0,
            raw: false,
            raw_format: TextFormat::TextTable,
            raw_wrap: false,
            raw_editor: None,
            raw_key: None,
            raw_bytes: 0,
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
            name_note: None,
            next_run_reason: None,
            not_restored: None,
            agent_strip: None,
            agent_chip: None,
            agent_holds: false,
            moving_to: None,
            merge_note: None,
            merge_note_told: false,
            released: None,
            lost_in_flight: None,
            lost_writes: None,
            lost_temp: Vec::new(),
            run_sent: 0,
            held: false,
            run_when_shown: false,
            table_run_queued: false,
            pending_marks: Vec::new(),
            agent_untitled: false,
            code_run: None,
            delete_ask: None,
            last_user_edit: None,
            agent_note: None,
            delete_ended: None,
            code_run_started: None,
            code_run_tick: None,
            code_run_waiting: false,
            last_run_step: None,
            _subscriptions: subscriptions.into_iter().chain([results_sub]).collect(),
        };
        this.title = this.compute_title(cx);
        this.refresh_text_marks(cx);
        if run_now {
            cx.defer_in(window, |this, window, cx| this.run_script(window, cx));
        }
        this
    }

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
    fn queue_table_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub fn title(&self) -> SharedString {
        self.title.clone()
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
    pub fn set_table_query_sql(&mut self, sql: impl Into<SharedString>, cx: &mut Context<Self>) {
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

    /// Puts `text` into the editor at its cursor (replacing a selection) and
    /// gives the editor the keyboard back.
    /// Nothing in a table tab, which has no editor (phase 22).
    pub fn insert_at_cursor(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_table_tab() {
            return;
        }
        let text = text.to_string();
        self.editor.update(cx, |editor, cx| {
            editor.replace(text, window, cx);
            editor.focus(window, cx);
        });
        self.on_text_edited(window, cx);
        cx.notify();
    }

    pub fn is_running(&self) -> bool {
        // Between a file run's first statements and the one it stopped
        // at, it is still running.
        self.running.is_some() || self.append_outputs
    }

    /// Whether a run an **agent** started is going here now (phase 23): a
    /// code run that ends stops its own statements, and a run the user
    /// started in the same tab is theirs and carries on.
    ///
    /// Both halves matter. `run_by` names who started the current *or last*
    /// run, so it outlives the run that set it: without the first half this
    /// would still say "the agent's" while the user's next run was going,
    /// and stopping that would take the user's work for an agent's.
    ///
    /// It uses [`Self::is_running`], not `running.is_some()`, so a file run
    /// between its statements still counts: nothing is on the server for
    /// that moment, but the rest of the run is about to start, and a code
    /// run ending in the gap would otherwise leave it to run on afterwards.
    /// The gap cannot catch a user's run, which has no `run_by`.
    pub fn is_agent_run(&self) -> bool {
        self.is_running() && self.run_by.is_some()
    }

    /// The connection this tab runs on: its own, else the active one.
    pub fn connection(&self, cx: &App) -> Option<Uuid> {
        self.connection.or_else(|| ConnectionRegistry::global(cx).read(cx).active())
    }

    /// Binds the tab to a connection (`None` follows the active connection).
    pub fn set_connection(&mut self, connection: Option<Uuid>, cx: &mut Context<Self>) {
        let before = self.connection(cx);
        let after = connection.or_else(|| ConnectionRegistry::global(cx).read(cx).active());
        if before != after {
            // What the tab holds on the old connection goes back to its pool
            // (closed when a transaction or session state is on it).
            self.end_wait(cx);
            self.granted = None;
            self.confirm_lease = None;
            self.last_session = None;
            let me = self.me;
            ConnectionRegistry::global(cx).update(cx, |c, cx| c.release(me, cx));
        }
        if connection != self.connection {
            // A Reconnect (and run again) of the old connection stays with it:
            // its statements must never run on the new one.
            self.awaiting_reconnect = None;
            // A run on the old connection is dropped: cancelled, then drains.
            if self.running.take().is_some() {
                cx.emit(QueryTabEvent::RunningChanged);
            }
            self.explain_run = None;
        }
        self.connection = connection;
        self.refresh_text_marks(cx);
        cx.notify();
    }

    /// Phase 15g: connection `from` was merged into `to`. A tab on `from`
    /// moves to `to` keeping its text, cursor, results and file; a tab
    /// that is running (or asking, or between the parts of a stopped file
    /// run) stays on `from` until that ends, then moves. False for a tab
    /// on another connection (or on none chosen).
    pub fn move_connection(&mut self, from: Uuid, to: Uuid, cx: &mut Context<Self>) -> bool {
        if self.connection != Some(from) || from == to {
            return false;
        }
        self.moving_to = Some((from, to));
        self.move_when_idle(cx);
        true
    }

    /// Phase 15g: the dropped connection's scratch tab, kept beside the
    /// kept connection's own scratch: no longer a scratch tab (History
    /// records its runs as a draft's), titled "Scratch (from {name})". Its
    /// text, cursor and results stay. The app moves it into the strip.
    pub fn keep_as_merged_scratch(&mut self, dropped_name: &str, cx: &mut Context<Self>) {
        self.scratch = false;
        self.set_custom_title(Some(SharedString::from(merged_scratch_title(dropped_name))), cx);
    }

    /// Phase 15c: the tab moved to a stricter (read only) copy in a merge.
    /// Its banner says so once ("Now on Ledger, which is read only: the
    /// two saved copies were merged."), until dismissed; later calls do
    /// nothing.
    pub fn note_read_only_after_merge(&mut self, cx: &mut Context<Self>) {
        if self.merge_note_told {
            return;
        }
        let name = self
            .connection(cx)
            .and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()))
            .unwrap_or_else(|| "the kept connection".to_string());
        self.merge_note_told = true;
        self.merge_note = Some(SharedString::from(merge_read_only_text(&name)));
        cx.notify();
    }

    /// The merge note, while it shows ([`Self::note_read_only_after_merge`]).
    pub fn merge_note(&self) -> Option<&SharedString> {
        self.merge_note.as_ref()
    }

    /// Whether a merge waits for this tab's run to end ([`Self::move_connection`]).
    pub fn is_moving(&self) -> bool {
        self.moving_to.is_some()
    }

    /// Moves the tab for a waiting merge once nothing of its run is left.
    fn move_when_idle(&mut self, cx: &mut Context<Self>) {
        if self.moving_to.is_none() {
            return;
        }
        let tab = cx.entity().downgrade();
        cx.defer(move |cx| {
            _ = tab.update(cx, |this, cx| {
                if this.running.is_some() || this.confirming.is_some() || this.append_outputs {
                    return;
                }
                let Some((from, to)) = this.moving_to.take() else { return };
                if this.connection != Some(from) {
                    return;
                }
                // Later pin changes on the results shown go to the kept one.
                for output in &this.outputs {
                    if let OutputBody::Rows(table) = &output.body {
                        table.update(cx, |t, _| t.delegate_mut().move_pin_connection(from, to));
                    }
                }
                this.set_connection(Some(to), cx);
                cx.emit(QueryTabEvent::TitleChanged);
            });
        });
    }

    pub fn editor(&self) -> &Entity<EditorState> {
        &self.editor
    }

    /// The SQL in the editor.
    pub fn sql(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    /// The reason an agent gave for the next run (run_statement_number,
    /// run_script): History keeps it with the run's names ("Why"). The run
    /// clears it.
    pub fn set_next_run_reason(&mut self, reason: Option<String>) {
        self.next_run_reason = reason;
    }

    /// The name the user gave the tab, if any.
    pub fn custom_title(&self) -> Option<&SharedString> {
        self.custom_title.as_ref()
    }

    /// Names the tab; `None` or a blank name goes back to the title derived
    /// from its SQL.
    pub fn set_custom_title(&mut self, title: Option<SharedString>, cx: &mut Context<Self>) {
        self.custom_title = title.map(|t| SharedString::from(t.trim().to_string())).filter(|t| !t.is_empty());
        self.update_title(cx);
        cx.notify();
    }

    /// Marks the tab as its connection's scratch tab, so History records its
    /// runs as scratch runs, not file runs. The workspace calls it when it
    /// makes the scratch tab.
    pub fn set_scratch(&mut self, scratch: bool) {
        self.scratch = scratch;
    }

    /// Whether the tab is its connection's scratch tab ([`Self::set_scratch`]).
    pub fn is_scratch(&self) -> bool {
        self.scratch
    }

    /// Lays out the selection, else the whole editor, with `sqlformat`. The
    /// change is one undo step.
    pub fn format_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_table_tab() {
            return;
        }
        let editor = self.editor.read(cx);
        let text = editor.value().to_string();
        let selection = editor.selected_range();
        if selection.is_empty() {
            if text.trim().is_empty() {
                return;
            }
            let formatted = format_sql(&text);
            if formatted == text {
                return;
            }
            self.editor.update(cx, |editor, cx| editor.replace_all(formatted, window, cx));
        } else {
            let Some(part) = text.get(selection) else { return };
            let formatted = format_sql(part);
            self.editor.update(cx, |editor, cx| editor.replace(formatted, window, cx));
        }
        self.on_text_edited(window, cx);
        cx.notify();
    }

    pub fn is_word_wrap(&self) -> bool {
        self.word_wrap
    }

    /// Wraps long lines in the editor, or stops wrapping them.
    pub fn toggle_word_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.word_wrap = !self.word_wrap;
        let wrap = self.word_wrap;
        self.editor.update(cx, |editor, cx| editor.set_soft_wrap(wrap, window, cx));
        cx.notify();
    }

    /// Opens the editor's find bar (⌘F in the editor does the same); in a
    /// table tab, find in results.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_table_tab() {
            self.results_ui.update(cx, |c, cx| c.open_find(window, cx));
            return;
        }
        self.editor.focus_handle(cx).focus(window, cx);
        self.editor.update(cx, |editor, cx| editor.open_search(false, cx));
        cx.notify();
    }

    pub fn is_find_open(&self, cx: &App) -> bool {
        self.editor.read(cx).search_session().open
    }

    /// Only the output panel's tab row shows.
    pub fn is_output_hidden(&self) -> bool {
        self.panel == PanelSize::Collapsed
    }

    pub fn is_output_maximized(&self) -> bool {
        self.panel == PanelSize::Maximized
    }

    /// Hides the output panel down to its tab row, or shows it again (⇧⌘J).
    pub fn toggle_output(&mut self, cx: &mut Context<Self>) {
        let next = if self.panel == PanelSize::Collapsed { PanelSize::Normal } else { PanelSize::Collapsed };
        self.set_panel(next, cx);
    }

    /// Gives the output panel the whole tab, or gives the editor back (⇧⌘M).
    pub fn toggle_maximize_output(&mut self, cx: &mut Context<Self>) {
        let next = if self.panel == PanelSize::Maximized { PanelSize::Normal } else { PanelSize::Maximized };
        self.set_panel(next, cx);
    }

    /// Docks the output panel under the editor or beside it, for every tab;
    /// the panel shows at its normal size there.
    pub fn dock_output(&mut self, dock: OutputDock, window: &mut Window, cx: &mut Context<Self>) {
        PaneLayout::update(cx, |layout| layout.set_output_dock(dock));
        self.set_panel(PanelSize::Normal, cx);
        window.refresh();
    }

    /// Moves the output panel to the other side (⇧⌘\).
    pub fn toggle_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dock = PaneLayout::global(cx).output_dock().toggled();
        self.dock_output(dock, window, cx);
    }

    pub fn output_kind(&self) -> OutputKind {
        self.output_kind
    }

    /// Why the rows the grid shows are not to be read as current (phase
    /// 23); `None` when they are. A rollback outranks a failed run: rows
    /// read inside a transaction the server undid never became true at all,
    /// while kept rows were true once, at the time the line gives.
    pub fn stale_rows(&self) -> Option<crate::table_query::StaleRows> {
        // An unknown COMMIT outranks a rollback, which outranks a failed
        // run: each is a stronger claim about the rows than the next, and
        // the line may only make the one that is certain. "Rolled back"
        // over an unknown COMMIT would be a guess presented as a fact.
        if self.rows_commit_unknown {
            return Some(crate::table_query::StaleRows::CommitUnknown);
        }
        if self.rows_rolled_back {
            return Some(crate::table_query::StaleRows::RolledBack);
        }
        let at = self.rows_at.clone().filter(|_| self.stale)?;
        Some(crate::table_query::StaleRows::LastRunFailed { at })
    }

    /// When the rows the grid shows landed, while they are an earlier run's
    /// kept after a failure (phase 23, q23-run-failed); `None` when the grid
    /// shows this run's own rows, or none.
    pub fn stale_rows_at(&self) -> Option<&SharedString> {
        if self.stale { self.rows_at.as_ref() } else { None }
    }

    /// Whether the grid area shows rows at all (this run's, or kept ones).
    pub fn shows_rows(&self) -> bool {
        self.selected_table().is_some()
    }

    /// Whether this tab's own Activity is docked open under the grid.
    pub fn docked_open(&self) -> bool {
        self.docked_open
    }

    /// The Messages entries, oldest first.
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// Shows one of the outputs (the shell's ⌘J shows Activity).
    pub fn set_output_kind(&mut self, kind: OutputKind, cx: &mut Context<Self>) {
        self.output_kind = kind;
        // Asking for an output shows it.
        if self.panel == PanelSize::Collapsed {
            self.panel = PanelSize::Normal;
        }
        cx.notify();
    }

    /// Shows an execution plan in the Plan output (Explain / Explain analyze
    /// call this once `Connection::explain` lands).
    pub fn show_plan(&mut self, plan: Plan, window: &mut Window, cx: &mut Context<Self>) {
        let grid = PlanGrid::new(&plan.root);
        let table = cx.new(|cx| TableState::new(grid, window, cx).row_selectable(true).col_movable(false).sortable(false));
        self.plan = Some(PlanView {
            table,
            raw: plan.raw.into(),
            analyzed: plan.analyzed,
            planning_ms: plan.planning_ms,
            execution_ms: plan.execution_ms,
            show_raw: false,
        });
        self.output_kind = OutputKind::Plan;
        cx.notify();
    }

    /// Explains the selection, else the statement at the cursor. With
    /// `analyze` the server runs it; a statement that may write asks first
    /// (the server also refuses writes outside a transaction).
    pub fn explain(&mut self, analyze: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Not in a table tab: Open as query, then Explain (phase 22).
        if self.is_table_tab() {
            return;
        }
        let req = self.run_request(cx);
        self.explain_with(analyze, req, window, cx);
    }

    /// Explains through the session's gate: EXPLAIN ANALYZE of a statement
    /// that may write asks first (yes explains again with the token), and
    /// is refused where it can't be undone.
    fn explain_with(&mut self, analyze: bool, req: RunRequest, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_completions(cx);
        if self.running.is_some() || self.explaining.is_some() {
            return;
        }
        let Some(id) = self.connection(cx) else {
            self.show_problem("Choose a connection first", Some("Pick one in the sidebar, or add one with “New connection…”.".into()), cx);
            return;
        };
        let connections = ConnectionRegistry::global(cx);
        if connections.read(cx).connection(id).is_none() {
            self.show_problem("Not connected", Some("Connect, then explain again.".into()), cx);
            if !matches!(connections.read(cx).status(id), ConnStatus::Connecting) {
                connections.update(cx, |c, cx| c.connect(id, cx));
            }
            return;
        }
        // A token belongs to a session: one asked before waiting for a
        // connection is not sent; after the wait, the expectations are those
        // of the connection the tab got.
        let statement = self.cursor_statement;
        let Some(lease) = self.lease_or_wait(id, statement, window, cx, move |this, window, cx| {
            let req = RunRequest { token: None, ..this.run_request(cx) };
            this.explain_with(analyze, req, window, cx)
        }) else {
            return;
        };
        let connection: Arc<UserSession> = (*lease).clone();
        self.last_session = Some(SessionKey::new(id, connection.id));
        let (stmt, range) = {
            let editor = self.editor.read(cx);
            let text = editor.value().to_string();
            let selection = editor.selected_range();
            let range = if selection.is_empty() {
                jnana_db::sql::statement_at(&text, editor.cursor(), connection.engine())
            } else {
                Some(selection)
            };
            let Some(range) = range else { return };
            (text[range.clone()].trim().to_string(), Some(range))
        };
        if stmt.is_empty() {
            return;
        }
        match range {
            Some(range) => {
                let color = cx.theme().primary.opacity(0.1);
                self.ran_range.set(vec![RangeDecoration::new(range).with_style(RangeDecorationStyle::Fill).with_color(color)], cx);
            }
            None => self.ran_range.clear(cx),
        }
        let sql = stmt.clone();
        let (expect_epoch, expect_txn) = (req.expect_epoch, req.expect_txn);
        let (handle, work) = connection.start_explain(&sql, analyze, req);
        self.explain_run = Some(handle);
        self.explaining = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await.unwrap_or_else(|e| Err(anyhow::anyhow!(e)));
            _ = this.update_in(cx, |this, window, cx| {
                this.explaining = None;
                this.explain_run = None;
                match result {
                    Ok(Gated::Ran(plan)) => this.show_plan(plan, window, cx),
                    Ok(Gated::Refused(refusal)) => {
                        this.messages.clear();
                        this.show_refusal(&refusal, cx);
                        // Reconnect only: the tab's last run is not this Explain.
                        if let Some(m) = this.messages.last_mut() {
                            m.offers_run_again = false;
                        }
                    }
                    Ok(Gated::NeedsConfirmation(confirmation)) => {
                        let tab = cx.entity().downgrade();
                        this.ask_confirmation(confirmation, window, cx, |_, _| {}, move |token, window, cx| {
                            _ = tab.update(cx, |tab, cx| {
                                let req = RunRequest { token: Some(token), expect_epoch, expect_txn, ..tab.source_request() };
                                tab.explain_with(analyze, req, window, cx);
                            });
                        });
                    }
                    Err(e) => {
                        let what = if analyze { "Explain analyze failed" } else { "Explain failed" };
                        this.show_driver_problem(what, format!("{e:#}"), cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The query connection the tab holds on its connection (running on it,
    /// or pinned to it by a transaction or session state), if any.
    pub fn session_key(&self, cx: &App) -> Option<SessionKey> {
        let id = self.connection(cx)?;
        ConnectionRegistry::global(cx).read(cx).session_of(self.me).filter(|k| k.connection == id)
    }

    /// The query connection whose state the tab shows: the one it holds,
    /// else the one its last run went to (while open), else its
    /// connection's first open one.
    pub fn session_key_or_primary(&self, cx: &App) -> Option<SessionKey> {
        let id = self.connection(cx)?;
        let connections = ConnectionRegistry::global(cx).read(cx);
        self.session_key(cx)
            .or_else(|| self.last_session.filter(|k| k.connection == id && connections.user_session(*k).is_some()))
            .or_else(|| connections.primary(id))
    }

    /// A query connection of `id` for the tab's next run: the one it holds,
    /// else a free one (the one it used last when free). When every one is
    /// busy the run waits in line: this returns `None`, and `then` runs once
    /// a connection is granted (this then hands it that one). Cancel (Esc)
    /// leaves the line. `statement` (0-based) names the run in the panel.
    fn lease_or_wait(
        &mut self,
        id: Uuid,
        statement: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Option<Lease> {
        if let Some((granted, lease)) = self.granted.take()
            && granted == id
        {
            return Some(lease);
        }
        if self.waiting.is_some() {
            return None;
        }
        let me = self.me;
        let title = self.title();
        let connections = ConnectionRegistry::global(cx);
        if let Some(lease) = connections.update(cx, |c, _| c.try_acquire(me, id, title.clone())) {
            return Some(lease);
        }
        let acquire = match connections.update(cx, |c, _| c.acquire(me, id, title)) {
            Ok(acquire) => acquire,
            Err(e) => {
                self.acquire_failed(e, cx);
                return None;
            }
        };
        let task = cx.spawn_in(window, async move |this, cx| {
            let granted = acquire.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.waiting = None;
                cx.emit(QueryTabEvent::WaitingChanged);
                cx.notify();
                // The tab moved to another connection meanwhile: the
                // connection goes back unused.
                if this.connection(cx) != Some(id) {
                    return;
                }
                match granted {
                    Ok(lease) => {
                        this.granted = Some((id, lease));
                        then(this, window, cx);
                        // Not taken (nothing to run after all): it goes back.
                        this.granted = None;
                    }
                    Err(e) => this.acquire_failed(e, cx),
                }
            });
        });
        // The panel's elapsed time.
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let waiting = this.update(cx, |this, cx| {
                    cx.notify();
                    this.waiting.is_some()
                });
                if !matches!(waiting, Ok(true)) {
                    break;
                }
            }
        });
        self.waiting = Some(Waiting { connection: id, since: std::time::Instant::now(), statement, _task: task, _ticker: ticker });
        // The wait is the next thing to read.
        if self.panel == PanelSize::Collapsed {
            self.panel = PanelSize::Normal;
        }
        cx.emit(QueryTabEvent::WaitingChanged);
        cx.notify();
        None
    }

    fn acquire_failed(&mut self, e: AcquireError, cx: &mut Context<Self>) {
        match e {
            AcquireError::Open(e) => self.show_driver_problem("Couldn’t open a connection", e, cx),
            AcquireError::Closed => self.show_problem("Not connected", Some("Connect, then run again.".into()), cx),
        }
    }

    /// Cancel while the run waits for a connection: it leaves the line and
    /// nothing runs.
    pub fn end_wait(&mut self, cx: &mut Context<Self>) {
        if self.waiting.take().is_some() {
            cx.emit(QueryTabEvent::WaitingChanged);
            cx.notify();
        }
    }

    /// The connection the tab's run waits for a query connection of.
    pub fn waiting_for(&self) -> Option<Uuid> {
        self.waiting.as_ref().map(|w| w.connection)
    }

    /// How long the tab's run has waited for a connection.
    pub fn waited(&self) -> Option<Duration> {
        self.waiting.as_ref().map(|w| w.since.elapsed())
    }

    /// Drops the tab's run (cancelled, then it drains) and its wait for a
    /// connection: a run never continues on a connection the tab left.
    pub fn leave_run(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        self.explain_run = None;
        self.end_wait(cx);
        if self.running.take().is_some() {
            cx.emit(QueryTabEvent::RunningChanged);
            cx.notify();
        }
    }

    /// Sends `script` again as run `kind` (Run again; Reconnect and run
    /// again) on a query connection, waiting in line when all are busy.
    fn launch_again(&mut self, script: String, kind: RunKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.connection(cx) else { return };
        if ConnectionRegistry::global(cx).read(cx).connection(id).is_none() {
            return;
        }
        let again = script.clone();
        let base = self.run_base;
        let Some(lease) = self.lease_or_wait(id, base, window, cx, move |this, window, cx| this.launch_again(again, kind, window, cx)) else {
            return;
        };
        let connection: Arc<UserSession> = (*lease).clone();
        self.last_session = Some(SessionKey::new(id, connection.id));
        let row_limit = ConnectionRegistry::global(cx).read(cx).row_limit(cx);
        let total = jnana_db::sql::split_statements(&script, connection.engine()).len();
        let req = RunRequest { names: self.last_run_names.clone(), ..self.run_request(cx) };
        self.launch(script, total, kind, base, connection, Some(lease), row_limit, req, window, cx);
    }

    /// Switches the schema of the tab's own query connection to `schema`
    /// (borrowing one first): the connection then stays with the tab, so
    /// its next runs use the schema and no other tab's connection changes.
    pub fn set_schema(&mut self, schema: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.connection(cx) else { return };
        if ConnectionRegistry::global(cx).read(cx).connection(id).is_none() {
            return;
        }
        let again = schema.clone();
        let Some(lease) = self.lease_or_wait(id, None, window, cx, move |this, window, cx| this.set_schema(again, window, cx)) else {
            return;
        };
        self.last_session = Some(SessionKey::new(id, lease.id));
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_schema_on(lease, id, schema, cx));
    }

    /// A query connection of the tab's connection for work the tab starts
    /// on its own (paging, applying grid edits): resolves once one is free.
    pub(crate) fn acquire_for(tab: &Entity<Self>, cx: &mut App) -> Result<jnana_db::Acquire, AcquireError> {
        let this = tab.read(cx);
        let id = this.connection(cx).ok_or(AcquireError::Closed)?;
        let (me, title) = (this.me, this.title());
        ConnectionRegistry::global(cx).update(cx, |c, _| c.acquire(me, id, title))
    }

    /// Why Cancel can't stop this tab's statements (from the connection's
    /// published capabilities); `None` when it can.
    pub fn cancel_unavailable(&self, cx: &App) -> Option<CancelUnavailable> {
        let id = self.connection(cx)?;
        match &ConnectionRegistry::global(cx).read(cx).capabilities(id)?.cancel {
            CancelPath::Unavailable(CancelUnavailable::LaneFailed { .. }) => None,
            CancelPath::Unavailable(u) => Some(u.clone()),
            _ => None,
        }
    }

    /// Reopens the session after it was lost (through Connections, which
    /// owns sessions); with `run_again`, then sends the statements of the
    /// failed run again. Nothing re-runs without this click.
    fn reconnect(&mut self, run_again: bool, _window: &mut Window, cx: &mut Context<Self>) {
        if self.awaiting_reconnect.is_some() || self.running.is_some() {
            return;
        }
        let Some(id) = self.connection(cx) else { return };
        self.awaiting_reconnect = Some(session_ui::AwaitReconnect { run_again });
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.reconnect(id, cx));
        cx.notify();
    }

    fn on_explain(&mut self, _: &ExplainStatement, window: &mut Window, cx: &mut Context<Self>) {
        self.explain(false, window, cx);
    }

    fn on_explain_analyze(&mut self, _: &ExplainAnalyze, window: &mut Window, cx: &mut Context<Self>) {
        self.explain(true, window, cx);
    }

    fn toggle_raw_plan(&mut self, cx: &mut Context<Self>) {
        if let Some(plan) = self.plan.as_mut() {
            plan.show_raw = !plan.show_raw;
            cx.notify();
        }
    }

    /// "Planning 0.12 ms | Execution 3.40 ms" and the Tree/Raw switch.
    fn render_plan_receipt(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let plan = self.plan.as_ref()?;
        let theme = cx.theme().clone();
        let figure = |label: &'static str, ms: f64| {
            let (value, unit) = split_duration(&fmt::duration(Duration::from_secs_f64(ms.max(0.0) / 1000.0)));
            h_flex()
                .gap_1()
                .child(label)
                .child(div().font_family(theme.mono_font_family.clone()).text_color(theme.foreground).child(value))
                .child(unit)
        };
        let divider = || div().w(px(1.)).h(rems(0.875)).bg(theme.border);
        let mut row = h_flex().gap_3().text_xs().text_color(theme.muted_foreground);
        let mut first = true;
        for (label, ms) in [("Planning", plan.planning_ms), ("Execution", plan.execution_ms)] {
            if let Some(ms) = ms {
                if !first {
                    row = row.child(divider());
                }
                row = row.child(figure(label, ms));
                first = false;
            }
        }
        if !plan.analyzed {
            if !first {
                row = row.child(divider());
            }
            row = row.child("Estimated, not run");
        }
        Some(
            row.child(
                Button::new("plan-raw")
                    .small()
                    .outline()
                    .label(if plan.show_raw { "Tree" } else { "Raw" })
                    .tooltip(if plan.show_raw { "Show the plan as a tree" } else { "Show the plan as the server returned it" })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_raw_plan(cx))),
            ),
        )
    }

    /// Runs the selection when there is one, else the statement at the
    /// cursor (⌘↵).
    /// In a table tab, ⌘↵ runs the table query, like ⌘0 (phase 22, TT15).
    pub fn run_statement(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_table_tab() {
            self.run_table_query(window, cx);
            return;
        }
        self.start(RunKind::Statement, window, cx);
    }

    /// Runs statement `number` (1-based) of the file: ⌘1–⌘9, the gutter's
    /// badges and the Statements dialog. Nothing when there is no such
    /// statement.
    pub fn run_statement_number(&mut self, number: usize, window: &mut Window, cx: &mut Context<Self>) {
        if number >= 1 && number <= self.statements.len() {
            self.start(RunKind::Numbered(number - 1), window, cx);
        }
    }

    /// Runs the whole file (⌘⇧↵); nothing in a table tab, which has none.
    pub fn run_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_table_tab() {
            return;
        }
        self.start(RunKind::Script, window, cx);
    }

    /// Runs file statements `numbers` (1-based, inclusive) in one run, as
    /// Run file does for the whole file: it stops at the first statement
    /// the gate asks about (see [`Self::confirming`]). Nothing when the
    /// range is empty or past the file.
    pub fn run_statements(&mut self, numbers: std::ops::RangeInclusive<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let (first, last) = (*numbers.start(), *numbers.end());
        if first >= 1 && first <= last && last <= self.statements.len() {
            let kind = if first == last { RunKind::Numbered(first - 1) } else { RunKind::Range(first - 1, last - 1) };
            self.start(kind, window, cx);
        }
    }

    /// Runs statement `number` (1-based) with `answered`, the questions the
    /// user already answered yes for it elsewhere (an agent's approval
    /// card): when the gate asks only those, the tab doesn't ask again and
    /// sends it with the gate's token (the audit line still says it was
    /// confirmed). Anything else it asks as usual. The answer is used once.
    pub fn run_statement_confirmed(&mut self, number: usize, answered: Vec<jnana_db::Reason>, window: &mut Window, cx: &mut Context<Self>) {
        if number >= 1 && number <= self.statements.len() {
            self.preconfirmed = Some((number - 1, answered));
            self.start(RunKind::Numbered(number - 1), window, cx);
        }
    }

    /// The tab's confirmation while it is open: the statement and the
    /// reasons it asks about. A window with one open blocks agents.
    pub fn confirming(&self) -> Option<&ConfirmInfo> {
        self.confirming.as_ref()
    }

    /// How the user answered the tab's last confirmation (cleared when a
    /// new run starts).
    pub fn confirm_answer(&self) -> Option<ConfirmAnswer> {
        self.confirm_answer
    }

    /// The status bar's "Transaction open": brings the Commit bar (Commit,
    /// Roll back, what changed) into view, opening the output panel when
    /// it is collapsed. False when this tab's session has no open
    /// transaction (with writes or not, aborted or not).
    pub fn show_commit_bar(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(key) = self.session_key_or_primary(cx) else { return false };
        if !crate::txn::Transactions::try_global(cx).is_some_and(|t| t.read(cx).open(key).is_some()) {
            return false;
        }
        if self.panel == PanelSize::Collapsed {
            self.panel = PanelSize::Normal;
        }
        cx.notify();
        true
    }

    /// The agent's own COMMIT (or END) the current (or last) run held
    /// back under Confirm commits: not sent, nor anything after it; its
    /// transaction waits for the user's Commit. Cleared when a new run
    /// starts.
    pub fn held_commit(&self) -> Option<&HeldCommit> {
        self.held_commit.as_ref()
    }

    /// The agent waiting for the user's Commit or Roll back on this tab's
    /// transaction, and the step it is on (the app sets it from the
    /// agent's lock wait and clears it with `None`; a commit or rollback
    /// clears it too). The Commit bar then reads "{agent} is waiting for
    /// your Commit or Roll back · {step}" and offers no Always allow.
    pub fn set_commit_waiter(&mut self, agent: Option<SharedString>, step: Option<SharedString>, cx: &mut Context<Self>) {
        let waiter = agent.map(|a| (a, step));
        if self.commit_waiter != waiter {
            self.commit_waiter = waiter;
            cx.notify();
        }
    }

    /// The agent (and its step) the Commit bar says is waiting, if any.
    pub fn commit_waiter(&self) -> Option<(&SharedString, Option<&SharedString>)> {
        self.commit_waiter.as_ref().map(|(a, s)| (a, s.as_ref()))
    }

    /// What the gate would ask about first among `statements` on this
    /// tab's connection now (index), folding the transaction through them,
    /// as the session's gate does.
    fn first_confirming(&self, statements: &[String], engine: Engine, cx: &App) -> Option<usize> {
        use jnana_db::gate;
        let registry = ConnectionRegistry::global(cx).read(cx);
        let mode = gate::Mode::of(registry.profile(self.connection(cx)?)?);
        let state = match self.session_key(cx).and_then(|k| registry.txn(k)) {
            Some(t) => gate::GateState { epoch: t.epoch, txn: Some(t.id), open: Some((t.writes.len(), t.uncounted())) },
            None => gate::GateState::idle(jnana_db::Epoch::FIRST),
        };
        let prefs = gate::prefs();
        (0..statements.len()).find(|&i| matches!(gate::evaluate(mode, engine, prefs, state, gate::Source::Typed, &statements[..=i], ""), gate::Verdict::Confirm(_)))
    }

    /// Whether the whole file is running: the path bar's "Run file" is
    /// "Cancel" meanwhile.
    pub fn is_running_file(&self) -> bool {
        self.running.is_some() && self.run_kind == Some(RunKind::Script)
    }

    /// How many statements the editor holds.
    pub fn statement_count(&self) -> usize {
        self.statements.len()
    }

    /// The statement at the cursor (1-based), the one ⌘↵ runs.
    pub fn cursor_statement_number(&self) -> Option<usize> {
        self.cursor_statement.map(|ix| ix + 1)
    }

    /// The user asks to stop the running statement: Esc, the stop button,
    /// the gutter's stop. The run ends when the server answers the statement
    /// with its cancellation error.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.cancel_by(CancelledBy::User, cx);
    }

    /// [`Self::cancel`], saying who asked. Activity then says it on the
    /// stopped statement's row ("Stopped by you", "Stopped by LedgerBot"),
    /// so a stop is never credited to someone who did not ask for it
    /// (phase 23). The agent's **registered** name, never an MCP client's.
    pub fn cancel_by(&mut self, by: CancelledBy, cx: &mut Context<Self>) {
        // Counted here, before any early return and before the hop to
        // tokio: this is the moment the tab decided to cancel, and the only
        // point a headless test can see.
        self.cancel_requests += 1;
        self.pending = None;
        if self.waiting.is_some() {
            self.end_wait(cx);
            return;
        }
        // A file run between its statements: nothing is on the server to
        // cancel, but the rest is about to start, and letting it would be a
        // statement running after the run that owns it has ended — an
        // agent's work with no agent behind it and nothing on screen to
        // explain it. Ending the continuation is the cancel, here.
        if self.running.is_none() && std::mem::take(&mut self.append_outputs) {
            if let Some(stop) = self.confirm_stop.take() {
                // What it would have run is listed as not run, as always.
                self.push_not_run_after(stop.at, stop.rest, not_sent::Unsent::Stopped, cx);
            }
            cx.emit(QueryTabEvent::RunningChanged);
            cx.notify();
            return;
        }
        // Cancel unavailable: the button is off and Esc does nothing.
        if self.cancel_unavailable(cx).is_some() {
            return;
        }
        let Some(running) = self.running.as_mut() else { return };
        if running.cancelling {
            return;
        }
        let Some(canceller) = running.handle.as_ref().map(RunHandle::canceller) else { return };
        running.cancelling = true;
        let request = jnana_ui::on_tokio(cx, async move { canceller.cancel_by(by).await });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this
                        .messages
                        .push(Message::new(Tone::Info, "Cancel requested", None).with_problem(messages::Problem::CancelRequested)),
                    Err(e) => {
                        if let Some(r) = this.running.as_mut() {
                            r.cancelling = false;
                        }
                        this.messages.push(
                            Message::new(Tone::Error, "Couldn’t cancel the statement", Some(format!("{e:#}")))
                                .with_problem(messages::Problem::CancelFailed),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn compute_title(&self, cx: &App) -> SharedString {
        // A scratch tab's custom title is the workspace's "shop scratch"
        // (it keeps it in sync, so F2 does not hold there): its one named
        // statement's name comes first, as on board Main.
        if self.scratch
            && let Some(name) = self.title_from_name()
        {
            return name;
        }
        if let Some(title) = &self.custom_title {
            return title.clone();
        }
        // A table tab is named after its table; the schema is in the path bar.
        if let Some(target) = self.table_target() {
            return target.name().clone();
        }
        // A query tab with one named statement takes its name (phase 12).
        if let Some(name) = self.title_from_name() {
            return name;
        }
        // A script is named after its file.
        if let Some(name) = self.file.as_ref().and_then(|f| f.file_name()) {
            return name;
        }
        derive_title(&self.editor.read(cx).value())
            .unwrap_or_else(|| format!("Query {}", self.number))
            .into()
    }

    fn update_title(&mut self, cx: &mut Context<Self>) {
        let title = self.compute_title(cx);
        if title != self.title {
            self.title = title;
            cx.emit(QueryTabEvent::TitleChanged);
        }
    }

    fn on_connections_event(&mut self, _: &Entity<ConnectionRegistry>, event: &RegistryEvent, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(event, RegistryEvent::ActiveChanged(_)) {
            self.refresh_text_marks(cx);
        }
        let RegistryEvent::StatusChanged(id) = event else { return };
        self.on_session_status(*id, window, cx);
        let Some(kind) = self.pending else { return };
        if self.connection(cx) != Some(*id) {
            return;
        }
        match ConnectionRegistry::global(cx).read(cx).status(*id) {
            ConnStatus::Connected => {
                self.pending = None;
                self.start(kind, window, cx);
            }
            ConnStatus::Failed(e) => {
                self.pending = None;
                self.show_driver_problem("Couldn’t connect", e, cx);
            }
            _ => {}
        }
    }

    /// Jnana itself stopped the run, in Jnana's own words ("Choose a
    /// connection first"). Nothing was sent, so there is no run row to read
    /// it under: the tab says it in its own Activity (phase 23).
    fn show_problem(&mut self, title: &str, body: Option<String>, cx: &mut Context<Self>) {
        self.messages = vec![Message::new(Tone::Error, title, body.clone()).with_problem(messages::Problem::Connect)];
        self.push_not_sent(not_sent::jnana_problem(title, body.as_deref()), cx);
        cx.notify();
    }

    /// A connect that failed: the driver's own text, quoted as the
    /// driver's, with Reconnect and run again (phase 23).
    fn show_driver_problem(&mut self, title: &str, error: String, cx: &mut Context<Self>) {
        self.messages = vec![Message::new(Tone::Error, title, Some(error.clone())).with_problem(messages::Problem::Connect)];
        self.push_not_sent(not_sent::from_driver(title, &error), cx);
        cx.notify();
    }

    /// The engine the tab's SQL is written for: its connection's; `None`
    /// without one (no dialect-specific behaviour).
    fn engine(&self, cx: &App) -> Option<Engine> {
        self.connection(cx).and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.engine))
    }

    /// The text changed by an edit (typing, paste, Format SQL, an insert):
    /// what was run is stale, the gutter's ✓ and ✗ go, and the file saves.
    fn on_text_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ran_range.clear(cx);
        if self.agent_text.as_deref() != Some(self.editor.read(cx).value().as_ref()) {
            self.agent_range.clear(cx);
            self.agent_text = None;
            // Not the agent's own edit: the user's (typing, paste, Format).
            self.last_user_edit = Some(std::time::Instant::now());
        }
        self.file_marks = false;
        // Splitting again also updates the title (a query's name).
        self.refresh_text_marks(cx);
        self.schedule_save(window, cx);
    }

    /// Splits the text into statements again and recolours what the grammar
    /// misses: after an edit, a reload or a change of engine.
    fn refresh_text_marks(&mut self, cx: &mut Context<Self>) {
        let engine = self.engine(cx);
        self.statements = {
            let text = self.editor.read(cx).value();
            Statements::parse(&text, engine)
        };
        self.mark_extra_keywords(cx);
        self.cursor_statement = None;
        self.sync_cursor_statement(cx);
        // A one-statement tab's title is its query's name (phase 12).
        self.update_title(cx);
        cx.notify();
    }

    /// Follows the cursor to its statement and tints that statement's
    /// stretch of the gutter.
    fn sync_cursor_statement(&mut self, cx: &mut Context<Self>) {
        let cursor = self.editor.read(cx).cursor();
        let current = self.statements.at_cursor(cursor);
        let range = current.and_then(|ix| self.statements.get(ix)).map(|s| s.range().clone());
        let band = self.gutter_band.get_ranges(cx);
        if current == self.cursor_statement && band.first() == range.as_ref() {
            return;
        }
        self.cursor_statement = current;
        let color = gutter::band_color(cx);
        self.gutter_band.set(range.into_iter().map(|r| GutterDecoration::new(r).with_color(color)).collect(), cx);
        cx.notify();
    }

    /// Colours multi-word clauses the grammar does not know, for the tab's
    /// engine, and puts double-quoted identifiers back in ink: the grammar
    /// (tree-sitter-sequel) parses `"Quoted"` as a literal, so the theme
    /// gives it the string colour. Single-quoted strings keep it, and so do
    /// MySQL's double-quoted strings (the tokenizer reads them as strings).
    fn mark_extra_keywords(&self, cx: &mut Context<Self>) {
        const MAX_BYTES: usize = 256 * 1024;
        let engine = self.engine(cx);
        let text = self.editor.read(cx).value();
        let Some(style) = cx.theme().highlight_theme.style("keyword") else { return };
        let ink = gpui_kit::HighlightStyle { color: Some(cx.theme().foreground), ..Default::default() };
        let (marks, quoted) = if text.len() <= MAX_BYTES {
            let marks = engine.map(|e| extra_keyword_ranges(&text, e)).unwrap_or_default();
            // Without a connection, SQL's standard: "x" is an identifier.
            (marks, quoted_ident_ranges(&text, engine.unwrap_or(Engine::Postgres)))
        } else {
            (Vec::new(), Vec::new())
        };
        let decorations = marks
            .into_iter()
            .map(|r| TextDecoration::new(r, style))
            .chain(quoted.into_iter().map(|r| TextDecoration::new(r, ink)))
            .collect();
        self.keyword_marks.set(decorations, cx);
    }

    /// The editor lost focus: its completion overlay and the suggestions go.
    fn on_editor_focus_out(&mut self, cx: &mut Context<Self>) {
        self.dismiss_completions(cx);
        self.clear_suggestions(cx);
    }

    fn dismiss_completions(&self, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| editor.dismiss_completion_overlay(cx));
    }

    fn start(&mut self, kind: RunKind, window: &mut Window, cx: &mut Context<Self>) {
        // Every run (keys, buttons, the gutter) closes the suggestions.
        self.clear_suggestions(cx);
        // A new run of its own: not the rest of a stopped file run.
        if self.running.is_none() && self.confirming.is_none() {
            self.confirm_stop = None;
            self.append_outputs = false;
            self.confirm_answer = None;
            self.held_commit = None;
            self.commit_allowed_for = None;
        }
        // Who runs it: an agent gives a reason for each of its runs
        // ([`Self::set_next_run_reason`]) and works under its strip; the
        // rest (the continuation of a stopped file run included) keep it.
        if self.running.is_none() && self.confirming.is_none() && !self.append_outputs {
            self.run_by = self.next_run_reason.as_ref().map(|_| self.agent_strip.as_ref().map_or_else(|| "The agent".to_string(), |s| s.agent.clone()));
        }
        // An earlier answer is for this statement's run only.
        if self.preconfirmed.as_ref().is_some_and(|(ix, _)| kind != RunKind::Numbered(*ix)) {
            self.preconfirmed = None;
        }
        // Your own SQL ends edit mode; with pending changes the grid asks
        // first, and runs this again once they are discarded.
        if kind != RunKind::Table {
            let tab = cx.entity().downgrade();
            let again = move |window: &mut Window, cx: &mut App| {
                _ = tab.update(cx, |tab, cx| tab.start(kind, window, cx));
            };
            if !self.results_ui.update(cx, |c, cx| c.allow_user_run(again, window, cx)) {
                return;
            }
        }
        #[cfg(any(test, feature = "test-support"))]
        self.run_requests.push(match (kind, &self.table) {
            (RunKind::Table, Some(table)) => table.sql.to_string(),
            (RunKind::Numbered(ix), _) => format!("Statement {}", ix + 1),
            (RunKind::Range(a, b), _) => format!("Statements {}-{}", a + 1, b + 1),
            _ => format!("{kind:?}"),
        });
        self.start_checked(kind, window, cx);
    }

    /// Starts a run. What needs a yes or is refused, the session's gate
    /// says when the run comes back ([`Self::finish_gated`]).
    fn start_checked(&mut self, kind: RunKind, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_completions(cx);
        // While Reconnect (and run again) waits, a new run would replace the
        // statements it replays (and race the reconnect).
        if self.running.is_some() || self.awaiting_reconnect.is_some() {
            return;
        }
        let Some(id) = self.connection(cx) else {
            self.show_problem("Choose a connection first", Some("Pick one in the sidebar, or add one with “New connection…”.".into()), cx);
            return;
        };
        let connections = ConnectionRegistry::global(cx);
        // A test's simulated runs need no server connection.
        #[cfg(any(test, feature = "test-support"))]
        let simulated = self.simulated.is_some();
        #[cfg(not(any(test, feature = "test-support")))]
        let simulated = false;
        if !simulated && connections.read(cx).connection(id).is_none() {
            match connections.read(cx).status(id) {
                ConnStatus::Connecting => self.pending = Some(kind),
                ConnStatus::Failed(e) => {
                    self.pending = Some(kind);
                    self.messages = vec![Message::new(Tone::Info, "Reconnecting…", Some(e.clone()))];
                    // One row for the connection's state: it becomes
                    // "Reconnected", or the driver's failure (phase 23).
                    self.push_not_sent(not_sent::reconnecting(&e), cx);
                    connections.update(cx, |c, cx| c.connect(id, cx));
                }
                _ => {
                    if self.hold_run(kind, id, cx) {
                        return;
                    }
                    self.pending = Some(kind);
                    connections.update(cx, |c, cx| c.connect(id, cx));
                }
            }
            cx.notify();
            return;
        };
        // An agent never asks to commit: its allowed writes cover its own
        // COMMIT (or END). Under Confirm commits it is held only when the
        // transaction also holds writes that aren't the agent's: then it
        // isn't sent, nor anything after it; the statements before it run
        // and the transaction waits for the user's Commit. Messages says so.
        if self.held_commit.is_none()
            && let Some(agent) = self.run_by.clone()
            && let Some((first, last)) = match kind {
                RunKind::Script => self.statements.len().checked_sub(1).map(|last| (0, last)),
                RunKind::Range(first, last) => Some((first, last)),
                RunKind::Numbered(ix) => Some((ix, ix)),
                RunKind::Statement | RunKind::Table => None,
            }
            && let Some(engine) = self.engine(cx)
        {
            let text = self.editor.read(cx).value().to_string();
            let commit = (first..=last).find_map(|ix| {
                let sql = self.statements.get(ix).and_then(|s| text.get(s.range().clone()))?;
                jnana_db::AllowKind::is_commit(sql, engine).then(|| (ix, sql.trim().to_string()))
            });
            if let Some((at, sql)) = commit {
                match self.agent_commit_held(&agent, id, cx) {
                    Some(true) => {
                        self.held_commit = Some(HeldCommit { statement: at, sql, rest: last - at, told: false });
                        if at == first {
                            // Nothing before it: nothing runs.
                            self.next_run_reason = None;
                            self.messages.clear();
                            self.tell_held_commit(cx);
                            cx.emit(QueryTabEvent::RunningChanged);
                            cx.notify();
                            return;
                        }
                        let before = if at - 1 == first { RunKind::Numbered(first) } else { RunKind::Range(first, at - 1) };
                        self.start_checked(before, window, cx);
                        return;
                    }
                    Some(false) => self.commit_allowed_for = Some(agent),
                    None => {}
                }
            }
        }
        // The user's rule: a file run stops at the first statement the gate
        // asks about (no WHERE, one that commits by itself). The statements
        // before it run; it runs alone behind the question; nothing after
        // it runs, whatever the answer, and each one that didn't gets its
        // own "Not run" row (phase 23).
        let file_run = match kind {
            RunKind::Script => Some((0, self.statements.len().saturating_sub(1))),
            RunKind::Range(first, last) => Some((first, last)),
            _ => None,
        };
        if let Some((first, last)) = file_run
            && last > first
            && let Some(engine) = self.engine(cx)
        {
            let text = self.editor.read(cx).value().to_string();
            let texts: Vec<String> =
                (first..=last).filter_map(|ix| self.statements.get(ix).and_then(|s| text.get(s.range().clone())).map(str::to_string)).collect();
            if let Some(k) = self.first_confirming(&texts, engine, cx) {
                let at = first + k;
                self.confirm_stop = Some(ConfirmStop { at, rest: last - at, prefix: k > 0 });
                let next = match k {
                    0 => RunKind::Numbered(at),
                    1 => RunKind::Numbered(first),
                    _ => RunKind::Range(first, at - 1),
                };
                self.start_checked(next, window, cx);
                return;
            }
        }
        #[cfg(any(test, feature = "test-support"))]
        if let Some(runs) = self.simulated.clone() {
            self.start_simulated(kind, runs, window, cx);
            return;
        }
        let statement = match kind {
            RunKind::Numbered(ix) | RunKind::Range(ix, _) => Some(ix),
            RunKind::Script => Some(0),
            RunKind::Statement => self.cursor_statement,
            RunKind::Table => None,
        };
        let Some(lease) = self.lease_or_wait(id, statement, window, cx, move |this, window, cx| this.start(kind, window, cx)) else {
            return;
        };
        // The run counts its own use of the connection once started; the
        // lease goes back when this returns.
        let connection: Arc<UserSession> = (*lease).clone();
        self.last_session = Some(SessionKey::new(id, connection.id));
        let row_limit = connections.read(cx).row_limit(cx);
        if kind == RunKind::Table {
            let Some(sql) = self.table.as_ref().map(|t| t.sql.to_string()) else { return };
            self.ran_range.clear(cx);
            let req = self.run_request(cx);
            self.launch(sql, 1, kind, None, connection, Some(lease), row_limit, req, window, cx);
            return;
        }
        if self.editor.read(cx).value().trim().is_empty() {
            return;
        }
        // Names first (phase 12): the `-- jnana:` lines are part of the
        // run's edit, one undo step, and History records them with the run.
        let reason = self.next_run_reason.take();
        let names: Vec<_> = self
            .name_before_run(kind, connection.engine(), window, cx)
            .into_iter()
            .map(|n| jnana_db::gate::RunName { reason: reason.clone(), ..n })
            .collect();
        let editor = self.editor.read(cx);
        let text = editor.value().to_string();
        let selection = editor.selected_range();
        let cursor = editor.cursor();
        let (ran, script) = run_text(kind, &text, selection.clone(), cursor, connection.engine(), |ix| {
            self.statements.get(ix).map(|s| s.range().clone())
        });
        // Which file statement the run starts at, to number its results and
        // mark its progress in the gutter.
        let base = match kind {
            RunKind::Statement if !selection.is_empty() => None,
            RunKind::Statement => ran.as_ref().and_then(|r| self.statements.starting_at(r.start)),
            RunKind::Numbered(ix) | RunKind::Range(ix, _) => ran.as_ref().map(|_| ix),
            RunKind::Script => Some(0),
            RunKind::Table => None,
        };
        match &ran {
            Some(range) => {
                let color = cx.theme().primary.opacity(0.1);
                self.ran_range.set(vec![RangeDecoration::new(range.clone()).with_style(RangeDecorationStyle::Fill).with_color(color)], cx);
            }
            None => self.ran_range.clear(cx),
        }

        let statements = jnana_db::sql::split_statements(&script, connection.engine());
        let total = statements.len();
        if total == 0 {
            self.next_run_source = None;
            self.messages = vec![Message::new(Tone::Info, "Nothing to run", Some("The editor holds no statement at the cursor.".into()))];
            self.push_not_sent(not_sent::nothing_to_run(), cx);
            cx.notify();
            return;
        }
        let req = RunRequest { names, ..self.run_request(cx) };
        self.launch(script, total, kind, base, connection, Some(lease), row_limit, req, window, cx);
    }

    /// Sends `script` through the session's gate and streams its results.
    /// A run that needs a yes or is refused comes back unsent.
    #[allow(clippy::too_many_arguments)]
    fn launch(
        &mut self,
        script: String,
        total: usize,
        kind: RunKind,
        base: Option<usize>,
        connection: Arc<UserSession>,
        lease: Option<Lease>,
        row_limit: usize,
        req: RunRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_script = Some(script.clone());
        self.last_run_names = req.names.clone();
        self.run_notice = None;
        let relaunch = Relaunch {
            script: script.clone(),
            total,
            kind,
            base,
            session: connection.clone(),
            row_limit,
            expect_epoch: req.expect_epoch,
            expect_txn: req.expect_txn,
            source: req.source.clone(),
        };
        // A palette run's source is this run's alone.
        self.next_run_source = None;
        // Rows arrive in chunks while the statement runs; the grid grows in place.
        let (tx, mut rx) = tokio::sync::mpsc::channel::<StreamEvent>(16);
        // The table query is Jnana's SQL, not the user's: Activity, not History.
        let unrecorded = kind == RunKind::Table;
        let (handle, work) = if unrecorded {
            connection.start_streaming_unrecorded(&script, row_limit, req, tx)
        } else {
            connection.start_streaming(&script, row_limit, req, tx)
        };
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = rx.recv().await {
                if this.update_in(cx, |this, window, cx| this.on_stream_event(event, row_limit, window, cx)).is_err() {
                    return;
                }
            }
            // A run that never started (its handle dropped while it waited)
            // ends like one that ran nothing.
            let gated = work.await.unwrap_or(Gated::Ran(()));
            _ = this.update_in(cx, |this, window, cx| this.finish_gated(gated, relaunch, window, cx));
        });
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let running = this.update(cx, |this, cx| {
                    cx.notify();
                    this.running.is_some()
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        });
        self.begin_outputs(total);
        self.run_kind = Some(kind);
        self.run_base = base;
        self.file_marks = matches!(kind, RunKind::Script | RunKind::Range(..)) || (self.file_marks && self.stmt_offset > 0);
        let cancel_off = self.cancel_unavailable(cx).is_some();
        self.running = Some(Running {
            engine: connection.engine(),
            handle: Some(handle),
            cancel_off,
            cancelling: false,
            lease,
            _task: task,
            _ticker: ticker,
        });
        self.context_menu = None;
        cx.emit(QueryTabEvent::RunningChanged);
        cx.notify();
    }

    /// Clears the last run's output for a run of `total` statements.
    fn begin_outputs(&mut self, total: usize) {
        // The statement a file run stopped at adds its result after the
        // ones before it.
        if std::mem::take(&mut self.append_outputs) {
            self.stmt_offset = self.outputs.len();
            self.run_total = self.outputs.len() + total;
            self.table_subscription = None;
            return;
        }
        self.stmt_offset = 0;
        // The last rows stay on screen if this run fails without rows of its
        // own (phase 23); `complete_run` decides.
        self.kept = self.outputs.iter().rposition(|o| matches!(o.body, OutputBody::Rows(_))).map(|ix| self.outputs.remove(ix)).or(self.kept.take());
        self.stale = false;
        // A new run reads again: whatever the rolled-back transaction held
        // is no longer what the grid is about to show.
        self.rows_rolled_back = false;
        self.rows_commit_unknown = false;
        self.outputs.clear();
        self.run_sent = 0;
        self.selected_output = 0;
        self.table_subscription = None;
        self.messages.clear();
        // The tab's own rows belong to one run, as its messages do.
        self.clear_not_sent();
        self.run_total = total;
        self.steps_open = false;
        // A run's output is the next thing to read.
        if self.panel == PanelSize::Collapsed {
            self.panel = PanelSize::Normal;
        }
    }

    /// The end of a run, as the gate let it go: it ran (its results are
    /// shown already), it waits for a yes (asked now; yes sends it again
    /// with the token), or it was refused (nothing was sent).
    fn finish_gated(&mut self, gated: Gated<()>, relaunch: Relaunch, window: &mut Window, cx: &mut Context<Self>) {
        match gated {
            Gated::Ran(()) => self.finish(relaunch.total, window, cx),
            Gated::Refused(refusal) => {
                if self.running.take().is_none() {
                    return;
                }
                self.show_refusal(&refusal, cx);
                // A refusal partway through a file stops the rest, and
                // `complete_run`'s "Not run" rows are only written when a
                // statement *failed* — nothing here did, so without this the
                // statements behind the refused one would be listed nowhere
                // (phase 23: what didn't run is listed as not run). The
                // refused statement has the refusal's own row; these are the
                // ones that never got that far. Keyed by statement number,
                // so they replace rather than repeat.
                if let Some(base) = self.run_base {
                    let ran = self.outputs.len();
                    self.push_not_run_after(base + ran, relaunch.total.saturating_sub(ran + 1), not_sent::Unsent::Refused, cx);
                }
                self.complete_run(relaunch.total, window, cx);
            }
            Gated::NeedsConfirmation(confirmation) => {
                let Some(running) = self.running.take() else {
                    return;
                };
                // The tab keeps its connection while it asks: given back,
                // the run sent again on it would open a transaction no tab
                // holds (shown as none open, and the next run gets another
                // connection).
                self.confirm_lease = running.lease;
                cx.emit(QueryTabEvent::RunningChanged);
                cx.notify();
                let statement = if relaunch.total == 1 { relaunch.base } else { None };
                let sql = relaunch.script.clone();
                let send: Rc<dyn Fn(&mut Self, jnana_db::ConfirmToken, &mut Window, &mut Context<Self>)> = Rc::new(move |this, token, window, cx| {
                    let r = relaunch.clone();
                    let req = RunRequest {
                        token: Some(token),
                        expect_epoch: r.expect_epoch,
                        expect_txn: r.expect_txn,
                        source: r.source.clone(),
                        ..this.source_request()
                    };
                    // On the connection the tab kept through the question.
                    let lease = this.confirm_lease.take();
                    this.launch(r.script, r.total, r.kind, r.base, r.session, lease, r.row_limit, req, window, cx);
                });
                self.gate_asks(confirmation, statement, sql, send, window, cx);
            }
        }
    }

    fn on_stream_event(&mut self, event: StreamEvent, row_limit: usize, window: &mut Window, cx: &mut Context<Self>) {
        let engine = match &self.running {
            Some(r) => r.engine,
            None => return,
        };
        self.apply_stream_event(engine, event, row_limit, window, cx);
    }

    /// Shows one streamed event of a run on `engine`.
    fn apply_stream_event(&mut self, engine: Engine, event: StreamEvent, row_limit: usize, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            StreamEvent::Started { sql, stmt } => {
                let statement = self.run_base.map(|base| base + stmt);
                self.outputs.push(StatementOutput { sql, statement, engine, elapsed: Duration::ZERO, kind: None, body: OutputBody::Pending, error: None, notices: Vec::new() });
            }
            StreamEvent::Columns { stmt, columns } => {
                let stmt = stmt + self.stmt_offset;
                let connection = self.connection(cx);
                let Some(output) = self.outputs.get_mut(stmt) else { return };
                let rs = ResultSet { columns, cells: Vec::new(), truncated: false };
                let mut grid = ResultsGrid::new(rs, window, cx);
                // A table tab's headers carry the marks (Q22-3).
                let is_table = self.table.is_some();
                if is_table {
                    grid.set_header_marks(Some(crate::grid::HeaderMarks::default()));
                    grid.fit_to_sample(window, cx);
                }
                let key = pins::pin_key(connection, &output.sql, output.engine, grid.column_names());
                grid.restore_pins(key, cx);
                output.body = OutputBody::Rows(cx.new(|cx| {
                    TableState::new(grid, window, cx)
                        .cell_selectable(true)
                        .row_selectable(true)
                        .row_header(false)
                        // A table tab's headers drag to move (Q22-4).
                        .col_movable(is_table)
                        // A header click sorts; it does not select the column.
                        .col_selectable(false)
                        .sortable(true)
                }));
                // Follow the newest result set as it arrives.
                self.select_output(stmt, window, cx);
                self.output_kind = OutputKind::Results;
            }
            StreamEvent::Rows { stmt, cells } => {
                let stmt = stmt + self.stmt_offset;
                let Some(OutputBody::Rows(table)) = self.outputs.get(stmt).map(|o| &o.body) else { return };
                table.update(cx, |table, cx| {
                    let first = table.delegate().row_count() == 0;
                    table.delegate_mut().append_rows(cells, false);
                    if first {
                        // Size columns to real values, not just headers.
                        table.delegate_mut().fit_to_sample(window, cx);
                        table.refresh(cx);
                    }
                    cx.notify();
                });
            }
            StreamEvent::Done { stmt, summary } => {
                let stmt = stmt + self.stmt_offset;
                let mut message = match &summary.outcome {
                    // The session may have said already what became of it.
                    StreamOutcome::Unknown(_) => {
                        let reconnected = self.lost_strip.as_ref().is_some_and(|s| s.reconnected());
                        let in_flight = self.lost_in_flight.as_ref().filter(|f| session_ui::in_flight_statement(f) == summary.sql.trim());
                        messages::for_unknown(&summary.sql, in_flight, self.lost_writes, reconnected)
                    }
                    _ => messages::for_summary(&summary, row_limit),
                };
                message.session_lost = summary.error_kind == Some(ErrorKind::SessionLost);
                if message.session_lost {
                    message.problem = Some(messages::Problem::Lost);
                } else if summary.error_kind == Some(ErrorKind::Refused) {
                    message.problem = Some(messages::Problem::Refused);
                }
                // Run again resends the whole run: only when none of it reached the server.
                message.offers_run_again = self.run_sent == 0 && !summary.sent;
                if summary.sent {
                    self.run_sent += 1;
                }
                self.messages.push(message);
                // What the server said while it ran (RAISE NOTICE, warnings,
                // Oracle's DBMS_OUTPUT), after its entry.
                self.messages.extend(messages::for_notices(&summary.notices));
                if let Some(note) = &summary.note {
                    self.messages.push(messages::for_drift(note));
                }
                let Some(output) = self.outputs.get_mut(stmt) else { return };
                output.elapsed = summary.elapsed;
                output.notices = summary.notices.clone();
                output.kind = Some(summary.kind);
                match summary.outcome {
                    StreamOutcome::Rows { truncated, .. } => {
                        if let OutputBody::Rows(table) = &output.body {
                            table.update(cx, |t, cx| {
                                t.delegate_mut().set_truncated(truncated);
                                // Its fetch completed: the rows are as of now.
                                t.delegate_mut().mark_loaded(chrono::Local::now());
                                cx.notify();
                            });
                        }
                    }
                    StreamOutcome::Affected(n) => output.body = OutputBody::Affected(n),
                    StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => {
                        output.body = OutputBody::Error;
                        output.error = Some(e.to_string());
                    }
                }
            }
        }
        cx.notify();
    }

    /// Runs statement `at`, the one a file run stopped at, after the ones
    /// before it (a test plays its run instead).
    fn continue_stopped(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(play) = self.test_continue.take() {
            play(self, at, window, cx);
            return;
        }
        self.start_checked(RunKind::Numbered(at), window, cx);
    }

    fn finish(&mut self, total: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.take().is_none() {
            return;
        }
        self.complete_run(total, window, cx);
    }

    /// Shows the outcome of the run that just ended and announces it.
    fn complete_run(&mut self, total: usize, window: &mut Window, cx: &mut Context<Self>) {
        let failed = self.outputs.iter().any(|o| matches!(o.body, OutputBody::Error));
        // An answer given before is for one run: a later run of the same
        // statement asks again.
        self.preconfirmed = None;
        let mut total = total;
        match self.confirm_stop {
            // The statements before the one Jnana asks about ran: it runs
            // next, alone, behind its question, after their results.
            Some(stop) if stop.prefix && !failed && self.outputs.len() >= total => {
                self.confirm_stop = Some(ConfirmStop { prefix: false, ..stop });
                self.append_outputs = true;
                let at = stop.at;
                cx.defer_in(window, move |this, window, cx| {
                    if this.append_outputs {
                        this.continue_stopped(at, window, cx);
                        // It didn't start (no connection, a wait): it isn't
                        // the rest of this run any more.
                        if this.running.is_none() && this.confirming.is_none() {
                            this.append_outputs = false;
                            this.confirm_stop = None;
                        }
                    }
                });
            }
            // They failed or were cancelled: the rest never runs either.
            Some(stop) if stop.prefix => {
                self.confirm_stop = None;
                total += stop.rest + 1;
            }
            // The statement it stopped at ran (or was refused).
            Some(stop) => {
                self.confirm_stop = None;
                if !failed || stop.rest > 0 {
                    self.messages.push(messages::stopped_at_confirmation(stop.at + 1, stop.rest, true));
                }
                // The asked statement ran, so it has a run row of its own;
                // the ones behind it never reached the server (phase 23).
                self.push_not_run_after(stop.at, stop.rest, not_sent::Unsent::Confirmation, cx);
            }
            None => {}
        }
        // The agent's COMMIT that Confirm commits held back, once the
        // statements before it are done.
        if self.confirm_stop.is_none() {
            self.tell_held_commit(cx);
        }
        // A merge waited for this run (phase 15g): the tab moves once
        // nothing of it runs any more.
        self.move_when_idle(cx);
        if failed && let Some(note) = messages::script_stopped(self.outputs.len(), total) {
            self.messages.push(note);
            // The statements behind the one that stopped the run never
            // reached the server: one "Not run" row each, so the user sees
            // which they were and not only how many (phase 23,
            // q23-agent-in-file).
            if let Some(base) = self.run_base {
                let ran = self.outputs.len();
                self.push_not_run_after(base + ran.saturating_sub(1), total - ran, not_sent::Unsent::Failed, cx);
            }
        }
        // Show the last result with rows: in a script that is usually the one asked for.
        let last_rows = self.outputs.iter().rposition(|o| matches!(o.body, OutputBody::Rows(_)));
        // The grid keeps the last good rows when this run failed without
        // any of its own (phase 23, q23-run-failed). It does not clear:
        // what the user was reading survives an error that already has its
        // own place, and the bottom line labels the rows with their time.
        match last_rows {
            Some(_) => {
                self.kept = None;
                self.stale = false;
                self.rows_at = Some(SharedString::from(chrono::Local::now().format("%H:%M").to_string()));
            }
            // A table tab shows what its load ran into in place of the grid
            // (TT12); keeping rows is the query tab's answer (q23-run-failed).
            None if failed && self.kept.is_some() && !self.is_table_tab() => self.stale = true,
            None => {
                self.kept = None;
                self.stale = false;
                self.rows_at = None;
            }
        }
        self.select_output(last_rows.unwrap_or(self.outputs.len().saturating_sub(1)), window, cx);
        // A run's results are the next thing to read.
        self.output_kind = OutputKind::Results;
        // A failure opens this tab's Activity on its row (phase 23): the
        // server's words live under the run that produced them.
        if failed && !self.is_table_tab() {
            self.open_docked(cx);
        }

        self.after_run(cx);
        cx.emit(QueryTabEvent::RunningChanged);
        cx.notify();
    }

    fn select_output(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_output = ix;
        self.context_menu = None;
        self.refresh_history_count(cx);
        self.table_subscription = self.selected_table().map(|table| {
            cx.subscribe_in(&table, window, |this, table, event: &TableEvent, window, cx| match event {
                TableEvent::RightClickedCell(_, _) => this.open_cell_menu(table.clone(), window, cx),
                // Edit mode: a double click types into the cell.
                TableEvent::DoubleClickedCell(row, col) => {
                    let (row, col) = (*row, *col);
                    this.results_ui.update(cx, |c, cx| c.on_double_click(row, col, window, cx));
                }
                // Esc in the grid clears the picked rows with the selection.
                TableEvent::ClearSelection => {
                    table.update(cx, |t, cx| {
                        t.delegate_mut().clear_picked();
                        cx.notify();
                    });
                    cx.notify();
                }
                _ => cx.notify(),
            })
        });
        // The controls around the grid follow the result shown (the kept
        // rows of an earlier run, while this one failed without any).
        if let Some(table) = self.selected_table()
            && let Some(output) = self.shown_output()
        {
            let from_table = self.results_from_table_query();
            let (statement, sql, engine) = (output.statement, output.sql.clone(), output.engine);
            let connection = self.connection(cx);
            self.results_ui.update(cx, |c, cx| c.attach(&table, from_table, statement, sql, engine, connection, window, cx));
        }
        cx.notify();
    }

    /// The result the grid area shows: this run's selected output, or the
    /// rows kept from an earlier run while the last run failed without any
    /// of its own (phase 23).
    fn shown_output(&self) -> Option<&StatementOutput> {
        if self.stale { self.kept.as_ref() } else { self.outputs.get(self.selected_output) }
    }

    fn selected_table(&self) -> Option<Entity<TableState<ResultsGrid>>> {
        match &self.shown_output()?.body {
            OutputBody::Rows(t) => Some(t.clone()),
            _ => None,
        }
    }

    /// The grid of the result shown, if it has rows (read by the automation
    /// driver).
    pub fn shown_results(&self) -> Option<Entity<TableState<ResultsGrid>>> {
        self.selected_table()
    }

    /// Each statement's output of the last run, as its receipt tells it, and
    /// which one is shown (read by the automation driver).
    pub fn output_receipts(&self, cx: &App) -> (Vec<OutputReceipt>, usize) {
        let receipts = self
            .outputs
            .iter()
            .map(|o| {
                let (body, rows, affected) = match &o.body {
                    OutputBody::Pending => ("pending", None, None),
                    OutputBody::Rows(t) => ("rows", Some(t.read(cx).delegate().row_count()), None),
                    OutputBody::Affected(n) => ("affected", None, Some(*n)),
                    OutputBody::Error => ("error", None, None),
                };
                let error = o.error.as_deref().map(|e| jnana_db::error::DbError::parse(o.engine, e));
                let error_text = o.error.as_deref().map(|e| jnana_db::error::without_position(e).into_owned());
                let grid = match &o.body {
                    OutputBody::Rows(t) => Some(t.clone()),
                    _ => None,
                };
                let output = o.notices.iter().filter(|n| n.severity == messages::OUTPUT_SEVERITY).map(|n| n.message.clone()).collect();
                OutputReceipt { sql: o.sql.clone(), statement: o.statement, elapsed: o.elapsed, body, rows, affected, error, error_text, grid, notices: o.notices.clone(), output }
            })
            .collect();
        (receipts, self.selected_output)
    }

    /// An Explain is under way.
    pub fn is_explaining(&self) -> bool {
        self.explaining.is_some()
    }

    fn open_cell_menu(&mut self, table: Entity<TableState<ResultsGrid>>, window: &mut Window, cx: &mut Context<Self>) {
        let focus = table.focus_handle(cx);
        // The column right-clicked, unless it is the row-number column.
        let column = {
            let state = table.read(cx);
            let grid = state.delegate();
            state
                .right_clicked_cell()
                .and_then(|(_, col)| grid.data_col(col))
                .map(|c| (c, grid.is_pinned(c), grid.column_name(c).unwrap_or_default().to_string()))
        };
        // Filter by / Exclude the right-clicked value (a fetched cell only),
        // read before the selection moves (that clears the right-click),
        // and in edit mode Set to NULL.
        let (filter_column, filter_value, null_cell) = {
            let state = table.read(cx);
            let grid = state.delegate();
            match state.right_clicked_cell().and_then(|(row, col)| Some((row, col, grid.data_col(col)?))) {
                Some((row, col, c)) => (
                    grid.data_row(row).and_then(|_| grid.columns().get(c).cloned()),
                    grid.value(row, c).map(str::to_string),
                    grid.is_editing().then_some((row, col, grid.data_row(row).is_some() && grid.columns().get(c).is_some_and(|column| self.results_ui.read(cx).is_not_null(&column.name)))),
                ),
                None => (None, None, None),
            }
        };
        // The grid selects what was right-clicked, so the copy actions act on
        // it; a click inside the picked rows keeps them for "Copy N rows".
        if let Some((row, col)) = table.read(cx).right_clicked_cell() {
            table.update(cx, |t, cx| {
                if !t.delegate().is_picked(row) {
                    t.delegate_mut().clear_picked();
                }
                t.set_selected_cell(row, col, cx);
            });
        }
        let rows = selected_rows(table.read(cx), true).len().max(1);
        let rows_label = if rows == 1 { "row".to_string() } else { format!("{} rows", fmt::count(rows as u64)) };
        let remembered = self.copy_format;
        let this = cx.entity().downgrade();
        let controls = self.results_ui.downgrade();
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
            let copy_rows = this.clone();
            let mut menu = crate::table_query::ResultsControls::cell_menu(
                controls.clone(),
                menu.action_context(focus.clone()),
                filter_column.clone(),
                filter_value.clone(),
            );
            if let Some((row, col, not_null)) = null_cell {
                let controls = controls.clone();
                // A NOT NULL column of a fetched row: offered, but off (the
                // server would refuse it at Apply).
                menu = menu
                    .item(PopupMenuItem::new("Set to NULL").disabled(not_null).on_click(move |_, _, cx| {
                        _ = controls.update(cx, |c, cx| c.set_null(row, col, cx));
                    }))
                    .separator();
            }
            let mut menu = menu
                .menu("Copy value", Box::new(CopyCell))
                .item(
                    PopupMenuItem::new(format!("Copy {rows_label}")).action(Box::new(CopyResults)).on_click(move |_, window, cx| {
                        _ = copy_rows.update(cx, |this, cx| this.copy_results(None, CopyScope::Selected, window, cx));
                    }),
                );
            if let Some((c, _, name)) = &column {
                let this = this.clone();
                let c = *c;
                menu = menu.item(PopupMenuItem::new(format!("Copy column \u{201c}{name}\u{201d}")).on_click(move |_, _, cx| {
                    _ = this.update(cx, |this, cx| this.copy_column(c, cx));
                }));
            }
            let formats = this.clone();
            menu = menu.submenu(format!("Copy {rows_label} as"), window, cx, move |mut menu, _, _| {
                for format in TextFormat::COPY_ORDER {
                    let this = formats.clone();
                    let item = PopupMenuItem::new(format.label())
                        .when(format == remembered, |item| item.action(Box::new(CopyResults)))
                        .on_click(move |_, window, cx| {
                            _ = this.update(cx, |this, cx| this.copy_results(Some(format), CopyScope::Selected, window, cx));
                        });
                    menu = menu.item(item);
                }
                menu
            });
            menu = menu.separator();
            if let Some((_, pinned, _)) = &column {
                menu = menu.menu(crate::grid::pin_label(*pinned), Box::new(TogglePinColumn));
            }
            menu.menu("Show raw results", Box::new(ToggleRawResults))
        });
        menu.focus_handle(cx).focus(window, cx);
        let subscription = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, _, cx| {
            this.context_menu = None;
            cx.notify();
        });
        self.context_menu = Some(OpenMenu { menu, position: self.right_click_at.get(), _subscription: subscription });
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Copy and the Raw view
    // -----------------------------------------------------------------------

    fn copy_options(&self) -> FormatOptions {
        FormatOptions { header: self.copy_header, null_as_empty: self.copy_null_as_empty, ..FormatOptions::default() }
    }

    /// The shown result's rows (with its source table for INSERTs) and the
    /// selected view rows.
    fn shown_rows(&self, with_cell: bool, cx: &App) -> Option<(ResultRows, Vec<usize>)> {
        let table = self.selected_table()?;
        let output = self.outputs.get(self.selected_output)?;
        let state = table.read(cx);
        let rows = state.delegate().export_rows().with_source(export_table_name(&output.sql, output.engine), output.engine);
        Some((rows, selected_rows(state, with_cell)))
    }

    /// Copies the shown result as `format` (else the format last chosen,
    /// which `format` then becomes) and says so on the Copy button.
    fn copy_results(&mut self, format: Option<TextFormat>, scope: CopyScope, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        if let Some(format) = format {
            self.copy_format = format;
        }
        let format = self.copy_format;
        let Some((rows, selected)) = self.shown_rows(scope == CopyScope::Selected, cx) else { return };
        let use_selected = match scope {
            CopyScope::Selected => true,
            CopyScope::Remembered => self.copy_selected && !selected.is_empty(),
        };
        let rows = if use_selected {
            if selected.is_empty() {
                return;
            }
            rows.only(&selected)
        } else {
            rows
        };
        let text = rows.render(format, &self.copy_options());
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_copied(rows.len(), format, cx);
    }

    fn show_copied(&mut self, rows: usize, format: TextFormat, cx: &mut Context<Self>) {
        let label = format!(
            "Copied {} row{} as {}",
            fmt::count(rows as u64),
            if rows == 1 { "" } else { "s" },
            format.short_label()
        );
        let reset = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        });
        self.copied = Some((label.into(), reset));
        cx.notify();
    }

    /// One column's values in the order shown, one per line.
    fn copy_column(&mut self, c: usize, cx: &mut Context<Self>) {
        let Some(table) = self.selected_table() else { return };
        let text = table.read(cx).delegate().column_text(c);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn on_copy_results(&mut self, _: &CopyResults, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_table().is_none() {
            cx.propagate();
            return;
        }
        self.copy_results(None, CopyScope::Remembered, window, cx);
    }

    pub fn is_raw(&self) -> bool {
        self.raw
    }

    /// Shows the selected result as text (in the format last chosen for this
    /// tab), or the grid again.
    pub fn toggle_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.raw = !self.raw;
        if self.raw {
            self.output_kind = OutputKind::Results;
            if self.panel == PanelSize::Collapsed {
                self.panel = PanelSize::Normal;
            }
            if self.raw_editor.is_none() {
                let wrap = self.raw_wrap;
                self.raw_editor = Some(cx.new(|cx| {
                    let mut editor = EditorState::new(window, cx).line_number(false).soft_wrap(wrap).folding(false);
                    editor.set_scroll_beyond_last_line(None, window, cx);
                    editor
                }));
            }
        }
        self.context_menu = None;
        cx.notify();
    }

    fn set_raw_format(&mut self, format: TextFormat, cx: &mut Context<Self>) {
        self.raw_format = format;
        cx.notify();
    }

    fn toggle_raw_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.raw_wrap = !self.raw_wrap;
        let wrap = self.raw_wrap;
        if let Some(editor) = &self.raw_editor {
            editor.update(cx, |editor, cx| editor.set_soft_wrap(wrap, window, cx));
        }
        cx.notify();
    }

    /// Makes the Raw view's text again when the result, its order, the format
    /// or the copy options changed since it was last made.
    fn sync_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(editor), Some(table)) = (self.raw_editor.clone(), self.selected_table()) else { return };
        let grid = table.read(cx).delegate();
        let key = RawKey {
            table: table.entity_id(),
            revision: grid.revision(),
            rows: grid.row_count(),
            format: self.raw_format,
            options: self.copy_options(),
        };
        if self.raw_key.as_ref() == Some(&key) {
            return;
        }
        let Some((rows, _)) = self.shown_rows(false, cx) else { return };
        let text = rows.render(self.raw_format, &key.options);
        self.raw_bytes = text.len();
        editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
        self.raw_key = Some(key);
    }

    /// Copy all in the Raw view: the text shown.
    fn copy_raw(&mut self, cx: &mut Context<Self>) {
        let Some((rows, _)) = self.shown_rows(false, cx) else { return };
        let format = self.raw_format;
        cx.write_to_clipboard(ClipboardItem::new_string(rows.render(format, &self.copy_options())));
        self.show_copied(rows.len(), format, cx);
    }

    /// Asks where to save, then formats and writes the shown result off the
    /// UI thread. The rows are shared with the grid, not copied.
    pub fn export(&mut self, format: ExportFormat, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.selected_table() else { return };
        if self.exporting {
            return;
        }
        let Some(output) = self.outputs.get(self.selected_output) else { return };
        let rows = table.read(cx).delegate().export_rows().with_source(export_table_name(&output.sql, output.engine), output.engine);
        let directory = std::env::var_os("HOME").map(PathBuf::from).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
        let name = format!("{}.{}", file_stem(&self.title), format.extension());
        let path = cx.prompt_for_new_path(&directory, Some(&name));
        self.exporting = true;
        cx.spawn_in(window, async move |this, cx| {
            let outcome = match path.await {
                Ok(Ok(Some(path))) => {
                    let count = rows.len();
                    let written = cx
                        .background_spawn(async move {
                            std::fs::write(&path, format.render(&rows)).map(|()| path)
                        })
                        .await;
                    let rows = count;
                    Some(match written {
                        Ok(path) => Notification::success(format!(
                            "Exported {} row{} to {}",
                            fmt::count(rows as u64),
                            if rows == 1 { "" } else { "s" },
                            path.display()
                        )),
                        Err(e) => Notification::error(format!("Couldn’t export: {e}")),
                    })
                }
                // No save dialog on this system (e.g. Linux without a desktop
                // portal): save next to the user's other downloads instead.
                Ok(Err(_)) => {
                    let count = rows.len();
                    let written = cx
                        .background_spawn(async move {
                            let path = fallback_export_path(&directory, &name);
                            std::fs::write(&path, format.render(&rows)).map(|()| path)
                        })
                        .await;
                    Some(match written {
                        Ok(path) => Notification::success(format!(
                            "Exported {} row{} to {}",
                            fmt::count(count as u64),
                            if count == 1 { "" } else { "s" },
                            path.display()
                        )),
                        Err(e) => Notification::error(format!("Couldn’t export: {e}")),
                    })
                }
                _ => None, // cancelled
            };
            _ = this.update_in(cx, |this, window, cx| {
                this.exporting = false;
                if let Some(note) = outcome {
                    window.push_notification(note, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn copy_cell(&mut self, _: &CopyCell, _: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.selected_table() else { return };
        let state = table.read(cx);
        let grid = state.delegate();
        let text = match state.selected_cell() {
            Some((row, col)) => match grid.data_col(col) {
                Some(c) => grid.value(row, c).unwrap_or_default().to_string(),
                None => grid.row_tsv(row),
            },
            None => match state.selected_row() {
                Some(row) => grid.row_tsv(row),
                None => return,
            },
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// ⇧⌘C in the grid (bound to Copy row there, as in Activity): copies like
    /// Copy results.
    fn copy_row(&mut self, _: &CopyRow, window: &mut Window, cx: &mut Context<Self>) {
        self.copy_results(None, CopyScope::Remembered, window, cx);
    }

    /// Pins the selected cell's column, or unpins it.
    fn toggle_pin_column(&mut self, _: &TogglePinColumn, _: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.selected_table() else { return };
        table.update(cx, |state, cx| {
            let Some(c) = state.selected_cell().and_then(|(_, col)| state.delegate().data_col(col)) else { return };
            ResultsGrid::change_pins(state, cx, |grid| grid.toggle_pin(c));
        });
    }

    fn on_run_statement(&mut self, _: &RunStatement, window: &mut Window, cx: &mut Context<Self>) {
        // A run closes the suggestions: the list must not sit over results.
        self.clear_suggestions(cx);
        self.run_statement(window, cx);
    }

    fn on_run_script(&mut self, _: &RunScript, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_suggestions(cx);
        self.run_script(window, cx);
    }

    fn on_cancel(&mut self, _: &CancelRun, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_completions(cx);
        // Esc on an agent's delete card is Don't delete, but only when the
        // keyboard is on the card or in the tab's editor: an Esc that
        // closes a popover or another overlay (AgentDetails) never answers
        // the user's question for them.
        if self.delete_ask.is_some() {
            if self.delete_esc_answers(window, cx) {
                self.answer_delete(false, cx);
            } else {
                cx.propagate();
            }
        } else if self.docked_open {
            // The panel's header promises "Esc closes", and until phase 23's
            // QA that was true only with the keyboard inside it — which it
            // usually is not, since every row the tab writes opens the panel
            // without taking focus. So a user following the hint cancelled
            // their run instead. Now the first Esc closes the panel from
            // anywhere in the tab and starts no cancel; the second, with the
            // panel closed, cancels as it always did (the user's decision).
            self.toggle_docked(window, cx);
        } else if self.waiting.is_some() {
            self.end_wait(cx);
        } else if self.running.is_some() || self.pending.is_some() {
            self.cancel(cx);
        } else {
            cx.propagate();
        }
    }

    // -----------------------------------------------------------------------
    // Rendering
    // -----------------------------------------------------------------------

    fn render_output_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        // The Messages and Activity badge counts are gone with their tabs
        // (phase 23); the Activity count now rides on the bottom line's
        // toggle, where the panel it counts actually is.
        let selected = match self.output_kind {
            OutputKind::Results => 0,
            OutputKind::Plan => 1,
        };
        let entity = cx.entity().downgrade();
        let waiting = self.render_waiting_status(cx);
        let status = match &self.running {
            _ if waiting.is_some() => waiting,
            Some(running) => Some(self.render_running(running, window, cx).into_any_element()),
            None if self.explaining.is_some() => Some(
                div().text_xs().text_color(theme.muted_foreground).child("Explaining…").into_any_element(),
            ),
            None if self.output_kind == OutputKind::Results => self.render_receipt(cx).map(|r| r.into_any_element()),
            None if self.output_kind == OutputKind::Plan => self.render_plan_receipt(cx).map(|r| r.into_any_element()),
            None => None,
        };
        // The same tab bar as the query tabs above: full width, one hairline.
        TabBar::new("output-kind")
            .w_full()
            .selected_index(selected)
            .child(Tab::new().label("Results"))
            // Messages and Activity are gone (phase 23): what the server
            // said sits under its own run in the docked panel, and that
            // panel is this tab's Activity. Plan still needs a tab of its
            // own, so Results keeps one as the way back to it.
            .when(self.plan.is_some(), |bar| bar.child(Tab::new().label("Plan")))
            .on_click(move |ix, _, cx| {
                let kind = match ix {
                    0 => OutputKind::Results,
                    _ => OutputKind::Plan,
                };
                _ = entity.update(cx, |this, cx| this.set_output_kind(kind, cx));
            })
            .suffix(
                h_flex()
                    .gap_1()
                    .px_1p5()
                    .items_center()
                    // Docked beside the editor the row is narrow: the status row
                    // lists the statements instead.
                    .when(self.shows_output_picker() && !self.is_narrow(cx), |this| this.child(self.render_output_picker(cx)))
                    .when(self.output_kind == OutputKind::Results, |this| this.child(self.results_ui.read(cx).find_bar().clone()))
                    .children(status)
                    .child(self.render_panel_controls(cx)),
            )
    }

    /// The panel's options ("⋯": where it docks), then maximize (or restore)
    /// and hide (or show), at the end of its tab row as on the Claude desktop
    /// app's panes.
    fn render_panel_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = self.panel;
        let (size_icon, size_label) = match panel {
            PanelSize::Maximized => (AppIcon::Restore, "Restore panel"),
            _ => (AppIcon::Maximize, "Maximize panel"),
        };
        let (fold_icon, fold_label) = match panel {
            PanelSize::Collapsed => (IconName::ChevronUp, "Show panel"),
            _ => (IconName::ChevronDown, "Hide panel"),
        };
        let dock = PaneLayout::global(cx).output_dock();
        let entity = cx.entity().downgrade();
        h_flex()
            .gap_0p5()
            .child(
                Button::new("panel-options")
                    .ghost()
                    .xsmall()
                    .icon(AppIcon::More)
                    .accessibility_label("Panel options")
                    .tooltip("Panel options")
                    .dropdown_menu(move |menu, _, _| {
                        let maximized = panel == PanelSize::Maximized;
                        let (bottom, right, fill) = (entity.clone(), entity.clone(), entity.clone());
                        menu.label("Dock panel")
                            .item(PopupMenuItem::new("Bottom").checked(!maximized && dock == OutputDock::Bottom).on_click(
                                move |_, window, cx| {
                                    _ = bottom.update(cx, |this, cx| this.dock_output(OutputDock::Bottom, window, cx));
                                },
                            ))
                            .item(
                                PopupMenuItem::new("Right")
                                    .checked(!maximized && dock == OutputDock::Right)
                                    .action(Box::new(DockOutput))
                                    .on_click(move |_, window, cx| {
                                        _ = right.update(cx, |this, cx| this.dock_output(OutputDock::Right, window, cx));
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("Fill (maximize)")
                                    .checked(maximized)
                                    .action(Box::new(MaximizeOutput))
                                    .on_click(move |_, _, cx| {
                                        _ = fill.update(cx, |this, cx| this.toggle_maximize_output(cx));
                                    }),
                            )
                    }),
            )
            .child(
                Button::new("panel-size")
                    .ghost()
                    .xsmall()
                    .icon(size_icon)
                    .accessibility_label(size_label)
                    .tooltip_with_action(size_label, &MaximizeOutput, None)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_maximize_output(cx))),
            )
            .child(
                Button::new("panel-fold")
                    .ghost()
                    .xsmall()
                    .icon(fold_icon)
                    .accessibility_label(fold_label)
                    .tooltip_with_action(fold_label, &ToggleOutput, None)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_output(cx))),
            )
    }

    /// The output panel sits beside the editor, at its normal width.
    fn is_narrow(&self, cx: &App) -> bool {
        self.panel == PanelSize::Normal && PaneLayout::global(cx).output_dock() == OutputDock::Right
    }

    fn set_panel(&mut self, panel: PanelSize, cx: &mut Context<Self>) {
        self.panel = panel;
        cx.notify();
    }

    /// "Statement 3 of 5": the shown result's statement, numbered as in the
    /// file when it is one of the file's statements, else within the run.
    fn output_label(&self, ix: usize) -> (usize, usize) {
        match self.outputs.get(ix).and_then(|o| o.statement) {
            Some(statement) if self.statements.len() > statement => (statement + 1, self.statements.len()),
            _ => (ix + 1, self.outputs.len()),
        }
    }

    /// Whether the output row lists the run's results: a run of several, or
    /// one statement of a file that has several.
    fn shows_output_picker(&self) -> bool {
        self.outputs.len() > 1
            || (self.statements.len() > 1 && self.outputs.get(self.selected_output).is_some_and(|o| o.statement.is_some()))
    }

    fn render_output_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = &self.outputs[self.selected_output];
        let (number, total) = self.output_label(self.selected_output);
        let label = format!("Statement {number} of {total}");
        let items: Vec<(usize, String)> = self
            .outputs
            .iter()
            .enumerate()
            .map(|(i, o)| {
                // A named statement reads by its name (phase 12, board FileScript).
                let name = o.statement.and_then(|ix| self.statements.get(ix)).and_then(|s| s.name());
                let summary = output_summary(o, cx);
                let text = match name {
                    Some(name) => format!("{}  {name} · {summary}", self.output_label(i).0),
                    None => format!("{}  {summary}", self.output_label(i).0),
                };
                (i, text)
            })
            .collect();
        let entity = cx.entity().downgrade();
        Button::new("output-picker")
            .small()
            .ghost()
            .label(label)
            .dropdown_caret(true)
            .tooltip(SharedString::from(single_line(&current.sql, 120)))
            .dropdown_menu(move |mut menu, _, _| {
                for (i, text) in &items {
                    let i = *i;
                    let entity = entity.clone();
                    menu = menu.item(PopupMenuItem::new(text.clone()).on_click(move |_, window, cx| {
                        _ = entity.update(cx, |this, cx| this.select_output(i, window, cx));
                    }));
                }
                menu
            })
    }

    /// "Running statement 3…" while a statement of the file runs (else
    /// "Running…"), "Cancelling…" once cancel was asked. No row count or
    /// clock: the rows shown may be an earlier statement's, and the gutter's
    /// ring already says it is alive.
    fn render_running(&self, running: &Running, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = running_label(running.cancelling, self.running_statement().map(|ix| ix + 1));
        div().px_1().text_size(rems(0.8)).text_color(cx.theme().muted_foreground).child(label)
    }

    /// "12 rows  1.90 ms", then for rows the Raw toggle, Copy and Export.
    fn render_receipt(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let theme = cx.theme().clone();
        let output = self.outputs.get(self.selected_output)?;
        // 12 px on the 15 px base, as the mockup's receipt.
        let small = rems(0.8);
        let text = |value: String| div().px_1().child(value);
        let duration = div().px_1().font_family(theme.mono_font_family.clone()).child(SharedString::from(fmt::duration(output.elapsed)));
        let mut row = h_flex().gap_1().items_center().text_size(small).text_color(theme.muted_foreground);
        match &output.body {
            OutputBody::Rows(table) => {
                let grid = table.read(cx).delegate();
                let n = grid.row_count();
                // The paging line under the grid counts the rows when it shows.
                if !self.results_ui.read(cx).shows_paging() {
                    row = row.child(text(format!("{} {}", fmt::count(n as u64), if n == 1 { "row" } else { "rows" })));
                }
                row = row.child(duration);
                // The fetch stopped at the row limit: the fetched rows, not the
                // ones a local filter shows. The paging line says it instead
                // when it offers more.
                if let Some(note) = crate::table_query::limit_note(grid, self.results_ui.read(cx).shows_paging()) {
                    row = row.child(
                        h_flex()
                            .px_1()
                            .gap_1()
                            .text_color(theme.warning)
                            .child(Icon::new(AppIcon::Stop).xsmall())
                            .child(SharedString::from(note)),
                    );
                }
                let selected = selected_rows(table.read(cx), false).len();
                row = row
                    // A hairline between the receipt and the commands (1 px by design).
                    .child(div().mx_1().w(px(1.)).h(rems(1.0667)).bg(theme.border))
                    .children(self.results_ui.update(cx, |c, cx| c.render_edit_toggle(true, cx)))
                    .child(
                        Button::new("raw-results")
                            .ghost()
                            .small()
                            .icon(AppIcon::RawText)
                            .label("Raw")
                            .selected(self.raw)
                            .toggled(self.raw)
                            .tooltip_with_action("Show raw results", &ToggleRawResults, Some(QUERY_CONTEXT))
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_raw(window, cx))),
                    )
                    .child(self.render_copy_button(n, selected, cx))
                    .children(self.render_history_button(cx));
                row = row.when(!self.is_narrow(cx), |row| row.child(self.render_export_button(cx)));
            }
            OutputBody::Affected(n) => {
                row = row.child(text(format!("{} {}", fmt::count(*n), if *n == 1 { "row affected" } else { "rows affected" }))).child(duration);
                row = row.children(self.render_history_button(cx));
            }
            OutputBody::Error => {
                row = row
                    .child(h_flex().px_1().gap_1().text_color(theme.danger).child(Icon::new(AppIcon::Error).xsmall()).child("Failed"))
                    .child(duration);
                row = row.children(self.render_history_button(cx));
            }
            OutputBody::Pending => return None,
        }
        Some(row)
    }

    /// "Export…" and its formats.
    fn render_export_button(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let entity = cx.entity().downgrade();
        Button::new("export")
            .small()
            .ghost()
            .icon(AppIcon::Export)
            .label("Export…")
            .disabled(self.exporting)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                for format in ExportFormat::ALL {
                    let entity = entity.clone();
                    menu = menu.item(PopupMenuItem::new(format.menu_label()).on_click(move |_, window, cx| {
                        _ = entity.update(cx, |this, cx| this.export(format, window, cx));
                    }));
                }
                menu
            })
            .into_any_element()
    }

    /// "History 48" on the receipt: the run history of the shown result's
    /// statement. Shown once History has counted at least one run.
    fn render_history_button(&self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let count = self.shown_history_count(cx).filter(|n| *n > 0)?;
        let muted = cx.theme().muted_foreground;
        Some(
            Button::new("receipt-history")
                .ghost()
                .small()
                .icon(AppIcon::ResultHistory)
                .label("Result history")
                .child(div().text_color(muted).child(SharedString::from(fmt::count(count))))
                .tooltip("Show result history")
                .on_click(cx.listener(|this, _, _, cx| this.show_output_history(cx)))
                .into_any_element(),
        )
    }

    /// "Copy ⌄" and its menu: which rows, the format (choosing one copies),
    /// column names and NULLs. After a copy it says what it copied.
    fn render_copy_button(&self, total: usize, selected: usize, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        if let Some((label, _)) = &self.copied {
            return Button::new("copy-results")
                .ghost()
                .small()
                .icon(IconName::Check)
                .label(label.clone())
                .text_color(theme.success)
                .font_weight(FontWeight::MEDIUM)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.copied = None;
                    cx.notify();
                }))
                .into_any_element();
        }
        Button::new("copy-results")
            .ghost()
            .small()
            .icon(AppIcon::Copy)
            .label("Copy")
            .dropdown_caret(true)
            .tooltip_with_action("Copy results", &CopyResults, Some(QUERY_CONTEXT))
            .dropdown_menu_with_anchor(Anchor::TopRight, self.copy_menu(total, selected, cx))
            .into_any_element()
    }

    /// Copy in a table tab's path row (DS22 part 1): the bar button copies
    /// as last chosen; its ▾ ("Copy as…") holds the menu. After a copy it
    /// says what it copied, as in a query tab.
    pub(crate) fn render_bar_copy(&self, total: usize, selected: usize, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        if self.copied.is_some() {
            return vec![self.render_copy_button(total, selected, cx)];
        }
        vec![
            jnana_ui::system::IconButton::in_bar("copy-results", AppIcon::Copy, "Copy")
                .shortcut(Box::new(CopyResults), Some(QUERY_CONTEXT))
                .on_click(cx.listener(|this, _, window, cx| this.copy_results(None, CopyScope::Remembered, window, cx)))
                .into_any_element(),
            jnana_ui::system::IconButton::menu_part("copy-as", "Copy as…", self.copy_menu(total, selected, cx)).into_any_element(),
        ]
    }

    /// Export… in a table tab's path row: a bar button opening the formats.
    pub(crate) fn render_bar_export(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let entity = cx.entity().downgrade();
        let button = jnana_ui::system::IconButton::in_bar("export", AppIcon::Export, "Export…");
        let button = if self.exporting { button.disabled_because("exporting") } else { button };
        button
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                for format in ExportFormat::ALL {
                    let entity = entity.clone();
                    menu = menu.item(PopupMenuItem::new(format.menu_label()).on_click(move |_, window, cx| {
                        _ = entity.update(cx, |this, cx| this.export(format, window, cx));
                    }));
                }
                menu
            })
            .into_any_element()
    }

    /// The Copy menu: which rows, the format (choosing one copies), column
    /// names and NULLs.
    fn copy_menu(
        &self,
        total: usize,
        selected: usize,
        cx: &mut Context<Self>,
    ) -> impl Fn(gpui_kit::component::menu::PopupMenu, &mut Window, &mut Context<gpui_kit::component::menu::PopupMenu>) -> gpui_kit::component::menu::PopupMenu
    + 'static {
        let entity = cx.entity().downgrade();
        let current = self.copy_format;
        let use_selected = self.copy_selected && selected > 0;
        let (header, null_empty) = (self.copy_header, self.copy_null_as_empty);
        let muted = cx.theme().muted_foreground;
        let hinted = move |label: SharedString, hint: Option<SharedString>| {
            PopupMenuItem::element(move |_, _| {
                h_flex()
                    .w_full()
                    .gap_2()
                    .child(div().flex_1().child(label.clone()))
                    .children(hint.clone().map(|hint| div().text_xs().text_color(muted).child(hint)))
            })
        };
        move |menu, window, _| {
                let on = |f: fn(&mut QueryTab, &mut Window, &mut Context<QueryTab>)| {
                    let entity = entity.clone();
                    move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                        _ = entity.update(cx, |this, cx| f(this, window, cx));
                    }
                };
                let rows_hint = (selected > 0).then(|| {
                    SharedString::from(if selected == 1 { "1 row".to_string() } else { format!("{} rows", fmt::count(selected as u64)) })
                });
                let all_label =
                    SharedString::from(format!("All {} fetched row{}", fmt::count(total as u64), if total == 1 { "" } else { "s" }));
                let mut menu = menu
                    .min_w(rems(18.75).to_pixels(window.rem_size()))
                    .label("Rows")
                    .item(hinted(all_label, None).checked(!use_selected).on_click(on(|this, _, cx| {
                        this.copy_selected = false;
                        cx.notify();
                    })))
                    .item(
                        hinted("Selected rows".into(), Some(rows_hint.unwrap_or_else(|| "select rows first".into())))
                            .checked(use_selected)
                            .disabled(selected == 0)
                            .on_click(on(|this, _, cx| {
                                this.copy_selected = true;
                                cx.notify();
                            })),
                    )
                    .separator()
                    .label("Copy as");
                for format in TextFormat::COPY_ORDER {
                    let entity = entity.clone();
                    menu = menu.item(
                        hinted(format.label().into(), format.copy_hint().map(SharedString::from))
                            .checked(format == current)
                            .on_click(move |_, window, cx| {
                                _ = entity.update(cx, |this, cx| this.copy_results(Some(format), CopyScope::Remembered, window, cx));
                            }),
                    );
                }
                menu.separator()
                    .item(PopupMenuItem::new("Include column names").checked(header).on_click(on(|this, _, cx| {
                        this.copy_header = !this.copy_header;
                        cx.notify();
                    })))
                    .item(PopupMenuItem::new("Write NULL as empty").checked(null_empty).on_click(on(|this, _, cx| {
                        this.copy_null_as_empty = !this.copy_null_as_empty;
                        cx.notify();
                    })))
        }
    }

    /// The Raw view: the Format menu, the size, Wrap lines and Copy all over
    /// the text in a read-only editor (selectable, ⌘A/⌘C, find).
    fn render_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        self.sync_raw(window, cx);
        let editor = self.raw_editor.clone()?;
        let rows = self.selected_table()?.read(cx).delegate().row_count();
        let theme = cx.theme().clone();
        let format = self.raw_format;
        let entity = cx.entity().downgrade();
        let format_button = Button::new("raw-format")
            .ghost()
            .small()
            .child(div().text_color(theme.muted_foreground).child("Format"))
            .child(format.label())
            .dropdown_caret(true)
            .dropdown_menu(move |mut menu, window, _| {
                menu = menu.min_w(rems(17.25).to_pixels(window.rem_size()));
                let note = PopupMenuItem::element(move |_, cx| {
                    div().text_xs().text_color(cx.theme().muted_foreground).child("The same text Copy puts on the clipboard.")
                })
                .disabled(true);
                for f in TextFormat::RAW_ORDER {
                    let entity = entity.clone();
                    menu = menu.item(PopupMenuItem::new(f.label()).checked(f == format).on_click(move |_, _, cx| {
                        _ = entity.update(cx, |this, cx| this.set_raw_format(f, cx));
                    }));
                }
                menu.separator().item(note)
            });
        let bar = h_flex()
            .flex_none()
            .h(rems(2.25))
            .pl_2p5()
            .pr_2()
            .justify_between()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(format_button)
            .child(
                h_flex()
                    .gap_2p5()
                    .items_center()
                    .child(
                        div()
                            .px_1()
                            .text_size(rems(0.8))
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(format!(
                                "{} {} · {}",
                                fmt::count(rows as u64),
                                if rows == 1 { "row" } else { "rows" },
                                text_size(self.raw_bytes)
                            ))),
                    )
                    .child(
                        Button::new("raw-wrap")
                            .ghost()
                            .xsmall()
                            .label("Wrap lines")
                            .selected(self.raw_wrap)
                            .toggled(self.raw_wrap)
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_raw_wrap(window, cx))),
                    )
                    .child(
                        Button::new("raw-copy-all")
                            .ghost()
                            .xsmall()
                            .icon(AppIcon::Copy)
                            .label("Copy all")
                            .on_click(cx.listener(|this, _, _, cx| this.copy_raw(cx))),
                    ),
            );
        Some(
            v_flex()
                .size_full()
                .child(bar)
                .child(
                    div().flex_1().min_h_0().child(
                        Editor::new(&editor)
                            .bordered(false)
                            .readonly(true)
                            .h(relative(1.))
                            .text_size(rems(0.8))
                            .aria_label("Raw results"),
                    ),
                )
                .into_any_element(),
        )
    }

    fn render_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(output) = self.shown_output() else {
            if self.running.is_some() {
                return empty_state("Waiting for the server…", cx).into_any_element();
            }
            return self.render_start_commands(cx).into_any_element();
        };
        match &output.body {
            OutputBody::Rows(table) => {
                let at = self.right_click_at.clone();
                let has_pins = table.read(cx).delegate().has_pins();
                // 30 px, one line of names; two lines when types show under them.
                // A table tab's headers: the marks' two lines, types always (DS22).
                let header = if table.read(cx).delegate().header_marks().is_some() {
                    rems(3.25)
                } else if AppPrefs::global(cx).is_show_column_types() {
                    rems(2.5)
                } else {
                    rems(2.)
                };
                div()
                    .id("results-grid")
                    .test_support()
                    .key_context(RESULTS_CONTEXT)
                    .on_action(cx.listener(Self::copy_cell))
                    .on_action(cx.listener(Self::copy_row))
                    .on_action(cx.listener(Self::toggle_pin_column))
                    .on_action(cx.listener(|this, _: &jnana_ui::actions::FindInResults, window, cx| {
                        this.results_ui.update(cx, |c, cx| c.open_find(window, cx));
                    }))
                    .size_full()
                    .capture_any_mouse_down(move |e, _, _| at.set(e.position))
                    .child(
                        DataTable::new(table)
                            .small()
                            // The grid stripes its own rows (`render_tr`), so the
                            // space under the last row stays plain.
                            .stripe(false)
                            .bordered(false)
                            .header_row_height(header.to_pixels(theme.font_size))
                            // The row numbers need no edge; pinned columns do.
                            .fixed_cols_border(has_pins)
                            .accessibility_label("Query results"),
                    )
                    .into_any_element()
            }
            OutputBody::Affected(n) => outcome_state(
                AppIcon::Success,
                theme.success,
                SharedString::from(format!(
                    "{} {}. It returned no rows.",
                    messages::verb(&output.sql),
                    if *n == 0 { "completed".to_string() } else { format!("affected {} row{}", fmt::count(*n), if *n == 1 { "" } else { "s" }) },
                )),
                cx,
            )
            .into_any_element(),
            OutputBody::Error => {
                outcome_state(AppIcon::Error, theme.danger, "The statement failed. The server’s words are on its row in Activity, below.", cx)
                    .into_any_element()
            }
            OutputBody::Pending => empty_state("Waiting for the server…", cx).into_any_element(),
        }
    }

    /// A fresh tab's output: what to do next, each with its shortcut, as the
    /// Claude desktop app lists its panes.
    fn render_start_commands(&self, cx: &mut Context<Self>) -> impl IntoElement {
        struct Entry {
            id: &'static str,
            icon: AppIcon,
            label: &'static str,
            action: Box<dyn gpui_kit::Action>,
            context: Option<&'static str>,
        }
        let entries = [
            Entry { id: "start-run", icon: AppIcon::Run, label: "Run a statement", action: Box::new(RunStatement), context: Some(QUERY_CONTEXT) },
            Entry { id: "start-palette", icon: AppIcon::Search, label: "Open a table or command", action: Box::new(OpenPalette), context: None },
            Entry { id: "start-history", icon: AppIcon::History, label: "Queries", action: Box::new(ShowHistory), context: None },
            Entry { id: "start-explain", icon: AppIcon::Explain, label: "Explain a statement", action: Box::new(ExplainStatement), context: Some(QUERY_CONTEXT) },
            Entry { id: "start-connection", icon: AppIcon::Add, label: "New connection", action: Box::new(NewConnection), context: None },
        ];
        let focus = self.editor.focus_handle(cx);
        let muted = cx.theme().muted_foreground;
        div().id("start-commands").test_support().size_full().overflow_y_scroll().child(
            v_flex().min_h_full().items_center().justify_center().py_4().child(
                v_flex().w(rems(25.)).gap_0p5().children(entries.into_iter().map(|entry| {
                    let action = entry.action.boxed_clone();
                    let focus = focus.clone();
                    Button::new(entry.id)
                        .ghost()
                        .w_full()
                        .h(rems(2.125))
                        .justify_start()
                        .icon(Icon::new(entry.icon).text_color(muted))
                        .label(entry.label)
                        .child(div().flex_1())
                        .child(div().text_xs().text_color(muted).child(Shortcut::new(entry.action, entry.context).plain()))
                        // From the editor, so query commands reach this tab and
                        // the rest bubble up to the window.
                        .on_click(move |_, window, cx| {
                            focus.focus(window, cx);
                            focus.dispatch_action(action.as_ref(), window, cx);
                        })
                })),
            ),
        )
    }

    /// How each statement of the last run came out.
    fn step_marks(&self, cx: &App) -> Vec<StepMark> {
        self.outputs.iter().map(|o| step_mark(o, cx)).collect()
    }

    /// "✓ Ran 3 statements · 1 warning ›" between the output's tab row and the
    /// grid, after a run of several statements or one that warned. It opens to
    /// one line per statement; picking one shows its result.
    fn render_status_row(&self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        if self.running.is_some() || self.output_kind != OutputKind::Results {
            return None;
        }
        let marks = self.step_marks(cx);
        let tally = RunTally::new(&marks, self.run_total);
        if !tally.is_worth_showing() {
            return None;
        }
        let theme = cx.theme().clone();
        let open = self.steps_open;
        let (icon, color) = if tally.failed() > 0 { (AppIcon::Error, theme.danger) } else { (AppIcon::Success, theme.success) };
        let separator = || div().text_color(theme.muted_foreground).child("·");
        let row = h_flex()
            .id("run-status")
            .test_support()
            .aria_expanded(open)
            .flex_none()
            .w_full()
            .h(rems(1.75))
            .px_3()
            .gap_1p5()
            .items_center()
            .text_xs()
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(if open { theme.transparent } else { theme.border })
            .when(open, |row| row.bg(theme.title_bar))
            .hover(|style| style.bg(theme.accent))
            .active(|style| style.bg(theme.secondary_active))
            .cursor_default()
            .child(Icon::new(icon).xsmall().text_color(color))
            .child(tally.headline())
            .when_some(tally.failed_label(), |row, text| row.child(separator()).child(div().text_color(theme.danger).child(text)))
            .when_some(tally.warnings_label(), |row, text| row.child(separator()).child(div().text_color(theme.warning).child(text)))
            .child(Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).xsmall())
            .on_click(cx.listener(|this, _, _, cx| {
                this.steps_open = !this.steps_open;
                cx.notify();
            }));
        let steps = open.then(|| {
            // At most RUN_STEPS_VISIBLE rows, the rest scroll: a long script
            // otherwise pushed the grid out of the output area.
            let list = v_flex()
                .id("run-steps")
                .flex_none()
                .max_h(rems(RUN_STEP_HEIGHT * RUN_STEPS_VISIBLE))
                .overflow_y_scroll()
                .children(self.outputs.iter().zip(marks.iter()).enumerate().map(|(ix, (output, mark))| {
                    let (icon, color) = match mark {
                        StepMark::Ok => (AppIcon::Success, theme.success),
                        StepMark::Warning => (AppIcon::Warning, theme.warning),
                        StepMark::Failed => (AppIcon::Error, theme.danger),
                        StepMark::Pending => (AppIcon::Info, theme.muted_foreground),
                    };
                    let selected = ix == self.selected_output;
                    h_flex()
                        .id(("run-step", ix))
                        .test_support()
                        .flex_none()
                        .h(rems(RUN_STEP_HEIGHT))
                        .pl(rems(0.875))
                        .pr_3()
                        .gap_2p5()
                        .items_center()
                        .text_xs()
                        .when(selected, |row| row.bg(theme.muted))
                        .hover(|style| style.bg(theme.accent))
                        .cursor_default()
                        .child(Icon::new(icon).xsmall().flex_none().text_color(color))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(theme.mono_font_family.clone())
                                .child(SharedString::from(single_line(&output.sql, 200))),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(if *mark == StepMark::Ok { theme.muted_foreground } else { color })
                                .child(SharedString::from(step_result(output, cx))),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(rems(4.))
                                .text_right()
                                .text_color(theme.muted_foreground)
                                .child(SharedString::from(fmt::duration(output.elapsed))),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| this.select_output(ix, window, cx)))
                }));
            v_flex()
                .flex_none()
                .pt_1()
                .pb_1p5()
                .bg(theme.title_bar)
                .border_b_1()
                .border_color(theme.border)
                .child(list)
                .child(
                    div()
                        .pt_1()
                        .pl(rems(2.375))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(SharedString::from(format!(
                            "{} and what the server said about them are in Activity, below.",
                            if self.outputs.len() == 1 { "The statement".to_string() } else { format!("All {} statements", self.outputs.len()) }
                        ))),
                )
        });
        Some(v_flex().flex_none().child(row).children(steps).into_any_element())
    }

}

/// The banner of a tab that a merge made read only (phase 15c), in the
/// terminal's words ("Now on {kept}: the two saved copies were merged.").
fn merge_read_only_text(kept: &str) -> String {
    format!("Now on {kept}, which is read only: the two saved copies were merged.")
}

/// The title of a merged-away connection's scratch tab (phase 15c/15g).
fn merged_scratch_title(dropped_name: &str) -> String {
    format!("Scratch (from {dropped_name})")
}

/// The output row's words while a run is on.
fn running_label(cancelling: bool, statement: Option<usize>) -> String {
    match (cancelling, statement) {
        (true, _) => "Cancelling…".into(),
        (false, Some(n)) => format!("Running statement {n}…"),
        (false, None) => "Running…".into(),
    }
}

/// The selected view rows, in the order shown: the rows picked with Shift or
/// Ctrl/⌘ clicks, else the table's selected row. A single selected cell is
/// not a row selection unless `with_cell` (the cell menu's "Copy row").
fn selected_rows(state: &TableState<ResultsGrid>, with_cell: bool) -> Vec<usize> {
    let picked = state.delegate().picked_rows();
    if !picked.is_empty() {
        return picked;
    }
    let cell_row = with_cell.then(|| state.selected_cell().map(|(row, _)| row)).flatten();
    state.selected_row().or(cell_row).into_iter().collect()
}

/// "12.3 KB", "1.2 MB": the size of the Raw view's text.
fn text_size(bytes: usize) -> String {
    let kb = bytes as f64 / 1024.0;
    if kb >= 1024.0 { format!("{:.1} MB", kb / 1024.0) } else { format!("{kb:.1} KB") }
}

/// Where an export goes when no save dialog can be shown: `Downloads` in the
/// home folder when it exists, else the home folder, never over a file.
fn fallback_export_path(home: &std::path::Path, name: &str) -> PathBuf {
    let downloads = home.join("Downloads");
    let dir = if downloads.is_dir() { downloads } else { home.to_path_buf() };
    let path = dir.join(name);
    if !path.exists() {
        return path;
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    (2..)
        .map(|n| dir.join(if ext.is_empty() { format!("{stem} ({n})") } else { format!("{stem} ({n}).{ext}") }))
        .find(|p| !p.exists())
        .unwrap_or(path)
}

/// A file name from a tab title: characters file systems reject become "-".
fn file_stem(title: &str) -> String {
    let stem: String = title
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '-' } else { c })
        .collect();
    let stem = stem.trim().trim_matches('.').to_string();
    if stem.is_empty() { "results".into() } else { stem }
}

/// "12.4 ms" → ("12.4", "ms").
fn split_duration(s: &str) -> (String, &'static str) {
    for unit in ["ms", "min", "s", "h"] {
        if let Some(v) = s.strip_suffix(unit).map(str::trim_end)
            && !v.contains(' ')
        {
            let unit = match unit {
                "ms" => "ms",
                "min" => "min",
                "s" => "s",
                _ => "h",
            };
            return (v.to_string(), unit);
        }
    }
    (s.to_string(), "")
}

fn single_line(s: &str, max: usize) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() > max {
        let mut t: String = joined.chars().take(max - 1).collect();
        t.push('…');
        t
    } else {
        joined
    }
}

fn output_summary(o: &StatementOutput, cx: &App) -> String {
    let what = match &o.body {
        OutputBody::Rows(t) => {
            let n = t.read(cx).delegate().row_count();
            format!("{} row{}", fmt::count(n as u64), if n == 1 { "" } else { "s" })
        }
        OutputBody::Affected(n) => format!("{} affected", fmt::count(*n)),
        OutputBody::Error => "failed".into(),
        OutputBody::Pending => "running".into(),
    };
    format!("{} · {what}", single_line(&o.sql, 60))
}

fn step_mark(output: &StatementOutput, cx: &App) -> StepMark {
    match &output.body {
        OutputBody::Rows(t) if t.read(cx).delegate().truncated() => StepMark::Warning,
        OutputBody::Rows(_) | OutputBody::Affected(_) => StepMark::Ok,
        OutputBody::Error => StepMark::Failed,
        OutputBody::Pending => StepMark::Pending,
    }
}

/// "20 rows", "1 row affected", "1,000 rows · stopped at the limit", "failed".
fn step_result(output: &StatementOutput, cx: &App) -> String {
    match &output.body {
        OutputBody::Rows(t) => {
            let grid = t.read(cx).delegate();
            let n = grid.row_count();
            let rows = format!("{} row{}", fmt::count(n as u64), if n == 1 { "" } else { "s" });
            if grid.truncated() { format!("{rows} · stopped at the row limit") } else { rows }
        }
        OutputBody::Affected(n) => format!("{} row{} affected", fmt::count(*n), if *n == 1 { "" } else { "s" }),
        OutputBody::Error => "failed".into(),
        OutputBody::Pending => "no answer".into(),
    }
}

fn empty_state(content: impl IntoElement, cx: &App) -> impl IntoElement {
    h_flex()
        .size_full()
        .justify_center()
        .px_4()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(content)
}

/// What a statement without a grid came to: its status icon, then the sentence.
fn outcome_state(icon: AppIcon, color: Hsla, content: impl IntoElement, cx: &App) -> impl IntoElement {
    h_flex()
        .size_full()
        .justify_center()
        .gap_2()
        .px_4()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(icon).small().flex_none().text_color(color))
        .child(content)
}

impl Focusable for QueryTab {
    /// The editor, or the tab itself while the output hides the editor and
    /// in a table tab, which has none.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.panel == PanelSize::Maximized || self.is_table_tab() { self.focus_handle.clone() } else { self.editor.focus_handle(cx) }
    }
}

impl Render for QueryTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A table tab is its result section (phase 22): no editor at all.
        if self.is_table_tab() {
            return self.render_table_tab(window, cx).into_any_element();
        }
        // Maximizing the output removes the editor; focus must not go with it,
        // or every shortcut stops until the next click. And back again.
        let editor_focus = self.editor.focus_handle(cx);
        if self.panel == PanelSize::Maximized && editor_focus.is_focused(window) {
            let tab_focus = self.focus_handle.clone();
            cx.defer_in(window, move |_, window, cx| tab_focus.focus(window, cx));
        } else if self.panel != PanelSize::Maximized && self.focus_handle.is_focused(window) {
            cx.defer_in(window, move |_, window, cx| editor_focus.focus(window, cx));
        }
        // Safety net for the focus listener: a completion list never stays
        // open while focus is elsewhere (a dialog, the palette, a sheet).
        if self.editor.read(cx).completion_menu_state().open
            && !self.editor.focus_handle(cx).contains_focused(window, cx)
        {
            cx.defer_in(window, |this, _, cx| this.dismiss_completions(cx));
        }
        // Only the tab in front is drawn: a restored table tab runs its table
        // query now, the first time it is shown.
        if std::mem::take(&mut self.run_when_shown) {
            self.queue_table_run(window, cx);
        }
        let theme = cx.theme().clone();
        let rem = window.rem_size();
        let raw = if self.output_kind == OutputKind::Results && self.raw { self.render_raw(window, cx) } else { None };
        let output = match self.output_kind {
            OutputKind::Results => match raw {
                Some(raw) => raw,
                None => {
                    let body = self.render_results(cx).into_any_element();
                    // The same lower pane as a table tab (phase 23): the
                    // bottom line ends with this tab's Activity toggle, and
                    // the panel docks between the grid and the line.
                    let toggle = self.render_docked_toggle(window, cx);
                    let panel = self.docked_panel(window, cx);
                    let stale = self.stale_rows();
                    let (above, below) = self.results_ui.update(cx, |c, cx| {
                        c.set_stale(stale);
                        (c.render_above(cx), c.render_below(Some(toggle), cx))
                    });
                    v_flex()
                        .size_full()
                        .child(above)
                        .child(div().flex_1().min_h_0().child(jnana_ui::docked_split("query-grid", body).panel(panel)))
                        .child(below)
                        .into_any_element()
                }
            },
            OutputKind::Plan => match &self.plan {
                Some(plan) if plan.show_raw => div()
                    .id("plan-raw")
                    .size_full()
                    .overflow_scroll()
                    .px_4()
                    .py_3()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .child(SelectableText::new("plan-raw-text", plan.raw.clone()))
                    .into_any_element(),
                Some(plan) => DataTable::new(&plan.table)
                    .small()
                    .stripe(true)
                    .bordered(false)
                    .accessibility_label("Execution plan")
                    .into_any_element(),
                None => empty_state("Explain a statement to see its plan here.", cx).into_any_element(),
            },
        };
        // A run waiting for a connection: the panel takes the output area.
        let output = match self.render_waiting(cx) {
            Some(panel) => v_flex().size_full().child(panel).into_any_element(),
            None => output,
        };
        let running = self.running.is_some();
        let panel = self.panel;
        let status_row = self.render_status_row(cx);
        let commit_strip = self.render_commit_strip(cx);
        // Commit and Roll back stay reachable with the output collapsed:
        // the strip then sits right under the output bar.
        let (commit_strip, commit_strip_collapsed) = if panel == PanelSize::Collapsed { (None, commit_strip) } else { (commit_strip, None) };
        let lost_strip = self.render_lost_strip(cx);
        let lower = v_flex()
            .size_full()
            .bg(theme.background)
            .child(self.render_output_bar(window, cx))
            .children(commit_strip_collapsed)
            .when(panel != PanelSize::Collapsed, |this| {
                this.child(
                    v_flex()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .border_t_1()
                        .border_color(theme.border)
                        .children(lost_strip)
                        .children(commit_strip)
                        .children(status_row)
                        .child(div().flex_1().min_h_0().child(output))
                        .when(running, |this| {
                            this.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .right_0()
                                    .child(Progress::new("run-progress").loading(true).xsmall().accessibility_label("Running")),
                            )
                        }),
                )
            });
        // The font size is the user's preference, in points (13 by default).
        let font_size = px(AppPrefs::global(cx).prefs().editor_font_size);
        let gutter = self.render_gutter(window, cx);
        let ghost = self.render_ghost(window, cx);
        let suggestion_list = self.render_suggestion_list(window, cx);
        let editor = v_flex()
            .size_full()
            .children(self.render_merge_note(cx))
            .children(self.render_session_notice(cx))
            .children(self.render_not_restored(cx))
            .children(self.render_agent_strip(cx))
            .children(self.render_delete_card(cx))
            .children(self.render_file_bars(cx))
            .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    Editor::new(&self.editor)
                        .bordered(false)
                        .h(relative(1.))
                        .text_size(font_size)
                        .line_height(relative(EDITOR_LINE_HEIGHT))
                        .context_menu(editor_context_menu(cx.entity().downgrade())),
                )
                // After the editor: its layout of this frame is known when
                // the badges are placed.
                .children(gutter)
                // The agent's 2 px bar beside the lines it changed (17l).
                .children(self.render_agent_bars(cx))
                // Grey text at the caret (phase 13).
                .children(ghost)
                .children(suggestion_list)
                // The note after a run floats over the editor's top right.
                .children(self.render_name_note(cx)),
            );
        let layout = PaneLayout::global(cx);
        let dock = layout.output_dock();
        let editor_height = layout.editor_height().unwrap_or(rems(15.5).to_pixels(rem));
        let output_width = layout.output_width().unwrap_or(rems(32.5).to_pixels(rem));

        v_flex()
            .key_context(QUERY_CONTEXT)
            .track_focus(&self.focus_handle)
            // Suggestions (13b) see the editor's keys first; a key they do
            // not take goes on to the editor.
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| this.suggest_capture(Key::Tab, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveRight, window, cx| this.suggest_capture(Key::RightAtEnd, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveEnd, window, cx| this.suggest_capture(Key::TakeAll, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveToNextWord, window, cx| {
                // ⌥→ on macOS moves a word; Ctrl+→ elsewhere takes all.
                if !cfg!(target_os = "macos") {
                    this.suggest_capture(Key::TakeAll, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, action: &InputEnter, window, cx| {
                if !action.secondary && !action.shift {
                    this.suggest_capture(Key::Enter, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &InputEscape, window, cx| this.suggest_capture(Key::Escape, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| this.suggest_capture(Key::Up, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| this.suggest_capture(Key::Down, window, cx)))
            .on_action(cx.listener(|this, _: &ShowSuggestions, window, cx| {
                this.editor.focus_handle(cx).focus(window, cx);
                this.suggest_key(Key::Open, window, cx);
            }))
            .on_action(cx.listener(Self::on_run_statement))
            .on_action(cx.listener(Self::on_run_script))
            .on_action(cx.listener(|this, _: &RunTableQuery, window, cx| {
                if this.is_table_tab() {
                    this.run_table_query(window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, action: &RunStatementN, window, cx| this.run_statement_number(action.0, window, cx)))
            .on_action(cx.listener(|this, _: &OpenStatements, window, cx| this.open_statements(window, cx)))
            // Query names (phase 12): the palette and menus dispatch these.
            .on_action(cx.listener(|this, _: &jnana_ui::actions::NameQueriesInFile, window, cx| this.name_queries_in_file(window, cx)))
            .on_action(cx.listener(|this, _: &jnana_ui::actions::RenameQuery, window, cx| {
                let start = this.cursor_statement.and_then(|ix| this.statements.get(ix)).map(|s| s.range().start);
                if let Some(start) = start {
                    this.rename_query_at(start, window, cx);
                }
            }))
            .on_action(cx.listener(Self::on_show_statement_history))
            .on_action(cx.listener(Self::on_cancel))
            .on_action(cx.listener(|this, _: &jnana_ui::actions::ToggleEditMode, window, cx| {
                this.results_ui.update(cx, |c, cx| c.toggle_edit(window, cx));
            }))
            .on_action(cx.listener(Self::on_explain))
            .on_action(cx.listener(Self::on_explain_analyze))
            .on_action(cx.listener(|this, _: &FormatSql, window, cx| this.format_sql(window, cx)))
            .on_action(cx.listener(Self::on_copy_results))
            .on_action(cx.listener(|this, _: &ToggleRawResults, window, cx| this.toggle_raw(window, cx)))
            .size_full()
            .bg(theme.background)
            .map(|this| match (panel, dock) {
                (PanelSize::Normal, OutputDock::Bottom) => this.child(
                    v_resizable("query-split")
                        .on_resize(|state, _, cx| {
                            if let Some(height) = state.read(cx).sizes().first().copied() {
                                PaneLayout::update(cx, |layout| layout.set_editor_height(height));
                            }
                        })
                        .child(
                            resizable_panel()
                                .size(editor_height)
                                .size_range(rems(4.).to_pixels(rem)..Pixels::MAX)
                                .child(editor),
                        )
                        .child(resizable_panel().size_range(rems(6.).to_pixels(rem)..Pixels::MAX).child(lower)),
                ),
                // Beside the editor: the output keeps its width as the window resizes.
                (PanelSize::Normal, OutputDock::Right) => this.child(
                    h_resizable("query-split-right")
                        .on_resize(|state, _, cx| {
                            if let Some(width) = state.read(cx).sizes().get(1).copied() {
                                PaneLayout::update(cx, |layout| layout.set_output_width(width));
                            }
                        })
                        .child(resizable_panel().size_range(rems(12.).to_pixels(rem)..Pixels::MAX).child(editor))
                        .child(
                            resizable_panel()
                                .size(output_width)
                                .size_range(rems(16.).to_pixels(rem)..Pixels::MAX)
                                .fixed()
                                .child(lower),
                        ),
                ),
                // The output takes the whole tab; the editor waits behind it.
                (PanelSize::Maximized, _) => this.child(div().flex_1().min_h_0().child(lower)),
                // Only the panel's tab row stays, docked at the bottom.
                (PanelSize::Collapsed, _) => this
                    .child(div().flex_1().min_h_0().child(editor))
                    .child(div().flex_none().child(lower)),
            })
            .children(self.context_menu.as_ref().map(|m| {
                deferred(anchored().position(m.position).child(m.menu.clone())).with_priority(1)
            }))
            .into_any_element()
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

    #[test]
    fn summaries_fold_whitespace() {
        assert_eq!(single_line("SELECT *\n  FROM t", 100), "SELECT * FROM t");
        assert_eq!(single_line("abcdef", 4), "abc…");
    }
}
