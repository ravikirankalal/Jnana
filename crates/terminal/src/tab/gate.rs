//! The commit gate and Jnana's questions: Commit or Roll back the open
//! transaction, joining the block that ended it to the write's block, the
//! "Run anyway or Cancel" confirmation and how it was answered, and whose
//! transaction is open and in which Autocommit mode an agent runs.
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
}
