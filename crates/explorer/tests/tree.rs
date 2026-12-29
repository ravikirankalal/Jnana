//! Headless tests of the schema tree (module sweep, Dec 2026): the sidebar
//! on GPUI's test platform, over a simulated connection whose tables come
//! from jnana-db's `FakeMeta`. No database, no server.
//!
//! Covers what the unit tests of `model` and `favorites` can't: the tree as
//! the explorer builds it from the schema catalog (sections, counts, which
//! section opens, per engine), the filter box, a reload after DDL and after
//! Refresh, tables as leaf rows (no columns read), and a row's keys (copy name,
//! copy qualified name, ↵ and double-click open the table, ⌘D favorites).
//!
//! Run: `cargo test -p jnana-explorer --test tree`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, MouseButton, TestAppContext, WindowBounds, WindowOptions,
    px, size,
};
use jnana_connections::{ConnectionRegistry, ProfileStore};
use jnana_db::{ConnectionProfile, DbObject, Engine, FakeMeta, ObjectKind, SessionEvent};
use jnana_explorer::{Explorer, Intent};
use uuid::Uuid;

/// Settings in a temporary directory of this test process, so favorites and
/// profiles never touch the user's.
fn config_dir() {
    static DIR: OnceLock<()> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("jnana-explorer-tests-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create the test config dir");
        // SAFETY: set once, before any App of this process reads them.
        unsafe {
            std::env::set_var("JNANA_CONFIG_DIR", &dir);
            std::env::set_var("JNANA_NO_KEYCHAIN", "1");
            // No scan from `jnana_connections::init` (phase 11): it would run
            // on another thread and save what it finds into the config.
            std::env::set_var("JNANA_NO_DISCOVERY", "1");
            std::env::set_var("JNANA_NO_SESSION", "1");
            // Every test saves the same target into this one folder: the
            // launch merge would merge a test's own connection into another's
            // and leave its tree empty.
            std::env::set_var("JNANA_NO_LAUNCH_MERGE", "1");
        }
    });
}

fn table(schema: &str, name: &str) -> DbObject {
    DbObject { schema: schema.into(), name: name.into(), kind: ObjectKind::Table, row_estimate: None, size_bytes: None }
}

struct Tree {
    window: AnyWindowHandle,
    explorer: Entity<Explorer>,
    fake: Arc<FakeMeta>,
    id: Uuid,
    intents: Rc<RefCell<Vec<Intent>>>,
}

/// A window with the sidebar's tree over a connection of `engine` whose
/// tables are `objects`, once they are listed.
fn boot(cx: &mut TestAppContext, engine: Engine, objects: Vec<DbObject>) -> Tree {
    config_dir();
    cx.executor().allow_parking();
    let mut profile = ConnectionProfile::new(engine);
    profile.name = "shop (test)".into();
    let id = profile.id;
    let fake = cx.update(|cx| {
        gpui_kit::init(cx);
        jnana_ui::init(cx);
        jnana_connections::init(cx);
        jnana_explorer::init(cx);
        ProfileStore::global(cx).update(cx, |s, cx| s.save(profile, cx));
        ConnectionRegistry::global(cx).update(cx, |r, cx| {
            r.simulate_session(id, cx);
            let fake = r.simulate_metadata(id);
            fake.set_objects(objects);
            fake.release();
            r.set_active_for_test(id, cx);
            fake
        })
    });
    let (window, explorer) = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(320.), px(900.))))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Explorer::new(window, cx))).expect("open the test window")
    });
    let intents = Rc::new(RefCell::new(Vec::new()));
    let sink = intents.clone();
    cx.update(|cx| {
        cx.subscribe(&explorer, move |_, intent: &Intent, _| sink.borrow_mut().push(intent.clone())).detach();
    });
    let tree = Tree { window: window.into(), explorer, fake, id, intents };
    tree.settle(cx, "the tables to be listed", |rows| !rows.is_empty());
    tree
}

impl Tree {
    fn rows(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.explorer.read_with(cx, |e, cx| e.rows(cx))
    }

    /// Runs the app until `done` holds for the rows: the fake metadata
    /// answers on the jnana-db runtime's thread, which `run_until_parked`
    /// does not wait for.
    fn settle(&self, cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&[String]) -> bool) -> Vec<String> {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            cx.run_until_parked();
            let rows = self.rows(cx);
            if done(&rows) {
                return rows;
            }
            assert!(Instant::now() < until, "timed out waiting for {what}: {rows:#?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn act(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App)) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .expect("window is open");
        cx.run_until_parked();
    }

    /// The element id of the row `label`.
    fn row(&self, cx: &mut TestAppContext, label: &str) -> ElementId {
        let node = self.explorer.read_with(cx, |e, cx| e.node_of(label, cx)).unwrap_or_else(|| panic!("no row {label}"));
        ElementId::Name(format!("explorer-row-{node}").into())
    }

    /// Clicks the row `label` (it is selected and the tree focused).
    fn select(&self, cx: &mut TestAppContext, label: &str) {
        let row = self.row(cx, label);
        self.act(cx, |window, cx| window.click(row, cx));
    }

    fn press(&self, cx: &mut TestAppContext, key: &str) {
        self.act(cx, |window, cx| window.press(key, cx));
    }

    fn clipboard(&self, cx: &mut TestAppContext) -> Option<String> {
        cx.read_from_clipboard().and_then(|item| item.text())
    }

    /// Whether an element labelled `label` is drawn.
    fn shows_label(&self, cx: &mut TestAppContext, label: &str) -> bool {
        let mut found = false;
        self.act(cx, |window, _| found = window.find_all_by_label(label).iter().any(|e| e.visible()));
        found
    }

    /// Clicks the one visible element labelled `label` (a menu item),
    /// through pointer events at its center.
    fn click_label(&self, cx: &mut TestAppContext, label: &str) {
        let label = label.to_string();
        self.act(cx, move |window, cx| {
            let hits: Vec<_> = window.find_all_by_label(&label).into_iter().filter(|e| e.visible()).collect();
            assert_eq!(hits.len(), 1, "one visible {label:?}: {hits:?}");
            let at = hits[0].bounds().center();
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        });
    }
}

fn shop() -> Vec<DbObject> {
    vec![table("public", "orders"), table("public", "customers"), table("sales", "orders_2024")]
}

#[gpui_kit::test]
fn the_tree_lists_schemas_with_the_landing_one_first_and_open(cx: &mut TestAppContext) {
    let tree = boot(cx, Engine::Postgres, shop());
    // PostgreSQL lands in public: first and open, its tables by name; the
    // other schema closed, with its count.
    assert_eq!(tree.rows(cx), vec!["public · 2 objects", "  customers", "  orders", "sales · 1 object"]);
    tree.explorer.update(cx, |e, cx| e.toggle_row("sales", cx));
    assert_eq!(tree.rows(cx).last().map(String::as_str), Some("  orders_2024"), "a section opens on its caret");
}

/// Board "panel-marks": whatever its kind's mark, an object's name starts
/// where the others' do.
#[gpui_kit::test]
fn a_tables_a_views_and_a_materialized_views_names_line_up(cx: &mut TestAppContext) {
    let of = |name: &str, kind| DbObject { kind, ..table("public", name) };
    let objects = vec![table("public", "orders"), of("order_totals", ObjectKind::View), of("revenue", ObjectKind::MaterializedView)];
    let tree = boot(cx, Engine::Postgres, objects);
    tree.act(cx, |window, _| {
        let texts = gpui_kit::base::test_support::texts(window);
        let left = |name: &str| texts.iter().find(|t| t.text() == name).unwrap_or_else(|| panic!("{name} is drawn")).bounds().left();
        assert_eq!(left("order_totals"), left("orders"), "a view's name");
        assert_eq!(left("revenue"), left("orders"), "a materialized view's name");
    });
}

#[gpui_kit::test]
fn mysql_opens_its_one_database(cx: &mut TestAppContext) {
    // MySQL: databases are the containers; with one, it opens.
    let tree = boot(cx, Engine::MySql, vec![table("shop", "orders"), table("shop", "Customers")]);
    assert_eq!(tree.rows(cx), vec!["shop · 2 objects", "  Customers", "  orders"], "case-insensitive order");
}

#[gpui_kit::test]
fn oracle_without_a_known_schema_opens_the_first(cx: &mut TestAppContext) {
    let tree = boot(cx, Engine::Oracle, vec![table("JNANA", "ORDERS"), table("HR", "EMPLOYEES")]);
    assert_eq!(tree.rows(cx), vec!["HR · 1 object", "  EMPLOYEES", "JNANA · 1 object"]);
}

#[gpui_kit::test]
fn the_filter_narrows_every_schema_and_counts_what_matches(cx: &mut TestAppContext) {
    let tree = boot(cx, Engine::Postgres, shop());
    // The bar's Filter shows the field, focused (phase 21b).
    tree.act(cx, |window, cx| window.click("explorer-filter", cx));
    tree.act(cx, |window, cx| window.input("ORD", cx));
    // Case-insensitive; every matching section opens while filtering.
    assert_eq!(tree.rows(cx), vec!["public · 1 of 2", "  orders", "sales · 1 object", "  orders_2024"]);
    tree.act(cx, |window, cx| window.input("x", cx));
    assert!(tree.rows(cx).is_empty(), "nothing matches “ordx”: {:?}", tree.rows(cx));
}

/// "?" in an empty Database filter hands over to the command palette, which
/// searches every table and command; any other text filters the tree.
#[gpui_kit::test]
fn question_mark_in_the_filter_opens_the_palette(cx: &mut TestAppContext) {
    let tree = boot(cx, Engine::Postgres, shop());
    let opened = Rc::new(std::cell::Cell::new(0));
    let count = opened.clone();
    cx.update(|cx| {
        cx.on_action(move |_: &jnana_ui::actions::OpenPalette, _| count.set(count.get() + 1));
    });
    fn field(tree: &Tree, cx: &mut TestAppContext) -> Option<String> {
        let mut value = None;
        tree.act(cx, |window, _| value = window.find("explorer-field").value().map(str::to_string));
        value
    }
    tree.act(cx, |window, cx| window.click("explorer-filter", cx));
    tree.act(cx, |window, cx| window.input("x", cx));
    assert_eq!(field(&tree, cx).as_deref(), Some("x"), "an ordinary filter stays in the sidebar");
    assert_eq!(opened.get(), 0);
    tree.press(cx, "backspace");
    tree.act(cx, |window, cx| window.input("?", cx));
    assert_eq!(opened.get(), 1, "“?” hands over to the palette");
    assert_ne!(field(&tree, cx).as_deref(), Some("?"), "and leaves the filter empty");
}

#[gpui_kit::test]
fn ddl_and_refresh_reload_the_tree(cx: &mut TestAppContext) {
    let tree = boot(cx, Engine::Postgres, shop());
    // CREATE TABLE in a query tab of the connection: the catalog reloads
    // after a short wait and the tree shows the new table.
    tree.fake.set_objects(vec![table("public", "orders"), table("public", "customers"), table("public", "invoices"), table("sales", "orders_2024")]);
    cx.update(|cx| {
        ConnectionRegistry::global(cx).update(cx, |r, cx| {
            r.push_session_events(tree.id, vec![SessionEvent::DdlExecuted { statement: "CREATE TABLE invoices (id int)".into() }], cx)
        })
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(1));
    let rows = tree.settle(cx, "the new table", |rows| rows.iter().any(|r| r == "  invoices"));
    assert_eq!(rows[0], "public · 3 objects");
    assert!(rows.contains(&"  orders".to_string()), "the open schema stays open: {rows:?}");

    // Refresh (the header's button, F5): a dropped table goes.
    tree.fake.set_objects(vec![table("public", "orders"), table("sales", "orders_2024")]);
    tree.explorer.update(cx, |e, cx| e.refresh(cx));
    let rows = tree.settle(cx, "the refresh", |rows| rows.first().is_some_and(|r| r == "public · 1 object"));
    assert_eq!(rows, vec!["public · 1 object", "  orders", "sales · 1 object"]);
}

/// Tables and views are leaf rows (phase 21b): nothing opens under them and
/// no columns are read; their columns are in Table details.
#[gpui_kit::test]
fn a_table_is_a_leaf_row(cx: &mut TestAppContext) {
    let tree = boot(cx, Engine::Postgres, shop());
    let before = tree.rows(cx);
    tree.explorer.update(cx, |e, cx| e.toggle_row("orders", cx));
    cx.run_until_parked();
    assert_eq!(tree.rows(cx), before, "nothing opens under a table");
    assert_eq!(before, vec!["public · 2 objects", "  customers", "  orders", "sales · 1 object"]);
    assert!(!tree.fake.started().contains(&"public.orders".to_string()), "no columns read");
}

#[gpui_kit::test]
fn a_rows_keys_copy_open_and_favorite_it(cx: &mut TestAppContext) {
    let tree = boot(cx, Engine::Postgres, shop());
    tree.select(cx, "orders");
    // A click selects the table (the details pane follows it directly, not
    // through an intent).
    let selected = tree.explorer.read_with(cx, |e, cx| e.selected_object(cx).map(|(_, s, n)| (s.to_string(), n.to_string())));
    assert_eq!(selected, Some(("public".to_string(), "orders".to_string())));
    tree.press(cx, "secondary-c");
    assert_eq!(tree.clipboard(cx).as_deref(), Some("orders"));
    tree.press(cx, "secondary-shift-c");
    assert_eq!(tree.clipboard(cx).as_deref(), Some("public.orders"));

    tree.intents.borrow_mut().clear();
    tree.press(cx, "enter");
    let open = |i: &Intent| matches!(i, Intent::OpenTable { connection, schema, name } if *connection == tree.id && schema.as_ref() == "public" && name.as_ref() == "orders");
    assert!(tree.intents.borrow().iter().any(open), "↵ opens the table tab: {:?}", tree.intents.borrow());
    tree.intents.borrow_mut().clear();
    let row = tree.row(cx, "customers");
    tree.act(cx, |window, cx| window.double_click(row, cx));
    assert!(
        tree.intents.borrow().iter().any(|i| matches!(i, Intent::OpenTable { name, .. } if name.as_ref() == "customers")),
        "double-click opens it: {:?}",
        tree.intents.borrow()
    );

    // ⌘D: Favorites, first in the tree and open; ⌘D again removes it.
    tree.select(cx, "orders");
    tree.press(cx, "secondary-d");
    let rows = tree.rows(cx);
    assert_eq!(rows.first().map(String::as_str), Some("Favorites · 1 object"), "{rows:?}");
    assert_eq!(rows.get(1).map(String::as_str), Some("  orders"));
    tree.select(cx, "customers");
    tree.select(cx, "orders");
    tree.press(cx, "secondary-d");
    assert!(!tree.rows(cx).iter().any(|r| r.starts_with("Favorites")), "{:?}", tree.rows(cx));
}

#[gpui_kit::test]
fn the_context_menu_offers_a_query_on_the_table_and_quotes_its_name(cx: &mut TestAppContext) {
    let tree = boot(cx, Engine::Postgres, vec![table("public", "Order Items"), table("public", "orders")]);
    let row = tree.row(cx, "Order Items");
    tree.act(cx, |window, cx| window.right_click(row, cx));
    for label in ["Show rows","Table details", "New query on Order Items", "Copy name", "Copy qualified name"] {
        assert!(tree.shows_label(cx, label), "the menu has {label:?}");
    }
    tree.click_label(cx, "New query on Order Items");
    let sql = tree.intents.borrow().iter().find_map(|i| match i {
        Intent::OpenSql { sql, run, .. } => Some((sql.clone(), *run)),
        _ => None,
    });
    assert_eq!(sql, Some(("SELECT *\nFROM public.\"Order Items\"\nLIMIT 100".to_string(), false)), "the preview query, quoted, not run");

    // Copy qualified name quotes what needs it, for the engine.
    tree.select(cx, "Order Items");
    tree.press(cx, "secondary-shift-c");
    assert_eq!(tree.clipboard(cx).as_deref(), Some(r#"public."Order Items""#));
}

/// ⇧F10 opens the selected row's menu, the arrows reach its first entry, and
/// Esc gives the keyboard back to the tree.
#[gpui_kit::test]
fn shift_f10_opens_the_selected_rows_menu(cx: &mut TestAppContext) {
    let tree = boot(cx, Engine::Postgres, shop());
    tree.select(cx, "orders");
    tree.press(cx, "shift-f10");
    assert!(tree.shows_label(cx, "Show schema"), "the row's own menu");
    tree.press(cx, "escape");
    assert!(!tree.shows_label(cx, "Show schema"));
    tree.press(cx, "secondary-shift-c");
    assert_eq!(tree.clipboard(cx).as_deref(), Some("public.orders"), "the tree has the keyboard again");

    tree.intents.borrow_mut().clear();
    tree.press(cx, "shift-f10");
    tree.press(cx, "down");
    tree.press(cx, "enter");
    assert!(tree.intents.borrow().iter().any(|i| matches!(i, Intent::OpenTable { name, .. } if name.as_ref() == "orders")), "Show rows, the first entry");
}

#[gpui_kit::test]
fn the_context_menu_opens_a_tables_schema(cx: &mut TestAppContext) {
    let tree = boot(cx, Engine::Postgres, shop());
    let row = tree.row(cx, "orders");
    tree.act(cx, |window, cx| window.right_click(row, cx));
    tree.intents.borrow_mut().clear();
    tree.click_label(cx, "Show schema");
    let asked = tree.intents.borrow().iter().any(
        |i| matches!(i, Intent::OpenSchema { connection, schema, name } if *connection == tree.id && schema.as_ref() == "public" && name.as_ref() == "orders"),
    );
    assert!(asked, "{:?}", tree.intents.borrow());
}
