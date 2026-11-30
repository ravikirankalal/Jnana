//! Commands shared across features, and their key bindings.
//!
//! Bindings use `secondary-`, which GPUI resolves to ⌘ on macOS and Ctrl
//! elsewhere. Workspace-wide commands have no key context so they work from any
//! focused control (the editor, the grid, the tree); query commands are scoped
//! to a query tab. Esc is bound to `CancelRun` in the query tab; the tab
//! propagates it when nothing is running. ⌘/ is intentionally left unbound.

use std::rc::Rc;

use gpui_kit::{Action, App, KeyBinding, KeyBindingContextPredicate, actions};

actions!(
    jnana,
    [
        RunStatement,
        RunScript,
        CancelRun,
        NewTab,
        CloseTab,
        NewConnection,
        ToggleSidebar,
        ToggleActivity,
        OpenPalette,
        OpenPreferences,
        Quit,
        CloseWindow,
        CopyCell,
        CopyRow,
        TogglePinColumn,
        ShowHistory,
        ExplainStatement,
        ExplainAnalyze,
        // v2 phase 1 panes (bound by the shell owner).
        ToggleDetails,
        ToggleOutput,
        MaximizeOutput,
        DockOutput,
        FormatSql,
        ToggleWordWrap,
        NavigateBack,
        NavigateForward,
    ]
);

/// Key context of a query tab.
pub const QUERY_CONTEXT: &str = "QueryTab";
/// Key context of a result grid.
pub const RESULTS_CONTEXT: &str = "QueryResults";

/// Builds a key binding from a key string that may use `secondary-` (⌘ on macOS,
/// Ctrl elsewhere). `KeyBinding::new` does not accept `secondary-` and panics.
///
/// ```ignore
/// cx.bind_keys([key_binding("secondary-c", Box::new(CopyName), Some("ExplorerTree"), cx)]);
/// ```
pub fn key_binding(keys: &str, action: Box<dyn Action>, context: Option<&str>, cx: &App) -> KeyBinding {
    let predicate = context.map(|c| Rc::new(KeyBindingContextPredicate::parse(c).expect("valid key context")));
    KeyBinding::load(keys, action, predicate, false, None, cx).expect("valid keystroke")
}

pub(crate) fn bind_keys(cx: &mut App) {
    let bindings = vec![
        key_binding("secondary-k", Box::new(OpenPalette), None, cx),
        key_binding("secondary-;", Box::new(OpenPreferences), None, cx),
        key_binding("secondary-,", Box::new(OpenPreferences), None, cx),
        key_binding("secondary-t", Box::new(NewTab), None, cx),
        key_binding("secondary-w", Box::new(CloseTab), None, cx),
        key_binding("secondary-n", Box::new(NewConnection), None, cx),
        key_binding("secondary-b", Box::new(ToggleSidebar), None, cx),
        key_binding("secondary-j", Box::new(ToggleActivity), None, cx),
        key_binding("secondary-q", Box::new(Quit), None, cx),
        key_binding("secondary-y", Box::new(ShowHistory), None, cx),
        key_binding("secondary-shift-w", Box::new(CloseWindow), None, cx),
        key_binding("secondary-enter", Box::new(RunStatement), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-shift-enter", Box::new(RunScript), Some(QUERY_CONTEXT), cx),
        key_binding("escape", Box::new(CancelRun), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-e", Box::new(ExplainStatement), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-shift-e", Box::new(ExplainAnalyze), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-c", Box::new(CopyCell), Some(RESULTS_CONTEXT), cx),
        key_binding("secondary-shift-c", Box::new(CopyRow), Some(RESULTS_CONTEXT), cx),
        // Pins (or unpins) the selected cell's column.
        key_binding("secondary-shift-p", Box::new(TogglePinColumn), Some(RESULTS_CONTEXT), cx),
    ];
    cx.bind_keys(bindings);
}

/// The keyboard reference shown in Preferences: label, action and the key
/// context its binding lives in.
pub fn shortcut_reference() -> Vec<(&'static str, Box<dyn Action>, Option<&'static str>)> {
    vec![
        ("Command palette", Box::new(OpenPalette), None),
        ("Preferences", Box::new(OpenPreferences), None),
        ("Run statement at cursor", Box::new(RunStatement), Some(QUERY_CONTEXT)),
        ("Run script", Box::new(RunScript), Some(QUERY_CONTEXT)),
        ("Cancel running statement", Box::new(CancelRun), Some(QUERY_CONTEXT)),
        ("Explain statement", Box::new(ExplainStatement), Some(QUERY_CONTEXT)),
        ("Explain analyze (runs the statement)", Box::new(ExplainAnalyze), Some(QUERY_CONTEXT)),
        ("New query tab", Box::new(NewTab), None),
        ("Close tab", Box::new(CloseTab), None),
        ("New connection", Box::new(NewConnection), None),
        ("Query history", Box::new(ShowHistory), None),
        ("Toggle sidebar", Box::new(ToggleSidebar), None),
        ("Toggle activity", Box::new(ToggleActivity), None),
        ("Copy cell", Box::new(CopyCell), Some(RESULTS_CONTEXT)),
        ("Copy row", Box::new(CopyRow), Some(RESULTS_CONTEXT)),
        ("Pin or unpin column", Box::new(TogglePinColumn), Some(RESULTS_CONTEXT)),
        ("Quit", Box::new(Quit), None),
    ]
}
