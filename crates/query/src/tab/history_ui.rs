//! What History records about the tab's runs (phase 7, step 3).
//!
//! **Where a run came from.** The db layer records every user run by
//! itself; the tab only says where it ran from ([`RunSource`]): a file tab
//! its file, the connection's scratch tab its scratch file, an unsaved
//! query tab its title. Table queries, paging and the other reads Jnana
//! makes go through the unrecorded paths and say nothing.
//!
//! Result history — the tab, the comparison, the kept result sets — was
//! removed at the user's request. What is left here is the *store* half:
//! these records are what the palette's search, Recent, Often used and the
//! `names` table are built from, so they outlive the feature that once
//! displayed them. Don't mistake the file's name for the feature's.

use std::path::Path;

use gpui_kit::base::input;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::{Action, App, Context, DismissEvent, Focusable as _, WeakEntity, Window};
use jnana_db::history::RunSource;
use jnana_db::RunRequest;
use jnana_ui::actions::{ExplainStatement, RunStatement};

use super::{OpenMenu, QueryTab};

/// Where a run of a tab comes from: its file (a scratch tab's file is a
/// scratch file), else the tab, by its title.
pub(crate) fn run_source_of(file: Option<&Path>, scratch: bool, title: &str) -> RunSource {
    match file {
        Some(path) if scratch => RunSource::Scratch(path.to_path_buf()),
        Some(path) => RunSource::File(path.to_path_buf()),
        None => RunSource::QueryTab { title: title.to_string() },
    }
}

/// One row of the query editor's right-click menu.
pub(crate) enum EditorMenuRow {
    Item { label: &'static str, action: Box<dyn Action>, enabled: bool },
    Separator,
}

/// The query editor's right-click menu (canvas 7.2): the run commands, then
/// the edit items. Each item dispatches its action, so the shortcuts show
/// from the key bindings. "Show result history" went with Result history.
pub(crate) fn editor_menu_rows(has_selection: bool, has_statement: bool) -> Vec<EditorMenuRow> {
    let item = |label, action: Box<dyn Action>, enabled| EditorMenuRow::Item { label, action, enabled };
    vec![
        item("Run statement", Box::new(RunStatement), has_statement),
        item("Explain statement", Box::new(ExplainStatement), has_statement),
        EditorMenuRow::Separator,
        item("Cut", Box::new(input::Cut), has_selection),
        item("Copy", Box::new(input::Copy), has_selection),
        item("Paste", Box::new(input::Paste), true),
        item("Select all", Box::new(input::SelectAll), true),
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
        let rows = editor_menu_rows(has_selection, has_statement);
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
            menu_shape(&editor_menu_rows(false, false)),
            vec![
                Some(("Run statement", false)),
                Some(("Explain statement", false)),
                None,
                Some(("Cut", false)),
                Some(("Copy", false)),
                Some(("Paste", true)),
                Some(("Select all", true)),
            ]
        );
        // "Show result history" was the last row; it went with the feature,
        // and so did the separator above it — a menu must not end on one.
        let all = menu_shape(&editor_menu_rows(true, true));
        assert!(all.iter().flatten().all(|(_, enabled)| *enabled));
        assert!(all.last().is_some_and(Option::is_some), "the menu does not end on a separator");
    }

    #[test]
    fn the_editor_menu_items_dispatch_their_actions() {
        let rows = editor_menu_rows(true, true);
        let actions: Vec<_> = rows
            .iter()
            .filter_map(|row| match row {
                EditorMenuRow::Item { action, .. } => Some(action.name()),
                EditorMenuRow::Separator => None,
            })
            .collect();
        assert_eq!(actions[0], RunStatement.name());
        assert_eq!(actions[1], ExplainStatement.name());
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

}
