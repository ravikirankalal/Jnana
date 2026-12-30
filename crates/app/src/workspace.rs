//! The window shell: connection tabs in the title bar, the sidebar slot, each
//! connection's query tabs, and the status bar. Everything under the query
//! tab bar belongs to the tab in front: its path bar (with Run, Explain and
//! Cancel), its editor and output, and the inspector at the right edge, which
//! shows the table of the front table tab (or of the last one used). Feature
//! behavior stays in the feature crates; this view only routes commands to
//! them.
//!
//! This file owns `Workspace` (its state, construction, tab and connection
//! management, commands) and the `Render` impl; each rendering concern lives
//! in a child:
//! - `tab_chrome.rs`: the title bar and the query tab row.
//! - `tab_widths.rs`: the tab row's one width policy (labels, scrolling).
//! - `path_bar.rs`: the path bar and the document body under the row.
//! - `rail.rs`: the view rail and the sidebar panel.
//! - `status_bar.rs`: the status bar and its fit rules.
//! - `update_ui.rs`: the "Update ready" item and the restart to update.
//! - `panels_follow.rs`: which side panels follow who works in which tab.
//! - `side_panel.rs`: what stands at the right edge and whether it is open.
//! - `details_choice.rs`: which table Table details is about.
//! - the other children (`connection.rs`, `files.rs`, `terminal_ui.rs`,
//!   `agent_*_ui.rs`, ...) each own one feature's part of the shell.
//!
//! Not here: new rendering of a bar or panel, or a feature's shell glue; add
//! it to the child that owns that concern, or a new child.

mod agent_status_ui;
mod agent_ui;
mod panels_follow;
mod path_bar;
mod rail;
mod status_bar;
mod tab_chrome;
mod tab_drag;
mod tab_widths;
use status_bar::EngineFit;
use tab_chrome::tab_close;
pub(crate) use tab_chrome::query_tab_mark;
mod bar_end_ui;
mod bar_order;
mod conn_line;
mod connection;
mod deciding;
mod details_choice;
mod disconnect_ui;
mod edit_ui;
mod files;
mod header_ui;
pub(crate) mod leaving;
mod menu_search;
mod menu_ui;
mod merge_ui;
mod pool_ui;
mod reopen_ui;
mod restore_ui;
mod schema_ui;
mod scratch_ui;
mod side_panel;
mod start_page;
mod terminal_ui;
mod update_ui;
pub(crate) use scratch_ui::append_sql;
pub use deciding::Deciding;

use gpui_kit::base::TestSupportExt as _;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _, TitleBar, WindowExt as _,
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
    CancelRun, CloseTab, ExplainAnalyze, ExplainStatement, FormatSql,
    NavigateBack, NavigateForward, NewConnection, NewTab, OpenPalette, OpenPreferences,
    QUERY_CONTEXT, RenameTab, RunScript, RunStatement, ShowHistory, ToggleDetails, ToggleSidebar,
    ShowConnectionsView, ShowDatabaseView, ShowScriptsView, NewTableTab,
};
use jnana_ui::{AppIcon, AppPrefs, IconButton, PaneLayout, Shortcut};
use uuid::Uuid;

use jnana_explorer::{Explorer, Inspector, TableName};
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
    /// The palette's "New connection…": the first page, in the documents'
    /// place.
    ShowStartPage,
    Preferences,
    ToggleSidebar,
    ToggleActivity,
    /// Closes the query tab in front (⌘W).
    CloseTab,
    /// Closes the connection tab in front, asking first when work would be lost.
    CloseConnection,
    /// Reopens the connection just closed, while the status bar offers it.
    ReopenConnection,
    /// Shows or hides the inspector at the window's right edge (⌘I).
    ToggleDetails,
    /// Table details with its list of tables open (⌘⇧I).
    ChooseDetailsTable,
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
    /// Moves the tab in front one place left (right) in its bar; it stays in
    /// front (board tabs-reorder: ⌘⌥← / ⌘⌥→, Ctrl+Shift+PageUp / PageDown).
    MoveTabLeft,
    MoveTabRight,
    /// Phase 21: reopens the tab closed last on the current connection (⌘⇧T).
    ReopenClosedTab,
    /// Phase 34: the schema tab of the table the table tab in front shows.
    ShowSchema,
    /// Phase 35: the Edit schema tab of the table in front.
    EditSchema,
    /// Phase 35: the Edit schema page for a table to be created.
    NewTable,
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
    /// Preferences > About, checking for an update at once. It has no GPUI
    /// action on purpose: nothing outside the window can ask for it.
    CheckForUpdates,
    /// The Report a problem dialog. No GPUI action, for the same reason.
    ReportProblem,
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
/// Title-bar width that is not for tabs, used only for the first frame,
/// before the bar's real places are measured (see `BarMeasure`): the macOS
/// window buttons, sidebar and back/forward, the drag room, the tab count,
/// tab list and ⋯ (board PL f2), Table details and the Preferences gear at
/// the right end (canvas 7.13), and the title bar's own padding. Every
/// later frame derives the strip's room from the layout itself.
const TITLE_BAR_RESERVED_REMS: f32 = 29.;
/// The empty title bar always left before the right-end buttons, to drag
/// the window by: a 22px sliver at the 15px base. It was 96px (canvas 7.13),
/// which a full strip left unused beside the buttons; with few tabs the
/// room after them is still all drag room.
const TITLE_BAR_DRAG_REMS: f32 = 1.5;

/// The bar's width after the tabs that is not for them: the "+" (24px) and
/// its ▾ (20px, 4px of it over the "+"), as drawn: measured 38.5px (20 Dec,
/// tab_strip tests). The kit's own 12px `last_empty_space` after the tabs is
/// set to nothing in tab_chrome.rs; it was the gap before the "+".
const QUERY_TAB_BAR_RESERVED_REMS: f32 = 2.57;
/// The pinned scratch tab in front of the strip: its icon, insets and the
/// hairline after it (never shortened, never scrolled): measured 58px (20 Dec,
/// tab_strip tests).
const QUERY_TAB_SCRATCH_REMS: f32 = 3.87;
/// A tab behind the front one: its width besides its label, whatever its
/// kind: the 4px inset and the 16px icon (less the 8px taken back), the
/// kit's 16px title padding at each end (all of the end one taken back, and
/// 7px of the start one: the title sits 5px from the icon), and the two 4px
/// gaps: 29px by that count, but measured in the headless layout (20 Dec,
/// tab_strip tests: a query and a table tab, short and long titles) a tab
/// behind the front one is 46.4px wider than its label, so the constant is
/// that measure. To it the policy adds the room for the ✕ that shows on hover
/// (`jnana_ui::TAB_CLOSE_ROOM`, 4px; 12px after a state mark), which the tab
/// has hovered or not, and [`QUERY_TAB_MARK_REMS`] for a mark.
const QUERY_TAB_CHROME_REMS: f32 = 3.1;
/// What a state mark adds to a tab's width: 3.75px, since the kit's padding
/// after the title takes the rest of its slot.
const QUERY_TAB_MARK_REMS: f32 = 0.25;
/// The close button in the flow of a front tab with no menu (schema, Edit
/// schema): its 1.25rem box and 0.25rem after it.
const QUERY_TAB_CLOSE_REMS: f32 = 1.5;
/// An agent's terminal tab also carries the bare bot after its icon.
const QUERY_TAB_AGENT_REMS: f32 = 1.35;
/// A query or terminal tab in front also has its menu chevron and its close
/// button in the flow: 40.5px as measured (20 Dec), not the 44px of 20px and
/// 24px.
const QUERY_TAB_MENU_REMS: f32 = 2.7;
/// Tabs behind the front one shrink no further than 120px (board PR);
/// below it the row scrolls.
const QUERY_TAB_MIN_REMS: f32 = 8.;
/// The tab in front keeps its whole name; only an absurd one is cut, past
/// 600px of text.
const QUERY_TAB_FRONT_MAX_REMS: f32 = 40.;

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
    /// Who was last followed by the side panels, and where
    /// (`panels_follow.rs`).
    panels: panels_follow::Following<EntityId>,
    /// While set, tabs brought forward move no panel.
    panels_held: bool,
    /// Each connection's panels as it was left, open or remembered, and the
    /// connection whose panels show now.
    panel_states: HashMap<Uuid, crate::restore::SavedPanels>,
    panels_of: Option<Uuid>,
    /// Connections opened fresh that the user has not acted in yet.
    fresh_panels: HashSet<Uuid>,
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
    /// Where the title bar's strip and its right end really are (last
    /// frame): the strip stops where the bar's end begins.
    title_bar_measure: Rc<Cell<tab_chrome::BarMeasure>>,
    /// The counts of tabs out of view (left, right) the strip's chips were
    /// drawn with; a frame whose layout counts otherwise draws once more.
    hidden_tabs_drawn: Rc<Cell<(usize, usize)>>,
    /// Where a dragged bar tab would land, as of the pointer's last move over
    /// the strip (board tabs-reorder); drawn only while a drag is under way.
    tab_drag: tab_drag::TabDrag,
    /// What each bar tab showed as its label at the last frame (for the
    /// headless tests).
    tab_labels_shown: std::cell::RefCell<Vec<(EntityId, SharedString)>>,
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
    /// The table the user chose for Table details, per connection: it stays
    /// while tabs change. Not kept over a restart (details_choice.rs).
    chosen_details: HashMap<Uuid, TableName>,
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
    /// The connection just closed: the status bar says so and offers
    /// Reopen until the user opens a connection or a tab, or runs.
    closed_note: Option<Uuid>,
    /// Reopen was asked for (it may still wait for a password).
    reopening: bool,
    /// The Restore card's "Connect nfs-prod" has the default focus.
    restore_focus: FocusHandle,
    restore_focus_first: Rc<Cell<bool>>,
    /// The start view (no connection tab open): saved and found
    /// connections, the scan's places (boards `ConnStart*`).
    start_view: Entity<jnana_connections::StartView>,
    /// The start view over open tabs (`start_page.rs`).
    start_page: Option<start_page::StartPage>,
    /// Whether it was in sight at the last frame.
    start_view_shown: bool,
    connect_box: Entity<jnana_connections::ConnectBox>,
    /// The side panel's Connections page (⌘⇧O).
    connections_page: Entity<jnana_explorer::ConnectionsPage>,
    /// The query tab that last started a run on each connection: session
    /// notices go to it (else to the connection's front tab).
    last_ran: HashMap<SessionKey, gpui_kit::WeakEntity<QueryTab>>,
    /// The status bar's Connections popover is open for this connection.
    pool_popover: Option<Uuid>,
    /// The status bar's "Update ready" popover is open.
    update_popover: bool,
    _subscriptions: Vec<Subscription>,
    query_subscriptions: HashMap<EntityId, Subscription>,
    /// Terminal tabs, each with its connection, in the order they opened;
    /// the bar shows them in `bar_order`, among the other tabs.
    terminals: Vec<(Uuid, Entity<jnana_terminal::TerminalTab>)>,
    terminal_subscriptions: HashMap<EntityId, Subscription>,
    /// Schema tabs (phase 34), each with its connection, in the order they
    /// opened; the bar shows them in `bar_order`, among the other tabs.
    schemas: Vec<(Uuid, Entity<jnana_schema::SchemaTab>)>,
    schema_subscriptions: HashMap<EntityId, Subscription>,
    /// Edit schema tabs (phase 35), likewise.
    edits: Vec<(Uuid, Entity<jnana_schema::EditSchemaTab>)>,
    edit_subscriptions: HashMap<EntityId, Subscription>,
    /// Edit schema tabs whose panel Jnana opened and the user has not closed
    /// (side_panel.rs).
    page_opened: HashSet<EntityId>,
    /// The height of their lower part, one for all, kept across starts.
    split_share: jnana_ui::system::DraftShare,
    /// The width of the tab's area as last drawn: a panel without room
    /// beside it lies over the tab.
    documents_width: Option<gpui_kit::Pixels>,
    rail_mark: rail::RailMark,
    /// Each terminal's number on its connection ("Terminal 3"), given when
    /// it opens and kept for its whole life: closing another never renames it.
    terminal_numbers: HashMap<EntityId, usize>,
    /// Each connection's bar order after its scratch tab: query, file,
    /// table and terminal tabs alike, in the order they opened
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
            Intent::OpenTable { connection, schema, name } => self.open_table(*connection, schema.clone(), name.clone(), window, cx),
            Intent::OpenSql { connection, sql, run } => self.open_sql_on(*connection, sql.clone(), *run, window, cx),
            Intent::OpenSchema { connection, schema, name } => self.open_schema_tab(*connection, schema.clone(), name.clone(), window, cx),
            Intent::EditSchema { connection, schema, name, column } => {
                self.open_edit_schema(*connection, schema.clone(), name.clone(), column.clone(), window, cx)
            }
            Intent::NewTable { connection, schema } => self.open_new_table(*connection, schema.clone(), window, cx),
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
            Intent::OpenConnection(id) => {
                self.pressed_to_open(*id, cx);
                self.open_connection(*id, window, cx);
            }
            // Nothing is kept for the next tab either.
            Intent::ShowDetails { .. } if self.details_unavailable() => {}
            Intent::ShowDetails { connection, schema, name } => {
                let (connection, schema, name) = (*connection, schema.clone(), name.clone());
                // "Table details" on a table is a choice of it.
                self.choose_details(connection, schema.clone(), name.clone(), cx);
                self.inspector.update(cx, |inspector, cx| inspector.show(connection, schema, name, cx));
                self.set_inspector_visible(true, cx);
            }
            Intent::HideDetails => self.set_inspector_visible(false, cx),
            Intent::ChooseDetails { .. } if self.details_unavailable() => {}
            Intent::ChooseDetails { connection, schema, name } => {
                self.choose_details(*connection, schema.clone(), name.clone(), cx);
                self.sync_table_context(cx);
            }
            Intent::FollowTabs { connection } => self.follow_tabs(*connection, cx),
            Intent::FoldFrequentlyUsed(folded) => {
                let folded = *folded;
                PaneLayout::update(cx, |layout| layout.set_frequent_folded(folded));
                self.inspector.update(cx, |inspector, cx| inspector.set_often_folded(folded, cx));
            }
            Intent::FoldAllColumns(folded) => {
                let folded = *folded;
                PaneLayout::update(cx, |layout| layout.set_all_columns_folded(folded));
                self.inspector.update(cx, |inspector, cx| inspector.set_all_folded(folded, cx));
            }
            Intent::GoToTab(TabTarget::LastTableTab) => self.go_to_last_table_tab(window, cx),
            Intent::GoToTab(TabTarget::Tab(id)) => self.show_tab(*id, window, cx),
            Intent::InsertText(text) => {
                // Never into a table tab: it has no editor to take it.
                if let Some(tab) = self.active_tab().cloned().filter(|tab| !tab.read(cx).is_table_tab()) {
                    tab.update(cx, |tab, cx| tab.insert_at_cursor(text, window, cx));
                }
            }
            // The sheet reads the workspace (the copy's open tabs): opened
            // after this update.
            Intent::CompareConnections { a, b } => {
                let (a, b) = (*a, *b);
                window.defer(cx, move |window, cx| crate::merge::open_sheet(a, b, window, cx));
            }
        }
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::typing::watch(cx);
        let explorer = cx.new(|cx| Explorer::new(window, cx));
        let inspector = cx.new(|cx| Inspector::new(window, cx));
        let (folded, all_folded) = (PaneLayout::global(cx).is_frequent_folded(), PaneLayout::global(cx).is_all_columns_folded());
        inspector.update(cx, |inspector, cx| {
            inspector.set_often_folded(folded, cx);
            inspector.set_all_folded(all_folded, cx);
        });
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
            // Another window has the keys now: no key-up comes here.
            cx.observe_window_activation(window, |_, window, _| {
                if !window.is_window_active() {
                    jnana_db::stop_keys_released();
                }
            }),
            // A key that stops a statement, going down (and repeating): a
            // held one is never a second Stop. Its going up is heard on the
            // root element.
            cx.intercept_keystrokes(|e, _, _| {
                if let Some(key) = stop_key(&e.keystroke) {
                    jnana_db::stop_key_down(key);
                }
            }),
            // Any quit (the menu, ⌘Q, or the system asking, e.g. AppleScript's
            // quit, which skips the Quit action): write the session while its
            // transactions are still open, so the next launch says what the
            // quit rolled back (14j), then write nothing more.
            cx.on_app_quit(|this, cx| {
                this.save_for_leaving(cx);
                jnana_query::abandon_exports(cx);
                this.leaving = true;
                // A statement still at its server is in History as sent, its
                // end unknown. Only the local file is waited for.
                if let Some(history) = jnana_connections::StatementLog::try_global(cx).and_then(|log| log.read(cx).history()) {
                    history.record_unfinished();
                }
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
            // An SSH tunnel asks or stops asking: the card of what a person
            // just pressed for opens (never one nobody pressed for), and the
            // places that wait are drawn again.
            cx.observe_in(&jnana_connections::SshAsks::global(cx), window, |_, _, window, cx| {
                window.defer(cx, jnana_connections::attend_ssh);
                cx.notify();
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
                    RegistryEvent::ReconnectNeedsAsking(id) => this.request_reconnect(*id, window, cx),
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
                    this.chosen_details.remove(&id);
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
                // A merged-away copy is not a deleted one: its tabs wait for
                // `Merged`, which may be announced after this (the pass at
                // start runs in the same update as the list's load).
                let merged_away = |id: Uuid| {
                    let to = profiles.read(cx).resolve(id);
                    to != id && known.contains(&to)
                };
                let removed = this.conns.retain(|id| known.contains(&id) || merged_away(id));
                // A renamed connection's scratch tab follows its name.
                this.sync_scratch_titles(cx);
                // A deleted profile's settings (and credentials) go too.
                this.applied.retain(|id, _| known.contains(id));
                if !removed.is_empty() {
                    for tab in removed {
                        log::info!("connection closed with its tabs: its profile is gone ({})", tab.id);
                        let terminals = this.terminals_of(tab.id);
                        crate::agents::closing::connection_gone(tab.id, crate::agents::closing::Gone::Deleted, &terminals, &tab.strip(), window, cx);
                        this.drop_disconnected(&tab.strip(), cx);
                        this.drop_terminals(tab.id, false, cx);
                        this.drop_schemas(tab.id);
                        this.drop_edits(tab.id);
                        this.recheck_holds(tab.id, cx);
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
                    workspace.update(cx, |this, cx| {
                        this.pressed_to_open(id, cx);
                        this.open_connection(id, window, cx);
                    });
                }
            },
            cx,
        );
        // The start view says where to go (Connect on a row); the shell goes.
        let start_view = cx.new(|cx| jnana_connections::StartView::new(window, cx));
        subscriptions.push(cx.subscribe_in(&start_view, window, |this, _, intent: &Intent, window, cx| {
            this.handle_intent(intent, window, cx)
        }));
        // An SSH tunnel's connect, told over the tabs in front.
        let connect_box = cx.new(jnana_connections::ConnectBox::new);
        // The Connections page asks; the shell goes.
        let connections_page = cx.new(|cx| jnana_explorer::ConnectionsPage::new(window, cx));
        subscriptions.push(cx.subscribe_in(&connections_page, window, |this, _, event: &jnana_explorer::ConnectionsPageEvent, window, cx| {
            use jnana_explorer::ConnectionsPageEvent as E;
            match event {
                E::Open(id) => {
                    this.pressed_to_open(*id, cx);
                    this.open_connection(*id, window, cx);
                    this.leave_connections_panel(*id, cx);
                }
                E::NewQueryTab(id) => this.open_sql_on(*id, String::new(), false, window, cx),
                E::NewTerminal(id) => {
                    this.pressed_to_open(*id, cx);
                    this.open_terminal(Some(*id), window, cx);
                }
                E::EndSession(id) => this.request_disconnect(*id, window, cx),
                E::Close(id) => this.request_close_connection(*id, window, cx),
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
        // A ready update shows in the status bar; Preferences asks to
        // restart into it.
        let updater = crate::update::updater(cx);
        subscriptions.push(cx.observe(&updater, |this, _, cx| {
            // With its item gone (a failed check, say), the popover is not
            // open either: a flag left set would hold agents' actions back.
            if !Self::has_update_item(cx) {
                this.update_popover = false;
            }
            cx.notify();
        }));
        subscriptions.push(cx.subscribe_in(&updater, window, |this, _, _: &crate::update::RestartRequested, window, cx| {
            this.restart_to_update(window, cx)
        }));
        // Crash reports: the question, until it is answered (once the
        // window is up).
        cx.defer_in(window, |_, window, cx| crate::reporting::ask(window, cx));
        // The rail's mark: a commit or rollback in flight.
        subscriptions.push(cx.observe(&jnana_query::txn::Transactions::global(cx), |this, _, cx| this.sync_rail_mark(cx)));
        // The scan's progress in the status bar and the dot on +.
        if let Some(discovery) = jnana_connections::Discovery::try_global(cx) {
            subscriptions.push(cx.observe(&discovery, |_, _, cx| cx.notify()));
        }
        let layout = PaneLayout::global(cx);
        let (show_sidebar, show_inspector) = (layout.is_sidebar_visible(), layout.is_inspector_visible());
        let split_share = jnana_ui::system::DraftShare::kept(layout.draft_split());
        let mut this = Self {
            focus_handle: cx.focus_handle(),
            focus_outside: false,
            explorer,
            scripts_view,
            sidebar_view: SidebarView::default(),
            agent_page_closed: Default::default(),
            agent_forced: false,
            panels: Default::default(),
            panels_held: false,
            panel_states: HashMap::new(),
            panels_of: None,
            fresh_panels: HashSet::new(),
            agent_block_memo: HashMap::new(),
            save_status: None,
            save_status_clear: None,
            query_tabs_scroll: gpui_kit::ScrollHandle::new(),
            query_tabs_shown: std::cell::Cell::new(None),
            title_bar_measure: Rc::new(Cell::new(tab_chrome::BarMeasure::default())),
            hidden_tabs_drawn: Rc::new(Cell::new((0, 0))),
            tab_drag: tab_drag::TabDrag::default(),
            tab_labels_shown: std::cell::RefCell::new(Vec::new()),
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
            chosen_details: HashMap::new(),
            schema_hover: Rc::default(),
            rename_subscription: None,
            cursor: (1, 1),
            switcher: None,
            switcher_refresh: None,
            switcher_trigger: cx.focus_handle(),
            closed_tabs: Vec::new(),
            closed_at: Vec::new(),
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
            closed_note: None,
            reopening: false,
            restore_focus: cx.focus_handle(),
            restore_focus_first: Rc::new(Cell::new(true)),
            start_view,
            start_page: None,
            start_view_shown: false,
            connect_box,
            connections_page,
            last_ran: HashMap::new(),
            pool_popover: None,
            update_popover: false,
            _subscriptions: subscriptions,
            query_subscriptions: HashMap::new(),
            terminals: Vec::new(),
            terminal_subscriptions: HashMap::new(),
            schemas: Vec::new(),
            schema_subscriptions: HashMap::new(),
            edits: Vec::new(),
            edit_subscriptions: HashMap::new(),
            page_opened: HashSet::new(),
            split_share,
            documents_width: None,
            rail_mark: Default::default(),
            terminal_numbers: HashMap::new(),
            bar_order: HashMap::new(),
            merged_open: HashMap::new(),
        };
        // Phase 30: the close button and a Quit from a dialog ask this window.
        Self::watch_leaving(window, cx);
        crate::menus::follow_full_screen(window, cx);
        // What was open comes back, without connecting by itself.
        this.restore_on_launch(window, cx);
        this.start_panels(cx);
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
        self.show_inspector && !self.details_unavailable()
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
        self.shown_view_for(self.conns.active_id(), cx)
    }

    /// The view the sidebar shows with connection `front` in front.
    fn shown_view_for(&self, front: Option<Uuid>, cx: &App) -> SidebarView {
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
    ///
    /// The person's way in: it may ask for a password, and that press may
    /// send a refused SSH one again. An agent's is
    /// [`Self::open_connection_unasked`].
    pub fn open_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.arriving(window, cx, |this, window, cx| this.open_connection_now(id, window, cx));
    }

    /// [`Self::open_connection`] for an agent (and the debug automation): one
    /// that waits for the user is left alone, so nothing is asked, pressed or
    /// sent in their name.
    pub(crate) fn open_connection_unasked(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        if !jnana_connections::password_prompt::waits_for_the_user(id, cx) {
            self.open_connection(id, window, cx);
        }
    }

    fn open_connection_now(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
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
        self.leave_start_page(cx);
        // Opened by the user: saved connections list last used first (not
        // the registry's own first connect at launch, which is dropped).
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.touch(id, cx));
        if self.open_conn_tab(id, window, cx) {
            // Without a scratch file it opens an unsaved tab and says why.
            self.ensure_scratch_tab(id, false, window, cx);
        }
        // Brought forward by the user: it connects, restored tabs included
        // (a waiting Production connection still waits for its click).
        self.bring_forward(id, cx);
        self.focus_front(window, cx);
        self.persist_session(cx);
        cx.notify();
    }

    fn select_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.arriving(window, cx, |this, window, cx| {
            if this.conns.activate(id) {
                this.leave_start_page(cx);
                this.pressed_to_open(id, cx);
                this.bring_forward(id, cx);
                this.sync_open_tables(cx);
                this.focus_front(window, cx);
                this.persist_session(cx);
                cx.notify();
            }
        });
    }

    /// Closes the connection's tabs and ends its session (the question, when
    /// there is one, is answered). Its tabs are always remembered, so that
    /// opening it again brings them back; only closing a tab forgets it.
    fn close_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        // What was typed is on disk before anything goes.
        if let Err(why) = self.keep_typed(id, cx) {
            self.say_not_closed(id, &why, window, cx);
            return;
        }
        log::info!("connection closed with its tabs ({id}): tabs remembered");
        self.remember_tabs(id, cx);
        let Some(tab) = self.conns.close(id) else { return };
        self.drop_disconnected(&tab.strip(), cx);
        self.drop_terminals(id, true, cx);
        self.drop_schemas(id);
        self.drop_edits(id);
        self.recheck_holds(id, cx);
        self.held.remove(&id);
        self.applied.remove(&id);
        self.apply_pending.remove(&id);
        self.sessions.forget(id);
        txn::forget_connection(id, cx);
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.disconnect(id, cx));
        self.restored.retain(|r| *r != id);
        // Closed from the Connections panel: the user stays in it.
        let in_panel = self.show_sidebar && self.sidebar_view == SidebarView::Connections;
        self.sync_active(window, cx);
        // The last one: the start view, with the Connections panel beside it.
        if in_panel || self.conns.tabs().is_empty() {
            self.sidebar_view = SidebarView::Connections;
            self.show_sidebar = true;
            self.connections_page.update(cx, |page, cx| page.refresh(cx));
        }
        self.closed_note = Some(id);
        self.reopening = false;
        self.persist_session(cx);
        cx.notify();
    }

    /// The name of the connection just closed, while Reopen is offered.
    pub fn closed_connection_name(&self, cx: &App) -> Option<String> {
        let id = self.closed_note?;
        ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name())
    }

    /// Reopen: the connection just closed, as it was left.
    pub fn reopen_closed_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.closed_note else { return };
        self.reopening = true;
        self.pressed_to_open(id, cx);
        self.open_connection(id, window, cx);
    }

    /// The user did something else: Reopen is offered no longer. Not for an
    /// agent's work, nor for what Jnana restores.
    pub(super) fn dismiss_closed_note(&mut self, cx: &mut Context<Self>) {
        if !self.panels_held && !self.restoring && self.closed_note.take().is_some() {
            self.reopening = false;
            cx.notify();
        }
    }

    /// Points the global active connection at the tab in front (or at none).
    fn sync_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The connection in front closed: the next one is arrived at.
        let arrived = self.panels_of != self.conns.active_id();
        self.holding_panels(|this| {
            match this.conns.active_id() {
                Some(id) => this.point_at(id, cx),
                None => ConnectionRegistry::global(cx).update(cx, |c, cx| c.clear_active(cx)),
            }
            this.focus_front(window, cx);
        });
        if arrived {
            self.settle_arrival(cx);
        }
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

    /// The user opening a table or view (a click in the sidebar, the palette,
    /// a reopened tab, the automation driver): counted once for Frequently
    /// opened, then its tab. The tab's own table query is not in History
    /// (Jnana wrote it), so an open is never also counted as a run. An
    /// agent's open is not the user's and uses [`Self::open_table_tab`].
    pub fn open_table(&mut self, connection: Uuid, schema: SharedString, name: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(history) = jnana_connections::StatementLog::global(cx).read(cx).history() {
            history.record_table_open(connection, &schema, &name);
            self.explorer.update(cx, |explorer, cx| explorer.table_opened(cx));
        }
        self.open_table_tab(connection, schema, name, window, cx);
        // Chosen again while in front already.
        self.user_acted(cx);
    }

    /// The table tab of `target` on `connection` (its home table, whatever
    /// its trail shows): one already on it, else one that can go back
    /// without asking.
    pub(crate) fn find_table_tab(&self, connection: Uuid, target: &TableTarget, cx: &App) -> Option<Entity<QueryTab>> {
        let of: Vec<&Entity<QueryTab>> = self.conns.get(connection)?.all().filter(|q| q.read(cx).home_target() == Some(target)).collect();
        of.iter()
            .find(|q| q.read(cx).stop_at() == 0)
            .or_else(|| of.iter().find(|q| q.read(cx).may_leave_stop(cx)))
            .or(of.first())
            .map(|q| (*q).clone())
    }

    /// Brings the table tab of `schema.name` on `connection` to the front, at
    /// the start of its trail, opening one (which runs its table query) when
    /// there is none. A table is the home of one tab per connection.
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
        let existing = self.find_table_tab(connection, &target, cx);
        self.leave_start_page(cx);
        if let Some(tab) = existing {
            self.conns.show_query(&tab);
            ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
            self.sync_open_tables(cx);
            self.focus_front(window, cx);
            // Chosen again after following a key: back to the start.
            tab.update(cx, |tab, cx| tab.go_to_stop(0, window, cx));
            cx.notify();
            return;
        }
        self.open_conn_tab(connection, window, cx);
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
        let tab = cx.new(|cx| QueryTab::new_table(connection, target, window, cx));
        self.add_tab(connection, tab, window, cx);
    }

    /// A followed key in a tab of its own, filtered: always a new one, so a
    /// tab already open on the table is never filtered again. `note`: what it
    /// means when no row comes. A landing is no recent view, and is not
    /// counted for Frequently opened.
    pub fn open_followed(
        &mut self,
        connection: Uuid,
        target: TableTarget,
        filters: Vec<jnana_db::sql::Filter>,
        note: Option<jnana_query::EmptyNote>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ConnectionRegistry::global(cx).read(cx).profile(connection).is_none() {
            return;
        }
        self.leave_start_page(cx);
        self.open_conn_tab(connection, window, cx);
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
        let tab = cx.new(|cx| QueryTab::new_table(connection, target, window, cx));
        // Before its first run, which is still queued: it runs filtered, and
        // is a landing from the start.
        let state = jnana_query::TableState { filters, ..Default::default() };
        tab.update(cx, |tab, cx| {
            tab.set_table_state(state, window, cx);
            tab.results_controls().update(cx, |controls, cx| controls.set_landing(note, cx));
        });
        self.add_tab(connection, tab, window, cx);
    }

    /// Brings the table tab the inspector's details come from to the front.
    fn go_to_last_table_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.conns.active_id().and_then(|id| self.last_table_tab_of(id)) else { return };
        if self.conns.show_query(&tab) {
            self.leave_start_page(cx);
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
        // A schema or Edit schema tab in front is about its table, as a table
        // tab is.
        let page_front = self.front_schema().is_some() || self.front_edit().is_some();
        let schema_front = self.front_table(cx).filter(|_| page_front).map(|(_, target)| target);
        // A table tab has no editor: Table details offers no Insert, and a
        // double-click on a column does nothing (TT15). Nor has a schema tab.
        let can_insert = !page_front && !self.active_tab().is_some_and(|tab| tab.read(cx).is_table_tab());
        self.inspector.update(cx, |inspector, cx| inspector.set_can_insert(can_insert, cx));
        let details_off = self.details_unavailable();
        self.explorer.update(cx, |explorer, _| explorer.set_details_off(details_off));
        crate::menus::name_details(self.page_panel_title(cx), cx);
        self.sync_page_panel(cx);
        self.save_split(cx);
        let Some(connection) = self.conns.active_id() else {
            self.sync_details(None, None, cx);
            self.explorer.update(cx, |explorer, cx| explorer.reveal_table(None, cx));
            self.sync_scripts(cx);
            return;
        };
        let front = self.active_tab().cloned();
        let own = front.as_ref().and_then(|tab| tab.read(cx).table_target().cloned().map(|t| (tab.entity_id(), t)));
        let (target, from_tab) = match own {
            _ if schema_front.is_some() => (schema_front, None),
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
        // With no tab to follow, what this connection's tree has selected.
        let followed = match &object {
            Some((_, schema, name)) => Some((schema.clone(), name.clone())),
            None => self.explorer.read(cx).selected_object(cx).filter(|o| o.0 == connection).map(|(_, schema, name)| (schema, name)),
        };
        let followed = followed.map(|(schema, name)| jnana_explorer::TableName { schema, name });
        self.sync_details(followed, from_tab, cx);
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
            (Some(tab), None) => tab.read(cx).home_target().map(|t| t.name().clone()),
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
        // Another panel is the tab's: the first page goes with its own.
        if view != SidebarView::Connections {
            self.leave_start_page(cx);
        }
        if view == SidebarView::Connections
            && let Some(front) = self.conns.active_id()
        {
            self.keep_view(front, cx);
        }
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
        self.panels_chosen(cx);
        self.persist_session(cx);
        cx.notify();
    }

    /// A rail button: shows its view, or hides the sidebar when that view
    /// is already showing.
    fn rail_click(&mut self, view: SidebarView, cx: &mut Context<Self>) {
        if self.start_page.is_some() {
            if view != SidebarView::Connections {
                self.show_sidebar_view(view, cx);
            }
        } else if self.show_sidebar && self.shown_sidebar_view(cx) == view {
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
        self.panels_chosen(cx);
        self.persist_session(cx);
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
        // A schema tab in front is read again too.
        if let Some(tab) = self.front_schema() {
            tab.update(cx, |tab, cx| tab.refresh(cx));
        }
        if let Some(tab) = self.front_edit() {
            tab.update(cx, |tab, cx| tab.refresh(cx));
        }
    }

    /// Puts a new query tab in front on `connection`.
    fn add_tab(&mut self, connection: Uuid, tab: Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.conns.add_query(connection, tab.clone()) {
            return;
        }
        // After the bar's last tab, whatever its kind.
        self.place_in_bar(connection, tab.entity_id());
        self.dismiss_closed_note(cx);
        self.wire_tab(&tab, window, cx);
    }

    /// Follows a tab just put in the strip (a query tab or a scratch tab)
    /// and brings what shows it up to date.
    fn wire_tab(&mut self, tab: &Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        // A new tab is what the user (or an agent in front of them) sees.
        self.leave_start_page(cx);
        cx.observe(tab, |this, _, cx| this.sync_rail_mark(cx)).detach();
        let subscription = cx.subscribe_in(tab, window, |this, tab, event: &QueryTabEvent, window, cx| {
            let tab = tab.clone();
            if let QueryTabEvent::CursorMoved { line, col } = event
                && this.active_tab() == Some(&tab)
            {
                this.cursor = (*line, *col);
                // The user typing or moving in this editor is acting in
                // the tab.
                if crate::typing::user_typing(window, cx) && tab.read(cx).editor().focus_handle(cx).is_focused(window) {
                    this.user_acted(cx);
                }
            }
            if matches!(event, QueryTabEvent::FileChanged | QueryTabEvent::SaveStateChanged) {
                this.sync_scripts(cx);
                // The status bar says what can't be saved.
                cx.notify();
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
            // A run of the user's ends the offer to reopen; a table's own
            // read is not one.
            if matches!(event, QueryTabEvent::RunningChanged) {
                let t = tab.read(cx);
                if t.is_running() && !t.is_agent_run() && !t.is_table_tab() {
                    this.dismiss_closed_note(cx);
                }
            }
            // Its trail shows another table: the inspector and the sidebar
            // point at that one.
            if matches!(event, QueryTabEvent::StopChanged) && this.active_tab() == Some(&tab) {
                this.sync_table_context(cx);
            }
            // The waiting panel's links: the connection's popover, a tab.
            match event {
                QueryTabEvent::ShowConnections(id) => this.show_pool_popover(*id, window, cx),
                QueryTabEvent::ShowTab(tab) => this.show_tab(*tab, window, cx),
                // Phase 33: a followed key in a new tab. `said` names the
                // trail's rows, and a new tab has no trail.
                QueryTabEvent::OpenFollowed { target, filters, note, .. } => {
                    if let Some(connection) = tab.read(cx).connection(cx) {
                        this.open_followed(connection, target.clone(), filters.clone(), note.clone(), window, cx);
                    }
                }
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
                // Canvas agent-allow: the chip's Preferences link. Board
                // AC: the user has no Always allow of their own.
                QueryTabEvent::OpenAllowances { .. } => crate::preferences::open_agent_preferences(window, cx),
                // 17l: Stop code run on a file or table tab's strip.
                QueryTabEvent::StopCodeRun { run } => {
                    if let Some(id) = jnana_db::CodeRunId::parse(run) {
                        crate::agents::code::stop_run(id, jnana_db::agents::code_runs::StoppedBy::User, cx);
                    }
                }
                QueryTabEvent::StopAgentCall => {
                    crate::agents::user_stop(&tab, cx);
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
            // An agent's running call never opens it again (`tab_return`).
            crate::agents::tab_return::note_closed_tab(q.entity_id(), cx);
            self.last_table_tab.retain(|_, id| *id != q.entity_id());
            self.query_subscriptions.remove(&q.entity_id());
            self.nav.remove(q.entity_id());
            self.unseen.remove(&q.entity_id());
            self.last_ran.retain(|_, tab| tab.entity_id() != q.entity_id());
        }
    }

    /// [`Self::drop_queries`] for the tabs of a connection the user
    /// disconnected or removed: a run cut short says so.
    fn drop_disconnected(&mut self, queries: &[Entity<QueryTab>], cx: &mut Context<Self>) {
        for q in queries {
            q.update(cx, |t, cx| t.leave_run_for(jnana_query::Left::Disconnected, cx));
        }
        self.drop_queries(queries, cx);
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
            self.leave_start_page(cx);
            self.focus_front(window, cx);
            // Chosen, in front already or not.
            self.user_acted(cx);
            cx.notify();
        }
    }

    /// Focuses the query tab in front and shows its cursor in the status bar.
    fn focus_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An open dialog or sheet (Preferences, a confirmation) keeps the
        // keyboard: what comes forward behind it (an agent's terminal, a
        // switched tab) is brought forward but not focused, so nothing can
        // be typed or run behind it. Closing it hands focus back.
        // So does the first page over the tabs: its field keeps the keys.
        let behind = overlay_open(window, cx) || self.start_page_open();
        self.sync_connection_panels(cx);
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
            self.user_came(cx);
            return;
        }
        // A schema tab takes the keyboard, so finding a column works.
        if let Some(schema) = self.front_schema() {
            self.cursor = (1, 1);
            self.nav.visit(schema.entity_id());
            if !behind {
                schema.focus_handle(cx).focus(window, cx);
            }
            self.sync_table_context(cx);
            self.user_came(cx);
            return;
        }
        // So does an Edit schema tab, so its grid's keys work.
        if let Some(edit) = self.front_edit() {
            self.cursor = (1, 1);
            self.nav.visit(edit.entity_id());
            if !behind {
                edit.focus_handle(cx).focus(window, cx);
            }
            self.sync_table_context(cx);
            self.user_came(cx);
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
                    // With no connection the first page's field has the
                    // keys, never the bare window: what is typed next (and
                    // its Enter) must reach it.
                    if self.start_view_showing() {
                        self.start_view.focus_handle(cx).focus(window, cx);
                    } else {
                        self.focus_handle.focus(window, cx);
                    }
                }
            }
        }
        self.sync_table_context(cx);
        self.user_came(cx);
    }

    /// Runs a shell command; the single owner of what each entry point does.
    pub fn run_command(&mut self, command: ShellCommand, window: &mut Window, cx: &mut Context<Self>) {
        if self.covered(command, window, cx) {
            return;
        }
        match command {
            ShellCommand::ShowStartPage => self.show_start_page(window, cx),
            ShellCommand::RunStatement => {
                if let Some(tab) = self.active_tab().cloned() {
                    self.user_acted(cx);
                    tab.update(cx, |tab, cx| tab.run_statement(window, cx));
                }
            }
            ShellCommand::RunScript => {
                if let Some(tab) = self.active_tab().cloned() {
                    self.user_acted(cx);
                    tab.update(cx, |tab, cx| tab.run_script(window, cx));
                }
            }
            ShellCommand::NewTab => self.new_tab(window, cx),
            // No connection open: pick one in ⌘K first (terminal discovery, A).
            ShellCommand::NewTerminal if self.conns.active_id().is_none() => {
                let open = self.palette_tabs();
                crate::palette::open_palette_for_terminal(cx.entity().downgrade(), open, window, cx);
            }
            ShellCommand::NewTerminal => {
                if let Some(id) = self.conns.active_id() {
                    self.pressed_to_open(id, cx);
                }
                self.open_terminal(None, window, cx);
            }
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
            ShellCommand::ShowSchema => self.show_schema_of_front(window, cx),
            ShellCommand::EditSchema => self.edit_schema_of_front(window, cx),
            ShellCommand::NewTable => {
                if let Some(connection) = self.conns.active_id() {
                    self.open_new_table(connection, None, window, cx);
                }
            }
            ShellCommand::CloseTab => {
                log::info!("tab close asked: \u{2318}W / Close tab command (front tab)");
                if let Some(terminal) = self.front_terminal() {
                    self.request_close_terminal(&terminal, window, cx);
                } else if let Some(schema) = self.front_schema() {
                    self.close_schema(&schema, window, cx);
                } else if let Some(edit) = self.front_edit() {
                    self.request_close_edit(&edit, window, cx);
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
            ShellCommand::ReopenConnection => self.reopen_closed_connection(window, cx),
            ShellCommand::NewConnection => self.open_connections_palette(window, cx),
            ShellCommand::Preferences => crate::preferences::open_preferences(window, cx),
            ShellCommand::ToggleSidebar => self.set_sidebar_visible(!self.show_sidebar, cx),
            ShellCommand::ShowDatabaseView => self.show_sidebar_view(SidebarView::Database, cx),
            ShellCommand::ShowScriptsView => self.show_sidebar_view(SidebarView::Scripts, cx),
            // ⌘⇧A (phase 20, EP1): the panel, its list focused, the waiting
            // step selected when one waits.
            ShellCommand::ShowAgentActivity => self.open_agent_activity(window, cx),
            ShellCommand::CheckForUpdates => {
                crate::preferences::open_about(window, cx);
                crate::update::updater(cx).update(cx, |u, cx| u.check_now(cx));
            }
            ShellCommand::ReportProblem => crate::reporting::report_problem(window, cx),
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
            ShellCommand::ToggleDetails => self.toggle_inspector(window, cx),
            ShellCommand::ChooseDetailsTable => self.choose_details_table(window, cx),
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
                if let Some(terminal) = self.front_terminal() {
                    self.rename_terminal(terminal, window, cx);
                } else if let Some(tab) = self.active_tab().cloned() {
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
            ShellCommand::MoveTabLeft => _ = self.move_front_tab(-1, cx),
            ShellCommand::MoveTabRight => _ = self.move_front_tab(1, cx),
            ShellCommand::ToggleActivity => {
                // Phase 29: Activity is the first tab of the output; this
                // goes to it, and back to the result.
                if let Some(tab) = self.active_tab().cloned() {
                    tab.update(cx, |tab, cx| tab.toggle_activity(window, cx));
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
        if self.details_unavailable() {
            return;
        }
        self.show_inspector = visible;
        // Closing the panel ends this connection's chosen table; the tree's
        // selection may have moved since it was last told.
        if !visible && let Some(connection) = self.conns.active_id() {
            self.chosen_details.remove(&connection);
        }
        self.sync_table_context(cx);
        PaneLayout::update(cx, |layout| layout.set_inspector_visible(visible));
        self.panels_chosen(cx);
        self.persist_session(cx);
        cx.notify();
    }

    /// Shows or hides the inspector (⌘I).
    fn toggle_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.toggle_page_panel(window, cx) {
            return;
        }
        self.set_inspector_visible(!self.show_inspector, cx);
    }

    /// The table tab in front, when its trail has a table before (or after)
    /// the one on show: Back (or Forward) goes there first. With it, that
    /// table's name.
    fn trail_step(&self, forward: bool, cx: &App) -> Option<(Entity<QueryTab>, SharedString)> {
        if self.start_page_open() || self.front_terminal().is_some() {
            return None;
        }
        let tab = self.active_tab()?;
        let t = tab.read(cx);
        let to = if forward { t.stop_at() + 1 } else { t.stop_at().checked_sub(1)? };
        let name = t.stops().get(to)?.target().name().clone();
        Some((tab.clone(), name))
    }

    /// Whether Back (or Forward) has anywhere to go.
    fn can_navigate(&self, forward: bool, cx: &App) -> bool {
        self.trail_step(forward, cx).is_some() || if forward { self.nav.can_go_forward() } else { self.nav.can_go_back() }
    }

    /// Back (or forward): along the front table tab's trail while it has
    /// somewhere to go, then to the query tab visited before (or after),
    /// bringing its connection forward when it is another one.
    fn navigate(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((tab, _)) = self.trail_step(forward, cx) {
            tab.update(cx, |tab, cx| if forward { tab.step_forward(window, cx) } else { tab.step_back(window, cx) });
            self.user_acted(cx);
            cx.notify();
            return;
        }
        loop {
            let next = if forward { self.nav.forward() } else { self.nav.back() };
            let Some(id) = next else { return };
            self.leave_start_page(cx);
            // A terminal, schema or Edit schema tab visited comes back as well.
            if self.show_terminal(id, window, cx) || self.show_schema(id, window, cx) || self.show_edit(id, window, cx) {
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
        self.leave_start_page(cx);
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

    /// Whether the user names `tab`: a scratch tab is named after its
    /// connection and a table tab after its table.
    pub(crate) fn can_rename(&self, tab: &Entity<QueryTab>, cx: &App) -> bool {
        !self.is_scratch_tab(tab) && !tab.read(cx).is_table_tab()
    }

    /// Whether the tab in front can be renamed: any terminal, else the query
    /// tab by [`Self::can_rename`].
    pub(crate) fn front_can_rename(&self, cx: &App) -> bool {
        self.front_terminal().is_some() || self.active_tab().is_some_and(|tab| self.can_rename(tab, cx))
    }

    /// Asks for a terminal tab's new name; an empty one goes back to the name
    /// Jnana gives it.
    pub fn rename_terminal(&mut self, tab: Entity<jnana_terminal::TerminalTab>, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.terminal_bar_title(&tab, cx);
        let shown = current.clone();
        let tab = tab.downgrade();
        let apply = move |name: SharedString, cx: &mut App| {
            // Left as it was, it stays whoever's name it was.
            if name != shown {
                _ = tab.update(cx, |tab, cx| tab.set_given_name(&name, None, cx));
            }
        };
        self.ask_tab_name(current, "Leave it empty to go back to the name Jnana gives it.", apply, window, cx);
    }

    /// Asks for the query tab's new name (F2). A script is named after its
    /// file, so its file is renamed (the Scripts tree follows); a tab without
    /// a file gets the name as its title, and an empty name goes back to the
    /// title its SQL gives it. Nothing for a tab that can't be renamed.
    pub fn rename_tab(&mut self, tab: Entity<QueryTab>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_rename(&tab, cx) {
            return;
        }
        if scripts::tab_file(&tab, cx).is_some() {
            self.ask_script_name(tab, files::ScriptName::Rename, window, cx);
            return;
        }
        let current = tab.read(cx).title();
        let tab = tab.downgrade();
        let apply = move |name: SharedString, cx: &mut App| {
            _ = tab.update(cx, |tab, cx| tab.set_custom_title(Some(name), cx));
        };
        self.ask_tab_name(current, "Leave it empty to name the tab after its SQL again.", apply, window, cx);
    }

    /// The Rename tab dialog, over `current`; `hint` says what an empty name
    /// does.
    fn ask_tab_name(
        &mut self,
        current: SharedString,
        hint: &'static str,
        apply: impl Fn(SharedString, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(current));
        input.update(cx, |input, cx| input.select_all(window, cx));
        let apply = {
            let input = input.clone();
            let apply = Rc::new(apply);
            move |window: &mut Window, cx: &mut App| {
                let name: SharedString = input.read(cx).value().to_string().into();
                apply(name, cx);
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
                                .child(hint),
                        ),
                )
                .footer(jnana_ui::system::Answers::new(
                    DialogFooter::new()
                        .child(Button::new("rename-cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(
                            Button::new("rename-ok")
                                .primary()
                                .label("Rename")
                                .on_click(move |_, window, cx| apply(window, cx)),
                        ),
                ))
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
        // Another tab's grid edits not committed: it asks first, one by one.
        let edited = self
            .conns
            .locate(tab)
            .and_then(|(connection, _)| self.conns.get(connection))
            .and_then(|c| c.strip().into_iter().find(|q| q != tab && q.read(cx).has_unapplied_edits(cx)));
        if let Some(other) = edited {
            self.conns.show_query(&other);
            self.focus_front(window, cx);
            let this = cx.entity().downgrade();
            let kept = tab.clone();
            other.update(cx, |t, cx| {
                t.ask_before_closing(move |window, cx| _ = this.update(cx, |this, cx| this.close_other_tabs(&kept, window, cx)), window, cx)
            });
            return;
        }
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
        // Cancel), as closing it alone does; before them, each whose save
        // fails, one at a time.
        let mut others = self.conns.locate(tab).and_then(|(connection, _)| self.conns.get(connection)).map(|c| c.strip()).unwrap_or_default();
        others.retain(|q| q != tab && !self.is_scratch_tab(q));
        for other in others {
            let Some(reason) = other.update(cx, |t, cx| t.save_for_close(cx)) else { continue };
            self.conns.show_query(&other);
            self.focus_front(window, cx);
            cx.notify();
            let (kept, close) = (tab.clone(), other.clone());
            self.ask_over_failed_save(&other, &reason, window, cx, move |this, window, cx| {
                this.close_query_tab(&close, window, cx);
                this.close_other_tabs_now(&kept, window, cx);
            });
            return;
        }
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
        // Schema tabs are other tabs too.
        let schemas = self.conns.locate(tab).map(|(connection, _)| self.schemas_of(connection)).unwrap_or_default();
        for schema in &schemas {
            self.note_closed_schema(schema, cx);
        }
        let edits = self.conns.locate(tab).map(|(connection, _)| self.edits_of(connection)).unwrap_or_default();
        let removed = self.conns.remove_others(tab);
        if removed.is_empty() && schemas.is_empty() && edits.is_empty() {
            return;
        }
        for schema in &schemas {
            log::info!("tab closed: schema tab \u{201C}{}\u{201D} (Close other tabs)", schema.read(cx).title());
            self.forget_schema(schema.entity_id());
        }
        for q in &removed {
            log::info!("tab closed: query tab \u{201C}{}\u{201D} (Close other tabs)", q.read(cx).title());
        }
        self.drop_queries(&removed, cx);
        self.sync_open_tables(cx);
        self.focus_front(window, cx);
        // Last: one with a draft asks, and one being applied stays.
        self.close_edit_tabs(edits, window, cx);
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
    pub(crate) fn dispatch_to_tab(&mut self, action: &dyn gpui_kit::Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.start_page_open() {
            self.show_note(start_page::COVERED, window, cx);
        } else if let Some(tab) = self.active_tab() {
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

}

/// The name of `key` when it is one that stops a statement.
fn stop_key(key: &gpui_kit::Keystroke) -> Option<&'static str> {
    match key.key.as_str() {
        "escape" => Some("Esc"),
        "c" if key.modifiers.control => Some("⌃C"),
        _ => None,
    }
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
        // The bare window with the first page in sight is focus lost too: what
        // is typed would reach no field (a tab closed by a launch-time pass,
        // a dialog that handed the keys back to the window).
        let parked = self.start_view_showing() && self.focus_handle.is_focused(window);
        let lost = !behind && (window.focused(cx).is_none() || parked || (outside && self.focus_outside));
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
        self.sync_start_view(window, cx);
        // Checked again when it runs: a dialog may open in between.
        if lost && self.start_view_showing() {
            // The start view: its find field, so ⌘K and typing work at once.
            let start = self.start_view.clone();
            cx.defer_in(window, move |_, window, cx| {
                if !overlay_open(window, cx) {
                    start.focus_handle(cx).focus(window, cx);
                }
            });
        } else if lost
            && let Some(tab) = self.active_tab().cloned()
        {
            cx.defer_in(window, move |_, window, cx| {
                if !overlay_open(window, cx) {
                    tab.focus_handle(cx).focus(window, cx);
                }
            });
        } else if lost
            && let Some(schema) = self.front_schema()
        {
            cx.defer_in(window, move |_, window, cx| {
                if !overlay_open(window, cx) {
                    schema.focus_handle(cx).focus(window, cx);
                }
            });
        } else if lost
            && let Some(edit) = self.front_edit()
        {
            cx.defer_in(window, move |_, window, cx| {
                if !overlay_open(window, cx) {
                    edit.focus_handle(cx).focus(window, cx);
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
        }
        let theme = cx.theme().clone();
        let rem = window.rem_size();
        let layout = PaneLayout::global(cx);
        let sidebar_width = layout.sidebar_width().unwrap_or(rems(16.5).to_pixels(rem));
        let sidebar_min = rems(12.5).to_pixels(rem);
        let sidebar_max = rems(26.25).to_pixels(rem);

        let title_bar = self.render_title_bar(window, cx);
        let documents = self.render_documents(window, cx);
        // Over the documents: the front connection's tunnel connect.
        let front = self.conns.active_id().filter(|_| self.start_page.is_none());
        self.connect_box.update(cx, |shown, _| shown.set_front(front));
        let documents = v_flex().size_full().child(self.connect_box.clone()).child(div().flex_1().min_h_0().child(documents));
        let status_bar = self.render_status_bar(window, cx);
        let rail = self.render_rail(cx);
        let header = self.render_connection_header(window, cx);
        let sidebar = self.render_sidebar(window, cx);

        let root = v_flex()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .capture_key_up(|e: &gpui_kit::KeyUpEvent, _, _| {
                // ⌃ may be let go before the C.
                match e.keystroke.key.as_str() {
                    "escape" => jnana_db::stop_key_up("Esc"),
                    "c" => jnana_db::stop_key_up("⌃C"),
                    _ => {}
                }
            })
            // Phase 12: Activity's Open / Run it.
            .on_action(cx.listener(|this, a: &jnana_activity::OpenActivityQuery, window, cx| {
                this.open_query_where_it_lives(a.connection, &a.sql, a.name.as_deref(), a.run, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NewConnection, window, cx| {
                this.run_command(ShellCommand::NewConnection, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenPreferences, window, cx| {
                this.run_command(ShellCommand::Preferences, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| {
                this.run_command(ShellCommand::ToggleSidebar, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(window, cx)))
            // ⌘Y: Queries, the palette in its `!` scope (decision 8).
            .on_action(cx.listener(|this, _: &ShowHistory, window, cx| this.open_recent_queries(window, cx)))
            .on_action(cx.listener(|this, _: &RunStatement, window, cx| {
                this.run_command(ShellCommand::RunStatement, window, cx)
            }))
            .on_action(cx.listener(|this, _: &RunScript, window, cx| this.run_command(ShellCommand::RunScript, window, cx)))
            .on_action(cx.listener(|this, _: &CancelRun, window, cx| {
                if this.dismiss_pool_popover(cx) {
                    // Esc closes the Connections popover first; the tab in
                    // front gets the keyboard back.
                    this.focus_front(window, cx);
                } else if this.start_page.is_some() {
                    this.return_from_start_page(window, cx);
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
                // Beside the first page it is there already, and what the
                // panel showed before stays kept.
                if this.start_page.is_none() {
                    this.show_sidebar_view(SidebarView::Connections, cx);
                }
                this.connections_page.update(cx, |page, cx| page.refresh(cx));
                // The render fallback leaves it there (see `lost`).
                let handle = this.connections_page.read(cx).focus_handle(cx);
                handle.focus(window, cx);
            }))
            // Phase 22: the palette's Open as query (table tabs only).
            .on_action(cx.listener(|this, _: &jnana_ui::actions::OpenAsQuery, window, cx| this.open_as_query(window, cx)))
            .on_action(cx.listener(|this, action: &jnana_ui::actions::SwitchToConnection, window, cx| {
                this.switch_to_connection_n(action.0, window, cx)
            }))
            // Quit, closing the window and the menu bar's other items:
            // `menu_handlers` and `leaving.rs`.
            .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, window, cx| this.on_drop_paths(paths, window, cx)))
            // Phase 21 (decision PR): Production marks the one bar with a
            // 2 px red top edge and a red hairline under it, besides the red
            // front line (canvas 6.16 v14); never a red background. Other
            // environments keep the plain hairline.
            .child(
                TitleBar::new()
                    // One 38px bar of large tabs (decision 9).
                    .h(jnana_ui::TITLE_BAR_HEIGHT)
                    // Off macOS the bar draws the close button, which would
                    // otherwise remove the window without saving.
                    .on_close_window(cx.listener(|this, _, window, cx| this.request_quit(window, cx)))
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
                        // It is told once, when the drag is over: a narrow
                        // panel's shorter words need a drawing of their own.
                        .on_resize(|state, window, cx| {
                            if let Some(width) = state.read(cx).sizes().first().copied() {
                                PaneLayout::update(cx, |layout| layout.set_sidebar_width(width));
                                window.refresh();
                            }
                        })
                        .child(
                            resizable_panel()
                                .visible(self.sidebar_drawn())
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
            .relative();
        self.menu_handlers(root, window, cx)
    }
}

