//! The commit gate and Jnana's questions: Commit or Roll back the open
//! transaction, joining the block that ended it to the write's block, the
//! "Run anyway or Cancel" confirmation and how it was answered, and whose
//! transaction is open.
//!
//! Not here: asking the user about an agent's write (`approval.rs`), the
//! pure helpers (`begins_txn`, `writers`, `end_note`, ... in `tab.rs`), the
//! registry's transaction events (`registry.rs`), drawing the bars
//! (`view.rs`).

use super::*;

impl TerminalTab {
    /// Commit or Roll back the open transaction (the gate's buttons).
    pub fn end_transaction(&mut self, commit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let was_running = self.running.is_some();
        self.submit(if commit { "COMMIT;" } else { "ROLLBACK;" }, window, cx);
        // Its block may join the write's (canvas P12): said as the bar's.
        if !was_running && self.running.is_some() {
            self.end_by_bar = Some(commit);
        }
    }

    /// The user's "Keep open": the open transaction's automatic-rollback
    /// countdown starts again. Nothing is sent or typed, and no agent tool
    /// reaches it.
    pub(super) fn keep_open(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.session()
            && let Some(txn) = session.snapshot().txn
        {
            session.keep_open(txn.id);
        }
        cx.notify();
    }

    /// The connection's Auto-rollback time, which "Keep open" gives again.
    pub(super) fn keep_limit(&self, cx: &App) -> Option<std::time::Duration> {
        ConnectionRegistry::global(cx).read(cx).profile(self.connection).and_then(|p| p.auto_rollback)
    }

    /// Canvas P12–P14: the block `id` that just ended your one-write
    /// transaction (COMMIT or ROLLBACK, typed or the bar's) joins the
    /// write's block, with its BEGIN when you typed one. Also while an
    /// agent waits on it (live check: the waiting bar's Roll back made a
    /// block of its own): the bar shows only then, so its buttons always
    /// end a transaction an agent waits on.
    pub(super) fn join_txn_end(&mut self, id: u64, by_bar: Option<bool>, cx: &mut Context<Self>) {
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
    pub(super) fn refer_to(&mut self, joined: u64, folded: &[u64]) {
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

    /// The agent's stop leaves the question: not run.
    pub fn dismiss_confirm(&mut self, cx: &mut Context<Self>) {
        self.dismiss_confirm_by(ConfirmBy::Agent, cx);
    }

    /// Leaves the question (Esc, Cancel, another run): its statement is not
    /// run, and the block says how it was answered.
    pub fn dismiss_confirm_by(&mut self, by: ConfirmBy, cx: &mut Context<Self>) {
        if let Some(c) = self.confirm.take() {
            match by {
                ConfirmBy::Click | ConfirmBy::Key | ConfirmBy::Esc => jnana_connections::acts::by_user(cx.entity_id(), jnana_connections::acts::Did::Denied, cx),
                ConfirmBy::Agent => {}
                _ => jnana_connections::acts::unanswered(cx.entity_id(), cx),
            }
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
    /// opened: (the agent's, by its name; yours).
    pub fn txn_writers(&self) -> (Option<String>, bool) {
        let Some(from) = self.txn_block else { return (None, false) };
        writers(self.blocks.iter().filter(|b| b.id >= from), self.engine)
    }

    /// Whether the open transaction was an agent's own until you ran a
    /// statement in it.
    pub fn took_agents_txn(&self) -> bool {
        let Some(from) = self.txn_block else { return false };
        let blocks = self.blocks.iter().filter(|b| b.id >= from);
        you_ran(blocks.clone()) && self.opening_agent(blocks).is_some()
    }

    /// The agent whose statement opened the transaction, `blocks` being those
    /// since it was first seen. The session says whether an agent's did; their
    /// order can't (yours may have no block, or come late). With no session
    /// (a simulated terminal), the blocks' own words are all there is.
    fn opening_agent<'a>(&self, blocks: impl Iterator<Item = &'a crate::Block> + Clone) -> Option<String> {
        let Some(session) = self.session() else { return agent_opened(blocks, self.engine) };
        if !session.agent_opened_txn() {
            return None;
        }
        blocks.filter(|b| b.run_by == block::RunBy::Agent).find_map(|b| b.agent.as_ref().map(|a| a.name.clone()))
    }

    /// The agent whose own transaction is open here: it began it on
    /// purpose (its BEGIN / START TRANSACTION), or its write opened it, and
    /// you have run nothing in it. The user's decision (13 Dec): it is the
    /// agent's to end: no Commit bar for it, its COMMIT or ROLLBACK runs.
    pub fn agent_own_txn(&self) -> Option<String> {
        let from = self.txn_block?;
        // A change of yours that no block's statements show: rows brought in
        // with \copy.
        if self.session().is_some_and(|s| s.persons_change_open()) {
            return None;
        }
        let blocks = self.blocks.iter().filter(|b| b.id >= from);
        if self.session().is_none() {
            return agent_began(blocks, self.engine);
        }
        if you_ran(blocks.clone()) {
            return None;
        }
        self.opening_agent(blocks)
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
        jnana_connections::acts::by_user(cx.entity_id(), jnana_connections::acts::Did::Allowed, cx);
        self.last_confirm = Some((c.block, ConfirmAnswer::RunAnyway, by));
        let Some(block) = self.block_mut(c.block) else { return };
        block.mark = Mark::Running;
        block.finished = None;
        // Answered: the hint goes; the question's notes stay above the run.
        block.lines.retain(|l| !(l.kind == LineKind::Muted && l.text == RUN_ANYWAY_HINT));
        block.lines.push(Line::muted(by.line(ConfirmAnswer::RunAnyway)));
        let id = c.block;
        let task = cx.spawn_in(window, async move |this, cx| {
            let _ = run_step(&this, id, c.queued, Some(c.token), cx).await;
            _ = this.update_in(cx, |this, window, cx| this.finish(id, window, cx));
        });
        self.start_running(id, task, cx);
    }

    pub fn confirming(&self) -> bool {
        self.confirm.is_some()
    }

    /// Whether the question waiting is about an agent's own statement: the
    /// only one its `stop` may leave.
    pub fn confirming_agents(&self) -> bool {
        self.confirm.as_ref().is_some_and(|c| self.blocks.iter().any(|b| b.id == c.block && b.run_by == block::RunBy::Agent))
    }
}
