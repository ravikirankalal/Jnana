//! The window shell: title bar, sidebar slot, document tabs and
//! status bar. Feature behavior stays in the feature crates; this view only
//! routes commands to them.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, TitleBar, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    resizable::{h_resizable, resizable_panel},
    separator::Separator,
    status_bar::StatusBar,
    tab::{Tab, TabBar},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, StatefulInteractiveElement as _, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::{ConnStatus, Connections, ConnectionsEvent, StatusIndicator, open_connection_dialog};
use jnana_db::fmt;
use jnana_ui::actions::{
    CancelRun, CloseTab, CloseWindow, NewConnection, NewTab, OpenPalette, OpenPreferences, RunScript,
    RunStatement, ShowHistory, ToggleActivity, ToggleSidebar, ExplainAnalyze, ExplainStatement,
};
use jnana_ui::{AppPrefs, EngineBadge, Shortcut, icon_path};
use uuid::Uuid;

use jnana_explorer::{Explorer, ExplorerEvent};
use jnana_query::{OutputKind, QueryTab, QueryTabEvent};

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
    CloseTab,
}

pub struct Workspace {
    focus_handle: FocusHandle,
    explorer: Entity<Explorer>,
    tabs: Vec<Entity<QueryTab>>,
    active_tab: usize,
    next_tab_number: usize,
    show_sidebar: bool,
    cursor: (usize, usize),
    _subscriptions: Vec<Subscription>,
    tab_subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let explorer = cx.new(|cx| Explorer::new(window, cx));
        let connections = Connections::global(cx);
        let subscriptions = vec![
            cx.subscribe_in(&explorer, window, |this, _, event: &ExplorerEvent, window, cx| match event {
                ExplorerEvent::OpenQuery { connection, sql, run } => {
                    this.open_tab(Some(*connection), sql.clone(), *run, None, window, cx)
                }
            }),
            cx.subscribe_in(&connections, window, |this, _, event: &ConnectionsEvent, window, cx| {
                // The title-bar selector picks the connection of the tab in front.
                if let ConnectionsEvent::ActiveChanged(Some(id)) = event
                    && let Some(tab) = this.active_tab().cloned()
                    && !tab.read(cx).is_running()
                {
                    tab.update(cx, |tab, cx| tab.set_connection(Some(*id), cx));
                }
                if let ConnectionsEvent::ProfilesChanged | ConnectionsEvent::ActiveChanged(_) = event
                    && this.tabs.is_empty()
                    && Connections::global(cx).read(cx).active().is_some()
                {
                    this.new_tab(window, cx);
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
            tabs: Vec::new(),
            active_tab: 0,
            next_tab_number: 1,
            show_sidebar: true,
            cursor: (1, 1),
            _subscriptions: subscriptions,
            tab_subscriptions: Vec::new(),
        };
        if Connections::global(cx).read(cx).active().is_some() {
            this.new_tab(window, cx);
        }
        this
    }

    fn active_tab(&self) -> Option<&Entity<QueryTab>> {
        self.tabs.get(self.active_tab)
    }

    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab(None, String::new(), false, None, window, cx);
    }

    fn open_tab(
        &mut self,
        connection: Option<Uuid>,
        sql: String,
        run: bool,
        _title: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connection = connection.or_else(|| Connections::global(cx).read(cx).active());
        let tab = cx.new(|cx| QueryTab::new(connection, sql, run, window, cx));
        self.next_tab_number += 1;
        self.tab_subscriptions.push(cx.subscribe(&tab, |this, tab, event: &QueryTabEvent, cx| {
            if let QueryTabEvent::CursorMoved { line, col } = event
                && this.active_tab() == Some(&tab)
            {
                this.cursor = (*line, *col);
            }
            cx.notify();
        }));
        self.tabs.push(tab.clone());
        self.active_tab = self.tabs.len() - 1;
        self.cursor = (1, 1);
        tab.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn close_tab_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        self.tabs.remove(ix);
        drop(self.tab_subscriptions.remove(ix));
        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len().saturating_sub(1);
        } else if self.active_tab > ix {
            self.active_tab -= 1;
        }
        match self.active_tab() {
            Some(tab) => tab.focus_handle(cx).focus(window, cx),
            None => self.focus_handle.focus(window, cx),
        }
        cx.notify();
    }

    fn select_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(ix).cloned() {
            self.active_tab = ix;
            // Keep the title bar and status bar on the tab's own connection.
            if let Some(id) = tab.read(cx).connection(cx) {
                Connections::global(cx).update(cx, |c, cx| c.set_active(id, cx));
            }
            tab.focus_handle(cx).focus(window, cx);
            cx.notify();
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
            ShellCommand::CloseTab => self.close_tab_at(self.active_tab, window, cx),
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
        crate::palette::open_palette(cx.entity().downgrade(), window, cx);
    }

    /// Opens `sql` in a new tab on `connection`, without running it.
    pub fn open_sql_tab(&mut self, connection: Uuid, sql: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab(Some(connection), sql, false, None, window, cx);
    }

    /// Opens a new tab with `sql` on the active connection and runs it.
    pub fn open_query(&mut self, sql: String, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab(None, sql, run, None, window, cx);
    }

    fn listener_for(
        &self,
        command: ShellCommand,
        cx: &mut Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _: &ClickEvent, window, cx| this.run_command(command, window, cx))
    }

    // ----------------------------------------------------------------------
    // Rendering
    // ----------------------------------------------------------------------

    fn render_title_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let running = self.active_tab().is_some_and(|t| t.read(cx).is_running());
        let connections = Connections::global(cx).read(cx);
        let can_run = !running && self.active_tab().is_some() && connections.active_connection().is_some();

        h_flex()
            .flex_1()
            .gap_3()
            .pr_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(Icon::empty().path(icon_path("jnana-mark")).text_color(theme.primary))
                    .child(div().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Jnana")),
            )
            .child(self.render_connection_selector(cx))
            .child(div().flex_1())
            .child(
                Button::new("search")
                    .outline()
                    .small()
                    .icon(IconName::Search)
                    .label("Search tables and commands")
                    .child(Shortcut::new(Box::new(OpenPalette), None))
                    .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx))),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("run")
                            .primary()
                            .small()
                            .icon(IconName::Play)
                            .label("Run")
                            .child(Shortcut::new(Box::new(RunStatement), Some(jnana_ui::actions::QUERY_CONTEXT)))
                            .disabled(!can_run)
                            .on_click(self.listener_for(ShellCommand::RunStatement, cx)),
                    )
                    .child(self.render_explain_button(can_run, cx))
                    .child(
                        Button::new("cancel-run")
                            .small()
                            .label("Cancel")
                            .disabled(!running)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_run(cx))),
                    )
                    .child(
                        Button::new("preferences")
                            .ghost()
                            .small()
                            .icon(IconName::Settings)
                            .tooltip_with_action("Preferences…", &OpenPreferences, None)
                            .on_click(self.listener_for(ShellCommand::Preferences, cx)),
                    ),
            )
        .into_any_element()
    }

    /// Sends a query command to the tab in front, as if pressed there.
    pub(crate) fn dispatch_to_tab(&self, action: &dyn gpui_kit::Action, window: &mut Window, cx: &mut App) {
        if let Some(tab) = self.active_tab() {
            let focus = tab.focus_handle(cx);
            focus.focus(window, cx);
            focus.dispatch_action(action, window, cx);
        }
    }

    fn render_explain_button(&self, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let workspace = cx.entity().downgrade();
        Button::new("explain")
            .ghost()
            .small()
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
                .item(PopupMenuItem::new("Explain analyze…").action(Box::new(ExplainAnalyze)).on_click(
                    move |_, window, cx| confirm_explain_analyze(analyze.clone(), window, cx),
                ))
            })
            .into_any_element()
    }

    fn render_connection_selector(&self, cx: &mut Context<Self>) -> AnyElement {
        let connections = Connections::global(cx).read(cx);
        let Some(active) = connections.active().and_then(|id| connections.profile(id)).cloned() else {
            return Button::new("connection-select")
                .ghost()
                .small()
                .label("No connection")
                .on_click(self.listener_for(ShellCommand::NewConnection, cx))
                .into_any_element();
        };
        let status = connections.status(active.id);
        let lost = connections.is_lost(active.id);
        let label = if lost { "connection lost" } else { status.label() };
        Button::new("connection-select")
            .ghost()
            .small()
            .dropdown_caret(true)
            .accessibility_label(format!("Active connection: {}, {}", active.display_name(), active.engine.label()))
            .child(
                h_flex()
                    .gap_2()
                    .child(StatusIndicator::new(status.clone()).lost(lost))
                    .child(div().font_weight(gpui_kit::FontWeight::MEDIUM).child(active.display_name()))
                    .child(EngineBadge::new(active.engine))
                    .when(!label.is_empty() && (lost || status != ConnStatus::Connected), |this| {
                        let color = if lost { cx.theme().danger } else { cx.theme().muted_foreground };
                        this.child(div().text_xs().text_color(color).child(label))
                    }),
            )
            .dropdown_menu(move |mut menu, _, cx| {
                let connections = Connections::global(cx).read(cx);
                let active = connections.active();
                for profile in connections.profiles() {
                    let id = profile.id;
                    let state = if connections.is_lost(id) { "connection lost" } else { connections.status(id).label() };
                    let label = if state.is_empty() {
                        format!("{} — {}", profile.display_name(), profile.engine.label())
                    } else {
                        format!("{} — {} · {}", profile.display_name(), profile.engine.label(), state)
                    };
                    menu = menu.item(PopupMenuItem::new(label).checked(active == Some(id)).on_click(
                        move |_, _, cx| {
                            Connections::global(cx).update(cx, |c, cx| c.set_active(id, cx));
                        },
                    ));
                }
                menu.separator()
                    .item(PopupMenuItem::new("New connection…").on_click(|_, window, cx| {
                        open_connection_dialog(None, window, cx)
                    }))
                    .when_some(active, |menu, id| {
                        let conns = Connections::global(cx).read(cx);
                        let can_reconnect = conns.is_lost(id) || matches!(conns.status(id), ConnStatus::Failed(_));
                        menu.when(can_reconnect, |menu| {
                            menu.item(PopupMenuItem::new("Reconnect").on_click(move |_, _, cx| {
                                Connections::global(cx).update(cx, |c, cx| c.reconnect(id, cx));
                            }))
                        })
                        .item(PopupMenuItem::new("Edit connection…").on_click(move |_, window, cx| {
                            open_connection_dialog(Some(id), window, cx)
                        }))
                    })
            })
            .into_any_element()
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let tabs = self.tabs.iter().enumerate().map(|(ix, tab)| {
            let title = tab.read(cx).title();
            let running = tab.read(cx).is_running();
            Tab::new()
                .label(title)
                .when(running, |t| t.prefix(div().pl_2().child(gpui_kit::component::spinner::Spinner::new().xsmall())))
                .suffix(
                    Button::new(("close-tab", tab.entity_id().as_u64()))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .accessibility_label("Close tab")
                        .on_click(cx.listener(move |this, _, window, cx| this.close_tab_at(ix, window, cx))),
                )
        });
        TabBar::new("documents")
            .selected_index(self.active_tab)
            .on_click(cx.listener(|this, ix: &usize, window, cx| this.select_tab(*ix, window, cx)))
            .children(tabs)
            .suffix(
                h_flex().px_1().child(
                    Button::new("new-tab")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Plus)
                        .tooltip_with_action("New query tab", &NewTab, None)
                        .on_click(self.listener_for(ShellCommand::NewTab, cx)),
                ),
            )
        .into_any_element()
    }

    fn render_documents(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let has_profiles = !Connections::global(cx).read(cx).profiles().is_empty();
        if !has_profiles {
            return self.render_first_run(cx).into_any_element();
        }
        let content: AnyElement = match self.active_tab() {
            Some(tab) => div().size_full().child(tab.clone()).into_any_element(),
            None => v_flex()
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
        let body = content;
        v_flex()
            .size_full()
            .min_w_0()
            .child(self.render_tabs(cx))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    /// First run: the task is writing SQL, so the only call to action is a connection.
    fn render_first_run(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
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
                            .child(Icon::new(IconName::CircleX).xsmall())
                            .child("Connection lost: reconnect from the connection menu"),
                    )
                } else if conn.in_transaction() {
                    bar.left(
                        h_flex()
                            .px_2()
                            .gap_1()
                            .text_color(cx.theme().warning)
                            .child(Icon::new(IconName::CircleAlert).xsmall())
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
                bar = bar.left(segment(text).when(failed, |s| s.text_color(cx.theme().danger)));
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

/// EXPLAIN ANALYZE executes the statement, so ask before an UPDATE runs for real.
fn confirm_explain_analyze(workspace: gpui_kit::WeakEntity<Workspace>, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let workspace = workspace.clone();
        dialog
            .title("Run EXPLAIN ANALYZE?")
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("EXPLAIN ANALYZE executes the statement to measure it. An INSERT, UPDATE or DELETE changes data, and a slow query takes its full time."),
            )
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(Button::new("explain-cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("explain-confirm").primary().label("Explain analyze").on_click(
                        move |_, window, cx| {
                            window.close_dialog(cx);
                            let workspace = workspace.clone();
                            // Let focus return from the dialog before dispatching to the tab.
                            window.defer(cx, move |window, cx| {
                                _ = workspace.update(cx, |ws, cx| ws.dispatch_to_tab(&ExplainAnalyze, window, cx));
                            });
                        },
                    )),
            )
    });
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

        let title_bar = self.render_title_bar(cx);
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
