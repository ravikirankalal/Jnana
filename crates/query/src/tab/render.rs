//! The query tab's own composition: the keyboard actions it answers (run,
//! cancel, and the focus rule for Esc) and `Render` / `Focusable`, which
//! lay the editor, its strips and the output panel out and wire the key
//! context.
//!
//! Not here: what each part draws (the `*_ui.rs` and `gutter` / `ghost`
//! siblings), a table tab's own layout ([`super::table_tab`]).

use super::*;
use gpui_kit::AnyElement;
use gpui_kit::base::ElementExt as _;
use jnana_ui::system::BottomLine;

impl QueryTab {
    fn on_run_statement(&mut self, _: &RunStatement, window: &mut Window, cx: &mut Context<Self>) {
        // A run closes the suggestions: the list must not sit over results.
        self.clear_suggestions(cx);
        self.run_statement(window, cx);
    }

    fn on_run_script(&mut self, _: &RunScript, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_suggestions(cx);
        self.run_script(window, cx);
    }

    pub(super) fn on_cancel(&mut self, _: &CancelRun, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_completions(cx);
        // Esc on an agent's delete card is Don't delete, but only with the
        // keyboard on the card: from anywhere else it does what it did
        // before the card came.
        if self.delete_esc_answers(window, cx) {
            self.answer_delete(false, cx);
        } else if self.waiting.is_some() {
            self.end_wait(cx);
        } else if self.cancel_own_reconnect(cx) {
        } else if self.running.is_some()
            || self.pending.is_some()
            || self.is_paging(cx)
            || self.is_ending(cx)
            || self.results_ui.read(cx).can_stop_slow()
        {
            self.cancel(cx);
        } else {
            cx.propagate();
        }
    }
}

impl Focusable for QueryTab {
    /// The editor, or the tab itself while the output hides the editor and
    /// in a table tab, which has none.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.panel == PanelSize::Maximized || self.is_table_tab() { self.focus_handle.clone() } else { self.editor.focus_handle(cx) }
    }
}

impl Render for QueryTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let began = std::time::Instant::now();
        // `JNANA_TIMING`: the whole frame too. Activity's own "built in"
        // leaves out layout, text, paint and the rest of the window.
        let timed = self.activity_front && super::log_ui::timing_on();
        if timed {
            window.defer(cx, move |_, _| ::log::warn!("activity frame: {:.0} ms from the tab's render to after its paint", began.elapsed().as_secs_f64() * 1000.));
        }
        let element = self.composed(window, cx);
        if timed {
            ::log::warn!("activity frame: the tab's own render took {:.1} ms", began.elapsed().as_secs_f64() * 1000.);
        }
        #[cfg(test)]
        {
            self.log.work.tabs += 1;
            self.log.work.tab_spent += began.elapsed();
        }
        element
    }
}

impl QueryTab {
    /// The tab laid out: what [`Render`] draws.
    fn composed(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // A table tab is its result section (phase 22): no editor at all.
        if self.is_table_tab() {
            return self.render_table_tab(window, cx).into_any_element();
        }
        // Maximizing the output removes the editor; focus must not go with it,
        // or every shortcut stops until the next click. And back again.
        let editor_focus = self.editor.focus_handle(cx);
        if self.panel == PanelSize::Maximized && editor_focus.is_focused(window) {
            let tab_focus = self.focus_handle.clone();
            cx.defer_in(window, move |_, window, cx| tab_focus.focus(window, cx));
        } else if self.panel != PanelSize::Maximized && self.focus_handle.is_focused(window) {
            cx.defer_in(window, move |_, window, cx| editor_focus.focus(window, cx));
        }
        // Safety net for the focus listener: a completion list never stays
        // open while focus is elsewhere (a dialog, the palette, a sheet).
        if self.editor.read(cx).completion_menu_state().open
            && !self.editor.focus_handle(cx).contains_focused(window, cx)
        {
            cx.defer_in(window, |this, _, cx| this.dismiss_completions(cx));
        }
        // Only the tab in front is drawn: a restored table tab runs its table
        // query now, the first time it is shown.
        if std::mem::take(&mut self.run_when_shown) {
            self.queue_table_run(window, cx);
        }
        let theme = cx.theme().clone();
        let rem = window.rem_size();
        let front = self.activity_front;
        // A tab opened from Activity draws itself, its own Raw included.
        let opened = self.render_opened(window, cx);
        let raw = if opened.is_none() && !front && self.output_kind == OutputKind::Results && self.raw { self.render_raw(window, cx) } else { None };
        let output = match self.output_kind {
            // What runs is said under Activity as it is under the results.
            _ if front => {
                let log = self.log_element(window);
                match self.render_status(window, cx) {
                    Some(status) => v_flex().size_full().child(div().flex_1().min_h_0().child(log)).child(BottomLine::new().end(Some(status))).into_any_element(),
                    None => log.into_any_element(),
                }
            }
            // Some only for Results, with Activity not in front.
            OutputKind::Results if opened.is_some() => opened.unwrap_or_else(|| div().into_any_element()),
            OutputKind::Results => {
                // The line under the result: the grid's count and paging,
                // then how long it took and the result's commands.
                let (took, end) = self.result_line(window, cx);
                match raw {
                    Some(raw) => {
                        let line = BottomLine::new().hint(took).end(end);
                        v_flex().size_full().child(div().flex_1().min_h_0().child(raw)).child(line).into_any_element()
                    }
                    None => {
                        let body = self.render_results(cx).into_any_element();
                        let stale = self.stale_rows();
                        let (above, below) = self.results_ui.update(cx, |c, cx| {
                            c.set_stale(stale);
                            (c.render_above(cx), c.render_below(took, end, cx))
                        });
                        v_flex().size_full().child(above).child(div().flex_1().min_h_0().child(body)).child(below).into_any_element()
                    }
                }
            }
            OutputKind::Plan => match &self.plan {
                Some(plan) => {
                    let view = if plan.show_raw {
                        div()
                            .id("plan-raw")
                            .size_full()
                            .overflow_scroll()
                            .px_4()
                            .py_3()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .child(SelectableText::new("plan-raw-text", plan.raw.clone()))
                            .into_any_element()
                    } else {
                        DataTable::new(&plan.table)
                            .small()
                            .stripe(true)
                            .bordered(false)
                            .accessibility_label("Execution plan")
                            .into_any_element()
                    };
                    let end = h_flex()
                        .min_w_0()
                        .justify_end()
                        .gap_2()
                        .items_center()
                        .children(self.render_status(window, cx))
                        .children(self.render_plan_receipt(cx))
                        .into_any_element();
                    v_flex().size_full().child(div().flex_1().min_h_0().child(view)).child(BottomLine::new().end(Some(end))).into_any_element()
                }
                None => empty_state("plan-empty", AppIcon::Explain, jnana_ui::system::Tone::Muted, "Explain a statement to see its plan here.").into_any_element(),
            },
        };
        // A run waiting for a connection: the panel takes the output area.
        let output = match self.render_waiting(cx) {
            Some(panel) => v_flex().size_full().child(panel).into_any_element(),
            None => output,
        };
        let running = self.running.is_some();
        let panel = self.panel;
        let commit_strip = self.render_commit_strip(cx);
        // Commit and Roll back stay reachable with the output collapsed:
        // the strip then sits right under the output bar.
        let (commit_strip, commit_strip_collapsed) = if panel == PanelSize::Collapsed { (None, commit_strip) } else { (commit_strip, None) };
        let lost_strip = self.render_lost_strip(cx);
        let lower = v_flex()
            .size_full()
            .bg(theme.background)
            .child(self.render_output_bar(window, cx))
            .children(commit_strip_collapsed)
            .when(panel != PanelSize::Collapsed, |this| {
                this.child(
                    v_flex()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .children(lost_strip)
                        .children(commit_strip)
                        .child(div().flex_1().min_h_0().child(output))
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
                )
            });
        // SQL's size and line, the user's preference (12.5 px on 22 by default).
        let (font_size, line) = jnana_ui::system::sql_type(cx);
        let gutter = self.render_gutter(window, cx);
        let ghost = self.render_ghost(window, cx);
        let suggestion_list = self.render_suggestion_list(window, cx);
        // Narrow, or with Find in the corner, the note after a run takes a row
        // under the code instead of floating over it.
        let finding = self.is_find_open(cx);
        let narrow = self.editor_narrow;
        let under_code = narrow || finding;
        let note = self.render_name_note(under_code, cx);
        let (over, under) = if under_code { (None, note) } else { (note, None) };
        // Gone while Find stands in their corner.
        let corner = if finding { Vec::new() } else { self.render_editor_tools(over, ghost.is_some(), window, cx) };
        let measured = cx.entity().downgrade();
        let editor = v_flex()
            .size_full()
            .children(self.render_merge_note(cx))
            .children(self.render_ssh_strip(cx))
            .children(self.render_session_notice(cx))
            .children(self.render_not_restored(cx))
            .children(self.render_agent_strip(cx))
            .children(self.render_delete_card(cx))
            .children(self.render_file_bars(cx))
            .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    Editor::new(&self.editor)
                        .bordered(false)
                        .h(relative(1.))
                        .text_size(font_size)
                        .line_height(line)
                        .context_menu(editor_context_menu(cx.entity().downgrade())),
                )
                // After the editor: its layout of this frame is known when
                // the badges are placed.
                .children(gutter)
                // The agent's 2 px bar beside the lines it changed (17l).
                .children(self.render_agent_bars(cx))
                // Grey text at the caret (phase 13).
                .children(ghost)
                // Format, Wrap and Find in the corner, the note after a run
                // left of them.
                .children(corner)
                .children(suggestion_list)
                .on_prepaint(move |bounds, window, cx| {
                    let now = bounds.size.width < rems(names_ui::FLOATS_FROM).to_pixels(window.rem_size());
                    if now != narrow {
                        let measured = measured.clone();
                        window.defer(cx, move |_, cx| {
                            _ = measured.update(cx, |tab, cx| {
                                tab.editor_narrow = now;
                                cx.notify();
                            });
                        });
                    }
                }),
            )
            .children(under);
        let layout = PaneLayout::global(cx);
        let dock = layout.output_dock();
        let editor_height = layout.editor_height().unwrap_or(rems(15.5).to_pixels(rem));
        let output_width = layout.output_width().unwrap_or(rems(32.5).to_pixels(rem));

        v_flex()
            .key_context(QUERY_CONTEXT)
            .track_focus(&self.focus_handle)
            // Suggestions (13b) see the editor's keys first; a key they do
            // not take goes on to the editor.
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| this.suggest_capture(Key::Tab, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveRight, window, cx| this.suggest_capture(Key::RightAtEnd, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveEnd, window, cx| this.suggest_capture(Key::TakeAll, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveToNextWord, window, cx| {
                // ⌥→ on macOS moves a word; Ctrl+→ elsewhere takes all.
                if !cfg!(target_os = "macos") {
                    this.suggest_capture(Key::TakeAll, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, action: &InputEnter, window, cx| {
                if !action.secondary && !action.shift {
                    this.suggest_capture(Key::Enter, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &InputEscape, window, cx| this.suggest_capture(Key::Escape, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| this.suggest_capture(Key::Up, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| this.suggest_capture(Key::Down, window, cx)))
            .on_action(cx.listener(|this, _: &ShowSuggestions, window, cx| {
                this.editor.focus_handle(cx).focus(window, cx);
                this.suggest_key(Key::Open, window, cx);
            }))
            .on_action(cx.listener(Self::on_run_statement))
            .on_action(cx.listener(Self::on_run_script))
            .on_action(cx.listener(|this, _: &RunTableQuery, window, cx| {
                if this.is_table_tab() {
                    this.run_table_query(window, cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, action: &RunStatementN, window, cx| this.run_statement_number(action.0, window, cx)))
            .on_action(cx.listener(|this, _: &OpenStatements, window, cx| this.open_statements(window, cx)))
            // Query names (phase 12): the palette and menus dispatch these.
            .on_action(cx.listener(|this, _: &jnana_ui::actions::NameQueriesInFile, window, cx| this.name_queries_in_file(window, cx)))
            .on_action(cx.listener(|this, _: &jnana_ui::actions::RenameQuery, window, cx| {
                let start = this.cursor_statement.and_then(|ix| this.statements.get(ix)).map(|s| s.range().start);
                if let Some(start) = start {
                    this.rename_query_at(start, window, cx);
                }
            }))
            .on_action(cx.listener(Self::on_cancel))
            .on_action(cx.listener(|this, _: &jnana_ui::actions::ToggleEditMode, window, cx| {
                // An opened tab is read only; the run's rows behind it
                // don't change mode unseen.
                if this.opened_front().is_none() {
                    this.results_ui.update(cx, |c, cx| c.user_toggle_edit(window, cx));
                }
            }))
            .on_action(cx.listener(Self::on_explain))
            .on_action(cx.listener(Self::on_explain_analyze))
            .on_action(cx.listener(|this, _: &FormatSql, window, cx| this.format_sql(window, cx)))
            .on_action(cx.listener(|this, _: &jnana_ui::actions::FindInSql, window, cx| this.open_find(window, cx)))
            .on_action(cx.listener(Self::on_copy_results))
            .on_action(cx.listener(|this, _: &ToggleRawResults, window, cx| this.toggle_raw(window, cx)))
            // ⇧↵ in a grid, the palette and the View menu.
            .on_action(cx.listener(|this, _: &ShowWholeValue, window, cx| {
                if let Some(table) = this.front_table() {
                    table.update(cx, |t, cx| ResultsGrid::toggle_whole(t, window, cx));
                }
                cx.notify();
            }))
            .size_full()
            .bg(theme.background)
            .map(|this| match (panel, dock) {
                (PanelSize::Normal, OutputDock::Bottom) => this.child(
                    v_resizable("query-split")
                        .on_resize(|state, _, cx| {
                            if let Some(height) = state.read(cx).sizes().first().copied() {
                                PaneLayout::update(cx, |layout| layout.set_editor_height(height));
                            }
                        })
                        .child(
                            resizable_panel()
                                .size(editor_height)
                                .size_range(rems(4.).to_pixels(rem)..Pixels::MAX)
                                .child(editor),
                        )
                        .child(resizable_panel().size_range(rems(6.).to_pixels(rem)..Pixels::MAX).child(lower)),
                ),
                // Beside the editor: the output keeps its width as the window resizes.
                (PanelSize::Normal, OutputDock::Right) => this.child(
                    h_resizable("query-split-right")
                        .on_resize(|state, _, cx| {
                            if let Some(width) = state.read(cx).sizes().get(1).copied() {
                                PaneLayout::update(cx, |layout| layout.set_output_width(width));
                            }
                        })
                        .child(resizable_panel().size_range(rems(12.).to_pixels(rem)..Pixels::MAX).child(editor))
                        .child(
                            resizable_panel()
                                .size(output_width)
                                .size_range(rems(16.).to_pixels(rem)..Pixels::MAX)
                                .fixed()
                                .child(lower),
                        ),
                ),
                // The output takes the whole tab; the editor waits behind it.
                (PanelSize::Maximized, _) => this.child(div().flex_1().min_h_0().child(lower)),
                // Only the panel's tab row stays, docked at the bottom.
                (PanelSize::Collapsed, _) => this
                    .child(div().flex_1().min_h_0().child(editor))
                    .child(div().flex_none().child(lower)),
            })
            .children(self.context_menu.as_ref().map(|m| {
                deferred(anchored().position(m.position).child(m.menu.clone())).with_priority(1)
            }))
            .into_any_element()
    }
}
