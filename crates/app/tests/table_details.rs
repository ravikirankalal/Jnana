//! Phase 38 (board `table-details`), the shell's side: a table chosen for
//! Table details shows while the tab it was chosen on stays in front, and
//! ⌘⇧I opens the panel from wherever the keyboard is. No database.
//!
//! Run: `cargo test -p jnana --test app table_details::`.

use crate::common::*;
use gpui_kit::TestAppContext;
use jnana::workspace::ShellCommand;
use jnana_connections::ProfileStore;
use jnana_db::{ConnectionProfile, Engine};
use jnana_ui::intent::Intent;
use uuid::Uuid;

fn intent(ui: &Ui, cx: &mut TestAppContext, intent: Intent) {
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx)));
}

fn choose(ui: &Ui, cx: &mut TestAppContext, table: &str) {
    intent(ui, cx, Intent::ShowDetails { connection: profile().id, schema: "public".into(), name: table.to_string().into() });
}

fn open_table(ui: &Ui, cx: &mut TestAppContext, table: &str) {
    ui.open_table(cx, "public", table);
    ui.settle_connection(cx);
}

/// The table the panel is about, and whether it stays there.
fn about(ui: &Ui, cx: &mut TestAppContext) -> (Option<String>, bool) {
    let shown = ui.inspected(cx).map(|(_, name)| name);
    (shown, ui.workspace.read_with(cx, |ws, _| ws.details_kept()))
}

fn kept(name: &str) -> (Option<String>, bool) {
    (Some(name.into()), true)
}

fn following(name: &str) -> (Option<String>, bool) {
    (Some(name.into()), false)
}

#[gpui_kit::test]
fn a_chosen_table_shows_until_another_tab_is_in_front(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open_table(&ui, cx, "orders");
    assert_eq!(about(&ui, cx), following("orders"));
    choose(&ui, cx, "customers");
    assert_eq!(about(&ui, cx), kept("customers"));
    // The same tab again, as a re-run or a refresh leaves it.
    open_table(&ui, cx, "orders");
    assert_eq!(about(&ui, cx), kept("customers"), "the same tab");
    open_table(&ui, cx, "items");
    assert_eq!(about(&ui, cx), following("items"), "another table tab");
    ui.press(cx, "secondary-t");
    assert_eq!(about(&ui, cx), following("items"), "the last table tab used");
    choose(&ui, cx, "customers");
    ui.type_text(cx, "select 1");
    assert_eq!(about(&ui, cx), kept("customers"), "a query tab it was chosen on");
    ui.press(cx, "secondary-t");
    assert_eq!(about(&ui, cx), following("items"), "another query tab");
}

#[gpui_kit::test]
fn a_choice_ends_with_the_front_tables_own_and_with_the_panel_closed(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open_table(&ui, cx, "orders");
    choose(&ui, cx, "customers");
    choose(&ui, cx, "orders");
    assert_eq!(about(&ui, cx), following("orders"), "the front tab's own table");
    choose(&ui, cx, "customers");
    ui.press(cx, "secondary-i");
    ui.press(cx, "secondary-i");
    assert_eq!(about(&ui, cx), following("orders"), "closed and opened again");
}

#[gpui_kit::test]
fn a_choice_ends_with_a_switch_to_another_connection(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let first = profile().id;
    open_table(&ui, cx, "orders");
    choose(&ui, cx, "customers");

    let mut other = ConnectionProfile::new(Engine::Postgres);
    other.name = "details-other".into();
    other.host = "127.0.0.1".into();
    other.port = 1;
    let second: Uuid = other.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(other, cx)));
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.open_connection(second, window, cx)));
    assert_eq!(about(&ui, cx), (None, false), "nothing of the first connection's here");

    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.switch_connection(first, window, cx)));
    assert_eq!(about(&ui, cx), following("orders"), "no choice waits behind another connection");
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.delete(second, cx)));
}

#[gpui_kit::test]
fn the_shortcut_opens_the_panel_from_the_editor_a_grid_and_a_terminal(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let visible = |ui: &Ui, cx: &mut TestAppContext| ui.workspace.read_with(cx, |ws, _| ws.is_inspector_visible());
    let tab = ui.front(cx);
    assert!(!visible(&ui, cx));
    ui.press(cx, "secondary-shift-i");
    assert!(visible(&ui, cx), "from the editor");

    ui.press(cx, "escape");
    ui.press(cx, "secondary-i");
    assert!(!visible(&ui, cx), "closed by the command");
    ui.replay_customers(cx, &tab);
    ui.click(cx, "results-grid");
    ui.press(cx, "secondary-shift-i");
    assert!(visible(&ui, cx), "from a grid");

    ui.press(cx, "escape");
    ui.press(cx, "secondary-i");
    assert!(!visible(&ui, cx), "closed by the command");
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.run_command(ShellCommand::NewTerminal, window, cx)));
    ui.press(cx, "secondary-shift-i");
    assert!(visible(&ui, cx), "from a terminal");
}

#[gpui_kit::test]
fn an_edit_schema_tab_has_no_table_to_choose(cx: &mut TestAppContext) {
    let ui = boot(cx);
    intent(&ui, cx, Intent::EditSchema { connection: profile().id, schema: "public".into(), name: "orders".into(), column: None });
    ui.press(cx, "secondary-shift-i");
    assert!(!ui.workspace.read_with(cx, |ws, _| ws.is_inspector_visible()));
}
