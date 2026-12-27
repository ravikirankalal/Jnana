//! Headless tests of the schema tab, through the screen: each of the plan's
//! hard cases, a failed read, the map and the list, choosing and opening, and
//! nothing read before the first draw.
//!
//! Not here: the map's own drawing and keys (`jnana_ui::system::SchemaMap`),
//! the tab in the window (the app's tests).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Context, ElementId, Entity, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window, div, px, size,
};
use jnana_connections::{ConnectionRegistry, ProfileStore};
use jnana_db::{CatalogColumn, ColumnInfo, ConnectionProfile, Engine, FakeMeta, ForeignKey};

use crate::{SchemaTab, SchemaTabEvent};

fn column(schema: &str, table: &str, name: &str, primary: bool) -> CatalogColumn {
    let column = ColumnInfo {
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
    (schema.into(), table.into(), column)
}

fn columns() -> Vec<CatalogColumn> {
    let mut all = vec![
        column("public", "orders", "id", true),
        column("public", "orders", "customer_id", false),
        column("public", "orders", "billed_to", false),
        column("public", "orders", "parent_id", false),
    ];
    for table in ["customers", "order_items", "refunds", "returns", "shipments", "notes", "events", "audits"] {
        all.push(column("public", table, "id", true));
        all.push(column("public", table, "order_id", false));
    }
    all.push(column("audit", "logins", "id", true));
    all
}

fn key(from: (&str, &str), column: &str, to: (&str, &str)) -> ForeignKey {
    ForeignKey {
        name: format!("{}_{column}", from.1),
        from: (from.0.into(), from.1.into()),
        from_cols: vec![column.into()],
        to: (to.0.into(), to.1.into()),
        to_cols: vec!["id".into()],
        on_delete: None,
    }
}

const ORDERS: (&str, &str) = ("public", "orders");
const CUSTOMERS: (&str, &str) = ("public", "customers");

fn shop() -> Vec<ForeignKey> {
    vec![key(ORDERS, "customer_id", CUSTOMERS), key(("public", "order_items"), "order_id", ORDERS)]
}

/// The window's only view: the tab, drawn once `shown`.
struct Holder {
    tab: Entity<SchemaTab>,
    shown: bool,
}

impl Render for Holder {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.shown.then(|| self.tab.clone()))
    }
}

struct Orders {
    holder: Entity<Holder>,
    tab: Entity<SchemaTab>,
    fake: Arc<FakeMeta>,
    events: Rc<RefCell<Vec<SchemaTabEvent>>>,
    vcx: VisualTestContext,
    _subscription: gpui_kit::Subscription,
}

fn setup(cx: &mut TestAppContext) {
    static CONFIG: OnceLock<PathBuf> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("jnana-schema-tests-{}", std::process::id()));
        // SAFETY: set once, before any App of this process reads them.
        unsafe {
            std::env::set_var("JNANA_CONFIG_DIR", &dir);
            std::env::set_var("JNANA_NO_KEYCHAIN", "1");
            std::env::set_var("JNANA_NO_DISCOVERY", "1");
        }
        dir
    });
    cx.update(|cx| {
        gpui_kit::init(cx);
        jnana_ui::init(cx);
        jnana_connections::init(cx);
    });
}

/// public.orders' schema tab, not yet drawn, over a metadata session holding
/// `columns` and `keys`.
fn held(cx: &mut TestAppContext, columns: Vec<CatalogColumn>, keys: Vec<ForeignKey>) -> Orders {
    setup(cx);
    cx.executor().allow_parking();
    let profile = ConnectionProfile::new(Engine::Postgres);
    let id = profile.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let fake = cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, _| r.simulate_metadata(id)));
    fake.set_columns(columns);
    fake.set_foreign_keys(keys);
    let (handle, holder) = cx
        .update(|cx| {
            gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                let tab = cx.new(|cx| SchemaTab::new(id, "public".into(), "orders".into(), window, cx));
                cx.new(|_| Holder { tab, shown: false })
            })
        })
        .expect("open the test window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.simulate_resize(size(px(1300.), px(800.)));
    let tab = holder.read_with(&vcx, |h, _| h.tab.clone());
    let events: Rc<RefCell<Vec<SchemaTabEvent>>> = Rc::default();
    let heard = events.clone();
    let subscription = vcx.update(|_, cx| cx.subscribe(&tab, move |_, event: &SchemaTabEvent, _| heard.borrow_mut().push(event.clone())));
    Orders { holder, tab, fake, events, vcx, _subscription: subscription }
}

/// The tab drawn, its reads answered.
fn orders(cx: &mut TestAppContext, columns: Vec<CatalogColumn>, keys: Vec<ForeignKey>) -> Orders {
    let mut t = held(cx, columns, keys);
    t.show();
    t
}

impl Orders {
    fn frames(&mut self) {
        for _ in 0..3 {
            self.vcx.update(|window, cx| window.render_frame(cx));
            self.vcx.run_until_parked();
        }
    }

    fn show(&mut self) {
        self.holder.update(&mut self.vcx, |h, cx| {
            h.shown = true;
            cx.notify();
        });
        self.fake.release();
        self.frames();
    }

    fn there(&mut self, id: &str) -> bool {
        let id = ElementId::Name(id.to_string().into());
        self.vcx.update(|window, _| window.try_find(id).is_some())
    }

    fn wait_for(&mut self, id: &str) {
        let until = Instant::now() + Duration::from_secs(5);
        while !self.there(id) {
            assert!(Instant::now() < until, "timed out waiting for {id}");
            std::thread::sleep(Duration::from_millis(5));
            self.frames();
        }
    }

    fn said(&mut self, id: &str) -> String {
        let id = ElementId::Name(id.to_string().into());
        self.vcx.update(|window, _| window.find(id).label().unwrap_or_default().to_string())
    }

    fn click(&mut self, id: &str) {
        let id = ElementId::Name(id.to_string().into());
        self.vcx.update(|window, cx| window.click(id, cx));
        self.frames();
    }

    fn double_click(&mut self, id: &str) {
        let id = ElementId::Name(id.to_string().into());
        self.vcx.update(|window, cx| window.double_click(id, cx));
        self.frames();
    }

    fn reads(&self, what: &str) -> usize {
        self.fake.started().iter().filter(|s| s.starts_with(what)).count()
    }

    fn refresh(&mut self) {
        self.tab.update(&mut self.vcx, |t, cx| t.refresh(cx));
        self.frames();
    }
}

#[gpui_kit::test]
fn nothing_is_read_before_the_first_draw(cx: &mut TestAppContext) {
    let mut t = held(cx, columns(), shop());
    t.fake.release();
    t.frames();
    t.refresh();
    assert!(t.fake.started().is_empty());
    assert_eq!(t.tab.read_with(&t.vcx, |t, _| (t.title(), t.full_title())), ("orders".into(), "orders, schema".into()));
    t.show();
    t.wait_for("schema-map-out-0");
    assert_eq!(t.reads("public.orders"), 1);
}

#[gpui_kit::test]
fn both_directions_stand_on_the_map_and_in_the_list(cx: &mut TestAppContext) {
    let mut t = orders(cx, columns(), shop());
    t.wait_for("schema-map-in-0");
    assert_eq!(t.said("schema-map-columns"), "orders, 4 columns");
    assert_eq!(t.said("schema-map-out-0"), "customers: customer_id points to its id");
    assert_eq!(t.said("schema-map-in-0"), "order_items: its order_id points to id");
    assert_eq!(t.reads("columns of public"), 1, "one read for both related tables");
    t.click("schema-as-list");
    assert_eq!((t.said("schema-out-0"), t.said("schema-in-0")), ("customers".into(), "order_items".into()));
    assert!(!t.there("schema-map-columns"));
    t.click("schema-as-map");
    assert!(t.there("schema-map-columns"));
}

#[gpui_kit::test]
fn a_click_chooses_and_two_open_and_show_rows_asks_for_the_rows(cx: &mut TestAppContext) {
    let mut t = orders(cx, columns(), shop());
    t.wait_for("schema-map-out-0");
    t.click("schema-map-out-0");
    assert!(t.events.borrow().is_empty(), "one click only chooses");
    t.double_click("schema-map-out-0");
    let customers = SchemaTabEvent::OpenSchema { schema: "public".into(), name: "customers".into() };
    assert_eq!(*t.events.borrow(), [customers.clone()]);
    t.click("schema-show-rows");
    assert_eq!(*t.events.borrow(), [customers.clone(), SchemaTabEvent::ShowRows]);
    t.click("schema-as-list");
    t.double_click("schema-out-0");
    assert_eq!(t.events.borrow().last(), Some(&customers));
}

#[gpui_kit::test]
fn failed_keys_are_said_never_as_no_relations_and_retry_reads_them(cx: &mut TestAppContext) {
    let mut t = held(cx, columns(), shop());
    t.fake.fail_foreign_keys(Some("permission denied for pg_constraint"));
    t.show();
    t.wait_for("schema-keys-failed-error");
    assert!(t.there("schema-map-columns"), "the columns stand");
    assert!(!t.there("schema-map-out-0"));
    t.click("schema-as-list");
    assert!(!t.there("schema-no-relations"));
    t.click("schema-as-map");
    t.fake.fail_foreign_keys(None);
    t.click("schema-keys-failed-fix");
    t.wait_for("schema-map-out-0");
    assert!(!t.there("schema-keys-failed-error"));
}

#[gpui_kit::test]
fn failed_columns_are_said_and_retry_reads_them(cx: &mut TestAppContext) {
    let mut t = held(cx, columns(), shop());
    t.fake.fail_columns(Some("canceling statement due to statement timeout"));
    t.show();
    t.wait_for("schema-failed-error");
    assert!(!t.there("schema-map-columns") && !t.there("schema-gone-title"));
    t.fake.fail_columns(None);
    t.click("schema-failed-fix");
    t.wait_for("schema-map-columns");
}

#[gpui_kit::test]
fn a_dropped_table_is_said_and_shown_again_when_it_is_back(cx: &mut TestAppContext) {
    let mut t = orders(cx, Vec::new(), Vec::new());
    t.wait_for("schema-gone-title");
    t.fake.set_columns(columns());
    t.click("schema-look-again");
    t.wait_for("schema-map-columns");
}

#[gpui_kit::test]
fn a_table_without_relations_stands_alone_and_the_list_says_so(cx: &mut TestAppContext) {
    let mut t = orders(cx, columns(), Vec::new());
    t.wait_for("schema-map-columns");
    assert!(!t.there("schema-map-out-0") && !t.there("schema-map-in-0"));
    t.click("schema-as-list");
    t.wait_for("schema-no-relations");
}

#[gpui_kit::test]
fn two_keys_to_one_table_itself_and_another_schema(cx: &mut TestAppContext) {
    let keys = vec![
        key(ORDERS, "customer_id", CUSTOMERS),
        key(ORDERS, "billed_to", CUSTOMERS),
        key(ORDERS, "parent_id", ORDERS),
        key(("audit", "logins"), "id", ORDERS),
    ];
    let mut t = orders(cx, columns(), keys);
    t.wait_for("schema-map-in-0");
    assert_eq!(t.said("schema-map-out-0"), "customers: customer_id points to its id; billed_to points to its id");
    assert!(!t.there("schema-map-out-1"), "one place for both keys");
    assert_eq!(t.said("schema-map-in-0"), "audit.logins: its id points to id");
    let said = t.vcx.update(|window, _| window.find("schema-map-columns").description().unwrap_or_default().to_string());
    assert!(said.ends_with("parent_id points to id of orders itself"), "{said}");
    t.click("schema-as-list");
    assert_eq!(t.said("schema-itself"), "orders");
    t.double_click("schema-in-0");
    assert_eq!(t.events.borrow().last(), Some(&SchemaTabEvent::OpenSchema { schema: "audit".into(), name: "logins".into() }));
}

/// So many tables that point to orders.
fn pointing(count: usize) -> Vec<ForeignKey> {
    (0..count).map(|n| key(("public", format!("t{n}").as_str()), "order_id", ORDERS)).collect()
}

#[gpui_kit::test]
fn every_related_table_is_on_the_map(cx: &mut TestAppContext) {
    let mut t = orders(cx, columns(), pointing(30));
    t.wait_for("schema-map-in-29");
    assert!(!t.there("schema-map-in-more"));
}

#[gpui_kit::test]
fn past_the_maps_places_the_rest_are_in_the_list(cx: &mut TestAppContext) {
    let mut t = orders(cx, columns(), pointing(45));
    t.wait_for("schema-map-in-more");
    t.click("schema-map-fit");
    t.click("schema-map-in-more");
    t.wait_for("schema-in-44");
}

#[gpui_kit::test]
fn the_map_fills_a_tab_of_any_size(cx: &mut TestAppContext) {
    let mut t = orders(cx, columns(), shop());
    t.wait_for("schema-map-out-0");
    for (wide, tall) in [(420., 360.), (1300., 800.)] {
        t.vcx.simulate_resize(size(px(wide), px(tall)));
        t.frames();
        let (grid, table) = t.vcx.update(|window, _| (window.find("schema-map-grid").bounds(), window.find("schema-map-columns").bounds()));
        assert_eq!((grid.size.width, grid.bottom()), (px(wide), px(tall)), "to the tab's edges");
        let off = grid.center() - table.center();
        assert!(off.x.abs() < px(1.5) && off.y.abs() < px(1.5), "the table stays in the middle: {off:?}");
    }
}

/// With the keyboard on the tab the arrows move the map, and where the user
/// went is still there after the list was shown.
#[gpui_kit::test]
fn the_tabs_keys_move_the_map_and_its_place_is_kept(cx: &mut TestAppContext) {
    let mut t = orders(cx, columns(), shop());
    t.wait_for("schema-map-out-0");
    let tab = t.tab.clone();
    t.vcx.update(|window, cx| {
        let focus = gpui_kit::Focusable::focus_handle(tab.read(cx), cx);
        focus.focus(window, cx);
    });
    t.frames();
    let left = |t: &mut Orders| t.vcx.update(|window, _| window.find("schema-map-columns").bounds().left());
    let before = left(&mut t);
    t.vcx.simulate_keystrokes("right");
    t.frames();
    let moved = left(&mut t);
    assert!(moved < before - px(50.));
    // Moving makes nothing again; reading again does.
    let table = |t: &mut Orders| t.tab.read_with(&t.vcx, |tab, _| tab.made.as_ref().map(|(_, table)| table.clone()).expect("the map's table"));
    let drawn = table(&mut t);
    t.vcx.simulate_keystrokes("down");
    t.frames();
    assert!(Rc::ptr_eq(&drawn, &table(&mut t)), "the same table is drawn again");
    t.vcx.simulate_keystrokes("up");
    t.frames();
    t.refresh();
    t.wait_for("schema-map-out-0");
    assert!(!Rc::ptr_eq(&drawn, &table(&mut t)), "what was read again is drawn");
    t.click("schema-as-list");
    assert!(t.there("schema-list"));
    t.click("schema-as-map");
    assert_eq!(left(&mut t), moved);
}

#[gpui_kit::test]
fn places_are_kept_when_the_keys_are_read_again(cx: &mut TestAppContext) {
    let mut t = orders(cx, columns(), shop());
    t.wait_for("schema-map-in-0");
    let mut more = shop();
    more.push(key(("public", "audits"), "order_id", ORDERS));
    t.fake.set_foreign_keys(more);
    t.refresh();
    t.wait_for("schema-map-in-1");
    assert_eq!(t.said("schema-map-in-0"), "order_items: its order_id points to id", "it keeps its place");
    assert_eq!(t.said("schema-map-in-1"), "audits: its order_id points to id");
}

/// The keys of its own schema are read first and would take the places: they
/// are first also when every schema's are known at once.
#[gpui_kit::test]
fn tables_of_its_own_schema_come_first(cx: &mut TestAppContext) {
    let keys = vec![key(("audit", "logins"), "id", ORDERS), key(("public", "shipments"), "order_id", ORDERS)];
    let mut t = orders(cx, columns(), keys);
    t.wait_for("schema-map-in-1");
    assert_eq!(t.said("schema-map-in-0"), "shipments: its order_id points to id");
    assert_eq!(t.said("schema-map-in-1"), "audit.logins: its id points to id");
}

#[gpui_kit::test]
fn typing_in_the_tab_looks_for_a_column(cx: &mut TestAppContext) {
    let mut t = orders(cx, columns(), shop());
    t.wait_for("schema-map-columns");
    let tab = t.tab.clone();
    t.vcx.update(|window, cx| {
        let focus = gpui_kit::Focusable::focus_handle(tab.read(cx), cx);
        focus.focus(window, cx);
    });
    t.frames();
    t.vcx.simulate_keystrokes("z");
    t.frames();
    assert!(t.there("schema-no-match"), "what is typed is looked for");
    t.vcx.simulate_keystrokes("escape");
    t.frames();
    assert!(!t.there("schema-no-match"), "Esc ends the search");
}
