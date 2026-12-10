//! Headless UI tests of the history tab, on a store of its own in a
//! temporary folder.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use chrono::Local;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use jnana_db::history::{Capture, CapturedResult, History, HistoryLimits, NewRun, QueryKey, RunSource, StatusFilter};
use jnana_db::{Engine, StatementClass};
use uuid::Uuid;

use crate::compare::Shape;
use crate::filter::Filters;
use crate::timeline::Item;
use crate::{HistoryTab, HistoryTabEvent};

const SQL: &str = "select count(*) from customers";

fn temp_dir(what: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jnana-history-{what}-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("create a temp folder");
    dir
}

fn setup(cx: &mut TestAppContext) {
    static CONFIG: OnceLock<PathBuf> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let dir = temp_dir("config");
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
        crate::init(cx);
    });
}

fn cell(value: &str) -> CapturedResult {
    CapturedResult { columns: vec![("count".into(), "int8".into())], cells: vec![Some(value.into())] }
}

fn run(connection: Uuid, minutes_ago: i64, ok: bool, capture: Capture) -> NewRun {
    NewRun {
        connection,
        engine: Some(Engine::Postgres),
        sql: SQL.into(),
        at: Local::now() - chrono::Duration::minutes(minutes_ago),
        source: RunSource::QueryTab { title: "Query 1".into() },
        class: Some(StatementClass::Read),
        elapsed: Duration::from_millis(9),
        rows: ok.then_some(1),
        ok,
        summary: if ok { "1 row".into() } else { "relation \"customers\" does not exist".into() },
        capture,
        ..Default::default()
    }
}

/// A store with, oldest first: 1,204; 1,502 twice; an error; 1,616.
fn store() -> (Arc<History>, Uuid, QueryKey) {
    let history = Arc::new(History::open(&temp_dir("store"), HistoryLimits::default()).expect("open history"));
    let connection = Uuid::new_v4();
    history.record_run(run(connection, 50, true, Capture::Result(cell("1204"))));
    history.record_run(run(connection, 40, true, Capture::Result(cell("1502"))));
    history.record_run(run(connection, 30, true, Capture::Result(cell("1502"))));
    history.record_run(run(connection, 20, false, Capture::NotRead));
    history.record_run(run(connection, 10, true, Capture::Result(cell("1616"))));
    history.flush();
    (history, connection, QueryKey::of(connection, Engine::Postgres, SQL))
}

fn open(cx: &mut TestAppContext, history: Option<Arc<History>>, connection: Uuid, key: QueryKey) -> (Entity<HistoryTab>, &mut VisualTestContext) {
    setup(cx);
    let (tab, cx) = cx.add_window_view(move |window, cx| HistoryTab::with_history(history, connection, key, window, cx));
    cx.run_until_parked();
    (tab, cx)
}

#[gpui_kit::test]
fn the_timeline_folds_same_results_and_marks_changes(cx: &mut TestAppContext) {
    let (history, connection, key) = store();
    let (tab, cx) = open(cx, Some(history), connection, key);
    tab.read_with(cx, |t, _| {
        assert!(t.is_loaded());
        assert_eq!(t.runs().len(), 5);
        assert_eq!(t.title().as_ref(), "Results · select count(*) from cu…");
        // The newest run is selected.
        assert_eq!(t.selected(), Some(t.runs()[0].id));
        let groups = t.items().iter().filter(|i| matches!(i, Item::Group { .. })).count();
        assert_eq!(groups, 1, "{:?}", t.items());
        let changes: Vec<&str> =
            t.items().iter().filter_map(|i| if let Item::Change { text, .. } = i { Some(text.as_str()) } else { None }).collect();
        // As the store recorded them (RunRecord::change).
        assert_eq!(changes, ["count changed 1,502 → 1,616", "count changed 1,204 → 1,502"]);
    });
}

#[gpui_kit::test]
fn compare_puts_the_older_run_first_and_esc_closes_it(cx: &mut TestAppContext) {
    let (history, connection, key) = store();
    let (tab, cx) = open(cx, Some(history), connection, key);
    let (newest, oldest) = tab.read_with(cx, |t, _| (t.runs()[0].id, t.runs()[4].id));
    tab.update_in(cx, |t, window, cx| t.compare(newest, oldest, window, cx));
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.compared()), Some((oldest, newest, Some(Shape::Cell))));
    tab.update_in(cx, |t, window, cx| assert!(t.dismiss(window, cx)));
    assert!(!tab.read_with(cx, |t, _| t.is_comparing()));
}

#[gpui_kit::test]
fn compare_with_picks_the_second_run(cx: &mut TestAppContext) {
    let (history, connection, key) = store();
    let (tab, cx) = open(cx, Some(history), connection, key);
    let (newest, error) = tab.read_with(cx, |t, _| (t.runs()[0].id, t.runs()[1].id));
    tab.update(cx, |t, cx| t.start_picking(cx));
    assert!(tab.read_with(cx, |t, _| t.is_picking()));
    tab.update_in(cx, |t, window, cx| t.click_run(error, window, cx));
    cx.run_until_parked();
    // The error kept no result: the two run records are compared.
    assert_eq!(tab.read_with(cx, |t, _| t.compared()), Some((error, newest, Some(Shape::Message))));
    assert!(!tab.read_with(cx, |t, _| t.is_picking()));
}

#[gpui_kit::test]
fn the_outcome_filter_reads_only_matching_runs(cx: &mut TestAppContext) {
    let (history, connection, key) = store();
    let (tab, cx) = open(cx, Some(history), connection, key);
    tab.update(cx, |t, cx| t.set_filters(Filters { outcome: StatusFilter::Error, ..Filters::default() }, cx));
    cx.run_until_parked();
    tab.read_with(cx, |t, _| {
        assert_eq!(t.runs().len(), 1);
        assert!(!t.runs()[0].ok);
        // Filtered: no change lines.
        assert!(!t.items().iter().any(|i| matches!(i, Item::Change { .. })));
    });
    tab.update(cx, |t, cx| t.clear_filters(cx));
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.runs().len()), 5);
}

#[gpui_kit::test]
fn a_query_that_never_ran_shows_its_text_and_opens_in_a_query_tab(cx: &mut TestAppContext) {
    let history = Arc::new(History::open(&temp_dir("empty"), HistoryLimits::default()).expect("open history"));
    let connection = Uuid::new_v4();
    let key = QueryKey::of(connection, Engine::Postgres, SQL);
    let (tab, cx) = open(cx, Some(history), connection, key);
    let events = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&tab, move |_, e: &HistoryTabEvent, _| seen.lock().unwrap().push(e.clone())).detach();
    });
    tab.update(cx, |t, cx| t.set_sql(SQL.into(), cx));
    tab.read_with(cx, |t, _| {
        assert!(t.runs().is_empty());
        assert_eq!(t.tooltip().as_ref(), format!("Result history: {SQL}"));
    });
    tab.update(cx, |t, cx| t.open_in_query_tab(cx));
    let events = events.lock().unwrap().clone();
    assert_eq!(events, [HistoryTabEvent::TitleChanged, HistoryTabEvent::OpenInQueryTab { connection, sql: SQL.into() }]);
}

/// Phase 15c/15g: after the store moved a merged connection's rows, the
/// tab follows the query to the kept connection, runs and all.
#[gpui_kit::test]
fn a_merged_connections_history_tab_moves_with_its_runs(cx: &mut TestAppContext) {
    let (history, from, key) = store();
    let (tab, cx) = open(cx, Some(history.clone()), from, key);
    let to = Uuid::new_v4();
    let mut kept = jnana_db::ConnectionProfile::new(Engine::Postgres);
    kept.id = to;
    cx.update(|_, cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(kept, cx)));
    // The store's writer would wake the watch from its own thread.
    tab.update(cx, |t, _| t.stop_watching());
    history.move_connection(from, to, Engine::Postgres).expect("move");
    assert!(!tab.update(cx, |t, cx| t.move_connection(to, from, cx)), "not on that connection");
    assert!(tab.update(cx, |t, cx| t.move_connection(from, to, cx)));
    cx.run_until_parked();
    tab.read_with(cx, |t, _| {
        assert_eq!(t.connection(), to);
        assert_eq!(t.key(), QueryKey::of(to, Engine::Postgres, SQL));
        assert_eq!(t.runs().len(), 5);
        assert_eq!(t.sql(), SQL);
    });
}

#[gpui_kit::test]
fn a_cleared_history_empties_the_tab_and_keeps_the_filters_and_text(cx: &mut TestAppContext) {
    let (history, connection, key) = store();
    let (tab, cx) = open(cx, Some(history.clone()), connection, key);
    let filters = Filters { outcome: StatusFilter::Ok, ..Filters::default() };
    tab.update(cx, |t, cx| t.set_filters(filters.clone(), cx));
    cx.run_until_parked();
    let (newest, oldest) = tab.read_with(cx, |t, _| (t.runs()[0].id, t.runs()[3].id));
    tab.update_in(cx, |t, window, cx| t.compare(newest, oldest, window, cx));
    cx.run_until_parked();
    // Another connection's clear leaves the tab as it is.
    cx.update(|_, cx| jnana_ui::HistoryCleared::notify(Some(Uuid::new_v4()), cx));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.is_comparing()));
    // This connection's clear, as Preferences sends it once committed. The
    // store's writer would wake the tab's store watch from its own thread,
    // which the test scheduler rejects: HistoryCleared alone drives this.
    tab.update(cx, |t, _| t.stop_watching());
    history.clear_connection(connection).expect("clear");
    cx.update(|_, cx| jnana_ui::HistoryCleared::notify(Some(connection), cx));
    cx.run_until_parked();
    tab.read_with(cx, |t, _| {
        assert!(t.runs().is_empty());
        assert!(!t.is_comparing());
        assert_eq!(t.selected(), None);
        assert_eq!(t.filters(), &filters);
        assert_eq!(t.sql(), SQL);
        assert_eq!(t.title().as_ref(), "Results · select count(*) from cu…");
    });
}

#[gpui_kit::test]
fn arrows_move_the_selection_down_the_timeline(cx: &mut TestAppContext) {
    let (history, connection, key) = store();
    let (tab, cx) = open(cx, Some(history), connection, key);
    let second = tab.read_with(cx, |t, _| t.runs()[1].id);
    tab.update_in(cx, |t, window, cx| t.select_step(true, window, cx));
    assert_eq!(tab.read_with(cx, |t, _| t.selected()), Some(second));
}
