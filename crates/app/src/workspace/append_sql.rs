//! Adding a statement at the end of a query tab's text, selected, and run
//! when asked.
//!
//! Not here: which tab takes it (`palette/actions.rs`).

use gpui_kit::{Context, Window};
use jnana_query::QueryTab;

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
