//! What the tab remembers about the agent that uses it: the agent session,
//! the last agent and its hold on the connection, Release, the commit
//! waiter, the strip's chip, the rolled-back note, and the small running
//! facts (elapsed time, announcements) the strip and shell read.
//!
//! Not here: how an agent's run is asked, allowed and answered
//! (`approval.rs`, `allow.rs`, `collab.rs`), the agent's identity and
//! naming (`identity.rs`), what the strip looks like (`view/agent.rs`).

use super::*;

impl TerminalTab {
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
}
