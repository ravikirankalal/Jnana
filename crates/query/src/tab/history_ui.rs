//! What History records about the tab's runs (phase 7, step 3), and the seam
//! for "Show history".
//!
//! - **Where a run came from.** The db layer records every user run by
//!   itself; the tab only says where it ran from ([`RunSource`]): a file
//!   tab its file, the connection's scratch tab its scratch file, an
//!   unsaved query tab its title. Table queries, paging and the other reads
//!   Jnana makes go through the unrecorded paths and say nothing.
//! - **Show history.** The statement at the cursor (or the one selected)
//!   names a query on the tab's connection ([`QueryKey`]). The action emits
//!   [`QueryTabEvent::ShowHistory`]; the history tab it opens comes later,
//!   once its canvas is approved.

use std::ops::Range;
use std::path::Path;

use gpui_kit::{App, Context, Window, actions};
use jnana_db::history::{QueryKey, RunSource};
use jnana_db::{Engine, RunRequest};
use uuid::Uuid;

use super::{QueryTab, QueryTabEvent};

actions!(
    jnana,
    [
        /// The run history of the statement at the cursor.
        ShowStatementHistory
    ]
);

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

impl QueryTab {
    /// Where this tab's runs come from, for History.
    pub fn run_source(&self) -> RunSource {
        run_source_of(self.file_path(), self.scratch, &self.title)
    }

    /// A request that says only where the run comes from: the base of every
    /// request the tab sends, so a run sent again after a yes keeps its
    /// source.
    pub(super) fn source_request(&self) -> RunRequest {
        RunRequest { source_file: self.file_path().map(Path::to_path_buf), source: Some(self.run_source()), ..RunRequest::default() }
    }

    /// What "Show history" opens for the statement at the cursor: the tab's
    /// connection and the statement's [`QueryKey`]. `None` without a
    /// connection or a statement there.
    pub fn history_target(&self, cx: &App) -> Option<(Uuid, QueryKey)> {
        let connection = self.connection(cx)?;
        let engine = self.engine(cx)?;
        let editor = self.editor.read(cx);
        let text = editor.value().to_string();
        let sql = history_statement(&text, editor.selected_range(), editor.cursor(), engine)?;
        Some(history_target_of(connection, engine, &sql))
    }

    /// [`ShowStatementHistory`]: asks the window to open the history of the
    /// statement at the cursor. Nothing without one.
    pub(super) fn on_show_statement_history(&mut self, _: &ShowStatementHistory, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((connection, key)) = self.history_target(cx) {
            cx.emit(QueryTabEvent::ShowHistory { connection, key });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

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
