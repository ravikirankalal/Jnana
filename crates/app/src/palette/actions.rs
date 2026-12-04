//! What a palette row's actions are and what each one does: the default
//! (↵), the secondary (⌘↵), Copy and the others in the row's actions panel
//! (⌘K inside the palette). The view decides which row and when; this
//! module goes where the row points, through the workspace.

use std::collections::HashMap;
use std::path::Path;

use gpui_kit::{App, ClipboardItem, Context, Entity, EntityId, SharedString, WeakEntity, Window};
use jnana_connections::ConnectionRegistry;
use jnana_db::RunSource;
use jnana_query::QueryTab;
use jnana_ui::AppIcon;
use jnana_ui::intent::{Intent, TabTarget};
use uuid::Uuid;

use super::commands::{PaletteCommand, Route};
use super::index::{Item, Kind, Target};
use super::sources;
use crate::workspace::Workspace;

/// What a row's action does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowAction {
    Primary,
    Secondary,
    Copy,
    /// A recent query's run history, in a history tab (⌘Y).
    ShowHistory,
    ShowDetails,
}

/// One entry of a row's actions panel.
pub struct ActionEntry {
    pub action: RowAction,
    pub label: SharedString,
    pub icon: AppIcon,
    /// The keystroke shown, as GPUI parses it.
    pub key: Option<&'static str>,
}

/// Show history's keystroke (⌘Y), as everywhere else.
pub const SHOW_HISTORY_KEY: &str = "secondary-y";

fn entry(action: RowAction, label: impl Into<SharedString>, icon: AppIcon, key: Option<&'static str>) -> ActionEntry {
    ActionEntry { action, label: label.into(), icon, key }
}

/// Every action of an item, the default first.
pub fn actions_for(item: &Item) -> Vec<ActionEntry> {
    use RowAction as A;
    let enter = Some("enter");
    let run = Some("secondary-enter");
    let copy = Some("secondary-c");
    match item.kind {
        // A recent query goes back to the file it ran from while that file
        // is there ("Open in monthly.sql"), else to its connection's scratch
        // file ("Open in shop scratch").
        Kind::Query => {
            let name = item.target.live_file().and_then(Path::file_name).map(|n| n.to_string_lossy().to_string());
            let (name, open_icon) = match name {
                Some(name) => (name, AppIcon::Scripts),
                None => (orphan_target(item), AppIcon::Scratch),
            };
            let (open, run_label) = (format!("Open in {name}"), format!("Run in {name}"));
            vec![
                entry(A::Primary, open, open_icon, enter),
                entry(A::Secondary, run_label, AppIcon::Run, run),
                entry(A::Copy, "Copy SQL", AppIcon::Copy, copy),
                entry(A::ShowHistory, "Show history", AppIcon::History, Some(SHOW_HISTORY_KEY)),
            ]
        }
        Kind::Table => vec![
            entry(A::Primary, "Open table", AppIcon::Table, enter),
            entry(A::Secondary, "Query in current tab", AppIcon::Run, run),
            entry(A::Copy, "Copy name", AppIcon::Copy, copy),
            entry(A::ShowDetails, "Show table details", AppIcon::Inspector, None),
        ],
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
        Kind::SavedConn => vec![
            entry(A::Primary, "Open connection", AppIcon::Database, enter),
            entry(A::Copy, "Copy name", AppIcon::Copy, copy),
        ],
        Kind::Action => vec![entry(A::Primary, "Run action", AppIcon::Run, enter)],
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
        (RowAction::ShowHistory, Target::Query { connection, key, sql, .. }) => {
            let (connection, key, sql) = (*connection, *key, sql.to_string());
            _ = ws.update(cx, |ws, cx| ws.show_history(connection, key, Some(sql), window, cx));
        }
        (RowAction::ShowDetails, Target::Table { connection, schema, name, .. }) => {
            let i = Intent::ShowDetails { connection: *connection, schema: schema.clone(), name: name.clone() };
            intent(&ws, i, window, cx);
        }
        (RowAction::Primary, Target::Command(ix)) => run_command(&ws, &commands[*ix], window, cx),
        (RowAction::Primary, Target::Tab { id, .. }) => intent(&ws, Intent::GoToTab(TabTarget::Tab(*id)), window, cx),
        (RowAction::Primary, Target::Connection(id)) => intent(&ws, Intent::OpenConnection(*id), window, cx),
        (RowAction::Primary, Target::Table { connection, schema, name, .. }) => {
            let i = Intent::OpenTable { connection: *connection, schema: schema.clone(), name: name.clone() };
            intent(&ws, i, window, cx);
        }
        (action @ (RowAction::Primary | RowAction::Secondary), target @ Target::Query { connection, sql, .. }) => {
            let run = action == RowAction::Secondary;
            let (connection, sql) = (*connection, sql.to_string());
            match target.live_file() {
                Some(path) => open_in_file(&ws, connection, path, sql, run, window, cx),
                None => open_without_file(&ws, connection, sql, run, window, cx),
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
        (_, None) => {}
    }
}

/// What a recent query with no file to go back to (it ran in an unsaved
/// tab, or its file was moved or deleted) opens in, as its actions name
/// it: its connection's scratch file.
pub fn orphan_target(item: &Item) -> String {
    crate::scratch::title(&item.conn_name)
}

/// Where a recent query goes when it has no file to go back to: added at
/// the end of its connection's scratch file and selected there, run (as a
/// palette run) when `run`. The one place that decides it.
fn open_without_file(ws: &WeakEntity<Workspace>, connection: Uuid, sql: String, run: bool, window: &mut Window, cx: &mut App) {
    _ = ws.update(cx, |ws, cx| ws.open_in_scratch(connection, &sql, false, window, cx));
    if run {
        run_front_on(ws, connection, window, cx);
    }
}

/// Brings forward the tab showing `path` on `connection` (opening the file
/// when no tab shows it) and selects the statement where it still is in
/// the file. With `run` it runs there: the statement in place, or, edited
/// away since, added after the file's text.
fn open_in_file(
    ws: &WeakEntity<Workspace>,
    connection: Uuid,
    path: &Path,
    sql: String,
    run: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let tab = ws
        .update(cx, |ws, cx| {
            ws.open_script(connection, path, window, cx);
            ws.front_query().filter(|tab| tab.read(cx).file_path() == Some(path))
        })
        .ok()
        .flatten();
    // The connection is gone: the file can't open on it.
    let Some(tab) = tab else {
        open_without_file(ws, connection, sql, run, window, cx);
        return;
    };
    tab.update(cx, |tab, cx| {
        let editor = tab.editor().clone();
        let text = editor.read(cx).value().to_string();
        match sources::find_statement(&text, &sql) {
            Some(range) => {
                editor.update(cx, |e, cx| e.set_selected_range(range, cx));
                if run {
                    run_from_palette(tab, false, window, cx);
                }
            }
            None if run => {
                crate::workspace::append_sql(tab, &sql, false, window, cx);
                run_from_palette(tab, false, window, cx);
            }
            None => {}
        }
    });
}

/// Runs `sql` in the query tab in front when it is on `connection`: added
/// after its text, selected and run, so what was there stays. A front tab
/// on another connection (or none) gets a new tab on `connection` instead,
/// so a statement never runs on a database it wasn't meant for. Either
/// way History records the run as the palette's.
fn run_in_current_tab(ws: &WeakEntity<Workspace>, connection: Uuid, sql: String, window: &mut Window, cx: &mut App) {
    let appended = ws
        .update(cx, |ws, cx| {
            let front = ws.front_query().filter(|tab| tab.read(cx).connection(cx) == Some(connection));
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
        };
        q
    }

    fn labels(item: &Item) -> Vec<String> {
        actions_for(item).iter().map(|e| e.label.to_string()).collect()
    }

    #[test]
    fn every_kind_has_a_default_action_first() {
        for kind in [Kind::Action, Kind::QueryTab, Kind::ConnTab, Kind::SavedConn, Kind::Table, Kind::Query, Kind::File, Kind::Scratch] {
            let entries = actions_for(&item(kind, "x"));
            assert_eq!(entries[0].action, RowAction::Primary, "{kind:?}");
            assert_eq!(entries[0].key, Some("enter"));
        }
    }

    #[test]
    fn a_query_without_a_file_opens_and_runs_in_its_connection_s_scratch_file() {
        let q = query(None);
        assert_eq!(labels(&q), vec!["Open in shop scratch", "Run in shop scratch", "Copy SQL", "Show history"], "as drawn");
        assert_eq!(actions_for(&q)[0].icon, AppIcon::Scratch);
    }

    #[test]
    fn a_query_from_a_file_opens_and_runs_there_while_it_exists() {
        let path = std::path::PathBuf::from("reports").join("monthly.sql");
        let here = query(Some(QueryFile { path: path.clone(), exists: true }));
        assert_eq!(labels(&here), vec!["Open in monthly.sql", "Run in monthly.sql", "Copy SQL", "Show history"], "as drawn");
        assert_eq!(here.target.live_file(), Some(path.as_path()));
        assert_eq!(actions_for(&here)[0].icon, AppIcon::Scripts);

        let gone = query(Some(QueryFile { path, exists: false }));
        assert_eq!(labels(&gone), labels(&query(None)), "a moved or deleted file falls back to the scratch file");
        assert_eq!(gone.target.live_file(), None);
    }

    #[test]
    fn a_recent_query_shows_its_history_with_command_y() {
        let q = query(None);
        let show = actions_for(&q).into_iter().find(|e| e.action == RowAction::ShowHistory).expect("Show history is listed");
        assert_eq!(show.label, "Show history", "as drawn on the phase 7 canvas, replacing “Show in query history”");
        assert_eq!(show.key, Some("secondary-y"));
        assert_eq!(show.icon, AppIcon::History);
        // Only recent queries have a history to show.
        assert!(!actions_for(&item(Kind::Table, "orders")).iter().any(|e| e.action == RowAction::ShowHistory));
    }
}
