//! The title bar and the query tab row: the sidebar toggle, Back and
//! Forward, the front connection's tabs (marks, labels, menus), the "+" and
//! its menu, and the run commands.
//!
//! Not here: the path bar and the document body under the row
//! (path_bar.rs), the terminal tabs' own tab (terminal_ui.rs), the order of
//! the row's tabs (bar_order.rs), the tab actions themselves (tabs.rs).

use super::*;

impl Workspace {
    /// The title bar: the sidebar toggle and Back / Forward right after the
    /// window controls, as in the Claude desktop app, then the connection tabs
    /// and their "+". The rest of the bar stays empty so it drags the window.
    pub(super) fn render_title_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let sidebar_label = if self.show_sidebar { "Hide sidebar" } else { "Show sidebar" };
        // Full screen (phase 21, decision 17): no window buttons, so the
        // bar's inset goes (see render) and the sidebar toggle centres on
        // the rail's axis; Back, Forward and the tabs follow it.
        let full_screen = window.is_fullscreen();
        let toggle = jnana_ui::bar_icon_button("toggle-sidebar", AppIcon::Sidebar)
            .accessibility_label(sidebar_label)
            .toggled(self.show_sidebar)
            .tooltip_with_action(sidebar_label, &ToggleSidebar, None)
            .on_click(self.listener_for(ShellCommand::ToggleSidebar, cx));
        let controls = h_flex()
            .flex_none()
            .gap_0p5()
            .pr_2()
            .map(|this| {
                if full_screen {
                    // The kit pads a full-screen bar's content by 0.75rem;
                    // taken back, the rail-wide box starts at the window edge.
                    this.ml(rems(-0.75)).child(h_flex().flex_none().w(jnana_ui::RAIL_WIDTH).justify_center().child(toggle))
                } else {
                    this.child(toggle)
                }
            })
            .child(
                jnana_ui::bar_icon_button("navigate-back", AppIcon::Back)
                    .accessibility_label("Back")
                    .tooltip_with_action("Back to the previous tab", &NavigateBack, None)
                    .disabled(!self.nav.can_go_back())
                    .on_click(self.listener_for(ShellCommand::NavigateBack, cx)),
            )
            .child(
                jnana_ui::bar_icon_button("navigate-forward", AppIcon::Forward)
                    .accessibility_label("Forward")
                    .tooltip_with_action("Forward to the next tab", &NavigateForward, None)
                    .disabled(!self.nav.can_go_forward())
                    .on_click(self.listener_for(ShellCommand::NavigateForward, cx)),
            );
        // Phase 21 (decision 13): About Jnana moved to the rail's foot; the
        // bar starts with the sidebar toggle after the window buttons.
        // Phase 21 (decision 1): one bar. The current connection's tabs sit
        // in the title bar, capped so the title bar's row (which the kit
        // doesn't let shrink below its content) never grows past the
        // window: the tabs scroll, and the drag room, Table details and the
        // gear stay on screen.
        let rem = window.rem_size();
        let room = window.viewport_size().width - rem * TITLE_BAR_RESERVED_REMS;
        let tabs = div()
            .id("tab-strip")
            .flex()
            .flex_initial()
            .min_w_0()
            .max_w(room.max(px(0.)))
            .h_full()
            // The tabs stand on the title bar's bottom hairline (canvas
            // 6.16): bottom-aligned and lowered over its 1px row, so the
            // front tab's line lies on that hairline flush.
            .items_end()
            .relative()
            .top(px(1.))
            .child(self.render_query_tabs(window, cx));
        h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .pr_2()
            .child(controls)
            .child(tabs)
            // Empty bar to drag the window by, never less than 96px: the
            // tabs shrink (and scroll) before this does.
            .child(div().flex_1().min_w(rems(TITLE_BAR_DRAG_REMS)).h_full())
            // The bar's right end (board PL f2): the tab count, the tab
            // list and ⋯, a hairline, then Table details and Preferences
            // (canvas 7.13).
            .children(self.render_bar_end(cx))
            .child(self.render_tab_bar_commands(cx))
            .child(
                jnana_ui::bar_icon_button("preferences", AppIcon::Preferences)
                    .flex_none()
                    .accessibility_label("Preferences")
                    .tooltip_with_action("Preferences…", &OpenPreferences, None)
                    .on_click(self.listener_for(ShellCommand::Preferences, cx)),
            )
            .into_any_element()
    }

    fn render_explain_button(&self, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let workspace = cx.entity().downgrade();
        Button::new("explain")
            .ghost()
            .small()
            .icon(AppIcon::Explain)
            .label("Explain")
            .dropdown_caret(true)
            .disabled(!enabled)
            .dropdown_menu(move |menu, _, _| {
                let explain = workspace.clone();
                let analyze = workspace.clone();
                menu.item(PopupMenuItem::new("Explain").action(Box::new(ExplainStatement)).on_click(
                    move |_, window, cx| {
                        _ = explain.update(cx, |ws, cx| ws.dispatch_to_tab(&ExplainStatement, window, cx));
                    },
                ))
                // The tab asks before measuring a statement that writes.
                .item(PopupMenuItem::new("Explain analyze").action(Box::new(ExplainAnalyze)).on_click(
                    move |_, window, cx| {
                        _ = analyze.update(cx, |ws, cx| ws.dispatch_to_tab(&ExplainAnalyze, window, cx));
                    },
                ))
            })
            .on_open_change(jnana_ui::menu_open_tracker("the Explain menu"))
            .into_any_element()
    }

    /// Explain, then Run file at the path bar's right end; while the file
    /// runs, Run file becomes Cancel (Esc). A single statement runs from the
    /// editor's gutter (⌘↵, ⌘1–⌘9).
    pub(super) fn render_run_commands(&self, cx: &mut Context<Self>) -> AnyElement {
        let running = self.active_tab().is_some_and(|t| t.read(cx).is_running());
        let running_file = self.active_tab().is_some_and(|t| t.read(cx).is_running_file());
        let can_run = !running
            && self.active_tab().is_some()
            && ConnectionRegistry::global(cx).read(cx).active_connection().is_some();
        // The connection can't stop statements: Cancel is drawn off, and
        // its tooltip says why (approved `CancelUnavailable`).
        let cancel_off = self.active_tab().and_then(|t| {
            let t = t.read(cx);
            let why = t.cancel_unavailable(cx)?;
            let name = t.connection(cx).and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()))?;
            Some(jnana_query::cancel_unavailable_copy(&name, &why))
        });
        let off_button = |id: &'static str| {
            let (title, lines) = cancel_off.clone().unwrap_or_default();
            let width = rems(24.);
            div()
                .id(id)
                .test_support()
                .aria_label(SharedString::from(format!("Cancel, unavailable. {title}. {}", lines.join(" "))))
                .child(
                    Button::new(ElementId::Name(format!("{id}-button").into()))
                        .ghost()
                        .small()
                        .icon(AppIcon::Stop)
                        .label("Cancel")
                        .disabled(true),
                )
                .tooltip(move |window, cx| {
                    let (title, lines) = (title.clone(), lines.clone());
                    gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                        v_flex()
                            .w(width)
                            .gap_1()
                            .text_xs()
                            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(title.clone()))
                            .children(lines.iter().map(|l| div().child(l.clone())))
                    })
                    .build(window, cx)
                })
                .into_any_element()
        };
        let big = if running_file && cancel_off.is_some() {
            off_button("cancel-run-off")
        } else if running_file {
            // Secondary while it runs: the blue belongs to starting a run.
            Button::new("cancel-run")
                .outline()
                .small()
                .bg(cx.theme().muted)
                .icon(AppIcon::StopFile)
                .label("Cancel")
                .tooltip("Cancel the file run")
                .child(div().ml_1().opacity(0.7).child(Shortcut::new(Box::new(CancelRun), Some(QUERY_CONTEXT)).plain()))
                .on_click(cx.listener(|this, _, _, cx| this.cancel_run(cx)))
                .into_any_element()
        } else {
            Button::new("run-file")
                .primary()
                .small()
                .icon(AppIcon::Run)
                .label("Run file")
                .tooltip("Run all statements in this file")
                // The keys as quiet text, not a key cap on the blue.
                .child(div().ml_1().opacity(0.7).child(Shortcut::new(Box::new(RunScript), Some(QUERY_CONTEXT)).plain()))
                .disabled(!can_run)
                .on_click(self.listener_for(ShellCommand::RunScript, cx))
                .into_any_element()
        };
        // A statement runs where Cancel can't stop it: the off Cancel before Explain.
        let statement_off = (running && !running_file && cancel_off.is_some()).then(|| off_button("cancel-statement-off"));
        h_flex()
            .flex_none()
            .gap_1()
            .children(statement_off)
            .child(self.render_explain_button(can_run, cx))
            .child(big)
            .into_any_element()
    }

    /// The control at the end of the query-tab row: the Table details toggle
    /// (Preferences is at the right end of the title bar, canvas 7.13).
    fn render_tab_bar_commands(&self, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .flex_none()
            .gap_0p5()
            .px_2()
            .child(
                jnana_ui::bar_icon_button("toggle-details", AppIcon::Inspector)
                    .accessibility_label("Table details")
                    .selected(self.show_inspector)
                    .toggled(self.show_inspector)
                    .tooltip_with_action("Table details", &ToggleDetails, None)
                    .on_click(self.listener_for(ShellCommand::ToggleDetails, cx)),
            )
            .into_any_element()
    }

    /// The query tabs of the connection in front, its "+", then the commands.
    /// Table tabs carry the table mark, regular ones the file mark. The tab
    /// in front keeps its whole title; when the row runs out of room the
    /// others share what is left, down to a minimum width, shortened in the
    /// middle; every tab's tooltip has its whole name.
    fn render_query_tabs(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(conn) = self.conns.active() else {
            // No connection (first run, board BH f9): no tabs and no
            // scratch; the + opens the connection picker, as the header asks.
            return h_flex()
                .id("no-tabs")
                .h_full()
                .items_center()
                .px_1()
                .child(
                    jnana_ui::bar_icon_button("new-tab", AppIcon::Add)
                        .size_5()
                        .accessibility_label("Pick a connection")
                        .tooltip_with_action("Pick a connection", &NewConnection, None)
                        .on_click(cx.listener(|this, _, window, cx| this.open_connections_palette(window, cx))),
                )
                .into_any_element();
        };
        let titles: Vec<SharedString> = conn.all().map(|q| q.read(cx).title()).collect();
        let labels = self.tab_labels(&titles, conn.front, window, cx);
        // The selected tab's line (canvas 6.15 A), in the front connection's
        // environment colour (6.16 v14), muted in an inactive window.
        let line = self.active_tab_line_color(window, cx);
        let tabs: Vec<Tab> = conn
            .all()
            .enumerate()
            .map(|(ix, tab)| {
                let title = titles[ix].clone();
                let label = labels[ix].clone();
                let table = tab.read(cx).table_target().cloned();
                let file = tab.read(cx).file_path().map(jnana_scripts::display_path);
                let scratch = conn.is_scratch(tab);
                let tip: SharedString = match (&table, file) {
                    _ if scratch => format!("{title}\nScratch file, kept between sessions").into(),
                    (Some(t), _) => format!("{title}\n{} · table tab", t.schema()).into(),
                    (None, Some(path)) => format!("{title}\n{path}").into(),
                    (None, None) => format!("{title}\nQuery tab").into(),
                };
                let group: SharedString = format!("query-tab-{}", tab.entity_id()).into();
                let running = tab.read(cx).is_running();
                let has_file = tab.read(cx).file_path().is_some();
                // A table tab on a view (or materialized view) carries its mark.
                let table_kind = table.as_ref().and_then(|t| {
                    let schema = SchemaCatalog::global(cx).read(cx).snapshot(conn.id)?;
                    schema.find(t.schema(), t.name()).map(|o| o.kind)
                });
                // A save pending or failed, or (Ask mode) text never saved.
                let unsaved = tab.read(cx).is_unsaved(cx);
                let close = tab.clone();
                let front = ix == conn.front && conn.other_front.is_none();
                let unseen = self.unseen.contains(&tab.entity_id());
                let menu_tab = tab.downgrade();
                let menu_workspace = cx.entity().downgrade();
                let theme = cx.theme().clone();
                // A pin while a transaction or session state keeps its
                // connection with it.
                let pin = self.render_tab_pin(tab.entity_id(), conn.id, cx);
                // The kind icon always, in its hue (decisions 9, 10): a table
                // mark on a table tab, a file mark on a file tab.
                let (icon, kind) = if scratch {
                    (AppIcon::Scratch, jnana_ui::TabKind::Scratch)
                } else if let Some(object) = table_kind {
                    (AppIcon::for_object(object), jnana_ui::TabKind::Table)
                } else if table.is_some() {
                    (AppIcon::Table, jnana_ui::TabKind::Table)
                } else if has_file {
                    (AppIcon::Scripts, jnana_ui::TabKind::File)
                } else {
                    (AppIcon::Query, jnana_ui::TabKind::Query)
                };
                let kind_icon = jnana_ui::tab_kind_icon(icon, kind, front, cx);
                // Its one state mark, in the slot after the title: the
                // spinner while it runs, else the pin, else unsaved, else
                // new results unseen.
                let mark: Option<AnyElement> = if running {
                    Some(jnana_ui::StateMark::new(jnana_ui::MarkKind::Running).quiet().into_any_element())
                } else if pin.is_some() {
                    pin
                } else if unsaved {
                    Some(unsaved_dot(ElementId::Name(format!("unsaved-tab-{}", tab.entity_id()).into()), &theme).into_any_element())
                } else if unseen {
                    Some(new_results_dot(ElementId::Name(format!("unseen-tab-{}", tab.entity_id()).into()), &theme).into_any_element())
                } else {
                    None
                };
                Tab::new()
                    .group(group.clone())
                    // Phase 21: the scratch tab is its icon alone (the kit's
                    // icon-only tab), pinned first; a running scratch shows
                    // its spinner in place of the icon.
                    // 13px titles, as a child: the kit's own label is always
                    // text_sm.
                    .map(|t| {
                        if scratch {
                            t.icon(kind_icon)
                        } else {
                            t.prefix(jnana_ui::tab_prefix(kind_icon)).child(jnana_ui::tab_label(label)).child(jnana_ui::tab_state_slot(mark))
                        }
                    })
                    .aria_label(title)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .suffix(jnana_ui::tab_suffix(
                        h_flex()
                            .items_center()
                            // The tab in front has a menu of its own: rename,
                            // duplicate, move, copy, close others. Not the
                            // scratch tab: its icon alone (phase 21).
                            .when(front && !scratch, |row| {
                                row.child(
                                    jnana_ui::bar_chevron_button(("tab-menu", tab.entity_id().as_u64()), IconName::ChevronDown)
                                        .accessibility_label("Tab menu")
                                        .tooltip("Tab menu")
                                        .dropdown_menu(move |menu, window, cx| {
                                            query_tab_menu(menu, &menu_workspace, &menu_tab, window, cx)
                                        })
                                        .on_open_change(jnana_ui::menu_open_tracker("the tab menu")),
                                )
                            })
                            // A scratch tab closes only with its connection.
                            .when(!scratch, |row| {
                                row.child(tab_close(
                                    group,
                                    front,
                                    Button::new(("close-tab", tab.entity_id().as_u64()))
                                        .accessibility_label("Close tab")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            log::info!("tab close asked: the query tab's \u{00D7} button");
                                            this.request_close_query_tab(&close, window, cx)
                                        })),
                                ))
                            })
                            // The scratch tab's hairline after it (board PL).
                            // Its spinner, the scratch tab's one state mark,
                            // beside its icon.
                            .when(scratch && running, |row| {
                                row.child(jnana_ui::tab_state_slot(Some(
                                    jnana_ui::StateMark::new(jnana_ui::MarkKind::Running).quiet().into_any_element(),
                                )))
                            })
                            .when(scratch, |row| {
                                row.child(div().id("scratch-hairline").ml_2().w(px(1.)).h(rems(1.)).bg(theme.border))
                            }),
                        front.then_some(line),
                    ))
            })
            .collect::<Vec<Tab>>();
        // The scratch tab is pinned (board PL; build 9: it scrolled away
        // with 13 tabs open): first, outside the bar's scrolling list, so it
        // is always in sight. The bar's own indexes start after it.
        let mut tabs = tabs;
        let pinned_scratch = conn.scratch.is_some().then(|| tabs.remove(0));
        // One order for every kind after the scratch (the user, 16 Dec):
        // query, file, table and terminal tabs as they opened.
        let conn_id = conn.id;
        let mut items: Vec<(EntityId, Tab)> = conn.queries.iter().map(|q| q.entity_id()).zip(tabs).collect();
        items.extend(self.terminals_of(conn_id).iter().map(|t| t.entity_id()).zip(self.render_terminal_tabs(conn_id, line, cx)));
        let tabs = bar_order::in_order(items, self.bar_order.get(&conn_id).map(Vec::as_slice).unwrap_or_default());
        let bar = self.bar_tabs(conn_id);
        // In the bar's own indexes (after the pinned scratch tab).
        let bar_selected = self.bar_front(conn_id, &bar);
        let scratch_front = conn.scratch.is_some() && conn.other_front.is_none() && conn.front == 0;
        // + and New terminal sit right after the last tab; when the tabs
        // overflow (a narrow window, QA pass 2, 42) they scrolled out of
        // view, so they stay in sight before the commands instead.
        let overflows = self.query_tabs_scroll.max_offset().x > px(0.);
        // The tab in front is in view (QA pass 4, I08: at 550 px the agent's
        // terminal in front was scrolled out, the strip showing a lone "T").
        // Again when the strip's width changes (the window narrowed).
        let strip_width = self.query_tabs_scroll.bounds().size.width;
        // Build 9: with the tabs fitting, an early scroll (before the strip
        // had its place after the title bar's controls) left them scrolled
        // by that place's x, under the controls. Tabs that fit never scroll.
        if !overflows && self.query_tabs_scroll.offset().x != px(0.) {
            self.query_tabs_scroll.set_offset(gpui_kit::point(px(0.), px(0.)));
        }
        if let Some(ix) = bar_selected
            && overflows
            && strip_width > px(0.)
            && self.query_tabs_shown.get() != Some((conn_id, ix, strip_width))
        {
            self.query_tabs_shown.set(Some((conn_id, ix, strip_width)));
            self.query_tabs_scroll.scroll_to_item(ix);
        }
        let pinned_scratch = pinned_scratch.map(|tab| {
            let ws = cx.entity().downgrade();
            div().id("scratch-tab").flex_none().h_full().child(tab.large().selected(scratch_front).on_click(move |_, window, cx| {
                _ = ws.update(cx, |this, cx| this.select_query_tab(0, window, cx));
            }))
        });
        // Phase 21: "+" opens a query tab; its ▾ offers every kind (Terminal,
        // Query, Table or view…), each with its key. A gap after the last
        // tab (board PL; build 9 had it tight against it).
        let new_buttons = h_flex()
            .ml_2()
            .px_1()
            .child(
                jnana_ui::bar_icon_button("new-tab", AppIcon::Add)
                    .size_5()
                    .accessibility_label("New query tab")
                    .tooltip_with_action("New query tab", &NewTab, None)
                    .on_click(self.listener_for(ShellCommand::NewTab, cx)),
            )
            .child(self.new_tab_menu_button(cx));
        // The kit draws `last_empty_space` only when the bar has a suffix
        // (build 12: "+ ▾" was gone), so the bar always gets one, empty when
        // the buttons sit after the last tab.
        let (after_tabs, commands) = if overflows {
            (None, h_flex().flex_none().child(new_buttons).into_any_element())
        } else {
            (Some(new_buttons), div().into_any_element())
        };
        TabBar::new(ElementId::Name(format!("documents-{}", conn_id).into()))
            // Large tabs: 36px in the 38px bar (decision 9).
            .large()
            .track_scroll(&self.query_tabs_scroll)
            .when_some(pinned_scratch, |bar, scratch| bar.prefix(scratch))
            .when_some(bar_selected, |bar, ix| bar.selected_index(ix))
            .on_click(cx.listener(move |this, ix: &usize, window, cx| {
                // Found again on the click, in the same bar order.
                if let Some(tab) = this.bar_tabs(conn_id).get(*ix).cloned() {
                    this.select_bar_tab(&tab, window, cx);
                }
            }))
            .children(tabs)
            // Right after the last tab, where a new one appears.
            .when_some(after_tabs, |bar, buttons| bar.last_empty_space(buttons))
            .suffix(commands)
            .into_any_element()
    }

    /// The "+"'s ▾ (phase 21, board PL): every kind of tab with its key,
    /// opened on the connection in front. It replaces the bar's separate
    /// New terminal button (terminal discovery, A): Terminal is first.
    fn new_tab_menu_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = cx.entity().downgrade();
        jnana_ui::bar_chevron_button("new-tab-menu", IconName::ChevronDown)
            .accessibility_label("New tab menu")
            .tooltip("New tab…")
            .dropdown_menu(move |menu, _, _| {
                let (terminal, query, table) = (ws.clone(), ws.clone(), ws.clone());
                menu.item(PopupMenuItem::new("Terminal").icon(AppIcon::Terminal).action(Box::new(jnana_terminal::OpenTerminal)).on_click(move |_, window, cx| {
                    _ = terminal.update(cx, |ws, cx| ws.run_command(ShellCommand::NewTerminal, window, cx));
                }))
                .item(PopupMenuItem::new("Query").icon(AppIcon::Query).action(Box::new(NewTab)).on_click(move |_, window, cx| {
                    _ = query.update(cx, |ws, cx| ws.run_command(ShellCommand::NewTab, window, cx));
                }))
                .item(PopupMenuItem::new("Table or view…").icon(AppIcon::Table).action(Box::new(NewTableTab)).on_click(move |_, window, cx| {
                    _ = table.update(cx, |ws, cx| ws.run_command(ShellCommand::NewTableTab, window, cx));
                }))
            })
            .on_open_change(jnana_ui::menu_open_tracker("the New tab menu"))
    }

    /// Each query tab's label: whole titles while they fit the row; else the
    /// tab in front keeps its title (up to a cap) and the others share what
    /// is left down to a minimum width, shortened in the middle so the start
    /// and the end of a long table name stay readable.
    fn tab_labels(&self, titles: &[SharedString], front: usize, window: &Window, cx: &App) -> Vec<SharedString> {
        let rem = window.rem_size();
        let font_id = window.text_system().resolve_font(&gpui_kit::font(cx.theme().font_family.clone()));
        // Our tab label size (12px; the kit's own label would be text_sm).
        let size = jnana_ui::TAB_LABEL_SIZE.to_pixels(rem);
        let width = |text: &str| {
            text.chars().map(|c| window.text_system().layout_width(font_id, size, c)).fold(px(0.), |a, b| a + b)
        };
        // Phase 21: the tabs are in the title bar, across the window; what
        // the title bar keeps for itself, and the "+" and its ▾, aren't theirs.
        let room = window.viewport_size().width - rem * (TITLE_BAR_RESERVED_REMS + QUERY_TAB_BAR_RESERVED_REMS);
        let chrome = rem * QUERY_TAB_CHROME_REMS;
        let front_extra = rem * QUERY_TAB_MENU_REMS;
        let front_max = rem * QUERY_TAB_FRONT_MAX_REMS;
        let natural: Vec<Pixels> = titles.iter().map(|t| chrome + width(t)).collect();
        let mut labels = titles.to_vec();
        if let Some(title) = titles.get(front) {
            labels[front] = fit_middle(title, front_max - chrome - front_extra, &width).into();
        }
        let total = natural.iter().fold(front_extra, |sum, w| sum + *w);
        if titles.len() < 2 || total <= room {
            return labels;
        }
        let front_width = natural.get(front).copied().unwrap_or_default().min(front_max) + front_extra;
        let share = ((room - front_width) / (titles.len() - 1) as f32).max(rem * QUERY_TAB_MIN_REMS);
        for (ix, title) in titles.iter().enumerate() {
            if ix != front && natural[ix] > share {
                labels[ix] = fit_middle(title, share - chrome, &width).into();
            }
        }
        labels
    }
}

/// `name` cut to at most `max` characters in the middle ("nfs_acq…pute_txn"),
/// so its start and end stay readable.
fn middle_ellipsis(name: &str, max: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max {
        return name.to_string();
    }
    let keep = max.saturating_sub(1);
    let (head, tail) = (keep.div_ceil(2), keep / 2);
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// `name` shortened in the middle until `width` says it fits in `max`.
fn fit_middle(name: &str, max: Pixels, width: &impl Fn(&str) -> Pixels) -> String {
    if width(name) <= max {
        return name.to_string();
    }
    let count = name.chars().count();
    (1..count).rev().map(|n| middle_ellipsis(name, n)).find(|label| width(label) <= max).unwrap_or_else(|| "…".into())
}

/// The small dot on a tab whose run finished while you were elsewhere.
fn new_results_dot(id: ElementId, theme: &gpui_kit::component::Theme) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .ml_1p5()
        .flex_none()
        .size_1p5()
        .rounded_full()
        .bg(theme.primary)
        .tooltip(|window, cx| Tooltip::new("A query finished here").build(window, cx))
}

/// The dot on a tab whose script has an edit not yet on disk (pending or failed).
fn unsaved_dot(id: ElementId, theme: &gpui_kit::component::Theme) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .aria_label("Unsaved changes")
        .ml_1p5()
        .flex_none()
        .size(rems(0.4375))
        .rounded_full()
        .bg(theme.foreground)
        .tooltip(|window, cx| Tooltip::new("Unsaved changes").build(window, cx))
}

/// The menu of the query tab in front (its chevron): Rename…, Duplicate, Move
/// to connection ›, Copy SQL, then Close other tabs and Close tab.
fn query_tab_menu(
    menu: PopupMenu,
    workspace: &WeakEntity<Workspace>,
    tab: &WeakEntity<QueryTab>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let (Some(ws), Some(tab)) = (workspace.upgrade(), tab.upgrade()) else { return menu };
    let here = ws.read(cx).conns.locate(&tab).map(|(id, _)| id);
    // Tabs "Close other tabs" would close: never the scratch tab.
    let closable_others =
        here.and_then(|id| ws.read(cx).conns.get(id)).is_some_and(|t| t.queries.iter().any(|q| *q != tab));
    // A scratch tab keeps its name and connection, and closes only with it.
    let scratch = ws.read(cx).is_scratch_tab(&tab);
    let others: Vec<(Uuid, String)> = {
        let connections = ConnectionRegistry::global(cx).read(cx);
        ws.read(cx)
            .open_connections()
            .into_iter()
            .filter(|id| Some(*id) != here)
            .filter_map(|id| connections.profile(id).map(|p| (id, p.display_name())))
            .collect()
    };
    let command = |label: &'static str, command: ShellCommand| {
        let ws = workspace.clone();
        PopupMenuItem::new(label).on_click(move |_, window, cx| {
            _ = ws.update(cx, |ws, cx| ws.run_command(command, window, cx));
        })
    };
    // Phase 22: a table tab offers Open as query where a query tab has
    // Duplicate (a table tab is never duplicated).
    let second = if tab.read(cx).is_table_tab() {
        command("Open as query", ShellCommand::OpenAsQuery).icon(Icon::new(AppIcon::Query).text_color(jnana_ui::Accent::TabQuery.color(cx)))
    } else {
        command("Duplicate", ShellCommand::DuplicateTab)
    };
    let menu = menu.item(command("Rename…", ShellCommand::RenameTab).action(Box::new(RenameTab)).disabled(scratch)).item(second);
    let menu = if others.is_empty() || scratch {
        menu.item(PopupMenuItem::new("Move to connection").disabled(true))
    } else {
        let workspace = workspace.clone();
        let tab = tab.downgrade();
        menu.submenu("Move to connection", window, cx, move |mut submenu, _, _| {
            for (id, name) in &others {
                let (id, ws, tab) = (*id, workspace.clone(), tab.clone());
                submenu = submenu.item(PopupMenuItem::new(name.clone()).on_click(move |_, window, cx| {
                    if let Some(tab) = tab.upgrade() {
                        _ = ws.update(cx, |ws, cx| ws.move_tab(&tab, id, window, cx));
                    }
                }));
            }
            submenu
        })
    };
    menu.item(command("Copy SQL", ShellCommand::CopySql))
        .separator()
        .item(command("Close other tabs", ShellCommand::CloseOtherTabs).disabled(!closable_others))
        .item(command("Close tab", ShellCommand::CloseTab).action(Box::new(CloseTab)).disabled(scratch))
}

/// A tab's close button: always on the tab in front, on the others only
/// while hovered. The slot keeps its width so labels never shift.
pub(super) fn tab_close(group: SharedString, selected: bool, button: Button) -> impl IntoElement {
    div()
        .flex_none()
        .pr_1()
        .when(!selected, |this| this.invisible().group_hover(group, |style| style.visible()))
        .child(jnana_ui::tab_close_button(button, AppIcon::Close))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    #[test]
    fn long_titles_are_shortened_in_the_middle() {
        assert_eq!(middle_ellipsis("orders", 14), "orders");
        assert_eq!(middle_ellipsis("nfs_acquirer_fm_dispute_txn", 14), "nfs_acq…te_txn");
        assert_eq!(middle_ellipsis("nfs_acquirer_fm_dispute_txn", 16), "nfs_acqu…ute_txn");
        // Every character as wide as the next: the widest label that fits.
        let width = |s: &str| px(s.chars().count() as f32 * 7.);
        assert_eq!(fit_middle("nfs_pre_arbitration_acceptance", px(70.), &width), "nfs_p…ance");
        assert_eq!(fit_middle("orders", px(70.), &width), "orders");
    }
}
