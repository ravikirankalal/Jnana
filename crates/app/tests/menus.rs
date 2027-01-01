//! Headless tests for phase 30's menu bar: the six menus and their items,
//! and that an item's action has a handler only while it can do something
//! (macOS greys it otherwise).
//!
//! Run: `cargo test -p jnana --test app menus::`.

use crate::common::*;
use gpui_kit::{Action, Menu, MenuItem, TestAppContext};
use jnana_db::ThemeMode;
use jnana_ui::actions::{CloseTab, MoveTabLeft, NavigateForward, NewConnection, NewTab, SaveScript, SaveScriptAs};

fn available(ui: &Ui, cx: &mut TestAppContext, action: impl Action) -> bool {
    ui.look(cx, |window, cx| window.is_action_available(&action, cx))
}

fn titles(menu: &Menu) -> Vec<String> {
    menu.items
        .iter()
        .filter_map(|i| match i {
            MenuItem::Action { name, .. } => Some(name.to_string()),
            _ => None,
        })
        .collect()
}

/// The items macOS would draw as live: every menu item asked the way AppKit's
/// validation asks it (the window in front, then the app's own handlers).
fn live_items(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    ui.act(cx, |window, _| window.activate_window());
    ui.look(cx, |_, _| ());
    let mut live = Vec::new();
    cx.update(|cx| {
        let mut open: Vec<Menu> = jnana::menus::menus(ThemeMode::System, false);
        while let Some(menu) = open.pop() {
            for item in menu.items {
                match item {
                    MenuItem::Action { name, action, .. } if cx.is_action_available(action.as_ref()) => live.push(name.to_string()),
                    MenuItem::Submenu(sub) => open.push(sub),
                    _ => {}
                }
            }
        }
    });
    live
}

/// All that may be live with no connection: each does something, or says how
/// to get a connection. The text editing items act on a focused text field.
const WITHOUT_A_CONNECTION: &[&str] = &[
    "About Jnana", "Check for Updates\u{2026}", "Preferences\u{2026}", "Hide Jnana", "Hide Others", "Show All", "Quit Jnana",
    "New Connection\u{2026}", "Close Window",
    "Undo", "Redo", "Cut", "Copy", "Paste", "Select All",
    "Command Palette\u{2026}", "Queries", "Toggle Sidebar", "Connections", "Database", "Scripts", "Agent Activity",
    "System", "Light", "Dark", "Enter Full Screen",
    "Minimize", "Zoom", "Switch Connection\u{2026}",
    "Keyboard Shortcuts", "Release Notes", "Report a Problem\u{2026}",
];

fn assert_only_what_works_without_a_connection(live: &[String]) {
    let dead: Vec<&String> = live.iter().filter(|n| !WITHOUT_A_CONNECTION.contains(&n.as_str())).collect();
    assert!(dead.is_empty(), "live with no connection, and doing nothing: {dead:?}");
    for must in ["New Connection\u{2026}", "Database", "Scripts", "Connections", "Switch Connection\u{2026}", "Quit Jnana"] {
        assert!(live.iter().any(|n| n == must), "{must} is not live: {live:?}");
    }
}

#[gpui_kit::test]
fn closing_the_only_connection_greys_what_needed_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let before = live_items(&ui, cx);
    for name in ["New Query Tab", "New Terminal", "Refresh", "Show Activity", "Format SQL"] {
        assert!(before.iter().any(|n| n == name), "{name} is not live on a connection: {before:?}");
    }
    ui.disconnect(cx, profile().id);
    let after = live_items(&ui, cx);
    assert_only_what_works_without_a_connection(&after);
}

#[gpui_kit::test]
fn there_are_six_menus_and_the_appearance_in_use_is_checked(cx: &mut TestAppContext) {
    let _ui = boot(cx);
    let menus = jnana::menus::menus(ThemeMode::Dark, false);
    assert!(titles(&menus[3]).contains(&"Enter Full Screen".to_string()));
    assert!(titles(&jnana::menus::menus(ThemeMode::Dark, true)[3]).contains(&"Exit Full Screen".to_string()));
    let names: Vec<&str> = menus.iter().map(|m| m.name.as_ref()).collect();
    assert_eq!(names, ["Jnana", "File", "Edit", "View", "Window", "Help"]);
    let appearance = menus[3]
        .items
        .iter()
        .find_map(|i| match i {
            MenuItem::Submenu(menu) => Some(menu),
            _ => None,
        })
        .expect("View › Appearance");
    let checked: Vec<(&str, bool)> = appearance
        .items
        .iter()
        .filter_map(|i| match i {
            MenuItem::Action { name, checked, .. } => Some((name.as_ref(), *checked)),
            _ => None,
        })
        .collect();
    assert_eq!(checked, [("System", false), ("Light", false), ("Dark", true)]);
}

#[gpui_kit::test]
fn with_no_connection_only_what_can_be_done_is_live(cx: &mut TestAppContext) {
    let ui = boot_bare(cx, true);
    let live = live_items(&ui, cx);
    assert_only_what_works_without_a_connection(&live);
    assert!(available(&ui, cx, NewConnection));
    assert!(!available(&ui, cx, NewTab));
    assert!(!available(&ui, cx, CloseTab));
    assert!(!available(&ui, cx, SaveScript));
}

#[gpui_kit::test]
fn the_only_tab_saves_closes_and_has_nowhere_to_move(cx: &mut TestAppContext) {
    let ui = boot(cx);
    assert!(available(&ui, cx, NewTab) && available(&ui, cx, SaveScript));
    assert!(available(&ui, cx, SaveScriptAs) && available(&ui, cx, CloseTab));
    assert!(!available(&ui, cx, MoveTabLeft));
    assert!(!available(&ui, cx, NavigateForward));
}
