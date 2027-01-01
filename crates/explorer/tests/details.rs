//! Headless tests of Table details (docs/PHASE38.md) through the drawn panel:
//! a chosen table that stays, the list of tables, parts read only when shown,
//! a failed read, no connection, a dropped table, Frequently used, keys,
//! comments and Copy all names. A simulated connection; no database.
//!
//! Run: `cargo test -p jnana-explorer --test details`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, MouseButton, ScrollDelta, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, point, px,
    size,
};
use jnana_connections::{ConnectionRegistry, ProfileStore, StatementLog};
use jnana_db::{ColumnInfo, ConnectionProfile, ConstraintInfo, ConstraintKind, DbObject, DetailsPart, Engine, FakeMeta, ObjectKind, TableDetails};
use jnana_explorer::{DetailsContext, Inspector, Intent, TableName};
use uuid::Uuid;

/// Settings and History in a temporary directory of this test process.
fn config_dir() {
    static DIR: OnceLock<()> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("jnana-details-tests-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create the test config dir");
        // SAFETY: set once, before any App of this process reads them.
        unsafe {
            std::env::set_var("JNANA_CONFIG_DIR", &dir);
            std::env::set_var("JNANA_NO_KEYCHAIN", "1");
            std::env::set_var("JNANA_NO_DISCOVERY", "1");
            std::env::set_var("JNANA_NO_SESSION", "1");
            std::env::set_var("JNANA_NO_LAUNCH_MERGE", "1");
        }
    });
}

fn object(name: &str) -> DbObject {
    DbObject { schema: "public".into(), name: name.into(), kind: ObjectKind::Table, row_estimate: None, size_bytes: None }
}

fn named(name: &str) -> TableName {
    TableName { schema: "public".into(), name: name.to_string().into() }
}

fn column(name: &str) -> ColumnInfo {
    ColumnInfo {
        name: name.into(),
        data_type: "integer".into(),
        nullable: false,
        primary_key: false,
        foreign_key: false,
        default: None,
        bind_type: None,
        generated: false,
        comment: None,
    }
}

struct Pane {
    window: AnyWindowHandle,
    inspector: Entity<Inspector>,
    fake: Arc<FakeMeta>,
    id: Uuid,
    intents: Rc<RefCell<Vec<Intent>>>,
}

/// A window with the panel over a PostgreSQL connection holding `tables`.
fn boot(cx: &mut TestAppContext, tables: &[&str]) -> Pane {
    config_dir();
    cx.executor().allow_parking();
    let mut profile = ConnectionProfile::new(Engine::Postgres);
    profile.name = "shop (test)".into();
    let id = profile.id;
    let objects: Vec<DbObject> = tables.iter().map(|name| object(name)).collect();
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
    let (window, inspector) = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(390.), px(800.))))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Inspector::new(window, cx))).expect("open the test window")
    });
    let intents = Rc::new(RefCell::new(Vec::new()));
    let sink = intents.clone();
    cx.update(|cx| {
        cx.subscribe(&inspector, move |_, intent: &Intent, _| sink.borrow_mut().push(intent.clone())).detach();
    });
    Pane { window: window.into(), inspector, fake, id, intents }
}

impl Pane {
    fn act(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App)) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .expect("window is open");
        cx.run_until_parked();
    }

    fn sync(&self, cx: &mut TestAppContext, chosen: Option<&str>, followed: &str, front: Option<&str>) {
        let context = DetailsContext {
            connection: self.id,
            chosen: chosen.map(named),
            followed: Some(named(followed)),
            front_table: front.map(named),
            open: front.map(named).into_iter().collect(),
        };
        cx.update(|cx| self.inspector.update(cx, |i, cx| i.sync(Some(context), cx)));
        self.act(cx, |_, _| {});
    }

    fn loaded(&self, cx: &mut TestAppContext, details: TableDetails) {
        cx.update(|cx| self.inspector.update(cx, |i, cx| i.show_loaded(self.id, details, cx)));
        self.act(cx, |_, _| {});
    }

    fn there(&self, cx: &mut TestAppContext, id: &str) -> bool {
        let id = ElementId::Name(id.to_string().into());
        let mut found = false;
        self.act(cx, |window, _| found = window.try_find(id).is_some());
        found
    }

    /// Waits for what the fake answers on its own thread.
    fn wait(&self, cx: &mut TestAppContext, id: &str) {
        let until = Instant::now() + Duration::from_secs(5);
        while !self.there(cx, id) {
            assert!(Instant::now() < until, "{id} never came");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn said(&self, cx: &mut TestAppContext, id: &str) -> String {
        let id = ElementId::Name(id.to_string().into());
        let mut said = String::new();
        self.act(cx, |window, _| {
            let found = window.find(id);
            said = found.label().or_else(|| found.value()).unwrap_or_default().to_string();
        });
        said
    }

    fn click(&self, cx: &mut TestAppContext, id: &str) {
        let id = ElementId::Name(id.to_string().into());
        self.act(cx, |window, cx| window.click(id, cx));
    }

    fn press(&self, cx: &mut TestAppContext, key: &str) {
        self.act(cx, |window, cx| window.press(key, cx));
    }

    fn told(&self) -> Vec<Intent> {
        self.intents.borrow().clone()
    }
}

fn orders(columns: usize) -> TableDetails {
    let mut details = TableDetails::empty("public", "orders", ObjectKind::Table);
    details.columns = (0..columns).map(|n| column(&format!("c{n}"))).collect();
    details
}

#[gpui_kit::test]
fn a_chosen_table_stays_and_says_so_until_tabs_are_followed_again(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders", "customers"]);
    pane.sync(cx, None, "orders", Some("orders"));
    assert!(!pane.there(cx, "inspector-why"), "plain: the front tab's own");
    pane.sync(cx, Some("customers"), "orders", Some("orders"));
    assert_eq!(pane.said(cx, "inspector-why"), "Stays on customers. The tab in front is orders.");
    // The head has its one command: rows and Edit schema are in the menus.
    assert!(pane.there(cx, "inspector-refresh") && !pane.there(cx, "inspector-open-rows") && !pane.there(cx, "inspector-edit-schema"));
    assert!(pane.inspector.read_with(cx, |i, _| i.kept()));
    pane.click(cx, "inspector-follow");
    assert_eq!(pane.told(), vec![Intent::FollowTabs { connection: pane.id }]);
}

#[gpui_kit::test]
fn the_list_is_walked_with_the_arrows_and_enter_chooses(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders", "customers", "couriers"]);
    pane.sync(cx, None, "orders", Some("orders"));
    pane.click(cx, "inspector-header-choose");
    pane.wait(cx, "inspector-choice-0");
    pane.act(cx, |window, cx| window.input("cou", cx));
    pane.press(cx, "enter");
    let chosen = Intent::ChooseDetails { connection: pane.id, schema: "public".into(), name: "couriers".into() };
    assert_eq!(pane.told(), vec![chosen]);
    assert!(!pane.there(cx, "inspector-list"), "the list closes");
    pane.click(cx, "inspector-header-choose");
    pane.press(cx, "escape");
    assert!(!pane.there(cx, "inspector-list"));
    // A press beside the list, or on the name again, closes it too.
    for beside in ["inspector-list-beside", "inspector-header-choose"] {
        pane.click(cx, "inspector-header-choose");
        assert!(pane.there(cx, "inspector-list"));
        pane.click(cx, beside);
        assert!(!pane.there(cx, "inspector-list"), "{beside}");
    }
}

#[gpui_kit::test]
fn five_thousand_tables_are_listed_by_the_lines_in_sight(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..5_000).map(|n| format!("t{n:05}")).collect();
    let tables: Vec<&str> = names.iter().map(String::as_str).collect();
    let pane = boot(cx, &tables);
    pane.sync(cx, None, "t00000", None);
    pane.click(cx, "inspector-header-choose");
    pane.wait(cx, "inspector-choice-1");
    assert!(!pane.there(cx, "inspector-choice-200"), "only the lines in sight are built");
}

#[gpui_kit::test]
fn a_part_is_read_when_it_is_first_shown(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders"]);
    pane.sync(cx, None, "orders", None);
    let until = Instant::now() + Duration::from_secs(5);
    while !pane.inspector.read_with(cx, |i, _| i.has_read(DetailsPart::Columns)) {
        assert!(Instant::now() < until, "the columns never came");
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
    assert!(!pane.inspector.read_with(cx, |i, _| i.has_read(DetailsPart::Indexes) || i.has_read(DetailsPart::Ddl)));
    assert!(pane.fake.started().iter().any(|read| read == "public.orders"));
}

#[gpui_kit::test]
fn a_failed_read_says_what_and_tries_again(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders"]);
    pane.fake.lose_connection();
    pane.sync(cx, None, "orders", None);
    pane.wait(cx, "inspector-failed-error");
    assert_eq!(pane.said(cx, "inspector-failed-error"), "Couldn’t read the columns of orders");
    pane.click(cx, "inspector-failed-fix");
    let until = Instant::now() + Duration::from_secs(5);
    while pane.there(cx, "inspector-failed-error") || pane.there(cx, "inspector-loading") {
        assert!(Instant::now() < until, "the read never came back");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui_kit::test]
fn with_no_connection_the_panel_offers_to_connect(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders"]);
    let elsewhere = Uuid::new_v4();
    let context = DetailsContext { connection: elsewhere, chosen: None, followed: Some(named("orders")), front_table: None, open: Vec::new() };
    cx.update(|cx| pane.inspector.update(cx, |i, cx| i.sync(Some(context), cx)));
    pane.click(cx, "inspector-connect");
    assert_eq!(pane.told(), vec![Intent::OpenConnection(elsewhere)]);
}

#[gpui_kit::test]
fn a_chosen_table_that_was_dropped_is_said(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders"]);
    pane.sync(cx, None, "orders", None);
    pane.click(cx, "inspector-header-choose");
    pane.wait(cx, "inspector-choice-0");
    pane.press(cx, "escape");
    pane.sync(cx, Some("legacy"), "orders", None);
    pane.wait(cx, "inspector-gone-follow");
}

#[gpui_kit::test]
fn the_columns_used_most_stand_on_top_and_fold(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders"]);
    let history = cx.update(|cx| StatementLog::global(cx).read(cx).history()).expect("history");
    for _ in 0..2 {
        history.record_column_use(pane.id, "public", "orders", &["c7".to_string()]);
    }
    history.record_column_use(pane.id, "public", "orders", &["c3".to_string(), "gone".to_string()]);
    history.flush();
    pane.loaded(cx, orders(14));
    pane.wait(cx, "inspector-used-c7");
    assert!(pane.there(cx, "inspector-used-c3") && !pane.there(cx, "inspector-used-gone"));
    pane.click(cx, "inspector-often");
    assert!(!pane.there(cx, "inspector-used-c7"), "folded");
    assert!(pane.there(cx, "inspector-all"));
    assert_eq!(pane.told(), vec![Intent::FoldFrequentlyUsed(true)]);
}

#[gpui_kit::test]
fn all_columns_folds_and_both_headings_stay_in_sight(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders"]);
    let history = cx.update(|cx| StatementLog::global(cx).read(cx).history()).expect("history");
    history.record_column_use(pane.id, "public", "orders", &["c7".to_string()]);
    history.flush();
    pane.loaded(cx, orders(200));
    pane.wait(cx, "inspector-used-c7");
    // The list scrolls; the headings and the upper lines don't.
    pane.act(cx, |window, cx| window.scroll("inspector-col-c3", ScrollDelta::Pixels(point(px(0.), px(-20_000.))), cx));
    assert!(pane.there(cx, "inspector-col-c199"), "scrolled to the end");
    assert!(pane.there(cx, "inspector-often") && pane.there(cx, "inspector-all") && pane.there(cx, "inspector-used-c7"));
    pane.click(cx, "inspector-all");
    assert!(!pane.there(cx, "inspector-col-c199"), "All columns is folded");
    assert!(pane.there(cx, "inspector-used-c7"), "Frequently used stays");
    assert_eq!(pane.told(), vec![Intent::FoldAllColumns(true)]);
    // While something is typed there are no sections and no folds.
    pane.click(cx, "inspector-places-filter");
    pane.act(cx, |window, cx| window.input("c19", cx));
    assert!(pane.there(cx, "inspector-col-c19"), "a filter shows hits though folded");
    assert!(!pane.there(cx, "inspector-all") && !pane.there(cx, "inspector-often"));
}

/// Pins, in one test: it alone writes this binary's favorites file.
#[gpui_kit::test]
fn a_pinned_column_stands_first_on_any_table_and_is_kept(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders"]);
    let history = cx.update(|cx| StatementLog::global(cx).read(cx).history()).expect("history");
    history.record_column_use(pane.id, "public", "orders", &["c7".to_string()]);
    history.flush();
    pane.loaded(cx, orders(14));
    pane.wait(cx, "inspector-used-c7");
    // Each command says its own column, and takes a press while it is out of
    // sight, as a screen reader sends one: down and up at its middle.
    assert_eq!(pane.said(cx, "inspector-pin-c9"), "Pin c9");
    assert_eq!(pane.said(cx, "inspector-copy-name-c9"), "Copy name c9");
    assert_eq!(pane.said(cx, "inspector-insert-c9"), "Insert c9 at the cursor");
    let pin = ElementId::Name("inspector-pin-c9".into());
    pane.act(cx, |window, cx| {
        let at = window.find(pin).bounds().center();
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
    assert!(pane.there(cx, "inspector-used-c9"));
    // The menu.
    let row = ElementId::Name("inspector-col-c3".into());
    pane.act(cx, |window, cx| window.right_click(row, cx));
    pane.act(cx, |window, cx| {
        let item = window.find_all_by_label("Pin column").into_iter().find(|e| e.visible()).expect("the menu's item");
        let at = item.bounds().center();
        window.pointer_move(at, None, cx);
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
    let mut top = |id: &str| {
        let id = ElementId::Name(id.to_string().into());
        let mut top = px(0.);
        pane.act(cx, |window, _| top = window.find(id).bounds().top());
        top
    };
    let (c9, c3, c7) = (top("inspector-used-c9"), top("inspector-used-c3"), top("inspector-used-c7"));
    assert!(c9 < c3 && c3 < c7, "pinned in the order pinned, then those used most");
    assert_eq!(pane.inspector.read_with(cx, |i, _| i.pinned()), ["c9", "c3"]);
    pane.click(cx, "inspector-used-pin-c9");
    assert!(!pane.there(cx, "inspector-used-c9"), "unpinned");
    // A column that is gone isn't shown; its pin is kept.
    pane.loaded(cx, orders(2));
    assert!(!pane.there(cx, "inspector-often") && pane.inspector.read_with(cx, |i, _| i.pinned().is_empty()));
    // With a pin the section stands on a small table too, folds and all.
    pane.loaded(cx, orders(4));
    assert!(pane.there(cx, "inspector-used-c3") && pane.there(cx, "inspector-all"));
    // What the next start reads.
    let store = jnana_db::Store::open_default().expect("the test's store");
    let kept = store.load_favorites().expect("read");
    assert_eq!(kept.pinned_columns(pane.id, "public", "orders").collect::<Vec<_>>(), ["c3"]);
    // Its connection deleted: the panel lets the table go.
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.delete(pane.id, cx)));
    pane.wait(cx, "inspector-nothing-title");
}

#[gpui_kit::test]
fn a_table_of_few_columns_ignores_the_folds(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders"]);
    cx.update(|cx| {
        pane.inspector.update(cx, |i, cx| {
            i.set_often_folded(true, cx);
            i.set_all_folded(true, cx);
        })
    });
    pane.loaded(cx, orders(3));
    assert!(pane.there(cx, "inspector-col-c2"));
    assert!(!pane.there(cx, "inspector-often") && !pane.there(cx, "inspector-all"));
    // The filter is there all the same.
    pane.click(cx, "inspector-places-filter");
    pane.act(cx, |window, cx| window.input("c1", cx));
    assert!(pane.there(cx, "inspector-col-c1") && !pane.there(cx, "inspector-col-c2"));
}

/// The columns' filter stands behind the button at the tabs' end: the field
/// takes the tabs' row, with the keyboard; the button, Esc and ⌘F; another
/// table closes it.
#[gpui_kit::test]
fn the_filter_opens_in_the_tabs_row_and_closes_again(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders", "customers"]);
    pane.loaded(cx, orders(3));
    let open = |cx: &mut TestAppContext| pane.there(cx, "inspector-places-field");
    let all = |cx: &mut TestAppContext| (0..3).all(|n| pane.there(cx, &format!("inspector-col-c{n}")));
    assert!(!open(cx) && pane.there(cx, "inspector-places-tab-0"), "no field until it is asked for");

    pane.click(cx, "inspector-places-filter");
    assert!(open(cx) && !pane.there(cx, "inspector-places-tab-0"), "in the tabs' place");
    pane.act(cx, |window, cx| window.input("c1", cx));
    assert!(pane.there(cx, "inspector-col-c1") && !pane.there(cx, "inspector-col-c2"));
    pane.click(cx, "inspector-places-filter");
    assert!(!open(cx) && all(cx), "a second press, and every column is back");

    pane.click(cx, "inspector-places-filter");
    pane.act(cx, |window, cx| window.input("c1", cx));
    pane.press(cx, "escape");
    assert!(!open(cx) && all(cx), "Esc");

    // The keyboard is in the panel now: ⌘F opens it there.
    pane.press(cx, "secondary-f");
    assert!(open(cx), "⌘F");
    pane.act(cx, |window, cx| window.input("c1", cx));
    pane.loaded(cx, TableDetails::empty("public", "customers", ObjectKind::Table));
    assert!(!open(cx), "another table");

    // Nothing to filter on the other places.
    pane.click(cx, "inspector-places-tab-2");
    assert!(!pane.there(cx, "inspector-places-filter"));
}

/// Away from the columns the arrows are the view's own: in the definition
/// they move its cursor and choose no column.
#[gpui_kit::test]
fn the_arrows_choose_no_column_from_the_definition(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders"]);
    let mut details = orders(3);
    details.ddl = Ok("CREATE TABLE orders (\n  c0 integer\n);".into());
    pane.loaded(cx, details);
    pane.click(cx, "inspector-places-tab-2");
    // Into the definition's text.
    pane.act(cx, |window, cx| window.click_at("inspector", point(px(100.), px(200.)), cx));
    pane.press(cx, "down");
    pane.press(cx, "enter");
    pane.click(cx, "inspector-places-tab-0");
    assert!(!pane.there(cx, "inspector-in-hand"), "no column was chosen");
}

/// The names of the panel's places, as a screen reader says them.
fn places(pane: &Pane, cx: &mut TestAppContext) -> Vec<String> {
    let mut said = Vec::new();
    pane.act(cx, |window, _| {
        said = window.find_all_by_role(gpui_kit::Role::Tab).iter().filter_map(|tab| tab.label().map(str::to_string)).collect();
    });
    said
}

#[gpui_kit::test]
fn the_chosen_place_stays_when_another_table_comes(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders", "customers", "paid"]);
    let on = |cx: &mut TestAppContext| pane.inspector.read_with(cx, |i, _| i.shown().0);
    pane.loaded(cx, orders(2));
    // With no keys there is no count.
    assert_eq!(places(&pane, cx), ["Columns", "Keys & indexes", "DDL"]);
    pane.click(cx, "inspector-places-tab-1");
    assert_eq!(on(cx), "keys");
    pane.loaded(cx, TableDetails::empty("public", "customers", ObjectKind::Table));
    assert_eq!(on(cx), "keys", "another table, the same place");
    // A view has no keys: its columns, until a table comes.
    pane.loaded(cx, TableDetails::empty("public", "paid", ObjectKind::View));
    assert_eq!(on(cx), "columns");
    assert_eq!(places(&pane, cx), ["Columns", "DDL"]);
    pane.loaded(cx, orders(2));
    assert_eq!(on(cx), "keys");
}

/// A low window, many columns and a chosen one with much to say: the list
/// gives way, and nothing is drawn over the chosen column or the foot.
#[gpui_kit::test]
fn in_a_low_window_the_list_gives_way_to_what_stands_under_it(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders"]);
    let mut details = orders(60);
    details.columns[0].comment = Some("Who ordered, and when. ".repeat(30));
    details.comment = Some("One line per order".into());
    details.row_estimate = Some(12_000);
    details.size_bytes = Some(2_400_000);
    pane.loaded(cx, details);
    pane.click(cx, "inspector-col-c0-name");
    VisualTestContext::from_window(pane.window, cx).simulate_resize(size(px(390.), px(360.)));
    cx.run_until_parked();
    pane.act(cx, |window, _| {
        let bounds = |id: &'static str| window.find(id).bounds();
        let (list, chosen, foot) = (bounds("inspector-columns-room"), bounds("inspector-in-hand"), bounds("inspector-table-comment"));
        assert!(list.size.height > px(0.), "{list:?}");
        assert!(list.bottom() <= chosen.top(), "the list ends above the chosen column: {list:?} {chosen:?}");
        assert!(chosen.bottom() <= foot.top(), "the chosen column ends above the foot: {chosen:?} {foot:?}");
        assert!(foot.bottom() <= px(360.), "the foot is on screen: {foot:?}");
    });
}

#[gpui_kit::test]
fn a_foreign_key_shows_where_it_leads_and_goes_there(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders", "customers"]);
    let mut details = orders(2);
    details.columns[1].name = "customer_id".into();
    details.columns[1].comment = Some("Who ordered".into());
    details.comment = Some("One line per order".into());
    details.constraints = vec![ConstraintInfo {
        name: "orders_customer_fk".into(),
        kind: ConstraintKind::ForeignKey,
        columns: vec!["customer_id".into()],
        definition: "FOREIGN KEY (customer_id) REFERENCES customers(id)".into(),
        references: Some("customers(id)".into()),
        on_delete: Some("CASCADE".into()),
    }];
    pane.loaded(cx, details);
    // On the name: the line's middle is the way to the other table.
    pane.click(cx, "inspector-col-customer_id-name");
    assert!(pane.there(cx, "inspector-in-hand"));
    assert_eq!(pane.said(cx, "inspector-table-comment"), "Comment: One line per order");
    pane.click(cx, "inspector-col-customer_id-leads");
    let chosen = Intent::ChooseDetails { connection: pane.id, schema: "public".into(), name: "customers".into() };
    assert_eq!(pane.told(), vec![chosen]);
}

#[gpui_kit::test]
fn two_hundred_columns_are_filtered_and_copied(cx: &mut TestAppContext) {
    let pane = boot(cx, &["orders"]);
    pane.loaded(cx, orders(200));
    assert!(!pane.there(cx, "inspector-col-c199"), "only the lines in sight are built");
    pane.click(cx, "inspector-copy-names");
    let copied = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
    assert!(copied.starts_with("c0, c1, ") && copied.ends_with("c199"));
}
