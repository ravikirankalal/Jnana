//! The tab's plain accessors and switches for the rest of the app: its
//! title, whether and who is running, its connection (and the merge of
//! duplicate connections), the editor and its wrap / find / format, the
//! output panel's size and dock, and the output it shows.
//!
//! Not here: a table tab's own surface ([`super::table_api`]), running and
//! cancelling ([`super::run_commands`]), the connection held for a run
//! ([`super::lease`]).

use super::*;

impl QueryTab {
    pub fn title(&self) -> SharedString {
        self.title.clone()
    }

    /// Whether there is something to look at beside the text: a run's
    /// results, or an agent's strip.
    pub fn shows_something(&self) -> bool {
        !self.outputs.is_empty() || self.agent_strip.is_some() || self.agent_untitled
    }

    /// Whether the grid holds changes that aren't committed.
    pub fn has_unapplied_edits(&self, cx: &App) -> bool {
        self.results_ui.read(cx).has_pending_changes(cx)
    }

    /// Whether a COMMIT of the grid's changes is under way: it can't be
    /// taken back.
    pub fn is_committing_edits(&self, cx: &App) -> bool {
        self.results_ui.read(cx).is_committing_edits()
    }

    /// The grid's changes: run in its open transaction, and kept unrun.
    pub fn uncommitted_changes(&self, cx: &App) -> (usize, usize) {
        self.results_ui.read(cx).uncommitted_changes()
    }

    /// Calls `then` once no change is open, asking first what to do with
    /// them (closing the tab). Keep editing drops it.
    pub fn ask_before_closing(&mut self, then: impl FnOnce(&mut Window, &mut App) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        self.results_ui.update(cx, |c, cx| {
            // Deferred: `then` may read this tab again.
            c.confirm_leave(crate::table_query::Leaving::Tab, move |_, window, cx| window.defer(cx, then), window, cx)
        });
    }

    /// Rolls back the grid's changes (quitting), then calls `then`.
    pub fn roll_back_edits_then(&mut self, then: impl FnOnce(&mut Window, &mut App) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        self.results_ui.update(cx, |c, cx| c.roll_back_then(move |window, cx| window.defer(cx, then), window, cx));
    }

    /// Whether a run of the table query is waiting for an edit's statement:
    /// it starts by itself once that has answered.
    pub fn is_table_run_waiting(&self, cx: &App) -> bool {
        self.results_ui.read(cx).is_read_waiting()
    }

    /// Whether the table query may run now. Open changes are kept and follow
    /// their rows; while an edit's statement is on its way, the run waits for
    /// it.
    pub(super) fn may_run_table(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let tab = cx.entity().downgrade();
        let again = move |window: &mut Window, cx: &mut App| {
            _ = tab.update(cx, |tab, cx| tab.start(RunKind::Table, window, cx));
        };
        self.results_ui.update(cx, |c, cx| c.may_read(again, window, cx))
    }

    /// Puts `text` into the editor at its cursor (replacing a selection) and
    /// gives the editor the keyboard back.
    /// Nothing in a table tab, which has no editor (phase 22).
    pub fn insert_at_cursor(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_table_tab() {
            return;
        }
        let text = text.to_string();
        self.editor.update(cx, |editor, cx| {
            editor.replace(text, window, cx);
            editor.focus(window, cx);
        });
        self.on_text_edited(window, cx);
        cx.notify();
    }

    /// What the running line says since the statement's time limit passed
    /// with the statement left running, if it did.
    pub fn past_limit(&self) -> Option<std::sync::Arc<str>> {
        self.past_limit.clone().filter(|_| self.running.is_some())
    }

    pub fn is_running(&self) -> bool {
        // Between a file run's first statements and the one it stopped
        // at, it is still running.
        self.running.is_some() || self.append_outputs
    }

    /// Whether "Load more" or "Load all" is fetching. No run starts
    /// meanwhile, and Cancel stops it.
    pub fn is_paging(&self, cx: &App) -> bool {
        self.results_ui.read(cx).is_paging()
    }

    /// Whether a statement of the tab is at its server now: a run, an
    /// Explain, or a grid edit, COMMIT or ROLLBACK. Unlike [`Self::is_running`],
    /// a file run stopped between statements (its question waits for the
    /// user) is not, and neither is a run waiting for its connection.
    pub fn statement_in_flight(&self, cx: &App) -> bool {
        self.running.is_some() || self.explain_run.is_some() || self.results_ui.read(cx).is_sending_edits()
    }

    /// Whether a run **you** started waits for its connection: an agent
    /// starts none meanwhile.
    pub fn users_run_waits(&self) -> bool {
        self.is_waiting_for_connection() && self.run_by.is_none()
    }

    /// Whether a run an **agent** started is going here now (phase 23): a
    /// code run that ends stops its own statements, and a run the user
    /// started in the same tab is theirs and carries on.
    ///
    /// Both halves matter. `run_by` names who started the current *or last*
    /// run, so it outlives the run that set it: without the first half this
    /// would still say "the agent's" while the user's next run was going,
    /// and stopping that would take the user's work for an agent's.
    ///
    /// It uses [`Self::is_running`], not `running.is_some()`, so a file run
    /// between its statements still counts: nothing is on the server for
    /// that moment, but the rest of the run is about to start, and a code
    /// run ending in the gap would otherwise leave it to run on afterwards.
    /// The gap cannot catch a user's run, which has no `run_by`.
    pub fn is_agent_run(&self) -> bool {
        self.is_running() && self.run_by.is_some()
    }

    /// The connection this tab runs on: its own, else the active one.
    pub fn connection(&self, cx: &App) -> Option<Uuid> {
        self.connection.or_else(|| ConnectionRegistry::global(cx).read(cx).active())
    }

    /// Binds the tab to a connection (`None` follows the active connection).
    pub fn set_connection(&mut self, connection: Option<Uuid>, cx: &mut Context<Self>) {
        let before = self.connection(cx);
        let after = connection.or_else(|| ConnectionRegistry::global(cx).read(cx).active());
        if before != after {
            self.forget_other_stops();
            // What the tab holds on the old connection goes back to its pool
            // (closed when a transaction or session state is on it).
            self.end_wait(cx);
            self.granted = None;
            self.confirm_lease = None;
            self.last_session = None;
            let me = self.me;
            ConnectionRegistry::global(cx).update(cx, |c, cx| c.release(me, cx));
        }
        if connection != self.connection {
            // A Reconnect (and run again) of the old connection stays with it:
            // its statements must never run on the new one.
            self.awaiting_reconnect = None;
            self.reconnect_task = None;
            // A run on the old connection is dropped: cancelled, then drains.
            if self.running.take().is_some() {
                self.results_ui.update(cx, |c, cx| c.read_done(cx));
                cx.emit(QueryTabEvent::RunningChanged);
            }
            self.give_rows_keyboard_back_if_idle(cx);
            self.explain_run = None;
        }
        self.connection = connection;
        self.refresh_text_marks(cx);
        cx.notify();
    }

    /// Phase 15g: connection `from` was merged into `to`. A tab on `from`
    /// moves to `to` keeping its text, cursor, results and file; a tab
    /// that is running (or asking, or between the parts of a stopped file
    /// run) stays on `from` until that ends, then moves. False for a tab
    /// on another connection (or on none chosen).
    pub fn move_connection(&mut self, from: Uuid, to: Uuid, cx: &mut Context<Self>) -> bool {
        if self.connection != Some(from) || from == to {
            return false;
        }
        self.moving_to = Some((from, to));
        self.move_when_idle(cx);
        true
    }

    /// Phase 15c: the tab moved to a stricter (read only) copy in a merge.
    /// Its banner says so once ("Now on Ledger, which is read only: the
    /// two saved copies were merged."), until dismissed; later calls do
    /// nothing.
    pub fn note_read_only_after_merge(&mut self, cx: &mut Context<Self>) {
        if self.merge_note_told {
            return;
        }
        let name = self
            .connection(cx)
            .and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()))
            .unwrap_or_else(|| "the kept connection".to_string());
        self.merge_note_told = true;
        self.merge_note = Some(SharedString::from(merge_read_only_text(&name)));
        cx.notify();
    }

    /// The merge note, while it shows ([`Self::note_read_only_after_merge`]).
    pub fn merge_note(&self) -> Option<&SharedString> {
        self.merge_note.as_ref()
    }

    /// Whether a merge waits for this tab's run to end ([`Self::move_connection`]).
    pub fn is_moving(&self) -> bool {
        self.moving_to.is_some()
    }

    /// Moves the tab for a waiting merge once nothing of its run is left.
    pub(super) fn move_when_idle(&mut self, cx: &mut Context<Self>) {
        if self.moving_to.is_none() {
            return;
        }
        let tab = cx.entity().downgrade();
        cx.defer(move |cx| {
            _ = tab.update(cx, |this, cx| {
                if this.running.is_some() || this.confirming.is_some() || this.append_outputs {
                    return;
                }
                let Some((from, to)) = this.moving_to.take() else { return };
                if this.connection != Some(from) {
                    return;
                }
                // Later pin changes on the results shown go to the kept one.
                for output in &this.outputs {
                    for table in (0..=output.more.len()).filter_map(|set| output.table(set)) {
                        table.update(cx, |t, _| t.delegate_mut().move_pin_connection(from, to));
                    }
                }
                this.set_connection(Some(to), cx);
                cx.emit(QueryTabEvent::TitleChanged);
            });
        });
    }

    pub fn editor(&self) -> &Entity<EditorState> {
        &self.editor
    }

    /// Moves each time the editor's text does.
    pub fn text_revision(&self) -> u64 {
        self.text_revision
    }

    /// The SQL in the editor.
    pub fn sql(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    /// The reason an agent gave for the next run (run_statement_number,
    /// run_script): History keeps it with the run's names ("Why"). The run
    /// clears it.
    pub fn set_next_run_reason(&mut self, reason: Option<String>) {
        self.reason_is_new = reason.is_some();
        self.agent_wait_replaced = false;
        self.next_run_reason = reason;
    }

    /// The agent's press is over: one that reached no start keeps nothing,
    /// so the next press is never taken for its.
    pub fn end_agent_press(&mut self) {
        if std::mem::take(&mut self.reason_is_new) {
            self.next_run_reason = None;
            self.preconfirmed = None;
        }
    }

    /// Whether your press took the place of the agent's run while it waited
    /// for its connection.
    pub fn agent_wait_replaced(&self) -> bool {
        self.agent_wait_replaced
    }

    /// The number a tab with no name is called by ("Query 6").
    pub fn number(&self) -> usize {
        self.number
    }

    /// Gives a tab that came back the number it had; new tabs are numbered
    /// after it.
    pub fn restore_number(&mut self, number: usize, cx: &mut Context<Self>) {
        self.number = number;
        super::NEXT_QUERY_NUMBER.fetch_max(number.saturating_add(1), std::sync::atomic::Ordering::Relaxed);
        self.update_title(cx);
        cx.notify();
    }

    /// The name the user gave the tab, if any.
    pub fn custom_title(&self) -> Option<&SharedString> {
        self.custom_title.as_ref()
    }

    /// Names the tab; `None` or a blank name goes back to the title derived
    /// from its SQL. A table tab takes none: it is named after its table.
    pub fn set_custom_title(&mut self, title: Option<SharedString>, cx: &mut Context<Self>) {
        if self.table.is_some() {
            return;
        }
        self.custom_title = title.map(|t| SharedString::from(t.trim().to_string())).filter(|t| !t.is_empty());
        self.update_title(cx);
        cx.notify();
    }

    /// Lays out the selection, else the whole editor, with `sqlformat`. The
    /// change is one undo step.
    pub fn format_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_table_tab() {
            return;
        }
        let engine = self.engine(cx);
        let editor = self.editor.read(cx);
        let text = editor.value().to_string();
        let selection = editor.selected_range();
        let all = selection.is_empty();
        let Some(part) = (if all { Some(text.as_str()) } else { text.get(selection) }) else { return };
        if part.trim().is_empty() {
            return;
        }
        let Some(formatted) = format_sql(part, engine) else {
            window.push_notification(Notification::warning("Laying this out could change what it says, so it was left as it was."), cx);
            return;
        };
        if formatted == part {
            return;
        }
        self.editor.update(cx, |editor, cx| if all { editor.replace_all(formatted, window, cx) } else { editor.replace(formatted, window, cx) });
        self.on_text_edited(window, cx);
        cx.notify();
    }

    pub fn is_word_wrap(&self) -> bool {
        self.word_wrap
    }

    /// Wraps long lines in the editor, or stops wrapping them.
    pub fn toggle_word_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.word_wrap = !self.word_wrap;
        let wrap = self.word_wrap;
        self.editor.update(cx, |editor, cx| editor.set_soft_wrap(wrap, window, cx));
        cx.notify();
    }

    /// Opens the editor's find bar (⌘F in the editor does the same); in a
    /// table tab, find in results.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_table_tab() {
            self.results_ui.update(cx, |c, cx| c.open_find(window, cx));
            return;
        }
        self.editor.focus_handle(cx).focus(window, cx);
        self.editor.update(cx, |editor, cx| editor.open_search(false, cx));
        cx.notify();
    }

    pub fn is_find_open(&self, cx: &App) -> bool {
        self.editor.read(cx).search_session().open
    }

    /// Only the output panel's tab row shows.
    pub fn is_output_hidden(&self) -> bool {
        self.panel == PanelSize::Collapsed
    }

    pub fn is_output_maximized(&self) -> bool {
        self.panel == PanelSize::Maximized
    }

    /// Hides the output panel down to its tab row, or shows it again (⇧⌘J).
    pub fn toggle_output(&mut self, cx: &mut Context<Self>) {
        let next = if self.panel == PanelSize::Collapsed { PanelSize::Normal } else { PanelSize::Collapsed };
        self.set_panel(next, cx);
    }

    /// Gives the output panel the whole tab, or gives the editor back (⇧⌘M).
    pub fn toggle_maximize_output(&mut self, cx: &mut Context<Self>) {
        let next = if self.panel == PanelSize::Maximized { PanelSize::Normal } else { PanelSize::Maximized };
        self.set_panel(next, cx);
    }

    /// Docks the output panel under the editor or beside it, for every tab;
    /// the panel shows at its normal size there.
    pub fn dock_output(&mut self, dock: OutputDock, window: &mut Window, cx: &mut Context<Self>) {
        PaneLayout::update(cx, |layout| layout.set_output_dock(dock));
        self.set_panel(PanelSize::Normal, cx);
        window.refresh();
    }

    /// Moves the output panel to the other side (⇧⌘\).
    pub fn toggle_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dock = PaneLayout::global(cx).output_dock().toggled();
        self.dock_output(dock, window, cx);
    }

    pub fn output_kind(&self) -> OutputKind {
        self.output_kind
    }

    /// Why the rows the grid shows are not to be read as current (phase
    /// 23); `None` when they are. A rollback outranks a failed run: rows
    /// read inside a transaction the server undid never became true at all,
    /// while kept rows were true once, at the time the line gives.
    pub fn stale_rows(&self) -> Option<crate::table_query::StaleRows> {
        // An unknown COMMIT outranks a rollback, which outranks a failed
        // run: each is a stronger claim about the rows than the next, and
        // the line may only make the one that is certain. "Rolled back"
        // over an unknown COMMIT would be a guess presented as a fact.
        if self.rows_commit_unknown {
            return Some(crate::table_query::StaleRows::CommitUnknown);
        }
        if self.rows_rolled_back {
            return Some(crate::table_query::StaleRows::RolledBack);
        }
        let at = self.rows_at.clone().filter(|_| self.stale)?;
        Some(crate::table_query::StaleRows::LastRunFailed { at })
    }

    /// When the rows the grid shows landed, while they are an earlier run's
    /// kept after a failure (phase 23, q23-run-failed); `None` when the grid
    /// shows this run's own rows, or none.
    pub fn stale_rows_at(&self) -> Option<&SharedString> {
        if self.stale { self.rows_at.as_ref() } else { None }
    }

    /// Whether the grid area shows rows at all (this run's, or kept ones).
    pub fn shows_rows(&self) -> bool {
        self.selected_table().is_some()
    }

    /// The Messages entries, oldest first.
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// Shows one of the outputs, in front of Activity.
    pub fn set_output_kind(&mut self, kind: OutputKind, cx: &mut Context<Self>) {
        self.activity_front = false;
        self.opened.leave();
        self.output_kind = kind;
        // Asking for an output shows it.
        if self.panel == PanelSize::Collapsed {
            self.panel = PanelSize::Normal;
        }
        cx.notify();
    }

    /// An Explain is under way.
    pub fn is_explaining(&self) -> bool {
        self.explaining.is_some()
    }
}

/// The banner of a tab that a merge made read only (phase 15c), in the
/// terminal's words ("Now on {kept}: the two saved copies were merged.").
fn merge_read_only_text(kept: &str) -> String {
    format!("Now on {kept}, which is read only: the two saved copies were merged.")
}
