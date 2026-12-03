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

use gpui_kit::{Context, Window};
use jnana_db::{Column, Engine, StreamEvent, StreamOutcome, StreamSummary};
use std::time::Duration;

use super::QueryTab;

impl QueryTab {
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
