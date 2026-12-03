//! Headless UI tests for the phase 2 grid: the table query bar (pills,
//! re-run on change), local sort and filter in regular tabs, find in
//! results and the Edit toggle. No database: runs are replayed (see `common`).
//!
//! Run: `cargo test -p jnana --test grid`.

mod common;

use common::*;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{ElementId, TestAppContext};

fn header(c: usize) -> ElementId {
    ElementId::from(("sort-header", c))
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
    ui.replay(cx, &tab, 1, orders(0));
    ui.look(cx, |w, _| {
        assert!(shown(w, "table-query-bar"), "table tabs always show the bar");
        assert!(shown(w, "table-limit"), "with the Limit chip");
        assert!(shown(w, "edit-mode"), "and the Edit toggle");
        assert_eq!(w.find("table-name").label(), Some("public.orders"), "the table name stands in for pills");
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
    ui.click(cx, header(2));
    assert_eq!(rerun(cx).as_deref(), Some("SELECT * FROM public.orders ORDER BY total LIMIT 100;"));
    ui.click(cx, header(2));
    assert_eq!(rerun(cx).as_deref(), Some("SELECT * FROM public.orders ORDER BY total DESC LIMIT 100;"));
    ui.look(cx, |w, _| {
        assert!(shown(w, "sort-chip"), "the sort is a pill");
        assert!(shown(w, "clear-table-query"));
    });

    // Clear all goes back to the plain table query.
    ui.click(cx, "clear-table-query");
    cx.run_until_parked();
    let runs = ui.run_requests(cx, &tab);
    assert_eq!(runs.last().map(String::as_str), Some("SELECT * FROM public.orders LIMIT 100;"));
}

#[gpui_kit::test]
fn the_edit_check_waits_for_the_tab_to_stay_in_front(cx: &mut TestAppContext) {
    let ui = boot(cx);
    // The suite has no database, so a check that runs finds no connection
    // and stays "asked"; what matters here is when it runs.
    let check = |cx: &mut TestAppContext, tab: &gpui_kit::Entity<jnana_query::QueryTab>| {
        tab.read_with(cx, |t, cx| t.results_controls().read(cx).edit_check_state())
    };
    let orders_tab = ui.open_table(cx, "public", "orders");
    ui.settle_connection(cx);
    let t = orders_tab.clone();
    ui.act(cx, move |window, cx| {
        t.update(cx, |t, cx| t.replay_table_run(jnana_db::Engine::Postgres, orders(0), window, cx))
    });
    ui.look(cx, |_, _| ());
    assert!(orders_tab.read_with(cx, |t, _| t.results_from_table_query()), "the table's own results");
    assert_eq!(check(cx, &orders_tab), "waiting", "nothing is read the moment the tab shows");

    // Passed on the way: another tab comes forward before the wait ends,
    // and orders is still hidden when it ends.
    ui.open_table(cx, "public", "customers");
    ui.look(cx, |_, _| ());
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(check(cx, &orders_tab), "due", "a hidden tab does not draw, so nothing runs");
    std::thread::sleep(std::time::Duration::from_millis(300));
    ui.open_table(cx, "public", "orders");
    ui.look(cx, |_, _| ());
    assert_eq!(check(cx, &orders_tab), "waiting", "a tab hidden when its wait ended waits again");

    // Stays in front: the check runs.
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    ui.look(cx, |_, _| ());
    assert_eq!(check(cx, &orders_tab), "asked", "a tab that stays in front checks whether it can be edited");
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
fn your_own_query_ends_edit_mode_and_asks_first_with_changes(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    let editing = |cx: &mut TestAppContext| tab.read_with(cx, |t, cx| t.results_controls().read(cx).is_editing());
    let start_editing = |cx: &mut TestAppContext| {
        ui.replay(cx, &tab, 1, orders(0));
        let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
        ui.act(cx, move |window, cx| controls.update(cx, |c, cx| c.edit_for_test(vec!["id".into()], window, cx)));
        cx.run_until_parked();
    };
    ui.type_text(cx, "SELECT status, count(*) FROM orders GROUP BY status");

    // No pending changes: running your statement just leaves edit mode.
    start_editing(cx);
    assert!(editing(cx));
    ui.look(cx, |w, _| assert!(shown(w, "edit-strip")));
    let runs = ui.run_requests(cx, &tab).len();
    ui.press(cx, "secondary-enter");
    cx.run_until_parked();
    assert!(!editing(cx), "edit mode ends");
    assert_eq!(ui.run_requests(cx, &tab).len(), runs + 1, "and the statement runs");
    ui.look(cx, |w, _| assert!(!shown(w, "edit-strip")));

    // Pending changes: the Done prompt first; Discard leaves and runs it.
    ui.settle_connection(cx);
    start_editing(cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, move |_, cx| controls.update(cx, |c, cx| c.delete_first_row_for_test(cx)));
    let runs = ui.run_requests(cx, &tab).len();
    ui.press(cx, "secondary-enter");
    cx.run_until_parked();
    assert!(editing(cx), "nothing changes until you choose");
    assert_eq!(ui.run_requests(cx, &tab).len(), runs, "and nothing runs yet");
    ui.look(cx, |w, _| assert!(shown(w, "done-review"), "Review / Discard / Cancel"));
    ui.click(cx, "done-discard");
    cx.run_until_parked();
    assert!(!editing(cx));
    assert_eq!(ui.run_requests(cx, &tab).len(), runs + 1, "the statement runs once the changes are discarded");
}
