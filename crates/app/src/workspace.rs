//! The window shell: connection tabs in the title bar, the sidebar slot, each
//! connection's query tabs with the run commands, and the status bar. Feature
//! behavior stays in the feature crates; this view only routes commands to
//! them.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, TitleBar, WindowExt as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    h_flex,
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    resizable::{h_resizable, resizable_panel},
    separator::Separator,
    status_bar::StatusBar,
    tab::{Tab, TabBar},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, ElementId, Entity, EntityId, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_connections::{ConnStatus, Connections, ConnectionsEvent, StatusIndicator, open_connection_dialog};
use jnana_db::fmt;
use jnana_ui::actions::{
    CancelRun, CloseTab, CloseWindow, NewConnection, NewTab, OpenPalette, OpenPreferences, RunScript,
    RunStatement, ShowHistory, ToggleActivity, ToggleSidebar, ExplainAnalyze, ExplainStatement,
};
use jnana_ui::{AppIcon, AppPrefs, Shortcut};
use uuid::Uuid;

use jnana_explorer::{Explorer, ExplorerEvent};
use jnana_query::{OutputKind, QueryTab, QueryTabEvent};

use crate::conn_tabs::ConnTabs;

/// A command the shell can run from a button, a key binding or the palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellCommand {
    RunStatement,
    RunScript,
    NewTab,
    NewConnection,
    Preferences,
    ToggleSidebar,
    ToggleActivity,
    /// Closes the query tab in front (⌘W).
    CloseTab,
    /// Closes the connection tab in front, asking first when work would be lost.
    CloseConnection,
}

/// Connection tabs never get wider than this; a short name keeps its own width.
const CONN_TAB_MAX_REMS: f32 = 15.;
/// Below this width per tab the strip scrolls and offers its overflow menu.
const CONN_TAB_MIN_REMS: f32 = 8.;
/// Title-bar width that is not for tabs: the macOS window buttons, the "+"
/// and some empty bar left to drag the window by.
const TITLE_BAR_RESERVED_REMS: f32 = 12.;

pub struct Workspace {
    focus_handle: FocusHandle,
    explorer: Entity<Explorer>,
    /// Open connections, each with its own query tabs.
    conns: ConnTabs<Entity<QueryTab>>,
    show_sidebar: bool,
    cursor: (usize, usize),
    /// The connection tab last right-clicked, for its context menu.
    menu_target: Rc<Cell<Option<Uuid>>>,
    _subscriptions: Vec<Subscription>,
    query_subscriptions: HashMap<EntityId, Subscription>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let explorer = cx.new(|cx| Explorer::new(window, cx));
        let connections = Connections::global(cx);
        let subscriptions = vec![
            cx.subscribe_in(&explorer, window, |this, _, event: &ExplorerEvent, window, cx| match event {
                ExplorerEvent::OpenQuery { connection, sql, run } => {
                    this.open_sql_on(*connection, sql.clone(), *run, window, cx)
                }
                // v2: the shell mounts the inspector and shows it here.
                ExplorerEvent::ShowDetails { .. } => {}
            }),
            cx.subscribe_in(&connections, window, |this, _, event: &ConnectionsEvent, window, cx| {
                match event {
                    // Made active elsewhere (the connection dialog's Save and
                    // connect): bring its tab forward, opening one if needed.
                    ConnectionsEvent::ActiveChanged(Some(id)) if this.conns.active_id() != Some(*id) => {
                        this.open_connection(*id, window, cx);
                    }
                    ConnectionsEvent::ProfilesChanged => {
                        let known: HashSet<Uuid> =
                            Connections::global(cx).read(cx).profiles().iter().map(|p| p.id).collect();
                        let removed = this.conns.retain(|id| known.contains(&id));
                        if !removed.is_empty() {
                            for tab in removed {
                                this.drop_queries(&tab.queries);
                            }
                            this.sync_active(window, cx);
                        }
                    }
                    _ => {}
                }
                cx.notify();
            }),
            cx.observe_window_appearance(window, |_, window, cx| {
                if AppPrefs::global(cx).prefs().theme == jnana_db::ThemeMode::System {
                    jnana_ui::apply_theme_mode(jnana_db::ThemeMode::System, Some(window), cx);
                }
            }),
        ];
        let mut this = Self {
            focus_handle: cx.focus_handle(),
            explorer,
            conns: ConnTabs::default(),
            show_sidebar: true,
            cursor: (1, 1),
            menu_target: Rc::default(),
            _subscriptions: subscriptions,
            query_subscriptions: HashMap::new(),
        };
        // The connection opened at startup (the first saved one) gets a tab.
        if let Some(id) = Connections::global(cx).read(cx).active() {
            this.open_connection(id, window, cx);
        }
        this
    }

    fn active_tab(&self) -> Option<&Entity<QueryTab>> {
        self.conns.front_query()
    }

    // ----------------------------------------------------------------------
    // Connection tabs
    // ----------------------------------------------------------------------

    /// Brings the connection's tab forward, opening it (with one empty query
    /// tab) and connecting when it is not open yet.
    pub fn open_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if Connections::global(cx).read(cx).profile(id).is_none() {
            return;
        }
        if self.conns.open(id) {
            self.add_query_tab(id, String::new(), false, window, cx);
        }
        Connections::global(cx).update(cx, |c, cx| c.set_active(id, cx));
        self.focus_front(window, cx);
        cx.notify();
    }

    fn select_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.conns.activate(id) {
            Connections::global(cx).update(cx, |c, cx| c.set_active(id, cx));
            self.sync_open_tables(cx);
            self.focus_front(window, cx);
            cx.notify();
        }
    }

    /// Closes a connection tab, first asking when one of its query tabs is
    /// running or its session has a transaction open.
    pub fn request_close_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.conns.get(id) else { return };
        let running: Vec<SharedString> =
            tab.queries.iter().filter(|q| q.read(cx).is_running()).map(|q| q.read(cx).title()).collect();
        let connections = Connections::global(cx).read(cx);
        let in_transaction =
            !connections.is_lost(id) && connections.connection(id).is_some_and(|c| c.in_transaction());
        let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
        let Some(description) = close_warning(&running, in_transaction) else {
            self.close_connection(id, window, cx);
            return;
        };
        let this = cx.entity().downgrade();
        let title: SharedString = format!("Close “{name}”?").into();
        let description: SharedString = description.into();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let this = this.clone();
            dialog
                .confirm()
                .title(title.clone())
                .description(description.clone())
                .ok_text("Close connection")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("Cancel")
                .on_ok(move |_, window, cx| {
                    _ = this.update(cx, |this, cx| this.close_connection(id, window, cx));
                    true
                })
        });
    }

    /// Closes the connection's tab and query tabs and ends its session.
    fn close_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.conns.close(id) else { return };
        self.drop_queries(&tab.queries);
        Connections::global(cx).update(cx, |c, cx| c.disconnect(id, cx));
        self.sync_active(window, cx);
        cx.notify();
    }

    /// Points the global active connection at the tab in front (or at none).
    fn sync_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.conns.active_id();
        Connections::global(cx).update(cx, |c, cx| match next {
            Some(id) => c.set_active(id, cx),
            None => c.clear_active(cx),
        });
        self.focus_front(window, cx);
    }

    // ----------------------------------------------------------------------
    // Query tabs
    // ----------------------------------------------------------------------

    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.conns.active_id() {
            self.add_query_tab(id, String::new(), false, window, cx);
        }
    }

    /// Adds a query tab to the open connection `connection` and puts it in front.
    fn add_query_tab(&mut self, connection: Uuid, sql: String, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        let tab = cx.new(|cx| QueryTab::new(Some(connection), sql, run, window, cx));
        if !self.conns.add_query(connection, tab.clone()) {
            return;
        }
        let subscription = cx.subscribe(&tab, |this, tab, event: &QueryTabEvent, cx| {
            if let QueryTabEvent::CursorMoved { line, col } = event
                && this.active_tab() == Some(&tab)
            {
                this.cursor = (*line, *col);
            }
            if matches!(event, QueryTabEvent::TitleChanged) {
                this.sync_open_tables(cx);
            }
            cx.notify();
        });
        self.query_subscriptions.insert(tab.entity_id(), subscription);
        self.sync_open_tables(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Tells the sidebar which tables the front connection's tabs are about.
    fn sync_open_tables(&mut self, cx: &mut Context<Self>) {
        let names: Vec<String> = self
            .conns
            .active()
            .map(|conn| conn.queries.iter().filter_map(|q| q.read(cx).table(cx)).collect())
            .unwrap_or_default();
        self.explorer.update(cx, |explorer, cx| explorer.set_open_tables(names, cx));
    }

    fn drop_queries(&mut self, queries: &[Entity<QueryTab>]) {
        for q in queries {
            self.query_subscriptions.remove(&q.entity_id());
        }
    }

    fn close_query_tab(&mut self, tab: &Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(removed) = self.conns.remove_query(tab) {
            self.drop_queries(&[removed]);
            self.sync_open_tables(cx);
            self.focus_front(window, cx);
            cx.notify();
        }
    }

    fn select_query_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.conns.select_query(ix) {
            self.focus_front(window, cx);
            cx.notify();
        }
    }

    /// Focuses the query tab in front and shows its cursor in the status bar.
    fn focus_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_tab().cloned() {
            Some(tab) => {
                let p = tab.read(cx).editor().read(cx).cursor_position();
                self.cursor = (p.line as usize + 1, p.character as usize + 1);
                tab.focus_handle(cx).focus(window, cx);
            }
            None => {
                self.cursor = (1, 1);
                self.focus_handle.focus(window, cx);
            }
        }
    }

    /// Runs a shell command; the single owner of what each entry point does.
    pub fn run_command(&mut self, command: ShellCommand, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            ShellCommand::RunStatement => {
                if let Some(tab) = self.active_tab().cloned() {
                    tab.update(cx, |tab, cx| tab.run_statement(window, cx));
                }
            }
            ShellCommand::RunScript => {
                if let Some(tab) = self.active_tab().cloned() {
                    tab.update(cx, |tab, cx| tab.run_script(window, cx));
                }
            }
            ShellCommand::NewTab => self.new_tab(window, cx),
            ShellCommand::CloseTab => {
                if let Some(tab) = self.active_tab().cloned() {
                    self.close_query_tab(&tab, window, cx);
                }
            }
            ShellCommand::CloseConnection => {
                if let Some(id) = self.conns.active_id() {
                    self.request_close_connection(id, window, cx);
                }
            }
            ShellCommand::NewConnection => open_connection_dialog(None, window, cx),
            ShellCommand::Preferences => crate::preferences::open_preferences(window, cx),
            ShellCommand::ToggleSidebar => {
                self.show_sidebar = !self.show_sidebar;
                cx.notify();
            }
            ShellCommand::ToggleActivity => {
                if let Some(tab) = self.active_tab().cloned() {
                    tab.update(cx, |tab, cx| {
                        let next = if tab.output_kind() == OutputKind::Activity {
                            OutputKind::Results
                        } else {
                            OutputKind::Activity
                        };
                        tab.set_output_kind(next, cx);
                    });
                }
            }
        }
    }

    fn cancel_run(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab().cloned() {
            tab.update(cx, |tab, cx| tab.cancel(cx));
        }
    }

    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::palette::open_palette(cx.entity().downgrade(), self.open_connections(), window, cx);
    }

    /// Opens `sql` in a new query tab on `connection`, opening the connection's
    /// tab when it has none, and runs it when `run`. A connection that no
    /// longer exists falls back to the one in front.
    pub fn open_sql_on(&mut self, connection: Uuid, sql: String, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        let connection = if Connections::global(cx).read(cx).profile(connection).is_some() {
            connection
        } else if let Some(id) = self.conns.active_id() {
            id
        } else {
            return;
        };
        self.conns.open(connection);
        Connections::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
        self.add_query_tab(connection, sql, run, window, cx);
    }

    /// Opens `sql` in a new query tab on `connection`, without running it.
    pub fn open_sql_tab(&mut self, connection: Uuid, sql: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_sql_on(connection, sql, false, window, cx);
    }

    /// The open connections, in tab order.
    pub fn open_connections(&self) -> Vec<Uuid> {
        self.conns.tabs().iter().map(|t| t.id).collect()
    }

    fn listener_for(
        &self,
        command: ShellCommand,
        cx: &mut Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _: &ClickEvent, window, cx| this.run_command(command, window, cx))
    }

    /// Sends a query command to the tab in front, as if pressed there.
    pub(crate) fn dispatch_to_tab(&self, action: &dyn gpui_kit::Action, window: &mut Window, cx: &mut App) {
        if let Some(tab) = self.active_tab() {
            let focus = tab.focus_handle(cx);
            focus.focus(window, cx);
            focus.dispatch_action(action, window, cx);
        }
    }

    // ----------------------------------------------------------------------
    // Rendering
    // ----------------------------------------------------------------------

    /// The title bar holds only the connection tabs and their "+"; the rest
    /// of the bar stays empty so it drags the window.
    fn render_title_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .pr_2()
            .child(self.render_connection_tabs(window, cx))
            .into_any_element()
    }

    fn render_connection_tabs(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rem = window.rem_size();
        let count = self.conns.tabs().len().max(1) as f32;
        let room = window.viewport_size().width - rem * TITLE_BAR_RESERVED_REMS;
        let (width, overflow) = tab_width(room / count, rem * CONN_TAB_MIN_REMS, rem * CONN_TAB_MAX_REMS);
        let connections = Connections::global(cx).read(cx);
        struct TabInfo {
            id: Uuid,
            name: SharedString,
            environment: Option<jnana_db::Environment>,
            status: ConnStatus,
            lost: bool,
            tip: SharedString,
        }
        let infos: Vec<TabInfo> = self
            .conns
            .tabs()
            .iter()
            .filter_map(|t| {
                let profile = connections.profile(t.id)?;
                let status = connections.status(t.id);
                let lost = connections.is_lost(t.id) && status != ConnStatus::Connecting;
                let state = state_label(&status, lost);
                // The tooltip says everything the tab abbreviates.
                let mut tip = format!("{}\n{} · {}", profile.display_name(), profile.engine.label(), profile.target());
                if let Some(env) = profile.environment {
                    tip.push_str(&format!("\n{}", env.label()));
                }
                tip.push_str(&format!("\n{}", capitalize(state)));
                if let ConnStatus::Failed(error) = &status {
                    tip.push_str(&format!(": {}", first_line(error)));
                }
                Some(TabInfo {
                    id: t.id,
                    name: profile.display_name().into(),
                    environment: profile.environment,
                    status,
                    lost,
                    tip: tip.into(),
                })
            })
            .collect();

        let theme = cx.theme().clone();
        let active_ix = self.conns.active_index();
        let tabs: Vec<Tab> = infos
            .into_iter()
            .enumerate()
            .map(|(ix, info)| {
                let id = info.id;
                let target = self.menu_target.clone();
                let tip = info.tip.clone();
                // Every tab shows its session's state: a dot when connected,
                // a ring when closed, a spinner while connecting, the error
                // mark when it failed or the server dropped it. A tab that is
                // down offers Reconnect right on the tab.
                let down = info.lost || matches!(info.status, ConnStatus::Idle | ConnStatus::Failed(_));
                let marked = info.environment.filter(|e| e.is_marked());
                let group: SharedString = format!("connection-tab-{id}").into();
                Tab::new()
                    .group(group.clone())
                    .label(info.name.clone())
                    // Production and staging carry their role on the tab itself,
                    // in words and colour, set right after the name.
                    .when_some(marked, |tab, env| {
                        let color = match env {
                            jnana_db::Environment::Production => theme.danger,
                            _ => theme.warning,
                        };
                        tab.child(div().ml_1p5().text_xs().text_color(color).child(env.label()))
                    })
                    // Drawn into the label's leading padding, so the mark sits
                    // close to the name it belongs to.
                    .prefix(div().pl_2().mr(rems(-0.375)).child(StatusIndicator::new(info.status.clone()).lost(info.lost)))
                    .suffix(
                        h_flex()
                            .items_center()
                            .when(down, |this| {
                                this.child(
                                    Button::new(ElementId::Name(format!("reconnect-{id}").into()))
                                        .ghost()
                                        .xsmall()
                                        .icon(AppIcon::Reconnect)
                                        .accessibility_label(format!("Reconnect {}", info.name))
                                        .tooltip("Reconnect")
                                        .on_click(move |_, _, cx| {
                                            Connections::global(cx).update(cx, |c, cx| c.reconnect(id, cx));
                                        }),
                                )
                            })
                            .child(tab_close(
                                group,
                                active_ix == ix,
                                Button::new(ElementId::Name(format!("close-connection-{id}").into()))
                                    .accessibility_label(format!("Close connection {}", info.name))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.request_close_connection(id, window, cx)
                                    })),
                            )),
                    )
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    // Remember which tab the context menu is for; the strip's
                    // menu reads it when it opens.
                    .on_mouse_down(MouseButton::Right, move |_, _, _| target.set(Some(id)))
            })
            .collect();

        let workspace = cx.entity().downgrade();
        let menu_workspace = workspace.clone();
        let menu_target = self.menu_target.clone();
        let clear_target = self.menu_target.clone();
        let add = Button::new("open-connection")
            .ghost()
            .xsmall()
            .icon(AppIcon::Add)
            .accessibility_label("Open connection")
            .tooltip("Open connection")
            .dropdown_menu(move |menu, _, cx| connection_menu(menu, &workspace, cx));

        // The same tab style as the query tabs below: one tab look for the app.
        let bar = TabBar::new("connection-tabs")
            .flex_initial()
            .min_w_0()
            .max_width(width)
            .menu(overflow)
            .when(!self.conns.is_empty(), |bar| bar.selected_index(self.conns.active_index()))
            .on_click(cx.listener(|this, ix: &usize, window, cx| {
                if let Some(id) = this.conns.tabs().get(*ix).map(|t| t.id) {
                    this.select_connection(id, window, cx);
                }
            }))
            .children(tabs)
            .suffix(h_flex().px_1().child(add));

        div()
            .id("connection-strip")
            .flex()
            .flex_initial()
            .min_w_0()
            .h_full()
            .items_center()
            // A right-click outside any tab (on the "+") opens no menu.
            .capture_any_mouse_down(move |event, _, _| {
                if event.button == MouseButton::Right {
                    clear_target.set(None);
                }
            })
            .child(bar)
            .context_menu(move |menu, _, cx| connection_tab_menu(menu, menu_target.get(), &menu_workspace, cx))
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
            .into_any_element()
    }

    /// Run, Explain, Cancel and Preferences, at the end of the query-tab row.
    fn render_query_commands(&self, cx: &mut Context<Self>) -> AnyElement {
        let running = self.active_tab().is_some_and(|t| t.read(cx).is_running());
        let can_run = !running
            && self.active_tab().is_some()
            && Connections::global(cx).read(cx).active_connection().is_some();
        h_flex()
            .flex_none()
            .gap_1()
            .px_2()
            .child(
                Button::new("run")
                    .primary()
                    .small()
                    .icon(AppIcon::Run)
                    .label("Run")
                    .child(
                        // The keys as quiet text, not a key cap on the blue.
                        div()
                            .ml_1()
                            .opacity(0.7)
                            .child(Shortcut::new(Box::new(RunStatement), Some(jnana_ui::actions::QUERY_CONTEXT)).plain()),
                    )
                    .disabled(!can_run)
                    .on_click(self.listener_for(ShellCommand::RunStatement, cx)),
            )
            .child(self.render_explain_button(can_run, cx))
            .child(
                Button::new("cancel-run")
                    .ghost()
                    .small()
                    .icon(AppIcon::Stop)
                    .label("Cancel")
                    .disabled(!running)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_run(cx))),
            )
            .child(
                Button::new("preferences")
                    .ghost()
                    .small()
                    .icon(AppIcon::Preferences)
                    .accessibility_label("Preferences")
                    .tooltip_with_action("Preferences…", &OpenPreferences, None)
                    .on_click(self.listener_for(ShellCommand::Preferences, cx)),
            )
            .into_any_element()
    }

    /// The query tabs of the connection in front, its "+", then the commands.
    fn render_query_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let commands = self.render_query_commands(cx);
        let Some(conn) = self.conns.active() else {
            // No connection: nothing to run, but Preferences stays at hand.
            return TabBar::new("documents").suffix(commands).into_any_element();
        };
        let tabs: Vec<Tab> = conn
            .queries
            .iter()
            .enumerate()
            .map(|(ix, tab)| {
                let title = tab.read(cx).title();
                let group: SharedString = format!("query-tab-{}", tab.entity_id()).into();
                let running = tab.read(cx).is_running();
                let close = tab.clone();
                Tab::new()
                    .group(group.clone())
                    .label(title)
                    // A file mark like an editor's tab; a spinner while it runs.
                    .prefix(div().pl_2().mr(rems(-0.375)).map(|this| {
                        if running {
                            this.child(gpui_kit::component::spinner::Spinner::new().xsmall())
                        } else {
                            this.child(Icon::new(AppIcon::Query).xsmall().text_color(cx.theme().muted_foreground))
                        }
                    }))
                    .suffix(tab_close(
                        group,
                        ix == conn.front,
                        Button::new(("close-tab", tab.entity_id().as_u64()))
                            .accessibility_label("Close tab")
                            .on_click(cx.listener(move |this, _, window, cx| this.close_query_tab(&close, window, cx))),
                    ))
            })
            .collect();
        TabBar::new(ElementId::Name(format!("documents-{}", conn.id).into()))
            .when(!conn.queries.is_empty(), |bar| bar.selected_index(conn.front))
            .on_click(cx.listener(|this, ix: &usize, window, cx| this.select_query_tab(*ix, window, cx)))
            .children(tabs)
            // Right after the last tab, where a new one appears.
            .last_empty_space(
                h_flex().px_1().child(
                    Button::new("new-tab")
                        .ghost()
                        .xsmall()
                        .icon(AppIcon::Add)
                        .accessibility_label("New query tab")
                        .tooltip_with_action("New query tab", &NewTab, None)
                        .on_click(self.listener_for(ShellCommand::NewTab, cx)),
                ),
            )
            .suffix(commands)
            .into_any_element()
    }

    /// Where the tab in front runs its statements, read like a file path:
    /// connection / database, the last part brightest.
    fn render_location(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.active_tab()?;
        let id = tab.read(cx).connection(cx)?;
        let connections = Connections::global(cx).read(cx);
        let profile = connections.profile(id)?;
        let mut parts: Vec<SharedString> = vec![profile.display_name().into()];
        if !profile.database.is_empty() && profile.database != profile.display_name() {
            parts.push(profile.database.clone().into());
        }
        let theme = cx.theme();
        let last = parts.len() - 1;
        let mut row = h_flex()
            .flex_none()
            .h(rems(2.))
            .px_3()
            .gap_1()
            .items_center()
            .text_sm()
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(theme.border);
        for (ix, part) in parts.into_iter().enumerate() {
            if ix > 0 {
                row = row.child("/");
            }
            row = row.child(div().when(ix == last, |d| d.text_color(theme.foreground)).child(part));
        }
        Some(row.into_any_element())
    }

    fn render_documents(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let has_profiles = !Connections::global(cx).read(cx).profiles().is_empty();
        if !has_profiles {
            return self.render_first_run(cx).into_any_element();
        }
        let body: AnyElement = match (self.conns.active(), self.active_tab()) {
            (None, _) => self.render_no_connection(cx),
            (Some(_), Some(tab)) => div().size_full().child(tab.clone()).into_any_element(),
            (Some(_), None) => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(cx.theme().muted_foreground)
                .child("No open query tabs.")
                .child(
                    Button::new("empty-new-tab")
                        .label("New query tab")
                        .on_click(self.listener_for(ShellCommand::NewTab, cx)),
                )
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .min_w_0()
            .child(self.render_query_tabs(cx))
            .children(self.render_location(cx))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    /// Saved connections exist but none is open.
    fn render_no_connection(&self, cx: &mut Context<Self>) -> AnyElement {
        let workspace = cx.entity().downgrade();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(div().text_lg().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("No connection open"))
                    .child(
                        h_flex()
                            .gap_1()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Open a saved connection, or find one with")
                            .child(Shortcut::new(Box::new(OpenPalette), None)),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("empty-open-connection")
                            .primary()
                            .label("Open connection")
                            .dropdown_caret(true)
                            .dropdown_menu(move |menu, _, cx| connection_menu(menu, &workspace, cx)),
                    )
                    .child(
                        Button::new("empty-new-connection")
                            .outline()
                            .label("New connection…")
                            .on_click(self.listener_for(ShellCommand::NewConnection, cx)),
                    ),
            )
            .into_any_element()
    }

    /// First run: the task is writing SQL, so the only call to action is a connection.
    fn render_first_run(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
            // The one place the mark appears: the app introducing itself.
            .child(Icon::new(AppIcon::Brand).size_8().text_color(cx.theme().primary))
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(div().text_lg().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Connect to a database"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("PostgreSQL, MySQL and Oracle. Jnana talks to the server directly."),
                    ),
            )
            .child(
                Button::new("first-connection")
                    .primary()
                    .label("Add connection…")
                    .on_click(self.listener_for(ShellCommand::NewConnection, cx)),
            )
        .into_any_element()
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let foreground = cx.theme().foreground;
        let connections = Connections::global(cx).read(cx);
        let muted = cx.theme().muted_foreground;
        let mut bar = StatusBar::new();
        let segment = |text: SharedString| div().px_2().child(text);
        match connections.active().map(|id| (id, connections.connection(id), connections.status(id))) {
            Some((id, Some(conn), _)) => {
                // The live session, so a reconnect shows its new pid at once.
                let info = &conn.server_info();
                let lost = connections.is_lost(id);
                let full_version: SharedString = info.version.clone().into();
                bar = bar
                    .left(
                        div()
                            .id("server-version")
                            .px_2()
                            .text_color(foreground)
                            .child(short_version(&info.version))
                            .tooltip(move |window, cx| Tooltip::new(full_version.clone()).build(window, cx)),
                    )
                    .left(Separator::vertical())
                    .left(segment(info.current_database.clone().into()).text_color(muted))
                    .left(Separator::vertical())
                    .left(segment(info.current_user.clone().into()).text_color(muted))
                    .left(Separator::vertical())
                    .left(segment(session_label(conn.engine(), &info.session_id)).text_color(muted))
                    .left(Separator::vertical());
                bar = if lost {
                    bar.left(
                        h_flex()
                            .px_2()
                            .gap_1()
                            .text_color(cx.theme().danger)
                            .child(Icon::new(AppIcon::Error).xsmall())
                            .child("Connection lost: reconnect from the sidebar or the connection tab’s menu"),
                    )
                } else if conn.in_transaction() {
                    bar.left(
                        h_flex()
                            .px_2()
                            .gap_1()
                            .text_color(cx.theme().warning)
                            .child(Icon::new(AppIcon::Warning).xsmall())
                            .child("Transaction open"),
                    )
                } else {
                    bar.left(segment("Auto-commit".into()).text_color(muted))
                };
            }
            Some((id, None, status)) => {
                let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
                let text: SharedString = match status {
                    ConnStatus::Connecting => format!("Connecting to {name}…").into(),
                    ConnStatus::Failed(ref e) => format!("Couldn’t connect to {name}: {}", first_line(&e)).into(),
                    _ => format!("{name} is not connected").into(),
                };
                let failed = matches!(status, ConnStatus::Failed(_));
                bar = if failed {
                    bar.left(
                        h_flex()
                            .px_2()
                            .gap_1()
                            .text_color(cx.theme().danger)
                            .child(Icon::new(AppIcon::Error).xsmall())
                            .child(text),
                    )
                } else {
                    bar.left(segment(text))
                };
            }
            None => bar = bar.left(segment("No connection".into()).text_color(muted)),
        }
        let limit = AppPrefs::global(cx).row_limit();
        bar.right(segment(format!("Ln {}, Col {}", self.cursor.0, self.cursor.1).into()).text_color(muted))
            .right(Separator::vertical())
            .right(segment(format!("Limit {} rows", fmt::count(limit as u64)).into()).text_color(muted))
        .into_any_element()
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A connection's state as words ("connection lost", "failed", …).
fn state_label(status: &ConnStatus, lost: bool) -> &'static str {
    match status {
        _ if lost => "connection lost",
        ConnStatus::Idle => "disconnected",
        _ => status.label(),
    }
}

/// The width each connection tab may take, and whether the strip overflows:
/// tabs share the room up to `max`, and below `min` they stop shrinking and
/// the strip scrolls instead.
fn tab_width(share: Pixels, min: Pixels, max: Pixels) -> (Pixels, bool) {
    if share < min { (min, true) } else { (share.min(max), false) }
}

/// Why closing a connection needs a yes, or `None` when nothing would be lost.
fn close_warning(running: &[SharedString], in_transaction: bool) -> Option<String> {
    let running = match running {
        [] => None,
        [title] => Some(format!("“{title}” is still running. Closing the connection ends its session.")),
        many => Some(format!("{} query tabs are still running. Closing the connection ends their session.", many.len())),
    };
    let transaction = in_transaction
        .then_some("A transaction is open. Commit or roll it back first, or close the connection without either.");
    match (running, transaction) {
        (None, None) => None,
        (Some(r), None) => Some(r),
        (None, Some(t)) => Some(t.to_string()),
        (Some(r), Some(t)) => Some(format!("{r} {t}")),
    }
}

/// The "+" menu: saved connections that are not open, then New connection….
fn connection_menu(menu: PopupMenu, workspace: &WeakEntity<Workspace>, cx: &App) -> PopupMenu {
    let Some(ws) = workspace.upgrade() else { return menu };
    let open: HashSet<Uuid> = ws.read(cx).open_connections().into_iter().collect();
    let connections = Connections::global(cx).read(cx);
    let mut menu = menu;
    let mut listed = false;
    for profile in connections.profiles().iter().filter(|p| !open.contains(&p.id)) {
        let id = profile.id;
        // Not open yet, so a closed session needs no word here.
        let status = connections.status(id);
        let state = if status == ConnStatus::Idle { "" } else { state_label(&status, connections.is_lost(id)) };
        // Name the role of production and staging before the tab is even open.
        let mut label = format!("{} — {}", profile.display_name(), profile.engine.label());
        if let Some(env) = profile.environment.filter(|e| e.is_marked()) {
            label.push_str(&format!(" · {}", env.label()));
        }
        if !state.is_empty() {
            label.push_str(&format!(" · {state}"));
        }
        let ws = workspace.clone();
        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
            _ = ws.update(cx, |ws, cx| ws.open_connection(id, window, cx));
        }));
        listed = true;
    }
    if listed {
        menu = menu.separator();
    }
    menu.item(
        PopupMenuItem::new("New connection…")
            .action(Box::new(NewConnection))
            .on_click(|_, window, cx| open_connection_dialog(None, window, cx)),
    )
}

/// The context menu of a connection tab.
fn connection_tab_menu(menu: PopupMenu, id: Option<Uuid>, workspace: &WeakEntity<Workspace>, cx: &App) -> PopupMenu {
    let Some(id) = id else { return menu };
    let connections = Connections::global(cx).read(cx);
    let status = connections.status(id);
    // Reconnect works from any state: it replaces a live session too.
    let can_reconnect = status != ConnStatus::Connecting;
    let can_disconnect = status == ConnStatus::Connected;
    let ws = workspace.clone();
    menu.when(can_reconnect, |menu| {
        menu.item(PopupMenuItem::new("Reconnect").on_click(move |_, _, cx| {
            Connections::global(cx).update(cx, |c, cx| c.reconnect(id, cx));
        }))
    })
    .when(can_disconnect, |menu| {
        menu.item(PopupMenuItem::new("Disconnect").on_click(move |_, _, cx| {
            Connections::global(cx).update(cx, |c, cx| c.disconnect(id, cx));
        }))
    })
    .item(PopupMenuItem::new("Edit connection…").on_click(move |_, window, cx| open_connection_dialog(Some(id), window, cx)))
    .separator()
    .item(PopupMenuItem::new("Close connection").on_click(move |_, window, cx| {
        _ = ws.update(cx, |ws, cx| ws.request_close_connection(id, window, cx));
    }))
}

fn session_label(engine: jnana_db::Engine, session_id: &str) -> SharedString {
    match engine {
        jnana_db::Engine::Oracle => format!("SID {session_id}").into(),
        jnana_db::Engine::MySql => format!("thread {session_id}").into(),
        jnana_db::Engine::Postgres => format!("pid {session_id}").into(),
    }
}

/// "PostgreSQL 16.15 (Ubuntu 16.15-0ubuntu0.24.04.1)" → "PostgreSQL 16.15";
/// the full string stays available in a tooltip.
fn short_version(version: &str) -> String {
    let head = version.split(" (").next().unwrap_or(version);
    let head = head.split(" on ").next().unwrap_or(head);
    head.trim().to_string()
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or_default().to_string()
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let sidebar_default = rems(16.5).to_pixels(window.rem_size());
        let sidebar_min = rems(12.5).to_pixels(window.rem_size());
        let sidebar_max = rems(26.25).to_pixels(window.rem_size());

        let title_bar = self.render_title_bar(window, cx);
        let front_is_production = self.conns.active_id().is_some_and(|id| {
            Connections::global(cx).read(cx).profile(id).and_then(|p| p.environment)
                == Some(jnana_db::Environment::Production)
        });
        let documents = self.render_documents(window, cx);
        let status_bar = self.render_status_bar(cx);

        v_flex()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.run_command(ShellCommand::NewTab, window, cx)))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| this.run_command(ShellCommand::CloseTab, window, cx)))
            .on_action(cx.listener(|this, _: &NewConnection, window, cx| {
                this.run_command(ShellCommand::NewConnection, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenPreferences, window, cx| {
                this.run_command(ShellCommand::Preferences, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| {
                this.run_command(ShellCommand::ToggleSidebar, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleActivity, window, cx| {
                this.run_command(ShellCommand::ToggleActivity, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(window, cx)))
            .on_action(cx.listener(|_, _: &ShowHistory, window, cx| {
                crate::history::open_history(cx.entity().downgrade(), window, cx)
            }))
            .on_action(cx.listener(|this, _: &RunStatement, window, cx| {
                this.run_command(ShellCommand::RunStatement, window, cx)
            }))
            .on_action(cx.listener(|this, _: &RunScript, window, cx| this.run_command(ShellCommand::RunScript, window, cx)))
            .on_action(cx.listener(|this, _: &CancelRun, _, cx| {
                if this.active_tab().is_some_and(|t| t.read(cx).is_running()) {
                    this.cancel_run(cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .child(TitleBar::new().child(title_bar))
            // A production database in front draws one line across the whole
            // window, the only place the tab bar spends strong colour.
            // 2px: a physical rule, not layout spacing.
            .when(front_is_production, |this| {
                // Drawn over the title bar's own hairline, not under it.
                this.child(div().w_full().h(px(2.)).mt(px(-1.)).flex_none().bg(cx.theme().danger))
            })
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("workspace-split")
                        .child(
                            resizable_panel()
                                .visible(self.show_sidebar)
                                .size(sidebar_default)
                                .size_range(sidebar_min..sidebar_max)
                                .fixed()
                                .child(
                                    v_flex()
                                        .size_full()
                                        .bg(theme.sidebar)
                                        .text_color(theme.sidebar_foreground)
                                        .child(self.explorer.clone()),
                                ),
                        )
                        .child(resizable_panel().child(documents)),
                ),
            )
            .child(status_bar)
    }
}

/// A tab's close button: always on the tab in front, on the others only
/// while hovered. The slot keeps its width so labels never shift.
fn tab_close(group: SharedString, selected: bool, button: Button) -> impl IntoElement {
    div()
        .flex_none()
        .pr_1()
        .when(!selected, |this| this.invisible().group_hover(group, |style| style.visible()))
        .child(button.ghost().xsmall().icon(AppIcon::Close))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    #[test]
    fn tabs_share_the_bar_between_their_limits() {
        let (min, max) = (px(128.), px(240.));
        assert_eq!(tab_width(px(400.), min, max), (max, false));
        assert_eq!(tab_width(px(170.), min, max), (px(170.), false));
        assert_eq!(tab_width(px(100.), min, max), (min, true));
    }

    #[test]
    fn closing_asks_only_when_work_would_be_lost() {
        assert_eq!(close_warning(&[], false), None);
        let one = close_warning(&["orders".into()], false).unwrap();
        assert!(one.starts_with("“orders” is still running"), "{one}");
        let many = close_warning(&["a".into(), "b".into()], false).unwrap();
        assert!(many.starts_with("2 query tabs are still running"), "{many}");
        let txn = close_warning(&[], true).unwrap();
        assert!(txn.starts_with("A transaction is open"), "{txn}");
        let both = close_warning(&["a".into()], true).unwrap();
        assert!(both.contains("still running") && both.contains("transaction"), "{both}");
    }
}
