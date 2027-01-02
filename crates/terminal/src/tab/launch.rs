//! Starting a run, keeping its clock ticking, and stopping it: turning an
//! input into blocks and queued steps, the run's `Running` record, the
//! repaint tick, and every kind of cancel (the user's Esc, an agent's stop).
//!
//! Not here: the async work of a run (`run.rs`), what happens when a block
//! ends and its result is taken (the `finish` family in `tab.rs`), the
//! confirmation card (`tab.rs`), and agent attribution (`approval.rs`,
//! `collab.rs`).

use super::*;

impl TerminalTab {
    /// Adds a block. One older than those a save keeps stays, with its
    /// statement and outcome, and lets its result's rows go.
    pub(super) fn push_block(&mut self, block: Block) {
        self.blocks.push(block);
        // The new block isn't finished, so a save keeps one more before it.
        let old = self.blocks.len().saturating_sub(crate::store::KEEP_BLOCKS + 1);
        for block in &mut self.blocks[..old] {
            block.drop_rows();
        }
    }

    pub(super) fn start_running(&mut self, block: u64, task: Task<()>, cx: &mut Context<Self>) {
        let awake = cx.background_executor().prevent_app_nap("Running a terminal statement");
        self.running = Some(Running {
            block,
            handle: None,
            cancelling: false,
            by_user: false,
            unknown: false,
            watch: false,
            left: Vec::new(),
            outcome: Mark::Ok,
            started: Instant::now(),
            server: None,
            sent: None,
            connecting: Duration::ZERO,
            answered: Duration::ZERO,
            phases: block::RunPhases::default(),
            resumed: None,
            taking: Duration::ZERO,
            rows: 0,
            // An agent's run takes the hold its call had (Run 9).
            held: self.collab.held_launch.take().filter(|_| self.blocks.iter().any(|b| b.id == block && b.run_by == block::RunBy::Agent)),
            needs_txn: self.collab.needs_txn.take().filter(|_| self.blocks.iter().any(|b| b.id == block && b.run_by == block::RunBy::Agent)),
            past_limit: None,
            stop_refused: None,
            _task: task,
            _awake: awake,
        });
        self.ensure_ticking(cx);
        // The user's own ↵ (typed, or an ask they ran) always shows its
        // block; anything else follows only from the foot.
        match self.blocks.iter().find(|b| b.id == block).map(|b| b.run_by) {
            Some(block::RunBy::You | block::RunBy::Assisted) => self.reveal_foot(),
            _ => self.follow(cx),
        }
        // Once, at the start (never per tick, ER5).
        self.announced.push("Running".to_string());
        cx.emit(TerminalEvent::RunningChanged);
        cx.notify();
    }

    /// Repaints while a statement runs ("running 12.4 s", every tenth of a
    /// second) or a transaction is open (its age in the header, every
    /// second); stops by itself when neither shows.
    pub(super) fn ensure_ticking(&mut self, cx: &mut Context<Self>) {
        if self.ticking || (self.running.is_none() && self.txn(cx).is_none()) {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                // Run 9: tenths only in a run's first second; then the
                // clock repaints once a second (it was ten times a second
                // for as long as a run took).
                let every = this
                    .read_with(cx, |t, _| match &t.running {
                        Some(r) if r.started.elapsed() < Duration::from_secs(1) => RUN_TICK,
                        _ => TXN_TICK,
                    })
                    .unwrap_or(TXN_TICK);
                cx.background_executor().timer(every).await;
                let go_on = this
                    .update(cx, |t, cx| {
                        let go_on = t.running.is_some() || t.txn(cx).is_some();
                        if go_on {
                            cx.notify();
                        } else {
                            t.ticking = false;
                        }
                        go_on
                    })
                    .unwrap_or(false);
                if !go_on {
                    break;
                }
            }
        })
        .detach();
    }

    /// An agent's `sql` with its terminator added, where only that is missing
    /// ([`jnana_db::console::Console::terminated`]): what is sent and shown.
    pub fn terminated(&self, sql: &str) -> Option<String> {
        self.console.terminated(sql)
    }

    pub(super) fn launch(&mut self, input: String, window: &mut Window, cx: &mut Context<Self>) {
        self.launch_as(input, false, window, cx);
    }

    /// Runs `input` as a new block; `from_settings`: the settings sheet ran
    /// it, and the block says so.
    pub(super) fn launch_as(&mut self, input: String, from_settings: bool, window: &mut Window, cx: &mut Context<Self>) {
        // An agent's input with no terminator at the end: what's complete
        // runs, the rest stays in the buffer as the client keeps it, and
        // the block says so (an error), never an empty OK.
        let agents = self.collab.next.as_ref().is_some_and(|n| n.by == block::RunBy::Agent);
        // Only a comment after the last statement is nothing to end.
        let comment_left = agents && self.console.only_comment_left(&input);
        let unended = (agents && !comment_left && self.console.completeness(&input) == Completeness::NeedMore).then(|| {
            match (self.console.open_at_end(&input), self.console.risky_to_end(&input)) {
                (Some(open), _) => super::rules::unfinished_text(open),
                (None, Some(why)) => super::rules::unended_text(why),
                (None, None) => no_terminator_text(self.engine),
            }
        });
        let mut steps = self.console.parse(&input);
        if unended.is_some() || comment_left {
            // Nothing of it is kept for later: psql's and mysql's leftover
            // would go back in the user's prompt (SQL*Plus keeps none of a
            // typed input), and the agent's next run starts clean.
            steps.retain(|s| !matches!(s, Step::Input(_)));
        }
        // The name the agent gave the statement that didn't run (the one
        // after those that did), so the block and read_terminal keep it.
        let tail_name = unended.as_ref().and_then(|_| {
            let sent = self.collab.next.as_ref().map(|n| n.names.clone()).unwrap_or_default();
            let agent = self.agent.as_ref().map(|a| a.name.to_string()).or_else(|| self.collab.next.as_ref().and_then(|n| n.guest.clone())).unwrap_or_else(|| "Agent".into());
            let ran = steps.iter().filter(|s| matches!(s, Step::Sql { .. })).count();
            unended_name(&sent, ran, &agent)
        });
        let plan = self.plan_names(&input, &steps, from_settings, cx);
        let id = self.next_block;
        self.next_block += 1;
        let mut block = Block::new(id, self.native_prompt(cx), input.clone());
        block.from_settings = from_settings;
        self.stamp_block(&mut block);
        block.at = Some(self.block_at(cx));
        let mut queued: VecDeque<Queued> = steps.into_iter().zip(plan.names).map(|(s, n)| Queued::named(s, n)).collect();
        // Several statements in one go: one block each, with its own name;
        // the rest wait for the block before them.
        if let Some(pieces) = plan.pieces {
            let mut pieces = pieces.into_iter();
            block.input = pieces.next().unwrap_or(input);
            let first = queued.pop_front();
            self.rest = pieces
                .zip(queued.drain(..))
                .map(|(input, q)| PendingBlock { input, name: q.name.clone(), steps: VecDeque::from([q]), run_by: block.run_by, agent: block.agent.clone() })
                .collect();
            queued.extend(first);
        }
        if let Some(text) = unended {
            match self.rest.back_mut() {
                Some(last) => last.steps.push_back(Queued::named(Step::Error(text), None)),
                // Its own block when nothing ran before it: named as the
                // agent named it.
                None if queued.iter().all(|q| q.name.is_none()) => queued.push_back(Queued::named(Step::Error(text), tail_name)),
                None => queued.push_back(Queued::named(Step::Error(text), None)),
            }
        }
        block.name = block_name(&queued);
        self.push_block(block);
        self.selected = None;
        self.run_queued(id, queued, window, cx);
    }

    /// The next statement of a split input, as its own block.
    pub(super) fn launch_pending(&mut self, next: PendingBlock, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_block;
        self.next_block += 1;
        let mut block = Block::new(id, self.native_prompt(cx), next.input);
        block.run_by = next.run_by;
        block.agent = next.agent;
        block.name = next.name;
        block.at = Some(self.block_at(cx));
        self.push_block(block);
        self.selected = None;
        self.run_queued(id, next.steps, window, cx);
    }

    /// Drops the rest of a split input (a block stopped, or Esc); how many
    /// statements were left.
    pub(super) fn drop_rest(&mut self) -> Vec<String> {
        self.rest.drain(..).map(|p| p.input).collect()
    }

    /// Runs `steps` (built, not parsed) as a new block showing `input`.
    pub(super) fn launch_steps(&mut self, input: String, steps: Vec<Step>, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_block;
        self.next_block += 1;
        let mut block = Block::new(id, self.native_prompt(cx), input);
        self.stamp_block(&mut block);
        block.at = Some(self.block_at(cx));
        self.push_block(block);
        self.selected = None;
        self.run_queued(id, steps.into_iter().map(Queued::typed).collect(), window, cx);
    }

    pub(super) fn run_queued(&mut self, id: u64, steps: VecDeque<Queued>, window: &mut Window, cx: &mut Context<Self>) {
        let task = cx.spawn_in(window, async move |this, cx| {
            run_queue(&this, id, steps, None, cx).await;
        });
        self.start_running(id, task, cx);
    }

    /// Records how many steps a confirmation left behind; whether one waits.
    pub(super) fn note_left(&mut self, block: u64, left: usize, not_run: Vec<String>) -> bool {
        match self.confirm.as_mut().filter(|c| c.block == block) {
            Some(c) => {
                c.left = left;
                c.not_run = not_run;
                true
            }
            None => false,
        }
    }

    /// The Agent panel's Stop on a running row (ST22): cancels block `id`
    /// as Esc would, only while it is the one running.
    pub fn cancel_block(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.running.as_ref().is_some_and(|r| r.block == id) {
            self.cancel(cx);
        }
    }

    /// Esc / ⌃C while running (the user's own stop: the stop button, the
    /// Agent panel's Stop, Disconnect): asks the server to cancel; a run
    /// that can't be reached (still waiting, between `\watch` rounds) stops
    /// at once. Activity says the user stopped it.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.cancel_with(Some(CancelledBy::User), cx);
    }

    /// [`Self::cancel`], asked for by `by` (an agent's `stop` or
    /// `close_terminal`: `CancelledBy::Agent` with its registered name), so
    /// the statement's Activity row says who stopped it.
    pub fn cancel_by(&mut self, by: CancelledBy, cx: &mut Context<Self>) {
        self.cancel_with(Some(by), cx);
    }

    /// The agent working here, by its registered name, as a canceller
    /// (`None` when it registered none: never the client's own name).
    #[cfg(test)]
    pub(super) fn agent_canceller(&self) -> Option<CancelledBy> {
        self.identity.agent.as_ref().map(|i| i.name.to_string()).filter(|n| !n.is_empty()).map(|n| CancelledBy::Agent(n.into()))
    }

    /// What a stop does to the run here, before the server is asked: a
    /// Reset's remaining commands and a split input's remaining statements
    /// are dropped (kept to say so), and the run is stopping. Whether it
    /// already was. `agents`: an agent's stop, which leaves the commands of
    /// the user's settings sheet waiting to run.
    fn mark_stopping(&mut self, agents: bool) -> bool {
        if !agents {
            self.settings_queue.clear();
        }
        let dropped = self.drop_rest();
        let Some(running) = self.running.as_mut() else { return false };
        running.left.extend(dropped);
        std::mem::replace(&mut running.cancelling, true)
    }

    /// For the headless tests: the next statement's answer is held until a
    /// stop (the user's or an agent's) arrives, as one that reaches a server
    /// which already ran it.
    #[cfg(feature = "test-support")]
    pub fn hold_answer_for_stop_for_test(&mut self) {
        self.collab.late_stop = true;
    }

    /// For the headless tests: the held answer arrives.
    #[cfg(feature = "test-support")]
    pub fn release_answer_for_test(&mut self) {
        self.collab.late_stop = false;
    }

    /// For the headless tests: what a server session says at the running
    /// statement's time limit when it leaves it running.
    #[cfg(feature = "test-support")]
    pub fn simulate_past_limit(&mut self, words: &str, cx: &mut Context<Self>) {
        if let Some(block) = self.running.as_ref().map(|r| r.block) {
            self.say_past_limit(block, Some(words.into()), cx);
        }
    }

    /// Whether that answer is still held: no stop has arrived.
    #[cfg(feature = "test-support")]
    pub(super) fn holds_answer_for_stop(&mut self) -> bool {
        let held = self.collab.late_stop && self.running.as_ref().is_some_and(|r| !r.cancelling);
        self.collab.late_stop &= held;
        held
    }

    pub(super) fn cancel_with(&mut self, by: Option<CancelledBy>, cx: &mut Context<Self>) {
        // An agent's stop, or any stop while its statement is on its way:
        // that statement is not sent either.
        if matches!(by, Some(CancelledBy::Agent(_))) || self.collab.send_pending {
            self.halt_agent_send();
        }
        let again = self.mark_stopping(matches!(by, Some(CancelledBy::Agent(_))));
        let Some(running) = self.running.as_mut() else { return };
        if !again {
            running.by_user = by == Some(CancelledBy::User);
        }
        running.stop_refused = None;
        #[cfg(any(test, feature = "test-support"))]
        if let Some(words) = &self.simulated_stop_refusal {
            running.stop_refused = Some(words.clone());
            cx.notify();
            return;
        }
        // The statement's answer is here, or being followed up: it ran, and
        // the run ends by itself saying so. A second stop ends it at once.
        let answered = !again && !running.watch && running.sent.is_some();
        match &running.handle {
            Some(handle) if handle.is_finished() && answered => {}
            // A test's held answer: the run ends by itself once it is taken.
            #[cfg(feature = "test-support")]
            None if self.collab.late_stop => {}
            Some(handle) if !handle.is_finished() => {
                let canceller = handle.canceller();
                // Here, not when the request reaches the database thread:
                // nothing of the run may be sent after this moment.
                canceller.halt();
                // The key's state is taken here, at the press.
                let press = jnana_db::StopPress::now();
                let request = jnana_ui::on_tokio(cx, press.carried(async move {
                    match by {
                        Some(by) => canceller.cancel_by(by).await,
                        None => canceller.cancel().await,
                    }
                }));
                let block = running.block;
                cx.spawn(async move |this, cx| {
                    // Where the server can't be told, the block says so: a
                    // second stop closes the connection. The block also says
                    // where the server would not take the cancel: the
                    // statement runs on and Esc asks again.
                    if let Err(e @ (jnana_db::CancelError::Refused { .. } | jnana_db::CancelError::NotTaken(_) | jnana_db::CancelError::PersonOnly(_) | jnana_db::CancelError::Unreached { .. } | jnana_db::CancelError::Unanswered { .. } | jnana_db::CancelError::TooSoon { first: true, .. })) = request.await {
                        // A block has no button: Esc (or ⌃C).
                        _ = this.update(cx, |t, cx| {
                            let words = e.naming("Esc");
                            if let Some(r) = t.running.as_mut().filter(|r| r.block == block)
                                && !matches!(e, jnana_db::CancelError::TooSoon { .. })
                            {
                                r.stop_refused = Some(words.clone());
                            }
                            t.push_lines(block, vec![Line::muted(words)], Mark::Ok, cx)
                        });
                    }
                })
                .detach();
            }
            _ => {
                let id = running.block;
                let sent = running.handle.is_some();
                let Some(running) = self.running.take() else { return };
                self.collab.stopped_left = Some((id, running.left.clone()));
                self.stamp_times(&running);
                // Stopped while still waiting for the connection: say so,
                // not just "Cancelled.".
                let unsent = (!sent && self.session().is_none()).then(|| not_connected_text(&self.connection_name(cx), self.open_error()));
                if let Some(b) = self.block_mut(id)
                    && let Some(text) = unsent
                {
                    b.lines.push(Line::new(LineKind::Refused, text));
                }
                // A second stop while a finished statement is followed up:
                // it ran.
                let ran = running.sent.is_some() && running.handle.is_some() && running.outcome == Mark::Ok && !running.watch;
                self.end_block(id, if ran { Mark::Ok } else { Mark::Cancelled }, cx);
            }
        }
        cx.notify();
    }
}
