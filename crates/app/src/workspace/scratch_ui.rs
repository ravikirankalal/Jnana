//! Each connection's scratch tab: the tab of its scratch file
//! ([`crate::scratch`]), first in its strip, never closed on its own. The
//! strip holds it apart from the other query tabs, so every way of opening
//! the file (opening the connection, `/` in the palette, a recent query with
//! no file, File › Open on it, restoring a session) brings this one tab
//! forward.

use gpui_kit::{Context, Entity, SharedString, Window};
use jnana_connections::ConnectionRegistry;
use jnana_query::QueryTab;
use uuid::Uuid;

use super::Workspace;
use crate::{scratch, scripts};

impl Workspace {
    /// The scratch tab of the open connection `connection`, made (with its
    /// file, on first use) when it has none. Not brought forward; `held`
    /// waits for the connection like the other restored tabs.
    pub(super) fn ensure_scratch_tab(
        &mut self,
        connection: Uuid,
        held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<QueryTab>> {
        if let Some(tab) = self.conns.scratch(connection) {
            return Some(tab.clone());
        }
        self.conns.get(connection)?;
        let path = match scratch::ensure(connection, cx) {
            Ok(path) => path,
            Err(e) => {
                log::warn!("couldn’t make the scratch file of {connection}: {e}");
                self.open_unsaved_instead(connection, &e, window, cx);
                return None;
            }
        };
        let title = scratch_title(connection, cx);
        let tab = scripts::open_file_tab(&path, connection, window, cx);
        tab.update(cx, |tab, cx| {
            tab.set_custom_title(Some(title), cx);
            // Phase 7: its runs record their source as Scratch, not File.
            tab.set_scratch(true);
            if held {
                tab.set_held(true, cx);
            }
        });
        if !self.conns.set_scratch(connection, tab.clone()) {
            return None;
        }
        self.wire_tab(&tab, window, cx);
        Some(tab)
    }

    /// No scratch file: the connection still has a tab to type in, not saved
    /// to any file, and the status bar says so for as long as that is true
    /// ([`QueryTab::not_saved`]). Beside tabs that came back, the reason is
    /// said once.
    fn open_unsaved_instead(&mut self, connection: Uuid, why: &std::io::Error, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.conns.get(connection).map(|c| c.strip()).unwrap_or_default();
        if tabs.iter().any(|t| t.read(cx).stands_in()) {
            return;
        }
        if !tabs.is_empty() {
            self.show_note(&format!("The scratch file couldn’t be made: {}.", jnana_ui::io_words(why)), window, cx);
            return;
        }
        self.add_query_tab(connection, String::new(), false, window, cx);
        if let Some(tab) = self.conns.get(connection).and_then(|c| c.strip().pop()) {
            tab.update(cx, |tab, cx| tab.set_no_file(why, cx));
        }
    }

    /// Brings `connection`'s one scratch tab forward, opening the connection
    /// (and the tab) when needed.
    pub fn show_scratch(&mut self, connection: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<QueryTab>> {
        ConnectionRegistry::global(cx).read(cx).profile(connection)?;
        self.open_conn_tab(connection, window, cx);
        let tab = self.ensure_scratch_tab(connection, false, window, cx)?;
        self.leave_start_page(cx);
        self.conns.show_query(&tab);
        self.bring_forward(connection, cx);
        self.sync_open_tables(cx);
        self.focus_front(window, cx);
        self.persist_session(cx);
        cx.notify();
        Some(tab)
    }

    /// A recent query with no file to go back to: added at the end of its
    /// connection's scratch file and selected there, and run when `run`.
    pub fn open_in_scratch(&mut self, connection: Uuid, sql: &str, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.show_scratch(connection, window, cx) else {
            // No scratch file could be made: a new tab still takes it.
            self.open_sql_on(connection, sql.to_string(), run, window, cx);
            return;
        };
        tab.update(cx, |tab, cx| append_sql(tab, sql, run, window, cx));
    }

    /// Whether `tab` is a connection's scratch tab.
    pub fn is_scratch_tab(&self, tab: &Entity<QueryTab>) -> bool {
        self.conns.is_scratch(tab)
    }

    /// Names each scratch tab after its connection as it is called now.
    pub(super) fn sync_scratch_titles(&mut self, cx: &mut Context<Self>) {
        let tabs: Vec<(Uuid, Entity<QueryTab>)> =
            self.conns.tabs().iter().filter_map(|c| c.scratch.clone().map(|tab| (c.id, tab))).collect();
        for (connection, tab) in tabs {
            let title = scratch_title(connection, cx);
            if tab.read(cx).custom_title() != Some(&title) {
                tab.update(cx, |tab, cx| tab.set_custom_title(Some(title), cx));
            }
        }
    }
}

/// "shop scratch", after the connection's name now.
fn scratch_title(connection: Uuid, cx: &gpui_kit::App) -> SharedString {
    let name = ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
    scratch::title(&name).into()
}

/// Adds `sql` after the tab's text (a blank line between) and selects it;
/// runs it when `run`.
pub(crate) fn append_sql(tab: &mut QueryTab, sql: &str, run: bool, window: &mut Window, cx: &mut Context<QueryTab>) {
    let editor = tab.editor().clone();
    let text = editor.read(cx).value().to_string();
    let len = text.len();
    let gap = separator_after(&text);
    editor.update(cx, |e, cx| e.set_selected_range(len..len, cx));
    tab.insert_at_cursor(&format!("{gap}{sql}"), window, cx);
    let start = len + gap.len();
    editor.update(cx, |e, cx| e.set_selected_range(start..start + sql.len(), cx));
    if run {
        tab.run_statement(window, cx);
    }
}

/// What goes between a tab's text and a statement added after it: a blank
/// line, or nothing in an empty tab.
fn separator_after(text: &str) -> &'static str {
    if text.trim().is_empty() || text.ends_with("\n\n") {
        ""
    } else if text.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    }
}

#[cfg(test)]
mod tests {
    use super::separator_after;

    #[test]
    fn an_added_statement_starts_after_a_blank_line() {
        assert_eq!(separator_after(""), "");
        assert_eq!(separator_after("  \n"), "");
        assert_eq!(separator_after("SELECT 1;"), "\n\n");
        assert_eq!(separator_after("SELECT 1;\n"), "\n");
        assert_eq!(separator_after("SELECT 1;\n\n"), "");
    }
}
