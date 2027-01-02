//! Paging under the grid: whether the paging line offers more rows, "Load
//! more" and "Load all" (with its confirmation above 100,000 rows), stopping
//! a page on its way, and the note when a fetch stopped at the row limit.
//!
//! Not here: drawing the paging line (`render`), the grid's rows
//! ([`crate::grid`]), when a tab may run or stop (`tab`).

use super::*;
use jnana_db::{RunHandle, StreamEvent, StreamOutcome};
use jnana_ui::system::{DialogWords, Question as _, YesOrNo};
use tokio::sync::mpsc::Receiver;

/// Above this many rows, "Load all" asks first.
const LOAD_ALL_CONFIRM_ROWS: u64 = 100_000;

/// "Stopped at the 10,000-row limit" when the fetch stopped at the row
/// limit: the rows fetched, not those a local filter shows. Nothing while the
/// paging line offers more (it says the same).
pub(crate) fn limit_note(grid: &ResultsGrid, paging: bool) -> Option<String> {
    (grid.truncated() && !paging)
        .then(|| format!("Stopped at the {}-row limit", jnana_db::fmt::count(grid.fetched_rows() as u64)))
}

impl ResultsControls {
    /// Whether the paging line shows: more rows can be fetched.
    pub fn shows_paging(&self) -> bool {
        self.shown.as_ref().is_some_and(|s| s.has_more && (s.from_table || jnana_db::gate::is_plain_read(&s.sql, s.engine)))
    }

    /// Whether a page (or "Load all"'s count) is on its way into the grid on
    /// show: the tab starts no run meanwhile.
    pub fn is_paging(&self) -> bool {
        self.paging.is_some() && self.grid().is_some()
    }

    /// Whether the tab has a run of its own going or waiting to: no page
    /// starts beside it.
    fn tab_busy(&self, cx: &App) -> bool {
        self.tab.upgrade().is_some_and(|tab| {
            let tab = tab.read(cx);
            tab.is_running() || tab.is_waiting_for_connection()
        })
    }

    /// Stops the page on its way; `false` when none is. Dropping its task
    /// drops the run's handle, which cancels the statement on the server, and
    /// nothing more of it arrives. A table tab keeps the rows that came and
    /// says they are not all; a statement's rows were not touched.
    pub(crate) fn stop_page(&mut self, by: &jnana_db::CancelledBy, cx: &mut Context<Self>) -> Option<String> {
        if !self.is_paging() {
            return None;
        }
        self.paging = None;
        let what = if self.paging_all { "Load all" } else { "Load more" };
        let said = match by {
            jnana_db::CancelledBy::User => format!("{what} cancelled by you"),
            jnana_db::CancelledBy::Agent(name) => format!("{what} stopped by {name}"),
            jnana_db::CancelledBy::Jnana => format!("{what} stopped by Jnana"),
        };
        self.own_cancel = *by == jnana_db::CancelledBy::User;
        self.page_stopped = Some(said.clone());
        let grid = self.grid();
        if let (Some(grid), Some(shown)) = (grid, self.shown.as_mut().filter(|s| s.from_table)) {
            shown.paged = true;
            shown.has_more = true;
            grid.update(cx, |t, cx| {
                ResultsGrid::end_fetch(t, Fetch::Stopped, cx);
                cx.notify();
            });
        }
        cx.notify();
        let rows = self.grid().map_or(0, |g| g.read(cx).delegate().fetched_rows());
        let rows = format!("{} row{}", jnana_db::fmt::count(rows as u64), if rows == 1 { " is" } else { "s are" });
        Some(format!("{said}: {rows} loaded."))
    }

    /// The automation driver's click on "Load more" or "Load all".
    #[cfg(debug_assertions)]
    pub fn press_load_more(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.load_more(all, None, window, cx);
    }

    pub(super) fn load_more(&mut self, all: bool, agent: Option<jnana_db::AgentNote>, window: &mut Window, cx: &mut Context<Self>) {
        if self.paging.is_some() || self.tab_busy(cx) {
            return;
        }
        if self.grid().is_none() || self.held(cx).is_some() {
            return;
        }
        let (Some(shown), Some(grid)) = (self.shown.as_ref(), self.grid()) else { return };
        let Some(Ok(acquire)) = self.acquire(cx) else { return };
        self.ran_on_server(cx);
        self.paging_all = all;
        self.page_stopped = None;
        self.own_cancel = false;
        let fetched = grid.read(cx).delegate().fetched_rows();
        let from_table = shown.from_table;
        // Changed rows may have moved in the server's order: the next page
        // overlaps the rows held by as many, and repeats are dropped by key
        // (`grid::saved`).
        let overlap = if from_table { grid.read(cx).delegate().moved_rows().min(fetched) } else { 0 };
        let offset = fetched - overlap;
        let stmt = shown.sql.trim().trim_end_matches(';').to_string();
        let table = self.table.clone();
        // The query the rows on show came from: the bar may say another one.
        let query = self.written(&self.applied, cx);
        // What to run: the next page of the table query, or the statement
        // again with a larger row limit.
        let count_sql = match (&table, from_table) {
            (Some(t), true) => jnana_db::sql::table_count_query(t.engine, &t.target, &query),
            _ => format!("SELECT COUNT(*) FROM ({stmt}) jnana_rows"),
        };
        let page_sql = move |offset: usize, count: usize| match (&table, from_table) {
            (Some(t), true) => jnana_db::sql::table_query_page(t.engine, &t.target, &query, offset, count),
            _ => stmt.clone(),
        };
        let me = cx.entity().downgrade();
        let grid_weak = grid.downgrade();
        // An agent's paging logs under its name, like its other runs; the
        // user's own Fetch more stays the user's, even during its step.
        let tab_tag = Some(self.tab.entity_id().as_u64());
        let request = move || RunRequest { tab: tab_tag, ..RunRequest::of(jnana_db::Who::Jnana(agent.clone())) };
        let task = cx.spawn_in(window, async move |this, cx| {
            // A query connection of the tab's, kept until the page's run has
            // started (the run then counts its own use).
            let Ok(lease) = acquire.await else {
                _ = this.update(cx, |this, cx| {
                    this.paging = None;
                    cx.notify();
                });
                return;
            };
            let connection: std::sync::Arc<jnana_db::UserSession> = (*lease).clone();
            let total = if all {
                // The handle lives as long as this task: dropping it cancels.
                let (_handle, done) = connection.start_count(&count_sql, request());
                match done.await.ok().and_then(Gated::ran).map(|r| r.outcome) {
                    Some(Outcome::Rows(rs)) => rs.cell(0, 0).and_then(|v| v.parse::<u64>().ok()),
                    _ => None,
                }
            } else {
                None
            };
            // Load all with a known count fetches everything: nothing is left
            // after it (QA: the links stayed at 20,000 of 20,000).
            let everything = all && total.is_some();
            let run = {
                let me = me.clone();
                let grid_weak = grid_weak.clone();
                let connection = connection.clone();
                let request = request.clone();
                move |rows: usize, cx: &mut App| -> Task<()> {
                    let _lease = &lease;
                    let me = me.clone();
                    let grid_weak = grid_weak.clone();
                    // A table tab's page streams into the grid as it arrives.
                    if from_table {
                        let (tx, rx) = tokio::sync::mpsc::channel::<StreamEvent>(16);
                        let (handle, work) = connection.start_streaming_unrecorded(&page_sql(offset, rows), rows, request(), tx);
                        let work = async move { work.await.unwrap_or(Gated::Ran(())) };
                        return stream_page(me, grid_weak, handle, rx, work, rows, everything, cx);
                    }
                    // A statement runs again with a larger row limit.
                    let (handle, work) = connection.start_script_unrecorded(&page_sql(0, 0), fetched + rows, request());
                    cx.spawn(async move |cx| {
                        let result = work.await.unwrap_or(Gated::Ran(Vec::new()));
                        drop(handle);
                        _ = me.update(cx, |this, cx| {
                            this.paging = None;
                            let Some(grid) = grid_weak.upgrade() else { return };
                            // Paging re-runs a plain read: the gate lets it go, or
                            // says why not (a lost session), as an error.
                            let outcome = match result {
                                Gated::Ran(results) => results.into_iter().next().map(|r| r.outcome),
                                Gated::Refused(refusal) => Some(Outcome::Error(refusal.message)),
                                Gated::NeedsConfirmation(_) => None,
                            };
                            match outcome {
                                Some(Outcome::Rows(rs)) => {
                                    let truncated = rs.truncated;
                                    grid.update(cx, |t, cx| {
                                        t.delegate_mut().replace_rows(rs.cells, truncated);
                                        cx.notify();
                                    });
                                    Self::fetch_completed(&grid, cx);
                                    if let Some(shown) = this.shown.as_mut() {
                                        shown.paged = true;
                                        shown.has_more = truncated;
                                    }
                                }
                                Some(Outcome::Error(e) | Outcome::Unknown(e)) => say_error(&e, cx),
                                _ => {}
                            }
                            cx.notify();
                        });
                    })
                }
            };
            _ = this.update_in(cx, |this, window, cx| {
                let rows = match (all, total) {
                    (false, _) => DEFAULT_TABLE_LIMIT + overlap,
                    (true, Some(total)) => (total as usize).saturating_sub(if from_table { offset } else { 0 }).max(1),
                    // The count failed: fetch up to the app's row limit.
                    (true, None) => ConnectionRegistry::global(cx).read(cx).row_limit(cx),
                };
                let rows = if !from_table && !all { DEFAULT_TABLE_LIMIT } else { rows };
                match total {
                    Some(total) if total > LOAD_ALL_CONFIRM_ROWS => {
                        this.paging = None;
                        cx.notify();
                        let me = cx.entity().downgrade();
                        let title = SharedString::from(format!("Load all {} rows?", jnana_db::fmt::count(total)));
                        let run = Rc::new(std::cell::RefCell::new(Some(run)));
                        window.open_alert_dialog(cx, move |dialog, _, _| {
                            let run = run.clone();
                            let me = me.clone();
                            dialog
                                .title(DialogWords::new("load-all-title", title.clone()))
                                .description(DialogWords::new("load-all-text", "Fetching this many rows takes a while and holds them all in memory."))
                                .question(YesOrNo::new("Load all").on_yes(move |_, _, cx| {
                                    if let Some(run) = run.borrow_mut().take() {
                                        _ = me.update(cx, |this, cx| {
                                            // A run may have started behind the question.
                                            if !this.tab_busy(cx) {
                                                this.paging = Some(run(rows, cx));
                                                cx.notify();
                                            }
                                        });
                                    }
                                }))
                        });
                    }
                    // The page's task takes this one's place.
                    _ => this.paging = Some(run(rows, &mut **cx)),
                }
            });
        });
        self.paging = Some(task);
        cx.notify();
    }

    /// One event of a table page on its way into `grid`; `rows` were asked
    /// for, and `everything` when they are all that was left. `false`: that
    /// grid is no longer shown, so stop. An error keeps the rows that came,
    /// and Load more offers the rest.
    fn page_event(&mut self, grid: &WeakEntity<TableState<ResultsGrid>>, event: StreamEvent, rows: usize, everything: bool, cx: &mut Context<Self>) -> bool {
        let Some(grid) = grid.upgrade().filter(|g| self.grid().as_ref() == Some(g)) else { return false };
        match event {
            StreamEvent::Rows { cells, .. } => grid.update(cx, |t, cx| ResultsGrid::add_arrived(t, cells, cx)),
            StreamEvent::Done { summary, .. } => {
                grid.update(cx, ResultsGrid::settle_arrived);
                self.paging = None;
                let has_more = match summary.outcome {
                    StreamOutcome::Rows { count, .. } => {
                        grid.update(cx, |t, cx| {
                            ResultsGrid::end_fetch(t, Fetch::Whole, cx);
                            cx.notify();
                        });
                        Self::fetch_completed(&grid, cx);
                        count >= rows && !everything
                    }
                    StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => {
                        say_error(&e, cx);
                        true
                    }
                    StreamOutcome::Affected(_) => false,
                };
                if let Some(shown) = self.shown.as_mut() {
                    shown.paged = true;
                    shown.has_more = has_more;
                }
                cx.notify();
            }
            StreamEvent::Started { .. } | StreamEvent::Columns { .. } => {}
        }
        true
    }

    /// Plays `events` as the next page of the table on show (`rows` asked
    /// for), still loading until they say it ended.
    #[cfg(any(test, feature = "test-support"))]
    pub fn page_for_test(&mut self, rows: usize, events: Vec<StreamEvent>, cx: &mut Context<Self>) {
        let Some(grid) = self.grid().map(|g| g.downgrade()) else { return };
        self.paging = Some(Task::ready(()));
        for event in events {
            self.page_event(&grid, event, rows, false, cx);
        }
        cx.notify();
    }

    /// A page streaming on `handle`, fed by the sender returned (a test is the
    /// server), as "Load 1,000 more" streams its own.
    #[cfg(any(test, feature = "test-support"))]
    pub fn page_stream_for_test(&mut self, handle: RunHandle, rows: usize, cx: &mut Context<Self>) -> Option<tokio::sync::mpsc::Sender<StreamEvent>> {
        let grid = self.grid()?.downgrade();
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        let me = cx.entity().downgrade();
        self.paging = Some(stream_page(me, grid, handle, rx, async { Gated::Ran(()) }, rows, false, cx));
        cx.notify();
        Some(tx)
    }
}

/// A table page on its way into `grid`, until it ends. The task holds the
/// run's handle: dropping the task cancels the statement.
#[allow(clippy::too_many_arguments)]
fn stream_page(
    me: WeakEntity<ResultsControls>,
    grid: WeakEntity<TableState<ResultsGrid>>,
    handle: RunHandle,
    mut rx: Receiver<StreamEvent>,
    work: impl std::future::Future<Output = Gated<()>> + 'static,
    rows: usize,
    everything: bool,
    cx: &mut App,
) -> Task<()> {
    cx.spawn(async move |cx| {
        let _handle = handle;
        let mut done = false;
        while let Some(event) = rx.recv().await {
            done |= matches!(event, StreamEvent::Done { .. });
            if !matches!(me.update(cx, |this, cx| this.page_event(&grid, event, rows, everything, cx)), Ok(true)) {
                // Its grid is gone: no page is going any more.
                _ = me.update(cx, |this, cx| {
                    this.paging = None;
                    cx.notify();
                });
                return;
            }
        }
        let gated = work.await;
        if !done {
            _ = me.update(cx, |this, cx| {
                this.paging = None;
                if let Gated::Refused(refusal) = gated {
                    say_error(&refusal.message, cx);
                }
                cx.notify();
            });
        }
    })
}

/// A page's error, as a notification.
fn say_error(e: &str, cx: &mut App) {
    if let Some(window) = cx.active_window() {
        _ = window.update(cx, |_, window, cx| {
            window.push_notification(
                gpui_kit::component::notification::Notification::error(SharedString::from(jnana_db::error::without_position(e).into_owned())),
                cx,
            )
        });
    }
}
