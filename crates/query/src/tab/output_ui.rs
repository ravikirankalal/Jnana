//! The output area's own drawing: the output bar (Results / Plan tabs, the
//! run's status, the panel controls), the receipt with its Raw / Copy /
//! Export commands, the Raw view, the results body and the start commands of
//! a fresh tab.
//!
//! Not here: the tab's `Render` composition (tab.rs), copying and exporting
//! themselves ([`super::results_ui`]), the run itself ([`super::run`]).

use super::*;

impl QueryTab {
    pub(super) fn render_output_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        // The Messages and Activity badge counts are gone with their tabs
        // (phase 23); the Activity count now rides on the bottom line's
        // toggle, where the panel it counts actually is.
        let selected = match self.output_kind {
            OutputKind::Results => 0,
            OutputKind::Plan => 1,
        };
        let entity = cx.entity().downgrade();
        let waiting = self.render_waiting_status(cx);
        let status = match &self.running {
            _ if waiting.is_some() => waiting,
            Some(running) => Some(self.render_running(running, window, cx).into_any_element()),
            None if self.explaining.is_some() => Some(
                div().text_xs().text_color(theme.muted_foreground).child("Explaining…").into_any_element(),
            ),
            None if self.output_kind == OutputKind::Results => self.render_receipt(cx).map(|r| r.into_any_element()),
            None if self.output_kind == OutputKind::Plan => self.render_plan_receipt(cx).map(|r| r.into_any_element()),
            None => None,
        };
        // The same tab bar as the query tabs above: full width, one hairline.
        TabBar::new("output-kind")
            .w_full()
            .selected_index(selected)
            .child(Tab::new().label("Results"))
            // Messages and Activity are gone (phase 23): what the server
            // said sits under its own run in the docked panel, and that
            // panel is this tab's Activity. Plan still needs a tab of its
            // own, so Results keeps one as the way back to it.
            .when(self.plan.is_some(), |bar| bar.child(Tab::new().label("Plan")))
            .on_click(move |ix, _, cx| {
                let kind = match ix {
                    0 => OutputKind::Results,
                    _ => OutputKind::Plan,
                };
                _ = entity.update(cx, |this, cx| this.set_output_kind(kind, cx));
            })
            .suffix(
                h_flex()
                    .gap_1()
                    .px_1p5()
                    .items_center()
                    .when(self.output_kind == OutputKind::Results, |this| this.child(self.results_ui.read(cx).find_bar().clone()))
                    .children(status)
                    .child(self.render_panel_controls(cx)),
            )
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
            PanelSize::Collapsed => (IconName::ChevronUp, "Show panel"),
            _ => (IconName::ChevronDown, "Hide panel"),
        };
        let dock = PaneLayout::global(cx).output_dock();
        let entity = cx.entity().downgrade();
        h_flex()
            .gap_0p5()
            .child(
                Button::new("panel-options")
                    .ghost()
                    .xsmall()
                    .icon(AppIcon::More)
                    .accessibility_label("Panel options")
                    .tooltip("Panel options")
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
                Button::new("panel-size")
                    .ghost()
                    .xsmall()
                    .icon(size_icon)
                    .accessibility_label(size_label)
                    .tooltip_with_action(size_label, &MaximizeOutput, None)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_maximize_output(cx))),
            )
            .child(
                Button::new("panel-fold")
                    .ghost()
                    .xsmall()
                    .icon(fold_icon)
                    .accessibility_label(fold_label)
                    .tooltip_with_action(fold_label, &ToggleOutput, None)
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
        let label = running_label(running.cancelling, self.running_statement().map(|ix| ix + 1));
        div().px_1().text_size(rems(0.8)).text_color(cx.theme().muted_foreground).child(label)
    }

    /// "12 rows  1.90 ms", then for rows the Raw toggle, Copy and Export.
    fn render_receipt(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let theme = cx.theme().clone();
        let output = self.outputs.get(self.selected_output)?;
        // 12 px on the 15 px base, as the mockup's receipt.
        let small = rems(0.8);
        let text = |value: String| div().px_1().child(value);
        let duration = div().px_1().font_family(theme.mono_font_family.clone()).child(SharedString::from(fmt::duration(output.elapsed)));
        let mut row = h_flex().gap_1().items_center().text_size(small).text_color(theme.muted_foreground);
        match &output.body {
            OutputBody::Rows(table) => {
                let grid = table.read(cx).delegate();
                let n = grid.row_count();
                // The paging line under the grid counts the rows when it shows.
                if !self.results_ui.read(cx).shows_paging() {
                    row = row.child(text(format!("{} {}", fmt::count(n as u64), if n == 1 { "row" } else { "rows" })));
                }
                row = row.child(duration);
                // The fetch stopped at the row limit: the fetched rows, not the
                // ones a local filter shows. The paging line says it instead
                // when it offers more.
                if let Some(note) = crate::table_query::limit_note(grid, self.results_ui.read(cx).shows_paging()) {
                    row = row.child(
                        h_flex()
                            .px_1()
                            .gap_1()
                            .text_color(theme.warning)
                            .child(Icon::new(AppIcon::Stop).xsmall())
                            .child(SharedString::from(note)),
                    );
                }
                let selected = selected_rows(table.read(cx), false).len();
                row = row
                    // A hairline between the receipt and the commands (1 px by design).
                    .child(div().mx_1().w(px(1.)).h(rems(1.0667)).bg(theme.border))
                    .children(self.results_ui.update(cx, |c, cx| c.render_edit_toggle(true, cx)))
                    .child(
                        Button::new("raw-results")
                            .ghost()
                            .small()
                            .icon(AppIcon::RawText)
                            .label("Raw")
                            .selected(self.raw)
                            .toggled(self.raw)
                            .tooltip_with_action("Show raw results", &ToggleRawResults, Some(QUERY_CONTEXT))
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_raw(window, cx))),
                    )
                    .child(self.render_copy_button(n, selected, cx));
                row = row.when(!self.is_narrow(cx), |row| row.child(self.render_export_button(cx)));
            }
            OutputBody::Affected(n) => {
                row = row.child(text(format!("{} {}", fmt::count(*n), if *n == 1 { "row affected" } else { "rows affected" }))).child(duration);
            }
            OutputBody::Error => {
                row = row
                    .child(h_flex().px_1().gap_1().text_color(theme.danger).child(Icon::new(AppIcon::Error).xsmall()).child("Failed"))
                    .child(duration);
            }
            OutputBody::Pending => return None,
        }
        Some(row)
    }

    /// "Export…" and its formats.
    fn render_export_button(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let entity = cx.entity().downgrade();
        Button::new("export")
            .small()
            .ghost()
            .icon(AppIcon::Export)
            .label("Export…")
            .disabled(self.exporting)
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
    fn render_copy_button(&self, total: usize, selected: usize, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        if let Some((label, _)) = &self.copied {
            return Button::new("copy-results")
                .ghost()
                .small()
                .icon(IconName::Check)
                .label(label.clone())
                .text_color(theme.success)
                .font_weight(FontWeight::MEDIUM)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.copied = None;
                    cx.notify();
                }))
                .into_any_element();
        }
        Button::new("copy-results")
            .ghost()
            .small()
            .icon(AppIcon::Copy)
            .label("Copy")
            .dropdown_caret(true)
            .tooltip_with_action("Copy results", &CopyResults, Some(QUERY_CONTEXT))
            .dropdown_menu_with_anchor(Anchor::TopRight, self.copy_menu(total, selected, cx))
            .into_any_element()
    }

    /// Copy in a table tab's path row (DS22 part 1): the bar button copies
    /// as last chosen; its ▾ ("Copy as…") holds the menu. After a copy it
    /// says what it copied, as in a query tab.
    pub(crate) fn render_bar_copy(&self, total: usize, selected: usize, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        if self.copied.is_some() {
            return vec![self.render_copy_button(total, selected, cx)];
        }
        vec![
            jnana_ui::system::IconButton::in_bar("copy-results", AppIcon::Copy, "Copy")
                .shortcut(Box::new(CopyResults), Some(QUERY_CONTEXT))
                .on_click(cx.listener(|this, _, window, cx| this.copy_results(None, CopyScope::Remembered, window, cx)))
                .into_any_element(),
            jnana_ui::system::IconButton::menu_part("copy-as", "Copy as…", self.copy_menu(total, selected, cx)).into_any_element(),
        ]
    }

    /// Export… in a table tab's path row: a bar button opening the formats.
    pub(crate) fn render_bar_export(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let entity = cx.entity().downgrade();
        let button = jnana_ui::system::IconButton::in_bar("export", AppIcon::Export, "Export…");
        let button = if self.exporting { button.disabled_because("exporting") } else { button };
        button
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
        let rows = self.selected_table()?.read(cx).delegate().row_count();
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
                        Button::new("raw-wrap")
                            .ghost()
                            .xsmall()
                            .label("Wrap lines")
                            .selected(self.raw_wrap)
                            .toggled(self.raw_wrap)
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_raw_wrap(window, cx))),
                    )
                    .child(
                        Button::new("raw-copy-all")
                            .ghost()
                            .xsmall()
                            .icon(AppIcon::Copy)
                            .label("Copy all")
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

    pub(super) fn render_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(output) = self.shown_output() else {
            if self.running.is_some() {
                return loading_state("output-waiting", "Waiting for the server…").into_any_element();
            }
            return self.render_start_commands(cx).into_any_element();
        };
        match &output.body {
            OutputBody::Rows(table) => {
                let at = self.right_click_at.clone();
                let has_pins = table.read(cx).delegate().has_pins();
                // 30 px, one line of names; two lines when types show under them.
                // A table tab's headers: the marks' two lines, types always (DS22).
                let header = if table.read(cx).delegate().header_marks().is_some() {
                    rems(3.25)
                } else if AppPrefs::global(cx).is_show_column_types() {
                    rems(2.5)
                } else {
                    rems(2.)
                };
                div()
                    .id("results-grid")
                    .test_support()
                    .key_context(RESULTS_CONTEXT)
                    .on_action(cx.listener(Self::copy_cell))
                    .on_action(cx.listener(Self::copy_row))
                    .on_action(cx.listener(Self::toggle_pin_column))
                    .on_action(cx.listener(|this, _: &jnana_ui::actions::FindInResults, window, cx| {
                        this.results_ui.update(cx, |c, cx| c.open_find(window, cx));
                    }))
                    .size_full()
                    .capture_any_mouse_down(move |e, _, _| at.set(e.position))
                    .child(
                        DataTable::new(table)
                            .small()
                            // The grid stripes its own rows (`render_tr`), so the
                            // space under the last row stays plain.
                            .stripe(false)
                            .bordered(false)
                            .header_row_height(header.to_pixels(theme.font_size))
                            // The row numbers need no edge; pinned columns do.
                            .fixed_cols_border(has_pins)
                            .accessibility_label("Query results"),
                    )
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
                "The statement failed. The server’s words are on its row in Activity, below.",
            )
            .into_any_element(),
            OutputBody::Pending => loading_state("output-waiting", "Waiting for the server…").into_any_element(),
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
