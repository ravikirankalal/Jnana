//! Headless UI integration tests for v2 phase 1 and the Raw view / Copy: the
//! real `Workspace` in a test window, driven by clicks, keys and menus.
//! No display and no database: see `common` for the fixtures.
//!
//! Run: `cargo test -p jnana --test app ui::` (the whole workspace:
//! `cargo test --workspace --all-targets`).


use std::time::Duration;

use crate::common::*;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{ElementId, Modifiers, TestAppContext};
use jnana_query::OutputKind;
use jnana_ui::{AppPrefs, OutputDock, PaneLayout};

fn tab_menu_id(tab: &gpui_kit::Entity<jnana_query::QueryTab>) -> ElementId {
    ElementId::from(("tab-menu", tab.entity_id().as_u64()))
}

fn dot_id(tab: &gpui_kit::Entity<jnana_query::QueryTab>) -> ElementId {
    ElementId::Name(format!("unseen-tab-{}", tab.entity_id()).into())
}

fn row(ix: usize) -> ElementId {
    ElementId::from(("row", ix))
}

// ---------------------------------------------------------------------------
// 1. Output panel
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn output_panel_maximizes_and_restores(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);
    let normal = ui.look(cx, |w, _| {
        assert_eq!(w.find("panel-size").label(), Some("Maximize panel"));
        assert!(shown(w, "results-grid"));
        w.find("results-grid").bounds()
    });

    ui.click(cx, "panel-size");
    assert!(tab.read_with(cx, |t, _| t.is_output_maximized()));
    ui.look(cx, |w, _| {
        assert_eq!(w.find("panel-size").label(), Some("Restore panel"));
        let grid = w.find("results-grid").bounds();
        assert!(grid.top() < normal.top() && grid.size.height > normal.size.height, "the grid takes the editor's room");
    });

    ui.click(cx, "panel-size");
    assert!(!tab.read_with(cx, |t, _| t.is_output_maximized()));
    ui.look(cx, |w, _| {
        assert_eq!(w.find("panel-size").label(), Some("Maximize panel"));
        assert_eq!(w.find("results-grid").bounds(), normal);
    });
}

#[gpui_kit::test]
fn output_panel_hides_and_a_run_or_an_output_tab_reopens_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);
    ui.look(cx, |w, _| assert_eq!(w.find("panel-fold").label(), Some("Hide panel")));

    ui.click(cx, "panel-fold");
    assert!(tab.read_with(cx, |t, _| t.is_output_hidden()));
    ui.look(cx, |w, _| {
        assert_eq!(w.find("panel-fold").label(), Some("Show panel"));
        assert!(!shown(w, "results-grid"), "only the panel's tab row stays");
    });
    ui.click(cx, "panel-fold");
    assert!(!tab.read_with(cx, |t, _| t.is_output_hidden()));
    ui.look(cx, |w, _| assert!(shown(w, "results-grid")));

    // A run's output is the next thing to read: it opens a hidden panel.
    ui.click(cx, "panel-fold");
    ui.replay_customers(cx, &tab);
    assert!(!tab.read_with(cx, |t, _| t.is_output_hidden()));
    ui.look(cx, |w, _| assert!(shown(w, "results-grid")));

    // So does picking one of the outputs.
    ui.click(cx, "panel-fold");
    assert!(tab.read_with(cx, |t, _| t.is_output_hidden()));
    // Phase 29: each result has its own tab, named for its statement.
    ui.click_label(cx, "Statement 1, 3 rows");
    tab.read_with(cx, |t, _| {
        assert!(!t.is_output_hidden());
        assert_eq!(t.output_kind(), OutputKind::Results);
    });
    ui.look(cx, |w, _| assert!(shown(w, "results-grid"), "and its rows show again"));
}

#[gpui_kit::test]
fn dock_menu_moves_the_output_panel(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);
    let bottom = ui.look(cx, |w, _| w.find("results-grid").bounds());
    assert_eq!(cx.update(|cx| PaneLayout::global(cx).output_dock()), OutputDock::Bottom);

    ui.click(cx, "panel-options");
    ui.click_label(cx, "Right");
    assert_eq!(cx.update(|cx| PaneLayout::global(cx).output_dock()), OutputDock::Right);
    ui.look(cx, |w, _| {
        let grid = w.find("results-grid").bounds();
        assert!(grid.left() > bottom.left() + gpui_kit::px(300.), "beside the editor: {grid:?} vs {bottom:?}");
        assert!(grid.top() < bottom.top(), "level with the editor");
        // Board "table-result-bar": at its usual width the panel at the right
        // has every command, Export among them (it had none before).
        for id in ["raw-results", "copy-results", "copy-as", "export"] {
            let command = w.find(id).bounds();
            assert!(command.bottom() <= grid.top() && command.right() <= w.find("panel-options").bounds().left(), "{id} on the result's tabs: {command:?}");
        }
    });

    ui.click(cx, "panel-options");
    ui.click_label(cx, "Fill (maximize)");
    assert!(tab.read_with(cx, |t, _| t.is_output_maximized()));

    ui.click(cx, "panel-options");
    ui.click_label(cx, "Bottom");
    assert_eq!(cx.update(|cx| PaneLayout::global(cx).output_dock()), OutputDock::Bottom);
    assert!(!tab.read_with(cx, |t, _| t.is_output_maximized()), "docking shows the panel at its normal size");
    ui.look(cx, |w, _| assert_eq!(w.find("results-grid").bounds(), bottom));
}

/// Regression: maximizing removed the focused editor and took keyboard focus
/// with it, so ⇧⌘M could not restore and no shortcut worked until a click.
#[gpui_kit::test]
fn shortcuts_keep_working_while_the_output_is_maximized(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);

    ui.press(cx, "secondary-shift-m");
    assert!(tab.read_with(cx, |t, _| t.is_output_maximized()));
    ui.look(cx, |w, cx| assert!(w.focused(cx).is_some(), "focus stays in the window"));

    // ⌘I works while maximized…
    ui.press(cx, "secondary-i");
    assert!(ui.workspace.read_with(cx, |ws, _| ws.is_inspector_visible()));

    // …and ⇧⌘M again gives the editor back.
    ui.press(cx, "secondary-shift-m");
    assert!(!tab.read_with(cx, |t, _| t.is_output_maximized()));
    ui.look(cx, |w, cx| assert!(w.focused(cx).is_some()));

    ui.press(cx, "secondary-i");
    assert!(!ui.workspace.read_with(cx, |ws, _| ws.is_inspector_visible()), "⌘I still reaches the window");
}

// ---------------------------------------------------------------------------
// 2. Inspector
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn inspector_toggles_with_the_shortcut_and_the_button(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let visible = |cx: &mut TestAppContext| ui.workspace.read_with(cx, |ws, _| ws.is_inspector_visible());
    assert!(!visible(cx));
    ui.look(cx, |w, _| {
        assert!(!shown(w, "inspector"));
        assert!(!pressed(&w.find("toggle-details")));
    });

    ui.press(cx, "secondary-i");
    assert!(visible(cx));
    ui.look(cx, |w, _| {
        assert!(shown(w, "inspector"));
        assert!(pressed(&w.find("toggle-details")), "the toolbar button shows the pane is open");
    });

    // The button at the bar's end closes it: the panel has no close of its own.
    ui.click(cx, "toggle-details");
    assert!(!visible(cx));
    assert!(!cx.update(|cx| PaneLayout::global(cx).is_inspector_visible()));
    ui.look(cx, |w, _| {
        assert!(!shown(w, "inspector"));
        assert!(!pressed(&w.find("toggle-details")));
    });

    ui.click(cx, "toggle-details");
    assert!(visible(cx));
    ui.press(cx, "secondary-i");
    assert!(!visible(cx));
}

/// With the panel open the button at the tab bar's end is there and pressed,
/// whatever is in front, in the narrowest window too: it can always close it.
#[gpui_kit::test]
fn the_details_button_stands_pressed_wherever_the_panel_is_open(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let pressed_and_closes = |cx: &mut TestAppContext, what: &str| {
        ui.look(cx, |w, _| {
            assert!(shown(w, "inspector"), "{what}: the panel");
            assert!(pressed(&w.find("toggle-details")), "{what}: pressed");
        });
        ui.click(cx, "toggle-details");
        ui.look(cx, |w, _| assert!(!shown(w, "inspector"), "{what}: closed by it"));
        ui.click(cx, "toggle-details");
    };
    cx.simulate_window_resize(ui.window, gpui_kit::size(gpui_kit::px(880.), gpui_kit::px(560.)));
    cx.run_until_parked();
    ui.open_table(cx, "public", "orders");
    pressed_and_closes(cx, "a table tab, narrowest window");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(jnana::ShellCommand::ShowSchema, window, cx)));
    pressed_and_closes(cx, "a schema tab");
    // The schema tab first, then the query and table tabs.
    for _ in 0..3 {
        ui.press(cx, "secondary-w");
        ui.confirm_close(cx);
    }
    assert!(ui.tabs(cx).is_empty());
    pressed_and_closes(cx, "no tab open");
}

// ---------------------------------------------------------------------------
// 3. Back / Forward
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn back_and_forward_walk_the_visited_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let first = ui.front(cx);
    ui.look(cx, |w, _| {
        assert_eq!(w.find("navigate-back").disabled(), Some(true), "nowhere to go back to");
        assert_eq!(w.find("navigate-forward").disabled(), Some(true));
    });

    ui.click(cx, "new-tab");
    let second = ui.front(cx);
    assert_ne!(first, second);
    assert_eq!(ui.tabs(cx).len(), 2);
    ui.look(cx, |w, _| {
        assert_ne!(w.find("navigate-back").disabled(), Some(true));
        assert_eq!(w.find("navigate-forward").disabled(), Some(true));
    });

    ui.click(cx, "navigate-back");
    assert_eq!(ui.front(cx), first);
    ui.look(cx, |w, _| {
        assert_eq!(w.find("navigate-back").disabled(), Some(true));
        assert_ne!(w.find("navigate-forward").disabled(), Some(true));
    });
    // A disabled Back does nothing.
    ui.click(cx, "navigate-back");
    assert_eq!(ui.front(cx), first);

    ui.click(cx, "navigate-forward");
    assert_eq!(ui.front(cx), second);
    ui.look(cx, |w, _| assert_eq!(w.find("navigate-forward").disabled(), Some(true)));
}

// ---------------------------------------------------------------------------
// 4. Query tab title menu
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn rename_names_the_tab_and_an_empty_name_restores_its_title(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "secondary-t");
    let tab = ui.front(cx);
    let derived = ui.title(cx, &tab);

    ui.press(cx, "f2");
    ui.look(cx, |w, _| assert!(shown(w, "rename-ok"), "F2 asks for the name"));
    ui.type_text(cx, "Orders report");
    ui.press(cx, "enter");
    assert_eq!(ui.title(cx, &tab), "Orders report");
    ui.look(cx, |w, _| {
        assert!(!shown(w, "rename-ok"), "Enter applies and closes");
        assert!(has_visible_label(w, "Orders report"), "the tab shows its new name");
        assert!(!has_visible_label(w, &derived));
    });

    // Empty: back to the title its SQL gives it.
    ui.press(cx, "f2");
    ui.press(cx, "backspace");
    ui.click(cx, "rename-ok");
    assert_eq!(ui.title(cx, &tab), derived);
    ui.look(cx, |w, _| assert!(has_visible_label(w, &derived)));
}

#[gpui_kit::test]
fn tab_menu_duplicates_and_closes_other_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    // A query tab beside the blank one the connection opened with.
    ui.press(cx, "secondary-t");
    let original = ui.front(cx);
    ui.press(cx, "f2");
    ui.type_text(cx, "Orders");
    ui.press(cx, "enter");

    ui.click(cx, tab_menu_id(&original));
    ui.click_label(cx, "Duplicate");
    let tabs = ui.tabs(cx);
    assert_eq!(tabs.len(), 3);
    let copy = ui.front(cx);
    assert_ne!(copy, original);
    assert_eq!(ui.title(cx, &copy), "Orders", "the copy keeps the name");

    ui.click(cx, tab_menu_id(&copy));
    ui.click_label(cx, "Close other tabs");
    assert_eq!(ui.tabs(cx), vec![copy.clone()], "the first tab closes with the others");

    // Alone, there is nothing else to close: the item is disabled (menu
    // items expose no disabled flag, so click it and see nothing happen).
    ui.click(cx, tab_menu_id(&copy));
    ui.click_label(cx, "Close other tabs");
    assert_eq!(ui.tabs(cx), vec![copy.clone()]);
    assert_eq!(ui.front(cx), copy);
}

// ---------------------------------------------------------------------------
// 5. Background completion dot
// ---------------------------------------------------------------------------

/// The run is replayed (no database): its end emits the tab's
/// `RunningChanged`, which the workspace turns into the dot.
#[gpui_kit::test]
fn a_run_finishing_out_of_sight_marks_its_tab_until_seen(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.click(cx, "new-tab");
    let behind = ui.front(cx);
    ui.click(cx, "new-tab");
    let front = ui.front(cx);
    assert_ne!(behind, front);
    ui.look(cx, |w, _| assert!(!shown(w, dot_id(&behind))));

    ui.replay_customers(cx, &behind);
    ui.look(cx, |w, _| {
        assert!(shown(w, dot_id(&behind)), "the tab behind gets the dot");
        assert!(!shown(w, dot_id(&front)));
    });

    let title = ui.title(cx, &behind);
    ui.click_label(cx, &title);
    assert_eq!(ui.front(cx), behind);
    ui.look(cx, |w, _| assert!(!shown(w, dot_id(&behind)), "seen: the dot goes"));

    // A run in front needs no dot.
    ui.replay_customers(cx, &behind);
    ui.look(cx, |w, _| assert!(!shown(w, dot_id(&behind))));
}

// 6. Status row: removed in phase 23 with the "Ran n statements" receipt and
// the "Statement x of n" picker (the user's decision); nothing replaces it.

// ---------------------------------------------------------------------------
// 7. Empty states
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn a_fresh_tab_lists_what_to_do_next(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.look(cx, |w, _| {
        assert!(shown(w, "start-commands"));
        assert_eq!(w.find("start-table").label(), Some("Open table or view…"));
        assert!(w.find("start-table").bounds().origin.y < w.find("start-run").bounds().origin.y, "a table first");
        assert_eq!(w.find("start-run").label(), Some("Run the statement at the cursor"));
        assert_eq!(w.find("start-palette").label(), Some("Open a table or command"));
        assert_eq!(w.find("start-history").label(), Some("Queries"));
        assert!(!shown(w, "start-view"));
    });
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);
    ui.look(cx, |w, _| assert!(!shown(w, "start-commands"), "results replace the list"));
}

#[gpui_kit::test]
fn without_an_open_connection_the_start_view_lists_the_saved_ones(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.disconnect(cx, id);
    assert!(ui.workspace.read_with(cx, |ws, _| ws.front_query()).is_none());
    let row = ElementId::Name(format!("start-row-{id}").into());
    ui.look(cx, |w, _| {
        assert!(shown(w, "start-view"));
        assert!(!shown(w, "start-commands"));
    });

    // The other tests' connections are listed too, and may push it out of
    // sight: found by its name.
    ui.click(cx, "start-find");
    ui.type_text(cx, PROFILE_NAME);
    ui.look(cx, |w, _| assert!(shown(w, row.clone())));
    // Its server doesn't answer (port 1), so its button is Check again: a
    // double click connects all the same.
    ui.act(cx, |window, cx| window.click_with_options(row.clone(), gpui_kit::test::ClickOptions::new().with_count(2), cx));
    assert!(ui.workspace.read_with(cx, |ws, _| ws.front_query()).is_some());
    ui.look(cx, |w, _| {
        assert!(!shown(w, "start-view"));
        assert!(shown(w, "start-commands"));
    });
}

// ---------------------------------------------------------------------------
// 8. Raw view
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn raw_view_toggles_switches_format_and_copies_all(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);
    ui.look(cx, |w, _| {
        assert!(!shown(w, "raw-format"));
        assert!(!pressed(&w.find("raw-results")));
    });

    ui.press(cx, "secondary-shift-r");
    assert!(tab.read_with(cx, |t, _| t.is_raw()));
    let table = ui.look(cx, |w, _| {
        assert!(shown(w, "raw-format"));
        assert!(!shown(w, "results-grid"));
        assert!(pressed(&w.find("raw-results")));
        visible_label(w, "Raw results").value().map(str::to_string).expect("the raw text")
    });
    assert!(table.contains("Ada") && table.contains('|'), "a text table by default: {table:?}");

    ui.click(cx, "raw-format");
    ui.click_label(cx, "CSV");
    let csv = ui.look(cx, |w, _| visible_label(w, "Raw results").value().map(str::to_string).expect("the raw text"));
    assert_ne!(csv, table);
    assert!(csv.starts_with("id,name") && csv.contains("1,Ada") && csv.contains("3,Linus"), "{csv:?}");

    ui.click(cx, "raw-copy-all");
    assert_eq!(ui.clipboard(cx).as_deref(), Some(csv.as_str()));
    ui.look(cx, |w, _| assert_eq!(w.find("copy-results").label(), Some("Copied 3 rows as CSV")));

    ui.press(cx, "secondary-shift-r");
    assert!(!tab.read_with(cx, |t, _| t.is_raw()));
    ui.look(cx, |w, _| {
        assert!(!shown(w, "raw-format"));
        assert!(shown(w, "results-grid"));
    });
}

// ---------------------------------------------------------------------------
// 9. Copy
// ---------------------------------------------------------------------------

const ALL_TSV: &str = "id\tname\n1\tAda\n2\tGrace\n3\tLinus";

#[gpui_kit::test]
fn copy_without_a_selection_copies_every_row_and_says_so(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);
    ui.look(cx, |w, _| assert_eq!(w.find("copy-results").label(), Some("Copy")));

    ui.press(cx, "secondary-shift-c");
    assert_eq!(ui.clipboard(cx).as_deref(), Some(ALL_TSV));
    ui.look(cx, |w, _| assert_eq!(w.find("copy-results").label(), Some("Copied 3 rows as TSV")));

    // Still there a moment later, gone after two seconds.
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    ui.look(cx, |w, _| assert_eq!(w.find("copy-results").label(), Some("Copied 3 rows as TSV")));
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    ui.look(cx, |w, _| assert_eq!(w.find("copy-results").label(), Some("Copy")));
}

#[gpui_kit::test]
fn picked_rows_are_copied_alone_and_escape_clears_them(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);

    // Shift+click rows 1 to 3, then Ctrl/⌘+click row 2 out of the pick.
    let secondary = cx.update(|cx| Modifiers::secondary_key(cx));
    ui.act(cx, |w, cx| w.within("results-grid").click_with_modifiers(row(0), Modifiers::shift(), cx));
    ui.act(cx, |w, cx| w.within("results-grid").click_with_modifiers(row(2), Modifiers::shift(), cx));
    ui.act(cx, |w, cx| w.within("results-grid").click_with_modifiers(row(1), secondary, cx));

    ui.press(cx, "secondary-shift-c");
    assert_eq!(ui.clipboard(cx).as_deref(), Some("id\tname\n1\tAda\n3\tLinus"));
    ui.look(cx, |w, _| assert_eq!(w.find("copy-results").label(), Some("Copied 2 rows as TSV")));

    ui.press(cx, "escape");
    ui.press(cx, "secondary-shift-c");
    assert_eq!(ui.clipboard(cx).as_deref(), Some(ALL_TSV), "no pick left: every row");
}

#[gpui_kit::test]
fn cell_menu_copies_the_picked_rows_as_csv(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);
    ui.act(cx, |w, cx| w.within("results-grid").click_with_modifiers(row(0), Modifiers::shift(), cx));
    ui.act(cx, |w, cx| w.within("results-grid").click_with_modifiers(row(1), Modifiers::shift(), cx));

    // Right-click the first row's `id` cell (table column 0 holds the row numbers).
    ui.act(cx, |w, cx| w.within("results-grid").right_click(ElementId::Name("table-cell-0:1".into()), cx));
    ui.look(cx, |w, _| {
        let items: Vec<String> =
            w.find_all_by_role(gpui_kit::Role::MenuItem).iter().filter_map(|e| e.label().map(str::to_string)).collect();
        assert!(items.iter().any(|l| l == "Copy 2 rows"), "the menu counts the picked rows: {items:?}");
    });
    ui.hover_label(cx, "Copy 2 rows as");
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    ui.click_label(cx, "CSV");

    assert_eq!(ui.clipboard(cx).as_deref(), Some("id,name\n1,Ada\n2,Grace"));
    ui.look(cx, |w, _| assert_eq!(w.find("copy-results").label(), Some("Copied 2 rows as CSV")));
}

// ---------------------------------------------------------------------------
// 10. Column types
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn column_types_are_hidden_until_preferences_show_them(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);
    ui.look(cx, |w, _| {
        assert!(shown(w, "results-grid"), "the grid is drawn");
        assert!(!shown(w, ("column-type", 0usize)), "no type under the name by default");
    });

    ui.click(cx, "preferences");
    ui.click(cx, "pref-Results");
    ui.look(cx, |w, _| assert_ne!(w.find("show-column-types").checked(), Some(true)));
    ui.click(cx, "show-column-types");
    assert!(cx.update(|cx| AppPrefs::global(cx).is_show_column_types()));
    ui.look(cx, |w, _| assert_eq!(w.find("show-column-types").checked(), Some(true)));
    ui.click(cx, "pref-done");

    ui.look(cx, |w, _| {
        assert!(shown(w, ("column-type", 0usize)) && shown(w, ("column-type", 1usize)));
    });
}

// ---------------------------------------------------------------------------
// 11. Palette
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn palette_lists_the_pane_commands_and_runs_them(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.look(cx, |w, _| assert!(!shown(w, "command")));

    ui.press(cx, "secondary-k");
    ui.look(cx, |w, _| assert!(shown(w, "command"), "⌘K opens the palette"));
    ui.type_text(cx, "panel");
    ui.look(cx, |w, _| {
        for label in ["Toggle results panel", "Maximize results panel", "Dock results panel right"] {
            assert!(has_visible_label(w, label), "Panes lists {label:?}");
        }
        assert!(!has_visible_label(w, "Run statement"), "commands that don't match are filtered out");
    });

    ui.click_label(cx, "Toggle results panel");
    assert!(tab.read_with(cx, |t, _| t.is_output_hidden()));
    ui.look(cx, |w, _| assert!(!shown(w, "command"), "running a command closes the palette"));
}

/// Phase 21b: the Database Filter rests disabled while its connection
/// isn't connected (headless `boot` can't connect), and a click opens no
/// field. "?" in the open filter handing over to the palette is covered
/// where the filter is enabled: crates/explorer/tests/tree.rs.
#[gpui_kit::test]
fn the_database_filter_rests_disabled_while_not_connected(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.look(cx, |w, _| assert_eq!(w.find("explorer-filter").disabled(), Some(true), "nothing to filter yet"));
    ui.click(cx, "explorer-filter");
    ui.look(cx, |w, _| assert!(w.try_find("explorer-field").is_none(), "no field opens"));
}

// ---------------------------------------------------------------------------
// 12. Table tabs and the per-tab inspector
// ---------------------------------------------------------------------------

/// The SQL ⌘0 runs in this table tab (the table query bar's).
fn table_query(cx: &mut TestAppContext, tab: &gpui_kit::Entity<jnana_query::QueryTab>) -> String {
    tab.read_with(cx, |t, _| t.table_query_sql().map(|s| s.to_string())).expect("a table tab")
}

fn orders() -> Option<(String, String)> {
    Some(("public".into(), "orders".into()))
}

fn customers_table() -> Option<(String, String)> {
    Some(("public".into(), "customers".into()))
}

#[gpui_kit::test]
fn a_table_tab_runs_its_table_query_when_it_opens(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let first = ui.front(cx);
    let tab = ui.open_table(cx, "public", "orders");
    assert_ne!(tab, first);
    assert_eq!(ui.tabs(cx).len(), 2);
    tab.read_with(cx, |t, cx| {
        assert!(t.is_table_tab());
        assert_eq!(t.title().as_ref(), "orders", "named after its table alone");
        assert!(t.table_query_sql().is_some_and(|sql| sql.contains("orders")));
        assert_eq!(t.sql(cx), "", "the user's own SQL starts empty; the table query lives in the query bar");
    });
    let table_query = table_query(cx, &tab);
    assert_eq!(ui.run_requests(cx, &tab), vec![table_query], "the table query runs when the tab opens");
    ui.look(cx, |w, _| assert!(shown(w, "table-query-bar") && !shown(w, "path-bar"), "it starts with its query line"));

    // The SQL typed into the tab never changes what it is tied to.
    ui.type_text(cx, "SELECT 1 FROM customers");
    tab.read_with(cx, |t, _| {
        assert_eq!(t.title().as_ref(), "orders");
        assert_eq!(t.table_target().map(|t| t.name().to_string()).as_deref(), Some("orders"));
    });
}

/// Run 8: a table tab is placed by its table's own schema (lab, not the
/// session's public), in its tab's name and the status bar, with no
/// session-schema button, and the session's schema stays as it was.
#[gpui_kit::test]
fn a_table_tab_shows_its_table_s_schema_not_its_session_s(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let query = ui.front(cx);
    let schema_of = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
            query.read(cx).session_key_or_primary(cx).and_then(|k| registry.current_schema(k)).map(|s| s.to_string())
        })
    };
    let before = schema_of(cx);
    ui.open_table(cx, "lab", "cart_lines");
    ui.look(cx, |w, _| {
        assert!(has_visible_label(w, "cart_lines in lab"), "the tab says where its table is");
        assert!(!shown(w, "path-bar") && !shown(w, "session-schema"), "no path line, no session-schema button");
    });
    assert_eq!(schema_of(cx), before, "the session's schema is not switched");
}

#[gpui_kit::test]
fn a_new_query_tab_is_an_empty_file_without_a_table_query(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    ui.press(cx, "secondary-t");
    let tab = ui.front(cx);
    tab.read_with(cx, |t, cx| {
        assert!(!t.is_table_tab());
        assert_eq!(t.sql(cx), "");
        assert!(t.table_query_sql().is_none());
    });
    assert!(ui.run_requests(cx, &tab).is_empty(), "nothing runs");
    ui.look(cx, |w, _| {
        assert!(shown(w, "path-bar"), "a query tab keeps its path line");
        assert!(shown(w, "start-commands"));
    });
}

#[gpui_kit::test]
fn opening_a_table_again_brings_its_tab_forward_without_running_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let orders_tab = ui.open_table(cx, "public", "orders");
    let customers_tab = ui.open_table(cx, "public", "customers");
    assert_ne!(orders_tab, customers_tab);
    assert_eq!(ui.tabs(cx).len(), 3);

    let again = ui.open_table(cx, "public", "orders");
    assert_eq!(again, orders_tab, "no second tab for the same table");
    assert_eq!(ui.tabs(cx).len(), 3);
    assert_eq!(ui.run_requests(cx, &orders_tab).len(), 1, "focusing the tab does not run it again");
}

#[gpui_kit::test]
fn the_front_table_tab_selects_its_table_in_the_sidebar_and_the_inspector(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let orders_tab = ui.open_table(cx, "public", "orders");
    assert_eq!(ui.revealed(cx), orders());
    assert_eq!(ui.inspected(cx), orders());

    let customers_tab = ui.open_table(cx, "public", "customers");
    assert_eq!(ui.revealed(cx), customers_table());
    assert_eq!(ui.inspected(cx), customers_table());

    // Switching tabs (here with Back) follows.
    ui.click(cx, "navigate-back");
    assert_eq!(ui.front(cx), orders_tab);
    assert_eq!(ui.revealed(cx), orders());
    assert_eq!(ui.inspected(cx), orders());

    ui.click_label(cx, "customers in public");
    assert_eq!(ui.front(cx), customers_tab);
    assert_eq!(ui.revealed(cx), customers_table());
}

#[gpui_kit::test]
fn a_regular_tab_keeps_the_last_table_tab_in_the_inspector(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    ui.open_table(cx, "public", "customers");
    ui.press(cx, "secondary-t");
    let query = ui.front(cx);
    assert!(!query.read_with(cx, |t, _| t.is_table_tab()));
    assert_eq!(ui.inspected(cx), customers_table(), "the last table tab used");
    assert_eq!(ui.revealed(cx), customers_table(), "the sidebar keeps its table selected");

    // Opening a table opened Table details (the panels follow the user). Its
    // header names the table; no line says which tab it came from.
    ui.look(cx, |w, _| {
        assert!(shown(w, "inspector-header"));
        assert!(!shown(w, "inspector-why"));
    });
}

#[gpui_kit::test]
fn secondary_0_runs_the_table_query_from_anywhere_in_a_table_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    let table_query = table_query(cx, &tab);
    ui.press(cx, "secondary-0");
    assert_eq!(ui.run_requests(cx, &tab), vec![table_query.clone(); 2], "⌘0 runs the table query");

    // Phase 22: a table tab has no editor, so ⌘↵ runs the table query too.
    ui.press(cx, "secondary-enter");
    assert_eq!(ui.run_requests(cx, &tab), vec![table_query.clone(); 3], "⌘↵ runs the table query in a table tab");

    // In a regular tab ⌘0 does nothing.
    ui.press(cx, "secondary-t");
    let query = ui.front(cx);
    ui.press(cx, "secondary-0");
    assert!(ui.run_requests(cx, &query).is_empty());
}

/// Phase 22 (TT3): Open as query (the menus and the palette; no button in the
/// tab) opens the table query in a new query tab on the same connection,
/// not run; the table tab stays as it was.
#[gpui_kit::test]
fn open_as_query_opens_the_table_query_in_a_query_tab_not_run(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let table = ui.open_table(cx, "public", "orders");
    let sql = table_query(cx, &table);
    ui.look(cx, |w, _| assert!(!shown(w, "show-schema") && !shown(w, "open-as-query")));
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.run_command(jnana::ShellCommand::OpenAsQuery, window, cx)));
    let query = ui.front(cx);
    assert_ne!(query, table);
    query.read_with(cx, |t, cx| {
        assert!(!t.is_table_tab());
        assert_eq!(t.sql(cx), sql, "the table query, as the table tab runs it");
    });
    assert!(ui.run_requests(cx, &query).is_empty(), "not run");
    assert_eq!(ui.run_requests(cx, &table).len(), 1, "the table tab ran only when it opened");
}

/// Copy SQL in a table tab copies its table query, the SQL a run sends,
/// never the empty text of an editor it doesn't have.
#[gpui_kit::test]
fn copy_sql_in_a_table_tab_copies_its_table_query(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let table = ui.open_table(cx, "public", "orders");
    let sql = table_query(cx, &table);
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.run_command(jnana::ShellCommand::CopySql, window, cx)));
    assert_eq!(ui.clipboard(cx).as_deref(), Some(sql.as_str()));
}

/// Phase 22: a table tab has no editor, so no Run file or Explain; the query
/// tab bar keeps the inspector toggle.
#[gpui_kit::test]
fn a_table_tab_has_no_editor_commands(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    ui.look(cx, |w, _| {
        let line = w.find("table-query-bar").bounds();
        assert!(!shown(w, "run-file"), "no Run file: nothing to run but the table query");
        assert!(!shown(w, "explain"), "no Explain");
        assert!(!shown(w, "cancel-run"), "no separate Cancel while nothing runs");
        let details = w.find("toggle-details").bounds();
        assert!(details.bottom() <= line.top(), "the query tab bar keeps the inspector toggle");
    });
}

#[gpui_kit::test]
fn the_inspector_sits_under_the_query_tab_bar_beside_the_query_line(cx: &mut TestAppContext) {
    let ui = boot(cx);
    // Opening a table opens Table details.
    ui.open_table(cx, "public", "orders");
    ui.look(cx, |w, _| {
        let head = w.find("inspector-refresh").bounds();
        let line = w.find("table-query-bar").bounds();
        let details = w.find("toggle-details").bounds();
        assert!((head.center().y - line.center().y).abs() < gpui_kit::px(2.), "the inspector header is in line with the query line");
        assert!(head.top() > details.bottom(), "below the query tab bar");
    });
}

/// With no path line, the table tab's query line and result strip are a bar
/// each, and end where the connection's box does, loading, loaded and in a
/// narrower window.
#[gpui_kit::test]
fn a_table_tab_s_lines_meet_the_connection_s_box(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    ui.settle_connection(cx);
    let meet = |ui: &Ui, cx: &mut TestAppContext, when: &str| {
        ui.look(cx, |w, _| {
            let header = w.find("connection-header").bounds();
            let line = w.find("table-query-bar").bounds();
            let strip = w.find("output-kind-value").bounds();
            assert_eq!(line.size.height, jnana_ui::BAR_HEIGHT, "{when}: {line:?}");
            assert_eq!(strip.size.height, jnana_ui::BAR_HEIGHT, "{when}: {strip:?}");
            assert_eq!(line.top(), header.top(), "{when}");
            assert_eq!(strip.bottom(), header.bottom(), "{when}: the lines meet");
        });
    };
    meet(&ui, cx, "before rows");
    ui.replay_customers(cx, &tab);
    meet(&ui, cx, "loaded");
    cx.simulate_window_resize(ui.window, gpui_kit::size(gpui_kit::px(1100.), gpui_kit::px(700.)));
    cx.run_until_parked();
    ui.look(cx, |_, _| {});
    cx.run_until_parked();
    meet(&ui, cx, "narrower");
    cx.simulate_window_resize(ui.window, gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(900.)));
    cx.run_until_parked();

    // Edit mode: its strip over the rows is a bar, the lines as they were.
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, move |window, cx| controls.update(cx, |c, cx| c.edit_for_test(vec!["id".into()], window, cx)));
    ui.look(cx, |w, _| assert_eq!(w.find("edit").bounds().size.height, jnana_ui::BAR_HEIGHT, "the edit strip"));
    meet(&ui, cx, "editing");

    // A load that failed says so where the rows were.
    let failed = ui.open_table(cx, "public", "customers");
    ui.settle_connection(cx);
    ui.act(cx, |_, cx| failed.update(cx, |t, cx| t.simulate_never_sent(cx)));
    ui.look(cx, |w, _| assert!(shown(w, "table-load-problem")));
    meet(&ui, cx, "an error");

    // A followed key brings the trail: one more bar over the query line,
    // which then ends with the connection's box.
    let target = jnana_query::TableTarget::new("public", "orders");
    let filter = jnana_db::sql::Filter::new("id", "int4", jnana_db::sql::FilterOp::Eq, "1");
    ui.act(cx, |window, cx| failed.update(cx, |t, cx| t.follow_to(target, vec![filter], "id = 1", window, cx)));
    ui.look(cx, |w, _| {
        let header = w.find("connection-header").bounds();
        let trail = w.find("table-trail").bounds();
        let line = w.find("table-query-bar").bounds();
        assert_eq!(trail.size.height, jnana_ui::BAR_HEIGHT, "{trail:?}");
        assert_eq!(trail.top(), header.top());
        assert_eq!(line.bottom(), header.bottom(), "the lines meet under the trail");
    });
}

#[gpui_kit::test]
fn inspector_copies_and_inserts_column_names(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let table = ui.open_table(cx, "public", "orders");
    ui.settle_connection(cx);
    // Insert goes into an editor: a query tab's, with the last table tab's
    // table in the inspector (a table tab has none, below). Table details
    // opened with the table and stay open in the query tab.
    ui.press(cx, "secondary-t");
    let tab = ui.front(cx);
    let inspector = ui.workspace.read_with(cx, |ws, _| ws.inspector().clone());
    let id = profile().id;
    ui.act(cx, move |_, cx| inspector.update(cx, |i, cx| i.show_loaded(id, orders_details(), cx)));

    // Copy all names, then its confirmation for two seconds.
    ui.look(cx, |w, _| assert!(shown(w, "inspector-copy-names")));
    ui.click(cx, "inspector-copy-names");
    assert_eq!(ui.clipboard(cx).as_deref(), Some("id, customer_id, status, Placed At"));
    ui.look(cx, |w, _| assert_eq!(w.find("inspector-copy-names").label(), Some("Copied all names")));
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    ui.look(cx, |w, _| assert_eq!(w.find("inspector-copy-names").label(), Some("Copy all column names")));

    // A row's actions show while it is hovered.
    let row = ElementId::Name("inspector-col-status".into());
    let copy = ElementId::Name("inspector-copy-name-status".into());
    ui.act(cx, |w, cx| w.hover(row.clone(), cx));
    ui.click(cx, copy);
    assert_eq!(ui.clipboard(cx).as_deref(), Some("status"));

    // Insert at cursor: into the front tab's editor, which gets the keys back.
    let placed = ElementId::Name("inspector-col-Placed At".into());
    ui.act(cx, |w, cx| w.hover(placed, cx));
    ui.click(cx, ElementId::Name("inspector-insert-Placed At".into()));
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), r#""Placed At""#, "quoted as the engine needs");
    ui.look(cx, |w, cx| {
        let focus = gpui_kit::Focusable::focus_handle(tab.read(cx).editor(), cx);
        assert!(focus.is_focused(w), "the editor has the keyboard again");
    });

    // Double-clicking a column inserts it too.
    ui.type_text(cx, ", ");
    let customer_id = ElementId::Name("inspector-col-customer_id".into());
    ui.look(cx, |w, _| assert!(shown(w, customer_id.clone()), "customer_id listed in the query tab"));
    ui.act(cx, |w, cx| w.double_click(ElementId::Name("inspector-col-customer_id".into()), cx));
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), r#""Placed At", customer_id"#);

    // Phase 22 (TT15): in a table tab there is no editor, so no Insert and
    // a double-click does nothing.
    ui.click(cx, "navigate-back");
    assert_eq!(ui.front(cx), table);
    // The table tab in front points the inspector at its table again, which
    // reloads it; with no database, let that load end, then give its
    // details once more.
    ui.settle_connection(cx);
    cx.run_until_parked();
    let inspector = ui.workspace.read_with(cx, |ws, _| ws.inspector().clone());
    ui.act(cx, move |_, cx| inspector.update(cx, |i, cx| i.show_loaded(id, orders_details(), cx)));
    ui.act(cx, |w, cx| w.hover(ElementId::Name("inspector-col-status".into()), cx));
    ui.look(cx, |w, _| assert!(!shown(w, "inspector-insert-status"), "no Insert in a table tab"));
    ui.look(cx, |w, _| assert!(shown(w, customer_id.clone()), "customer_id listed in the table tab"));
    ui.act(cx, |w, cx| w.double_click(ElementId::Name("inspector-col-customer_id".into()), cx));
    assert_eq!(table.read_with(cx, |t, cx| t.sql(cx)), "", "nothing reaches a table tab");
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), r#""Placed At", customer_id"#, "nor the query tab behind it");
}

#[gpui_kit::test]
fn many_table_tabs_share_the_row_with_middle_shortened_labels(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let names = [
        "nfs_acquirer_fm_dispute_txn",
        "nfs_adjustment_report_idf",
        "nfs_cbk_acceptance_log",
        "nfs_daily_settlement_summary",
        "nfs_fm_blocked_amount_ledger",
        "nfs_pre_arbitration_acceptance",
    ];
    for name in names {
        ui.open_table(cx, "nfs", name);
    }
    let front = ui.open_table(cx, "nfs", names[0]);
    assert_eq!(ui.title(cx, &front), names[0]);
    ui.look(cx, |w, _| {
        // Each tab is labelled with its whole name and its schema for
        // assistive technology (its tooltip shows it too); the row fits
        // them all.
        let front_width = visible_label(w, &format!("{} in nfs", names[0])).bounds().size.width;
        let window_width = gpui_kit::px(1440.);
        for name in &names[1..] {
            let tab = visible_label(w, &format!("{name} in nfs")).bounds();
            assert!(tab.right() <= window_width, "{name} is not pushed out of the row");
            assert!(tab.size.width < front_width, "{name} gives way to the tab in front");
            assert!(tab.size.width >= gpui_kit::px(90.), "{name} keeps a usable width: {:?}", tab.size.width);
        }
    });
}

// ---------------------------------------------------------------------------
// Phase 2: tab switching
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn bracket_shortcuts_step_through_query_tabs_and_wrap(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let first = ui.front(cx);
    ui.click(cx, "new-tab");
    ui.click(cx, "new-tab");
    let tabs = ui.tabs(cx);
    assert_eq!(tabs.len(), 3);
    assert_eq!(ui.front(cx), tabs[2]);
    // From the editor too: the switch wins over the editor's own keys.
    ui.press(cx, "secondary-shift-]");
    assert_eq!(ui.front(cx), first, "wraps from the last to the first");
    ui.press(cx, "secondary-shift-[");
    assert_eq!(ui.front(cx), tabs[2], "wraps from the first to the last");
    ui.press(cx, "secondary-shift-[");
    assert_eq!(ui.front(cx), tabs[1]);
}

#[gpui_kit::test]
fn bracket_shortcuts_step_through_connection_tabs_and_wrap(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let first = profile().id;
    let mut other = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
    other.name = "second (test)".into();
    other.host = "127.0.0.1".into();
    other.port = 1;
    let second = other.id;
    ui.act(cx, |_, cx| {
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(other, cx));
    });
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&jnana_ui::intent::Intent::OpenConnection(second), window, cx)));
    let front = |cx: &mut TestAppContext| ui.workspace.read_with(cx, |ws, _| ws.front_connection());
    assert_eq!(front(cx), Some(second));
    // ⌃⌘] and ⌃⌘[ (Ctrl+Alt off macOS); ⌘] ⌘[ are Back and Forward now.
    let keys = jnana_ui::actions::CONNECTION_KEYS;
    ui.press(cx, &format!("{keys}-]"));
    assert_eq!(front(cx), Some(first), "wraps from the last to the first");
    ui.press(cx, &format!("{keys}-["));
    assert_eq!(front(cx), Some(second), "wraps from the first to the last");
    // Leave the shared settings as they were for the other tests.
    ui.act(cx, |_, cx| {
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.delete(second, cx));
    });
}

#[gpui_kit::test]
fn only_the_selected_tab_has_the_active_line(cx: &mut TestAppContext) {
    // Canvas 6.15 A: one line, under the selected tab, whatever its kind.
    let ui = boot(cx);
    // The documents strip only: the connection strip has its own (6.16).
    let strip = gpui_kit::ElementId::Name("connection-strip".into());
    let lines = |ui: &Ui, cx: &mut TestAppContext| {
        ui.look(cx, |w, _| {
            w.find_all(jnana_ui::ACTIVE_TAB_LINE_ID)
                .iter()
                .filter(|e| e.visible() && !e.path().contains(&strip))
                .count()
        })
    };
    assert_eq!(lines(&ui, cx), 1, "the query tab in front has it");
    ui.press(cx, "secondary-t");
    assert_eq!(lines(&ui, cx), 1, "a new tab takes it");
    ui.press(cx, "ctrl-`");
    assert!(ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).is_some());
    assert_eq!(lines(&ui, cx), 1, "a terminal in front has it, and no query tab");
}

#[gpui_kit::test]
fn shift_brackets_and_back_step_through_terminal_tabs_too(cx: &mut TestAppContext) {
    // The owner's report: ⌘⇧[ / ⌘⇧] skipped terminal tabs and, from a
    // terminal, started again at the first tab.
    let ui = boot(cx);
    let queries = ui.tabs(cx);
    let (first, last) = (queries[0].clone(), queries.last().unwrap().clone());
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("⌃` brings a terminal in front");
    let front_terminal = |cx: &mut TestAppContext| ui.workspace.read_with(cx, |ws, _| ws.front_terminal());
    // The terminal is last in the strip: ⌘⇧] from it wraps to the first tab.
    ui.press(cx, "secondary-shift-]");
    assert_eq!(front_terminal(cx), None, "a query tab is in front");
    assert_eq!(ui.front(cx), first, "from the terminal's place, wrapping");
    // ⌘⇧[ from the first tab wraps to the terminal.
    ui.press(cx, "secondary-shift-[");
    assert_eq!(front_terminal(cx), Some(terminal.clone()), "the terminal is one of the stops");
    // And on from the terminal, not from a stale query position.
    ui.press(cx, "secondary-shift-[");
    assert_eq!(front_terminal(cx), None);
    assert_eq!(ui.front(cx), last, "the tab before the terminal");
    // Back returns to the terminal (back/forward visit terminals too).
    ui.press(cx, if cfg!(target_os = "macos") { "ctrl--" } else { "alt-left" });
    assert_eq!(front_terminal(cx), Some(terminal), "Back returns to the terminal");
    // ⌘[ / ⌘] reach the workspace from a terminal's prompt.
    ui.press(cx, "secondary-]");
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()), Some(profile().id), "one connection: stays");
}

// ---------------------------------------------------------------------------
// Phase 2: sidebar rail, scripts in the workspace
// ---------------------------------------------------------------------------

/// A fresh folder for one test's script files.
fn scratch_dir() -> std::path::PathBuf {
    let dir = config_dir().join(format!("scripts-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[gpui_kit::test]
fn the_rail_switches_views_and_the_active_one_hides_the_sidebar(cx: &mut TestAppContext) {
    use jnana::workspace::SidebarView;
    let ui = boot(cx);
    let view = |cx: &mut TestAppContext| ui.workspace.read_with(cx, |ws, _| (ws.sidebar_view(), ws.is_sidebar_visible()));
    assert_eq!(view(cx), (SidebarView::Database, true));
    ui.look(cx, |w, _| {
        assert_eq!(w.find("explorer-name").label(), Some("Database"));
        let rail = w.find("sidebar-rail").bounds();
        // Phase 21: 36px rail buttons in a 44px rail.
        assert_eq!(rail.size.width, gpui_kit::px(44.), "the rail is 44px wide");
    });

    ui.click(cx, "rail-scripts");
    assert_eq!(view(cx), (SidebarView::Scripts, true));
    ui.look(cx, |w, _| {
        assert!(!shown(w, "explorer-name"), "the Scripts view draws its own PanelBar");
        assert_eq!(w.find("scripts-name").label(), Some("Scripts"));
        assert!(shown(w, "scripts-add-folder"));
        assert!(shown(w, "scripts-filter"));
    });
    // The active view's icon again hides the sidebar; the rail stays.
    ui.click(cx, "rail-scripts");
    assert_eq!(view(cx), (SidebarView::Scripts, false));
    ui.look(cx, |w, _| assert!(shown(w, "sidebar-rail")));
    // ⌘⇧D shows the Database view, and the sidebar with it.
    ui.press(cx, "secondary-shift-d");
    assert_eq!(view(cx), (SidebarView::Database, true));
    ui.press(cx, "secondary-shift-e");
    assert_eq!(view(cx), (SidebarView::Scripts, true));
}

/// About Jnana stands at the rail's foot, its mark whole; the views start at
/// the top, and stand at the same places with the panel open or closed.
#[gpui_kit::test]
fn about_jnana_is_at_the_foot_of_the_rail(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.look(cx, |w, _| {
        let (rail, about, connections) = (w.find("sidebar-rail").bounds(), w.find("brand-mark").bounds(), w.find("rail-connections").bounds());
        assert_eq!(w.find("brand-mark").label(), Some("About Jnana"));
        let gap = gpui_kit::px(12.);
        assert!(about.bottom() <= rail.bottom() && about.bottom() > rail.bottom() - gap, "the mark is at the foot: {about:?} {rail:?}");
        assert!(connections.top() >= rail.top() && connections.top() < rail.top() + gap, "the views start at the top: {connections:?}");
        assert_eq!(w.find("brand-mark-glyph").bounds().size.height, gpui_kit::px(28.));
        for edge in ["brand-mark-glyph-left-edge", "brand-mark-glyph-right-edge"] {
            assert!(w.find(edge).visible(), "the mark's sides are cut off");
        }
        // At rest: the two still layers, not the travelling drawing.
        for layer in ["brand-mark-glyph-ink", "brand-mark-glyph-lit"] {
            assert!(w.find(layer).visible(), "{layer}");
        }
    });
    let icons = |ui: &Ui, cx: &mut TestAppContext| {
        ui.look(cx, |w, _| ["rail-connections", "rail-database", "rail-scripts", "brand-mark"].map(|id| w.find(id).bounds()))
    };
    let open = icons(&ui, cx);
    assert!(open[0].bottom() <= open[1].top() && open[1].bottom() <= open[2].top() && open[2].bottom() <= open[3].top(), "Connections, Database, Scripts, Jnana: {open:?}");
    ui.press(cx, "secondary-b");
    assert_eq!(icons(&ui, cx), open, "closing the panel adds and moves nothing");
}

/// Whether the rail's mark moves, as the screen says it: its name, and the
/// two still layers it is drawn from at rest.
fn rail_mark(ui: &Ui, cx: &mut TestAppContext) -> (String, bool) {
    cx.run_until_parked();
    ui.look(cx, |w, _| (w.find("brand-mark").label().unwrap_or_default().to_string(), shown(w, "brand-mark-glyph-ink")))
}

const AT_REST: (&str, bool) = ("About Jnana", true);
const MOVING: (&str, bool) = ("About Jnana: a query is running", false);
/// Nothing runs any more; the mark finishes its turn.
const ENDING: (&str, bool) = ("About Jnana", false);

/// Lets the mark's turn come to its end.
fn turn_over(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(jnana_ui::LOADING_TURN);
    cx.run_until_parked();
}

fn is(found: (String, bool), want: (&str, bool)) -> bool {
    (found.0.as_str(), found.1) == want
}

/// The rail's mark moves while any tab's statement is at the server, in
/// front or not, and rests when it ends. A tab that waits (for the user, or
/// for a connection) has sent nothing, so the mark rests.
#[gpui_kit::test]
fn the_rail_mark_moves_while_a_query_is_in_flight(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let tab = ui.front(cx);
    assert!(is(rail_mark(&ui, cx), AT_REST));
    let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
    tab.update(cx, |t, cx| t.simulate_running(handle, false, cx));
    assert!(is(rail_mark(&ui, cx), MOVING), "{:?}", rail_mark(&ui, cx));
    // Out of sight, behind a new tab, it still counts, and so does its end.
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.new_tab(window, cx)));
    assert!(is(rail_mark(&ui, cx), MOVING), "a background tab");
    turn_over(cx);
    assert!(is(rail_mark(&ui, cx), MOVING), "a long query, another turn");
    tab.update(cx, |t, cx| t.leave_run(cx));
    assert!(is(rail_mark(&ui, cx), ENDING), "{:?}", rail_mark(&ui, cx));
    turn_over(cx);
    assert!(is(rail_mark(&ui, cx), AT_REST), "{:?}", rail_mark(&ui, cx));

    tab.update(cx, |t, cx| t.set_between_statements_for_test(None, cx));
    assert!(is(rail_mark(&ui, cx), AT_REST), "a file waiting on your answer");
    let waiting = ui.front(cx);
    waiting.update(cx, |t, cx| t.simulate_waiting(profile().id, None, cx));
    assert!(is(rail_mark(&ui, cx), AT_REST), "waiting for a free connection");
}

/// A terminal statement moves it too, until the terminal is closed or its
/// statement is cancelled.
#[gpui_kit::test]
fn the_rail_mark_moves_for_a_terminal_statement(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    // A server that never answers.
    ui.act(cx, |_, cx| terminal.update(cx, |t, _| t.simulate(std::rc::Rc::new(|_| None))));
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.focus_prompt(window, cx)));
    assert!(is(rail_mark(&ui, cx), AT_REST));
    ui.type_text(cx, "select 1;");
    ui.press(cx, "enter");
    assert!(is(rail_mark(&ui, cx), MOVING), "{:?}", rail_mark(&ui, cx));
    ui.press(cx, "ctrl-c");
    assert!(is(rail_mark(&ui, cx), ENDING), "{:?}", rail_mark(&ui, cx));
    turn_over(cx);
    assert!(is(rail_mark(&ui, cx), AT_REST), "{:?}", rail_mark(&ui, cx));
}

/// A query over in milliseconds still sends the mark round once; one that
/// starts during that turn gets the next.
#[gpui_kit::test]
fn a_quick_query_gives_the_rail_mark_a_whole_turn(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    turn_over(cx);
    let tab = ui.front(cx);
    let quick = |cx: &mut TestAppContext| {
        let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        tab.update(cx, |t, cx| t.simulate_running(handle, false, cx));
        tab.update(cx, |t, cx| t.leave_run(cx));
    };
    assert!(is(rail_mark(&ui, cx), AT_REST));
    quick(cx);
    assert!(is(rail_mark(&ui, cx), ENDING), "over, and still turning");
    cx.executor().advance_clock(jnana_ui::LOADING_TURN / 2);
    quick(cx);
    turn_over(cx);
    assert!(is(rail_mark(&ui, cx), ENDING), "the second query's turn");
    turn_over(cx);
    assert!(is(rail_mark(&ui, cx), AT_REST), "{:?}", rail_mark(&ui, cx));
}

/// With reduced motion the mark stays still and its name says a query runs.
#[gpui_kit::test]
fn with_reduced_motion_the_rail_mark_holds_still(cx: &mut TestAppContext) {
    let ui = boot(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    ui.settle_connection(cx);
    let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
    ui.front(cx).update(cx, |t, cx| t.simulate_running(handle, false, cx));
    assert!(is(rail_mark(&ui, cx), ("About Jnana: a query is running", true)), "{:?}", rail_mark(&ui, cx));
}

#[gpui_kit::test]
fn opening_a_script_twice_brings_its_tab_forward(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let dir = scratch_dir();
    let path = dir.join("daily.sql");
    std::fs::write(&path, "SELECT 1;").unwrap();
    let id = profile().id;
    let ws = ui.workspace.clone();
    let open = {
        let path = path.clone();
        move |ui: &Ui, cx: &mut TestAppContext| {
            let (ws, path) = (ws.clone(), path.clone());
            ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&jnana_ui::intent::Intent::OpenFile { path: path.to_path_buf(), connection: Some(id) }, window, cx)));
        }
    };
    open(&ui, cx);
    let tab = ui.front(cx);
    assert_eq!(ui.title(cx, &tab), "daily.sql");
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), "SELECT 1;");
    ui.look(cx, |w, _| assert_eq!(w.find("path-file").label(), Some("daily.sql")));
    ui.click(cx, "new-tab");
    let count = ui.tabs(cx).len();
    open(&ui, cx);
    assert_eq!(ui.front(cx), tab, "the tab already showing it comes forward");
    assert_eq!(ui.tabs(cx).len(), count, "no second tab");
}

#[gpui_kit::test]
fn save_all_saves_only_the_front_connections_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let dir = scratch_dir();
    let (mine, theirs) = (dir.join("mine.sql"), dir.join("theirs.sql"));
    std::fs::write(&mine, "SELECT 1;").unwrap();
    std::fs::write(&theirs, "SELECT 2;").unwrap();
    let first = profile().id;
    let mut other = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
    other.name = "other (save all)".into();
    other.host = "127.0.0.1".into();
    other.port = 1;
    let second = other.id;
    ui.act(cx, |_, cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(other, cx)));

    let open = |ui: &Ui, cx: &mut TestAppContext, conn, path: &std::path::Path| {
        let (ws, path) = (ui.workspace.clone(), path.to_path_buf());
        ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&jnana_ui::intent::Intent::OpenFile { path: path.to_path_buf(), connection: Some(conn) }, window, cx)));
        ui.front(cx)
    };
    let theirs_tab = open(&ui, cx, second, &theirs);
    ui.act(cx, |window, cx| theirs_tab.update(cx, |t, cx| t.insert_at_cursor("-- edited\n", window, cx)));
    let mine_tab = open(&ui, cx, first, &mine);
    ui.act(cx, |window, cx| mine_tab.update(cx, |t, cx| t.insert_at_cursor("-- edited\n", window, cx)));
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()), Some(first));

    ui.press(cx, "secondary-alt-s");
    assert!(std::fs::read_to_string(&mine).unwrap().contains("-- edited"), "the front connection's tab is saved");
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "SELECT 2;", "another connection's tab is left alone");
    ui.look(cx, |w, _| {
        assert_eq!(w.find("save-status").label(), Some(format!("Saved 1 file in {PROFILE_NAME}").as_str()));
    });
    // The message goes after a few seconds.
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    ui.look(cx, |w, _| assert!(!shown(w, "save-status")));

    ui.act(cx, |_, cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.delete(second, cx)));
}

#[gpui_kit::test]
fn closing_a_never_saved_tab_asks_only_in_ask_mode(cx: &mut TestAppContext) {
    use jnana::scripts::{SaveNewMode, set_save_new_mode};
    let ui = boot(cx);
    // The default mode never asks: the script saves itself.
    ui.click(cx, "new-tab");
    ui.type_text(cx, "SELECT 1");
    let count = ui.tabs(cx).len();
    ui.press(cx, "secondary-w");
    assert_eq!(ui.tabs(cx).len(), count - 1);

    ui.act(cx, |_, cx| set_save_new_mode(SaveNewMode::Ask, cx));
    // An empty tab closes without asking.
    ui.click(cx, "new-tab");
    let count = ui.tabs(cx).len();
    ui.press(cx, "secondary-w");
    assert_eq!(ui.tabs(cx).len(), count - 1);

    ui.click(cx, "new-tab");
    let tab = ui.front(cx);
    ui.type_text(cx, "SELECT 2");
    ui.press(cx, "secondary-w");
    ui.look(cx, |w, _| {
        for (id, label) in [("unsaved-dont-save", "Don’t save"), ("unsaved-cancel", "Cancel"), ("unsaved-save", "Save")] {
            assert_eq!(w.find(id).label(), Some(label));
        }
    });
    ui.click(cx, "unsaved-cancel");
    assert_eq!(ui.front(cx), tab, "Cancel keeps the tab");
    let dot = ElementId::Name(format!("unsaved-tab-{}", tab.entity_id()).into());
    ui.look(cx, |w, _| assert!(shown(w, dot), "a never-saved tab with text carries the unsaved dot"));
    ui.press(cx, "secondary-w");
    ui.click(cx, "unsaved-dont-save");
    assert!(!ui.tabs(cx).contains(&tab), "Don’t save closes it");
}

#[gpui_kit::test]
fn palette_finds_scripts_and_the_new_commands(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let root = scratch_dir();
    ui.act(cx, |_, cx| jnana::scripts::set_jnana_root(root.clone(), cx));
    let folder = ui.workspace.read_with(cx, |_, cx| jnana::scripts::jnana_folder(profile().id, cx));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("chargebacks_daily.sql"), "SELECT 1;").unwrap();
    ui.press(cx, "secondary-k");
    ui.type_text(cx, "chargebacks");
    ui.look(cx, |w, _| assert!(has_visible_label(w, "chargebacks_daily.sql")));
    ui.press(cx, "enter");
    let front = ui.front(cx);
    assert_eq!(ui.title(cx, &front), "chargebacks_daily.sql");

    ui.press(cx, "secondary-k");
    ui.type_text(cx, "save all");
    ui.look(cx, |w, _| assert!(has_visible_label(w, &format!("Save all in {PROFILE_NAME}"))));
}

#[gpui_kit::test]
fn preferences_scripts_sets_where_new_scripts_are_saved(cx: &mut TestAppContext) {
    use jnana::scripts::{SaveNewMode, save_new_mode};
    let ui = boot(cx);
    ui.press(cx, "secondary-,");
    ui.click(cx, "pref-Scripts");
    ui.look(cx, |w, _| {
        assert_eq!(w.find("save-new-jnana").checked(), Some(true), "the Jnana folder by default");
        assert_eq!(w.find("save-new-ask").checked(), Some(false));
    });
    ui.click(cx, "save-new-ask");
    assert_eq!(ui.workspace.read_with(cx, |_, cx| save_new_mode(cx)), SaveNewMode::Ask);
    ui.look(cx, |w, _| assert_eq!(w.find("save-new-ask").checked(), Some(true)));
    ui.click(cx, "save-new-jnana");
    assert_eq!(ui.workspace.read_with(cx, |_, cx| save_new_mode(cx)), SaveNewMode::JnanaFolder);
}

#[gpui_kit::test]
fn scripts_view_without_a_connection_says_how_to_get_one(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.disconnect(cx, id);
    ui.press(cx, "secondary-shift-e");
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Open a connection to see its scripts")));
}

#[gpui_kit::test]
fn tabs_follow_a_rename_and_keep_their_text_when_trashed(cx: &mut TestAppContext) {
    use jnana::scripts::ScriptsViewEvent;
    let ui = boot(cx);
    let dir = scratch_dir();
    let (old_dir, new_dir) = (dir.join("recon"), dir.join("reconcile"));
    std::fs::create_dir_all(&old_dir).unwrap();
    let path = old_dir.join("daily.sql");
    std::fs::write(&path, "SELECT 1;").unwrap();
    let id = profile().id;
    let (ws, open) = (ui.workspace.clone(), path.clone());
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&jnana_ui::intent::Intent::OpenFile { path: open.to_path_buf(), connection: Some(id) }, window, cx)));
    let tab = ui.front(cx);
    let file = |cx: &mut TestAppContext| tab.read_with(cx, |t, _| t.file_path().map(|p| p.to_path_buf()));
    assert_eq!(file(cx), Some(path.clone()));

    // A folder renamed in the Scripts view: the file under it follows.
    std::fs::rename(&old_dir, &new_dir).unwrap();
    let view = ui.workspace.read_with(cx, |ws, _| ws.scripts_view().clone());
    let (from, to) = (old_dir.clone(), new_dir.clone());
    ui.act(cx, move |_, cx| view.update(cx, |_, cx| cx.emit(ScriptsViewEvent::Renamed { from, to })));
    let moved = new_dir.join("daily.sql");
    assert_eq!(file(cx), Some(moved.clone()));

    // Moved to the Trash: the tab stays, with its text, and no file.
    let view = ui.workspace.read_with(cx, |ws, _| ws.scripts_view().clone());
    ui.act(cx, move |_, cx| view.update(cx, |_, cx| cx.emit(ScriptsViewEvent::Trashed(moved))));
    assert_eq!(file(cx), None);
    assert!(ui.tabs(cx).contains(&tab));
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), "SELECT 1;");
}

// ---------------------------------------------------------------------------
// Scripts: renames and first saves stay in step with the Scripts tree
// ---------------------------------------------------------------------------

/// The Scripts tree's row for the script at `path`.
fn script_row(path: &std::path::Path) -> ElementId {
    ElementId::Name(format!("scripts-row-f\u{1f}{}", path.display()).into())
}

/// The script or folder selected in the Scripts tree.
fn tree_selection(ui: &Ui, cx: &mut TestAppContext) -> Option<std::path::PathBuf> {
    ui.workspace.read_with(cx, |ws, cx| ws.scripts_view().read(cx).selected_path(cx))
}

/// The test connection's Jnana folder, created, with the Scripts view showing.
fn jnana_folder_shown(ui: &Ui, cx: &mut TestAppContext) -> std::path::PathBuf {
    let folder = ui.workspace.read_with(cx, |_, cx| jnana::scripts::jnana_folder(profile().id, cx));
    std::fs::create_dir_all(&folder).unwrap();
    ui.press(cx, "secondary-shift-e");
    ui.act(cx, |_, cx| jnana::scripts::refresh(profile().id, cx));
    folder
}

#[gpui_kit::test]
fn renaming_a_script_in_the_tree_with_enter_renames_its_tab_and_row(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let folder = jnana_folder_shown(&ui, cx);
    let (from, to) = (folder.join("daily.sql"), folder.join("weekly.sql"));
    std::fs::write(&from, "SELECT 1;").unwrap();
    ui.act(cx, |_, cx| jnana::scripts::refresh(profile().id, cx));
    ui.look(cx, |w, _| assert!(shown(w, script_row(&from)), "the tree lists daily.sql"));

    // A click opens it; the row's menu renames it.
    ui.click(cx, script_row(&from));
    let tab = ui.front(cx);
    assert_eq!(ui.title(cx, &tab), "daily.sql");
    let row = script_row(&from);
    ui.act(cx, move |w, cx| w.right_click(row, cx));
    // The library's menu row: named by its value, not a label.
    ui.look(cx, |w, _| assert_eq!(w.find("scripts-menu-rename").value(), Some("Rename…")));
    ui.click(cx, "scripts-menu-rename");
    ui.look(cx, |w, _| assert!(shown(w, "scripts-name-ok"), "Rename asks for the name"));
    ui.type_text(cx, "weekly");
    ui.press(cx, "enter");

    assert!(to.is_file() && !from.exists(), "Enter renames the file");
    assert_eq!(tab.read_with(cx, |t, _| t.file_path().map(|p| p.to_path_buf())), Some(to.clone()));
    assert_eq!(ui.title(cx, &tab), "weekly.sql");
    ui.look(cx, |w, _| {
        assert!(!shown(w, "scripts-name-ok"), "the dialog closes");
        assert!(shown(w, script_row(&to)), "the tree shows the new name");
        assert!(!shown(w, script_row(&from)), "and not the old one");
    });
    assert_eq!(tree_selection(&ui, cx), Some(to), "the renamed script stays selected");
}

#[gpui_kit::test]
fn renaming_a_script_tab_renames_its_file_and_tree_row(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let folder = jnana_folder_shown(&ui, cx);
    let (from, to) = (folder.join("daily.sql"), folder.join("Orders report.sql"));
    std::fs::write(&from, "SELECT 1;").unwrap();
    ui.act(cx, |_, cx| jnana::scripts::refresh(profile().id, cx));
    let (ws, open) = (ui.workspace.clone(), from.clone());
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&jnana_ui::intent::Intent::OpenFile { path: open.to_path_buf(), connection: Some(profile().id) }, window, cx)));
    let tab = ui.front(cx);
    ui.look(cx, |w, _| assert!(shown(w, script_row(&from))));

    ui.press(cx, "f2");
    ui.look(cx, |w, _| assert!(shown(w, "rename-ok"), "F2 asks for the name"));
    ui.type_text(cx, "Orders report");
    ui.press(cx, "enter");

    assert!(to.is_file() && !from.exists(), "the tab's file is renamed");
    assert_eq!(std::fs::read_to_string(&to).unwrap(), "SELECT 1;");
    assert_eq!(tab.read_with(cx, |t, _| t.file_path().map(|p| p.to_path_buf())), Some(to.clone()));
    assert_eq!(ui.title(cx, &tab), "Orders report.sql");
    ui.look(cx, |w, _| {
        assert!(!shown(w, "rename-ok"));
        assert!(shown(w, script_row(&to)), "the tree shows the new name");
        assert!(!shown(w, script_row(&from)), "no stale row");
    });
    assert_eq!(tree_selection(&ui, cx), Some(to.clone()), "the front tab's file stays selected");

    // A name that is taken is refused in the dialog, which stays open;
    // nothing moves.
    std::fs::write(folder.join("taken.sql"), "").unwrap();
    ui.press(cx, "f2");
    ui.look(cx, |w, _| assert!(shown(w, "rename-ok"), "F2 asks again"));
    ui.type_text(cx, "taken");
    ui.press(cx, "enter");
    ui.look(cx, |w, _| {
        assert!(shown(w, "rename-ok"), "the dialog stays open");
        assert_eq!(w.find("script-name-error").label(), Some("“taken.sql” already exists in this folder."));
    });
    assert!(to.is_file());
    ui.press(cx, "escape");
}

#[gpui_kit::test]
fn the_first_save_of_a_new_query_confirms_its_name(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let folder = jnana_folder_shown(&ui, cx);
    ui.click(cx, "new-tab");
    let tab = ui.front(cx);
    ui.type_text(cx, "SELECT 1");
    // Typing saved it under the name Jnana gave it.
    let auto = tab.read_with(cx, |t, _| t.file_path().map(|p| p.to_path_buf())).expect("typing creates the script");
    assert_eq!(auto.parent(), Some(folder.as_path()));

    // ⌘S asks for the name, the given one selected.
    ui.press(cx, "secondary-s");
    ui.look(cx, |w, _| assert!(shown(w, "save-name-ok"), "the first ⌘S asks for the name"));
    ui.type_text(cx, "orders today");
    ui.press(cx, "enter");
    let named = folder.join("orders today.sql");
    ui.look(cx, |w, _| {
        assert!(!shown(w, "save-name-ok"), "Enter confirms");
        assert!(shown(w, script_row(&named)), "the tree shows the chosen name");
        assert!(!shown(w, script_row(&auto)), "and not the given one");
    });
    assert!(named.is_file() && !auto.exists());
    assert_eq!(std::fs::read_to_string(&named).unwrap(), "SELECT 1");
    assert_eq!(ui.title(cx, &tab), "orders today.sql");

    // Named once: ⌘S just saves from now on.
    ui.type_text(cx, ";");
    ui.press(cx, "secondary-s");
    ui.look(cx, |w, _| assert!(!shown(w, "save-name-ok"), "a named script saves without asking"));
    assert_eq!(std::fs::read_to_string(&named).unwrap(), "SELECT 1;");
}

#[gpui_kit::test]
fn a_saved_as_script_shows_in_the_tree_at_once(cx: &mut TestAppContext) {
    use jnana::scripts::{SaveNewMode, set_save_new_mode};
    let ui = boot(cx);
    ui.act(cx, |_, cx| set_save_new_mode(SaveNewMode::Ask, cx));
    // The Jnana folder does not exist yet: nothing watches it.
    let folder = ui.workspace.read_with(cx, |_, cx| jnana::scripts::jnana_folder(profile().id, cx));
    ui.press(cx, "secondary-shift-e");
    ui.click(cx, "new-tab");
    let tab = ui.front(cx);
    ui.type_text(cx, "SELECT 2");
    let path = folder.join("report.sql");
    let (save, to) = (tab.clone(), path.clone());
    ui.act(cx, move |_, cx| jnana::scripts::save_tab_as(&save, &to, cx).unwrap());
    assert_eq!(ui.title(cx, &tab), "report.sql");
    ui.look(cx, |w, _| assert!(shown(w, script_row(&path)), "the new script is listed"));
    assert_eq!(tree_selection(&ui, cx), Some(path), "and selected");
}

#[gpui_kit::test]
fn the_cursor_position_shows_only_for_an_editor_tab(cx: &mut TestAppContext) {
    // Module sweep (headless shots): "Ln 1, Col 1" showed on terminals.
    let ui = boot(cx);
    ui.look(cx, |w, _| assert!(shown(w, "status-cursor"), "a query tab in front has its cursor"));
    ui.press(cx, "ctrl-`");
    assert!(ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).is_some());
    ui.look(cx, |w, _| assert!(!shown(w, "status-cursor"), "a terminal has none"));
    ui.press(cx, "secondary-t");
    ui.look(cx, |w, _| assert!(shown(w, "status-cursor"), "back on an editor"));
}

#[gpui_kit::test]
fn every_preferences_section_opens_and_general_switches_persist(cx: &mut TestAppContext) {
    // Module sweep: each section shows its own controls; a General switch
    // changes the preference (and the gate's copy) at once.
    let ui = boot(cx);
    ui.press(cx, "secondary-,");
    ui.look(cx, |w, _| assert!(shown(w, "pref-done"), "⌘, opens Preferences"));
    for (section, control) in [
        ("pref-Results", "show-column-types"),
        ("pref-History", "history-clear"),
        ("pref-Terminal", "terminal-restore-defaults"),
        ("pref-Scripts", "pref-jnana-root-change"),
        ("pref-About", "show-in-folder"),
        ("pref-General", "confirm-dml"),
    ] {
        ui.click(cx, section);
        // History is long: its last control sits below the fold. One scroll
        // over the page (clamped at the end) brings it into view.
        if section == "pref-History" {
            let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-2000.)));
            ui.act(cx, |w, cx| w.scroll("history-runs", delta, cx));
        }
        ui.look(cx, |w, _| assert!(shown(w, control), "{section} shows {control}"));
    }
    let before = cx.update(|cx| AppPrefs::global(cx).is_confirm_unsafe_dml());
    ui.click(cx, "confirm-dml");
    assert_eq!(cx.update(|cx| AppPrefs::global(cx).is_confirm_unsafe_dml()), !before, "the switch flips the preference");
    let internal = cx.update(|cx| AppPrefs::global(cx).is_show_internal());
    ui.click(cx, "show-internal");
    assert_eq!(cx.update(|cx| AppPrefs::global(cx).is_show_internal()), !internal, "and so does Activity's");
    ui.click(cx, "pref-done");
    ui.look(cx, |w, _| assert!(!shown(w, "pref-done"), "Done closes it"));
    ui.press(cx, "secondary-;");
    ui.look(cx, |w, _| assert!(shown(w, "pref-done"), "⌘; opens it too"));
}

/// The Agent page's Activity list follows new entries like a log while the
/// user is at the bottom; scrolled up to read, their place is kept.
#[gpui_kit::test]
fn agent_activity_follows_new_entries_from_the_bottom(cx: &mut TestAppContext) {
    use jnana::agent_steps::{AgentSteps, Entry};
    let ui = boot(cx);
    let id = profile().id;
    let push = |cx: &mut TestAppContext, n: usize, from: usize| {
        cx.update(|cx| {
            let steps = AgentSteps::global(cx);
            steps.update(cx, |s, cx| {
                for i in from..from + n {
                    let entry = Entry {
                        step: Some(i as u32 + 1),
                        by: jnana_terminal::RunBy::Agent,
                        title: format!("select {i}"),
                        reason: format!("Step {i}"),
                        outcome: Some("done".into()),
                        ..Entry::default()
                    };
                    s.push(id, entry, cx);
                }
            });
        });
        cx.run_until_parked();
    };
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| s.set_agent(id, "Claude Code", cx));
    });
    cx.run_until_parked();
    let scroll = ui.workspace.read_with(cx, |ws, _| ws.agent_activity_scroll());
    let at_bottom = |scroll: &gpui_kit::ScrollHandle| (-scroll.offset().y - scroll.max_offset().y).abs() < gpui_kit::px(1.);

    push(cx, 60, 0);
    let view = ui.workspace.read_with(cx, |ws, cx| (ws.shown_sidebar_view(cx), ws.is_sidebar_visible()));
    ui.look(cx, |w, _| assert!(shown(w, "agent-activity"), "an agent's record shows the Agent page (page shown: {}, found: {}/{}, rail: {}, sidebar: {view:?})", shown(w, "agent-page"), w.find_all("agent-page").len(), w.find_all("agent-activity").len(), shown(w, "rail-connections")));
    ui.look(cx, |_, _| ());
    assert!(scroll.max_offset().y > gpui_kit::px(0.), "60 entries overflow the list");
    assert!(at_bottom(&scroll), "first shown: the latest entry is in view");

    // New entries while at the bottom come into view.
    let before = scroll.max_offset().y;
    push(cx, 5, 60);
    ui.look(cx, |_, _| ());
    ui.look(cx, |_, _| ());
    assert!(scroll.max_offset().y > before, "the list grew");
    assert!(at_bottom(&scroll), "at the bottom: follows");

    // Scrolled up to read: the place is kept.
    scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-40.)));
    push(cx, 5, 65);
    ui.look(cx, |_, _| ());
    ui.look(cx, |_, _| ());
    assert_eq!(scroll.offset().y, gpui_kit::px(-40.), "scrolled up: stays put");
}

/// The Agent page's list (canvas phase 20): flat rows by name and state,
/// the filters by click and by ←/→ on the focused list, what the agent was
/// told in the selected row's detail, and a waiting step told nothing yet.
#[gpui_kit::test]
fn agent_list_filters_and_says_what_was_told(cx: &mut TestAppContext) {
    use jnana::agent_steps::{AgentSteps, Entry, Told};
    let ui = boot(cx);
    let id = profile().id;
    let entry = |step: u32, title: &str, reason: &str, name: Option<&str>, outcome: Option<&str>, tag: Option<&str>| Entry {
        step: Some(step),
        by: jnana_terminal::RunBy::Agent,
        title: title.into(),
        reason: reason.into(),
        outcome: outcome.map(str::to_string),
        name: name.map(str::to_string),
        tag: tag.map(str::to_string),
        ..Entry::default()
    };
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| s.set_agent(id, "Claude Code", cx));
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.push(id, entry(1, "Opened Terminal 2", "find the late refunds", None, None, None), cx);
            let told = Told { sub: "Shop answered on the second try.".into(), answer: r#"{"status":"connected","attempts":2}"#.into(), at: chrono::Local::now(), failed: false };
            s.push_told(id, entry(2, "Reconnected Shop", "", None, Some("connected"), None), told, cx);
            s.push(id, entry(3, "select refund_at from refunds", "", Some("Find late refunds"), Some("error"), None), cx);
            s.push(id, entry(4, "insert into archive select 1", "", Some("Archive 2023"), None, Some("waiting")), cx);
        });
    });
    cx.run_until_parked();
    // Drawn, whether or not scrolled into view (the log follows its end).
    // Every accessible name: labels' words, the rows, their states and
    // sentences.
    let labels = |w: &gpui_kit::Window| w.elements().iter().filter_map(|e| e.label().or(e.value()).map(str::to_string)).collect::<Vec<_>>();
    ui.look(cx, |w, _| {
        let all = labels(w);
        // Phase 20: flat rows, no thread heads; a named run says its name.
        assert!(!all.iter().any(|l| l.starts_with("Why: ") || l.starts_with("steps ")), "no thread heads: {all:?}");
        assert_eq!(w.find("agent-entry-2").label(), Some("Find late refunds"), "a named run says its name: {all:?}");
        assert!(all.iter().any(|l| l == "Failed"), "the error says Failed: {all:?}");
        assert!(all.iter().any(|l| l == "Waiting for you"), "the waiting step says so: {all:?}");
        for ix in 0..4 {
            assert!(shown(w, format!("agent-entry-{ix}")), "entry {ix} under All");
            assert!(w.try_find(format!("agent-entry-{ix}-detail")).is_none(), "details start closed");
        }
        // Phase 21b: no filter tabs; a Filter button on the hold line.
        assert!(w.try_find("agent-filter-all").is_none(), "no filter tabs");
        assert!(shown(w, "agent-filter"), "the Filter button");
    });
    // Filter opens a text field; its words keep the steps that match.
    ui.click(cx, "agent-filter");
    ui.type_text(cx, "archive");
    ui.look(cx, |w, _| {
        assert!(shown(w, "agent-entry-3") && !shown(w, "agent-entry-2"), "only what matches: {:?}", labels(w));
        assert!(w.find("agent-entry-3").selected() != Some(true), "filtering selects nothing");
        assert!(shown(w, "agent-filter-count"), "the line's end says how many match");
    });
    // Esc clears and folds it: every step again.
    ui.press(cx, "escape");
    ui.look(cx, |w, _| {
        assert!(shown(w, "agent-entry-0") && shown(w, "agent-entry-2"), "every step again");
        assert!(shown(w, "agent-filter"), "folded back to its button");
    });
    // A row does not open: a click selects it (and goes where it happened).
    ui.click(cx, "agent-entry-3");
    ui.look(cx, |w, _| assert!(w.try_find("agent-entry-3-detail").is_none(), "nothing opens under the row"));
    ui.click(cx, "agent-entry-1");
    ui.look(cx, |w, _| {
        assert_eq!(w.find("agent-entry-1").selected(), Some(true), "selected");
        assert!(w.try_find("agent-entry-1-told").is_none(), "no detail under an entry");
    });
}

/// QA crash (69162a6, 3 of 3): a log with two heads of one agent (its
/// thread, another agent's refusal, its thread again; a presence line
/// between) drew two a11y nodes with one id and panicked. Each head, mark,
/// stamp and fact list now has its own id: the log draws, both heads and
/// both refusals with their marks, same words and all.
#[gpui_kit::test]
fn a_log_with_two_heads_of_one_agent_draws(cx: &mut TestAppContext) {
    use jnana::agent_steps::{AgentSteps, Entry};
    let ui = boot(cx);
    let id = profile().id;
    let step = |step: u32, actor: &str, title: &str, tag: Option<&str>| Entry {
        step: Some(step),
        by: jnana_terminal::RunBy::Agent,
        actor: Some(actor.into()),
        title: title.into(),
        reason: "find the late refunds".into(),
        name: Some("Mark paid".into()),
        outcome: Some("UPDATE 3".into()),
        tag: tag.map(str::to_string),
        queries: vec![("Mark paid".into(), "update orders set paid = true".into())],
        ..Entry::default()
    };
    let refused = || Entry { by: jnana_terminal::RunBy::Agent, actor: Some("Codex".into()), title: "Was refused".into(), outcome: Some("not run: connection busy".into()), ..Entry::default() };
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| s.set_agent(id, "Claude Code", cx));
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.push(id, step(1, "Claude Code", "update orders set paid = true", Some("approved")), cx);
            s.push(id, refused(), cx);
            s.push(id, step(2, "Claude Code", "update orders set paid = true", Some("approved")), cx);
            s.push(id, refused(), cx);
            s.push(id, Entry::presence(jnana_terminal::RunBy::Jnana, None, "Claude Code connected".into(), ""), cx);
            s.push(id, step(3, "Claude Code", "update orders set paid = true", Some("approved")), cx);
        });
    });
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        let labels: Vec<String> = w.elements().iter().filter_map(|e| e.label().or(e.value()).map(str::to_string)).collect();
        // Phase 20: the stamp is in a selected row's detail; the two
        // refusals say Refused, each on its own row.
        assert!(labels.iter().filter(|l| *l == "Refused").count() >= 2, "both refusals: {labels:?}");
        // Drawn, whether or not scrolled into view (the log follows its end).
        for ix in 0..6 {
            assert!(w.try_find(format!("agent-entry-{ix}")).is_some(), "entry {ix} drawn");
        }
        assert!(w.try_find("agent-entry-1-mark").is_none() && w.try_find("agent-entry-3-mark").is_none(), "the agent is implied: no mark on its rows");
    });
}

/// QA crashes 4 and 5 (same duplicate id as 1–3, the same two heads of one
/// agent): (4) the user's "Always allow Claude Code's edits" on the card is
/// a line of theirs between the agent's thread and its approved run, with
/// an async ask still waiting; (5) presence lines (mode on, it connected)
/// then its thread, the user's line, its thread again. Each draws, a head
/// per thread.
#[gpui_kit::test]
fn the_users_lines_between_an_agents_threads_draw(cx: &mut TestAppContext) {
    use jnana::agent_steps::{AgentSteps, Entry};
    let ui = boot(cx);
    let id = profile().id;
    let step = |step: u32, title: &str, tag: Option<&str>, outcome: Option<&str>| Entry {
        step: Some(step),
        by: jnana_terminal::RunBy::Agent,
        actor: Some("Claude Code".into()),
        title: title.into(),
        reason: "test the approval".into(),
        name: Some("Touch three".into()),
        tag: tag.map(str::to_string),
        outcome: outcome.map(str::to_string),
        ..Entry::default()
    };
    let yours = |title: &str| Entry { by: jnana_terminal::RunBy::You, title: title.into(), ..Entry::default() };
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| s.set_agent(id, "Claude Code", cx));
        AgentSteps::global(cx).update(cx, |s, cx| {
            // 5: presence first.
            s.push(id, Entry::presence(jnana_terminal::RunBy::Agent, Some("Claude Code"), "Claude Code stopped".into(), ""), cx);
            s.push(id, Entry::presence(jnana_terminal::RunBy::Agent, Some("Claude Code"), "Claude Code connected".into(), ""), cx);
            s.push(id, step(1, "select count(*) from orders", None, Some("1 row")), cx);
            s.push(id, step(2, "update orders set status = status", None, Some("UPDATE 3")), cx);
            // 4: the user's Always allow, then the approved run and a
            // statement handed over that still waits (17-0: no questions).
            s.push(id, yours("You always allow Claude Code’s edits on Shop"), cx);
            s.push(id, step(3, "update orders set status = status", Some("approved"), Some("UPDATE 3")), cx);
            s.push(id, Entry { outcome: None, ..step(4, "update orders set status = status", Some("waiting"), None) }, cx);
            s.push(id, yours("You always allow Claude Code’s edits on Shop"), cx);
            s.push(id, step(5, "update orders set status = status", Some("approved"), Some("UPDATE 3")), cx);
        });
    });
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        let labels: Vec<String> = w.elements().iter().filter_map(|e| e.label().or(e.value()).map(str::to_string)).collect();
        // The agent is implied on its rows (AgentLine: only the user's and Jnana's lines are marked).
        for ix in 0..9 {
            assert!(w.try_find(format!("agent-entry-{ix}-mark")).is_none(), "no agent mark on row {ix}: {labels:?}");
        }
        assert!(labels.iter().filter(|l| *l == "You").count() >= 2, "the user's lines are marked: {labels:?}");
        assert_eq!(w.find("agent-entry-6").label(), Some("Touch three"), "the waiting hand-over, by its name: {labels:?}");
        assert!(labels.iter().any(|l| l == "Waiting for you"), "it waits: {labels:?}");
        for ix in 0..9 {
            assert!(w.try_find(format!("agent-entry-{ix}")).is_some(), "entry {ix} drawn");
        }
    });
}

/// The Agent page's header and rows (canvas phase 20): the header says the
/// status word, with no step rail and no Stop beside it; selecting a row
/// moves nothing, its Show in Terminal brings the terminal forward; and
/// Release opened from elsewhere (the strip's "Release connection…") puts
/// the focus on Cancel, so Return never releases.
#[cfg(unix)]
#[gpui_kit::test]
fn agent_header_links_stops_picks_and_confirms_release(cx: &mut TestAppContext) {
    use jnana::agent_steps::{AgentState, AgentSteps, Entry};
    let ui = boot(cx);
    let id = profile().id;
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    ui.press(cx, "secondary-t");
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_terminal()), None, "a query tab in front of it");
    let weak = terminal.downgrade();
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| s.set_agent(id, "Claude Code", cx));
        AgentSteps::global(cx).update(cx, |s, cx| {
            let entry = Entry {
                step: Some(1),
                by: jnana_terminal::RunBy::Agent,
                title: "Mark paid".into(),
                reason: "mark the paid ones".into(),
                tab: Some(weak),
                ..Entry::default()
            };
            s.push(id, entry, cx);
            s.set_state(id, AgentState::WaitingOk("Mark paid, in Terminal".into()), cx);
        });
    });
    cx.run_until_parked();

    // Phase 20: the header says "Waiting for you"; no step rail, no Stop
    // beside the status (the strip's Stop statement stays).
    ui.look(cx, |w, _| {
        assert!(shown(w, "agent-status-word"), "its status word");
        assert!(w.try_find("agent-rail").is_none(), "no step rail");
        assert!(!shown(w, "agent-stop-all"), "no Stop in the header");
    });

    // The last statement that ran is selected by default, and clicking the
    // selected row does nothing (a row opens nothing under itself).
    ui.look(cx, |w, _| assert_eq!(w.find("agent-entry-0").selected(), Some(true), "selected by default"));
    ui.click(cx, "agent-entry-0");
    ui.look(cx, |w, _| assert!(w.try_find("agent-entry-0-detail").is_none(), "no detail"));
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_terminal()), None, "clicking the selected row moves nothing");
    let _ = &terminal;

    // Release from elsewhere: Cancel has the focus.
    cx.update(|cx| jnana::agents::hold_for_test("Claude Code", id, cx));
    cx.run_until_parked();
    let ws = ui.workspace.clone();
    ui.act(cx, |window, cx| ws.update(cx, |ws, cx| ws.request_release(id, window, cx)));
    ui.look(cx, |_, _| ());
    ui.look(cx, |w, _| {
        assert!(shown(w, "agent-release-cancel"), "the confirmation is open");
        assert_eq!(w.find("agent-release-cancel").focused(), Some(true), "Cancel has the focus");
    });
}

/// Entry points (canvas agent activity, EntryPoints): "Show agent
/// activity" brings the Agent page back from another view, only while an
/// agent is connected or worked on the connection in front (board AN); a
/// block's label opens the page
/// with its step selected and its exact answer open.
#[gpui_kit::test]
fn show_agent_activity_and_a_block_label_open_the_agent_page(cx: &mut TestAppContext) {
    use jnana::agent_steps::{AgentSteps, Entry, Told};
    use jnana::workspace::{ShellCommand, SidebarView};
    let ui = boot(cx);
    let id = profile().id;
    let run = |ui: &Ui, cx: &mut TestAppContext| ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(ShellCommand::ShowAgentActivity, window, cx)));
    ui.press(cx, "secondary-shift-d");
    run(&ui, cx);
    // Board AG (AGL5, AGL10): it always opens, its empty state before any
    // agent connected; the rail's icon is always there.
    assert_eq!(ui.workspace.read_with(cx, |ws, cx| ws.shown_sidebar_view(cx)), SidebarView::Agent, "always opens");
    ui.look(cx, |w, _| {
        assert!(shown(w, "rail-agent"));
        assert!(w.elements().iter().any(|e| e.label() == Some("No agent has connected yet")), "the empty state");
    });
    ui.press(cx, "secondary-shift-d");
    assert_eq!(ui.workspace.read_with(cx, |ws, cx| ws.shown_sidebar_view(cx)), SidebarView::Database);
    ui.look(cx, |w, _| assert!(shown(w, "rail-agent"), "the icon stays with no agent"));
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.set_agent(id, "Claude Code", cx);
            let told = Told { sub: String::new(), answer: r#"{"status":"done"}"#.into(), at: chrono::Local::now(), failed: false };
            s.push_told(id, Entry { step: Some(1), by: jnana_terminal::RunBy::Agent, title: "Opened Terminal 2".into(), ..Entry::default() }, told, cx);
        });
    });
    ui.press(cx, "secondary-shift-d");
    assert_eq!(ui.workspace.read_with(cx, |ws, cx| ws.shown_sidebar_view(cx)), SidebarView::Database);
    run(&ui, cx);
    assert_eq!(ui.workspace.read_with(cx, |ws, cx| ws.shown_sidebar_view(cx)), SidebarView::Agent, "the command brings the page back");
    ui.press(cx, "secondary-shift-d");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.show_agent_step_answer(id, 1, window, cx)));
    assert_eq!(ui.workspace.read_with(cx, |ws, cx| ws.shown_sidebar_view(cx)), SidebarView::Agent);
    ui.look(cx, |w, _| {
        assert_eq!(w.find("agent-entry-0").selected(), Some(true), "its step selected");
        assert!(w.try_find("agent-entry-0-told").is_none(), "nothing opens under a row");
    });
}

/// With a query tab in front, a file run updates its one Activity entry in
/// place (its statements, then its outcome): the list still follows while
/// the user is at the bottom, and keeps their place when scrolled up.
#[gpui_kit::test]
fn agent_activity_follows_a_file_run_with_a_query_tab_in_front(cx: &mut TestAppContext) {
    use jnana::agent_steps::{AgentSteps, Entry};
    let ui = boot(cx);
    let id = profile().id;
    ui.press(cx, "secondary-t");
    let tab = ui.front(cx);
    assert!(tab.read_with(cx, |t, _| !t.is_table_tab()), "a query tab is in front");
    let entry = |i: usize, file: Option<gpui_kit::WeakEntity<jnana_query::QueryTab>>| Entry {
        step: Some(i as u32 + 1),
        by: jnana_terminal::RunBy::Agent,
        title: format!("Ran file {i}"),
        reason: format!("Step {i}"),
        file,
        ..Entry::default()
    };
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| s.set_agent(id, "Claude Code", cx));
    });
    let weak = tab.downgrade();
    let last = cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            let mut ix = 0;
            for i in 0..40 {
                ix = s.push(id, entry(i, Some(weak.clone())), cx);
            }
            ix
        })
    });
    cx.run_until_parked();
    let scroll = ui.workspace.read_with(cx, |ws, _| ws.agent_activity_scroll());
    let at_bottom = |scroll: &gpui_kit::ScrollHandle| (-scroll.offset().y - scroll.max_offset().y).abs() < gpui_kit::px(1.);
    let view = ui.workspace.read_with(cx, |ws, cx| (ws.shown_sidebar_view(cx), ws.is_sidebar_visible()));
    ui.look(cx, |w, _| assert!(shown(w, "agent-activity"), "the Agent page shows beside the query tab (page shown: {}, found: {}/{}, rail: {}, sidebar: {view:?})", shown(w, "agent-page"), w.find_all("agent-page").len(), w.find_all("agent-activity").len(), shown(w, "rail-connections")));
    ui.look(cx, |_, _| ());
    assert!(at_bottom(&scroll), "first shown: the latest entry is in view");

    // The file run lists its statements and ends on its one entry (phase
    // 20: a row stays at most two lines; its queries are in its detail, so
    // the row doesn't grow: the list stays at the bottom).
    let grow = |cx: &mut TestAppContext, from: usize| {
        cx.update(|cx| {
            AgentSteps::global(cx).update(cx, |s, cx| {
                s.update(
                    id,
                    last,
                    |e| {
                        for q in from..from + 6 {
                            e.queries.push((format!("q{q}"), format!("SELECT {q}")));
                        }
                        e.outcome = Some("done".into());
                    },
                    cx,
                )
            })
        });
        cx.run_until_parked();
    };
    grow(cx, 0);
    ui.look(cx, |_, _| ());
    ui.look(cx, |_, _| ());
    assert!(at_bottom(&scroll), "at the bottom: follows the file run");

    // Scrolled up to read: the place is kept.
    scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-40.)));
    grow(cx, 6);
    ui.look(cx, |_, _| ());
    ui.look(cx, |_, _| ());
    assert_eq!(scroll.offset().y, gpui_kit::px(-40.), "scrolled up: stays put");
}
