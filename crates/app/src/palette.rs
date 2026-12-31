//! The ⌘K palette (phase 5b): one box that finds every action, recent
//! query, file, table (of every open connection), open tab and saved
//! connection.
//!
//! - `index`: the items, the scopes and how they become rows (Recent view,
//!   Top hit and groups, one scope);
//! - `matcher`: fuzzy matching and the matched characters;
//! - `memory`: how often and how recently each item was picked, kept in
//!   `palette.txt` beside the preferences;
//! - `sources`: where the items come from (cached catalogs only; files are
//!   walked in the background);
//! - `commands`: the actions;
//! - `conns`: the Connections scope's rows, strip and details, as data;
//! - `actions`: a row's actions (↵, ⌘↵, the actions panel) and what they do;
//! - `preview`: what the preview pane shows;
//! - `sql_hl`: recent queries' SQL in the editor's colours;
//! - `view`: the window content and its keys.

mod actions;
mod commands;
mod conns;
mod index;
mod memory;
mod preview;
mod qnames;
mod sources;
mod sql_hl;
mod view;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, AppContext as _, ParentElement as _, Styled as _, WeakEntity, Window, rems};
use jnana_connections::ConnectionRegistry;
use jnana_ui::PaneLayout;
use jnana_ui::actions::key_binding;

pub use index::Scope;
pub use sources::{OpenConnection, OpenTabs};

use crate::workspace::Workspace;
use view::{
    CONTEXT, CloseActions, Confirm, ConfirmSecondary, CopyRow, NewConnectionHere, NextScope, PaletteView, PrevScope,
    RemoveScope, ScanAgain, SelectNext, SelectPrev, ToggleActions,
};

/// Registers the palette's key bindings. Call once at startup. They live in
/// the palette's own key context, so ⌘↵ and ⌘K inside it outrank the
/// global Run statement and Command palette bindings, and the box's own
/// keys (↑↓, Tab, ⌫ at the start) reach them because a one-line input
/// passes those on.
pub fn init(cx: &mut App) {
    let context = Some(CONTEXT);
    cx.bind_keys([
        key_binding("up", Box::new(SelectPrev), context, cx),
        key_binding("down", Box::new(SelectNext), context, cx),
        key_binding("enter", Box::new(Confirm), context, cx),
        key_binding("secondary-enter", Box::new(ConfirmSecondary), context, cx),
        key_binding("tab", Box::new(NextScope), context, cx),
        key_binding("shift-tab", Box::new(PrevScope), context, cx),
        key_binding("backspace", Box::new(RemoveScope), context, cx),
        key_binding("secondary-k", Box::new(ToggleActions), context, cx),
        key_binding("escape", Box::new(CloseActions), context, cx),
        key_binding("secondary-c", Box::new(CopyRow), context, cx),
        // The Connections scope (`+`): ⌘R scans again; ⌘N opens it, and
        // inside it opens the New connection dialog.
        key_binding("secondary-r", Box::new(ScanAgain), context, cx),
        key_binding("secondary-n", Box::new(NewConnectionHere), context, cx),
    ]);
    // Headless runs (screenshots, UI tests) never get the frame after the
    // palette opens, where the SQL highlighter is otherwise made.
    if std::env::var_os("JNANA_WARM_SQL_HIGHLIGHTER").is_some_and(|v| !v.is_empty()) {
        warm_highlighter(cx);
    }
}

/// Makes the shared SQL highlighter now (tens of ms, once per thread), so
/// Queries and SQL previews show highlighted on the palette's first
/// frame. The app makes it on the frame after the palette first opens;
/// headless windows never draw that frame, so screenshots and UI tests call
/// this (or set `JNANA_WARM_SQL_HIGHLIGHTER=1` before `init`).
#[doc(hidden)]
pub fn warm_highlighter(_cx: &mut App) {
    sql_hl::warm();
}

/// Opens the palette over the window. `open` is the window's tabs; the
/// workspace passes them in because it calls this while it is being
/// updated. The palette opens once that update is over, so it can read the
/// workspace too (the terminal in front, for its settings commands).
pub fn open_palette(workspace: WeakEntity<Workspace>, open: OpenTabs, window: &mut Window, cx: &mut App) {
    open_palette_in(workspace, Scope::All, open, window, cx);
}

/// Opens the palette in `scope`, its chip already in the box: ⌘Y opens it
/// in [`Scope::Queries`], Queries (phase 7 decision 8, renamed in phase 12); ⌘N, the +
/// after the tabs and the status bar's scan progress in
/// [`Scope::Connections`] (phase 11b), with the tab you were on before
/// selected.
pub fn open_palette_in(workspace: WeakEntity<Workspace>, scope: Scope, open: OpenTabs, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| open_now(workspace, scope, open, false, window, cx));
}

/// Opens the palette at [`Scope::Connections`] for a terminal: ⌃` with no
/// connection open (design "finding the terminal", option A). It opens as
/// [`open_palette_in`] does; picking a connection, saved or open, calls
/// `Workspace::open_terminal` on it (which connects first when needed)
/// instead of its usual open. Only this palette behaves so.
pub fn open_palette_for_terminal(workspace: WeakEntity<Workspace>, open: OpenTabs, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| open_now(workspace, Scope::Connections, open, true, window, cx));
}

thread_local! {
    /// The palette last opened, while it is open (the dialog holds it): the
    /// automation driver reads it, and [`palette_open`] asks about it.
    static OPEN_VIEW: std::cell::RefCell<Option<gpui_kit::WeakEntity<PaletteView>>> = const { std::cell::RefCell::new(None) };
}

/// Whether the command palette is open (its dialog still holds it), so a
/// hold can say "the palette is open" rather than "a dialog" (Run 8). The
/// workspace's `user_is_deciding` asks this when an overlay is open.
pub fn palette_open(_cx: &App) -> bool {
    OPEN_VIEW.with(|slot| slot.borrow().as_ref().is_some_and(|v| v.upgrade().is_some()))
}

/// What the open palette shows (debug builds: the automation driver's
/// palette_read); `None` when no palette is open.
#[cfg(debug_assertions)]
pub(crate) fn open_snapshot(cx: &App) -> Option<serde_json::Value> {
    let view = OPEN_VIEW.with(|slot| slot.borrow().as_ref().and_then(|v| v.upgrade()))?;
    Some(view.read(cx).snapshot(cx))
}

/// The terminal in front, as the terminal settings commands name it.
fn front_terminal(workspace: &WeakEntity<Workspace>, cx: &App) -> Option<commands::FrontTerminal> {
    let terminal = workspace.upgrade()?.read(cx).front_terminal()?;
    let terminal = terminal.read(cx);
    let connection = ConnectionRegistry::global(cx).read(cx).profile(terminal.connection()).map(|p| p.display_name());
    Some(commands::FrontTerminal { name: terminal.title().to_string(), connection: connection.unwrap_or_default() })
}

/// The tab in front is a table tab (its query tab, not a terminal or a page).
fn front_table_tab(workspace: &WeakEntity<Workspace>, cx: &App) -> bool {
    workspace.upgrade().and_then(|ws| ws.read(cx).front_query()).is_some_and(|tab| tab.read(cx).is_table_tab())
}

/// The last scan found DBeaver but couldn't read it, or some of its scripts
/// are missing: the palette offers Import from DBeaver… (the one place that
/// asks).
fn dbeaver_import_wanted(cx: &App) -> bool {
    jnana_connections::Discovery::try_global(cx).is_some_and(|d| {
        let d = d.read(cx);
        d.dbeaver_unread() || d.scripts_missing() > 0
    })
}

fn open_now(workspace: WeakEntity<Workspace>, scope: Scope, open: OpenTabs, for_terminal: bool, window: &mut Window, cx: &mut App) {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let front_name = open.active.and_then(|id| registry.profile(id).map(|p| p.display_name()));
    let dock = PaneLayout::global(cx).output_dock();
    let dark = cx.theme().is_dark();
    let terminal = front_terminal(&workspace, cx);
    let agent_activity = workspace.upgrade().is_some_and(|ws| ws.read(cx).agent_activity_available(cx));
    // Phase 22: Open as query only while a table tab is in front.
    let table_tab = front_table_tab(&workspace, cx);
    let mut commands =
        commands::all(front_name.as_deref(), dock, dark, terminal.as_ref(), dbeaver_import_wanted(cx), agent_activity, table_tab);
    // "Schema of orders", beside the table tab's other commands.
    if let Some(table) = workspace.upgrade().and_then(|ws| ws.read(cx).front_query()).and_then(|tab| tab.read(cx).table_target().map(|t| t.name().clone())) {
        let at = commands.iter().position(|c| c.id == "open-as-query").map_or(commands.len(), |ix| ix + 1);
        commands.insert(at, commands::schema_of_table(&table));
    }
    // Phase 35: "Edit schema of orders" for a table in front (not a view),
    // and "New table in public" on a connection.
    if let Some(ws) = workspace.upgrade() {
        let ws = ws.read(cx);
        if let Some((connection, target)) = ws.front_table(cx)
            && ws.is_a_table(connection, target.schema(), target.name(), cx)
        {
            commands.push(commands::edit_schema_of_table(target.name()));
        }
        if let Some(schema) = ws.front_connection().and_then(|c| ws.own_schema(c, cx)) {
            commands.push(commands::new_table_in(&schema));
        }
    }
    // Not offered for a tab that can't be renamed (scratch, table).
    if workspace.upgrade().is_some_and(|ws| !ws.read(cx).front_can_rename(cx)) {
        commands.retain(|c| c.id != "rename-tab");
    }
    // An Edit schema tab has no Table details to show: the pane command is
    // its own panel's, by that name, or is not there.
    let details_off = workspace.upgrade().is_some_and(|ws| ws.read(cx).details_unavailable());
    if details_off {
        commands.retain(|c| c.id != "choose-details");
        match workspace.upgrade().and_then(|ws| ws.read(cx).page_panel_title(cx)) {
            Some(title) => {
                for command in commands.iter_mut().filter(|c| c.id == "toggle-details") {
                    command.label = title.clone();
                }
            }
            None => commands.retain(|c| c.id != "toggle-details"),
        }
    }
    // Only while the status bar offers it.
    if let Some(name) = workspace.upgrade().and_then(|ws| ws.read(cx).closed_connection_name(cx)) {
        commands.insert(0, commands::reopen_connection(&name));
    }
    let view = cx.new(|cx| {
        let mut view = PaletteView::new(workspace, open, commands, scope, window, cx);
        view.set_for_terminal(for_terminal);
        view.set_details_off(details_off);
        view
    });
    OPEN_VIEW.with(|slot| *slot.borrow_mut() = Some(view.downgrade()));
    // 960px, as drawn.
    let width = rems(64.).to_pixels(window.rem_size());
    let first = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            view.read(cx).focus_handle(cx).focus(window, cx);
        }
        dialog.w(width).p_0().close_button(false).child(view.clone())
    });
}
