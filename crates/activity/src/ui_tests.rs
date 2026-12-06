//! Headless tests of the Activity view on GPUI's test platform: what a
//! drawn view reads, the "show internal" preference, Clear, and the row
//! menu that only rows with bound values get (C3).

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui_kit::component::table::TableEvent;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use jnana_connections::StatementLog;
use jnana_db::{Bind, BoundStatement, Engine, Origin, Tracer};
use jnana_ui::AppPrefs;

use super::ActivityView;

fn setup(cx: &mut TestAppContext) {
    static CONFIG: OnceLock<PathBuf> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("jnana-activity-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("create a temp folder");
        // SAFETY: set once, before any App of this process reads them.
        unsafe {
            std::env::set_var("JNANA_CONFIG_DIR", &dir);
            std::env::set_var("JNANA_NO_KEYCHAIN", "1");
            // No scan for databases on this computer: it would save what it finds
            // into the shared config folder (other tests then see an active
            // connection) and wake the test scheduler from its own thread.
            std::env::set_var("JNANA_NO_DISCOVERY", "1");
        }
        dir
    });
    cx.update(|cx| {
        gpui_kit::init(cx);
        jnana_ui::init(cx);
        jnana_connections::init(cx);
        AppPrefs::update(cx, |p| p.show_internal_activity = false);
    });
}

/// A drawn Activity view.
fn open(cx: &mut TestAppContext) -> (Entity<ActivityView>, &mut VisualTestContext) {
    setup(cx);
    let (view, cx) = cx.add_window_view(ActivityView::new);
    cx.run_until_parked();
    (view, cx)
}

fn tracer(cx: &mut VisualTestContext) -> Tracer {
    cx.update(|_, cx| Tracer::new(StatementLog::global(cx).read(cx).activity().clone(), "shop".into(), None).with_engine(Engine::Postgres))
}

/// Lets the log announce its appends (once per frame) and the view redraw.
fn settle(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
}

fn statements(view: &Entity<ActivityView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |v, cx| v.table.read(cx).delegate().entries.iter().map(|e| e.sql.clone()).collect())
}

#[gpui_kit::test]
fn a_drawn_view_shows_the_newest_first_and_jnana_s_own_only_when_asked(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let t = tracer(cx);
    t.record(Origin::User, "SELECT 1", Instant::now(), Ok("1 row".into()));
    t.record(Origin::Internal, "SELECT current_schema()", Instant::now(), Ok("1 row".into()));
    t.record(Origin::User, "SELECT 2", Instant::now(), Err("boom".into()));
    settle(cx);
    assert_eq!(statements(&view, cx), ["SELECT 2", "SELECT 1"], "your statements, newest first");
    // The preference filters what the view holds, without a new read.
    let reads = view.read_with(cx, |v, _| v.reads());
    cx.update(|_, cx| AppPrefs::update(cx, |p| p.show_internal_activity = true));
    cx.run_until_parked();
    assert_eq!(statements(&view, cx), ["SELECT 2", "SELECT current_schema()", "SELECT 1"]);
    assert_eq!(view.read_with(cx, |v, _| v.reads()), reads, "no new read");
    cx.update(|_, cx| AppPrefs::update(cx, |p| p.show_internal_activity = false));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, cx| v.count(cx)), 2);
}

#[gpui_kit::test]
fn clear_empties_the_view_and_later_statements_still_show(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let t = tracer(cx);
    t.record(Origin::User, "SELECT 1", Instant::now(), Ok("1 row".into()));
    settle(cx);
    assert_eq!(view.read_with(cx, |v, cx| v.count(cx)), 1);
    cx.update(|_, cx| StatementLog::global(cx).update(cx, |log, cx| log.clear(cx)));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, cx| v.count(cx)), 0);
    // The sequence keeps growing after a clear: the next statement is read.
    t.record(Origin::User, "SELECT 2", Instant::now(), Ok("1 row".into()));
    settle(cx);
    assert_eq!(statements(&view, cx), ["SELECT 2"]);
    assert_eq!(cx.update(|_, cx| ActivityView::logged_count(cx)), 1);
}

#[gpui_kit::test]
fn only_a_row_with_values_opens_the_row_menu(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let t = tracer(cx);
    t.record(Origin::User, "SELECT 1", Instant::now(), Ok("1 row".into()));
    let bound = BoundStatement {
        sql: "UPDATE public.orders SET status = $1 WHERE id = $2".into(),
        binds: vec![Bind::new("status", "text", Some("paid".into())), Bind::new("id", "int8", Some("7".into()))],
    };
    t.record_bound(Origin::User, &bound, Instant::now(), Ok("1 row".into()));
    settle(cx);
    let table = view.read_with(cx, |v, _| v.table.clone());
    let right_click = |row: usize, cx: &mut VisualTestContext| {
        table.update(cx, |_, cx| cx.emit(TableEvent::RightClickedCell(row, 4)));
        cx.run_until_parked();
    };
    // Row 1 is the plain SELECT (the UPDATE is newer).
    right_click(1, cx);
    assert!(!view.read_with(cx, |v, _| v.row_menu_open()), "no menu without values");
    right_click(0, cx);
    assert!(view.read_with(cx, |v, _| v.row_menu_open()), "Copy as literal SQL");
    assert_eq!(
        view.read_with(cx, |v, cx| v.table.read(cx).delegate().entries[0].literal_sql()),
        Some("UPDATE public.orders SET status = 'paid' WHERE id = 7".to_string())
    );
    // A later right-click on a plain row closes it.
    right_click(1, cx);
    assert!(!view.read_with(cx, |v, _| v.row_menu_open()));
}
