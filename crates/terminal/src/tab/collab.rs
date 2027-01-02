//! Working with an agent in one terminal (phase 9, docs/PHASE9.md): who runs
//! the next input, the agent's own input line, ask to run, and the agent's
//! highlights and notes on blocks. The view draws what this keeps; the
//! agents' tools call these methods.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::{App, Context, SharedString, Window};
use jnana_db::{HistoryEntry, Runner};

use super::TerminalTab;
use crate::block::{BlockAgent, BlockName, CodeRunStep, RunBy};

/// Phase 20 (EP6): how long an arriving block's flash holds at its
/// brightest, then how long it fades (1 s in all).
pub(crate) const FLASH_HOLD: Duration = Duration::from_millis(200);
pub(crate) const FLASH_FADE: Duration = Duration::from_millis(800);

/// A block arrived at from the Agent panel ([`TerminalTab::arrive_at_block`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Arrival {
    pub block: u64,
    pub start: Instant,
    /// Reduced motion: no pulse, a steady outline.
    pub steady: bool,
}

/// An arriving block's look: how much of the agent tint shows over the
/// selection fill and how strong its 1 px agent outline is (0 to 1), and
/// whether it still changes (the view asks for the next frame).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ArrivalLook {
    pub tint: f32,
    pub outline: f32,
    pub moving: bool,
}

/// EP6–EP8: full tint and outline for [`FLASH_HOLD`], both fading to
/// nothing over [`FLASH_FADE`], then the plain selection fill. Reduced
/// motion: no tint, the outline at once and kept.
pub(crate) fn arrival_look(elapsed: Duration, steady: bool) -> ArrivalLook {
    if steady {
        return ArrivalLook { tint: 0., outline: 1., moving: false };
    }
    if elapsed < FLASH_HOLD {
        return ArrivalLook { tint: 1., outline: 1., moving: true };
    }
    let into = (elapsed - FLASH_HOLD).as_secs_f32() / FLASH_FADE.as_secs_f32();
    if into >= 1. {
        return ArrivalLook { tint: 0., outline: 0., moving: false };
    }
    let w = 1. - into;
    ArrivalLook { tint: w, outline: w, moving: true }
}

/// A block's state as its margin says it (phase 19 statuses), for the
/// Agent panel's rows (phase 20).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarginStatus {
    /// Running for this long.
    Running(Duration),
    /// Jnana's question on it waits for the user.
    Waiting,
    Refused,
    NotRun,
    Cancelled,
    /// Its transaction state (✓ Committed, ○ Uncommitted, ↺ Rolled back, …).
    Txn(crate::block::TxnState),
    /// Ran, with no state to say.
    Done,
}

/// A block as the Agent panel reads it ([`TerminalTab::block_facts`]).
#[derive(Debug, Clone, PartialEq)]
pub struct BlockFacts {
    pub status: MarginStatus,
    /// It changed data (the margin's write bar).
    pub writes: bool,
    pub run_time: Option<Duration>,
    pub finished: Option<chrono::DateTime<chrono::Local>>,
    /// Rows its writes changed, when they said.
    pub rows: Option<u64>,
    /// Its error's first line.
    pub error: Option<String>,
    pub txn_end: Option<crate::block::TxnEnd>,
    /// Its query name (the agent's, the user's or Jnana's generated one).
    pub name: Option<String>,
    /// Its statements, only to name their kind; never shown.
    pub statements: Vec<String>,
    pub engine: jnana_db::Engine,
    /// Its piece of its transaction's line (TL1–TL14, ST23), filled by
    /// the reader from the tab's [`TerminalTab::txn_lines`].
    pub txn: Option<crate::block::TxnSeg>,
}

/// The agent's side of a terminal.
#[derive(Default)]
pub(crate) struct Collab {
    /// Run 9: how long the app held the agent's call before it ran, and
    /// why ("to close Preferences"), for its next real run here.
    pub held_next: Option<(std::time::Duration, gpui_kit::SharedString)>,
    /// That hold, taken by `run_as_agent`, for the run it starts.
    pub held_launch: Option<(std::time::Duration, gpui_kit::SharedString)>,
    /// Run 9: while the app holds the agent, what it waits for ("Qa26Bot
    /// is waiting for you to close Preferences"): the strip says it.
    pub hold_words: Option<String>,
    /// The agent's next input, on its own line above the user's prompt.
    pub line: Option<AgentLine>,
    /// A statement the agent put in the user's prompt to run.
    pub ask: Option<Ask>,
    /// The outcome of the last ask, for the agent to read.
    pub last_ask: Option<AskOutcome>,
    /// Who runs the next launched input, and why.
    pub next: Option<NextRun>,
    /// The SQL (as the agent sent it) and step of the ask `last_ask` ends.
    pub last_ask_for: Option<(String, Option<u32>)>,
    /// The agent's write, waiting for the user's OK (`approval.rs`).
    pub approval: Option<super::approval::Approval>,
    /// The answer to the last approval, for the agent to read.
    pub approval_answer: Option<super::approval::ApprovalAnswer>,
    /// What the transaction was shown as on the door card last allowed.
    pub answered_seen: Option<jnana_db::Seen>,
    /// 13 Dec (the user's call, one prompt): the agent's write (its SQL)
    /// held by your open transaction. No card meanwhile: only the Commit
    /// bar says it waits; once the transaction ends it is asked (or runs,
    /// when always allowed).
    pub held_write: Option<String>,
    /// The name the agent sent for its held write (live QA D2: the Commit
    /// bar showed its SQL instead), said on the Commit bar's waiting line.
    pub held_write_name: Option<String>,
    /// The code-run step the held write belongs to (live QA D7): the run's
    /// stop withdraws it, so it never runs or gets a card afterwards.
    pub held_write_run: Option<CodeRunStep>,
    /// What the agent's next run is beyond its reason (approved, added lines).
    pub mark: RunMark,
    /// By block: the agent session that ran it, where the app said.
    pub sessions: std::collections::HashMap<u64, AgentSeen>,
    /// The user's answers, each drawn as one line after block `.0`
    /// (`None`: before the first block).
    pub answers: Vec<(Option<u64>, super::approval::AnswerLine)>,
    /// An answer that lets the agent's next statement run, until its block
    /// starts and it goes under that block.
    pub pending_answer: Option<super::approval::AnswerLine>,
    /// What the user decided on the write card ("Allowed · 18:40"), until
    /// the agent's statement's block starts and its margin says it (WC5).
    pub pending_decided: Option<String>,
    /// The agent a waiting write card is for, when it works in your own
    /// terminal (board AN5: no `agent` here): its program's name.
    pub card_guest: Option<String>,
    /// A card was answered or ended: the prompt comes back, and takes the
    /// focus back if the tab had it (render does it, with the window).
    pub refocus_prompt: bool,
    /// The block the last stop reached and the statements of its input it
    /// left unsent.
    pub stopped_left: Option<(u64, Vec<String>)>,
    /// The stopped block whose statement's outcome is unknown.
    pub unknown_block: Option<u64>,
    /// A test's stop that arrives after the next statement answered.
    #[cfg(feature = "test-support")]
    pub late_stop: bool,
    /// The write card came while the user's focus or text was in the prompt:
    /// the prompt stays shown under the card, as they left it.
    pub prompt_kept: bool,
    /// The user clicked the prompt or the Run box since the ask came: only
    /// then does ↵ in the prompt run it.
    pub ask_armed: bool,
    /// The code-run step an approved statement was asked in, with its step
    /// number: its run keeps the "cN · step M" tag even when the code run
    /// ended while the card waited (QA pass 2).
    pub approved_code_run: Option<(Option<u32>, CodeRunStep)>,
    /// The code-run step the agent's calls belong to now (17d,
    /// `code_run.rs`): stamped on its blocks, asks and cards.
    pub code_run: Option<CodeRunStep>,
    /// The block a code run's stop cancelled (17d): its end reads
    /// "Cancelled. · code run stopped".
    pub code_run_stopped: Option<u64>,
    /// The block whose own lines already say it was cancelled, in Jnana's
    /// words ([`jnana_db::ErrorKind::Cancelled`]): no "Cancelled." after them.
    pub worded_cancel: Option<u64>,
    /// The step's full reference for Activity and history rows (17f): the
    /// session gets it with each of the agent's runs.
    pub code_step_ref: Option<jnana_db::CodeStepRef>,
    /// Stops of an agent's sending, counted (`halt.rs`), and whether an
    /// agent's statement is on its way here now.
    pub halts: u64,
    pub send_pending: bool,
    /// [`RunMark::needs_txn`] of the run being launched.
    pub needs_txn: Option<jnana_db::TxnId>,
    /// The block the session refused because that transaction was gone.
    pub txn_gone: Option<u64>,
}

/// The agent's input line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentLine {
    /// The whole statement, final from the start: typing only reveals it.
    pub text: String,
    /// Recalled from history (⌃R): the line says so, with whose it was.
    pub from_history: Option<RunBy>,
    /// How much of `text` shows (bytes, on a char boundary): all of it once
    /// typed (phase 18, 14).
    pub shown: usize,
    /// When it began typing in, while it still types.
    pub typing_since: Option<Instant>,
    /// How long it takes to type in ([`typing_time`]), set when it starts.
    pub typing_time: Duration,
    /// Its title and reason, shown whole from the first frame.
    pub title: Option<String>,
    pub reason: Option<String>,
}

/// One frame (phase 18, 14).
pub(crate) const TYPING_FRAME: Duration = Duration::from_millis(16);

/// The longest an agent statement takes to type in: the ceiling, not the
/// default (the user's decision).
pub(crate) const TYPING_CEILING: Duration = Duration::from_secs(2);

/// How long the agent's statement takes to type in, by its size (on the
/// trimmed text), its characters spread evenly over it: one word
/// (`commit;`) 500 ms, one line 1 s, each further line 250 ms more, up to
/// [`TYPING_CEILING`] (5 lines and more).
pub(crate) fn typing_time(text: &str) -> Duration {
    let text = text.trim();
    if !text.contains(char::is_whitespace) {
        return Duration::from_millis(500);
    }
    let extra = text.lines().count().saturating_sub(1).min(4) as u32;
    (Duration::from_secs(1) + Duration::from_millis(250) * extra).min(TYPING_CEILING)
}

impl AgentLine {
    /// A line shown whole at once.
    pub fn new(text: String, from_history: Option<RunBy>) -> Self {
        let shown = text.len();
        Self { text, from_history, shown, typing_since: None, typing_time: Duration::ZERO, title: None, reason: None }
    }

    /// A line that types in from nothing, from `now`, over [`typing_time`].
    pub(crate) fn typing(text: String, from_history: Option<RunBy>, now: Instant) -> Self {
        if text.is_empty() {
            return Self::new(text, from_history);
        }
        let typing_time = typing_time(&text);
        Self { shown: 0, typing_since: Some(now), typing_time, ..Self::new(text, from_history) }
    }

    /// Whether all of it shows.
    pub fn is_typed(&self) -> bool {
        self.shown >= self.text.len()
    }

    /// The part that shows now.
    pub fn shown_text(&self) -> &str {
        &self.text[..self.shown.min(self.text.len())]
    }

    /// Shows what the clock says is typed by `now` (QA: by the time since
    /// it began, not by ticks, so a slow frame never holds the text back
    /// from the run that follows on the same clock). True while it still
    /// types.
    pub(crate) fn catch_up(&mut self, now: Instant) -> bool {
        let Some(since) = self.typing_since else {
            return false;
        };
        let chars = self.text.chars().count() as u128;
        let elapsed = now.saturating_duration_since(since).as_millis();
        let typed = (chars * elapsed / self.typing_time.as_millis().max(1)) as usize;
        self.shown = self.text.char_indices().nth(typed).map_or(self.text.len(), |(i, _)| i);
        if self.is_typed() {
            self.typing_since = None;
        }
        !self.is_typed()
    }

    /// The typing time left at `now`.
    pub fn typing_left(&self, now: Instant) -> Duration {
        match self.typing_since {
            // One frame more, so the whole statement paints before it runs.
            Some(since) if !self.is_typed() => (self.typing_time + TYPING_FRAME).saturating_sub(now.saturating_duration_since(since)),
            _ => Duration::ZERO,
        }
    }
}

/// A pending ask to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub sql: String,
    /// The statement as the agent sent it, without the name line.
    pub asked: String,
    /// The name the agent gave it, written above it in the prompt as
    /// `-- jnana: <name>` (phase 12d).
    pub name: String,
    pub reason: String,
    pub step: Option<u32>,
    /// The code-run step that handed it over (17d): the run's end cancels it.
    pub code_run: Option<CodeRunStep>,
    /// The agent that asked, when it asked in your own terminal (board
    /// AN7: no `agent` here): its program's name.
    pub guest: Option<String>,
}

/// What the user did with an ask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskOutcome {
    /// Ran it as block `block`, with the text as it was run; `edited` when
    /// the user changed it (spacing aside).
    Ran { block: u64, sql: String, edited: bool },
    /// The user cleared the prompt (leaving it is the no: there is no
    /// Don't run, board AN).
    Declined,
    /// Nobody ran it before the agent's wait ended
    /// ([`TerminalTab::end_request_unanswered`]): not run, no answer.
    NoAnswer,
}

/// The next launch's kind, reason and step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NextRun {
    pub by: RunBy,
    pub reason: String,
    pub step: Option<u32>,
    pub from_history: bool,
    /// The agent running in the user's own terminal (phase 9c): its name.
    pub guest: Option<String>,
    /// A write the user approved (see [`BlockAgent`]).
    pub approved: Option<String>,
    pub added: Vec<String>,
    /// The agent's names, one per nameable statement (phase 12d).
    pub names: Vec<String>,
    /// An ask's name, when the user runs what the agent put in the prompt.
    pub ask_name: Option<String>,
    pub always_allowed: Option<String>,
    pub sent_by: Option<String>,
    /// The code-run step it is (17d).
    pub code_run: Option<CodeRunStep>,
    /// The agent session it is for.
    pub session: Option<AgentSeen>,
}

/// What the agent's next run is, beyond its reason (issue #85).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunMark {
    pub approved: Option<String>,
    /// Input lines Jnana added (see [`BlockAgent::added`]).
    pub added: Vec<String>,
    /// The agent's query names (MCP `name`), one per nameable statement in
    /// order: commands, BEGIN / COMMIT / ROLLBACK and the lines Jnana adds
    /// are skipped (phase 12d).
    pub names: Vec<String>,
    /// It runs without asking, because the user always allows it: the
    /// block head's Always allowed tag and its line ("Always allowed ·
    /// Claude Code's edits since 16:58").
    pub always_allowed: Option<String>,
    /// Jnana sends it for the agent (see [`BlockAgent::sent_by`]).
    pub sent_by: Option<String>,
    /// The transaction its write or COMMIT builds on: the session refuses
    /// it once that one is gone ([`jnana_db::RunRequest::needs_txn`]).
    pub needs_txn: Option<jnana_db::TxnId>,
    /// The agent's session token: who it is, over a reconnect and also as a
    /// guest in your terminal.
    pub session: Option<String>,
    /// Your word for it, where it ends or may end a transaction that holds
    /// something of yours.
    pub word: Option<jnana_db::Word>,
}

/// The agent session a block ran for, and your word with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentSeen {
    pub token: String,
    pub word: Option<jnana_db::Word>,
}

/// One statement of a terminal's shared history, for the agent's ⌃R.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryHit {
    pub by: RunBy,
    pub sql: String,
    /// Its query name, when it has one (phase 12d): found by it too.
    pub name: Option<String>,
    pub at: Option<chrono::DateTime<chrono::Local>>,
    pub ok: bool,
}

impl TerminalTab {
    /// The agent's name in this terminal.
    pub fn agent_name(&self) -> Option<&str> {
        self.agent.as_ref().map(|a| a.name.as_ref())
    }

    /// Selects block `ix` and scrolls it into view (the Agent page's steps).
    pub fn reveal_block(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        self.select_block(ix, cx);
        if let Some(ix) = self.selected {
            self.aim_at_block(ix);
        }
    }

    /// Phase 20 (EP6–EP8): arriving at block `id` from the Agent panel
    /// (Show in Terminal, ↵, double-click, the pill, a notification). The
    /// block is selected and scrolled into view, and lights in the agent
    /// tint with a 1 px agent outline: it holds [`FLASH_HOLD`], fades over
    /// [`FLASH_FADE`], then keeps the selection fill until the user clicks
    /// or types. Under reduced motion: the fill and outline at once, kept
    /// until the same. False when the block is gone.
    pub fn arrive_at_block(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(ix) = self.block_index(id) else { return false };
        self.reveal_block(Some(ix), cx);
        self.arrival = Some(Arrival { block: id, start: self.clock.now(), steady: cx.reduce_motion() });
        cx.notify();
        true
    }

    /// The block arrived at, and how it looks now (`None`: no arrival).
    pub(crate) fn arrival_look(&self) -> Option<(u64, ArrivalLook)> {
        let a = self.arrival.as_ref()?;
        Some((a.block, arrival_look(self.clock.now().saturating_duration_since(a.start), a.steady)))
    }

    /// Phase 20: block `id` as the Agent panel says it, in the margin's own
    /// terms (its state word, the write bar, the run time), and what its
    /// detail's outcome sentence is made from. Never shown as SQL: the
    /// statements only name its kind ("Update on orders").
    pub fn block_facts(&self, id: u64, cx: &App) -> Option<BlockFacts> {
        use crate::block::{Mark, TxnState};
        let ix = self.block_index(id)?;
        let block = &self.blocks[ix];
        let waits = self.pending_confirm().is_some_and(|(b, ..)| b == id);
        let (txn, bar) = self.block_txn(ix, block, cx);
        let status = match block.mark {
            _ if waits => MarginStatus::Waiting,
            Mark::Running => MarginStatus::Running(self.running.as_ref().filter(|r| r.block == id).map(|r| r.started.elapsed()).unwrap_or_default()),
            Mark::Refused => MarginStatus::Refused,
            Mark::Cancelled if block.denied || block.lines.first().is_some_and(|l| l.text.starts_with("Not run")) => MarginStatus::NotRun,
            Mark::Cancelled => MarginStatus::Cancelled,
            Mark::Error => MarginStatus::Txn(txn.unwrap_or(TxnState::Failed)),
            Mark::Ok => txn.map_or(MarginStatus::Done, MarginStatus::Txn),
        };
        let error = block.db_error.as_ref().map(|e| e.message.clone()).or_else(|| {
            block.lines.iter().find(|l| matches!(l.kind, crate::block::LineKind::Error | crate::block::LineKind::Refused)).map(|l| l.text.clone())
        });
        Some(BlockFacts {
            status,
            writes: bar.is_some() || block.writes(self.engine),
            run_time: Some(block.elapsed).filter(|d| !d.is_zero() && block.mark != Mark::Running),
            finished: block.finished,
            rows: block.rows_changed(),
            error: error.map(|e| e.lines().next().unwrap_or_default().trim().to_string()).filter(|e| !e.is_empty()),
            txn_end: block.txn_end.clone(),
            name: block.name.as_ref().map(|n| n.text.clone()),
            statements: block.statements.clone(),
            engine: self.engine,
            txn: None,
        })
    }

    /// Block `id`'s piece of its transaction's line, out of `lines` (the
    /// tab's [`Self::txn_lines`], read once for many blocks).
    pub fn txn_seg(&self, id: u64, lines: &crate::block::TxnLines) -> Option<crate::block::TxnSeg> {
        self.block_index(id).and_then(|ix| lines.segs.get(ix).cloned().flatten())
    }

    /// A click or a keystroke ends the arrival: the outline goes, and the
    /// selection the arrival made with it.
    pub fn end_arrival(&mut self, cx: &mut Context<Self>) {
        let Some(a) = self.arrival.take() else { return };
        if self.selected.and_then(|ix| self.blocks.get(ix)).is_some_and(|b| b.id == a.block) {
            self.selected = None;
        }
        cx.notify();
    }

    /// Whether blocks show who ran them: an agent worked here.
    pub fn shows_run_kinds(&self) -> bool {
        self.agent.is_some() || self.blocks.iter().any(|b| matches!(b.by(), RunBy::Agent | RunBy::Assisted))
    }

    /// The agent's input line now.
    pub fn agent_line(&self) -> Option<&AgentLine> {
        self.collab.line.as_ref()
    }

    /// Shows the agent's next input on its own line (the user's prompt is
    /// left alone). It types in (phase 18, 14, the user's decision): every
    /// statement over 2 s, its characters spread evenly, the text final
    /// from the start; at once only under reduced motion.
    /// [`Self::agent_line_typing_left`] says how long to wait before
    /// running it; [`Self::describe_agent_line`] adds its title and reason.
    pub fn show_agent_line(&mut self, text: &str, from_history: Option<RunBy>, cx: &mut Context<Self>) {
        if self.agent.is_none() {
            return;
        }
        let now = cx.background_executor().now();
        self.collab.line = Some(if cx.reduce_motion() {
            AgentLine::new(text.to_string(), from_history)
        } else {
            // Drawn frame by frame from the clock ([`Self::type_agent_line`]).
            AgentLine::typing(text.to_string(), from_history, now)
        });
        self.follow(cx);
        cx.notify();
    }

    /// The agent line's title and reason, shown whole at once above the
    /// statement as it types (the step's name and the agent's reason).
    pub fn describe_agent_line(&mut self, title: Option<&str>, reason: Option<&str>, cx: &mut Context<Self>) {
        let clean = |s: Option<&str>| s.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        if let Some(line) = self.collab.line.as_mut() {
            line.title = clean(title);
            line.reason = clean(reason);
            cx.notify();
        }
    }

    /// Before each frame: the agent's line shows what is typed by now; true
    /// while it still types (the view asks for the next frame).
    pub(super) fn type_agent_line(&mut self, cx: &App) -> bool {
        let now = cx.background_executor().now();
        self.collab.line.as_mut().is_some_and(|l| l.catch_up(now))
    }

    /// How long the agent's line still types (zero when it shows whole):
    /// the agent's run waits for it, so a statement runs only once typed.
    pub fn agent_line_typing_left(&self) -> Duration {
        let now = self.clock.now();
        self.collab.line.as_ref().map_or(Duration::ZERO, |l| l.typing_left(now))
    }

    /// Marks the agent's next run: a write the user approved, the lines
    /// Jnana adds, its names.
    pub fn mark_next_run(&mut self, mark: RunMark) {
        self.collab.mark = mark;
    }

    /// Runs `text` for the agent with its reason and step: its own access
    /// applies, and the block says it was the agent's. False when it can't
    /// run now (running, held, empty, not an agent's terminal).
    pub fn run_for_agent(&mut self, text: &str, reason: &str, step: Option<u32>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.run_as_agent(text, reason, step, None, window, cx)
    }

    /// The agent runs `text` in this terminal: its own, or (with `guest`,
    /// its name) one the user opened, where the caller has checked that the
    /// agent may write (the user's session carries no agent access).
    /// Refused (`false`) while Jnana's question on an earlier block waits
    /// for the user: the agent's run never clears it (see
    /// [`Self::agent_run_blocked`] for why).
    pub fn run_as_agent(&mut self, text: &str, reason: &str, step: Option<u32>, guest: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // The hold belongs to this call alone: taken now, so a call that is
        // refused below leaves none behind for the next statement to inherit.
        let held = self.collab.held_next.take();
        if text.trim().is_empty() || self.agent_run_blocked().is_some() || (self.agent.is_none() && guest.is_none()) {
            return false;
        }
        let from_history = self.collab.line.as_ref().is_some_and(|l| l.from_history.is_some());
        self.collab.line = None;
        self.collab.send_pending = false;
        let guest = guest.filter(|_| self.agent.is_none()).map(str::to_string);
        let mark = std::mem::take(&mut self.collab.mark);
        let approved_run = self.collab.approved_code_run.take().filter(|(s, _)| *s == step).map(|(_, run)| run);
        let code_run = self.collab.code_run.clone().or(approved_run);
        // Run 9: the app's hold before this call belongs to this run.
        self.collab.held_launch = held;
        self.collab.needs_txn = mark.needs_txn;
        self.collab.next = Some(NextRun { by: RunBy::Agent, reason: reason.trim().to_string(), step, from_history, guest, approved: mark.approved, added: mark.added, names: mark.names, ask_name: None, always_allowed: mark.always_allowed, sent_by: mark.sent_by, code_run, session: mark.session.map(|token| AgentSeen { token, word: mark.word }) });
        self.launch(text.trim_end().to_string(), window, cx);
        true
    }

    /// Why an agent's run can't start now, if it can't: a statement runs,
    /// the terminal waits for Connect, or Jnana's question ("Run anyway, or
    /// Esc") waits for the user.
    pub fn agent_run_blocked(&self) -> Option<&'static str> {
        if self.running.is_some() {
            Some("a statement is running in this terminal")
        } else if self.held {
            Some("the terminal waits for Connect")
        } else if self.confirm.is_some() {
            Some("Jnana's question on an earlier statement waits for the user (Run anyway, or Esc)")
        } else {
            None
        }
    }

    /// The agent's export (phase 9b): runs `query` again and writes every
    /// row to `path` as CSV (or TSV), as `\\copy (query) to file` does, on
    /// any engine. The block shows the query under a line naming the file.
    #[allow(clippy::too_many_arguments)]
    pub fn export_for_agent(&mut self, query: &str, path: std::path::PathBuf, tsv: bool, reason: &str, step: Option<u32>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if query.trim().is_empty() || self.agent_run_blocked().is_some() || self.agent.is_none() {
            return false;
        }
        let mut format = if tsv { jnana_db::console::DataFormat::text() } else { jnana_db::console::DataFormat::csv() };
        format.header = jnana_db::console::Header::Names;
        if tsv {
            format.null = String::new();
        }
        self.collab.line = None;
        // Who it is for, as the session judges it (`mark_next_run`).
        let mark = std::mem::take(&mut self.collab.mark);
        let session = mark.session.map(|token| AgentSeen { token, word: mark.word });
        self.collab.next = Some(NextRun { by: RunBy::Agent, reason: reason.trim().to_string(), step, from_history: false, guest: None, approved: None, added: Vec::new(), names: Vec::new(), ask_name: None, always_allowed: None, sent_by: None, code_run: self.collab.code_run.clone(), session });
        let query = query.trim().trim_end_matches(';').trim().to_string();
        let shown = path.parent().and_then(|d| d.file_name()).zip(path.file_name()).map_or_else(|| path.display().to_string(), |(d, f)| format!("{}/{}", d.to_string_lossy(), f.to_string_lossy()));
        let input = format!("-- Export every row to {shown}\n{query};");
        let step = jnana_db::console::Step::File(jnana_db::console::FileOp::WriteData { query, path: Some(path), format });
        self.launch_steps(input, vec![step], window, cx);
        true
    }

    /// Puts `sql` in the user's prompt, its name above it as `-- jnana:
    /// <name>` (board TerminalAsk), with the agent's request above that.
    /// Never over the user's unfinished input: a prompt holding any refuses
    /// the ask. The prompt keeps focus where it is (the agent brings Jnana
    /// to the front if it needs to), and ↵ there runs nothing until the
    /// user has clicked the prompt or the Run box. Run with the name line
    /// unchanged, the name stays the agent's; edited, it is
    /// the user's; deleted, Jnana names it.
    /// `guest`: the agent asking in your own terminal (board AN7: the Run
    /// box says its name; no `set_agent`).
    pub fn ask_to_run(&mut self, sql: &str, name: &str, reason: &str, step: Option<u32>, guest: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if self.agent.is_none() && guest.is_none() {
            return Err("not an agent's terminal".into());
        }
        let guest = guest.filter(|_| self.agent.is_none()).map(str::to_string);
        if self.collab.ask.is_some() {
            return Err("the user hasn't answered your last ask yet: call ask_to_run again with the same sql to keep waiting for it".into());
        }
        if !self.input(cx).trim().is_empty() {
            return Err("the user has unfinished input in that prompt, so nothing was put there: ask again once it is empty".into());
        }
        self.collab.ask_armed = false;
        self.collab.last_ask = None;
        self.collab.last_ask_for = None;
        let name = crate::names::clean(name);
        let text = if name.is_empty() { sql.trim().to_string() } else { format!("{}\n{}", crate::names::comment_line(&name), sql.trim()) };
        self.collab.ask = Some(Ask { sql: text.clone(), asked: sql.trim().to_string(), name, reason: reason.trim().to_string(), step, code_run: self.collab.code_run.clone(), guest });
        self.set_input(&text, window, cx);
        self.follow(cx);
        cx.notify();
        Ok(())
    }

    /// Run 9: the app held the agent's call `held.0` before it reached
    /// this terminal, waiting for the user (`held.1`: "to close
    /// Preferences"). The next real run `run_as_agent` starts takes it:
    /// its time includes the hold, and its tooltip says so. `None` clears.
    pub fn set_agent_held(&mut self, held: Option<(std::time::Duration, SharedString)>) {
        self.collab.held_next = held;
    }

    /// Run 9: while the app holds the agent (a dialog of the user's is
    /// open), the strip says what it waits for, as the app words it
    /// ("Qa26Bot is waiting for you to close Preferences"); `None` when
    /// it goes on.
    pub fn set_agent_hold_words(&mut self, words: Option<String>, cx: &mut Context<Self>) {
        let words = words.map(|w| w.trim().to_string()).filter(|w| !w.is_empty());
        if self.collab.hold_words != words {
            self.collab.hold_words = words;
            cx.notify();
        }
    }

    /// The pending ask.
    pub fn ask(&self) -> Option<&Ask> {
        self.collab.ask.as_ref()
    }

    /// What the user did with the last ask (`None` while it waits).
    pub fn ask_outcome(&self) -> Option<&AskOutcome> {
        self.collab.last_ask.as_ref()
    }

    /// The step of the ask of `sql` when it is still the agent's to collect:
    /// waiting for the user, or answered after the agent stopped waiting.
    /// Asking it again then waits on (or returns) that one.
    pub fn ask_open_for(&self, sql: &str) -> Option<Option<u32>> {
        self.collab.ask_open_for(sql)
    }

    /// Takes the ask's outcome for the agent: once taken, asking the same
    /// statement again asks anew.
    pub fn take_ask_outcome(&mut self) -> Option<AskOutcome> {
        self.collab.take_ask_outcome()
    }

    /// [`Self::take_ask_outcome`] for the ask of step `step` alone: another
    /// step's stays for its own.
    pub fn take_ask_outcome_of(&mut self, step: u32) -> Option<AskOutcome> {
        match &self.collab.last_ask_for {
            Some((_, Some(of))) if *of == step => self.collab.take_ask_outcome(),
            _ => None,
        }
    }

    /// Whether an ask's statement sits in the prompt and the user hasn't put
    /// the keyboard on it: ↵ there must not run it.
    pub(super) fn ask_unarmed(&self, window: &Window, cx: &App) -> bool {
        self.collab.ask.is_some() && !self.collab.ask_armed && !self.card_focus.has_focus(window, cx)
    }

    /// The user clicked the prompt or the Run box (`true`), or elsewhere.
    pub(super) fn arm_ask(&mut self, armed: bool, cx: &mut Context<Self>) {
        if self.collab.ask.is_some() && self.collab.ask_armed != armed {
            self.collab.ask_armed = armed;
            cx.notify();
        }
    }

    /// Run (the Run box's button, or ↵ on it) or Don't run.
    pub fn answer_ask(&mut self, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.collab.ask.is_none() {
            return;
        }
        if run {
            let text = self.input(cx);
            self.submit(&text, window, cx);
        } else {
            // QA pass 2: the decline leaves a trace in the transcript, what
            // was not run and that the user chose so.
            if let Some(ask) = self.collab.ask.as_ref() {
                let text = declined_ask_line(&ask.name, &ask.asked, &super::approval::now());
                self.add_answer(super::approval::AnswerLine { text, declined: true });
            }
            self.end_ask(AskOutcome::Declined);
            self.set_input("", window, cx);
            cx.notify();
        }
    }

    /// The agent's wait for its ask of `sql` ended with no answer (board
    /// AN9): the Run box goes, the statement leaves the prompt (↑ brings it
    /// back), the agent's block for it says "⊘ Not run · no answer", and
    /// the prompt is back. The agent's outcome is [`AskOutcome::NoAnswer`].
    /// False when no ask of `sql` waits.
    pub fn end_request_unanswered(&mut self, sql: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(ask) = self.collab.ask.clone().filter(|a| one_line(&a.asked) == one_line(sql)) else { return false };
        let typed = self.input(cx);
        if !typed.trim().is_empty() {
            self.recall.push(&typed);
        }
        let title = (!ask.name.is_empty()).then(|| ask.name.clone());
        self.push_unrun_block(ask.guest.clone(), &ask.asked, title, ask.reason.clone(), ask.step, ask.code_run.clone(), super::approval::NO_ANSWER.to_string(), cx);
        self.end_ask(AskOutcome::NoAnswer);
        self.set_input("", window, cx);
        self.collab.refocus_prompt = true;
        cx.notify();
        true
    }

    /// Takes a waiting ask out of the prompt because `why` (its connection
    /// goes): nothing of it ran, and its block says so.
    pub fn withdraw_ask(&mut self, why: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(sql) = self.collab.ask.as_ref().map(|a| a.asked.clone()) else { return false };
        let Some(ask) = self.collab.ask.clone() else { return false };
        let typed = self.input(cx);
        // What the user typed over it is theirs: kept.
        let theirs = one_line(&typed) != one_line(&sql);
        if theirs && !typed.trim().is_empty() {
            self.recall.push(&typed);
        }
        let title = (!ask.name.is_empty()).then(|| ask.name.clone());
        self.push_unrun_block(ask.guest.clone(), &ask.asked, title, ask.reason.clone(), ask.step, ask.code_run.clone(), format!("Not run \u{00B7} {why}"), cx);
        self.end_ask(AskOutcome::NoAnswer);
        if !theirs {
            self.set_input("", window, cx);
        }
        cx.notify();
        true
    }

    /// The kind of the user's submit: assisted while an ask waits (the
    /// user ran what the agent put there, maybe edited).
    pub(super) fn take_ask_for_submit(&mut self, text: &str) {
        if let Some(ask) = self.collab.ran_ask(text, self.next_block) {
            let ask_name = (!ask.name.is_empty()).then_some(ask.name);
            // A guest's ask keeps its name for the attribution (AN8).
            self.collab.next = Some(NextRun { by: RunBy::Assisted, reason: ask.reason, step: ask.step, from_history: false, guest: ask.guest, approved: None, added: Vec::new(), names: Vec::new(), ask_name, always_allowed: None, sent_by: None, code_run: ask.code_run, session: None });
        }
    }

    /// Stamps a new block with who runs it, and tells the session (the
    /// agent's access applies only to its own runs).
    pub(super) fn stamp_block(&mut self, block: &mut crate::Block) {
        // It runs again: the connection stayed.
        self.closed_by_user = false;
        let next = self.collab.next.take();
        let by = match &next {
            Some(n) => n.by,
            None if block.from_settings => RunBy::Jnana,
            None => RunBy::You,
        };
        block.run_by = by;
        // Run 8: an asked statement you changed before Run.
        block.edited = by == RunBy::Assisted && matches!(self.collab.last_ask, Some(AskOutcome::Ran { block: b, edited: true, .. }) if b == block.id);
        if by == RunBy::Agent {
            self.place_pending_answer(block.id);
            // WC5: what the card decided, in the margin of the run it let
            // through.
            block.decided = self.collab.pending_decided.take();
        }
        let name = self.agent.as_ref().map(|a| a.name.to_string()).or_else(|| next.as_ref().and_then(|n| n.guest.clone()));
        // Its own agent's registered name (17i); a guest's name is the one
        // the app gave for it.
        // Run 7 (B2): a guest's registered name, as the app gave it.
        let display = match self.agent.is_some() {
            true => self.agent_display_name(),
            false => name.as_deref().and_then(|n| self.guest_name(n)),
        }
        .filter(|d| Some(d) != name.as_ref());
        // Which agent session: as the app said it, else the step's (the
        // COMMIT Jnana sends after it).
        let seen = next.as_ref().and_then(|n| {
            n.session.clone().or_else(|| {
                let step = n.step.filter(|_| n.by == RunBy::Agent)?;
                let same = self.blocks.iter().rev().filter(|b| b.agent.as_ref().is_some_and(|a| a.step == Some(step)));
                // Who, never the word: one given for another statement.
                same.filter_map(|b| self.collab.sessions.get(&b.id)).next().map(|seen| AgentSeen { token: seen.token.clone(), word: None })
            })
        });
        if let Some(seen) = seen {
            self.collab.sessions.insert(block.id, seen);
        }
        if let (Some(name), Some(n)) = (name, &next) {
            block.agent = Some(BlockAgent {
                name,
                reason: n.reason.clone(),
                step: n.step,
                from_history: n.from_history,
                approved: n.approved.clone(),
                added: n.added.clone(),
                always_allowed: n.always_allowed.clone(),
                sent_by: n.sent_by.clone(),
                code_run: n.code_run.clone(),
                display,
                autocommit: None,
            });
        }
        if let Some(session) = self.session() {
            let runner = if by == RunBy::Agent { Runner::Agent } else { Runner::User };
            session.set_runner(runner);
            session.set_agent_reason(next.as_ref().filter(|_| by == RunBy::Agent).map(|n| n.reason.as_str()));
            // 17f, 17h: the rows of the agent's run carry its registered
            // name and its code step (nothing on the user's own runs).
            let agents = by == RunBy::Agent && self.agent.is_some();
            session.set_agent_name(self.identity.agent.as_ref().filter(|_| agents).map(|i| i.name.as_ref()));
            session.set_code_step(self.collab.code_step_ref.clone().filter(|_| agents));
        }
    }

    /// The agent highlights rows of a block's result and/or adds a note.
    /// Returns the highlighted rows the user can't see lit now, and why.
    pub fn annotate(&mut self, block: u64, rows: Option<Vec<usize>>, note: Option<String>, by: &str, cx: &mut Context<Self>) -> Result<Option<(Vec<usize>, &'static str)>, String> {
        let highlights = rows.is_some();
        let b = self.block_by_id_mut(block).ok_or_else(|| format!("no block {block} in this terminal"))?;
        if let Some(rows) = rows {
            let n = crate::block::Block::row_lines_in(&b.lines).len();
            if let Some(bad) = rows.iter().find(|r| **r >= n) {
                return Err(format!("block {block} shows {n} result rows; row {bad} is past them (rows are 0-based)"));
            }
            b.highlight = rows;
        }
        if let Some(note) = note {
            let note = note.trim().chars().take(600).collect::<String>();
            b.note = (!note.is_empty()).then_some(note);
            b.note_by = b.note.as_ref().map(|_| by.to_string());
        }
        self.save(cx);
        cx.notify();
        Ok(self.block_by_id(block).filter(|_| highlights).and_then(|b| self.unlit_rows(b, cx)))
    }

    /// Who ran each input of this terminal (newest wins), for ⌃R's kinds.
    pub fn kinds_by_input(&self) -> HashMap<String, RunBy> {
        self.blocks.iter().map(|b| (sql_key(&b.input), b.by())).collect()
    }

    /// The shared history the agent searches (decision 6): this terminal's
    /// inputs with who ran them, then this connection's History from other
    /// tabs (the user's), newest first, filtered by `query` (every word) and
    /// `by`.
    pub fn shared_history(&self, query: &str, by: Option<RunBy>, limit: usize, cx: &App) -> Vec<HistoryHit> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let matches = |sql: &str| {
            let low = sql.to_lowercase();
            words.iter().all(|w| low.contains(w))
        };
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for b in self.blocks.iter().rev() {
            let key = sql_key(&b.input);
            if b.input.trim().is_empty() || !seen.insert(key) {
                continue;
            }
            out.push(HistoryHit { by: b.by(), sql: crate::names::strip_names(&b.input), name: b.name().map(str::to_string), at: b.finished, ok: b.mark == crate::Mark::Ok });
        }
        let entries: Vec<HistoryEntry> = jnana_connections::StatementLog::global(cx).read(cx).history().map(|h| h.recent(Some(self.connection), 500)).unwrap_or_default();
        let names: HashMap<String, BlockName> = crate::names::api::history_names(Some(self.connection), cx).into_iter().collect();
        for e in entries {
            let key = sql_key(&e.sql);
            if seen.insert(key.clone()) {
                out.push(HistoryHit { by: RunBy::You, sql: e.sql, name: names.get(&key).map(|n| n.text.clone()), at: Some(e.at), ok: e.ok });
            }
        }
        out.into_iter().filter(|h| by.is_none_or(|b| h.by == b) && (matches(&h.sql) || h.name.as_deref().is_some_and(|n| matches(&format!("{n} {}", h.sql))))).take(limit).collect()
    }

    /// The user's prompt changed by hand: an ask the user cleared ends as
    /// declined.
    pub(super) fn ask_input_changed(&mut self, cx: &App) {
        if self.collab.ask.is_some() && self.input(cx).trim().is_empty() {
            self.end_ask(AskOutcome::Declined);
        }
    }

    fn end_ask(&mut self, outcome: AskOutcome) {
        self.collab.end_ask(outcome);
    }
}

impl Collab {
    /// See [`TerminalTab::ask_open_for`].
    pub(crate) fn ask_open_for(&self, sql: &str) -> Option<Option<u32>> {
        if let Some(a) = self.ask.as_ref() {
            return (one_line(&a.asked) == one_line(sql)).then_some(a.step);
        }
        match (&self.last_ask, &self.last_ask_for) {
            // One that ended with no answer leaves nothing to collect: the
            // same statement asked again is a new ask.
            (Some(o), Some((asked, step))) if !matches!(o, AskOutcome::NoAnswer) && one_line(asked) == one_line(sql) => Some(*step),
            _ => None,
        }
    }

    /// See [`TerminalTab::take_ask_outcome`].
    pub(crate) fn take_ask_outcome(&mut self) -> Option<AskOutcome> {
        self.last_ask_for = None;
        self.last_ask.take()
    }

    /// Ends the waiting ask, if any, with `outcome` for the agent.
    pub(crate) fn end_ask(&mut self, outcome: AskOutcome) {
        if let Some(ask) = self.ask.take() {
            self.last_ask = Some(outcome);
            self.last_ask_for = Some((ask.asked, ask.step));
        }
    }

    /// The user ran the waiting ask, as `text` (maybe edited), as block
    /// `block`.
    pub(crate) fn ran_ask(&mut self, text: &str, block: u64) -> Option<Ask> {
        let ask = self.ask.take()?;
        self.last_ask = Some(AskOutcome::Ran { block, sql: text.trim_end().to_string(), edited: one_line(text) != one_line(&ask.sql) });
        self.last_ask_for = Some((ask.asked.clone(), ask.step));
        Some(ask)
    }
}

/// An input on one line, for matching History entries to blocks.
pub(crate) fn one_line(sql: &str) -> String {
    sql.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The same statement as History stores it and as a block shows it: one
/// line, without the trailing `;` (History keeps statements without it).
pub(crate) fn sql_key(sql: &str) -> String {
    one_line(sql).trim_end_matches(|c: char| c == ';' || c.is_whitespace()).to_string()
}

/// The transcript's line for an ask the user declined: what was not run
/// (its name, else its statement on one line, shortened) and when.
fn declined_ask_line(name: &str, asked: &str, time: &str) -> String {
    const MAX: usize = 60;
    let what = if name.is_empty() {
        let sql = sql_key(asked);
        if sql.chars().count() > MAX { format!("{}…", sql.chars().take(MAX).collect::<String>()) } else { sql }
    } else {
        format!("\u{201c}{name}\u{201d}")
    };
    format!("Not run. You chose Don't run · {what} · {time}")
}

#[cfg(test)]
mod tests {
    use super::{Ask, AskOutcome, Collab, one_line};

    /// Phase 20 (EP6–EP8): the flash holds 200 ms, fades over 800 ms and
    /// leaves the plain selection; reduced motion is a steady outline.
    #[test]
    fn an_arriving_block_flashes_then_keeps_its_selection() {
        use super::{ArrivalLook, arrival_look};
        use std::time::Duration;
        let at = |ms| arrival_look(Duration::from_millis(ms), false);
        assert_eq!(at(0), ArrivalLook { tint: 1., outline: 1., moving: true });
        assert_eq!(at(199), ArrivalLook { tint: 1., outline: 1., moving: true }, "holds");
        let mid = at(600);
        assert!((mid.tint - 0.5).abs() < 1e-3 && mid.moving, "halfway through the fade: {mid:?}");
        assert_eq!(at(1000), ArrivalLook { tint: 0., outline: 0., moving: false }, "faded after 1 s");
        assert_eq!(at(5000).moving, false);
        for ms in [0, 600, 5000] {
            assert_eq!(arrival_look(Duration::from_millis(ms), true), ArrivalLook { tint: 0., outline: 1., moving: false }, "reduced motion: steady from the start");
        }
    }

    #[test]
    fn a_declined_ask_says_what_was_not_run() {
        assert_eq!(super::declined_ask_line("Count", "SELECT 1;", "15:00"), "Not run. You chose Don't run · \u{201c}Count\u{201d} · 15:00");
        assert_eq!(super::declined_ask_line("", "SELECT 1\n  FROM t;", "15:00"), "Not run. You chose Don't run · SELECT 1 FROM t · 15:00");
        let long = format!("SELECT {}", "x".repeat(100));
        assert!(super::declined_ask_line("", &long, "15:00").contains("…"));
    }

    #[test]
    fn inputs_match_whatever_their_spacing() {
        assert_eq!(one_line("SELECT 1\n  FROM t;"), "SELECT 1 FROM t;");
        assert_eq!(super::sql_key("SELECT 1\n  FROM t ; "), "SELECT 1 FROM t");
    }

    fn asking(sql: &str, step: u32) -> Collab {
        let mut c = Collab::default();
        c.ask = Some(Ask { sql: format!("-- jnana: Count\n{sql}"), asked: sql.into(), name: "Count".into(), reason: "r".into(), step: Some(step), code_run: None, guest: None });
        c
    }

    #[test]
    fn asking_the_same_statement_again_waits_on_the_open_ask() {
        let c = asking("SELECT count(*) FROM t", 4);
        assert_eq!(c.ask_open_for("SELECT count(*)\n  FROM t"), Some(Some(4)));
        assert_eq!(c.ask_open_for("SELECT 1"), None);
    }

    #[test]
    fn an_ask_answered_after_the_agent_stopped_waiting_is_collected_once() {
        let mut c = asking("SELECT 1", 2);
        c.end_ask(AskOutcome::Declined);
        assert_eq!(c.ask_open_for("SELECT 1"), Some(Some(2)));
        assert_eq!(c.take_ask_outcome(), Some(AskOutcome::Declined));
        assert_eq!(c.ask_open_for("SELECT 1"), None, "taken: the same statement asks anew");
    }

    #[test]
    fn a_one_line_statement_types_in_over_one_second_whatever_its_length() {
        use super::{AgentLine, TYPING_FRAME};
        use std::time::Duration;
        let start = std::time::Instant::now();
        let second = Duration::from_secs(1);
        for len in [3usize, 26, 400, 5_000] {
            let text = format!("x {}", "y".repeat(len - 2));
            let mut line = AgentLine::typing(text.clone(), None, start);
            assert_eq!(line.typing_left(start), second + TYPING_FRAME, "{len}: 1 s, and one frame to paint all of it");
            line.catch_up(start + Duration::from_millis(500));
            assert_eq!(line.shown, len / 2, "{len}: half of it at 500 ms, spread evenly");
            assert!(line.catch_up(start + second - Duration::from_millis(1)), "{len}: still typing just before 1 s");
            assert!(!line.catch_up(start + second), "{len}: all of it at 1 s");
            assert_eq!(line.shown_text(), text);
        }
    }

    #[test]
    fn typing_time_follows_the_statement_s_size_up_to_two_seconds() {
        use super::{TYPING_CEILING, typing_time};
        use std::time::Duration;
        let ms = Duration::from_millis;
        assert_eq!(typing_time("commit;"), ms(500), "one word");
        assert_eq!(typing_time("  rollback;\n"), ms(500), "one word, trimmed");
        assert_eq!(typing_time("select count(*) from orders;"), ms(1_000), "one line");
        assert_eq!(typing_time("select id\nfrom orders\nwhere total > 100;"), ms(1_500), "3 lines: 1 s + 2 × 250 ms");
        let ten = (0..10).map(|i| format!("select {i} from dual")).collect::<Vec<_>>().join("\n");
        assert_eq!(typing_time(&ten), TYPING_CEILING, "10 lines: the 2 s ceiling");
        assert_eq!(TYPING_CEILING, ms(2_000));
    }

    #[test]
    fn typing_reveals_the_final_text_on_char_boundaries() {
        use super::{AgentLine, TYPING_FRAME};
        let text = "SELECT 'café' FROM ünïcode_tab WHERE x = 1;".to_string();
        let start = std::time::Instant::now();
        let mut line = AgentLine::typing(text.clone(), None, start);
        assert!(line.catch_up(start), "still typing at 0 ms");
        assert_eq!(line.shown_text(), "", "0 ms: the line opens, caret only");
        let mut frames = 0;
        let mut last = 0;
        let mut at = start;
        loop {
            at += TYPING_FRAME;
            let more = line.catch_up(at);
            frames += 1;
            assert!(line.shown >= last, "it never goes back");
            assert!(text.starts_with(line.shown_text()), "the text is never altered");
            last = line.shown;
            if !more {
                break;
            }
        }
        assert_eq!(line.shown_text(), text);
        assert!(line.is_typed());
        assert_eq!(line.typing_left(at), std::time::Duration::ZERO);
        assert_eq!(frames, 1_000u128.div_ceil(TYPING_FRAME.as_millis()) as usize, "one line: over 1 s of frames");
        // A slow frame (a debug build, a busy machine) jumps to what the
        // clock says, never behind the run.
        let mut slow = AgentLine::typing(text.clone(), None, start);
        slow.catch_up(start + std::time::Duration::from_millis(500));
        assert!(slow.shown_text().chars().count() >= 20, "500 ms: about half");
        assert!(!slow.catch_up(start + std::time::Duration::from_millis(1_500)), "past its time: all of it");
        assert_eq!(slow.shown_text(), text);
        let whole = AgentLine::new(text.clone(), None);
        assert!(whole.is_typed(), "shown whole at once (reduced motion, a card)");
    }

    #[test]
    fn the_name_line_alone_is_not_an_edit() {
        let mut c = asking("SELECT 1", 1);
        c.ran_ask("-- jnana: Count\nSELECT 1\n", 7);
        assert!(matches!(c.take_ask_outcome(), Some(AskOutcome::Ran { block: 7, edited: false, .. })));
        let mut c = asking("SELECT 1", 1);
        c.ran_ask("-- jnana: Count\nSELECT 2", 8);
        assert!(matches!(c.take_ask_outcome(), Some(AskOutcome::Ran { edited: true, .. })));
    }
}
