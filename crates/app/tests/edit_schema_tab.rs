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
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use jnana::ShellCommand;
use jnana::restore::{SavedTab, SessionFile};
use jnana_query::QueryTab;
use jnana_schema::{EditSchemaEvent, EditSchemaTab};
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

fn object(name: &str, kind: jnana_db::ObjectKind) -> jnana_db::DbObject {
    jnana_db::DbObject { schema: "public".into(), name: name.into(), kind, row_estimate: None, size_bytes: None }
}

/// `orders.{table}_id` points to `table`.
fn points_to(table: &str) -> jnana_db::ForeignKey {
    jnana_db::ForeignKey {
        name: format!("orders_{table}"),
        from: ("public".into(), "orders".into()),
        from_cols: vec![format!("{table}_id")],
        to: ("public".into(), table.into()),
        to_cols: vec!["id".into()],
        on_delete: None,
    }
}

/// The test connection over a fake session listing the table `orders`, which
/// points to `customers`, and the view `totals`.
fn shop(ui: &Ui, cx: &mut TestAppContext) -> std::sync::Arc<jnana_db::FakeMeta> {
    ui.settle_connection(cx);
    let id = profile().id;
    let fake = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, _| c.simulate_metadata(id)));
    fake.set_objects(vec![object("orders", jnana_db::ObjectKind::Table), object("totals", jnana_db::ObjectKind::View)]);
    let column = |table: &str, name: &str| -> jnana_db::CatalogColumn {
        let column = jnana_db::ColumnInfo {
            name: name.into(),
            data_type: "bigint".into(),
            nullable: false,
            primary_key: name == "id",
            foreign_key: false,
            default: None,
            bind_type: None,
            generated: false,
            comment: None,
        };
        ("public".into(), table.into(), column)
    };
    fake.set_columns(vec![
        column("orders", "id"),
        column("orders", "customers_id"),
        column("orders", "riders_id"),
        column("customers", "id"),
        column("riders", "id"),
    ]);
    fake.set_foreign_keys(vec![points_to("customers")]);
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
    fake
}

/// Answers the fake's reads until `done`.
fn answer_until(ui: &Ui, cx: &mut TestAppContext, fake: &jnana_db::FakeMeta, what: &str, mut done: impl FnMut(&Ui, &mut TestAppContext) -> bool) {
    for _ in 0..600 {
        fake.release();
        cx.run_until_parked();
        if done(ui, cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("{what}: never");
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
    // The menu's item, not Table details' button of the same name.
    ui.act(cx, |window, cx| {
        window.render_frame(cx);
        let button = window.try_find("inspector-edit-schema").map(|b| b.bounds());
        let item = window
            .find_all_by_label("Edit schema")
            .into_iter()
            .filter(|e| e.visible())
            .map(|e| e.bounds().center())
            .find(|at| !button.is_some_and(|b| b.contains(at)))
            .expect("the menu offers Edit schema");
        window.pointer_move(item, None, cx);
        window.pointer_down(item, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(item, gpui_kit::MouseButton::Left, cx);
    });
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
fn quitting_names_an_export_under_way_and_drops_its_part(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let part = std::env::temp_dir().join(format!("jnana-quit-export-{}.part", std::process::id()));
    std::fs::write(&part, "half").expect("a part file");
    cx.update(|cx| jnana_query::begin_export_for_test(part.clone(), "Exporting 3 rows to orders.csv", cx));
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_quit(window, cx)));
    assert!(ui.look(cx, |w, _| shown(w, "quit-warning")), "it asks");
    ui.click(cx, "quit-warning-quiet");
    assert!(part.exists() && !cx.update(|cx| jnana::quit_requested(cx)), "Cancel lets it finish");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_quit(window, cx)));
    ui.click(cx, "quit-warning-primary");
    cx.run_until_parked();
    assert!(cx.update(|cx| jnana::quit_requested(cx)) && !part.exists());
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

/// What the tab says to the window, as after a run or from its page.
fn says(cx: &mut TestAppContext, tab: &Entity<EditSchemaTab>, event: EditSchemaEvent) {
    cx.update(|cx| tab.update(cx, |_, cx| cx.emit(event)));
    cx.run_until_parked();
}

fn changed(cx: &mut TestAppContext, tab: &Entity<EditSchemaTab>, was: &str) {
    says(cx, tab, EditSchemaEvent::TableChanged { was: was.to_string().into() });
}

/// The table tab of `orders` with a finished run of one row.
fn orders_rows(ui: &Ui, cx: &mut TestAppContext) -> Entity<QueryTab> {
    let tab = ui.open_table(cx, "public", "orders");
    ui.settle_connection(cx);
    let orders = rows(0, "SELECT * FROM public.orders", &[("id", "int8")], &[&[Some("10")]], false);
    ui.replay(cx, &tab, 1, orders);
    tab
}

/// Brings the table tab of `name` forward and draws it; its runs so far.
fn shown_runs(ui: &Ui, cx: &mut TestAppContext, name: &str, tab: &Entity<QueryTab>) -> usize {
    let name = name.to_string();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_table_tab(profile().id, "public".into(), name.into(), window, cx)));
    ui.look(cx, |_, _| {});
    ui.settle_connection(cx);
    ui.run_requests(cx, tab).len()
}

#[gpui_kit::test]
fn after_a_change_the_table_tab_runs_again_unless_it_holds_edits(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let orders = orders_rows(&ui, cx);
    let before = ui.run_requests(cx, &orders).len();
    edit(&ui, cx, "orders");
    let tab = front(&ui, cx).expect("front");
    changed(cx, &tab, "orders");
    assert_eq!(front(&ui, cx), Some(tab.clone()), "what is in front stays");
    let after = shown_runs(&ui, cx, "orders", &orders);
    assert_eq!(after, before + 1, "it ran again when shown");

    // Finished again, then a value changed and not committed.
    ui.replay(cx, &orders, 1, rows(0, "SELECT * FROM public.orders", &[("id", "int8")], &[&[Some("10")]], false));
    let controls = orders.read_with(cx, |t, _| t.results_controls().clone());
    let c = controls.clone();
    ui.act(cx, move |window, cx| {
        c.update(cx, |c, cx| {
            c.set_edit_stand_in_for_test(&jnana_query::StandInEdits::default());
            c.edit_for_test(vec!["id".into()], window, cx);
        })
    });
    ui.act(cx, move |_, cx| controls.update(cx, |c, cx| c.set_cell_for_test(0, 0, "11", cx)));
    let before = ui.run_requests(cx, &orders).len();
    changed(cx, &tab, "orders");
    assert_eq!(shown_runs(&ui, cx, "orders", &orders), before, "not run over the edits");
    assert!(orders.read_with(cx, |t, cx| t.has_unapplied_edits(cx)));

    // Nor is it renamed under them: `orders` became `sales`.
    edit(&ui, cx, "sales");
    let sales = front(&ui, cx).expect("front");
    changed(cx, &sales, "orders");
    assert!(ui.tabs(cx).contains(&orders));
    assert_eq!(ui.title(cx, &orders), "orders");
    assert!(orders.read_with(cx, |t, cx| t.has_unapplied_edits(cx)));
}

#[gpui_kit::test]
fn after_a_rename_the_titles_follow_and_there_is_one_tab_of_each(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let schema_tab = |ui: &Ui, cx: &mut TestAppContext, name: &str| {
        let intent = Intent::OpenSchema { connection: profile().id, schema: "public".into(), name: name.to_string().into() };
        handle(ui, cx, intent);
    };
    let titles = |ui: &Ui, cx: &mut TestAppContext| {
        let schemas: Vec<String> = ui.workspace.read_with(cx, |ws, cx| ws.schema_tabs().iter().map(|t| t.read(cx).title().to_string()).collect());
        let mut tables: Vec<String> = ui.tabs(cx).iter().map(|t| ui.title(cx, t)).filter(|t| t == "orders" || t == "old_orders").collect();
        tables.sort();
        (schemas, tables)
    };
    let one = (vec!["orders".to_string()], vec!["orders".to_string()]);

    schema_tab(&ui, cx, "old_orders");
    ui.open_table(cx, "public", "old_orders");
    ui.settle_connection(cx);
    // The tab as it is once its table has the new name.
    edit(&ui, cx, "orders");
    let tab = front(&ui, cx).expect("front");
    changed(cx, &tab, "old_orders");
    assert_eq!(titles(&ui, cx), one);
    assert_eq!(front(&ui, cx), Some(tab.clone()));

    // With tabs under both names, one of each stays.
    schema_tab(&ui, cx, "old_orders");
    ui.open_table(cx, "public", "old_orders");
    ui.settle_connection(cx);
    changed(cx, &tab, "old_orders");
    assert_eq!(titles(&ui, cx), one);
}

/// Whether one of `ids` is drawn: a relation is on the map, or in the list
/// where the tab is too narrow for it.
fn drawn(ids: [&'static str; 2]) -> impl FnMut(&Ui, &mut TestAppContext) -> bool {
    move |ui: &Ui, cx: &mut TestAppContext| ui.look(cx, |w, _| ids.into_iter().any(|id| w.try_find(id).is_some()))
}

/// The panel's tree, Table details and the schema tab all show what the
/// server has after a change.
#[gpui_kit::test]
fn after_a_change_the_panel_table_details_and_schema_tab_read_again(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let fake = shop(&ui, cx);
    let open = Intent::OpenSchema { connection: id, schema: "public".into(), name: "orders".into() };
    handle(&ui, cx, open.clone());
    answer_until(&ui, cx, &fake, "the first relation", drawn(["schema-map-out-0", "schema-out-0"]));
    edit(&ui, cx, "orders");
    let tab = front(&ui, cx).expect("front");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_table_tab(id, "public".into(), "orders".into(), window, cx)));
    // Whatever Table details asked for on its own has answered.
    let mut rounds = 20;
    answer_until(&ui, cx, &fake, "settled", move |ui, cx| {
        ui.look(cx, |_, _| {});
        rounds -= 1;
        rounds == 0
    });
    let inspector = ui.workspace.read_with(cx, |ws, _| ws.inspector().clone());
    cx.update(|cx| inspector.update(cx, |i, cx| i.show_loaded(id, orders_details(), cx)));
    cx.run_until_parked();
    assert!(ui.look(cx, |w, _| shown(w, "inspector-col-id")));

    // The server now has one more table and relation, and (as the fake
    // answers details) no columns.
    fake.set_objects(vec![object("orders", jnana_db::ObjectKind::Table), object("couriers", jnana_db::ObjectKind::Table)]);
    fake.set_foreign_keys(vec![points_to("customers"), points_to("riders")]);
    changed(cx, &tab, "orders");
    answer_until(&ui, cx, &fake, "the panel and Table details", |ui, cx| {
        let listed = ui.workspace.read_with(cx, |ws, cx| ws.explorer().read(cx).node_of("couriers", cx).is_some());
        listed && !ui.look(cx, |w, _| shown(w, "inspector-col-id"))
    });
    handle(&ui, cx, open);
    answer_until(&ui, cx, &fake, "the new relation", drawn(["schema-map-out-1", "schema-out-1"]));
}

#[gpui_kit::test]
fn show_those_rows_runs_a_query_with_the_condition(cx: &mut TestAppContext) {
    let ui = boot(cx);
    edit(&ui, cx, "orders");
    let tab = front(&ui, cx).expect("front");
    says(cx, &tab, EditSchemaEvent::ShowRows { filter: Some("note IS NULL".into()) });
    ui.look(cx, |_, _| {});
    cx.run_until_parked();
    let query = ui.front(cx);
    let sql = query.read_with(cx, |t, cx| t.editor().read(cx).value().to_string());
    assert!(sql.starts_with("SELECT *\nFROM ") && sql.contains("orders") && sql.ends_with("WHERE note IS NULL"), "{sql}");
    assert!(!ui.run_requests(cx, &query).is_empty(), "it was run");
}

#[gpui_kit::test]
fn a_merge_takes_the_drafts_along_and_undo_gives_each_copy_its_own(cx: &mut TestAppContext) {
    use jnana_connections::ProfileStore;
    use jnana_connections::merge::{MergeChoice, MergePlan, PasswordPick};

    let ui = boot(cx);
    let kept = profile().id;
    let mut twin = profile().clone();
    twin.id = uuid::Uuid::new_v4();
    twin.name = "Shop twin".into();
    let dropped = twin.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(twin, cx)));
    edit(&ui, cx, "orders");
    handle(&ui, cx, Intent::EditSchema { connection: dropped, schema: "public".into(), name: "orders".into(), column: None });
    handle(&ui, cx, Intent::NewTable { connection: dropped, schema: Some("public".into()) });
    let new = front(&ui, cx).expect("front");
    cx.update(|cx| new.update(cx, |t, cx| t.set_kept_draft(&drafted(), cx)));
    cx.run_until_parked();

    // (connection, title, whether a draft about couriers is in it)
    let where_they_are = |ui: &Ui, cx: &mut TestAppContext| {
        let mut all: Vec<(uuid::Uuid, String, bool)> = ui.workspace.read_with(cx, |ws, cx| {
            ws.edit_tabs()
                .iter()
                .map(|t| {
                    let t = t.read(cx);
                    (t.connection(), t.title().to_string(), t.draft_to_save().is_some_and(|d| d.contains("couriers")))
                })
                .collect()
        });
        all.sort();
        all
    };
    let sorted = |mut all: Vec<(uuid::Uuid, String, bool)>| {
        all.sort();
        all
    };
    let orders = |connection| (connection, "orders".to_string(), false);
    let couriers = |connection| (connection, "couriers".to_string(), true);

    ui.act(cx, |_, cx| {
        let plan = MergePlan::Ask { keep: kept, drop: dropped, differences: Vec::new(), password: PasswordPick::Kept };
        ProfileStore::global(cx).update(cx, |s, cx| s.merge(&plan, MergeChoice::Stricter { password: PasswordPick::Kept }, false, cx));
    });
    assert_eq!(where_they_are(&ui, cx), sorted(vec![orders(kept), couriers(kept)]));

    ui.act(cx, |_, cx| assert!(ProfileStore::global(cx).update(cx, |s, cx| s.undo_merge_of(kept, cx))));
    assert_eq!(where_they_are(&ui, cx), sorted(vec![orders(kept), orders(dropped), couriers(dropped)]));

    // Leave the shared list as it was.
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.delete(dropped, cx)));
}

/// Where Table details' first column row starts, while it is drawn.
fn details_left(ui: &Ui, cx: &mut TestAppContext) -> Option<gpui_kit::Pixels> {
    ui.look(cx, |w, _| w.try_find("inspector-col-id").map(|row| row.bounds().left()))
}

/// The table tab of `orders` with Table details open and loaded, 420 wide,
/// then the first query tab, where the user has them open; where their rows
/// start. Over a fake session, so that switching tabs keeps them.
fn details_open_on_the_first_tab(ui: &Ui, cx: &mut TestAppContext) -> gpui_kit::Pixels {
    let id = profile().id;
    cx.update(|cx| jnana_ui::PaneLayout::update(cx, |l| l.set_inspector_width(gpui_kit::px(420.))));
    shop(ui, cx);
    let first_query = ui.front(cx);
    ui.open_table(cx, "public", "orders");
    let inspector = ui.workspace.read_with(cx, |ws, _| ws.inspector().clone());
    cx.update(|cx| inspector.update(cx, |i, cx| i.show_loaded(id, orders_details(), cx)));
    cx.run_until_parked();
    to_tab(ui, cx, first_query.entity_id());
    // The user's own choice, which is what is stored.
    run(ui, cx, ShellCommand::ToggleDetails);
    run(ui, cx, ShellCommand::ToggleDetails);
    assert!(kept_open(cx));
    details_left(ui, cx).expect("Table details open on the first query tab")
}

fn to_tab(ui: &Ui, cx: &mut TestAppContext, tab: gpui_kit::EntityId) {
    handle(ui, cx, Intent::GoToTab(jnana_ui::intent::TabTarget::Tab(tab)));
}

/// What the user has set for Table details.
fn kept_open(cx: &mut TestAppContext) -> bool {
    cx.update(|cx| jnana_ui::PaneLayout::global(cx).is_inspector_visible())
}

fn details_shown(ui: &Ui, cx: &mut TestAppContext) -> bool {
    ui.workspace.read_with(cx, |ws, _| ws.is_inspector_visible())
}

#[gpui_kit::test]
fn table_details_are_closed_in_it_and_back_as_they_were_on_the_next_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let left = details_open_on_the_first_tab(&ui, cx);
    let first_query = ui.front(cx).entity_id();
    ui.press(cx, "secondary-k");
    ui.type_text(cx, ">table details");
    assert!(offered(&ui, cx, "Toggle table details"), "offered elsewhere");
    ui.press(cx, "escape");

    edit(&ui, cx, "orders");
    assert!(!details_shown(&ui, cx));
    assert_eq!(details_left(&ui, cx), None, "not drawn");
    // Nothing opens it here, and nothing waits for the next tab.
    ui.press(cx, "secondary-i");
    run(&ui, cx, ShellCommand::ToggleDetails);
    ui.click(cx, "toggle-details");
    handle(&ui, cx, Intent::ShowDetails { connection: id, schema: "public".into(), name: "customers".into() });
    handle(&ui, cx, Intent::HideDetails);
    assert!(!details_shown(&ui, cx) && details_left(&ui, cx).is_none());
    assert!(kept_open(cx), "the user's setting stands");
    ui.press(cx, "secondary-k");
    ui.type_text(cx, ">table details");
    assert!(!offered(&ui, cx, "Toggle table details"));
    ui.press(cx, "escape");

    to_tab(&ui, cx, first_query);
    assert!(details_shown(&ui, cx));
    assert_eq!(details_left(&ui, cx), Some(left), "with its width");
    assert_eq!(ui.inspected(cx).0, Some(("public".into(), "orders".into())), "not the one asked for in between");

    // Closed by the user, it is still closed after a visit.
    run(&ui, cx, ShellCommand::ToggleDetails);
    edit(&ui, cx, "orders");
    ui.press(cx, "secondary-i");
    to_tab(&ui, cx, first_query);
    assert!(!details_shown(&ui, cx) && !kept_open(cx));
}

#[gpui_kit::test]
fn it_comes_back_without_table_details_and_the_setting_is_what_is_kept(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    details_open_on_the_first_tab(&ui, cx);
    // Text in the first tab, so that it comes back with the connection.
    let first_query = ui.tabs(cx)[0].clone();
    ui.act(cx, |window, cx| first_query.update(cx, |t, cx| t.insert_at_cursor("SELECT 1", window, cx)));
    edit(&ui, cx, "orders");

    // Closing the connection keeps its panels as the user has them.
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    assert_eq!(said(&ui, cx).as_deref(), Some("orders, edit schema"), "back in front");
    assert!(!details_shown(&ui, cx));
    assert_eq!(details_left(&ui, cx), None);
    assert!(kept_open(cx));
    let first_query = ui.tabs(cx).into_iter().find(|t| !t.read_with(cx, |t, _| t.is_table_tab()));
    to_tab(&ui, cx, first_query.expect("the first query tab").entity_id());
    assert!(details_shown(&ui, cx), "kept open, not saved as closed from the edit tab");

    // Quitting from it leaves the setting alone.
    edit(&ui, cx, "orders");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_quit(window, cx)));
    assert!(cx.update(|cx| jnana::quit_requested(cx)) && kept_open(cx));
}

/// "What runs" stands in the panel, and what is stored as the user's choice.
fn runs_shown(ui: &Ui, cx: &mut TestAppContext) -> (bool, bool) {
    let drawn = ui.look(cx, |w, _| shown(w, "page-panel"));
    (drawn, cx.update(|cx| jnana_ui::PaneLayout::global(cx).is_page_panel_visible()))
}

/// The accessible name of the panel button at the end of the tab bar.
fn panel_button(ui: &Ui, cx: &mut TestAppContext) -> String {
    ui.look(cx, |w, _| w.find("toggle-details").label().unwrap_or_default().to_string())
}

#[gpui_kit::test]
fn what_runs_is_closed_on_arrival_and_opened_by_the_page_or_the_user(cx: &mut TestAppContext) {
    let ui = boot(cx);
    edit(&ui, cx, "orders");
    let tab = front(&ui, cx).expect("front");
    assert_eq!(runs_shown(&ui, cx), (false, false));
    assert_eq!(panel_button(&ui, cx), "What runs");

    // What Review SQL and ⌘↵ say: open, not the user's choice, and the
    // keyboard stays.
    says(cx, &tab, EditSchemaEvent::ShowRuns);
    assert_eq!(runs_shown(&ui, cx), (true, false));
    assert!(has_the_keyboard(&ui, cx));
    ui.click(cx, "page-panel-close");
    assert_eq!(runs_shown(&ui, cx), (false, false));
    assert!(has_the_keyboard(&ui, cx), "back in the page");

    ui.press(cx, "secondary-i");
    assert_eq!(runs_shown(&ui, cx), (true, true));
    ui.press(cx, "secondary-i");
    assert_eq!(runs_shown(&ui, cx), (false, false));

    // The palette's entry has its name, and opens it.
    ui.press(cx, "secondary-k");
    ui.type_text(cx, ">what runs");
    assert!(ui.look(cx, |w, _| w.find_all_by_label("What runs").len()) >= 2, "the button and the row");
    ui.press(cx, "enter");
    assert_eq!(runs_shown(&ui, cx), (true, true));
    assert!(!kept_open(cx), "Table details' own setting is another");
}

#[gpui_kit::test]
fn what_runs_and_table_details_are_remembered_apart(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let left = details_open_on_the_first_tab(&ui, cx);
    let first_query = ui.front(cx).entity_id();
    edit(&ui, cx, "orders");
    ui.press(cx, "secondary-i");
    assert_eq!(runs_shown(&ui, cx), (true, true));

    to_tab(&ui, cx, first_query);
    assert_eq!(panel_button(&ui, cx), "Table details");
    assert_eq!(details_left(&ui, cx), Some(left), "as it was, with its width");
    ui.press(cx, "secondary-i");
    assert!(!kept_open(cx));
    edit(&ui, cx, "orders");
    assert_eq!(runs_shown(&ui, cx), (true, true), "still as left");
}

#[gpui_kit::test]
fn each_edit_tab_has_its_own_opening_and_one_setting(cx: &mut TestAppContext) {
    let ui = boot(cx);
    edit(&ui, cx, "orders");
    let orders = front(&ui, cx).expect("front");
    new_table(&ui, cx);
    let new = front(&ui, cx).expect("front");

    // The page behind asks: it shows when its tab comes forward.
    says(cx, &orders, EditSchemaEvent::ShowRuns);
    assert_eq!(runs_shown(&ui, cx), (false, false), "not over the tab in front");
    to_tab(&ui, cx, orders.entity_id());
    assert_eq!(runs_shown(&ui, cx), (true, false));
    to_tab(&ui, cx, new.entity_id());
    assert_eq!(runs_shown(&ui, cx), (false, false));

    // The user's choice is for every Edit schema tab.
    ui.press(cx, "secondary-i");
    to_tab(&ui, cx, orders.entity_id());
    assert_eq!(runs_shown(&ui, cx), (true, true));
}

/// The automation driver's `app_state` lists both schema tabs and says which
/// is in front.
#[gpui_kit::test]
fn the_drivers_app_state_lists_it_and_says_it_is_in_front(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    handle(&ui, cx, Intent::OpenSchema { connection: id, schema: "public".into(), name: "orders".into() });
    edit(&ui, cx, "orders");
    let state = cx.update(|cx| jnana::automation::app_state_for_test(&ui.workspace, cx));
    let tabs = state["open"][0]["tabs"].as_array().unwrap_or_else(|| panic!("{state}"));
    let of = |kind: &str| tabs.iter().find(|t| t["kind"] == kind).unwrap_or_else(|| panic!("{kind}: {state}"));
    assert_eq!((of("schema")["table"].as_str(), of("schema")["front"].as_bool()), (Some("public.orders"), Some(false)));
    let edited = of("edit_schema");
    assert_eq!(
        (edited["table"].as_str(), edited["changes"].as_u64(), edited["applying"].as_bool(), edited["front"].as_bool()),
        (Some("public.orders"), Some(0), Some(false), Some(true)),
        "{edited}"
    );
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
