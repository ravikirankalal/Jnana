//! Headless tests for phase 30's menu bar: the six menus and their items,
//! and that an item's action has a handler only while it can do something
//! (macOS greys it otherwise).
//!
//! Run: `cargo test -p jnana --test app menus::`.

use crate::common::*;
use gpui_kit::{Action, MenuItem, TestAppContext};
use jnana_db::ThemeMode;
use jnana_ui::actions::{CloseTab, MoveTabLeft, NavigateForward, NewConnection, NewTab, SaveScript, SaveScriptAs};

fn available(ui: &Ui, cx: &mut TestAppContext, action: impl Action) -> bool {
    ui.look(cx, |window, cx| window.is_action_available(&action, cx))
}

#[gpui_kit::test]
fn there_are_six_menus_and_the_appearance_in_use_is_checked(cx: &mut TestAppContext) {
    let _ui = boot(cx);
    let menus = jnana::menus::menus(ThemeMode::Dark);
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
    assert!(available(&ui, cx, NewConnection));
    assert!(!available(&ui, cx, NewTab));
    assert!(!available(&ui, cx, CloseTab));
    assert!(!available(&ui, cx, SaveScript));
}

#[gpui_kit::test]
fn a_scratch_tab_saves_but_not_as_and_has_nowhere_to_move(cx: &mut TestAppContext) {
    let ui = boot(cx);
    assert!(available(&ui, cx, NewTab) && available(&ui, cx, SaveScript));
    assert!(!available(&ui, cx, SaveScriptAs));
    assert!(!available(&ui, cx, MoveTabLeft));
    assert!(!available(&ui, cx, NavigateForward));
}
