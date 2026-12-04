//! The window shell: connection tabs in the title bar, the sidebar slot, each
//! connection's query tabs, and the status bar. Everything under the query
//! tab bar belongs to the tab in front: its path bar (with Run, Explain and
//! Cancel), its editor and output, and the inspector at the right edge, which
//! shows the table of the front table tab (or of the last one used). Feature
//! behavior stays in the feature crates; this view only routes commands to
//! them.

mod connection;
mod files;
mod restore_ui;
mod sessions_ui;

use gpui_kit::base::TestSupportExt as _;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _, TitleBar, WindowExt as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    dialog::DialogFooter,
    h_flex,
    input::{Input, InputEvent, InputState, Search},
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
    resizable::{h_resizable, resizable_panel},
    status_bar::StatusBar,
    tab::{Tab, TabBar},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, ElementId, Entity, EntityId, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_connections::{ConnStatus, Connections, ConnectionsEvent, SessionNotice, SessionKey};
use jnana_ui::status::{ConnState, StatusMark};
use jnana_db::fmt;
use jnana_ui::actions::{
    CancelRun, CloseTab, CloseWindow, DockOutput, ExplainAnalyze, ExplainStatement, FormatSql, MaximizeOutput,
    NavigateBack, NavigateForward, NewConnection, NewTab, NextConnectionTab, NextQueryTab, OpenPalette, OpenPreferences,
    PrevConnectionTab, PrevQueryTab, QUERY_CONTEXT, RenameTab, RunScript, RunStatement, ShowHistory, ToggleActivity,
    ToggleDetails, ToggleOutput, ToggleSidebar, OpenScriptFile, RefreshSidebar, SaveAll, SaveScript, SaveScriptAs,
    ShowDatabaseView, ShowScriptsView, Quit,
};
use jnana_ui::{AppIcon, AppPrefs, PaneLayout, Shortcut};
use uuid::Uuid;

use jnana_explorer::{Explorer, ExplorerEvent, Inspector, InspectorEvent};
use jnana_query::{OutputKind, QueryTab, QueryTabEvent, TableTarget};

use crate::scripts::{self, ScriptsView, ScriptsViewEvent};

use crate::conn_tabs::ConnTabs;
use crate::nav::NavHistory;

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
    /// Shows or hides the inspector at the window's right edge (⌘I).
    ToggleDetails,
    /// Hides the output panel down to its tab row, or shows it (⇧⌘J).
    ToggleOutput,
    /// Gives the output panel the whole tab, or gives the editor back (⇧⌘M).
    MaximizeOutput,
    /// Docks the output panel beside the editor or under it (⇧⌘\).
    DockOutput,
    /// The query tab visited before (or after) this one, on any connection.
    NavigateBack,
    NavigateForward,
    /// Lays out the SQL of the tab in front (⇧⌘F).
    FormatSql,
    ToggleWordWrap,
    /// Opens the editor's find bar (⌘F in the editor).
    Find,
    /// Names the query tab in front (F2).
    RenameTab,
    DuplicateTab,
    CopySql,
    /// Closes every query tab of the connection in front but the front one.
    CloseOtherTabs,
    /// The connection tab before (after) the front one, wrapping (⌘[ / ⌘]).
    PrevConnectionTab,
    NextConnectionTab,
    /// The query tab before (after) the front one, wrapping (⌘⇧[ / ⌘⇧]).
    PrevQueryTab,
    NextQueryTab,
    /// Shows the sidebar's Database (⌘⇧D) or Scripts (⌘⇧E) view.
    ShowDatabaseView,
    ShowScriptsView,
    /// Reloads the sidebar view in front (⌘R, F5).
    RefreshSidebar,
    /// Opens .sql files into tabs (⌘O).
    OpenScriptFile,
    /// Saves the front tab (⌘S), or under a new name (⌘⇧S).
    SaveScript,
    SaveScriptAs,
    /// Writes every pending edit of the front connection's tabs (⌘⌥S).
    SaveAll,
}

/// The view the sidebar shows: the schema tree or the connection's scripts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarView {
    #[default]
    Database,
    Scripts,
}

/// The outcome of a save shown in the status bar for a few seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SaveStatus {
    pub saved: usize,
    pub failed: usize,
    /// The first tab whose save failed: the message links to it.
    pub failed_tab: Option<EntityId>,
    pub error: String,
    /// The connection whose tabs Save all saved.
    pub connection: Option<String>,
}

impl SaveStatus {
    fn failed(failed: usize, connection: Option<String>, tab: Option<EntityId>, error: String) -> Self {
        Self { saved: 0, failed, failed_tab: tab, error, connection }
    }

    /// "Saved 3 files in nfs-prod", or "Couldn’t save 1 file".
    pub fn message(&self) -> String {
        let files = |n: usize| format!("{n} file{}", if n == 1 { "" } else { "s" });
        if self.failed > 0 {
            return format!("Couldn’t save {}", files(self.failed));
        }
        match &self.connection {
            Some(name) if !name.is_empty() => format!("Saved {} in {name}", files(self.saved)),
            _ => format!("Saved {}", files(self.saved)),
        }
    }
}

/// Connection tabs never get wider than this (room for a name, its role and
/// the Uncommitted pill); a short name keeps its own width.
const CONN_TAB_MAX_REMS: f32 = 20.;
/// Below this width per tab the strip scrolls and offers its overflow menu.
const CONN_TAB_MIN_REMS: f32 = 8.;
/// Title-bar width that is not for tabs: the macOS window buttons, the "+"
/// and some empty bar left to drag the window by.
const TITLE_BAR_RESERVED_REMS: f32 = 18.;

/// Query-tab row width that is not for tabs: the "+" after them and the
/// inspector and Preferences buttons at the end.
const QUERY_TAB_BAR_RESERVED_REMS: f32 = 6.;
/// A query tab's width besides its label: mark, padding, close button.
const QUERY_TAB_CHROME_REMS: f32 = 4.25;
/// The tab in front also shows its menu chevron.
const QUERY_TAB_MENU_REMS: f32 = 1.35;
/// Tabs behind the front one shrink no further than this (about 96px);
/// below it the row scrolls.
const QUERY_TAB_MIN_REMS: f32 = 6.4;
/// The tab in front keeps its whole title up to this width (about 300px).
const QUERY_TAB_FRONT_MAX_REMS: f32 = 20.;

pub struct Workspace {
    focus_handle: FocusHandle,
    explorer: Entity<Explorer>,
    /// The sidebar's Scripts view: the front connection's script folders.
    scripts_view: Entity<ScriptsView>,
    /// Which view the sidebar shows; each keeps its own filter, scroll and
    /// expanded nodes.
    sidebar_view: SidebarView,
    /// The last save's outcome in the status bar, and the timer that clears it.
    save_status: Option<SaveStatus>,
    save_status_clear: Option<gpui_kit::Task<()>>,
    /// Scrolls the query-tab strip so the tab in front is never hidden
    /// under the toolbar when tabs overflow.
    query_tabs_scroll: gpui_kit::ScrollHandle,
    /// Details of one table or view, at the window's right edge.
    inspector: Entity<Inspector>,
    /// Open connections, each with its own query tabs.
    conns: ConnTabs<Entity<QueryTab>>,
    show_sidebar: bool,
    show_inspector: bool,
    /// The query tabs visited, for Back and Forward.
    nav: NavHistory<EntityId>,
    /// Query tabs whose run finished while they were not in front; each
    /// carries a dot (and so does its connection's tab) until it is seen.
    unseen: HashSet<EntityId>,
    /// The table tab last in front on each connection: with a regular tab in
    /// front, the inspector and the sidebar keep showing its table.
    last_table_tab: HashMap<Uuid, EntityId>,
    /// The schema under the pointer in the location row's schema menu, so the
    /// menu's note shows the statement that choice would run.
    schema_hover: Rc<std::cell::RefCell<Option<SharedString>>>,
    rename_subscription: Option<Subscription>,
    cursor: (usize, usize),
    /// The connection tab last right-clicked, for its context menu.
    menu_target: Rc<Cell<Option<Uuid>>>,
    /// Each connection's state and how long it has lasted, for the tabs,
    /// the sidebar header and the status bar.
    sessions: crate::session::SessionWatch,
    /// The settings each open connection's session was opened with, to
    /// notice an edit that needs a reconnect.
    applied: HashMap<Uuid, String>,
    /// Open connections edited since their session opened ("Reconnect to
    /// apply"), and those whose notice bar was dismissed.
    apply_pending: HashSet<Uuid>,
    apply_dismissed: HashSet<Uuid>,
    /// Connections restored at launch that have not been connected yet:
    /// their tabs hold their runs.
    held: HashSet<Uuid>,
    /// The connections restored at launch, in tab order (the Restore card
    /// lists them).
    restored: Vec<Uuid>,
    /// While restoring, nothing is written back.
    restoring: bool,
    /// The Restore card's "Connect nfs-prod" has the default focus.
    restore_focus: FocusHandle,
    restore_focus_first: Rc<Cell<bool>>,
    /// The first-run start view (the connection dialog's), made on first use.
    start_view: Option<gpui_kit::AnyView>,
    /// The query tab that last started a run on each connection: session
    /// notices go to it (else to the connection's front tab).
    last_ran: HashMap<SessionKey, gpui_kit::WeakEntity<QueryTab>>,
    /// The session list (from the status bar) is open for this connection.
    session_list: Option<Uuid>,
    /// "Share with another tab…" is open for this session.
    share_from: Option<SessionKey>,
    _subscriptions: Vec<Subscription>,
    query_subscriptions: HashMap<EntityId, Subscription>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let explorer = cx.new(|cx| Explorer::new(window, cx));
        let inspector = cx.new(|cx| Inspector::new(window, cx));
        let scripts_view = cx.new(|cx| ScriptsView::new(window, cx));
        let connections = Connections::global(cx);
        let subscriptions = vec![
            cx.subscribe_in(&scripts_view, window, |this, _, event: &ScriptsViewEvent, window, cx| match event {
                ScriptsViewEvent::OpenFile(path) => {
                    if let Some(connection) = this.conns.active_id() {
                        this.open_script(connection, path, window, cx);
                    }
                }
                // Tabs on any connection showing the renamed file follow it.
                ScriptsViewEvent::Renamed { from, to } => {
                    let tabs = this.all_query_tabs();
                    scripts::follow_rename(&tabs, from, to, cx);
                    this.sync_scripts(cx);
                }
                // A trashed file's tabs stay open with their text, unsaved.
                ScriptsViewEvent::Trashed(path) => {
                    let tabs = this.all_query_tabs();
                    scripts::detach_trashed(&tabs, path, cx);
                    this.sync_scripts(cx);
                }
            }),
            cx.subscribe_in(&explorer, window, |this, _, event: &ExplorerEvent, window, cx| match event {
                ExplorerEvent::OpenQuery { connection, sql, run } => {
                    this.open_sql_on(*connection, sql.clone(), *run, window, cx)
                }
                ExplorerEvent::OpenTable { connection, schema, name } => {
                    this.open_table_tab(*connection, schema.clone(), name.clone(), window, cx)
                }
                ExplorerEvent::ShowDetails { connection, schema, name } => {
                    let (connection, schema, name) = (*connection, schema.clone(), name.clone());
                    this.inspector.update(cx, |inspector, cx| inspector.show(connection, schema, name, cx));
                    this.set_inspector_visible(true, cx);
                }
            }),
            cx.subscribe_in(&inspector, window, |this, _, event: &InspectorEvent, window, cx| match event {
                InspectorEvent::OpenSql { connection, sql } => this.open_sql_on(*connection, sql.clone(), false, window, cx),
                InspectorEvent::Close => this.set_inspector_visible(false, cx),
                InspectorEvent::GoToTab => this.go_to_last_table_tab(window, cx),
                InspectorEvent::InsertText(text) => {
                    if let Some(tab) = this.active_tab().cloned() {
                        tab.update(cx, |tab, cx| tab.insert_at_cursor(text, window, cx));
                    }
                }
            }),
            cx.subscribe_in(&connections, window, |this, _, event: &ConnectionsEvent, window, cx| {
                match event {
                    // Made active elsewhere (the connection dialog's Save and
                    // connect): bring its tab forward, opening one if needed.
                    ConnectionsEvent::ActiveChanged(Some(id)) if this.conns.active_id() != Some(*id) => {
                        this.open_connection(*id, window, cx);
                    }
                    ConnectionsEvent::StatusChanged(_) => {
                        let _ = this.refresh_sessions(cx);
                        this.check_applied(cx);
                    }
                    ConnectionsEvent::SessionNotice(key, notice) => this.route_session_notice(*key, notice, cx),
                    ConnectionsEvent::ProfilesChanged => {
                        this.check_applied(cx);
                        let known: HashSet<Uuid> =
                            Connections::global(cx).read(cx).profiles().iter().map(|p| p.id).collect();
                        let removed = this.conns.retain(|id| known.contains(&id));
                        if !removed.is_empty() {
                            for tab in removed {
                                this.drop_queries(&tab.queries, cx);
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
        let layout = PaneLayout::global(cx);
        let (show_sidebar, show_inspector) = (layout.is_sidebar_visible(), layout.is_inspector_visible());
        let mut this = Self {
            focus_handle: cx.focus_handle(),
            explorer,
            scripts_view,
            sidebar_view: SidebarView::default(),
            save_status: None,
            save_status_clear: None,
            query_tabs_scroll: gpui_kit::ScrollHandle::new(),
            inspector,
            conns: ConnTabs::default(),
            show_sidebar,
            show_inspector,
            nav: NavHistory::default(),
            unseen: HashSet::new(),
            last_table_tab: HashMap::new(),
            schema_hover: Rc::default(),
            rename_subscription: None,
            cursor: (1, 1),
            menu_target: Rc::default(),
            sessions: Default::default(),
            applied: HashMap::new(),
            apply_pending: HashSet::new(),
            apply_dismissed: HashSet::new(),
            held: HashSet::new(),
            restored: Vec::new(),
            restoring: true,
            restore_focus: cx.focus_handle(),
            restore_focus_first: Rc::new(Cell::new(true)),
            start_view: None,
            last_ran: HashMap::new(),
            session_list: None,
            share_from: None,
            _subscriptions: subscriptions,
            query_subscriptions: HashMap::new(),
        };
        // What was open comes back, without connecting by itself.
        this.restore_on_launch(window, cx);
        this.restoring = false;
        this
    }

    /// Re-reads the state of every open connection (and the one in front).
    fn refresh_sessions(&mut self, cx: &mut Context<Self>) -> bool {
        let mut ids = self.open_connections();
        ids.extend(Connections::global(cx).read(cx).active());
        let connections = Connections::global(cx);
        let mut changed = false;
        for id in ids {
            changed |= self.sessions.refresh(id, connections.read(cx));
            // Connected some other way (the sidebar, a run): its restored tabs run again.
            if self.held.contains(&id) && self.connection_state(id, cx) == ConnState::Connected {
                self.release_held(id, cx);
            }
        }
        changed
    }

    /// What a session said happened to it (Jnana reconnected it after a
    /// loss, or could not) goes to that session's tab that last ran, else
    /// its front-most attached tab, else the connection's front tab.
    fn route_session_notice(&mut self, key: SessionKey, notice: &SessionNotice, cx: &mut Context<Self>) {
        let Some(conn) = self.conns.get(key.connection) else { return };
        let attached = Connections::global(cx).read(cx).tabs_of(key);
        // The tab that last ran on the session, while it is still on it.
        let last = self
            .last_ran
            .get(&key)
            .and_then(|tab| tab.upgrade())
            .filter(|tab| conn.queries.contains(tab) && attached.contains(&tab.entity_id()));
        let front_attached = || {
            conn.front_query()
                .filter(|t| attached.contains(&t.entity_id()))
                .cloned()
                .or_else(|| conn.queries.iter().find(|t| attached.contains(&t.entity_id())).cloned())
        };
        let Some(tab) = last.or_else(front_attached).or_else(|| conn.front_query().cloned()) else { return };
        tab.update(cx, |tab, cx| tab.apply_session_notice(notice, cx));
    }

    /// The connection's state now, as every surface shows it.
    pub fn connection_state(&self, id: Uuid, cx: &App) -> ConnState {
        crate::session::state_of(Connections::global(cx).read(cx), id)
    }

    fn active_tab(&self) -> Option<&Entity<QueryTab>> {
        self.conns.front_query()
    }

    /// The query tab in front, if any.
    pub fn front_query(&self) -> Option<Entity<QueryTab>> {
        self.active_tab().cloned()
    }

    /// The connection whose tab is in front, if any.
    pub fn front_connection(&self) -> Option<Uuid> {
        self.conns.active_id()
    }

    /// Every query tab of every open connection.
    pub fn all_query_tabs(&self) -> Vec<Entity<QueryTab>> {
        self.conns.tabs().iter().flat_map(|c| c.queries.iter().cloned()).collect()
    }

    /// The query tabs of the connection in front, in tab order.
    pub fn query_tabs(&self) -> Vec<Entity<QueryTab>> {
        self.conns.active().map(|c| c.queries.clone()).unwrap_or_default()
    }

    /// Whether the inspector pane is shown (⌘I).
    pub fn is_inspector_visible(&self) -> bool {
        self.show_inspector
    }

    /// The sidebar's schema tree.
    pub fn explorer(&self) -> &Entity<Explorer> {
        &self.explorer
    }

    /// The sidebar's Scripts view.
    pub fn scripts_view(&self) -> &Entity<ScriptsView> {
        &self.scripts_view
    }

    /// The view the sidebar shows.
    pub fn sidebar_view(&self) -> SidebarView {
        self.sidebar_view
    }

    /// Whether the sidebar is shown (⌘B).
    pub fn is_sidebar_visible(&self) -> bool {
        self.show_sidebar
    }

    /// The inspector at the right edge of the query tab area.
    pub fn inspector(&self) -> &Entity<Inspector> {
        &self.inspector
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
        // Brought forward by the user: it connects, restored tabs included.
        self.release_held(id, cx);
        Connections::global(cx).update(cx, |c, cx| c.set_active(id, cx));
        self.focus_front(window, cx);
        self.persist_session(cx);
        cx.notify();
    }

    fn select_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.conns.activate(id) {
            self.release_held(id, cx);
            Connections::global(cx).update(cx, |c, cx| c.set_active(id, cx));
            self.persist_session(cx);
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
        // A transaction open: Commit, Roll back or Cancel first.
        if connection::has_open_transaction(id, cx) {
            let this = cx.entity().downgrade();
            // Once per session with a transaction, in id order.
            let keys = connection::sessions_with_transaction(id, cx);
            jnana_query::txn::guard_each(keys, jnana_query::txn::GuardReason::CloseConnection, window, cx, move |window, cx| {
                _ = this.update(cx, |this, cx| this.close_connection(id, window, cx));
            });
            return;
        }
        let connections = Connections::global(cx).read(cx);
        let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
        let Some(description) = close_warning(&running, false) else {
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
        self.drop_queries(&tab.queries, cx);
        self.held.remove(&id);
        self.applied.remove(&id);
        self.apply_pending.remove(&id);
        self.sessions.forget(id);
        jnana_query::txn::Transactions::ensure(cx).update(cx, |t, cx| t.forget_connection(id, cx));
        Connections::global(cx).update(cx, |c, cx| c.disconnect(id, cx));
        self.restored.retain(|r| *r != id);
        self.sync_active(window, cx);
        self.persist_session(cx);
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
        self.add_tab(connection, tab, window, cx);
    }

    /// Brings the table tab of `schema.name` on `connection` to the front,
    /// opening one (which runs its table query) when there is none; a table
    /// has at most one table tab per connection.
    pub fn open_table_tab(
        &mut self,
        connection: Uuid,
        schema: SharedString,
        name: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if Connections::global(cx).read(cx).profile(connection).is_none() {
            return;
        }
        let target = TableTarget::new(schema, name);
        let existing = self.conns.get(connection).and_then(|c| {
            c.queries.iter().find(|q| q.read(cx).table_target() == Some(&target)).cloned()
        });
        if let Some(tab) = existing {
            self.conns.show_query(&tab);
            Connections::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
            self.sync_open_tables(cx);
            self.focus_front(window, cx);
            cx.notify();
            return;
        }
        self.conns.open(connection);
        Connections::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
        let tab = cx.new(|cx| QueryTab::new_table(connection, target, window, cx));
        self.add_tab(connection, tab, window, cx);
    }

    /// Brings the table tab the inspector's details come from to the front.
    fn go_to_last_table_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.conns.active_id().and_then(|id| self.last_table_tab_of(id)) else { return };
        if self.conns.show_query(&tab) {
            self.focus_front(window, cx);
            cx.notify();
        }
    }

    /// The table tab last in front on `connection`, while it is still open there.
    fn last_table_tab_of(&self, connection: Uuid) -> Option<Entity<QueryTab>> {
        let id = *self.last_table_tab.get(&connection)?;
        self.conns.get(connection)?.queries.iter().find(|q| q.entity_id() == id).cloned()
    }

    /// Points the inspector and the sidebar at the table of the tab in
    /// front: a table tab's own table, else (a regular tab) the table of the
    /// last table tab used on the connection, which the inspector names.
    fn sync_table_context(&mut self, cx: &mut Context<Self>) {
        let Some(connection) = self.conns.active_id() else {
            self.explorer.update(cx, |explorer, cx| explorer.reveal_table(None, cx));
            self.sync_scripts(cx);
            return;
        };
        let front = self.active_tab().cloned();
        let own = front.as_ref().and_then(|tab| tab.read(cx).table_target().cloned().map(|t| (tab.entity_id(), t)));
        let (target, from_tab) = match own {
            Some((id, target)) => {
                self.last_table_tab.insert(connection, id);
                (Some(target), None)
            }
            None => match self.last_table_tab_of(connection) {
                Some(tab) => {
                    let tab = tab.read(cx);
                    (tab.table_target().cloned(), Some(tab.title()))
                }
                None => (None, None),
            },
        };
        let object = target.map(|t| (connection, t.schema().clone(), t.name().clone()));
        if let Some(object) = object.clone() {
            self.inspector.update(cx, |inspector, cx| inspector.present(object, from_tab, cx));
        } else {
            self.inspector.update(cx, |inspector, cx| inspector.set_from_tab(None, cx));
        }
        self.explorer.update(cx, |explorer, cx| explorer.reveal_table(object, cx));
        self.sync_scripts(cx);
    }

    /// Points the Scripts view at the connection in front and selects the
    /// front tab's file; a table tab without one gets the muted note.
    fn sync_scripts(&mut self, cx: &mut Context<Self>) {
        let connection = self.conns.active_id();
        let front = self.active_tab().cloned();
        let file = front.as_ref().and_then(|tab| scripts::tab_file(tab, cx));
        let note = match (&front, &file) {
            (Some(tab), None) => tab.read(cx).table_target().map(|t| t.name().clone()),
            _ => None,
        };
        let open: Vec<std::path::PathBuf> = self
            .conns
            .active()
            .map(|c| c.queries.iter().filter_map(|q| scripts::tab_file(q, cx)).collect())
            .unwrap_or_default();
        let dirty: Vec<std::path::PathBuf> = self
            .conns
            .active()
            .map(|c| {
                c.queries.iter().filter(|q| scripts::is_unsaved(q, cx)).filter_map(|q| scripts::tab_file(q, cx)).collect()
            })
            .unwrap_or_default();
        self.scripts_view.update(cx, |view, cx| {
            view.set_connection(connection, cx);
            view.reveal(file.as_deref(), cx);
            view.set_no_file_note(note, cx);
            view.set_open_files(open, dirty, cx);
        });
    }

    /// Shows `view` in the sidebar, showing the sidebar when it is hidden.
    fn show_sidebar_view(&mut self, view: SidebarView, cx: &mut Context<Self>) {
        self.sidebar_view = view;
        if !self.show_sidebar {
            self.set_sidebar_visible(true, cx);
        }
        cx.notify();
    }

    /// A rail button: shows its view, or hides the sidebar when that view
    /// is already showing.
    fn rail_click(&mut self, view: SidebarView, cx: &mut Context<Self>) {
        if self.show_sidebar && self.sidebar_view == view {
            self.set_sidebar_visible(false, cx);
        } else {
            self.show_sidebar_view(view, cx);
        }
    }

    fn set_sidebar_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.show_sidebar = visible;
        PaneLayout::update(cx, |layout| layout.set_sidebar_visible(visible));
        cx.notify();
    }

    /// ⌘R, F5, the header's refresh: reloads the view in front.
    fn refresh_sidebar(&mut self, cx: &mut Context<Self>) {
        match self.sidebar_view {
            SidebarView::Database => self.explorer.update(cx, |explorer, cx| explorer.refresh(cx)),
            SidebarView::Scripts => self.scripts_view.update(cx, |view, cx| view.refresh(cx)),
        }
    }

    /// Puts a new query tab in front on `connection`.
    fn add_tab(&mut self, connection: Uuid, tab: Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.conns.add_query(connection, tab.clone()) {
            return;
        }
        let subscription = cx.subscribe(&tab, |this, tab, event: &QueryTabEvent, cx| {
            if let QueryTabEvent::CursorMoved { line, col } = event
                && this.active_tab() == Some(&tab)
            {
                this.cursor = (*line, *col);
            }
            if matches!(event, QueryTabEvent::FileChanged | QueryTabEvent::SaveStateChanged) {
                this.sync_scripts(cx);
            }
            // A first save, Save as or a rename: the next launch reopens the
            // file under its new name, even after a crash.
            if matches!(event, QueryTabEvent::FileChanged) {
                this.persist_session(cx);
            }
            if matches!(event, QueryTabEvent::TitleChanged) {
                this.sync_open_tables(cx);
                // A first save names the tab after its new file.
                if this.active_tab() == Some(&tab) {
                    this.sync_scripts(cx);
                }
            }
            // Session notices go to the tab that last ran on its connection.
            if matches!(event, QueryTabEvent::RunningChanged)
                && tab.read(cx).is_running()
                && let Some(key) = tab.read(cx).session_key_or_first(cx)
            {
                this.last_ran.insert(key, tab.downgrade());
            }
            // A run that finished out of sight marks its tab until it is seen.
            if matches!(event, QueryTabEvent::RunningChanged)
                && !tab.read(cx).is_running()
                && this.active_tab() != Some(&tab)
            {
                this.unseen.insert(tab.entity_id());
            }
            cx.notify();
        });
        self.query_subscriptions.insert(tab.entity_id(), subscription);
        self.persist_session(cx);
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

    fn drop_queries(&mut self, queries: &[Entity<QueryTab>], cx: &mut Context<Self>) {
        // Their runs are cancelled now (then drain), whoever still holds
        // the tab entity.
        for q in queries {
            q.update(cx, |t, cx| t.leave_run(cx));
        }
        // Their sessions: the last tab out closes one (not S1).
        let ids: Vec<gpui_kit::EntityId> = queries.iter().map(|q| q.entity_id()).collect();
        Connections::global(cx).update(cx, |c, cx| {
            for id in ids {
                c.detach(id, cx);
            }
        });
        for q in queries {
            self.last_table_tab.retain(|_, id| *id != q.entity_id());
            self.query_subscriptions.remove(&q.entity_id());
            self.nav.remove(q.entity_id());
            self.unseen.remove(&q.entity_id());
            self.last_ran.retain(|_, tab| tab.entity_id() != q.entity_id());
        }
    }

    fn close_query_tab(&mut self, tab: &Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(removed) = self.conns.remove_query(tab) {
            self.drop_queries(&[removed], cx);
            self.persist_session(cx);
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
                if let Some(front) = self.conns.active().map(|c| c.front) {
                    self.query_tabs_scroll.scroll_to_item(front);
                }
                // Now in front: seen, and the latest place Back returns from.
                self.unseen.remove(&tab.entity_id());
                self.nav.visit(tab.entity_id());
                let p = tab.read(cx).editor().read(cx).cursor_position();
                self.cursor = (p.line as usize + 1, p.character as usize + 1);
                tab.focus_handle(cx).focus(window, cx);
            }
            None => {
                self.cursor = (1, 1);
                self.focus_handle.focus(window, cx);
            }
        }
        self.sync_table_context(cx);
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
                    self.request_close_query_tab(&tab, window, cx);
                }
            }
            ShellCommand::CloseConnection => {
                if let Some(id) = self.conns.active_id() {
                    self.request_close_connection(id, window, cx);
                }
            }
            ShellCommand::NewConnection => crate::dialogs::new_connection(window, cx),
            ShellCommand::Preferences => crate::preferences::open_preferences(window, cx),
            ShellCommand::ToggleSidebar => self.set_sidebar_visible(!self.show_sidebar, cx),
            ShellCommand::ShowDatabaseView => self.show_sidebar_view(SidebarView::Database, cx),
            ShellCommand::ShowScriptsView => self.show_sidebar_view(SidebarView::Scripts, cx),
            ShellCommand::RefreshSidebar => self.refresh_sidebar(cx),
            ShellCommand::OpenScriptFile => self.open_script_dialog(window, cx),
            ShellCommand::SaveScript => self.save_front(false, window, cx),
            ShellCommand::SaveScriptAs => self.save_front(true, window, cx),
            ShellCommand::SaveAll => self.save_all(window, cx),
            ShellCommand::ToggleDetails => self.toggle_inspector(cx),
            ShellCommand::ToggleOutput => self.update_front(cx, |tab, _, cx| tab.toggle_output(cx), window),
            ShellCommand::MaximizeOutput => self.update_front(cx, |tab, _, cx| tab.toggle_maximize_output(cx), window),
            ShellCommand::DockOutput => self.update_front(cx, |tab, window, cx| tab.toggle_dock(window, cx), window),
            ShellCommand::FormatSql => self.update_front(cx, |tab, window, cx| tab.format_sql(window, cx), window),
            ShellCommand::ToggleWordWrap => {
                self.update_front(cx, |tab, window, cx| tab.toggle_word_wrap(window, cx), window)
            }
            ShellCommand::Find => self.update_front(cx, |tab, window, cx| tab.open_find(window, cx), window),
            ShellCommand::NavigateBack => self.navigate(false, window, cx),
            ShellCommand::NavigateForward => self.navigate(true, window, cx),
            ShellCommand::RenameTab => {
                if let Some(tab) = self.active_tab().cloned() {
                    self.rename_tab(tab, window, cx);
                }
            }
            ShellCommand::DuplicateTab => {
                if let Some(tab) = self.active_tab().cloned() {
                    self.duplicate_tab(&tab, window, cx);
                }
            }
            ShellCommand::CopySql => {
                if let Some(tab) = self.active_tab() {
                    cx.write_to_clipboard(ClipboardItem::new_string(tab.read(cx).sql(cx)));
                }
            }
            ShellCommand::CloseOtherTabs => {
                if let Some(tab) = self.active_tab().cloned() {
                    self.close_other_tabs(&tab, window, cx);
                }
            }
            ShellCommand::PrevConnectionTab => self.step_connection_tab(false, window, cx),
            ShellCommand::NextConnectionTab => self.step_connection_tab(true, window, cx),
            ShellCommand::PrevQueryTab => self.step_query_tab(false, window, cx),
            ShellCommand::NextQueryTab => self.step_query_tab(true, window, cx),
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

    /// Brings the connection tab before (or after) the front one forward,
    /// wrapping around at the ends.
    fn step_connection_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let next = crate::conn_tabs::wrap_step(self.conns.active_index(), self.conns.tabs().len(), forward);
        if let Some(id) = next.and_then(|ix| self.conns.tabs().get(ix)).map(|t| t.id) {
            self.select_connection(id, window, cx);
        }
    }

    /// Brings the query tab before (or after) the front one forward, on the
    /// connection in front, wrapping around at the ends.
    fn step_query_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(conn) = self.conns.active() else { return };
        if let Some(ix) = crate::conn_tabs::wrap_step(conn.front, conn.queries.len(), forward) {
            self.select_query_tab(ix, window, cx);
        }
    }

    /// Runs `f` on the query tab in front, if there is one.
    fn update_front(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut QueryTab, &mut Window, &mut Context<QueryTab>),
        window: &mut Window,
    ) {
        if let Some(tab) = self.active_tab().cloned() {
            tab.update(cx, |tab, cx| f(tab, window, cx));
            cx.notify();
        }
    }

    fn set_inspector_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.show_inspector = visible;
        PaneLayout::update(cx, |layout| layout.set_inspector_visible(visible));
        cx.notify();
    }

    /// Shows or hides the inspector (⌘I). Opening it with nothing to show
    /// shows the table selected in the sidebar.
    fn toggle_inspector(&mut self, cx: &mut Context<Self>) {
        let show = !self.show_inspector;
        if show
            && self.inspector.read(cx).object().is_none()
            && let Some((connection, schema, name)) = self.explorer.read(cx).selected_object(cx)
        {
            self.inspector.update(cx, |inspector, cx| inspector.show(connection, schema, name, cx));
        }
        self.set_inspector_visible(show, cx);
    }

    /// Back (or forward) to the query tab visited before (or after), bringing
    /// its connection forward when it is another one.
    fn navigate(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        loop {
            let next = if forward { self.nav.forward() } else { self.nav.back() };
            let Some(id) = next else { return };
            let Some(tab) = self.find_query(id) else { continue };
            if self.conns.show_query(&tab) {
                if let Some(conn) = self.conns.active_id() {
                    Connections::global(cx).update(cx, |c, cx| c.set_active(conn, cx));
                }
                self.sync_open_tables(cx);
                self.focus_front(window, cx);
                cx.notify();
                return;
            }
        }
    }

    fn find_query(&self, id: EntityId) -> Option<Entity<QueryTab>> {
        self.conns.tabs().iter().flat_map(|t| t.queries.iter()).find(|q| q.entity_id() == id).cloned()
    }

    /// Asks for the query tab's new name (F2). A script is named after its
    /// file, so its file is renamed (the Scripts tree follows); a table tab
    /// or a tab without a file gets the name as its title, and an empty name
    /// goes back to the title its SQL gives it.
    pub fn rename_tab(&mut self, tab: Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        if scripts::tab_file(&tab, cx).is_some() && !tab.read(cx).is_table_tab() {
            self.ask_script_name(tab, files::ScriptName::Rename, window, cx);
            return;
        }
        let current = tab.read(cx).title();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(current.clone()));
        input.update(cx, |input, cx| input.select_all(window, cx));
        let apply = {
            let tab = tab.downgrade();
            let input = input.clone();
            move |window: &mut Window, cx: &mut App| {
                let name: SharedString = input.read(cx).value().to_string().into();
                _ = tab.update(cx, |tab, cx| tab.set_custom_title(Some(name), cx));
                window.close_dialog(cx);
            }
        };
        let on_enter = apply.clone();
        self.rename_subscription = Some(cx.subscribe_in(&input, window, move |_, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                on_enter(window, cx);
            }
        }));
        let first = Cell::new(true);
        let width = rems(25.).to_pixels(window.rem_size());
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                input.read(cx).focus_handle(cx).focus(window, cx);
            }
            let apply = apply.clone();
            dialog
                .w(width)
                .title("Rename tab")
                .child(
                    v_flex()
                        .gap_2()
                        .child(Input::new(&input))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("Leave it empty to name the tab after its SQL again."),
                        ),
                )
                .footer(
                    DialogFooter::new()
                        .child(Button::new("rename-cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(
                            Button::new("rename-ok")
                                .primary()
                                .label("Rename")
                                .on_click(move |_, window, cx| apply(window, cx)),
                        ),
                )
        });
    }

    /// Opens a copy of the query tab, with its SQL and name, on the same connection.
    fn duplicate_tab(&mut self, tab: &Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((connection, _)) = self.conns.locate(tab) else { return };
        let (sql, title) = {
            let tab = tab.read(cx);
            (tab.sql(cx), tab.custom_title().cloned())
        };
        self.add_query_tab(connection, sql, false, window, cx);
        if let Some(title) = title
            && let Some(copy) = self.active_tab().cloned()
        {
            copy.update(cx, |copy, cx| copy.set_custom_title(Some(title), cx));
        }
    }

    /// Moves the query tab to another open connection and follows it there.
    /// As the last tab of a session with an open transaction it asks first
    /// (`GuardReason::LeaveSession`); Cancel keeps it there.
    pub fn move_tab(&mut self, tab: &Entity<QueryTab>, to: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if tab.read(cx).connection(cx) != Some(to)
            && let Some(key) = files::leaving_ends_transaction(tab, cx)
        {
            let this = cx.entity().downgrade();
            let tab = tab.clone();
            let reason = jnana_query::txn::GuardReason::LeaveSession { session: key.session.number() };
            jnana_query::txn::guard(key, reason, window, cx, move |window, cx| {
                _ = this.update(cx, |this, cx| this.move_tab_now(&tab, to, window, cx));
            });
            return;
        }
        self.move_tab_now(tab, to, window, cx);
    }

    fn move_tab_now(&mut self, tab: &Entity<QueryTab>, to: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if !self.conns.move_query(tab, to) {
            return;
        }
        tab.update(cx, |tab, cx| tab.set_connection(Some(to), cx));
        self.conns.show_query(tab);
        Connections::global(cx).update(cx, |c, cx| c.set_active(to, cx));
        self.sync_open_tables(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Closes the connection's other tabs. Sessions only they hold, with a
    /// transaction open, are asked about first (once each, in id order);
    /// the kept tab's session is never asked about.
    fn close_other_tabs(&mut self, tab: &Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        let keys = self.sessions_left_by_others(tab, cx);
        if !keys.is_empty() {
            let this = cx.entity().downgrade();
            let tab = tab.clone();
            jnana_query::txn::guard_each(keys, jnana_query::txn::GuardReason::CloseTab, window, cx, move |window, cx| {
                _ = this.update(cx, |this, cx| this.close_other_tabs_now(&tab, window, cx));
            });
            return;
        }
        self.close_other_tabs_now(tab, window, cx);
    }

    /// The sessions with an open transaction whose every tab would close
    /// with "Close others".
    fn sessions_left_by_others(&self, tab: &Entity<QueryTab>, cx: &App) -> Vec<SessionKey> {
        let Some((connection, _)) = self.conns.locate(tab) else { return Vec::new() };
        let Some(conn) = self.conns.get(connection) else { return Vec::new() };
        let connections = Connections::global(cx).read(cx);
        if connections.session_limit(connection) <= 1 {
            return Vec::new();
        }
        let others: Vec<gpui_kit::EntityId> =
            conn.queries.iter().filter(|q| q.entity_id() != tab.entity_id()).map(|q| q.entity_id()).collect();
        let transactions = jnana_query::txn::Transactions::try_global(cx);
        let mut keys: Vec<SessionKey> = connections
            .sessions(connection)
            .into_iter()
            .filter(|v| !v.tabs.is_empty() && v.tabs.iter().all(|t| others.contains(t)))
            .filter(|v| {
                v.state.as_ref().is_some_and(|s| s.txn.is_some())
                    || transactions.as_ref().is_some_and(|tx| tx.read(cx).open(v.key).is_some())
            })
            .map(|v| v.key)
            .collect();
        keys.sort();
        keys
    }

    fn close_other_tabs_now(&mut self, tab: &Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        let removed = self.conns.remove_others(tab);
        if removed.is_empty() {
            return;
        }
        self.drop_queries(&removed, cx);
        self.sync_open_tables(cx);
        self.focus_front(window, cx);
        cx.notify();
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

    /// The title bar: the sidebar toggle and Back / Forward right after the
    /// window controls, as in the Claude desktop app, then the connection tabs
    /// and their "+". The rest of the bar stays empty so it drags the window.
    fn render_title_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let sidebar_label = if self.show_sidebar { "Hide sidebar" } else { "Show sidebar" };
        let controls = h_flex()
            .flex_none()
            .gap_0p5()
            .pr_2()
            .child(
                Button::new("toggle-sidebar")
                    .ghost()
                    .small()
                    .icon(AppIcon::Sidebar)
                    .accessibility_label(sidebar_label)
                    .toggled(self.show_sidebar)
                    .tooltip_with_action(sidebar_label, &ToggleSidebar, None)
                    .on_click(self.listener_for(ShellCommand::ToggleSidebar, cx)),
            )
            .child(
                Button::new("navigate-back")
                    .ghost()
                    .small()
                    .icon(AppIcon::Back)
                    .accessibility_label("Back")
                    .tooltip_with_action("Back to the previous tab", &NavigateBack, None)
                    .disabled(!self.nav.can_go_back())
                    .on_click(self.listener_for(ShellCommand::NavigateBack, cx)),
            )
            .child(
                Button::new("navigate-forward")
                    .ghost()
                    .small()
                    .icon(AppIcon::Forward)
                    .accessibility_label("Forward")
                    .tooltip_with_action("Forward to the next tab", &NavigateForward, None)
                    .disabled(!self.nav.can_go_forward())
                    .on_click(self.listener_for(ShellCommand::NavigateForward, cx)),
            );
        h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .pr_2()
            .child(controls)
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
            state: ConnState,
            uncommitted: bool,
            note: Option<SharedString>,
            /// "3 of 4 sessions", with sessions per tab.
            sessions: Option<SharedString>,
            tip: SharedString,
        }
        let transactions = jnana_query::txn::Transactions::try_global(cx);
        let infos: Vec<TabInfo> = self
            .conns
            .tabs()
            .iter()
            .filter_map(|t| {
                let profile = connections.profile(t.id)?;
                let state = crate::session::state_of(connections, t.id);
                // The tooltip says everything the tab abbreviates, its state last.
                let mut tip = format!("{}\n{} · {}", profile.display_name(), profile.engine.label(), profile.target());
                if let Some(env) = profile.environment {
                    tip.push_str(&format!("\n{}", env.label()));
                }
                let production = profile.environment == Some(jnana_db::Environment::Production);
                let words = if production && state == ConnState::Idle {
                    "Production. Not connected; click to connect".to_string()
                } else {
                    state.tooltip(crate::session::latency_of(connections, t.id))
                };
                tip.push_str(&format!("\n{words}"));
                // Any session of the connection with a pending commit.
                let uncommitted = transactions.as_ref().is_some_and(|tx| {
                    let tx = tx.read(cx);
                    tx.open_sessions(t.id).into_iter().any(|k| tx.pending(k).is_some())
                });
                Some(TabInfo {
                    id: t.id,
                    name: profile.display_name().into(),
                    environment: profile.environment,
                    state,
                    uncommitted,
                    note: self.apply_pending.contains(&t.id).then(|| "Reconnect to apply".into()),
                    sessions: {
                        let limit = connections.session_limit(t.id);
                        let open = connections.sessions(t.id).len();
                        (limit > 1 && open > 0).then(|| sessions_ui::sessions_note(open, limit).into())
                    },
                    tip: tip.into(),
                })
            })
            .collect();

        let theme = cx.theme().clone();
        let active_ix = self.conns.active_index();
        // Connections behind with a run that finished out of sight.
        let unseen: HashSet<Uuid> = self
            .conns
            .tabs()
            .iter()
            .enumerate()
            .filter(|(ix, t)| *ix != active_ix && t.queries.iter().any(|q| self.unseen.contains(&q.entity_id())))
            .map(|(_, t)| t.id)
            .collect();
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
                let down = info.state.is_down();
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
                    // With sessions per tab, how many are open of the limit.
                    .when_some(info.sessions.clone(), |tab, note| {
                        tab.child(
                            div()
                                .id(ElementId::Name(format!("sessions-note-{id}").into()))
                                .test_support()
                                .ml_1p5()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(note),
                        )
                    })
                    // "Reconnect to apply" after the open connection was edited.
                    .when_some(info.note.clone(), |tab, note| {
                        tab.child(div().ml_1p5().text_xs().text_color(theme.muted_foreground).child(note))
                    })
                    // A transaction waits for Commit or Roll back.
                    .when(info.uncommitted, |tab| tab.child(uncommitted_pill(id, cx)))
                    .when(unseen.contains(&id), |tab| tab.child(new_results_dot(ElementId::Name(format!("unseen-{id}").into()), &theme)))
                    // Drawn into the label's leading padding, so the mark sits
                    // close to the name it belongs to.
                    .prefix(
                        div()
                            .id(ElementId::Name(format!("connection-state-{id}").into()))
                            .test_support()
                            .aria_label(SharedString::from(info.state.words()))
                            .pl_2()
                            .mr(rems(-0.375))
                            .child(StatusMark::new(info.state.clone())),
                    )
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
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.request_reconnect(id, window, cx)
                                        })),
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

    /// Explain, then Run file at the path bar's right end; while the file
    /// runs, Run file becomes Cancel (Esc). A single statement runs from the
    /// editor's gutter (⌘↵, ⌘1–⌘9).
    fn render_run_commands(&self, cx: &mut Context<Self>) -> AnyElement {
        let running = self.active_tab().is_some_and(|t| t.read(cx).is_running());
        let running_file = self.active_tab().is_some_and(|t| t.read(cx).is_running_file());
        let can_run = !running
            && self.active_tab().is_some()
            && Connections::global(cx).read(cx).active_connection().is_some();
        // The connection can't stop statements: Cancel is drawn off, and
        // its tooltip says why (approved `CancelUnavailable`).
        let cancel_off = self.active_tab().and_then(|t| {
            let t = t.read(cx);
            let why = t.cancel_unavailable(cx)?;
            let name = t.connection(cx).and_then(|id| Connections::global(cx).read(cx).profile(id).map(|p| p.display_name()))?;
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

    /// The window-level controls at the end of the query-tab row: the
    /// inspector toggle and Preferences.
    fn render_tab_bar_commands(&self, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .flex_none()
            .gap_0p5()
            .px_2()
            .child(
                Button::new("toggle-details")
                    .ghost()
                    .small()
                    .icon(AppIcon::Inspector)
                    .accessibility_label("Table details")
                    .selected(self.show_inspector)
                    .toggled(self.show_inspector)
                    .tooltip_with_action("Table details", &ToggleDetails, None)
                    .on_click(self.listener_for(ShellCommand::ToggleDetails, cx)),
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
    /// Table tabs carry the table mark, regular ones the file mark. The tab
    /// in front keeps its whole title; when the row runs out of room the
    /// others share what is left, down to a minimum width, shortened in the
    /// middle; every tab's tooltip has its whole name.
    fn render_query_tabs(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let commands = self.render_tab_bar_commands(cx);
        let Some(conn) = self.conns.active() else {
            // No connection: nothing to run, but Preferences stays at hand.
            return TabBar::new("documents").suffix(commands).into_any_element();
        };
        let titles: Vec<SharedString> = conn.queries.iter().map(|q| q.read(cx).title()).collect();
        let labels = self.tab_labels(&titles, conn.front, window, cx);
        let tabs: Vec<Tab> = conn
            .queries
            .iter()
            .enumerate()
            .map(|(ix, tab)| {
                let title = titles[ix].clone();
                let label = labels[ix].clone();
                let table = tab.read(cx).table_target().cloned();
                let file = tab.read(cx).file_path().map(jnana_scripts::display_path);
                let tip: SharedString = match (&table, file) {
                    (Some(t), _) => format!("{title}\n{} · table tab", t.schema()).into(),
                    (None, Some(path)) => format!("{title}\n{path}").into(),
                    (None, None) => format!("{title}\nQuery tab").into(),
                };
                let group: SharedString = format!("query-tab-{}", tab.entity_id()).into();
                let running = tab.read(cx).is_running();
                let has_file = tab.read(cx).file_path().is_some();
                // A table tab on a view (or materialized view) carries its mark.
                let table_kind = table.as_ref().and_then(|t| {
                    let schema = Connections::global(cx).read(cx).schema(conn.id)?;
                    schema.find(t.schema(), t.name()).map(|o| o.kind)
                });
                // A save pending or failed, or (Ask mode) text never saved.
                let unsaved = tab.read(cx).is_unsaved(cx);
                let close = tab.clone();
                let front = ix == conn.front;
                let unseen = self.unseen.contains(&tab.entity_id());
                let menu_tab = tab.downgrade();
                let menu_workspace = cx.entity().downgrade();
                let theme = cx.theme().clone();
                // Its session's tag, with sessions per tab, once attached.
                let tag = self.tag_for(tab.entity_id(), cx);
                let tag_id = tab.entity_id().as_u64();
                Tab::new()
                    .group(group.clone())
                    .label(label)
                    .when_some(tag, |t, (n, grouped, title)| {
                        let title: SharedString = title.into();
                        t.child(
                            div()
                                .id(ElementId::Name(format!("session-tag-{tag_id}").into()))
                                .test_support()
                                .aria_label(title.clone())
                                .ml_1p5()
                                .child(sessions_ui::session_tag(n, grouped, false, &theme, cx))
                                .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx)),
                        )
                        // A group's tabs: an inset 2px primary line at the top.
                        .when(grouped, |t| {
                            t.child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(theme.primary))
                        })
                    })
                    .aria_label(title)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .when(unseen, |t| {
                        t.child(new_results_dot(ElementId::Name(format!("unseen-tab-{}", tab.entity_id()).into()), &theme))
                    })
                    .when(unsaved, |t| t.child(unsaved_dot(ElementId::Name(format!("unsaved-tab-{}", tab.entity_id()).into()), &theme)))
                    // A table mark on a table tab, a file mark on a query tab;
                    // a spinner while it runs.
                    .prefix(div().pl_2().mr(rems(-0.375)).map(|this| {
                        if running {
                            this.child(gpui_kit::component::spinner::Spinner::new().xsmall())
                        } else {
                            let icon = if let Some(kind) = table_kind {
                                AppIcon::for_object(kind)
                            } else if table.is_some() {
                                AppIcon::Table
                            } else if has_file {
                                AppIcon::Scripts
                            } else {
                                AppIcon::Query
                            };
                            this.child(Icon::new(icon).xsmall().text_color(cx.theme().muted_foreground))
                        }
                    }))
                    .suffix(
                        h_flex()
                            .items_center()
                            // The tab in front has a menu of its own: rename,
                            // duplicate, move, copy, close others.
                            .when(front, |row| {
                                row.child(
                                    Button::new(("tab-menu", tab.entity_id().as_u64()))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::ChevronDown)
                                        .accessibility_label("Tab menu")
                                        .tooltip("Tab menu")
                                        .dropdown_menu(move |menu, window, cx| {
                                            query_tab_menu(menu, &menu_workspace, &menu_tab, window, cx)
                                        }),
                                )
                            })
                            .child(tab_close(
                                group,
                                front,
                                Button::new(("close-tab", tab.entity_id().as_u64()))
                                    .accessibility_label("Close tab")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.request_close_query_tab(&close, window, cx)
                                    })),
                            )),
                    )
            })
            .collect();
        TabBar::new(ElementId::Name(format!("documents-{}", conn.id).into()))
            .track_scroll(&self.query_tabs_scroll)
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

    /// Each query tab's label: whole titles while they fit the row; else the
    /// tab in front keeps its title (up to a cap) and the others share what
    /// is left down to a minimum width, shortened in the middle so the start
    /// and the end of a long table name stay readable.
    fn tab_labels(&self, titles: &[SharedString], front: usize, window: &Window, cx: &App) -> Vec<SharedString> {
        let rem = window.rem_size();
        let font_id = window.text_system().resolve_font(&gpui_kit::font(cx.theme().font_family.clone()));
        // The kit's tab label size (text_sm).
        let size = rems(0.875).to_pixels(rem);
        let width = |text: &str| {
            text.chars().map(|c| window.text_system().layout_width(font_id, size, c)).fold(px(0.), |a, b| a + b)
        };
        let sidebar = if self.show_sidebar {
            PaneLayout::global(cx).sidebar_width().unwrap_or(rems(16.5).to_pixels(rem))
        } else {
            px(0.)
        };
        // The view rail is always there.
        let room = window.viewport_size().width - sidebar - jnana_ui::RAIL_WIDTH - rem * QUERY_TAB_BAR_RESERVED_REMS;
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

    /// Where the tab in front runs its statements, read like a file path:
    /// connection / database / schema, and a table tab's table, the last
    /// part brightest; the schema opens a menu that switches the session's
    /// schema. The editor's tools (Format SQL, Word wrap, Find), then
    /// Cancel, Explain and Run sit at the row's right end.
    fn render_location(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.active_tab()?.clone();
        let id = tab.read(cx).connection(cx)?;
        let connections = Connections::global(cx).read(cx);
        let profile = connections.profile(id)?;
        let connected = connections.connection(id).is_some();
        let read_only: Option<SharedString> =
            profile.read_only.then(|| format!("{} is read-only: statements that write are refused.", profile.display_name()).into());
        // The tab's own session (S1 until it first runs).
        let key = tab.read(cx).session_key_or_first(cx).unwrap_or(SessionKey::first(id));
        let current = connections.current_schema(key);
        let choices = schema_choices(connections, id, current.as_ref());
        let mut parts: Vec<SharedString> = vec![profile.display_name().into()];
        let database_is_schema = current.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(&profile.database));
        if !profile.database.is_empty() && profile.database != profile.display_name() && !database_is_schema {
            parts.push(profile.database.clone().into());
        }
        let theme = cx.theme().clone();
        let show_schema = connected && (current.is_some() || !choices.is_empty());
        // A table tab's table, schema-qualified when the session is elsewhere.
        let table: Option<SharedString> = tab.read(cx).table_target().map(|t| {
            if show_schema && current.as_ref() == Some(t.schema()) {
                t.name().clone()
            } else {
                format!("{}.{}", t.schema(), t.name()).into()
            }
        });
        let last = parts.len() - 1;
        let mut path = h_flex().flex_1().min_w_0().gap_1().items_center();
        for (ix, part) in parts.into_iter().enumerate() {
            if ix > 0 {
                path = path.child("/");
            }
            let brightest = ix == last && !show_schema && table.is_none();
            path = path.child(div().truncate().when(brightest, |d| d.text_color(theme.foreground)).child(part));
        }
        if show_schema {
            let label: SharedString = current.clone().unwrap_or_else(|| "Schema".into());
            let workspace = cx.entity().downgrade();
            let hover = self.schema_hover.clone();
            path = path.child("/").child(
                Button::new("session-schema")
                    .ghost()
                    .xsmall()
                    .label(label)
                    .dropdown_caret(true)
                    .accessibility_label("Schema for this session")
                    .dropdown_menu(move |menu, window, _| {
                        let menu = menu.min_w(rems(16.25).to_pixels(window.rem_size()));
                        schema_menu(menu, key, current.clone(), &choices, &hover, &workspace)
                    }),
            );
        }
        if let Some(table) = table {
            path = path
                .child("/")
                .child(div().id("path-table").test_support().min_w_0().truncate().text_color(theme.foreground).child(table));
        } else if let Some(file) = scripts::tab_file(&tab, cx) {
            // A script: its file name, the whole path on hover.
            let name: SharedString = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into();
            let full: SharedString = file.display().to_string().into();
            path = path.child("/").child(
                div()
                    .id("path-file")
                    .test_support()
                    .aria_label(name.clone())
                    .min_w_0()
                    .truncate()
                    .text_color(theme.foreground)
                    .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                    .child(name),
            );
        }
        let (wrap, finding) = {
            let tab = tab.read(cx);
            (tab.is_word_wrap(), tab.is_find_open(cx))
        };
        let tools = h_flex()
            .flex_none()
            .gap_0p5()
            .child(
                Button::new("format-sql")
                    .ghost()
                    .xsmall()
                    .icon(AppIcon::Format)
                    .accessibility_label("Format SQL")
                    .tooltip_with_action("Format SQL", &FormatSql, Some(QUERY_CONTEXT))
                    .on_click(self.listener_for(ShellCommand::FormatSql, cx)),
            )
            .child(
                Button::new("word-wrap")
                    .ghost()
                    .xsmall()
                    .icon(AppIcon::WordWrap)
                    .accessibility_label("Word wrap")
                    .selected(wrap)
                    .toggled(wrap)
                    .tooltip(if wrap { "Stop wrapping long lines" } else { "Wrap long lines" })
                    .on_click(self.listener_for(ShellCommand::ToggleWordWrap, cx)),
            )
            .child(
                Button::new("find-in-sql")
                    .ghost()
                    .xsmall()
                    .icon(AppIcon::Find)
                    .accessibility_label("Find")
                    .selected(finding)
                    .tooltip_with_action("Find in SQL", &Search, Some("Input"))
                    .on_click(self.listener_for(ShellCommand::Find, cx)),
            )
            // 1px: the hairline divider between the editor's tools and the run commands.
            .child(div().flex_none().w(px(1.)).h(rems(1.)).mx_1().bg(theme.border))
            .child(self.render_run_commands(cx));
        Some(
            h_flex()
                .flex_none()
                .h(jnana_ui::BAR_HEIGHT)
                .pl_3()
                .pr_1p5()
                .gap_3()
                .items_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .border_b_1()
                .border_color(theme.border)
                .child(path)
                // A quiet word for a read-only connection, the reason on hover.
                .children(read_only.map(|reason| {
                    div()
                        .id("path-read-only")
                        .test_support()
                        .aria_label("Read-only")
                        .flex_none()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Read-only")
                        .tooltip(move |window, cx| Tooltip::new(reason.clone()).build(window, cx))
                }))
                .child(tools)
                .into_any_element(),
        )
    }

    fn render_documents(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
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
        let tabs = self.render_query_tabs(window, cx);
        let Some(_) = self.conns.active() else {
            return v_flex().size_full().min_w_0().child(tabs).child(div().flex_1().min_h_0().child(body)).into_any_element();
        };
        // Under the query tab bar, all of it the front tab's: the path bar,
        // editor and output on the left, the inspector at the right edge
        // (its header in line with the path bar).
        let theme = cx.theme().clone();
        let rem = window.rem_size();
        let layout = PaneLayout::global(cx);
        let inspector_width = layout.inspector_width().unwrap_or(rems(21.25).to_pixels(rem));
        let inspector_min = rems(17.5).to_pixels(rem);
        let inspector_max = rems(37.5).to_pixels(rem);
        let restore_card = self.render_restore_card(window, cx);
        let main = v_flex()
            .relative()
            .size_full()
            .min_w_0()
            .children(self.render_location(cx))
            .children(self.render_apply_notice(cx))
            .child(div().flex_1().min_h_0().child(body))
            .children(restore_card);
        v_flex()
            .size_full()
            .min_w_0()
            .child(tabs)
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("tab-split")
                        // Remember the width the user gives the inspector.
                        .on_resize(|state, _, cx| {
                            if let Some(width) = state.read(cx).sizes().get(1).copied() {
                                PaneLayout::update(cx, |layout| layout.set_inspector_width(width));
                            }
                        })
                        .child(resizable_panel().child(main))
                        .child(
                            resizable_panel()
                                .visible(self.show_inspector)
                                .size(inspector_width)
                                .size_range(inspector_min..inspector_max)
                                .fixed()
                                .child(
                                    v_flex()
                                        .size_full()
                                        .bg(theme.sidebar)
                                        .text_color(theme.sidebar_foreground)
                                        .child(self.inspector.clone()),
                                ),
                        ),
                ),
            )
            .into_any_element()
    }

    /// Saved connections exist but none is open: the main area lists them,
    /// each with its state, environment and engine, then New connection….
    fn render_no_connection(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let saved: Vec<(Uuid, String, jnana_db::Engine, Option<jnana_db::Environment>, ConnState)> = {
            let connections = Connections::global(cx).read(cx);
            connections
                .profiles()
                .iter()
                .map(|p| (p.id, p.display_name(), p.engine, p.environment, crate::session::state_of(connections, p.id)))
                .collect()
        };
        let rows: Vec<AnyElement> = saved
            .into_iter()
            .map(|(id, name, engine, environment, state)| {
                let environment = environment.filter(|e| e.is_marked());
                let env_color = match environment {
                    Some(jnana_db::Environment::Production) => theme.danger,
                    _ => theme.warning,
                };
                Button::new(ElementId::Name(format!("no-connection-open-{id}").into()))
                    .ghost()
                    .w_full()
                    .h(rems(2.125))
                    .justify_start()
                    .accessibility_label(format!("Open {name}"))
                    .child(div().flex_none().w(rems(1.25)).child(StatusMark::new(state)))
                    .child(div().flex_1().min_w_0().truncate().text_left().child(name))
                    .child(
                        div()
                            .flex_none()
                            .w(rems(5.))
                            .text_right()
                            .text_xs()
                            .text_color(env_color)
                            .children(environment.map(|e| e.label())),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(rems(5.5))
                            .text_right()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(engine.label()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.open_connection(id, window, cx)))
                    .into_any_element()
            })
            .collect();
        let new_connection = Button::new("no-connection-new")
            .ghost()
            .w_full()
            .h(rems(2.125))
            .justify_start()
            .child(div().flex_none().w(rems(1.25)).child(Icon::new(AppIcon::Add).xsmall().text_color(theme.muted_foreground)))
            .child(div().flex_1().text_left().child("New connection…"))
            .child(div().text_xs().text_color(theme.muted_foreground).child(Shortcut::new(Box::new(NewConnection), None).plain()))
            .on_click(self.listener_for(ShellCommand::NewConnection, cx));
        div()
            .id("no-connection")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .child(
                v_flex().min_h_full().items_center().justify_center().py_6().child(
                    v_flex()
                        .w(rems(26.25))
                        .gap_3p5()
                        .child(
                            v_flex()
                                .px_3()
                                .gap_1()
                                .child(div().text_lg().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("No connection open"))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(theme.muted_foreground)
                                        .child("Open a saved connection, or add one. Each opens as a tab above."),
                                ),
                        )
                        .child(v_flex().gap_0p5().children(rows).child(new_connection)),
                ),
            )
            .into_any_element()
    }

    /// First run: the connection dialog's start view fills the window.
    fn render_first_run(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = crate::dialogs::start_view(&mut self.start_view, window, cx);
        div().size_full().children(view).into_any_element()
    }

    /// The view rail at the window's left edge: Database and Scripts.
    /// Clicking the view in front again hides the sidebar.
    fn render_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let button = |id: &'static str, icon: AppIcon, label: &'static str, view: SidebarView, action: Box<dyn gpui_kit::Action>| {
            let selected = self.show_sidebar && self.sidebar_view == view;
            Button::new(id)
                .ghost()
                .icon(icon)
                .accessibility_label(label)
                .selected(selected)
                .tooltip_with_action(label, action.as_ref(), None)
                .on_click(cx.listener(move |this, _, _, cx| this.rail_click(view, cx)))
        };
        v_flex()
            .id("sidebar-rail")
            .test_support()
            .flex_none()
            .w(jnana_ui::RAIL_WIDTH)
            .h_full()
            .items_center()
            .gap_1()
            .pt(rems(0.375))
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(button("rail-database", AppIcon::Database, "Database", SidebarView::Database, Box::new(ShowDatabaseView)))
            .child(button("rail-scripts", AppIcon::Scripts, "Scripts", SidebarView::Scripts, Box::new(ShowScriptsView)))
            .into_any_element()
    }

    /// The sidebar panel. The Database view's header (its name, the
    /// connection, Refresh) sits over the schema tree; the Scripts view draws
    /// its own (with Add folder).
    fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        if self.sidebar_view == SidebarView::Scripts {
            return v_flex()
                .size_full()
                .bg(theme.sidebar)
                .text_color(theme.sidebar_foreground)
                .child(self.scripts_view.clone())
                .into_any_element();
        }
        let connection = self.conns.active_id();
        let name: Option<SharedString> = connection
            .and_then(|id| Connections::global(cx).read(cx).profile(id).map(|p| p.display_name().into()));
        let refreshing = self.explorer.read(cx).is_refreshing(cx);
        let state = connection.map(|id| self.connection_state(id, cx));
        let note = state.as_ref().and_then(|s| s.note().map(|n| (n, s.text_color(cx))));
        let down = state.as_ref().is_some_and(|s| s.is_down());
        let fix = match &state {
            Some(ConnState::Failed(error)) => Some(crate::dialogs::fix_section(error)),
            _ => None,
        };
        let header = h_flex()
            .id("sidebar-header")
            .flex_none()
            .h(jnana_ui::BAR_HEIGHT)
            .pl(rems(0.75))
            .pr(rems(0.25))
            .gap_2()
            .justify_between()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .min_w_0()
                    .gap(rems(0.375))
                    .items_baseline()
                    .child(
                        div()
                            .id("sidebar-title")
                            .test_support()
                            .aria_label("Database")
                            .flex_none()
                            .text_sm()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .child("Database"),
                    )
                    .children(name.map(|n| div().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(n)))
                    // The session's state in words, as on the tab and in the status bar.
                    .children(note.map(|(note, color)| {
                        div()
                            .id("sidebar-connection-state")
                            .test_support()
                            .aria_label(note)
                            .flex_none()
                            .text_xs()
                            .text_color(color)
                            .child(note)
                    })),
            )
            // A connect that failed: open the dialog where it is fixed.
            .when_some(connection.zip(fix), |this, (id, section)| {
                this.child(
                    Button::new("sidebar-edit-connection")
                        .ghost()
                        .xsmall()
                        .label(section.command_label())
                        .on_click(move |_, window, cx| crate::dialogs::edit_connection(id, section, window, cx)),
                )
            })
            .when_some(connection.filter(|_| down), |this, id| {
                this.child(
                    Button::new("sidebar-reconnect")
                        .ghost()
                        .xsmall()
                        .label("Reconnect")
                        .text_color(theme.primary)
                        .on_click(cx.listener(move |this, _, window, cx| this.request_reconnect(id, window, cx))),
                )
            })
            .when(connection.is_some() && !down, |this| {
                if refreshing {
                    // A primary arc that spins in the button's place, as drawn.
                    this.child(
                        div()
                            .id("sidebar-refreshing")
                            .test_support()
                            .aria_label("Refreshing")
                            .flex_none()
                            .size(rems(1.5))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                gpui_kit::component::spinner::Spinner::new()
                                    .icon(Icon::new(AppIcon::Refreshing))
                                    .color(theme.primary)
                                    .small(),
                            ),
                    )
                } else {
                    this.child(
                        Button::new("sidebar-refresh")
                            .ghost()
                            .small()
                            .icon(AppIcon::Refresh)
                            .accessibility_label("Refresh")
                            .tooltip_with_action("Refresh", &RefreshSidebar, None)
                            .on_click(self.listener_for(ShellCommand::RefreshSidebar, cx)),
                    )
                }
            });
        v_flex()
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(header)
            .child(div().flex_1().min_h_0().child(self.explorer.clone()))
            .into_any_element()
    }

    /// The last save's outcome: "Saved 3 files in nfs-prod", or a failure
    /// that brings forward the tab that failed.
    fn render_save_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let status = self.save_status.as_ref()?;
        let message = status.message();
        if status.failed == 0 {
            return Some(
                div()
                    .id("save-status")
                    .test_support()
                    .aria_label(SharedString::from(message.clone()))
                    .px_2()
                    .text_xs()
                    .child(message)
                    .into_any_element(),
            );
        }
        let tab = status.failed_tab;
        let tip: SharedString = status.error.clone().into();
        Some(
            Button::new("save-status")
                .ghost()
                .xsmall()
                .accessibility_label(message.clone())
                .icon(Icon::new(AppIcon::Error).text_color(cx.theme().danger))
                .child(div().text_color(cx.theme().danger).child(message))
                .tooltip(tip)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(tab) = tab {
                        this.show_tab(tab, window, cx);
                    }
                }))
                .into_any_element(),
        )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        // Reconnect beside a lost session's state, whichever branch shows it.
        let status_reconnect = |id: Uuid| {
            Button::new("status-reconnect")
                .ghost()
                .xsmall()
                .label("Reconnect")
                .on_click(move |_, _, cx| Connections::global(cx).update(cx, |c, cx| c.reconnect(id, cx)))
        };
        let foreground = cx.theme().foreground;
        let connections = Connections::global(cx).read(cx);
        let muted = cx.theme().muted_foreground;
        let mut bar = StatusBar::new();
        // 11px meta text, as in the mockup's status bar.
        let segment = |text: SharedString| div().px_2().text_xs().child(text);
        let now = std::time::Instant::now();
        // The state's mark and words lead the bar, as on the tab and in the sidebar.
        let state_segment = |id: Uuid, state: ConnState, text: Option<String>, cx: &App| {
            let color = state.text_color(cx);
            let tip: SharedString =
                state.tooltip(crate::session::latency_of(connections, id)).into();
            h_flex()
                .id("status-connection-state")
                .test_support()
                .aria_label(SharedString::from(text.clone().unwrap_or_else(|| state.words().to_string())))
                .px_2()
                .gap_1p5()
                .text_xs()
                .text_color(color)
                .child(StatusMark::new(state))
                .children(text)
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        };
        match connections.active().map(|id| (id, connections.connection(id), connections.status(id))) {
            Some((id, Some(conn), _)) => {
                // The front tab's session (S1 when it is not attached); its
                // details as published, so a reconnect shows its new pid.
                let key = self
                    .active_tab()
                    .and_then(|t| t.read(cx).session_key_or_first(cx))
                    .filter(|k| k.connection == id)
                    .unwrap_or(SessionKey::first(id));
                let info = &connections.server_info(key).cloned().unwrap_or_else(|| conn.info.clone());
                // The front tab's session's link, not the connection's worst.
                let state = crate::session::derive(&connections.status(id), connections.snapshot(key).map(|s| s.link));
                let lost = state == ConnState::Lost;
                let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
                let words = (state != ConnState::Connected).then(|| state.status_text(&name, self.sessions.since(id, now)));
                bar = bar.left(state_segment(id, state, words, cx));
                let full_version: SharedString = info.version.clone().into();
                bar = bar
                    .left(
                        div()
                            .id("server-version")
                            .px_2()
                            .text_xs()
                            .text_color(foreground)
                            .child(short_version(&info.version))
                            .tooltip(move |window, cx| Tooltip::new(full_version.clone()).build(window, cx)),
                    )
                    // As in the approved mockup: plain gaps, no dividers.
                    .left(segment(info.current_database.clone().into()).text_color(muted))
                    .when_some(
                        connections.current_schema(key).filter(|s| s.as_ref() != info.current_database),
                        |bar, schema| bar.left(segment(schema).text_color(muted)),
                    )
                    .left(segment(info.current_user.clone().into()).text_color(muted))
                    .left(segment(session_label(conn.engine(), &info.session_id)).text_color(muted));
                bar = if lost {
                    // A lost session (Manual profiles wait here): Reconnect
                    // right beside its state (approved mockup 3.0d).
                    bar.left(status_reconnect(id))
                } else if connections.txn(key).is_some() {
                    bar.left(
                        h_flex()
                            .px_2()
                            .gap_1()
                            .text_xs()
                            .text_color(cx.theme().warning)
                            .child(Icon::new(AppIcon::Warning).xsmall())
                            .child("Transaction open"),
                    )
                } else {
                    bar.left(segment("Auto-commit".into()).text_color(muted))
                };
                // With sessions per tab: the front tab's session, which opens
                // the session list.
                if connections.session_limit(id) > 1 {
                    let tabs = connections.tabs_of(key).len();
                    let (text, grouped) = session_segment_text(key.session.number(), tabs);
                    let primary = cx.theme().primary;
                    bar = bar.left(
                        div()
                            .id("status-session")
                            .test_support()
                            .aria_label(text.clone())
                            .px_2()
                            .text_xs()
                            .cursor_pointer()
                            .when(grouped, |d| d.text_color(primary).font_weight(gpui_kit::FontWeight::MEDIUM))
                            .when(!grouped, |d| d.text_color(muted))
                            .child(text)
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_session_list(id, cx))),
                    );
                }
                // Known before running: the connection can't stop statements.
                if matches!(connections.capabilities(id).map(|c| &c.cancel), Some(jnana_db::CancelPath::Unavailable(_))) && !lost {
                    bar = bar.left(
                        div().id("status-cancel-unavailable").test_support().px_2().text_xs().text_color(muted).child("Cancel unavailable"),
                    );
                }
            }
            Some((id, None, _)) => {
                let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
                let state = crate::session::state_of(connections, id);
                let text = state.status_text(&name, self.sessions.since(id, now));
                let lost = state == ConnState::Lost;
                bar = bar.left(state_segment(id, state, Some(text), cx)).when(lost, |bar| bar.left(status_reconnect(id)));
            }
            None => bar = bar.left(segment("No connection".into()).text_color(muted)),
        }
        let limit = AppPrefs::global(cx).row_limit();
        if let Some(status) = self.render_save_status(cx) {
            bar = bar.right(status);
        }
        // A tab with statements lists them on ⌘E.
        if self.active_tab().is_some_and(|t| !t.read(cx).sql(cx).trim().is_empty()) {
            bar = bar.right(
                h_flex()
                    .px_2()
                    .gap_1()
                    .text_xs()
                    .text_color(muted)
                    .child("Statements")
                    .child(Shortcut::new(Box::new(jnana_ui::actions::OpenStatements), Some(QUERY_CONTEXT)).plain()),
            );
        }
        // A script whose file holds the tab's text.
        if self.active_tab().is_some_and(|t| t.read(cx).save_state(cx) == Some(jnana_scripts::SaveState::Saved)) {
            bar = bar.right(segment("Saved".into()).text_color(muted));
        }
        bar.right(segment(format!("Ln {}, Col {}", self.cursor.0, self.cursor.1).into()).text_color(muted))
            .right(segment(format!("Limit {} rows", fmt::count(limit as u64)).into()).text_color(muted))
        .into_any_element()
    }
}

/// The Uncommitted pill on a connection tab: warning text on its tint.
fn uncommitted_pill(id: Uuid, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .id(ElementId::Name(format!("uncommitted-{id}").into()))
        .test_support()
        .aria_label("Uncommitted")
        .ml_1p5()
        .flex_none()
        .flex()
        .items_center()
        // 16px tall, 4px corners, as drawn.
        .h(rems(1.0667))
        .px_1p5()
        .rounded(rems(0.2667))
        .text_xs()
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(theme.warning)
        .bg(jnana_ui::tokens::warning_tint(cx))
        .child("Uncommitted")
        .tooltip(|window, cx| {
            Tooltip::new("A transaction in this connection is waiting for Commit or Roll back").build(window, cx)
        })
}

/// What a profile connects with: everything but its name, role and colour,
/// so editing those does not ask for a reconnect.
fn connection_settings(profile: &jnana_db::ConnectionProfile) -> String {
    let mut p = profile.clone();
    p.name.clear();
    p.environment = None;
    p.color = None;
    format!("{p:?}")
}

/// The width each connection tab may take, and whether the strip overflows:
/// tabs share the room up to `max`, and below `min` they stop shrinking and
/// the strip scrolls instead.
fn tab_width(share: Pixels, min: Pixels, max: Pixels) -> (Pixels, bool) {
    if share < min { (min, true) } else { (share.min(max), false) }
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
        let state = crate::session::state_of(connections, id);
        let state = if state == ConnState::Idle { "" } else { state.words() };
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
            .on_click(|_, window, cx| crate::dialogs::new_connection(window, cx)),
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
    let reconnect_ws = workspace.clone();
    menu.when(can_reconnect, |menu| {
        menu.item(PopupMenuItem::new("Reconnect").on_click(move |_, window, cx| {
            _ = reconnect_ws.update(cx, |ws, cx| ws.request_reconnect(id, window, cx));
        }))
    })
    .when(can_disconnect, |menu| {
        let ws = workspace.clone();
        menu.item(PopupMenuItem::new("Disconnect").on_click(move |_, window, cx| {
            _ = ws.update(cx, |ws, cx| ws.request_disconnect(id, window, cx));
        }))
    })
    .separator()
    .item(PopupMenuItem::new("Edit connection…").on_click(move |_, window, cx| {
        crate::dialogs::edit_connection(id, crate::dialogs::EditSection::Connection, window, cx)
    }))
    .item(PopupMenuItem::new("Duplicate connection…").on_click(move |_, window, cx| {
        crate::dialogs::duplicate_connection(id, window, cx)
    }))
    .separator()
    .item(PopupMenuItem::new("Close connection").on_click(move |_, window, cx| {
        _ = ws.update(cx, |ws, cx| ws.request_close_connection(id, window, cx));
    }))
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

/// The schemas of a connection with their object counts, from the shared
/// schema snapshot, in snapshot order; the session's current schema is listed
/// even when it holds no objects yet.
fn schema_choices(connections: &Connections, id: Uuid, current: Option<&SharedString>) -> Vec<(SharedString, usize)> {
    let mut choices = connections.schema_names(id);
    if let Some(current) = current
        && !choices.iter().any(|(name, _)| name == current)
    {
        choices.insert(0, (current.clone(), 0));
    }
    choices
}

fn objects_label(n: usize) -> String {
    format!("{} object{}", fmt::count(n as u64), if n == 1 { "" } else { "s" })
}

/// The location row's schema menu: the session's schemas with their object
/// counts, the current one checked, and the exact statement a switch runs.
fn schema_menu(
    menu: PopupMenu,
    key: SessionKey,
    current: Option<SharedString>,
    choices: &[(SharedString, usize)],
    hover: &Rc<std::cell::RefCell<Option<SharedString>>>,
    workspace: &WeakEntity<Workspace>,
) -> PopupMenu {
    hover.borrow_mut().take();
    let mut menu = menu.label("Schema for this session");
    for (name, count) in choices {
        let is_current = current.as_ref() == Some(name);
        let (row_name, item_name, hover_name) = (name.clone(), name.clone(), name.clone());
        let hover = hover.clone();
        let meta = objects_label(*count);
        let ws = workspace.clone();
        menu = menu.item(
            PopupMenuItem::element(move |_, cx| {
                let hover = hover.clone();
                let hover_name = hover_name.clone();
                h_flex()
                    .id(ElementId::Name(format!("schema-choice-{hover_name}").into()))
                    .w_full()
                    .gap_3()
                    .on_hover(move |hovered, window, _| {
                        let mut slot = hover.borrow_mut();
                        if *hovered {
                            *slot = Some(hover_name.clone());
                        } else if slot.as_ref() == Some(&hover_name) {
                            *slot = None;
                        }
                        window.refresh();
                    })
                    .child(div().flex_1().child(row_name.clone()))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(meta.clone()))
            })
            .checked(is_current)
            .on_click(move |_, window, cx| {
                let name = item_name.clone();
                // On the front tab's own session: a tab without one attaches
                // first, so another tab's session never changes.
                let front = ws.upgrade().and_then(|ws| ws.read(cx).front_query());
                match front {
                    Some(tab) if tab.read(cx).connection(cx) == Some(key.connection) => {
                        tab.update(cx, |tab, cx| tab.set_schema(name, window, cx));
                    }
                    _ => Connections::global(cx).update(cx, |c, cx| c.set_current_schema(key, name, cx)),
                }
                _ = ws.update(cx, |_, cx| cx.notify());
            }),
        );
    }
    // The statement for the schema under the pointer, else for the first one
    // that is not current.
    let fallback = choices.iter().map(|(n, _)| n.clone()).find(|n| current.as_ref() != Some(n));
    let hover = hover.clone();
    menu.separator().item(
        PopupMenuItem::element(move |_, cx| {
            let target = hover.borrow().clone().or_else(|| fallback.clone());
            let sql = target.and_then(|t| Connections::global(cx).read(cx).schema_switch_sql(key, &t));
            let theme = cx.theme();
            // Word by word, so the sentence wraps inside the menu; the
            // statement in the editor's font.
            let words = |text: &str| text.split_whitespace().map(|w| div().child(w.to_string())).collect::<Vec<_>>();
            let note = h_flex().w(rems(15.)).flex_wrap().gap_x_1().text_xs().text_color(theme.muted_foreground);
            match sql {
                Some(sql) => note.children(words("Switching runs")).children(
                    sql.split_whitespace()
                        .map(|w| div().font_family(theme.mono_font_family.clone()).text_color(theme.foreground).child(w.to_string()))
                        .collect::<Vec<_>>(),
                )
                .children(words("on this session.")),
                None => note.children(words("Switching changes the schema of this session only.")),
            }
        })
        .disabled(true),
    )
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
    let siblings = here.and_then(|id| ws.read(cx).conns.get(id)).map(|t| t.queries.len()).unwrap_or(0);
    let others: Vec<(Uuid, String)> = {
        let connections = Connections::global(cx).read(cx);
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
    let menu = menu
        .item(command("Rename…", ShellCommand::RenameTab).action(Box::new(RenameTab)))
        .item(command("Duplicate", ShellCommand::DuplicateTab));
    let menu = if others.is_empty() {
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
        .item(command("Close other tabs", ShellCommand::CloseOtherTabs).disabled(siblings < 2))
        .item(command("Close tab", ShellCommand::CloseTab).action(Box::new(CloseTab)))
}

/// The status bar's session segment: "Session 2 · shared by 2 tabs" for a
/// group (drawn in the primary colour), else "Session 2".
pub(crate) fn session_segment_text(session: u8, tabs: usize) -> (SharedString, bool) {
    if tabs > 1 { (format!("Session {session} · shared by {tabs} tabs").into(), true) } else { (format!("Session {session}").into(), false) }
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

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A focused control that goes away (a closed pane, a hidden editor)
        // takes keyboard focus with it, and no shortcut reaches the app until
        // the next click. Give it back to the tab in front.
        if window.focused(cx).is_none()
            && let Some(tab) = self.active_tab().cloned()
        {
            cx.defer_in(window, move |_, window, cx| tab.focus_handle(cx).focus(window, cx));
        }
        let theme = cx.theme().clone();
        let rem = window.rem_size();
        let layout = PaneLayout::global(cx);
        let sidebar_width = layout.sidebar_width().unwrap_or(rems(16.5).to_pixels(rem));
        let sidebar_min = rems(12.5).to_pixels(rem);
        let sidebar_max = rems(26.25).to_pixels(rem);

        // First run: no saved connections. The start screen is the window:
        // the title bar with Preferences, and the start view.
        if Connections::global(cx).read(cx).profiles().is_empty() {
            let start = self.render_first_run(window, cx);
            return v_flex()
                .id("workspace")
                .key_context("Workspace")
                .track_focus(&self.focus_handle)
                .size_full()
                .bg(theme.background)
                .text_color(theme.foreground)
                .on_action(cx.listener(|this, _: &NewConnection, window, cx| {
                    this.run_command(ShellCommand::NewConnection, window, cx)
                }))
                .on_action(cx.listener(|this, _: &OpenPreferences, window, cx| {
                    this.run_command(ShellCommand::Preferences, window, cx)
                }))
                .on_action(cx.listener(|_, _: &Quit, _, cx| cx.quit()))
                .child(
                    TitleBar::new().child(
                        h_flex().flex_1().h_full().justify_end().pr_2().child(
                            Button::new("first-run-preferences")
                                .ghost()
                                .small()
                                .icon(AppIcon::Preferences)
                                .accessibility_label("Preferences")
                                .tooltip_with_action("Preferences…", &OpenPreferences, None)
                                .on_click(self.listener_for(ShellCommand::Preferences, cx)),
                        ),
                    ),
                )
                .child(div().id("first-run").test_support().flex_1().min_h_0().child(start));
        }
        let title_bar = self.render_title_bar(window, cx);
        let front_is_production = self.conns.active_id().is_some_and(|id| {
            Connections::global(cx).read(cx).profile(id).and_then(|p| p.environment)
                == Some(jnana_db::Environment::Production)
        });
        let documents = self.render_documents(window, cx);
        let status_bar = self.render_status_bar(cx);
        let rail = self.render_rail(cx);
        let sidebar = self.render_sidebar(cx);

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
            .on_action(cx.listener(|this, _: &ToggleDetails, window, cx| {
                this.run_command(ShellCommand::ToggleDetails, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleOutput, window, cx| {
                this.run_command(ShellCommand::ToggleOutput, window, cx)
            }))
            .on_action(cx.listener(|this, _: &MaximizeOutput, window, cx| {
                this.run_command(ShellCommand::MaximizeOutput, window, cx)
            }))
            .on_action(cx.listener(|this, _: &DockOutput, window, cx| this.run_command(ShellCommand::DockOutput, window, cx)))
            .on_action(cx.listener(|this, _: &NavigateBack, window, cx| {
                this.run_command(ShellCommand::NavigateBack, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NavigateForward, window, cx| {
                this.run_command(ShellCommand::NavigateForward, window, cx)
            }))
            .on_action(cx.listener(|this, _: &RenameTab, window, cx| this.run_command(ShellCommand::RenameTab, window, cx)))
            .on_action(cx.listener(|this, _: &PrevConnectionTab, window, cx| {
                this.run_command(ShellCommand::PrevConnectionTab, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NextConnectionTab, window, cx| {
                this.run_command(ShellCommand::NextConnectionTab, window, cx)
            }))
            .on_action(cx.listener(|this, _: &PrevQueryTab, window, cx| this.run_command(ShellCommand::PrevQueryTab, window, cx)))
            .on_action(cx.listener(|this, _: &NextQueryTab, window, cx| this.run_command(ShellCommand::NextQueryTab, window, cx)))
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
            .on_action(cx.listener(|this, _: &ShowDatabaseView, window, cx| {
                this.run_command(ShellCommand::ShowDatabaseView, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowScriptsView, window, cx| {
                this.run_command(ShellCommand::ShowScriptsView, window, cx)
            }))
            .on_action(cx.listener(|this, _: &RefreshSidebar, window, cx| {
                this.run_command(ShellCommand::RefreshSidebar, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenScriptFile, window, cx| {
                this.run_command(ShellCommand::OpenScriptFile, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SaveScript, window, cx| this.run_command(ShellCommand::SaveScript, window, cx)))
            .on_action(cx.listener(|this, _: &SaveScriptAs, window, cx| {
                this.run_command(ShellCommand::SaveScriptAs, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SaveAll, window, cx| this.run_command(ShellCommand::SaveAll, window, cx)))
            // Quit and window close first write every pending edit; a
            // never-saved tab in Ask mode asks, and Cancel stays.
            .on_action(cx.listener(|this, _: &Quit, window, cx| {
                this.flush_before_leaving(window, cx, Box::new(|_, go_on, _, cx| {
                    if go_on {
                        cx.quit();
                    }
                }));
            }))
            .on_action(cx.listener(|this, _: &CloseWindow, window, cx| {
                this.flush_before_leaving(window, cx, Box::new(|_, go_on, window, _| {
                    if go_on {
                        window.remove_window();
                    }
                }));
            }))
            .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, window, cx| this.on_drop_paths(paths, window, cx)))
            .child(TitleBar::new().child(title_bar))
            // A production database in front draws one line across the whole
            // window, the only place the tab bar spends strong colour.
            // 2px: a physical rule, not layout spacing.
            .when(front_is_production, |this| {
                // Drawn over the title bar's own hairline, not under it.
                this.child(div().w_full().h(px(2.)).mt(px(-1.)).flex_none().bg(cx.theme().danger))
            })
            .child(
                h_flex().flex_1().min_h_0().child(rail).child(div().flex_1().min_w_0().h_full().child(
                    h_resizable("workspace-split")
                        // Remember the width the user gives the sidebar.
                        .on_resize(|state, _, cx| {
                            if let Some(width) = state.read(cx).sizes().first().copied() {
                                PaneLayout::update(cx, |layout| layout.set_sidebar_width(width));
                            }
                        })
                        .child(
                            resizable_panel()
                                .visible(self.show_sidebar)
                                .size(sidebar_width)
                                .size_range(sidebar_min..sidebar_max)
                                .fixed()
                                .child(sidebar),
                        )
                        .child(resizable_panel().child(documents)),
                )),
            )
            .child(status_bar)
            .relative()
            .children(self.render_session_overlays(window, cx))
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

    #[test]
    fn object_counts_read_as_words() {
        assert_eq!(objects_label(1), "1 object");
        assert_eq!(objects_label(1200), "1,200 objects");
    }
}
