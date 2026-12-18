//! The window shell: connection tabs in the title bar, the sidebar slot, each
//! connection's query tabs, and the status bar. Everything under the query
//! tab bar belongs to the tab in front: its path bar (with Run, Explain and
//! Cancel), its editor and output, and the inspector at the right edge, which
//! shows the table of the front table tab (or of the last one used). Feature
//! behavior stays in the feature crates; this view only routes commands to
//! them.

mod agent_status_ui;
mod agent_ui;
mod bar_end_ui;
mod bar_order;
mod conn_line;
mod connection;
mod deciding;
mod disconnect_ui;
mod files;
mod header_ui;
mod history_ui;
mod menu_search;
mod merge_ui;
mod pool_ui;
mod reopen_ui;
mod restore_ui;
mod scratch_ui;
mod terminal_ui;
pub(crate) use scratch_ui::append_sql;
pub use deciding::Deciding;

use gpui_kit::base::TestSupportExt as _;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _, TitleBar, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    h_flex,
    input::{Input, InputEvent, InputState, Search},
    kbd::Kbd,
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    resizable::{h_resizable, resizable_panel},
    status_bar::StatusBar,
    tab::{Tab, TabBar},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, ElementId, Entity, EntityId, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_connections::{ConnStatus, ConnectionRegistry, ProfileEvent, ProfileStore, RegistryEvent, SchemaCatalog, SchemaMenu, SessionNotice, SessionKey};
use jnana_ui::status::{ConnAction, ConnState, ConnWord, StatusMark};
use jnana_db::fmt;
use jnana_ui::actions::{
    CancelRun, CloseTab, CloseWindow, DockOutput, ExplainAnalyze, ExplainStatement, FormatSql, MaximizeOutput,
    NavigateBack, NavigateForward, NewConnection, NewTab, NextConnectionTab, NextQueryTab, OpenPalette, OpenPreferences,
    PrevConnectionTab, PrevQueryTab, QUERY_CONTEXT, RenameTab, RunScript, RunStatement, ShowHistory, ShowStatementHistory, ToggleActivity,
    ToggleDetails, ToggleOutput, ToggleSidebar, OpenScriptFile, RefreshSidebar, SaveAll, SaveScript, SaveScriptAs,
    ShowAgentActivity, ShowConnectionsView, ShowDatabaseView, ShowScriptsView, Quit, NewTableTab, OpenSwitcher,
};
use jnana_ui::{AppIcon, AppPrefs, IconButton, PaneLayout, Shortcut};
use uuid::Uuid;

use jnana_explorer::{Explorer, Inspector};
use jnana_ui::intent::{Intent, TabTarget};
use jnana_query::txn;
use jnana_query::{QueryTab, QueryTabEvent, TableTarget};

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
    /// A table tab's table query in a new query tab, not run (phase 22; it
    /// takes Duplicate's place in a table tab's menus).
    OpenAsQuery,
    CopySql,
    /// Closes every query tab of the connection in front but the front one.
    CloseOtherTabs,
    /// The connection before (after) the current one, wrapping (⌃⌘[ / ⌃⌘]).
    PrevConnectionTab,
    NextConnectionTab,
    /// The tab before (after) the front one in the bar, wrapping (⌘⇧[ / ⌘⇧]).
    PrevQueryTab,
    NextQueryTab,
    /// Phase 21: reopens the tab closed last on the current connection (⌘⇧T).
    ReopenClosedTab,
    /// Shows the sidebar's Database (⌘⇧D) or Scripts (⌘⇧E) view.
    ShowDatabaseView,
    ShowScriptsView,
    /// Shows the Agent page of the connection in front, while an agent is
    /// connected or worked there (the palette's "Show agent activity");
    /// nothing otherwise.
    ShowAgentActivity,
    /// Reloads the sidebar view in front (⌘R, F5).
    RefreshSidebar,
    /// Asks for folders of .sql files to add to the connection in front, in
    /// the Scripts view.
    AddFolder,
    /// Opens .sql files into tabs (⌘O).
    OpenScriptFile,
    /// Saves the front tab (⌘S), or under a new name (⌘⇧S).
    SaveScript,
    SaveScriptAs,
    /// Writes every pending edit of the front connection's tabs (⌘⌥S).
    SaveAll,
    /// Opens a terminal tab on the connection in front (⌃`).
    NewTerminal,
    /// Phase 21: a table or view picked in the palette's Tables scope, in
    /// a table tab (⌘⌥T, the "+" menu's Table or view…).
    NewTableTab,
    /// Phase 21: the connection switcher under the connection header.
    OpenSwitcher,
    /// The Mocks window (the boards of crates/mocks), a dev tool: debug
    /// builds with the `mocks` feature; nothing elsewhere.
    ShowMocks,
}

/// The view the sidebar shows: the schema tree or the connection's scripts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarView {
    /// Every connection, in its groups (phase 11f; explorer's page).
    Connections,
    #[default]
    Database,
    Scripts,
    /// The agent's page, while an agent is connected or worked on the
    /// connection in front (phase 9; board AN).
    Agent,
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
    /// Phase 21: a short note of the shell's in the same place ("The
    /// scratch tab stays open."), instead of a save's outcome.
    pub note: Option<String>,
}

impl SaveStatus {
    fn failed(failed: usize, connection: Option<String>, tab: Option<EntityId>, error: String) -> Self {
        Self { saved: 0, failed, failed_tab: tab, error, connection, note: None }
    }

    /// "Saved 3 files in nfs-prod", or "Couldn’t save 1 file".
    pub fn message(&self) -> String {
        if let Some(note) = &self.note {
            return note.clone();
        }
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

/// The "+" menu's terminal item and the empty state's: its name and tooltip.
pub(crate) const NEW_TERMINAL: &str = "New terminal";
/// Title-bar width that is not for tabs (phase 21, one bar): the macOS
/// window buttons, sidebar and back/forward, the pinned scratch tab, the
/// drag room, the tab count, tab list and ⋯ (board PL f2), Table details
/// and the Preferences gear at the right end (canvas 7.13), and the title
/// bar's own padding.
const TITLE_BAR_RESERVED_REMS: f32 = 29.;
/// The empty title bar always left before the right-end buttons, to drag
/// the window by: 96px at the 15px base (canvas 7.13).
const TITLE_BAR_DRAG_REMS: f32 = 6.4;

/// The bar's width after the tabs that is not for them: the "+" and its ▾.
const QUERY_TAB_BAR_RESERVED_REMS: f32 = 4.;
/// A query tab's width besides its label (phase 21, board PR): the 12px
/// inset, the 16px icon and 8px, the 16px state slot, the close's 34px
/// slot and the kit's end padding: about 96px.
const QUERY_TAB_CHROME_REMS: f32 = 6.4;
/// The tab in front also shows its menu chevron.
const QUERY_TAB_MENU_REMS: f32 = 1.35;
/// Tabs behind the front one shrink no further than 120px (board PR);
/// below it the row scrolls.
const QUERY_TAB_MIN_REMS: f32 = 8.;
/// The tab in front keeps its whole title up to 260px (board PR).
const QUERY_TAB_FRONT_MAX_REMS: f32 = 260. / 15.;

pub struct Workspace {
    focus_handle: FocusHandle,
    /// Focus sat outside the drawn tree at the last render. Something focused
    /// just before its first frame (a card's button, the find bar, a sheet's
    /// field) looks like that for one frame, so focus counts as lost only when
    /// it is still outside at the next render (see `render`).
    focus_outside: bool,
    explorer: Entity<Explorer>,
    /// The sidebar's Scripts view: the front connection's script folders.
    scripts_view: Entity<ScriptsView>,
    /// Which view the sidebar shows; each keeps its own filter, scroll and
    /// expanded nodes.
    sidebar_view: SidebarView,
    /// Connections an agent worked on where the user chose another sidebar view
    /// than the Agent page (which is shown there by default).
    agent_page_closed: std::collections::HashSet<Uuid>,
    /// Board AG (AGL5): ⌘⇧A, the palette or a toast opened the Agent panel
    /// before any agent connected this run: its empty state shows, with
    /// the rail's icon (grey) while it is open.
    agent_forced: bool,
    /// QA Run 11b D1: each finished block of a terminal that closed, as the
    /// Agent panel read it, so its step keeps its outcome (Failed, its
    /// time) after the terminal is gone.
    agent_block_memo: HashMap<(gpui_kit::EntityId, u64), jnana_terminal::BlockFacts>,
    /// The last save's outcome in the status bar, and the timer that clears it.
    save_status: Option<SaveStatus>,
    save_status_clear: Option<gpui_kit::Task<()>>,
    /// Scrolls the query-tab strip so the tab in front is never hidden
    /// under the toolbar when tabs overflow.
    query_tabs_scroll: gpui_kit::ScrollHandle,
    /// The strip's tab in front when it last scrolled to it (connection,
    /// index, strip width): a tab brought to front, or a narrowed window,
    /// scrolls it into view once; the user's own scrolling is left alone.
    query_tabs_shown: std::cell::Cell<Option<(Uuid, usize, Pixels)>>,
    /// The status bar's left side, tracked for its width and its segments'
    /// (last frame): the engine segment shortens in steps to fit.
    status_left: gpui_kit::ScrollHandle,
    /// The engine segment's form drawn last, checked again once the frame
    /// is laid out (a resize).
    status_engine_fit: std::cell::Cell<EngineFit>,
    /// The Agent page's Activity list, and what it last showed (its
    /// connection and row count): new rows scroll into view while the
    /// user is at the bottom; scrolled up, their place is kept.
    agent_activity_scroll: gpui_kit::ScrollHandle,
    agent_activity_seen: std::cell::Cell<Option<(Uuid, usize)>>,
    /// Canvas agent-status: the connection whose Release confirmation is
    /// open, the 1 s status tick and what it last drew.
    release_confirm: Option<Uuid>,
    /// Phase 20: the Agent panel's list takes the keys while focused (↑↓
    /// select, ↵ show in terminal, Esc clear).
    agent_list_focus: gpui_kit::FocusHandle,
    /// Phase 21b: the Agent panel's text filter (Filter on the hold line,
    /// ⌘F in the panel); its input's words filter the list.
    agent_filter: Entity<jnana_ui::PanelFilter>,
    /// QA P20-5: the user's own runs in an agent's terminal already in the
    /// Agent panel, by terminal and block.
    user_runs_seen: HashMap<gpui_kit::EntityId, std::collections::HashSet<u64>>,
    /// The list's filter, its unfolded runs and the entry to scroll to.
    agent_log: agent_ui::LogState,
    agent_ticker: Option<gpui_kit::Task<()>>,
    agent_tick: agent_status_ui::StatusTick,
    /// Phase 20 (EP5): the wait notifications posted, and the waits seen.
    wait_notices: crate::agents::wait_notify::Notices,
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
    /// Phase 21: the connection switcher while open, and its dismissal.
    switcher: Option<(Entity<PopupMenu>, Subscription)>,
    /// While the switcher is open: refills its rows when their marks or
    /// tab counts change.
    switcher_refresh: Option<gpui_kit::Task<()>>,
    /// The header's ▾: Esc closing the switcher gives it focus back.
    switcher_trigger: FocusHandle,
    /// Query tabs closed this session, oldest first, for ⌘⇧T (phase 21).
    closed_tabs: Vec<(Uuid, reopen_ui::Closed)>,
    /// Where each of `closed_tabs` stood in its bar (after the scratch
    /// tab, 0-based): ⌘⇧T puts it back there (board TB).
    closed_at: Vec<usize>,
    /// The pointer is on About Jnana at the rail's foot (its rows go ink).
    about_hovered: bool,
    /// The header open as a popover from the rail (panel hidden, decision 15).
    rail_header_open: bool,
    /// Each connection's state and how long it has lasted, for the tabs,
    /// the sidebar header and the status bar.
    sessions: crate::session::SessionWatch,
    /// The settings each open connection's session was opened with, to
    /// notice an edit that needs a reconnect.
    applied: HashMap<Uuid, jnana_db::ConnectionProfile>,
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
    /// Jnana is quitting: the session was written for the next launch, and
    /// what the teardown does after (sessions closing, transactions rolled
    /// back) must not overwrite it.
    leaving: bool,
    /// Closed connections and the tabs they had (14l): opening one again
    /// brings them back. Kept in session.txt.
    remembered: Vec<crate::restore::Remembered>,
    /// Untitled tabs' drafts written when Jnana last began to quit (14l).
    leave_drafts: HashMap<EntityId, std::path::PathBuf>,
    /// Terminals whose transaction Close connection's question rolled
    /// back, with its writes (14l).
    rolled_back_on_close: HashMap<Uuid, usize>,
    /// Watches that question's answers while it is asked.
    close_watch: Option<Subscription>,
    /// The Restore card's "Connect nfs-prod" has the default focus.
    restore_focus: FocusHandle,
    restore_focus_first: Rc<Cell<bool>>,
    /// The start view (no connection tab open): saved and found
    /// connections, the scan's places (boards `ConnStart*`).
    start_view: Entity<jnana_connections::StartView>,
    /// The side panel's Connections page (⌘⇧O).
    connections_page: Entity<jnana_explorer::ConnectionsPage>,
    /// The query tab that last started a run on each connection: session
    /// notices go to it (else to the connection's front tab).
    last_ran: HashMap<SessionKey, gpui_kit::WeakEntity<QueryTab>>,
    /// The status bar's Connections popover is open for this connection.
    pool_popover: Option<Uuid>,
    _subscriptions: Vec<Subscription>,
    query_subscriptions: HashMap<EntityId, Subscription>,
    /// Terminal tabs, each with its connection, in the order they opened;
    /// the bar shows them in `bar_order`, among the other tabs.
    terminals: Vec<(Uuid, Entity<jnana_terminal::TerminalTab>)>,
    terminal_subscriptions: HashMap<EntityId, Subscription>,
    /// History tabs (phase 7), each with its connection, in the order they
    /// opened; the bar shows them in `bar_order`.
    histories: Vec<(Uuid, Entity<jnana_history::HistoryTab>)>,
    history_subscriptions: HashMap<EntityId, Subscription>,
    /// Each connection's bar order after its scratch tab: query, file,
    /// table, terminal and history tabs alike, in the order they opened
    /// (the user, 16 Dec: terminals no longer stick to the right).
    bar_order: HashMap<Uuid, Vec<EntityId>>,
    /// Phase 15c: what each merge moved, by the merged-away id, so Undo
    /// moves it back.
    merged_open: HashMap<Uuid, merge_ui::MovedOpen>,
}

impl Workspace {
    /// Goes where a feature (the explorer, the inspector, the scripts tree,
    /// the palette, the session list) asked to: the one place navigation
    /// happens.
    pub fn handle_intent(&mut self, intent: &Intent, window: &mut Window, cx: &mut Context<Self>) {
        match intent {
            Intent::OpenTable { connection, schema, name } => {
                self.open_table_tab(*connection, schema.clone(), name.clone(), window, cx)
            }
            Intent::OpenSql { connection, sql, run } => self.open_sql_on(*connection, sql.clone(), *run, window, cx),
            Intent::OpenFile { path, connection } => {
                if let Some(connection) = connection.or(self.conns.active_id()) {
                    self.open_script(connection, path, window, cx);
                }
            }
            Intent::OpenFileAt { path, connection, line } => {
                if let Some(connection) = connection.or(self.conns.active_id()) {
                    self.open_script_at(connection, path, *line, window, cx);
                }
            }
            Intent::OpenConnection(id) => self.open_connection(*id, window, cx),
            Intent::ShowDetails { connection, schema, name } => {
                let (connection, schema, name) = (*connection, schema.clone(), name.clone());
                self.inspector.update(cx, |inspector, cx| inspector.show(connection, schema, name, cx));
                self.set_inspector_visible(true, cx);
            }
            Intent::HideDetails => self.set_inspector_visible(false, cx),
            Intent::GoToTab(TabTarget::LastTableTab) => self.go_to_last_table_tab(window, cx),
            Intent::GoToTab(TabTarget::Tab(id)) => self.show_tab(*id, window, cx),
            Intent::InsertText(text) => {
                // Never into a table tab: it has no editor to take it.
                if let Some(tab) = self.active_tab().cloned().filter(|tab| !tab.read(cx).is_table_tab()) {
                    tab.update(cx, |tab, cx| tab.insert_at_cursor(text, window, cx));
                }
            }
            Intent::ShowHistory { connection, key, sql } => self.show_history(*connection, *key, sql.clone(), window, cx),
            // The sheet reads the workspace (the copy's open tabs): opened
            // after this update.
            Intent::CompareConnections { a, b } => {
                let (a, b) = (*a, *b);
                window.defer(cx, move |window, cx| crate::merge::open_sheet(a, b, window, cx));
            }
        }
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let explorer = cx.new(|cx| Explorer::new(window, cx));
        let inspector = cx.new(|cx| Inspector::new(window, cx));
        let scripts_view = cx.new(|cx| ScriptsView::new(window, cx));
        // Phase 21b: the Agent panel's text filter, on its hold line.
        let agent_filter_input = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx).placeholder("Filter steps, SQL, status"));
        let agent_filter = cx.new(|cx| jnana_ui::PanelFilter::new(agent_filter_input.clone(), window, cx));
        let agent_list_focus = cx.focus_handle();
        agent_filter.update(cx, |f, _| f.return_focus_to(agent_list_focus.clone()));
        let connections = ConnectionRegistry::global(cx);
        let agent_steps = crate::agent_steps::AgentSteps::global(cx);
        let subscriptions = vec![
            // The Agent panel's filter: opened, folded or typed in.
            cx.observe(&agent_filter, |_, _, cx| cx.notify()),
            // Any quit (the menu, ⌘Q, or the system asking, e.g. AppleScript's
            // quit, which skips the Quit action): write the session while its
            // transactions are still open, so the next launch says what the
            // quit rolled back (14j), then write nothing more.
            cx.on_app_quit(|this, cx| {
                this.keep_drafts_for_leaving(cx);
                this.persist_session(cx);
                this.leaving = true;
                async {}
            }),
            // The active tab's line is muted while the window is not active.
            cx.observe_window_activation(window, |_, _, cx| cx.notify()),
            // Phase 12: a query renamed elsewhere (the editor, ⌘K, History):
            // the open terminals of its connection rename their blocks of it.
            {
                let ws = cx.entity().downgrade();
                jnana_ui::QueryRenamed::observe(cx, move |r, cx| {
                    let Some(ws) = ws.upgrade() else { return };
                    let by = match &r.by {
                        jnana_db::history::NamedBy::Jnana => jnana_terminal::block::NameBy::Jnana,
                        jnana_db::history::NamedBy::User => jnana_terminal::block::NameBy::User,
                        jnana_db::history::NamedBy::Agent(a) => jnana_terminal::block::NameBy::Agent(a.clone()),
                    };
                    for tab in ws.read(cx).terminals_of(r.connection) {
                        tab.update(cx, |t, cx| t.apply_rename(&r.sql, &r.name, by.clone(), cx));
                    }
                })
            },
            cx.subscribe_in(&scripts_view, window, |this, _, event: &ScriptsViewEvent, _, cx| match event {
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
            // Navigation from the features: one handler.
            cx.subscribe_in(&scripts_view, window, |this, _, intent: &Intent, window, cx| this.handle_intent(intent, window, cx)),
            cx.subscribe_in(&explorer, window, |this, _, intent: &Intent, window, cx| this.handle_intent(intent, window, cx)),
            cx.subscribe_in(&inspector, window, |this, _, intent: &Intent, window, cx| this.handle_intent(intent, window, cx)),
            cx.subscribe_in(&connections, window, |this, _, event: &RegistryEvent, window, cx| {
                match event {
                    // Made active elsewhere (the connection dialog's Save and
                    // connect): bring its tab forward, opening one if needed.
                    // Only while it is still the active one: a stale event
                    // (another was made active since) must not switch back.
                    RegistryEvent::ActiveChanged(Some(id))
                        if this.conns.active_id() != Some(*id) && ConnectionRegistry::global(cx).read(cx).active() == Some(*id) =>
                    {
                        this.open_connection(*id, window, cx);
                    }
                    RegistryEvent::StatusChanged(_) => {
                        let _ = this.refresh_sessions(cx);
                        this.check_applied(cx);
                    }
                    RegistryEvent::SessionNotice(key, notice) => this.route_session_notice(*key, notice, cx),
                    // A terminal's transaction opened, grew or ended: the next
                    // launch must know what a quit (or a crash) rolls back.
                    RegistryEvent::TxnChanged(key) | RegistryEvent::TxnEnded(key, _) => {
                        if this.conns.tabs().iter().any(|c| this.terminals_of(c.id).iter().any(|t| t.read(cx).session_key() == Some(*key))) {
                            this.persist_session(cx);
                        }
                    }
                    _ => {}
                }
                cx.notify();
            }),
            // Table-tab marks and the schema menu read the catalog.
            cx.subscribe(&SchemaCatalog::global(cx), |_, _, _: &jnana_connections::CatalogEvent, cx| cx.notify()),
            cx.subscribe_in(&ProfileStore::global(cx), window, |this, profiles, event: &ProfileEvent, window, cx| {
                // Delete connection: its scratch file is kept (renamed after
                // it) or removed, as the user said.
                if let ProfileEvent::Deleted { id, keep_scratch } = *event {
                    let name = profiles.read(cx).deleted_name(id).unwrap_or_default().to_string();
                    let what = if keep_scratch { crate::scratch::OnDelete::Keep } else { crate::scratch::OnDelete::Remove };
                    if let Err(e) = crate::scratch::on_delete(id, &name, what, cx) {
                        log::warn!("couldn’t {} the scratch file of {name}: {e}", if keep_scratch { "keep" } else { "remove" });
                    }
                    // 14l: a deleted connection's remembered tabs go too.
                    this.forget_remembered(id, cx);
                    this.persist_session(cx);
                    return;
                }
                // Phase 15c: a merge moves what the merged-away copy had
                // open before Changed (emitted after it) would close it.
                match *event {
                    ProfileEvent::Merged { kept, dropped } => {
                        this.on_merged(kept, dropped, window, cx);
                        return;
                    }
                    ProfileEvent::MergeUndone { kept, dropped } => {
                        this.on_merge_undone(kept, dropped, window, cx);
                        return;
                    }
                    ProfileEvent::PassDone => {
                        crate::merge::toast_pass(window, cx);
                        return;
                    }
                    _ => {}
                }
                this.check_applied(cx);
                let known: HashSet<Uuid> = profiles.read(cx).profiles().iter().map(|p| p.id).collect();
                let removed = this.conns.retain(|id| known.contains(&id));
                // A renamed connection's scratch tab follows its name.
                this.sync_scratch_titles(cx);
                // A deleted profile's settings (and credentials) go too.
                this.applied.retain(|id, _| known.contains(id));
                if !removed.is_empty() {
                    for tab in removed {
                        log::info!("connection closed with its tabs: its profile is gone ({})", tab.id);
                        this.drop_queries(&tab.strip(), cx);
                        this.drop_terminals(tab.id, false, cx);
                        this.recheck_holds(tab.id, cx);
                        this.drop_histories(tab.id);
                    }
                    this.sync_active(window, cx);
                }
                cx.notify();
            }),
            // The rail and the Agent page follow the agents' record (board
            // AN: no agent mode); Always allow follows Preferences.
            cx.observe(&agent_steps, |_, _, cx| cx.notify()),
            cx.observe_global::<AppPrefs>(|this, cx| this.sync_agents(cx)),
            cx.observe_window_appearance(window, |_, window, cx| {
                if AppPrefs::global(cx).prefs().theme == jnana_db::ThemeMode::System {
                    jnana_ui::apply_theme_mode(jnana_db::ThemeMode::System, Some(window), cx);
                }
            }),
        ];
        let mut subscriptions = subscriptions;
        // Import from DBeaver's Open goes to this window's workspace.
        crate::import_dbeaver::register_workspace(window, cx.entity().downgrade(), cx);
        // Enter password… (start view, Connections page, palette) opens the
        // connection here once the password is typed.
        jnana_connections::doors::set_open_connection(
            |id, window, cx| {
                if let Some(workspace) = crate::import_dbeaver::workspace_of(window, cx).and_then(|w| w.upgrade()) {
                    workspace.update(cx, |this, cx| this.open_connection(id, window, cx));
                }
            },
            cx,
        );
        // The start view says where to go (Connect on a row); the shell goes.
        let start_view = cx.new(|cx| jnana_connections::StartView::new(window, cx));
        subscriptions.push(cx.subscribe_in(&start_view, window, |this, _, intent: &Intent, window, cx| {
            this.handle_intent(intent, window, cx)
        }));
        // The Connections page asks; the shell goes.
        let connections_page = cx.new(|cx| jnana_explorer::ConnectionsPage::new(window, cx));
        subscriptions.push(cx.subscribe_in(&connections_page, window, |this, _, event: &jnana_explorer::ConnectionsPageEvent, window, cx| {
            use jnana_explorer::ConnectionsPageEvent as E;
            match event {
                E::Open(id) => this.open_connection(*id, window, cx),
                E::NewQueryTab(id) => this.open_sql_on(*id, String::new(), false, window, cx),
                E::NewTerminal(id) => this.open_terminal(Some(*id), window, cx),
                E::Disconnect(id) => this.request_disconnect(*id, window, cx),
                // Phase 15: Merge with {other}… and Undo merge on the row menu.
                E::MergeWith { id, other } => {
                    let (a, b) = (*id, *other);
                    window.defer(cx, move |window, cx| crate::merge::open_sheet(a, b, window, cx));
                }
                E::UndoMerge { kept } => {
                    let kept = *kept;
                    if !ProfileStore::global(cx).update(cx, |s, cx| s.undo_merge_of(kept, cx)) {
                        let name: Vec<String> = ProfileStore::global(cx).read(cx).profile(kept).map(|p| p.display_name()).into_iter().collect();
                        crate::merge::say_not_undone(&name, window, cx);
                    }
                }
            }
        }));
        // The scan's progress in the status bar and the dot on +.
        if let Some(discovery) = jnana_connections::Discovery::try_global(cx) {
            subscriptions.push(cx.observe(&discovery, |_, _, cx| cx.notify()));
        }
        let layout = PaneLayout::global(cx);
        let (show_sidebar, show_inspector) = (layout.is_sidebar_visible(), layout.is_inspector_visible());
        let mut this = Self {
            focus_handle: cx.focus_handle(),
            focus_outside: false,
            explorer,
            scripts_view,
            sidebar_view: SidebarView::default(),
            agent_page_closed: Default::default(),
            agent_forced: false,
            agent_block_memo: HashMap::new(),
            save_status: None,
            save_status_clear: None,
            query_tabs_scroll: gpui_kit::ScrollHandle::new(),
            query_tabs_shown: std::cell::Cell::new(None),
            status_left: gpui_kit::ScrollHandle::new(),
            status_engine_fit: std::cell::Cell::new(EngineFit::Full),
            agent_activity_scroll: gpui_kit::ScrollHandle::new(),
            agent_activity_seen: std::cell::Cell::new(None),
            release_confirm: None,
            agent_list_focus,
            agent_filter,
            user_runs_seen: HashMap::new(),
            agent_log: Default::default(),
            agent_ticker: None,
            agent_tick: Default::default(),
            wait_notices: Default::default(),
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
            switcher: None,
            switcher_refresh: None,
            switcher_trigger: cx.focus_handle(),
            closed_tabs: Vec::new(),
            closed_at: Vec::new(),
            about_hovered: false,
            rail_header_open: false,
            sessions: Default::default(),
            applied: HashMap::new(),
            apply_pending: HashSet::new(),
            apply_dismissed: HashSet::new(),
            held: HashSet::new(),
            restored: Vec::new(),
            restoring: true,
            leaving: false,
            remembered: Vec::new(),
            leave_drafts: HashMap::new(),
            rolled_back_on_close: HashMap::new(),
            close_watch: None,
            restore_focus: cx.focus_handle(),
            restore_focus_first: Rc::new(Cell::new(true)),
            start_view,
            connections_page,
            last_ran: HashMap::new(),
            pool_popover: None,
            _subscriptions: subscriptions,
            query_subscriptions: HashMap::new(),
            terminals: Vec::new(),
            terminal_subscriptions: HashMap::new(),
            histories: Vec::new(),
            history_subscriptions: HashMap::new(),
            bar_order: HashMap::new(),
            merged_open: HashMap::new(),
        };
        // What was open comes back, without connecting by itself.
        this.restore_on_launch(window, cx);
        // Phase 15c: a pass at launch that ran before this window listened
        // still gets its one toast.
        cx.defer_in(window, |_, window, cx| crate::merge::toast_pass(window, cx));
        // Agent status follows the session's time (canvas agent-status).
        this.start_agent_ticker(window, cx);
        this.restoring = false;
        this
    }

    /// Re-reads the state of every open connection (and the one in front).
    fn refresh_sessions(&mut self, cx: &mut Context<Self>) -> bool {
        let mut ids = self.open_connections();
        ids.extend(ConnectionRegistry::global(cx).read(cx).active());
        let connections = ConnectionRegistry::global(cx);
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

    /// What a query connection said happened to it (Jnana reconnected it
    /// after a loss, or could not) goes to the tab that last ran on it, else
    /// the tab holding it, else the connection's front tab.
    fn route_session_notice(&mut self, key: SessionKey, notice: &SessionNotice, cx: &mut Context<Self>) {
        let Some(conn) = self.conns.get(key.connection) else { return };
        let attached = ConnectionRegistry::global(cx).read(cx).tabs_of(key);
        // The tab that last ran on the session, while it is still on it.
        let last = self
            .last_ran
            .get(&key)
            .and_then(|tab| tab.upgrade())
            .filter(|tab| conn.contains(tab));
        let front_attached = || {
            conn.front_query()
                .filter(|t| attached.contains(&t.entity_id()))
                .cloned()
                .or_else(|| conn.all().find(|t| attached.contains(&t.entity_id())).cloned())
        };
        let Some(tab) = last.or_else(front_attached).or_else(|| conn.front_query().cloned()) else { return };
        tab.update(cx, |tab, cx| tab.apply_session_notice(notice, cx));
    }

    /// The connection's state now, as every surface shows it.
    pub fn connection_state(&self, id: Uuid, cx: &App) -> ConnState {
        crate::session::state_of(ConnectionRegistry::global(cx).read(cx), id)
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

    /// The front connection's environment, if it has one.
    pub fn front_environment(&self, cx: &App) -> Option<jnana_db::Environment> {
        let id = self.conns.active_id()?;
        ConnectionRegistry::global(cx).read(cx).profile(id).and_then(|p| p.environment)
    }

    /// The active tab's line colour now, one for the connection strip and the
    /// documents bar (canvas 6.16 v14).
    pub fn active_tab_line_color(&self, window: &Window, cx: &App) -> gpui_kit::Hsla {
        jnana_ui::active_tab_line_color(self.front_environment(cx), window, cx)
    }

    /// Every query tab of every open connection.
    pub fn all_query_tabs(&self) -> Vec<Entity<QueryTab>> {
        self.conns.tabs().iter().flat_map(|c| c.all().cloned()).collect()
    }

    /// Phase 23: an agent moved or renamed the file at `from` to `to`
    /// (`move_file`, `rename_file`): open tabs follow, as after the user's
    /// Move to… or Rename in Scripts.
    pub(crate) fn file_renamed(&mut self, from: &std::path::Path, to: &std::path::Path, cx: &mut Context<Self>) {
        let tabs = self.all_query_tabs();
        scripts::follow_rename(&tabs, from, to, cx);
        self.sync_scripts(cx);
    }

    /// The query tabs of the connection in front, in tab order (its scratch
    /// tab first).
    pub fn query_tabs(&self) -> Vec<Entity<QueryTab>> {
        self.conns.active().map(|c| c.strip()).unwrap_or_default()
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

    /// The view the sidebar shows now: on a connection an agent worked on
    /// the Agent page, unless the user chose another view there.
    /// The Agent page's Activity scroll (UI tests).
    #[doc(hidden)]
    pub fn agent_activity_scroll(&self) -> gpui_kit::ScrollHandle {
        self.agent_activity_scroll.clone()
    }

    pub fn shown_sidebar_view(&self, cx: &App) -> SidebarView {
        let front = self.conns.active_id();
        let worked = front.filter(|c| agent_ui::agent_worked_here(*c, cx));
        match worked {
            Some(c) if !self.agent_page_closed.contains(&c) => SidebarView::Agent,
            _ if self.sidebar_view == SidebarView::Agent && !self.agent_forced && !front.is_some_and(|c| agent_ui::agent_page_here(c, cx)) => SidebarView::Database,
            _ => self.sidebar_view,
        }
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

    /// Brings the connection's tab forward, opening it (on its scratch tab)
    /// and connecting when it is not open yet.
    pub fn open_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if ConnectionRegistry::global(cx).read(cx).profile(id).is_none() {
            return;
        }
        // No password kept (Ask each time): ask first; the tab opens once
        // there is one (phase 11f, QA #1).
        if self.conns.get(id).is_none() && jnana_connections::password_prompt::needs_password(id, cx) {
            let this = cx.entity().downgrade();
            jnana_connections::password_prompt::ask_password(id, window, cx, move |window, cx| {
                _ = this.update(cx, |this, cx| this.open_connection(id, window, cx));
            });
            return;
        }
        // Opened by the user: saved connections list last used first (not
        // the registry's own first connect at launch, which is dropped).
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.touch(id, cx));
        if self.open_conn_tab(id, window, cx) && self.ensure_scratch_tab(id, false, window, cx).is_none() {
            // No scratch file could be made: an empty query tab instead.
            self.add_query_tab(id, String::new(), false, window, cx);
        }
        // Brought forward by the user: it connects, restored tabs included
        // (a waiting Production connection still waits for its click).
        self.bring_forward(id, cx);
        self.focus_front(window, cx);
        self.persist_session(cx);
        cx.notify();
    }

    fn select_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if self.conns.activate(id) {
            self.bring_forward(id, cx);
            self.persist_session(cx);
            self.sync_open_tables(cx);
            self.focus_front(window, cx);
            cx.notify();
        }
    }

    /// Disconnect…: the Disconnect dialog, "Forget these tabs" unticked.
    pub fn request_close_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.request_close(id, false, window, cx);
    }

    /// The Disconnect dialog with "Forget these tabs" ticked (14l's Close
    /// and forget tabs): its tabs don't come back next time.
    pub fn request_close_and_forget(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.request_close(id, true, window, cx);
    }

    /// Phase 21 (decision 19): one Disconnect question for the whole
    /// connection, naming what is at stake (disconnect_ui.rs).
    fn request_close(&mut self, id: Uuid, forget: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.request_disconnect_dialog(id, forget, window, cx);
    }

    /// Closes the connection's tab and query tabs and ends its session. Its
    /// tabs are remembered for the next time it opens (14l), unless
    /// `forget` or Preferences › General › Reopen a connection's tabs is off.
    fn close_connection(&mut self, id: Uuid, forget: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Before anything closes: the terminals' open transactions count.
        let remember = !forget && restore_ui::reopens_tabs(cx);
        log::info!("connection closed with its tabs ({id}): Disconnect, tabs {}", if remember { "remembered" } else { "forgotten" });
        self.remember_tabs(id, remember, cx);
        let Some(tab) = self.conns.close(id) else { return };
        self.drop_queries(&tab.strip(), cx);
        // A remembered terminal keeps its saved blocks.
        self.drop_terminals(id, remember, cx);
        self.recheck_holds(id, cx);
        self.drop_histories(id);
        self.held.remove(&id);
        self.applied.remove(&id);
        self.apply_pending.remove(&id);
        self.sessions.forget(id);
        txn::forget_connection(id, cx);
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.disconnect(id, cx));
        self.restored.retain(|r| *r != id);
        self.sync_active(window, cx);
        self.persist_session(cx);
        cx.notify();
    }

    /// Points the global active connection at the tab in front (or at none).
    fn sync_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.conns.active_id() {
            Some(id) => self.point_at(id, cx),
            None => ConnectionRegistry::global(cx).update(cx, |c, cx| c.clear_active(cx)),
        }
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
        if ConnectionRegistry::global(cx).read(cx).profile(connection).is_none() {
            return;
        }
        let target = TableTarget::new(schema, name);
        let existing = self.conns.get(connection).and_then(|c| {
            c.all().find(|q| q.read(cx).table_target() == Some(&target)).cloned()
        });
        if let Some(tab) = existing {
            self.conns.show_query(&tab);
            ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
            self.sync_open_tables(cx);
            self.focus_front(window, cx);
            cx.notify();
            return;
        }
        self.open_conn_tab(connection, window, cx);
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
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
        self.conns.get(connection)?.all().find(|q| q.entity_id() == id).cloned()
    }

    /// Points the inspector and the sidebar at the table of the tab in
    /// front: a table tab's own table, else (a regular tab) the table of the
    /// last table tab used on the connection, which the inspector names.
    fn sync_table_context(&mut self, cx: &mut Context<Self>) {
        // A table tab has no editor: Table details offers no Insert, and a
        // double-click on a column does nothing (TT15).
        let can_insert = !self.active_tab().is_some_and(|tab| tab.read(cx).is_table_tab());
        self.inspector.update(cx, |inspector, cx| inspector.set_can_insert(can_insert, cx));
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
        } else if self.inspector.read(cx).object().is_some_and(|o| o.0 != connection) {
            // Another connection's table never stays in view: show what this
            // connection's tree has selected, else nothing.
            match self.explorer.read(cx).selected_object(cx).filter(|o| o.0 == connection) {
                Some(selected) => self.inspector.update(cx, |inspector, cx| inspector.present(selected, None, cx)),
                None => self.inspector.update(cx, |inspector, cx| inspector.clear(cx)),
            }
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
            .map(|c| c.all().filter_map(|q| scripts::tab_file(q, cx)).collect())
            .unwrap_or_default();
        let dirty: Vec<std::path::PathBuf> = self
            .conns
            .active()
            .map(|c| {
                c.all().filter(|q| scripts::is_unsaved(q, cx)).filter_map(|q| scripts::tab_file(q, cx)).collect()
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
        if view != SidebarView::Agent {
            self.agent_forced = false;
        }
        if let Some(c) = self.conns.active_id().filter(|c| agent_ui::agent_page_here(*c, cx)) {
            if view == SidebarView::Agent {
                self.agent_page_closed.remove(&c);
            } else {
                self.agent_page_closed.insert(c);
            }
        }
        if !self.show_sidebar {
            self.set_sidebar_visible(true, cx);
        }
        cx.notify();
    }

    /// A rail button: shows its view, or hides the sidebar when that view
    /// is already showing.
    fn rail_click(&mut self, view: SidebarView, cx: &mut Context<Self>) {
        if self.show_sidebar && self.shown_sidebar_view(cx) == view {
            self.set_sidebar_visible(false, cx);
        } else {
            self.show_sidebar_view(view, cx);
            if view == SidebarView::Connections {
                self.connections_page.update(cx, |page, cx| page.refresh(cx));
            }
        }
    }

    fn set_sidebar_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.show_sidebar = visible;
        PaneLayout::update(cx, |layout| layout.set_sidebar_visible(visible));
        cx.notify();
    }

    /// ⌘R, F5, the header's refresh: reloads the view in front.
    fn refresh_sidebar(&mut self, cx: &mut Context<Self>) {
        match self.shown_sidebar_view(cx) {
            SidebarView::Database => self.explorer.update(cx, |explorer, cx| explorer.refresh(cx)),
            SidebarView::Scripts => self.scripts_view.update(cx, |view, cx| view.refresh(cx)),
            SidebarView::Connections => self.connections_page.update(cx, |page, cx| page.refresh(cx)),
            SidebarView::Agent => cx.notify(),
        }
    }

    /// Puts a new query tab in front on `connection`.
    fn add_tab(&mut self, connection: Uuid, tab: Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.conns.add_query(connection, tab.clone()) {
            return;
        }
        // After the bar's last tab, whatever its kind.
        self.place_in_bar(connection, tab.entity_id());
        self.wire_tab(&tab, window, cx);
    }

    /// Follows a tab just put in the strip (a query tab or a scratch tab)
    /// and brings what shows it up to date.
    fn wire_tab(&mut self, tab: &Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        let subscription = cx.subscribe_in(tab, window, |this, tab, event: &QueryTabEvent, window, cx| {
            let tab = tab.clone();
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
                && let Some(key) = tab.read(cx).session_key_or_primary(cx)
            {
                this.last_ran.insert(key, tab.downgrade());
            }
            // The waiting panel's links: the connection's popover, a tab.
            match event {
                QueryTabEvent::ShowConnections(id) => this.show_pool_popover(*id, window, cx),
                QueryTabEvent::ShowTab(tab) => this.show_tab(*tab, window, cx),
                QueryTabEvent::ShowAgentStep(step) => {
                    if let Some(connection) = tab.read(cx).connection(cx) {
                        this.show_agent_step(connection, *step, window, cx);
                    }
                }
                // Canvas agent-status: the strip's ⋯ menu.
                QueryTabEvent::ShowOnAgentPage => {
                    if let Some(connection) = tab.read(cx).connection(cx) {
                        this.show_agent_page(connection, cx);
                    }
                }
                QueryTabEvent::RequestRelease { connection } => this.request_release(*connection, window, cx),
                // ⌘Y, the editor menu, the receipt's History button.
                QueryTabEvent::ShowHistory { connection, key, sql } => {
                    this.show_history(*connection, *key, Some(sql.clone()), window, cx)
                }
                // Canvas agent-allow: the chip's Preferences link. Board
                // AC: the user has no Always allow of their own.
                QueryTabEvent::OpenAllowances { .. } => crate::preferences::open_agent_preferences(window, cx),
                // 17l: Stop code run on a file or table tab's strip.
                QueryTabEvent::StopCodeRun { run } => {
                    if let Some(id) = jnana_db::CodeRunId::parse(run) {
                        crate::agents::code::stop_run(id, jnana_db::agents::code_runs::StoppedBy::User, cx);
                    }
                }
                // 17l: delete_file's Delete moved the file to the Trash:
                // as the Scripts sidebar's Move to Trash.
                QueryTabEvent::FileTrashed(path) => {
                    let tabs = this.all_query_tabs();
                    scripts::detach_trashed(&tabs, path, cx);
                    this.sync_scripts(cx);
                }
                _ => {}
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
            .map(|conn| conn.all().filter_map(|q| q.read(cx).table(cx)).collect())
            .unwrap_or_default();
        self.explorer.update(cx, |explorer, cx| explorer.set_open_tables(names, cx));
    }

    fn drop_queries(&mut self, queries: &[Entity<QueryTab>], cx: &mut Context<Self>) {
        // Their runs are cancelled now (then drain), whoever still holds
        // the tab entity.
        for q in queries {
            q.update(cx, |t, cx| t.leave_run(cx));
        }
        // What they hold goes back to the pool (closed when a transaction
        // or session state of theirs is on it).
        let ids: Vec<gpui_kit::EntityId> = queries.iter().map(|q| q.entity_id()).collect();
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            for id in ids {
                c.release(id, cx);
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
        let connection = tab.read(cx).connection(cx);
        // ⌘⇧T can bring it back (phase 21); the scratch tab never closes here.
        let scratch = self.conns.tabs().iter().any(|c| c.is_scratch(tab));
        if !scratch && self.conns.tabs().iter().any(|c| c.contains(tab)) {
            self.note_closed(tab, cx);
        }
        let next = self.next_front_after_close(tab.entity_id());
        if let Some(removed) = self.conns.remove_query(tab) {
            self.forget_in_bar(tab.entity_id());
            // Its bar neighbour comes forward, whatever its kind.
            self.bring_forward_after_close(next, window, cx);
            // Build 12, lost tabs: every close says which tab went.
            log::info!("tab closed: query tab \u{201C}{}\u{201D} (close_query_tab)", tab.read(cx).title());
            self.drop_queries(&[removed], cx);
            if let Some(connection) = connection {
                self.recheck_holds(connection, cx);
            }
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
        // An open dialog or sheet (Preferences, a confirmation) keeps the
        // keyboard: what comes forward behind it (an agent's terminal, a
        // switched tab) is brought forward but not focused, so nothing can
        // be typed or run behind it. Closing it hands focus back.
        let behind = overlay_open(window, cx);
        // A terminal in front takes the keyboard at its prompt; focusing it
        // reopens its connection when that was closed (decision 8).
        if let Some(terminal) = self.front_terminal() {
            self.cursor = (1, 1);
            // Back and forward visit terminals too.
            self.nav.visit(terminal.entity_id());
            if !behind {
                terminal.update(cx, |t, cx| t.focus_prompt(window, cx));
            }
            self.sync_table_context(cx);
            return;
        }
        if let Some(history) = self.front_history() {
            self.nav.visit(history.entity_id());
            if !behind {
                self.focus_history(&history, window, cx);
            }
            self.sync_table_context(cx);
            return;
        }
        match self.active_tab().cloned() {
            Some(tab) => {
                // The bar's render reveals it, in the scroll list's own
                // indexes (after the pinned scratch, which never scrolls):
                // forget what it last revealed, so it reveals it again.
                self.query_tabs_shown.set(None);
                // Now in front: seen, and the latest place Back returns from.
                self.unseen.remove(&tab.entity_id());
                self.nav.visit(tab.entity_id());
                let p = tab.read(cx).editor().read(cx).cursor_position();
                self.cursor = (p.line as usize + 1, p.character as usize + 1);
                if !behind {
                    tab.focus_handle(cx).focus(window, cx);
                }
            }
            None => {
                self.cursor = (1, 1);
                if !behind {
                    self.focus_handle.focus(window, cx);
                }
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
            // No connection open: pick one in ⌘K first (terminal discovery, A).
            ShellCommand::NewTerminal if self.conns.active_id().is_none() => {
                let open = self.palette_tabs();
                crate::palette::open_palette_for_terminal(cx.entity().downgrade(), open, window, cx);
            }
            ShellCommand::NewTerminal => self.open_terminal(None, window, cx),
            // Phase 21: the palette's Tables scope; a pick opens its table tab.
            ShellCommand::NewTableTab => {
                // The "+ ▾" opens a tab on the connection in front: list
                // only its tables (the general palette keeps every one).
                let mut open = self.palette_tabs();
                let active = open.active;
                open.connections.retain(|c| Some(c.id) == active);
                crate::palette::open_palette_in(cx.entity().downgrade(), crate::palette::Scope::Tables, open, window, cx);
            }
            ShellCommand::OpenSwitcher => self.open_switcher(window, cx),
            ShellCommand::ReopenClosedTab => self.reopen_closed_tab(window, cx),
            ShellCommand::CloseTab => {
                log::info!("tab close asked: \u{2318}W / Close tab command (front tab)");
                if let Some(terminal) = self.front_terminal() {
                    self.request_close_terminal(&terminal, window, cx);
                } else if let Some(history) = self.front_history() {
                    self.close_history(&history, window, cx);
                } else if let Some(tab) = self.active_tab().cloned() {
                    // Phase 21: the scratch tab closes only with its
                    // connection; ⌘W says so instead of doing nothing.
                    if self.is_scratch_tab(&tab) {
                        self.show_note("The scratch tab stays open.", window, cx);
                    } else {
                        self.request_close_query_tab(&tab, window, cx);
                    }
                }
            }
            ShellCommand::CloseConnection => {
                if let Some(id) = self.conns.active_id() {
                    self.request_close_connection(id, window, cx);
                }
            }
            ShellCommand::NewConnection => self.open_connections_palette(window, cx),
            ShellCommand::Preferences => crate::preferences::open_preferences(window, cx),
            ShellCommand::ToggleSidebar => self.set_sidebar_visible(!self.show_sidebar, cx),
            ShellCommand::ShowDatabaseView => self.show_sidebar_view(SidebarView::Database, cx),
            ShellCommand::ShowScriptsView => self.show_sidebar_view(SidebarView::Scripts, cx),
            // ⌘⇧A (phase 20, EP1): the panel, its list focused, the waiting
            // step selected when one waits.
            ShellCommand::ShowAgentActivity => self.open_agent_activity(window, cx),
            ShellCommand::ShowMocks => {
                #[cfg(all(feature = "mocks", debug_assertions))]
                crate::mocks_view::open(cx);
            }
            ShellCommand::AddFolder => {
                self.show_sidebar_view(SidebarView::Scripts, cx);
                self.scripts_view.update(cx, |view, cx| view.add_folder(window, cx));
            }
            ShellCommand::RefreshSidebar => self.refresh_sidebar(cx),
            ShellCommand::OpenScriptFile => self.open_script_dialog(window, cx),
            ShellCommand::SaveScript => self.save_front(false, window, cx),
            // A scratch tab stays on its scratch file.
            ShellCommand::SaveScriptAs if self.active_tab().is_some_and(|t| self.is_scratch_tab(t)) => {}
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
            ShellCommand::OpenAsQuery => self.open_as_query(window, cx),
            ShellCommand::CopySql => {
                if let Some(tab) = self.active_tab() {
                    // A table tab has no editor: its SQL is the table query,
                    // exactly as a run sends it (never an empty string).
                    let sql = {
                        let tab = tab.read(cx);
                        tab.table_query_sql().map(|sql| sql.to_string()).unwrap_or_else(|| tab.sql(cx))
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(sql));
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
                // Phase 23: Activity is the tab's docked panel, opened and
                // closed by the bottom line's toggle; this is that toggle.
                if let Some(tab) = self.active_tab().cloned() {
                    tab.update(cx, |tab, cx| tab.toggle_docked(window, cx));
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

    /// Brings the tab before (or after) the front one forward, on the
    /// connection in front, in bar order (the scratch tab, then every kind
    /// as they opened), wrapping around at the ends.
    fn step_query_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        // The bar's order: the scratch tab, then every kind as they opened.
        let Some(conn) = self.conns.active() else { return };
        let id = conn.id;
        let scratch = conn.scratch.is_some();
        let bar = self.bar_tabs(id);
        let offset = usize::from(scratch);
        let here = self.bar_front(id, &bar).map(|ix| ix + offset).unwrap_or(0);
        let Some(next) = crate::conn_tabs::wrap_step(here, bar.len() + offset, forward) else { return };
        match next.checked_sub(offset) {
            Some(ix) => {
                let tab = bar[ix].clone();
                self.select_bar_tab(&tab, window, cx);
            }
            None => self.select_query_tab(0, window, cx),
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
            // A terminal or result history tab visited comes back as well.
            if self.show_terminal(id, window, cx) || self.show_history_tab(id, window, cx) {
                return;
            }
            let Some(tab) = self.find_query(id) else { continue };
            if self.conns.show_query(&tab) {
                if let Some(conn) = self.conns.active_id() {
                    self.point_at(conn, cx);
                }
                self.sync_open_tables(cx);
                self.focus_front(window, cx);
                cx.notify();
                return;
            }
        }
    }

    /// The status bar's "Transaction open": brings forward the query tab
    /// whose writes `key`'s transaction holds (else the front query tab)
    /// and opens its Commit bar. A terminal has no Commit bar for your own
    /// transaction (canvas P1, TX1): the terminal holding it comes forward,
    /// scrolled to its prompt (whose margin says what it holds) and
    /// focused, to type COMMIT; or ROLLBACK;.
    fn open_commit_bar(&mut self, key: SessionKey, window: &mut Window, cx: &mut Context<Self>) {
        let owner = connection::uncommitted_tab(key, cx)
            .or_else(|| jnana_query::txn::pending_tab(key, cx).flatten())
            .and_then(|id| self.find_query(id));
        if owner.is_none() {
            let terminal = self.terminals.iter().map(|(_, t)| t.clone()).find(|t| t.read(cx).session_key() == Some(key)).or_else(|| self.front_terminal());
            if let Some(terminal) = terminal {
                self.select_terminal(&terminal, window, cx);
                terminal.update(cx, |t, cx| t.show_transaction(window, cx));
                cx.notify();
                return;
            }
        }
        let Some(tab) = owner.or_else(|| self.active_tab().cloned()) else { return };
        if self.conns.show_query(&tab) {
            if let Some(id) = self.conns.active_id() {
                self.point_at(id, cx);
            }
            self.focus_front(window, cx);
        }
        tab.update(cx, |tab, cx| {
            tab.show_commit_bar(cx);
        });
        cx.notify();
    }

    fn find_query(&self, id: EntityId) -> Option<Entity<QueryTab>> {
        self.conns.tabs().iter().flat_map(|t| t.all()).find(|q| q.entity_id() == id).cloned()
    }

    /// Asks for the query tab's new name (F2). A script is named after its
    /// file, so its file is renamed (the Scripts tree follows); a table tab
    /// or a tab without a file gets the name as its title, and an empty name
    /// goes back to the title its SQL gives it.
    pub fn rename_tab(&mut self, tab: Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        // A scratch tab is named after its connection.
        if self.is_scratch_tab(&tab) {
            return;
        }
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
        // A scratch tab belongs to its connection.
        if self.is_scratch_tab(tab) {
            return;
        }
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
        self.place_in_bar(to, tab.entity_id());
        tab.update(cx, |tab, cx| tab.set_connection(Some(to), cx));
        self.conns.show_query(tab);
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(to, cx));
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

    /// The query connections with an open transaction that "Close others"
    /// would end: those the other tabs hold, pinned by that transaction.
    fn sessions_left_by_others(&self, tab: &Entity<QueryTab>, cx: &App) -> Vec<SessionKey> {
        let Some((connection, _)) = self.conns.locate(tab) else { return Vec::new() };
        let Some(conn) = self.conns.get(connection) else { return Vec::new() };
        let mut keys: Vec<SessionKey> = conn
            .queries
            .iter()
            .filter(|q| q.entity_id() != tab.entity_id())
            .filter_map(|q| files::leaving_ends_transaction(q, cx))
            .collect();
        keys.sort();
        keys.dedup();
        keys
    }

    fn close_other_tabs_now(&mut self, tab: &Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        // Each other tab with unsaved text asks first (Save, Don't save,
        // Cancel), as closing it alone does.
        let unsaved: Vec<Entity<QueryTab>> = self
            .conns
            .locate(tab)
            .and_then(|(connection, _)| self.conns.get(connection))
            .map(|c| c.strip())
            .unwrap_or_default()
            .into_iter()
            .filter(|q| q != tab && !self.is_scratch_tab(q) && scripts::needs_close_prompt(q, cx))
            .collect();
        self.close_others_after_unsaved(tab.clone(), unsaved, window, cx);
    }

    fn close_others_after_unsaved(&mut self, tab: Entity<QueryTab>, mut unsaved: Vec<Entity<QueryTab>>, window: &mut Window, cx: &mut Context<Self>) {
        // A tab saved or closed meanwhile no longer asks.
        unsaved.retain(|q| self.conns.locate(q).is_some() && scripts::needs_close_prompt(q, cx));
        if unsaved.is_empty() {
            self.remove_other_tabs(&tab, window, cx);
            return;
        }
        let next = unsaved.remove(0);
        self.conns.show_query(&next);
        self.focus_front(window, cx);
        cx.notify();
        self.unsaved_prompt(
            next,
            window,
            cx,
            Box::new(move |this, go_on, window, cx| {
                if go_on {
                    this.close_others_after_unsaved(tab, unsaved, window, cx);
                }
            }),
        );
    }

    fn remove_other_tabs(&mut self, tab: &Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        // The kept tab comes back in front first (a prompt showed others).
        self.conns.show_query(tab);
        // ⌘⇧T can bring each back, as a single close can.
        let others: Vec<Entity<QueryTab>> = self
            .conns
            .locate(tab)
            .and_then(|(connection, _)| self.conns.get(connection))
            .map(|c| c.queries.iter().filter(|q| *q != tab).cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        for q in &others {
            self.note_closed(q, cx);
        }
        let removed = self.conns.remove_others(tab);
        if removed.is_empty() {
            return;
        }
        for q in &removed {
            log::info!("tab closed: query tab \u{201C}{}\u{201D} (Close other tabs)", q.read(cx).title());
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

    /// The window's tabs, as the palette lists them.
    fn palette_tabs(&self) -> crate::palette::OpenTabs {
        crate::palette::OpenTabs {
            connections: self
                .conns
                .tabs()
                .iter()
                .map(|c| crate::palette::OpenConnection { id: c.id, tabs: c.strip(), front: c.front })
                .collect(),
            active: self.conns.active_id(),
            visited: self.nav.visited().to_vec(),
            previous: self.nav.previous(),
        }
    }

    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.palette_tabs();
        crate::palette::open_palette(cx.entity().downgrade(), open, window, cx);
    }

    /// ⌘N and the + after the connection tabs: the palette at
    /// Connections (phase 11b), where ⌘N again opens New connection….
    pub fn open_connections_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.palette_tabs();
        crate::palette::open_palette_in(cx.entity().downgrade(), crate::palette::Scope::Connections, open, window, cx);
    }

    /// ⌘Y, "Queries": the palette in its `!` scope (phase 7,
    /// decision 8).
    pub fn open_recent_queries(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.palette_tabs();
        crate::palette::open_palette_in(cx.entity().downgrade(), crate::palette::Scope::Queries, open, window, cx);
    }

    /// Opens `sql` in a new query tab on `connection`, opening the connection's
    /// tab when it has none, and runs it when `run`. A connection that no
    /// longer exists falls back to the one in front.
    pub fn open_sql_on(&mut self, connection: Uuid, sql: String, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        let connection = if ConnectionRegistry::global(cx).read(cx).profile(connection).is_some() {
            connection
        } else if let Some(id) = self.conns.active_id() {
            id
        } else {
            return;
        };
        self.open_conn_tab(connection, window, cx);
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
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
        } else if action.as_any().is::<jnana_ui::actions::RenameQuery>()
            && let Some(terminal) = self.front_terminal()
        {
            // Phase 12: ⌘K › Rename query… on a terminal renames the
            // selected block's query (else its last named one) in place.
            terminal.update(cx, |t, cx| {
                t.rename_selected(window, cx);
            });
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
    fn render_run_commands(&self, cx: &mut Context<Self>) -> AnyElement {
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
        // query, file, table, terminal and history tabs as they opened.
        let conn_id = conn.id;
        let mut items: Vec<(EntityId, Tab)> = conn.queries.iter().map(|q| q.entity_id()).zip(tabs).collect();
        items.extend(self.terminals_of(conn_id).iter().map(|t| t.entity_id()).zip(self.render_terminal_tabs(conn_id, line, cx)));
        items.extend(self.histories_of(conn_id).iter().map(|h| h.entity_id()).zip(self.render_history_tabs(conn_id, line, cx)));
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

    /// Where the tab in front runs its statements, read like a file path:
    /// connection / database / schema, and a table tab's table, the last
    /// part brightest; the schema opens a menu that switches the session's
    /// schema. The editor's tools (Format SQL, Word wrap, Find), then
    /// Cancel, Explain and Run sit at the row's right end.
    fn render_location(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.active_tab()?.clone();
        let id = tab.read(cx).connection(cx)?;
        let connections = ConnectionRegistry::global(cx).read(cx);
        let profile = connections.profile(id)?;
        let connected = connections.connection(id).is_some();
        let read_only: Option<SharedString> =
            profile.read_only.then(|| format!("{} is read-only: statements that write are refused.", profile.display_name()).into());
        // The tab's own query connection (the first open one until it runs).
        let key = tab.read(cx).session_key_or_primary(cx).unwrap_or(SessionKey::first(id));
        let current = connections.current_schema(key);
        let choices = SchemaMenu::choices(id, current.as_ref(), cx);
        // Run 8: a table or view tab shows the table's own location
        // ("Shop / shop / lab / cart_lines"), never its session's schema
        // (that session may be shared until the tab runs; it isn't switched).
        let target = tab.read(cx).table_target().map(|t| (t.schema().clone(), t.name().clone()));
        let shown_schema = target.as_ref().map(|(s, _)| s.clone()).or_else(|| current.clone());
        let mut parts: Vec<SharedString> = vec![profile.display_name().into()];
        let database_is_schema = shown_schema.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(&profile.database));
        if !profile.database.is_empty() && profile.database != profile.display_name() && !database_is_schema {
            parts.push(profile.database.clone().into());
        }
        let theme = cx.theme().clone();
        let show_schema = target.is_none() && connected && (current.is_some() || !choices.is_empty());
        let table: Option<SharedString> = target.as_ref().map(|(_, name)| name.clone());
        let last = parts.len() - 1;
        let named = tab.read(cx).location_name().is_some();
        let mut path = h_flex().flex_1().min_w_0().gap_1().items_center();
        for (ix, part) in parts.into_iter().enumerate() {
            if ix > 0 {
                path = path.child("/");
            }
            let brightest = ix == last && !show_schema && table.is_none() && !named;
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
                    .dropdown_menu(move |menu, window, cx| {
                        let menu = menu.min_w(rems(16.25).to_pixels(window.rem_size()));
                        // On the front tab's own session: a tab without one
                        // attaches first, so another tab's session never changes.
                        let ws = workspace.clone();
                        let pick = Rc::new(move |name: SharedString, window: &mut Window, cx: &mut App| {
                            let front = ws.upgrade().and_then(|ws| ws.read(cx).front_query());
                            match front {
                                Some(tab) if tab.read(cx).connection(cx) == Some(key.connection) => {
                                    tab.update(cx, |tab, cx| tab.set_schema(name, window, cx));
                                }
                                _ => ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_current_schema(key, name, cx)),
                            }
                            _ = ws.update(cx, |_, cx| cx.notify());
                        });
                        let menu = SchemaMenu::build(menu, key, current.clone(), &choices, &hover, pick);
                        // "Make this the default" (phase 11f): sets Opens in.
                        jnana_query::default_schema::menu_item(menu, key.connection, current.clone(), cx)
                    })
                    .on_open_change(jnana_ui::menu_open_tracker("the schema menu")),
            );
        }
        if let Some(table) = table {
            if let Some((schema, _)) = &target {
                // Not a button: a table tab's schema is its table's own.
                path = path.child("/").child(div().id("path-schema").test_support().aria_label(schema.clone()).truncate().child(schema.clone()));
            }
            path = path
                .child("/")
                .child(div().id("path-table").test_support().min_w_0().truncate().text_color(theme.foreground).child(table));
        } else if let Some(name) = tab.read(cx).location_name() {
            // Phase 12: a query or scratch tab's query name (its only
            // statement's, else the one at the cursor), last and brightest.
            path = path.child("/").child(
                div().id("path-query").test_support().aria_label(name.clone()).min_w_0().truncate().text_color(theme.foreground).child(name),
            );
        } else if let Some(file) = scripts::tab_file(&tab, cx).filter(|_| !self.is_scratch_tab(&tab)) {
            // A script: its file name, the whole path on hover. Not a scratch
            // tab: its file is named by an id, and the row stays
            // `connection / database` (DESIGN.md, module sweep).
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
        // Phase 22 (TT3): a table tab has no editor, so no editor tools or
        // Run file; its row ends with the tab's own actions (run time, Edit,
        // Raw, Copy ▾, Export…), a divider, then Open as query.
        let tools = if tab.read(cx).is_table_tab() {
            let actions = tab.update(cx, |tab, cx| tab.render_path_actions(window, cx));
            let has_actions = actions.is_some();
            h_flex()
                .flex_none()
                .gap_1()
                .items_center()
                .children(actions)
                // 1px: the hairline between the tab's actions and Open as query.
                .when(has_actions, |row| row.child(div().flex_none().w(px(1.)).h(rems(1.)).mx_1().bg(theme.border)))
                .child(
                    IconButton::in_bar("open-as-query", AppIcon::Query, "Open as query")
                        .hue(jnana_ui::Accent::TabQuery)
                        .tooltip("Open as query · the table query in a new query tab, not run")
                        .on_click(cx.listener(|this, _, window, cx| this.open_as_query(window, cx))),
                )
        } else {
            self.render_editor_tools(wrap, finding, &theme, cx)
        };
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

    /// Open as query (phase 22): the table tab in front's table query in a
    /// new query tab on its connection, not run. A no-op unless a table tab
    /// is in front.
    pub fn open_as_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab().cloned() else { return };
        let (sql, connection) = {
            let tab = tab.read(cx);
            (tab.table_query_sql(), tab.connection(cx))
        };
        let (Some(sql), Some(connection)) = (sql, connection) else { return };
        self.open_sql_on(connection, sql.to_string(), false, window, cx);
    }

    /// A query tab's editor tools in the path row: Format SQL, Word wrap,
    /// Find, then the run commands.
    fn render_editor_tools(&self, wrap: bool, finding: bool, theme: &gpui_kit::component::Theme, cx: &mut Context<Self>) -> gpui_kit::Div {
        h_flex()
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
            .child(self.render_run_commands(cx))
    }

    fn render_documents(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let terminal = self.front_terminal();
        let history = self.front_history();
        let body: AnyElement = match (self.conns.active(), self.active_tab()) {
            // No connection tab open (the first run too): the start view.
            (None, _) => div().id("no-connection").test_support().size_full().child(self.start_view.clone()).into_any_element(),
            // A terminal draws its own status header: no path bar above it.
            (Some(_), None) if terminal.is_some() => div().size_full().children(terminal).into_any_element(),
            // A history tab draws its own query header: read-only, no path bar.
            (Some(_), None) if history.is_some() => div().size_full().children(history).into_any_element(),
            (Some(_), Some(tab)) => div().size_full().child(tab.clone()).into_any_element(),
            (Some(_), None) => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(cx.theme().muted_foreground)
                .child("No open query tabs.")
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("empty-new-tab")
                                .small()
                                .label("New query tab")
                                .children(Kbd::binding_for_action(&NewTab, None, window).map(Kbd::outline))
                                .on_click(self.listener_for(ShellCommand::NewTab, cx)),
                        )
                        .child(
                            Button::new("empty-new-terminal")
                                .small()
                                .label("New terminal")
                                .children(Kbd::binding_for_action(&jnana_terminal::OpenTerminal, None, window).map(Kbd::outline))
                                .on_click(self.listener_for(ShellCommand::NewTerminal, cx)),
                        ),
                )
                .into_any_element(),
        };
        // Phase 21: the tabs are in the title bar (one bar).
        let Some(_) = self.conns.active() else {
            return v_flex().size_full().min_w_0().child(div().flex_1().min_h_0().child(body)).into_any_element();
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
            .children(self.render_location(window, cx))
            .children(self.render_apply_notice(cx))
            .child(div().flex_1().min_h_0().child(body))
            .children(restore_card);
        v_flex()
            .size_full()
            .min_w_0()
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

    /// The view rail at the window's left edge: Database and Scripts.
    /// Clicking the view in front again hides the sidebar.
    fn render_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let shown = self.shown_sidebar_view(cx);
        // With the panel hidden (⌘B), the rail's top keeps the connection's
        // engine mark, its state dot overlapping (decision 15); a click
        // opens the header as a popover.
        let connection_mark = if self.show_sidebar { None } else { self.render_rail_connection(cx) };
        // Phase 21 (decision 12): 18px icons in 36px buttons, on the rail's
        // centre line.
        let rail_icon = |icon: AppIcon| Icon::new(icon).size(jnana_ui::RAIL_ICON);
        let button = |id: &'static str, icon: AppIcon, label: &'static str, view: SidebarView, action: Box<dyn gpui_kit::Action>| {
            let selected = self.show_sidebar && shown == view;
            Button::new(id)
                .ghost()
                .w(jnana_ui::RAIL_BUTTON)
                .h(jnana_ui::RAIL_BUTTON)
                .icon(rail_icon(icon))
                .accessibility_label(label)
                .selected(selected)
                .tooltip_with_action(label, action.as_ref(), None)
                .on_click(cx.listener(move |this, _, _, cx| this.rail_click(view, cx)))
        };
        // About Jnana at the rail's foot (decision 13): the bare brand glyph
        // at 24px in a 36px button, its rows muted at rest and ink on
        // hover, the blue strip always lapis.
        let about_ink = if self.about_hovered { theme.foreground } else { theme.muted_foreground };
        let about = div()
            .id("rail-about-hover")
            .flex_none()
            .mb(px(12.))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.about_hovered != *hovered {
                    this.about_hovered = *hovered;
                    cx.notify();
                }
            }))
            .child(
                Button::new("brand-mark")
                    .ghost()
                    .w(jnana_ui::RAIL_BUTTON)
                    .h(jnana_ui::RAIL_BUTTON)
                    .accessibility_label("About Jnana")
                    .tooltip("About Jnana")
                    .child(jnana_ui::BrandMark::new("brand-mark-glyph", px(24.)).ink(about_ink))
                    .on_click(|_, window, cx| crate::preferences::open_about(window, cx)),
            );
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
            .children(connection_mark)
            .child(button("rail-connections", AppIcon::Connections, "Connections", SidebarView::Connections, Box::new(ShowConnectionsView)))
            .child(button("rail-database", AppIcon::Database, "Database", SidebarView::Database, Box::new(ShowDatabaseView)))
            .child(button("rail-scripts", AppIcon::Scripts, "Scripts", SidebarView::Scripts, Box::new(ShowScriptsView)))
            // The Agent page: once an agent has connected this run, on every
            // connection, for the rest of the run (board AG); before that,
            // while ⌘⇧A shows its empty state (AGL5).
            .when(self.agent_panel_here(cx), |d| {
                let selected = self.show_sidebar && shown == SidebarView::Agent;
                // Blue while an agent is connected, like the status bar's line.
                let connected = crate::agents::any_connected(cx);
                let icon = rail_icon(AppIcon::Agent).when(connected, |i| i.text_color(theme.primary));
                d.child(
                    Button::new("rail-agent")
                        .ghost()
                        .w(jnana_ui::RAIL_BUTTON)
                        .h(jnana_ui::RAIL_BUTTON)
                        .icon(icon)
                        .accessibility_label("Agent")
                        .selected(selected)
                        .tooltip("Agent")
                        .on_click(cx.listener(|this, _, _, cx| this.rail_click(SidebarView::Agent, cx))),
                )
            })
            .child(div().flex_1())
            .child(about)
            .into_any_element()
    }

    /// The sidebar panel. The Database view's header (its name, the
    /// connection, Refresh) sits over the schema tree; the Scripts view draws
    /// its own (with Add folder).
    fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let view = self.shown_sidebar_view(cx);
        if view == SidebarView::Agent
            && let Some(connection) = self.conns.active_id().filter(|_| self.agent_panel_here(cx))
        {
            return self.render_agent_page(connection, cx);
        }
        if view == SidebarView::Connections {
            // The page shows which connections have tabs, in tab order.
            let active = self.conns.active_id();
            let open: Vec<jnana_explorer::OpenConnection> = self
                .conns
                .tabs()
                .iter()
                .map(|t| jnana_explorer::OpenConnection { id: t.id, tabs: 1 + t.all().count(), current: Some(t.id) == active })
                .collect();
            self.connections_page.update(cx, |page, cx| page.set_open(open, cx));
            return v_flex()
                .size_full()
                .bg(theme.sidebar)
                .text_color(theme.sidebar_foreground)
                .child(self.connections_page.clone())
                .into_any_element();
        }
        if view == SidebarView::Scripts {
            return v_flex()
                .size_full()
                .bg(theme.sidebar)
                .text_color(theme.sidebar_foreground)
                .child(self.scripts_view.clone())
                .into_any_element();
        }
        // Phase 21b: the explorer draws its own PanelBar ("Database", Filter,
        // Group and sort, Refresh); the connection header above names the
        // connection and its state.
        v_flex()
            .size_full()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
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

    /// While Jnana looks for databases: "◌ Finding databases · 9 of 17 ·
    /// 19 found" and a small bar (board ConnPlusScanning); a click opens
    /// the palette at Connections, the progress at its top.
    fn render_scan_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let discovery = jnana_connections::Discovery::try_global(cx)?;
        let progress = discovery.read(cx).progress();
        if !progress.running {
            return None;
        }
        let text = format!("Finding databases · {} of {} · {} found", progress.done, progress.total, progress.found);
        let value = progress.fraction() * 100.;
        let muted = cx.theme().muted_foreground;
        Some(
            h_flex()
                .id("status-scan")
                .test_support()
                .aria_label(SharedString::from(text.clone()))
                .px_2()
                .gap_2()
                .text_xs()
                .text_color(muted)
                .cursor_default()
                .child("◌")
                .child(text)
                .child(
                    div()
                        .w(rems(4.375))
                        .child(gpui_kit::component::progress::Progress::new("status-scan-progress").xsmall().value(value)),
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_connections_palette(window, cx)))
                .into_any_element(),
        )
    }

    /// The status bar engine segment's form (QA pass 5, I08): the longest
    /// that fits the room the left side had after the `ix` segments before
    /// it, as laid out last frame. Checked again after this frame's layout
    /// (a resize lays out after render): a different answer draws again.
    fn fit_engine(&self, ix: usize, full: &str, name: &str, me: gpui_kit::WeakEntity<Self>, window: &Window) -> EngineFit {
        let rem = window.rem_size();
        let size = rems(0.75).to_pixels(rem);
        let run = window.text_style().to_run(0);
        let measure = |text: &str| {
            let run = gpui_kit::TextRun { len: text.len(), ..run.clone() };
            window.text_system().shape_line(SharedString::from(text.to_string()), size, &[run], None).width
        };
        // Padding (px_2 each side), the mark and its gap, and a little slack
        // for the font the bar is drawn in.
        let chrome = rems(2.5).to_pixels(rem);
        let (full_w, name_w) = (measure(full), measure(name));
        let gap = rems(0.5).to_pixels(rem);
        let handle = self.status_left.clone();
        let room = move || {
            // Not laid out yet (the first frame): room for all of it.
            if handle.bounds().size.width <= px(0.) {
                return Pixels::MAX;
            }
            let before: Pixels = (0..ix).filter_map(|i| handle.bounds_for_item(i)).map(|b| b.size.width + gap).fold(px(0.), |a, b| a + b);
            handle.bounds().size.width - before
        };
        let fit = EngineFit::choose(room(), chrome, full_w, name_w);
        self.status_engine_fit.set(fit);
        window.on_next_frame(move |_, cx| {
            _ = me.update(cx, |this, cx| {
                if EngineFit::choose(room(), chrome, full_w, name_w) != this.status_engine_fit.get() {
                    cx.notify();
                }
            });
        });
        fit
    }

    fn render_status_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let foreground = cx.theme().foreground;
        // Canvas terminal-offline (f1): an agent reconnecting leads the bar.
        // An agent's state never leaves the bar (transparent agency): short
        // of room it ends in "…", the whole line in its tooltip.
        let reconnecting = crate::agents::reconnect::status_line(cx).map(|line| {
            let tip = SharedString::from(line.clone());
            div()
                .id("status-agent-reconnect")
                .test_support()
                .aria_label(tip.clone())
                .px_2()
                .text_xs()
                .text_color(cx.theme().warning)
                .truncate()
                .child(line)
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        });
        let connections = ConnectionRegistry::global(cx).read(cx);
        let muted = cx.theme().muted_foreground;
        let dark = cx.theme().is_dark();
        let mut bar = FitBar { track: Some(self.status_left.clone()), ..FitBar::default() };
        if let Some(segment) = reconnecting {
            bar = bar.lead(segment);
        }
        // 11px meta text, as in the mockup's status bar.
        let segment = |text: SharedString| div().px_2().text_xs().child(text);
        let now = std::time::Instant::now();
        // The state's mark and words lead the bar, as on the tab and in the sidebar.
        let state_segment = |id: Uuid, state: ConnState, text: Option<String>, cx: &App| {
            let color = state.text_color(cx);
            let tip: SharedString = if connections.waits_for_keychain(id) {
                jnana_connections::KEYCHAIN_WAIT.into()
            } else {
                state.tooltip(crate::session::latency_of(connections, id)).into()
            };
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
        // QA Run 12 item 6: the connection whose tab is in front, at once
        // (the registry's active one lagged a switch behind when something
        // brought a tab forward without pointing the registry at it).
        let front_id = self.conns.active_id().or_else(|| connections.active());
        match front_id.map(|id| (id, connections.connection(id), connections.status(id))) {
            // Connected: a live connection, or a session published without
            // one (a simulated session in headless tests).
            Some((id, conn, status)) if conn.is_some() || status == ConnStatus::Connected => {
                // The front tab's query connection (the one it holds, else
                // its last, else the first open); its details as published,
                // so a reconnect shows its new pid.
                let key = self
                    .active_tab()
                    .and_then(|t| t.read(cx).session_key_or_primary(cx))
                    .filter(|k| k.connection == id)
                    .or_else(|| connections.primary(id))
                    .unwrap_or(SessionKey::first(id));
                // The pid names the connection the front tab holds (running
                // on it, or pinned); a tab holding none names none.
                let held = self.active_tab().and_then(|t| jnana_connections::pool_ui::front_connection(t.entity_id(), id, cx));
                let info = &connections
                    .server_info(key)
                    .cloned()
                    .or_else(|| conn.as_ref().map(|c| c.info.clone()))
                    .unwrap_or_default();
                let engine = conn.as_ref().map(|c| c.engine()).or_else(|| connections.profile(id).map(|p| p.engine)).unwrap_or(jnana_db::Engine::DEFAULT);
                // The front tab's session's link, not the connection's worst.
                let state = crate::session::derive(&connections.status(id), connections.snapshot(key).map(|s| s.link));
                let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
                let mark = connections.profile(id).map(|p| p.mark()).unwrap_or(jnana_db::EngineMark::Postgres);
                // Board CS: the status bar follows the front tab, terminals
                // included ("Terminal 1: Session lost" + Reconnect).
                let front = self.front_terminal_word(id, cx).map(|(t, w)| (t.read(cx).title().to_string(), w));
                // A terminal in front tells its own session, never a query
                // tab's behind it.
                let front_state = if front.is_some() { ConnState::Connected } else { state.clone() };
                let told = conn_line::status_line(&front_state, self.sessions.since(id, now), &name, front.as_ref().map(|(t, w)| (t.as_str(), w.clone())));
                let lost = state == ConnState::Lost || told.is_some();
                if connections.waits_for_keychain(id) {
                    bar = bar.left(state_segment(id, state, Some(jnana_connections::KEYCHAIN_WAIT.to_string()), cx));
                } else if let Some((word, text, actions)) = told {
                    // Run 12e: after the user's Esc on an open, Retry.
                    let actions = conn_line::after_a_stop(actions, self.open_stopped(id, cx));
                    bar = bar.left(cs_segment("status-connection-state", &word, text, cx));
                    for button in cs_buttons(me.clone(), id, &actions) {
                        bar = bar.right(button);
                    }
                } else {
                    bar = bar.left(state_segment(id, state, None, cx));
                    // CS row 3: another tab's lost session, named at the
                    // right end.
                    if let Some(title) = self.lost_tab_title(id, cx) {
                        bar = bar.right(cs_segment("status-lost-tab", &ConnWord::SessionLost { ago: None }, format!("{title}: Session lost"), cx));
                    }
                }
                let full_version: SharedString = info.version.clone().into();
                // A detail not known yet (server info still loading) takes no
                // room: an empty segment would leave a gap in the row.
                let known = |text: &str| (!text.trim().is_empty()).then(|| SharedString::from(text.to_string()));
                // QA pass 5 (I08): never cut mid-word. Short of room the
                // engine drops its version, then shows its mark alone (the
                // full version in its tooltip, as always).
                let engine_text = (!info.version.trim().is_empty()).then(|| {
                    let full = short_version(&info.version);
                    let name = product_name(&full, engine);
                    let fit = self.fit_engine(bar.left.len(), &full, &name, me.clone(), window);
                    match fit {
                        EngineFit::Full => Some(full),
                        EngineFit::Name => Some(name),
                        EngineFit::Mark => None,
                    }
                });
                bar = bar
                    .when_some(engine_text, |bar, text| {
                        bar.left(
                            h_flex()
                                .id("server-version")
                                .test_support()
                                .aria_label(full_version.clone())
                                .flex_none()
                                .px_2()
                                .gap_1()
                                .items_center()
                                .text_xs()
                                .text_color(foreground)
                                // The database's mark before its version (phase 11f).
                                .child(jnana_ui::engine_mark(mark).size(rems(0.75)).text_color(jnana_ui::engine_color(mark, dark)))
                                .children(text)
                                .tooltip(move |window, cx| Tooltip::new(full_version.clone()).build(window, cx)),
                        )
                    })
                    // As in the approved mockup: plain gaps, no dividers.
                    .when_some(known(&info.current_database), |bar, db| bar.left(segment(db).text_color(muted)))
                    // Run 8: a table or view tab shows its table's schema
                    // (as its path does), not its session's.
                    .when_some(
                        self.active_tab()
                            .and_then(|t| t.read(cx).table_target().map(|t| t.schema().clone()))
                            .or_else(|| connections.current_schema(key))
                            .filter(|s| s.as_ref() != info.current_database && !s.trim().is_empty()),
                        |bar, schema| bar.left(segment(schema).text_color(muted)),
                    )
                    .when_some(known(&info.current_user), |bar, user| bar.left(segment(user).text_color(muted)))
                    .when_some(held, |bar, (_, pin)| {
                        let title: SharedString = jnana_connections::pool_ui::pid_title(pin.as_ref()).into();
                        let pid = jnana_connections::session_id_label(engine, &info.session_id);
                        bar.left(
                            segment(pid.clone())
                                .id("status-pid")
                                .test_support()
                                .aria_label(pid)
                                .text_color(muted)
                                .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx)),
                        )
                    });
                // QA Run 3, D10: your transaction in a terminal (its own
                // session) shows too, the front terminal's first, whether
                // or not a terminal is in front, an agent's terminal
                // included. Not a transaction the agent owns (its BEGIN, its
                // Autocommit-off write), nor one an agent waits on (the
                // Commit bar and its status say that).
                // QA Run 12 (defect 6): released, the agent's transaction is
                // the user's.
                let agent_holds = crate::agents::hold_of(id, cx).is_some();
                let yours = |t: &Entity<jnana_terminal::TerminalTab>| {
                    let t = t.read(cx);
                    let txn = t.session_key().and_then(|k| connections.txn(k));
                    user_txn_shows(
                        txn.is_some_and(|x| !x.writes.is_empty() || x.uncounted()),
                        t.agent_own_txn().is_some() && (agent_holds || t.agent().is_some()),
                        t.commit_waiter().is_some() || t.holds_write(),
                    )
                };
                let front_terminal = self.front_terminal().filter(|t| yours(t)).and_then(|t| t.read(cx).session_key());
                let terminal_keys: Vec<SessionKey> =
                    self.terminals.iter().filter(|(c, t)| *c == id && yours(t)).filter_map(|(_, t)| t.read(cx).session_key()).collect();
                let txn_key = status_txn_key(key, front_terminal, &terminal_keys, |k| connections.txn(k).is_some());
                bar = if lost {
                    // A lost session (Manual profiles wait here): its
                    // Reconnect is already at the right end (board CS).
                    bar
                } else if let Some((key, txn)) = txn_key.and_then(|k| connections.txn(k).map(|t| (k, t))) {
                    // Writes the server holds but Jnana couldn't count say
                    // so (phase 14n), never "0 writes".
                    let text: SharedString = txn_status_text(txn.uncounted()).into();
                    let fg = cx.theme().foreground;
                    let me = me.clone();
                    bar.left(
                        h_flex()
                            .id("status-transaction")
                            .test_support()
                            .aria_label(text.clone())
                            // A click brings its tab forward with the Commit
                            // bar in view (query-owner's show_commit_bar).
                            .cursor_pointer()
                            .hover(move |s| s.text_color(fg))
                            .on_click(move |_, window, cx| {
                                _ = me.update(cx, |this, cx| this.open_commit_bar(key, window, cx));
                            })
                            .px_2()
                            .gap_1()
                            .text_xs()
                            .text_color(cx.theme().warning)
                            .child(Icon::new(AppIcon::Warning).xsmall())
                            .child(text),
                    )
                } else {
                    // The connection's commit mode, as in the mockups (Production
                    // always confirms).
                    // Board AC: the user has no Always allow of their own;
                    // the Autocommit tick is the one control.
                    let confirm = connections.profile(id).is_some_and(|p| p.confirms_commits());
                    let mode: SharedString = if confirm { "Confirm commits" } else { "Auto-commit" }.into();
                    bar.left(segment(mode.clone()).id("status-commit-mode").test_support().aria_label(mode).text_color(muted).into_any_element())
                };
                // The connection's query connections, which open the popover.
                if let Some(pool) = self.render_pool_segment(id, me.clone(), cx) {
                    bar = bar.left(pool);
                }
                // Known before running: the connection can't stop statements.
                if matches!(connections.capabilities(id).map(|c| &c.cancel), Some(jnana_db::CancelPath::Unavailable(_))) && !lost {
                    bar = bar.left(
                        div().id("status-cancel-unavailable").test_support().px_2().text_xs().text_color(muted).child("Cancel unavailable"),
                    );
                }
            }
            Some((id, _, _)) => {
                let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
                let state = crate::session::state_of(connections, id);
                if connections.waits_for_keychain(id) {
                    // Why it doesn't connect: macOS's keychain prompt waits.
                    bar = bar.left(state_segment(id, state, Some(jnana_connections::KEYCHAIN_WAIT.to_string()), cx));
                } else if let Some((word, text, actions)) = conn_line::status_line(&state, self.sessions.since(id, now), &name, None) {
                    // Board CS: the same words, mark and buttons as the
                    // switcher (idle offers Connect, row 9; Password
                    // refused, Enter password… and Retry, row 10).
                    let word = if state == ConnState::Idle && self.waits_for_click(id, cx) { ConnWord::WaitingForConnect } else { word };
                    let text = if word == ConnWord::WaitingForConnect { word.label().to_string() } else { text };
                    let actions = conn_line::after_a_stop(actions, self.open_stopped(id, cx));
                    bar = bar.left(cs_segment("status-connection-state", &word, text, cx));
                    for button in cs_buttons(me.clone(), id, &actions) {
                        bar = bar.right(button);
                    }
                }
            }
            None => bar = bar.left(segment("No connection".into()).text_color(muted)),
        }
        let limit = AppPrefs::global(cx).row_limit();
        // An AI agent connected: who, and Disconnect (docs/AGENTS.md).
        #[cfg(unix)]
        let pill_ws = cx.entity().downgrade();
        let open_pill = move |window: &mut Window, cx: &mut App| {
            _ = pill_ws.update(cx, |ws, cx| ws.open_agent_from_pill(window, cx));
        };
        let pill_words = agent_status_ui::pill_words(self, cx);
        // One running clock in the bar (QA, build 5): the agent's pill says
        // "<agent> · running 3.6 s" for its statement; the plain segment
        // below is for the user's own.
        let pill_runs = pill_words.as_ref().is_some_and(|(w, _)| w.contains(" · running "));
        if let Some(pill) = crate::agents::status_pill(pill_words, self.agent_txn_pill(cx), self.front_connection(), open_pill, cx) {
            bar = bar.right(pill);
            // While an agent is connected the bar's top line is the accent
            // colour: Jnana is being worked in (the user asked for it).
            bar = bar.border_color(cx.theme().primary);
        }
        // ER5: while the front terminal runs a statement, the bar says so,
        // ticking (the panel's 100 ms tick redraws it).
        if let Some(elapsed) = self.front_terminal().and_then(|t| t.read(cx).running_elapsed()).filter(|_| !pill_runs) {
            bar = bar.right(
                h_flex()
                    .id("status-terminal-running")
                    .test_support()
                    .aria_label(format!("Running · {}", jnana_terminal::prompt::clock(elapsed)))
                    .px_2()
                    .gap_1p5()
                    .items_center()
                    .text_xs()
                    .text_color(jnana_ui::Accent::RunTime.color(cx))
                    .child(jnana_ui::StateMark::new(jnana_ui::MarkKind::Running).tight())
                    .child(div().font_features(jnana_ui::tabular_figures()).child(jnana_terminal::prompt::running(elapsed))),
            );
        }
        if let Some(scan) = self.render_scan_status(cx) {
            bar = bar.right(scan);
        }
        if let Some(status) = self.render_save_status(cx) {
            bar = bar.right(status);
        }
        // The editor's segments (Statements, Saved, the cursor) only while
        // a query tab is in front, not a terminal or a Result history tab.
        let editor_front = self.front_terminal().is_none() && self.front_history().is_none();
        // A tab with statements lists them on ⌘E.
        if editor_front && self.active_tab().is_some_and(|t| !t.read(cx).sql(cx).trim().is_empty()) {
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
        if editor_front && self.active_tab().is_some_and(|t| t.read(cx).save_state(cx) == Some(jnana_scripts::SaveState::Saved)) {
            bar = bar.right(segment("Saved".into()).text_color(muted));
        }
        let editor_front = editor_front && self.active_tab().is_some();
        bar.when(editor_front, |bar| {
            let cursor: SharedString = format!("Ln {}, Col {}", self.cursor.0, self.cursor.1).into();
            bar.right(segment(cursor.clone()).id("status-cursor").test_support().aria_label(cursor).text_color(muted))
        })
        .right(segment(format!("Limit {} rows", fmt::count(limit as u64)).into()).text_color(muted))
        .into_any_element()
    }
}


/// The status bar's segments, built as on the kit's `StatusBar`, laid out
/// so it fits a narrow window (QA pass 2, 42: at ~550 px the bar ran out of
/// the window and lost Limit): the right side (the agent's pill, Limit)
/// keeps its width, and the left side takes what is left and clips at its
/// end. The kit's left region doesn't shrink below its content.
///
/// Never cut mid-word (QA pass 5, I08): the left side is one row whose
/// segments wrap, and the wrapped row is out of sight, so a segment that
/// doesn't fit goes whole (with the ones after it). Its width and each
/// segment's are tracked (`track`) so the engine segment can shorten first.
///
/// An agent's state is the exception (`lead`): it comes first, stays, and
/// ends in "…" when short of room; the plain segments after it give way.
#[derive(Default)]
struct FitBar {
    /// Each left segment, and whether it shrinks (an agent's state) rather
    /// than going whole.
    left: Vec<(AnyElement, bool)>,
    right: Vec<AnyElement>,
    border: Option<gpui_kit::Hsla>,
    track: Option<gpui_kit::ScrollHandle>,
}

/// The status bar's engine segment, longest first: "PostgreSQL 16.15",
/// "PostgreSQL", the mark alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EngineFit {
    Full,
    Name,
    Mark,
}

impl EngineFit {
    /// The longest form that fits `room`, given the widths of the full and
    /// short words and of the mark with its padding (`chrome`).
    fn choose(room: Pixels, chrome: Pixels, full: Pixels, name: Pixels) -> Self {
        if chrome + full <= room {
            EngineFit::Full
        } else if chrome + name <= room {
            EngineFit::Name
        } else {
            EngineFit::Mark
        }
    }
}

/// The product's name in a short version string, without its version:
/// "PostgreSQL 16.15" → "PostgreSQL", "MariaDB 11.4.2" → "MariaDB"; the
/// engine's label when none is left.
fn product_name(short: &str, engine: jnana_db::Engine) -> String {
    let words: Vec<&str> = short.split_whitespace().take_while(|w| !w.starts_with(|c: char| c.is_ascii_digit())).collect();
    if words.is_empty() { engine.label().to_string() } else { words.join(" ") }
}

impl gpui_kit::prelude::FluentBuilder for FitBar {}

impl FitBar {
    fn left(mut self, item: impl IntoElement) -> Self {
        self.left.push((item.into_any_element(), false));
        self
    }

    /// An agent's state: never hidden, truncated with "…" instead.
    fn lead(mut self, item: impl IntoElement) -> Self {
        self.left.push((item.into_any_element(), true));
        self
    }

    fn right(mut self, item: impl IntoElement) -> Self {
        self.right.push(item.into_any_element());
        self
    }

    fn border_color(mut self, color: gpui_kit::Hsla) -> Self {
        self.border = Some(color);
        self
    }

    fn into_any_element(self) -> AnyElement {
        // One row tall (an xsmall control's height): a wrapped segment is
        // below it, out of sight.
        let left = h_flex()
            .id("status-left")
            .w_full()
            .min_w_0()
            .h_5()
            .flex_wrap()
            .content_start()
            .overflow_hidden()
            .items_center()
            .gap_x_2()
            .gap_y_2()
            .when_some(self.track, |left, handle| left.track_scroll(&handle))
            .children(self.left.into_iter().map(|(l, shrinks)| match shrinks {
                // First on the row, it shrinks to the row's width and keeps
                // its line; the others wrap out of sight.
                true => div().flex_shrink(1.).min_w_0().overflow_hidden().child(l),
                false => div().flex_none().child(l),
            }));
        StatusBar::new()
            .when_some(self.border, |bar, color| bar.border_color(color))
            .child(left)
            .children(self.right.into_iter().map(|r| div().flex_none().child(r)))
            .into_any_element()
    }
}

/// The session whose open transaction the status bar's "Transaction open"
/// names (QA Run 3, D10): the front terminal's (yours) when a terminal is in
/// front, else the front tab's session `front`, else any terminal of yours
/// on the connection (`terminals`) that holds one. A terminal runs on a
/// session of its own, so `front` alone never saw it.
fn status_txn_key(front: SessionKey, front_terminal: Option<SessionKey>, terminals: &[SessionKey], open: impl Fn(SessionKey) -> bool) -> Option<SessionKey> {
    front_terminal.into_iter().chain([front]).chain(terminals.iter().copied()).find(|k| open(*k))
}

/// Whether a terminal's open transaction is the status bar's "Transaction
/// open" (QA Run 3, D10): it holds writes, the agent doesn't own it, and no
/// agent waits on it. Any terminal, an agent's included: the user can type
/// their own BEGIN there.
fn user_txn_shows(open_with_writes: bool, agent_owns: bool, agent_waits: bool) -> bool {
    open_with_writes && !agent_owns && !agent_waits
}

/// Board CS: a state in the status bar, in ConnWord's mark, words and
/// colour ("Terminal 1: Session lost · 1 min ago").
fn cs_segment(id: &'static str, word: &ConnWord, text: String, cx: &App) -> AnyElement {
    let tip = SharedString::from(text.clone());
    h_flex()
        .id(id)
        .test_support()
        .aria_label(tip.clone())
        .px_2()
        .gap_1p5()
        .items_center()
        .text_xs()
        .text_color(word.color(cx))
        .child(word.mark())
        .child(div().min_w_0().truncate().child(text))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .into_any_element()
}

/// Board CS15: the state's buttons at the status bar's right end, the same
/// as the switcher's (Connect, Reconnect, Retry, Enter password…).
fn cs_buttons(ws: WeakEntity<Workspace>, id: Uuid, actions: &[(ConnAction, conn_line::Target)]) -> Vec<AnyElement> {
    actions
        .iter()
        .enumerate()
        .map(|(i, (action, target))| {
            let (action, target, ws) = (*action, *target, ws.clone());
            let button_id = if i == 0 { SharedString::from("status-reconnect") } else { SharedString::from(format!("status-action-{i}")) };
            Button::new(button_id)
                .outline()
                .xsmall()
                .label(action.label())
                .on_click(move |_, window, cx| {
                    _ = ws.update(cx, |ws, cx| ws.run_conn_action(id, action, target, window, cx));
                })
                .into_any_element()
        })
        .collect()
}

/// The status bar's open-transaction words: "Transaction open", or
/// "Transaction open · writes not counted" when the server holds writes
/// Jnana couldn't count (phase 14n).
fn txn_status_text(uncounted: bool) -> String {
    if uncounted {
        format!("Transaction open · {}", jnana_terminal::prompt::writes_text(0, true))
    } else {
        "Transaction open".into()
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

/// "PostgreSQL 16.15 (Ubuntu 16.15-0ubuntu0.24.04.1)" → "PostgreSQL 16.15";
/// the full string stays available in a tooltip.
fn short_version(version: &str) -> String {
    let head = version.split(" (").next().unwrap_or(version);
    let head = head.split(" on ").next().unwrap_or(head);
    head.trim().to_string()
}

/// A kit dialog or sheet is open in `window`: it holds the keyboard, and
/// nothing behind it may take focus (no typing or running behind
/// Preferences or a confirmation).
pub(crate) fn overlay_open(window: &mut Window, cx: &mut App) -> bool {
    // While the window is being built (Workspace::new restoring the session
    // calls focus_front) the kit's root isn't there yet: nothing is open,
    // and asking would panic.
    if window.root::<gpui_kit::base::Root>().flatten().is_none() {
        return false;
    }
    window.has_active_dialog(cx) || window.has_active_sheet(cx)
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
        // A dialog that closes hands focus back to what had it, which may be
        // gone by then (a menu, the palette's field): focus outside the
        // window's tree with no dialog or sheet open is lost too (phase 11e).
        // The Connections page focused before its first frame isn't in the
        // last frame's tree yet: not lost.
        // Containment is checked against the last frame, so something focused
        // just before its first frame (the Connections page, a card's button,
        // the find bar, a sheet's field) is outside for one render: it gets
        // that frame's grace, and focus counts as lost only when it is still
        // outside at the next render (one more frame is asked for).
        // Never while a dialog or sheet is open (the user, 15 Dec: nothing
        // could be typed or run behind Preferences): focus lost inside one
        // stays its business (Preferences keeps its own), and the tab
        // behind gets it back only once it closes.
        let behind = overlay_open(window, cx);
        let outside = window.focused(cx).is_some() && !self.focus_handle.contains_focused(window, cx) && !behind;
        let lost = !behind && (window.focused(cx).is_none() || (outside && self.focus_outside));
        self.focus_outside = outside && !lost;
        if self.focus_outside {
            cx.defer_in(window, |_, _, cx| cx.notify());
        }
        // Focus that got behind an open dialog anyway (something focused the
        // editor or a prompt under it) is taken back: blurred, the dialog
        // (Preferences) refocuses itself, and the editor gets no keys.
        if behind && self.focus_handle.contains_focused(window, cx) {
            cx.defer_in(window, |this, window, cx| {
                if overlay_open(window, cx) && this.focus_handle.contains_focused(window, cx) {
                    window.blur(cx);
                }
            });
        }
        // Checked again when it runs: a dialog may open in between.
        if lost
            && let Some(tab) = self.active_tab().cloned()
        {
            cx.defer_in(window, move |_, window, cx| {
                if !overlay_open(window, cx) {
                    tab.focus_handle(cx).focus(window, cx);
                }
            });
        } else if lost
            && let Some(terminal) = self.front_terminal()
        {
            cx.defer_in(window, move |_, window, cx| {
                if !overlay_open(window, cx) {
                    terminal.update(cx, |t, cx| t.focus_prompt(window, cx));
                }
            });
        } else if lost
            && let Some(history) = self.front_history()
        {
            cx.defer_in(window, move |_, window, cx| {
                if !overlay_open(window, cx) {
                    history.focus_handle(cx).focus(window, cx);
                }
            });
        } else if lost && self.conns.active_id().is_none() {
            // The start view: its find field, so ⌘K and typing work at once.
            let start = self.start_view.clone();
            cx.defer_in(window, move |_, window, cx| {
                if !overlay_open(window, cx) {
                    start.focus_handle(cx).focus(window, cx);
                }
            });
        }
        let theme = cx.theme().clone();
        let rem = window.rem_size();
        let layout = PaneLayout::global(cx);
        let sidebar_width = layout.sidebar_width().unwrap_or(rems(16.5).to_pixels(rem));
        let sidebar_min = rems(12.5).to_pixels(rem);
        let sidebar_max = rems(26.25).to_pixels(rem);

        let title_bar = self.render_title_bar(window, cx);
        let documents = self.render_documents(window, cx);
        let status_bar = self.render_status_bar(window, cx);
        let rail = self.render_rail(cx);
        let header = self.render_connection_header(window, cx);
        let sidebar = self.render_sidebar(cx);

        v_flex()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.run_command(ShellCommand::NewTab, window, cx)))
            // Phase 12: Activity's Open / Run it and Show runs.
            .on_action(cx.listener(|this, a: &jnana_activity::OpenActivityQuery, window, cx| {
                this.open_query_where_it_lives(a.connection, &a.sql, a.name.as_deref(), a.run, window, cx)
            }))
            .on_action(cx.listener(|this, a: &jnana_activity::ShowActivityRuns, window, cx| this.show_query_runs(a.connection, &a.sql, window, cx)))
            .on_action(cx.listener(|this, _: &jnana_terminal::OpenTerminal, window, cx| {
                this.run_command(ShellCommand::NewTerminal, window, cx)
            }))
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
            // ⌘Y: Queries, the palette in its `!` scope (decision 8).
            .on_action(cx.listener(|this, _: &ShowHistory, window, cx| this.open_recent_queries(window, cx)))
            // Show result history: a query tab answers it itself; in a
            // terminal it is the selected block's statement (else the last
            // block's).
            .on_action(cx.listener(|this, _: &ShowStatementHistory, _, cx| {
                if let Some(terminal) = this.front_terminal() {
                    terminal.update(cx, |t, cx| {
                        let ix = t.selected_block().or_else(|| t.blocks().len().checked_sub(1));
                        if let Some(ix) = ix {
                            t.show_history(ix, cx);
                        }
                    });
                }
            }))
            .on_action(cx.listener(|this, _: &RunStatement, window, cx| {
                this.run_command(ShellCommand::RunStatement, window, cx)
            }))
            .on_action(cx.listener(|this, _: &RunScript, window, cx| this.run_command(ShellCommand::RunScript, window, cx)))
            .on_action(cx.listener(|this, _: &CancelRun, window, cx| {
                if this.dismiss_pool_popover(cx) {
                    // Esc closes the Connections popover first; the tab in
                    // front gets the keyboard back.
                    this.focus_front(window, cx);
                } else if !this.active_tab().is_some_and(|t| t.focus_handle(cx).contains_focused(window, cx)) {
                    // Run 8: Esc cancels only in the tab that runs, with the
                    // keyboard there. An Esc that closes a menu or reaches
                    // here from the sidebar or Activity cancels nothing.
                    cx.propagate();
                } else if let Some(tab) = this.active_tab().filter(|t| t.read(cx).waiting_for().is_some()).cloned() {
                    tab.update(cx, |t, cx| t.end_wait(cx));
                } else if this.active_tab().is_some_and(|t| t.read(cx).is_running()) {
                    this.cancel_run(cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ShowConnectionsView, window, cx| {
                this.show_sidebar_view(SidebarView::Connections, cx);
                this.connections_page.update(cx, |page, cx| page.refresh(cx));
                // The render fallback leaves it there (see `lost`).
                let handle = this.connections_page.read(cx).focus_handle(cx);
                handle.focus(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewTableTab, window, cx| this.run_command(ShellCommand::NewTableTab, window, cx)))
            .on_action(cx.listener(|this, _: &jnana_ui::actions::ReopenClosedTab, window, cx| {
                this.run_command(ShellCommand::ReopenClosedTab, window, cx)
            }))
            // Phase 22: the palette's Open as query (table tabs only).
            .on_action(cx.listener(|this, _: &jnana_ui::actions::OpenAsQuery, window, cx| this.open_as_query(window, cx)))
            .on_action(cx.listener(|this, action: &jnana_ui::actions::SwitchToConnection, window, cx| {
                this.switch_to_connection_n(action.0, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenSwitcher, window, cx| this.run_command(ShellCommand::OpenSwitcher, window, cx)))
            .on_action(cx.listener(|this, _: &ShowDatabaseView, window, cx| {
                this.run_command(ShellCommand::ShowDatabaseView, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowScriptsView, window, cx| {
                this.run_command(ShellCommand::ShowScriptsView, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ShowAgentActivity, window, cx| {
                this.run_command(ShellCommand::ShowAgentActivity, window, cx)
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
            // Phase 21 (decision PR): Production marks the one bar with a
            // 2 px red top edge and a red hairline under it, besides the red
            // front line (canvas 6.16 v14); never a red background. Other
            // environments keep the plain hairline.
            .child(
                TitleBar::new()
                    // One 38px bar of large tabs (decision 9).
                    .h(jnana_ui::TITLE_BAR_HEIGHT)
                    // Full screen: the window buttons' 80px inset goes
                    // (decision 17); only the inset changes.
                    .when(window.is_fullscreen(), |bar| bar.pl(px(0.)))
                    .when(self.front_environment(cx) == Some(jnana_db::Environment::Production), |bar| {
                        bar.border_t(px(2.)).border_color(theme.danger)
                    })
                    .child(title_bar),
            )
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
                                // Phase 21: the connection header above every
                                // panel's view.
                                .child(v_flex().size_full().bg(theme.sidebar).child(header).child(div().flex_1().min_h_0().child(sidebar))),
                        )
                        .child(resizable_panel().child(documents)),
                )),
            )
            .child(status_bar)
            .relative()

    }
}

/// A tab's close button: always on the tab in front, on the others only
/// while hovered. The slot keeps its width so labels never shift.
fn tab_close(group: SharedString, selected: bool, button: Button) -> impl IntoElement {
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
    fn uncounted_writes_say_so_in_the_status_bar_and_pool() {
        assert_eq!(txn_status_text(false), "Transaction open");
        assert_eq!(txn_status_text(true), "Transaction open · writes not counted");
    }

    /// QA Run 3, D10: your transaction in a terminal (its own session)
    /// reaches the status bar, terminal in front or not.
    #[test]
    fn the_status_bar_finds_your_terminals_transaction() {
        let id = uuid::Uuid::new_v4();
        let (query, term) = (SessionKey::first(id), SessionKey::new(id, jnana_db::SessionId::terminal(1)));
        assert_ne!(query, term);
        // Nothing open: no item.
        assert_eq!(status_txn_key(query, None, &[term], |_| false), None);
        // A terminal behind a query tab holds it: found.
        assert_eq!(status_txn_key(query, None, &[term], |k| k == term), Some(term));
        // The query tab's own transaction comes first when no terminal is in front.
        assert_eq!(status_txn_key(query, None, &[term], |_| true), Some(query));
        // The terminal in front: its own.
        assert_eq!(status_txn_key(query, Some(term), &[term], |_| true), Some(term));
        // Which terminal transactions count: yours with writes, in any
        // terminal. Run 3's case: your own BEGIN and write typed in the
        // agent's "Qa19Bot · Terminal 9", no agent waiting: it shows.
        assert!(user_txn_shows(true, false, false), "your transaction in an agent's terminal");
        assert!(!user_txn_shows(false, false, false), "no writes yet");
        assert!(!user_txn_shows(true, true, false), "the agent's own (its BEGIN, its Autocommit-off write)");
        assert!(!user_txn_shows(true, false, true), "an agent waits on it: the Commit bar says so");
        // The pool's copy can't use the terminal's words; they must match.
        assert_eq!(jnana_connections::pool_ui::NOT_COUNTED, jnana_terminal::prompt::NOT_COUNTED);
        assert_eq!(
            jnana_connections::pool_ui::ConnState::InTransaction(None).text(),
            format!("In transaction, {}", jnana_terminal::prompt::writes_text(0, true))
        );
    }

    /// QA pass 5 (I08): the engine shortens in steps, never mid-word.
    #[test]
    fn the_engine_shortens_in_steps() {
        assert_eq!(product_name("PostgreSQL 16.15", jnana_db::Engine::Postgres), "PostgreSQL");
        assert_eq!(product_name("MariaDB 11.4.2", jnana_db::Engine::MySql), "MariaDB");
        assert_eq!(product_name("16.15", jnana_db::Engine::Postgres), "PostgreSQL");
        let (chrome, full, name) = (px(40.), px(110.), px(70.));
        assert_eq!(EngineFit::choose(px(-30.), chrome, full, name), EngineFit::Mark, "an agent's line took the row");
        assert_eq!(EngineFit::choose(px(200.), chrome, full, name), EngineFit::Full);
        assert_eq!(EngineFit::choose(px(120.), chrome, full, name), EngineFit::Name, "the version goes first");
        assert_eq!(EngineFit::choose(px(60.), chrome, full, name), EngineFit::Mark, "then the name");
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
    }
}
