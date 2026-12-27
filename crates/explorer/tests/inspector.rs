//! Headless tests of Table details (⌘I) in phase 22: a table tab has no
//! editor, so double-clicking a column does nothing there and Insert at
//! cursor is not offered; a regular query tab keeps insert-at-cursor.
//!
//! Run: `cargo test -p jnana-explorer --test inspector`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, ElementId, Entity, TestAppContext, WindowBounds, WindowOptions, px, size,
};
use jnana_connections::{ConnectionRegistry, ProfileStore};
use jnana_db::{ColumnInfo, ConnectionProfile, Engine, ObjectKind, TableDetails};
use jnana_explorer::{Inspector, Intent};
use uuid::Uuid;

/// Settings in a temporary directory of this test process.
fn config_dir() {
    static DIR: OnceLock<()> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("jnana-inspector-tests-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create the test config dir");
        // SAFETY: set once, before any App of this process reads them.
        unsafe {
            std::env::set_var("JNANA_CONFIG_DIR", &dir);
            std::env::set_var("JNANA_NO_KEYCHAIN", "1");
            std::env::set_var("JNANA_NO_DISCOVERY", "1");
            std::env::set_var("JNANA_NO_SESSION", "1");
            // Tests share this folder: the launch merge would merge a test's
            // own connection into another's copy of the same target.
            std::env::set_var("JNANA_NO_LAUNCH_MERGE", "1");
        }
    });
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
    intents: Rc<RefCell<Vec<Intent>>>,
}

/// A window with the inspector showing `public.orders` (columns id and
/// status) of a PostgreSQL connection, read already.
fn boot(cx: &mut TestAppContext) -> Pane {
    config_dir();
    let mut profile = ConnectionProfile::new(Engine::Postgres);
    profile.name = "shop (test)".into();
    let id = profile.id;
    cx.update(|cx| {
        gpui_kit::init(cx);
        jnana_ui::init(cx);
        jnana_connections::init(cx);
        jnana_explorer::init(cx);
        ProfileStore::global(cx).update(cx, |s, cx| s.save(profile, cx));
        ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx));
    });
    let (window, inspector) = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(360.), px(700.))))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Inspector::new(window, cx))).expect("open the test window")
    });
    let mut details = TableDetails::empty("public", "orders", ObjectKind::Table);
    details.columns = vec![column("id"), column("status")];
    let intents = Rc::new(RefCell::new(Vec::new()));
    let sink = intents.clone();
    cx.update(|cx| {
        inspector.update(cx, |i, cx| i.show_loaded(id, details, cx));
        cx.subscribe(&inspector, move |_, intent: &Intent, _| sink.borrow_mut().push(intent.clone())).detach();
    });
    cx.run_until_parked();
    Pane { window: window.into(), inspector, intents }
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

    fn double_click_column(&self, cx: &mut TestAppContext, name: &str) {
        let row = ElementId::Name(format!("inspector-col-{name}").into());
        self.act(cx, |window, cx| window.double_click(row, cx));
    }

    fn inserted(&self) -> Vec<String> {
        self.intents
            .borrow()
            .iter()
            .filter_map(|i| match i {
                Intent::InsertText(text) => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn has_label(&self, cx: &mut TestAppContext, label: &str) -> bool {
        let mut found = false;
        self.act(cx, |window, _| found = !window.find_all_by_label(label).is_empty());
        found
    }
}

#[gpui_kit::test]
fn a_query_tab_in_front_keeps_insert_at_cursor(cx: &mut TestAppContext) {
    let pane = boot(cx);
    assert!(pane.inspector.read_with(cx, |i, _| i.can_insert()), "a regular query tab is the default");
    pane.double_click_column(cx, "status");
    assert_eq!(pane.inserted(), vec!["status".to_string()], "double-click puts the name in the editor");
}

#[gpui_kit::test]
fn a_table_tab_in_front_has_nothing_to_insert_into(cx: &mut TestAppContext) {
    let pane = boot(cx);
    cx.update(|cx| pane.inspector.update(cx, |i, cx| i.set_can_insert(false, cx)));
    pane.double_click_column(cx, "status");
    assert!(pane.inserted().is_empty(), "double-click does nothing in a table tab: {:?}", pane.inserted());
    assert!(!pane.has_label(cx, "Insert status at the cursor"), "no Insert button on the row");

    // Back to a query tab: inserting works again.
    cx.update(|cx| pane.inspector.update(cx, |i, cx| i.set_can_insert(true, cx)));
    pane.double_click_column(cx, "id");
    assert_eq!(pane.inserted(), vec!["id".to_string()]);
}
