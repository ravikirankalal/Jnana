//! The commands that start or stop a tab's run and what the tab says about
//! one in flight: run the statement / file / numbered statements, the
//! confirmation's state, the Commit bar's entry, the held agent COMMIT and
//! its waiter, the first statement the gate would ask about, and Cancel.
//!
//! Not here: the run itself ([`super::run`]), the gate's question card
//! ([`super::gate_ui`]), the connection and the wait for one
//! ([`super::lease`]).

use super::*;
use crate::esc_stops::UNANSWERED_BREAK;

impl QueryTab {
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
    /// Run file does for the whole file: it pauses at each statement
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
        let Some(key) = self.own_session_key(cx) else { return false };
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
    pub(super) fn first_confirming(&self, statements: &[String], engine: Engine, cx: &App) -> Option<usize> {
        use jnana_db::gate;
        let registry = ConnectionRegistry::global(cx).read(cx);
        let mode = gate::Mode::of(registry.profile(self.connection(cx)?)?);
        let mut state = match self.session_key(cx).and_then(|k| registry.txn(k)) {
            Some(t) => gate::GateState {
                epoch: t.epoch,
                txn: Some(t.id),
                open: Some((t.writes.len(), t.uncounted())),
                settings: None,
            },
            None => gate::GateState::idle(jnana_db::Epoch::FIRST),
        };
        // Judged as the run will judge it.
        state.settings = self.server_settings(cx);
        let prefs = gate::prefs();
        (0..statements.len()).find(|&i| matches!(gate::evaluate(mode, engine, prefs, state, gate::Source::Typed, &statements[..=i], ""), gate::Verdict::Confirm(_)))
    }

    /// Whether the whole file is running: the path bar's "Run file" is
    /// "Cancel" meanwhile.
    pub fn is_running_file(&self) -> bool {
        // A file run that asks goes to the server in parts.
        self.running.is_some() && (self.run_kind == Some(RunKind::Script) || self.confirm_stop.is_some() || self.stmt_offset > 0)
    }

    /// How many statements the editor holds.
    pub fn statement_count(&self) -> usize {
        self.statements.len()
    }

    /// The statement at the cursor (1-based), the one ⌘↵ runs.
    pub fn cursor_statement_number(&self) -> Option<usize> {
        self.cursor_statement.map(|ix| ix + 1)
    }

    /// The session whose Commit or Roll back from the strip is under way.
    fn ending_session(&self, cx: &App) -> Option<SessionKey> {
        let key = self.own_session_key(cx)?;
        let transactions = crate::txn::Transactions::try_global(cx)?;
        transactions.read(cx).is_busy(key).then_some(key)
    }

    /// Whether a COMMIT or ROLLBACK of the tab's is at the server.
    pub(super) fn is_ending(&self, cx: &App) -> bool {
        self.results_ui.read(cx).is_ending_edits() || self.ending_session(cx).is_some()
    }

    /// Stops the COMMIT or ROLLBACK under way, the grid's or the strip's.
    /// Its outcome is told as ever: unknown when no answer came.
    fn stop_ending(&mut self, cx: &mut Context<Self>) -> bool {
        if self.results_ui.update(cx, |c, cx| c.stop_edit_end(cx)) {
            return true;
        }
        let Some(key) = self.ending_session(cx) else { return false };
        let Some(transactions) = crate::txn::Transactions::try_global(cx) else { return false };
        // Taken either way; `EscStops` says whether it stops anything: a
        // stray Esc leaves a normal Commit alone.
        let Some(request) = transactions.update(cx, |t, cx| t.press_esc(key, cx)) else { return true };
        cx.spawn(async move |this, cx| {
            if let Some(e) = request.await {
                _ = this.update(cx, |this, cx| {
                    // Nothing here has a button: Esc.
                    this.say_cancel_failed(e.naming("Esc"));
                    cx.notify();
                });
            }
        })
        .detach();
        true
    }

    /// Stops the grid's edit statement that is slow, as the band's button
    /// does. False when there is none.
    fn stop_slow_edit(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.results_ui.read(cx).can_stop_slow() {
            return false;
        }
        self.results_ui.update(cx, |c, cx| c.stop_slow(cx));
        true
    }

    /// A Stop that failed, said once a cause: quick presses are answered
    /// with the same words.
    fn say_cancel_failed(&mut self, how: String) {
        let failed = Message::new(Tone::Error, "Couldn’t cancel the statement", Some(how)).with_problem(messages::Problem::CancelFailed);
        if !self.messages.iter().any(|said| said.title == failed.title && said.body == failed.body) {
            self.messages.push(failed);
        }
    }

    /// The user asks to stop the running statement: Esc, the stop button,
    /// the gutter's stop. The run ends when the server answers the statement
    /// with its cancellation error.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.cancel_by(CancelledBy::User, cx);
    }

    /// [`Self::cancel`], saying who asked. Activity then says it on the
    /// stopped statement's row ("Cancelled by you", "Stopped by LedgerBot"),
    /// so a stop is never credited to someone who did not ask for it
    /// (phase 23). The agent's **registered** name, never an MCP client's.
    pub fn cancel_by(&mut self, by: CancelledBy, cx: &mut Context<Self>) {
        // Counted here, before any early return and before the hop to
        // tokio: this is the moment the tab decided to cancel, and the only
        // point a headless test can see.
        self.cancel_requests += 1;
        // A read still loading on a table left behind ends at once, and its
        // stop says so.
        if self.running.is_some() && !self.running_here() {
            self.drop_table_run(by, cx);
            return;
        }
        // Stopped while its connection was opening: nothing more is to come.
        if self.pending.take().is_some() {
            self.next_run_reason = None;
            self.give_rows_keyboard_back_if_idle(cx);
        }
        if self.waiting.is_some() {
            self.confirm_stop = None;
            self.end_wait(cx);
            return;
        }
        // A COMMIT or ROLLBACK under way: the user's Stop ends it as it does
        // a run. Nobody else's: an agent stops what it started.
        if by == CancelledBy::User && self.running.is_none() && self.stop_ending(cx) {
            return;
        }
        // Likewise a grid edit that is slow, or waits for a lock.
        if by == CancelledBy::User && self.running.is_none() && self.stop_slow_edit(cx) {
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
                let (from, count) = stop.unsent(false);
                self.push_not_run_from(from, count, not_sent::Unsent::Stopped, cx);
            }
            self.confirm_lease = None;
            self.stmt_offset = 0;
            cx.emit(QueryTabEvent::RunningChanged);
            cx.notify();
            return;
        }
        // Cancel unavailable (the button is off): Esc still reaches the
        // database, which says so, and a second one closes the connection.
        let Some(running) = self.running.as_mut() else {
            // No run: what may be going is a page of more rows.
            if let Some(said) = self.results_ui.update(cx, |c, cx| c.stop_page(&by, cx)) {
                self.messages.push(Message::new(Tone::Info, said, None));
            }
            return;
        };
        // Every press reaches the database, also while the one before is on
        // its way: it alone knows a double click, a held key and a second
        // Stop apart.
        let extra = running.cancelling && !running.stop_again;
        let Some(canceller) = running.handle.as_ref().map(RunHandle::canceller) else { return };
        let again = std::mem::take(&mut running.stop_again);
        running.cancelling = true;
        if !extra {
            running.asked = self.cancel_requests;
        }
        let asked = running.asked;
        let own = by == CancelledBy::User && self.run_by.is_none();
        self.results_ui.update(cx, |c, _| c.own_cancel = own);
        // The key's state is taken here, at the press.
        let press = jnana_db::StopPress::now();
        let request = jnana_ui::on_tokio(cx, press.carried(async move { canceller.cancel_by(by).await }));
        cx.spawn(async move |this, cx| {
            let result = request.await;
            _ = this.update(cx, |this, cx| {
                match result {
                    // A further press while the first is on its way: already
                    // said.
                    Ok(()) if extra => {}
                    Ok(()) => {
                        // This one went through: the line no longer asks for
                        // another press.
                        if let Some(r) = this.running.as_mut() {
                            r.told = None;
                        }
                        this.messages
                            .push(Message::new(Tone::Info, "Cancel requested", None).with_problem(messages::Problem::CancelRequested));
                        // Timed from when the break went.
                        if !again {
                            this.offer_to_stop_again(asked, cx);
                        }
                    }
                    // A held key or a second press too soon: nothing was
                    // done, and the first of them is told how to do it.
                    Err(e @ jnana_db::CancelError::TooSoon { first, .. }) => {
                        let how = e.naming(if this.past_limit.is_some() { "Stop" } else { "Cancel" });
                        if let Some(r) = this.running.as_mut() {
                            r.cancelling &= extra;
                            r.stop_again |= again;
                            if first {
                                r.told = Some(crate::esc_stops::told(r.told.as_deref(), how.clone()));
                            }
                        }
                        if first {
                            this.messages.push(
                                Message::new(Tone::Info, "The connection is still open", Some(how))
                                    .with_problem(messages::Problem::CancelFailed),
                            );
                        }
                    }
                    // Nothing was on the server: the press has stopped what
                    // was left of the run, or it had ended. No failure.
                    Err(jnana_db::CancelError::NotRunning) => {
                        if let Some(r) = this.running.as_mut() {
                            r.cancelling = false;
                        }
                    }
                    Err(e) => {
                        let how = e.naming(if this.past_limit.is_some() { "Stop" } else { "Cancel" });
                        if let Some(r) = this.running.as_mut() {
                            r.cancelling = false;
                            // Said in the running line too, where the person
                            // looks.
                            r.told = Some(how.clone());
                        }
                        this.say_cancel_failed(how);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Oracle's break says nothing of whether it arrived, and nothing is cut
    /// off by itself (a big rollback takes long): after a while the user is
    /// told that Stop again stops waiting.
    /// `asked`: the run whose cancel was asked for then (see `Running::asked`).
    fn offer_to_stop_again(&mut self, asked: usize, cx: &mut Context<Self>) {
        let breaks = self
            .connection(cx)
            .and_then(|id| ConnectionRegistry::global(cx).read(cx).capabilities(id))
            .is_some_and(|c| c.cancel == CancelPath::Break);
        if !breaks {
            return;
        }
        let wait = cx.background_executor().timer(jnana_db::limits::BREAK_ANSWER.get());
        cx.spawn(async move |this, cx| {
            wait.await;
            _ = this.update(cx, |this, cx| {
                // The same run, still unanswered. (A press meanwhile did
                // nothing, so it changes nothing here.)
                if let Some(running) = this.running.as_mut().filter(|r| r.cancelling && r.asked == asked) {
                    running.stop_again = true;
                    this.messages.push(Message::new(Tone::Info, UNANSWERED_BREAK, None));
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
