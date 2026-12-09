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

impl QueryTab {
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

    /// Puts `handle` in the tab as its running run (no server): closing the
    /// tab, or Cancel, reaches it. `cancel_off`: the connection can't cancel.
    pub fn simulate_running(&mut self, handle: jnana_db::RunHandle, cancel_off: bool, cx: &mut Context<Self>) {
        self.begin_outputs(1);
        self.run_kind = Some(super::RunKind::Statement);
        self.run_base = Some(0);
        self.running = Some(super::Running {
            engine: Engine::Postgres,
            handle: Some(handle),
            cancel_off,
            cancelling: false,
            _task: Task::ready(()),
            _ticker: Task::ready(()),
        });
        cx.notify();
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
        self.begin_outputs(total);
        let row_limit = jnana_ui::AppPrefs::global(cx).row_limit();
        for event in events {
            self.apply_stream_event(engine, event, row_limit, window, cx);
        }
        self.complete_run(total, window, cx);
    }

    /// Plays a finished run of a table tab's table query (⌘0), as
    /// [`Self::replay_run`] does, so its results are the table's own.
    pub fn replay_table_run(&mut self, engine: Engine, events: Vec<StreamEvent>, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_outputs(1);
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
        self.begin_outputs(total);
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
        self.begin_outputs(total);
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
        let mut pending = Some((confirmation, then));
        let mut ask = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.begin_outputs(1);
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
        self.begin_outputs(at);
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
        self.begin_outputs(1);
        self.run_base = statement;
        let row_limit = jnana_ui::AppPrefs::global(cx).row_limit();
        for event in events {
            self.apply_stream_event(engine, event, row_limit, window, cx);
        }
        self.complete_run(1, window, cx);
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
            kind: Engine::Postgres.dialect().statement_kind(sql),
        },
    }
}

thread_local! {
    static APPLIED: std::cell::RefCell<Vec<jnana_db::sql::EditPlan>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Records the plan Apply hands to `apply_edits` (the probe of the headless tests).
pub fn note_applied_plan(plan: &jnana_db::sql::EditPlan) {
    APPLIED.with(|a| a.borrow_mut().push(plan.clone()));
}

/// The plans Apply handed to `apply_edits` on this thread, oldest first.
pub fn applied_plans() -> Vec<jnana_db::sql::EditPlan> {
    APPLIED.with(|a| a.borrow().clone())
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
