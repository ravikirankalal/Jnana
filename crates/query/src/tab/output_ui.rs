//! The output area's own drawing: the output bar (the row of tabs of
//! [`super::output_tabs`] and the panel controls), what the line under a
//! result says and offers (the run's status, Raw / Copy / Export), the Raw
//! view, the results body and the start commands of a fresh tab.
//!
//! Not here: the tab's `Render` composition (tab.rs), copying and exporting
//! themselves ([`super::results_ui`]), the run itself ([`super::run`]).

use super::*;

impl QueryTab {
    pub(super) fn render_output_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The status is said under the results. With no line to say it on
        // (Activity in front, the panel hidden) it stays on the row.
        let status = if self.activity_front || self.panel == PanelSize::Collapsed { self.render_status(window, cx) } else { None };
        let trailing = h_flex().gap_1().items_center().children(status).child(self.render_panel_controls(cx)).into_any_element();
        self.result_tabs(Some(trailing), cx)
    }

    /// What the run is waiting for or doing, while it is.
    pub(super) fn render_status(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let waiting = self.render_waiting_status(cx);
        match &self.running {
            _ if waiting.is_some() => waiting,
            Some(running) => Some(self.render_running(running, window, cx).into_any_element()),
            None if self.explaining.is_some() => Some(
                div().text_xs().text_color(cx.theme().muted_foreground).child("Explaining…").into_any_element(),
            ),
            None => None,
        }
    }

    /// What the line under a result says and offers besides the grid's row
    /// count: how long it took, and at its end find, the status or the
    /// outcome, and for rows the Edit toggle, Raw, Copy and Export.
    pub(super) fn result_line(&mut self, window: &mut Window, cx: &mut Context<Self>) -> (Option<SharedString>, Option<gpui_kit::AnyElement>) {
        let status = self.render_status(window, cx);
        let theme = cx.theme().clone();
        let find = self.results_ui.read(cx).find_bar().clone();
        let mut end = h_flex().gap_1().items_center().child(find);
        if let Some(status) = status {
            return (None, Some(end.child(status).into_any_element()));
        }
        let Some(output) = self.outputs.get(self.selected_output) else { return (None, Some(end.into_any_element())) };
        let mut took = Some(SharedString::from(fmt::duration(output.elapsed)));
        match &output.body {
            OutputBody::Rows(first) => {
                let table = output.table(self.selected_set).unwrap_or(first).clone();
                let grid = table.read(cx).delegate();
                let n = grid.row_count();
                // The fetch stopped at the row limit: the fetched rows, not the
                // ones a local filter shows. The paging links say it instead
                // when they offer more.
                if let Some(note) = crate::table_query::limit_note(grid, self.results_ui.read(cx).shows_paging()) {
                    end = end.child(
                        h_flex()
                            .px_1()
                            .gap_1()
                            .text_color(theme.warning)
                            .child(Icon::new(AppIcon::Stop).xsmall())
                            .child(SharedString::from(note)),
                    );
                }
                let selected = selected_rows(table.read(cx), false).len();
                end = end
                    .children(self.results_ui.update(cx, |c, cx| c.render_edit_toggle(true, cx)))
                    .child(
                        jnana_ui::IconButton::labelled("raw-results", AppIcon::RawText, "Raw")
                            .pressed(self.raw)
                            .tooltip("Show raw results")
                            .shortcut(Box::new(ToggleRawResults), Some(QUERY_CONTEXT))
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_raw(window, cx))),
                    )
                    .child(self.render_copy_button(n, selected, cx));
                end = end.when(!self.is_narrow(cx), |row| row.child(self.render_export_button(cx)));
            }
            OutputBody::Affected(n) => {
                let what = if *n == 1 { "row affected" } else { "rows affected" };
                took = Some(SharedString::from(format!("{} {what} · {}", fmt::count(*n), fmt::duration(output.elapsed))));
            }
            OutputBody::Error => {
                end = end.child(h_flex().px_1().gap_1().text_color(theme.danger).child(Icon::new(AppIcon::Error).xsmall()).child("Failed"));
            }
            OutputBody::Pending => took = None,
        }
        (took, Some(end.into_any_element()))
    }

    /// The panel's options ("⋯": where it docks), then maximize (or restore)
    /// and hide (or show), at the end of its tab row as on the Claude desktop
    /// app's panes.
    fn render_panel_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = self.panel;
        let (size_icon, size_label) = match panel {
            PanelSize::Maximized => (AppIcon::Restore, "Restore panel"),
            _ => (AppIcon::Maximize, "Maximize panel"),
        };
        let (fold_icon, fold_label) = match panel {
            PanelSize::Collapsed => (AppIcon::Up, "Show panel"),
            _ => (AppIcon::Expanded, "Hide panel"),
        };
        let dock = PaneLayout::global(cx).output_dock();
        let entity = cx.entity().downgrade();
        h_flex()
            .gap_0p5()
            .child(
                jnana_ui::IconButton::new("panel-options", AppIcon::More, "Panel options")
                    .dropdown_menu(move |menu, _, _| {
                        let maximized = panel == PanelSize::Maximized;
                        let (bottom, right, fill) = (entity.clone(), entity.clone(), entity.clone());
                        menu.label("Dock panel")
                            .item(PopupMenuItem::new("Bottom").checked(!maximized && dock == OutputDock::Bottom).on_click(
                                move |_, window, cx| {
                                    _ = bottom.update(cx, |this, cx| this.dock_output(OutputDock::Bottom, window, cx));
                                },
                            ))
                            .item(
                                PopupMenuItem::new("Right")
                                    .checked(!maximized && dock == OutputDock::Right)
                                    .action(Box::new(DockOutput))
                                    .on_click(move |_, window, cx| {
                                        _ = right.update(cx, |this, cx| this.dock_output(OutputDock::Right, window, cx));
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("Fill (maximize)")
                                    .checked(maximized)
                                    .action(Box::new(MaximizeOutput))
                                    .on_click(move |_, _, cx| {
                                        _ = fill.update(cx, |this, cx| this.toggle_maximize_output(cx));
                                    }),
                            )
                    }),
            )
            .child(
                jnana_ui::IconButton::new("panel-size", size_icon, size_label)
                    .shortcut(Box::new(MaximizeOutput), None)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_maximize_output(cx))),
            )
            .child(
                jnana_ui::IconButton::new("panel-fold", fold_icon, fold_label)
                    .shortcut(Box::new(ToggleOutput), None)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_output(cx))),
            )
    }

    /// The output panel sits beside the editor, at its normal width.
    pub(super) fn is_narrow(&self, cx: &App) -> bool {
        self.panel == PanelSize::Normal && PaneLayout::global(cx).output_dock() == OutputDock::Right
    }

    pub(super) fn set_panel(&mut self, panel: PanelSize, cx: &mut Context<Self>) {
        self.panel = panel;
        cx.notify();
    }

    /// "Running statement 3…" while a statement of the file runs (else
    /// "Running…"), "Cancelling…" once cancel was asked. No row count or
    /// clock: the rows shown may be an earlier statement's, and the gutter's
    /// ring already says it is alive.
    fn render_running(&self, running: &Running, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let waits = self.lock_wait && !running.cancelling;
        let mut label = if waits {
            "Waiting for a lock held by another session.".to_string()
        } else {
            running_label(running.cancelling, self.running_statement().map(|ix| ix + 1))
        };
        // Run was pressed meanwhile: why nothing started, and whose run is
        // in the way when it is an agent's.
        if self.run_ignored && !running.cancelling {
            if let Some(agent) = &self.run_by {
                label.push_str(&format!(" This is {agent}’s run."));
            }
            label.push_str(if running.cancel_off {
                " Nothing else runs until it ends."
            } else {
                " Nothing else runs until it ends (Esc stops it)."
            });
        }
        let cancel = (waits && !running.cancel_off).then(|| {
            jnana_ui::IconButton::labelled("lock-wait-cancel", AppIcon::Stop, "Cancel")
                .shortcut(Box::new(CancelRun), Some(QUERY_CONTEXT))
                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
        });
        let line = div()
            .id("running-line")
            .test_support()
            .role(gpui_kit::Role::Status)
            .aria_label(SharedString::from(label.clone()))
            .px_1()
            .text_size(rems(0.8))
            .text_color(cx.theme().muted_foreground)
            .child(label);
        h_flex().gap_1().items_center().child(line).children(cancel)
    }

    /// "Export…" and its formats.
    pub(super) fn render_export_button(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let entity = cx.entity().downgrade();
        jnana_ui::IconButton::labelled("export", AppIcon::Export, "Export…")
            .when(self.exporting, |b| b.disabled_because("exporting"))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                for format in ExportFormat::ALL {
                    let entity = entity.clone();
                    menu = menu.item(PopupMenuItem::new(format.menu_label()).on_click(move |_, window, cx| {
                        _ = entity.update(cx, |this, cx| this.export(format, window, cx));
                    }));
                }
                menu
            })
            .into_any_element()
    }

    /// "Copy ⌄" and its menu: which rows, the format (choosing one copies),
    /// column names and NULLs. After a copy it says what it copied.
    pub(super) fn render_copy_button(&self, total: usize, selected: usize, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        if let Some((label, _)) = &self.copied {
            return jnana_ui::IconButton::labelled("copy-results", AppIcon::Copied, label.clone())
                .tone(jnana_ui::Tone::Success)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.copied = None;
                    cx.notify();
                }))
                .into_any_element();
        }
        jnana_ui::IconButton::labelled("copy-results", AppIcon::Copy, "Copy")
            .shortcut(Box::new(CopyResults), Some(QUERY_CONTEXT))
            .dropdown_menu_with_anchor(Anchor::TopRight, self.copy_menu(total, selected, cx))
            .into_any_element()
    }

    /// What acts on a result, as icons that never grow (phase 36): Edit when
    /// `edit` (the table's own rows can be, or it says why not), Raw, Copy
    /// with its ▾, Export…. A table tab's stand at the end of its result's
    /// tabs.
    pub(super) fn result_commands(&mut self, grid: &Entity<TableState<ResultsGrid>>, edit: bool, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let rows = grid.read(cx).delegate().row_count();
        let selected = selected_rows(grid.read(cx), false).len();
        let edit = edit.then(|| self.results_ui.update(cx, |c, cx| c.render_edit_toggle(false, cx))).flatten();
        let raw = self.raw;
        // Copies as last chosen; just after, a tick (the words stand under
        // the rows).
        let copy = match &self.copied {
            Some((said, _)) => jnana_ui::system::IconButton::in_bar_end("copy-results", AppIcon::Copied, said.clone())
                .tone(jnana_ui::Tone::Success)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.copied = None;
                    cx.notify();
                })),
            None => jnana_ui::system::IconButton::in_bar_end("copy-results", AppIcon::Copy, "Copy")
                .shortcut(Box::new(CopyResults), Some(QUERY_CONTEXT))
                .on_click(cx.listener(|this, _, window, cx| this.copy_results(None, CopyScope::Remembered, window, cx))),
        };
        let export = jnana_ui::system::IconButton::in_bar_end("export", AppIcon::Export, "Export…");
        let export = if self.exporting { export.disabled_because("exporting") } else { export };
        let entity = cx.entity().downgrade();
        let export = export.dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
            for format in ExportFormat::ALL {
                let entity = entity.clone();
                menu = menu.item(PopupMenuItem::new(format.menu_label()).on_click(move |_, window, cx| {
                    _ = entity.update(cx, |this, cx| this.export(format, window, cx));
                }));
            }
            menu
        });
        h_flex()
            .id("table-result-commands")
            .test_support()
            .flex_none()
            .gap_1()
            .items_center()
            .children(edit)
            .child(
                jnana_ui::system::IconButton::in_bar_end("raw-results", AppIcon::RawText, "Raw")
                    .pressed(raw)
                    .tooltip(if raw { "Show the grid" } else { "Show raw results" })
                    .shortcut(Box::new(ToggleRawResults), Some(QUERY_CONTEXT))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_raw(window, cx))),
            )
            .child(copy)
            .child(jnana_ui::system::IconButton::menu_part("copy-as", "Copy as…", self.copy_menu(rows, selected, cx)))
            .child(export)
            .into_any_element()
    }

    /// What was just copied, in words, for the line under the rows.
    pub(super) fn copied_words(&self, cx: &App) -> Option<gpui_kit::AnyElement> {
        let (said, _) = self.copied.as_ref()?;
        Some(
            div()
                .id("copy-said")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(said.clone())
                .px_1()
                .text_xs()
                .text_color(jnana_ui::Tone::Success.fg(cx))
                .child(said.clone())
                .into_any_element(),
        )
    }

    /// The Copy menu: which rows, the format (choosing one copies), column
    /// names and NULLs.
    fn copy_menu(
        &self,
        total: usize,
        selected: usize,
        cx: &mut Context<Self>,
    ) -> impl Fn(gpui_kit::component::menu::PopupMenu, &mut Window, &mut Context<gpui_kit::component::menu::PopupMenu>) -> gpui_kit::component::menu::PopupMenu
    + 'static {
        let entity = cx.entity().downgrade();
        let current = self.copy_format;
        let use_selected = self.copy_selected && selected > 0;
        let (header, null_empty) = (self.copy_header, self.copy_null_as_empty);
        let hinted = |id: String, label: SharedString, hint: Option<SharedString>| {
            let row = jnana_ui::system::MenuRow::new(id, label);
            match hint {
                Some(hint) => row.hint(hint),
                None => row,
            }
        };
        move |menu, window, cx| {
                let on = |f: fn(&mut QueryTab, &mut Window, &mut Context<QueryTab>)| {
                    let entity = entity.clone();
                    move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                        _ = entity.update(cx, |this, cx| f(this, window, cx));
                    }
                };
                let rows_hint = (selected > 0).then(|| {
                    SharedString::from(if selected == 1 { "1 row".to_string() } else { format!("{} rows", fmt::count(selected as u64)) })
                });
                let all_label =
                    SharedString::from(format!("All {} fetched row{}", fmt::count(total as u64), if total == 1 { "" } else { "s" }));
                let mut menu = menu
                    .min_w(rems(18.75).to_pixels(window.rem_size()))
                    .label("Rows")
                    .item(
                        hinted("copy-menu-all".into(), all_label, None)
                            .checked(!use_selected)
                            .on_click(on(|this, _, cx| {
                                this.copy_selected = false;
                                cx.notify();
                            }))
                            .into_item(cx),
                    )
                    .item(
                        hinted("copy-menu-selected".into(), "Selected rows".into(), Some(rows_hint.unwrap_or_else(|| "select rows first".into())))
                            .checked(use_selected)
                            .disabled(selected == 0)
                            .on_click(on(|this, _, cx| {
                                this.copy_selected = true;
                                cx.notify();
                            }))
                            .into_item(cx),
                    )
                    .separator()
                    .label("Copy as");
                for format in TextFormat::COPY_ORDER {
                    let entity = entity.clone();
                    menu = menu.item(
                        hinted(format!("copy-menu-{}", format.label()), format.label().into(), format.copy_hint().map(SharedString::from))
                            .checked(format == current)
                            .on_click(move |_, window, cx| {
                                _ = entity.update(cx, |this, cx| this.copy_results(Some(format), CopyScope::Remembered, window, cx));
                            })
                            .into_item(cx),
                    );
                }
                menu.separator()
                    .item(PopupMenuItem::new("Include column names").checked(header).on_click(on(|this, _, cx| {
                        this.copy_header = !this.copy_header;
                        cx.notify();
                    })))
                    .item(PopupMenuItem::new("Write NULL as empty").checked(null_empty).on_click(on(|this, _, cx| {
                        this.copy_null_as_empty = !this.copy_null_as_empty;
                        cx.notify();
                    })))
        }
    }

    /// The Raw view: the Format menu, the size, Wrap lines and Copy all over
    /// the text in a read-only editor (selectable, ⌘A/⌘C, find).
    pub(super) fn render_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        self.sync_raw(window, cx);
        let editor = self.raw_editor.clone()?;
        let rows = self.front_table()?.read(cx).delegate().row_count();
        let theme = cx.theme().clone();
        let format = self.raw_format;
        let entity = cx.entity().downgrade();
        let format_button = Button::new("raw-format")
            .ghost()
            .small()
            .child(div().text_color(theme.muted_foreground).child("Format"))
            .child(format.label())
            .dropdown_caret(true)
            .dropdown_menu(move |mut menu, window, _| {
                menu = menu.min_w(rems(17.25).to_pixels(window.rem_size()));
                let note = PopupMenuItem::element(move |_, cx| {
                    div().text_xs().text_color(cx.theme().muted_foreground).child("The same text Copy puts on the clipboard.")
                })
                .disabled(true);
                for f in TextFormat::RAW_ORDER {
                    let entity = entity.clone();
                    menu = menu.item(PopupMenuItem::new(f.label()).checked(f == format).on_click(move |_, _, cx| {
                        _ = entity.update(cx, |this, cx| this.set_raw_format(f, cx));
                    }));
                }
                menu.separator().item(note)
            });
        let bar = h_flex()
            .flex_none()
            .h(rems(2.25))
            .pl_2p5()
            .pr_2()
            .justify_between()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(format_button)
            .child(
                h_flex()
                    .gap_2p5()
                    .items_center()
                    .child(
                        div()
                            .px_1()
                            .text_size(rems(0.8))
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(format!(
                                "{} {} · {}",
                                fmt::count(rows as u64),
                                if rows == 1 { "row" } else { "rows" },
                                text_size(self.raw_bytes)
                            ))),
                    )
                    .child(
                        jnana_ui::IconButton::labelled("raw-wrap", AppIcon::WordWrap, "Wrap lines")
                            .pressed(self.raw_wrap)
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_raw_wrap(window, cx))),
                    )
                    .child(
                        jnana_ui::IconButton::labelled("raw-copy-all", AppIcon::Copy, "Copy all")
                            .on_click(cx.listener(|this, _, _, cx| this.copy_raw(cx))),
                    ),
            );
        Some(
            v_flex()
                .size_full()
                .child(bar)
                .child(
                    div().flex_1().min_h_0().child(
                        Editor::new(&editor)
                            .bordered(false)
                            .readonly(true)
                            .h(relative(1.))
                            .text_size(rems(0.8))
                            .aria_label("Raw results"),
                    ),
                )
                .into_any_element(),
        )
    }

    /// What a running statement with nothing to show yet waits for.
    fn waiting_words(&self) -> &'static str {
        if self.lock_wait { "Waiting for a lock held by another session." } else { "Waiting for the server…" }
    }

    pub(super) fn render_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(output) = self.shown_output() else {
            if self.running.is_some() {
                return loading_state("output-waiting", self.waiting_words()).into_any_element();
            }
            return self.render_start_commands(cx).into_any_element();
        };
        match &output.body {
            OutputBody::Rows(first) => {
                let table = output.table(self.selected_set).unwrap_or(first);
                // Edit mode's diff table takes the grid's place.
                if let Some(diff) = self.results_ui.update(cx, |c, cx| c.render_diff(cx)) {
                    return div().id("results-diff").test_support().size_full().child(diff).into_any_element();
                }
                let at = self.right_click_at.clone();
                div()
                    .id("results-grid")
                    .test_support()
                    // A table tab's grid says it is one: its foreign keys'
                    // keys are bound there alone.
                    .key_context(if self.is_table_tab() {
                        format!("{RESULTS_CONTEXT} {}", jnana_ui::actions::TABLE_GRID_CONTEXT)
                    } else {
                        RESULTS_CONTEXT.to_string()
                    }
                    .as_str())
                    .on_action(cx.listener(Self::copy_cell))
                    // The menu bar's Edit › Copy (phase 30).
                    .on_action(cx.listener(|this, _: &gpui_kit::component::input::Copy, window, cx| this.copy_cell(&CopyCell, window, cx)))
                    .on_action(cx.listener(Self::copy_row))
                    .on_action(cx.listener(Self::toggle_pin_column))
                    // ⌘⌫ and ⌘Delete in edit mode (nothing while a cell is
                    // typed into, and plain Delete does nothing).
                    .on_action(cx.listener(|this, _: &jnana_ui::actions::DeleteRows, _, cx| {
                        this.results_ui.update(cx, |c, cx| c.delete_selected(cx));
                    }))
                    // ↵ and F2 open the selected cell in edit mode; else they
                    // go on (F2 renames a query tab).
                    .on_action(cx.listener(|this, _: &jnana_ui::actions::EditCell, window, cx| {
                        if !this.results_ui.update(cx, |c, cx| c.edit_selected_cell(window, cx)) {
                            cx.propagate();
                        }
                    }))
                    .on_action(cx.listener(|this, _: &jnana_ui::actions::SetCellNull, window, cx| {
                        this.results_ui.update(cx, |c, cx| c.set_null_here(window, cx));
                    }))
                    // ⌘Z, and the menu bar's Edit › Undo: the selected cell's
                    // change.
                    .on_action(cx.listener(|this, _: &jnana_ui::actions::UndoChange, _, cx| {
                        if !this.results_ui.update(cx, |c, cx| c.undo_selected(cx)) {
                            cx.propagate();
                        }
                    }))
                    .on_action(cx.listener(|this, _: &gpui_kit::component::input::Undo, _, cx| {
                        if !this.results_ui.update(cx, |c, cx| c.undo_selected(cx)) {
                            cx.propagate();
                        }
                    }))
                    // ⌥↓ and ⌥↑: the next and previous change; while a cell is
                    // typed into they go on.
                    .on_action(cx.listener(|this, _: &jnana_ui::actions::NextChange, window, cx| {
                        if !this.results_ui.update(cx, |c, cx| c.step_change(true, window, cx)) {
                            cx.propagate();
                        }
                    }))
                    .on_action(cx.listener(|this, _: &jnana_ui::actions::PreviousChange, window, cx| {
                        if !this.results_ui.update(cx, |c, cx| c.step_change(false, window, cx)) {
                            cx.propagate();
                        }
                    }))
                    // A character typed on a selected cell replaces its value.
                    .capture_key_down(cx.listener(|this, e: &gpui_kit::KeyDownEvent, window, cx| {
                        if this.results_ui.update(cx, |c, cx| c.type_over_cell(&e.keystroke, window, cx)) {
                            cx.stop_propagation();
                        }
                    }))
                    .on_action(cx.listener(|this, _: &jnana_ui::actions::FindInResults, window, cx| {
                        this.results_ui.update(cx, |c, cx| c.open_find(window, cx));
                    }))
                    .size_full()
                    .capture_any_mouse_down(move |e, _, _| at.set(e.position))
                    .child(crate::grid_view::CachedGrid::tab(table))
                    .into_any_element()
            }
            OutputBody::Affected(n) => empty_state(
                "output-outcome",
                AppIcon::Success,
                jnana_ui::system::Tone::Success,
                format!(
                    "{} {}. It returned no rows.",
                    messages::verb(&output.sql),
                    if *n == 0 { "completed".to_string() } else { format!("affected {} row{}", fmt::count(*n), if *n == 1 { "" } else { "s" }) },
                ),
            )
            .into_any_element(),
            OutputBody::Error => empty_state(
                "output-outcome",
                AppIcon::Error,
                jnana_ui::system::Tone::Danger,
                "The statement failed. The server’s words are on its row in Activity.",
            )
            .into_any_element(),
            OutputBody::Pending => loading_state("output-waiting", self.waiting_words()).into_any_element(),
        }
    }

    /// A fresh tab's output: what to do next, each with its shortcut, as the
    /// Claude desktop app lists its panes.
    fn render_start_commands(&self, cx: &mut Context<Self>) -> impl IntoElement {
        struct Entry {
            id: &'static str,
            icon: AppIcon,
            label: &'static str,
            action: Box<dyn gpui_kit::Action>,
            context: Option<&'static str>,
        }
        let entries = [
            Entry { id: "start-run", icon: AppIcon::Run, label: "Run a statement", action: Box::new(RunStatement), context: Some(QUERY_CONTEXT) },
            Entry { id: "start-palette", icon: AppIcon::Search, label: "Open a table or command", action: Box::new(OpenPalette), context: None },
            Entry { id: "start-history", icon: AppIcon::History, label: "Queries", action: Box::new(ShowHistory), context: None },
            Entry { id: "start-explain", icon: AppIcon::Explain, label: "Explain a statement", action: Box::new(ExplainStatement), context: Some(QUERY_CONTEXT) },
            Entry { id: "start-connection", icon: AppIcon::Add, label: "New connection", action: Box::new(NewConnection), context: None },
        ];
        let focus = self.editor.focus_handle(cx);
        let muted = cx.theme().muted_foreground;
        div().id("start-commands").test_support().size_full().overflow_y_scroll().child(
            v_flex().min_h_full().items_center().justify_center().py_4().child(
                v_flex().w(rems(25.)).gap_0p5().children(entries.into_iter().map(|entry| {
                    let action = entry.action.boxed_clone();
                    let focus = focus.clone();
                    Button::new(entry.id)
                        .ghost()
                        .w_full()
                        .h(rems(2.125))
                        .justify_start()
                        .icon(Icon::new(entry.icon).text_color(muted))
                        .label(entry.label)
                        .child(div().flex_1())
                        .child(div().text_xs().text_color(muted).child(Shortcut::new(entry.action, entry.context).plain()))
                        // From the editor, so query commands reach this tab and
                        // the rest bubble up to the window.
                        .on_click(move |_, window, cx| {
                            focus.focus(window, cx);
                            focus.dispatch_action(action.as_ref(), window, cx);
                        })
                })),
            ),
        )
    }
}

/// The output row's words while a run is on.
pub(super) fn running_label(cancelling: bool, statement: Option<usize>) -> String {
    match (cancelling, statement) {
        (true, _) => "Cancelling…".into(),
        (false, Some(n)) => format!("Running statement {n}…"),
        (false, None) => "Running…".into(),
    }
}

/// "12.3 KB", "1.2 MB": the size of the Raw view's text.
fn text_size(bytes: usize) -> String {
    let kb = bytes as f64 / 1024.0;
    if kb >= 1024.0 { format!("{:.1} MB", kb / 1024.0) } else { format!("{kb:.1} KB") }
}

/// "12.4 ms" → ("12.4", "ms").
pub(super) fn split_duration(s: &str) -> (String, &'static str) {
    for unit in ["ms", "min", "s", "h"] {
        if let Some(v) = s.strip_suffix(unit).map(str::trim_end)
            && !v.contains(' ')
        {
            let unit = match unit {
                "ms" => "ms",
                "min" => "min",
                "s" => "s",
                _ => "h",
            };
            return (v.to_string(), unit);
        }
    }
    (s.to_string(), "")
}

/// The output area while it waits for something ("Waiting for the server…",
/// "Loading orders…"): a loading row at the top of the pane. `id` tells it
/// from the other loading rows on screen.
pub(super) fn loading_state(id: &'static str, words: impl Into<SharedString>) -> impl IntoElement {
    div().size_full().child(LoadingRow::new(words).id(id))
}

/// What the output area shows when there is nothing to show, and why: the
/// state's icon says what the emptiness means (`tone`), its title says what
/// happened.
pub(super) fn empty_state(id: &'static str, icon: AppIcon, tone: jnana_ui::system::Tone, title: impl Into<SharedString>) -> impl IntoElement {
    v_flex().size_full().items_center().justify_center().child(EmptyState::new(id, icon, title).tone(tone))
}
