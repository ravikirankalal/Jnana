//! Edit mode of a table tab's grid: turning it on and off, the pending
//! changes and what happens to them (Done, Discard, the prompts before a
//! re-run), typing into cells, Review and Apply in one transaction.
//!
//! Not here: whether the table can be edited at all (`edit_check`), the plan
//! and its dialogs ([`crate::edit`]), and drawing the strip and toggle
//! (`render`).

use super::*;

impl ResultsControls {
    /// The query connection whose state the tab shows (for literal styles).
    fn user_session(&self, cx: &App) -> Option<std::sync::Arc<jnana_db::UserSession>> {
        let key = self.tab.upgrade()?.read(cx).session_key_or_primary(cx)?;
        ConnectionRegistry::global(cx).read(cx).user_session(key)
    }

    pub(super) fn pending_changes(&self, cx: &App) -> usize {
        self.grid().and_then(|g| g.read(cx).delegate().edit_session().map(|s| s.change_count())).unwrap_or(0)
    }

    /// Unsaved grid edits (changed rows).
    pub fn has_pending_changes(&self, cx: &App) -> bool {
        self.pending_changes(cx) > 0
    }

    /// Before something re-runs the table query and so replaces the grid:
    /// with unsaved edits, asks "Discard N unsaved changes?" (Discard /
    /// Keep editing) and calls `then` only after Discard. Without any,
    /// calls `then` at once.
    pub fn confirm_discard(
        &mut self,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.pending_changes(cx);
        if count == 0 {
            then(self, window, cx);
            return;
        }
        let me = cx.entity().downgrade();
        let then = std::cell::Cell::new(Some(then));
        edit::open_discard_prompt(
            count,
            move |window, cx| {
                let Some(then) = then.take() else { return };
                _ = me.update(cx, |this, cx| {
                    this.discard(cx);
                    then(this, window, cx);
                });
            },
            window,
            cx,
        );
    }

    /// How the last Review ended (Applied, Discarded or Cancelled).
    pub fn last_review(&self) -> Option<&ReviewOutcome> {
        self.last_review.as_ref()
    }

    /// The Edit toggle (and ToggleEditMode): on when allowed; off asks first
    /// when changes are pending.
    pub fn toggle_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing {
            self.done(window, cx);
        } else if self.edit_availability(cx) == EditAvailability::Enabled {
            self.editing = true;
            self.start_editing(window, cx);
        }
        cx.notify();
    }

    pub(super) fn start_editing(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(table), Some(keys), Some(grid)) = (self.table.clone(), self.key_columns(cx), self.grid()) else {
            self.editing = false;
            return;
        };
        if grid.read(cx).delegate().is_editing() {
            return;
        }
        grid.update(cx, |t, cx| {
            ResultsGrid::relayout(t, cx, |g| g.set_edit_session(Some(EditSession::new(table.target.clone(), keys))));
        });
    }

    pub(super) fn stop_editing(&mut self, cx: &mut Context<Self>) {
        self.editing = false;
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| ResultsGrid::relayout(t, cx, |g| g.set_edit_session(None)));
        }
        cx.notify();
    }

    /// Before your own SQL runs: edit mode ends, at once without pending
    /// changes (true: run), else after the Done prompt (false: not now;
    /// Discard calls `again`).
    pub fn allow_user_run(
        &mut self,
        again: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.editing {
            return true;
        }
        let count = self.pending_changes(cx);
        if count == 0 {
            self.stop_editing(cx);
            return true;
        }
        let me = cx.entity().downgrade();
        edit::open_done_prompt(
            count,
            move |choice, window, cx| {
                _ = me.update(cx, |this, cx| match choice {
                    DoneChoice::Review => this.review(window, cx),
                    DoneChoice::Discard => {
                        this.discard(cx);
                        this.stop_editing(cx);
                    }
                });
                if choice == DoneChoice::Discard {
                    again(window, cx);
                }
            },
            window,
            cx,
        );
        false
    }

    /// Turns edit mode on over the grid on show, as if the table query's
    /// rows were shown and `keys` were the table's primary key (headless
    /// tests have no server to ask).
    #[cfg(any(test, feature = "test-support"))]
    pub fn edit_for_test(&mut self, keys: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.meta = TableMeta::Ready { is_view: false, keys, bind_types: Vec::new(), not_null: Vec::new(), required: Vec::new() };
        if let Some(shown) = self.shown.as_mut() {
            shown.from_table = true;
        }
        self.toggle_edit(window, cx);
    }

    /// The table's NOT NULL columns, as the edit check would read them.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_not_null_for_test(&mut self, columns: Vec<String>) {
        if let TableMeta::Ready { not_null, .. } = &mut self.meta {
            *not_null = columns;
        }
    }

    /// The columns a new row must give, as the edit check would read them.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_required_for_test(&mut self, columns: Vec<String>) {
        if let TableMeta::Ready { required, .. } = &mut self.meta {
            *required = columns;
        }
    }

    /// The user sets a shown cell (data column), as typing into it would.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_cell_for_test(&mut self, row: usize, col: usize, value: &str, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| {
                t.delegate_mut().set_cell_value(row, col, Some(value.to_string()));
                cx.notify();
            });
        }
    }

    /// The user starts typing into the cell at a shown row and data column.
    #[cfg(any(test, feature = "test-support"))]
    pub fn begin_typing_for_test(&mut self, row: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| {
                // Past the row numbers and the checkboxes.
                let table_col = t.delegate().lead() + col;
                t.delegate_mut().begin_edit(row, table_col, window, cx);
                cx.notify();
            });
        }
    }

    /// Marks the first shown row for deletion (a pending change), for tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn delete_first_row_for_test(&mut self, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| {
                let row = t.delegate().data_row(0);
                if let (Some(row), Some(s)) = (row, t.delegate_mut().edit_session_mut()) {
                    s.set_deleted(row, true);
                }
                cx.notify();
            });
        }
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn is_editing(&self) -> bool {
        self.editing
    }

    /// Done: leaves edit mode, asking first when changes are pending.
    pub fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.pending_changes(cx);
        if count == 0 {
            self.stop_editing(cx);
            return;
        }
        let me = cx.entity().downgrade();
        edit::open_done_prompt(
            count,
            move |choice, window, cx| {
                _ = me.update(cx, |this, cx| match choice {
                    DoneChoice::Review => this.review(window, cx),
                    DoneChoice::Discard => {
                        this.discard(cx);
                        this.stop_editing(cx);
                    }
                });
            },
            window,
            cx,
        );
    }

    /// Records how a Review ended (with the failed Apply still standing), for
    /// an agent that asked.
    pub(super) fn record_review(&mut self, result: ReviewResult, rows_written: usize) {
        let mut outcome = ReviewOutcome::new(result, rows_written);
        outcome.failure = self.apply_failure.clone();
        self.last_review = Some(outcome);
        self.agent_untold = self.agent_asked;
    }

    pub fn discard(&mut self, cx: &mut Context<Self>) {
        if self.pending_changes(cx) > 0 {
            self.record_review(ReviewResult::Discarded, 0);
            self.apply_failure = None;
        }
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| {
                let grid = t.delegate_mut();
                grid.cancel_edit();
                if let Some(s) = grid.edit_session_mut() {
                    s.discard();
                }
                grid.clear_agent_changes();
                cx.notify();
            });
        }
        cx.notify();
    }

    /// "+ Add row": a new row under the fetched ones, its first cell open
    /// for typing.
    pub fn add_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(grid) = self.grid() else { return };
        grid.update(cx, |t, cx| {
            if let Some(row) = t.delegate_mut().add_row(window, cx) {
                t.scroll_to_row(row, cx);
            }
            cx.notify();
        });
    }

    /// A double click in the grid: in edit mode, type into the cell.
    pub fn on_double_click(&mut self, row: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing {
            return;
        }
        let Some(grid) = self.grid() else { return };
        grid.update(cx, |t, cx| {
            t.delegate_mut().begin_edit(row, col, window, cx);
            cx.notify();
        });
    }

    /// Edit mode's "Set to NULL" for a cell; a fetched row's NOT NULL
    /// column is left as it is (the menu item is off for it).
    pub fn set_null(&mut self, row: usize, col: usize, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid() {
            let refused = {
                let g = grid.read(cx).delegate();
                g.data_row(row).is_some() && g.data_col(col).and_then(|c| g.columns().get(c)).is_some_and(|c| self.is_not_null(&c.name))
            };
            if refused {
                return;
            }
            grid.update(cx, |t, cx| {
                t.delegate_mut().set_cell_null(row, col);
                cx.notify();
            });
        }
    }

    /// The Review dialog's panel while it is open (test support, and the
    /// automation driver in debug builds).
    #[cfg(any(test, feature = "test-support", debug_assertions))]
    pub fn review_panel(&self) -> Option<Entity<ReviewPanel>> {
        self.review.clone()
    }

    /// Review: the plan that runs in one transaction on Apply.
    pub fn review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(table), Some(grid)) = (self.table.clone(), self.grid()) else { return };
        let (changes, columns, keys) = grid.update(cx, |t, cx| {
            t.delegate_mut().commit_edit(cx);
            // The grid is drawn again only for what it is told of.
            cx.notify();
            let g = t.delegate();
            (g.edit_changes(), g.columns().to_vec(), g.edit_session().map(|s| s.key_columns().to_vec()).unwrap_or_default())
        });
        if changes.is_empty() {
            return;
        }
        // A Review of its own: the agent's asking is marked after this.
        self.agent_asked = false;
        self.agent_untold = false;
        // The plan is built once: what Review shows is what Apply runs. A
        // grid column with no catalog match keeps the grid's type, unbound.
        let bind_types = match &self.meta {
            TableMeta::Ready { bind_types, .. } => bind_types.clone(),
            _ => Vec::new(),
        };
        let edit_columns: Vec<jnana_db::sql::EditColumn> = columns
            .iter()
            .map(|c| {
                let bind_type = bind_types.iter().find(|(n, _)| *n == c.name).and_then(|(_, t)| t.clone());
                jnana_db::sql::EditColumn::new(c.name.clone(), c.type_name.clone(), bind_type)
            })
            .collect();
        let plan = jnana_db::sql::edit_plan(table.engine, &table.target, &edit_columns, &keys, &changes);
        self.reviewed = grid.read(cx).delegate().edit_session().map(|s| (grid.downgrade(), s.clone()));
        let style = self.user_session(cx).map(|s| s.literal_style()).unwrap_or_default();
        let connection_name = self
            .connection
            .and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id).cloned())
            .map(|p| match p.environment {
                Some(env) => format!("{} ({})", p.display_name(), env.label()),
                None => p.display_name(),
            })
            .unwrap_or_default();
        let summary = format!(
            "{} to {} on {connection_name}, in one transaction. Values are sent separately from the SQL.",
            edit::changes_label(changes.len()),
            table.target.display()
        );
        let panel = cx.new(|_| ReviewPanel::new(table.engine, summary, plan, style));
        let sub = cx.subscribe_in(&panel, window, move |this, panel, event: &ReviewEvent, window, cx| match event {
            ReviewEvent::Apply => this.apply(panel.clone(), window, cx),
            ReviewEvent::Cancel => {
                if !panel.read(cx).is_applying() {
                    this.review = None;
                    this.record_review(ReviewResult::Cancelled, 0);
                    cx.notify();
                }
            }
        });
        self._subscriptions.push(sub);
        self.review = Some(panel.clone());
        edit::open_review(panel, window, cx);
    }

    /// Whether the reviewed changes are being applied now.
    pub(crate) fn is_applying(&self, cx: &App) -> bool {
        self.review.as_ref().is_some_and(|p| p.read(cx).is_applying())
    }

    /// Applies the plan the Review panel holds.
    fn apply(&mut self, panel: Entity<ReviewPanel>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = panel.read(cx).plan().cloned() else { return };
        // The probe of the headless tests: the plan Review showed is the one handed on.
        #[cfg(any(test, feature = "test-support"))]
        crate::tab::test_support::note_applied_plan(&plan);
        let acquire = match self.acquire(cx) {
            Some(Ok(acquire)) => acquire,
            _ => {
                self.apply_failed(&panel, "The connection is closed. Reconnect, then apply again.".to_string(), false, cx);
                return;
            }
        };
        let rows = self.pending_changes(cx);
        // Its statements show in the tab's own Activity.
        let tab_tag = Some(self.tab.entity_id().as_u64());
        panel.update(cx, |p, cx| p.set_applying(true, cx));
        // The tab's statements are in flight from here (the rail's mark).
        let tab = self.tab.clone();
        cx.defer(move |cx| _ = tab.update(cx, |_, cx| cx.notify()));
        cx.spawn_in(window, async move |this, cx| {
            // A query connection of the tab's (waiting while all are busy);
            // grid edits drain on it (no handle): a failure rolls them back.
            let result = match acquire.await {
                Ok(lease) => {
                    jnana_ui::on_tokio(cx, async move {
                        let r = lease.apply_edits_for(&plan, tab_tag).await;
                        drop(lease);
                        r
                    })
                    .await
                }
                Err(e) => Err(anyhow::anyhow!(e)),
            };
            _ = this.update_in(cx, |this, window, cx| match result {
                Ok(applied) => {
                    window.close_dialog(cx);
                    this.finish_apply(applied, rows, cx);
                }
                Err(e) => {
                    let unknown = e.downcast_ref::<jnana_db::CommitUnknown>().is_some();
                    this.apply_failed(&panel, format!("{e:#}"), unknown, cx)
                }
            });
        })
        .detach();
    }

    /// Nothing was written (or, `unknown`, maybe was: the COMMIT's outcome
    /// never came): the Review says why, and the changes stay.
    fn apply_failed(&mut self, panel: &Entity<ReviewPanel>, why: String, unknown: bool, cx: &mut Context<Self>) {
        self.apply_failure = Some(edit::ApplyFailure { error: jnana_db::error::without_position(&why).into_owned(), unknown });
        self.record_review(ReviewResult::ApplyFailed, 0);
        panel.update(cx, |p, cx| if unknown { p.set_unknown(why, cx) } else { p.set_error(why, cx) });
    }

    /// [`Self::apply_failed`] for a test, on the open Review.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_apply_for_test(&mut self, why: &str, cx: &mut Context<Self>) {
        if let Some(panel) = self.review.clone() {
            self.apply_failed(&panel, why.to_string(), false, cx);
        }
    }

    /// The same when the COMMIT's outcome is unknown.
    #[cfg(any(test, feature = "test-support"))]
    pub fn lose_commit_for_test(&mut self, why: &str, cx: &mut Context<Self>) {
        if let Some(panel) = self.review.clone() {
            self.apply_failed(&panel, why.to_string(), true, cx);
        }
    }

    /// Adds a new row holding `values` (data column, value), for tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn insert_row_for_test(&mut self, values: Vec<(usize, &str)>, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| {
                if let Some(s) = t.delegate_mut().edit_session_mut() {
                    let ix = s.add_row();
                    for (c, v) in values {
                        s.set_new_value(ix, c, Some(v.to_string()), false);
                    }
                }
                cx.notify();
            });
        }
    }

    /// The reviewed changes are committed: the grid takes them in place,
    /// still in edit mode, and the table query is not run again.
    fn finish_apply(&mut self, applied: jnana_db::AppliedEdits, rows: usize, cx: &mut Context<Self>) {
        self.review = None;
        self.apply_failure = None;
        self.show_saved(applied, cx);
        self.discard(cx);
        self.record_review(ReviewResult::Applied, rows);
        cx.notify();
    }

    /// [`Self::finish_apply`] for a test, which has no server: as after the
    /// Review of the pending changes, with what the server would answer.
    #[cfg(any(test, feature = "test-support"))]
    pub fn finish_apply_for_test(&mut self, applied: jnana_db::AppliedEdits, cx: &mut Context<Self>) {
        let rows = self.pending_changes(cx);
        if let Some(grid) = self.grid() {
            grid.update(cx, |t, cx| t.delegate_mut().commit_edit(cx));
            self.reviewed = grid.read(cx).delegate().edit_session().map(|s| (grid.downgrade(), s.clone()));
        }
        self.finish_apply(applied, rows, cx);
    }
}
