//! Headless screenshots of Jnana's screens, light and dark, at 2× like a
//! Retina display: the real `Workspace` in a GPUI test window, drawn by the
//! real offscreen Metal renderer with the real
//! text system and Jnana's embedded fonts. No server: connections are
//! simulated (`ConnectionRegistry::simulate_session`), runs are replayed
//! (`QueryTab::replay_run`), and History is seeded on disk before launch.
//!
//! Each capture is written to `target/shots/<screen>-<theme>.png` and
//! checked to have rendered and not be blank. There are no pixel goldens
//! yet: the PNGs are for review against the design.
//!
//! Run: `cargo test -p jnana-shots` (all screens), or name screens:
//! `cargo test -p jnana-shots -- palette terminal`. A harness of its own
//! (`harness = false`): GPUI's macOS platform must be created on the main
//! thread, and libtest runs tests on other threads.
//!
//! macOS only, and only with a working GPU renderer: anywhere else (Linux
//! CI without a GPU, for one) it prints why it skipped and exits 0.

fn main() {
    #[cfg(target_os = "macos")]
    std::process::exit(shots::run());
    #[cfg(not(target_os = "macos"))]
    println!("shots: skipped: the screenshots run on macOS only (Metal renderer, the app's fonts)");
}

#[cfg(target_os = "macos")]
mod shots {
    use std::panic::AssertUnwindSafe;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use chrono::Local;
    use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{
        AnyWindowHandle, App, AppContext as _, Bounds, ElementId, Entity, HeadlessAppContext, MouseButton, ScrollDelta,
        Window, WindowBounds, WindowOptions, point, px, size,
    };
    use jnana::agent_steps::{AgentState, AgentSteps, Entry, Told};
    use jnana::restore::{SavedConnection, SavedSession};
    use jnana_terminal::{RunBy, TerminalTab};
    use jnana::{ShellCommand, Workspace};
    use jnana_connections::{CatalogState, ConnStatus, ConnectionRegistry, SchemaCatalog, StatementLog};
    use jnana_db::history::{Capture, CapturedResult, History, HistoryLimits, NewRun, QueryKey, RunSource};
    use jnana_db::{
        ColumnInfo, ConnectionProfile, DbObject, Engine, Environment, Gated, ObjectKind, Origin, Outcome, ResultSet,
        StatementClass, StatementKind, StatementResult, TableDetails, ThemeMode, Tracer,
    };
    use jnana_query::OutputKind;
    use jnana_query::test_support::{failed, rows};
    use uuid::Uuid;

    /// The design canvas (docs/DESIGN.md, the prototype's frame).
    const WINDOW: (f32, f32) = (1440., 900.);
    /// GPUI's test window draws at 2× (TestWindow's scale factor).
    const SCALE: f32 = 2.;

    // -----------------------------------------------------------------------
    // Runner
    // -----------------------------------------------------------------------

    type Screen = fn(&mut Shot);

    /// Every screen, in the order of the review list.
    const SCREENS: &[(&str, Screen)] = &[
        ("start", start),
        ("workspace", workspace),
        ("grid-menus", grid_menus),
        ("editor-menu", editor_menu),
        ("palette", palette),
        ("palette-recent-long", palette_recent_long),
        ("sidebar", sidebar),
        ("activity", activity),
        ("preferences", preferences),
        ("dialog", dialog),
        ("dialog-safety", dialog_safety),
        ("history", history),
        ("terminal", terminal),
        // The Agent page (canvas "Jnana: agent activity", phase 16).
        ("agent-session", agent_session),
        ("agent-detail-open", agent_detail_open),
        ("agent-header-states", agent_header_states),
        ("agent-release-confirm", agent_release_confirm),
        ("agent-allow-menu", agent_allow_menu),
        ("agent-tabs", agent_tabs),
        ("agent-empty", agent_empty),
        ("agent-narrow", agent_narrow),
    ];

    pub fn run() -> i32 {
        // Arguments that aren't flags name screens (prefix match); the build
        // service passes `--skip keychain`, which applies to no screen here.
        let mut args = std::env::args().skip(1);
        let mut only = Vec::new();
        while let Some(a) = args.next() {
            if a == "--skip" {
                args.next();
            } else if !a.starts_with('-') {
                only.push(a);
            }
        }
        // No GPU (a headless CI machine, a VM without Metal): skip, don't fail.
        match gpui_kit::platform::current_headless_renderer() {
            Ok(Some(_)) => {}
            Ok(None) => {
                println!("shots: skipped: GPUI has no headless renderer on this machine");
                return 0;
            }
            Err(e) => {
                println!("shots: skipped: the headless renderer is unavailable ({e:#})");
                return 0;
            }
        }
        let out = out_dir();
        std::fs::create_dir_all(&out).expect("create target/shots");
        let mut failures = Vec::new();
        let mut written = 0;
        for (name, screen) in SCREENS {
            if !only.is_empty() && !only.iter().any(|o| name.starts_with(o.as_str())) {
                continue;
            }
            for theme in [ThemeMode::Light, ThemeMode::Dark] {
                let label = format!("{name} ({})", theme_name(theme));
                let started = Instant::now();
                // The Agent page at the canvas's 370 px (agent activity,
                // Session board), or the ~247 px of a narrow panel.
                let sidebar = if name.starts_with("agent-narrow") {
                    Some(247.)
                } else if name.starts_with("agent-") {
                    Some(370.)
                } else {
                    None
                };
                let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    Shot::new(theme, out.clone(), name.starts_with("start"), *name == "palette-recent-long", sidebar)
                }))
                .and_then(|mut shot| {
                    let ran = std::panic::catch_unwind(AssertUnwindSafe(|| screen(&mut shot)));
                    let files = std::mem::take(&mut shot.written);
                    match ran {
                        // A clean shutdown of the app.
                        Ok(()) => {
                            drop(shot);
                            Ok(files)
                        }
                        // A screen that panicked is leaked: shutting down its
                        // half-built state could panic again and abort the run.
                        Err(e) => {
                            std::mem::forget(shot);
                            Err(e)
                        }
                    }
                });
                match result {
                    Ok(files) => {
                        written += files.len();
                        println!("ok    {label:<28} {:>5} ms  {}", started.elapsed().as_millis(), files.join(", "));
                    }
                    Err(e) => {
                        let why = e
                            .downcast_ref::<String>()
                            .cloned()
                            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                            .unwrap_or_else(|| "panic".into());
                        println!("FAIL  {label:<28} {why}");
                        failures.push(label);
                    }
                }
            }
        }
        println!("\n{written} PNGs in {}", out.display());
        if failures.is_empty() {
            println!("shots: all screens rendered");
            0
        } else {
            println!("shots: {} failed: {}", failures.len(), failures.join(", "));
            1
        }
    }

    fn theme_name(theme: ThemeMode) -> &'static str {
        match theme {
            ThemeMode::Dark => "dark",
            _ => "light",
        }
    }

    /// `<workspace>/target/shots` (git-ignored with the rest of `target/`).
    fn out_dir() -> PathBuf {
        if let Some(dir) = std::env::var_os("JNANA_SHOTS_DIR") {
            return PathBuf::from(dir);
        }
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
        target.join("shots")
    }

    // -----------------------------------------------------------------------
    // Fixtures
    // -----------------------------------------------------------------------

    /// The saved connections every workspace screen starts with. Nothing
    /// listens on port 1: the launch attempt fails at once, and the shots
    /// then simulate the sessions.
    struct Profiles {
        shop: ConnectionProfile,
        warehouse: ConnectionProfile,
        billing: ConnectionProfile,
    }

    fn profile(name: &str, engine: Engine, database: &str, env: Environment) -> ConnectionProfile {
        let mut p = ConnectionProfile::new(engine);
        p.name = name.into();
        p.host = "127.0.0.1".into();
        p.port = 1;
        p.database = database.into();
        p.user = "jnana".into();
        p.environment = Some(env);
        p
    }

    fn profiles() -> Profiles {
        Profiles {
            shop: profile("shop", Engine::Postgres, "shop", Environment::Development),
            warehouse: profile("warehouse", Engine::MySql, "warehouse", Environment::Staging),
            billing: profile("billing", Engine::Oracle, "FREEPDB1", Environment::Production),
        }
    }

    const MAIN_SQL: &str = "SELECT o.id, o.status, c.name AS customer, o.total, o.placed_at\nFROM orders o\nJOIN customers c ON c.id = o.customer_id\nWHERE o.status IN ('paid', 'shipped')\n  AND o.total > 100\nORDER BY o.placed_at DESC\nLIMIT 50;";

    const SECOND_SQL: &str = "SELECT count(*) FROM customers;";

    const HISTORY_SQL: &str = "SELECT status, count(*) AS orders, sum(total) AS revenue FROM orders GROUP BY status ORDER BY status";

    fn main_rows() -> Vec<jnana_db::StreamEvent> {
        rows(
            0,
            MAIN_SQL,
            &[("id", "int8"), ("status", "text"), ("customer", "varchar"), ("total", "numeric"), ("placed_at", "timestamptz")],
            &[
                &[Some("1042"), Some("paid"), Some("Ada Lovelace"), Some("1068.81"), Some("2026-12-04 14:52:10+00")],
                &[Some("1041"), Some("shipped"), Some("Grace Hopper"), Some("748.52"), Some("2026-12-04 13:20:44+00")],
                &[Some("1039"), Some("paid"), Some("Linus Torvalds"), Some("1909.82"), Some("2026-12-04 11:02:05+00")],
                &[Some("1036"), Some("shipped"), Some("Barbara Liskov"), Some("212.00"), Some("2026-12-03 18:47:31+00")],
                &[Some("1031"), Some("paid"), Some("Edsger Dijkstra"), None, Some("2026-12-03 09:15:00+00")],
                &[Some("1027"), Some("paid"), Some("Margaret Hamilton"), Some("530.40"), Some("2026-12-02 16:33:12+00")],
                &[Some("1019"), Some("shipped"), Some("Ken Thompson"), Some("145.99"), Some("2026-12-01 10:05:58+00")],
            ],
            false,
        )
    }

    fn objects() -> Vec<DbObject> {
        let t = |schema: &str, name: &str, kind: ObjectKind, rows: i64, bytes: i64| DbObject {
            schema: schema.into(),
            name: name.into(),
            kind,
            row_estimate: Some(rows),
            size_bytes: Some(bytes),
        };
        vec![
            t("public", "customers", ObjectKind::Table, 1_616, 245_760),
            t("public", "invoices", ObjectKind::Table, 4_210, 663_552),
            t("public", "order_items", ObjectKind::Table, 18_304, 2_490_368),
            t("public", "orders", ObjectKind::Table, 5_002, 1_048_576),
            t("public", "products", ObjectKind::Table, 312, 73_728),
            t("public", "order_totals", ObjectKind::View, 0, 0),
            t("sales", "orders_2024", ObjectKind::Table, 12_877, 1_802_240),
            t("sales", "monthly_revenue", ObjectKind::MaterializedView, 24, 8_192),
        ]
    }

    fn orders_details() -> TableDetails {
        let column = |name: &str, data_type: &str, nullable: bool, primary_key: bool, foreign_key: bool| ColumnInfo {
            name: name.into(),
            data_type: data_type.into(),
            nullable,
            primary_key,
            foreign_key,
            default: None,
            bind_type: None,
        };
        TableDetails {
            schema: "public".into(),
            name: "orders".into(),
            kind: ObjectKind::Table,
            columns: vec![
                column("id", "bigint", false, true, false),
                column("customer_id", "bigint", false, false, true),
                column("status", "text", false, false, false),
                column("total", "numeric(12,2)", true, false, false),
                column("placed_at", "timestamptz", false, false, false),
            ],
            indexes: Vec::new(),
            constraints: Vec::new(),
            ddl: Ok("CREATE TABLE public.orders (\n  id bigint PRIMARY KEY,\n  customer_id bigint NOT NULL REFERENCES customers,\n  status text NOT NULL,\n  total numeric(12,2),\n  placed_at timestamptz NOT NULL\n);".into()),
            row_estimate: Some(5_002),
            size_bytes: Some(1_048_576),
        }
    }

    /// History on disk before launch: five runs of [`HISTORY_SQL`] whose
    /// result changes, and a few other queries for Recent queries.
    /// A ~150-line statement, for the preview's scrolling (palette-recent-long).
    fn long_sql() -> String {
        let cols: Vec<String> = (1..=150).map(|i| format!("  col_{i}")).collect();
        format!("SELECT\n{}\nFROM public.orders", cols.join(",\n"))
    }

    fn seed_history(dir: &Path, shop: Uuid, long: bool) {
        let history = History::open(dir, HistoryLimits::default()).expect("open history");
        let result = |paid: &str, shipped: &str, revenue: &str| CapturedResult {
            columns: vec![("status".into(), "text".into()), ("orders".into(), "int8".into()), ("revenue".into(), "numeric".into())],
            cells: vec![
                Some("paid".into()),
                Some(paid.into()),
                Some(revenue.into()),
                Some("refunded".into()),
                Some("12".into()),
                Some("1840.10".into()),
                Some("shipped".into()),
                Some(shipped.into()),
                Some("98112.73".into()),
            ],
        };
        let run = |sql: &str, minutes: i64, ok: bool, rows: Option<u64>, capture: Capture, summary: &str| NewRun {
            connection: shop,
            engine: Some(Engine::Postgres),
            sql: sql.into(),
            at: Local::now() - chrono::Duration::minutes(minutes),
            source: RunSource::QueryTab { title: "Query 1".into() },
            class: Some(StatementClass::Read),
            elapsed: Duration::from_millis(9 + minutes as u64 % 7),
            rows,
            ok,
            summary: summary.into(),
            capture,
            ..Default::default()
        };
        // Minutes from `days` ago at `hour`:`minute` (local) until now, so the
        // timeline shows three days: today, yesterday and three days ago (a
        // dated header), each with a folded group or a change line before the next.
        let ago = |days: i64, hour: u32, minute: u32| {
            let day = Local::now().date_naive() - chrono::Duration::days(days);
            let at = day.and_hms_opt(hour, minute, 0).expect("a time").and_local_timezone(Local).single().expect("one local time");
            (Local::now() - at).num_minutes()
        };
        let (a, b, c) = (("1204", "880", "250311.07"), ("1502", "880", "301872.55"), ("1616", "915", "322940.18"));
        let ok = |minutes: i64, (paid, shipped, revenue): (&str, &str, &str)| {
            run(HISTORY_SQL, minutes, true, Some(3), Capture::Result(result(paid, shipped, revenue)), "3 rows")
        };
        // Three days ago: a folded group of two equal results, then a change.
        history.record_run(ok(ago(3, 10, 0), a));
        history.record_run(ok(ago(3, 10, 30), a));
        history.record_run(ok(ago(3, 15, 0), b));
        // Yesterday: another group, an error, then a change.
        history.record_run(ok(ago(1, 11, 0), b));
        history.record_run(ok(ago(1, 11, 20), b));
        history.record_run(run(HISTORY_SQL, ago(1, 14, 5), false, None, Capture::NotRead, "relation \"orders\" does not exist"));
        history.record_run(ok(ago(1, 16, 40), c));
        // Today.
        history.record_run(ok(30, c));
        history.record_run(run("SELECT * FROM customers WHERE email ILIKE '%@example.com' ORDER BY created_at DESC", 95, true, Some(42), Capture::NotRead, "42 rows"));
        history.record_run(run("UPDATE orders SET status = 'shipped' WHERE id = 1041", 64, true, Some(1), Capture::NotRead, "1 row affected"));
        history.record_run(run("SELECT p.name, sum(i.quantity) FROM order_items i JOIN products p ON p.id = i.product_id GROUP BY p.name", 12, true, Some(18), Capture::NotRead, "18 rows"));
        if long {
            // The newest run, so ⌘Y opens with it selected.
            history.record_run(run(&long_sql(), 2, true, Some(5000), Capture::NotRead, "5000 rows"));
        }
        history.flush();
    }

    // -----------------------------------------------------------------------
    // A Jnana window to capture
    // -----------------------------------------------------------------------

    struct Shot {
        cx: HeadlessAppContext,
        window: AnyWindowHandle,
        workspace: Entity<Workspace>,
        theme: ThemeMode,
        out: PathBuf,
        profiles: Profiles,
        written: Vec<String>,
    }

    impl Shot {
        /// Jnana as `main` starts it, in a fresh settings folder: with the
        /// [`Profiles`] saved and History seeded, or with nothing (`empty`);
        /// the sidebar `sidebar` px wide when given (as the user left it).
        fn new(theme: ThemeMode, out: PathBuf, empty: bool, long_history: bool, sidebar: Option<f32>) -> Self {
            let dir = std::env::temp_dir().join(format!("jnana-shots-{}", Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).expect("create the settings folder");
            // SAFETY: screens run one after another on this thread; nothing
            // else reads the environment while it changes.
            unsafe {
                std::env::set_var("JNANA_CONFIG_DIR", &dir);
                std::env::set_var("JNANA_NO_KEYCHAIN", "1");
                std::env::set_var("JNANA_NO_SESSION", "1");
                // Never scan this machine for databases in a screenshot run (phase 11b).
                std::env::set_var("JNANA_NO_DISCOVERY", "1");
            }
            let profiles = profiles();
            if !empty {
                let saved = [profiles.shop.clone(), profiles.warehouse.clone(), profiles.billing.clone()];
                // File storage explicitly: a screenshot run never touches the login keychain.
                jnana_db::Store::at(&dir)
                    .with_password_storage(jnana_db::PasswordStorage::File)
                    .save_profiles(&saved)
                    .expect("save the profiles");
                seed_history(&dir, profiles.shop.id, long_history);
            }

            let mut cx = HeadlessAppContext::with_platform(
                gpui_kit::platform::current_platform(true).text_system(),
                Arc::new(jnana_ui::JnanaAssets),
                gpui_kit::platform::current_headless_renderer,
            );
            cx.allow_parking();
            let scripts = dir.join("Jnana");
            let scratch = dir.join("scratch");
            cx.update(|cx| {
                gpui_kit::init(cx);
                jnana::init(cx);
                // The palette's shared SQL highlighter is otherwise built on
                // the next frame, which never comes in a headless window.
                jnana::warm_highlighter(cx);
                jnana_ui::AppPrefs::update(cx, |p| p.theme = theme);
                jnana_ui::apply_theme_mode(theme, None, cx);
                jnana_scripts::Scripts::global(cx).update(cx, |s, cx| {
                    s.set_save_new_mode(jnana_scripts::SaveNewMode::JnanaFolder, cx);
                    s.set_root(Some(scripts), cx);
                });
                jnana::scratch::set_dir(scratch, cx);
                // A window takes the sidebar's width when it opens.
                if let Some(width) = sidebar {
                    jnana_ui::PaneLayout::update(cx, |l| l.set_sidebar_width(px(width)));
                }
            });
            let (window, workspace) = cx
                .update(|cx| {
                    let options = WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Default::default(),
                            size(px(WINDOW.0), px(WINDOW.1)),
                        ))),
                        ..Default::default()
                    };
                    gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Workspace::new(window, cx)))
                })
                .expect("open the window");
            let mut shot =
                Shot { cx, window: window.into(), workspace, theme, out, profiles, written: Vec::new() };
            shot.settle();
            shot
        }

        /// Lets queued work finish, including what the database runtime's
        /// threads hand back (failed launch attempts, metadata answers).
        fn settle(&mut self) {
            for _ in 0..6 {
                self.cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(4));
            }
            self.cx.advance_clock(Duration::from_millis(50));
            self.cx.run_until_parked();
        }

        /// Runs the app until `done` holds (at most 5 s).
        fn wait(&mut self, what: &str, mut done: impl FnMut(&mut HeadlessAppContext) -> bool) {
            let until = Instant::now() + Duration::from_secs(5);
            loop {
                self.cx.run_until_parked();
                if done(&mut self.cx) {
                    return;
                }
                assert!(Instant::now() < until, "timed out waiting for {what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        /// One step in the window, after a fresh frame (so lookups by id
        /// see what is drawn), then whatever it queued.
        fn act(&mut self, f: impl FnOnce(&mut Window, &mut App)) {
            self.cx
                .update_window(self.window, |_, window, cx| {
                    window.render_frame(cx);
                    f(window, cx)
                })
                .expect("the window is open");
            self.settle();
        }

        fn look<R>(&mut self, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
            self.cx
                .update_window(self.window, |_, window, cx| {
                    window.render_frame(cx);
                    f(window, cx)
                })
                .expect("the window is open")
        }

        fn ws(&mut self, f: impl FnOnce(&mut Workspace, &mut Window, &mut gpui_kit::Context<Workspace>) + 'static) {
            let ws = self.workspace.clone();
            self.act(move |window, cx| ws.update(cx, |ws, cx| f(ws, window, cx)));
        }

        fn command(&mut self, command: ShellCommand) {
            self.ws(move |ws, window, cx| ws.run_command(command, window, cx));
        }

        fn click(&mut self, id: impl Into<ElementId>) {
            let id = id.into();
            self.act(move |window, cx| window.click(id, cx));
        }

        fn press(&mut self, key: &str) {
            let key = key.to_string();
            self.act(move |window, cx| window.press(&key, cx));
        }

        fn type_text(&mut self, text: &str) {
            let text = text.to_string();
            self.act(move |window, cx| window.input(&text, cx));
        }

        /// Draws the window and writes `target/shots/<name>-<theme>.png`,
        /// after checking the capture rendered and isn't blank.
        fn capture(&mut self, name: &str) {
            self.settle();
            // Several frames, over real time: some views place things from
            // the previous frame's layout (the editor's gutter badges,
            // popover anchors), the palette highlights Recent queries a few
            // rows per frame, and open animations (the palette's and
            // dialogs' fade-in) run on the wall clock.
            for _ in 0..8 {
                self.look(|_, _| ());
                std::thread::sleep(Duration::from_millis(40));
                self.cx.advance_clock(Duration::from_millis(16));
                self.cx.run_until_parked();
            }
            self.look(|_, _| ());
            let image = self.cx.capture_screenshot(self.window).expect("the offscreen renderer drew the frame");
            let (w, h) = image.dimensions();
            assert_eq!(
                (w, h),
                ((WINDOW.0 * SCALE) as u32, (WINDOW.1 * SCALE) as u32),
                "{name}: captured at the window's size and scale"
            );
            assert_not_blank(name, &image);
            let file = format!("{name}-{}.png", theme_name(self.theme));
            image.save(self.out.join(&file)).unwrap_or_else(|e| panic!("write {file}: {e}"));
            self.written.push(file);
        }

        fn shop(&self) -> Uuid {
            self.profiles.shop.id
        }

        /// The connection tabs of shop (Postgres, in front) and warehouse
        /// (MariaDB), both connected without a server; shop's schema loaded.
        fn connect(&mut self) {
            let (shop, warehouse) = (self.shop(), self.profiles.warehouse.id);
            let session = SavedSession {
                connections: vec![
                    SavedConnection { id: shop, tabs: Vec::new() },
                    SavedConnection { id: warehouse, tabs: Vec::new() },
                ],
                front: Some(shop),
            };
            self.ws(move |ws, window, cx| ws.restore_session(session, window, cx));
            // The launch attempts fail at once (nothing listens on port 1).
            self.wait("the launch attempts to end", |cx| {
                cx.update(|cx| {
                    let registry = ConnectionRegistry::global(cx).read(cx);
                    [shop, warehouse].iter().all(|id| registry.status(*id) != ConnStatus::Connecting)
                })
            });
            let fake = self.cx.update(|cx| {
                ConnectionRegistry::global(cx).update(cx, |r, cx| {
                    r.simulate_session(warehouse, cx);
                    r.simulate_session(shop, cx);
                    let fake = r.simulate_metadata(shop);
                    fake.set_objects(objects());
                    fake.ungate_objects();
                    fake.release();
                    fake
                })
            });
            let catalog = self.cx.update(|cx| SchemaCatalog::global(cx));
            let c = catalog.clone();
            self.cx.update(move |cx| c.update(cx, |c, cx| c.ensure(shop, jnana_db::MetaPriority::Soon, cx)));
            self.wait("shop's schema to load", move |cx| {
                cx.update(|cx| catalog.read(cx).get(shop).is_some_and(|e| e.state == CatalogState::Ready))
            });
            drop(fake);
            self.settle();
        }

        /// Two query tabs on shop, the front one with [`MAIN_SQL`] and its
        /// replayed result.
        fn query_tabs(&mut self) -> Entity<jnana_query::QueryTab> {
            let shop = self.shop();
            self.ws(move |ws, window, cx| ws.open_sql_on(shop, SECOND_SQL.into(), false, window, cx));
            self.ws(move |ws, window, cx| ws.open_sql_on(shop, MAIN_SQL.into(), false, window, cx));
            let tab = self.workspace.read_with(&self.cx, |ws, _| ws.front_query()).expect("a query tab in front");
            let t = tab.clone();
            self.act(move |window, cx| {
                t.update(cx, |t, cx| t.replay_run(Engine::Postgres, 1, main_rows(), window, cx))
            });
            tab
        }
    }

    /// Fails when the image is one flat colour or close to it: a frame that
    /// drew nothing, or only a background.
    fn assert_not_blank(name: &str, image: &image::RgbaImage) {
        let (w, h) = image.dimensions();
        let mut colours = std::collections::HashSet::new();
        let first = *image.get_pixel(0, 0);
        let mut differing = 0u64;
        let mut samples = 0u64;
        for y in (0..h).step_by(3) {
            for x in (0..w).step_by(3) {
                let p = *image.get_pixel(x, y);
                samples += 1;
                if p != first {
                    differing += 1;
                }
                if colours.len() < 4096 {
                    colours.insert(p.0);
                }
            }
        }
        assert!(colours.len() >= 16, "{name}: only {} colours: blank or nearly blank", colours.len());
        assert!(differing * 200 > samples, "{name}: more than 99.5% of the frame is one colour");
        let opaque = image.pixels().filter(|p| p.0[3] == 255).count() as u64;
        assert!(opaque * 2 > (w as u64 * h as u64), "{name}: mostly transparent");
    }

    // -----------------------------------------------------------------------
    // Screens
    // -----------------------------------------------------------------------

    /// 1. No saved connection: the start screen is the window.
    fn start(shot: &mut Shot) {
        shot.look(|w, _| assert!(w.try_find("start-view").is_some(), "the start screen shows"));
        shot.capture("start");
    }

    /// 2–3. Two connection tabs, query tabs with the active-tab lines, the
    /// gear; the editor's highlighted SQL, the grid with typed headers, the
    /// receipt; then Messages.
    fn workspace(shot: &mut Shot) {
        shot.connect();
        let tab = shot.query_tabs();
        shot.look(|w, _| {
            assert!(w.try_find("preferences").is_some(), "the gear");
            assert!(w.try_find("results-grid").is_some(), "the grid");
        });
        shot.capture("workspace");
        let t = tab.clone();
        shot.act(move |_, cx| t.update(cx, |t, cx| t.set_output_kind(OutputKind::Messages, cx)));
        shot.capture("query-messages");
        // A failed statement: the Messages tab with the error.
        let t = tab.clone();
        shot.act(move |window, cx| {
            t.update(cx, |t, cx| {
                t.replay_run(
                    Engine::Postgres,
                    1,
                    failed(0, MAIN_SQL, "column o.placed_at does not exist\nLINE 1: SELECT o.id, o.status, c.name AS customer, o.total, o.placed_at\n                                                                ^"),
                    window,
                    cx,
                )
            })
        });
        shot.capture("query-error");
    }

    /// 4a. The column header menu (with Pin column).
    fn grid_menus(shot: &mut Shot) {
        shot.connect();
        shot.query_tabs();
        // The menu button shows on the hovered header.
        shot.act(|window, cx| {
            let at = window.find(ElementId::from(("sort-header", 1usize))).bounds().center();
            window.pointer_move(at, None, cx);
        });
        shot.click(ElementId::from(("column-menu", 1usize)));
        shot.look(|w, _| {
            assert!(w.find_all_by_label("Pin column").iter().any(|e| e.visible()), "the header menu has Pin column")
        });
        shot.capture("grid-column-menu");
        shot.press("escape");
        // The grid's right-click menu on a cell: the kit sends it only for a
        // data cell, and column 0 holds the row numbers.
        shot.act(|window, cx| {
            window.within("results-grid").right_click(ElementId::Name("table-cell-1:2".into()), cx);
        });
        shot.capture("grid-cell-menu");
    }

    /// 4b. The editor's drawn right-click menu.
    fn editor_menu(shot: &mut Shot) {
        shot.connect();
        shot.query_tabs();
        shot.act(|window, cx| {
            // The editor fills the tab above the output panel.
            let grid = window.find("results-grid").bounds();
            let y = grid.top() - px(170.);
            let at = point(grid.left() + px(180.), if y < px(150.) { px(150.) } else { y });
            window.pointer_move(at, None, cx);
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
            window.pointer_down(at, MouseButton::Right, cx);
            window.pointer_up(at, MouseButton::Right, cx);
        });
        shot.look(|w, _| {
            assert!(
                w.find_all_by_label("Format SQL").iter().any(|e| e.visible())
                    || w.find_all_by_label("Run statement").iter().any(|e| e.visible()),
                "the editor menu is open"
            )
        });
        shot.capture("editor-menu");
    }

    /// 5. ⌘K: All, a table with its preview, Recent queries with a row
    /// selected and its preview.
    fn palette(shot: &mut Shot) {
        shot.connect();
        shot.query_tabs();
        shot.ws(|ws, window, cx| ws.open_palette(window, cx));
        shot.look(|w, _| assert!(w.try_find("command").is_some(), "the palette is open"));
        shot.capture("palette-all");
        shot.type_text("orders");
        shot.capture("palette-table");
        shot.press("escape");
        shot.press("escape");
        shot.ws(|ws, window, cx| ws.open_recent_queries(window, cx));
        shot.press("down");
        shot.capture("palette-recent");
    }

    /// 5b. A ~150-line recent query: the preview shows its top with a
    /// scrollbar, then (wheel over the preview) its end, `FROM public.orders`.
    fn palette_recent_long(shot: &mut Shot) {
        shot.connect();
        shot.query_tabs();
        shot.ws(|ws, window, cx| ws.open_recent_queries(window, cx));
        shot.look(|w, _| assert!(w.try_find("palette-preview-sql").is_some(), "the preview shows the SQL"));
        shot.capture("palette-recent-long");
        shot.act(|window, cx| {
            window.scroll("palette-preview-sql", ScrollDelta::Pixels(point(px(0.), px(-100_000.))), cx);
        });
        shot.capture("palette-recent-long-end");
    }

    /// 6. The sidebar's tree with a table selected, and the inspector.
    fn sidebar(shot: &mut Shot) {
        shot.connect();
        shot.query_tabs();
        let explorer = shot.workspace.read_with(&shot.cx, |ws, _| ws.explorer().clone());
        let node = explorer.read_with(&shot.cx, |e, cx| e.node_of("orders", cx));
        if let Some(node) = node {
            shot.click(ElementId::Name(format!("explorer-row-{node}").into()));
        }
        if !shot.workspace.read_with(&shot.cx, |ws, _| ws.is_inspector_visible()) {
            shot.command(ShellCommand::ToggleDetails);
        }
        let inspector = shot.workspace.read_with(&shot.cx, |ws, _| ws.inspector().clone());
        let id = shot.shop();
        shot.act(move |_, cx| inspector.update(cx, |i, cx| i.show_loaded(id, orders_details(), cx)));
        shot.capture("sidebar-inspector");
    }

    /// 7. The Activity panel with your statements and an error.
    fn activity(shot: &mut Shot) {
        shot.connect();
        let tab = shot.query_tabs();
        let shop = shot.shop();
        shot.cx.update(|cx| {
            let log = StatementLog::global(cx).read(cx).activity().clone();
            let t = Tracer::new(log, "shop".into(), Some(shop)).with_engine(Engine::Postgres);
            let now = Instant::now();
            t.record(Origin::User, "SELECT count(*) FROM customers", now, Ok("1 row".into()));
            t.record(Origin::User, MAIN_SQL, now, Ok("7 rows".into()));
            t.record(Origin::User, "UPDATE orders SET status = 'shipped' WHERE id = 1041", now, Ok("1 row affected".into()));
            t.record(Origin::User, "SELECT * FROM order_item", now, Err("relation \"order_item\" does not exist".into()));
            t.record(Origin::User, "SELECT p.name, sum(i.quantity) FROM order_items i JOIN products p ON p.id = i.product_id GROUP BY p.name", now, Ok("18 rows".into()));
        });
        shot.cx.advance_clock(Duration::from_millis(20));
        let t = tab.clone();
        shot.act(move |_, cx| t.update(cx, |t, cx| t.set_output_kind(OutputKind::Activity, cx)));
        shot.capture("activity");
    }

    /// 8. Preferences, each section.
    fn preferences(shot: &mut Shot) {
        shot.connect();
        shot.command(ShellCommand::Preferences);
        shot.look(|w, _| assert!(w.try_find("pref-done").is_some(), "Preferences is open"));
        for (id, name) in [
            ("pref-General", "prefs-general"),
            ("pref-Editor", "prefs-editor"),
            ("pref-Results", "prefs-results"),
            ("pref-History", "prefs-history"),
            ("pref-Terminal", "prefs-terminal"),
            ("pref-Scripts", "prefs-scripts"),
            ("pref-Keyboard shortcuts", "prefs-shortcuts"),
            ("pref-About", "prefs-about"),
        ] {
            shot.click(id);
            shot.capture(name);
        }
    }

    /// 9. The connection dialog: its start, each engine's form.
    fn dialog(shot: &mut Shot) {
        shot.connect();
        // ⌘N opens the palette at Connections since Phase 11; open the dialog itself.
        shot.act(|window, cx| jnana_connections::open_connection_dialog(jnana_connections::Mode::New, window, cx));
        shot.look(|w, _| assert!(w.try_find("engine-tile-PG").is_some(), "the dialog's start"));
        shot.capture("dialog-start");
        for (tile, name) in [("engine-tile-PG", "dialog-postgres"), ("engine-tile-MY", "dialog-mysql"), ("engine-tile-OR", "dialog-oracle")] {
            shot.click(tile);
            shot.look(|w, _| assert!(w.try_find("host").is_some() || w.try_find("form").is_some(), "{name}: the form"));
            shot.capture(name);
            shot.click("back");
        }
    }

    /// 9b. Edit connection, opened on Safety (a production profile).
    fn dialog_safety(shot: &mut Shot) {
        shot.connect();
        let billing = shot.profiles.billing.id;
        shot.act(move |window, cx| {
            jnana_connections::open_connection_dialog(
                jnana_connections::Mode::Edit(billing, Some(jnana_connections::Section::Safety)),
                window,
                cx,
            )
        });
        shot.capture("dialog-safety");
    }

    /// 10. Result history: the timeline, then a Compare.
    fn history(shot: &mut Shot) {
        shot.connect();
        let shop = shot.shop();
        let key = QueryKey::of(shop, Engine::Postgres, HISTORY_SQL);
        shot.ws(move |ws, window, cx| ws.show_history(shop, key, Some(HISTORY_SQL.into()), window, cx));
        let tab = shot.workspace.read_with(&shot.cx, |ws, _| ws.front_history()).expect("the history tab is in front");
        let t = tab.clone();
        shot.wait("the history tab to load", move |cx| t.read_with(cx, |t, _| t.is_loaded() && !t.runs().is_empty()));
        shot.capture("history-timeline");
        let (newest, oldest) = tab.read_with(&shot.cx, |t, _| (t.runs()[0].id, t.runs()[t.runs().len() - 1].id));
        let t = tab.clone();
        shot.act(move |window, cx| t.update(cx, |t, cx| t.compare(newest, oldest, window, cx)));
        let t = tab.clone();
        shot.wait("the compare to open", move |cx| t.read_with(cx, |t, _| t.is_comparing()));
        shot.capture("history-compare");
    }

    /// 11. A terminal tab with a few blocks: rows, a write, an error.
    fn terminal(shot: &mut Shot) {
        shot.connect();
        let shop = shot.shop();
        shot.ws(move |ws, window, cx| ws.open_terminal(Some(shop), window, cx));
        let tab = shot.workspace.read_with(&shot.cx, |ws, _| ws.front_terminal()).expect("the terminal is in front");
        let t = tab.clone();
        shot.act(move |_, cx| t.update(cx, |t, _| t.simulate(Rc::new(answer))));
        for sql in [
            "select id, name, email from customers order by id limit 4;",
            "update orders set status = 'shipped' where id = 1041;",
            "select * from order_item;",
        ] {
            let t = tab.clone();
            shot.act(move |window, cx| t.update(cx, |t, cx| t.submit(sql, window, cx)));
            let t = tab.clone();
            shot.wait("the statement to finish", move |cx| t.read_with(cx, |t, _| !t.is_running()));
        }
        shot.capture("terminal");
        // The transaction line (TL9/TL10): an open transaction's write, its
        // ring, and the tail into the prompt's margin, fading.
        for (sql, open_after) in [("begin;", true), ("update orders set status = 'packed' where id = 1042;", true)] {
            let t = tab.clone();
            shot.act(move |window, cx| t.update(cx, |t, cx| t.submit(sql, window, cx)));
            let t = tab.clone();
            shot.wait("the statement to finish", move |cx| t.read_with(cx, |t, _| !t.is_running()));
            // The simulated session reads as in its transaction from BEGIN on.
            let t = tab.clone();
            shot.act(move |_, cx| t.update(cx, |t, _| t.simulate_txn_open(open_after)));
        }
        shot.capture("terminal-txn-open");
        // Builds 6–7: the tail was laid out but never painted. Its pixels,
        // not only its element: beside the prompt's margin the column
        // differs from the background just right of it.
        let tail = shot.look(|window, _| window.find("terminal-txn-tail").bounds());
        let file = shot.out.join(format!("terminal-txn-open-{}.png", theme_name(shot.theme)));
        let image = image::open(&file).expect("the shot").to_rgba8();
        let px = |x: f32, y: f32| *image.get_pixel((x * SCALE) as u32, (y * SCALE) as u32);
        let x = f32::from(tail.origin.x) + 4.;
        let painted = (4..40).map(|dy| f32::from(tail.origin.y) + dy as f32).filter(|&y| px(x, y) != px(x + 10., y)).count();
        assert!(painted > 20, "the tail paints beside the prompt's margin: {painted} of 36 rows at x {x} in {tail:?}");
    }

    /// The simulated server behind the terminal.
    fn answer(sql: &str) -> Option<Gated<StatementResult>> {
        let lower = sql.to_ascii_lowercase();
        // The terminal sends a statement without its `;`.
        let (outcome, kind) = if lower.contains("order_item") && !lower.contains("order_items") {
            (Outcome::Error("relation \"order_item\" does not exist".into()), StatementKind::Read)
        } else if lower.starts_with("update") {
            (Outcome::Affected(1), StatementKind::Write)
        } else {
            let columns = vec![
                jnana_db::Column::new("id", "int4"),
                jnana_db::Column::new("name", "text"),
                jnana_db::Column::new("email", "text"),
            ];
            let data = [
                ["1", "Ada Lovelace", "ada@example.com"],
                ["2", "Grace Hopper", "grace@example.com"],
                ["3", "Linus Torvalds", "linus@example.com"],
                ["4", "Barbara Liskov", "barbara@example.com"],
            ];
            let cells = data.iter().flat_map(|r| r.iter().map(|v| Some(Box::<str>::from(*v)))).collect();
            (Outcome::Rows(ResultSet { columns, cells, truncated: false }), StatementKind::Read)
        };
        let error_kind = matches!(outcome, Outcome::Error(_)).then_some(jnana_db::ErrorKind::Server);
        Some(Gated::Ran(StatementResult {
            sql: sql.to_string(),
            outcome,
            elapsed: Duration::from_millis(4),
            error_kind,
            note: None,
            kind,
            warnings: 0,
            sent: None,
        }))
    }

    // -----------------------------------------------------------------------
    // The Agent page (canvas "Jnana: agent activity", phase 16)
    // -----------------------------------------------------------------------
    //
    // The real page in the sidebar, fed through the same hooks as the app's
    // headless tests (`crates/app/tests/agent_page.rs`): an agent session
    // that holds shop without a socket, its own terminal with real blocks
    // (simulated server), and the log's entries as the agent's calls record
    // them. Times are fixed relative to the capture (entry `n` so many
    // seconds before it); the clock times printed are the run's own.

    const AGENT: &str = "Claude Code";

    /// The session board's statement handed to the user (ask_to_run).
    const HANDED: &str = "insert into orders_2024 select * from orders where shipped and created < '2025-01-01';";

    impl Shot {
        /// shop and warehouse connected, shop in agent mode, the Agent page
        /// in the sidebar.
        fn agent_page(&mut self) {
            self.connect();
            let shop = self.shop();
            self.cx.update(|cx| jnana::agent_mode::AgentMode::set(shop, true, cx));
            self.settle();
            self.command(ShellCommand::ShowAgentActivity);
            self.look(|w, _| assert!(w.try_find("agent-page").is_some(), "the Agent page shows"));
        }

        fn steps<R>(&mut self, f: impl FnOnce(&mut AgentSteps, &mut gpui_kit::Context<AgentSteps>) -> R) -> R {
            let r = self.cx.update(|cx| AgentSteps::global(cx).update(cx, f));
            self.settle();
            r
        }

        /// Adds `entry` on shop (with what the agent was told, if given); a
        /// step numbered 0 takes the agent's next step number. Its index.
        fn push(&mut self, mut entry: Entry, told: Option<Told>) -> usize {
            let shop = self.shop();
            self.steps(move |s, cx| {
                if entry.step == Some(0) {
                    entry.step = Some(s.next_step(shop));
                }
                match told {
                    Some(told) => s.push_told(shop, entry, told, cx),
                    None => s.push(shop, entry, cx),
                }
            })
        }

        /// A terminal on shop, in front, answered by [`answer`].
        fn terminal_tab(&mut self) -> Entity<TerminalTab> {
            let shop = self.shop();
            self.ws(move |ws, window, cx| ws.open_terminal(Some(shop), window, cx));
            let tab = self.workspace.read_with(&self.cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
            let t = tab.clone();
            self.act(move |_, cx| t.update(cx, |t, _| t.simulate(Rc::new(answer))));
            tab
        }

        /// [`AGENT`] holds shop with its own terminal (Terminal 2; Terminal
        /// 1 is yours), as after its open_terminal.
        fn agent_terminal(&mut self) -> Entity<TerminalTab> {
            let shop = self.shop();
            self.terminal_tab();
            let tab = self.terminal_tab();
            let t = tab.clone();
            self.cx.update(move |cx| {
                jnana::agents::hold_for_test(AGENT, shop, cx);
                jnana::agents::give_terminal_for_test(&t, cx);
                AgentSteps::global(cx).update(cx, |s, cx| s.set_agent(shop, AGENT, cx));
            });
            self.settle();
            tab
        }

        /// The terminal as the log names it ("Terminal 2").
        fn tab_name(&mut self, tab: &Entity<TerminalTab>) -> String {
            tab.read_with(&self.cx, |t, _| jnana::agent_log::tab_label(t.title().as_ref(), AGENT))
        }

        /// The agent runs `sql` in its terminal for step `step`: the block
        /// it made, when it ran.
        fn agent_run(&mut self, tab: &Entity<TerminalTab>, name: &str, sql: &str, why: &str, step: u32) -> Option<u64> {
            let (t, text, reason, name) = (tab.clone(), sql.to_string(), why.to_string(), name.to_string());
            self.act(move |window, cx| {
                t.update(cx, |t, cx| {
                    // Its query name, as the agent's `name` argument gives it.
                    t.mark_next_run(jnana_terminal::RunMark { names: vec![name], ..Default::default() });
                    t.run_for_agent(&text, &reason, Some(step), window, cx)
                });
            });
            let t = tab.clone();
            self.wait("the agent's statement to finish", move |cx| t.read_with(cx, |t, _| !t.is_running()));
            let sql = sql.trim().to_string();
            tab.read_with(&self.cx, |t, _| t.blocks().last().filter(|b| b.input.trim() == sql).map(|b| b.id))
        }

        /// One of the agent's steps that ran `sql` in `tab` as `name`.
        fn agent_step(&mut self, tab: &Entity<TerminalTab>, name: &str, sql: &str, why: &str, told: Told) -> usize {
            let shop = self.shop();
            let step = self.steps(move |s, _| s.next_step(shop));
            let block = self.agent_run(tab, name, sql, why, step);
            let entry = Entry {
                step: Some(step),
                tab: Some(tab.downgrade()),
                block,
                name: Some(name.into()),
                sql: Some(sql.into()),
                ..agent_entry(why)
            };
            self.push(entry, Some(told))
        }

        /// The page's log scrolled to its end.
        fn log_to_end(&mut self) {
            self.act(|window, cx| window.scroll("agent-activity", ScrollDelta::Pixels(point(px(0.), px(-100_000.))), cx));
            self.pointer_away();
        }

        /// The pointer off the page, on the tab strip's empty end: a wheel
        /// or click leaves it over a row, which then draws its hover tint.
        fn pointer_away(&mut self) {
            self.act(|window, cx| window.pointer_move(point(px(1070.), px(50.)), None, cx));
        }

        /// Clicks the list's filter `label` (All, Needs you, Changes,
        /// Problems: phase 20's segmented words).
        fn log_tab(&mut self, label: &str) {
            let id = format!("agent-filter-{}", label.to_lowercase().replace(' ', "-"));
            self.act(move |window, cx| {
                let filter = window.try_find(id.clone()).unwrap_or_else(|| panic!("the list's filter {id}"));
                let at = filter.bounds().center();
                window.pointer_move(at, None, cx);
                window.pointer_down(at, MouseButton::Left, cx);
                window.pointer_up(at, MouseButton::Left, cx);
            });
        }

        /// A few steps of the agent's in its terminal, the last ~1 min ago:
        /// the base of the header screens.
        fn agent_few_steps(&mut self) -> Entity<TerminalTab> {
            self.agent_page();
            let tab = self.agent_terminal();
            self.push(Entry::presence(RunBy::You, None, "You turned agent mode on".into(), ""), None);
            let shop = self.shop();
            self.steps(move |s, cx| s.arrive(shop, cx));
            self.agent_step(&tab, "First customers", "select id, name, email from customers order by id limit 4;", "check who ordered today", told_ok(r#"{"step":1,"status":"done","rows":4}"#));
            self.agent_step(&tab, "Ship order 1041", "update orders set status = 'shipped' where id = 1041;", "ship the paid order", told_ok(r#"{"step":2,"status":"done","rows_affected":1}"#));
            self.steps(move |s, cx| s.set_times_ago_for_test(shop, &[300, 295, 120, 60], cx));
            tab
        }

        /// The session board's story on shop: what the agent did, in order.
        /// Returns its terminal and the index of the error's entry.
        fn agent_story(&mut self) -> (Entity<TerminalTab>, usize) {
            self.agent_page();
            let shop = self.shop();
            let tab = self.agent_terminal();
            let at = self.tab_name(&tab);
            // As the header says it ("Holds shop since 16:52").
            let held = self
                .cx
                .update(move |cx| jnana::agents::holder(shop, cx))
                .map(|(_, since)| since.with_timezone(&Local).format("%H:%M").to_string())
                .unwrap_or_default();

            // Presence: one actor per line.
            self.push(Entry::presence(RunBy::You, None, "You turned agent mode on".into(), ""), None);
            self.steps(move |s, cx| s.arrive(shop, cx));
            // The first thread: open its terminal, reads (folded), a run, a
            // dry run, an allowed write and Jnana's COMMIT.
            let opened = Entry { step: Some(0), title: format!("Opened {at}"), tab: Some(tab.downgrade()), ..agent_entry("check today’s paid orders") };
            self.push(opened, Some(told_ok(&format!(r#"{{"terminal":"t2","title":"{at}"}}"#))));
            let t = tab.clone();
            self.steps(move |s, cx| {
                for _ in 0..3 {
                    s.read(shop, AGENT, Some(&t), None, cx);
                }
            });
            self.agent_step(&tab, "First customers", "select id, name, email from customers order by id limit 4;", "check today’s paid orders", told_ok(r#"{"step":2,"status":"done","rows":4,"columns":["id","name","email"]}"#));
            let dry = Entry {
                step: Some(0),
                name: Some("Ship order 1041".into()),
                sql: Some("update orders set status = 'shipped' where id = 1041;".into()),
                tag: Some("dry run".into()),
                tab: Some(tab.downgrade()),
                ..agent_entry("ship the paid order")
            };
            self.push(dry, Some(Told { sub: "Dry run: 1 row would change; Jnana rolled it back.".into(), answer: r#"{"step":3,"dry_run":{"rows_affected":1,"rolled_back":true}}"#.into(), at: Local::now(), failed: false }));
            let write = self.agent_step(&tab, "Ship order 1041", "update orders set status = 'shipped' where id = 1041;", "ship the paid order", told_ok(r#"{"step":4,"status":"done","rows_affected":1,"approved":"you"}"#));
            self.steps(move |s, cx| s.update(shop, write, |e| e.tag = Some("approved".into()), cx));
            let t = tab.clone();
            self.cx.update(move |cx| jnana::agents::note_commit_for_test(&t, Some(4), r#"{"commit":{"status":"committed"}}"#, cx));
            self.settle();
            // Codex, refused: it stands alone with its own mark.
            let codex = Entry { by: RunBy::Agent, actor: Some("Codex".into()), title: "Was refused".into(), outcome: Some("not run: connection busy".into()), ..Entry::default() };
            let busy = Told {
                sub: format!("{AGENT} holds shop since {held}, so nothing Codex asked ran here."),
                answer: r#"{"error":{"code":"connection_busy","held_by":"Claude Code","connection":"shop"}}"#.into(),
                at: Local::now(),
                failed: false,
            };
            self.push(codex, Some(busy));
            // 12 min later: a second thread, a merge note, a reconnect, an
            // error, and a statement handed over waiting in its terminal.
            self.agent_step(&tab, "Customers without orders", "select id, name, email from customers where id > 2;", "find customers without orders", told_ok(r#"{"step":5,"status":"done","rows":4}"#));
            let merged = Entry { by: RunBy::Jnana, title: "The copy it asked for is now shop".into(), outcome: Some("merged".into()), ..Entry::default() };
            self.push(merged, Some(Told {
                sub: format!("{AGENT} asked for a connection you merged into shop; Jnana used shop and told it so."),
                answer: format!(r#"{{"connection_merged":{{"was":"{}","now":"{shop}","name":"shop"}}}}"#, Uuid::nil()),
                at: Local::now(),
                failed: false,
            }));
            let reconnect = Entry { step: Some(0), title: format!("{AGENT} reconnected {at}"), tab: Some(tab.downgrade()), ..agent_entry("check the orders count again after the restart") };
            self.push(reconnect, Some(Told {
                sub: "Reconnected on attempt 2 of 3 (attempt 1 didn’t answer) · pid 41822".into(),
                answer: r#"{"status":"connected","connection":"shop","pid":41822,"attempts":2,"by":"Claude Code"}"#.into(),
                at: Local::now(),
                failed: false,
            }));
            let error = self.agent_step(&tab, "List order items", "select * from order_item;", "check the orders count again after the restart", Told {
                sub: String::new(),
                answer: r#"{"step":7,"status":"error","error":{"code":"server","message":"relation \"order_item\" does not exist"}}"#.into(),
                at: Local::now(),
                failed: true,
            });
            // A statement handed to the user with ask_to_run, waiting (17-0:
            // agents no longer ask questions in Jnana).
            let handed = Entry {
                step: Some(8),
                title: HANDED.into(),
                name: Some("Archive 2024 orders".into()),
                tag: Some("waiting".into()),
                tab: Some(tab.downgrade()),
                ..agent_entry("archive the shipped 2024 orders, which your access doesn't allow me to run")
            };
            self.push(handed, None);
            // Seconds before the capture, entry by entry: 12 quiet minutes
            // after Codex; steps 6 and 7 in one 20 s slot of the rail.
            self.steps(move |s, cx| s.set_times_ago_for_test(shop, &[1010, 1000, 995, 990, 985, 970, 960, 959, 955, 215, 200, 152, 145, 30], cx));
            let n = self.steps(move |s, _| s.entries(shop).len());
            assert_eq!(n, 14, "the story's entries");
            (tab, error)
        }

    }

    /// An entry of [`AGENT`]'s, for `why`.
    fn agent_entry(why: &str) -> Entry {
        Entry { by: RunBy::Agent, actor: Some(AGENT.into()), reason: why.into(), ..Entry::default() }
    }

    fn told_ok(answer: &str) -> Told {
        Told { sub: String::new(), answer: answer.into(), at: Local::now(), failed: false }
    }

    /// The session board: presence, a thread with a run, folded reads, a
    /// dry run, an allowed write with its stamp, Jnana's COMMIT on the
    /// thread, Codex's refusal on its own, a 12 min break, a second thread
    /// with a merge note, a reconnect, the error selected (its block in
    /// Terminal 2) and the question waiting there; then the log's end.
    fn agent_session(shot: &mut Shot) {
        let (_, error) = shot.agent_story();
        // The log's start: presence, the first thread, Codex.
        shot.act(|window, cx| window.scroll("agent-activity", ScrollDelta::Pixels(point(px(0.), px(100_000.))), cx));
        shot.pointer_away();
        shot.capture("agent-session-start");
        shot.log_to_end();
        shot.click(format!("agent-entry-{error}"));
        shot.pointer_away();
        shot.capture("agent-session");
        shot.log_to_end();
        shot.capture("agent-session-end");
    }

    /// The same, with the error's step selected as its block's label
    /// selects it: its detail, with what the agent was told (phase 20:
    /// there is no exact answer to open).
    fn agent_detail_open(shot: &mut Shot) {
        let (_, error) = shot.agent_story();
        let shop = shot.shop();
        shot.ws(move |ws, window, cx| ws.show_agent_step_answer(shop, 7, window, cx));
        shot.log_to_end();
        shot.look(move |w, _| assert!(w.try_find(format!("agent-entry-{error}-told")).is_some(), "what the agent was told shows"));
        shot.capture("agent-detail-open");
    }

    /// The header: Working, Waiting, Idle, Left, Released (phase 20: the
    /// status word; Stop for a statement is the strip's, not the header's).
    fn agent_header_states(shot: &mut Shot) {
        shot.agent_few_steps();
        let shop = shot.shop();
        shot.steps(move |s, cx| s.set_state(shop, AgentState::Working("Running “Ship order 1041”".into()), cx));
        shot.look(|w, _| {
            let status = w.try_find("agent-status").and_then(|e| e.label().map(str::to_string)).unwrap_or_default();
            assert!(status.ends_with(", Working"), "the header says Working: {status:?}");
        });
        shot.capture("agent-header-working");
        shot.steps(move |s, cx| s.set_state(shop, AgentState::Waiting("Its statement waits in Terminal 2's prompt".into()), cx));
        shot.capture("agent-header-waiting");
        shot.steps(move |s, cx| {
            s.set_state(shop, AgentState::Idle, cx);
            s.age_for_test(shop, chrono::Duration::minutes(2), cx);
        });
        shot.capture("agent-header-idle");
        shot.cx.update(jnana::agents::leave_for_test);
        shot.settle();
        shot.capture("agent-header-left");
        shot.ws(move |ws, window, cx| ws.request_release(shop, window, cx));
        shot.click("agent-release-confirm");
        shot.capture("agent-header-released");
    }

    /// Release's confirmation open, Cancel focused.
    fn agent_release_confirm(shot: &mut Shot) {
        shot.agent_few_steps();
        let shop = shot.shop();
        shot.ws(move |ws, window, cx| ws.request_release(shop, window, cx));
        shot.look(|w, _| assert!(w.try_find("agent-release-confirm").is_some(), "the confirmation is open"));
        shot.capture("agent-release-confirm");
    }

    /// The Always allowed chip's menu open.
    fn agent_allow_menu(shot: &mut Shot) {
        shot.agent_few_steps();
        let shop = shot.shop();
        // Allowed 5 minutes before the capture.
        let since = (chrono::Utc::now() - chrono::Duration::minutes(5)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        shot.cx.update(move |cx| {
            jnana_ui::AppPrefs::update(cx, |p| {
                p.agents.set_allowed(AGENT, shop, jnana_db::AllowKind::Edits, true, &since);
                p.agents.set_allowed(AGENT, shop, jnana_db::AllowKind::Commits, true, &since);
            })
        });
        shot.settle();
        shot.click("agent-allow");
        shot.capture("agent-allow-menu");
    }

    /// The log's Problems and Needs you tabs.
    fn agent_tabs(shot: &mut Shot) {
        shot.agent_story();
        shot.log_tab("Problems");
        shot.capture("agent-problems");
        shot.log_tab("Needs you");
        shot.capture("agent-needs-you");
    }

    /// No agent connected yet; then one connected with no steps.
    fn agent_empty(shot: &mut Shot) {
        shot.agent_page();
        shot.capture("agent-empty-none");
        let shop = shot.shop();
        shot.cx.update(move |cx| {
            jnana::agents::hold_for_test(AGENT, shop, cx);
            AgentSteps::global(cx).update(cx, |s, cx| {
                s.set_agent(shop, AGENT, cx);
                s.arrive(shop, cx);
            });
        });
        shot.settle();
        shot.capture("agent-empty-connected");
    }

    /// The session at ~247 px: the four filters whole, nothing clipped;
    /// then Problems picked.
    fn agent_narrow(shot: &mut Shot) {
        shot.agent_story();
        shot.capture("agent-narrow");
        shot.log_tab("Problems");
        assert_eq!(shot.workspace.read_with(&shot.cx, |ws, _| ws.agent_log_tab()), "Problems");
        shot.capture("agent-narrow-problems");
    }
}
