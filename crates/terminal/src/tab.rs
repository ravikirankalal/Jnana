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
//! - `connect`, `registry`: the tab's own session (link state, opening,
//!   closing) and the registry's events and facts read back from it;
//! - `launch`, `outcome`: starting and cancelling a run, and what a finished
//!   run leaves (lines, times, saving, results);
//! - `agent_state`: what the tab remembers about its agent (session, last
//!   agent, Release, commit waiter, chip, rolled-back note);
//! - `gate`: the commit gate, Jnana's questions and the agent's Autocommit
//!   mode;
//! - `rules`: the pure rules and sentences (no tab state);
//! - `input`: the prompt's input, keys, block stepping and ⌃R search;
//! - `run`: the async queue of steps a block works through (SQL, `\watch`,
//!   catalog and file commands) on the tab's session;
//! - `approval`, `allow`, `last_agent`, `identity`, `collab`, `code_run`:
//!   what an agent's run asks, is allowed and leaves behind;
//! - `title`: the tab's name, given or numbered;
//! - `offline`, `naming`, `show_as`, `words`: connection loss, block names,
//!   result presentation, prompt words;
//! - `suggest_ui`, `suggest_view`, `settings_ui`, `view`: drawing and the
//!   prompt's suggestions and settings;
//! - `tests`: headless tests of this file's helpers.
//!
//! Not here: new async step logic (`run.rs`), drawing (`view.rs`), the block
//! model (`block.rs`). Keep this file to state and the methods that mutate it.

mod agent_state;
mod allow;
mod approval;
mod code_run;
mod collab;
mod door_card;
mod gate;
mod halt;
mod identity;
mod input;
mod last_agent;
mod naming;
mod title;
pub use title::MAX_TAB_NAME;
mod connect;
mod launch;
mod outcome;
mod registry;
mod rules;
pub use rules::{NOT_CONNECTED_STARTS, UNENDED_TEXT, UNFINISHED_TEXT, no_terminator_text};
pub(crate) use rules::{CONFIRM_CANCEL, CONFIRM_RUN};
use rules::*;
mod run;
use run::{run_queue, run_step};
mod offline;
pub use offline::{AgentReconnect, CancelOpen, Offline, StatusTone};
mod suggest_ui;
mod suggest_view;
mod settings_ui;
mod shared_txn;
mod show_as;
mod view;
mod words;

pub use approval::{ApprovalAnswer, ApprovalKind, ApprovalSummary, WriteCheck};
pub use door_card::DoorAsk;
pub use code_run::{CodeRunEnded, CODE_RUN_ENDED, CODE_RUN_STOPPED};
pub use identity::AgentIdentity;
pub use collab::{AgentLine, Ask, AskOutcome, BlockFacts, HistoryHit, MarginStatus, RunMark};
pub use last_agent::{LastAgent, RolledBack, RolledBackWhen};
pub use allow::{AgentAllowance, AutoCommit, TabAllowances};
pub(crate) use collab::sql_key;
pub(crate) use suggest_ui::{Mode as PromptMode, mode as prompt_mode};
#[cfg(any(test, feature = "test-support"))]
pub use suggest_ui::ReplaceShown;
pub use view::statement_styles;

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
    /// `\e`, `EDIT`: open the statement in a new query tab on the connection.
    EditInQueryTab { connection: Uuid, text: String },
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
    /// An agent ended a transaction the user was in (#282): `line` goes to
    /// Activity; `in_front`: unasked or unseen, so the user is told at once.
    SharedEnd { line: String, in_front: bool },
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
    /// Stop: a program's `CREATE` failed, so what came with it isn't sent.
    NotSent,
}

struct Running {
    block: u64,
    handle: Option<RunHandle>,
    cancelling: bool,
    /// The user was the first to ask for that: said as their cancel.
    by_user: bool,
    /// A statement's outcome is unknown (the link dropped, or a stop gave
    /// up waiting): never told as cancelled, which says it didn't happen.
    unknown: bool,
    /// A `\watch`: a stop ends it, whatever its rounds answered.
    watch: bool,
    /// The statements of the input a stop left unsent.
    left: Vec<String>,
    /// The worst outcome so far: Ok, then Refused, then Error.
    outcome: Mark,
    started: Instant,
    /// The server's own time for the statements run so far (what Activity
    /// and the db log measure); `None` until one reached the server.
    server: Option<Duration>,
    /// Run 8: when its first statement was handed to the session (the
    /// time before it waited for the connection, a lock-free attach).
    sent: Option<Instant>,
    /// How long this run itself waited for its terminal's connection to
    /// open, before sending (only this run's own wait, from its own start;
    /// never the wait of an earlier statement).
    connecting: Duration,
    /// From each statement's send to its answer arriving here (the
    /// server's time plus fetching and decoding the rows), summed.
    answered: Duration,
    /// Where `answered` went, by timestamps (db's `RunClock` marks and this
    /// tab's resume), summed over the run's statements.
    phases: block::RunPhases,
    /// When the last answer was taken up on the UI thread.
    resumed: Option<Instant>,
    /// Time spent on the UI thread turning the answer into lines (only
    /// read by the `JNANA_TIMING` log).
    taking: Duration,
    /// Rows its statements returned, for the time tooltip.
    rows: usize,
    /// Run 9: how long the app held the agent's call before it came here,
    /// and why ("to close Preferences"): part of what the user waited.
    held: Option<(Duration, SharedString)>,
    /// An agent's run: the transaction its first statement builds on.
    needs_txn: Option<jnana_db::TxnId>,
    /// The statement's time limit passed and it was left running: the words
    /// for that, as said in the block.
    past_limit: Option<Arc<str>>,
    /// What a Stop of it was answered, when the server didn't take it: the
    /// statement runs on.
    stop_refused: Option<String>,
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
    /// The agent's stop left it.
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
    /// Phase 25: the grid mounted for each block drawn as one (built at
    /// render from the app's factory), and whether the result bar's Raw is
    /// the terminal's choice for blocks left on the default.
    grids: HashMap<u64, crate::grid_host::MountedGrid>,
    /// When the last frame of this tab began (read by the `JNANA_TIMING`
    /// log, to say how long the window had been busy when a run ended).
    frame_began: std::cell::Cell<Option<Instant>>,
    /// `JNANA_TIMING`: the block whose run just ended and when, until the
    /// first frame that shows it begins.
    finished_at: std::cell::Cell<Option<(u64, Instant)>>,
    /// `JNANA_TIMING`: the last frame's `sync_quoted_ink` and
    /// `mount_grids` times (zero when the log is off).
    build_parts: std::cell::Cell<(Duration, Duration)>,
    /// The blocks whose "Show all N rows" line was clicked (every row shows
    /// in place). Per result, in memory only.
    expanded_blocks: std::collections::HashSet<u64>,
    /// The blocks whose long query is open (`statement_fold`), in memory
    /// only; each folded query's line has the keyboard focus kept here.
    open_statements: std::collections::HashSet<u64>,
    statement_focus: RefCell<HashMap<u64, FocusHandle>>,
    /// Each drawn query's text and line lengths, by block.
    statement_shown: RefCell<HashMap<u64, Rc<view::QueryText>>>,
    /// A very long opened query's runs of lines, by block.
    statement_sight: RefCell<HashMap<u64, jnana_ui::system::LinesInSight>>,
    /// How many query lines the last frames built (headless tests).
    #[cfg(test)]
    statement_rows_built: std::cell::Cell<usize>,
    /// The characters a drawn row of a query has, and the transcript's width
    /// they were counted from.
    statement_room: usize,
    statement_width: Pixels,
    /// The block whose result was last folded back, and the focus of its
    /// "Show all" line.
    folded: Option<u64>,
    fold_focus: FocusHandle,
    /// A grid reported rows past its box this frame: ask for one more frame
    /// at the height it now has.
    refit: std::cell::Cell<bool>,
    recall: Recall,
    editor: Entity<EditorState>,
    /// Not connected: the failure, the connection lines, an agent's
    /// reconnect, the prompt's placeholder (canvas "terminal not connected").
    offline: offline::OfflineState,
    focus: FocusHandle,
    /// The keyboard on a waiting card (the write card or the Run box): its
    /// keys work only while the user has put it there.
    card_focus: jnana_ui::CardKeys,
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
    /// History names its runs by it, or by the given name (`title`).
    title: SharedString,
    /// The name its user or its agent gave it (`title`).
    given: Option<store::TabName>,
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
    /// Headless tests: the session `session_key` names for a tab that has
    /// none.
    #[cfg(feature = "test-support")]
    forced_key: Option<jnana_connections::SessionKey>,
    /// Headless tests: the prompt reads as in a transaction with one write
    /// (a simulated run has no session to ask).
    #[cfg(any(test, feature = "test-support"))]
    simulated_txn_open: bool,
    /// Headless tests: see [`Self::simulate_shared_txn`].
    #[cfg(any(test, feature = "test-support"))]
    simulated_parts: Option<Vec<jnana_db::Stake>>,
    /// What the open transaction held while the user and an agent were both
    /// in it: who ended what of whom is said from it (`shared_txn`).
    shared_seen: Option<Vec<jnana_db::Stake>>,
    /// Headless tests: see [`Self::simulate_stop_refusal`].
    #[cfg(any(test, feature = "test-support"))]
    simulated_stop_refusal: Option<String>,
    /// Headless tests: the time left before the automatic rollback.
    #[cfg(any(test, feature = "test-support"))]
    simulated_rollback_in: Option<Duration>,
    /// Headless tests: what `link_state` answers, ahead of `simulated`.
    #[cfg(feature = "test-support")]
    forced_link: Option<LinkState>,
    _subscriptions: Vec<Subscription>,
    /// Run 8: a save waiting out its debounce (`SAVE_AFTER`); saves within
    /// it coalesce into one write.
    save_due: Option<Task<()>>,
    /// This terminal's file writes, in order, off the UI thread.
    writer: store::Writer,
    /// The user is closing its connection: a rollback now is theirs.
    closed_by_user: bool,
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
        editor.update(cx, |e, cx| {
            // Each ↵ empties the prompt: keep its highlighter through that.
            e.set_highlighter_factory(jnana_ui::sql_hl::kept_highlighter(), cx);
            e.lsp_mut().completion_provider = Some(Rc::new(crate::complete::TerminalCompletions::new(weak)));
        });
        let saved = store::load(id, cx);
        // What was typed and not run when Jnana last quit (phase 30).
        if let Some(input) = saved.input.clone() {
            editor.update(cx, |e, cx| e.set_value(input, window, cx));
        }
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
            grids: HashMap::new(),
            frame_began: std::cell::Cell::new(None),
            finished_at: std::cell::Cell::new(None),
            build_parts: std::cell::Cell::new((Duration::ZERO, Duration::ZERO)),
            expanded_blocks: std::collections::HashSet::new(),
            open_statements: std::collections::HashSet::new(),
            statement_focus: RefCell::default(),
            statement_sight: RefCell::default(),
            statement_shown: RefCell::default(),
            #[cfg(test)]
            statement_rows_built: Default::default(),
            statement_room: 0,
            statement_width: gpui_kit::px(0.),
            folded: None,
            fold_focus: cx.focus_handle(),
            refit: std::cell::Cell::new(false),
            recall: saved.recall,
            editor,
            offline: Default::default(),
            focus: cx.focus_handle(),
            card_focus: jnana_ui::CardKeys::new(cx),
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
            given: saved.name,
            sheet: None,
            settings_queue: VecDeque::new(),
            rest: VecDeque::new(),
            renaming: None,
            suggest: suggest_ui::PromptSuggest::default(),
            txn_block: None,
            end_by_bar: None,
            ticking: false,
            // A restored terminal keeps its own; a new one starts from
            // Preferences › Terminal.
            colour_results: saved.display.map_or(colour_default, |d| d.colour_results),
            colour_default,
            sql_styles: RefCell::default(),
            #[cfg(feature = "test-support")]
            simulated: None,
            #[cfg(feature = "test-support")]
            forced_key: None,
            #[cfg(any(test, feature = "test-support"))]
            simulated_txn_open: false,
            #[cfg(any(test, feature = "test-support"))]
            simulated_parts: None,
            shared_seen: None,
            #[cfg(any(test, feature = "test-support"))]
            simulated_stop_refusal: None,
            #[cfg(any(test, feature = "test-support"))]
            simulated_rollback_in: None,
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
            closed_by_user: false,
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

    /// What the last Stop of the running statement was answered, when the
    /// server didn't take it: it runs on.
    pub fn stop_refused(&self) -> Option<&str> {
        self.running.as_ref()?.stop_refused.as_deref()
    }

    /// Headless tests: every Stop from now on is answered `words` and stops
    /// nothing.
    #[cfg(any(test, feature = "test-support"))]
    pub fn simulate_stop_refusal(&mut self, words: &str) {
        self.simulated_stop_refusal = Some(words.to_string());
    }

    /// Whether the statement running now is the person's: an agent's `stop`
    /// cancels no other. What only waits behind an agent's is not it.
    pub fn persons_statement_running(&self) -> bool {
        self.running.as_ref().is_some_and(|r| self.blocks.iter().any(|b| b.id == r.block && b.run_by != block::RunBy::Agent))
    }

    /// Headless tests: a command of the settings sheet's, run as a press on
    /// it does (after the run in progress).
    #[cfg(any(test, feature = "test-support"))]
    pub fn run_setting_for_test(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.run_setting(command.to_string(), window, cx);
    }

    /// Whether a statement of the person's (not an agent's) is under way
    /// here: at the server, waiting for one that isn't answering, or still
    /// to be sent behind the one running.
    pub fn persons_run_under_way(&self) -> bool {
        let Some(running) = &self.running else { return false };
        self.blocks.iter().any(|b| b.id == running.block && b.run_by != block::RunBy::Agent)
            || self.rest.iter().any(|p| p.run_by != block::RunBy::Agent)
    }

    /// Whether the open transaction holds a change the person made.
    pub fn persons_change_open(&self) -> bool {
        // A simulated terminal (headless tests) has no session to say: any
        // block of the person's in its open transaction.
        #[cfg(feature = "test-support")]
        if self.simulated.is_some() {
            return self.simulated_txn_open && self.blocks.iter().any(|b| b.run_by != block::RunBy::Agent);
        }
        self.session().is_some_and(|s| s.persons_change_open())
    }

    /// What the running statement's block says since its time limit passed
    /// with the statement left running, if it did.
    pub fn past_limit(&self) -> Option<Arc<str>> {
        self.running.as_ref().and_then(|r| r.past_limit.clone())
    }

    /// How long the running statement has run.
    pub fn run_age(&self) -> Option<std::time::Duration> {
        self.running.as_ref().map(|r| r.started.elapsed())
    }

    /// Whether the running block's statement has been handed to the server:
    /// not while it waits for the connection to open (a password, say) or
    /// for an answer to Jnana's question.
    pub fn statement_in_flight(&self) -> bool {
        self.confirm.is_none() && self.running.as_ref().is_some_and(|r| r.sent.is_some())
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
        // While the write card waits with the prompt hidden, focus stays
        // where it is inside the tab (Run 7: the ▾ menu lost its focus to
        // the hidden prompt and closed, so it took a second click), else
        // goes to the tab.
        if self.collab.approval.is_some() && !self.collab.prompt_kept {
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

    /// An agent's call on a held terminal is a request to connect (the
    /// user, 23 Dec): it no longer waits for Connect, and opens as the
    /// call asks. One whose connection needs its password stays held: the
    /// password is the user's.
    pub fn release_for_agent(&mut self, cx: &mut Context<Self>) {
        if self.held && !self.held_for_password(cx) {
            self.held = false;
            self.open_on_release = false;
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
        ConnectionRegistry::global(cx).read(cx).send_again(self.connection);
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

    // The terminal's own session (link state, opening, closing, attaching):
    // `connect.rs`. The registry's events and the facts read back from it:
    // `registry.rs`.


    // The prompt's input, keys, block stepping and ⌃R search: `input.rs`.

    // What the tab remembers about its agent (session, last agent, Release,
    // commit waiter, chip, rolled-back note): `agent_state.rs`.

    // -----------------------------------------------------------------------
    // Copy, the block's menu, Show history
    // -----------------------------------------------------------------------

    /// Shift+F10: the chosen block's menu, as a right-click opens it.
    fn on_open_block_menu(&mut self, _: &crate::OpenBlockMenu, window: &mut Window, cx: &mut Context<Self>) {
        match self.selected {
            Some(ix) => self.open_copy_menu(ix, None, window, cx),
            None => cx.propagate(),
        }
    }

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

    // The commit gate, Jnana's questions and the agent's Autocommit mode:
    // `gate.rs`. Running: starting, ticking and cancelling live in
    // `launch.rs`.

    fn block_mut(&mut self, id: u64) -> Option<&mut Block> {
        self.blocks.iter_mut().find(|b| b.id == id)
    }

    /// The blocks an agent's call made since block `since` (the last block
    /// before the call): never one the user typed meanwhile (QA Run 11b:
    /// the user's `lksdf;` was the answer's blocks[0]), and with `step`,
    /// only that step's (and Jnana's own, such as its COMMIT after it).
    /// Answers pick their blocks here, by id, never "the latest block".
    pub fn call_blocks_since(&self, since: u64, step: Option<u32>) -> Vec<&Block> {
        // A COMMIT of this call's that joined an earlier call's write block
        // brings that block along: the COMMIT has no other.
        let ended = |b: &Block| b.by() != block::RunBy::You && b.folded.iter().any(|folded| *folded > since);
        self.blocks.iter().filter(|b| b.since(since) && (call_block(b, step) || ended(b))).collect()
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

    // A block's end, its result lines and the save: `outcome.rs`. The
    // session a run uses (`run_session`): `connect.rs`.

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
    #[cfg(any(test, feature = "test-support"))]
    pub fn age_running_for_test(&mut self, by: Duration) {
        if let Some(r) = self.running.as_mut() {
            let started = r.started.min(Instant::now());
            r.started = started.checked_sub(by).unwrap_or(started);
        }
    }

    /// Headless tests: the running statement's clock stays at zero until
    /// [`Self::age_running_for_test`], however slow the machine is.
    #[cfg(any(test, feature = "test-support"))]
    pub fn hold_running_clock_for_test(&mut self) {
        if let Some(r) = self.running.as_mut() {
            r.started = Instant::now() + Duration::from_secs(3_600);
        }
    }

    /// Headless tests: the next blocks start as in an open transaction
    /// (one write), so a COMMIT or ROLLBACK after a write joins it, and an
    /// agent waiting on it gets the Commit bar.
    #[cfg(any(test, feature = "test-support"))]
    pub fn simulate_txn_open(&mut self, open: bool) {
        self.simulated_txn_open = open;
    }

    /// Headless tests: the time left before the automatic rollback, which a
    /// simulated transaction has no session to say.
    #[cfg(any(test, feature = "test-support"))]
    pub fn simulate_rollback_in(&mut self, left: Option<Duration>) {
        self.simulated_rollback_in = left;
    }

    /// Time left before the open transaction rolls back by itself; `None`
    /// with none open or Auto-rollback off.
    pub(crate) fn rollback_in(&self) -> Option<Duration> {
        #[cfg(any(test, feature = "test-support"))]
        if self.simulated_rollback_in.is_some() {
            return self.simulated_rollback_in;
        }
        // Not while its COMMIT or ROLLBACK is on the way.
        if self.running.is_some() && self.end_by_bar.is_some() {
            return None;
        }
        self.session().filter(|s| !s.is_committing()).and_then(|s| s.auto_rollback_in())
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
        #[cfg(any(test, feature = "test-support"))]
        return self.simulated_txn_open;
        #[cfg(not(any(test, feature = "test-support")))]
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

// The pure rules and the gate's and connection's sentences: `rules.rs`.

#[cfg(test)]
mod tests;
