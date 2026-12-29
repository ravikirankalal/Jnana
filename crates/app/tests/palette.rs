//! Headless UI integration tests for the phase 5b palette: scopes and their
//! chip, the `?` listing, the Recent view's previous tab, the `@` scope, the
//! actions panel, no results, and what it remembers. No display and no
//! database: see `common` for the fixtures.
//!
//! Run: `cargo test -p jnana --test app palette::`.


use crate::common::*;
use gpui_kit::TestAppContext;
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};

fn open(ui: &Ui, cx: &mut TestAppContext) {
    ui.press(cx, "secondary-k");
    ui.look(cx, |w, _| assert!(shown(w, "command"), "⌘K opens the palette"));
}

#[gpui_kit::test]
fn a_typed_prefix_becomes_a_chip_and_backspace_removes_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open(&ui, cx);
    ui.type_text(cx, ">");
    ui.look(cx, |w, _| {
        assert!(has_visible_label(w, "Scope: Actions"), "the prefix is a chip");
        assert!(has_visible_label(w, "Run statement"));
        assert!(!shown(w, "palette-show-all-@"), "only actions, not the Recent view");
        assert!(!shown(w, "palette-preview"), "no preview for actions");
    });
    // Pane commands are listed after the actions; typing narrows to them.
    ui.type_text(cx, "sidebar");
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Toggle sidebar"), "pane commands too"));
    ui.press(cx, "secondary-a");
    ui.press(cx, "backspace");
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Scope: Actions"), "deleting the text keeps the chip"));
    ui.press(cx, "backspace");
    ui.look(cx, |w, _| assert!(!has_visible_label(w, "Scope: Actions"), "⌫ on an empty box drops the chip"));
    ui.look(cx, |w, _| assert!(shown(w, "command"), "and the palette stays open"));
}

#[gpui_kit::test]
fn tab_cycles_the_scopes(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open(&ui, cx);
    ui.press(cx, "tab");
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Scope: Actions")));
    ui.press(cx, "tab");
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Scope: Tabs")));
    ui.press(cx, "shift-tab");
    ui.press(cx, "shift-tab");
    ui.look(cx, |w, _| {
        assert!(!has_visible_label(w, "Scope: Actions") && !has_visible_label(w, "Scope: Tabs"), "back to All");
    });
    ui.press(cx, "shift-tab");
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Scope: Queries"), "⇧Tab wraps around"));
}

#[gpui_kit::test]
fn question_mark_lists_the_prefixes_and_enter_uses_one(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open(&ui, cx);
    ui.type_text(cx, "?");
    ui.look(cx, |w, _| {
        for label in ["> Actions", "@ Tabs", "# Tables", "/ Files", "! Queries"] {
            assert!(has_visible_label(w, label), "lists {label:?}");
        }
    });
    ui.press(cx, "down");
    ui.press(cx, "enter");
    ui.look(cx, |w, _| {
        assert!(has_visible_label(w, "Scope: Tabs"), "Enter puts the selected prefix in the box");
        assert!(has_visible_label(w, PROFILE_NAME), "and lists the connection tab");
    });
}

#[gpui_kit::test]
fn the_previous_tab_is_preselected_so_cmd_k_enter_goes_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let first = ui.front(cx);
    ui.press(cx, "secondary-t");
    let second = ui.front(cx);
    assert_ne!(first, second);
    open(&ui, cx);
    ui.press(cx, "enter");
    assert_eq!(ui.front(cx), first, "⌘K ↵ switches back to the previous tab");
    ui.look(cx, |w, _| assert!(!shown(w, "command"), "and closes the palette"));
}

#[gpui_kit::test]
fn tabs_scope_lists_query_tabs_and_switches(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let first = ui.front(cx);
    ui.press(cx, "secondary-t");
    let title = ui.title(cx, &first);
    open(&ui, cx);
    ui.type_text(cx, "@");
    ui.look(cx, |w, _| {
        assert!(has_visible_label(w, "Scope: Tabs"));
        assert!(has_visible_label(w, &title), "lists the query tabs");
        assert!(shown(w, "palette-preview"), "with a preview");
    });
    // The tab visited before comes first in its group.
    ui.press(cx, "enter");
    assert_eq!(ui.front(cx), first);
}

#[gpui_kit::test]
fn files_open_and_their_actions_panel_closes_before_the_palette(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let folder = ui.workspace.read_with(cx, |_, cx| jnana::scripts::jnana_folder(profile().id, cx));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("dispute_aging.sql"), "-- Aging\nSELECT 1;").unwrap();
    open(&ui, cx);
    ui.type_text(cx, "/aging");
    ui.look(cx, |w, _| {
        assert!(has_visible_label(w, "Scope: Files"));
        assert!(has_visible_label(w, "dispute_aging.sql"));
    });
    ui.press(cx, "secondary-k");
    ui.look(cx, |w, _| {
        assert!(shown(w, "palette-actions-panel"), "⌘K inside the palette shows the row's actions");
        assert!(has_visible_label(w, "Copy path"));
    });
    ui.press(cx, "escape");
    ui.look(cx, |w, _| {
        assert!(!shown(w, "palette-actions-panel"), "Esc closes the panel first");
        assert!(shown(w, "command"));
    });
    ui.press(cx, "enter");
    let front = ui.front(cx);
    assert_eq!(ui.title(cx, &front), "dispute_aging.sql");
}

/// Phase 37: a row that opens as a tab wears that tab's mark; a command's
/// icon stays quiet.
#[gpui_kit::test]
fn rows_that_open_as_tabs_wear_their_tabs_mark(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "secondary-t");
    open(&ui, cx);
    ui.type_text(cx, "@");
    ui.look(cx, |w, _| {
        assert!(shown(w, "palette-mark-Scratch"), "the scratch tab's own mark");
        assert!(shown(w, "palette-mark-Query"), "a query tab's");
    });
    // The box is empty: ⌫ drops the chip.
    ui.press(cx, "backspace");
    ui.type_text(cx, ">toggle results");
    ui.look(cx, |w, _| {
        for id in ["palette-mark-Scratch", "palette-mark-Query", "palette-mark-Table", "palette-mark-View", "palette-mark-File"] {
            assert!(!shown(w, id), "{id}: a command's icon is quiet");
        }
    });
}

#[gpui_kit::test]
fn no_results_point_to_another_scope_and_backspace_searches_everything(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open(&ui, cx);
    ui.type_text(cx, "/zzqq");
    ui.look(cx, |w, _| assert!(has_visible_label(w, "No files match “zzqq”.")));
    ui.press(cx, "backspace");
    ui.look(cx, |w, _| {
        assert!(!has_visible_label(w, "Scope: Files"), "⌫ with no results drops the scope");
        assert!(has_visible_label(w, "Nothing matches “zzqq”."), "and keeps the text");
    });
}

#[gpui_kit::test]
fn picked_actions_come_first_next_time(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    open(&ui, cx);
    ui.type_text(cx, ">toggle results");
    ui.press(cx, "enter");
    assert!(tab.read_with(cx, |t, _| t.is_output_hidden()), "Enter runs the action");
    open(&ui, cx);
    ui.type_text(cx, ">");
    ui.look(cx, |w, _| {
        let used = visible_label(w, "Toggle results panel").bounds();
        let first_action = visible_label(w, "Run statement").bounds();
        assert!(used.top() < first_action.top(), "Recently used is listed first");
    });
}

/// `nfs-prod`, a Production profile on a port nothing listens on.
fn add_prod(cx: &mut TestAppContext) -> uuid::Uuid {
    let id = uuid::Uuid::from_u128(0x6e66_732d_7072_6f64_0000_0000_0000_0042);
    cx.update(|cx| {
        let mut p = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
        p.id = id;
        p.name = "nfs-prod".into();
        p.host = "127.0.0.1".into();
        p.port = 1;
        p.database = "shop".into();
        p.environment = Some(jnana_db::Environment::Production);
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    id
}

#[gpui_kit::test]
fn switching_to_a_waiting_production_connection_only_brings_it_forward(cx: &mut TestAppContext) {
    use jnana::restore::{SavedConnection, SavedSession};
    let ui = boot(cx);
    ui.settle_connection(cx);
    let prod = add_prod(cx);
    // Relaunched with shop (test) in front and Production behind it, held.
    let session = SavedSession {
        connections: vec![
            SavedConnection { id: profile().id, tabs: Vec::new() },
            SavedConnection { id: prod, tabs: Vec::new() },
        ],
        front: Some(profile().id),
    };
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
    open(&ui, cx);
    ui.type_text(cx, "@nfs-prod");
    ui.press(cx, "enter");
    ui.settle_connection(cx);
    // A connect attempt would fail (nothing listens) and say “Couldn’t connect”.
    let state = ui.state_words(cx, prod);
    assert_eq!(state, "Not connected", "the palette's switch does not connect a waiting Production connection");
    // The header's line 2 says so too, with Connect (board CS: a restored
    // Production connection is "Waiting for Connect").
    ui.look(cx, |w, _| assert_eq!(w.find("connection-header-state").label(), Some("Waiting for Connect")));
    assert!(ui.workspace.read_with(cx, |ws, cx| ws.shows_restore_card(cx)), "it comes forward and still asks");
    assert!(ui.front(cx).read_with(cx, |t, _| t.is_held()), "its tab stays held");
}

#[gpui_kit::test]
fn backspace_over_a_selection_deletes_the_text_and_keeps_the_chip(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open(&ui, cx);
    ui.type_text(cx, "#EMP");
    ui.press(cx, "secondary-a");
    ui.press(cx, "backspace");
    ui.look(cx, |w, _| {
        assert!(has_visible_label(w, "Scope: Tables"), "the selection goes, the chip stays");
        assert!(!has_visible_label(w, "EMP"));
    });
}

/// #60: arrowing past the end of a long file list keeps the last row
/// selected and in view, with its preview (not row 2 and a blank pane).
#[gpui_kit::test]
fn arrowing_past_the_end_of_many_files_keeps_the_last_one_selected_and_previewed(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let folder = ui.workspace.read_with(cx, |_, cx| jnana::scripts::jnana_folder(profile().id, cx));
    std::fs::create_dir_all(&folder).unwrap();
    // Newest first: f000 is the newest, f130 the oldest, so f130 is last.
    let base = std::time::SystemTime::now() - std::time::Duration::from_secs(3_600);
    for i in 0..131u64 {
        let path = folder.join(format!("f{i:03}.sql"));
        std::fs::write(&path, format!("-- file {i:03}\nSELECT {i};")).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(base - std::time::Duration::from_secs(i)).unwrap();
    }
    open(&ui, cx);
    ui.type_text(cx, "/");
    ui.look(cx, |w, _| assert!(has_visible_label(w, "f000.sql"), "the files are listed"));
    for _ in 0..140 {
        ui.press(cx, "down");
    }
    ui.look(cx, |w, _| {
        assert!(has_visible_label(w, "f130.sql"), "the last row is scrolled into view");
        assert!(has_visible_label(w, "Preview: f130.sql"), "and it is the one previewed");
        assert!(!has_visible_label(w, "Preview: f001.sql"));
    });
}
