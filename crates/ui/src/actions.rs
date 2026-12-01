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
        // Query tab title menu.
        RenameTab,
        // Results: copy in the remembered format, and the Raw view.
        CopyResults,
        ToggleRawResults,
        // Table tabs: run the read-only table query from anywhere in the tab.
        RunTableQuery,
    ]
);

/// Key context of a query tab.
pub const QUERY_CONTEXT: &str = "QueryTab";
/// Key context of a result grid.
pub const RESULTS_CONTEXT: &str = "QueryResults";
/// The SQL editor inside a query tab. Bindings here outrank the editor's own
/// (``cmd-shift-f`` is the editor's Replace on macOS; Format SQL wins).
const EDITOR_IN_QUERY: &str = "QueryTab > Input";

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
        // ⌘0 is the table query of a table tab (a no-op in regular tabs).
        key_binding("secondary-0", Box::new(RunTableQuery), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-e", Box::new(ExplainStatement), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-shift-e", Box::new(ExplainAnalyze), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-c", Box::new(CopyCell), Some(RESULTS_CONTEXT), cx),
        key_binding("secondary-shift-c", Box::new(CopyRow), Some(RESULTS_CONTEXT), cx),
        // Anywhere in a query tab; in a result grid CopyRow (above) answers
        // the same keys and copies the same way.
        key_binding("secondary-shift-c", Box::new(CopyResults), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-shift-r", Box::new(ToggleRawResults), Some(QUERY_CONTEXT), cx),
        // Pins (or unpins) the selected cell's column.
        key_binding("secondary-shift-p", Box::new(TogglePinColumn), Some(RESULTS_CONTEXT), cx),
        // Panes. ⌘J stays Activity; the output panel hides and shows with ⇧⌘J.
        key_binding("secondary-i", Box::new(ToggleDetails), None, cx),
        key_binding("secondary-shift-j", Box::new(ToggleOutput), None, cx),
        key_binding("secondary-shift-m", Box::new(MaximizeOutput), None, cx),
        // X11 and Wayland report ⇧\ as "|"; the last binding is the one menus show.
        key_binding("secondary-|", Box::new(DockOutput), None, cx),
        key_binding("secondary-shift-\\", Box::new(DockOutput), None, cx),
        key_binding("secondary-shift-f", Box::new(FormatSql), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-shift-f", Box::new(FormatSql), Some(EDITOR_IN_QUERY), cx),
        key_binding("f2", Box::new(RenameTab), None, cx),
    ];
    cx.bind_keys(bindings);
    // Back and forward through the query tabs you visited. ⌘[ and ⌘] belong
    // to the editor (outdent, indent), so: ⌃- and ⌃⇧- on macOS, as in Xcode
    // and VS Code; Alt+← and Alt+→ elsewhere, as in browsers and file managers.
    let (back, forward) =
        if cfg!(target_os = "macos") { ("ctrl--", "ctrl-shift--") } else { ("alt-left", "alt-right") };
    let navigation = vec![
        key_binding(back, Box::new(NavigateBack), None, cx),
        key_binding(forward, Box::new(NavigateForward), None, cx),
    ];
    cx.bind_keys(navigation);
}

/// The keyboard reference shown in Preferences: label, action and the key
/// context its binding lives in.
pub fn shortcut_reference() -> Vec<(&'static str, Box<dyn Action>, Option<&'static str>)> {
    vec![
        ("Command palette", Box::new(OpenPalette), None),
        ("Preferences", Box::new(OpenPreferences), None),
        ("Run statement at cursor", Box::new(RunStatement), Some(QUERY_CONTEXT)),
        ("Run script", Box::new(RunScript), Some(QUERY_CONTEXT)),
        ("Run table query (table tabs)", Box::new(RunTableQuery), Some(QUERY_CONTEXT)),
        ("Cancel running statement", Box::new(CancelRun), Some(QUERY_CONTEXT)),
        ("Explain statement", Box::new(ExplainStatement), Some(QUERY_CONTEXT)),
        ("Explain analyze (runs the statement)", Box::new(ExplainAnalyze), Some(QUERY_CONTEXT)),
        ("New query tab", Box::new(NewTab), None),
        ("Close tab", Box::new(CloseTab), None),
        ("New connection", Box::new(NewConnection), None),
        ("Query history", Box::new(ShowHistory), None),
        ("Rename tab", Box::new(RenameTab), None),
        ("Back to previous tab", Box::new(NavigateBack), None),
        ("Forward to next tab", Box::new(NavigateForward), None),
        ("Format SQL", Box::new(FormatSql), Some(QUERY_CONTEXT)),
        ("Toggle sidebar", Box::new(ToggleSidebar), None),
        ("Toggle table details", Box::new(ToggleDetails), None),
        ("Toggle output panel", Box::new(ToggleOutput), None),
        ("Maximize output panel", Box::new(MaximizeOutput), None),
        ("Dock output panel right or bottom", Box::new(DockOutput), None),
        ("Toggle activity", Box::new(ToggleActivity), None),
        ("Copy cell", Box::new(CopyCell), Some(RESULTS_CONTEXT)),
        ("Copy results (selected rows, else all)", Box::new(CopyResults), Some(QUERY_CONTEXT)),
        ("Show raw results", Box::new(ToggleRawResults), Some(QUERY_CONTEXT)),
        ("Pin or unpin column", Box::new(TogglePinColumn), Some(RESULTS_CONTEXT)),
        ("Quit", Box::new(Quit), None),
    ]
}
