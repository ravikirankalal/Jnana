//! What History records about the tab's runs (phase 7, step 3), and the seam
//! for "Show result history".
//!
//! - **Where a run came from.** The db layer records every user run by
//!   itself; the tab only says where it ran from ([`RunSource`]): a file
//!   tab its file, the connection's scratch tab its scratch file, an
//!   unsaved query tab its title. Table queries, paging and the other reads
//!   Jnana makes go through the unrecorded paths and say nothing.
//! - **Show result history.** The statement at the cursor (or the one
//!   selected) names a query on the tab's connection ([`QueryKey`]). The
//!   action emits [`QueryTabEvent::ShowHistory`] and the window opens the
//!   Result history tab (`jnana-history`). It has no shortcut (decision 8).

use std::ops::Range;
use std::path::Path;

use gpui_kit::base::input;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::{Action, App, Context, DismissEvent, Focusable as _, WeakEntity, Window};
use jnana_db::history::{QueryKey, RunSource};
use jnana_ui::actions::{ExplainStatement, RunStatement};
use jnana_db::{Engine, RunRequest};
use uuid::Uuid;

use super::{OpenMenu, QueryTab, QueryTabEvent};

/// The run history of the statement at the cursor (defined with the other
/// shared commands and bound in `jnana_ui::actions`).
pub use jnana_ui::actions::ShowStatementHistory;

/// Where a run of a tab comes from: its file (a scratch tab's file is a
/// scratch file), else the tab, by its title.
pub(crate) fn run_source_of(file: Option<&Path>, scratch: bool, title: &str) -> RunSource {
    match file {
        Some(path) if scratch => RunSource::Scratch(path.to_path_buf()),
        Some(path) => RunSource::File(path.to_path_buf()),
        None => RunSource::QueryTab { title: title.to_string() },
    }
}

/// The statement "Show history" is about: the selection when it holds one
/// statement, else the statement at the cursor. Trimmed, as a run sends it.
pub(crate) fn history_statement(text: &str, selection: Range<usize>, cursor: usize, engine: Engine) -> Option<String> {
    if !selection.is_empty() {
        let selected = text.get(selection)?;
        let mut statements = jnana_db::sql::split_statements(selected, engine);
        if statements.len() == 1 {
            return statements.pop();
        }
    }
    let range = jnana_db::sql::statement_at(text, cursor, engine)?;
    let stmt = text[range].trim();
    (!stmt.is_empty()).then(|| stmt.to_string())
}

/// The query "Show history" opens: `sql` on `connection`, keyed as History
/// keys its runs.
pub(crate) fn history_target_of(connection: Uuid, engine: Engine, sql: &str) -> (Uuid, QueryKey) {
    (connection, QueryKey::of(connection, engine, sql))
}

/// One row of the query editor's right-click menu.
pub(crate) enum EditorMenuRow {
    Item { label: &'static str, action: Box<dyn Action>, enabled: bool },
    Separator,
}

/// The query editor's right-click menu (canvas 7.2): the run commands, the
/// edit items, then "Show result history". Each item dispatches its action,
/// so the shortcuts show from the key bindings (Show result history has
/// none, decision 8).
pub(crate) fn editor_menu_rows(has_selection: bool, has_statement: bool, has_history: bool) -> Vec<EditorMenuRow> {
    let item = |label, action: Box<dyn Action>, enabled| EditorMenuRow::Item { label, action, enabled };
    vec![
        item("Run statement", Box::new(RunStatement), has_statement),
        item("Explain statement", Box::new(ExplainStatement), has_statement),
        EditorMenuRow::Separator,
        item("Cut", Box::new(input::Cut), has_selection),
        item("Copy", Box::new(input::Copy), has_selection),
        item("Paste", Box::new(input::Paste), true),
        item("Select all", Box::new(input::SelectAll), true),
        EditorMenuRow::Separator,
        item("Show result history", Box::new(ShowStatementHistory), has_history),
    ]
}

/// The editor's right-click hook. The kit hands it a `NativeMenu` (an OS
/// menu on macOS and Windows); it opens the tab's own drawn menu instead
/// and returns the menu empty, which the kit never shows. The hook runs
/// after the editor has handled the click (the cursor moved to it unless
/// it fell inside the selection), so the items act on the clicked
/// statement.
pub(super) fn editor_context_menu(
    tab: WeakEntity<QueryTab>,
) -> impl Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu + 'static {
    move |menu, window, cx| {
        _ = tab.update(cx, |tab, cx| tab.open_editor_menu(window, cx));
        menu
    }
}

impl QueryTab {
    /// Opens the editor's right-click menu at the pointer, drawn like the
    /// result grid's menu. Its actions go to the editor (and up to the tab).
    pub(super) fn open_editor_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_selection = !self.editor.read(cx).selected_range().is_empty();
        let has_statement = self.cursor_statement.is_some() || has_selection;
        let has_history = self.history_target(cx).is_some();
        let rows = editor_menu_rows(has_selection, has_statement, has_history);
        let focus = self.editor.focus_handle(cx);
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            rows.into_iter().fold(menu.action_context(focus), |menu, row| match row {
                EditorMenuRow::Item { label, action, enabled } => menu.menu_with_disabled(label, action, !enabled),
                EditorMenuRow::Separator => menu.separator(),
            })
        });
        menu.focus_handle(cx).focus(window, cx);
        let subscription = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, _, cx| {
            this.context_menu = None;
            cx.notify();
        });
        self.context_menu = Some(OpenMenu { menu, position: window.mouse_position(), _subscription: subscription });
        cx.notify();
    }

    /// Where this tab's runs come from, for History.
    pub fn run_source(&self) -> RunSource {
        run_source_of(self.file_path(), self.scratch, &self.title)
    }

    /// The next run this tab starts (run_statement, run_script, a numbered
    /// run) records `source` instead of the tab's own: a run started from
    /// the palette is a Palette run. Kept while that run waits for a
    /// connection or a lease and for its re-send after a yes; cleared once
    /// it is sent.
    pub fn set_next_run_source(&mut self, source: RunSource) {
        self.next_run_source = Some(source);
    }

    /// A request that says only where the run comes from: the base of every
    /// request the tab sends, so a run sent again after a yes keeps its
    /// source.
    pub(super) fn source_request(&self) -> RunRequest {
        let source = self.next_run_source.clone().unwrap_or_else(|| self.run_source());
        // An agent's step here (17f, 17i): its rows carry its name and step.
        RunRequest {
            source_file: self.file_path().map(Path::to_path_buf),
            source: Some(source),
            agent: self.agent_note.clone(),
            // Activity knows the tab it ran in (the tab's docked Activity).
            tab: Some(self.me.as_u64()),
            ..RunRequest::default()
        }
    }

    /// What "Show history" opens for the statement at the cursor: the tab's
    /// connection and the statement's [`QueryKey`]. `None` without a
    /// connection or a statement there.
    pub fn history_target(&self, cx: &App) -> Option<(Uuid, QueryKey)> {
        self.history_statement_target(cx).map(|(connection, key, _)| (connection, key))
    }

    /// [`Self::history_target`] with the statement's text.
    fn history_statement_target(&self, cx: &App) -> Option<(Uuid, QueryKey, String)> {
        let connection = self.connection(cx)?;
        let engine = self.engine(cx)?;
        let editor = self.editor.read(cx);
        let text = editor.value().to_string();
        let sql = history_statement(&text, editor.selected_range(), editor.cursor(), engine)?;
        let (connection, key) = history_target_of(connection, engine, &sql);
        Some((connection, key, sql))
    }

    /// [`ShowStatementHistory`]: asks the window to open the history of the
    /// statement at the cursor. Nothing without one.
    pub(super) fn on_show_statement_history(&mut self, _: &ShowStatementHistory, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((connection, key, sql)) = self.history_statement_target(cx) {
            cx.emit(QueryTabEvent::ShowHistory { connection, key, sql });
        }
    }

    /// The shown result's statement as History keys it, with its text:
    /// what the receipt's History button opens.
    pub(super) fn output_history_target(&self, cx: &App) -> Option<(Uuid, QueryKey, String)> {
        // The table query is Jnana's SQL and is never recorded.
        if self.run_kind == Some(super::RunKind::Table) {
            return None;
        }
        let connection = self.connection(cx)?;
        let output = self.outputs.get(self.selected_output)?;
        let sql = output.sql.trim().to_string();
        if sql.is_empty() {
            return None;
        }
        let (connection, key) = history_target_of(connection, output.engine, &sql);
        Some((connection, key, sql))
    }

    /// The receipt's History button: the shown result's statement.
    pub(super) fn show_output_history(&mut self, cx: &mut Context<Self>) {
        if let Some((connection, key, sql)) = self.output_history_target(cx) {
            cx.emit(QueryTabEvent::ShowHistory { connection, key, sql });
        }
    }

    /// Counts the runs History holds of the shown result's statement, off
    /// the UI thread, for the receipt's History button. Called when the
    /// shown result changes.
    pub(super) fn refresh_history_count(&mut self, cx: &mut Context<Self>) {
        let Some((_, key, _)) = self.output_history_target(cx) else {
            self.history_count = None;
            self.history_count_task = None;
            return;
        };
        let Some(history) = jnana_connections::StatementLog::global(cx).read(cx).history() else {
            self.history_count = None;
            return;
        };
        // Keep the count shown while the new one is read, if it is the same statement.
        if self.history_count.is_some_and(|(k, _)| k != key) {
            self.history_count = None;
        }
        self.history_count_task = Some(cx.spawn(async move |this, cx| {
            // The writer commits in batches: the run that just ended may land a moment later.
            cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
            let count = cx
                .background_executor()
                .spawn(async move { history.count_runs(key, &jnana_db::history::RunFilter::default()).ok() })
                .await;
            _ = this.update(cx, |this, cx| {
                this.history_count = count.map(|n| (key, n));
                this.history_count_task = None;
                cx.notify();
            });
        }));
    }

    /// Runs History holds of the shown result's statement, once read.
    pub(super) fn shown_history_count(&self, cx: &App) -> Option<u64> {
        let (_, key, _) = self.output_history_target(cx)?;
        self.history_count.filter(|(k, _)| *k == key).map(|(_, n)| n)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn menu_shape(rows: &[EditorMenuRow]) -> Vec<Option<(&'static str, bool)>> {
        rows.iter()
            .map(|row| match row {
                EditorMenuRow::Item { label, enabled, .. } => Some((*label, *enabled)),
                EditorMenuRow::Separator => None,
            })
            .collect()
    }

    #[test]
    fn the_editor_menu_keeps_its_items_and_rules() {
        assert_eq!(
            menu_shape(&editor_menu_rows(false, false, false)),
            vec![
                Some(("Run statement", false)),
                Some(("Explain statement", false)),
                None,
                Some(("Cut", false)),
                Some(("Copy", false)),
                Some(("Paste", true)),
                Some(("Select all", true)),
                None,
                Some(("Show result history", false)),
            ]
        );
        let all = menu_shape(&editor_menu_rows(true, true, true));
        assert!(all.iter().flatten().all(|(_, enabled)| *enabled));
    }

    #[test]
    fn the_editor_menu_items_dispatch_their_actions() {
        let rows = editor_menu_rows(true, true, true);
        let actions: Vec<_> = rows
            .iter()
            .filter_map(|row| match row {
                EditorMenuRow::Item { action, .. } => Some(action.name()),
                EditorMenuRow::Separator => None,
            })
            .collect();
        assert_eq!(actions[0], RunStatement.name());
        assert_eq!(actions[1], ExplainStatement.name());
        assert_eq!(actions[6], ShowStatementHistory.name());
    }

    #[test]
    fn a_file_tab_runs_from_its_file() {
        let path = PathBuf::from("/scripts/orders.sql");
        assert_eq!(run_source_of(Some(&path), false, "orders.sql"), RunSource::File(path));
    }

    #[test]
    fn the_scratch_tab_runs_from_its_scratch_file() {
        let path = PathBuf::from("/data/scratch/shop.sql");
        assert_eq!(run_source_of(Some(&path), true, "shop scratch"), RunSource::Scratch(path));
    }

    #[test]
    fn an_unsaved_tab_runs_from_itself_by_title() {
        assert_eq!(run_source_of(None, false, "Query 3"), RunSource::QueryTab { title: "Query 3".into() });
        // A scratch tab whose file couldn't be made is still a tab.
        assert_eq!(run_source_of(None, true, "Query 3"), RunSource::QueryTab { title: "Query 3".into() });
    }

    #[test]
    fn the_statement_at_the_cursor() {
        let text = "select 1;\nselect 2;\n";
        let cursor = text.find('2').unwrap();
        let stmt = history_statement(text, cursor..cursor, cursor, Engine::Postgres).unwrap();
        assert!(stmt.starts_with("select 2"), "{stmt}");
    }

    #[test]
    fn a_selection_of_one_statement_wins_over_the_cursor() {
        let text = "select 1;\nselect 2;\n";
        let start = text.find("select 2").unwrap();
        let end = start + "select 2".len();
        let stmt = history_statement(text, start..end, 0, Engine::Postgres).unwrap();
        assert_eq!(stmt, "select 2");
    }

    #[test]
    fn a_selection_of_several_statements_falls_back_to_the_cursor() {
        let text = "select 1;\nselect 2;\n";
        let stmt = history_statement(text, 0..text.len(), 0, Engine::Postgres).unwrap();
        assert!(stmt.starts_with("select 1"), "{stmt}");
    }

    #[test]
    fn nothing_at_an_empty_editor() {
        assert_eq!(history_statement("   ", 0..0, 1, Engine::Postgres), None);
    }

    #[test]
    fn the_target_is_keyed_as_history_keys_runs() {
        let connection = Uuid::new_v4();
        let (c, key) = history_target_of(connection, Engine::Postgres, "select 2;");
        assert_eq!(c, connection);
        assert_eq!(key, QueryKey::of(connection, Engine::Postgres, "select 2;"));
        assert_ne!(key, QueryKey::of(Uuid::new_v4(), Engine::Postgres, "select 2;"));
    }
}
