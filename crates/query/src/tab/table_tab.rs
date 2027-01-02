//! A table tab is for viewing data (phase 22, board TT): its result section
//! is the whole tab. No editor, splitter, output tab bar or Messages; a load
//! that didn't work says so in place of the grid (TT12, TT13), with Try again
//! and Copy error; the result's commands stand at the end of the result's
//! tabs, and the run time, find and what was copied on the line under the
//! rows (phase 36).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Entity, Focusable as _, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_db::fmt;
use jnana_ui::{AppIcon, ProgressBar};
use jnana_ui::system::BottomLine;
use jnana_ui::actions::{FindInResults, OpenStatements, RunScript, RunStatement, RunTableQuery, ToggleRawResults};

use super::{OutputBody, QueryTab, TABLE_TAB_CONTEXT, loading_state};
use crate::table_load::{LoadProblem, LoadProblemKind, load_problem};

impl QueryTab {
    /// What the table query's last run ran into, shown in place of the grid
    /// (`None` while it runs or waits, and once it loaded). Table tabs only.
    pub fn load_problem(&self) -> Option<LoadProblem> {
        let table = self.table.as_ref()?;
        if self.running_here() || self.waiting.is_some() || self.pending.is_some() || self.awaiting_reconnect.is_some() {
            return None;
        }
        // A stop that kept rows leaves the grid up: they are not the problem.
        if self.outputs.iter().any(|o| o.error.is_some() && matches!(o.body, OutputBody::Rows(_))) {
            return None;
        }
        load_problem(table.target.name(), &self.messages)
    }

    /// Whether the query shown has not been run: never sent, changed since it
    /// was, or its load failed, was refused or was cancelled. Run carries its
    /// "not yet run" dot (TT7).
    pub fn table_run_pending(&self, cx: &App) -> bool {
        self.table.is_some() && (self.load_problem().is_some() || self.results_ui.read(cx).is_query_pending())
    }

    /// Retry in place of the grid: reconnects first when the session is
    /// lost (then loads: a read, so it is safe), else runs the table query
    /// again as the bar says now. Where Reconnect is the user's to choose
    /// (a Manual profile), it sends nothing and says so: Retry isn't it.
    pub fn retry_table_load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.table.is_none() || self.running_here() || self.hold_send(cx).is_some() {
            return;
        }
        // This tab's own session, or the whole connection: a lost session of
        // another tab's is not this Retry's to reconnect.
        let registry = ConnectionRegistry::global(cx).read(cx);
        let lost = self.session_is_lost()
            || self.own_session_key(cx).is_some_and(|key| registry.session_lost(key))
            || self.connection(cx).is_some_and(|id| registry.connection_lost(id));
        if lost {
            self.reconnect(true, window, cx);
        } else {
            self.run_table_query(window, cx);
        }
    }

    /// How the last run ended when it did not come back whole, in the words
    /// Run's dot says; `None` also where nothing was ever sent.
    fn last_run_words(&self) -> Option<&'static str> {
        if let Some(problem) = self.load_problem() {
            return match problem.kind {
                LoadProblemKind::CouldntConnect => None,
                LoadProblemKind::Refused => Some("the last run was refused"),
                LoadProblemKind::Cancelled => Some("the last run was cancelled"),
                LoadProblemKind::Failed | LoadProblemKind::Lost | LoadProblemKind::CouldntCancel => Some("the last run failed"),
            };
        }
        // Stopped part way: the rows that came stay.
        (!self.running_here() && self.outputs.iter().any(|o| o.error.is_some())).then_some("the last run stopped before the end")
    }

    /// How long the rows shown took; `None` while a run goes.
    fn rows_took(&self) -> Option<SharedString> {
        if self.running.is_some() || self.load_problem().is_some() {
            return None;
        }
        let output = self.outputs.get(self.selected_output)?;
        matches!(output.body, OutputBody::Rows(_)).then(|| fmt::duration(output.elapsed).into())
    }

    /// A table tab: the strips that speak for agents and the session (full
    /// width), the query block, the output tabs, then what is in front:
    /// Activity, or the edit strip, the grid (or what its load ran into) and
    /// the paging line.
    pub(super) fn render_table_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Only the tab in front is drawn: a restored table tab runs its table
        // query now, the first time it is shown.
        if std::mem::take(&mut self.run_when_shown) {
            self.queue_table_run(window, cx);
        }
        // The editor is never drawn here: the keyboard stays in the tab.
        if self.editor.focus_handle(cx).is_focused(window) {
            let tab_focus = self.focus_handle.clone();
            cx.defer_in(window, move |_, window, cx| tab_focus.focus(window, cx));
        }
        let theme = cx.theme().clone();
        let front = self.activity_front;
        // A tab opened from Activity draws itself, its own Raw included.
        let opened = self.render_opened(window, cx);
        let raw = if opened.is_none() && !front && self.raw { self.render_raw(window, cx) } else { None };
        // The line under the raw text says what the line under the rows does.
        let raw = raw.map(|raw| {
            let line = BottomLine::new().hint(self.rows_took()).end(self.copied_words(cx));
            v_flex().size_full().child(div().flex_1().min_h_0().child(raw)).child(line).into_any_element()
        });
        let body = match opened.or(raw) {
            Some(shown) => shown,
            // Activity takes the whole area: no edit strip, no paging line.
            None if front => self.log_element(window),
            None => {
                let grid = self.render_table_body(cx);
                // An agent waiting on this tab's transaction is said on the strip.
                let waiter = self.commit_waiter.as_ref().map(|(agent, _)| agent.clone());
                // Rows gone back to say when they were read.
                let from = self
                    .results_ui
                    .read(cx)
                    .loaded_at(cx)
                    .filter(|_| self.came_back)
                    .map(|at| SharedString::from(format!("from {}", at.format("%H:%M"))));
                let took = match (from, self.rows_took()) {
                    (Some(from), Some(took)) => Some(SharedString::from(format!("{from} · {took}"))),
                    (from, took) => from.or(took),
                };
                // Find in results (⌘F from anywhere in the tab, TT15) opens at
                // the line's end; closed it draws nothing.
                // While the rows load too, once asked for: it has the keyboard.
                let end = (self.rows_took().is_some() || self.results_ui.read(cx).find_bar().read(cx).is_open()).then(|| {
                    let find = self.results_ui.read(cx).find_bar().clone();
                    h_flex().gap_1().items_center().child(find).children(self.copied_words(cx)).into_any_element()
                });
                let (above, below) = self.results_ui.update(cx, |c, cx| {
                    c.set_commit_waiter(waiter);
                    (c.render_above(cx), c.render_below(took, end, cx))
                });
                v_flex().size_full().child(above).child(div().flex_1().min_h_0().child(grid)).child(below).into_any_element()
            }
        };
        // A run waiting for a connection: its panel takes the grid's place.
        let body = match self.render_waiting(cx) {
            Some(panel) => v_flex().size_full().child(panel).into_any_element(),
            None => body,
        };
        let running = self.running.is_some();
        let failed = self.load_problem().map(|problem| {
            let why = problem.error.as_deref().and_then(|error| error.lines().next());
            gpui_kit::SharedString::from(why.map_or_else(|| problem.title.clone(), |why| format!("{}: {why}", problem.title)))
        });
        let last_run = self.last_run_words();
        let older_rows = failed.is_none().then(|| self.render_older_rows(cx)).flatten();
        let query_block = self.results_ui.update(cx, |c, cx| c.render_query_block(failed, last_run, cx));
        let commands = self.front_commands(cx);
        let tabs = self.result_tabs(commands, cx);
        let trail = self.render_trail(cx);
        v_flex()
            .key_context(jnana_ui::actions::QUERY_CONTEXT)
            .size_full()
            .bg(theme.background)
            .on_action(cx.listener(|this, _: &RunTableQuery, window, cx| this.run_table_query(window, cx)))
            // ⌘↵ re-runs the table query, like ⌘0 (TT15).
            .on_action(cx.listener(|this, _: &RunStatement, window, cx| this.run_table_query(window, cx)))
            // Query tabs only: nothing here.
            .on_action(cx.listener(|_, _: &RunScript, _, _| {}))
            .on_action(cx.listener(|_, _: &OpenStatements, _, _| {}))
            .on_action(cx.listener(Self::on_cancel))
            .on_action(cx.listener(|this, _: &jnana_ui::actions::ToggleEditMode, window, cx| {
                // An opened tab is read only.
                if this.opened_front().is_none() {
                    this.results_ui.update(cx, |c, cx| c.user_toggle_edit(window, cx));
                }
            }))
            // Heard here, not on the grid: the palette and the View menu
            // send these from the tab's focus. ⌥↵ and ⌥⇧↵ are bound in the
            // grid alone.
            .on_action(cx.listener(|this, _: &jnana_ui::actions::FollowForeignKey, window, cx| this.follow_from_selection(false, window, cx)))
            .on_action(cx.listener(|this, _: &jnana_ui::actions::FollowForeignKeyInNewTab, window, cx| this.follow_from_selection(true, window, cx)))
            .on_action(cx.listener(Self::on_copy_results))
            .on_action(cx.listener(|this, _: &ToggleRawResults, window, cx| this.toggle_raw(window, cx)))
            // As in a query tab (`render`).
            .on_action(cx.listener(|this, _: &jnana_ui::actions::ShowWholeValue, window, cx| {
                if let Some(table) = this.front_table() {
                    table.update(cx, |t, cx| crate::grid::ResultsGrid::toggle_whole(t, window, cx));
                }
                cx.notify();
            }))
            .child(
                v_flex()
                    .key_context(TABLE_TAB_CONTEXT)
                    .track_focus(&self.focus_handle)
                    .size_full()
                    .capture_any_mouse_down(cx.listener(|this, _, _, _| this.end_blind_typing()))
                    .capture_key_up(cx.listener(|this, e: &gpui_kit::KeyUpEvent, _, _| this.key_released(&e.keystroke.key)))
                    .on_modifiers_changed(cx.listener(|this, e: &gpui_kit::ModifiersChangedEvent, _, cx| this.modifiers_released(e.modifiers, cx)))
                    // Arrows pressed while the rows load move the chosen cell
                    // once they are here; with nothing under way the keyboard
                    // goes back to the rows instead.
                    .capture_key_down(cx.listener(|this, e: &gpui_kit::KeyDownEvent, window, cx| {
                        if !this.focus_handle.is_focused(window) || e.keystroke.modifiers.modified() {
                            return;
                        }
                        if !this.rows_under_way() {
                            this.give_rows_keyboard_back(cx);
                        } else if this.results_ui.update(cx, |c, _| c.move_held_rows(&e.keystroke.key)) {
                            cx.stop_propagation();
                        }
                    }))
                    // ⌘F finds in results from anywhere in the tab (TT15).
                    .on_action(cx.listener(|this, _: &FindInResults, window, cx| {
                        if this.activity_front {
                            this.open_log_find(window, cx);
                        } else if !this.open_opened_find(window, cx) {
                            this.results_ui.update(cx, |c, cx| c.open_find(window, cx));
                        }
                    }))
                    // ⌥⌘[ ⌥⌘]: the table's recent views (Q22-5).
                    .on_action(cx.listener(|this, _: &jnana_ui::actions::PreviousView, window, cx| {
                        this.results_ui.update(cx, |c, cx| c.step_view(true, window, cx));
                    }))
                    .on_action(cx.listener(|this, _: &jnana_ui::actions::NextView, window, cx| {
                        this.results_ui.update(cx, |c, cx| c.step_view(false, window, cx));
                    }))
                    .children(self.render_merge_note(cx))
                    .children(self.render_ssh_strip(cx))
                    .children(self.render_session_notice(cx))
                    .children(self.render_not_restored(cx))
                    .children(self.render_agent_strip(cx))
                    .children(self.render_lost_strip(cx))
                    .children(self.render_commit_strip(cx))
                    .children(trail)
                    .children(query_block)
                    .children(older_rows)
                    .child(tabs)
                    .child(
                        v_flex()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(div().flex_1().min_h_0().child(body))
                            .when(running, |this| {
                                this.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .left_0()
                                        .right_0()
                                        .child(ProgressBar::new("run-progress", "Running")),
                                )
                            }),
                    ),
            )
            .children(self.context_menu.as_ref().map(|m| {
                deferred(anchored().position(m.position).child(m.menu.clone())).with_priority(1)
            }))
            .into_any_element()
    }

    /// A table query is about to replace the rows: where the keyboard is in
    /// them, the tab holds it until the new ones are drawn, with which cell
    /// it was on (`crate::table_query`'s `held_rows`).
    pub(super) fn hold_rows_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.focus_handle.clone();
        let table = self.selected_table();
        let in_rows = table.as_ref().filter(|t| {
            t.read(cx).focus_handle(cx).is_focused(window) || (tab.is_focused(window) && t.read(cx).delegate().awaits_keys())
        });
        match in_rows {
            Some(table) => {
                self.results_ui.update(cx, |c, cx| c.hold_rows(table, tab.clone(), cx));
                tab.focus(window, cx);
            }
            // Held for a run still loading, and the keyboard still there.
            None if tab.is_focused(window) => {}
            // Held, and the keyboard outside the tab (another tab, the
            // palette): a run that waited for its connection comes through
            // here again, and the rows still take it when it is back.
            None if self.results_ui.read(cx).holds_rows() && window.focused(cx).is_some() && !tab.contains_focused(window, cx) => {}
            // Held since a run that brought no rows, and run again by a
            // button of the tab's (or from nowhere): held on, unless the
            // person is in a field, or in Activity or rows kept from it.
            None if self.results_ui.read(cx).holds_rows()
                && (window.focused(cx).is_none() || tab.contains_focused(window, cx))
                && window.focused_input(cx).is_none()
                && !self.activity_front
                && self.opened_front().is_none() =>
            {
                tab.focus(window, cx);
            }
            None => self.results_ui.update(cx, |c, _| c.drop_held_rows()),
        }
    }

    /// A table query failed or was cancelled with its new `table` already
    /// drawn and about to go: what came to it from the rows before (the
    /// keyboard, the chosen cell by its key) is held again for the next ones.
    /// The arrows pressed for this run die with it.
    pub(super) fn hold_rows_again(
        &mut self,
        table: &Entity<gpui_kit::component::table::TableState<crate::grid::ResultsGrid>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.focus_handle.clone();
        let in_grid = table.read(cx).focus_handle(cx).is_focused(window);
        if self.table.is_none() || !(in_grid || table.read(cx).delegate().awaits_keys()) {
            return;
        }
        self.results_ui.update(cx, |c, cx| {
            c.hold_rows(table, tab.clone(), cx);
            c.forget_arrows();
        });
        if in_grid {
            tab.focus(window, cx);
        }
    }

    /// What the held rows wait for: a run of the table on show, or its wait
    /// for a connection.
    pub(super) fn rows_under_way(&self) -> bool {
        // A simulated run answering late is on no server, but under way.
        #[cfg(any(test, feature = "test-support"))]
        if self.simulated_due {
            return true;
        }
        self.running_here() || self.pending.is_some() || self.waiting.is_some()
    }

    /// Nothing more is to come for the held rows (the run or its wait is
    /// over, and no new grid took the keyboard): it goes back into the rows
    /// there are once they are drawn, unless the person has put it elsewhere,
    /// and the arrows kept go with the run.
    pub(super) fn give_rows_keyboard_back(&mut self, cx: &mut Context<Self>) {
        let Some(table) = self.selected_table() else {
            // No rows at all (a Stop, a load that failed): the next ones
            // take the keyboard.
            self.results_ui.update(cx, |c, _| c.forget_arrows());
            return;
        };
        let Some(from) = self.results_ui.update(cx, |c, _| c.take_held_rows()) else { return };
        // The grid looks whether `from` still has the keyboard.
        table.update(cx, |t, cx| {
            t.delegate_mut().take_keys_when_drawn(from);
            cx.notify();
        });
    }

    /// A click on Stop leaves the keyboard on a button that goes: it is the
    /// tab's again, for the next rows.
    pub(super) fn keyboard_from_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.table.is_some() && self.results_ui.read(cx).holds_rows() {
            self.focus_handle.focus(window, cx);
        }
    }

    /// A run that ends before it began (no connection chosen, a connect or an
    /// open that failed): [`Self::give_rows_keyboard_back`], unless another
    /// is under way.
    pub(super) fn give_rows_keyboard_back_if_idle(&mut self, cx: &mut Context<Self>) {
        if !self.rows_under_way() {
            self.give_rows_keyboard_back(cx);
        }
    }

    /// Follows the key of the selected cell of the table's own rows.
    fn follow_from_selection(&mut self, new_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Activity and the rows kept from it have nothing to follow.
        if self.activity_front || self.opened_front().is_some() {
            window.push_notification(Notification::info("Nothing to follow here."), cx);
            return;
        }
        if !self.results_ui.update(cx, |c, cx| c.follow_selected(new_tab, window, cx)) {
            cx.propagate();
        }
    }

    /// The grid, or what the load ran into (TT12, TT13), or that it is
    /// loading: never an empty grid for a load that didn't happen.
    fn render_table_body(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(problem) = self.load_problem() {
            return self.render_load_problem(problem, cx);
        }
        match self.outputs.get(self.selected_output).map(|o| &o.body) {
            Some(OutputBody::Rows(_)) => self.render_results(cx).into_any_element(),
            // The session says what it is doing ("Reconnecting…"), else it loads.
            _ => {
                let name = self.table.as_ref().map(|t| t.target.name().to_string()).unwrap_or_default();
                let text = match self.messages.iter().rev().find(|m| m.tone == crate::messages::Tone::Info && m.problem.is_none()) {
                    Some(m) if self.running.is_none() => m.title.clone(),
                    _ => format!("Loading {name}…"),
                };
                loading_state("table-loading", text).into_any_element()
            }
        }
    }

    /// Under the query line when it shows a query the rows aren't of, and
    /// none is on its way to replace them.
    fn render_older_rows(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let controls = self.results_ui.read(cx);
        // Only over rows that are on show: an earlier grid is still held
        // after its rows have left the tab.
        if self.selected_table().is_none() || self.rows_under_way() || controls.is_read_waiting() || controls.older_rows_query(cx).is_none() {
            return None;
        }
        let words = "These rows are from before this query, which has not run.";
        Some(
            div()
                .id("table-older-rows")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(words)
                .flex_none()
                .w_full()
                .child(jnana_ui::system::Band::sub_header("table-older-rows-band").tone(jnana_ui::Tone::Warning).as_bar().words(words, None))
                .into_any_element(),
        )
    }

    /// What failed and when, the server's words verbatim, Retry and Copy
    /// error, where the grid was (TT7).
    fn render_load_problem(&self, problem: LoadProblem, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (icon, color) = match problem.kind {
            LoadProblemKind::Cancelled => (AppIcon::Info, theme.muted_foreground),
            LoadProblemKind::Refused | LoadProblemKind::CouldntCancel => (AppIcon::Warning, theme.warning),
            _ => (AppIcon::Error, theme.danger),
        };
        let retry_tip = match problem.kind {
            _ if self.waits_for_users_reconnect(cx) => "Choose Reconnect first, then try again",
            LoadProblemKind::Lost => "Reconnect and load the table again",
            LoadProblemKind::CouldntConnect => "Connect and load the table",
            _ => "Run the table query again",
        };
        let copy = problem.copy_text();
        v_flex()
            .id("table-load-problem")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .px_4()
            .py_3()
            .gap_2()
            .text_sm()
            .child(
                h_flex()
                    .id("table-load-title")
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    // A screen reader takes a label's words from its value.
                    .aria_value(format!("{}. {}", problem.title, problem.line))
                    .gap_2()
                    .items_center()
                    .child(Icon::new(icon).small().flex_none().text_color(color))
                    // As an ErrorNote reads: what, why, then the buttons.
                    .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(color).child(SharedString::from(problem.title.clone()))),
            )
            .child(div().text_xs().text_color(theme.foreground).child(SharedString::from(problem.line.clone())))
            .children(problem.error.clone().map(|error| {
                div()
                    .id("table-load-error")
                    .test_support()
                    .role(gpui_kit::Role::Label)
                    // The server's words, read out as they are drawn.
                    .aria_value(error.clone())
                    .max_w(rems(48.))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(theme.title_bar)
                    .border_1()
                    .border_color(theme.border)
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .text_color(theme.foreground)
                    .whitespace_normal()
                    .child(gpui_kit::base::SelectableText::new("table-load-error-text", SharedString::from(error)))
            }))
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Button::new("table-retry")
                            .outline()
                            .xsmall()
                            .label("Try again")
                            .tooltip_with_action(retry_tip, &RunTableQuery, Some(jnana_ui::actions::QUERY_CONTEXT))
                            .on_click(cx.listener(|this, _, window, cx| this.retry_table_load(window, cx))),
                    )
                    .child(
                        Button::new("table-copy-error")
                            .ghost()
                            .xsmall()
                            .text_color(theme.link)
                            .label("Copy error")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.drop_large_copy(cx);
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            })),
                    ),
            )
            .into_any_element()
    }
}
