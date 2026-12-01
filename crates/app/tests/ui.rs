//! Headless UI integration tests for v2 phase 1 and the Raw view / Copy: the
//! real `Workspace` in a test window, driven by clicks, keys and menus.
//! No display and no database: see `common` for the fixtures.
//!
//! Run: `cargo test -p jnana --test ui` (the whole workspace:
//! `cargo test --workspace --all-targets`).

mod common;

use std::time::Duration;

use common::*;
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
    ui.click_label(cx, "Messages");
    tab.read_with(cx, |t, _| {
        assert!(!t.is_output_hidden());
        assert_eq!(t.output_kind(), OutputKind::Messages);
    });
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
fn inspector_toggles_with_the_shortcut_the_button_and_its_close(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let visible = |cx: &mut TestAppContext| ui.workspace.read_with(cx, |ws, _| ws.is_inspector_visible());
    assert!(!visible(cx));
    ui.look(cx, |w, _| {
        assert!(!shown(w, "inspector-close"));
        assert!(!pressed(&w.find("toggle-details")));
    });

    ui.press(cx, "secondary-i");
    assert!(visible(cx));
    ui.look(cx, |w, _| {
        assert!(shown(w, "inspector-close"));
        assert!(pressed(&w.find("toggle-details")), "the toolbar button shows the pane is open");
    });

    ui.click(cx, "inspector-close");
    assert!(!visible(cx));
    assert!(!cx.update(|cx| PaneLayout::global(cx).is_inspector_visible()));
    ui.look(cx, |w, _| {
        assert!(!shown(w, "inspector-close"));
        assert!(!pressed(&w.find("toggle-details")));
    });

    ui.click(cx, "toggle-details");
    assert!(visible(cx));
    ui.press(cx, "secondary-i");
    assert!(!visible(cx));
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
    let original = ui.front(cx);
    ui.press(cx, "f2");
    ui.type_text(cx, "Orders");
    ui.press(cx, "enter");

    ui.click(cx, tab_menu_id(&original));
    ui.click_label(cx, "Duplicate");
    let tabs = ui.tabs(cx);
    assert_eq!(tabs.len(), 2);
    let copy = ui.front(cx);
    assert_ne!(copy, original);
    assert_eq!(ui.title(cx, &copy), "Orders", "the copy keeps the name");

    ui.click(cx, tab_menu_id(&copy));
    ui.click_label(cx, "Close other tabs");
    assert_eq!(ui.tabs(cx), vec![copy.clone()]);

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
    let behind = ui.front(cx);
    ui.click(cx, "new-tab");
    let front = ui.front(cx);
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

// ---------------------------------------------------------------------------
// 6. Status row
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn status_row_shows_for_scripts_and_warnings_and_expands(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);

    ui.replay_customers(cx, &tab);
    ui.look(cx, |w, _| assert!(!shown(w, "run-status"), "one clean statement: the receipt says it all"));

    let mut script = customers(0);
    script.extend(affected(1, "UPDATE customers SET name = name WHERE id = 1", 1));
    ui.replay(cx, &tab, 2, script);
    ui.look(cx, |w, _| {
        let row = w.find("run-status");
        assert!(row.visible());
        assert_eq!(row.expanded(), Some(false));
        assert!(!shown(w, ("run-step", 0usize)));
    });

    ui.click(cx, "run-status");
    ui.look(cx, |w, _| {
        assert_eq!(w.find("run-status").expanded(), Some(true));
        assert!(shown(w, ("run-step", 0usize)) && shown(w, ("run-step", 1usize)), "one line per statement");
    });
    ui.click(cx, "run-status");
    ui.look(cx, |w, _| {
        assert_eq!(w.find("run-status").expanded(), Some(false));
        assert!(!shown(w, ("run-step", 0usize)));
    });

    // One statement that stopped at the row limit warns.
    let truncated = rows(0, CUSTOMERS_SQL, &[("id", "int4")], &[&[Some("1")]], true);
    ui.replay(cx, &tab, 1, truncated);
    ui.look(cx, |w, _| assert!(shown(w, "run-status")));
}

// ---------------------------------------------------------------------------
// 7. Empty states
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn a_fresh_tab_lists_what_to_do_next(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.look(cx, |w, _| {
        assert!(shown(w, "start-commands"));
        assert_eq!(w.find("start-run").label(), Some("Run a statement"));
        assert_eq!(w.find("start-palette").label(), Some("Open a table or command"));
        assert_eq!(w.find("start-history").label(), Some("Query history"));
        assert!(!shown(w, "no-connection"));
    });
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);
    ui.look(cx, |w, _| assert!(!shown(w, "start-commands"), "results replace the list"));
}

#[gpui_kit::test]
fn without_an_open_connection_the_saved_ones_are_listed(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.click(cx, ElementId::Name(format!("close-connection-{id}").into()));
    assert!(ui.workspace.read_with(cx, |ws, _| ws.front_query()).is_none());
    let open = ElementId::Name(format!("no-connection-open-{id}").into());
    ui.look(cx, |w, _| {
        assert!(shown(w, "no-connection"));
        assert_eq!(w.find(open.clone()).label(), Some(format!("Open {PROFILE_NAME}").as_str()));
        assert!(shown(w, "no-connection-new"));
        assert!(!shown(w, "start-commands"));
    });

    ui.click(cx, open);
    assert!(ui.workspace.read_with(cx, |ws, _| ws.front_query()).is_some());
    ui.look(cx, |w, _| {
        assert!(!shown(w, "no-connection"));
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
        for label in ["Toggle output panel", "Maximize output panel", "Dock output panel right"] {
            assert!(has_visible_label(w, label), "Panes lists {label:?}");
        }
        assert!(!has_visible_label(w, "Run statement"), "commands that don't match are filtered out");
    });

    ui.click_label(cx, "Toggle output panel");
    assert!(tab.read_with(cx, |t, _| t.is_output_hidden()));
    ui.look(cx, |w, _| assert!(!shown(w, "command"), "running a command closes the palette"));
}

#[gpui_kit::test]
fn question_mark_in_the_sidebar_filter_opens_the_palette(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.click(cx, "explorer-filter");
    ui.type_text(cx, "x");
    ui.look(cx, |w, _| {
        assert!(!shown(w, "command"), "an ordinary filter stays in the sidebar");
        assert_eq!(w.find("explorer-filter").value(), Some("x"));
    });
    ui.press(cx, "backspace");
    ui.type_text(cx, "?");
    ui.look(cx, |w, _| {
        assert!(shown(w, "command"), "“?” hands over to the palette");
        assert_ne!(w.find("explorer-filter").value(), Some("?"), "and leaves the filter empty");
    });
}
