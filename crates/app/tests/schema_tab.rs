//! Headless UI tests of the schema tab in the window (phase 34): each way in
//! opens the one tab of a table, it cannot be renamed, ⌘⇧T and session.txt
//! bring it back, and an agent sees it and is refused.
//! What the tab shows is tested in `jnana-schema`; the Database panel's menu
//! in `jnana-explorer` (the headless suite has no schema tree).
//! No display and no database: see `common` for the fixtures.
//!
//! Run: `cargo test -p jnana --test app schema_tab::`.

use std::rc::Rc;

use crate::common::*;
use gpui_kit::{EntityId, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use jnana::ShellCommand;
use jnana::restore::{SavedTab, SessionFile};
use jnana_ui::intent::Intent;
use serde_json::{Value, json};

fn run(ui: &Ui, cx: &mut TestAppContext, command: ShellCommand) {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(command, window, cx)));
}

/// What "Show schema" in the Database panel and the palette's table row send.
fn open_schema(ui: &Ui, cx: &mut TestAppContext, name: &str) {
    let intent = Intent::OpenSchema { connection: profile().id, schema: "public".into(), name: name.to_string().into() };
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx)));
}

/// The schema tabs, by their table.
fn schemas(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    ui.workspace.read_with(cx, |ws, cx| ws.schema_tabs().iter().map(|t| t.read(cx).title().to_string()).collect())
}

fn front_schema(ui: &Ui, cx: &mut TestAppContext) -> Option<String> {
    ui.workspace.read_with(cx, |ws, cx| ws.front_schema().map(|t| t.read(cx).full_title().to_string()))
}

/// The command the tab's menu runs.
fn show_schema(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(jnana::ShellCommand::ShowSchema, window, cx)));
}

fn schema_id(ui: &Ui, cx: &mut TestAppContext) -> EntityId {
    ui.workspace.read_with(cx, |ws, _| ws.front_schema().expect("a schema tab in front").entity_id())
}

#[gpui_kit::test]
fn every_way_in_opens_the_one_tab_of_a_table(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let orders = ui.open_table(cx, "public", "orders");

    // The table tab's "Show schema".
    show_schema(&ui, cx);
    assert_eq!(front_schema(&ui, cx).as_deref(), Some("orders, schema"));
    let first = schema_id(&ui, cx);
    assert!(ui.workspace.read_with(cx, |ws, _| ws.front_query()).is_none(), "no query tab is in front behind it");
    assert!(ui.look(cx, |w, _| has_visible_label(w, "orders in public, rows")), "the table tab says which it is");

    // Again, from the Database panel and from the palette: the same tab.
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_table_tab(profile().id, "public".into(), "orders".into(), window, cx)));
    assert_eq!(front_schema(&ui, cx), None, "the rows are their own tab");
    open_schema(&ui, cx, "orders");
    assert_eq!(schema_id(&ui, cx), first);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_table_tab(profile().id, "public".into(), "orders".into(), window, cx)));
    ui.press(cx, "secondary-k");
    ui.type_text(cx, ">schema of orders");
    ui.press(cx, "enter");
    assert_eq!(schema_id(&ui, cx), first);
    assert_eq!(schemas(&ui, cx), ["orders"]);
    assert!(ui.tabs(cx).contains(&orders));

    // Another table gets its own.
    open_schema(&ui, cx, "customers");
    assert_eq!(schemas(&ui, cx), ["orders", "customers"]);
}

#[gpui_kit::test]
fn it_cannot_be_renamed_and_closes_and_reopens_where_it_was(cx: &mut TestAppContext) {
    let ui = boot(cx);
    // The blank tab the connection opened with.
    ui.press(cx, "secondary-w");
    open_schema(&ui, cx, "orders");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_sql_tab(profile().id, "SELECT 1;".into(), window, cx)));
    let after = ui.workspace.read_with(cx, |ws, _| ws.bar_order_ids());
    open_schema(&ui, cx, "orders");

    // F2 does nothing: no dialog opens.
    ui.press(cx, "f2");
    ui.look(cx, |window, cx| assert!(!gpui_kit::component::WindowExt::has_active_dialog(window, cx)));
    ui.press(cx, "secondary-w");
    assert!(schemas(&ui, cx).is_empty());
    ui.press(cx, "secondary-shift-t");
    assert_eq!(front_schema(&ui, cx).as_deref(), Some("orders, schema"));
    let now = ui.workspace.read_with(cx, |ws, _| ws.bar_order_ids());
    assert_eq!(now.len(), after.len());
    assert_eq!(now.first(), Some(&schema_id(&ui, cx)), "in its old place, not last");
}

#[gpui_kit::test]
fn closing_the_connection_keeps_it_and_opening_brings_it_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    open_schema(&ui, cx, "orders");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    assert!(schemas(&ui, cx).is_empty(), "closed at once: it holds nothing to ask about");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    assert_eq!(schemas(&ui, cx), ["orders"]);
    assert_eq!(front_schema(&ui, cx).as_deref(), Some("orders, schema"));
}

/// The bar, by what each tab is.
fn bar(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    let queries = ui.tabs(cx);
    ui.workspace.read_with(cx, |ws, cx| {
        ws.bar_order_ids()
            .into_iter()
            .map(|id| {
                ws.schema_tabs()
                    .iter()
                    .find(|t| t.entity_id() == id)
                    .map(|t| t.read(cx).full_title().to_string())
                    .or_else(|| queries.iter().find(|q| q.entity_id() == id).map(|q| q.read(cx).title().to_string()))
                    .unwrap_or_else(|| "another".into())
            })
            .collect()
    })
}

#[gpui_kit::test]
fn show_rows_and_show_schema_go_back_and_forth_between_the_same_two_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open_schema(&ui, cx, "orders");
    let schema = schema_id(&ui, cx);

    // No table tab yet: "Show rows" opens it.
    ui.click(cx, "schema-show-rows");
    let rows = ui.front(cx);
    assert_eq!(ui.title(cx, &rows), "orders");
    let count = ui.tabs(cx).len();

    show_schema(&ui, cx);
    assert_eq!(schema_id(&ui, cx), schema);
    // Now it is open: brought forward, no second one.
    ui.click(cx, "schema-show-rows");
    assert_eq!(ui.front(cx), rows);
    assert_eq!(ui.tabs(cx).len(), count);
    assert_eq!(schemas(&ui, cx), ["orders"]);
}

/// A column of `public.<table>`.
fn column(table: &str, name: &str, primary: bool) -> jnana_db::CatalogColumn {
    let column = jnana_db::ColumnInfo {
        name: name.into(),
        data_type: "bigint".into(),
        nullable: false,
        primary_key: primary,
        foreign_key: false,
        default: None,
        bind_type: None,
        generated: false,
        comment: None,
    };
    ("public".into(), table.into(), column)
}

/// The test connection over a metadata session without a server, holding
/// what `fill` puts in it. Filled before the session opens: the catalog asks
/// for the tables as soon as it does, and keeps what it was answered then.
fn fake_metadata(ui: &Ui, cx: &mut TestAppContext, fill: impl FnOnce(&jnana_db::FakeMeta)) -> std::sync::Arc<jnana_db::FakeMeta> {
    ui.settle_connection(cx);
    let id = profile().id;
    let fake = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, _| c.simulate_metadata(id)));
    fill(&fake);
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    cx.run_until_parked();
    fake
}

/// Answers the fake's reads until one of `ids` is drawn, and says which.
fn answered(ui: &Ui, cx: &mut TestAppContext, fake: &jnana_db::FakeMeta, ids: [&'static str; 2]) -> &'static str {
    for _ in 0..600 {
        fake.release();
        cx.run_until_parked();
        if let Some(id) = ui.look(cx, |w, _| ids.into_iter().find(|id| w.try_find(*id).is_some())) {
            return id;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("neither of {ids:?} was drawn");
}

#[gpui_kit::test]
fn a_related_table_opens_its_own_schema_tab_once(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let fake = fake_metadata(&ui, cx, |fake| {
        fake.set_columns(vec![column("orders", "id", true), column("orders", "customer_id", false), column("customers", "id", true)]);
        fake.set_foreign_keys(vec![jnana_db::ForeignKey {
            name: "orders_customer".into(),
            from: ("public".into(), "orders".into()),
            from_cols: vec!["customer_id".into()],
            to: ("public".into(), "customers".into()),
            to_cols: vec!["id".into()],
            on_delete: None,
        }]);
    });
    // On the map, or in the list where the tab is too narrow for it.
    let customers = ["schema-map-out-0", "schema-out-0"];

    open_schema(&ui, cx, "orders");
    let related = answered(&ui, cx, &fake, customers);
    ui.act(cx, |window, cx| window.double_click(related, cx));
    assert_eq!(front_schema(&ui, cx).as_deref(), Some("customers, schema"));
    assert_eq!(ui.workspace.read_with(cx, |ws, cx| ws.front_schema().map(|t| t.read(cx).connection())), Some(profile().id));
    let first = schema_id(&ui, cx);

    open_schema(&ui, cx, "orders");
    let related = answered(&ui, cx, &fake, customers);
    ui.act(cx, |window, cx| window.double_click(related, cx));
    assert_eq!(schema_id(&ui, cx), first, "the same one again");
    assert_eq!(schemas(&ui, cx), ["orders", "customers"]);
}

#[gpui_kit::test]
fn the_table_tabs_menu_shows_the_schema(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let orders = ui.open_table(cx, "public", "orders");
    ui.click(cx, gpui_kit::ElementId::from(("tab-menu", orders.entity_id().as_u64())));
    ui.act(cx, |window, cx| {
        window.render_frame(cx);
        let item = visible_label(window, "Show schema").bounds().center();
        window.pointer_move(item, None, cx);
        window.pointer_down(item, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(item, gpui_kit::MouseButton::Left, cx);
    });
    assert_eq!(front_schema(&ui, cx).as_deref(), Some("orders, schema"));
}

#[gpui_kit::test]
fn a_tables_row_in_the_palette_opens_its_schema(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    fake_metadata(&ui, cx, |fake| {
        fake.set_objects(vec![jnana_db::DbObject {
            schema: "public".into(),
            name: "orders".into(),
            kind: jnana_db::ObjectKind::Table,
            row_estimate: None,
            size_bytes: None,
        }]);
        fake.ungate_objects();
    });
    let catalog = cx.update(|cx| jnana_connections::SchemaCatalog::global(cx));
    cx.update(|cx| catalog.update(cx, |c, cx| c.ensure(id, jnana_db::MetaPriority::Soon, cx)));
    for _ in 0..400 {
        cx.run_until_parked();
        if cx.update(|cx| catalog.read(cx).get(id).is_some_and(|e| e.state == jnana_connections::CatalogState::Ready)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    ui.press(cx, "secondary-k");
    ui.type_text(cx, "#orders");
    ui.press(cx, "secondary-k");
    assert!(ui.look(cx, |w, _| has_visible_label(w, "Actions for orders")), "the table's row, with its actions");
    ui.click_label(cx, "Show schema");
    assert_eq!(front_schema(&ui, cx).as_deref(), Some("orders, schema"));
}

/// A query tab, then the schema tabs of two tables; the query tab in front.
fn a_query_tab_and_two_schema_tabs(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    // The blank tab the connection opened with.
    ui.press(cx, "secondary-w");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_sql_tab(profile().id, "SELECT 1;".into(), window, cx)));
    let query = ui.front(cx);
    open_schema(ui, cx, "orders");
    open_schema(ui, cx, "customers");
    let title = ui.title(cx, &query);
    let first = vec![title, "orders, schema".to_string(), "customers, schema".to_string()];
    assert_eq!(bar(ui, cx), first);
    // The first query tab in front again.
    run(ui, cx, ShellCommand::PrevQueryTab);
    run(ui, cx, ShellCommand::PrevQueryTab);
    assert_eq!(ui.front(cx), query);
    first
}

#[gpui_kit::test]
fn close_other_tabs_takes_the_schema_tabs_and_reopen_brings_them_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let before = a_query_tab_and_two_schema_tabs(&ui, cx);
    run(&ui, cx, ShellCommand::CloseOtherTabs);
    assert!(schemas(&ui, cx).is_empty());
    assert_eq!(bar(&ui, cx), before[..1]);
    ui.press(cx, "secondary-shift-t");
    ui.press(cx, "secondary-shift-t");
    assert_eq!(bar(&ui, cx), before, "each back in its place");
}

#[gpui_kit::test]
fn close_tabs_to_the_right_takes_the_schema_tabs_and_reopen_brings_them_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let before = a_query_tab_and_two_schema_tabs(&ui, cx);
    let front = ui.front(cx);
    ui.click(cx, gpui_kit::ElementId::from(("tab-menu", front.entity_id().as_u64())));
    ui.click_label(cx, "Close tabs to the right");
    assert!(schemas(&ui, cx).is_empty());
    assert_eq!(bar(&ui, cx), before[..1]);
    ui.press(cx, "secondary-shift-t");
    ui.press(cx, "secondary-shift-t");
    assert_eq!(bar(&ui, cx), before);
}

#[gpui_kit::test]
fn a_dragged_schema_tab_keeps_its_place_after_a_restart(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.press(cx, "secondary-w");
    ui.open_table(cx, "public", "orders");
    open_schema(&ui, cx, "orders");
    open_schema(&ui, cx, "customers");
    let customers = schema_id(&ui, cx);
    let moved = ui.workspace.update(cx, |ws, cx| {
        // What the strip's drop handler does (see tab_order.rs).
        ws.hover_tab_drag(customers, 2, Some(0));
        ws.finish_tab_drag(id, customers, cx)
    });
    cx.run_until_parked();
    assert!(moved);
    let order = bar(&ui, cx);
    assert_eq!(order, ["customers, schema", "orders", "orders, schema"]);

    // As session.txt keeps it, and reads it at the next start.
    let saved = ui.workspace.read_with(cx, |ws, cx| ws.saved_tabs_of(id, cx)).expect("open");
    let session = jnana::restore::SavedSession { connections: vec![saved], front: Some(id) };
    let read = SessionFile::parse(&session.to_text()).session;
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.restore_session(read, window, cx)));
    assert_eq!(bar(&ui, cx), order);
}

#[gpui_kit::test]
fn a_merge_keeps_one_schema_tab_a_table_and_undo_gives_each_its_own(cx: &mut TestAppContext) {
    use jnana_connections::ProfileStore;
    use jnana_connections::merge::{MergeChoice, MergePlan, PasswordPick};

    let ui = boot(cx);
    let kept = profile().id;
    let mut twin = profile().clone();
    twin.id = uuid::Uuid::new_v4();
    twin.name = "Shop twin".into();
    let dropped = twin.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(twin, cx)));
    open_schema(&ui, cx, "orders");
    for name in ["orders", "customers"] {
        let intent = Intent::OpenSchema { connection: dropped, schema: "public".into(), name: name.into() };
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx)));
    }
    let where_they_are = |ui: &Ui, cx: &mut TestAppContext| {
        let mut all: Vec<(uuid::Uuid, String)> = ui
            .workspace
            .read_with(cx, |ws, cx| ws.schema_tabs().iter().map(|t| (t.read(cx).connection(), t.read(cx).title().to_string())).collect());
        all.sort();
        all
    };
    let sorted = |mut all: Vec<(uuid::Uuid, String)>| {
        all.sort();
        all
    };

    ui.act(cx, |_, cx| {
        let plan = MergePlan::Ask { keep: kept, drop: dropped, differences: Vec::new(), password: PasswordPick::Kept };
        ProfileStore::global(cx).update(cx, |s, cx| s.merge(&plan, MergeChoice::Stricter { password: PasswordPick::Kept }, false, cx));
    });
    assert_eq!(where_they_are(&ui, cx), sorted(vec![(kept, "orders".into()), (kept, "customers".into())]));

    ui.act(cx, |_, cx| assert!(ProfileStore::global(cx).update(cx, |s, cx| s.undo_merge_of(kept, cx))));
    let apart = vec![(kept, "orders".to_string()), (dropped, "orders".to_string()), (dropped, "customers".to_string())];
    assert_eq!(where_they_are(&ui, cx), sorted(apart));

    // Leave the shared list as it was.
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.delete(dropped, cx)));
}

/// The test connection over a fake session listing `orders` and `customers`,
/// which `orders.customer_id` points to: the map can be drawn, and the
/// Database panel and the palette have the tables' rows.
fn shop(ui: &Ui, cx: &mut TestAppContext) -> std::sync::Arc<jnana_db::FakeMeta> {
    let fake = fake_metadata(ui, cx, |fake| {
        let table = |name: &str| jnana_db::DbObject {
            schema: "public".into(),
            name: name.into(),
            kind: jnana_db::ObjectKind::Table,
            row_estimate: None,
            size_bytes: None,
        };
        fake.set_objects(vec![table("orders"), table("customers")]);
        fake.ungate_objects();
        fake.set_columns(vec![column("orders", "id", true), column("orders", "customer_id", false), column("customers", "id", true)]);
        fake.set_foreign_keys(vec![jnana_db::ForeignKey {
            name: "orders_customer".into(),
            from: ("public".into(), "orders".into()),
            from_cols: vec!["customer_id".into()],
            to: ("public".into(), "customers".into()),
            to_cols: vec!["id".into()],
            on_delete: None,
        }]);
    });
    let id = profile().id;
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

/// With no click since the schema tab came to the front, an arrow moves its map.
fn the_keys_reach_the_map(ui: &Ui, cx: &mut TestAppContext, fake: &jnana_db::FakeMeta) {
    assert!(front_schema(ui, cx).is_some(), "a schema tab in front");
    answered(ui, cx, fake, ["schema-map-columns", "schema-map-columns"]);
    let left = |ui: &Ui, cx: &mut TestAppContext| ui.look(cx, |w, _| w.find("schema-map-columns").bounds().left());
    let before = left(ui, cx);
    ui.press(cx, "right");
    assert!(left(ui, cx) < before, "the arrow did not reach the map");
}

/// Right-clicks `orders` in the Database panel and picks `item`.
fn from_the_panel(ui: &Ui, cx: &mut TestAppContext, item: &str) {
    let node = ui.workspace.read_with(cx, |ws, cx| ws.explorer().read(cx).node_of("orders", cx)).expect("a row for orders");
    let row = gpui_kit::ElementId::Name(format!("explorer-row-{node}").into());
    ui.act(cx, |window, cx| window.right_click(row, cx));
    ui.click_label(cx, item);
}

/// Opens the panel's filter and types in it.
fn filter_the_panel(ui: &Ui, cx: &mut TestAppContext) {
    ui.click(cx, "explorer-filter");
    ui.type_text(cx, "ord");
}

#[gpui_kit::test]
fn opened_from_the_panels_menu_the_map_has_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let fake = shop(&ui, cx);
    from_the_panel(&ui, cx, "Show schema");
    the_keys_reach_the_map(&ui, cx, &fake);
}

#[gpui_kit::test]
fn opened_from_the_panels_menu_after_its_filter_the_map_has_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let fake = shop(&ui, cx);
    filter_the_panel(&ui, cx);
    from_the_panel(&ui, cx, "Show schema");
    the_keys_reach_the_map(&ui, cx, &fake);
}

#[gpui_kit::test]
fn opened_from_the_table_tabs_menu_the_map_has_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let fake = shop(&ui, cx);
    let orders = ui.open_table(cx, "public", "orders");
    ui.click(cx, gpui_kit::ElementId::from(("tab-menu", orders.entity_id().as_u64())));
    ui.act(cx, |window, cx| {
        window.render_frame(cx);
        let item = visible_label(window, "Show schema").bounds().center();
        window.pointer_move(item, None, cx);
        window.pointer_down(item, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(item, gpui_kit::MouseButton::Left, cx);
    });
    the_keys_reach_the_map(&ui, cx, &fake);
}

#[gpui_kit::test]
fn opened_from_the_palettes_command_the_map_has_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let fake = shop(&ui, cx);
    ui.open_table(cx, "public", "orders");
    ui.press(cx, "secondary-k");
    ui.type_text(cx, ">schema of orders");
    ui.press(cx, "enter");
    the_keys_reach_the_map(&ui, cx, &fake);
}

#[gpui_kit::test]
fn opened_from_a_tables_row_in_the_palette_the_map_has_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let fake = shop(&ui, cx);
    ui.press(cx, "secondary-k");
    ui.type_text(cx, "#orders");
    ui.press(cx, "secondary-k");
    ui.click_label(cx, "Show schema");
    the_keys_reach_the_map(&ui, cx, &fake);
}

#[gpui_kit::test]
fn a_related_tables_schema_tab_has_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let fake = shop(&ui, cx);
    open_schema(&ui, cx, "orders");
    let related = answered(&ui, cx, &fake, ["schema-map-out-0", "schema-out-0"]);
    ui.act(cx, |window, cx| window.double_click(related, cx));
    assert_eq!(front_schema(&ui, cx).as_deref(), Some("customers, schema"));
    the_keys_reach_the_map(&ui, cx, &fake);
}

#[gpui_kit::test]
fn a_schema_tab_that_comes_back_with_its_connection_has_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let fake = shop(&ui, cx);
    open_schema(&ui, cx, "orders");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    ui.settle_connection(cx);
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    cx.run_until_parked();
    the_keys_reach_the_map(&ui, cx, &fake);
}

/// Another tab's lost session says nothing to the schema tab or the tree,
/// which read on their own; with the whole connection lost both say so.
#[gpui_kit::test]
fn only_a_whole_lost_connection_is_told_over_the_schema_and_the_tree(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let fake = shop(&ui, cx);
    open_schema(&ui, cx, "orders");
    answered(&ui, cx, &fake, ["schema-map-columns", "schema-map-columns"]);
    let holder = ui.workspace.entity_id();
    let registry = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx));
    let (first, other) = cx.update(|cx| registry.update(cx, |c, cx| (c.open_session_for_test(id, 1, None, cx), c.open_session_for_test(id, 2, Some(holder), cx))));
    cx.update(|cx| registry.update(cx, |c, cx| c.lose_session_for_test(other, cx)));
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        assert!(!shown(w, "schema-lost") && !shown(w, "explorer-reconnect"), "read on, nothing said lost");
        assert!(shown(w, "schema-map-columns"));
    });
    cx.update(|cx| registry.update(cx, |c, cx| c.lose_session_for_test(first, cx)));
    cx.run_until_parked();
    ui.look(cx, |w, _| assert!(shown(w, "schema-lost") && shown(w, "explorer-reconnect"), "the whole connection"));
}

/// The panel's other two ways into a tab, which the schema tab didn't change.
#[gpui_kit::test]
fn a_table_or_a_query_opened_from_the_panel_has_the_keyboard(cx: &mut TestAppContext) {
    use gpui_kit::Focusable as _;
    let ui = boot(cx);
    let _fake = shop(&ui, cx);
    filter_the_panel(&ui, cx);
    from_the_panel(&ui, cx, "Show rows");
    let rows = ui.front(cx);
    assert!(ui.look(cx, |window, cx| rows.focus_handle(cx).contains_focused(window, cx)), "the table tab");

    from_the_panel(&ui, cx, "New query on orders");
    let query = ui.front(cx);
    assert_ne!(query, rows);
    assert!(ui.look(cx, |window, cx| query.focus_handle(cx).contains_focused(window, cx)), "the new query");
}

/// session.txt: the schema tab's line, a damaged one costing only itself. A
/// Jnana without the kind skips the line, as any line it doesn't know.
#[test]
fn session_txt_keeps_it_and_a_damaged_line_loses_only_itself() {
    let id = uuid::Uuid::new_v4();
    let text = format!("connection {id}\nschema {id} public\torders\nschema {id} damaged\nschema {id} \torders\ntable {id} public\torders\n");
    let file = SessionFile::parse(&text);
    let tabs = &file.session.connections[0].tabs;
    let schema = SavedTab::Schema { schema: "public".into(), name: "orders".into() };
    assert_eq!(tabs, &[schema, SavedTab::Table { schema: "public".into(), name: "orders".into(), state: None }]);
    assert_eq!(SessionFile::parse(&file.to_text()), file);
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
fn an_agent_sees_it_and_is_told_to_use_the_table_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    cx.update(|cx| {
        jnana::agents::hold_for_test("Claude Code", profile().id, cx);
        jnana::agents::connect_for_test("Claude Code", cx);
    });
    open_schema(&ui, cx, "orders");

    let listed = tool(&ui, cx, "list_tabs", json!({}));
    let files = listed["files"].as_array().unwrap_or_else(|| panic!("{listed}"));
    let entry = files.iter().find(|f| f["kind"] == "schema").unwrap_or_else(|| panic!("{listed}"));
    assert_eq!((entry["table"].as_str(), entry["title"].as_str()), (Some("public.orders"), Some("orders, schema")), "{entry}");
    for absent in ["transaction", "running", "tab_state", "path"] {
        assert!(entry.get(absent).is_none(), "{entry}");
    }

    let handle = entry["handle"].clone();
    for (name, args) in [
        ("read_file", json!({ "file": handle })),
        ("table_read", json!({ "file": "orders" })),
        ("table_query", json!({ "file": "orders, schema", "reason": "Look" })),
        ("read_terminal", json!({ "terminal": entry["id"] })),
    ] {
        let out = tool(&ui, cx, name, args);
        let said = out.to_string();
        assert!(said.contains("bad_args") && said.contains("schema tab of public.orders"), "{name}: {said}");
        assert!(said.contains("open_table") && said.contains("relations"), "{name}: {said}");
    }
    // A bare name with no table tab open: explain and export want the file
    // before they run, and are told the same.
    for name in ["explain", "export"] {
        let said = tool(&ui, cx, name, json!({ "file": "orders", "statement": 1, "reason": "Look" })).to_string();
        assert!(said.contains("bad_args") && said.contains("schema tab of public.orders"), "{name}: {said}");
    }
    assert_eq!(front_schema(&ui, cx).as_deref(), Some("orders, schema"), "nothing moved");
}

#[gpui_kit::test]
fn it_steps_with_the_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open_schema(&ui, cx, "orders");
    let id = schema_id(&ui, cx);
    run(&ui, cx, ShellCommand::PrevQueryTab);
    assert_eq!(front_schema(&ui, cx), None);
    run(&ui, cx, ShellCommand::NextQueryTab);
    assert_eq!(schema_id(&ui, cx), id);
    ui.press(cx, "secondary-[");
    assert_eq!(front_schema(&ui, cx), None);
    ui.press(cx, "secondary-]");
    assert_eq!(schema_id(&ui, cx), id);
}
