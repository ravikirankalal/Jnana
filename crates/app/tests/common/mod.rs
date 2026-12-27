//! Fixtures for the headless UI suite: a Jnana window on GPUI's test platform,
//! with saved connection profiles but no database.
//!
//! - Settings live in a fresh temporary directory per test process
//!   (`JNANA_CONFIG_DIR`), seeded with one PostgreSQL profile on a port where
//!   nothing listens (127.0.0.1:1). Jnana opens the first saved connection at
//!   startup, as it does for a user; that attempt fails on the database
//!   runtime and never reaches a server. No test depends on its outcome.
//! - Passwords stay in the settings file (`JNANA_NO_KEYCHAIN=1`).
//! - Tests in one binary share the directory, so [`boot`] resets the pane
//!   layout and the preferences to their defaults right after loading them.
//! - Query results come from `QueryTab::replay_run` (feature `test-support`
//!   of `jnana-query`), which plays a run's streamed events through the tab's
//!   own run steps without a connection.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, MouseButton, TestAppContext, Window, WindowBounds,
    WindowOptions, px, size,
};
use gpui_kit::test::ElementSnapshot;
use jnana::Workspace;
use jnana_db::{ConnectionProfile, Engine, StreamEvent};
use jnana_query::QueryTab;
use jnana_ui::{AppPrefs, PaneLayout};

#[allow(unused_imports)]
pub use jnana_query::test_support::{affected, failed, rows};

/// The saved profile every test window starts with.
pub const PROFILE_NAME: &str = "shop (test)";

struct Fixture {
    dir: PathBuf,
    profile: ConnectionProfile,
}

fn fixture() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("jnana-ui-tests-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create the test config dir");
        // SAFETY: set once, before any App of this process reads them; every
        // test calls `boot` (and so this) before it creates its App state.
        unsafe {
            std::env::set_var("JNANA_CONFIG_DIR", &dir);
            std::env::set_var("JNANA_NO_KEYCHAIN", "1");
            // Windows of one binary share the folder: no session file.
            std::env::set_var("JNANA_NO_SESSION", "1");
            // Never scan the test machine for databases on first launch.
            std::env::set_var("JNANA_NO_DISCOVERY", "1");
            // Nor merge one test's saved copies at another's launch (the
            // merge tests run the pass themselves).
            std::env::set_var("JNANA_NO_LAUNCH_MERGE", "1");
        }
        let mut profile = ConnectionProfile::new(Engine::Postgres);
        profile.name = PROFILE_NAME.into();
        profile.host = "127.0.0.1".into();
        profile.port = 1;
        profile.database = "shop".into();
        jnana_db::Store::at(&dir).with_password_storage(jnana_db::store::PasswordStorage::File).save_profiles(std::slice::from_ref(&profile)).expect("seed the saved profile");
        Fixture { dir, profile }
    })
}

/// The settings directory of this test process.
pub fn config_dir() -> &'static Path {
    &fixture().dir
}

/// The saved profile the window opens at startup.
pub fn profile() -> &'static ConnectionProfile {
    &fixture().profile
}

/// A test window.
pub struct Ui {
    pub window: AnyWindowHandle,
    pub workspace: Entity<Workspace>,
}

/// Initializes Jnana as `main` does and opens its window (1440×900, the
/// design size). `reset` puts the shared layout and preferences back to their
/// defaults first; the layout-memory test keeps what the last run saved.
pub fn boot_with(cx: &mut TestAppContext, reset: bool) -> Ui {
    let ui = boot_bare(cx, reset);
    // Relaunch shows the start view (phase 11f); the suites start where a
    // user who opened the fixture's connection would be.
    let (ws, id) = (ui.workspace.clone(), profile().id);
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    // The suites start as a user who chose the Database view would: clicks
    // in the scratch tab then move no panel.
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.run_command(jnana::ShellCommand::ShowDatabaseView, window, cx)));
    ui
}

/// The window as Jnana opens it: no connection tab, the start view.
pub fn boot_bare(cx: &mut TestAppContext, reset: bool) -> Ui {
    fixture();
    // A boot that resets the shared layout waits while the layout-memory
    // test owns `layout.json` (unless this is that test).
    let _shared = (reset && !OWNS_LAYOUT.with(|o| o.get())).then(|| LAYOUT.read().unwrap_or_else(|e| e.into_inner()));
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        jnana::init(cx);
        if reset {
            PaneLayout::update(cx, |layout| *layout = PaneLayout::default());
            AppPrefs::update(cx, |prefs| *prefs = jnana_db::Preferences::default());
            // Script settings are shared on disk too: the default mode, and
            // a Jnana folder of this test's own inside the test directory
            // (typing in a tab creates a script there, and a table tab
            // would load the one another test left).
            let root = config_dir().join(format!("Jnana-{}", uuid::Uuid::new_v4()));
            jnana_scripts::Scripts::global(cx).update(cx, |s, cx| {
                s.set_save_new_mode(jnana_scripts::SaveNewMode::JnanaFolder, cx);
                s.set_root(Some(root), cx);
            });
            // Scratch files too: every test opens the same connection, and
            // its scratch file would carry one test's text into the next.
            jnana::scratch::set_dir(config_dir().join(format!("scratch-{}", uuid::Uuid::new_v4())), cx);
            // The fixture's connection as seeded: a test that changed it
            // (made it Production, read only, merged into it) saved that to
            // the shared store, and the next boot would load it so.
            let seeded = profile().clone();
            jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| {
                if s.profile(seeded.id) != Some(&seeded) {
                    s.save(seeded, cx);
                }
            });
        }
    });
    let (window, workspace) = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(1440.), px(900.))))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(window, cx)))
            .expect("open the test window")
    });
    let ui = Ui { window: window.into(), workspace };
    cx.run_until_parked();
    ui
}

/// The tests share one settings folder and run in parallel: a boot with
/// `reset` writes the default layout to `layout.json`. The layout-memory
/// test holds this exclusively so no boot overwrites what it checks.
static LAYOUT: std::sync::RwLock<()> = std::sync::RwLock::new(());

thread_local! {
    static OWNS_LAYOUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Holds `layout.json` for this test until dropped.
pub struct LayoutOwner(#[allow(dead_code)] std::sync::RwLockWriteGuard<'static, ()>);

impl Drop for LayoutOwner {
    fn drop(&mut self) {
        OWNS_LAYOUT.with(|o| o.set(false));
    }
}

pub fn own_layout() -> LayoutOwner {
    let guard = LAYOUT.write().unwrap_or_else(|e| e.into_inner());
    OWNS_LAYOUT.with(|o| o.set(true));
    LayoutOwner(guard)
}

pub fn boot(cx: &mut TestAppContext) -> Ui {
    boot_with(cx, true)
}

impl Ui {
    /// Performs one user step in the window, then lets GPUI process what it
    /// queued (deferred focus, subscriptions, menus opening).
    pub fn act(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App)) {
        cx.update_window(self.window, |_, window, cx| f(window, cx)).expect("window is open");
        cx.run_until_parked();
    }

    /// Draws a fresh frame and inspects it.
    pub fn look<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .expect("window is open")
    }

    pub fn click(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) {
        let id = id.into();
        self.act(cx, |window, cx| window.click(id, cx));
    }

    pub fn press(&self, cx: &mut TestAppContext, key: &str) {
        self.act(cx, |window, cx| window.press(key, cx));
    }

    pub fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        self.act(cx, |window, cx| window.input(text, cx));
    }

    /// Clicks the one visible element with this accessible label (a menu
    /// item, a tab), through real pointer events at its center.
    pub fn click_label(&self, cx: &mut TestAppContext, label: &str) {
        self.act(cx, |window, cx| {
            window.render_frame(cx);
            let at = visible_label(window, label).bounds().center();
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        });
    }

    /// Moves the pointer over the one visible element with this label (opens
    /// a submenu).
    pub fn hover_label(&self, cx: &mut TestAppContext, label: &str) {
        self.act(cx, |window, cx| {
            window.render_frame(cx);
            let at = visible_label(window, label).bounds().center();
            window.pointer_move(at, None, cx);
        });
    }

    /// A connection closes from the connection header's ▾ (Close
    /// connection); this brings `id` forward, picks it and answers the
    /// question when there is one.
    pub fn disconnect(&self, cx: &mut TestAppContext, id: uuid::Uuid) {
        let ws = self.workspace.clone();
        self.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.switch_connection(id, window, cx)));
        self.click(cx, "connection-switcher");
        self.click_label(cx, "Close connection");
        self.confirm_close(cx);
    }

    /// The state words of the front connection `id` ("Connected", "Not
    /// connected", "Session lost"). Phase 21 dropped the connection tabs that
    /// carried them as a label; the header's line 2, the status bar and the
    /// rail's mark all draw from this state, and the header must name `id`.
    pub fn state_words(&self, cx: &mut TestAppContext, id: uuid::Uuid) -> String {
        let name = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()));
        self.look(cx, |window, _| {
            assert_eq!(window.find("connection-header-name").label(), name.as_deref(), "the header shows {id}");
        });
        self.workspace.read_with(cx, |ws, cx| ws.connection_state(id, cx).words().to_string())
    }

    /// Answers "Close …?" with Close connection, when closing asked (it
    /// does only where something is lost or stops).
    pub fn confirm_close(&self, cx: &mut TestAppContext) {
        if self.look(cx, |window, _| window.try_find("close-go").is_some()) {
            self.click(cx, "close-go");
        }
    }

    pub fn front(&self, cx: &mut TestAppContext) -> Entity<QueryTab> {
        self.workspace.read_with(cx, |ws, _| ws.front_query()).expect("a query tab in front")
    }

    pub fn tabs(&self, cx: &mut TestAppContext) -> Vec<Entity<QueryTab>> {
        self.workspace.read_with(cx, |ws, _| ws.query_tabs())
    }

    pub fn title(&self, cx: &mut TestAppContext, tab: &Entity<QueryTab>) -> String {
        tab.read_with(cx, |t, _| t.title().to_string())
    }

    /// Plays a finished run on `tab` (see `QueryTab::replay_run`).
    pub fn replay(&self, cx: &mut TestAppContext, tab: &Entity<QueryTab>, total: usize, events: Vec<StreamEvent>) {
        let tab = tab.clone();
        self.act(cx, move |window, cx| {
            tab.update(cx, |tab, cx| tab.replay_run(Engine::Postgres, total, events, window, cx));
        });
    }

    /// Plays the run of `SELECT id, name FROM customers` on `tab`: three rows.
    pub fn replay_customers(&self, cx: &mut TestAppContext, tab: &Entity<QueryTab>) {
        self.replay(cx, tab, 1, customers(0));
    }

    pub fn clipboard(&self, cx: &mut TestAppContext) -> Option<String> {
        cx.read_from_clipboard().and_then(|item| item.text())
    }

    /// Opens (or brings forward) the table tab of `schema.name` on the test
    /// connection, as a double-click on the table in the sidebar does
    /// (`Intent::OpenTable`; the headless suite has no schema tree).
    pub fn open_table(&self, cx: &mut TestAppContext, schema: &str, name: &str) -> Entity<QueryTab> {
        let workspace = self.workspace.clone();
        let (schema, name) = (schema.to_string(), name.to_string());
        self.act(cx, move |window, cx| {
            workspace.update(cx, |ws, cx| ws.handle_intent(&jnana_ui::intent::Intent::OpenTable { connection: profile().id, schema: schema.into(), name: name.into() }, window, cx));
        });
        self.front(cx)
    }

    /// What each run of `tab` asked for (see `QueryTab::run_requests`).
    pub fn run_requests(&self, cx: &mut TestAppContext, tab: &Entity<QueryTab>) -> Vec<String> {
        tab.read_with(cx, |t, _| t.run_requests().to_vec())
    }

    /// The table the sidebar was asked to select.
    pub fn revealed(&self, cx: &mut TestAppContext) -> Option<(String, String)> {
        self.workspace.read_with(cx, |ws, cx| {
            ws.explorer().read(cx).revealed_table().map(|(_, s, n)| (s.to_string(), n.to_string()))
        })
    }

    /// The table the inspector shows, and the table tab it names ("From tab …").
    pub fn inspected(&self, cx: &mut TestAppContext) -> (Option<(String, String)>, Option<String>) {
        self.workspace.read_with(cx, |ws, cx| {
            let inspector = ws.inspector().read(cx);
            (
                inspector.object().map(|(_, s, n)| (s.to_string(), n.to_string())),
                inspector.from_tab().map(|t| t.to_string()),
            )
        })
    }

    /// Waits until the test connection is no longer connecting. Its attempts
    /// fail at once (nothing listens on its port) but finish on the database
    /// runtime's threads; a failure clears the inspector, so tests that give
    /// it details wait for the attempts a run started.
    pub fn settle_connection(&self, cx: &mut TestAppContext) {
        for _ in 0..400 {
            cx.run_until_parked();
            let connecting = cx.update(|cx| {
                jnana_connections::ConnectionRegistry::global(cx).read(cx).status(profile().id)
                    == jnana_connections::ConnStatus::Connecting
            });
            if !connecting {
                cx.run_until_parked();
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the test connection kept connecting");
    }
}

/// The kept draft of a new table with the name `couriers` typed: a draft
/// with no server to read a table from.
pub fn drafted() -> String {
    let mut draft = jnana_db::alter::Draft::new_table(jnana_db::alter::TableSchema {
        engine: Engine::Postgres,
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

/// Details of `public.orders` as the inspector would load them.
pub fn orders_details() -> jnana_db::TableDetails {
    let column = |name: &str, data_type: &str, primary_key: bool| jnana_db::ColumnInfo {
        name: name.into(),
        data_type: data_type.into(),
        nullable: false,
        primary_key,
        foreign_key: false,
        default: None,
        bind_type: None,
        generated: false,
        comment: None,
    };
    jnana_db::TableDetails {
        schema: "public".into(),
        name: "orders".into(),
        kind: jnana_db::ObjectKind::Table,
        comment: None,
        columns: vec![
            column("id", "bigint", true),
            column("customer_id", "bigint", false),
            column("status", "text", false),
            column("Placed At", "timestamptz", false),
        ],
        indexes: Vec::new(),
        constraints: Vec::new(),
        ddl: Ok("CREATE TABLE public.orders ();".into()),
        row_estimate: None,
        size_bytes: None,
    }
}

/// The SQL of [`customers`].
pub const CUSTOMERS_SQL: &str = "SELECT id, name FROM customers";

/// Statement `stmt` returning three customers (id int4, name text).
pub fn customers(stmt: usize) -> Vec<StreamEvent> {
    rows(
        stmt,
        CUSTOMERS_SQL,
        &[("id", "int4"), ("name", "text")],
        &[&[Some("1"), Some("Ada")], &[Some("2"), Some("Grace")], &[Some("3"), Some("Linus")]],
        false,
    )
}

/// The one visible element with `label`; panics listing what matched otherwise.
pub fn visible_label(window: &Window, label: &str) -> ElementSnapshot {
    let mut matches: Vec<_> = window.find_all_by_label(label).into_iter().filter(|e| e.visible()).collect();
    assert_eq!(matches.len(), 1, "expected one visible element labelled {label:?}, found {matches:?}");
    matches.pop().unwrap()
}

pub fn has_visible_label(window: &Window, label: &str) -> bool {
    window.find_all_by_label(label).iter().any(|e| e.visible())
}

/// Whether an element with `id` is drawn and visible in the last frame.
pub fn shown(window: &Window, id: impl Into<gpui_kit::ElementId>) -> bool {
    window.find_all(id).iter().any(|e| e.visible())
}

/// A pressed (selected or toggled-on) state as the accessibility tree reports it.
pub fn pressed(e: &ElementSnapshot) -> bool {
    e.selected() == Some(true) || e.checked() == Some(true)
}

/// Queries [`seed_history`] writes by default, with how many runs each:
/// keywords, a schema-qualified table, a CTE, data types, a string and a
/// number, so the palette's highlighted Recent queries have every colour.
pub const SAMPLE_HISTORY: [(&str, usize); 5] = [
    ("select id, status, total from public.orders where status = 'open' order by id desc limit 50", 3),
    ("with recent as (select * from public.orders where created_at > now() - interval '1 day') select count(*) from recent", 2),
    ("update public.customers set email = lower(email) where id = 42", 1),
    ("create table public.audit_log (id bigint primary key, note varchar(200), at timestamp)", 1),
    ("-- top customers\nselect c.name, sum(o.total)::numeric(12, 2) from customers c join orders o on o.customer_id = c.id group by c.name", 2),
];

/// Writes `queries` (`sql`, number of runs) to the test process's History as
/// runs on `connection` (a saved profile, or any id for a connection that
/// isn't saved), oldest first so the first query is the most recent, then
/// waits until they are stored. Each run is 12 ms and "1 row"; the last run
/// of the third query in [`SAMPLE_HISTORY`] order fails, so a failed run is
/// there too when the sample is used. Returns the History handle.
///
/// ```ignore
/// let ui = boot(cx);
/// seed_history(&ui, cx, profile().id, &SAMPLE_HISTORY);
/// ui.press(cx, "secondary-y"); // Queries
/// ```
pub fn seed_history(
    ui: &Ui,
    cx: &mut TestAppContext,
    connection: uuid::Uuid,
    queries: &[(&str, usize)],
) -> std::sync::Arc<jnana_db::History> {
    let history = ui
        .workspace
        .read_with(cx, |_, cx| jnana_connections::StatementLog::global(cx).read(cx).history())
        .expect("History is open in the test process");
    let now = chrono::Local::now();
    let mut minutes = 0i64;
    for (ix, (sql, runs)) in queries.iter().enumerate().rev() {
        for run in 0..*runs {
            minutes += 1;
            let failed = ix == 2 && run + 1 == *runs;
            history
                .record(jnana_db::HistoryEntry {
                    at: now - chrono::Duration::minutes(100 - minutes),
                    connection,
                    sql: sql.to_string(),
                    elapsed: std::time::Duration::from_millis(12),
                    summary: if failed { "ERROR: permission denied".into() } else { "1 row".into() },
                    ok: !failed,
                    file: None,
                })
                .expect("record a run");
        }
    }
    history.flush();
    history
}
