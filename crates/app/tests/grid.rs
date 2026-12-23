//! Headless UI tests for the phase 2 grid: the table query bar (pills,
//! re-run on change), local sort and filter in regular tabs, find in
//! results and the Edit toggle. No database: runs are replayed (see `common`).
//!
//! Run: `cargo test -p jnana --test app grid::`.


use crate::common::*;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{ElementId, TestAppContext};

fn header(c: usize) -> ElementId {
    ElementId::from(("sort-header", c))
}

/// A table tab's sort mark on `column` (phase 22: the header's marks sort,
/// not a click on the header itself). It shows while the header is hovered.
fn sort_mark(ui: &Ui, cx: &mut TestAppContext, c: usize, column: &str) {
    ui.act(cx, |w, cx| w.hover(header(c), cx));
    // The header is keyed by index and name: a result can repeat a name.
    let mark = ElementId::NamedChild(std::sync::Arc::new(ElementId::Name(format!("th-{c}-{column}").into())), "sort".into());
    ui.click(cx, mark);
}

fn row(ix: usize) -> ElementId {
    ElementId::from(("row", ix))
}

/// Statement `stmt` of a table tab on public.orders: three orders, the
/// second one more than the limit lets through when `full`.
fn orders(stmt: usize) -> Vec<jnana_db::StreamEvent> {
    rows(
        stmt,
        "SELECT * FROM public.orders LIMIT 100",
        &[("id", "int8"), ("status", "text"), ("total", "numeric")],
        &[
            &[Some("1"), Some("paid"), Some("1068.81")],
            &[Some("2"), Some("shipped"), Some("748.52")],
            &[Some("3"), Some("refunded"), Some("1909.82")],
        ],
        false,
    )
}

#[gpui_kit::test]
fn a_table_tab_has_the_table_query_bar_and_a_header_sort_reruns_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    // The tab's first run fails to connect (no database) and brings Messages
    // forward; let that settle before replaying, or it can land afterwards.
    ui.settle_connection(cx);
    ui.replay(cx, &tab, 1, orders(0));
    ui.look(cx, |w, _| {
        assert!(shown(w, "table-query-bar"), "table tabs always show the bar");
        assert!(shown(w, "table-query-bar-limit"), "with the Limit chip");
        assert!(shown(w, "edit-mode"), "and the Edit toggle");
        assert_eq!(w.find("table-query-bar-sql").label(), Some("SELECT * FROM public.orders LIMIT 1000;"), "the query is shown");
    });

    // A header click sorts on the server: the table query runs again. With
    // no database the run fails to connect (Messages comes forward), so each
    // run's result is replayed, as a server would answer it.
    let rerun = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        let last = ui.run_requests(cx, &tab).last().cloned();
        ui.settle_connection(cx);
        ui.replay(cx, &tab, 1, orders(0));
        last
    };
    sort_mark(&ui, cx, 2, "total");
    assert_eq!(rerun(cx).as_deref(), Some("SELECT * FROM public.orders ORDER BY total LIMIT 1000;"));
    sort_mark(&ui, cx, 2, "total");
    assert_eq!(rerun(cx).as_deref(), Some("SELECT * FROM public.orders ORDER BY total DESC LIMIT 1000;"));
    ui.look(cx, |w, _| {
        assert!(shown(w, "sort-chip"), "the sort is a pill");
        assert!(shown(w, "table-query-bar-clear"));
    });

    // Clear all goes back to the plain table query.
    ui.click(cx, "table-query-bar-clear");
    cx.run_until_parked();
    let runs = ui.run_requests(cx, &tab);
    assert_eq!(runs.last().map(String::as_str), Some("SELECT * FROM public.orders LIMIT 1000;"));
}

#[gpui_kit::test]
fn switching_through_table_tabs_checks_only_the_front_one_without_a_wait(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    // The metadata lane without a server: reads start, and answer when released.
    let id = profile().id;
    // Connected without a server: opening a table doesn't reconnect (a
    // reconnect would drop and reload the catalog).
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    let fake = cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, _| c.simulate_metadata(id)));
    // The schema catalog's object list (read on connect) answers at once and
    // is loaded before any tab opens: the lane is idle for t1.
    fake.ungate_objects();
    let catalog = cx.update(|cx| jnana_connections::SchemaCatalog::global(cx));
    cx.update(|cx| catalog.update(cx, |c, cx| c.ensure(id, jnana_db::MetaPriority::Soon, cx)));
    for _ in 0..400 {
        cx.run_until_parked();
        if cx.update(|cx| catalog.read(cx).get(id).is_some_and(|e| e.state == jnana_connections::CatalogState::Ready)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let check = |cx: &mut TestAppContext, tab: &gpui_kit::Entity<jnana_query::QueryTab>| {
        tab.read_with(cx, |t, cx| t.results_controls().read(cx).edit_check_state())
    };
    let mut tabs = Vec::new();
    for n in 1..=5 {
        let tab = ui.open_table(cx, "public", &format!("t{n}"));
        let t = tab.clone();
        ui.act(cx, move |window, cx| {
            t.update(cx, |t, cx| t.replay_table_run(jnana_db::Engine::Postgres, orders(0), window, cx))
        });
        // Drawn in front: it asks at once, no wait.
        ui.look(cx, |_, _| ());
        assert_eq!(check(cx, &tab), "loading", "t{n} asks the moment it is in front");
        tabs.push(tab);
    }
    // The lane was idle for t1, so its read runs; t2–t4 were passed: each
    // was replaced in the shared slot before it ran.
    assert_eq!(fake.started(), vec!["objects".to_string(), "public.t1".to_string()]);
    assert_eq!(fake.queued(), 1, "one read waits: the front tab's");
    for tab in &tabs[1..4] {
        assert_eq!(check(cx, tab), "superseded");
    }
    assert_eq!(check(cx, &tabs[4]), "loading");

    // Answers: the front tab's check ends without any clock moving.
    fake.release();
    for _ in 0..400 {
        cx.run_until_parked();
        if check(cx, &tabs[4]) == "started" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(check(cx, &tabs[4]), "started");
    assert_eq!(
        fake.started(),
        vec!["objects".to_string(), "public.t1".to_string(), "public.t5".to_string()],
        "nothing read for the tabs passed"
    );
}

#[gpui_kit::test]
fn a_regular_tab_sorts_its_fetched_rows_and_says_so(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);
    ui.look(cx, |w, _| {
        assert!(!shown(w, "table-query-bar"), "no bar until something sorts or filters");
        assert!(!shown(w, "edit-mode"), "regular tabs never edit");
    });
    let runs = ui.run_requests(cx, &tab).len();

    // name descending: Linus, Grace, Ada; nothing runs.
    ui.click(cx, header(1));
    ui.click(cx, header(1));
    cx.run_until_parked();
    assert_eq!(ui.run_requests(cx, &tab).len(), runs, "sorting fetched rows runs nothing");
    ui.look(cx, |w, _| {
        assert!(shown(w, "table-query-bar"));
        assert_eq!(w.find("fetched-note").label(), Some("on 3 fetched rows"));
        assert!(shown(w, "sort-chip"));
    });
    ui.click(cx, "clear-table-query");
    cx.run_until_parked();
    ui.look(cx, |w, _| assert!(!shown(w, "table-query-bar")));
}

#[gpui_kit::test]
fn find_in_results_counts_and_closes_with_escape(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);
    ui.click(cx, row(0));
    ui.press(cx, "secondary-f");
    ui.look(cx, |w, _| assert!(shown(w, "find-results-input"), "⌘F in the grid opens find"));
    ui.type_text(cx, "a");
    cx.run_until_parked();
    // "a" is in Ada, Grace and in no id: 2 matches.
    ui.look(cx, |w, _| assert_eq!(w.find("find-count").label(), Some("1 of 2"), "the count shows"));
    ui.press(cx, "enter");
    cx.run_until_parked();
    ui.look(cx, |w, _| assert_eq!(w.find("find-count").label(), Some("2 of 2")));
    ui.press(cx, "escape");
    cx.run_until_parked();
    ui.look(cx, |w, _| assert!(!shown(w, "find-results-input")));
}

#[gpui_kit::test]
fn the_cell_menu_filters_by_the_clicked_value(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);
    // Right-click Grace's name (table column 0 holds the row numbers).
    ui.act(cx, |w, cx| w.within("results-grid").right_click(ElementId::Name("table-cell-1:2".into()), cx));
    ui.look(cx, |w, _| {
        let items: Vec<String> =
            w.find_all_by_role(gpui_kit::Role::MenuItem).iter().filter_map(|e| e.label().map(str::to_string)).collect();
        assert_eq!(items.first().map(String::as_str), Some("Filter by this value"), "{items:?}");
        assert_eq!(items.get(1).map(String::as_str), Some("Exclude this value"), "{items:?}");
        assert_eq!(items.get(2).map(String::as_str), Some("Copy value"), "{items:?}");
    });
    ui.click_label(cx, "Filter by this value");
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        assert!(shown(w, "filter-chip-0"), "the value is a filter pill");
        assert_eq!(w.find("fetched-note").label(), Some("on 3 fetched rows"));
    });
}

#[gpui_kit::test]
fn running_the_table_query_in_edit_mode_asks_first_with_changes(cx: &mut TestAppContext) {
    // Phase 22: a table tab has no statement of your own (⌘↵ runs its table
    // query) and a query tab has no edit mode, so "your own query ends edit
    // mode" is gone. What it guarded stays: new rows never drop uncommitted
    // edits silently.
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    let pending = |cx: &mut TestAppContext| controls.read_with(cx, |c, cx| c.has_pending_changes(cx));
    let editing = |cx: &mut TestAppContext| controls.read_with(cx, |c, _| c.is_editing());
    ui.settle_connection(cx);
    ui.replay(cx, &tab, 1, orders(0));
    cx.update(|cx| controls.update(cx, |c, _| c.set_edit_stand_in_for_test(&jnana_query::StandInEdits::default())));
    let edit = controls.clone();
    ui.act(cx, move |window, cx| edit.update(cx, |c, cx| c.edit_for_test(vec!["id".into()], window, cx)));
    assert!(editing(cx));

    // No pending changes: ⌘↵ runs the table query at once.
    let runs = ui.run_requests(cx, &tab).len();
    ui.press(cx, "secondary-enter");
    cx.run_until_parked();
    assert_eq!(ui.run_requests(cx, &tab).len(), runs + 1, "the table query runs");

    // Open changes: it asks first; Keep editing keeps them, Roll back ends
    // them and runs.
    ui.settle_connection(cx);
    ui.replay(cx, &tab, 1, orders(0));
    let edit = controls.clone();
    ui.act(cx, move |window, cx| edit.update(cx, |c, cx| if !c.is_editing() { c.edit_for_test(vec!["id".into()], window, cx) }));
    let change = controls.clone();
    ui.act(cx, move |_, cx| change.update(cx, |c, cx| c.set_cell_for_test(0, 0, "99", cx)));
    cx.run_until_parked();
    assert!(pending(cx));
    let runs = ui.run_requests(cx, &tab).len();
    ui.press(cx, "secondary-enter");
    cx.run_until_parked();
    assert_eq!(ui.run_requests(cx, &tab).len(), runs, "nothing runs until you choose");
    ui.look(cx, |w, _| assert!(shown(w, "leave-keep") && shown(w, "leave-rollback") && shown(w, "leave-commit"), "the question"));
    ui.click(cx, "leave-keep");
    assert!(pending(cx), "Keep editing keeps the changes");
    assert_eq!(ui.run_requests(cx, &tab).len(), runs, "and runs nothing");
    ui.press(cx, "secondary-enter");
    cx.run_until_parked();
    ui.click(cx, "leave-rollback");
    cx.run_until_parked();
    assert!(!pending(cx), "Roll back ends them");
    assert_eq!(ui.run_requests(cx, &tab).len(), runs + 1, "and the table query runs once");
}

/// Nothing runs behind an open question: with the question over a table tab,
/// ⌘↵ and ⌘F run nothing, log nothing and open nothing behind it.
#[gpui_kit::test]
fn keys_do_nothing_behind_a_prompt_over_a_table_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.settle_connection(cx);
    ui.replay(cx, &tab, 1, orders(0));
    cx.update(|cx| controls.update(cx, |c, _| c.set_edit_stand_in_for_test(&jnana_query::StandInEdits::default())));
    let edit = controls.clone();
    ui.act(cx, move |window, cx| edit.update(cx, |c, cx| c.edit_for_test(vec!["id".into()], window, cx)));
    let change = controls.clone();
    ui.act(cx, move |_, cx| change.update(cx, |c, cx| c.set_cell_for_test(0, 0, "99", cx)));
    cx.run_until_parked();
    ui.press(cx, "secondary-enter");
    cx.run_until_parked();
    ui.look(cx, |w, _| assert!(shown(w, "leave-keep"), "the question is open"));

    let runs = ui.run_requests(cx, &tab).len();
    let logged = cx.update(|cx| jnana_connections::StatementLog::global(cx).read(cx).counts());
    ui.press(cx, "secondary-enter");
    ui.press(cx, "secondary-f");
    cx.run_until_parked();
    assert_eq!(ui.run_requests(cx, &tab).len(), runs, "⌘↵ runs nothing behind the prompt");
    assert_eq!(cx.update(|cx| jnana_connections::StatementLog::global(cx).read(cx).counts()), logged, "no new Activity entry");
    ui.look(cx, |w, _| {
        assert!(!shown(w, "find-in-results"), "⌘F opens no find bar behind it");
        assert!(shown(w, "leave-keep"), "the question is still open");
    });
    ui.click(cx, "leave-keep");
}
