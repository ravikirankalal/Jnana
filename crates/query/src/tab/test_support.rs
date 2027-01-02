//! Test support (feature `test-support`): feeds a [`QueryTab`] a run without a
//! database, for the headless UI suite in `crates/app/tests`.
//!
//! A real run needs a live [`jnana_db::Connection`]. [`QueryTab::replay_run`]
//! takes the run's [`StreamEvent`]s instead and plays them through the same
//! steps `launch`, `on_stream_event` and `finish` use: the previous output is
//! cleared (a hidden panel opens), each event builds the grid or outcome, and
//! the end of the run selects the output to show, writes the Messages and
//! emits [`QueryTabEvent::RunningChanged`]. Only the network and the
//! `Running` state (spinner, Cancel) are skipped.
//!
//! A run's requests read `Statement` (⌘↵), `Statement 2` (⌘2, the gutter,
//! the Statements dialog), `Script` (⌘⇧↵) or the table query's SQL (⌘0).

use gpui_kit::{Context, Task, Window};
use jnana_db::{Column, Engine, Gated, StreamEvent, StreamOutcome, StreamSummary};
use std::time::Duration;

use super::QueryTab;

/// What answers a simulated tab's runs ([`QueryTab::simulate`]): the
/// script as sent, the file statement it starts at (0-based), and whether
/// it is sent with the user's yes; `None` fails the run.
pub type SimulatedRuns = std::rc::Rc<dyn Fn(&str, Option<usize>, bool) -> Option<Gated<Vec<StreamEvent>>>>;

impl QueryTab {
    /// The statements (1-based) the panel lists as **not run**, in the
    /// order it shows them. Summary rows are left out: the per-statement
    /// sentence differs by reason while the statements do not, so a test
    /// comparing this with the agent's own list matches on the statements.
    pub fn not_run_numbers_for_test(&self) -> Vec<usize> {
        self.not_sent.iter().filter(|r| r.not_run).map(|r| super::not_sent::statement_number(&r.key).1).collect()
    }

    /// How many cancels the tab has set going, counted as
    /// [`QueryTab::cancel_by`] is entered. A headless test cannot see a
    /// cancel reach the server — the request hops to a tokio thread,
    /// outside gpui's deterministic scheduler — so this is what the Esc
    /// tests assert on: whether the press started a cancel at all.
    pub fn cancel_requests_for_test(&self) -> usize {
        self.cancel_requests
    }

    /// The tab's own rows in its Activity, as title and sentence —
    /// what Messages used to hold (phase 23).
    pub fn not_sent_text_for_test(&self, _cx: &mut Context<Self>) -> Vec<String> {
        self.not_sent.iter().map(|r| format!("{} {}", r.title, r.sentence)).collect()
    }

    /// Puts the tab in the state a file run is in **between** its
    /// statements: nothing on the server, the rest about to start, started
    /// by `agent` (`None`: by the user). The moment a code run ending in it
    /// must still be able to stop (phase 23).
    pub fn set_between_statements_for_test(&mut self, agent: Option<&str>, cx: &mut Context<Self>) {
        self.append_outputs = true;
        self.run_by = agent.map(str::to_string);
        self.confirm_stop = Some(super::ConfirmStop { at: 0, rest: 2, prefix: false });
        cx.notify();
    }

    /// The tab's run waits for a query connection of `connection` (every
    /// one busy), statement `statement` (0-based); nothing is granted until
    /// Cancel ends the wait.
    pub fn simulate_waiting(&mut self, connection: uuid::Uuid, statement: Option<usize>, cx: &mut Context<Self>) {
        self.waiting = Some(super::Waiting {
            connection,
            since: std::time::Instant::now(),
            statement,
            _task: Task::ready(()),
            _ticker: Task::ready(()),
        });
        cx.emit(super::QueryTabEvent::WaitingChanged);
        cx.notify();
    }

    /// Ends the tab's run as one whose connection was closed before it was
    /// sent (a reconnect under it): what `launch` does then.
    pub fn simulate_never_sent(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        self.running = None;
        self.messages.clear();
        self.say_never_sent(cx);
    }

    /// What a server session says at a statement's time limit when it leaves
    /// the statement running.
    pub fn simulate_past_limit(&mut self, words: &str, cx: &mut Context<Self>) {
        self.say_past_limit(Some(words.into()), cx);
    }

    /// The tab's file was written elsewhere with `disk` while its own edits
    /// waited: what the watcher and its check end in, without either.
    pub fn simulate_changed_on_disk(&mut self, disk: &str, cx: &mut Context<Self>) {
        let Some(file) = self.file.as_mut() else { return };
        file.saver.update(cx, |saver, cx| saver.discard(cx));
        std::fs::write(&file.path, disk).expect("the file takes the other text");
        file.note_sent(disk);
        file.disk_change = Some(disk.to_string());
        cx.notify();
    }

    /// Puts `handle` in the tab as its running run (no server): closing the
    /// tab, or Cancel, reaches it. (The flag is kept for callers: Stop is
    /// never off, also where the server can't be told.)
    pub fn simulate_running(&mut self, handle: jnana_db::RunHandle, _cancel_off: bool, cx: &mut Context<Self>) {
        // As `start` does: an agent's run is one it gave a reason for.
        self.run_by = self.next_run_reason.take().map(|_| self.agent_strip.as_ref().map_or_else(|| "The agent".to_string(), |s| s.agent.clone()));
        self.begin_outputs();
        self.run_kind = Some(super::RunKind::Statement);
        self.run_base = Some(0);
        self.running = Some(super::Running {
            engine: Engine::Postgres,
            handle: Some(handle),
            stop: self.stop_id(),
            cancelling: false,
            stop_again: false,
            told: None,
            asked: 0,
            lease: None,
            _task: Task::ready(()),
            _ticker: Task::ready(()),
        });
        cx.notify();
    }

    /// Plays `events` into the run on the tab ([`Self::simulate_running`]),
    /// which goes on: rows still arriving, or a statement ending.
    pub fn play_events(&mut self, engine: Engine, events: Vec<StreamEvent>, window: &mut Window, cx: &mut Context<Self>) {
        let row_limit = jnana_ui::AppPrefs::global(cx).row_limit();
        let stop = self.running.as_ref().map_or_else(|| self.stop_id(), |r| r.stop);
        self.in_stop(stop, cx, |this, cx| {
            for event in events {
                this.apply_stream_event(engine, event, row_limit, window, cx);
            }
        });
    }

    /// Plays a finished run of `total` statements on `engine`, from its
    /// streamed events (see [`rows`], [`affected`], [`failed`]).
    pub fn replay_run(
        &mut self,
        engine: Engine,
        total: usize,
        events: Vec<StreamEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_opened_for_run(false);
        self.begin_outputs();
        let row_limit = jnana_ui::AppPrefs::global(cx).row_limit();
        for event in events {
            self.apply_stream_event(engine, event, row_limit, window, cx);
        }
        self.complete_run(total, window, cx);
    }

    /// Plays a finished run of a table tab's table query (⌘0), as
    /// [`Self::replay_run`] does, so its results are the table's own.
    pub fn replay_table_run(&mut self, engine: Engine, events: Vec<StreamEvent>, window: &mut Window, cx: &mut Context<Self>) {
        // This is the run the tab's first load waited for (a test has no
        // connection to connect): it starts, as a real one takes `pending`.
        self.pending = None;
        self.results_ui.update(cx, |c, cx| c.table_run_sent(cx));
        self.leave_opened_for_run(false);
        self.begin_outputs();
        self.run_kind = Some(super::RunKind::Table);
        let row_limit = jnana_ui::AppPrefs::global(cx).row_limit();
        for event in events {
            self.apply_stream_event(engine, event, row_limit, window, cx);
        }
        self.complete_run(1, window, cx);
    }

    /// Plays a finished run of the whole file (⌘⇧↵), as [`Self::replay_run`]
    /// does, so its results are numbered as the file's statements and the
    /// gutter shows ✓ and ✗ until the next edit.
    pub fn replay_file_run(&mut self, engine: Engine, events: Vec<StreamEvent>, window: &mut Window, cx: &mut Context<Self>) {
        let total = self.statements.len();
        self.leave_opened_for_run(false);
        self.begin_outputs();
        self.run_kind = Some(super::RunKind::Script);
        self.run_base = Some(0);
        self.file_marks = true;
        let row_limit = jnana_ui::AppPrefs::global(cx).row_limit();
        for event in events {
            self.apply_stream_event(engine, event, row_limit, window, cx);
        }
        self.complete_run(total, window, cx);
    }

    /// Plays a run of `total` statements that the session's gate stopped
    /// before sending anything: refused (Messages says why) or waiting for
    /// a yes (the question opens; its yes is a no-op here, with no
    /// connection to send to).
    pub fn replay_gate(&mut self, gated: Gated<()>, total: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_outputs();
        match gated {
            Gated::Ran(()) => self.complete_run(total, window, cx),
            Gated::Refused(refusal) => {
                self.show_refusal(&refusal, cx);
                self.complete_run(total, window, cx);
            }
            Gated::NeedsConfirmation(confirmation) => self.ask_confirmation(confirmation, window, cx, |_, _| {}, |_, _, _| {}),
        }
    }

    /// Plays a run of file statement `statement` (0-based; `None` for a
    /// selection) that the gate asked about, as a real run's end does: an
    /// answer given before ([`QueryTab::run_statement_confirmed`]) sends
    /// it at once, else the question opens. Sent with the token, the run
    /// plays `then` (its events) and records `Confirmed`.
    pub fn replay_confirmation(
        &mut self,
        engine: Engine,
        confirmation: jnana_db::Confirmation,
        statement: Option<usize>,
        then: Vec<StreamEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sql = then.iter().find_map(|e| match e {
            StreamEvent::Started { sql, .. } => Some(sql.clone()),
            _ => None,
        });
        // StreamEvent isn't Clone; the send runs at most once.
        let then = std::cell::RefCell::new(Some(then));
        let send: std::rc::Rc<dyn Fn(&mut Self, jnana_db::ConfirmToken, &mut Window, &mut Context<Self>)> =
            std::rc::Rc::new(move |this, _token, window, cx| {
                this.run_requests.push("Confirmed".into());
                let events = then.borrow_mut().take().unwrap_or_default();
                this.play_one(engine, statement, events, window, cx);
            });
        self.gate_asks(confirmation, statement, sql.unwrap_or_default(), send, window, cx);
    }

    /// Plays a run of the whole file that stops at statement `at` (0-based)
    /// because the gate asks about it, with `rest` statements after it:
    /// `before` are the events of the statements before it, which run
    /// first; then statement `at` comes back asking `confirmation`, and on
    /// yes plays `then`.
    #[allow(clippy::too_many_arguments)]
    pub fn replay_file_stopped(
        &mut self,
        engine: Engine,
        at: usize,
        rest: usize,
        before: Vec<StreamEvent>,
        confirmation: jnana_db::Confirmation,
        then: Vec<StreamEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_stop = Some(super::ConfirmStop { at, rest, prefix: at > 0 });
        self.file_run_sql = self.statement_texts(0, at + rest, cx);
        let mut pending = Some((confirmation, then));
        let mut ask = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.begin_outputs();
            this.run_kind = Some(super::RunKind::Numbered(at));
            this.run_base = Some(at);
            if let Some((c, then)) = pending.take() {
                this.replay_confirmation(engine, c, Some(at), then, window, cx);
            }
        };
        if at == 0 {
            ask(self, window, cx);
            return;
        }
        self.test_continue = Some(Box::new(move |this, _, window, cx| ask(this, window, cx)));
        self.begin_outputs();
        self.run_kind = Some(if at == 1 { super::RunKind::Numbered(0) } else { super::RunKind::Range(0, at - 1) });
        self.run_base = Some(0);
        self.file_marks = true;
        let row_limit = jnana_ui::AppPrefs::global(cx).row_limit();
        for event in before {
            self.apply_stream_event(engine, event, row_limit, window, cx);
        }
        self.complete_run(at, window, cx);
    }

    /// An answer given before for file statement `ix` (0-based), as
    /// [`QueryTab::run_statement_confirmed`] leaves it for its run.
    pub fn set_preconfirmed_for_test(&mut self, ix: usize, reasons: Vec<jnana_db::Reason>) {
        self.preconfirmed = Some((ix, reasons));
    }

    /// One statement's run, played after its confirmation: its result adds
    /// to a stopped file run's (see `begin_outputs`).
    fn play_one(&mut self, engine: Engine, statement: Option<usize>, events: Vec<StreamEvent>, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_outputs();
        self.run_base = statement;
        let row_limit = jnana_ui::AppPrefs::global(cx).row_limit();
        for event in events {
            self.apply_stream_event(engine, event, row_limit, window, cx);
        }
        self.complete_run(1, window, cx);
    }

    /// From now on this tab's runs are answered by `runs` instead of a
    /// database: every way of starting one (⌘↵, the gutter,
    /// [`QueryTab::run_statements`], [`QueryTab::run_statement_confirmed`],
    /// [`QueryTab::run_statement_number`], Run file) goes the usual way up
    /// to sending, including a file run's stop at its first question,
    /// which the tab works out from its connection's profile and
    /// transaction, as a real run does. Then `runs` gets the script as it
    /// would be sent, the file statement it starts at (0-based; `None` for
    /// a selection or the table query), and whether it is sent with the
    /// user's yes (after the question, or an answer given before). Its
    /// `Gated` is the session's answer:
    /// - `Ran(events)`: the events are shown as they would stream;
    /// - `Refused`: Messages say why;
    /// - `NeedsConfirmation`: the real question opens, unless an answer
    ///   given before covers it; yes calls `runs` again with `true`;
    /// - `None`: the run fails with "Not simulated".
    ///
    /// The tab needs a connection with a profile (its engine), for
    /// example one with `Connections::simulate_session`; no session or
    /// pool lease is taken, and `-- jnana:` names aren't written
    /// ([`Self::simulate_naming`] writes them).
    pub fn simulate(&mut self, runs: SimulatedRuns) {
        self.simulated = Some(runs);
    }

    /// [`Self::simulate`], with the queries named before they are sent, by
    /// what names them in a real run.
    pub fn simulate_naming(&mut self, runs: SimulatedRuns) {
        self.simulate(runs);
        self.simulated_names = true;
    }

    /// The rows of the simulated runs from here on arrive `after` the run
    /// starts, by the test's clock, as a server that takes that long answers.
    pub fn answer_late(&mut self, after: Duration) {
        self.simulated_late = Some((after, false));
    }

    /// [`Self::answer_late`] by a server that names the columns at once: the
    /// new grid is drawn, empty, until the rows come.
    pub fn answer_rows_late(&mut self, after: Duration) {
        self.simulated_late = Some((after, true));
    }

    /// Ends the late run under way (its columns already here, see
    /// [`Self::answer_rows_late`]) as one the server cancelled: no rows come.
    pub fn cancel_late(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.simulated_due) {
            return;
        }
        let engine = self.engine(cx).unwrap_or(Engine::Postgres);
        let Some(sql) = self.outputs.first().map(|o| o.sql.clone()) else { return };
        let events = failed(0, &sql, "canceling statement due to user request");
        // Its start has been applied.
        self.play(engine, events.into_iter().skip(1).collect(), 1, window, cx);
    }

    /// The events of a simulated run, then its end.
    fn play(&mut self, engine: Engine, events: Vec<StreamEvent>, total: usize, window: &mut Window, cx: &mut Context<Self>) {
        let row_limit = jnana_ui::AppPrefs::global(cx).row_limit();
        for event in events {
            self.apply_stream_event(engine, event, row_limit, window, cx);
        }
        self.complete_run(total, window, cx);
    }

    /// Starts a run of `kind` answered by `runs` (see [`Self::simulate`]).
    pub(super) fn start_simulated(&mut self, kind: super::RunKind, runs: SimulatedRuns, window: &mut Window, cx: &mut Context<Self>) {
        use super::RunKind;
        // The agent's reason is this run's alone, as in a real run.
        self.next_run_reason = None;
        self.card = None;
        let engine = self.engine(cx).unwrap_or(Engine::Postgres);
        let (script, total, base) = if kind == RunKind::Table {
            let Some(sql) = self.table.as_ref().map(|t| t.sql.to_string()) else { return };
            let sql = self.results_ui.update(cx, |c, cx| c.for_session(sql, cx));
            self.set_table_query_sql(sql.clone(), cx);
            self.take_table_run_agent();
            (sql, 1, None)
        } else {
            // Before the text is read, as in a real run: the names are part
            // of it.
            if self.simulated_names {
                self.name_before_run(kind, engine, window, cx);
            }
            let editor = self.editor.read(cx);
            let text = editor.value().to_string();
            if text.trim().is_empty() {
                // The real path says "Nothing to run" here; returning in
                // silence would let a test pass over a case the app
                // reports, which is the one thing test support must not do.
                self.next_run_source = None;
                self.messages = vec![super::Message::new(super::Tone::Info, "Nothing to run", Some("The editor holds no statement at the cursor.".into()))];
                self.push_not_sent(super::not_sent::nothing_to_run(), cx);
                cx.notify();
                return;
            }
            let selection = editor.selected_range();
            let cursor = editor.cursor();
            let (ran, script) =
                super::run_text(kind, &text, selection.clone(), cursor, engine, |ix| self.statements.get(ix).map(|s| s.range().clone()));
            let base = match kind {
                RunKind::Statement if !selection.is_empty() => None,
                RunKind::Statement => ran.as_ref().and_then(|r| self.statements.starting_at(r.start)),
                RunKind::Numbered(ix) | RunKind::Range(ix, _) => ran.as_ref().map(|_| ix),
                RunKind::Script => Some(0),
                RunKind::Table => None,
            };
            let total = jnana_db::sql::split_statements(&script, engine).len();
            if total == 0 {
                self.next_run_source = None;
                self.messages = vec![super::Message::new(super::Tone::Info, "Nothing to run", Some("The editor holds no statement at the cursor.".into()))];
                self.push_not_sent(super::not_sent::nothing_to_run(), cx);
                cx.notify();
                return;
            }
            (script, total, base)
        };
        self.run_simulated(script, total, kind, base, engine, runs, false, window, cx);
    }

    /// Sends one simulated run (`confirmed`: with the user's yes), as
    /// `launch` and `finish_gated` do.
    #[allow(clippy::too_many_arguments)]
    fn run_simulated(
        &mut self,
        script: String,
        total: usize,
        kind: super::RunKind,
        base: Option<usize>,
        engine: Engine,
        runs: SimulatedRuns,
        confirmed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_script = Some(script.clone());
        self.run_notice = None;
        self.next_run_source = None;
        if kind == super::RunKind::Table {
            self.results_ui.update(cx, |c, cx| c.table_run_sent(cx));
        }
        self.leave_opened_for_run(false);
        self.begin_outputs();
        self.front_for_run(total, cx);
        self.run_kind = Some(kind);
        self.run_base = base;
        self.file_marks = matches!(kind, super::RunKind::Script | super::RunKind::Range(..)) || (self.file_marks && self.stmt_offset > 0);
        match runs(&script, base, confirmed) {
            Some(Gated::Ran(events)) => match self.simulated_late {
                Some((after, columns_first)) => {
                    let mut events = events;
                    if columns_first {
                        let head = events.iter().position(|e| matches!(e, StreamEvent::Rows { .. })).unwrap_or(0);
                        let row_limit = jnana_ui::AppPrefs::global(cx).row_limit();
                        for event in events.drain(..head) {
                            self.apply_stream_event(engine, event, row_limit, window, cx);
                        }
                    }
                    self.simulated_due = true;
                    cx.spawn_in(window, async move |tab, cx| {
                        cx.background_executor().timer(after).await;
                        _ = tab.update_in(cx, |tab, window, cx| {
                            // Not one cancelled meanwhile.
                            if std::mem::take(&mut tab.simulated_due) {
                                tab.play(engine, events, total, window, cx)
                            }
                        });
                    })
                    .detach();
                }
                None => self.play(engine, events, total, window, cx),
            },
            Some(Gated::Refused(refusal)) => {
                self.stop_at_refusal(&refusal, total, cx);
                if kind == super::RunKind::Table {
                    self.results_ui.update(cx, |c, cx| c.table_run_failed(cx));
                }
                self.complete_run(total, window, cx);
            }
            Some(Gated::NeedsConfirmation(confirmation)) => {
                cx.emit(super::QueryTabEvent::RunningChanged);
                cx.notify();
                let statement = if total == 1 { base } else { None };
                let sql = script.clone();
                let send: std::rc::Rc<dyn Fn(&mut Self, jnana_db::ConfirmToken, &mut Window, &mut Context<Self>)> =
                    std::rc::Rc::new(move |this, _token, window, cx| {
                        this.run_simulated(script.clone(), total, kind, base, engine, runs.clone(), true, window, cx);
                    });
                self.gate_asks(confirmation, statement, sql, send, window, cx);
            }
            None => {
                self.messages.push(super::Message::new(super::Tone::Error, "Not simulated", Some(script)));
                self.complete_run(total, window, cx);
            }
        }
    }

    /// What each run of this tab asked for, oldest first: a table query's
    /// SQL, else the kind of run (`Statement`, `Script`). Recorded before the
    /// connection is needed, so it shows runs a test has no database for.
    pub fn run_requests(&self) -> &[String] {
        &self.run_requests
    }
}

fn done(stmt: usize, sql: &str, outcome: StreamOutcome) -> StreamEvent {
    StreamEvent::Done {
        stmt,
        summary: StreamSummary {
            sql: sql.to_string(),
            outcome,
            elapsed: Duration::from_millis(2),
            first_rows_after: None,
            error_kind: None,
            note: None,
            sent: true,
            notices: Vec::new(),
            more: Vec::new(),
            kind: Engine::Postgres.dialect().statement_kind(sql),
        },
    }
}

/// The events of statement `stmt` returning `rows` under `columns`
/// (`(name, type)`); `truncated` marks a fetch stopped at the row limit.
pub fn rows(
    stmt: usize,
    sql: &str,
    columns: &[(&str, &str)],
    rows: &[&[Option<&str>]],
    truncated: bool,
) -> Vec<StreamEvent> {
    let cells: Vec<Option<Box<str>>> = rows.iter().flat_map(|r| r.iter().map(|c| c.map(Box::from))).collect();
    vec![
        StreamEvent::Started { stmt, sql: sql.to_string() },
        StreamEvent::Columns { stmt, columns: columns.iter().map(|(n, t)| Column::new(*n, *t)).collect() },
        StreamEvent::Rows { stmt, cells },
        done(stmt, sql, StreamOutcome::Rows { count: rows.len(), truncated }),
    ]
}

/// The events of statement `stmt` that changed `n` rows.
pub fn affected(stmt: usize, sql: &str, n: u64) -> Vec<StreamEvent> {
    vec![StreamEvent::Started { stmt, sql: sql.to_string() }, done(stmt, sql, StreamOutcome::Affected(n))]
}

/// The events of statement `stmt` that the server rejected with `error`.
pub fn failed(stmt: usize, sql: &str, error: &str) -> Vec<StreamEvent> {
    vec![StreamEvent::Started { stmt, sql: sql.to_string() }, done(stmt, sql, StreamOutcome::Error(error.to_string()))]
}

/// The events of statement `stmt` that was running when the connection
/// dropped: its outcome is unknown.
pub fn unknown(stmt: usize, sql: &str) -> Vec<StreamEvent> {
    let mut done = done(stmt, sql, StreamOutcome::Unknown("connection reset by peer".into()));
    if let StreamEvent::Done { summary, .. } = &mut done {
        summary.error_kind = Some(jnana_db::ErrorKind::OutcomeUnknown);
    }
    vec![StreamEvent::Started { stmt, sql: sql.to_string() }, done]
}

/// The events of statement `stmt` that ran, after which the session turned
/// a safety setting back on: `note` says so.
pub fn with_drift(stmt: usize, sql: &str, note: &str) -> Vec<StreamEvent> {
    let mut done = done(stmt, sql, StreamOutcome::Affected(0));
    if let StreamEvent::Done { summary, .. } = &mut done {
        summary.note = Some(note.to_string());
    }
    vec![StreamEvent::Started { stmt, sql: sql.to_string() }, done]
}

/// The events of statement `stmt` that was not sent: the session was found
/// lost and reconnected first ("did not run").
pub fn not_sent(stmt: usize, sql: &str) -> Vec<StreamEvent> {
    let mut done = done(stmt, sql, StreamOutcome::Error("Reconnected to shop (test). Your last statement did not run; run it again.".into()));
    if let StreamEvent::Done { summary, .. } = &mut done {
        summary.error_kind = Some(jnana_db::ErrorKind::SessionLost);
        summary.sent = false;
    }
    vec![StreamEvent::Started { stmt, sql: sql.to_string() }, done]
}
