//! A tab's run, from the key press to the shown outcome: what a run sends
//! ([`run_text`]), starting it (the checks before it, the agent's held
//! COMMIT, a file run's stop at a statement the gate asks about), launching
//! it through the session's gate, applying the streamed events and ending it.
//!
//! Not here: the lease and the waiting for a connection (tab.rs), the gate's
//! questions ([`super::gate_ui`]), what the output looks like
//! ([`super::output_ui`]), copying and exporting ([`super::results_ui`]).

use super::*;

/// What a run of `kind` sends from the editor's `text`: the range it marks
/// (none for the whole file) and the script. ⌘↵ sends the selection when
/// there is one, else the statement at the cursor; `numbered` gives a file
/// statement's range.
pub(super) fn run_text(
    kind: RunKind,
    text: &str,
    selection: std::ops::Range<usize>,
    cursor: usize,
    engine: Engine,
    numbered: impl Fn(usize) -> Option<std::ops::Range<usize>>,
) -> (Option<std::ops::Range<usize>>, String) {
    let ran = match kind {
        RunKind::Statement if !selection.is_empty() => Some(selection),
        RunKind::Statement => jnana_db::sql::statement_at(text, cursor, engine),
        RunKind::Numbered(ix) => numbered(ix),
        RunKind::Range(first, last) => numbered(first).zip(numbered(last)).map(|(a, b)| a.start..b.end),
        RunKind::Script | RunKind::Table => None,
    };
    let script = match (kind, &ran) {
        (RunKind::Script | RunKind::Table, _) => text.to_string(),
        (_, Some(range)) => text.get(range.clone()).unwrap_or_default().to_string(),
        (_, None) => String::new(),
    };
    (ran, script)
}

impl QueryTab {
    pub(super) fn start(&mut self, kind: RunKind, window: &mut Window, cx: &mut Context<Self>) {
        // Every run (keys, buttons, the gutter) closes the suggestions.
        self.clear_suggestions(cx);
        // While more rows load, nothing runs, and nothing of this press is
        // kept for later.
        if self.is_paging(cx) {
            self.next_run_reason = None;
            self.preconfirmed = None;
            return;
        }
        // A new run of its own: not the rest of a stopped file run.
        if self.running.is_none() && self.confirming.is_none() {
            self.confirm_stop = None;
            self.append_outputs = false;
            self.confirm_answer = None;
            self.held_commit = None;
            self.commit_allowed_for = None;
        }
        // Who runs it: an agent gives a reason for each of its runs
        // ([`Self::set_next_run_reason`]) and works under its strip; the
        // rest (the continuation of a stopped file run included) keep it.
        if self.running.is_none() && self.confirming.is_none() && !self.append_outputs {
            self.run_by = self.next_run_reason.as_ref().map(|_| self.agent_strip.as_ref().map_or_else(|| "The agent".to_string(), |s| s.agent.clone()));
        }
        // An earlier answer is for this statement's run only.
        if self.preconfirmed.as_ref().is_some_and(|(ix, _)| kind != RunKind::Numbered(*ix)) {
            self.preconfirmed = None;
        }
        // A table tab's rows are replaced by the run: open changes are kept
        // (⌘0, Show table, Retry, an agent).
        if kind == RunKind::Table && self.table.is_some() && !self.may_run_table(window, cx) {
            return;
        }
        // Your own SQL ends edit mode; with open changes the grid asks
        // first, and runs this again once they are ended.
        if kind != RunKind::Table {
            let tab = cx.entity().downgrade();
            let again = move |window: &mut Window, cx: &mut App| {
                _ = tab.update(cx, |tab, cx| tab.start(kind, window, cx));
            };
            if !self.results_ui.update(cx, |c, cx| c.allow_user_run(again, window, cx)) {
                return;
            }
        }
        #[cfg(any(test, feature = "test-support"))]
        self.run_requests.push(match (kind, &self.table) {
            (RunKind::Table, Some(table)) => table.sql.to_string(),
            (RunKind::Numbered(ix), _) => format!("Statement {}", ix + 1),
            (RunKind::Range(a, b), _) => format!("Statements {}-{}", a + 1, b + 1),
            _ => format!("{kind:?}"),
        });
        self.start_checked(kind, window, cx);
    }

    /// Starts a run. What needs a yes or is refused, the session's gate
    /// says when the run comes back ([`Self::finish_gated`]).
    pub(super) fn start_checked(&mut self, kind: RunKind, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_completions(cx);
        // While Reconnect (and run again) waits, a new run would replace the
        // statements it replays (and race the reconnect).
        if self.running.is_some() || self.awaiting_reconnect.is_some() || self.is_paging(cx) {
            return;
        }
        let Some(id) = self.connection(cx) else {
            self.show_problem("Choose a connection first", Some("Pick one in the sidebar, or add one with “New connection…”.".into()), cx);
            return;
        };
        let connections = ConnectionRegistry::global(cx);
        // A test's simulated runs need no server connection.
        #[cfg(any(test, feature = "test-support"))]
        let simulated = self.simulated.is_some();
        #[cfg(not(any(test, feature = "test-support")))]
        let simulated = false;
        if !simulated && connections.read(cx).connection(id).is_none() {
            match connections.read(cx).status(id) {
                ConnStatus::Connecting => self.pending = Some(kind),
                ConnStatus::Failed(e) => {
                    self.pending = Some(kind);
                    self.messages = vec![Message::new(Tone::Info, "Reconnecting…", Some(e.clone()))];
                    // One row for the connection's state: it becomes
                    // "Reconnected", or the driver's failure (phase 23).
                    self.push_not_sent(not_sent::reconnecting(&e), cx);
                    connections.update(cx, |c, cx| c.connect(id, cx));
                }
                _ => {
                    if self.hold_run(kind, id, cx) {
                        return;
                    }
                    self.pending = Some(kind);
                    connections.update(cx, |c, cx| c.connect(id, cx));
                }
            }
            cx.notify();
            return;
        };
        // An agent never asks to commit: its allowed writes cover its own
        // COMMIT (or END). Under Confirm commits it is held only when the
        // transaction also holds writes that aren't the agent's: then it
        // isn't sent, nor anything after it; the statements before it run
        // and the transaction waits for the user's Commit. Messages says so.
        if self.held_commit.is_none()
            && let Some(agent) = self.run_by.clone()
            && let Some((first, last)) = match kind {
                RunKind::Script => self.statements.len().checked_sub(1).map(|last| (0, last)),
                RunKind::Range(first, last) => Some((first, last)),
                RunKind::Numbered(ix) => Some((ix, ix)),
                RunKind::Statement | RunKind::Table => None,
            }
            && let Some(engine) = self.engine(cx)
        {
            let text = self.editor.read(cx).value().to_string();
            let commit = (first..=last).find_map(|ix| {
                let sql = self.statements.get(ix).and_then(|s| text.get(s.range().clone()))?;
                jnana_db::AllowKind::is_commit(sql, engine).then(|| (ix, sql.trim().to_string()))
            });
            if let Some((at, sql)) = commit {
                match self.agent_commit_held(&agent, id, cx) {
                    Some(true) => {
                        self.held_commit = Some(HeldCommit { statement: at, sql, rest: last - at, told: false });
                        if at == first {
                            // Nothing before it: nothing runs.
                            self.next_run_reason = None;
                            self.messages.clear();
                            self.tell_held_commit(cx);
                            cx.emit(QueryTabEvent::RunningChanged);
                            cx.notify();
                            return;
                        }
                        let before = if at - 1 == first { RunKind::Numbered(first) } else { RunKind::Range(first, at - 1) };
                        self.start_checked(before, window, cx);
                        return;
                    }
                    Some(false) => self.commit_allowed_for = Some(agent),
                    None => {}
                }
            }
        }
        // The user's rule: a file run stops at the first statement the gate
        // asks about (no WHERE, one that commits by itself). The statements
        // before it run; it runs alone behind the question; nothing after
        // it runs, whatever the answer, and each one that didn't gets its
        // own "Not run" row (phase 23).
        let file_run = match kind {
            RunKind::Script => Some((0, self.statements.len().saturating_sub(1))),
            RunKind::Range(first, last) => Some((first, last)),
            _ => None,
        };
        if let Some((first, last)) = file_run
            && last > first
            && let Some(engine) = self.engine(cx)
        {
            let text = self.editor.read(cx).value().to_string();
            let texts: Vec<String> =
                (first..=last).filter_map(|ix| self.statements.get(ix).and_then(|s| text.get(s.range().clone())).map(str::to_string)).collect();
            if let Some(k) = self.first_confirming(&texts, engine, cx) {
                let at = first + k;
                self.confirm_stop = Some(ConfirmStop { at, rest: last - at, prefix: k > 0 });
                let next = match k {
                    0 => RunKind::Numbered(at),
                    1 => RunKind::Numbered(first),
                    _ => RunKind::Range(first, at - 1),
                };
                self.start_checked(next, window, cx);
                return;
            }
        }
        #[cfg(any(test, feature = "test-support"))]
        if let Some(runs) = self.simulated.clone() {
            self.start_simulated(kind, runs, window, cx);
            return;
        }
        let statement = match kind {
            RunKind::Numbered(ix) | RunKind::Range(ix, _) => Some(ix),
            RunKind::Script => Some(0),
            RunKind::Statement => self.cursor_statement,
            RunKind::Table => None,
        };
        let Some(lease) = self.lease_or_wait(id, statement, window, cx, move |this, window, cx| this.start(kind, window, cx)) else {
            return;
        };
        // The run counts its own use of the connection once started; the
        // lease goes back when this returns.
        let connection: Arc<UserSession> = (*lease).clone();
        self.last_session = Some(SessionKey::new(id, connection.id));
        let row_limit = connections.read(cx).row_limit(cx);
        if kind == RunKind::Table {
            let Some(sql) = self.table.as_ref().map(|t| t.sql.to_string()) else { return };
            self.ran_range.clear(cx);
            let agent = self.take_table_run_agent();
            let req = RunRequest { agent, ..self.run_request(cx) };
            self.launch(sql, 1, kind, None, connection, Some(lease), row_limit, req, window, cx);
            return;
        }
        if self.editor.read(cx).value().trim().is_empty() {
            return;
        }
        // Names first (phase 12): the `-- jnana:` lines are part of the
        // run's edit, one undo step, and History records them with the run.
        let reason = self.next_run_reason.take();
        let names: Vec<_> = self
            .name_before_run(kind, connection.engine(), window, cx)
            .into_iter()
            .map(|n| jnana_db::gate::RunName { reason: reason.clone(), ..n })
            .collect();
        let editor = self.editor.read(cx);
        let text = editor.value().to_string();
        let selection = editor.selected_range();
        let cursor = editor.cursor();
        let (ran, script) = run_text(kind, &text, selection.clone(), cursor, connection.engine(), |ix| {
            self.statements.get(ix).map(|s| s.range().clone())
        });
        // Which file statement the run starts at, to number its results and
        // mark its progress in the gutter.
        let base = match kind {
            RunKind::Statement if !selection.is_empty() => None,
            RunKind::Statement => ran.as_ref().and_then(|r| self.statements.starting_at(r.start)),
            RunKind::Numbered(ix) | RunKind::Range(ix, _) => ran.as_ref().map(|_| ix),
            RunKind::Script => Some(0),
            RunKind::Table => None,
        };
        match &ran {
            Some(range) => {
                let color = cx.theme().primary.opacity(0.1);
                self.ran_range.set(vec![RangeDecoration::new(range.clone()).with_style(RangeDecorationStyle::Fill).with_color(color)], cx);
            }
            None => self.ran_range.clear(cx),
        }

        let statements = jnana_db::sql::split_statements(&script, connection.engine());
        let total = statements.len();
        if total == 0 {
            self.next_run_source = None;
            self.messages = vec![Message::new(Tone::Info, "Nothing to run", Some("The editor holds no statement at the cursor.".into()))];
            self.push_not_sent(not_sent::nothing_to_run(), cx);
            cx.notify();
            return;
        }
        let req = RunRequest { names, ..self.run_request(cx) };
        self.launch(script, total, kind, base, connection, Some(lease), row_limit, req, window, cx);
    }

    /// Sends `script` through the session's gate and streams its results.
    /// A run that needs a yes or is refused comes back unsent.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn launch(
        &mut self,
        script: String,
        total: usize,
        kind: RunKind,
        base: Option<usize>,
        connection: Arc<UserSession>,
        lease: Option<Lease>,
        row_limit: usize,
        req: RunRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_script = Some(script.clone());
        self.last_run_names = req.names.clone();
        self.run_notice = None;
        let relaunch = Relaunch {
            script: script.clone(),
            total,
            kind,
            base,
            session: connection.clone(),
            row_limit,
            expect_epoch: req.expect_epoch,
            expect_txn: req.expect_txn,
            source: req.source.clone(),
        };
        // A palette run's source is this run's alone.
        self.next_run_source = None;
        // Rows arrive in chunks while the statement runs; the grid grows in place.
        let (tx, mut rx) = tokio::sync::mpsc::channel::<StreamEvent>(16);
        // The table query is Jnana's SQL, not the user's: Activity, not History.
        let unrecorded = kind == RunKind::Table;
        if kind == RunKind::Table {
            self.results_ui.update(cx, |c, cx| c.table_run_sent(cx));
        }
        // What the log gets after this is this run's.
        self.mark_run_start(cx);
        let (handle, work) = if unrecorded {
            connection.start_streaming_unrecorded(&script, row_limit, req, tx)
        } else {
            connection.start_streaming(&script, row_limit, req, tx)
        };
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = rx.recv().await {
                if this.update_in(cx, |this, window, cx| this.on_stream_event(event, row_limit, window, cx)).is_err() {
                    return;
                }
            }
            // A run that never started (its handle dropped while it waited)
            // ends like one that ran nothing.
            let gated = work.await.unwrap_or(Gated::Ran(()));
            _ = this.update_in(cx, |this, window, cx| this.finish_gated(gated, relaunch, window, cx));
        });
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let running = this.update(cx, |this, cx| {
                    cx.notify();
                    this.running.is_some()
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        });
        self.begin_outputs();
        self.front_for_run(total, cx);
        self.run_kind = Some(kind);
        self.run_base = base;
        self.file_marks = matches!(kind, RunKind::Script | RunKind::Range(..)) || (self.file_marks && self.stmt_offset > 0);
        let cancel_off = self.cancel_unavailable(cx).is_some();
        self.running = Some(Running {
            engine: connection.engine(),
            handle: Some(handle),
            cancel_off,
            cancelling: false,
            lease,
            _task: task,
            _ticker: ticker,
        });
        self.context_menu = None;
        cx.emit(QueryTabEvent::RunningChanged);
        cx.notify();
    }

    /// Clears the last run's output.
    pub(super) fn begin_outputs(&mut self) {
        // The statement a file run stopped at adds its result after the
        // ones before it.
        if std::mem::take(&mut self.append_outputs) {
            self.stmt_offset = self.outputs.len();
            self.table_subscription = None;
            return;
        }
        self.stmt_offset = 0;
        // The last rows stay on screen if this run fails without rows of its
        // own (phase 23); `complete_run` decides.
        self.kept = self.outputs.iter().rposition(|o| matches!(o.body, OutputBody::Rows(_))).map(|ix| self.outputs.remove(ix)).or(self.kept.take());
        self.stale = false;
        // A new run reads again: whatever the rolled-back transaction held
        // is no longer what the grid is about to show.
        self.rows_rolled_back = false;
        self.rows_commit_unknown = false;
        self.outputs.clear();
        self.run_sent = 0;
        self.selected_output = 0;
        self.table_subscription = None;
        self.messages.clear();
        // The tab's own rows belong to one run, as its messages do.
        self.clear_not_sent();
        // A run's output is the next thing to read.
        if self.panel == PanelSize::Collapsed {
            self.panel = PanelSize::Normal;
        }
    }

    /// The end of a run, as the gate let it go: it ran (its results are
    /// shown already), it waits for a yes (asked now; yes sends it again
    /// with the token), or it was refused (nothing was sent).
    fn finish_gated(&mut self, gated: Gated<()>, relaunch: Relaunch, window: &mut Window, cx: &mut Context<Self>) {
        match gated {
            Gated::Ran(()) => self.finish(relaunch.total, window, cx),
            Gated::Refused(refusal) => {
                if self.running.take().is_none() {
                    return;
                }
                self.show_refusal(&refusal, cx);
                if relaunch.kind == RunKind::Table {
                    self.results_ui.update(cx, |c, cx| c.table_run_failed(cx));
                }
                // A refusal partway through a file stops the rest, and
                // `complete_run`'s "Not run" rows are only written when a
                // statement *failed* — nothing here did, so without this the
                // statements behind the refused one would be listed nowhere
                // (phase 23: what didn't run is listed as not run). The
                // refused statement has the refusal's own row; these are the
                // ones that never got that far. Keyed by statement number,
                // so they replace rather than repeat.
                if let Some(base) = self.run_base {
                    let ran = self.outputs.len();
                    self.push_not_run_after(base + ran, relaunch.total.saturating_sub(ran + 1), not_sent::Unsent::Refused, cx);
                }
                self.complete_run(relaunch.total, window, cx);
            }
            Gated::NeedsConfirmation(confirmation) => {
                let Some(running) = self.running.take() else {
                    return;
                };
                // The tab keeps its connection while it asks: given back,
                // the run sent again on it would open a transaction no tab
                // holds (shown as none open, and the next run gets another
                // connection).
                self.confirm_lease = running.lease;
                cx.emit(QueryTabEvent::RunningChanged);
                cx.notify();
                let statement = if relaunch.total == 1 { relaunch.base } else { None };
                let sql = relaunch.script.clone();
                let send: Rc<dyn Fn(&mut Self, jnana_db::ConfirmToken, &mut Window, &mut Context<Self>)> = Rc::new(move |this, token, window, cx| {
                    let r = relaunch.clone();
                    let req = RunRequest {
                        token: Some(token),
                        expect_epoch: r.expect_epoch,
                        expect_txn: r.expect_txn,
                        source: r.source.clone(),
                        ..this.source_request()
                    };
                    // On the connection the tab kept through the question.
                    let lease = this.confirm_lease.take();
                    this.launch(r.script, r.total, r.kind, r.base, r.session, lease, r.row_limit, req, window, cx);
                });
                self.gate_asks(confirmation, statement, sql, send, window, cx);
            }
        }
    }

    fn on_stream_event(&mut self, event: StreamEvent, row_limit: usize, window: &mut Window, cx: &mut Context<Self>) {
        let engine = match &self.running {
            Some(r) => r.engine,
            None => return,
        };
        self.apply_stream_event(engine, event, row_limit, window, cx);
    }

    /// Shows one streamed event of a run on `engine`.
    pub(super) fn apply_stream_event(&mut self, engine: Engine, event: StreamEvent, row_limit: usize, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            StreamEvent::Started { sql, stmt } => {
                let statement = self.run_base.map(|base| base + stmt);
                self.outputs.push(StatementOutput { sql, statement, engine, elapsed: Duration::ZERO, kind: None, body: OutputBody::Pending, error: None, notices: Vec::new(), agent: self.run_by.clone() });
            }
            StreamEvent::Columns { stmt, columns } => {
                let stmt = stmt + self.stmt_offset;
                let connection = self.connection(cx);
                let Some(output) = self.outputs.get_mut(stmt) else { return };
                let rs = ResultSet { columns, cells: Vec::new(), truncated: false };
                let mut grid = ResultsGrid::new(rs, window, cx);
                grid.set_fetch(Fetch::Arriving);
                // A table tab's headers carry the marks (Q22-3).
                let is_table = self.table.is_some();
                if is_table {
                    grid.set_header_marks(Some(crate::grid::HeaderMarks::default()));
                    grid.fit_to_sample(window, cx);
                }
                let key = pins::pin_key(connection, &output.sql, output.engine, grid.column_names());
                grid.restore_pins(key, cx);
                output.body = OutputBody::Rows(cx.new(|cx| {
                    TableState::new(grid, window, cx)
                        .cell_selectable(true)
                        .row_selectable(true)
                        .row_header(false)
                        // A table tab's headers drag to move (Q22-4).
                        .col_movable(is_table)
                        // A header click sorts; it does not select the column.
                        .col_selectable(false)
                        .sortable(true)
                }));
                // Follow the newest result set as it arrives.
                self.select_output(stmt, window, cx);
                self.output_kind = OutputKind::Results;
            }
            StreamEvent::Rows { stmt, cells } => {
                let stmt = stmt + self.stmt_offset;
                let Some(OutputBody::Rows(table)) = self.outputs.get(stmt).map(|o| &o.body) else { return };
                table.update(cx, |table, cx| {
                    let first = table.delegate().row_count() == 0;
                    ResultsGrid::add_arrived(table, cells, cx);
                    if first {
                        // Size columns to real values, not just headers.
                        table.delegate_mut().fit_to_sample(window, cx);
                        table.refresh(cx);
                    }
                });
            }
            StreamEvent::Done { stmt, summary } => {
                let stmt = stmt + self.stmt_offset;
                let mut message = match &summary.outcome {
                    // The session may have said already what became of it.
                    StreamOutcome::Unknown(_) => {
                        let reconnected = self.lost_strip.as_ref().is_some_and(|s| s.reconnected());
                        let in_flight = self.lost_in_flight.as_ref().filter(|f| session_ui::in_flight_statement(f) == summary.sql.trim());
                        messages::for_unknown(&summary.sql, in_flight, self.lost_writes, reconnected)
                    }
                    _ => messages::for_summary(&summary, row_limit),
                };
                message.session_lost = summary.error_kind == Some(ErrorKind::SessionLost);
                if message.session_lost {
                    message.problem = Some(messages::Problem::Lost);
                } else if summary.error_kind == Some(ErrorKind::Refused) {
                    message.problem = Some(messages::Problem::Refused);
                }
                // Run again resends the whole run: only when none of it reached the server.
                message.offers_run_again = self.run_sent == 0 && !summary.sent;
                if summary.sent {
                    self.run_sent += 1;
                }
                self.messages.push(message);
                // A stop keeps the rows a read had brought; a write's rows
                // are of a change that didn't happen.
                let stopping = self.running.as_ref().is_some_and(|r| r.cancelling) && summary.kind == jnana_db::StatementKind::Read;
                // What the server said while it ran (RAISE NOTICE, warnings,
                // Oracle's DBMS_OUTPUT), after its entry.
                self.messages.extend(messages::for_notices(&summary.notices));
                if let Some(note) = &summary.note {
                    self.messages.push(messages::for_drift(note));
                }
                let Some(output) = self.outputs.get_mut(stmt) else { return };
                output.elapsed = summary.elapsed;
                output.notices = summary.notices.clone();
                output.kind = Some(summary.kind);
                match summary.outcome {
                    StreamOutcome::Rows { truncated, .. } => {
                        if let OutputBody::Rows(table) = &output.body {
                            table.update(cx, |t, cx| {
                                t.delegate_mut().set_truncated(truncated);
                                t.delegate_mut().set_fetch(Fetch::Whole);
                                // Its fetch completed: the rows are as of now.
                                t.delegate_mut().mark_loaded(chrono::Local::now());
                                cx.notify();
                            });
                        }
                    }
                    StreamOutcome::Affected(n) => output.body = OutputBody::Affected(n),
                    StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => {
                        match &output.body {
                            OutputBody::Rows(table) if stopping && table.read(cx).delegate().fetched_rows() > 0 => {
                                table.update(cx, |t, cx| {
                                    t.delegate_mut().set_fetch(Fetch::Stopped);
                                    cx.notify();
                                });
                            }
                            _ => output.body = OutputBody::Error,
                        }
                        // With rows kept too: it did not succeed.
                        output.error = Some(e.to_string());
                    }
                }
            }
        }
        cx.notify();
    }

    /// Runs statement `at`, the one a file run stopped at, after the ones
    /// before it (a test plays its run instead).
    fn continue_stopped(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(play) = self.test_continue.take() {
            play(self, at, window, cx);
            return;
        }
        self.start_checked(RunKind::Numbered(at), window, cx);
    }

    pub(super) fn finish(&mut self, total: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.take().is_none() {
            return;
        }
        self.complete_run(total, window, cx);
    }

    /// Shows the outcome of the run that just ended and announces it.
    pub(super) fn complete_run(&mut self, total: usize, window: &mut Window, cx: &mut Context<Self>) {
        let failed = self.outputs.iter().any(|o| o.error.is_some());
        // A run that ended without saying a fetch did: those rows are not all.
        for output in &self.outputs {
            if let OutputBody::Rows(table) = &output.body
                && table.read(cx).delegate().fetch() == Fetch::Arriving
            {
                table.update(cx, |t, cx| {
                    t.delegate_mut().set_fetch(Fetch::Stopped);
                    cx.notify();
                });
            }
        }
        // An answer given before is for one run: a later run of the same
        // statement asks again.
        self.preconfirmed = None;
        let mut total = total;
        match self.confirm_stop {
            // The statements before the one Jnana asks about ran: it runs
            // next, alone, behind its question, after their results.
            Some(stop) if stop.prefix && !failed && self.outputs.len() >= total => {
                self.confirm_stop = Some(ConfirmStop { prefix: false, ..stop });
                self.append_outputs = true;
                let at = stop.at;
                cx.defer_in(window, move |this, window, cx| {
                    if this.append_outputs {
                        this.continue_stopped(at, window, cx);
                        // It didn't start (no connection, a wait): it isn't
                        // the rest of this run any more.
                        if this.running.is_none() && this.confirming.is_none() {
                            this.append_outputs = false;
                            this.confirm_stop = None;
                        }
                    }
                });
            }
            // They failed or were cancelled: the rest never runs either.
            Some(stop) if stop.prefix => {
                self.confirm_stop = None;
                total += stop.rest + 1;
            }
            // The statement it stopped at ran (or was refused).
            Some(stop) => {
                self.confirm_stop = None;
                if !failed || stop.rest > 0 {
                    self.messages.push(messages::stopped_at_confirmation(stop.at + 1, stop.rest, true));
                }
                // The asked statement ran, so it has a run row of its own;
                // the ones behind it never reached the server (phase 23).
                self.push_not_run_after(stop.at, stop.rest, not_sent::Unsent::Confirmation, cx);
            }
            None => {}
        }
        // The agent's COMMIT that Confirm commits held back, once the
        // statements before it are done.
        if self.confirm_stop.is_none() {
            self.tell_held_commit(cx);
        }
        // A merge waited for this run (phase 15g): the tab moves once
        // nothing of it runs any more.
        self.move_when_idle(cx);
        if failed && let Some(note) = messages::script_stopped(self.outputs.len(), total) {
            self.messages.push(note);
            // The statements behind the one that stopped the run never
            // reached the server: one "Not run" row each, so the user sees
            // which they were and not only how many (phase 23,
            // q23-agent-in-file).
            if let Some(base) = self.run_base {
                let ran = self.outputs.len();
                self.push_not_run_after(base + ran.saturating_sub(1), total - ran, not_sent::Unsent::Failed, cx);
            }
        }
        // Show the last result with rows: in a script that is usually the one asked for.
        let last_rows = self.outputs.iter().rposition(|o| matches!(o.body, OutputBody::Rows(_)));
        // The grid keeps the last good rows when this run failed without
        // any of its own (phase 23, q23-run-failed). It does not clear:
        // what the user was reading survives an error that already has its
        // own place, and the bottom line labels the rows with their time.
        match last_rows {
            Some(_) => {
                self.kept = None;
                self.stale = false;
                self.rows_at = Some(SharedString::from(chrono::Local::now().format("%H:%M").to_string()));
            }
            // A table tab shows what its load ran into in place of the grid
            // (TT12); keeping rows is the query tab's answer (q23-run-failed).
            None if failed && self.kept.is_some() && !self.is_table_tab() => self.stale = true,
            None => {
                self.kept = None;
                self.stale = false;
                self.rows_at = None;
            }
        }
        self.select_output(last_rows.unwrap_or(self.outputs.len().saturating_sub(1)), window, cx);
        // A run's results are the next thing to read.
        self.output_kind = OutputKind::Results;
        self.keep_results(cx);
        // A table query that failed or was cancelled was not run: Run says so.
        if failed && self.run_kind == Some(RunKind::Table) {
            self.results_ui.update(cx, |c, cx| c.table_run_failed(cx));
        }
        // The rows are in: a grid's open changes go to theirs.
        if self.run_kind == Some(RunKind::Table) {
            self.results_ui.update(cx, |c, cx| c.read_done(cx));
        }
        // Your run of one statement: its rows come forward, else Activity,
        // where the server's words are. Several brought Activity forward as
        // they began (`front_for_run`): you stay where you are now. A table
        // tab never moves: its query block runs from either tab, and it says
        // what its load ran into in place of the grid. An agent's run never
        // moves you off the tab you are on.
        if self.run_by.is_none() {
            let several = total > 1 || self.outputs.len() > 1;
            if !self.is_table_tab() && (failed || last_rows.is_none() || !several) {
                self.activity_front = failed || last_rows.is_none();
            }
            // You watched your own run: its entries are not "new".
            self.tab_row.seen_your_run();
        }

        self.after_run(cx);
        cx.emit(QueryTabEvent::RunningChanged);
        cx.notify();
    }
}
