//! The menu bar (phase 30, board "menu-bar"): the six menus macOS draws
//! (Jnana, File, Edit, View, Window, Help) and the items the app answers
//! itself (hide, appearance, release notes). macOS greys an item whose action
//! has no handler where the focus is.
//!
//! Not here: what the workspace answers and when (`workspace/menu_ui.rs`),
//! quitting (`workspace/leaving.rs`), the actions and keys
//! (`jnana_ui::actions`).

use gpui_kit::component::input;
use gpui_kit::{App, Menu, MenuItem, OsAction, SystemMenuType};
use jnana_db::ThemeMode;
use jnana_ui::actions::*;

/// The six menus, in order; `theme` is the appearance that carries the check.
pub fn menus(theme: ThemeMode) -> Vec<Menu> {
    use MenuItem as I;
    let appearance = [("System", ThemeMode::System), ("Light", ThemeMode::Light), ("Dark", ThemeMode::Dark)]
        .map(|(name, mode)| I::action(name, SetAppearance(mode_key(mode))).checked(mode == theme));
    vec![
        Menu::new("Jnana").items([
            I::action("About Jnana", ShowAbout),
            I::action("Check for Updates\u{2026}", CheckForUpdates),
            I::separator(),
            I::action("Preferences\u{2026}", OpenPreferences),
            I::separator(),
            I::os_submenu("Services", SystemMenuType::Services),
            I::separator(),
            I::action("Hide Jnana", HideApp),
            I::action("Hide Others", HideOthers),
            I::action("Show All", ShowAll),
            I::separator(),
            I::action("Quit Jnana", Quit),
        ]),
        Menu::new("File").items([
            I::action("New Query Tab", NewTab),
            I::action("Open Table or View\u{2026}", NewTableTab),
            I::action("New Terminal", jnana_terminal::OpenTerminal),
            I::action("New Connection\u{2026}", NewConnection),
            I::separator(),
            I::action("Open Script\u{2026}", OpenScriptFile),
            I::action("Add Scripts Folder\u{2026}", AddFolder),
            I::separator(),
            I::action("Save", SaveScript),
            I::action("Save As\u{2026}", SaveScriptAs),
            I::action("Save All", SaveAll),
            I::separator(),
            I::action("Close Tab", CloseTab),
            I::action("Reopen Closed Tab", ReopenClosedTab),
            I::action("Close Connection\u{2026}", CloseConnection),
            I::action("Close Window", CloseWindow),
        ]),
        Menu::new("Edit").items([
            I::os_action("Undo", input::Undo, OsAction::Undo),
            I::os_action("Redo", input::Redo, OsAction::Redo),
            I::separator(),
            I::os_action("Cut", input::Cut, OsAction::Cut),
            I::os_action("Copy", input::Copy, OsAction::Copy),
            I::os_action("Paste", input::Paste, OsAction::Paste),
            I::os_action("Select All", input::SelectAll, OsAction::SelectAll),
            I::action("Copy Results", CopyResults),
            I::separator(),
            I::action("Find in SQL\u{2026}", input::Search),
            I::action("Find in Results\u{2026}", FindInResults),
            I::action("Filter Panel\u{2026}", FocusPanelFilter),
            I::separator(),
            I::action("Format SQL", FormatSql),
            I::action("Show Suggestions", ShowSuggestions),
            I::action("Rename Tab\u{2026}", RenameTab),
        ]),
        Menu::new("View").items([
            I::action("Command Palette\u{2026}", OpenPalette),
            I::action("Queries", ShowHistory),
            I::separator(),
            I::action("Toggle Sidebar", ToggleSidebar),
            I::action("Connections", ShowConnectionsView),
            I::action("Database", ShowDatabaseView),
            I::action("Scripts", ShowScriptsView),
            I::action("Agent Activity", ShowAgentActivity),
            I::action("Refresh", RefreshSidebar),
            I::separator(),
            I::action("Show Activity", ToggleActivity),
            I::action("Toggle Results Panel", ToggleOutput),
            I::action("Maximize Results Panel", MaximizeOutput),
            I::action("Dock Results Right or Bottom", DockOutput),
            I::action("Raw Results", ToggleRawResults),
            I::action("Toggle Table Details", ToggleDetails),
            I::action("Toggle Word Wrap", ToggleWordWrap),
            I::separator(),
            I::action("Clear Terminal", jnana_terminal::ClearBlocks),
            I::separator(),
            I::submenu(Menu::new("Appearance").items(appearance)),
            I::action("Enter Full Screen", ToggleFullScreen),
        ]),
        // Named "Window", macOS adds the window list to it.
        Menu::new("Window").items([
            I::action("Minimize", Minimize),
            I::action("Zoom", Zoom),
            I::separator(),
            I::action("Back", NavigateBack),
            I::action("Forward", NavigateForward),
            I::separator(),
            I::action("Show Previous Tab", PrevQueryTab),
            I::action("Show Next Tab", NextQueryTab),
            I::action("Move Tab Left", MoveTabLeft),
            I::action("Move Tab Right", MoveTabRight),
            I::separator(),
            I::action("Switch Connection\u{2026}", OpenSwitcher),
            I::action("Previous Connection", PrevConnectionTab),
            I::action("Next Connection", NextConnectionTab),
        ]),
        Menu::new("Help").items([
            I::action("Keyboard Shortcuts", ShowShortcuts),
            I::action("Release Notes", OpenReleaseNotes),
            I::separator(),
            I::action("Report a Problem\u{2026}", ReportProblem),
        ]),
    ]
}

fn mode_key(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::System => "system",
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
    }
}

fn mode_of(key: &str) -> ThemeMode {
    match key {
        "light" => ThemeMode::Light,
        "dark" => ThemeMode::Dark,
        _ => ThemeMode::System,
    }
}

/// Registers the app's own items and, on macOS, sets the menu bar. Call after
/// every key binding: the menu shows the shortcuts bound by then.
pub fn init(cx: &mut App) {
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|a: &SetAppearance, cx| {
        let mode = mode_of(a.0);
        jnana_ui::AppPrefs::update(cx, |p| p.theme = mode);
        jnana_ui::apply_theme_mode(mode, None, cx);
    });
    cx.on_action(|_: &OpenReleaseNotes, cx| {
        let version = jnana_update::Version::parse(env!("CARGO_PKG_VERSION")).expect("the package version is semver");
        cx.open_url(&crate::update::release_page("", &version));
    });
    if cfg!(target_os = "macos") {
        let mut theme = jnana_ui::AppPrefs::global(cx).prefs().theme;
        cx.set_menus(menus(theme));
        // The check follows the appearance, wherever it is changed.
        cx.observe_global::<jnana_ui::AppPrefs>(move |cx| {
            let now = jnana_ui::AppPrefs::global(cx).prefs().theme;
            if now != theme {
                theme = now;
                cx.set_menus(menus(theme));
            }
        })
        .detach();
    }
}
