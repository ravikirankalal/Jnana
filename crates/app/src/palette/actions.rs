//! What a palette row's actions are and what each one does: the default
//! (↵), the secondary (⌘↵), Copy and the others in the row's actions panel
//! (⌘K inside the palette). The view decides which row and when; this
//! module goes where the row points, through the workspace.

use std::collections::HashMap;
use std::path::Path;

use gpui_kit::{App, ClipboardItem, Context, Entity, EntityId, Focusable as _, SharedString, WeakEntity, Window};
use jnana_connections::ConnectionRegistry;
use jnana_db::RunSource;
use jnana_query::QueryTab;
use jnana_ui::AppIcon;
use jnana_ui::intent::{Intent, TabTarget};
use uuid::Uuid;

use super::commands::{PaletteCommand, Route};
use super::conns::{ConnGroup, Sign};
use super::index::{Item, Kind, Target};
use super::sources;
use crate::workspace::Workspace;

/// What a row's action does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowAction {
    Primary,
    Secondary,
    Copy,
    /// Rename query… on its comment, where the query lives (phase 12).
    RenameQuery,
    ShowDetails,
    /// A table's schema tab (phase 34).
    OpenSchema,
    /// A table's Edit schema tab (phase 35).
    EditSchema,
    /// Connections: Edit connection… opened at the password (no password
    /// that works).
    EnterPassword,
    Duplicate,
    NewTerminal,
    Disconnect,
    /// Try a found connection's sign-in again.
    TryAgain,
    /// Move to group…: the group list, or a new name (phase 11f).
    MoveToGroup,
    /// "Merge with {other}…": the merge sheet for a connection saved twice
    /// (phase 15f), kept-both pairs included. The index is the twin's in
    /// `ConnInfo::twins`: a connection saved three times has two.
    MergeWith(usize),
}

/// One entry of a row's actions panel.
pub struct ActionEntry {
    pub action: RowAction,
    pub label: SharedString,
    pub icon: AppIcon,
    /// The keystroke shown, as GPUI parses it.
    pub key: Option<&'static str>,
    /// A divider above it, setting it apart from the entries before.
    pub separated: bool,
    /// The footer's shorter label ("Edit" for Edit connection…).
    pub short: Option<&'static str>,
}

fn entry(action: RowAction, label: impl Into<SharedString>, icon: AppIcon, key: Option<&'static str>) -> ActionEntry {
    ActionEntry { action, label: label.into(), icon, key, separated: false, short: None }
}

/// A connection's actions (boards `ConnPlusMenu`, `ConnPlusSwitch`,
/// `ConnPlusScanning`, `ConnGroups`): open ones switch, the others connect,
/// or, with no password that works, open Edit at the password. Found ones
/// have no actions of their own (phase 11f: they are just connections).
fn connection_actions(item: &Item) -> Vec<ActionEntry> {
    use RowAction as A;
    let Some(info) = item.conn.as_ref() else { return Vec::new() };
    let edit = ActionEntry { short: Some("Edit"), ..entry(A::Secondary, "Edit connection…", AppIcon::Settings, Some("secondary-enter")) };
    // Phase 15f: a connection saved twice offers the merge sheet, after Edit.
    let merge: Vec<ActionEntry> = info
        .twins
        .iter()
        .enumerate()
        .map(|(i, (_, name))| entry(A::MergeWith(i), jnana_explorer::twins::merge_label(name), AppIcon::Copy, None))
        .collect();
    if info.group == ConnGroup::Open {
        let mut out = vec![
            entry(A::Primary, "Switch to", AppIcon::Database, Some("enter")),
            entry(A::NewTerminal, "New terminal", AppIcon::Terminal, None),
            edit,
        ];
        out.extend(merge);
        out.push(entry(A::MoveToGroup, "Move to group…", AppIcon::Schema, None));
        out.push(entry(A::Disconnect, "Close connection", AppIcon::Close, None));
        return out;
    }
    let mut out = if info.needs_password() {
        vec![entry(A::EnterPassword, "Enter password…", AppIcon::Lock, Some("enter")), edit]
    } else {
        vec![entry(A::Primary, "Connect", AppIcon::Database, Some("enter")), edit]
    };
    out.extend(merge);
    if matches!(info.sign(), Some(Sign::Refused { .. } | Sign::Unreachable { .. })) {
        out.push(entry(A::TryAgain, "Try again", AppIcon::Refresh, None));
    }
    out.push(entry(A::MoveToGroup, "Move to group…", AppIcon::Schema, None));
    out.push(entry(A::Duplicate, "Duplicate…", AppIcon::Copy, None));
    out.push(entry(A::Copy, "Copy connection string", AppIcon::Copy, Some("secondary-c")));
    out
}

/// The action ↵ runs on `item` (the first of its actions).
pub fn default_action(item: &Item) -> RowAction {
    actions_for(item).first().map(|e| e.action).unwrap_or(RowAction::Primary)
}

/// The action a pick runs in a palette opened for a terminal (⌃` with no
/// connection open): a connection's Connect or Switch to opens a terminal
/// on it instead (`Workspace::open_terminal` connects first when needed).
/// Every other action, and every other row, stays as it is.
pub fn for_terminal(action: RowAction, item: &Item) -> RowAction {
    match (action, &item.kind, &item.target) {
        (RowAction::Primary, Kind::Conn, Target::Connection(_)) => RowAction::NewTerminal,
        _ => action,
    }
}

/// Every action of an item, the default first.
pub fn actions_for(item: &Item) -> Vec<ActionEntry> {
    use RowAction as A;
    let enter = Some("enter");
    let run = Some("secondary-enter");
    let copy = Some("secondary-c");
    match item.kind {
        // A query goes where it lives (phase 12, boards Search and
        // HistoryPalette): its open tab, its file at the statement, else its
        // connection's scratch. ⌘↵ runs it there.
        Kind::Query => {
            let (open, open_icon) = match open_place(item) {
                OpenPlace::Tab => ("Open in its tab".to_string(), AppIcon::Query),
                OpenPlace::File(name) => (format!("Open in {name}"), AppIcon::Scripts),
                OpenPlace::Scratch => ("Open in scratch".to_string(), AppIcon::Scratch),
            };
            let mut out = vec![
                ActionEntry { short: Some("Open"), ..entry(A::Primary, open, open_icon, enter) },
                entry(A::Secondary, "Run it", AppIcon::Run, run),
            ];
            // Renaming edits the comment above it, so it needs a tab or file.
            if open_place(item) != OpenPlace::Scratch {
                out.push(entry(A::RenameQuery, "Rename…", AppIcon::Write, None));
            }
            out.push(entry(A::Copy, "Copy SQL", AppIcon::Copy, copy));
            out
        }
        Kind::Table => {
            let mut out = vec![
                entry(A::Primary, "Open table", AppIcon::Table, enter),
                entry(A::Secondary, "Query in current tab", AppIcon::Run, run),
                entry(A::Copy, "Copy name", AppIcon::Copy, copy),
                entry(A::ShowDetails, "Show table details", AppIcon::Inspector, None),
                entry(A::OpenSchema, "Show schema",AppIcon::SchemaMap, None),
            ];
            // Tables only: a view is a query.
            if matches!(item.target, Target::Table { object: jnana_db::ObjectKind::Table, .. }) {
                out.push(entry(A::EditSchema, "Edit schema", AppIcon::Write, None));
            }
            out
        }
        Kind::File => vec![
            entry(A::Primary, "Open file", AppIcon::Scripts, enter),
            entry(A::Copy, "Copy path", AppIcon::Copy, copy),
        ],
        Kind::Scratch => vec![
            entry(A::Primary, "Open scratch file", AppIcon::Scratch, enter),
            entry(A::Copy, "Copy path", AppIcon::Copy, copy),
        ],
        Kind::QueryTab => vec![
            entry(A::Primary, "Switch to tab", AppIcon::Query, enter),
            entry(A::Copy, "Copy SQL", AppIcon::Copy, copy),
        ],
        Kind::ConnTab => vec![
            entry(A::Primary, "Switch to tab", AppIcon::Database, enter),
            entry(A::Copy, "Copy name", AppIcon::Copy, copy),
        ],
        Kind::Conn => connection_actions(item),
        Kind::Action => vec![entry(A::Primary, "Run action", AppIcon::Run, enter)],
    }
}

/// Where a query opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenPlace {
    /// The open tab it is in.
    Tab,
    /// Its file (still there), by name.
    File(String),
    /// Its connection's scratch, added at the end (a new tab only when the
    /// connection has no scratch).
    Scratch,
}

pub fn open_place(item: &Item) -> OpenPlace {
    match &item.target {
        Target::Query { tab: Some(_), .. } => OpenPlace::Tab,
        target => match target.live_file().and_then(Path::file_name) {
            // As people know it: "shop scratch", never its id.
            Some(name) => OpenPlace::File(match item.q.as_ref().map(|q| &q.file_label).filter(|l| !l.is_empty()) {
                Some(label) => label.to_string(),
                None => name.to_string_lossy().to_string(),
            }),
            None => OpenPlace::Scratch,
        },
    }
}

/// A connection's action, after the palette closed.
fn perform_on_connection(action: RowAction, id: Uuid, ws: WeakEntity<Workspace>, window: &mut Window, cx: &mut App) {
    use crate::dialogs::{self, EditSection};
    match action {
        RowAction::Primary => {
            _ = ws.update(cx, |ws, cx| ws.handle_intent(&Intent::OpenConnection(id), window, cx));
        }
        RowAction::Secondary => dialogs::edit_connection(id, EditSection::Connection, window, cx),
        // The prompt with the field focused; it connects with what was typed.
        RowAction::EnterPassword => jnana_connections::password_prompt::enter_password(id, window, cx),
        RowAction::Duplicate => dialogs::duplicate_connection(id, window, cx),
        RowAction::MoveToGroup => jnana_connections::groups_ui::open_move_to_group(id, window, cx),
        RowAction::Copy => {
            // The connection string without its password.
            let url = ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.to_url(false));
            if let Some(url) = url {
                cx.write_to_clipboard(ClipboardItem::new_string(url));
            }
        }
        RowAction::NewTerminal => {
            _ = ws.update(cx, |ws, cx| {
                ws.pressed_to_open(id, cx);
                ws.open_terminal(Some(id), window, cx);
            });
        }
        RowAction::Disconnect => {
            _ = ws.update(cx, |ws, cx| ws.request_close_connection(id, window, cx));
        }
        RowAction::TryAgain => {
            if let Some(d) = jnana_connections::Discovery::try_global(cx) {
                d.update(cx, |d, cx| d.try_again(id, cx));
            }
        }
        _ => {}
    }
}

/// Runs `action` on `item`, after the palette closed. `tabs` are the
/// window's query tabs by id (a query tab's Copy reads its SQL).
pub fn perform(
    action: RowAction,
    item: &Item,
    commands: &[PaletteCommand],
    tabs: &HashMap<EntityId, Entity<QueryTab>>,
    ws: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    let intent = |ws: &WeakEntity<Workspace>, intent: Intent, window: &mut Window, cx: &mut App| {
        _ = ws.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx));
    };
    if item.kind == Kind::Conn
        && let Target::Connection(id) = item.target
    {
        // The merge sheet decides which copy is kept.
        if let RowAction::MergeWith(i) = action {
            if let Some((other, _)) = item.conn.as_ref().and_then(|c| c.twins.get(i).cloned()) {
                crate::merge::open_sheet(id, other, window, cx);
            }
            return;
        }
        perform_on_connection(action, id, ws, window, cx);
        return;
    }
    match (action, &item.target) {
        (RowAction::Copy, target) => {
            let text = match target {
                Target::Query { sql, .. } => sql.to_string(),
                Target::File { path, .. } => path.display().to_string(),
                Target::Table { schema, name, .. } => format!("{schema}.{name}"),
                Target::Tab { id, .. } => tabs.get(id).map(|t| t.read(cx).sql(cx)).unwrap_or_default(),
                _ => item.label.to_string(),
            };
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        (RowAction::RenameQuery, target @ Target::Query { connection, sql, tab, .. }) => {
            let (connection, sql) = (*connection, sql.to_string());
            if let Some(t) = tab {
                if let Some(qt) = go_to_statement(&ws, tabs, t, false, window, cx) {
                    let start = t.start;
                    qt.update(cx, |qt, cx| qt.rename_query_at(start, window, cx));
                }
            } else if let Some(path) = target.live_file()
                && let Some((qt, start)) = open_in_file(&ws, connection, path, sql, false, window, cx)
            {
                qt.update(cx, |qt, cx| qt.rename_query_at(start, window, cx));
            }
        }
        (RowAction::ShowDetails, Target::Table { connection, schema, name, .. }) => {
            let i = Intent::ShowDetails { connection: *connection, schema: schema.clone(), name: name.clone() };
            intent(&ws, i, window, cx);
        }
        (RowAction::OpenSchema, Target::Table { connection, schema, name, .. }) => {
            let i = Intent::OpenSchema { connection: *connection, schema: schema.clone(), name: name.clone() };
            intent(&ws, i, window, cx);
        }
        (RowAction::EditSchema, Target::Table { connection, schema, name, .. }) => {
            let i = Intent::EditSchema { connection: *connection, schema: schema.clone(), name: name.clone(), column: None };
            intent(&ws, i, window, cx);
        }
        (RowAction::Primary, Target::Command(ix)) => run_command(&ws, &commands[*ix], window, cx),
        (RowAction::Primary, Target::Tab { id, .. }) => intent(&ws, Intent::GoToTab(TabTarget::Tab(*id)), window, cx),
        (RowAction::Primary, Target::Connection(id)) => intent(&ws, Intent::OpenConnection(*id), window, cx),
        (RowAction::Primary, Target::Table { connection, schema, name, .. }) => {
            let i = Intent::OpenTable { connection: *connection, schema: schema.clone(), name: name.clone() };
            intent(&ws, i, window, cx);
        }
        (action @ (RowAction::Primary | RowAction::Secondary), target @ Target::Query { connection, sql, tab, .. }) => {
            let run = action == RowAction::Secondary;
            let (connection, sql) = (*connection, sql.to_string());
            if let Some(t) = tab
                && go_to_statement(&ws, tabs, t, run, window, cx).is_some()
            {
                return;
            }
            match target.live_file() {
                Some(path) => {
                    open_in_file(&ws, connection, path, sql, run, window, cx);
                }
                // No open tab holds it (the palette looked in every one)
                // and no file: its connection's scratch, under its
                // `-- jnana:` name. Run in a terminal or a closed query
                // tab alike.
                None => {
                    let name = item.q.as_ref().and_then(|q| q.name_text()).filter(|_| !item.q.as_ref().is_some_and(|q| q.by_jnana));
                    let name = name.map(|n| n.to_string());
                    open_in_scratch(&ws, connection, &sql, name.as_deref(), run, window, cx);
                }
            }
        }
        (RowAction::Primary, Target::File { path, connection }) => {
            intent(&ws, Intent::OpenFile { path: path.clone(), connection: Some(*connection) }, window, cx);
        }
        (RowAction::Secondary, Target::Table { connection, schema, name, object, rows, size }) => {
            let registry = ConnectionRegistry::global(cx).read(cx);
            let Some(engine) = registry.profile(*connection).map(|p| p.engine) else { return };
            let limit = registry.row_limit(cx);
            let obj = jnana_db::DbObject {
                schema: schema.to_string(),
                name: name.to_string(),
                kind: *object,
                row_estimate: *rows,
                size_bytes: *size,
            };
            let sql = jnana_db::preview_sql(engine, &obj, limit);
            run_in_current_tab(&ws, *connection, sql, window, cx);
        }
        _ => {}
    }
}

/// Runs in `tab` as a run the palette started, so History records it as
/// Palette: the selection or the statement at the cursor, or the whole
/// text (`script`, a tab opened for this one statement).
fn run_from_palette(tab: &mut QueryTab, script: bool, window: &mut Window, cx: &mut Context<QueryTab>) {
    tab.set_next_run_source(RunSource::Palette);
    if script {
        tab.run_script(window, cx);
    } else {
        tab.run_statement(window, cx);
    }
}

/// Runs what was just put in the tab in front, when it is on
/// `connection`: the selection in a scratch tab (the statement was added
/// and selected there), the whole text in a new tab.
fn run_front_on(ws: &WeakEntity<Workspace>, connection: Uuid, window: &mut Window, cx: &mut App) {
    let front = ws
        .update(cx, |ws, cx| {
            let tab = ws.front_query().filter(|t| t.read(cx).connection(cx) == Some(connection))?;
            let scratch = ws.is_scratch_tab(&tab);
            Some((tab, scratch))
        })
        .ok()
        .flatten();
    let Some((tab, scratch)) = front else { return };
    tab.update(cx, |tab, cx| run_from_palette(tab, !scratch, window, cx));
}

/// Runs a command, after the palette closed (focus is back where it was).
fn run_command(ws: &WeakEntity<Workspace>, command: &PaletteCommand, window: &mut Window, cx: &mut App) {
    match (&command.route, &command.action) {
        (Route::Shell(cmd), _) => {
            let cmd = *cmd;
            _ = ws.update(cx, |ws, cx| ws.run_command(cmd, window, cx));
        }
        (Route::Dispatch, Some(action)) => window.dispatch_action(action.boxed_clone(), cx),
        (Route::Tab, Some(action)) => {
            let action = action.boxed_clone();
            _ = ws.update(cx, |ws, cx| ws.dispatch_to_tab(action.as_ref(), window, cx));
        }
        (Route::Theme(mode), _) => {
            let mode = *mode;
            jnana_ui::AppPrefs::update(cx, |p| p.theme = mode);
            jnana_ui::apply_theme_mode(mode, Some(window), cx);
        }
        (Route::TerminalSettings, _) => {
            _ = ws.update(cx, |ws, cx| ws.return_from_start_page(window, cx));
            if let Some(terminal) = front_terminal(ws, cx) {
                terminal.update(cx, |t, cx| t.open_settings(window, cx));
            }
        }
        (Route::ResetTerminalSettings, _) => {
            _ = ws.update(cx, |ws, cx| ws.return_from_start_page(window, cx));
            if let Some(terminal) = front_terminal(ws, cx) {
                terminal.update(cx, |t, cx| t.reset_settings(window, cx));
            }
        }
        (Route::TerminalPreferences, _) => crate::preferences::open_terminal_preferences(window, cx),
        // The palette switches its own scope and stays open (view::run).
        (Route::ImportDbeaver, _) => crate::dialogs::import_dbeaver(window, cx),
        (Route::RecentQueries | Route::ScanForDatabases, _) => {}
        (_, None) => {}
    }
}

/// The terminal in front of the window, if one is.
fn front_terminal(ws: &WeakEntity<Workspace>, cx: &App) -> Option<Entity<jnana_terminal::TerminalTab>> {
    ws.upgrade()?.read(cx).front_terminal()
}

/// Where a query goes with no tab or file to go back to (board
/// HistoryPalette: "a run with no tab or file left opens in a new tab"): a
/// new query tab on its connection, run (as a palette run) when `run`.
fn open_in_new_tab(ws: &WeakEntity<Workspace>, connection: Uuid, sql: String, run: bool, window: &mut Window, cx: &mut App) {
    _ = ws.update(cx, |ws, cx| ws.open_sql_tab(connection, sql, window, cx));
    if run {
        run_front_on(ws, connection, window, cx);
    }
}

/// What goes at the end of the scratch for a query: its `-- jnana:` name
/// line (when it has one), then the statement.
fn scratch_text(sql: &str, name: Option<&str>) -> String {
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => format!("{} {name}\n{sql}", jnana_db::names::PREFIX),
        None => sql.to_string(),
    }
}

/// A query with no open tab or file to go back to: added at the end of its
/// connection's scratch (opened, and the connection with it, when needed)
/// with the statement selected. It never runs on its own, since it may write;
/// with `run` (⌘↵) it runs there as a palette run. A new tab takes it only
/// when the connection has no scratch.
fn open_in_scratch(ws: &WeakEntity<Workspace>, connection: Uuid, sql: &str, name: Option<&str>, run: bool, window: &mut Window, cx: &mut App) {
    let sql = sql.trim();
    let text = scratch_text(sql, name);
    _ = ws.update(cx, |ws, cx| ws.open_in_scratch(connection, &text, false, window, cx));
    // The name line stays above, unselected: ⌘↵ runs the statement alone.
    if text.len() != sql.len()
        && let Some(tab) = ws.update(cx, |ws, cx| ws.front_query().filter(|t| t.read(cx).connection(cx) == Some(connection))).ok().flatten()
    {
        tab.update(cx, |tab, cx| {
            let editor = tab.editor().clone();
            let range = editor.read(cx).selected_range();
            if range.len() == text.len() {
                editor.update(cx, |e, cx| e.set_selected_range(range.end - sql.len()..range.end, cx));
            }
        });
    }
    if run {
        run_front_on(ws, connection, window, cx);
    }
}

/// Brings forward the open tab a query is in and selects its statement;
/// with `run`, runs it there, so the run lands in that tab's History. The
/// tab, or `None` when it was closed or its text changed under the
/// statement.
fn go_to_statement(
    ws: &WeakEntity<Workspace>,
    tabs: &HashMap<EntityId, Entity<QueryTab>>,
    at: &super::index::InTab,
    run: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<QueryTab>> {
    let tab = tabs.get(&at.id)?.clone();
    let range = {
        let text = tab.read(cx).sql(cx);
        let engine = tab.read(cx).connection(cx).and_then(|c| ConnectionRegistry::global(cx).read(cx).profile(c).map(|p| p.engine))?;
        jnana_db::sql::split_with_ranges(&text, engine).into_iter().find(|r| r.start == at.start)?
    };
    _ = ws.update(cx, |ws, cx| ws.handle_intent(&Intent::GoToTab(TabTarget::Tab(at.id)), window, cx));
    tab.update(cx, |t, cx| {
        let editor = t.editor().clone();
        editor.update(cx, |e, cx| e.set_selected_range(range, cx));
        if run {
            run_from_palette(t, false, window, cx);
        }
        let focus = t.focus_handle(cx);
        focus.focus(window, cx);
    });
    Some(tab)
}

/// Brings forward the tab showing `path` on `connection` (opening the file
/// when no tab shows it) and selects the statement where it still is in
/// the file. With `run` it runs there: the statement in place, or, edited
/// away since, added after the file's text. The tab and where the statement
/// starts, when it is still in the file.
fn open_in_file(
    ws: &WeakEntity<Workspace>,
    connection: Uuid,
    path: &Path,
    sql: String,
    run: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<(Entity<QueryTab>, usize)> {
    let tab = ws
        .update(cx, |ws, cx| {
            ws.open_script(connection, path, window, cx);
            ws.front_query().filter(|tab| tab.read(cx).file_path() == Some(path))
        })
        .ok()
        .flatten();
    // The connection is gone: the file can't open on it.
    let Some(tab) = tab else {
        open_in_new_tab(ws, connection, sql, run, window, cx);
        return None;
    };
    let start = tab.update(cx, |tab, cx| {
        let editor = tab.editor().clone();
        let text = editor.read(cx).value().to_string();
        let start = match sources::find_statement(&text, &sql) {
            Some(range) => {
                let start = range.start;
                editor.update(cx, |e, cx| e.set_selected_range(range, cx));
                if run {
                    run_from_palette(tab, false, window, cx);
                }
                Some(start)
            }
            None if run => {
                crate::workspace::append_sql(tab, &sql, false, window, cx);
                run_from_palette(tab, false, window, cx);
                None
            }
            None => None,
        };
        // The keyboard goes to the statement just selected, whether the tab
        // was opened or only brought forward.
        let focus = tab.focus_handle(cx);
        focus.focus(window, cx);
        start
    });
    start.map(|s| (tab, s))
}

/// Whether "Query in current tab" puts its SQL into the tab in front: a
/// query tab on `connection`. A table tab has no editor (phase 22, TT15),
/// and another connection's tab must not run it, so either gets a new
/// query tab instead; never nothing.
fn front_takes_sql(front_connection: Option<Uuid>, front_is_table_tab: bool, connection: Uuid) -> bool {
    front_connection == Some(connection) && !front_is_table_tab
}

/// Runs `sql` in the query tab in front when it is on `connection`: added
/// after its text, selected and run, so what was there stays. A front tab
/// on another connection, a table tab (no editor) or none gets a new tab
/// on `connection` instead, so a statement never runs on a database it
/// wasn't meant for and the pick is never silently dropped. Either way
/// History records the run as the palette's.
fn run_in_current_tab(ws: &WeakEntity<Workspace>, connection: Uuid, sql: String, window: &mut Window, cx: &mut App) {
    let appended = ws
        .update(cx, |ws, cx| {
            let front = ws.front_query().filter(|tab| {
                let tab = tab.read(cx);
                front_takes_sql(tab.connection(cx), tab.is_table_tab(), connection)
            });
            let Some(tab) = front else {
                ws.open_sql_on(connection, sql.clone(), false, window, cx);
                return false;
            };
            tab.update(cx, |tab, cx| {
                crate::workspace::append_sql(tab, &sql, false, window, cx);
                run_from_palette(tab, false, window, cx);
            });
            true
        })
        .unwrap_or(true);
    if !appended {
        run_front_on(ws, connection, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::palette::index::QueryFile;
    use crate::palette::index::tests::item;

    fn query(file: Option<QueryFile>) -> Item {
        let mut q = item(Kind::Query, "SELECT 1");
        q.conn_name = "shop".into();
        q.target = Target::Query {
            connection: Uuid::nil(),
            key: jnana_db::QueryKey([7; 16]),
            sql: "SELECT 1".into(),
            at: chrono::Local::now(),
            elapsed: std::time::Duration::from_millis(5),
            summary: "1 row".into(),
            ok: true,
            runs: 3,
            file,
            tab: None,
        };
        q
    }

    fn labels(item: &Item) -> Vec<String> {
        actions_for(item).iter().map(|e| e.label.to_string()).collect()
    }

    #[test]
    fn query_in_current_tab_opens_a_new_tab_over_a_table_tab() {
        let (shop, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert!(front_takes_sql(Some(shop), false, shop), "a query tab on the connection takes it");
        assert!(!front_takes_sql(Some(shop), true, shop), "a table tab has no editor: a new query tab instead (TT15)");
        assert!(!front_takes_sql(Some(other), false, shop), "never runs on another connection");
        assert!(!front_takes_sql(None, false, shop), "no tab in front: a new tab");
        // The row keeps its label as drawn (TT entry points).
        let table = item(Kind::Table, "orders");
        assert!(labels(&table).contains(&"Query in current tab".to_string()));
    }

    #[test]
    fn every_kind_has_a_default_action_first() {
        for kind in [Kind::Action, Kind::QueryTab, Kind::ConnTab, Kind::Table, Kind::Query, Kind::File, Kind::Scratch] {
            let entries = actions_for(&item(kind, "x"));
            assert_eq!(entries[0].action, RowAction::Primary, "{kind:?}");
            assert_eq!(entries[0].key, Some("enter"));
        }
    }

    fn connection(group: ConnGroup, sign: Sign) -> Item {
        use crate::palette::conns::{ConnInfo, ConnState};
        let mut c = item(Kind::Conn, "BILL");
        let state = if group == ConnGroup::Open { ConnState::Connected } else { ConnState::Sign(sign) };
        c.conn = Some(ConnInfo {
            group,
            engine: jnana_db::Engine::Oracle,
            mark: jnana_db::EngineMark::Oracle,
            address: "ora-bill:1521/BILL".into(),
            state,
            fresh: false,
            visit: u32::MAX,
            tried_at: None,
            folder: None,
            last_used: None,
            earlier: false,
            not_answering: false,
            twins: Vec::new(),
        });
        c
    }

    #[test]
    fn a_connection_saved_twice_offers_merge_with_after_edit() {
        let ok = Sign::Ok { user: "u".into(), server: String::new() };
        let twin = |group| {
            let mut c = connection(group, ok.clone());
            c.conn.as_mut().unwrap().twins = vec![(Uuid::nil(), "Ledger dev".into())];
            c
        };
        assert_eq!(
            labels(&twin(ConnGroup::Saved)),
            vec!["Connect", "Edit connection…", "Merge with Ledger dev…", "Move to group…", "Duplicate…", "Copy connection string"]
        );
        assert_eq!(
            labels(&twin(ConnGroup::Open)),
            vec!["Switch to", "New terminal", "Edit connection…", "Merge with Ledger dev…", "Move to group…", "Close connection"]
        );
        assert_eq!(default_action(&twin(ConnGroup::Saved)), RowAction::Primary, "↵ still connects");
        // No twin: no other palette change.
        assert!(!actions_for(&connection(ConnGroup::Saved, ok)).iter().any(|e| matches!(e.action, RowAction::MergeWith(_))));
    }

    #[test]
    fn three_copies_offer_a_merge_with_each_other_copy() {
        let ok = Sign::Ok { user: "u".into(), server: String::new() };
        let mut c = connection(ConnGroup::Saved, ok);
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        c.conn.as_mut().unwrap().twins = vec![(a, "Ledger dev".into()), (b, "Ledger admin".into())];
        assert_eq!(
            labels(&c),
            vec!["Connect", "Edit connection…", "Merge with Ledger dev…", "Merge with Ledger admin…", "Move to group…", "Duplicate…", "Copy connection string"]
        );
        let merges: Vec<RowAction> = actions_for(&c).iter().map(|e| e.action).filter(|a| matches!(a, RowAction::MergeWith(_))).collect();
        assert_eq!(merges, vec![RowAction::MergeWith(0), RowAction::MergeWith(1)], "each names its own twin");
    }

    #[test]
    fn connections_switch_connect_or_ask_for_the_password() {
        let ok = Sign::Ok { user: "u".into(), server: String::new() };
        assert_eq!(
            labels(&connection(ConnGroup::Open, Sign::Untried)),
            vec!["Switch to", "New terminal", "Edit connection…", "Move to group…", "Close connection"]
        );
        let connect = vec!["Connect", "Edit connection…", "Move to group…", "Duplicate…", "Copy connection string"];
        assert_eq!(labels(&connection(ConnGroup::Found, ok.clone())), connect, "board ConnGroups: found ones are just connections");
        assert_eq!(labels(&connection(ConnGroup::Saved, ok)), connect);
        let refused = connection(ConnGroup::Found, Sign::Refused { message: String::new(), server: None });
        assert_eq!(
            labels(&refused),
            vec!["Enter password…", "Edit connection…", "Try again", "Move to group…", "Duplicate…", "Copy connection string"],
            "board ConnPlusScanning, less Forget"
        );
        assert_eq!(default_action(&refused), RowAction::EnterPassword);
        assert_eq!(actions_for(&refused)[1].short, Some("Edit"));
    }

    /// The user's bug (9 Dec): a query run only in a terminal opened a new
    /// query tab. Terminal runs have no tab or file, so it goes to the
    /// scratch, as a query from a closed query tab does, and neither runs
    /// on ↵ (only ⌘↵, "Run it", runs).
    #[test]
    fn a_query_from_a_terminal_opens_in_scratch_like_one_from_a_closed_query_tab() {
        let terminal = query(None);
        let closed_tab = query(None);
        assert_eq!(open_place(&terminal), OpenPlace::Scratch);
        assert_eq!(labels(&terminal), labels(&closed_tab));
        assert_eq!(default_action(&terminal), RowAction::Primary);
        assert_eq!(actions_for(&terminal)[1].action, RowAction::Secondary);
        assert_eq!(actions_for(&terminal)[1].label.as_ref(), "Run it");
    }

    #[test]
    fn a_named_query_lands_in_the_scratch_under_its_name() {
        assert_eq!(scratch_text("SELECT 1", None), "SELECT 1");
        assert_eq!(scratch_text("SELECT 1", Some("  ")), "SELECT 1");
        assert_eq!(scratch_text("SELECT 1", Some(" Top customers ")), "-- jnana: Top customers\nSELECT 1");
        // The statement is the text's tail, so it alone is selected.
        assert!(scratch_text("SELECT 1", Some("x")).ends_with("SELECT 1"));
    }

    #[test]
    fn a_palette_for_a_terminal_opens_one_on_the_picked_connection() {
        let ok = Sign::Ok { user: "u".into(), server: String::new() };
        for group in [ConnGroup::Open, ConnGroup::Saved, ConnGroup::Found] {
            let mut c = connection(group, ok.clone());
            c.target = Target::Connection(Uuid::nil());
            assert_eq!(for_terminal(RowAction::Primary, &c), RowAction::NewTerminal, "{group:?}");
            // ⌘↵ and the panel's other actions stay what they are.
            assert_eq!(for_terminal(RowAction::Secondary, &c), RowAction::Secondary);
            assert_eq!(for_terminal(RowAction::Copy, &c), RowAction::Copy);
        }
        // Rows that are not connections keep their default.
        for kind in [Kind::Action, Kind::QueryTab, Kind::Table, Kind::Query, Kind::File] {
            assert_eq!(for_terminal(RowAction::Primary, &item(kind, "x")), RowAction::Primary, "{kind:?}");
        }
    }

    #[test]
    fn a_query_without_a_tab_or_file_opens_in_its_scratch() {
        let q = query(None);
        assert_eq!(open_place(&q), OpenPlace::Scratch);
        assert_eq!(
            labels(&q),
            vec!["Open in scratch", "Run it", "Copy SQL"],
            "board HistoryPaletteSearch: no comment to rename"
        );
        assert_eq!(actions_for(&q)[0].icon, AppIcon::Scratch);
        assert_eq!(actions_for(&q)[0].short, Some("Open"), "the footer says Open");
        assert_eq!(actions_for(&q)[1].key, Some("secondary-enter"));
    }

    #[test]
    fn a_query_from_a_file_opens_and_runs_there_while_it_exists() {
        let path = std::path::PathBuf::from("reports").join("monthly.sql");
        let here = query(Some(QueryFile { path: path.clone(), exists: true }));
        assert_eq!(labels(&here), vec!["Open in monthly.sql", "Run it", "Rename…", "Copy SQL"]);
        assert_eq!(here.target.live_file(), Some(path.as_path()));
        assert_eq!(actions_for(&here)[0].icon, AppIcon::Scripts);

        let gone = query(Some(QueryFile { path, exists: false }));
        assert_eq!(labels(&gone), labels(&query(None)), "a moved or deleted file falls back to the scratch");
        assert_eq!(gone.target.live_file(), None);
    }

    #[test]
    fn a_query_in_an_open_tab_opens_in_its_tab_as_drawn() {
        let mut q = query(None);
        if let Target::Query { tab, .. } = &mut q.target {
            *tab = Some(crate::palette::index::InTab { id: EntityId::from(3u64), start: 0, line: 1, current: true, file: None });
        }
        assert_eq!(labels(&q), vec!["Open in its tab", "Run it", "Rename…", "Copy SQL"], "board Search");
    }
}
