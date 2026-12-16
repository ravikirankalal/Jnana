//! A table tab is for viewing data (phase 22, board TT): its result section
//! is the whole tab. No editor, splitter, output tab bar or Messages; a load
//! that didn't work says so in place of the grid (TT12, TT13), with Retry
//! and Copy error; the run time and the result's commands sit in the path
//! row, which the shell draws with [`QueryTab::render_path_actions`].

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme as _, Icon, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Focusable as _, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_db::fmt;
use jnana_ui::AppIcon;
use jnana_ui::actions::{FindInResults, OpenStatements, RunScript, RunStatement, RunTableQuery, ToggleRawResults};

use super::{OutputBody, QueryTab, TABLE_TAB_CONTEXT, empty_state, selected_rows};
use crate::table_load::{LoadProblem, LoadProblemKind, load_problem};

impl QueryTab {
    /// What the table query's last run ran into, shown in place of the grid
    /// (`None` while it runs or waits, and once it loaded). Table tabs only.
    pub fn load_problem(&self) -> Option<LoadProblem> {
        let table = self.table.as_ref()?;
        if self.running.is_some() || self.waiting.is_some() || self.pending.is_some() || self.awaiting_reconnect.is_some() {
            return None;
        }
        load_problem(table.target.name(), &self.messages)
    }

    /// Whether what the bar says isn't what the grid shows (a failed or
    /// cancelled load): Run carries its "not yet run" dot (TT7).
    pub fn table_run_pending(&self) -> bool {
        self.load_problem().is_some()
    }

    /// Retry in place of the grid: reconnects first when the session is
    /// lost (then loads: a read, so it is safe), else runs the table query
    /// again as the bar says now.
    pub fn retry_table_load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.table.is_none() || self.running.is_some() || self.awaiting_reconnect.is_some() {
            return;
        }
        let lost = self.connection(cx).is_some_and(|id| ConnectionRegistry::global(cx).read(cx).is_lost(id));
        if lost {
            self.reconnect(true, window, cx);
        } else {
            self.run_table_query(window, cx);
        }
    }

    /// The path row's right end in a table tab (TT3): the run time, Edit,
    /// Raw, Copy ▾ and Export…. `None` in a query tab and while no rows are
    /// shown. The shell adds the divider and Open as query after it.
    pub fn render_path_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.table.as_ref()?;
        if self.load_problem().is_some() {
            return None;
        }
        let output = self.outputs.get(self.selected_output)?;
        let OutputBody::Rows(table) = &output.body else { return None };
        let table = table.clone();
        let theme = cx.theme().clone();
        let elapsed = output.elapsed;
        let n = table.read(cx).delegate().row_count();
        let selected = selected_rows(table.read(cx), false).len();
        let raw = self.raw;
        Some(
            h_flex()
                .id("table-path-actions")
                .test_support()
                .flex_none()
                .gap_1()
                .items_center()
                .when(self.running.is_none(), |row| {
                    row.child(
                        div()
                            .px_1()
                            .text_size(rems(0.8))
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(fmt::duration(elapsed))),
                    )
                })
                .children(self.results_ui.update(cx, |c, cx| c.render_edit_toggle(cx)))
                .child(
                    Button::new("raw-results")
                        .ghost()
                        .small()
                        .icon(AppIcon::RawText)
                        .label("Raw")
                        .selected(raw)
                        .toggled(raw)
                        .tooltip_with_action("Show raw results", &ToggleRawResults, Some(jnana_ui::actions::QUERY_CONTEXT))
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_raw(window, cx))),
                )
                .child(self.render_copy_button(n, selected, cx))
                .child(self.render_export_button(cx))
                .into_any_element(),
        )
    }

    /// A table tab: the strips that speak for agents and the session (above
    /// the query bar, full width), the edit strip and the bar, the grid (or
    /// what its load ran into), the paging line.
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
        let raw = if self.raw { self.render_raw(window, cx) } else { None };
        let body = match raw {
            Some(raw) => raw,
            None => {
                let grid = self.render_table_body(cx);
                let notices = self.render_notices(cx);
                let pending = self.table_run_pending();
                let (above, below) = self.results_ui.update(cx, |c, cx| {
                    c.set_run_pending(pending);
                    (c.render_above(cx), c.render_below(cx))
                });
                v_flex()
                    .size_full()
                    .child(above)
                    .child(div().flex_1().min_h_0().child(grid))
                    .children(notices)
                    .child(below)
                    .into_any_element()
            }
        };
        // A run waiting for a connection: its panel takes the grid's place.
        let body = match self.render_waiting(cx) {
            Some(panel) => v_flex().size_full().child(panel).into_any_element(),
            None => body,
        };
        let running = self.running.is_some();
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
                this.results_ui.update(cx, |c, cx| c.toggle_edit(window, cx));
            }))
            .on_action(cx.listener(Self::on_copy_results))
            .on_action(cx.listener(|this, _: &ToggleRawResults, window, cx| this.toggle_raw(window, cx)))
            .child(
                v_flex()
                    .key_context(TABLE_TAB_CONTEXT)
                    .track_focus(&self.focus_handle)
                    .size_full()
                    // ⌘F finds in results from anywhere in the tab (TT15).
                    .on_action(cx.listener(|this, _: &FindInResults, window, cx| {
                        this.results_ui.update(cx, |c, cx| c.open_find(window, cx));
                    }))
                    .children(self.render_merge_note(cx))
                    .children(self.render_session_notice(cx))
                    .children(self.render_not_restored(cx))
                    .children(self.render_agent_strip(cx))
                    .children(self.render_lost_strip(cx))
                    .children(self.render_commit_strip(cx))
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
                                        .child(Progress::new("run-progress").loading(true).xsmall().accessibility_label("Running")),
                                )
                            }),
                    ),
            )
            .children(self.context_menu.as_ref().map(|m| {
                deferred(anchored().position(m.position).child(m.menu.clone())).with_priority(1)
            }))
            .into_any_element()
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
                empty_state(SharedString::from(text), cx).into_any_element()
            }
        }
    }

    /// "2 notices from the server" under the grid, opening to them: what the
    /// server said while the table query ran (PostgreSQL notices, MySQL
    /// warnings, DBMS_OUTPUT) is never hidden while a table tab has no
    /// Messages. Goes once Activity shows notices under the run's row.
    fn render_notices(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.running.is_some() {
            return None;
        }
        let output = self.outputs.get(self.selected_output)?;
        if output.notices.is_empty() {
            return None;
        }
        let entries = crate::messages::for_notices(&output.notices);
        let theme = cx.theme().clone();
        let n = output.notices.len();
        let open = self.notices_open;
        let label = format!("{n} {} from the server", if n == 1 { "notice" } else { "notices" });
        Some(
            v_flex()
                .id("table-notices")
                .test_support()
                .flex_none()
                .w_full()
                .border_t_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .px_3()
                        .gap_1()
                        .items_center()
                        .child(
                            Button::new("table-notices-toggle")
                                .ghost()
                                .xsmall()
                                .icon(if open { gpui_kit::component::IconName::ChevronDown } else { gpui_kit::component::IconName::ChevronRight })
                                .label(SharedString::from(label))
                                .text_color(theme.muted_foreground)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.notices_open = !this.notices_open;
                                    cx.notify();
                                })),
                        ),
                )
                .when(open, |this| {
                    this.child(
                        v_flex()
                            .id("table-notices-list")
                            .max_h(rems(10.))
                            .overflow_y_scroll()
                            .px_4()
                            .pb_2()
                            .gap_1p5()
                            .text_xs()
                            .children(entries.into_iter().enumerate().map(|(i, m)| {
                                let color = match m.tone {
                                    crate::messages::Tone::Error => theme.danger,
                                    crate::messages::Tone::Warning => theme.warning,
                                    _ => theme.muted_foreground,
                                };
                                v_flex()
                                    .id(("table-notice", i))
                                    .child(div().text_color(color).child(gpui_kit::base::SelectableText::new(
                                        ("table-notice-title", i),
                                        SharedString::from(m.title.clone()),
                                    )))
                                    .children(m.body.clone().map(|body| {
                                        div()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_color(theme.foreground)
                                            .whitespace_normal()
                                            .child(gpui_kit::base::SelectableText::new(("table-notice-body", i), SharedString::from(body)))
                                    }))
                            })),
                    )
                })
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
                    .gap_2()
                    .items_center()
                    .child(Icon::new(icon).small().flex_none().text_color(color))
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme.foreground).child(SharedString::from(problem.title.clone()))),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(SharedString::from(problem.line.clone())))
            .children(problem.error.clone().map(|error| {
                div()
                    .id("table-load-error")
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
                            .small()
                            .primary()
                            .icon(AppIcon::Run)
                            .label("Retry")
                            .tooltip_with_action(retry_tip, &RunTableQuery, Some(jnana_ui::actions::QUERY_CONTEXT))
                            .on_click(cx.listener(|this, _, window, cx| this.retry_table_load(window, cx))),
                    )
                    .child(
                        Button::new("table-copy-error")
                            .small()
                            .ghost()
                            .icon(AppIcon::Copy)
                            .label("Copy error")
                            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
                    ),
            )
            .into_any_element()
    }
}
