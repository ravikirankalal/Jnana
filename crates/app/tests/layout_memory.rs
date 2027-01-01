//! Layout memory: the dock side and the inspector, changed in one window, are
//! saved to the layout store (`layout.json` in the settings directory) and
//! restored by the next Workspace. It shares the suite's settings directory,
//! so it holds `layout.json` (`own_layout`) while no other boot resets it.


use crate::common::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use jnana_ui::{OutputDock, PaneLayout};

/// Phase 38: folding Table details' "Frequently used" is remembered.
#[gpui_kit::test]
fn the_fold_of_frequently_used_is_restored(first: &mut TestAppContext, second: &mut TestAppContext) {
    let _layout = own_layout();
    let ui = boot_with(first, true);
    let ws = ui.workspace.clone();
    ui.act(first, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&jnana_ui::intent::Intent::FoldFrequentlyUsed(true), window, cx)));
    let saved = std::fs::read_to_string(config_dir().join("layout.json")).expect("the layout is saved");
    assert!(saved.contains("\"frequent_folded\": true"), "{saved}");
    let _next = boot_with(second, false);
    assert!(second.update(|cx| PaneLayout::global(cx).is_frequent_folded()));
}

/// Likewise "All columns".
#[gpui_kit::test]
fn the_fold_of_all_columns_is_restored(first: &mut TestAppContext, second: &mut TestAppContext) {
    let _layout = own_layout();
    let ui = boot_with(first, true);
    let ws = ui.workspace.clone();
    ui.act(first, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&jnana_ui::intent::Intent::FoldAllColumns(true), window, cx)));
    let saved = std::fs::read_to_string(config_dir().join("layout.json")).expect("the layout is saved");
    assert!(saved.contains("\"all_columns_folded\": true"), "{saved}");
    let _next = boot_with(second, false);
    assert!(second.update(|cx| PaneLayout::global(cx).is_all_columns_folded()));
}

/// The Agent icon is in the rail with no agent and no connection: it opens the
/// empty state, which says how to connect one, a second click closes the
/// panel, and the choice comes back after a restart.
#[gpui_kit::test]
fn the_agent_page_opens_with_no_agent_and_no_connection(first: &mut TestAppContext, second: &mut TestAppContext) {
    use jnana::workspace::SidebarView;
    let _layout = own_layout();
    let ui = boot_bare(first, true);
    let on = |ui: &Ui, cx: &mut TestAppContext| ui.workspace.read_with(cx, |ws, cx| (ws.shown_sidebar_view(cx), ws.is_sidebar_visible()));
    ui.look(first, |w, _| assert!(shown(w, "rail-agent"), "there with no agent"));
    ui.click(first, "rail-agent");
    assert_eq!(on(&ui, first), (SidebarView::Agent, true));
    ui.look(first, |w, _| {
        assert!(w.try_find("agent-page").is_some() && w.try_find("agent-connect").is_some(), "the empty state, and the way to Preferences");
    });
    ui.click(first, "rail-agent");
    assert!(!on(&ui, first).1, "a second click closes the panel");
    ui.click(first, "rail-agent");

    let next = boot_bare(second, false);
    assert_eq!(on(&next, second), (SidebarView::Agent, true), "the choice comes back");
    next.look(second, |w, _| assert!(w.try_find("agent-empty").is_some() || w.try_find("agent-connect").is_some()));
    next.click(second, "rail-connections");
    second.update(|cx| assert!(!jnana_ui::PaneLayout::global(cx).is_agent_page(), "Connections was the last choice"));
}

/// Left with no connection open, Jnana starts on Connections even when the
/// sidebar was hidden.
#[gpui_kit::test]
fn a_hidden_sidebar_opens_on_connections_when_none_was_open(first: &mut TestAppContext, second: &mut TestAppContext) {
    let _layout = own_layout();
    let ui = boot_with(first, true);
    ui.press(first, "secondary-b");
    assert!(!ui.workspace.read_with(first, |ws, _| ws.is_sidebar_visible()));
    let next = boot_bare(second, false);
    assert_eq!(
        next.workspace.read_with(second, |ws, cx| (ws.shown_sidebar_view(cx), ws.is_sidebar_visible())),
        (jnana::workspace::SidebarView::Connections, true)
    );
}

#[gpui_kit::test]
fn dock_side_and_inspector_are_restored_by_a_new_workspace(first: &mut TestAppContext, second: &mut TestAppContext) {
    let _layout = own_layout();
    // The first run: dock the output panel right and open the inspector.
    let ui = boot_with(first, true);
    let bottom = ui.look(first, |w, _| w.find("panel-options").bounds());
    ui.click(first, "panel-options");
    ui.click_label(first, "Right");
    ui.press(first, "secondary-i");
    assert!(ui.workspace.read_with(first, |ws, _| ws.is_inspector_visible()));

    let saved = std::fs::read_to_string(config_dir().join("layout.json")).expect("the layout is saved");
    assert!(saved.contains("\"output_dock\": \"right\""), "{saved}");
    assert!(saved.contains("\"inspector_visible\": true"), "{saved}");

    // The next run, from the saved file.
    let next = boot_with(second, false);
    assert_eq!(second.update(|cx| PaneLayout::global(cx).output_dock()), OutputDock::Right);
    assert!(next.workspace.read_with(second, |ws, _| ws.is_inspector_visible()));
    next.look(second, |w, _| {
        assert!(shown(w, "inspector"), "the inspector is open again");
        let right = w.find("panel-options").bounds();
        assert!(right.top() < bottom.top(), "the output panel is beside the editor again: {right:?} vs {bottom:?}");
    });

    // Negative: putting it back is saved too.
    next.click(second, "panel-options");
    next.click_label(second, "Bottom");
    next.press(second, "secondary-i");
    let saved = std::fs::read_to_string(config_dir().join("layout.json")).expect("the layout is saved");
    assert!(saved.contains("\"output_dock\": \"bottom\"") && saved.contains("\"inspector_visible\": false"), "{saved}");
}
