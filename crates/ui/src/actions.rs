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
    ]
);

/// Key context of a query tab.
pub const QUERY_CONTEXT: &str = "QueryTab";
/// Key context of a result grid.
pub const RESULTS_CONTEXT: &str = "QueryResults";

fn bind(keys: &str, action: Box<dyn Action>, context: Option<&str>, cx: &App) -> KeyBinding {
    let predicate = context.map(|c| Rc::new(KeyBindingContextPredicate::parse(c).expect("valid key context")));
    KeyBinding::load(keys, action, predicate, false, None, cx).expect("valid keystroke")
}

pub(crate) fn bind_keys(cx: &mut App) {
    let bindings = vec![
        bind("secondary-k", Box::new(OpenPalette), None, cx),
        bind("secondary-;", Box::new(OpenPreferences), None, cx),
        bind("secondary-,", Box::new(OpenPreferences), None, cx),
        bind("secondary-t", Box::new(NewTab), None, cx),
        bind("secondary-w", Box::new(CloseTab), None, cx),
        bind("secondary-n", Box::new(NewConnection), None, cx),
        bind("secondary-b", Box::new(ToggleSidebar), None, cx),
        bind("secondary-j", Box::new(ToggleActivity), None, cx),
        bind("secondary-q", Box::new(Quit), None, cx),
        bind("secondary-shift-w", Box::new(CloseWindow), None, cx),
        bind("secondary-enter", Box::new(RunStatement), Some(QUERY_CONTEXT), cx),
        bind("secondary-shift-enter", Box::new(RunScript), Some(QUERY_CONTEXT), cx),
        bind("escape", Box::new(CancelRun), Some(QUERY_CONTEXT), cx),
        bind("secondary-c", Box::new(CopyCell), Some(RESULTS_CONTEXT), cx),
        bind("secondary-shift-c", Box::new(CopyRow), Some(RESULTS_CONTEXT), cx),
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
        ("New query tab", Box::new(NewTab), None),
        ("Close tab", Box::new(CloseTab), None),
        ("New connection", Box::new(NewConnection), None),
        ("Toggle sidebar", Box::new(ToggleSidebar), None),
        ("Toggle activity", Box::new(ToggleActivity), None),
        ("Copy cell", Box::new(CopyCell), Some(RESULTS_CONTEXT)),
        ("Copy row", Box::new(CopyRow), Some(RESULTS_CONTEXT)),
        ("Quit", Box::new(Quit), None),
    ]
}
