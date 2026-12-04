//! What a palette row's actions are and what each one does: the default
//! (↵), the secondary (⌘↵), Copy and the others in the row's actions panel
//! (⌘K inside the palette). The view decides which row and when; this
//! module goes where the row points, through the workspace.

use std::collections::HashMap;
use std::path::Path;

use gpui_kit::{App, ClipboardItem, Entity, EntityId, SharedString, WeakEntity, Window};
use jnana_connections::ConnectionRegistry;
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
    ShowInHistory,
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
        // is there ("Open in monthly.sql"), else to a new tab.
        Kind::Query => {
            let name = item.target.live_file().and_then(Path::file_name).map(|n| n.to_string_lossy().to_string());
            let (open, open_icon, run_label) = match name {
                Some(name) => (format!("Open in {name}"), AppIcon::Scripts, format!("Run in {name}")),
                None => ("Open in new tab".to_string(), AppIcon::Add, "Run in new tab".to_string()),
            };
            vec![
                entry(A::Primary, open, open_icon, enter),
                entry(A::Secondary, run_label, AppIcon::Run, run),
                entry(A::Copy, "Copy SQL", AppIcon::Copy, copy),
                entry(A::ShowInHistory, "Show in query history", AppIcon::History, None),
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
        (RowAction::ShowInHistory, Target::Query { sql, .. }) => {
            let search = history_search(sql);
            crate::history::open_history_with(ws, Some(search), window, cx);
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

/// The search history dialog's query for a statement: its first words.
fn history_search(sql: &str) -> String {
    let line = sources::one_line(sql);
    let mut out = String::new();
    for word in line.split(' ') {
        if out.len() + word.len() > 80 {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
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

/// Where a recent query goes when it has no file to go back to (it ran in
/// an unsaved tab, or its file was moved or deleted): a new tab on its
/// connection, run when `run`. The one place that decides it.
fn open_without_file(ws: &WeakEntity<Workspace>, connection: Uuid, sql: String, run: bool, window: &mut Window, cx: &mut App) {
    _ = ws.update(cx, |ws, cx| ws.open_sql_on(connection, sql, run, window, cx));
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
                    tab.run_statement(window, cx);
                }
            }
            None if run => append_and_run(tab, &sql, window, cx),
            None => {}
        }
    });
}

/// Runs `sql` in the query tab in front when it is on `connection`: added
/// after its text, selected and run, so what was there stays. A front tab
/// on another connection (or none) gets a new tab on `connection` instead,
/// so a statement never runs on a database it wasn't meant for.
fn run_in_current_tab(ws: &WeakEntity<Workspace>, connection: Uuid, sql: String, window: &mut Window, cx: &mut App) {
    _ = ws.update(cx, |ws, cx| {
        let front = ws.front_query().filter(|tab| tab.read(cx).connection(cx) == Some(connection));
        let Some(tab) = front else {
            ws.open_sql_on(connection, sql, true, window, cx);
            return;
        };
        tab.update(cx, |tab, cx| append_and_run(tab, &sql, window, cx));
    });
}

/// Adds `sql` after the tab's text (a blank line between), selects it and
/// runs it.
fn append_and_run(tab: &mut QueryTab, sql: &str, window: &mut Window, cx: &mut gpui_kit::Context<QueryTab>) {
    let editor = tab.editor().clone();
    let text = editor.read(cx).value().to_string();
    let len = text.len();
    let gap = if text.trim().is_empty() || text.ends_with("\n\n") {
        ""
    } else if text.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    editor.update(cx, |e, cx| e.set_selected_range(len..len, cx));
    tab.insert_at_cursor(&format!("{gap}{sql}"), window, cx);
    let start = len + gap.len();
    editor.update(cx, |e, cx| e.set_selected_range(start..start + sql.len(), cx));
    tab.run_statement(window, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::palette::index::QueryFile;
    use crate::palette::index::tests::item;

    fn query(file: Option<QueryFile>) -> Item {
        let mut q = item(Kind::Query, "SELECT 1");
        q.target = Target::Query {
            connection: Uuid::nil(),
            sql: "SELECT 1".into(),
            at: chrono::Local::now(),
            elapsed: std::time::Duration::from_millis(5),
            summary: "1 row".into(),
            ok: true,
            file,
        };
        q
    }

    fn labels(item: &Item) -> Vec<String> {
        actions_for(item).iter().map(|e| e.label.to_string()).collect()
    }

    #[test]
    fn every_kind_has_a_default_action_first() {
        for kind in [Kind::Action, Kind::QueryTab, Kind::ConnTab, Kind::SavedConn, Kind::Table, Kind::Query, Kind::File] {
            let entries = actions_for(&item(kind, "x"));
            assert_eq!(entries[0].action, RowAction::Primary, "{kind:?}");
            assert_eq!(entries[0].key, Some("enter"));
        }
    }

    #[test]
    fn a_query_without_a_file_opens_and_runs_in_a_new_tab() {
        assert_eq!(labels(&query(None)), vec!["Open in new tab", "Run in new tab", "Copy SQL", "Show in query history"], "as drawn");
    }

    #[test]
    fn a_query_from_a_file_opens_and_runs_there_while_it_exists() {
        let path = std::path::PathBuf::from("reports").join("monthly.sql");
        let here = query(Some(QueryFile { path: path.clone(), exists: true }));
        assert_eq!(labels(&here), vec!["Open in monthly.sql", "Run in monthly.sql", "Copy SQL", "Show in query history"], "as drawn");
        assert_eq!(here.target.live_file(), Some(path.as_path()));
        assert_eq!(actions_for(&here)[0].icon, AppIcon::Scripts);

        let gone = query(Some(QueryFile { path, exists: false }));
        assert_eq!(labels(&gone), labels(&query(None)), "a moved or deleted file falls back to a new tab");
        assert_eq!(gone.target.live_file(), None);
    }

    #[test]
    fn history_is_searched_by_the_statement_s_first_words() {
        assert_eq!(history_search("SELECT status,\n  count(*) FROM dispute_txn"), "SELECT status, count(*) FROM dispute_txn");
        assert!(history_search(&"word ".repeat(40)).len() <= 80);
    }
}
