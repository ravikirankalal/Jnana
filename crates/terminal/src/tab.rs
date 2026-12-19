//! A terminal tab: a prompt on its connection's own session, one block per
//! input (decisions 1–11, docs/PHASE6.md).
//!
//! The connection: [`jnana_db::Connection::open_terminal`] gives the tab a
//! dedicated session, held for the tab's whole life and outside the pool's
//! limit. It opens when the tab is first focused (a new terminal at once; a
//! restored one when it is focused; a restored Production one only after
//! Connect), and closes (rolling back) when the tab drops it.
//!
//! The console ([`jnana_db::console::Console`]) turns each input into steps;
//! this tab performs them: SQL through `start_console`, catalog commands
//! through `describe`, files here (nothing ever starts a program).
//!
//! Single responsibility: the tab's state (`TerminalTab`) and its lifecycle,
//! prompt and run bookkeeping. Its children own the rest:
//! - `run`: the async queue of steps a block works through (SQL, `\watch`,
//!   catalog and file commands) on the tab's session;
//! - `approval`, `allow`, `last_agent`, `identity`, `collab`, `code_run`,
//!   `dry_undo`: what an agent's run asks, is allowed and leaves behind;
//! - `offline`, `naming`, `show_as`, `words`: connection loss, block names,
//!   result presentation, prompt words;
//! - `suggest_ui`, `suggest_view`, `settings_ui`, `view`: drawing and the
//!   prompt's suggestions and settings;
//! - `tests`: headless tests of this file's helpers.
//!
//! Not here: new async step logic (`run.rs`), drawing (`view.rs`), the block
//! model (`block.rs`). Keep this file to state and the methods that mutate it.

mod allow;
mod approval;
mod code_run;
mod collab;
pub(crate) mod dry_undo;
mod identity;
mod last_agent;
mod naming;
mod launch;
mod outcome;
mod run;
use run::{run_queue, run_step};
mod offline;
pub use offline::{AgentReconnect, CancelOpen, Offline, StatusTone};
mod suggest_ui;
mod suggest_view;
mod settings_ui;
mod show_as;
mod view;
mod words;

pub use approval::{ApprovalAnswer, ApprovalKind, ApprovalSummary, DRY_RUN_RUNNING, DryRun, WriteCheck};
pub use code_run::{CodeRunEnded, CODE_RUN_ENDED, CODE_RUN_STOPPED};
pub use identity::AgentIdentity;
pub use collab::{AgentLine, Ask, AskOutcome, BlockFacts, HistoryHit, MarginStatus, RunMark};
pub use last_agent::{LastAgent, RolledBack, RolledBackWhen};
pub use allow::{AgentAllowance, AutoCommit, TabAllowances};
pub(crate) use collab::sql_key;
pub(crate) use suggest_ui::{Mode as PromptMode, mode as prompt_mode};
#[cfg(any(test, feature = "test-support"))]
pub use suggest_ui::ReplaceShown;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{EditorState, InputEvent, Position};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::{
    ActivityGuard, App, AppContext as _, AsyncWindowContext, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, Pixels,
    Point, ScrollHandle, SharedString, Subscription, Task, WeakEntity, Window,
};
use jnana_connections::{ConnStatus, ConnectionRegistry, RegistryEvent, SessionKey};
use jnana_db::console::{self, Completeness, Console, ConsoleDefaults, EndTxn, FileOp, Meta, OnError, PromptState, Step, TerminalSession};
use jnana_db::{AgentSession, CancelledBy, ConfirmToken, Engine, Gated, Outcome, RunHandle, StatementResult, UserSession};
use uuid::Uuid;

use crate::block::{self, Block, BlockAt, BlockName, CopyFormat, CopyPart, Line, LineKind, Look, Mark, Table};
use crate::history::Recall;
use crate::prompt::{self, TxnShown};
use crate::search::{HistorySearch, SearchEvent};
use crate::{files, messages, names, record, store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    TitleChanged,
    RunningChanged,
    /// The transaction, session or connection changed (header, pool strip).
    StateChanged,
    /// `\e`, `EDIT`: open the statement in the connection's scratch tab.
    EditInScratch { connection: Uuid, text: String },
    /// Open in grid: a query tab running `sql`.
    OpenInGrid { connection: Uuid, sql: String },
    /// A file a block links was clicked.
    OpenFile(PathBuf),
    /// `\q`, `quit`, `EXIT`: close this tab (asking first with a
    /// transaction open, as any close does).
    Quit,
    /// The settings sheet's "Defaults: Preferences › Terminal".
    OpenTerminalPreferences,
    /// A block's Step chip: show that step of the agent (phase 9).
    ShowStep(u32),
    /// The user released the agent on the strip (14i, 14l): the terminal
    /// forgot it; the app drops the agent's hold on the connection.
    AgentReleased,
    /// A switch in the chip's menu: always allow `kind` for `agent` (by
    /// name; `None` is no longer sent), on every connection (board AC), or
    /// not.
    SetAllowed { agent: Option<String>, kind: jnana_db::AllowKind, on: bool },
    /// The chip menu's "Preferences › Agents…".
    OpenAgentPrefs,
    /// The strip's ⋯ › Show on the Agent page.
    ShowOnAgentPage,
    /// The strip's ⋯ › Release connection…: only a request. The app opens
    /// the Agent page's confirmation and, on Release connection, calls
    /// `release_agent` (which emits `AgentReleased`).
    RequestRelease,
    /// The not-connected prompt's Enter password… (Password refused): the
    /// app opens the sidebar's own password prompt for `connection`.
    EnterPassword { connection: Uuid },
    /// Stop on an agent's reconnect (the prompt's pill or the strip): the
    /// app ends its attempts at once.
    StopAgentReconnect,
    /// AgentDetails' Rename (17i): rename agent session `session` to
    /// `name`. The app renames it and answers with
    /// [`TerminalTab::set_agent_rename_result`].
    RenameAgent { session: String, name: String },
    /// The strip's Stop code run (17c, decision 22): the app stops run
    /// `run` ("c4"), which calls [`TerminalTab::end_code_run`] here.
    StopCodeRun { run: String },
}

/// An open transaction, for the close guard and the commit gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxnSummary {
    /// The writes counted (with `uncounted`, the server holds more).
    pub writes: usize,
    /// The server holds writes the parser couldn't count (phase 14n).
    pub uncounted: bool,
    pub rows: u64,
    /// The first statement that changed data.
    pub first_write: Option<String>,
    /// The server session holding it.
    pub pid: Option<String>,
    /// When it opened (the status header's "open 1 min 48 s").
    pub opened_at: Instant,
}

/// What a simulated run answers (headless tests): `None` never finishes,
/// until cancelled.
#[cfg(feature = "test-support")]
pub type Simulated = Rc<dyn Fn(&str) -> Option<Gated<StatementResult>>>;

/// Nested `\i` / `@` files deeper than this stop (a file that runs itself).
const MAX_DEPTH: u8 = 16;
/// How often a run waiting for the terminal's connection looks again.
const OPEN_POLL: Duration = Duration::from_millis(50);
/// How often the running time repaints.
const RUN_TICK: Duration = Duration::from_millis(100);
/// Run 8: saves within this coalesce into one background write.
const SAVE_AFTER: Duration = Duration::from_millis(500);
/// How often the open transaction's age repaints.
const TXN_TICK: Duration = Duration::from_secs(1);
/// How long the result's copy button says "Copied as TSV" (phase 19).
const COPIED_FOR: Duration = Duration::from_millis(1500);
/// How long the terminal's own connection may take to open (or its
/// connection to connect first) before it fails with the reason; a wait
/// for the keychain doesn't count. Under the agent tools' 30 s so an
/// agent's `open_terminal` gets the failure, not a silent `connected: false`.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(25);
/// How often a connect in progress is checked.
const CONNECT_TICK: Duration = Duration::from_millis(500);

/// One step of an input, with the file it came from.
#[derive(Debug, Clone)]
struct Queued {
    step: Step,
    /// The `.sql` file being run (relative paths resolve from its folder).
    file: Option<PathBuf>,
    depth: u8,
    /// The statement's query name, sent to History with its run (phase 12d).
    name: Option<BlockName>,
}

impl Queued {
    fn typed(step: Step) -> Self {
        Self { step, file: None, depth: 0, name: None }
    }

    fn named(step: Step, name: Option<BlockName>) -> Self {
        Self { name, ..Self::typed(step) }
    }
}

/// A statement of a split input, waiting for the block before it (phase
/// 12d: several statements in one go are one block each).
struct PendingBlock {
    input: String,
    steps: VecDeque<Queued>,
    name: Option<BlockName>,
    /// Who ran the input (the first block's stamp).
    run_by: block::RunBy,
    agent: Option<block::BlockAgent>,
}

/// What a step leaves for the rest of the input.
enum Flow {
    /// Go on, these steps first (a file's statements).
    Next(Vec<Queued>),
    /// Stop: an error under WHENEVER SQLERROR / ON_ERROR_STOP, a
    /// confirmation, a refusal, `\q`.
    Stop,
}

struct Running {
    block: u64,
    handle: Option<RunHandle>,
    cancelling: bool,
    /// The worst outcome so far: Ok, then Refused, then Error.
    outcome: Mark,
    started: Instant,
    /// The server's own time for the statements run so far (what Activity
    /// and the db log measure); `None` until one reached the server.
    server: Option<Duration>,
    /// Run 8: when its first statement was handed to the session (the
    /// time before it waited for the connection, a lock-free attach).
    sent: Option<Instant>,
    /// From each statement's send to its answer arriving here (the
    /// server's time plus fetching and decoding the rows), summed.
    answered: Duration,
    /// Rows its statements returned, for the time tooltip.
    rows: usize,
    /// Run 9: how long the app held the agent's call before it came here,
    /// and why ("to close Preferences"): part of what the user waited.
    held: Option<(Duration, SharedString)>,
    _task: Task<()>,
    /// macOS: no App Nap while a statement runs, so the result is shown
    /// the moment it arrives, also with Jnana in the background.
    _awake: ActivityGuard,
}

/// A run the gate asked about (an UPDATE without WHERE, DDL that commits
/// on its own): Run anyway runs the step again with the token.
struct PendingConfirm {
    block: u64,
    queued: Queued,
    token: ConfirmToken,
    /// Steps of the input that were left (they are not run).
    left: usize,
    /// Those steps: Run anyway on a dry run's block carries on with them,
    /// its undo included.
    rest: VecDeque<Queued>,
    /// The statements after the question that were not run (the rest of
    /// the block's input and of a split input). Neither answer runs them:
    /// a question stops the input (phase 14 rule).
    not_run: Vec<String>,
}

/// How the user answered Jnana's question ("Run anyway, or Esc").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmAnswer {
    RunAnyway,
    Esc,
}

/// How the answer was given, so the block can say it ("Run anyway · you,
/// button"): a later look tells a click from a key (MariaDB retest: the
/// user wasn't sure what they pressed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmBy {
    /// The bar's button, clicked.
    Click,
    /// The bar's button, pressed with Enter or Space while it had focus
    /// (Tab moves focus onto it; nothing focuses it by itself).
    Key,
    /// Esc (or ⌃C) in the terminal.
    Esc,
    /// The user ran something else (typed at the prompt, ⌃R's run, Commit
    /// or Roll back) while the question was open: it was left.
    OtherRun,
    /// The agent's stop (or its dry run's undo) left it.
    Agent,
}

impl ConfirmBy {
    /// The block's line for `answer` given this way.
    pub fn line(self, answer: ConfirmAnswer) -> &'static str {
        match (answer, self) {
            (ConfirmAnswer::RunAnyway, ConfirmBy::Key) => "Run anyway · you, Enter on the focused Run anyway button",
            (ConfirmAnswer::RunAnyway, _) => "Run anyway · you, button",
            (ConfirmAnswer::Esc, ConfirmBy::Esc) => "Not run · Esc",
            (ConfirmAnswer::Esc, ConfirmBy::Click) => "Not run · you chose Cancel",
            (ConfirmAnswer::Esc, ConfirmBy::Key) => "Not run · you chose Cancel (Enter on it)",
            (ConfirmAnswer::Esc, ConfirmBy::OtherRun) => "Not run · you ran something else while Jnana asked",
            (ConfirmAnswer::Esc, ConfirmBy::Agent) => "Not run · the agent's stop left it",
        }
    }

    /// A button's answer: a click, or Enter/Space on it while focused.
    pub fn of_click(e: &gpui_kit::ClickEvent) -> Self {
        if e.is_keyboard() { ConfirmBy::Key } else { ConfirmBy::Click }
    }
}

/// The tab's one line after a merge moved it to the kept copy (15c).
fn moved_connection_text(kept: &str) -> String {
    format!("Now on {kept}: the two saved copies were merged.")
}

/// "2 statements after it not run.", under a block stopped at a question.
fn not_run_line(n: usize) -> String {
    format!("{n} {} after it not run.", if n == 1 { "statement" } else { "statements" })
}

/// Where the terminal's own connection is, as the app and tests read it
/// ([`TerminalTab::link_state`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkState {
    /// Its own session is open.
    Open,
    /// Its session was found lost (the server ended it, the network
    /// dropped). Not open: runs are refused until it is opened again
    /// (Try again, an agent's reconnect).
    Lost,
    /// Connecting (waiting for its connection, then opening its own),
    /// since `since`: one attempt, ended by [`CONNECT_TIMEOUT`].
    Connecting { since: Instant },
    /// Not opened (restored, closed, or held for Connect).
    Closed,
    /// The last open failed: why, verbatim.
    Failed(String),
}

/// Where the terminal's own connection is.
enum Link {
    /// Not opened yet (a restored terminal, before it is focused).
    Closed,
    /// Waiting for the connection to connect, then opening.
    Waiting,
    Opening(#[allow(dead_code)] Task<()>),
    Open {
        session: TerminalSession,
        /// The connection's registry has seen the session.
        seen: bool,
    },
    /// Opening failed: the message, until a run or focus tries again.
    Failed(String),
}

pub struct TerminalTab {
    id: Uuid,
    connection: Uuid,
    console: Console,
    engine: Engine,
    blocks: Vec<Block>,
    next_block: u64,
    selected: Option<usize>,
    /// What was last announced to assistive tech, once per change, never
    /// per tick: "Running" when a statement starts, its end state and time
    /// when it ends (ER5/ST22).
    announced: Vec<String>,
    /// The scroll gesture over a wide result (QA P20-10): its block, its
    /// last event, and whether it is sideways (the grid takes all of it;
    /// the transcript doesn't move up or down until it ends).
    x_gesture: Option<(u64, Instant, bool)>,
    recall: Recall,
    editor: Entity<EditorState>,
    /// Not connected: the failure, the connection lines, an agent's
    /// reconnect, the prompt's placeholder (canvas "terminal not connected").
    offline: offline::OfflineState,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// A block was scrolled to on purpose this frame ([`Self::aim_at_block`]).
    scroll_aimed: bool,
    /// Phase 20 (EP6–EP8): the block arrived at from the Agent panel, lit
    /// in the agent tint until the flash fades; it stays selected until a
    /// click or a keystroke ([`collab::Arrival`]).
    arrival: Option<collab::Arrival>,
    /// The app's clock (the executor's: tests drive it), for the agent's
    /// typing.
    clock: gpui_kit::BackgroundExecutor,
    /// Each result surface's sideways scroll, by block id.
    result_scrolls: RefCell<HashMap<u64, ScrollHandle>>,
    link: Link,
    /// When the current connect began (reset while the keychain waits),
    /// and the watch that fails it past [`CONNECT_TIMEOUT`].
    connect_since: Option<Instant>,
    connect_watch: Option<Task<()>>,
    /// The last connect attempt ran out of time ([`CONNECT_TIMEOUT`]): a
    /// run waiting on it ends with "couldn't connect … within 25 s".
    connect_timed_out: bool,
    /// Why the last ↵ didn't run: a statement was still running here
    /// ([`Self::hold_while_running`]); shown while it runs.
    busy_note: Option<String>,
    /// When its session was first seen reconnecting (link_state's since).
    reconnecting_since: std::cell::Cell<Option<Instant>>,
    /// When its session was first seen lost ([`Self::lost_since`]).
    lost_since: std::cell::Cell<Option<Instant>>,
    running: Option<Running>,
    /// `\o file`, `tee`, `SPOOL`: where output also goes.
    spool: Option<PathBuf>,
    /// Where relative paths resolve when no file is running.
    cwd: PathBuf,
    /// A terminal restored at launch on a Production connection, or on one
    /// that needs its password first: waits for Connect.
    held: bool,
    /// Connect asked for the password: the terminal opens its connection
    /// as soon as the hold is released (the connection connected).
    open_on_release: bool,
    /// The running block an agent's statement is in, while the user's own
    /// open transaction holds what it needs (a row lock; the app tells,
    /// from db's blockers): its margin says Waiting for you, its clock
    /// still runs, and ⌃C or Esc still cancels.
    blocked_by_you: Option<u64>,
    confirm: Option<PendingConfirm>,
    /// The last question's answer, with its block and how it was given.
    last_confirm: Option<(u64, ConfirmAnswer, ConfirmBy)>,
    /// psql: text typed before a meta-command goes back to the prompt.
    put_back: Option<String>,
    copy_format: CopyFormat,
    /// Phase 19: TSV and CSV copy with their header row (the menu's toggle).
    copy_header: bool,
    /// The result just copied with its button or ⌘C: its block, when, and
    /// the format, for "Copied as TSV" (1.5 s).
    copied: Option<(u64, std::time::Instant, CopyFormat)>,
    copy_menu: Option<(Entity<PopupMenu>, Point<Pixels>, Subscription)>,
    search: Option<(Entity<HistorySearch>, Subscription)>,
    /// The last finished run: mark, time, when.
    last_run: Option<(Mark, Duration, chrono::DateTime<chrono::Local>)>,
    /// The width last given to the console (psql `\x auto`).
    columns: usize,
    /// Its title in the strip ("Terminal", "Terminal 2"), set by the shell;
    /// History names its runs by it.
    title: SharedString,
    /// The settings sheet beside the transcript, while open (#76).
    sheet: Option<settings_ui::SettingsSheet>,
    /// Commands the sheet still has to run, one block each (Reset).
    settings_queue: VecDeque<String>,
    /// The rest of a split input, one block each, run after the current one.
    rest: VecDeque<PendingBlock>,
    /// A block's name being renamed in place: the block and its field.
    renaming: Option<(u64, Entity<gpui_kit::component::input::InputState>, Subscription)>,
    /// The prompt's grey text and list (phase 13c).
    suggest: suggest_ui::PromptSuggest,
    /// The block whose statement opened the transaction: the commit gate
    /// sits under it (board 6.2).
    txn_block: Option<u64>,
    /// The Commit bar's Commit (`true`) or Roll back (`false`) the next
    /// block runs, for its joined line's note (canvas P12–P14): "your
    /// Commit" rather than "typed by you".
    end_by_bar: Option<bool>,
    /// Phase 19 (canvas P8, P25, WR1–WR2): each agent's own Autocommit
    /// mode here, by its name, once it set one (`open_terminal`'s
    /// `autocommit`, `set_autocommit`); until then the connection's.
    agent_autocommit: HashMap<String, bool>,
    /// Repaints the running time and the transaction's age while either
    /// shows.
    ticking: bool,
    /// Colour results (the settings sheet's Display group): values in
    /// their type's tone. Jnana's, not the client's; kept per terminal.
    colour_results: bool,
    /// Its default: Preferences › Terminal when the terminal opened (as the
    /// client's settings' defaults are).
    colour_default: bool,
    /// Statements in SQL colours (past blocks', those inside errors), by
    /// their text, for the highlight theme they were made with (its address).
    sql_styles: RefCell<(usize, HashMap<String, Rc<view::SqlStyles>>)>,
    /// An AI agent's terminal (docs/AGENTS.md): its session is opened for
    /// the agent (tagged; its access applies to its own runs), and a strip
    /// says whose tab it is. The user types at the prompt too (phase 9).
    agent: Option<AgentSession>,
    /// The agent's line, ask to run, and who runs next (phase 9).
    collab: collab::Collab,
    /// The agent's registered name and details, and the rename field (17i).
    identity: identity::Identity,
    /// Whether the agent is still connected (its strip says so).
    agent_connected: bool,
    /// The agent connected now or last, whether it holds the connection,
    /// and a rolled-back note (14l, 14j).
    memory: last_agent::AgentMemory,
    /// The agent waiting on this terminal's transaction for the user's
    /// Commit or Roll back (14a): the Commit bar says so.
    commit_waiter: Option<SharedString>,
    /// What the user always allows this tab's agent, on every connection
    /// (the app keeps it current; board AC).
    allowances: allow::TabAllowances,
    /// The agent's state chip on the strip ("Working · step 21"); the app
    /// pushes it, ticks included.
    agent_chip: Option<jnana_ui::agent_status::AgentChip>,
    /// An automatic commit waiting for a run, or its COMMIT running.
    auto_commit: Option<allow::AutoCommitState>,
    #[cfg(feature = "test-support")]
    simulated: Option<Simulated>,
    /// Headless tests: the prompt reads as in a transaction with one write
    /// (a simulated run has no session to ask).
    #[cfg(feature = "test-support")]
    simulated_txn_open: bool,
    /// Headless tests: what `link_state` answers, ahead of `simulated`.
    #[cfg(feature = "test-support")]
    forced_link: Option<LinkState>,
    _subscriptions: Vec<Subscription>,
    /// Run 8: a save waiting out its debounce (`SAVE_AFTER`); saves within
    /// it coalesce into one write.
    save_due: Option<Task<()>>,
    /// This terminal's file writes, in order, off the UI thread.
    writer: store::Writer,
    /// Run 9: which transcript item each block was drawn as last frame
    /// (block id, item index), to find its bounds in the scroll handle: a
    /// block well out of view is drawn as a spacer of its last height.
    block_items: Vec<(u64, usize)>,
    /// Draws every block in full (no spacers): the headless timing test's
    /// "before".
    pub(crate) draw_all_blocks: bool,
    /// Run 10: spacers found on screen as they were painted (a jump, a
    /// resize or a header change since the positions they were chosen
    /// from): the next frame, asked for at once, draws them in full.
    pub(crate) spacers_seen: Rc<std::cell::RefCell<std::collections::HashSet<u64>>>,
    /// Run 9: whether each block's statements write, by (block id,
    /// statement count): parsed once, not every frame.
    writes_cache: std::cell::RefCell<HashMap<(u64, usize), bool>>,
}

impl EventEmitter<TerminalEvent> for TerminalTab {}

impl Focusable for TerminalTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalTab {
    /// A terminal on `connection`. `id` names its saved blocks: a new id for
    /// a new terminal (its connection opens now), the saved one when
    /// restoring (`restored`: it opens when focused, and a Production one
    /// waits for Connect).
    pub fn new(id: Uuid, connection: Uuid, restored: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::build(id, connection, restored, window, cx);
        if !restored {
            this.ensure_open(cx);
        }
        this
    }

    /// A new terminal for an agent (QA Run 12, item 5): its session opens
    /// with the agent's access and registered name from its first row.
    /// `new` then `set_agent` opened it as the user's first (credited to
    /// Jnana in Activity), and the agent's first run reopened it.
    pub fn new_for_agent(
        id: Uuid,
        connection: Uuid,
        agent: AgentSession,
        identity: Option<AgentIdentity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::build(id, connection, false, window, cx);
        this.set_agent(agent, cx);
        if identity.is_some() {
            this.set_agent_identity(identity, cx);
        }
        this.ensure_open(cx);
        this
    }

    fn build(id: Uuid, connection: Uuid, restored: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let registry = ConnectionRegistry::global(cx);
        let profile = registry.read(cx).profile(connection).cloned();
        let engine = profile.as_ref().map_or(Engine::DEFAULT, |p| p.engine);
        let production = profile.as_ref().is_some_and(is_production);
        // Restored at launch on a connection that waits for its password:
        // a click into the prompt must not connect before Connect.
        let waits_for_password = restored && jnana_connections::password_prompt::needs_password(connection, cx);
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .line_number(false)
                // A long line wraps inside the input column, under itself
                // (board D6); the prompt column marks each line's start.
                .soft_wrap(true)
                .folding(false)
                .placeholder(placeholder(engine))
        });
        let weak = cx.weak_entity();
        editor.update(cx, |e, _| {
            e.lsp_mut().completion_provider = Some(Rc::new(crate::complete::TerminalCompletions::new(weak)));
        });
        let saved = store::load(id, cx);
        // A new terminal starts from Preferences › Terminal for its engine;
        // a restored one comes back with the settings it had (#76).
        let mut console = Console::new_with(engine, jnana_ui::AppPrefs::global(cx).prefs().terminal.for_engine(engine));
        let colour_default = colour_default(engine, cx);
        if let Some(state) = saved.console.clone() {
            console.restore(state);
        }
        // Past every id a restored block holds, its folded BEGIN and
        // COMMIT / ROLLBACK included: a new block reusing a folded id
        // resolved to the old block (QA build 10: c147's Begin read the
        // 02:01 block, so its line split from its write's).
        let next_block = saved.blocks.iter().flat_map(|b| std::iter::once(b.id).chain(b.folded.iter().copied())).max().unwrap_or(0) + 1;
        let cwd = saved.cwd.clone().or_else(|| std::env::var_os("HOME").map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("."));
        let subscriptions = vec![
            // Run 8: a save still waiting (debounced) is written before quit.
            cx.on_app_quit(|this, cx| {
                this.write_saved(true, cx);
                async {}
            }),
            cx.subscribe(&registry, move |this, _, e: &RegistryEvent, cx| this.on_registry(e, cx)),
            // Typing keeps the prompt line (the transcript's last item) in view.
            cx.subscribe_in(&editor, window, |this, _, e: &InputEvent, _, cx| {
                if matches!(e, InputEvent::Change) {
                    // Typing ends a block's arrival (phase 20, EP7).
                    this.end_arrival(cx);
                    this.ask_input_changed(cx);
                    this.suggest_typed(cx);
                    this.reveal_foot();
                    cx.notify();
                }
            }),
            // Preferences › Suggestions changed: rebuild, or clear when off.
            cx.observe_global::<jnana_ui::AppPrefs>(|this, cx| this.on_suggest_prefs(cx)),
            // History cleared: the history rows already shown go.
            cx.observe_global::<jnana_ui::HistoryCleared>(|this, cx| {
                if jnana_ui::HistoryCleared::global(cx).covers(this.connection) {
                    this.on_history_cleared(cx);
                }
            }),
        ];
        let this = Self {
            id,
            connection,
            console,
            engine,
            blocks: saved.blocks,
            next_block,
            selected: None,
            announced: Vec::new(),
            x_gesture: None,
            recall: saved.recall,
            editor,
            offline: Default::default(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            scroll_aimed: false,
            arrival: None,
            clock: cx.background_executor().clone(),
            result_scrolls: RefCell::default(),
            link: Link::Closed,
            connect_since: None,
            connect_watch: None,
            connect_timed_out: false,
            busy_note: None,
            reconnecting_since: Default::default(),
            lost_since: Default::default(),
            running: None,
            spool: None,
            cwd,
            held: restored && (production || waits_for_password),
            open_on_release: false,
            blocked_by_you: None,
            confirm: None,
            last_confirm: None,
            put_back: None,
            copy_format: CopyFormat::default(),
            copy_header: true,
            copied: None,
            copy_menu: None,
            search: None,
            last_run: None,
            columns: 0,
            title: "Terminal".into(),
            sheet: None,
            settings_queue: VecDeque::new(),
            rest: VecDeque::new(),
            renaming: None,
            suggest: suggest_ui::PromptSuggest::default(),
            txn_block: None,
            end_by_bar: None,
            agent_autocommit: HashMap::new(),
            ticking: false,
            // A restored terminal keeps its own; a new one starts from
            // Preferences › Terminal.
            colour_results: saved.display.map_or(colour_default, |d| d.colour_results),
            colour_default,
            sql_styles: RefCell::default(),
            #[cfg(feature = "test-support")]
            simulated: None,
            #[cfg(feature = "test-support")]
            simulated_txn_open: false,
            #[cfg(feature = "test-support")]
            forced_link: None,
            agent: None,
            collab: collab::Collab::default(),
            identity: identity::Identity::default(),
            agent_connected: false,
            memory: last_agent::AgentMemory::default(),
            commit_waiter: None,
            allowances: allow::TabAllowances::default(),
            agent_chip: None,
            auto_commit: None,
            _subscriptions: subscriptions,
            save_due: None,
            writer: store::Writer::default(),
            block_items: Vec::new(),
            draw_all_blocks: false,
            spacers_seen: Default::default(),
            writes_cache: Default::default(),
        };
        // A new terminal starts at the top (nothing to scroll); a restored
        // one opens at its foot, the prompt in view.
        this.follow(cx);
        this
    }

    pub fn id(&self) -> Uuid {
        self.id
    }

    pub fn connection(&self) -> Uuid {
        self.connection
    }

    /// Phase 15c: two saved copies of a connection were merged, and this
    /// tab's (`from`, the dropped copy) now belongs to `to`. Its blocks,
    /// input and history stay. Its own session was the dropped copy's (the
    /// registry closes it with the profile), so the next command opens one
    /// on `to`, as after a lost connection, and the tab says so once. The
    /// merge waits for a running statement or an open transaction, so
    /// neither is here. False when the tab isn't on `from`.
    pub fn move_connection(&mut self, from: Uuid, to: Uuid, cx: &mut Context<Self>) -> bool {
        if self.connection != from {
            return false;
        }
        if from == to {
            return true;
        }
        self.connection = to;
        // Dropping the old session (or a pending open on the dropped copy).
        self.link = Link::Closed;
        self.console.txn_ended();
        let text = moved_connection_text(&self.connection_name(cx));
        let after = self.blocks.last().map(|b| b.id);
        self.collab.answers.push((after, approval::AnswerLine { text, declined: false }));
        self.save(cx);
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
        true
    }

    pub fn engine(&self) -> Engine {
        self.engine
    }

    pub fn title(&self) -> SharedString {
        self.title.clone()
    }

    /// The shell numbers a connection's terminals ("Terminal 2").
    pub fn set_title(&mut self, title: SharedString, cx: &mut Context<Self>) {
        if self.title != title {
            self.title = title;
            cx.emit(TerminalEvent::TitleChanged);
            cx.notify();
        }
    }

    /// Where relative paths resolve when no file is running.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn editor(&self) -> &Entity<EditorState> {
        &self.editor
    }

    pub fn console(&self) -> &Console {
        &self.console
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// The app's word on block `block`'s running statement (an agent's):
    /// `true` while the user's own open transaction blocks it (a row lock),
    /// `false` once the lock clears. Its margin says Waiting for you (the
    /// waiting mark, the clock still running) instead of running; ⌃C or
    /// Esc still cancels. Ignored for a block that isn't running.
    pub fn set_run_blocked(&mut self, block: u64, blocked: bool, cx: &mut Context<Self>) {
        let running = self.blocks.iter().any(|b| b.id == block && b.mark == Mark::Running);
        let now = if blocked {
            if running { Some(block) } else { self.blocked_by_you }
        } else {
            self.blocked_by_you.filter(|b| *b != block)
        };
        if now != self.blocked_by_you {
            self.blocked_by_you = now;
            cx.notify();
        }
    }

    /// Whether block `block` is running and waits on the user's open
    /// transaction.
    pub fn run_blocked(&self, block: u64) -> bool {
        self.blocked_by_you == Some(block) && self.blocks.iter().any(|b| b.id == block && b.mark == Mark::Running)
    }

    /// A terminal restored at launch (Production, or its connection needs
    /// its password), waiting for Connect.
    pub fn is_held(&self) -> bool {
        self.held
    }

    pub fn input(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    /// Focuses the prompt; the terminal's connection opens (again) when it
    /// is not open (decision 8), unless a Production terminal waits for
    /// Connect. After a failed open it retries only when the server wasn't
    /// answering: a refused password is never sent again by a focus (it
    /// could lock the account); Try again is the user's.
    pub fn focus_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // While the write card waits the prompt is hidden and the keys are
        // the card's: focus stays where it is inside the tab (Run 7: the
        // ▾ menu lost its focus to the hidden prompt and closed, so it took
        // a second click), else goes to the tab.
        if self.collab.approval.is_some() {
            if !self.focus.contains_focused(window, cx) {
                window.focus(&self.focus, cx);
            }
            return;
        }
        self.editor.update(cx, |e, cx| e.focus(window, cx));
        if !self.focus_may_retry(cx) || self.offline.agent_reconnecting() {
            return;
        }
        if matches!(self.link, Link::Failed(_)) {
            self.link = Link::Closed;
            self.offline.retrying_from_focus();
        }
        self.ensure_open(cx);
    }

    /// Its connection was connected elsewhere (the Restore card, the
    /// connection tab): a held terminal no longer waits for Connect; its
    /// own connection opens when it is focused.
    pub fn release_hold(&mut self, cx: &mut Context<Self>) {
        if self.held {
            self.held = false;
            // The user chose Connect and gave the password: open now.
            if std::mem::take(&mut self.open_on_release) {
                self.ensure_open(cx);
            }
            cx.emit(TerminalEvent::StateChanged);
            cx.notify();
        }
    }

    /// The password dialog Connect opened was closed without connecting
    /// (Cancel, Esc): Connect is forgotten, so the terminal waits for focus
    /// or Connect again instead of opening when the connection later
    /// connects some other way.
    pub fn forget_connect_choice(&mut self) {
        self.open_on_release = false;
    }

    /// Whether the held terminal's connection waits for its password: its
    /// Connect asks for it first.
    pub(crate) fn held_for_password(&self, cx: &App) -> bool {
        self.held && jnana_connections::password_prompt::needs_password(self.connection, cx)
    }

    /// Connect, on a held terminal. One whose connection needs its password
    /// asks for it and stays held: the connection connecting releases it
    /// (`release_hold`), and its own connection opens then.
    pub fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.held_for_password(cx) {
            self.open_on_release = true;
            cx.emit(TerminalEvent::EnterPassword { connection: self.connection });
            return;
        }
        self.held = false;
        self.focus_prompt(window, cx);
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // The terminal's own connection
    // -----------------------------------------------------------------------

    /// The terminal's session, while it is open.
    pub fn session(&self) -> Option<&Arc<UserSession>> {
        match &self.link {
            Link::Open { session, .. } => Some(&**session),
            _ => None,
        }
    }

    /// Whether the terminal's session was found lost (the server ended
    /// it, the network dropped): it is kept (its pid, what it held) but
    /// isn't open; nothing runs on it.
    pub fn session_lost(&self) -> bool {
        matches!(&self.link, Link::Open { session, .. } if session.snapshot().link == jnana_db::Link::Lost)
    }

    /// When the terminal's session was lost, while it is lost (board CS:
    /// the status bar's "Terminal 1: Session lost · 1 min ago"); None once
    /// it is open again, reopened or closed. Stamped by the registry event
    /// that reports the loss, whether or not the tab is on screen.
    pub fn lost_since(&self) -> Option<Instant> {
        if !self.session_lost() {
            self.lost_since.set(None);
            return None;
        }
        let since = self.lost_since.get().unwrap_or_else(Instant::now);
        self.lost_since.set(Some(since));
        Some(since)
    }

    /// Whether the terminal's session is being reconnected (by the
    /// connection's reconnect of its lost sessions): not Connected until
    /// it is back (board CS, row 7).
    pub fn session_reconnecting(&self) -> bool {
        matches!(&self.link, Link::Open { session, .. } if session.snapshot().link == jnana_db::Link::Reconnecting)
    }

    /// Where the terminal's own connection is, for the app and tests.
    /// `session().is_some()` is not "connected": a lost session is still
    /// there. Use this.
    pub fn link_state(&self) -> LinkState {
        #[cfg(feature = "test-support")]
        if let Some(forced) = &self.forced_link {
            return forced.clone();
        }
        #[cfg(feature = "test-support")]
        if self.simulated.is_some() {
            return LinkState::Open;
        }
        let reconnecting = self.session_reconnecting();
        if !reconnecting {
            self.reconnecting_since.set(None);
        }
        // Keeps lost_since with the session (set when first seen lost).
        self.lost_since();
        match &self.link {
            Link::Open { .. } if self.session_lost() => LinkState::Lost,
            // Board CS row 7: its session is being reconnected; never Open
            // (agents hear "reconnecting").
            Link::Open { .. } if reconnecting => {
                let since = self.reconnecting_since.get().unwrap_or_else(Instant::now);
                self.reconnecting_since.set(Some(since));
                LinkState::Connecting { since }
            }
            Link::Open { .. } => LinkState::Open,
            Link::Waiting | Link::Opening(_) => LinkState::Connecting { since: self.connect_since.unwrap_or_else(Instant::now) },
            Link::Closed => LinkState::Closed,
            Link::Failed(m) => LinkState::Failed(m.clone()),
        }
    }

    /// Headless tests: `link_state()` answers `state` while it is Some
    /// (ahead of a simulated run's Open). It changes nothing else.
    #[cfg(feature = "test-support")]
    pub fn force_link_state_for_test(&mut self, state: Option<LinkState>) {
        self.forced_link = state;
    }

    /// Its key in the registry ("T1" on the connection).
    pub fn session_key(&self) -> Option<SessionKey> {
        self.session().map(|s| SessionKey::new(self.connection, s.id))
    }

    /// Whether the terminal's connection is opening (or waits for its
    /// connection to connect first).
    pub fn is_opening(&self) -> bool {
        matches!(self.link, Link::Waiting | Link::Opening(_))
    }

    /// The muted line under the connecting state while the connection
    /// waits for the saved passwords from the keychain
    /// ([`jnana_connections::KEYCHAIN_WAIT`]). The registry clears the wait
    /// before its next status change, which redraws the tab without it.
    pub fn keychain_wait(&self, cx: &App) -> Option<&'static str> {
        let waits = ConnectionRegistry::global(cx).read(cx).waits_for_keychain(self.connection);
        keychain_line(waits, self.session().is_some(), self.held)
    }

    /// Why the terminal's connection didn't open.
    pub fn open_error(&self) -> Option<&str> {
        match &self.link {
            Link::Failed(m) => Some(m),
            _ => None,
        }
    }

    /// Opens the terminal's connection when it isn't open or opening:
    /// connects the connection first when it isn't connected.
    fn ensure_open(&mut self, cx: &mut Context<Self>) {
        if self.held || !matches!(self.link, Link::Closed | Link::Waiting) {
            return;
        }
        #[cfg(feature = "test-support")]
        if self.simulated.is_some() {
            return;
        }
        // Agent truth (18 Dec): one clock per connect attempt. A run
        // waiting for the connection calls this every poll; only an attempt
        // that starts here (from Closed) starts the clock, so
        // CONNECT_TIMEOUT ends the wait (it restarted every 50 ms, and a
        // run waited with no end).
        let fresh = matches!(self.link, Link::Closed);
        if fresh {
            self.connect_timed_out = false;
        }
        let registry = ConnectionRegistry::global(cx);
        let Some(conn) = registry.read(cx).connection(self.connection) else {
            if matches!(registry.read(cx).status(self.connection), ConnStatus::Idle | ConnStatus::Failed(_)) {
                let id = self.connection;
                registry.update(cx, |r, cx| r.connect(id, cx));
            }
            self.link = Link::Waiting;
            self.watch_connect(fresh, cx);
            if fresh {
                cx.notify();
            }
            return;
        };
        let who = jnana_connections::borrower(cx.entity_id());
        let defaults = self.session_defaults();
        let target = registry.read(cx).profile(self.connection).map(|p| format!("{}:{}/{}", p.host, p.port, p.database)).unwrap_or_default();
        let agent = self.agent.clone();
        // Its rows carry the agent's registered name (Qa31Bot) from the
        // first, not its program's.
        let display = self.identity.agent.as_ref().map(|i| i.name.to_string());
        let open = jnana_ui::on_tokio(cx, async move { conn.open_terminal_for(who, &defaults, agent, display.as_deref()).await });
        let task = cx.spawn(async move |this, cx| {
            let opened = open.await;
            _ = this.update(cx, |this, cx| {
                match opened {
                    Ok(session) => {
                        let info = session.server_info();
                        this.console.set_server_version(&info.version);
                        // Oracle's _USER and _CONNECT_IDENTIFIER ("Set by
                        // Jnana" in the settings).
                        this.console.set_session_names(&info.current_user, &target);
                        this.link = Link::Open { session, seen: false };
                        this.link_opened();
                    }
                    Err(e) => this.fail_link(e.to_string()),
                }
                cx.emit(TerminalEvent::StateChanged);
                cx.notify();
            });
        });
        self.link = Link::Opening(task);
        self.watch_connect(fresh, cx);
        cx.notify();
    }

    /// Starts the clock on a connect when `fresh` (or none runs) and the
    /// watch over it: a connection that is connected while the terminal
    /// still waits opens the terminal (a missed status event), and a
    /// connect past [`CONNECT_TIMEOUT`] fails with its reason, so a run
    /// waiting on it ends and focus, a run or `open_now` tries again.
    /// Waiting, then opening, is one attempt on one clock.
    fn watch_connect(&mut self, fresh: bool, cx: &mut Context<Self>) {
        if fresh || self.connect_since.is_none() {
            self.connect_since = Some(Instant::now());
        }
        if self.connect_watch.is_some() {
            return;
        }
        self.connect_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CONNECT_TICK).await;
                let go_on = this.update(cx, |t, cx| t.check_connect(cx)).unwrap_or(false);
                if !go_on {
                    break;
                }
            }
            _ = this.update(cx, |t, _| t.connect_watch = None);
        }));
    }

    /// One look at a connect in progress; whether to keep watching.
    fn check_connect(&mut self, cx: &mut Context<Self>) -> bool {
        let waiting = matches!(self.link, Link::Waiting);
        if !waiting && !matches!(self.link, Link::Opening(_)) {
            self.connect_since = None;
            return false;
        }
        let (keychain, connected, registry_connecting) = {
            let registry = ConnectionRegistry::global(cx).read(cx);
            (registry.waits_for_keychain(self.connection), registry.connection(self.connection).is_some(), registry.status(self.connection) == ConnStatus::Connecting)
        };
        // QA Run 12 (3): one deadline. While the connection itself is
        // connecting, its own connect (and its timeout) decides: the
        // terminal fails when it fails (on_registry), so the switcher, the
        // status bar and the terminal change together. The terminal's own
        // clock covers only opening its own session.
        if waiting && registry_connecting {
            self.connect_since = Some(Instant::now());
            return true;
        }
        // The keychain prompt waits for the user: no deadline until it's
        // answered.
        if keychain {
            self.connect_since = Some(Instant::now());
            return true;
        }
        if waiting && connected {
            self.ensure_open(cx);
            return true;
        }
        let since = *self.connect_since.get_or_insert_with(Instant::now);
        if since.elapsed() < CONNECT_TIMEOUT {
            return true;
        }
        let name = self.connection_name(cx);
        let message = connect_timeout_text(&name, waiting, CONNECT_TIMEOUT);
        log::warn!("terminal on {name}: {message}");
        // Dropping the opening task drops its result too (a session that
        // opens late is closed).
        self.fail_link(message);
        self.connect_since = None;
        // A run waiting on it ends now, saying so (run_session).
        self.connect_timed_out = true;
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
        false
    }

    /// What the terminal's session is set up with when it opens: the
    /// defaults it started with, and its NLS formats as they are now (a
    /// restored terminal keeps a typed ALTER SESSION SET NLS_…).
    fn session_defaults(&self) -> ConsoleDefaults {
        let mut defaults = self.console.defaults().clone();
        let settings = self.console.settings();
        if !settings.nls_date_format.is_empty() {
            defaults.nls_date_format = settings.nls_date_format.clone();
        }
        if !settings.nls_timestamp_format.is_empty() {
            defaults.nls_timestamp_format = settings.nls_timestamp_format.clone();
        }
        defaults
    }

    /// Closes the terminal's connection (rolling back an open transaction):
    /// the tab is closing. The saved blocks are forgotten too unless `keep`.
    pub fn close(&mut self, keep: bool, cx: &mut Context<Self>) {
        if let Some(r) = self.running.take() {
            drop(r);
        }
        self.link = Link::Closed;
        self.held = true;
        if keep {
            // Closing (the window, the app): written before it goes.
            self.write_saved(true, cx);
        } else {
            self.forget(cx);
        }
    }

    fn on_registry(&mut self, e: &RegistryEvent, cx: &mut Context<Self>) {
        let mine = match e {
            RegistryEvent::StatusChanged(id) | RegistryEvent::SessionsChanged(id) | RegistryEvent::SessionSchemaChanged(id) => {
                *id == self.connection
            }
            RegistryEvent::TxnChanged(key) | RegistryEvent::TxnEnded(key, _) => key.connection == self.connection,
            _ => false,
        };
        if !mine {
            return;
        }
        // Board CS6: the time of the loss itself, stamped by the event that
        // carries it (shown or not), never when the header next draws.
        self.lost_since();
        // Phase 23: the session ended with its COMMIT on the wire, so the
        // transaction may or may not be committed. It is gone from the
        // session, but its blocks get no ending: never "Committed" nor
        // "Rolled back". Showing "outcome unknown" is a later phase
        // (docs/PHASE23.md, Deferred).
        if let RegistryEvent::TxnEnded(key, ending) = e
            && Some(*key) == self.session_key()
        {
            self.console.txn_ended();
            // Every block of the transaction keeps how it ended: the rail
            // and each write say saved or rolled back, and by whom. An
            // unknown outcome marks no ending (see above).
            let marks = match ending {
                jnana_connections::TxnEnding::Committed(_) => Some((true, false)),
                jnana_connections::TxnEnding::RolledBack { cause, .. } => Some((false, *cause != jnana_db::RollbackCause::User)),
                jnana_connections::TxnEnding::Unknown { .. } => None,
            };
            if let Some((committed, auto)) = marks {
                self.mark_txn_end(ending, committed, auto, cx);
            }
            self.txn_block = None;
        }
        // The registry can learn of the transaction after the block ends.
        if let RegistryEvent::TxnChanged(key) = e
            && Some(*key) == self.session_key()
            && self.txn_block.is_none()
            && self.txn(cx).is_some()
        {
            self.txn_block = self.blocks.last().map(|b| b.id);
        }
        self.after_registry(cx);
    }

    /// Marks the ended transaction's blocks with how it ended (`committed`;
    /// `auto`: not by the user), by whom, and after an automatic rollback
    /// the visible line where the Commit bar was.
    fn mark_txn_end(&mut self, ending: &jnana_connections::TxnEnding, committed: bool, auto: bool, cx: &mut Context<Self>) {
        {
            let span = block::txn_span(&self.blocks);
            let by = if auto {
                None
            } else {
                // Jnana's automatic COMMIT for the agent credits Jnana.
                // Phase 19 (live QA, 13 Dec): the COMMIT Jnana added after
                // an allowed write credits Jnana and your Allow, and an agent
                // is named as the margin names it (Qa19Bot, not its client).
                let added_commit = |b: &Block| b.agent.as_ref().is_some_and(|a| a.added.iter().any(|s| collab::sql_key(s) == collab::sql_key("COMMIT;")));
                // Run 7 (B2): its registered name, never "the agent".
                let some_agent = self.held_write_agent();
                let agent_of = |b: &Block| b.agent.as_ref().map(|a| self.shown_agent_name(&a.name)).unwrap_or_else(|| some_agent.clone());
                self.blocks.last().map(|b| match b.run_by {
                    _ if b.sent_by().is_some() => b.sent_by().map(str::to_string).unwrap_or_default(),
                    // Phase 19 (canvas P8, P25): Jnana commits an agent's
                    // write only under the agent's Autocommit, and says so
                    // (the same source as its COMMIT line's comment).
                    block::RunBy::Agent if committed && added_commit(b) => {
                        let agent = agent_of(b);
                        match b.agent.as_ref().and_then(|a| a.autocommit) {
                            Some(true) => block::autocommit_end_by(&agent),
                            _ => format!("Jnana, for {agent}"),
                        }
                    }
                    block::RunBy::Agent => agent_of(b),
                    block::RunBy::Jnana => "Jnana".into(),
                    block::RunBy::You | block::RunBy::Assisted => "you".into(),
                })
            };
            let end = block::TxnEnd { committed, at: chrono::Local::now().format("%H:%M").to_string(), by };
            for b in &mut self.blocks[span] {
                b.txn_end = Some(end.clone());
            }
            self.save(cx);
            // Rolled back without the user (auto rollback, a lost session,
            // the server): a visible line where the Commit bar was, never a
            // bar that just goes.
            if let jnana_connections::TxnEnding::RolledBack { cause, statements, rows_changed, .. } = ending
                && *cause != jnana_db::RollbackCause::User
            {
                let limit = ConnectionRegistry::global(cx).read(cx).profile(self.connection).and_then(|p| p.auto_rollback);
                let after = self.txn_block.and_then(|b| self.blocks.iter().rev().find(|x| x.id >= b)).or(self.blocks.last()).map(|b| b.id);
                let at = chrono::Local::now().format("%H:%M").to_string();
                self.memory.note_auto_rolled_back(after, *cause, *statements, *rows_changed, limit, &at);
                // Canvas TX4: after one write of yours, Jnana's ROLLBACK
                // joins its block (the note above then isn't drawn again).
                if self.collab.held_write.is_none() && self.commit_waiter.is_none() {
                    let note = format!("rolled back by Jnana · {} · {}", last_agent::auto_rollback_why(*cause, limit), chrono::Local::now().format("%H:%M:%S"));
                    let out = self.client_lines_for("ROLLBACK");
                    if let Some((joined, folded)) = block::join_jnana_rollback(&mut self.blocks, &note, out, self.engine) {
                        self.refer_to(joined, &folded.into_iter().collect::<Vec<_>>());
                    }
                }
                self.commit_waiter = None;
                self.save(cx);
                cx.notify();
            }
        }
    }

    /// The rest of a registry event of its connection: the link follows
    /// the connection's status.
    fn after_registry(&mut self, cx: &mut Context<Self>) {
        let (status, known) = {
            let registry = ConnectionRegistry::global(cx).read(cx);
            (registry.status(self.connection), self.session_key().is_some_and(|k| registry.snapshot(k).is_some()))
        };
        if matches!(self.link, Link::Waiting) {
            match status {
                // Connected: open the terminal's own connection now.
                ConnStatus::Connected => self.ensure_open(cx),
                ConnStatus::Failed(m) => {
                    // The connection's own connect ended it (its deadline,
                    // or its error): a run waiting on it ends now, saying so.
                    self.fail_link(m);
                    self.connect_timed_out = true;
                }
                _ => {}
            }
        } else if matches!(self.link, Link::Failed(_)) && status == ConnStatus::Connected {
            // Connected elsewhere (the sidebar, Enter password…): this
            // terminal opens again, and says so.
            self.connection_back(cx);
        } else if matches!(self.link, Link::Failed(_)) && status == ConnStatus::Connecting && self.session().is_none() {
            // Board CS4 (QA Run 12 continued, defect 5): its connection
            // started a new connect (the switcher, a focus, ⌃⌘N, another
            // tab): this terminal waits on that attempt, so it, the
            // switcher and the status bar all say Connecting… together, and
            // all end together when the attempt does.
            self.link = Link::Closed;
            self.offline.retrying_from_focus();
            self.ensure_open(cx);
        } else if let Link::Open { seen, .. } = &mut self.link {
            if known {
                *seen = true;
            }
            // The connection was closed, or the server ended the session:
            // drop it; focusing the tab opens a new one.
            let gone = matches!(status, ConnStatus::Idle | ConnStatus::Failed(_)) || (*seen && !known);
            if gone {
                self.link = Link::Closed;
                self.console.txn_ended();
            }
        }
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
    }

    /// The server's id of the terminal's session ("30112").
    pub fn pid(&self, cx: &App) -> Option<String> {
        let key = self.session_key()?;
        let registry = ConnectionRegistry::global(cx).read(cx);
        let id = registry.server_info(key).map(|i| i.session_id.clone()).filter(|s| !s.is_empty());
        id.or_else(|| self.session().map(|s| s.server_info().session_id).filter(|s| !s.is_empty()))
    }

    /// The server details of the terminal's session (version, database,
    /// schema, user), else the connection's first session's. The session's
    /// own first: it is current after `USE` or `SET search_path`.
    pub fn server_info(&self, cx: &App) -> Option<jnana_db::ServerInfo> {
        let registry = ConnectionRegistry::global(cx).read(cx);
        if let Some(s) = self.session() {
            return Some(s.server_info());
        }
        if let Some(key) = self.session_key() {
            return registry.server_info(key).cloned();
        }
        registry.primary(self.connection).and_then(|k| registry.server_info(k).cloned())
    }

    /// The open transaction on the terminal's session.
    pub fn txn(&self, cx: &App) -> Option<TxnSummary> {
        let key = self.session_key()?;
        let (writes, uncounted, rows, first_write, opened_at) = {
            let txn = ConnectionRegistry::global(cx).read(cx).txn(key)?;
            (txn.writes.len(), txn.uncounted(), txn.rows_changed, txn.writes.get(0), txn.opened_at)
        };
        Some(TxnSummary { writes, uncounted, rows, first_write, pid: self.pid(cx), opened_at })
    }

    pub fn txn_shown(&self, cx: &App) -> TxnShown {
        match self.txn(cx) {
            Some(_) if self.console.txn_failed() => TxnShown::Failed,
            Some(t) => TxnShown::Open { writes: t.writes, uncounted: t.uncounted },
            None => TxnShown::Idle,
        }
    }

    pub fn is_production(&self, cx: &App) -> bool {
        ConnectionRegistry::global(cx).read(cx).profile(self.connection).is_some_and(is_production)
    }

    fn connection_name(&self, cx: &App) -> String {
        ConnectionRegistry::global(cx).read(cx).profile(self.connection).map(|p| p.display_name()).unwrap_or_else(|| "the server".into())
    }

    /// What the prompt shows besides the console's own state.
    fn prompt_state(&self, cx: &App) -> PromptState {
        let registry = ConnectionRegistry::global(cx).read(cx);
        let profile = registry.profile(self.connection);
        let info = self.server_info(cx);
        let database = info.as_ref().map(|i| i.current_database.clone()).filter(|d| !d.is_empty());
        let database = database.or_else(|| profile.map(|p| p.database.clone()).filter(|d| !d.is_empty()));
        let user = info.as_ref().map(|i| i.current_user.clone()).filter(|u| !u.is_empty());
        let user = user.or_else(|| profile.map(|p| p.user.clone())).unwrap_or_default();
        PromptState { database, user, in_txn: self.txn(cx).is_some(), superuser: false }
    }

    /// Who and where the prompt stands now, for its pills (variant D): the
    /// session's user, database and (when not the default) schema.
    /// Whether the terminal's session commits each statement by itself:
    /// its connection's Autocommit is ticked (Confirm commits off, and not
    /// Production).
    pub fn session_autocommits(&self, cx: &App) -> bool {
        ConnectionRegistry::global(cx).read(cx).profile(self.connection).is_some_and(|p| !p.confirms_commits())
    }

    pub fn block_at(&self, cx: &App) -> BlockAt {
        let state = self.prompt_state(cx);
        let schema = self.server_info(cx).map(|i| i.current_schema).unwrap_or_default();
        let user = prompt::user_name(&state.user).to_string();
        #[allow(unused_mut)]
        let mut txn = self.txn_shown(cx);
        #[cfg(feature = "test-support")]
        if self.simulated_txn_open {
            txn = TxnShown::Open { writes: 1, uncounted: false };
        }
        BlockAt {
            schema: prompt::shown_schema(self.engine, &user, &schema),
            user,
            database: state.database.unwrap_or_default(),
            txn,
        }
    }

    /// What the live prompt's pills say.
    pub fn prompt_where(&self, cx: &App) -> prompt::Where {
        let at = self.block_at(cx);
        self.where_at(&at, cx)
    }

    /// The pills of a prompt at `at`, on this terminal's server.
    pub(crate) fn where_at(&self, at: &BlockAt, cx: &App) -> prompt::Where {
        prompt::Where {
            engine: Some(self.engine),
            version: self.server_info(cx).map(|i| i.version).unwrap_or_default(),
            user: at.user.clone(),
            database: at.database.clone(),
            schema: at.schema.clone(),
            txn: at.txn,
            production: self.is_production(cx),
        }
    }

    /// The live prompt's pills as drawn at the tab's width, after collapse,
    /// with the collapse level and the columns it was measured on
    /// (automation, QA).
    pub fn prompt_pills(&self, cx: &App) -> (Vec<prompt::Pill>, u8, usize) {
        let w = self.prompt_where(cx);
        let level = prompt::collapse_level(&w, self.columns);
        (prompt::pills(&w, level), level, self.columns)
    }

    /// The engine client's prompt now ("nfs=*>"): what files (tee, SPOOL)
    /// get; the terminal draws its own ([`Self::prompt_where`]).
    pub fn native_prompt(&self, cx: &App) -> String {
        self.console.prompt(&self.prompt_state(cx))
    }

    /// The width of the block area in characters, for psql `\x auto`.
    fn set_columns(&mut self, columns: usize) {
        if columns != self.columns && columns > 0 {
            self.columns = columns;
            self.console.set_width(columns);
        }
    }

    // -----------------------------------------------------------------------
    // Input
    // -----------------------------------------------------------------------

    fn set_input(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Text Jnana puts in the prompt gets no suggestions until you type.
        self.clear_suggestions(cx);
        let line = text.split('\n').count().saturating_sub(1);
        let character = text.rsplit('\n').next().map_or(0, |l| l.encode_utf16().count());
        self.editor.update(cx, |e, cx| {
            e.set_value(text.to_string(), window, cx);
            e.set_cursor_position(Position { line: line as u32, character: character as u32 }, window, cx);
        });
        cx.notify();
    }

    fn completion_open(&self, cx: &App) -> bool {
        self.editor.read(cx).completion_menu_state().open
    }

    fn on_submit(&mut self, _: &crate::Submit, window: &mut Window, cx: &mut Context<Self>) {
        if self.completion_open(cx) {
            cx.propagate();
            return;
        }
        // Enter runs what is typed, never a suggestion (phase 13c).
        self.suggest_key(crate::suggest::Key::Enter, window, cx);
        self.clear_suggestions(cx);
        let text = self.input(cx);
        // Not connected (opening, reconnecting, down): SQL doesn't run and
        // stays in the prompt; a line under it says why (client commands
        // such as \q still work). QA Run 12 (1): checked before the
        // statement's completeness, so ↵ on `select 1` while it opens says
        // why instead of becoming a silent newline (canvas "terminal not
        // connected", decision 4).
        if !text.trim().is_empty() && !offline::client_only(&text) && self.hold_submit(cx) {
            return;
        }
        if self.console.completeness(&text) == Completeness::NeedMore {
            self.editor.update(cx, |e, cx| e.insert("\n", window, cx));
            return;
        }
        if self.hold_while_running(&text, cx) {
            return;
        }
        self.submit(&text, window, cx);
    }

    /// QA Run 12 (continued), item 5: ↵ on a complete statement while a
    /// statement runs here never vanishes. It stays in the prompt and one
    /// line under it says who is running what and what to do (the session
    /// runs one statement at a time). Whether it was held.
    fn hold_while_running(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.running.as_ref().map(|r| r.block) else {
            self.busy_note = None;
            return false;
        };
        if text.trim().is_empty() {
            return false;
        }
        let who = self.blocks.iter().find(|b| b.id == id).and_then(|b| b.agent.as_ref()).map(|a| {
            self.identity.agent.as_ref().map(|i| i.name.to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| a.name.clone())
        });
        self.busy_note = Some(offline::busy_text(who.as_deref()));
        cx.notify();
        true
    }

    fn on_new_line(&mut self, _: &crate::NewLine, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| e.insert("\n", window, cx));
    }

    /// ⇥: with the menu open, takes the highlighted item (as ↵ does); else
    /// completes the word at the cursor: one candidate is inserted, several
    /// fill in their common prefix and open the menu. Never inserts spaces.
    fn on_complete(&mut self, _: &crate::Complete, window: &mut Window, cx: &mut Context<Self>) {
        if self.completion_open(cx) {
            window.dispatch_action(Box::new(gpui_kit::component::input::Enter { secondary: false, shift: false }), cx);
            return;
        }
        // SQL: one word of the grey text, or the chosen row (phase 13c).
        // File paths and client commands: today's Tab.
        if self.suggest_key(crate::suggest::Key::Tab, window, cx) {
            return;
        }
        self.complete_at_cursor(window, cx);
    }

    /// Tab's completion at the cursor (see [`Self::on_complete`]).
    pub fn complete_at_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let e = self.editor.read(cx);
            (e.text().to_string(), e.cursor())
        };
        let cursor = cursor.min(text.len());
        let (start, candidates) = crate::complete::candidates(self, &text[..cursor], true, cx);
        let inserts: Vec<String> = candidates.into_iter().map(|c| c.insert).collect();
        let (replace, menu) = match crate::complete::tab_action(&text[start..cursor], &inserts) {
            crate::complete::TabAction::Nothing => return,
            crate::complete::TabAction::Complete(word) => (Some(word), false),
            crate::complete::TabAction::Menu(prefix) => (prefix, true),
        };
        if let Some(word) = replace {
            let new_text = format!("{}{word}{}", &text[..start], &text[cursor..]);
            let at = &new_text[..start + word.len()];
            let line = at.matches('\n').count() as u32;
            let character = at.rsplit('\n').next().map_or(0, |l| l.encode_utf16().count()) as u32;
            self.editor.update(cx, |e, cx| {
                e.set_value(new_text, window, cx);
                e.set_cursor_position(Position { line, character }, window, cx);
            });
        }
        if menu {
            self.editor.update(cx, |e, cx| e.show_completions(window, cx));
        }
        cx.notify();
    }

    /// Runs `text` as typed at the prompt (the prompt is cleared).
    pub fn submit(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if text.trim().is_empty() || self.running.is_some() || self.held {
            return;
        }
        self.busy_note = None;
        // The user may type in an agent's terminal (phase 9); what an ask
        // put in the prompt runs as assisted.
        self.take_ask_for_submit(text);
        // A question still open is left, and says so (it used to vanish
        // with no answer, which the agent's run read as Run anyway).
        self.dismiss_confirm_by(ConfirmBy::OtherRun, cx);
        // ↑ brings back the SQL only; the name stays with the run.
        self.recall.push(&names::strip_names(text));
        self.set_input("", window, cx);
        self.launch(text.trim_end().to_string(), window, cx);
    }

    // -----------------------------------------------------------------------
    // An agent's terminal (docs/AGENTS.md)
    // -----------------------------------------------------------------------

    /// Makes this an agent's terminal, before its session opens.
    /// On a terminal whose session is already open (an agent resuming into
    /// a reopened terminal, 14j), the session can't take the agent's access
    /// (it is fixed when a session opens), so the agent's next run reopens
    /// the session for it first, or is refused while a transaction is open
    /// there (`last_agent::agent_attach`). The agent never runs without
    /// its access.
    pub fn set_agent(&mut self, agent: AgentSession, cx: &mut Context<Self>) {
        self.memory.connected(&agent.name);
        self.pin_agent_autocommit(&agent.name, cx);
        self.agent = Some(agent);
        cx.notify();
    }

    /// Whether block `b` writes (its statements parsed once; Run 9: the
    /// transaction line asked every block every frame).
    pub(crate) fn block_writes(&self, b: &Block) -> bool {
        let key = (b.id, b.statements.len());
        if let Some(w) = self.writes_cache.borrow().get(&key) {
            return *w;
        }
        let w = b.writes(self.engine);
        let mut cache = self.writes_cache.borrow_mut();
        if cache.len() > 4096 {
            cache.clear();
        }
        cache.insert(key, w);
        w
    }

    /// Run 8: an agent's Autocommit mode, once in effect here, is its own:
    /// the connection's default is copied for it the first time it counts
    /// (the agent attaches, its write is asked about or runs), so the
    /// user's tick on the prompt, which changes that default, never flips
    /// it. Only the agent (`set_agent_autocommit`) changes it after.
    pub(crate) fn pin_agent_autocommit(&mut self, agent: &str, cx: &App) {
        if !self.agent_autocommit.contains_key(agent) {
            let mode = self.agent_autocommit(agent, cx);
            self.agent_autocommit.insert(agent.to_string(), mode);
        }
    }

    /// The agent connected now, or the one that last was (`None` for a
    /// terminal no agent used, or once released). Saved with the tab.
    pub fn last_agent(&self) -> Option<LastAgent> {
        self.memory.last.clone()
    }

    /// On reopen: the terminal is the user's ordinary terminal, but
    /// remembers `agent` and shows "{name} · not connected" with Release
    /// (canvas AgentStrip). Called on an agent's live terminal, it only
    /// updates what is remembered (14j's session token).
    pub fn set_last_agent(&mut self, agent: Option<LastAgent>, cx: &mut Context<Self>) {
        self.memory.remember(agent);
        cx.notify();
    }

    /// Whether the agent holds the connection, so the strip offers Release
    /// (14i). The shell clears it after the grace (canvas decision 1) or
    /// with "One agent per connection" off; the strip keeps the name.
    pub fn set_agent_holds(&mut self, holds: bool, cx: &mut Context<Self>) {
        if self.memory.holds != holds {
            self.memory.holds = holds;
            cx.notify();
        }
    }

    /// Release on the strip: forgets the agent. The strip goes,
    /// [`Self::last_agent`] is `None`, the agent's pending line, ask and
    /// approval go, and the terminal is the user's. Emits
    /// [`TerminalEvent::AgentReleased`] so the app drops the agent's hold.
    pub fn release_agent(&mut self, cx: &mut Context<Self>) {
        let had_agent = self.agent.take().is_some();
        let remembered = self.memory.release();
        if !had_agent && !remembered {
            return;
        }
        self.agent_connected = false;
        self.collab.line = None;
        self.collab.ask = None;
        self.collab.approval = None;
        self.identity = identity::Identity::default();
        self.collab.next = None;
        self.collab.mark = RunMark::default();
        cx.emit(TerminalEvent::AgentReleased);
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
    }

    /// The agent waiting for the user's Commit or Roll back on this
    /// terminal's transaction (14a; the app sets it from the agent's
    /// `WaitingCommit` state and clears it with `None`). The Commit bar adds
    /// "{agent} is waiting for your Commit or Roll back".
    pub fn set_commit_waiter(&mut self, agent: Option<SharedString>, cx: &mut Context<Self>) {
        if self.commit_waiter != agent {
            self.commit_waiter = agent;
            cx.notify();
        }
    }

    /// The agent's state chip on the strip, drawn after the strip's text
    /// while the agent is connected (`None`: no chip).
    pub fn set_agent_chip(&mut self, chip: Option<jnana_ui::agent_status::AgentChip>, cx: &mut Context<Self>) {
        if self.agent_chip != chip {
            self.agent_chip = chip;
            cx.notify();
        }
    }

    /// The agent the Commit bar says is waiting, if any.
    pub fn commit_waiter(&self) -> Option<&SharedString> {
        self.commit_waiter.as_ref()
    }

    /// The rolled-back note this terminal shows, if any: why, and the
    /// writes it undid (the app saves it with the tab).
    pub fn rolled_back(&self) -> Option<(RolledBackWhen, usize)> {
        self.memory.rolled_back.as_ref().map(|r| (r.when, r.writes))
    }

    /// The rolled-back note in full: why, the writes and row changes it
    /// undid, when, and its line. For `RolledBackWhen::Automatically`, the
    /// agent's answer and resume say `transaction_lost`.
    pub fn rolled_back_note(&self) -> Option<&RolledBack> {
        self.memory.rolled_back.as_ref()
    }

    /// Whether the agent is connected now (its strip says "is working").
    pub fn agent_connected(&self) -> bool {
        self.agent.is_some() && self.agent_connected
    }

    /// On reopen, when the connection closed (or Jnana quit) with this
    /// terminal's transaction open: one faint line after the last block.
    pub fn note_rolled_back(&mut self, when: RolledBackWhen, writes: usize, cx: &mut Context<Self>) {
        self.memory.note_rolled_back(self.blocks.last().map(|b| b.id), when, writes);
        cx.notify();
    }

    /// For saving: the writes of the transaction open on this terminal's
    /// session now (`None`: none open).
    pub fn open_writes(&self, cx: &App) -> Option<usize> {
        self.txn(cx).map(|t| t.writes)
    }

    /// The agent connected, or left (the agents' hub says).
    pub fn set_agent_connected(&mut self, connected: bool, cx: &mut Context<Self>) {
        self.agent_connected = connected;
        cx.notify();
    }

    /// The agent this terminal was opened for.
    pub fn agent(&self) -> Option<&AgentSession> {
        self.agent.as_ref()
    }

    /// Opens the terminal's connection now (an agent's terminal is not
    /// focused by the user, so it opens without waiting for that).
    /// How long the running block has run, as its running time shows it
    /// (the wall clock since it started); `None` when nothing runs.
    pub fn running_elapsed(&self) -> Option<Duration> {
        self.running.as_ref().map(|r| r.started.elapsed())
    }

    /// What was announced to assistive tech, in order: "Running" at each
    /// start, "Committed · 3.4 s" (its end state and time) at each end.
    pub fn announcements(&self) -> &[String] {
        &self.announced
    }

    /// A connect that failed (or timed out) is tried again: an agent's
    /// `open_terminal` on a dead terminal reconnects it.
    /// Never after a refused password, unless the saved password changed
    /// since (repeated refused sign-ins can lock the account).
    pub fn open_now(&mut self, cx: &mut Context<Self>) {
        if self.offline(cx) == Some(offline::Offline::PasswordRefused) && !self.password_changed_since_refusal() {
            return;
        }
        // A lost session opens again too: the agent asked for its terminal.
        if matches!(self.link, Link::Failed(_)) || self.session_lost() {
            self.drop_lost_or_failed();
            // ER12: a new attempt after a failure reads Reconnecting….
            self.offline.retrying_from_focus();
        }
        self.ensure_open(cx);
    }

    /// Puts `text` in the prompt as if typed, cursor at its end, and focuses
    /// the prompt (the automation driver, debug builds).
    pub fn type_input(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_input(text, window, cx);
        self.focus_prompt(window, cx);
    }

    /// What ↵ does at the prompt: runs a complete input, else starts a new
    /// line (the automation driver, debug builds).
    pub fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input(cx);
        // Not connected (opening, reconnecting, down): SQL doesn't run and
        // stays in the prompt; a line under it says why (client commands
        // such as \q still work). QA Run 12 (1): checked before the
        // statement's completeness, so ↵ on `select 1` while it opens says
        // why instead of becoming a silent newline (canvas "terminal not
        // connected", decision 4).
        if !text.trim().is_empty() && !offline::client_only(&text) && self.hold_submit(cx) {
            return;
        }
        if self.console.completeness(&text) == Completeness::NeedMore {
            self.editor.update(cx, |e, cx| e.insert("\n", window, cx));
            return;
        }
        if self.hold_while_running(&text, cx) {
            return;
        }
        self.submit(&text, window, cx);
    }

    fn on_history_up(&mut self, _: &crate::HistoryUp, window: &mut Window, cx: &mut Context<Self>) {
        // The list opens upward: ↑ chooses from it while it shows.
        if !self.completion_open(cx) && self.suggest_key(crate::suggest::Key::Up, window, cx) {
            return;
        }
        let at_first_line = self.editor.read(cx).cursor_position().line == 0;
        if self.completion_open(cx) || !(self.input(cx).trim().is_empty() || self.recall.is_stepping() && at_first_line) {
            cx.propagate();
            return;
        }
        if let Some(text) = self.recall.older().map(str::to_string) {
            self.set_input(&text, window, cx);
        }
    }

    fn on_history_down(&mut self, _: &crate::HistoryDown, window: &mut Window, cx: &mut Context<Self>) {
        if !self.completion_open(cx) && self.suggest_key(crate::suggest::Key::Down, window, cx) {
            return;
        }
        let text = self.input(cx);
        let last_line = self.editor.read(cx).cursor_position().line as usize >= text.split('\n').count().saturating_sub(1);
        if self.completion_open(cx) || !self.recall.is_stepping() || !last_line {
            cx.propagate();
            return;
        }
        if let Some(text) = self.recall.newer().map(str::to_string) {
            self.set_input(&text, window, cx);
        }
    }

    /// Esc / ⌃C: stop the run; else close what is open; else clear the input.
    fn on_interrupt(&mut self, _: &crate::Interrupt, window: &mut Window, cx: &mut Context<Self>) {
        // Run 8: an Esc that closes something (a menu, the find bar, a
        // rename, a dialog, the write card) closes only that; a run is
        // cancelled only when nothing is open in its tab.
        if self.close_open_surface(window, cx) {
            return;
        }
        if self.running.is_some() {
            self.cancel(cx);
        } else if self.stop_opening(cx) {
            // QA Run 12 (4): Esc while its connection opens (an agent's
            // open_terminal waiting on it): stopped at once, and the
            // agent's wait ends with why.
        } else if !self.completion_open(cx)
            // ⌃C with prompt text selected copies it (below), never dismisses.
            && self.editor.read(cx).selected_text().to_string().is_empty()
            && self.suggest_key(crate::suggest::Key::Escape, window, cx)
        {
            // Unchoose the row, hide the list, then clear the grey text.
        } else if self.cancel_rename(cx) {
            self.focus_prompt(window, cx);
        } else if self.sheet.as_ref().is_some_and(|s| s.confirm.is_some()) {
            // The reset dialog's Cancel (Esc).
            self.cancel_reset(cx);
        } else if self.confirm.is_some() {
            self.dismiss_confirm_by(ConfirmBy::Esc, cx);
        } else if self.awaits_approval() {
            self.answer_approval(false, cx);
        } else if self.collab.ask.is_some() {
            // Board AN7: Esc does nothing on the Run box (there is no
            // Don't run: leaving it is the no).
        } else if self.search.take().is_some() || self.copy_menu.take().is_some() {
            self.focus_prompt(window, cx);
            cx.notify();
        } else if !self.editor.read(cx).selected_text().to_string().is_empty() || self.completion_open(cx) {
            cx.propagate();
        } else if !self.input(cx).is_empty() {
            self.recall.reset();
            self.set_input("", window, cx);
        } else if self.selected.take().is_some() {
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    /// What Esc closes before it may cancel a run: the block's copy menu,
    /// the find bar, a rename, the reset dialog, Jnana's question, the
    /// write card (its Deny). Whether one was open (and is now closed).
    fn close_open_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.copy_menu.take().is_some() || self.search.take().is_some() {
            self.focus_prompt(window, cx);
            cx.notify();
        } else if self.cancel_rename(cx) {
            self.focus_prompt(window, cx);
        } else if self.sheet.as_ref().is_some_and(|s| s.confirm.is_some()) {
            self.cancel_reset(cx);
        } else if self.running.is_some() && self.confirm.is_some() {
            self.dismiss_confirm_by(ConfirmBy::Esc, cx);
        } else if self.running.is_some() && self.awaits_approval() {
            self.answer_approval(false, cx);
        } else {
            return false;
        }
        true
    }

    fn on_clear(&mut self, _: &crate::ClearBlocks, _: &mut Window, cx: &mut Context<Self>) {
        self.clear(cx);
    }

    /// ⌘L: forget the blocks (a running one stays).
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.blocks.retain(Block::is_running);
        self.selected = None;
        self.save(cx);
        cx.notify();
    }

    fn on_prev_block(&mut self, _: &crate::PrevBlock, _: &mut Window, cx: &mut Context<Self>) {
        self.step_block(true, cx);
    }

    fn on_next_block(&mut self, _: &crate::NextBlock, _: &mut Window, cx: &mut Context<Self>) {
        self.step_block(false, cx);
    }

    pub fn step_block(&mut self, up: bool, cx: &mut Context<Self>) {
        self.selected = block::step_selection(self.selected, self.blocks.len(), up);
        match self.selected {
            // ⌘↓ onto the last block also brings the prompt under it into
            // view (phase 18, 13).
            Some(ix) if !up && ix + 1 == self.blocks.len() => self.reveal_foot(),
            Some(ix) => self.aim_at_block(ix),
            None => {}
        }
        cx.notify();
    }

    /// Block `id`'s result surface's sideways scroll (kept across frames).
    pub(crate) fn result_scroll(&self, id: u64) -> ScrollHandle {
        self.result_scrolls.borrow_mut().entry(id).or_default().clone()
    }

    /// Scrolls block `ix` into view; this frame doesn't pull the view back
    /// to the foot (see [`Self::keep_at_foot`]).
    pub(crate) fn aim_at_block(&mut self, ix: usize) {
        self.scroll_aimed = true;
        self.scroll.scroll_to_item(ix + view::FIRST_BLOCK_ITEM);
    }

    /// Phase 18 QA D1, D2: a view that ended the last frame at the foot
    /// stays there while what is below grows, whenever it grows (a card,
    /// the aborted bar, a code run's output that lands a frame later). The
    /// test uses the last frame's position, before anything was appended,
    /// and the scroll itself happens in this frame's prepaint, after
    /// layout. A block scrolled to on purpose wins for its frame.
    pub(crate) fn keep_at_foot(&mut self, rem: Pixels) {
        if std::mem::take(&mut self.scroll_aimed) {
            return;
        }
        if follows(self.scroll.offset().y, self.scroll.max_offset().y, gpui_kit::rems(0.1333).to_pixels(rem)) {
            self.scroll.scroll_to_bottom();
        }
    }

    pub fn select_block(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        self.selected = ix.filter(|i| *i < self.blocks.len());
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Copy, Open in grid, Show history
    // -----------------------------------------------------------------------

    fn on_copy_block(&mut self, _: &crate::CopyBlock, window: &mut Window, cx: &mut Context<Self>) {
        let has_text_selection = !self.editor.read(cx).selected_text().to_string().is_empty();
        match self.selected {
            // Phase 19: a block with a result copies it at once in the
            // chosen format, as the result's ⎘ does.
            Some(ix) if !has_text_selection && self.blocks.get(ix).is_some_and(Block::has_result) => self.copy_result(ix, cx),
            Some(ix) if !has_text_selection => self.open_copy_menu(ix, None, window, cx),
            _ => cx.propagate(),
        }
    }

    /// Copies part of block `ix`; a result format is remembered.
    pub fn copy(&mut self, ix: usize, part: CopyPart, cx: &mut Context<Self>) {
        let Some(block) = self.blocks.get(ix) else { return };
        if let CopyPart::Result(f) | CopyPart::Both(f) = part {
            self.copy_format = f;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(block.copy_with(part, self.copy_header)));
        self.copy_menu = None;
        cx.notify();
    }

    /// The result's ⎘ (phase 19): copies block `ix`'s result in the chosen
    /// format; the button says "Copied as TSV" for 1.5 s.
    pub fn copy_result(&mut self, ix: usize, cx: &mut Context<Self>) {
        let format = self.copy_format;
        self.copy(ix, CopyPart::Result(format), cx);
        let Some(id) = self.blocks.get(ix).map(|b| b.id) else { return };
        self.copied = Some((id, std::time::Instant::now(), format));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            _ = this.update(cx, |t, cx| {
                if t.copied.is_some_and(|(b, at, _)| b == id && at.elapsed() >= COPIED_FOR) {
                    t.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The format the result's ⎘ copies in; Include header row.
    pub fn set_copy_format(&mut self, format: CopyFormat, cx: &mut Context<Self>) {
        self.copy_format = format;
        cx.notify();
    }

    pub fn copy_header(&self) -> bool {
        self.copy_header
    }

    pub fn toggle_copy_header(&mut self, cx: &mut Context<Self>) {
        self.copy_header = !self.copy_header;
        cx.notify();
    }

    /// Block `id`'s result was just copied: in which format.
    pub fn just_copied(&self, id: u64) -> Option<CopyFormat> {
        self.copied.filter(|(b, at, _)| *b == id && at.elapsed() < COPIED_FOR).map(|(.., f)| f)
    }

    pub fn copy_format(&self) -> CopyFormat {
        self.copy_format
    }

    /// Open in grid: the block's last statement in a query tab.
    pub fn open_in_grid(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(sql) = self.blocks.get(ix).and_then(|b| b.statements.last().cloned()) else { return };
        self.copy_menu = None;
        cx.emit(TerminalEvent::OpenInGrid { connection: self.connection, sql });
    }

    // -----------------------------------------------------------------------
    // ⌃R
    // -----------------------------------------------------------------------

    fn on_search_history(&mut self, _: &crate::SearchHistory, window: &mut Window, cx: &mut Context<Self>) {
        self.open_search(window, cx);
    }

    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((search, _)) = &self.search {
            search.update(cx, |s, cx| s.focus(window, cx));
            return;
        }
        let initial = self.input(cx);
        let connection = self.connection;
        let kinds = self.shows_run_kinds().then(|| (self.kinds_by_input(), self.agent_name().unwrap_or("Agent").to_string()));
        // This terminal's names first (they are the newest), History's under them.
        let names: HashMap<String, BlockName> = self.blocks.iter().filter_map(|b| Some((sql_key(b.statements.last()?), b.name.clone()?))).collect();
        let search = cx.new(|cx| HistorySearch::new(connection, initial.trim(), kinds, names, window, cx));
        let sub = cx.subscribe_in(&search, window, |this, _, e: &SearchEvent, window, cx| {
            this.search = None;
            match e {
                SearchEvent::Put(sql) => this.set_input(&names::strip_names(sql), window, cx),
                SearchEvent::Run(sql) => {
                    let sql = sql.clone();
                    this.focus_prompt(window, cx);
                    this.submit(&sql, window, cx);
                }
                SearchEvent::Close => {}
            }
            this.focus_prompt(window, cx);
            cx.notify();
        });
        search.update(cx, |s, cx| s.focus(window, cx));
        self.search = Some((search, sub));
        cx.notify();
    }

    pub fn search(&self) -> Option<&Entity<HistorySearch>> {
        self.search.as_ref().map(|(s, _)| s)
    }

    // -----------------------------------------------------------------------
    // Commit gate and confirmations
    // -----------------------------------------------------------------------

    /// Commit or Roll back the open transaction (the gate's buttons).
    pub fn end_transaction(&mut self, commit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let was_running = self.running.is_some();
        self.submit(if commit { "COMMIT;" } else { "ROLLBACK;" }, window, cx);
        // Its block may join the write's (canvas P12): said as the bar's.
        if !was_running && self.running.is_some() {
            self.end_by_bar = Some(commit);
        }
    }

    /// Canvas P12–P14: the block `id` that just ended your one-write
    /// transaction (COMMIT or ROLLBACK, typed or the bar's) joins the
    /// write's block, with its BEGIN when you typed one. Also while an
    /// agent waits on it (live check: the waiting bar's Roll back made a
    /// block of its own): the bar shows only then, so its buttons always
    /// end a transaction an agent waits on.
    fn join_txn_end(&mut self, id: u64, by_bar: Option<bool>, cx: &mut Context<Self>) {
        if self.blocks.last().map(|b| b.id) != Some(id) {
            return;
        }
        let now = chrono::Local::now().format("%H:%M:%S").to_string();
        // An agent's own COMMIT or ROLLBACK (canvas P14): sent by it.
        let agent = self.blocks.last().filter(|b| b.run_by == block::RunBy::Agent).and_then(|b| b.agent.as_ref()).map(|a| self.block_agent_shown(a));
        let note = end_note(agent.as_deref(), by_bar, &now);
        let end_ix = self.blocks.len() - 1;
        if let Some((joined, folded)) = block::join_txn_end(&mut self.blocks, end_ix, &note, self.engine) {
            self.refer_to(joined, &folded);
            self.save(cx);
        }
    }

    /// After blocks `folded` joined block `joined`: what pointed at them
    /// points at it (the gate's block, the answers and notes after them);
    /// the selection goes.
    fn refer_to(&mut self, joined: u64, folded: &[u64]) {
        let moved = |id: &mut u64| {
            if folded.contains(id) {
                *id = joined;
            }
        };
        if let Some(id) = self.txn_block.as_mut() {
            moved(id);
        }
        for (after, _) in &mut self.collab.answers {
            if let Some(id) = after.as_mut() {
                moved(id);
            }
        }
        if let Some(id) = self.memory.rolled_back.as_mut().and_then(|r| r.after.as_mut()) {
            moved(id);
        }
        self.selected = None;
    }

    /// The agent's stop (or its dry run's undo) leaves the question: not run.
    pub fn dismiss_confirm(&mut self, cx: &mut Context<Self>) {
        self.dismiss_confirm_by(ConfirmBy::Agent, cx);
    }

    /// Leaves the question (Esc, Cancel, another run): its statement is not
    /// run, and the block says how it was answered.
    pub fn dismiss_confirm_by(&mut self, by: ConfirmBy, cx: &mut Context<Self>) {
        if let Some(c) = self.confirm.take() {
            self.last_confirm = Some((c.block, ConfirmAnswer::Esc, by));
            if let Some(b) = self.block_mut(c.block) {
                b.lines.retain(|l| !(l.kind == LineKind::Muted && l.text == RUN_ANYWAY_HINT));
                b.lines.push(Line::muted(by.line(ConfirmAnswer::Esc)));
                // QA pass 2: the question was answered by cancelling it, so
                // the block says Cancelled, not Refused (Jnana refused
                // nothing; it asked).
                if b.mark == Mark::Refused {
                    b.mark = Mark::Cancelled;
                }
                self.save(cx);
            }
        }
        cx.notify();
    }

    /// Jnana's question waiting for the user, if one does: its block, the
    /// statement it asks about, and the statements after it that were not
    /// run (neither answer runs them).
    pub fn pending_confirm(&self) -> Option<(u64, String, Vec<String>)> {
        let c = self.confirm.as_ref()?;
        let statement = match &c.queued.step {
            Step::Sql { text, .. } => text.clone(),
            _ => String::new(),
        };
        Some((c.block, statement, c.not_run.clone()))
    }

    /// The open question's buttons in the screen's words ("Run anyway or
    /// Cancel"), for an agent told what waits; `None` when none is open.
    pub fn confirm_buttons(&self) -> Option<String> {
        self.confirm.as_ref().map(|_| format!("{CONFIRM_RUN} or {CONFIRM_CANCEL}"))
    }

    /// How the question on block `block` was answered, once it was.
    pub fn confirm_answer(&self, block: u64) -> Option<ConfirmAnswer> {
        self.last_confirm.filter(|(b, ..)| *b == block).map(|(_, a, _)| a)
    }

    /// How the question on block `block` was answered (a click, a key, Esc,
    /// another run, the agent's stop), once it was.
    pub fn confirm_by(&self, block: u64) -> Option<ConfirmBy> {
        self.last_confirm.filter(|(b, ..)| *b == block).map(|(.., by)| by)
    }

    /// Whether a block since the open transaction began starts it on
    /// purpose (BEGIN, START TRANSACTION): such a transaction never commits
    /// by itself.
    pub fn began_txn(&self) -> bool {
        let Some(from) = self.txn_block else { return false };
        self.blocks.iter().filter(|b| b.id >= from).flat_map(|b| b.statements.iter()).any(|s| begins_txn(s))
    }

    /// Whose writes the open transaction holds, from the blocks since it
    /// opened: (the agent's, by its name; yours). Dry runs (rolled back)
    /// don't count.
    pub fn txn_writers(&self) -> (Option<String>, bool) {
        let Some(from) = self.txn_block else { return (None, false) };
        writers(self.blocks.iter().filter(|b| b.id >= from), self.engine)
    }

    /// The agent whose own transaction is open here: it began it on
    /// purpose (its BEGIN / START TRANSACTION), or its write opened it with
    /// its Autocommit off, and you wrote nothing in it. The user's decision
    /// (13 Dec): it is the agent's to end, Confirm commits or not: no
    /// Commit bar for it, its COMMIT or ROLLBACK runs.
    pub fn agent_own_txn(&self) -> Option<String> {
        let from = self.txn_block?;
        agent_began(self.blocks.iter().filter(|b| b.id >= from), self.engine)
    }

    /// Agent `agent`'s Autocommit mode in this terminal (phase 19): the
    /// one it set, else the connection's (Autocommit ticked, that is
    /// Confirm commits off). Never the user's runs' mode.
    pub fn agent_autocommit(&self, agent: &str, cx: &App) -> bool {
        let confirms = ConnectionRegistry::global(cx).read(cx).profile(self.connection).is_some_and(|p| p.confirms_commits());
        autocommit_of(&self.agent_autocommit, agent, confirms)
    }

    /// The terminal's own agent's Autocommit mode, for its strip and its
    /// answers; `None` without one.
    pub fn own_agent_autocommit(&self, cx: &App) -> Option<bool> {
        self.agent.as_ref().map(|a| self.agent_autocommit(&a.name, cx))
    }

    /// The agent sets its Autocommit mode here, from its next statement.
    /// Refused (`Err`, the reason) while its own transaction is open: it
    /// ends that first. The connection's setting and the user's prompt
    /// checkbox are never changed.
    pub fn set_agent_autocommit(&mut self, agent: &str, on: bool, cx: &mut Context<Self>) -> Result<(), String> {
        if let Some(why) = autocommit_refusal(self.agent_own_txn().as_deref(), agent) {
            return Err(why);
        }
        self.agent_autocommit.insert(agent.to_string(), on);
        cx.notify();
        Ok(())
    }

    /// Whether `sql` (one input) begins a transaction on purpose before
    /// anything else ends one: an agent's `BEGIN; …; COMMIT;` is its own.
    pub fn input_begins_txn(sql: &str, engine: jnana_db::Engine) -> bool {
        engine != jnana_db::Engine::Oracle && jnana_db::sql::split_statements(sql, engine).iter().any(|s| begins_txn(s.trim()))
    }

    /// Run anyway, given `by` (the bar's button is the only way: clicked,
    /// or Enter/Space while it has focus).
    pub fn confirm_run_by(&mut self, by: ConfirmBy, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let Some(c) = self.confirm.take() else { return };
        self.last_confirm = Some((c.block, ConfirmAnswer::RunAnyway, by));
        let engine = self.engine;
        let Some(block) = self.block_mut(c.block) else { return };
        block.mark = Mark::Running;
        block.finished = None;
        // Answered: the hint goes; the question's notes stay above the run.
        block.lines.retain(|l| !(l.kind == LineKind::Muted && l.text == RUN_ANYWAY_HINT));
        block.lines.push(Line::muted(by.line(ConfirmAnswer::RunAnyway)));
        // A dry run's block carries on with the rest, its ROLLBACK included
        // (it shouldn't hold a question at all; see `run_queue`).
        let dry = block.agent.as_ref().filter(|a| a.dry_run).map(|a| dry_undo::DryRunGuard::resumed(engine, &a.added));
        let id = c.block;
        let task = cx.spawn_in(window, async move |this, cx| match dry {
            Some(guard) => run_queue(&this, id, c.rest, guard, Some((c.queued, c.token)), cx).await,
            None => {
                let _ = run_step(&this, id, c.queued, Some(c.token), cx).await;
                _ = this.update_in(cx, |this, window, cx| this.finish(id, window, cx));
            }
        });
        self.start_running(id, task, cx);
    }

    pub fn confirming(&self) -> bool {
        self.confirm.is_some()
    }

    // Running: starting, ticking and cancelling live in `launch.rs`.

    fn block_mut(&mut self, id: u64) -> Option<&mut Block> {
        self.blocks.iter_mut().find(|b| b.id == id)
    }

    /// The blocks an agent's call made since block `since` (the last block
    /// before the call): never one the user typed meanwhile (QA Run 11b:
    /// the user's `lksdf;` was the answer's blocks[0]), and with `step`,
    /// only that step's (and Jnana's own, such as its COMMIT after it).
    /// Answers pick their blocks here, by id, never "the latest block".
    pub fn call_blocks_since(&self, since: u64, step: Option<u32>) -> Vec<&Block> {
        self.blocks.iter().filter(|b| b.since(since) && call_block(b, step)).collect()
    }

    /// Block `id`, or the block it was folded into (canvas P12–P14): every
    /// lookup of a block by the number an agent, Activity or the Agent page
    /// was given goes through here.
    pub fn block_by_id(&self, id: u64) -> Option<&Block> {
        block::find_block(&self.blocks, id).map(|ix| &self.blocks[ix])
    }

    /// The index of [`Self::block_by_id`]'s block.
    pub fn block_index(&self, id: u64) -> Option<usize> {
        block::find_block(&self.blocks, id)
    }

    /// Whether block `id` was folded into another (a BEGIN or a COMMIT /
    /// ROLLBACK that joined its one-write transaction's block, canvas
    /// P12–P14): it has no block of its own any more.
    pub fn block_joined(&self, id: u64) -> bool {
        !self.blocks.iter().any(|b| b.id == id) && self.blocks.iter().any(|b| b.folded.contains(&id))
    }

    /// [`Self::block_by_id`], to change it (annotate, rename, show as).
    pub(crate) fn block_by_id_mut(&mut self, id: u64) -> Option<&mut Block> {
        block::find_block(&self.blocks, id).map(|ix| &mut self.blocks[ix])
    }

    /// Phase 18 (13): keeps the transcript's foot in view only when the
    /// user was already there, within one line of it, as a terminal does.
    /// Scrolled up to read, the view stays put while output arrives. The
    /// user's own ↵, typing and ⌘↓ scroll regardless ([`Self::reveal_foot`]).
    pub(crate) fn follow(&self, cx: &App) {
        if follows(self.scroll.offset().y, self.scroll.max_offset().y, view::line_height(cx)) {
            self.scroll.scroll_to_bottom();
        }
    }

    /// Brings the transcript's foot (the prompt) into view: the user's own
    /// ↵, typing and ⌘↓.
    pub(crate) fn reveal_foot(&self) {
        self.scroll.scroll_to_bottom();
    }

    /// The status bar's "Transaction open" for this terminal (canvas P1,
    /// TX1): no Commit bar for your own transaction, so it scrolls to the
    /// prompt, whose margin says what the transaction holds, and focuses
    /// it to type COMMIT; or ROLLBACK;.
    pub fn show_transaction(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_foot();
        self.focus_prompt(window, cx);
        cx.notify();
    }

    // A block's end, its result lines and the save: see `outcome.rs`.

    /// The session a run uses: ready, still opening (wait), or why not.
    fn run_session(&mut self, cx: &mut Context<Self>) -> Attach {
        #[cfg(feature = "test-support")]
        if self.simulated.is_some() {
            return Attach::Simulated;
        }
        // Agent truth (18 Dec): a session found lost is not open. Nothing
        // is sent on it and nothing retries from a run: Try again (or an
        // agent's reconnect) opens a new one.
        if self.session_lost() {
            return Attach::Failed(self.not_connected_attach(cx).unwrap_or_else(|| format!("{}: the terminal’s session was lost.", offline::NOT_CONNECTED)));
        }
        // The connect this run waited on ran out of time: it ends now,
        // saying how long and why, and nothing was sent.
        if self.connect_timed_out && matches!(self.link, Link::Failed(_)) {
            let name = self.connection_name(cx);
            let text = match ConnectionRegistry::global(cx).read(cx).status(self.connection) {
                // The connection's own connect failed (or ran out of time).
                ConnStatus::Failed(m) => format!("{}: couldn’t connect to {name}: {}. Nothing was sent.", offline::NOT_CONNECTED, m.lines().next().unwrap_or("").trim().trim_end_matches('.')),
                ConnStatus::Connecting => format!("{}: couldn’t connect to {name} within {} s (it was still connecting). Nothing was sent.", offline::NOT_CONNECTED, CONNECT_TIMEOUT.as_secs()),
                _ => format!("{}: couldn’t connect to {name} within {} s (no answer from the server). Nothing was sent.", offline::NOT_CONNECTED, CONNECT_TIMEOUT.as_secs()),
            };
            return Attach::Failed(text);
        }
        if let Some(s) = self.session().cloned() {
            // 14j: an agent's access reaches the database only through the
            // session it was opened for. An agent that took back a terminal
            // whose session the user opened never runs in that session.
            let agent_runs = self.running.as_ref().and_then(|r| self.blocks.iter().find(|b| b.id == r.block)).is_some_and(|b| b.by() == block::RunBy::Agent);
            match last_agent::agent_attach(s.agent(), self.agent.as_ref(), agent_runs, s.snapshot().txn.is_some()) {
                last_agent::AgentAttach::Use => {
                    // Who runs, again: the session may have been reopened
                    // since the block was stamped (no-op on a user's session).
                    s.set_runner(if agent_runs { jnana_db::Runner::Agent } else { jnana_db::Runner::User });
                    return Attach::Ready(s);
                }
                last_agent::AgentAttach::Refuse => {
                    // Its registered name (Qa19Bot), not its client's
                    // (live QA 13 Dec).
                    let name = self.held_write_agent();
                    return Attach::Failed(last_agent::agent_refused_text(&name));
                }
                last_agent::AgentAttach::Reopen => {
                    // Closing drops the user's session (nothing is open on
                    // it); the next one opens for the agent, with its access.
                    self.link = Link::Closed;
                    self.console.txn_ended();
                    self.ensure_open(cx);
                    cx.emit(TerminalEvent::StateChanged);
                    return if self.is_opening() { Attach::Wait } else { Attach::Failed("Not connected. Reconnect, then run it again.".into()) };
                }
            }
        }
        if self.held {
            return Attach::Failed(format!("{} waits for Connect.", self.connection_name(cx)));
        }
        // Not connected (canvas "terminal not connected"): not run, and no
        // retry from a run; Try again (or an agent's reconnect) is the way.
        if let Some(m) = self.not_connected_attach(cx) {
            return Attach::Failed(m);
        }
        // Agent truth (18 Dec): only a failed link goes back to Closed. This
        // was `mem::replace(&mut self.link, Link::Closed)`, which also put a
        // Waiting link back to Closed on every poll of a waiting run, so
        // each poll started a fresh attempt and its clock: no deadline.
        if let Link::Failed(m) = &self.link {
            let m = m.clone();
            self.link = Link::Closed;
            return Attach::Failed(format!("Couldn't open the terminal's connection: {m}"));
        }
        self.ensure_open(cx);
        if self.is_opening() { Attach::Wait } else { Attach::Failed("Not connected. Reconnect, then run it again.".into()) }
    }

    // -----------------------------------------------------------------------
    // Test support
    // -----------------------------------------------------------------------

    /// Runs answer from `answer` instead of a server (headless tests).
    #[cfg(feature = "test-support")]
    pub fn simulate(&mut self, answer: Simulated) {
        self.simulated = Some(answer);
        self.link = Link::Closed;
    }

    /// Headless tests: the transcript's scroll offset and block `id`'s
    /// result's sideways one (QA P20-10).
    #[cfg(feature = "test-support")]
    pub fn scroll_offsets_for_test(&self, id: u64) -> (gpui_kit::Point<gpui_kit::Pixels>, gpui_kit::Point<gpui_kit::Pixels>) {
        (self.scroll.offset(), self.result_scroll(id).offset())
    }

    /// Headless tests: the running statement started `by` earlier (its
    /// clock reads the wall clock, which tests don't move).
    #[cfg(feature = "test-support")]
    pub fn age_running_for_test(&mut self, by: Duration) {
        if let Some(r) = self.running.as_mut() {
            r.started = r.started.checked_sub(by).unwrap_or(r.started);
        }
    }

    /// Headless tests: the next blocks start as in an open transaction
    /// (one write), so a COMMIT or ROLLBACK after a write joins it, and an
    /// agent waiting on it gets the Commit bar.
    #[cfg(feature = "test-support")]
    pub fn simulate_txn_open(&mut self, open: bool) {
        self.simulated_txn_open = open;
    }

    /// The transaction at the prompt as the transaction line reads it: a
    /// headless test's simulated one too.
    pub(crate) fn line_now(&self, cx: &App) -> TxnShown {
        match self.txn_shown(cx) {
            TxnShown::Idle if self.simulated_txn() => TxnShown::Open { writes: 1, uncounted: false },
            now => now,
        }
    }

    /// Whether a headless test stands in an open transaction (never in
    /// the app).
    fn simulated_txn(&self) -> bool {
        #[cfg(feature = "test-support")]
        return self.simulated_txn_open;
        #[cfg(not(feature = "test-support"))]
        false
    }
}

/// What [`TerminalTab::run_session`] found.
enum Attach {
    Ready(Arc<UserSession>),
    Wait,
    Failed(String),
    #[cfg(feature = "test-support")]
    Simulated,
}

/// A block's name: its one named statement's (a dry run's BEGIN and
/// ROLLBACK aren't named); none when it holds several.
fn block_name(queued: &VecDeque<Queued>) -> Option<BlockName> {
    let mut named = queued.iter().filter_map(|q| q.name.clone());
    let first = named.next()?;
    named.next().is_none().then_some(first)
}

/// Colour results as Preferences › Terminal sets it for `engine`.
fn colour_default(engine: Engine, cx: &App) -> bool {
    jnana_ui::AppPrefs::global(cx).prefs().terminal.for_engine(engine).colour_results
}

fn placeholder(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "Type SQL, or \\? for commands",
        Engine::MySql => "Type SQL, or help for commands",
        Engine::Oracle => "Type SQL, or HELP for commands",
    }
}

fn plural(n: usize, one: &'static str, many: &'static str) -> &'static str {
    if n == 1 { one } else { many }
}

/// A statement's mark and next step once its further parts (mysql's
/// further result sets, the rest of a delimited group) are in: the worst
/// mark of all, and the next step of the first part that failed (the
/// statement's own when it failed itself).
fn fold_parts<E>(mark: Mark, on_error: E, parts: impl IntoIterator<Item = (Mark, E)>) -> (Mark, E) {
    let (mut mark, mut on_error) = (mark, on_error);
    let mut failed = mark == Mark::Error;
    for (part_mark, part_on_error) in parts {
        if part_mark == Mark::Error && !failed {
            failed = true;
            on_error = part_on_error;
        }
        mark = worse(mark, part_mark);
    }
    (mark, on_error)
}

/// The server's time for a statement and the parts it returned
/// (`take_more_results`), each statement counted once: a CALL's further
/// result sets repeat its own time, a group's next statements bring theirs.
fn server_time<'a>(results: impl IntoIterator<Item = (&'a str, Duration)>) -> Duration {
    let mut last: Option<&str> = None;
    let mut total = Duration::ZERO;
    for (sql, elapsed) in results {
        if last != Some(sql) {
            total += elapsed;
            last = Some(sql);
        }
    }
    total
}

fn worse(a: Mark, b: Mark) -> Mark {
    let rank = |m: Mark| match m {
        Mark::Ok | Mark::Running => 0,
        Mark::Refused => 1,
        Mark::Error => 2,
        Mark::Cancelled => 3,
    };
    if rank(b) > rank(a) { b } else { a }
}

/// Whether `b` belongs to an agent's call of `step` (see
/// [`TerminalTab::call_blocks_since`]).
fn call_block(b: &Block, step: Option<u32>) -> bool {
    match b.by() {
        block::RunBy::You => false,
        block::RunBy::Jnana => true,
        block::RunBy::Agent | block::RunBy::Assisted => step.is_none() || b.agent.as_ref().is_some_and(|a| a.step == step),
    }
}

fn is_production(p: &jnana_db::ConnectionProfile) -> bool {
    p.environment == Some(jnana_db::Environment::Production)
}

/// The gate question's last line while it waits; it goes once answered.
const RUN_ANYWAY_HINT: &str = "Run anyway, or Esc to leave it.";
/// The question's buttons, as drawn (view.rs) and named to agents.
pub(crate) const CONFIRM_RUN: &str = "Run anyway";
pub(crate) const CONFIRM_CANCEL: &str = "Cancel";

/// A statement that opens a transaction on purpose.
fn begins_txn(stmt: &str) -> bool {
    // A PL/SQL block ("BEGIN UPDATE …; END;") is not one: only BEGIN alone
    // or BEGIN WORK / TRANSACTION / ISOLATION ….
    let words: Vec<String> = stmt.split_whitespace().take(2).map(|w| w.trim_end_matches(';').to_ascii_uppercase()).collect();
    match (words.first().map(String::as_str), words.get(1).map(String::as_str)) {
        (Some("BEGIN"), None | Some("" | "WORK" | "TRANSACTION" | "ISOLATION" | "READ")) => true,
        (Some("START" | "SET"), Some("TRANSACTION")) => true,
        _ => false,
    }
}


/// Who wrote in `blocks`: (the agent, by name, and whether you did). A
/// block counts when one of its statements writes; the agent's dry runs
/// never do. A statement you ran from the agent's ask (assisted) is yours.
fn writers<'a>(blocks: impl Iterator<Item = &'a crate::Block>, engine: jnana_db::Engine) -> (Option<String>, bool) {
    let (mut agent, mut you) = (None, false);
    for b in blocks {
        if b.agent.as_ref().is_some_and(|a| a.dry_run) || !b.statements.iter().any(|s| jnana_db::safety::is_write(s, engine)) {
            continue;
        }
        match b.run_by {
            block::RunBy::Agent => agent = agent.or_else(|| b.agent.as_ref().map(|a| a.name.clone())),
            block::RunBy::You | block::RunBy::Assisted => you = true,
            block::RunBy::Jnana => {}
        }
    }
    (agent, you)
}

/// The note on a joined end (canvas P12–P14): the agent's own "sent by
/// Qa19Bot · 16:31:00", the Commit bar's "your Commit · …" / "your Roll
/// back · …", else "typed by you · …".
fn end_note(agent: Option<&str>, by_bar: Option<bool>, now: &str) -> String {
    match (agent, by_bar) {
        (Some(name), _) => format!("sent by {name} · {now}"),
        (None, Some(true)) => format!("your Commit · {now}"),
        (None, Some(false)) => format!("your Roll back · {now}"),
        (None, None) => format!("typed by you · {now}"),
    }
}

/// The name the Commit bar's waiting line gives `waiter`: the terminal's
/// own agent by its registered name (`display`) when `waiter` is its
/// client's (`client`), as the status bar says it.
fn waiter_name(waiter: &str, client: Option<&str>, display: Option<&str>) -> String {
    match (client, display) {
        (Some(c), Some(d)) if c == waiter && !d.is_empty() => d.to_string(),
        _ => waiter.to_string(),
    }
}

/// An agent's Autocommit mode from the ones set (`set`, by agent name):
/// its own, else the connection's (`confirms`: Confirm commits on, that
/// is Autocommit unticked).
fn autocommit_of(set: &HashMap<String, bool>, agent: &str, confirms: bool) -> bool {
    set.get(agent).copied().unwrap_or(!confirms)
}

/// Why agent `agent` can't change its Autocommit mode now: its own
/// transaction (`own`, whose it is) is open.
fn autocommit_refusal(own: Option<&str>, agent: &str) -> Option<String> {
    (own == Some(agent)).then(|| "your own transaction is open here: send COMMIT or ROLLBACK first, then change Autocommit".to_string())
}

/// [`TerminalTab::agent_own_txn`] over the blocks since the transaction
/// opened: the first one that begins it on purpose, or that wrote in it
/// with the agent's Autocommit off (phase 19), is an agent's (not a dry
/// run), and none of yours wrote in it.
fn agent_began<'a>(blocks: impl Iterator<Item = &'a crate::Block> + Clone, engine: jnana_db::Engine) -> Option<String> {
    if writers(blocks.clone(), engine).1 {
        return None;
    }
    let begins = |b: &crate::Block| engine != jnana_db::Engine::Oracle && b.statements.iter().any(|s| begins_txn(s.trim()));
    let manual = |b: &crate::Block| b.agent.as_ref().is_some_and(|a| a.manual_commit()) && b.statements.iter().any(|s| jnana_db::safety::is_write(s, engine));
    let mut blocks = blocks;
    let opener = blocks.find(|b| begins(b) || manual(b))?;
    let agent = opener.agent.as_ref().filter(|a| !a.dry_run)?;
    (opener.run_by == block::RunBy::Agent).then(|| agent.name.clone())
}

/// Phase 18 (13): whether the view at `offset` (scrolled `-offset` from the
/// top, at most `max`) was within one `line` of the transcript's foot. A
/// transcript shorter than the view (`max` 0) is at its foot.
fn follows(offset: Pixels, max: Pixels, line: Pixels) -> bool {
    max + offset <= line
}

/// What a finished block appends to the output file: with `echoes` (mysql
/// tee, SQL*Plus SPOOL) the prompt and input, then the output; without
/// (psql `\o`) the output alone, and nothing when it printed nothing.
fn spool_text(prompt: &str, input: &str, output: &str, echoes: bool) -> Option<String> {
    if echoes {
        Some(format!("{prompt} {input}\n{output}"))
    } else {
        (!output.is_empty()).then(|| output.to_string())
    }
}

/// How many of a formatted result's first lines are substitution's "Ran
/// as: …" (`Console::format`): its first line and the continuation lines
/// it indents by eight spaces.
fn ran_as_lines(lines: &[&str]) -> usize {
    match lines.first() {
        Some(first) if first.starts_with("Ran as: ") => 1 + lines[1..].iter().take_while(|l| l.starts_with("        ")).count(),
        _ => 0,
    }
}

/// [`TerminalTab::keychain_wait`]: only while the registry waits for the
/// keychain and the terminal shows a connecting state (no session yet, not
/// held for Connect).
fn keychain_line(waits: bool, connected: bool, held: bool) -> Option<&'static str> {
    (waits && !connected && !held).then_some(jnana_connections::KEYCHAIN_WAIT)
}

/// The agent's name for the statement after the `ran` ones that ran (the
/// unterminated one), from the names it sent.
fn unended_name(sent: &[String], ran: usize, agent: &str) -> Option<BlockName> {
    sent.get(ran).map(|s| s.trim()).filter(|s| !s.is_empty()).map(|s| BlockName::new(s, block::NameBy::Agent(agent.to_string())))
}

/// An agent's input that ends without a terminator: the error its block
/// shows (the text stays in the buffer, as the client keeps it).
pub fn no_terminator_text(engine: Engine) -> String {
    let end = match engine {
        Engine::Oracle => "add ; at the end, or a line holding only / after a PL/SQL block",
        Engine::Postgres | Engine::MySql => "add ; at the end",
    };
    format!("No terminator: the last statement didn't run and nothing was kept; {end}.")
}

/// The gate's line for a statement that commits by itself: db's question
/// while a transaction is open (it would commit those writes first), else
/// that it can't be rolled back.
fn implicit_commit_text(verb: &str, name: &str, open: Option<(usize, bool)>) -> String {
    jnana_db::gate::implicit_commit_question(verb, open).unwrap_or_else(|| format!("{verb} commits at once on {name}; it can't be rolled back."))
}

fn is_truncate(verb: &str) -> bool {
    verb.eq_ignore_ascii_case("TRUNCATE")
}

/// The gate's line for a write with no WHERE. TRUNCATE empties the table,
/// and only PostgreSQL can take it back (until COMMIT).
fn unbounded_text(verb: &str, table: Option<&str>, engine: Engine) -> String {
    let table = table.unwrap_or("the table");
    if is_truncate(verb) {
        let undo = match engine {
            Engine::Postgres => "It can be undone until COMMIT.",
            Engine::MySql | Engine::Oracle => "It can't be rolled back.",
        };
        format!("TRUNCATE empties {table}: every row goes. {undo}")
    } else {
        format!("{verb} has no WHERE: it changes every row of {table}.")
    }
}

/// Why a connect failed after `after`: `waiting` while the connection
/// itself was connecting, else the terminal's own connection; ends with how
/// to try again.
fn connect_timeout_text(name: &str, waiting: bool, after: Duration) -> String {
    let s = after.as_secs();
    if waiting {
        format!("{name} didn't connect within {s} s. Focus the prompt or run again to retry.")
    } else {
        format!("the terminal's own connection to {name} didn't open within {s} s (no answer from the server). Focus the prompt or run again to retry.")
    }
}

/// A run stopped while the terminal's connection hadn't opened: what it
/// says above "Cancelled." (`failed`: why the connect failed, if it did).
fn not_connected_text(name: &str, failed: Option<&str>) -> String {
    match failed {
        Some(why) => format!("Not run: the terminal's connection to {name} didn't open: {why}"),
        None => format!("Not run: the terminal's connection to {name} hadn't opened yet."),
    }
}

#[cfg(test)]
mod tests;
