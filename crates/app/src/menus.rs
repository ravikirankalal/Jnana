//! The menu bar (phase 30, board "menu-bar"): the six menus macOS draws
//! (Jnana, File, Edit, View, Window, Help) and the items the app answers
//! itself (hide, appearance, release notes). macOS greys an item whose action
//! has no handler where the focus is. Also what keeps AppKit from adding or
//! renaming items, and the full-screen item's title.
//!
//! Not here: what the workspace answers and when (`workspace/menu_ui.rs`),
//! quitting (`workspace/leaving.rs`), the actions and keys
//! (`jnana_ui::actions`).

use gpui_kit::component::input;
use gpui_kit::{App, Context, Global, Menu, MenuItem, OsAction, SharedString, SystemMenuType, Window};
use jnana_db::ThemeMode;
use jnana_ui::actions::*;

/// The six menus, in order; `theme` is the appearance that carries the check,
/// `full_screen` whether the window is in full screen.
pub fn menus(theme: ThemeMode, full_screen: bool) -> Vec<Menu> {
    menus_naming(theme, full_screen, None)
}

/// [`menus`] while the tab in front has its own panel at the right: View's
/// item carries that panel's name in place of Table details.
pub fn menus_naming(theme: ThemeMode, full_screen: bool, panel: Option<SharedString>) -> Vec<Menu> {
    use MenuItem as I;
    let details = panel.unwrap_or_else(|| "Toggle Table Details".into());
    let full_screen = if full_screen { "Exit Full Screen" } else { "Enter Full Screen" };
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
            I::action("Close Connection", CloseConnection),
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
            I::action("Find in SQL", FindInSql),
            I::action("Find in Results", FindInResults),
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
            I::action("Dock Results Panel Right or Bottom", DockOutput),
            I::action("Raw Results", ToggleRawResults),
            I::action("Show Whole Value", ShowWholeValue),
            I::action("Follow Foreign Key", FollowForeignKey),
            I::action(details, ToggleDetails),
            I::action("Choose a Table for the Details\u{2026}", ChooseDetailsTable),
            I::action("Toggle Word Wrap", ToggleWordWrap),
            I::separator(),
            I::action("Clear Terminal", jnana_terminal::ClearBlocks),
            I::separator(),
            I::submenu(Menu::new("Appearance").items(appearance)),
            I::action(full_screen, ToggleFullScreen),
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
        let theme = jnana_ui::AppPrefs::global(cx).prefs().theme;
        cx.set_global(Drawn { theme, full_screen: false, panel: None });
        draw(cx);
        // The check follows the appearance, wherever it is changed.
        cx.observe_global::<jnana_ui::AppPrefs>(|cx| {
            let now = jnana_ui::AppPrefs::global(cx).prefs().theme;
            if now != cx.global::<Drawn>().theme {
                cx.global_mut::<Drawn>().theme = now;
                draw(cx);
            }
        })
        .detach();
    }
}

/// What the menu bar was last set from (macOS only).
struct Drawn {
    theme: ThemeMode,
    full_screen: bool,
    panel: Option<SharedString>,
}

impl Global for Drawn {}

fn draw(cx: &mut App) {
    let drawn = cx.global::<Drawn>();
    let menus = menus_naming(drawn.theme, drawn.full_screen, drawn.panel.clone());
    cx.set_menus(menus);
}

/// Has View's item name the front tab's own panel, or Table details again.
pub fn name_details(panel: Option<SharedString>, cx: &mut App) {
    if cx.try_global::<Drawn>().is_some_and(|d| d.panel != panel) {
        cx.global_mut::<Drawn>().panel = panel;
        draw(cx);
    }
}

/// Keeps View's item reading "Enter" or "Exit Full Screen" for this window.
pub fn follow_full_screen<T: 'static>(window: &mut Window, cx: &mut Context<T>) {
    cx.observe_window_bounds(window, |_, window, cx| {
        let now = window.is_fullscreen();
        if cx.try_global::<Drawn>().is_some_and(|d| d.full_screen != now) {
            cx.global_mut::<Drawn>().full_screen = now;
            draw(cx);
        }
    })
    .detach();
}

/// Has AppKit leave the menu bar as written: it adds no "Enter Full Screen"
/// of its own to View (it does not know that ours toggles full screen), and
/// does not rename "Preferences…" to "Settings…". The two defaults are only
/// registered for this run, so nothing is written to disk. Call before the
/// app launches.
#[cfg(target_os = "macos")]
pub fn keep_menu_as_written() {
    mac::register_false(&[c"NSFullScreenMenuItemEverywhere", c"NSMenuShouldUpdateSettingsTitle"]);
}

/// Only macOS has a menu bar to keep.
#[cfg(not(target_os = "macos"))]
pub fn keep_menu_as_written() {}

/// `NSUserDefaults`, through the Objective-C runtime (as `agents/activity.rs`
/// reaches `NSProcessInfo`).
#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{CStr, c_char, c_void};

    type Id = *mut c_void;
    type Sel = *const c_void;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}

    /// Registers `false` for each key, below anything the user has set.
    pub fn register_false(keys: &[&CStr]) {
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let send = objc_msgSend as unsafe extern "C" fn();
            let get: unsafe extern "C" fn(Id, Sel) -> Id = std::mem::transmute(send);
            let text: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id = std::mem::transmute(send);
            let number: unsafe extern "C" fn(Id, Sel, bool) -> Id = std::mem::transmute(send);
            let pair: unsafe extern "C" fn(Id, Sel, Id, Id) -> Id = std::mem::transmute(send);
            let register: unsafe extern "C" fn(Id, Sel, Id) = std::mem::transmute(send);
            let sel = |name: &CStr| sel_registerName(name.as_ptr());
            let class = |name: &CStr| objc_getClass(name.as_ptr());
            let defaults = get(class(c"NSUserDefaults"), sel(c"standardUserDefaults"));
            for key in keys {
                let key = text(class(c"NSString"), sel(c"stringWithUTF8String:"), key.as_ptr());
                let no = number(class(c"NSNumber"), sel(c"numberWithBool:"), false);
                let one = pair(class(c"NSDictionary"), sel(c"dictionaryWithObject:forKey:"), no, key);
                register(defaults, sel(c"registerDefaults:"), one);
            }
            objc_autoreleasePoolPop(pool);
        }
    }
}
