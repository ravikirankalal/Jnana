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
    pub(super) fn start_running(&mut self, block: u64, task: Task<()>, cx: &mut Context<Self>) {
        let awake = cx.background_executor().prevent_app_nap("Running a terminal statement");
        self.running = Some(Running {
            block,
            handle: None,
            cancelling: false,
            outcome: Mark::Ok,
            started: Instant::now(),
            server: None,
            sent: None,
            answered: Duration::ZERO,
            rows: 0,
            // An agent's run takes the hold its call had (Run 9).
            held: self.collab.held_launch.take().filter(|_| self.blocks.iter().any(|b| b.id == block && b.run_by == block::RunBy::Agent)),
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
        let unended = (agents && self.console.completeness(&input) == Completeness::NeedMore).then(|| no_terminator_text(self.engine));
        let mut steps = self.console.parse(&input);
        if unended.is_some() {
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
        block.autocommit = self.session_autocommits(cx);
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
        self.blocks.push(block);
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
        block.autocommit = self.session_autocommits(cx);
        self.blocks.push(block);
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
        block.autocommit = self.session_autocommits(cx);
        self.blocks.push(block);
        self.selected = None;
        self.run_queued(id, steps.into_iter().map(Queued::typed).collect(), window, cx);
    }

    pub(super) fn run_queued(&mut self, id: u64, steps: VecDeque<Queued>, window: &mut Window, cx: &mut Context<Self>) {
        // A dry run always sends its undo (14e, phase 14 QA).
        let guard = dry_undo::DryRunGuard::new(self.is_dry_run(id), self.engine);
        let task = cx.spawn_in(window, async move |this, cx| {
            run_queue(&this, id, steps, guard, None, cx).await;
        });
        self.start_running(id, task, cx);
    }

    /// Whether block `id` is an agent's dry run (`RunMark.dry_run`).
    pub(super) fn is_dry_run(&self, id: u64) -> bool {
        self.blocks.iter().find(|b| b.id == id).and_then(|b| b.agent.as_ref()).is_some_and(|a| a.dry_run)
    }

    /// Whether the terminal's own session has a transaction open now (the
    /// session's view, not the registry's, which can lag). A simulated
    /// terminal (headless tests) counts as open.
    pub(super) fn session_txn_open(&self) -> bool {
        #[cfg(feature = "test-support")]
        if self.simulated.is_some() {
            return true;
        }
        self.session().is_some_and(|s| s.snapshot().txn.is_some())
    }

    /// Records how many steps a confirmation left behind; whether one waits.
    pub(super) fn note_left(&mut self, block: u64, left: usize, rest: &VecDeque<Queued>, not_run: Vec<String>) -> bool {
        match self.confirm.as_mut().filter(|c| c.block == block) {
            Some(c) => {
                c.left = left;
                c.rest = rest.clone();
                c.not_run = not_run;
                true
            }
            None => false,
        }
    }

    /// A dry run never waits on a question: one on block `id` goes, "Not
    /// run." under it.
    pub(super) fn drop_confirm(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.confirm.as_ref().is_some_and(|c| c.block == id) {
            self.confirm = None;
            if let Some(b) = self.block_mut(id) {
                b.lines.push(Line::muted("Not run: a dry run never runs past Jnana's question; the real run asks it."));
            }
            cx.notify();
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

    pub(super) fn cancel_with(&mut self, by: Option<CancelledBy>, cx: &mut Context<Self>) {
        // Stopping a Reset stops its remaining commands too, and a split
        // input its remaining statements.
        self.settings_queue.clear();
        self.rest.clear();
        let Some(running) = self.running.as_mut() else { return };
        running.cancelling = true;
        match &running.handle {
            Some(handle) if !handle.is_finished() => {
                let canceller = handle.canceller();
                let request = jnana_ui::on_tokio(cx, async move {
                    match by {
                        Some(by) => canceller.cancel_by(by).await,
                        None => canceller.cancel().await,
                    }
                });
                cx.spawn(async move |_, _| {
                    let _ = request.await;
                })
                .detach();
            }
            _ => {
                let id = running.block;
                let sent = running.handle.is_some();
                let Some(running) = self.running.take() else { return };
                self.stamp_times(&running);
                // Stopped while still waiting for the connection: say so,
                // not just "Cancelled.".
                let unsent = (!sent && self.session().is_none()).then(|| not_connected_text(&self.connection_name(cx), self.open_error()));
                if let Some(b) = self.block_mut(id)
                    && let Some(text) = unsent
                {
                    b.lines.push(Line::new(LineKind::Refused, text));
                }
                self.end_block(id, Mark::Cancelled, cx);
            }
        }
        cx.notify();
    }
}
