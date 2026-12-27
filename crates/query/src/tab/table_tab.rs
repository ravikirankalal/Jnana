//! A table tab is for viewing data (phase 22, board TT): its result section
//! is the whole tab. No editor, splitter, output tab bar or Messages; a load
//! that didn't work says so in place of the grid (TT12, TT13), with Retry
//! and Copy error; the result's commands stand at the end of the result's
//! tabs, and the run time, find and what was copied on the line under the
//! rows (phase 36).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Focusable as _, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_db::fmt;
use jnana_ui::{AppIcon, IconButton, ProgressBar};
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
    /// again as the bar says now.
    pub fn retry_table_load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.table.is_none() || self.running_here() || self.awaiting_reconnect.is_some() {
            return;
        }
        let lost = self.connection(cx).is_some_and(|id| ConnectionRegistry::global(cx).read(cx).is_lost(id));
        if lost {
            self.reconnect(true, window, cx);
        } else {
            self.run_table_query(window, cx);
        }
    }

    /// The commands of the result in front, for the end of the result's tabs
    /// (phase 36): `None` with Activity in front or while no rows are shown.
    fn front_commands(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.activity_front {
            return None;
        }
        // Rows opened from Activity are their own, and read only, whatever
        // the latest load came to.
        let (grid, edit) = match self.opened_front() {
            Some(opened) => (opened.grid.clone(), false),
            None => {
                if self.load_problem().is_some() {
                    return None;
                }
                let OutputBody::Rows(grid) = &self.outputs.get(self.selected_output)?.body else { return None };
                (grid.clone(), true)
            }
        };
        Some(self.result_commands(&grid, edit, cx))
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
                let end = self.rows_took().is_some().then(|| {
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
        let load_failed = self.load_problem().is_some();
        let last_run = self.last_run_words();
        let query_block = self.results_ui.update(cx, |c, cx| c.render_query_block(load_failed, last_run, cx));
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
                    this.results_ui.update(cx, |c, cx| c.toggle_edit(window, cx));
                    // Turned on from the palette or the View menu, the
                    // keyboard is on the tab: the grid's keys need the grid.
                    if this.results_ui.read(cx).is_edit_mode()
                        && !this.activity_front
                        && !this.raw
                        && let Some(table) = this.selected_table()
                    {
                        table.focus_handle(cx).focus(window, cx);
                    }
                }
            }))
            // Heard here, not on the grid: the palette and the View menu
            // send these from the tab's focus. ⌥↵ and ⌥⇧↵ are bound in the
            // grid alone.
            .on_action(cx.listener(|this, _: &jnana_ui::actions::FollowForeignKey, window, cx| this.follow_from_selection(false, window, cx)))
            .on_action(cx.listener(|this, _: &jnana_ui::actions::FollowForeignKeyInNewTab, window, cx| this.follow_from_selection(true, window, cx)))
            .on_action(cx.listener(Self::on_copy_results))
            .on_action(cx.listener(|this, _: &ToggleRawResults, window, cx| this.toggle_raw(window, cx)))
            .child(
                v_flex()
                    .key_context(TABLE_TAB_CONTEXT)
                    .track_focus(&self.focus_handle)
                    .size_full()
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
                    .children(self.render_session_notice(cx))
                    .children(self.render_not_restored(cx))
                    .children(self.render_agent_strip(cx))
                    .children(self.render_lost_strip(cx))
                    .children(self.render_commit_strip(cx))
                    .children(trail)
                    .children(query_block)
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
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme.foreground).child(SharedString::from(problem.title.clone()))),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(SharedString::from(problem.line.clone())))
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
                        IconButton::in_bar_end("table-retry", AppIcon::Refresh, "Retry")
                            .primary()
                            .tooltip(retry_tip)
                            .shortcut(Box::new(RunTableQuery), Some(jnana_ui::actions::QUERY_CONTEXT))
                            .on_click(cx.listener(|this, _, window, cx| this.retry_table_load(window, cx))),
                    )
                    .child(
                        IconButton::in_bar_end("table-copy-error", AppIcon::Copy, "Copy error")
                            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
                    ),
            )
            .into_any_element()
    }
}
