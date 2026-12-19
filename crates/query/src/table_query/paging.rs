//! Paging under the grid: whether the paging line offers more rows, "Load 100
//! more" and "Load all" (with its confirmation above 100,000 rows), and the
//! note when a fetch stopped at the row limit.
//!
//! Not here: drawing the paging line (`render`), the grid's rows
//! ([`crate::grid`]).

use super::*;

/// Rows "Load 100 more" fetches.
pub(super) const PAGE_ROWS: usize = 100;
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

    pub(super) fn load_more(&mut self, all: bool, agent: Option<jnana_db::AgentNote>, window: &mut Window, cx: &mut Context<Self>) {
        if self.paging.is_some() {
            return;
        }
        let (Some(shown), Some(grid)) = (self.shown.as_ref(), self.grid()) else { return };
        let Some(Ok(acquire)) = self.acquire(cx) else { return };
        let fetched = grid.read(cx).delegate().fetched_rows();
        let from_table = shown.from_table;
        let stmt = shown.sql.trim().trim_end_matches(';').to_string();
        let table = self.table.clone();
        let query = self.query.clone();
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
        let request = move || RunRequest { agent: agent.clone(), tab: tab_tag, ..RunRequest::default() };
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
                let (_handle, done) = connection.start_script_unrecorded(&count_sql, 1, request());
                let r = done.await.unwrap_or(Gated::Ran(Vec::new()));
                match r.ran().unwrap_or_default().into_iter().next().map(|r| r.outcome) {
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
                move |rows: usize, cx: &mut App| {
                    let _lease = &lease;
                    let (sql, offset, limit) = if from_table {
                        (page_sql(fetched, rows), fetched, rows)
                    } else {
                        (page_sql(0, 0), 0, fetched + rows)
                    };
                    let (handle, work) = connection.start_script_unrecorded(&sql, limit, request());
                    let me = me.clone();
                    let grid_weak = grid_weak.clone();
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
                                    let got = rs.row_count();
                                    let truncated = rs.truncated;
                                    grid.update(cx, |t, cx| {
                                        if offset > 0 {
                                            t.delegate_mut().append_rows(rs.cells, false);
                                        } else {
                                            t.delegate_mut().replace_rows(rs.cells, truncated);
                                        }
                                        cx.notify();
                                    });
                                    Self::fetch_completed(&grid, cx);
                                    if let Some(shown) = this.shown.as_mut() {
                                        shown.paged = true;
                                        shown.has_more = if from_table { got >= rows && !everything } else { truncated };
                                    }
                                }
                                Some(Outcome::Error(e) | Outcome::Unknown(e)) => {
                                    if let Some(window) = cx.active_window() {
                                        _ = window.update(cx, |_, window, cx| {
                                            window.push_notification(
                                                gpui_kit::component::notification::Notification::error(SharedString::from(
                                                    jnana_db::error::without_position(&e).into_owned(),
                                                )),
                                                cx,
                                            )
                                        });
                                    }
                                }
                                _ => {}
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
            };
            _ = this.update_in(cx, |this, window, cx| {
                let rows = match (all, total) {
                    (false, _) => PAGE_ROWS,
                    (true, Some(total)) => (total as usize).saturating_sub(if from_table { fetched } else { 0 }).max(1),
                    // The count failed: fetch up to the app's row limit.
                    (true, None) => ConnectionRegistry::global(cx).read(cx).row_limit(cx),
                };
                let rows = if !from_table && !all { PAGE_ROWS } else { rows };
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
                                .confirm()
                                .title(title.clone())
                                .description("Fetching this many rows takes a while and holds them all in memory.")
                                .ok_text("Load all")
                                .ok_variant(ButtonVariant::Primary)
                                .cancel_text("Cancel")
                                .on_ok(move |_, window, cx| {
                                    if let Some(run) = run.borrow_mut().take() {
                                        _ = me.update(cx, |this, cx| {
                                            this.paging = Some(Task::ready(()));
                                            cx.notify();
                                        });
                                        let _ = window;
                                        run(rows, cx);
                                    }
                                    true
                                })
                        });
                    }
                    _ => run(rows, &mut **cx),
                }
            });
        });
        self.paging = Some(task);
        cx.notify();
    }
}
