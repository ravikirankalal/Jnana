//! The app under the benchmark: one test window that shows one tab at a
//! time, with real query tabs and Terminal tabs fed results without a server.
//!
//! A query result takes the run's own steps (`QueryTab::replay_run`), its
//! entry is in the statement log so Activity keeps its rows; a Terminal
//! block takes `TerminalTab::submit` with the app's grid installed.
//!
//! Not here: the data (`data.rs`), which numbers are taken (`main.rs`).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyView, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels, Point, Render, Styled as _,
    TestAppContext, VisualTestContext, Window, div, point, px,
};
use jnana_db::{ActivityEntry, Engine, Gated, Origin, Outcome, ResultSet, StatementKind, StatementResult, StreamEvent};
use jnana_query::{OutputKind, QueryTab};
use jnana_scripts::{SaveNewMode, Scripts};
use jnana_terminal::TerminalTab;
use uuid::Uuid;

use crate::data::{Run, events};

/// The one connection every Terminal is on.
const CONNECTION: Uuid = Uuid::from_u128(0x4A4E_414E_4100_0031);

/// The window: the tab in front, or nothing.
struct Host {
    shown: Option<AnyView>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.shown.clone())
    }
}

/// A Terminal tab and where its next statement's rows are put.
pub struct Terminal {
    pub tab: Entity<TerminalTab>,
    next: Rc<RefCell<Option<ResultSet>>>,
}

/// A run of a query tab, ready to be played.
pub struct Prepared {
    statements: usize,
    events: Vec<StreamEvent>,
}

pub struct Bench {
    host: Entity<Host>,
    vcx: VisualTestContext,
    /// Numbers each statement, so each has its own text.
    statement: usize,
}

fn temp_dir(what: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jnana-bench-{what}-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("create a temp folder");
    dir
}

/// Milliseconds `work` takes.
pub fn timed(work: impl FnOnce()) -> f64 {
    let began = Instant::now();
    work();
    began.elapsed().as_secs_f64() * 1000.
}

impl Bench {
    /// `kept_results`: how many results a tab's Activity keeps the rows of
    /// (`None`: as shipped).
    pub fn new(cx: &mut TestAppContext, kept_results: Option<usize>) -> Self {
        static CONFIG: OnceLock<PathBuf> = OnceLock::new();
        CONFIG.get_or_init(|| {
            let dir = temp_dir("config");
            // SAFETY: set once, before any App of this process reads them;
            // the cases run one at a time (`main.rs` holds a lock).
            unsafe {
                std::env::set_var("JNANA_CONFIG_DIR", &dir);
                std::env::set_var("JNANA_NO_KEYCHAIN", "1");
                std::env::set_var("JNANA_NO_DISCOVERY", "1");
                std::env::set_var("JNANA_NO_SESSION", "1");
            }
            dir
        });
        cx.executor().allow_parking();
        jnana_query::test_support::lift_kept_results(kept_results);
        let (window, host) = cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            jnana_connections::init(cx);
            jnana_scripts::init(cx);
            jnana_terminal::init(cx);
            jnana_terminal::grid_host::ResultGridFactory::new(jnana_query::mounted_grid).install(cx);
            let root = temp_dir("scripts");
            Scripts::global(cx).update(cx, |scripts, cx| {
                scripts.set_root(Some(root), cx);
                scripts.set_save_new_mode(SaveNewMode::JnanaFolder, cx);
            });
            gpui_kit::open_window(Default::default(), cx, |_, cx| cx.new(|_| Host { shown: None })).expect("open the test window")
        });
        let vcx = VisualTestContext::from_window(window, cx);
        vcx.run_until_parked();
        Self { host, vcx, statement: 0 }
    }

    /// One full frame.
    pub fn draw(&mut self) {
        self.vcx.run_until_parked();
        self.vcx.update(|window, cx| window.render_frame(cx));
        self.vcx.run_until_parked();
    }

    /// A few frames: grids are mounted and sized over several.
    pub fn settle(&mut self) {
        for _ in 0..4 {
            self.draw();
            self.vcx.update(|window, cx| {
                window.simulate_next_frame(cx);
            });
        }
    }

    /// Brings `view` to the front (or nothing) and draws it.
    pub fn show(&mut self, view: Option<AnyView>) {
        self.host.update(&mut self.vcx, |host, cx| {
            host.shown = view;
            cx.notify();
        });
        self.draw();
    }

    pub fn query_tab(&mut self) -> Entity<QueryTab> {
        self.vcx.update(|window, cx| cx.new(|cx| QueryTab::new(None, String::new(), false, window, cx)))
    }

    pub fn terminal(&mut self) -> Terminal {
        let tab = self.vcx.update(|window, cx| cx.new(|cx| TerminalTab::new(Uuid::new_v4(), CONNECTION, true, window, cx)));
        let next: Rc<RefCell<Option<ResultSet>>> = Rc::default();
        let feed = next.clone();
        tab.update(&mut self.vcx, |t, _| {
            t.simulate(Rc::new(move |text: &str| {
                let rows = feed.borrow_mut().take()?;
                Some(Gated::Ran(StatementResult {
                    sql: text.into(),
                    outcome: Outcome::Rows(rows),
                    elapsed: Duration::ZERO,
                    error_kind: None,
                    note: None,
                    kind: StatementKind::Read,
                    warnings: 0,
                    sent: None,
                }))
            }))
        });
        self.vcx.run_until_parked();
        Terminal { tab, next }
    }

    fn sql(&mut self) -> String {
        self.statement += 1;
        format!("SELECT * FROM bench_{};", self.statement)
    }

    /// Makes a run of `runs`, one a statement, and logs its statements as
    /// `tab`'s, as the session would.
    pub fn prepare(&mut self, tab: &Entity<QueryTab>, runs: &[Run]) -> Prepared {
        let tag = tab.read_with(&self.vcx, |t, _| t.activity_tag());
        tab.update(&mut self.vcx, |t, cx| t.run_starts_for_test(cx));
        let mut all = Vec::new();
        for (stmt, run) in runs.iter().enumerate() {
            let sql = run.sql.clone().unwrap_or_else(|| self.sql());
            all.extend(events(stmt, &sql, run));
            self.vcx.update(|_, cx| {
                let log = jnana_connections::StatementLog::try_global(cx).expect("the statement log");
                let entry = ActivityEntry { sql, origin: Origin::User, engine: Some(Engine::Postgres), tab: Some(tag), ..Default::default() };
                log.read(cx).activity().push(entry);
            });
        }
        Prepared { statements: runs.len(), events: all }
    }

    /// The rows arrive in `tab`.
    pub fn play(&mut self, tab: &Entity<QueryTab>, run: Prepared) {
        tab.update_in(&mut self.vcx, |t, window, cx| t.replay_run(Engine::Postgres, run.statements, run.events, window, cx));
        self.vcx.run_until_parked();
    }

    /// Puts `run`'s result in place for the Terminal's next statement, and
    /// gives that statement.
    pub fn prepare_block(&mut self, terminal: &Terminal, run: &Run) -> String {
        *terminal.next.borrow_mut() = Some(ResultSet { columns: run.shape.columns(), cells: run.cells(), truncated: false });
        run.sql.clone().unwrap_or_else(|| self.sql())
    }

    /// The statement is typed and its block filled.
    pub fn submit(&mut self, terminal: &Terminal, sql: &str) {
        terminal.tab.update_in(&mut self.vcx, |t, window, cx| t.submit(sql, window, cx));
        self.vcx.run_until_parked();
    }

    /// Activity forward in `tab`, drawn.
    pub fn open_activity(&mut self, tab: &Entity<QueryTab>) {
        tab.update_in(&mut self.vcx, |t, window, cx| t.show_activity(window, cx));
        self.draw();
    }

    pub fn show_results(&mut self, tab: &Entity<QueryTab>) {
        tab.update(&mut self.vcx, |t, cx| t.set_output_kind(OutputKind::Results, cx));
        self.draw();
    }

    /// Results (and the rows in them) that `tab`'s Activity keeps.
    pub fn kept(&mut self, tab: &Entity<QueryTab>) -> (usize, usize) {
        tab.read_with(&self.vcx, |t, _| t.kept_results_for_test())
    }

    /// Blocks of `terminal` that hold a table.
    pub fn tables(&mut self, terminal: &Terminal) -> usize {
        terminal.tab.read_with(&self.vcx, |t, _| t.blocks().iter().filter(|b| b.table.is_some()).count())
    }

    /// Sorts the shown result by its second column and draws it.
    pub fn sort(&mut self, tab: &Entity<QueryTab>) {
        let table = tab.read_with(&self.vcx, |t, _| t.shown_results()).expect("a result's grid");
        table.update(&mut self.vcx, |t, cx| {
            t.delegate_mut().cycle_sort(1);
            cx.notify();
        });
        self.draw();
    }

    /// Finds `needle` (or ends find) in the shown result and draws it.
    pub fn find(&mut self, tab: &Entity<QueryTab>, needle: Option<&str>) {
        let table = tab.read_with(&self.vcx, |t, _| t.shown_results()).expect("a result's grid");
        table.update(&mut self.vcx, |t, cx| {
            t.delegate_mut().set_find(needle);
            cx.notify();
        });
        self.draw();
    }

    /// The middle of the shown result's grid.
    pub fn grid_centre(&mut self) -> Point<Pixels> {
        self.vcx.update(|window, _| window.find("results-grid").bounds().center())
    }

    pub fn window_centre(&mut self) -> Point<Pixels> {
        self.vcx.update(|window, _| {
            let size = window.viewport_size();
            point(size.width * 0.5, size.height * 0.5)
        })
    }

    /// Thirty wheel steps at `at`, ten one way, ten back, ten again (`first`
    /// is the sign of the first ten: negative goes down): each step's time.
    pub fn wheel(&mut self, at: Point<Pixels>, first: f32) -> Vec<f64> {
        self.vcx.simulate_mouse_move(at, None, gpui_kit::Modifiers::default());
        (0..30)
            .map(|k| {
                let by = if (k / 10) % 2 == 0 { 90. * first } else { -90. * first };
                timed(|| {
                    let delta = gpui_kit::ScrollDelta::Pixels(point(px(0.), px(by)));
                    self.vcx.simulate_event(gpui_kit::ScrollEvent { position: at, delta, ..Default::default() });
                    self.vcx.update(|window, cx| {
                        window.simulate_next_frame(cx);
                    });
                    self.vcx.run_until_parked();
                })
            })
            .collect()
    }

    /// Closes a tab that is not in front: drops the last handle to it, and
    /// gives the time until it is released.
    pub fn close<T>(&mut self, tab: T) -> f64 {
        timed(|| {
            drop(tab);
            self.vcx.update(|_, _| {});
            self.vcx.run_until_parked();
        })
    }
}
