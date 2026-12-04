//! A terminal tab: a prompt on its connection, one block per input.
//!
//! The connection: until `Connection::open_terminal` lands (db-owner,
//! phase 6), each run borrows a query connection as a query tab does
//! ([`TerminalTab::acquire`] is the one place to swap). An open
//! transaction pins that connection to the tab, so a transaction stays on
//! one server session from BEGIN to COMMIT.

mod view;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{EditorState, InputEvent, Position};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::{
    App, AppContext as _, AsyncWindowContext, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, Pixels,
    Point, ScrollHandle, SharedString, Subscription, Task, WeakEntity, Window,
};
use jnana_connections::{ConnStatus, ConnectionRegistry, RegistryEvent, SessionKey};
use jnana_db::{ConfirmToken, Engine, Gated, Outcome, RunHandle, RunRequest, StatementResult};
use uuid::Uuid;

use crate::block::{self, Block, CopyFormat, CopyPart, Line, LineKind, Mark, Table};
use crate::console::{Completeness, Console, FileOp, PromptState, PromptTxn, Step};
use crate::history::Recall;
use crate::prompt::TxnShown;
use crate::search::{HistorySearch, SearchEvent};
use crate::{files, store};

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
}

/// An open transaction, for the close guard and the commit gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxnSummary {
    pub writes: usize,
    pub rows: u64,
    /// The first statement that changed data.
    pub first_write: Option<String>,
    /// The server session holding it.
    pub pid: Option<String>,
}

/// What a simulated run answers (headless tests): `None` never finishes,
/// until cancelled.
#[cfg(feature = "test-support")]
pub type Simulated = Rc<dyn Fn(&str) -> Option<Gated<Vec<StatementResult>>>>;

struct Running {
    block: u64,
    handle: Option<RunHandle>,
    cancelling: bool,
    /// The worst outcome so far: Ok, then Refused, then Error.
    outcome: Mark,
    started: Instant,
    _task: Task<()>,
}

/// A run the gate asked about (an UPDATE without WHERE, DDL that commits
/// on its own): Run anyway resubmits it with the token.
struct PendingConfirm {
    block: u64,
    sql: String,
    token: ConfirmToken,
}

pub struct TerminalTab {
    id: Uuid,
    me: gpui_kit::EntityId,
    connection: Uuid,
    console: Console,
    engine: Engine,
    blocks: Vec<Block>,
    next_block: u64,
    selected: Option<usize>,
    recall: Recall,
    editor: Entity<EditorState>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    running: Option<Running>,
    /// `\o file`, `tee`, `SPOOL`: where output also goes.
    spool: Option<PathBuf>,
    /// Where relative paths resolve when no file is running.
    cwd: PathBuf,
    /// A PostgreSQL transaction failed: only ROLLBACK runs.
    aborted: bool,
    /// A Production terminal restored at launch: waits for Connect.
    held: bool,
    confirm: Option<PendingConfirm>,
    copy_format: CopyFormat,
    copy_menu: Option<(Entity<PopupMenu>, Point<Pixels>, Subscription)>,
    search: Option<(Entity<HistorySearch>, Subscription)>,
    /// The last finished run: mark, time, when.
    last_run: Option<(Mark, Duration, chrono::DateTime<chrono::Local>)>,
    #[cfg(feature = "test-support")]
    simulated: Option<Simulated>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TerminalEvent> for TerminalTab {}

impl Focusable for TerminalTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalTab {
    /// A terminal on `connection`. `id` names its saved blocks: a new id
    /// for a new terminal, the saved one when restoring (`restored`), when a
    /// Production terminal waits for Connect.
    pub fn new(id: Uuid, connection: Uuid, restored: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let registry = ConnectionRegistry::global(cx);
        let profile = registry.read(cx).profile(connection).cloned();
        let engine = profile.as_ref().map_or(Engine::DEFAULT, |p| p.engine);
        let production = profile.as_ref().is_some_and(is_production);
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .line_number(false)
                .soft_wrap(true)
                .folding(false)
                .placeholder("Type SQL, or \\? for commands")
        });
        let weak = cx.weak_entity();
        editor.update(cx, |e, _| {
            e.lsp_mut().completion_provider = Some(Rc::new(crate::complete::TerminalCompletions::new(weak)));
        });
        let saved = store::load(id, cx);
        let next_block = saved.blocks.iter().map(|b| b.id).max().unwrap_or(0) + 1;
        let cwd = saved.cwd.clone().or_else(|| std::env::var_os("HOME").map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("."));
        let subscriptions = vec![
            cx.subscribe(&registry, move |this, _, e: &RegistryEvent, cx| {
                let mine = match e {
                    RegistryEvent::StatusChanged(id) | RegistryEvent::SessionsChanged(id) => *id == this.connection,
                    RegistryEvent::TxnChanged(key) | RegistryEvent::TxnEnded(key, _) => key.connection == this.connection,
                    _ => false,
                };
                if mine {
                    this.on_state_changed(cx);
                }
            }),
            cx.subscribe_in(&editor, window, |this, _, e: &InputEvent, _, cx| {
                if matches!(e, InputEvent::Change) && this.confirm.is_none() {
                    cx.notify();
                }
            }),
        ];
        let this = Self {
            id,
            me: cx.entity_id(),
            connection,
            console: Console::new(engine),
            engine,
            blocks: saved.blocks,
            next_block,
            selected: None,
            recall: saved.recall,
            editor,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            running: None,
            spool: None,
            cwd,
            aborted: false,
            held: restored && production,
            confirm: None,
            copy_format: CopyFormat::default(),
            copy_menu: None,
            search: None,
            last_run: None,
            #[cfg(feature = "test-support")]
            simulated: None,
            _subscriptions: subscriptions,
        };
        this.scroll.scroll_to_bottom();
        if !this.held {
            this.ensure_connected(cx);
        }
        this
    }

    pub fn id(&self) -> Uuid {
        self.id
    }

    pub fn connection(&self) -> Uuid {
        self.connection
    }

    pub fn engine(&self) -> Engine {
        self.engine
    }

    pub fn title(&self) -> SharedString {
        "Terminal".into()
    }

    /// Where relative paths resolve when no file is running.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn editor(&self) -> &Entity<EditorState> {
        &self.editor
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn selected_block(&self) -> Option<usize> {
        self.selected
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// A Production terminal restored at launch, waiting for Connect.
    pub fn is_held(&self) -> bool {
        self.held
    }

    pub fn input(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    /// Focuses the prompt; the connection reconnects when it was closed
    /// (decision 8), unless a Production terminal waits for Connect.
    pub fn focus_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| e.focus(window, cx));
        if !self.held {
            self.ensure_connected(cx);
        }
    }

    /// Connect, on a held Production terminal.
    pub fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.held = false;
        self.ensure_connected(cx);
        self.focus_prompt(window, cx);
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
    }

    fn ensure_connected(&self, cx: &mut Context<Self>) {
        let registry = ConnectionRegistry::global(cx);
        if matches!(registry.read(cx).status(self.connection), ConnStatus::Idle | ConnStatus::Failed(_)) {
            let id = self.connection;
            registry.update(cx, |r, cx| r.connect(id, cx));
        }
    }

    fn on_state_changed(&mut self, cx: &mut Context<Self>) {
        if self.aborted && self.txn(cx).is_none() {
            self.aborted = false;
        }
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // The connection
    // -----------------------------------------------------------------------

    /// The server session this terminal holds or used last.
    pub fn session_key(&self, cx: &App) -> Option<SessionKey> {
        let registry = ConnectionRegistry::global(cx).read(cx);
        let me = self.me;
        registry.session_of(me).or_else(|| registry.last_session_of(me, self.connection)).or_else(|| registry.primary(self.connection))
    }

    /// The server's id of that session ("30112").
    pub fn pid(&self, cx: &App) -> Option<String> {
        let key = self.session_key(cx)?;
        let info = ConnectionRegistry::global(cx).read(cx).server_info(key)?.session_id.clone();
        (!info.is_empty()).then_some(info)
    }

    /// The open transaction on this terminal's session.
    pub fn txn(&self, cx: &App) -> Option<TxnSummary> {
        let registry = ConnectionRegistry::global(cx).read(cx);
        let key = registry.session_of(self.me)?;
        let txn = registry.txn(key)?;
        Some(TxnSummary { writes: txn.writes.len(), rows: txn.rows_changed, first_write: txn.writes.get(0), pid: self.pid(cx) })
    }

    pub fn txn_shown(&self, cx: &App) -> TxnShown {
        if self.aborted {
            return TxnShown::Failed;
        }
        match self.txn(cx) {
            Some(t) => TxnShown::Open { writes: t.writes },
            None => TxnShown::Idle,
        }
    }

    pub fn is_production(&self, cx: &App) -> bool {
        ConnectionRegistry::global(cx).read(cx).profile(self.connection).is_some_and(is_production)
    }

    /// Where a run waits for, and gets, a query connection. The one place
    /// to swap for `Connection::open_terminal` once it lands.
    fn acquire(&self, cx: &mut Context<Self>) -> Result<jnana_db::Acquire, String> {
        let me = cx.entity_id();
        let (id, title) = (self.connection, self.title());
        ConnectionRegistry::global(cx).update(cx, |r, _| r.acquire(me, id, title)).map_err(|e| match e {
            jnana_db::AcquireError::Open(m) => m,
            jnana_db::AcquireError::Closed => "Not connected. Reconnect, then run it again.".to_string(),
        })
    }

    /// Gives the connection back (the tab closes).
    pub fn release(&mut self, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        ConnectionRegistry::global(cx).update(cx, |r, cx| r.release(me, cx));
    }

    fn connection_name(&self, cx: &App) -> String {
        ConnectionRegistry::global(cx).read(cx).profile(self.connection).map(|p| p.display_name()).unwrap_or_else(|| "the server".into())
    }

    /// The engine client's prompt now ("nfs=*>").
    pub fn native_prompt(&self, cx: &App) -> String {
        let registry = ConnectionRegistry::global(cx).read(cx);
        let profile = registry.profile(self.connection);
        let info = self.session_key(cx).and_then(|k| registry.server_info(k));
        let database = info.map(|i| i.current_database.clone()).filter(|d| !d.is_empty());
        let database = database.or_else(|| profile.map(|p| p.database.clone())).unwrap_or_default();
        let user = info.map(|i| i.current_user.clone()).filter(|u| !u.is_empty());
        let user = user.or_else(|| profile.map(|p| p.user.clone())).unwrap_or_default();
        let txn = match self.txn_shown(cx) {
            TxnShown::Idle => PromptTxn::Idle,
            TxnShown::Open { .. } => PromptTxn::Open,
            TxnShown::Failed => PromptTxn::Failed,
        };
        self.console.prompt(&PromptState { database, user, txn })
    }

    // -----------------------------------------------------------------------
    // Input
    // -----------------------------------------------------------------------

    fn set_input(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let line = text.lines().count().saturating_sub(1) + usize::from(text.ends_with('\n'));
        let character = if text.ends_with('\n') { 0 } else { text.lines().last().map_or(0, |l| l.encode_utf16().count()) };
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
        let text = self.input(cx);
        if self.console.completeness(&text) == Completeness::NeedMore {
            self.editor.update(cx, |e, cx| e.insert("\n", window, cx));
            return;
        }
        self.submit(&text, window, cx);
    }

    fn on_new_line(&mut self, _: &crate::NewLine, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| e.insert("\n", window, cx));
    }

    /// Runs `text` as typed at the prompt (the prompt is cleared).
    pub fn submit(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        if self.running.is_some() || self.held {
            return;
        }
        self.recall.push(text);
        self.set_input("", window, cx);
        self.launch(text.trim_end().to_string(), window, cx);
    }

    fn on_history_up(&mut self, _: &crate::HistoryUp, window: &mut Window, cx: &mut Context<Self>) {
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
        let text = self.input(cx);
        let last_line = self.editor.read(cx).cursor_position().line as usize >= text.lines().count().saturating_sub(1);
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
        if self.running.is_some() {
            self.cancel(cx);
        } else if self.confirm.is_some() {
            self.dismiss_confirm(cx);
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
        if let Some(ix) = self.selected {
            self.scroll.scroll_to_item(ix);
        }
        cx.notify();
    }

    pub fn select_block(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        self.selected = ix.filter(|i| *i < self.blocks.len());
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Copy
    // -----------------------------------------------------------------------

    fn on_copy_block(&mut self, _: &crate::CopyBlock, window: &mut Window, cx: &mut Context<Self>) {
        let has_text_selection = !self.editor.read(cx).selected_text().to_string().is_empty();
        match self.selected {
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
        cx.write_to_clipboard(ClipboardItem::new_string(block.copy(part)));
        self.copy_menu = None;
        cx.notify();
    }

    pub fn copy_format(&self) -> CopyFormat {
        self.copy_format
    }

    pub fn copy_menu_open(&self) -> bool {
        self.copy_menu.is_some()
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
        let search = cx.new(|cx| HistorySearch::new(connection, initial.trim(), window, cx));
        let sub = cx.subscribe_in(&search, window, |this, _, e: &SearchEvent, window, cx| {
            this.search = None;
            match e {
                SearchEvent::Put(sql) => this.set_input(sql, window, cx),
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
    // Commit gate
    // -----------------------------------------------------------------------

    /// Commit or Roll back the open transaction (the gate's buttons).
    pub fn end_transaction(&mut self, commit: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.submit(if commit { "COMMIT;" } else { "ROLLBACK;" }, window, cx);
    }

    fn dismiss_confirm(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.confirm.take()
            && let Some(b) = self.blocks.iter_mut().find(|b| b.id == c.block)
        {
            b.lines.push(Line::muted("Not run."));
        }
        cx.notify();
    }

    /// Run anyway, after the gate asked.
    pub fn confirm_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.confirm.take() else { return };
        let Some(block) = self.blocks.iter_mut().find(|b| b.id == c.block) else { return };
        block.mark = Mark::Running;
        let id = c.block;
        let task = cx.spawn_in(window, async move |this, cx| {
            run_sql(&this, id, c.sql, None, Some(c.token), cx).await;
            _ = this.update_in(cx, |this, window, cx| this.finish(id, window, cx));
        });
        self.start_running(id, task, cx);
    }

    pub fn confirming(&self) -> bool {
        self.confirm.is_some()
    }

    // -----------------------------------------------------------------------
    // Running
    // -----------------------------------------------------------------------

    fn start_running(&mut self, block: u64, task: Task<()>, cx: &mut Context<Self>) {
        self.running = Some(Running { block, handle: None, cancelling: false, outcome: Mark::Ok, started: Instant::now(), _task: task });
        self.scroll.scroll_to_bottom();
        cx.emit(TerminalEvent::RunningChanged);
        cx.notify();
    }

    fn launch(&mut self, input: String, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_block;
        self.next_block += 1;
        self.blocks.push(Block::new(id, self.native_prompt(cx), input.clone()));
        self.selected = None;
        let steps: VecDeque<(Step, Option<PathBuf>)> = self.console.parse(&input).into_iter().map(|s| (s, None)).collect();
        let task = cx.spawn_in(window, async move |this, cx| {
            let mut queue = steps;
            while let Some((step, base)) = queue.pop_front() {
                let Some(more) = run_step(&this, id, step, base, cx).await else { return };
                for s in more.into_iter().rev() {
                    queue.push_front(s);
                }
                if this.read_with(cx, |t, _| t.running.as_ref().is_none_or(|r| r.cancelling)).unwrap_or(true) {
                    break;
                }
            }
            _ = this.update_in(cx, |this, window, cx| this.finish(id, window, cx));
        });
        self.start_running(id, task, cx);
    }

    /// Esc / ⌃C while running: asks the server to cancel; a run that can't
    /// be reached (still waiting) stops at once.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        let Some(running) = self.running.as_mut() else { return };
        running.cancelling = true;
        match &running.handle {
            Some(handle) if !handle.is_finished() => {
                let canceller = handle.canceller();
                let request = jnana_ui::on_tokio(cx, async move { canceller.cancel().await });
                cx.spawn(async move |_, _| {
                    let _ = request.await;
                })
                .detach();
            }
            _ => {
                // Nothing reached the server yet (or a simulated run): stop here.
                let id = running.block;
                self.running = None;
                self.end_block(id, Mark::Cancelled, cx);
            }
        }
        cx.notify();
    }

    fn block_mut(&mut self, id: u64) -> Option<&mut Block> {
        self.blocks.iter_mut().find(|b| b.id == id)
    }

    fn push_lines(&mut self, id: u64, lines: Vec<Line>, outcome: Mark, cx: &mut Context<Self>) {
        if let Some(r) = self.running.as_mut().filter(|r| r.block == id) {
            r.outcome = worse(r.outcome, outcome);
        }
        if let Some(b) = self.block_mut(id) {
            b.lines.extend(lines);
        }
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn finish(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(running) = self.running.take_if(|r| r.block == id) else { return };
        let mark = if running.cancelling {
            Mark::Cancelled
        } else if self.confirm.as_ref().is_some_and(|c| c.block == id) {
            Mark::Refused
        } else {
            running.outcome
        };
        if let Some(b) = self.block_mut(id) {
            b.elapsed = running.started.elapsed();
        }
        self.end_block(id, mark, cx);
        if self.focus.contains_focused(window, cx) {
            self.focus_prompt(window, cx);
        }
    }

    fn end_block(&mut self, id: u64, mark: Mark, cx: &mut Context<Self>) {
        let spool = self.spool.clone();
        let Some(b) = self.block_mut(id) else { return };
        b.mark = mark;
        if mark == Mark::Cancelled {
            b.lines.push(Line::new(LineKind::Muted, "Cancelled."));
        }
        let now = chrono::Local::now();
        b.finished = Some(now);
        let (elapsed, text) = (b.elapsed, format!("{} {}\n{}", b.prompt, b.input, b.output_text()));
        if let Some(path) = spool
            && let Err(e) = files::append_output(&path, &text)
        {
            self.push_lines(id, vec![Line::new(LineKind::Error, format!("Could not write to {}: {e}", path.display()))], Mark::Ok, cx);
        }
        self.last_run = Some((mark, elapsed, now));
        self.save(cx);
        cx.emit(TerminalEvent::RunningChanged);
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
    }

    fn save(&self, cx: &App) {
        store::save(self.id, &self.blocks, &self.recall, Some(&self.cwd), cx);
    }

    /// Forgets the saved blocks (the tab was closed, not the app).
    pub fn forget(&self, cx: &App) {
        store::forget(self.id, cx);
    }

    pub fn last_run(&self) -> Option<(Mark, Duration, chrono::DateTime<chrono::Local>)> {
        self.last_run
    }

    /// Runs `sql` with `token` (after a confirmation) on the connection, or
    /// the simulated answer.
    fn start_sql(&mut self, sql: &str, file: Option<PathBuf>, token: Option<ConfirmToken>, cx: &mut Context<Self>) -> Result<Pending, String> {
        #[cfg(feature = "test-support")]
        if let Some(sim) = &self.simulated {
            return Ok(Pending::Simulated(sim(sql)));
        }
        let _ = sql;
        let acquire = self.acquire(cx)?;
        let row_limit = ConnectionRegistry::global(cx).read(cx).row_limit(cx);
        Ok(Pending::Live { acquire, row_limit, req: RunRequest { token, source_file: file, ..RunRequest::default() } })
    }

    /// Writes a run's results into block `id`; the last result's table.
    fn take_gated(&mut self, id: u64, sql: &str, gated: Gated<Vec<StatementResult>>, cx: &mut Context<Self>) -> Option<Table> {
        let name = self.connection_name(cx);
        match gated {
            Gated::Ran(results) => {
                let mut table = None;
                let txn_open = self.txn(cx).is_some();
                for r in results {
                    let (lines, mark) = self.result_lines(&r);
                    if let Some(b) = self.block_mut(id) {
                        b.statements.push(r.sql.clone());
                        if let Outcome::Rows(rows) = &r.outcome {
                            let t = Table::from_result(rows);
                            b.table = Some(t.clone());
                            table = Some(t);
                        }
                    }
                    if mark == Mark::Error && self.engine == Engine::Postgres && txn_open {
                        self.aborted = true;
                    }
                    if is_txn_end(&r.sql) && mark != Mark::Error {
                        self.aborted = false;
                    }
                    self.push_lines(id, lines, mark, cx);
                }
                cx.emit(TerminalEvent::StateChanged);
                table
            }
            Gated::NeedsConfirmation(c) => {
                let mut lines: Vec<Line> = c
                    .reasons
                    .iter()
                    .map(|r| {
                        Line::new(
                            LineKind::Note,
                            match r {
                                jnana_db::Reason::UnboundedWrite { verb, table } => {
                                    format!("{verb} has no WHERE: it changes every row of {}.", table.as_deref().unwrap_or("the table"))
                                }
                                jnana_db::Reason::ImplicitCommit { verb, .. } => {
                                    format!("{verb} commits at once on {name}; it can't be rolled back.")
                                }
                                jnana_db::Reason::AnalyzeRuns { verb } => format!("EXPLAIN ANALYZE runs the {verb}."),
                            },
                        )
                    })
                    .collect();
                lines.push(Line::muted("Run anyway, or Esc to leave it."));
                self.confirm = Some(PendingConfirm { block: id, sql: sql.to_string(), token: c.token });
                self.push_lines(id, lines, Mark::Refused, cx);
                None
            }
            Gated::Refused(r) => {
                self.push_lines(
                    id,
                    vec![Line::new(LineKind::Refused, format!("Not run: {}", r.message)), Line::muted(format!("Nothing was sent to {name}."))],
                    Mark::Refused,
                    cx,
                );
                None
            }
        }
    }

    fn result_lines(&self, r: &StatementResult) -> (Vec<Line>, Mark) {
        match &r.outcome {
            Outcome::Rows(rows) => (self.console.format(rows).lines().map(Line::out).collect(), Mark::Ok),
            Outcome::Affected(n) => (vec![Line::out(affected(self.engine, &r.sql, *n))], Mark::Ok),
            Outcome::Error(m) | Outcome::Unknown(m) => (m.lines().map(|l| Line::new(LineKind::Error, l)).collect(), Mark::Error),
        }
    }

    // -----------------------------------------------------------------------
    // Test support
    // -----------------------------------------------------------------------

    /// Runs answer from `answer` instead of a server (headless tests).
    #[cfg(feature = "test-support")]
    pub fn simulate(&mut self, answer: Simulated) {
        self.simulated = Some(answer);
    }
}

/// What `start_sql` hands the run.
enum Pending {
    Live { acquire: jnana_db::Acquire, row_limit: usize, req: RunRequest },
    #[cfg(feature = "test-support")]
    Simulated(Option<Gated<Vec<StatementResult>>>),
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

fn is_production(p: &jnana_db::ConnectionProfile) -> bool {
    p.environment == Some(jnana_db::Environment::Production)
}

fn is_txn_end(sql: &str) -> bool {
    matches!(jnana_db::sql::first_keyword(sql).as_str(), "ROLLBACK" | "COMMIT" | "END" | "ABORT")
}

/// The engine client's line for a statement that changed rows.
fn affected(engine: Engine, sql: &str, n: u64) -> String {
    let words = jnana_db::sql::leading_keywords(sql, 2);
    let verb = words.first().cloned().unwrap_or_default();
    let dml = matches!(verb.as_str(), "INSERT" | "UPDATE" | "DELETE" | "MERGE");
    match engine {
        Engine::Postgres if verb == "INSERT" => format!("INSERT 0 {n}"),
        Engine::Postgres if dml => format!("{verb} {n}"),
        Engine::Postgres => words.join(" "),
        Engine::MySql => format!("Query OK, {n} {} affected", if n == 1 { "row" } else { "rows" }),
        Engine::Oracle if dml => {
            let done = match verb.as_str() {
                "INSERT" => "created",
                "UPDATE" => "updated",
                "DELETE" => "deleted",
                _ => "merged",
            };
            format!("{n} {} {done}.", if n == 1 { "row" } else { "rows" })
        }
        Engine::Oracle => match verb.as_str() {
            "COMMIT" => "Commit complete.".into(),
            "ROLLBACK" => "Rollback complete.".into(),
            _ => "Statement processed.".into(),
        },
    }
}

/// One step of block `id`; more steps to run first (a file's statements),
/// or `None` when the tab is gone.
async fn run_step(
    this: &WeakEntity<TerminalTab>,
    id: u64,
    step: Step,
    base: Option<PathBuf>,
    cx: &mut AsyncWindowContext,
) -> Option<Vec<(Step, Option<PathBuf>)>> {
    let push = |lines: Vec<Line>, mark: Mark, cx: &mut AsyncWindowContext| {
        this.update(cx, |t, cx| t.push_lines(id, lines, mark, cx)).ok()
    };
    let (cwd, name) = this.read_with(cx, |t, cx| (t.cwd.clone(), t.connection_name(cx))).ok()?;
    let resolve = |p: &Path| files::resolve(p, base.as_deref(), &cwd);
    let nothing_sent = Line::muted(format!("Nothing was sent to {name}."));
    match step {
        Step::Sql { text, .. } => {
            run_sql(this, id, text, base.clone(), None, cx).await?;
        }
        Step::Output(text) => {
            if !text.is_empty() {
                push(text.lines().map(Line::out).collect(), Mark::Ok, cx)?;
            }
        }
        Step::Meta(m) => {
            push(vec![Line::new(LineKind::Refused, format!("{} isn't available yet.", m.command)), nothing_sent], Mark::Refused, cx)?;
        }
        Step::Refused { why, instead, .. } => {
            let mut out = vec![Line::new(LineKind::Refused, format!("Not run: {why}"))];
            if !instead.is_empty() {
                out.push(Line::muted(instead));
            }
            out.push(nothing_sent);
            push(out, Mark::Refused, cx)?;
        }
        Step::Unsupported { command } => {
            push(vec![Line::new(LineKind::Refused, format!("{command} isn't supported in Jnana's terminal yet.")), nothing_sent], Mark::Refused, cx)?;
        }
        Step::Edit { text } => {
            this.update(cx, |t, cx| {
                let text = if text.trim().is_empty() {
                    t.blocks.iter().rev().find_map(|b| b.statements.last().cloned()).unwrap_or_default()
                } else {
                    text
                };
                cx.emit(TerminalEvent::EditInScratch { connection: t.connection, text });
                t.push_lines(id, vec![Line::muted(format!("Opened in the {name} scratch tab."))], Mark::Ok, cx);
            })
            .ok()?;
        }
        Step::File(op) => return run_file(this, id, op, base.clone(), &resolve, cx).await,
    }
    Some(Vec::new())
}

async fn run_file(
    this: &WeakEntity<TerminalTab>,
    id: u64,
    op: FileOp,
    base: Option<PathBuf>,
    resolve: &dyn Fn(&Path) -> PathBuf,
    cx: &mut AsyncWindowContext,
) -> Option<Vec<(Step, Option<PathBuf>)>> {
    let push = |lines: Vec<Line>, mark: Mark, cx: &mut AsyncWindowContext| this.update(cx, |t, cx| t.push_lines(id, lines, mark, cx)).ok();
    let failed = |path: &Path, e: std::io::Error| vec![Line::linked(LineKind::Error, format!("{}: {e}", path.display()), path.to_path_buf())];
    match op {
        FileOp::Execute { path, relative } => {
            // Decision 11: relative paths resolve from the folder of the file
            // being run, for `\i` as for `\ir`.
            let _ = relative;
            let path = resolve(&path);
            match files::read_text(&path) {
                Err(e) => push(failed(&path, e), Mark::Error, cx)?,
                Ok(text) => {
                    let steps = this.update(cx, |t, _| t.console.parse(&text)).ok()?;
                    let n = steps.iter().filter(|s| matches!(s, Step::Sql { .. })).count();
                    let header = format!("{} · {n} {}", path.display(), if n == 1 { "statement" } else { "statements" });
                    push(vec![Line::linked(LineKind::Muted, header, path.clone())], Mark::Ok, cx)?;
                    let folder = path.parent().map(Path::to_path_buf);
                    let mut out = Vec::new();
                    let mut i = 0;
                    for s in steps {
                        if let Step::Sql { text, .. } = &s {
                            i += 1;
                            let first = text.lines().next().unwrap_or_default();
                            out.push((Step::Output(String::new()), folder.clone()));
                            out.push((Step::Output(format!("{i} of {n}   {first}")), folder.clone()));
                        }
                        out.push((s, folder.clone()));
                    }
                    return Some(out);
                }
            }
        }
        FileOp::LoadStatement { path } => {
            let path = resolve(&path);
            match files::read_text(&path) {
                Err(e) => push(failed(&path, e), Mark::Error, cx)?,
                Ok(text) => {
                    this.update_in(cx, |t, window, cx| t.set_input(text.trim_end(), window, cx)).ok()?;
                    push(vec![Line::linked(LineKind::Muted, format!("Loaded {} into the prompt.", path.display()), path)], Mark::Ok, cx)?;
                }
            }
        }
        FileOp::WriteOutput { path: None } => {
            let was = this.update(cx, |t, _| t.spool.take()).ok()?;
            let text = match was {
                Some(p) => vec![Line::linked(LineKind::Muted, format!("Output comes back here; {} is closed.", p.display()), p)],
                None => vec![Line::muted("Output already comes here.")],
            };
            push(text, Mark::Ok, cx)?;
        }
        FileOp::WriteOutput { path: Some(path) } => {
            let path = resolve(&path);
            match files::start_output(&path) {
                Err(e) => push(failed(&path, e), Mark::Error, cx)?,
                Ok(()) => {
                    this.update(cx, |t, _| t.spool = Some(path.clone())).ok()?;
                    push(
                        vec![
                            Line::linked(LineKind::Out, format!("Output goes to {}", path.display()), path),
                            Line::muted("Results are written there until \\o on its own sends them back here."),
                        ],
                        Mark::Ok,
                        cx,
                    )?;
                }
            }
        }
        FileOp::WriteStatement { path } => {
            let path = resolve(&path);
            let last = this.read_with(cx, |t, _| t.blocks.iter().rev().find_map(|b| b.statements.last().cloned())).ok()?;
            match last {
                None => push(vec![Line::new(LineKind::Refused, "No statement to write yet.")], Mark::Refused, cx)?,
                Some(sql) => match files::write_text(&path, &format!("{sql};\n")) {
                    Err(e) => push(failed(&path, e), Mark::Error, cx)?,
                    Ok(()) => push(vec![Line::linked(LineKind::Out, format!("Wrote the statement to {}", path.display()), path)], Mark::Ok, cx)?,
                },
            }
        }
        FileOp::WriteData { query, path, format } => {
            let path = resolve(&path);
            let table = run_sql(this, id, query, base, None, cx).await?;
            if let Some(table) = table {
                match files::write_data(&path, &table, format) {
                    Err(e) => push(failed(&path, e), Mark::Error, cx)?,
                    Ok(n) => push(
                        vec![Line::out(format!("COPY {n}")), Line::linked(LineKind::Muted, format!("Wrote {n} rows to {}", path.display()), path)],
                        Mark::Ok,
                        cx,
                    )?,
                }
            }
        }
        FileOp::ReadData { path, table, format } => {
            let path = resolve(&path);
            match files::read_data(&path, format) {
                Err(e) => push(failed(&path, e), Mark::Error, cx)?,
                Ok(rows) => {
                    let engine = this.read_with(cx, |t, _| t.engine).ok()?;
                    let script = insert_script(engine, &table, &rows);
                    push(vec![Line::linked(LineKind::Muted, format!("Reading {} rows from {}", rows.len(), path.display()), path)], Mark::Ok, cx)?;
                    if !script.is_empty() {
                        // Inserts go through the gate like any typed write (Production waits for Commit).
                        run_sql(this, id, script, base, None, cx).await?;
                    }
                }
            }
        }
    }
    Some(Vec::new())
}

/// `\copy t FROM file` until `jnana_db::console::copy_in` lands: one
/// INSERT per row, empty fields as NULL.
fn insert_script(engine: Engine, table: &str, rows: &[Vec<String>]) -> String {
    rows.iter()
        .map(|r| {
            let values: Vec<String> =
                r.iter().map(|v| if v.is_empty() { "NULL".to_string() } else { jnana_db::sql::quote_literal(v, engine) }).collect();
            format!("INSERT INTO {table} VALUES ({});", values.join(", "))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Runs `sql` for block `id` and writes its output there; the last result's
/// table (`Some(None)` when it had none), or `None` when the tab is gone.
async fn run_sql(
    this: &WeakEntity<TerminalTab>,
    id: u64,
    sql: String,
    file: Option<PathBuf>,
    token: Option<ConfirmToken>,
    cx: &mut AsyncWindowContext,
) -> Option<Option<Table>> {
    let pending = this.update(cx, |t, cx| t.start_sql(&sql, file, token, cx)).ok()?;
    let gated = match pending {
        Err(message) => {
            this.update(cx, |t, cx| t.push_lines(id, vec![Line::new(LineKind::Error, message)], Mark::Error, cx)).ok()?;
            return Some(None);
        }
        Ok(Pending::Live { acquire, row_limit, req }) => {
            let lease = match acquire.await {
                Ok(lease) => lease,
                Err(e) => {
                    let message = match e {
                        jnana_db::AcquireError::Open(m) => m,
                        jnana_db::AcquireError::Closed => "Not connected. Reconnect, then run it again.".into(),
                    };
                    this.update(cx, |t, cx| t.push_lines(id, vec![Line::new(LineKind::Error, message)], Mark::Error, cx)).ok()?;
                    return Some(None);
                }
            };
            let (handle, done) = lease.start_script(&sql, row_limit, req);
            drop(lease);
            this.update(cx, |t, _| {
                if let Some(r) = t.running.as_mut().filter(|r| r.block == id) {
                    r.handle = Some(handle);
                }
            })
            .ok()?;
            match done.await {
                Ok(g) => g,
                // The run was dropped before it started.
                Err(_) => return Some(None),
            }
        }
        #[cfg(feature = "test-support")]
        Ok(Pending::Simulated(Some(g))) => g,
        #[cfg(feature = "test-support")]
        Ok(Pending::Simulated(None)) => std::future::pending().await,
    };
    this.update(cx, |t, cx| t.take_gated(id, &sql, gated, cx)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affected_lines_read_like_the_clients() {
        assert_eq!(affected(Engine::Postgres, "update t set a = 1", 42), "UPDATE 42");
        assert_eq!(affected(Engine::Postgres, "insert into t values (1)", 1), "INSERT 0 1");
        assert_eq!(affected(Engine::MySql, "delete from t", 2), "Query OK, 2 rows affected");
        assert_eq!(affected(Engine::Oracle, "update t set a = 1", 1), "1 row updated.");
    }

    #[test]
    fn data_files_load_as_inserts() {
        let rows = vec![vec!["1".to_string(), "it's".into()], vec!["2".into(), String::new()]];
        assert_eq!(insert_script(Engine::Postgres, "t", &rows), "INSERT INTO t VALUES ('1', 'it''s');\nINSERT INTO t VALUES ('2', NULL);");
    }
}
