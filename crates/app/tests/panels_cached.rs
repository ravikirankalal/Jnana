//! Headless UI tests of the side panels' kept drawings: Table details and the
//! Database panel are not drawn again when something else in the window
//! changes (the schema map moving, a grid scrolling), and are when anything
//! they show changes.
//! No display and no database: see `common` for the fixtures.
//!
//! A change is followed by `run_until_parked` alone: `render_frame` (and so
//! `ui.look`) draws everything again, whatever is kept.
//!
//! Run: `cargo test -p jnana --test app panels_cached::`.

use crate::common::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use jnana::ShellCommand;
use jnana_connections::ConnectionRegistry;
use jnana_db::{ColumnInfo, DbObject, ObjectKind, TableDetails};
use jnana_ui::intent::Intent;

fn details(columns: usize) -> TableDetails {
    let mut details = TableDetails::empty("public", "orders", ObjectKind::Table);
    details.columns = (0..columns)
        .map(|n| ColumnInfo {
            name: format!("c{n}"),
            data_type: "integer".into(),
            nullable: false,
            primary_key: false,
            foreign_key: false,
            default: None,
            bind_type: None,
            generated: false,
            comment: None,
        })
        .collect();
    details
}

/// Both panels in sight: the tables of a connection listed in Database, and
/// Table details of a 200-column table beside its schema tab.
fn panels(cx: &mut TestAppContext) -> Ui {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    // Filled before the session opens: the catalog asks for the tables as soon
    // as it does, and keeps what it was answered then.
    let fake = cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, _| c.simulate_metadata(id)));
    let table = |name: &str| DbObject { schema: "public".into(), name: name.into(), kind: ObjectKind::Table, row_estimate: None, size_bytes: None };
    fake.set_objects(vec![table("orders"), table("customers")]);
    fake.ungate_objects();
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    cx.run_until_parked();
    let catalog = cx.update(|cx| jnana_connections::SchemaCatalog::global(cx));
    cx.update(|cx| catalog.update(cx, |c, cx| c.ensure(id, jnana_db::MetaPriority::Soon, cx)));
    for _ in 0..400 {
        cx.run_until_parked();
        if cx.update(|cx| catalog.read(cx).get(id).is_some_and(|e| e.state == jnana_connections::CatalogState::Ready)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let intent = Intent::OpenSchema { connection: id, schema: "public".into(), name: "orders".into() };
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx)));
    if !ui.workspace.read_with(cx, |ws, _| ws.is_inspector_visible()) {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(ShellCommand::ToggleDetails, window, cx)));
    }
    let inspector = ui.workspace.read_with(cx, |ws, _| ws.inspector().clone());
    cx.update(|cx| inspector.update(cx, |i, cx| i.show_loaded(id, details(200), cx)));
    cx.run_until_parked();
    let rows = ui.workspace.read_with(cx, |ws, cx| ws.explorer().read(cx).rows(cx));
    assert!(rows.iter().any(|r| r.trim() == "customers"), "Database lists the tables: {rows:?}");
    ui.look(cx, |w, _| {
        assert!(shown(w, "inspector-col-c0"), "Table details shows the columns");
        assert!(w.try_find("inspector-col-c199").is_none(), "only the rows in sight are built");
    });
    cx.run_until_parked();
    ui
}

/// How often (Table details, the Database panel) have been drawn.
fn drawn(ui: &Ui, cx: &mut TestAppContext) -> (usize, usize) {
    ui.workspace.read_with(cx, |ws, cx| (ws.inspector().read(cx).renders(), ws.explorer().read(cx).renders()))
}

/// Which of (Table details, the Database panel) `change` draws again, in the
/// frames it brings on its own.
fn redraws(ui: &Ui, cx: &mut TestAppContext, change: impl FnOnce(&Ui, &mut TestAppContext)) -> (bool, bool) {
    let before = drawn(ui, cx);
    change(ui, cx);
    cx.run_until_parked();
    let after = drawn(ui, cx);
    (after.0 > before.0, after.1 > before.1)
}

#[gpui_kit::test]
fn a_move_of_the_map_or_a_grid_draws_neither_panel_again(cx: &mut TestAppContext) {
    let ui = panels(cx);
    // The schema tab's own change, as its map moving is.
    let map = ui.workspace.read_with(cx, |ws, _| ws.front_schema()).expect("the schema tab in front");
    let out = redraws(&ui, cx, |_, cx| {
        for _ in 0..3 {
            map.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
        }
    });
    assert_eq!(out, (false, false), "the map");
    let out = redraws(&ui, cx, |ui, cx| ui.workspace.update(cx, |_, cx| cx.notify()));
    assert_eq!(out, (false, false), "the window");

    // A query tab's own change, as its grid scrolling is.
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_sql_tab(profile().id, "SELECT 1;".into(), window, cx)));
    let query = ui.front(cx);
    let out = redraws(&ui, cx, |_, cx| query.update(cx, |_, cx| cx.notify()));
    assert_eq!(out, (false, false), "the query tab");
}

#[gpui_kit::test]
fn table_details_is_drawn_again_for_what_it_shows(cx: &mut TestAppContext) {
    let ui = panels(cx);
    let inspector = ui.workspace.read_with(cx, |ws, _| ws.inspector().clone());
    let id = profile().id;

    let out = redraws(&ui, cx, |_, cx| cx.update(|cx| inspector.update(cx, |i, cx| i.show_loaded(id, details(3), cx))));
    assert!(out.0, "columns read again");
    let can = inspector.read_with(cx, |i, _| i.can_insert());
    let out = redraws(&ui, cx, |_, cx| cx.update(|cx| inspector.update(cx, |i, cx| i.set_can_insert(!can, cx))));
    assert_eq!(out, (true, false), "Insert offered or not");
    let out = redraws(&ui, cx, |_, cx| {
        cx.update(|cx| {
            inspector.update(cx, |i, cx| {
                let followed = i.object().map(|(_, schema, name)| jnana_explorer::TableName { schema: schema.clone(), name: name.clone() });
                let context = jnana_explorer::DetailsContext { connection: id, chosen: None, followed, from_tab: Some("orders".into()), front_table: None, open: Vec::new() };
                i.sync(Some(context), cx);
            })
        })
    });
    assert!(out.0, "the tab it says the table is from");
}

#[gpui_kit::test]
fn the_database_panel_is_drawn_again_for_what_it_shows(cx: &mut TestAppContext) {
    let ui = panels(cx);
    let explorer = ui.workspace.read_with(cx, |ws, _| ws.explorer().clone());
    let id = profile().id;

    let out = redraws(&ui, cx, |_, cx| {
        cx.update(|cx| explorer.update(cx, |e, cx| e.reveal_table(Some((id, "public".into(), "customers".into())), cx)))
    });
    assert!(out.1, "the row selected");
    let out = redraws(&ui, cx, |_, cx| cx.update(|cx| explorer.update(cx, |e, cx| e.set_open_tables(["public.customers".to_string()], cx))));
    assert!(out.1, "the tables open in a tab");
}

#[gpui_kit::test]
fn a_theme_switch_and_a_lost_connection_draw_both_again(cx: &mut TestAppContext) {
    let ui = panels(cx);
    let dark = cx.update(|cx| gpui_kit::component::ActiveTheme::theme(cx).is_dark());
    let other = if dark { jnana_db::ThemeMode::Light } else { jnana_db::ThemeMode::Dark };
    let out = redraws(&ui, cx, |_, cx| cx.update(|cx| jnana_ui::apply_theme_mode(other, None, cx)));
    assert_eq!(out, (true, true), "the theme");

    let id = profile().id;
    let out = redraws(&ui, cx, |_, cx| cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.disconnect(id, cx))));
    assert_eq!(out, (true, true), "the connection gone");
}
