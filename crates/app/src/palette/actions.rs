//! What a palette row's actions are and what each one does: the default
//! (↵), the secondary (⌘↵), Copy and the others in the row's actions panel
//! (⌘K inside the palette). The view decides which row and when; this
//! module goes where the row points, through the workspace.

use std::collections::HashMap;

use gpui_kit::{App, ClipboardItem, Entity, EntityId, WeakEntity, Window};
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
    pub label: &'static str,
    pub icon: AppIcon,
    /// The keystroke shown, as GPUI parses it.
    pub key: Option<&'static str>,
}

fn entry(action: RowAction, label: &'static str, icon: AppIcon, key: Option<&'static str>) -> ActionEntry {
    ActionEntry { action, label, icon, key }
}

/// Every action of an item, the default first.
pub fn actions_for(kind: Kind) -> Vec<ActionEntry> {
    use RowAction as A;
    let enter = Some("enter");
    let run = Some("secondary-enter");
    let copy = Some("secondary-c");
    match kind {
        Kind::Query => vec![
            entry(A::Primary, "Open in new tab", AppIcon::Add, enter),
            entry(A::Secondary, "Run in current tab", AppIcon::Run, run),
            entry(A::Copy, "Copy SQL", AppIcon::Copy, copy),
            entry(A::ShowInHistory, "Show in query history", AppIcon::History, None),
        ],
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
        (RowAction::Primary, Target::Query { connection, sql, .. }) => {
            let (connection, sql) = (*connection, sql.to_string());
            _ = ws.update(cx, |ws, cx| ws.open_sql_tab(connection, sql, window, cx));
        }
        (RowAction::Primary, Target::File { path, connection }) => {
            intent(&ws, Intent::OpenFile { path: path.clone(), connection: Some(*connection) }, window, cx);
        }
        (RowAction::Secondary, Target::Query { connection, sql, .. }) => {
            run_in_current_tab(&ws, *connection, sql.to_string(), window, cx);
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
        (_, None) => {}
    }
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
        tab.update(cx, |tab, cx| {
            let editor = tab.editor().clone();
            let text = editor.read(cx).value().to_string();
            let len = text.len();
            let gap = if text.trim().is_empty() {
                ""
            } else if text.ends_with("\n\n") {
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
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_default_action_first() {
        for kind in [Kind::Action, Kind::QueryTab, Kind::ConnTab, Kind::SavedConn, Kind::Table, Kind::Query, Kind::File] {
            let entries = actions_for(kind);
            assert_eq!(entries[0].action, RowAction::Primary, "{kind:?}");
            assert_eq!(entries[0].key, Some("enter"));
        }
        let labels: Vec<&str> = actions_for(Kind::Query).iter().map(|e| e.label).collect();
        assert_eq!(labels, vec!["Open in new tab", "Run in current tab", "Copy SQL", "Show in query history"], "as drawn");
    }

    #[test]
    fn history_is_searched_by_the_statement_s_first_words() {
        assert_eq!(history_search("SELECT status,\n  count(*) FROM dispute_txn"), "SELECT status, count(*) FROM dispute_txn");
        assert!(history_search(&"word ".repeat(40)).len() <= 80);
    }
}
