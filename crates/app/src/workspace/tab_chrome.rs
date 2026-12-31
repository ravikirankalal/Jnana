//! The title bar and the tab row: the sidebar toggle, Back and Forward, the
//! front connection's tabs of every kind (marks, labels, menus), the "+"
//! and its menu, and the run commands.
//!
//! The strip of tabs stops where the bar's right end begins: its room is
//! derived from where the bar's pieces really are (`BarMeasure`, read from
//! last frame's layout), not from a constant, and the row's labels and its
//! scrolling come from the one width policy (tab_widths.rs) fed with that
//! room.
//!
//! Not here: the path bar and the document body under the row
//! (path_bar.rs), the terminal tabs' own tab (terminal_ui.rs), the width
//! policy itself (tab_widths.rs), the order of the row's tabs
//! (bar_order.rs), the tab actions themselves (tabs.rs).

use gpui_kit::Bounds;
use gpui_kit::base::ElementExt as _;
use jnana_ui::system::{HiddenTabsChip, StripSide, TabDropMark, hidden_tabs};
use jnana_ui::{StatusDot, Tone};

use super::bar_order::BarTab;
use super::tab_drag::DraggedTab;
use super::tab_widths::{self, Limits, TabSpec};
use super::*;

/// Where the title bar's pieces really were laid out at the last frame
/// (window coordinates): the bar's right edge, where the strip starts, and
/// the width of the bar's end (tab count, tab list, ⋯, Table details and
/// Preferences). All zero until the first frame has been laid out.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct BarMeasure {
    container_right: Pixels,
    pub(super) strip_left: Pixels,
    end_width: Pixels,
}

impl BarMeasure {
    /// The first frame has been laid out.
    fn known(&self) -> bool {
        self.container_right > px(0.) && self.end_width > px(0.)
    }

    /// Whether any place moved by more than half a pixel.
    fn moved_from(&self, before: &Self) -> bool {
        let far = |a: Pixels, b: Pixels| (a.as_f32() - b.as_f32()).abs() > 0.5;
        far(self.container_right, before.container_right) || far(self.strip_left, before.strip_left) || far(self.end_width, before.end_width)
    }
}

/// A prepaint callback that records one place of the bar into `cell` and,
/// when it moved, draws once more so the strip's room follows it.
fn track(cell: &Rc<Cell<BarMeasure>>, view: EntityId, set: fn(&mut BarMeasure, Bounds<Pixels>)) -> impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static {
    let cell = cell.clone();
    move |bounds, window, _| {
        let before = cell.get();
        let mut now = before;
        set(&mut now, bounds);
        if now.moved_from(&before) {
            cell.set(now);
            window.on_next_frame(move |_, cx| cx.notify(view));
        }
    }
}

/// The width of `text` as a tab's label draws it: shaped in the theme's
/// font at the tab label size, so kerning counts.
fn label_width<'a>(window: &'a Window, cx: &App) -> impl Fn(&str) -> Pixels + 'a {
    let size = jnana_ui::TAB_LABEL_SIZE.to_pixels(window.rem_size());
    let font = gpui_kit::font(cx.theme().font_family.clone());
    move |text: &str| {
        let run = gpui_kit::TextRun {
            len: text.len(),
            font: font.clone(),
            color: gpui_kit::Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window.text_system().shape_line(SharedString::from(text.to_string()), size, &[run], None).width
    }
}

impl Workspace {
    /// The title bar: the sidebar toggle and Back / Forward right after the
    /// window controls, as in the Claude desktop app, then the connection tabs
    /// and their "+". The rest of the bar stays empty so it drags the window.
    pub(super) fn render_title_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let sidebar_label = if self.sidebar_drawn() { "Hide sidebar" } else { "Show sidebar" };
        // Full screen (phase 21, decision 17): no window buttons, so the
        // bar's inset goes (see render) and the sidebar toggle centres on
        // the rail's axis; Back, Forward and the tabs follow it.
        let full_screen = window.is_fullscreen();
        let toggle = IconButton::in_title_bar("toggle-sidebar", AppIcon::Sidebar, sidebar_label)
            .pressed(self.sidebar_drawn())
            .shortcut(Box::new(ToggleSidebar), None)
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
                IconButton::in_title_bar("navigate-back", AppIcon::Back, "Back")
                    // A table tab's trail is stepped first: say which.
                    .tooltip(self.trail_step(false, cx).map_or_else(|| "Back to the previous tab".to_string(), |(_, table)| format!("Back to {table} in this tab")))
                    .named("Back")
                    .shortcut(Box::new(NavigateBack), None)
                    .when(!self.can_navigate(false, cx), |b| b.disabled_because("nothing to go back to"))
                    .on_click(self.listener_for(ShellCommand::NavigateBack, cx)),
            )
            .child(
                IconButton::in_title_bar("navigate-forward", AppIcon::Forward, "Forward")
                    .tooltip(self.trail_step(true, cx).map_or_else(|| "Forward to the next tab".to_string(), |(_, table)| format!("Forward to {table} in this tab")))
                    .named("Forward")
                    .shortcut(Box::new(NavigateForward), None)
                    .when(!self.can_navigate(true, cx), |b| b.disabled_because("nothing to go forward to"))
                    .on_click(self.listener_for(ShellCommand::NavigateForward, cx)),
            );
        // Phase 21 (decision 13): About Jnana moved to the rail; the
        // bar starts with the sidebar toggle after the window buttons.
        // Phase 21 (decision 1): one bar. The current connection's tabs sit
        // in the title bar, capped to the room that is really left between
        // the controls and the bar's end (the kit's title bar row doesn't
        // let shrink below its content, so flex alone isn't trusted): the
        // tabs scroll, and the drag room, the bar's end, Table details and
        // the gear stay on screen, however wide the end is.
        let room = self.strip_room(window);
        let (view, measure) = (cx.entity_id(), self.title_bar_measure.clone());
        // The chips for tabs out of view (board tabs-overflow, option B):
        // counted from the live scroll offset, laid over the strip's two
        // edges, taking no room.
        let (scratch, count) = self.conns.active().map(|c| (c.scratch.is_some(), self.bar_tabs(c.id).len())).unwrap_or((false, 0));
        let (hidden_left, hidden_right) = hidden_tabs(&self.query_tabs_scroll, count);
        self.hidden_tabs_drawn.set((hidden_left, hidden_right));
        let rem = window.rem_size();
        let pinned = if scratch { rem * QUERY_TAB_SCRATCH_REMS } else { px(0.) };
        let edge = || div().absolute().top_0().bottom_0().flex().items_center();
        let left_chip = (hidden_left > 0).then(|| {
            edge().left(pinned + rem * 0.25).child(
                HiddenTabsChip::new("hidden-tabs-left", StripSide::Left, hidden_left).on_click(cx.listener(|this, _, _, cx| this.scroll_tabs_page(false, cx))),
            )
        });
        let right_chip = (hidden_right > 0).then(|| {
            edge().right(rem * QUERY_TAB_BAR_RESERVED_REMS + rem * 0.25).child(
                HiddenTabsChip::new("hidden-tabs-right", StripSide::Right, hidden_right).on_click(cx.listener(|this, _, _, cx| this.scroll_tabs_page(true, cx))),
            )
        });
        // After the tabs' own layout this frame: when the counts differ from
        // the ones drawn (a tab scrolled into view, a wheel step), draw again.
        let (drawn, scroll) = (self.hidden_tabs_drawn.clone(), self.query_tabs_scroll.clone());
        let watch = div().absolute().size_0().on_prepaint(move |_, window, _| {
            if hidden_tabs(&scroll, count) != drawn.get() {
                window.on_next_frame(move |_, cx| cx.notify(view));
            }
        });
        let tabs = div()
            .id("tab-strip")
            .flex()
            .flex_initial()
            .min_w_0()
            .max_w(room)
            // A hard bound: nothing inside draws past the strip's right
            // edge, whatever was measured.
            .overflow_x_hidden()
            .h_full()
            // The tabs stand on the title bar's bottom hairline (canvas
            // 6.16): bottom-aligned and lowered over its 1px row, so the
            // front tab's line lies on that hairline flush.
            .items_end()
            .relative()
            .top(px(1.))
            .child(self.render_query_tabs(room, window, cx))
            .children(left_chip)
            .children(right_chip)
            // Over the strip while a tab is dragged: the gap where it will
            // land, and the hint on an edge that scrolls.
            .children(self.drag_overlays(rem, cx))
            .child(watch)
            // A tab dragged over the strip: where it would land follows the
            // pointer; let go, it moves there (nothing on the scratch tab or
            // outside the strip).
            .on_drag_move::<DraggedTab>(cx.listener(|this, event: &gpui_kit::DragMoveEvent<DraggedTab>, window, cx| this.drag_tab_over(event, window, cx)))
            .on_drop(cx.listener(|this, dragged: &DraggedTab, _, cx| {
                this.finish_tab_drag(dragged.connection, dragged.id, cx);
            }))
            .on_prepaint(track(&measure, view, |m, bounds| m.strip_left = bounds.origin.x))
            .test_support();
        // The bar's right end (board PL f2): the tab count, the tab list and
        // ⋯, a hairline, then Table details and Preferences (canvas 7.13),
        // as one group whose real width the strip's room is worked out from.
        let end = h_flex()
            .id("title-bar-end")
            .flex_none()
            .children(self.render_bar_end(cx))
            .child(self.render_tab_bar_commands(cx))
            .child(
                IconButton::in_title_bar("preferences", AppIcon::Preferences, "Preferences")
                    .tooltip("Preferences…")
                    .shortcut(Box::new(OpenPreferences), None)
                    .on_click(self.listener_for(ShellCommand::Preferences, cx)),
            )
            .on_prepaint(track(&measure, view, |m, bounds| m.end_width = bounds.size.width))
            .test_support();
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
            .child(end)
            .on_prepaint(track(&measure, view, |m, bounds| m.container_right = bounds.right()))
            .into_any_element()
    }

    /// A hidden-tabs chip's click: the strip scrolls one page toward it. A
    /// page is the strip's visible width, so what lay just out of view comes
    /// in, held between the strip's start (offset 0) and its end.
    fn scroll_tabs_page(&mut self, toward_end: bool, cx: &mut Context<Self>) {
        let scroll = &self.query_tabs_scroll;
        let (page, at, max) = (scroll.bounds().size.width, scroll.offset(), scroll.max_offset().x);
        let x = if toward_end { (at.x - page).max(-max) } else { (at.x + page).min(px(0.)) };
        scroll.set_offset(gpui_kit::point(x, at.y));
        cx.notify();
    }

    /// For the headless tests: what each tab of the bar (after the pinned
    /// scratch tab) showed as its label at the last frame, in bar order.
    #[doc(hidden)]
    pub fn tab_labels_shown(&self) -> Vec<(EntityId, String)> {
        self.tab_labels_shown.borrow().iter().map(|(id, label)| (*id, label.to_string())).collect()
    }

    /// The width the strip of tabs may take: what is left of the bar between
    /// where the strip starts and where its right end begins (less the
    /// drag room), from last frame's layout. Before the first layout, the
    /// bar's old estimate. Never more than the window.
    fn strip_room(&self, window: &Window) -> Pixels {
        let rem = window.rem_size();
        let viewport = window.viewport_size().width;
        let m = self.title_bar_measure.get();
        let room = if m.known() {
            // The bar's own right padding (pr_2) and the drag room stay free.
            m.container_right.min(viewport) - rem * 0.5 - m.end_width - rem * TITLE_BAR_DRAG_REMS - m.strip_left
        } else {
            viewport - rem * TITLE_BAR_RESERVED_REMS
        };
        room.max(px(0.))
    }

    /// Explain and its menu; `off` says why it is not available now, if so.
    fn render_explain_button(&self, off: Option<&'static str>, cx: &mut Context<Self>) -> AnyElement {
        let workspace = cx.entity().downgrade();
        IconButton::labelled("explain", AppIcon::Explain, "Explain")
            .when_some(off, |b, why| b.disabled_because(why))
            .dropdown_menu(move |menu, _, _| {
                let explain = workspace.clone();
                let analyze = workspace.clone();
                menu.item(PopupMenuItem::new("Explain").action(Box::new(ExplainStatement)).on_click(
                    move |_, window, cx| {
                        _ = explain.update(cx, |ws, cx| ws.dispatch_to_tab(&ExplainStatement, window, cx));
                    },
                ))
                // The tab asks before measuring a statement that writes.
                .item(PopupMenuItem::new("Explain analyze…").action(Box::new(ExplainAnalyze)).on_click(
                    move |_, window, cx| {
                        _ = analyze.update(cx, |ws, cx| ws.dispatch_to_tab(&ExplainAnalyze, window, cx));
                    },
                ))
            })
            .on_menu_open_change(|open, _, cx| jnana_ui::set_menu_open("the Explain menu".into(), open, cx))
            .into_any_element()
    }

    /// Explain, then Run (the statement at the cursor, ⌘↵) and Run file
    /// (⌘⇧↵) at the path bar's right end, both icons; while one of them runs,
    /// Cancel (Esc) stands in its place. The editor's gutter runs a statement
    /// too (⌘1–⌘9).
    pub(super) fn render_run_commands(&self, cx: &mut Context<Self>) -> AnyElement {
        // Rows still loading hold the tab as a statement's run does.
        let running = self.active_tab().is_some_and(|t| t.read(cx).is_running() || t.read(cx).is_paging(cx));
        let running_file = self.active_tab().is_some_and(|t| t.read(cx).is_running_file());
        // Why nothing can start now, in words for the disabled buttons' tooltips.
        let off = if running {
            Some("a statement is running")
        } else if self.active_tab().is_none() {
            Some("no query tab is open")
        } else if ConnectionRegistry::global(cx).read(cx).active_connection().is_none() {
            Some("not connected")
        } else {
            None
        };
        // The server can't be told to stop: Cancel still works (the first
        // press says so, the second closes the connection), and its tooltip
        // says why.
        let cannot = self.active_tab().and_then(|t| {
            let t = t.read(cx);
            let why = t.cancel_unavailable(cx)?;
            let name = t.connection(cx).and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()))?;
            Some(jnana_query::cancel_unavailable_copy(&name, &why))
        });
        // Plain while something runs: the blue belongs to starting a run.
        let cancel = |id: &'static str, tip: &'static str, cx: &mut Context<Self>| {
            let button = IconButton::in_bar(id, AppIcon::StopFile, "Cancel")
                .shortcut(Box::new(CancelRun), Some(QUERY_CONTEXT))
                .on_click(cx.listener(|this, _, _, cx| this.cancel_run(cx)));
            match cannot.clone() {
                // The name carries what the tooltip says, in plain words.
                Some((title, lines)) => {
                    let name = SharedString::from(format!("Cancel. {title}. {}", lines.join(" ")));
                    button.tooltip_lines(title, lines.into_iter().map(SharedString::from)).named(name)
                }
                None => button.tooltip(tip),
            }
            .into_any_element()
        };
        let run = if running && !running_file {
            cancel("cancel-statement", "Cancel the statement", cx)
        } else {
            IconButton::in_bar("run-statement", AppIcon::Run, "Run")
                .primary()
                .tooltip("Run · the statement at the cursor")
                .shortcut(Box::new(RunStatement), Some(QUERY_CONTEXT))
                .when_some(off, |b, why| b.disabled_because(why))
                .on_click(self.listener_for(ShellCommand::RunStatement, cx))
                .into_any_element()
        };
        let run_file = if running_file {
            cancel("cancel-run", "Cancel the file run", cx)
        } else {
            // As filled as Run, in a file's colour: a pair that tells apart.
            IconButton::in_bar("run-file", AppIcon::RunScript, "Run file")
                .primary_on(jnana_ui::Accent::TabQuery)
                .tooltip("Run file · all its statements")
                .shortcut(Box::new(RunScript), Some(QUERY_CONTEXT))
                .when_some(off, |b, why| b.disabled_because(why))
                .on_click(self.listener_for(ShellCommand::RunScript, cx))
                .into_any_element()
        };
        h_flex()
            .flex_none()
            .gap_1()
            .child(self.render_explain_button(off, cx))
            .child(run)
            .child(run_file)
            .into_any_element()
    }

    /// The control at the end of the query-tab row: the Table details toggle
    /// (Preferences is at the right end of the title bar, canvas 7.13).
    fn render_tab_bar_commands(&self, cx: &mut Context<Self>) -> AnyElement {
        // A tab that brings its own panel names the button after it.
        let title = match self.side_panel(cx) {
            super::side_panel::SidePanel::Page(Some(page)) => page.title,
            _ => "Table details".into(),
        };
        h_flex()
            .flex_none()
            .gap_0p5()
            .px_2()
            .child(
                IconButton::in_title_bar("toggle-details", AppIcon::Inspector, title)
                    .pressed(self.side_panel_open(cx))
                    .shortcut(Box::new(ToggleDetails), None)
                    .when(!self.has_side_panel(cx), |b| b.disabled_because("not in Edit schema"))
                    .on_click(self.listener_for(ShellCommand::ToggleDetails, cx)),
            )
            .into_any_element()
    }

    /// The tabs of the connection in front (query, file, table and
    /// terminal), its "+", then the commands. Table tabs carry the table
    /// mark, regular ones the file mark. One width policy for every kind
    /// (tab_widths.rs, fed with the strip's `room`): the tab in front keeps
    /// its whole title; only when the row runs out of room do the others
    /// share what is left, down to a minimum width, shortened in the
    /// middle, and the strip scrolls when even that doesn't fit; every
    /// tab's tooltip has its whole name.
    fn render_query_tabs(&self, room: Pixels, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(conn) = self.conns.active() else {
            // No connection (first run, board BH f9): no tabs and no
            // scratch; the + opens the connection picker, as the header asks.
            return h_flex()
                .id("no-tabs")
                .h_full()
                .items_center()
                .px_1()
                .child(
                    IconButton::in_title_bar("new-tab", AppIcon::Add, "Pick a connection")
                        .shortcut(Box::new(NewConnection), None)
                        .on_click(cx.listener(|this, _, window, cx| this.open_connections_palette(window, cx))),
                )
                .into_any_element();
        };
        let titles: Vec<SharedString> = conn.all().map(|q| q.read(cx).title()).collect();
        // The row's one plan, over the bar's tabs after the pinned scratch
        // tab, whatever their kind.
        let conn_id = conn.id;
        let bar = self.bar_tabs(conn_id);
        // In the bar's own indexes (after the pinned scratch tab).
        // Behind the first page no tab is the one in front.
        let covered = self.start_page_open();
        let bar_selected = self.bar_front(conn_id, &bar).filter(|_| !covered);
        let row = self.plan_row(&bar, bar_selected, conn.scratch.is_some(), room, window, cx);
        let shown: Vec<(EntityId, SharedString)> = bar.iter().map(BarTab::entity_id).zip(row.labels).collect();
        *self.tab_labels_shown.borrow_mut() = shown.clone();
        let labels: HashMap<EntityId, SharedString> = shown.into_iter().collect();
        // The selected tab's line (canvas 6.15 A), in the front connection's
        // environment colour (6.16 v14), muted in an inactive window.
        let line = self.active_tab_line_color(window, cx);
        let tabs: Vec<Tab> = conn
            .all()
            .enumerate()
            .map(|(ix, tab)| {
                let title = titles[ix].clone();
                let label = labels.get(&tab.entity_id()).cloned().unwrap_or_else(|| title.clone());
                let table = tab.read(cx).home_target().cloned();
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
                // A save pending or failed, or (Ask mode) text never saved.
                let unsaved = tab.read(cx).is_unsaved(cx);
                let close = tab.clone();
                // Beside its schema tab, a table tab says which it is.
                let said: SharedString = match &table {
                    Some(target) if self.has_schema_tab(conn.id, target, cx) => format!("{title}, rows").into(),
                    _ => title.clone(),
                };
                let front = !covered && ix == conn.front && conn.other_front.is_none();
                let unseen = self.unseen.contains(&tab.entity_id());
                let menu_tab = tab.downgrade();
                let menu_workspace = cx.entity().downgrade();
                let theme = cx.theme().clone();
                // A pin while a transaction or session state keeps its
                // connection with it.
                let pin = self.render_tab_pin(tab.entity_id(), conn.id, cx);
                // The scratch tab is its icon alone, with no slot for the
                // pin: its open change takes the uncommitted mark.
                let open_change = scratch
                    && matches!(jnana_connections::pool_ui::tab_pin(tab.entity_id(), conn.id, cx), Some((jnana_db::Pin::Transaction, ..)));
                // The kind icon always, in its hue (decisions 9, 10): a table
                // mark on a table tab, a file mark on a file tab.
                let (icon, kind) = if scratch {
                    (AppIcon::Scratch, jnana_ui::TabKind::Scratch)
                } else if let Some(target) = &table {
                    table_mark(conn.id, target, cx)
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
                    let id = ElementId::Name(format!("unsaved-tab-{}", tab.entity_id()).into());
                    Some(div().ml_1p5().child(StatusDot::new(Tone::Normal).label("Unsaved changes").id(id)).into_any_element())
                } else if unseen {
                    let id = ElementId::Name(format!("unseen-tab-{}", tab.entity_id()).into());
                    Some(div().ml_1p5().child(StatusDot::accent().label("A query finished here").id(id)).into_any_element())
                } else {
                    None
                };
                let marked = mark.is_some();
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
                            t.prefix(jnana_ui::tab_prefix(kind_icon)).child(jnana_ui::tab_label(label)).child(jnana_ui::tab_title_mark(mark))
                        }
                    })
                    .aria_label(said)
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
                                    marked,
                                    theme.title_bar,
                                    Button::new(("close-tab", tab.entity_id().as_u64()))
                                        .accessibility_label("Close tab")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            // The close is not a click on its tab: the bar's
                                            // own click would select the tab at this index,
                                            // which after the close is its right neighbour,
                                            // and switch the open tab.
                                            cx.stop_propagation();
                                            log::info!("tab close asked: the query tab's \u{00D7} button");
                                            this.request_close_query_tab(&close, window, cx)
                                        })),
                                ))
                            })
                            // The scratch tab's hairline after it (board PL).
                            // Its spinner, the scratch tab's one state mark,
                            // beside its icon.
                            // Laid over the tab's end, taking no room: the
                            // tab's width is the same running or not, and
                            // no slot is held for it while idle.
                            .when(scratch && running, |row| {
                                row.child(
                                    // In the tree only while it runs, named.
                                    div()
                                        .id("scratch-running")
                                        .test_support()
                                        .role(gpui_kit::Role::Label)
                                        .aria_label("Running")
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .right_0()
                                        .flex()
                                        .items_center()
                                        .child(jnana_ui::StateMark::new(jnana_ui::MarkKind::Running).quiet()),
                                )
                            })
                            .when(open_change && !running, |row| {
                                row.child(
                                    div()
                                        .id("scratch-uncommitted")
                                        .test_support()
                                        .role(gpui_kit::Role::Label)
                                        .aria_label("Not committed")
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .right_0()
                                        .flex()
                                        .items_center()
                                        // The mark's own column, as the spinner's:
                                        // inset from the tab's edge as it is.
                                        .child(jnana_ui::StateMark::new(jnana_ui::MarkKind::Uncommitted)),
                                )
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
        let mut items: Vec<(EntityId, Tab)> = conn.queries.iter().map(|q| q.entity_id()).zip(tabs).collect();
        items.extend(self.terminals_of(conn_id).iter().map(|t| t.entity_id()).zip(self.render_terminal_tabs(conn_id, line, &labels, cx)));
        items.extend(self.schemas_of(conn_id).iter().map(|t| t.entity_id()).zip(self.render_schema_tabs(conn_id, line, &labels, cx)));
        items.extend(self.edits_of(conn_id).iter().map(|t| t.entity_id()).zip(self.render_edit_tabs(conn_id, line, &labels, cx)));
        let tabs = bar_order::in_order(items, self.bar_order.get(&conn_id).map(Vec::as_slice).unwrap_or_default());
        // Each bar tab can be dragged to another place (board tabs-reorder,
        // option B): the one in hand is dimmed, and the tab the gap opens
        // before is set one gap further on (the gap itself is drawn over the
        // strip, see `drag_overlays`); after the last tab, the last one has
        // the room after it.
        let drag = self.tab_drag_shown(cx);
        let gap = drag.to.and_then(|to| bar_order::gap_before(drag.from, to, bar.len()));
        let gap_width = px(drag.width());
        let last = bar.len().saturating_sub(1);
        let tabs: Vec<Tab> = tabs
            .into_iter()
            .zip(bar.iter())
            .enumerate()
            .map(|(ix, (tab, bar_tab))| {
                let id = bar_tab.entity_id();
                let (icon, kind) = Self::ghost_mark(bar_tab, cx);
                let title = labels.get(&id).cloned().unwrap_or_default();
                DraggedTab::new(id, conn_id, title, icon, kind)
                    .carried_by(tab)
                    .when(drag.id == Some(id), |t| t.opacity(0.4))
                    .when(gap == Some(Some(ix)), |t| t.ml(gap_width))
                    .when(gap == Some(None) && ix == last, |t| t.mr(gap_width))
            })
            .collect();
        let scratch_front = !covered && conn.scratch.is_some() && conn.other_front.is_none() && conn.front == 0;
        // The strip scrolls: the plan says so (the names don't fit even
        // shortened), or the layout does (the plan's estimate was short).
        let overflows = row.scrolls || self.query_tabs_scroll.max_offset().x > px(0.);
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
            // Named, so it is in the accessibility tree: the kit gives the
            // tab itself the id of its position (0, as the first numbered
            // tab has), so this wrapper is how it is addressed. A group, not
            // a label: it holds an interactive tab, which a label's subtree
            // would flatten. Its name says which connection's scratch it is.
            let name = format!("Scratch tab, {}", titles.first().map(|t| t.as_ref()).unwrap_or_default());
            div()
                .id("scratch-tab")
                .test_support()
                .role(gpui_kit::Role::Group)
                .aria_label(name)
                .relative()
                .flex_none()
                .h_full()
                .child(tab.large().selected(scratch_front).on_click(move |_, window, cx| {
                    _ = ws.update(cx, |this, cx| this.select_query_tab(0, window, cx));
                }))
                // A tab dragged over it is refused, and the tree says so
                // (board tabs-reorder: the scratch tab is pinned first).
                .when(drag.refused, |d| d.child(TabDropMark::refused("tab-drop-refused", "The scratch tab takes no drop")))
        });
        // Phase 21: "+" opens a query tab; its ▾ offers every kind (Terminal,
        // Query, Table or view…), each with its key. A gap after the last
        // tab (board PL; build 9 had it tight against it).
        let new_buttons = h_flex()
            // Right after the last tab, no margin of its own: the tab's end
            // (its close slot, the kit's 4px gap) is already the gap.
            .child(
                IconButton::in_title_bar("new-tab", AppIcon::Add, "New query tab")
                    .shortcut(Box::new(NewTab), None)
                    .on_click(self.listener_for(ShellCommand::NewTab, cx)),
            )
            // The ▾ lies 4 px into the "+"'s own padding, the same as the
            // run buttons' ▾ (IconButton's narrow part): the two glyphs sit
            // 4 px apart, not 8.
            .child(div().flex_none().ml(rems(-4. / 15.)).child(self.new_tab_menu_button(cx)));
        // Always the bar's suffix, never inside the scrolling list: the strip
        // is as wide as its tabs, so with room the buttons still follow the
        // last tab, and with none they stay in sight (inside the list the
        // scroll clipped them).
        let commands = h_flex().flex_none().child(new_buttons);
        TabBar::new(ElementId::Name(format!("documents-{}", conn_id).into()))
            // Large tabs: 36px in the 38px bar (decision 9).
            .large()
            // May shrink below its tabs: a flex item's automatic minimum is
            // its min-content, and the kit's scrolling list inside still
            // counts every tab there, so without this the bar kept its
            // whole width and drew past the strip, under the bar's end.
            .min_w_0()
            .track_scroll(&self.query_tabs_scroll)
            // No kit gutter after the last tab: the "+" follows it at once.
            .last_empty_space(div().w_0())
            .when_some(pinned_scratch, |bar, scratch| bar.prefix(scratch))
            .when_some(bar_selected, |bar, ix| bar.selected_index(ix))
            .on_click(cx.listener(move |this, ix: &usize, window, cx| {
                // Found again on the click, in the same bar order.
                if let Some(tab) = this.bar_tabs(conn_id).get(*ix).cloned() {
                    this.select_bar_tab(&tab, window, cx);
                }
            }))
            .children(tabs)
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

    /// The row's one plan over `bar` (every kind of tab after the pinned
    /// scratch tab, `scratch`: whether there is one): what each tab's label
    /// shows and whether the strip scrolls, from the strip's `room`, less
    /// the pinned scratch tab and the "+ ▾" buttons, which are not the
    /// tabs'. Names are measured as they are drawn.
    fn plan_row(
        &self,
        bar: &[BarTab],
        front: Option<usize>,
        scratch: bool,
        room: Pixels,
        window: &Window,
        cx: &App,
    ) -> tab_widths::RowPlan {
        let rem = window.rem_size();
        // A tab behind carries the room for its ✕, more after a state mark;
        // in front the ✕ is in the flow instead, so `front_extra` gives that
        // room back.
        let spec = |title: SharedString, marked: bool, besides: Pixels, front: Pixels| {
            let (mark, room) = if marked { (rem * QUERY_TAB_MARK_REMS, jnana_ui::TAB_CLOSE_ROOM_MARKED) } else { (px(0.), jnana_ui::TAB_CLOSE_ROOM) };
            TabSpec { title, chrome: rem * QUERY_TAB_CHROME_REMS + besides + mark + room, front_extra: front - room }
        };
        let conn = self.conns.active_id();
        let pinned_to = |id: EntityId| conn.is_some_and(|conn| jnana_connections::pool_ui::tab_pin(id, conn, cx).is_some());
        let specs: Vec<TabSpec> = bar
            .iter()
            .map(|tab| match tab {
                BarTab::Query(q) => {
                    let id = q.entity_id();
                    let t = q.read(cx);
                    let marked = t.is_running() || pinned_to(id) || t.is_unsaved(cx) || self.unseen.contains(&id);
                    spec(t.title(), marked, px(0.), rem * QUERY_TAB_MENU_REMS)
                }
                BarTab::Terminal(t) => {
                    // An agent's terminal also carries the bot after its icon;
                    // in front it has its menu's chevron, as a query tab.
                    let read = t.read(cx);
                    let bot = if read.agent().is_some() { rem * QUERY_TAB_AGENT_REMS } else { px(0.) };
                    let marked = read.is_running() || read.txn(cx).is_some();
                    spec(self.terminal_bar_title(t, cx), marked, bot, rem * QUERY_TAB_MENU_REMS)
                }
                // A schema tab has no menu of its own: its ✕ alone.
                BarTab::Schema(t) => spec(t.read(cx).title(), false, px(0.), rem * QUERY_TAB_CLOSE_REMS),
                BarTab::Edit(t) => spec(t.read(cx).title(), false, px(0.), rem * QUERY_TAB_CLOSE_REMS),
            })
            .collect();
        let pinned = if scratch { rem * QUERY_TAB_SCRATCH_REMS } else { px(0.) };
        let limits = Limits {
            room: room - pinned - rem * QUERY_TAB_BAR_RESERVED_REMS,
            min_tab: rem * QUERY_TAB_MIN_REMS,
            front_cap: rem * QUERY_TAB_FRONT_MAX_REMS,
        };
        tab_widths::plan(&specs, front, &limits, &label_width(window, cx))
    }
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
    let closable_others = here.and_then(|id| ws.read(cx).conns.get(id)).is_some_and(|t| t.queries.iter().any(|q| *q != tab))
        || here.is_some_and(|id| !ws.read(cx).schemas_of(id).is_empty() || !ws.read(cx).edits_of(id).is_empty());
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
    let renames = ws.read(cx).can_rename(&tab, cx);
    let menu = menu.item(command("Rename…", ShellCommand::RenameTab).action(Box::new(RenameTab)).disabled(!renames)).item(second);
    let menu = if tab.read(cx).is_table_tab() {
        let a_table = tab.read(cx).table_target().zip(here).is_some_and(|(t, id)| ws.read(cx).is_a_table(id, t.schema(), t.name(), cx));
        let menu = menu.item(command("Show schema", ShellCommand::ShowSchema).icon(AppIcon::SchemaMap));
        // None for a view: a view is a query.
        if a_table { menu.item(command("Edit schema", ShellCommand::EditSchema).icon(AppIcon::Write)) } else { menu }
    } else {
        menu
    };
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
    // One place along the bar, by menu rather than by drag (board
    // tabs-reorder); off at the bar's ends and for the scratch tab.
    let (can_left, can_right) = if scratch { (false, false) } else { ws.read(cx).front_tab_can_move() };
    menu.item(command("Copy SQL", ShellCommand::CopySql))
        .item(command("Move left", ShellCommand::MoveTabLeft).action(Box::new(jnana_ui::actions::MoveTabLeft)).disabled(!can_left))
        .item(command("Move right", ShellCommand::MoveTabRight).action(Box::new(jnana_ui::actions::MoveTabRight)).disabled(!can_right))
        .separator()
        .item(command("Close other tabs", ShellCommand::CloseOtherTabs).disabled(!closable_others))
        .item(command("Close tab", ShellCommand::CloseTab).action(Box::new(CloseTab)).disabled(scratch))
}

/// The icon and kind of a table tab on `target`: a view's or materialized
/// view's own where the catalog knows it is one, else a table's.
pub(super) fn table_mark(connection: Uuid, target: &TableTarget, cx: &App) -> (AppIcon, jnana_ui::TabKind) {
    let object = SchemaCatalog::global(cx).read(cx).snapshot(connection).and_then(|s| s.find(target.schema(), target.name()).map(|o| o.kind));
    object.map_or((AppIcon::Table, jnana_ui::TabKind::Table), |kind| (AppIcon::for_object(kind), jnana_ui::TabKind::for_object(kind)))
}

/// What a query or table tab wears in the bar: the scratch file's mark, its
/// table's or view's, its file's, else a query's.
pub(crate) fn query_tab_mark(connection: Uuid, tab: &jnana_query::QueryTab, scratch: bool, cx: &App) -> (AppIcon, jnana_ui::TabKind) {
    if scratch {
        (AppIcon::Scratch, jnana_ui::TabKind::Scratch)
    } else if let Some(target) = tab.home_target() {
        table_mark(connection, target, cx)
    } else if tab.file_path().is_some() {
        (AppIcon::Scripts, jnana_ui::TabKind::File)
    } else {
        (AppIcon::Query, jnana_ui::TabKind::Query)
    }
}

/// A tab's close button: always on the tab in front, in its flow right after
/// the title. On the others it shows only while hovered, at the very end of
/// the tab (on the bar's colour `cover`), and covers neither the title nor
/// its state mark (`marked`): the tab keeps the little room that takes,
/// hovered or not, so that nothing moves under the pointer.
pub(super) fn tab_close(group: SharedString, selected: bool, marked: bool, cover: gpui_kit::Hsla, button: Button) -> impl IntoElement {
    let button = jnana_ui::tab_close_button(button, AppIcon::Close);
    if selected {
        return div().flex_none().child(button).pr_1();
    }
    let room = if marked { jnana_ui::TAB_CLOSE_ROOM_MARKED } else { jnana_ui::TAB_CLOSE_ROOM };
    // As narrow as its glyph, reaching over the tab's side border.
    let close = div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(-jnana_ui::TAB_BORDER)
        .flex()
        .items_center()
        .bg(cover)
        // Clear, never `invisible()`: an element with no visibility takes no
        // press, a screen reader's included.
        .opacity(0.)
        .group_hover(group, |style| style.opacity(1.))
        .child(button.w(jnana_ui::TAB_CLOSE_ICON));
    div().flex_none().relative().w(room).h(jnana_ui::TAB_HEIGHT).child(close)
}
