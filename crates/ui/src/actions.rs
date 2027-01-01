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
        /// Open or close the panel with the selected cell's whole value
        /// (⇧↵ in a grid).
        ShowWholeValue,
        DeleteRows,
        EditCell,
        SetCellNull,
        UndoChange,
        /// Edit mode: go to the next change, or the one before (⌥↓, ⌥↑).
        NextChange,
        PreviousChange,
        TogglePinColumn,
        /// A table tab's grid: follow the selected cell's foreign key, or
        /// open the menu of where its row leads (⌥↵, ⌥⇧↵ in a new tab).
        FollowForeignKey,
        FollowForeignKeyInNewTab,
        ShowHistory,
        ExplainStatement,
        ExplainAnalyze,
        // v2 phase 1 panes (bound by the shell owner).
        ToggleDetails,
        ChooseDetailsTable,
        ToggleOutput,
        MaximizeOutput,
        DockOutput,
        FormatSql,
        /// The menu bar's Find in SQL. The kit's own `input::Search` is taken
        /// by every text field, searchable or not, so it cannot grey an item.
        FindInSql,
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
        // Phase 2: scripts, statements, grid.
        /// The Statements dialog of the open file (⌘E).
        OpenStatements,
        /// Save the front tab's script; a never-saved tab asks where (⌘S).
        SaveScript,
        /// Save the front tab's script under a new name, always asking (⌘⇧S).
        SaveScriptAs,
        /// Write every tab's pending edits now; never-saved tabs in Ask mode
        /// ask where, one by one (⌘⌥S).
        SaveAll,
        /// Open a .sql file into a tab (⌘O).
        OpenScriptFile,
        /// Show the sidebar's Connections page (⌘⇧O, phase 11f; the
        /// switcher's "All connections…" since phase 21).
        ShowConnectionsView,
        /// Phase 21: the connection switcher under the connection header
        /// (its ▾, the palette's "Switch connection…"). No key yet.
        OpenSwitcher,
        /// Phase 21: a table or view of the connection in front, picked in
        /// the palette's Tables scope, opens in a table tab (⌘⌥T, the "+"
        /// menu's "Table or view…").
        NewTableTab,
        /// Show the sidebar's Database view (⌘⇧D).
        ShowDatabaseView,
        /// Show the sidebar's Scripts view (⌘⇧E).
        ShowScriptsView,
        /// Show the Agent page of the connection in front, while an agent
        /// is connected or worked there (the palette's "Show agent activity"; ⌘⇧A since
        /// phase 20, in every context: ⌘J stays a query tab's Activity).
        ShowAgentActivity,
        /// Refresh the sidebar's active view (⌘R, F5).
        RefreshSidebar,
        /// Find in the result grid (⌘F while the grid has focus; anywhere
        /// in a table tab, phase 22).
        FindInResults,
        /// Phase 22: a table tab's previous (next) recent view (⌥⌘[ / ⌥⌘],
        /// Alt+[ / Alt+] elsewhere). The table tab handles them.
        PreviousView,
        NextView,
        /// Phase 22: open the front table tab's table query in a new query
        /// tab, not run (the path row, the palette, the tab menus). No key.
        /// The workspace handles it; a no-op unless a table tab is in front.
        OpenAsQuery,
        // A table tab's docked panel (its Activity): Esc from inside it.
        CloseDockedPanel,
        /// Phase 21b: open the left panel's filter and focus it (⌘F with
        /// focus in Connections, Database, Scripts or the Agent panel; in
        /// the open field, selects its text). The panel answers.
        FocusPanelFilter,
        /// ⇧F10: the right-click menu of the item that has the keyboard, at
        /// the item. The item's owner answers ([`crate::ItemAnchor`]).
        OpenContextMenu,
        /// Turn the table tab's edit mode on or off (no default key).
        ToggleEditMode,
        /// The connection before (after) the current one in the switcher's
        /// order, wrapping (phase 21: ⌃⌘[ / ⌃⌘], Ctrl+Alt+[ / ] elsewhere;
        /// ⌘[ / ⌘] before). The name stays from the connection strip.
        PrevConnectionTab,
        NextConnectionTab,
        /// The tab before (after) the front one in the bar, every kind,
        /// wrapping (⌘⇧[ / ⌘⇧]).
        PrevQueryTab,
        NextQueryTab,
        /// Move the tab in front one place left (right) in its bar, without
        /// changing which tab is in front (board tabs-reorder: ⌘⌥← / ⌘⌥→ on
        /// macOS, Ctrl+Shift+PageUp / PageDown elsewhere).
        MoveTabLeft,
        MoveTabRight,
        /// Phase 21: reopen the tab closed last on the current connection
        /// (⌘⇧T), this session only.
        ReopenClosedTab,
        /// Phase 12: name every unnamed statement of the front tab without
        /// running it (palette, Preferences › Editor › Name them). No key.
        /// The query tab handles it.
        NameQueriesInFile,
        /// Phase 12: Rename query… on the statement at the cursor (palette,
        /// the ⋯ of a statement in ⌘E). No key. The query tab handles it.
        RenameQuery,
        /// Phase 13: open the suggestion list now, at the caret (Ctrl+Space,
        /// ⌥Esc on macOS where Ctrl+Space may switch input sources). The
        /// query tab handles it; the terminal's prompt binds the same keys to its
        /// own `SuggestOpen`.
        ShowSuggestions,
        /// Phase 30, the menu bar: Preferences › About.
        ShowAbout,
        /// Phase 30: the menu bar's Hide Jnana, Hide Others and Show All.
        HideApp,
        HideOthers,
        ShowAll,
        /// Phase 30: add a folder of scripts to the connection in front.
        AddFolder,
        /// Phase 30: Close connection… on the connection in front.
        CloseConnection,
        /// Phase 30: Preferences › Keyboard shortcuts.
        ShowShortcuts,
        /// Phase 30: this version's page on GitHub.
        OpenReleaseNotes,
        /// Phase 30: the window.
        Minimize,
        Zoom,
        ToggleFullScreen,
    ]
);

/// Preferences › About, checking at once (the menu bar). `no_register`:
/// nothing outside the window can build it by name.
#[derive(Clone, Copy, PartialEq, Eq, Debug, gpui_kit::Action)]
#[action(namespace = jnana, no_json, no_register)]
pub struct CheckForUpdates;

/// The Report a problem dialog (the menu bar); `no_register` as above.
#[derive(Clone, Copy, PartialEq, Eq, Debug, gpui_kit::Action)]
#[action(namespace = jnana, no_json, no_register)]
pub struct ReportProblem;

/// The appearance: "system", "light" or "dark" (the menu bar).
#[derive(Clone, Copy, PartialEq, Eq, Debug, gpui_kit::Action)]
#[action(namespace = jnana, no_json)]
pub struct SetAppearance(pub &'static str);

/// [`ShowSuggestions`]: Ctrl+Space, or ⌥Esc on macOS (Ctrl+Space switches
/// input sources there by default).
pub const SHOW_SUGGESTIONS_KEYS: &str = if cfg!(target_os = "macos") { "alt-escape" } else { "ctrl-space" };

/// [`ShowHistory`]: "Queries", the palette in its `!` scope. ⌘Y on
/// macOS, Ctrl+H elsewhere, in every context (phase 7, decision 8).
pub const SHOW_HISTORY_KEYS: &str = if cfg!(target_os = "macos") { "cmd-y" } else { "ctrl-h" };

/// [`ShowAgentActivity`]: ⌘⇧A (Ctrl+Shift+A elsewhere), in every context
/// (phase 20, EP4).
pub const SHOW_AGENT_ACTIVITY_KEYS: &str = "secondary-shift-a";

/// Phase 21: switch to connection `n` (1-based) in the switcher's order:
/// ⌃⌘1–9 on macOS, Ctrl+Alt+1–9 elsewhere (⌃1–9 is Run statement N there).
#[derive(Clone, Copy, PartialEq, Eq, Debug, gpui_kit::Action)]
#[action(namespace = jnana, no_json)]
pub struct SwitchToConnection(pub usize);

/// The modifiers of the connection keys (phase 21): ⌃⌘ on macOS, Ctrl+Alt
/// elsewhere.
pub const CONNECTION_KEYS: &str = if cfg!(target_os = "macos") { "ctrl-cmd" } else { "ctrl-alt" };

/// Run statement `n` (1-based) of the front tab: ⌘1–⌘9.
#[derive(Clone, Copy, PartialEq, Eq, Debug, gpui_kit::Action)]
#[action(namespace = jnana, no_json)]
pub struct RunStatementN(pub usize);

/// Key context of a query tab.
pub const QUERY_CONTEXT: &str = "QueryTab";
/// Key context of a result grid.
pub const RESULTS_CONTEXT: &str = "QueryResults";
/// Key context of a table tab (phase 22): a child of the query tab's root,
/// so its bindings win there (⌘↵ re-runs the table query, ⌘F finds in
/// results from anywhere in the tab).
pub const TABLE_CONTEXT: &str = "TableTab";
/// A table tab's result grid, beside [`RESULTS_CONTEXT`] on the same element.
pub const TABLE_GRID_CONTEXT: &str = "TableResults";
/// [`PreviousView`] / [`NextView`]: ⌥⌘[ / ⌥⌘] on macOS, Alt+[ / Alt+]
/// elsewhere (⌃⌘[ / ⌃⌘] are the connections, ⌘[ / ⌘] Back and Forward).
pub const VIEW_KEYS: &str = if cfg!(target_os = "macos") { "alt-cmd" } else { "alt" };
/// The SQL editor inside a query tab. Bindings here outrank the editor's own
/// (``cmd-shift-f`` is the editor's Replace on macOS; Format SQL wins).
const EDITOR_IN_QUERY: &str = "QueryTab > Input";

/// Key context of a draft's sheet while a box in it is selected and has the
/// keyboard (board `edit-schema`): there Tab goes on to the next cell, as it
/// does from a cell typed into. Without it the window takes Tab for the next
/// control. The page sets it only then, so nothing else in it loses Tab.
pub const DRAFT_BOX_CONTEXT: &str = "DraftBox";

/// Key context of the Agent panel (phase 21b: its ⌘F opens the list filter).
pub const AGENT_PANEL_CONTEXT: &str = "AgentPanel";
/// Key context of Table details: its ⌘F opens the columns' filter.
pub const DETAILS_PANEL_CONTEXT: &str = "TableDetails";
/// The panels whose ⌘F opens their filter (phase 21b): Connections
/// (explorer connections.rs), Database (explorer lib.rs), Scripts, Agent,
/// and Table details (explorer inspector.rs).
const PANEL_FILTER_SCOPES: [&str; 5] = ["ConnectionsPage", "ExplorerTree", "ScriptsTree", AGENT_PANEL_CONTEXT, DETAILS_PANEL_CONTEXT];
/// The open filter field: after the kit Input's own ⌘F (Search), so it wins.
const PANEL_FILTER_FIELD: &str = "PanelFilter > Input";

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
    // The Mac menu bar shows an action's first binding (in-app menus show the
    // last), so the ones it should show are bound first; and ⌘H, ⌥⌘H, ⌘M and
    // ⌃⌘F exist only there.
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            key_binding("cmd-,", Box::new(OpenPreferences), None, cx),
            key_binding("cmd-r", Box::new(RefreshSidebar), None, cx),
            key_binding("cmd-shift-\\", Box::new(DockOutput), None, cx),
            key_binding("cmd-shift-[", Box::new(PrevQueryTab), None, cx),
            key_binding("cmd-shift-]", Box::new(NextQueryTab), None, cx),
            key_binding("cmd-h", Box::new(HideApp), None, cx),
            key_binding("cmd-alt-h", Box::new(HideOthers), None, cx),
            key_binding("cmd-m", Box::new(Minimize), None, cx),
            key_binding("ctrl-cmd-f", Box::new(ToggleFullScreen), None, cx),
            // Only for the menu to show: the editor's own ⌘F does the work,
            // and no element has this context.
            key_binding("cmd-f", Box::new(FindInSql), Some("MenuOnly"), cx),
        ]);
    }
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
        // Queries everywhere, a query tab and a terminal included.
        key_binding(SHOW_HISTORY_KEYS, Box::new(ShowHistory), None, cx),
        key_binding("secondary-shift-w", Box::new(CloseWindow), None, cx),
        // A terminal's and Activity's blocks bind it to their own menu, in
        // their deeper contexts.
        key_binding("shift-f10", Box::new(OpenContextMenu), None, cx),
        key_binding("secondary-enter", Box::new(RunStatement), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-shift-enter", Box::new(RunScript), Some(QUERY_CONTEXT), cx),
        key_binding("escape", Box::new(CancelRun), Some(QUERY_CONTEXT), cx),
        // Outside a tab (the status bar's popover has focus): Esc closes the
        // topmost surface the window shows.
        key_binding("escape", Box::new(CancelRun), Some("Workspace"), cx),
        // Only with the keyboard on a waiting card (`card_keys`). Always
        // allow has no key.
        key_binding("enter", Box::new(crate::CardAllow), Some(crate::CARD_CONTEXT), cx),
        // ⌘0 is the table query of a table tab (a no-op in regular tabs).
        key_binding("secondary-0", Box::new(RunTableQuery), Some(QUERY_CONTEXT), cx),
        // Phase 22 (decision 13): a table tab has no editor, so ⌘↵ re-runs
        // its table query like ⌘0, and ⌘F finds in results from anywhere in
        // it. Recent views step with ⌥⌘[ / ⌥⌘].
        key_binding("secondary-enter", Box::new(RunTableQuery), Some(TABLE_CONTEXT), cx),
        key_binding("secondary-f", Box::new(FindInResults), Some(TABLE_CONTEXT), cx),
        key_binding(&format!("{VIEW_KEYS}-["), Box::new(PreviousView), Some(TABLE_CONTEXT), cx),
        key_binding(&format!("{VIEW_KEYS}-]"), Box::new(NextView), Some(TABLE_CONTEXT), cx),
        // Esc closes a docked panel only from inside it (DS22 decision 4);
        // in the grid it still cancels the running query.
        key_binding("escape", Box::new(CloseDockedPanel), Some(crate::DOCKED_CONTEXT), cx),
        // The same two actions a field has for Tab, so a page hears one.
        key_binding("tab", Box::new(gpui_kit::component::input::IndentInline), Some(DRAFT_BOX_CONTEXT), cx),
        key_binding("shift-tab", Box::new(gpui_kit::component::input::OutdentInline), Some(DRAFT_BOX_CONTEXT), cx),
        // ⌘E is the Statements dialog and ⌘⇧E the Scripts view (phase 2), so
        // Explain moved to ⌥⌘E and Explain analyze to ⌥⌘⇧E.
        key_binding("secondary-e", Box::new(OpenStatements), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-alt-e", Box::new(ExplainStatement), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-alt-shift-e", Box::new(ExplainAnalyze), Some(QUERY_CONTEXT), cx),
        // Scripts: save, save as, open. Workspace-wide (the workspace answers).
        key_binding("secondary-s", Box::new(SaveScript), None, cx),
        key_binding("secondary-shift-s", Box::new(SaveScriptAs), None, cx),
        key_binding("secondary-alt-s", Box::new(SaveAll), None, cx),
        key_binding("secondary-o", Box::new(OpenScriptFile), None, cx),
        // Sidebar views and refresh. F5 last: menus show the ⌘R binding first.
        key_binding("secondary-shift-o", Box::new(ShowConnectionsView), None, cx),
        // Phase 21: the "+" menu's Table or view… (⌘⌥T was free: ⌘⌥E and
        // ⌘⌥S are bound, T nowhere, the kit's inputs included).
        key_binding("secondary-alt-t", Box::new(NewTableTab), None, cx),
        key_binding("secondary-shift-d", Box::new(ShowDatabaseView), None, cx),
        key_binding("secondary-shift-e", Box::new(ShowScriptsView), None, cx),
        // Phase 20 (EP4): the Agent panel. Free in every context (no other
        // ⌘⇧A here, in the terminal or in the kit's inputs).
        key_binding(SHOW_AGENT_ACTIVITY_KEYS, Box::new(ShowAgentActivity), None, cx),
        key_binding("f5", Box::new(RefreshSidebar), None, cx),
        key_binding("secondary-r", Box::new(RefreshSidebar), None, cx),
        // Find in results only while the grid has focus; the editor keeps its ⌘F.
        key_binding("secondary-f", Box::new(FindInResults), Some(RESULTS_CONTEXT), cx),
        key_binding("secondary-c", Box::new(CopyCell), Some(RESULTS_CONTEXT), cx),
        // Edit mode: delete the ticked rows, or the selected cell's.
        key_binding("secondary-backspace", Box::new(DeleteRows), Some(RESULTS_CONTEXT), cx),
        key_binding("secondary-delete", Box::new(DeleteRows), Some(RESULTS_CONTEXT), cx),
        // Edit mode: type into the selected cell (F2 is Rename tab outside
        // the grid), and set NULL.
        key_binding("enter", Box::new(EditCell), Some(RESULTS_CONTEXT), cx),
        key_binding("f2", Box::new(EditCell), Some(RESULTS_CONTEXT), cx),
        // The selected cell's whole value, in the panel under the rows
        // (board `whole-value`); in an open cell ⇧↵ is still the cell above.
        key_binding("shift-enter", Box::new(ShowWholeValue), Some(RESULTS_CONTEXT), cx),
        key_binding("secondary-shift-n", Box::new(SetCellNull), Some(RESULTS_CONTEXT), cx),
        // Edit mode: undo what is open over the selected cell (in an open
        // cell the field's own ⌘Z answers first).
        key_binding("secondary-z", Box::new(UndoChange), Some(RESULTS_CONTEXT), cx),
        // Edit mode: the next and previous change (in an open cell they do
        // nothing).
        key_binding("alt-down", Box::new(NextChange), Some(RESULTS_CONTEXT), cx),
        key_binding("alt-up", Box::new(PreviousChange), Some(RESULTS_CONTEXT), cx),
        key_binding("secondary-shift-c", Box::new(CopyRow), Some(RESULTS_CONTEXT), cx),
        // Anywhere in a query tab; in a result grid CopyRow (above) answers
        // the same keys and copies the same way.
        key_binding("secondary-shift-c", Box::new(CopyResults), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-shift-r", Box::new(ToggleRawResults), Some(QUERY_CONTEXT), cx),
        // Pins (or unpins) the selected cell's column.
        key_binding("secondary-shift-p", Box::new(TogglePinColumn), Some(RESULTS_CONTEXT), cx),
        // Foreign keys, in a table tab's grid alone.
        key_binding("alt-enter", Box::new(FollowForeignKey), Some(TABLE_GRID_CONTEXT), cx),
        key_binding("alt-shift-enter", Box::new(FollowForeignKeyInNewTab), Some(TABLE_GRID_CONTEXT), cx),
        // Panes. ⌘J stays Activity; the output panel hides and shows with ⇧⌘J.
        key_binding("secondary-i", Box::new(ToggleDetails), None, cx),
        // Table details with its list of tables open. Bound after the kit's
        // own Ctrl+Shift+I (its debug inspector), so this one answers.
        key_binding("secondary-shift-i", Box::new(ChooseDetailsTable), None, cx),
        key_binding("secondary-shift-j", Box::new(ToggleOutput), None, cx),
        key_binding("secondary-shift-m", Box::new(MaximizeOutput), None, cx),
        // X11 and Wayland report ⇧\ as "|"; the last binding is the one menus show.
        key_binding("secondary-|", Box::new(DockOutput), None, cx),
        key_binding("secondary-shift-\\", Box::new(DockOutput), None, cx),
        key_binding("secondary-shift-f", Box::new(FormatSql), Some(QUERY_CONTEXT), cx),
        key_binding("secondary-shift-f", Box::new(FormatSql), Some(EDITOR_IN_QUERY), cx),
        // On the window, not contextless: a binding with no context ranks as
        // deep as whatever has the keyboard, and would beat the grid's F2.
        key_binding("f2", Box::new(RenameTab), Some("Workspace"), cx),
        // Suggestions (phase 13): in a query tab and its editor (after the
        // kit's Input bindings, so it wins there). The terminal binds the
        // same keys in its prompt to its own `SuggestOpen`.
        key_binding(SHOW_SUGGESTIONS_KEYS, Box::new(ShowSuggestions), Some(QUERY_CONTEXT), cx),
        key_binding(SHOW_SUGGESTIONS_KEYS, Box::new(ShowSuggestions), Some(EDITOR_IN_QUERY), cx),
    ];
    cx.bind_keys(bindings);
    // Phase 21b: ⌘F in a left panel opens its filter; in the open field it
    // selects the text. None of these contexts bound ⌘F before.
    let panel_filters: Vec<KeyBinding> = PANEL_FILTER_SCOPES
        .iter()
        .chain([&PANEL_FILTER_FIELD])
        .map(|scope| key_binding("secondary-f", Box::new(FocusPanelFilter), Some(scope), cx))
        .collect();
    cx.bind_keys(panel_filters);
    // ⌘1–⌘9 run statement 1–9 of the front tab.
    let statements: Vec<KeyBinding> = (1..=9)
        .map(|n| key_binding(&format!("secondary-{n}"), Box::new(RunStatementN(n)), Some(QUERY_CONTEXT), cx))
        .collect();
    cx.bind_keys(statements);
    // Phase 21 shortcuts (docs/PHASE21.md): ⌘[ / ⌘] Back and Forward (the
    // macOS convention), ⌃⌘[ / ⌃⌘] the previous and next connection (Ctrl+
    // Alt elsewhere), ⌘⇧[ / ⌘⇧] the previous and next tab, all wrapping.
    // Bound globally and again in the editor's own context (after the
    // kit's bindings, so they win there): the editor's ⌘[ / ⌘] outdent and
    // indent stay gone; Tab and ⇧Tab indent. X11 and Wayland may report ⇧[
    // as "{", so both spellings are bound.
    let mut switching = Vec::new();
    for context in [None, Some("Input")] {
        switching.push(key_binding("secondary-[", Box::new(NavigateBack), context, cx));
        switching.push(key_binding("secondary-]", Box::new(NavigateForward), context, cx));
        switching.push(key_binding(&format!("{CONNECTION_KEYS}-["), Box::new(PrevConnectionTab), context, cx));
        switching.push(key_binding(&format!("{CONNECTION_KEYS}-]"), Box::new(NextConnectionTab), context, cx));
        switching.push(key_binding("secondary-{", Box::new(PrevQueryTab), context, cx));
        switching.push(key_binding("secondary-}", Box::new(NextQueryTab), context, cx));
        switching.push(key_binding("secondary-shift-[", Box::new(PrevQueryTab), context, cx));
        switching.push(key_binding("secondary-shift-]", Box::new(NextQueryTab), context, cx));
        // ⌃⌘1–9: connection N (⌃1–9 is Run statement N off macOS).
        for n in 1..=9 {
            switching.push(key_binding(&format!("{CONNECTION_KEYS}-{n}"), Box::new(SwitchToConnection(n)), context, cx));
        }
    }
    switching.push(key_binding("secondary-shift-t", Box::new(ReopenClosedTab), None, cx));
    // Move the tab in front one place (board tabs-reorder). Not Alt+←/→
    // (Back and Forward off macOS) nor ⌃- (Back on macOS).
    let (move_left, move_right) =
        if cfg!(target_os = "macos") { ("cmd-alt-left", "cmd-alt-right") } else { ("ctrl-shift-pageup", "ctrl-shift-pagedown") };
    for context in [None, Some("Input")] {
        switching.push(key_binding(move_left, Box::new(MoveTabLeft), context, cx));
        switching.push(key_binding(move_right, Box::new(MoveTabRight), context, cx));
    }
    cx.bind_keys(switching);
    // Back and forward through the tabs you visited, also: ⌃- and ⌃⇧- on
    // macOS, as in Xcode and VS Code; Alt+← and Alt+→ elsewhere, as in
    // browsers and file managers.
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
    let mut list: Vec<(&'static str, Box<dyn Action>, Option<&'static str>)> = vec![
        ("Command palette", Box::new(OpenPalette), None),
        ("Preferences", Box::new(OpenPreferences), None),
        ("Run statement at cursor", Box::new(RunStatement), Some(QUERY_CONTEXT)),
        ("Run file", Box::new(RunScript), Some(QUERY_CONTEXT)),
        ("Run statement 1–9 by number", Box::new(RunStatementN(1)), Some(QUERY_CONTEXT)),
        ("Statements of the file", Box::new(OpenStatements), Some(QUERY_CONTEXT)),
        ("Run (table tabs)", Box::new(RunTableQuery), Some(TABLE_CONTEXT)),
        ("Cancel running statement", Box::new(CancelRun), Some(QUERY_CONTEXT)),
        ("Explain statement", Box::new(ExplainStatement), Some(QUERY_CONTEXT)),
        ("Explain analyze (runs the statement)", Box::new(ExplainAnalyze), Some(QUERY_CONTEXT)),
        ("New query tab", Box::new(NewTab), None),
        ("Open table or view…", Box::new(NewTableTab), None),
        ("Open script…", Box::new(OpenScriptFile), None),
        ("Save script", Box::new(SaveScript), None),
        ("Save script as…", Box::new(SaveScriptAs), None),
        ("Save all", Box::new(SaveAll), None),
        ("Close tab", Box::new(CloseTab), None),
        ("Close window", Box::new(CloseWindow), None),
        ("Open the selected item’s menu", Box::new(OpenContextMenu), None),
        // The editor's own search: the kit binds it in its inputs.
        ("Find in SQL", Box::new(gpui_kit::component::input::Search), Some("Input")),
        ("Filter panel", Box::new(FocusPanelFilter), Some(PANEL_FILTER_SCOPES[0])),
        ("New connection", Box::new(NewConnection), None),
        ("Queries", Box::new(ShowHistory), None),
        ("Show agent activity", Box::new(ShowAgentActivity), None),
        ("Rename tab", Box::new(RenameTab), Some("Workspace")),
        ("Previous connection", Box::new(PrevConnectionTab), None),
        ("Next connection", Box::new(NextConnectionTab), None),
        ("Switch to connection 1–9", Box::new(SwitchToConnection(1)), None),
        ("Previous tab", Box::new(PrevQueryTab), None),
        ("Next tab", Box::new(NextQueryTab), None),
        ("Move tab left", Box::new(MoveTabLeft), None),
        ("Move tab right", Box::new(MoveTabRight), None),
        ("Reopen closed tab", Box::new(ReopenClosedTab), None),
        ("Back", Box::new(NavigateBack), None),
        ("Forward", Box::new(NavigateForward), None),
        ("Format SQL", Box::new(FormatSql), Some(QUERY_CONTEXT)),
        ("Show suggestions", Box::new(ShowSuggestions), Some(QUERY_CONTEXT)),
        ("Toggle sidebar", Box::new(ToggleSidebar), None),
        ("Show Connections page", Box::new(ShowConnectionsView), None),
        ("Show Database view", Box::new(ShowDatabaseView), None),
        ("Show Scripts view", Box::new(ShowScriptsView), None),
        ("Refresh sidebar view", Box::new(RefreshSidebar), None),
        ("Toggle table details", Box::new(ToggleDetails), None),
        ("Choose a table for the details…", Box::new(ChooseDetailsTable), None),
        ("Toggle results panel", Box::new(ToggleOutput), None),
        ("Maximize results panel", Box::new(MaximizeOutput), None),
        ("Dock results panel right or bottom", Box::new(DockOutput), None),
        ("Show activity", Box::new(ToggleActivity), None),
        ("Show whole value", Box::new(ShowWholeValue), Some(RESULTS_CONTEXT)),
        ("Copy value", Box::new(CopyCell), Some(RESULTS_CONTEXT)),
        ("Delete rows (edit mode)", Box::new(DeleteRows), Some(RESULTS_CONTEXT)),
        ("Edit the selected cell (edit mode)", Box::new(EditCell), Some(RESULTS_CONTEXT)),
        ("Set the cell to NULL (edit mode)", Box::new(SetCellNull), Some(RESULTS_CONTEXT)),
        ("Undo the cell’s change (edit mode)", Box::new(UndoChange), Some(RESULTS_CONTEXT)),
        ("Next change (edit mode)", Box::new(NextChange), Some(RESULTS_CONTEXT)),
        ("Previous change (edit mode)", Box::new(PreviousChange), Some(RESULTS_CONTEXT)),
        ("Find in results", Box::new(FindInResults), Some(RESULTS_CONTEXT)),
        ("Previous view (table tabs)", Box::new(PreviousView), Some(TABLE_CONTEXT)),
        ("Next view (table tabs)", Box::new(NextView), Some(TABLE_CONTEXT)),
        ("Edit rows (table tabs)", Box::new(ToggleEditMode), Some(QUERY_CONTEXT)),
        ("Copy results (selected rows, else all)", Box::new(CopyResults), Some(QUERY_CONTEXT)),
        ("Show raw results", Box::new(ToggleRawResults), Some(QUERY_CONTEXT)),
        ("Pin or unpin column", Box::new(TogglePinColumn), Some(RESULTS_CONTEXT)),
        ("Follow foreign key (table tabs)", Box::new(FollowForeignKey), Some(TABLE_GRID_CONTEXT)),
        ("Follow foreign key in a new tab (table tabs)", Box::new(FollowForeignKeyInNewTab), Some(TABLE_GRID_CONTEXT)),
        ("Quit", Box::new(Quit), None),
    ];
    // The Mac menu bar's own keys: bound on macOS only.
    if cfg!(target_os = "macos") {
        list.push(("Hide Jnana (macOS only)", Box::new(HideApp), None));
        list.push(("Hide others (macOS only)", Box::new(HideOthers), None));
        list.push(("Minimize window (macOS only)", Box::new(Minimize), None));
        list.push(("Full screen (macOS only)", Box::new(ToggleFullScreen), None));
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Keystroke, TestAppContext};

    /// The actions `keys` triggers anywhere (context not checked).
    fn bound(cx: &App, keys: &'static str) -> Vec<Box<dyn Action>> {
        // `Keystroke::parse` doesn't read "secondary"; the platform's key does.
        let secondary = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
        let keys: &'static str = keys.replace("secondary", secondary).leak();
        let stroke = Keystroke::parse(keys).expect("a keystroke");
        cx.all_bindings_for_input(&[stroke]).iter().map(|b| b.action().boxed_clone()).collect()
    }

    fn binds(cx: &App, keys: &'static str, action: &dyn Action) -> bool {
        bound(cx, keys).iter().any(|a| a.partial_eq(action))
    }

    #[gpui_kit::test]
    fn the_documented_shortcuts_are_bound(cx: &mut TestAppContext) {
        // CLAUDE.md's list, plus tab switching and Queries.
        cx.update(|cx| {
            bind_keys(cx);
            let expected: Vec<(&str, Box<dyn Action>)> = vec![
                ("secondary-k", Box::new(OpenPalette)),
                ("secondary-;", Box::new(OpenPreferences)),
                ("secondary-,", Box::new(OpenPreferences)),
                ("secondary-enter", Box::new(RunStatement)),
                ("secondary-shift-enter", Box::new(RunScript)),
                ("escape", Box::new(CancelRun)),
                ("secondary-t", Box::new(NewTab)),
                ("secondary-w", Box::new(CloseTab)),
                ("secondary-n", Box::new(NewConnection)),
                ("secondary-b", Box::new(ToggleSidebar)),
                ("secondary-j", Box::new(ToggleActivity)),
                ("secondary-[", Box::new(NavigateBack)),
                ("secondary-]", Box::new(NavigateForward)),
                ("secondary-shift-[", Box::new(PrevQueryTab)),
                ("secondary-shift-]", Box::new(NextQueryTab)),
                (SHOW_HISTORY_KEYS, Box::new(ShowHistory)),
                (SHOW_SUGGESTIONS_KEYS, Box::new(ShowSuggestions)),
            ];
            for (keys, action) in expected {
                assert!(binds(cx, keys, action.as_ref()), "{keys} runs {}", action.name());
            }
            // ⌘/ is intentionally unbound for now.
            assert!(bound(cx, "secondary-/").is_empty(), "⌘/ stays unbound");
        });
    }

    /// Phase 20 (EP4): ⌘⇧A shows the Agent panel and means nothing else
    /// anywhere; ⌘J stays ToggleActivity.
    #[gpui_kit::test]
    fn show_agent_activity_has_its_own_key(cx: &mut TestAppContext) {
        cx.update(|cx| {
            bind_keys(cx);
            let actions = bound(cx, SHOW_AGENT_ACTIVITY_KEYS);
            assert!(!actions.is_empty() && actions.iter().all(|a| a.partial_eq(&ShowAgentActivity)), "⌘⇧A only shows agent activity: {:?}", actions.iter().map(|a| a.name()).collect::<Vec<_>>());
            assert!(binds(cx, "secondary-j", &ToggleActivity) && !binds(cx, "secondary-j", &ShowAgentActivity), "⌘J stays Activity");
        });
    }

    #[gpui_kit::test]
    fn no_keystroke_means_two_actions_in_one_context(cx: &mut TestAppContext) {
        cx.update(|cx| {
            bind_keys(cx);
            let keymap = cx.key_bindings();
            let keymap = keymap.borrow();
            let all: Vec<_> = keymap.bindings().collect();
            for (i, a) in all.iter().enumerate() {
                for b in &all[i + 1..] {
                    let same_keys = format!("{:?}", a.keystrokes()) == format!("{:?}", b.keystrokes());
                    if same_keys && a.predicate() == b.predicate() {
                        assert!(
                            a.action().partial_eq(b.action()),
                            "{:?} in {:?} means both {} and {}",
                            a.keystrokes(),
                            a.predicate(),
                            a.action().name(),
                            b.action().name()
                        );
                    }
                }
            }
        });
    }

    #[gpui_kit::test]
    fn every_shortcut_in_the_reference_has_a_key(cx: &mut TestAppContext) {
        // Preferences lists these; one without a binding would show no key.
        cx.update(|cx| {
            // The kit's inputs bind the editor's own search.
            gpui_kit::init(cx);
            bind_keys(cx);
            let keymap = cx.key_bindings();
            let keymap = keymap.borrow();
            // Open (module sweep, 5 Dec): Edit rows is listed with no key;
            // which key it gets is the owner's call.
            const NO_KEY_YET: [&str; 1] = ["Edit rows (table tabs)"];
            for (label, action, context) in shortcut_reference() {
                if NO_KEY_YET.contains(&label) {
                    continue;
                }
                let found = keymap.bindings().any(|b| {
                    b.action().partial_eq(action.as_ref())
                        && b.predicate().map(|p| p.to_string()) == context.map(|c| {
                            KeyBindingContextPredicate::parse(c).expect("a context").to_string()
                        })
                });
                assert!(found, "{label} has a key in its context {context:?}");
            }
        });
    }
}
