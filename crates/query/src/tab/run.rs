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
    run_text_in(kind, text, selection, cursor, engine, None, numbered)
}

/// [`run_text`] for a session whose `settings` are known: the statement at
/// the cursor ends where its server ends it.
fn run_text_in(
    kind: RunKind,
    text: &str,
    selection: std::ops::Range<usize>,
    cursor: usize,
    engine: Engine,
    settings: Option<jnana_db::sql::ServerSettings>,
    numbered: impl Fn(usize) -> Option<std::ops::Range<usize>>,
) -> (Option<std::ops::Range<usize>>, String) {
    let ran = match kind {
        RunKind::Statement if !selection.is_empty() => Some(selection),
        RunKind::Statement => jnana_db::sql::statement_at_in(text, cursor, engine, settings),
        RunKind::Numbered(ix) => numbered(ix),
        RunKind::Range(first, last) => numbered(first).zip(numbered(last)).map(|(a, b)| a.start..b.end),
        RunKind::Script | RunKind::Table => None,
    };
    let script = match (kind, &ran) {
        (RunKind::Script | RunKind::Table, _) => text.to_string(),
        (_, Some(range)) => {
            let part = text.get(range.clone()).unwrap_or_default();
            // A DELIMITER line above still rules a part run on its own.
            match jnana_db::sql::delimiter_at(text, range.start, engine) {
                Some(delimiter) => format!("DELIMITER {delimiter}\n{part}"),
                None => part.to_string(),
            }
        }
        (_, None) => String::new(),
    };
    (ran, script)
}

/// `script` as it is shown: without the DELIMITER line [`run_text`] puts
/// before a part run on its own.
pub(super) fn shown_script(script: &str) -> String {
    match script.split_once('\n') {
        Some((first, rest)) if first.starts_with("DELIMITER ") => rest.to_string(),
        _ => script.to_string(),
    }
}

impl QueryTab {
    /// A press: yours, unless it is made as an agent's
    /// ([`Self::set_next_run_reason`] to [`Self::end_agent_press`]).
    pub(super) fn start(&mut self, kind: RunKind, window: &mut Window, cx: &mut Context<Self>) {
        let by_agent = std::mem::take(&mut self.reason_is_new);
        self.begin(kind, Some(by_agent), window, cx);
    }

    /// The same run going on (its connection came, its question was
    /// answered): no press, so it stays whose it was.
    pub(super) fn resume(&mut self, kind: RunKind, window: &mut Window, cx: &mut Context<Self>) {
        self.begin(kind, None, window, cx);
    }

    fn begin(&mut self, kind: RunKind, by_agent: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        // Every run (keys, buttons, the gutter) closes the suggestions.
        self.clear_suggestions(cx);
        // While more rows load, nothing runs, and nothing of this press is
        // kept for later.
        if self.is_paging(cx) {
            self.next_run_reason = None;
            self.preconfirmed = None;
            return;
        }
        // A run waiting for its connection is its starter's. An agent's press
        // doesn't join yours; yours takes the place of an agent's, which is
        // told its run didn't start.
        if let Some(by_agent) = by_agent
            && self.is_waiting_for_connection()
        {
            if by_agent && self.run_by.is_none() {
                self.next_run_reason = None;
                return;
            }
            if !by_agent && self.run_by.is_some() {
                self.end_wait(cx);
                self.pending = None;
                // Nor its answered questions: on the same statement, you
                // are still asked yours.
                self.preconfirmed = None;
                self.agent_wait_replaced = true;
            }
        }
        // A new run of its own: not the rest of a stopped file run (nor one
        // that waits in line for a connection).
        if self.running.is_none() && self.confirming.is_none() && self.waiting.is_none() {
            self.confirm_stop = None;
            self.append_outputs = false;
            self.confirm_answer = None;
            self.held_commit = None;
            self.sqlplus_stop = None;
            self.unread_rest = None;
            self.left = None;
            self.commit_allowed_for = None;
        }
        // Your press carries no agent's reason, nor its answered questions,
        // whatever was left behind (its wait failed, or you ended it).
        let fresh = self.running.is_none() && self.confirming.is_none() && !self.append_outputs;
        if fresh && by_agent == Some(false) {
            self.next_run_reason = None;
            self.preconfirmed = None;
        }
        // A run no agent gave a reason for is held to no agent's card.
        if self.next_run_reason.is_none() && fresh {
            self.card = None;
        }
        // Who runs it is who pressed; a run going on keeps its starter.
        if fresh && let Some(by_agent) = by_agent {
            self.run_by = by_agent.then(|| self.agent_strip.as_ref().map_or_else(|| "The agent".to_string(), |s| s.agent.clone()));
            self.run_by_you = !by_agent;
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
        // The run replaces the rows the keyboard may be in.
        if kind == RunKind::Table && self.table.is_some() {
            self.hold_rows_keyboard(window, cx);
        }
        // Your own SQL ends edit mode; with open changes the grid asks
        // first, and runs this again once they are ended.
        if kind != RunKind::Table {
            let tab = cx.entity().downgrade();
            let again = move |window: &mut Window, cx: &mut App| {
                _ = tab.update(cx, |tab, cx| tab.resume(kind, window, cx));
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

    /// From a file that couldn't be read exactly, no statement holding such
    /// letters is sent. A file run stops before the first one; `None`:
    /// nothing is sent, and the tab says why.
    fn before_unreadable(&mut self, kind: RunKind, cx: &mut Context<Self>) -> Option<RunKind> {
        if kind == RunKind::Table || !self.has_unread_letters() {
            return Some(kind);
        }
        let file = match kind {
            RunKind::Script => self.statements.len().checked_sub(1).map(|last| (0, last)),
            RunKind::Range(first, last) => Some((first, last)),
            RunKind::Numbered(ix) => Some((ix, ix)),
            _ => None,
        };
        let (first, texts) = match file {
            Some((first, last)) => (first, self.statement_texts(first, last, cx)),
            None => {
                let editor = self.editor.read(cx);
                let (text, selection) = (editor.value(), editor.selected_range());
                let at = self.cursor_statement.unwrap_or(0);
                match text.get(selection.clone()).filter(|_| !selection.is_empty()) {
                    Some(selected) => (at, vec![selected.to_string()]),
                    None => (at, self.statement_texts(at, at, cx)),
                }
            }
        };
        let Some(unread) = texts.iter().position(|sql| self.unreadable(sql)) else { return Some(kind) };
        self.unread_rest = Some((first + unread, texts[unread..].to_vec()));
        if unread > 0 {
            let last = first + unread - 1;
            return Some(if last == first { RunKind::Numbered(first) } else { RunKind::Range(first, last) });
        }
        self.next_run_reason = None;
        self.next_run_source = None;
        self.preconfirmed = None;
        self.messages.clear();
        self.say_unreadable(cx);
        cx.emit(QueryTabEvent::RunningChanged);
        None
    }

    /// Says which statements of a file that couldn't be read weren't sent.
    fn say_unreadable(&mut self, cx: &mut Context<Self>) {
        let Some((at, texts)) = self.unread_rest.take() else { return };
        let title = format!("Statement {} wasn\u{2019}t sent", at + 1);
        self.messages.push(Message::new(Tone::Error, title.clone(), Some(crate::UNREADABLE_STATEMENT.into())));
        let sql = texts.first().map(|sql| sql.trim().to_string());
        self.push_not_sent(not_sent::jnana_problem(&title, Some(crate::UNREADABLE_STATEMENT)).statement(sql).not_run(), cx);
        self.push_not_run((at + 1..).zip(texts.into_iter().skip(1)).collect(), not_sent::Unsent::Refused, cx);
        cx.notify();
    }

    /// Starts a run. What needs a yes or is refused, the session's gate
    /// says when the run comes back ([`Self::finish_gated`]).
    pub(super) fn start_checked(&mut self, kind: RunKind, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_completions(cx);
        // While Reconnect (and run again) waits, a new run would replace the
        // statements it replays (and race the reconnect).
        if self.running.is_some() || self.awaiting_reconnect.is_some() || self.is_paging(cx) {
            if self.running.is_some() {
                // A reason that started nothing marks nothing later.
                self.next_run_reason = None;
                self.run_ignored = true;
                cx.notify();
            } else if self.awaiting_reconnect.is_some() {
                self.say_not_run(cx);
            }
            return;
        }
        // Manual: after a lost session nothing runs until Reconnect, in
        // every kind of loss.
        if self.waits_for_users_reconnect(cx) {
            self.say_not_run(cx);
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
            // The person's own run connects as theirs (they may be asked),
            // but is no press to send a refused secret again; an agent's run
            // and a table's read connect by themselves.
            let asked = if self.run_by.is_none() && kind != RunKind::Table { jnana_connections::Asked::ByRun } else { jnana_connections::Asked::ByItself };
            match connections.read(cx).status(id) {
                ConnStatus::Connecting => self.pending = Some(kind),
                ConnStatus::Failed(e) => {
                    self.pending = Some(kind);
                    self.messages = vec![Message::new(Tone::Info, "Reconnecting…", Some(e.clone()))];
                    // One row for the connection's state: it becomes
                    // "Reconnected", or the driver's failure (phase 23).
                    let by = connections.read(cx).failed_by(id);
                    self.push_not_sent(not_sent::reconnecting(by, &e), cx);
                    connections.update(cx, |c, cx| c.connect(id, asked, cx));
                }
                _ => {
                    if self.hold_run(kind, id, cx) {
                        return;
                    }
                    self.pending = Some(kind);
                    connections.update(cx, |c, cx| c.connect(id, asked, cx));
                }
            }
            cx.notify();
            return;
        };
        // A statement with letters that couldn't be read is not sent.
        let Some(kind) = self.before_unreadable(kind, cx) else { return };
        // A SQL*Plus command is not SQL: the run stops before it.
        if self.stop_at_sqlplus(kind, window, cx) {
            return;
        }
        // An agent never asks to commit: its allowed writes cover its own
        // COMMIT (or END). While the open transaction isn't the agent's own
        // it isn't sent, nor anything after it; the statements before it
        // run and the transaction waits for the user's Commit. Messages says
        // so. (`run_file` sends nothing else into such a transaction,
        // [`Self::agent_kept_out`].)
        // Whose the transaction is: noted as each run starts.
        self.note_run_for_txn(cx);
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
                match self.agent_commit_held(id, cx) {
                    Some(true) => {
                        self.held_commit = Some(HeldCommit { statement: at, sql, rest: last - at, told: false });
                        if at == first {
                            // Nothing before it: nothing runs.
                            self.next_run_reason = None;
                            self.messages.clear();
                            self.tell_held_commit(cx);
                            // Nothing of the run reaches a command after it.
                            self.end_sqlplus(Some(super::not_sent::Unsent::Stopped), cx);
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
        // A file run pauses at each statement the gate asks about (no WHERE,
        // one that commits by itself). The statements before it run; it
        // runs alone behind the question; on yes the run goes on
        // ([`Self::go_on`]). With `confirm_stop` set, this is one of those
        // parts already.
        let file_run = match kind {
            _ if self.confirm_stop.is_some() => None,
            RunKind::Script => Some((0, self.statements.len().saturating_sub(1))),
            RunKind::Range(first, last) => Some((first, last)),
            // What is left of a file run after a question.
            RunKind::Numbered(ix) if self.append_outputs => Some((ix, ix)),
            _ => None,
        };
        if let Some((first, last)) = file_run
            && (last > first || self.append_outputs)
            && let Some(engine) = self.engine(cx)
        {
            let texts = self.statement_texts(first, last, cx);
            if let Some(k) = self.first_confirming(&texts, engine, cx) {
                let at = first + k;
                self.file_run_sql = texts;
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
        // An allowed run sends only what its card showed: asked here, with
        // nothing awaited before it is sent (a wait for a connection, this
        // one's or the lease's below, comes back through this check).
        if self.refuse_off_card(cx) {
            return;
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
        // A part of a file run that asks keeps its place through a wait.
        let Some(lease) = self.lease_or_wait(id, statement, window, cx, move |this, window, cx| {
            if this.confirm_stop.is_some() || this.sqlplus_stop.is_some() || this.unread_rest.is_some() { this.start_checked(kind, window, cx) } else { this.resume(kind, window, cx) }
        }) else {
            return;
        };
        // The run counts its own use of the connection once started; the
        // lease goes back when this returns.
        let connection: Arc<UserSession> = (*lease).clone();
        self.last_session = Some(SessionKey::new(id, connection.id));
        let row_limit = connections.read(cx).row_limit(cx);
        if kind == RunKind::Table {
            let Some(sql) = self.table.as_ref().map(|t| t.sql.to_string()) else { return };
            // The tab has its session now: written as that one reads it.
            let sql = self.results_ui.update(cx, |c, cx| c.for_session(sql, cx));
            self.set_table_query_sql(sql.clone(), cx);
            self.ran_range.clear(cx);
            let agent = self.take_table_run_agent();
            // The table query is Jnana's, whoever it is loaded for.
            let req = RunRequest { who: jnana_db::Who::Jnana(agent), needs_txn: self.needs_txn.take(), ..self.run_request(cx) };
            self.launch(sql, 1, kind, None, connection, Some(lease), row_limit, req, window, cx);
            return;
        }
        if self.editor.read(cx).value().trim().is_empty() {
            return;
        }
        // The numbers in the gutter are those of the statements that run: cut
        // as this session reads the text.
        if self.statements.settings() != connection.server_settings() {
            self.refresh_text_marks(cx);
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
        let settings = connection.server_settings();
        let (ran, script) = run_text_in(kind, &text, selection.clone(), cursor, connection.engine(), settings, |ix| {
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

        let script = self.before_sqlplus(kind, script);
        let statements = jnana_db::sql::split_statements_in(&script, connection.engine(), connection.server_settings());
        let total = statements.len();
        if total == 0 {
            self.next_run_source = None;
            self.messages = vec![Message::new(Tone::Info, "Nothing to run", Some("The editor holds no statement at the cursor.".into()))];
            self.push_not_sent(not_sent::nothing_to_run(), cx);
            cx.notify();
            return;
        }
        // Only an agent's first part carries what it builds on: a later part
        // may follow the file's own commits (DDL), which are no loss.
        let req = RunRequest { names, needs_txn: self.needs_txn.take(), ..self.run_request(cx) };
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
        // Sent: its card is spent.
        self.card = None;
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
        self.leave_opened_for_run(req.who.note().is_some());
        // The table query is Jnana's SQL, not the user's: Activity, not History.
        let unrecorded = kind == RunKind::Table;
        if kind == RunKind::Table {
            self.results_ui.update(cx, |c, cx| c.table_run_sent(cx));
        }
        // What the log gets after this is this run's.
        self.mark_run_start(cx);
        self.on_run_sent(connection.clone(), cx);
        let (handle, work) = if unrecorded {
            connection.start_streaming_unrecorded(&script, row_limit, req, tx)
        } else {
            connection.start_streaming(&script, row_limit, req, tx)
        };
        let stop = self.stop_id();
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = rx.recv().await {
                if this.update_in(cx, |this, window, cx| this.on_stream_event(event, row_limit, window, cx)).is_err() {
                    return;
                }
            }
            // A run that never started ends like one that ran nothing, and
            // says so unless the user stopped it.
            let ended = work.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.in_stop(stop, cx, |this, cx| {
                    let unsent = ended.is_err();
                    let unsent = unsent && this.running.as_ref().is_some_and(|r| !r.cancelling) && this.left.is_none();
                    // A table's own read whose connection was closed under it
                    // (a reconnect) is sent again as the run ends.
                    this.table_unread |= unsent && relaunch.kind == RunKind::Table && this.run_by.is_none();
                    this.finish_gated(ended.unwrap_or(Gated::Ran(())), relaunch, window, cx);
                    if unsent {
                        this.say_never_sent(cx);
                    }
                })
            });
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
        self.running = Some(Running {
            engine: connection.engine(),
            handle: Some(handle),
            stop,
            cancelling: false,
            stop_again: false,
            told: None,
            asked: 0,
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
        self.came_back = false;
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
        self.server_answered = false;
        self.table_unread = false;
        self.selected_output = 0;
        self.selected_set = 0;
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
    /// The run ended without being started: its connection was closed under
    /// it (a reconnect) before anything was sent. Said, with Try again on a
    /// table tab: never an empty tab.
    pub(super) fn say_never_sent(&mut self, cx: &mut Context<Self>) {
        const TITLE: &str = "The connection was closed before the query was sent";
        if self.is_table_tab() {
            self.messages.push(Message::new(Tone::Error, TITLE, None).with_problem(messages::Problem::Lost));
            self.results_ui.update(cx, |c, cx| c.table_run_failed(cx));
        } else {
            self.show_problem(TITLE, Some("Nothing was sent. Run it again.".into()), cx);
        }
        cx.notify();
    }

    fn finish_gated(&mut self, gated: Gated<()>, relaunch: Relaunch, window: &mut Window, cx: &mut Context<Self>) {
        match gated {
            Gated::Ran(()) => self.finish(relaunch.total, window, cx),
            Gated::Refused(refusal) => {
                if self.running.take().is_none() {
                    return;
                }
                self.stop_at_refusal(&refusal, relaunch.total, cx);
                if relaunch.kind == RunKind::Table {
                    self.results_ui.update(cx, |c, cx| c.table_run_failed(cx));
                }
                self.complete_run(relaunch.total, window, cx);
            }
            // A tab the user closed asks nothing: nothing was sent.
            Gated::NeedsConfirmation(_) if self.left.is_some() => {
                if self.running.take().is_some() {
                    cx.emit(QueryTabEvent::RunningChanged);
                    cx.notify();
                }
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
                let sql = shown_script(&relaunch.script);
                let send: Rc<dyn Fn(&mut Self, jnana_db::ConfirmToken, &mut Window, &mut Context<Self>)> = Rc::new(move |this, token, window, cx| {
                    let r = relaunch.clone();
                    let mut req = RunRequest {
                        token: Some(token),
                        expect_epoch: r.expect_epoch,
                        expect_txn: r.expect_txn,
                        source: r.source.clone(),
                        ..this.source_request()
                    };
                    if r.kind == RunKind::Table {
                        req.who = jnana_db::Who::Jnana(req.who.note());
                    }
                    // On the connection the tab kept through the question.
                    let lease = this.confirm_lease.take();
                    this.launch(r.script, r.total, r.kind, r.base, r.session, lease, r.row_limit, req, window, cx);
                });
                self.gate_asks(confirmation, statement, sql, send, window, cx);
            }
        }
    }

    fn on_stream_event(&mut self, event: StreamEvent, row_limit: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((engine, stop)) = self.running.as_ref().map(|r| (r.engine, r.stop)) else { return };
        // A table tab may show another stop by now.
        self.in_stop(stop, cx, |this, cx| this.apply_stream_event(engine, event, row_limit, window, cx));
    }

    /// Shows one streamed event of a run on `engine`.
    pub(super) fn apply_stream_event(&mut self, engine: Engine, event: StreamEvent, row_limit: usize, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            StreamEvent::Started { sql, stmt } => {
                let statement = self.run_base.map(|base| base + stmt);
                let name = statement.and_then(|n| self.statements.get(n)).and_then(|s| s.name()).map(str::to_string);
                self.outputs.push(StatementOutput { sql, statement, name, engine, elapsed: Duration::ZERO, kind: None, body: OutputBody::Pending, more: Vec::new(), error: None, stopped: false, cancelled_here: false, notices: Vec::new(), agent: self.run_by.clone() });
            }
            StreamEvent::Columns { stmt, columns } => {
                let stmt = stmt + self.stmt_offset;
                let Some(sql) = self.outputs.get(stmt).map(|o| o.sql.clone()) else { return };
                let rs = ResultSet { columns, cells: Vec::new(), truncated: false };
                let mut grid = ResultsGrid::new(rs, window, cx);
                grid.set_fetch(Fetch::Arriving);
                let table = self.result_table(grid, &sql, engine, window, cx);
                let Some(output) = self.outputs.get_mut(stmt) else { return };
                output.body = OutputBody::Rows(table);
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
            StreamEvent::Done { stmt, mut summary } => {
                let stmt = stmt + self.stmt_offset;
                let mut message = match &summary.outcome {
                    // The session may have said already what became of it.
                    StreamOutcome::Unknown(_) => {
                        let reconnected = self.lost_strip.as_ref().is_some_and(|s| s.reconnected());
                        let in_flight = self.lost_in_flight.as_ref().filter(|f| session_ui::in_flight_statement(f) == summary.sql.trim());
                        let end = self.session_end(cx);
                        let cut = jnana_db::commit_cut_by(end.as_ref());
                        match !matches!(in_flight, Some(jnana_db::InFlight::RolledBack { .. })) && self.is_own_load(&summary.sql) {
                            true => messages::for_read_lost(&summary.sql, cut),
                            false => messages::for_unknown(&summary.sql, cut, in_flight, self.lost_writes, reconnected),
                        }
                    }
                    _ => messages::for_summary(&summary, row_limit),
                };
                message.session_lost = summary.error_kind == Some(ErrorKind::SessionLost);
                self.server_answered |= summary.sent && summary.error_kind == Some(ErrorKind::Server);
                if message.session_lost {
                    self.table_unread |= !summary.sent && self.run_kind == Some(RunKind::Table) && self.run_by.is_none();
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
                // Someone asked for the cancel: an error now is its answer,
                // not a failure.
                let asked_to_stop = self.running.as_ref().is_some_and(|r| r.cancelling);
                let stopping = asked_to_stop && summary.kind == jnana_db::StatementKind::Read;
                // What the server said while it ran (RAISE NOTICE, warnings,
                // Oracle's DBMS_OUTPUT), after its entry.
                self.messages.extend(messages::for_notices(&summary.notices));
                if let Some(note) = &summary.note {
                    self.messages.push(messages::for_drift(note));
                }
                // The result sets after the first, each with a tab of its own;
                // an error among them fails the statement.
                let mut later = Vec::new();
                let mut failed_later = None;
                for result in std::mem::take(&mut summary.more) {
                    match result {
                        jnana_db::MoreResult::Rows(rs) => later.push(rs),
                        // A CALL's closing OK: no tab (the message counts
                        // the rows it changed).
                        jnana_db::MoreResult::Affected(_) => {}
                        jnana_db::MoreResult::Error(e) => failed_later = Some(e),
                        jnana_db::MoreResult::Cancelled(e) => {
                            failed_later = Some(e);
                            summary.error_kind = Some(ErrorKind::Cancelled);
                        }
                    }
                }
                let Some(sql) = self.outputs.get(stmt).map(|o| o.sql.clone()) else { return };
                let mut more: Vec<_> = later
                    .into_iter()
                    .map(|rs| {
                        let mut grid = ResultsGrid::new(rs, window, cx);
                        grid.mark_loaded(chrono::Local::now());
                        self.result_table(grid, &sql, engine, window, cx)
                    })
                    .collect();
                // An Oracle block returns its result sets after its own
                // count: the first of them is the statement's first result.
                let returned = (matches!(summary.outcome, StreamOutcome::Affected(_)) && !more.is_empty()).then(|| more.remove(0));
                // A table query that failed or was cancelled drops its new
                // grid, and with it what came from the rows before: hold
                // that again for the next ones.
                if self.run_kind == Some(RunKind::Table)
                    && matches!(summary.outcome, StreamOutcome::Error(_) | StreamOutcome::Unknown(_))
                    && let Some(OutputBody::Rows(table)) = self.outputs.get(stmt).map(|o| &o.body)
                    && !(stopping && table.read(cx).delegate().fetched_rows() > 0)
                {
                    let table = table.clone();
                    self.hold_rows_again(&table, window, cx);
                }
                let Some(output) = self.outputs.get_mut(stmt) else { return };
                output.more = more;
                output.elapsed = summary.elapsed;
                output.notices = summary.notices.clone();
                output.kind = Some(summary.kind);
                output.cancelled_here = summary.error_kind == Some(ErrorKind::Cancelled);
                match summary.outcome {
                    StreamOutcome::Rows { count, truncated } => {
                        if let OutputBody::Rows(table) = &output.body {
                            table.update(cx, |t, cx| {
                                // Rows without columns send no cells: the
                                // server's count is all there is.
                                if t.delegate().columns().is_empty() && count > 0 {
                                    t.delegate_mut().set_bare_rows(count);
                                    t.delegate_mut().fit_to_sample(window, cx);
                                    t.refresh(cx);
                                }
                                t.delegate_mut().set_truncated(truncated);
                                ResultsGrid::end_fetch(t, Fetch::Whole, cx);
                                // Its fetch completed: the rows are as of now.
                                t.delegate_mut().mark_loaded(chrono::Local::now());
                                cx.notify();
                            });
                        }
                    }
                    StreamOutcome::Affected(n) => output.body = returned.map_or(OutputBody::Affected(n), OutputBody::Rows),
                    StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => {
                        match &output.body {
                            OutputBody::Rows(table) if stopping && table.read(cx).delegate().fetched_rows() > 0 => {
                                table.update(cx, |t, cx| {
                                    ResultsGrid::end_fetch(t, Fetch::Stopped, cx);
                                    cx.notify();
                                });
                            }
                            _ => output.body = OutputBody::Error,
                        }
                        // With rows kept too: it did not succeed.
                        output.stopped = asked_to_stop;
                        output.error = Some(e.to_string());
                    }
                }
                if failed_later.is_some() {
                    output.error = failed_later;
                }
            }
        }
        cx.notify();
    }

    /// A result tab's grid for one result of `sql`.
    fn result_table(&self, mut grid: ResultsGrid, sql: &str, engine: Engine, window: &mut Window, cx: &mut Context<Self>) -> Entity<TableState<ResultsGrid>> {
        // A table tab's headers carry the marks (Q22-3).
        let is_table = self.table.is_some();
        if is_table {
            grid.set_header_marks(Some(crate::grid::HeaderMarks::default()));
            grid.fit_to_sample(window, cx);
        }
        let key = pins::pin_key(self.connection(cx), sql, engine, grid.column_names());
        grid.restore_pins(key, cx);
        cx.new(|cx| {
            TableState::new(grid, window, cx)
                .cell_selectable(true)
                .row_selectable(true)
                .row_header(false)
                // A table tab's headers drag to move (Q22-4).
                .col_movable(is_table)
                // A header click sorts; it does not select the column.
                .col_selectable(false)
                .sortable(true)
        })
    }

    /// Goes on with a file run that asks: with the statement it asks about
    /// (`ask`), or with what is left after that one ran. `confirm_stop`
    /// names the first of them and how many follow.
    fn go_on(&mut self, ask: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.append_outputs {
            return;
        }
        let Some(stop) = self.confirm_stop else { return };
        let (from, last, count) = (stop.at, stop.at + stop.rest, stop.rest + 1);
        // Statements are taken from the editor by number: after an edit the
        // numbers could name ones the user didn't run.
        let now = self.statement_texts(from, last, cx);
        if now.len() != count || !self.file_run_sql.ends_with(&now) {
            self.stop_changed_file(from, count, cx);
            return;
        }
        // On the connection the run's earlier part was on.
        if let Some(lease) = self.confirm_lease.take()
            && let Some(id) = self.connection(cx)
        {
            self.granted = Some((id, lease));
        }
        let shown = self.outputs.len();
        if ask {
            self.continue_stopped(from, window, cx);
        } else {
            self.confirm_stop = None;
            let kind = if from == last { RunKind::Numbered(from) } else { RunKind::Range(from, last) };
            self.start_checked(kind, window, cx);
        }
        self.granted = None;
        // It didn't start (no connection): it isn't sent later either.
        if self.append_outputs && self.outputs.len() == shown && self.running.is_none() && self.confirming.is_none() {
            self.pending = None;
            self.append_outputs = false;
            self.confirm_stop = None;
            self.stmt_offset = 0;
            self.push_not_run_from(from, count, not_sent::Unsent::Stopped, cx);
            self.end_sqlplus(Some(not_sent::Unsent::Stopped), cx);
            cx.emit(QueryTabEvent::RunningChanged);
            cx.notify();
        }
    }

    /// The file was edited while its run went: what is left is not sent, and
    /// is listed as it read when the run was started.
    fn stop_changed_file(&mut self, from: usize, count: usize, cx: &mut Context<Self>) {
        self.append_outputs = false;
        self.confirm_stop = None;
        self.confirm_lease = None;
        self.stmt_offset = 0;
        let title = "The rest of the file wasn’t run";
        let why = format!("The file changed while it ran, so the run stopped before statement {}.", from + 1);
        self.messages.push(Message::new(Tone::Info, title, Some(why.clone())));
        self.push_not_sent(not_sent::file_changed(title, &why), cx);
        let skip = self.file_run_sql.len().saturating_sub(count);
        let left: Vec<(usize, String)> = (from..).zip(self.file_run_sql[skip..].iter().cloned()).collect();
        self.push_not_run(left, not_sent::Unsent::Stopped, cx);
        self.end_sqlplus(Some(not_sent::Unsent::Stopped), cx);
        cx.emit(QueryTabEvent::RunningChanged);
        cx.notify();
    }

    /// Runs statement `at`, the one a file run asks about, after the ones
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
        let Some(running) = self.running.take() else {
            return;
        };
        if running.cancelling {
            self.cancel_sqlplus();
        }
        // Stop was asked for and the statement finished anyway: the rest of
        // a file run must not follow it.
        if running.cancelling
            && !self.outputs.iter().any(|o| o.error.is_some())
            && let Some(stop) = self.confirm_stop.take()
        {
            let (from, count) = stop.unsent(true);
            self.push_not_run_from(from, count, not_sent::Unsent::Stopped, cx);
        } else if self.confirm_stop.is_some() {
            self.confirm_lease = running.lease;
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
                    ResultsGrid::end_fetch(t, Fetch::Stopped, cx);
                    cx.notify();
                });
            }
        }
        // An answer given before is for one run: a later run of the same
        // statement asks again.
        self.preconfirmed = None;
        // `total` counts this part; a file run that asks adds its parts up.
        let ran = self.outputs.len().saturating_sub(self.stmt_offset);
        let part = total;
        let mut total = self.stmt_offset + part;
        // The next part of a file run, when one follows: whether it is the
        // statement the gate asks about.
        let mut next = None;
        match self.confirm_stop {
            // The statements before the one Jnana asks about ran: it runs
            // next, alone, behind its question, after their results.
            Some(stop) if stop.prefix && !failed && ran >= part => {
                self.confirm_stop = Some(ConfirmStop { prefix: false, ..stop });
                next = Some(true);
            }
            // They failed or were cancelled: the rest never runs either.
            Some(stop) if stop.prefix => {
                self.confirm_stop = None;
                total += stop.rest + 1;
            }
            // The statement it asked about ran: the rest follow. A failure
            // stops the run here, as in any script.
            Some(stop) => {
                self.confirm_stop = None;
                total += stop.rest;
                if stop.rest > 0 && !failed {
                    if ran >= part {
                        self.confirm_stop = Some(ConfirmStop { at: stop.at + 1, rest: stop.rest - 1, prefix: false });
                        next = Some(false);
                    } else {
                        // It never started.
                        self.push_not_run_from(stop.at, stop.rest + 1, not_sent::Unsent::Stopped, cx);
                    }
                }
            }
            None => {}
        }
        match next {
            Some(ask) => {
                self.append_outputs = true;
                cx.defer_in(window, move |this, window, cx| this.go_on(ask, window, cx));
            }
            None => self.confirm_lease = None,
        }
        // The agent's COMMIT that Confirm commits held back, once the
        // statements before it are done.
        if self.confirm_stop.is_none() {
            self.tell_held_commit(cx);
        }
        // A merge waited for this run (phase 15g): the tab moves once
        // nothing of it runs any more.
        self.move_when_idle(cx);
        // A SQL*Plus command and what follows it are of the script too.
        let beyond = self.sqlplus_stop.as_ref().filter(|_| self.confirm_stop.is_none()).map_or(0, |s| s.statements_from_here());
        // Failed, or cancelled by someone: the sentences differ.
        let stopped = self.run_was_stopped();
        let why = if stopped { not_sent::Unsent::Stopped } else { not_sent::Unsent::Failed };
        if failed && let Some(note) = messages::script_stopped(self.outputs.len(), total + beyond, stopped) {
            self.messages.push(note);
            // The statements behind the one that stopped the run never
            // reached the server: one "Not run" row each, so the user sees
            // which they were and not only how many (phase 23,
            // q23-agent-in-file).
            if let Some(last) = self.outputs.last().and_then(|o| o.statement) {
                self.push_not_run_after(last, total - self.outputs.len(), why, cx);
            }
        }
        // The last word on a SQL*Plus command, once no part of the run is left.
        let refused = self.not_sent.iter().any(|r| r.key == "refused");
        let before_it = if self.held_commit.is_some() {
            Some(not_sent::Unsent::Stopped)
        } else if failed {
            Some(why)
        } else if ran < part {
            Some(if refused { not_sent::Unsent::Refused } else { not_sent::Unsent::Stopped })
        } else {
            None
        };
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
            if let Some((engine, error)) = self.outputs.iter().find_map(|o| Some((o.engine, o.error.clone()?))) {
                self.results_ui.update(cx, |c, cx| c.follow_failed(engine, &error, cx));
            }
        }
        // The rows are in: a grid's open changes go to theirs.
        if self.run_kind == Some(RunKind::Table) {
            self.results_ui.update(cx, |c, cx| c.read_done(cx));
            self.give_rows_keyboard_back(cx);
            // Still held, so no rows came: the keyboard is never on nothing.
            if window.focused(cx).is_none() {
                self.keyboard_from_stop(window, cx);
            }
        }
        // Your run of one statement: its rows come forward, else Activity,
        // where the server's words are. Several brought Activity forward as
        // they began (`front_for_run`): you stay where you are now. A table
        // tab never moves: its query block runs from either tab, and it says
        // what its load ran into in place of the grid. An agent's run never
        // moves you off the tab you are on. Between the parts of a file run
        // nothing moves.
        if self.run_by.is_none() && next.is_none() {
            let several = total > 1 || self.outputs.len() > 1;
            if !self.is_table_tab() && (failed || last_rows.is_none() || !several) {
                self.activity_front = failed || last_rows.is_none();
            }
            // You watched your own run: its entries are not "new".
            self.tab_row.seen_your_run();
        }

        // After the front is settled: its row brings Activity forward.
        if self.confirm_stop.is_none() {
            self.end_sqlplus(before_it, cx);
            // What the run stopped short of, its letters unread.
            self.say_unreadable(cx);
        }
        self.after_run(cx);
        if next.is_none() {
            self.stmt_offset = 0;
        }
        // A table tab's own read that never left is sent again by itself,
        // once, on the session the reconnect opened.
        let unread = std::mem::take(&mut self.table_unread);
        let again = unread && !self.table_reread && self.reconnects_itself(cx);
        self.table_reread = again;
        if again {
            self.notice = None;
            self.queue_table_run(window, cx);
        }
        cx.emit(QueryTabEvent::RunningChanged);
        cx.notify();
    }
}
