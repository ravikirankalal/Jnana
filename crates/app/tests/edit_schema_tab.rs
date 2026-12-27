//! Headless UI tests of the Edit schema tab in the window (phase 35): each
//! way in, one tab for each table, closing with its question and while it is
//! being applied, the draft over a restart, and agents.
//! The page itself is tested in `jnana-schema`; the Database panel's menus
//! need a schema tree, which the fake catalog here gives.
//! No display and no database: see `common` for the fixtures.
//!
//! Run: `cargo test -p jnana --test app edit_schema_tab::`.

use std::rc::Rc;

use crate::common::*;
use gpui_kit::{Entity, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use jnana::ShellCommand;
use jnana::restore::{SavedTab, SessionFile};
use jnana_schema::EditSchemaTab;
use jnana_ui::intent::Intent;
use serde_json::{Value, json};

fn handle(ui: &Ui, cx: &mut TestAppContext, intent: Intent) {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx)));
}

fn edit(ui: &Ui, cx: &mut TestAppContext, name: &str) {
    let intent = Intent::EditSchema { connection: profile().id, schema: "public".into(), name: name.to_string().into(), column: None };
    handle(ui, cx, intent);
}

fn new_table(ui: &Ui, cx: &mut TestAppContext) {
    handle(ui, cx, Intent::NewTable { connection: profile().id, schema: Some("public".into()) });
}

/// The Edit schema tabs, by title.
fn tabs(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    ui.workspace.read_with(cx, |ws, cx| ws.edit_tabs().iter().map(|t| t.read(cx).title().to_string()).collect())
}

fn front(ui: &Ui, cx: &mut TestAppContext) -> Option<Entity<EditSchemaTab>> {
    ui.workspace.read_with(cx, |ws, _| ws.front_edit())
}

fn said(ui: &Ui, cx: &mut TestAppContext) -> Option<String> {
    front(ui, cx).map(|t| t.read_with(cx, |t, _| t.full_title().to_string()))
}

/// The keyboard is in the page.
fn has_the_keyboard(ui: &Ui, cx: &mut TestAppContext) -> bool {
    use gpui_kit::Focusable as _;
    let tab = front(ui, cx).expect("an Edit schema tab in front");
    ui.look(cx, |window, cx| tab.focus_handle(cx).contains_focused(window, cx))
}

/// The test connection over a fake session listing the table `orders` and the
/// view `totals`.
fn shop(ui: &Ui, cx: &mut TestAppContext) {
    ui.settle_connection(cx);
    let id = profile().id;
    let fake = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, _| c.simulate_metadata(id)));
    let object = |name: &str, kind| jnana_db::DbObject { schema: "public".into(), name: name.into(), kind, row_estimate: None, size_bytes: None };
    fake.set_objects(vec![object("orders", jnana_db::ObjectKind::Table), object("totals", jnana_db::ObjectKind::View)]);
    fake.ungate_objects();
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    let catalog = cx.update(|cx| jnana_connections::SchemaCatalog::global(cx));
    cx.update(|cx| catalog.update(cx, |c, cx| c.ensure(id, jnana_db::MetaPriority::Soon, cx)));
    for _ in 0..400 {
        cx.run_until_parked();
        if cx.update(|cx| catalog.read(cx).get(id).is_some_and(|e| e.state == jnana_connections::CatalogState::Ready)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Right-clicks the row `name` in the Database panel.
fn right_click(ui: &Ui, cx: &mut TestAppContext, name: &str) {
    let node = ui.workspace.read_with(cx, |ws, cx| ws.explorer().read(cx).node_of(name, cx)).expect("a row");
    let row = gpui_kit::ElementId::Name(format!("explorer-row-{node}").into());
    ui.act(cx, |window, cx| window.right_click(row, cx));
}

fn offered(ui: &Ui, cx: &mut TestAppContext, label: &str) -> bool {
    ui.look(cx, |w, _| has_visible_label(w, label))
}

#[gpui_kit::test]
fn the_panels_menus_open_it_for_a_table_and_for_a_new_one_not_for_a_view(cx: &mut TestAppContext) {
    let ui = boot(cx);
    shop(&ui, cx);
    right_click(&ui, cx, "totals");
    assert!(!offered(&ui, cx, "Edit schema"), "a view is a query");
    ui.press(cx, "escape");

    right_click(&ui, cx, "orders");
    ui.click_label(cx, "Edit schema");
    assert_eq!(said(&ui, cx).as_deref(), Some("orders, edit schema"));
    assert!(has_the_keyboard(&ui, cx));

    right_click(&ui, cx, "public");
    ui.click_label(cx, "New table\u{2026}");
    assert_eq!(said(&ui, cx).as_deref(), Some("New table, edit schema"));
    assert!(has_the_keyboard(&ui, cx));
}

#[gpui_kit::test]
fn one_tab_a_table_and_as_many_new_tables_as_wanted(cx: &mut TestAppContext) {
    let ui = boot(cx);
    edit(&ui, cx, "orders");
    let first = front(&ui, cx).expect("front");
    ui.open_table(cx, "public", "orders");
    edit(&ui, cx, "orders");
    assert_eq!(front(&ui, cx), Some(first));
    new_table(&ui, cx);
    new_table(&ui, cx);
    assert_eq!(tabs(&ui, cx), ["orders", "New table", "New table"]);
    // F2 renames nothing.
    ui.press(cx, "f2");
    ui.look(cx, |window, cx| assert!(!gpui_kit::component::WindowExt::has_active_dialog(window, cx)));
}

#[gpui_kit::test]
fn the_table_tabs_menu_the_palette_and_table_details_open_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let orders = ui.open_table(cx, "public", "orders");
    ui.click(cx, gpui_kit::ElementId::from(("tab-menu", orders.entity_id().as_u64())));
    ui.click_label(cx, "Edit schema");
    assert_eq!(said(&ui, cx).as_deref(), Some("orders, edit schema"));
    let tab = front(&ui, cx).expect("front");

    for typed in [">edit schema of orders", ">new table in"] {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_table_tab(profile().id, "public".into(), "orders".into(), window, cx)));
        ui.press(cx, "secondary-k");
        ui.type_text(cx, typed);
        ui.press(cx, "enter");
        assert!(has_the_keyboard(&ui, cx), "{typed}");
    }
    assert_eq!(tabs(&ui, cx), ["orders", "New table"]);

    // Table details of the table tab: its header's button.
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_table_tab(profile().id, "public".into(), "orders".into(), window, cx)));
    ui.settle_connection(cx);
    let inspector = ui.workspace.read_with(cx, |ws, _| ws.inspector().clone());
    let id = profile().id;
    cx.update(|cx| inspector.update(cx, |i, cx| i.show_loaded(id, orders_details(), cx)));
    cx.run_until_parked();
    ui.click(cx, "inspector-edit-schema");
    assert_eq!(front(&ui, cx), Some(tab));
    // And a double click on a column, where there is no editor.
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_table_tab(profile().id, "public".into(), "orders".into(), window, cx)));
    ui.settle_connection(cx);
    cx.update(|cx| inspector.update(cx, |i, cx| i.show_loaded(id, orders_details(), cx)));
    cx.run_until_parked();
    ui.act(cx, |window, cx| window.double_click(gpui_kit::ElementId::Name("inspector-col-id".into()), cx));
    assert_eq!(said(&ui, cx).as_deref(), Some("orders, edit schema"));
}

#[gpui_kit::test]
fn the_schema_tabs_path_row_opens_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    handle(&ui, cx, Intent::OpenSchema { connection: profile().id, schema: "public".into(), name: "orders".into() });
    ui.click(cx, "schema-edit");
    assert_eq!(said(&ui, cx).as_deref(), Some("orders, edit schema"));
    assert!(has_the_keyboard(&ui, cx));
}

#[gpui_kit::test]
fn it_closes_and_reopens_and_steps_with_the_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    edit(&ui, cx, "orders");
    ui.press(cx, "secondary-[");
    assert_eq!(said(&ui, cx), None);
    ui.press(cx, "secondary-]");
    assert!(has_the_keyboard(&ui, cx));
    // Nothing to discard: ⌘W closes at once, ⌘⇧T brings it back.
    ui.press(cx, "secondary-w");
    assert!(tabs(&ui, cx).is_empty());
    ui.press(cx, "secondary-shift-t");
    assert_eq!(said(&ui, cx).as_deref(), Some("orders, edit schema"));
}

/// While it is being applied, closing the tab leaves it and says why, and the
/// connection's card names it first; Cancel keeps it running.
#[gpui_kit::test]
fn a_run_in_flight_keeps_the_tab_and_is_named_by_close_connection(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    edit(&ui, cx, "orders");
    let tab = front(&ui, cx).expect("front");
    cx.update(|cx| tab.update(cx, |t, cx| t.simulate_applying(cx)));
    ui.press(cx, "secondary-w");
    run(&ui, cx, ShellCommand::CloseOtherTabs);
    assert_eq!(tabs(&ui, cx), ["orders"]);

    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    let said = ui.look(cx, |w, _| w.find("close-body").label().unwrap_or_default().to_string());
    assert!(said.starts_with("orders is being changed."), "{said}");
    ui.click(cx, "close-cancel");
    assert!(tab.read_with(cx, |t, _| t.is_applying()), "still running");
    assert_eq!(tabs(&ui, cx), ["orders"]);

    // Confirmed: it is stopped, its report waited for, then the connection
    // closes.
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.click(cx, "close-go");
    cx.update(|cx| tab.update(cx, |t, cx| t.simulate_report(cx)));
    cx.executor().advance_clock(std::time::Duration::from_millis(100));
    cx.run_until_parked();
    assert!(!ui.workspace.read_with(cx, |ws, _| ws.open_connections()).contains(&id));
}

#[gpui_kit::test]
fn quitting_names_a_run_in_flight_and_waits_no_longer_than_its_limit(cx: &mut TestAppContext) {
    let ui = boot(cx);
    edit(&ui, cx, "orders");
    let tab = front(&ui, cx).expect("front");
    cx.update(|cx| tab.update(cx, |t, cx| t.simulate_applying(cx)));
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_quit(window, cx)));
    assert!(ui.look(cx, |w, _| shown(w, "quit-warning")));
    ui.click(cx, "quit-warning-quiet");
    assert!(tab.read_with(cx, |t, _| t.is_applying()) && !cx.update(|cx| jnana::quit_requested(cx)), "Cancel keeps it running");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_quit(window, cx)));
    ui.click(cx, "quit-warning-primary");
    assert!(!cx.update(|cx| jnana::quit_requested(cx)), "it waits for the report");
    // No report ever comes: it leaves after the limit.
    for _ in 0..120 {
        cx.executor().advance_clock(std::time::Duration::from_millis(50));
        cx.run_until_parked();
    }
    assert!(cx.update(|cx| jnana::quit_requested(cx)));
}

/// A new table with a name typed: a draft, with no server to read a table
/// from.
fn drafted() -> String {
    let mut draft = jnana_db::alter::Draft::new_table(jnana_db::alter::TableSchema {
        engine: jnana_db::Engine::Postgres,
        version: "17".into(),
        schema: "public".into(),
        name: String::new(),
        comment: None,
        columns: Vec::new(),
        keys: Vec::new(),
        row_estimate: None,
        size_bytes: None,
        own_types: Vec::new(),
        rights: Default::default(),
        backslash_escapes: false,
        limits: Default::default(),
    });
    draft.set_name("couriers");
    draft.to_saved()
}

#[gpui_kit::test]
fn closing_a_draft_asks_and_the_draft_is_saved_with_the_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    new_table(&ui, cx);
    let tab = front(&ui, cx).expect("front");
    cx.update(|cx| tab.update(cx, |t, cx| t.set_kept_draft(&drafted(), cx)));
    cx.run_until_parked();
    assert_eq!(tabs(&ui, cx), ["couriers"]);
    let saved = ui.workspace.read_with(cx, |ws, cx| ws.saved_tabs_of(id, cx)).expect("open");
    assert!(
        saved.tabs.iter().any(|t| matches!(t, SavedTab::EditSchema { draft: Some(d), .. } if d.contains("couriers"))),
        "{saved:?}"
    );

    ui.press(cx, "secondary-w");
    assert!(ui.look(cx, |w, _| shown(w, "edit-discard")), "asked");
    ui.click(cx, "edit-discard-quiet");
    assert_eq!(tabs(&ui, cx), ["couriers"], "Keep editing keeps it");
    ui.press(cx, "secondary-w");
    ui.click(cx, "edit-discard-primary");
    assert!(tabs(&ui, cx).is_empty());
}

fn run(ui: &Ui, cx: &mut TestAppContext, command: ShellCommand) {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(command, window, cx)));
}

/// session.txt: the tab's line with its draft, verbatim; a damaged line costs
/// only itself. An older Jnana skips the kind.
#[test]
fn session_txt_keeps_the_tab_with_its_draft() {
    let id = uuid::Uuid::new_v4();
    let text = format!("connection {id}\nedit {id} public\torders\tv1\tsome draft\nedit {id} damaged\nedit {id} public\t\n");
    let file = SessionFile::parse(&text);
    let kept = SavedTab::EditSchema { schema: "public".into(), name: "orders".into(), draft: Some("v1\tsome draft".into()) };
    let new = SavedTab::EditSchema { schema: "public".into(), name: String::new(), draft: None };
    assert_eq!(file.session.connections[0].tabs, [kept, new]);
    assert_eq!(SessionFile::parse(&file.to_text()), file);
}

#[gpui_kit::test]
fn closing_the_connection_keeps_the_tab_and_opening_brings_it_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    edit(&ui, cx, "orders");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);
    assert!(tabs(&ui, cx).is_empty());
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    assert_eq!(tabs(&ui, cx), ["orders"]);
    assert_eq!(said(&ui, cx).as_deref(), Some("orders, edit schema"));
}

/// An agent's call, answered or refused.
fn tool(ui: &Ui, cx: &mut TestAppContext, name: &str, args: Value) -> Value {
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, name, args, cx));
    let done: Rc<std::cell::RefCell<Option<Value>>> = Rc::default();
    let out = done.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            let answer = task.await.unwrap_or_else(|refused| refused);
            *out.borrow_mut() = Some(answer);
        })
        .detach()
    });
    for _ in 0..600 {
        cx.run_until_parked();
        if let Some(answer) = done.borrow_mut().take() {
            return answer;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("{name} never answered");
}

#[gpui_kit::test]
fn an_agent_sees_it_and_is_told_the_user_edits_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    cx.update(|cx| {
        jnana::agents::hold_for_test("Claude Code", profile().id, cx);
        jnana::agents::connect_for_test("Claude Code", cx);
    });
    edit(&ui, cx, "orders");

    let listed = tool(&ui, cx, "list_tabs", json!({}));
    let files = listed["files"].as_array().unwrap_or_else(|| panic!("{listed}"));
    let entry = files.iter().find(|f| f["kind"] == "edit_schema").unwrap_or_else(|| panic!("{listed}"));
    assert_eq!(
        (entry["table"].as_str(), entry["line"].as_str()),
        (Some("public.orders"), Some("orders, edit schema, no changes waiting")),
        "{entry}"
    );
    for (name, args) in [("read_file", json!({ "file": entry["handle"] })), ("table_read", json!({ "file": "orders, edit schema" }))] {
        let said = tool(&ui, cx, name, args).to_string();
        assert!(said.contains("bad_args") && said.contains("Edit schema tab of public.orders") && said.contains("DDL"), "{name}: {said}");
    }
}
