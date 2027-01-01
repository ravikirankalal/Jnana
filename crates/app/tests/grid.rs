//! Headless UI tests for the phase 2 grid: the table query bar (pills,
//! re-run on change), local sort and filter in regular tabs, find in
//! results and the Edit toggle. No database: runs are replayed (see `common`).
//!
//! Run: `cargo test -p jnana --test app grid::`.


use crate::common::*;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{ElementId, Focusable as _, TestAppContext};

/// Rows as the table tab's own query brings them: only these give Filter's
/// popover its columns (`replay` plays a run that is not the table's).
fn replay_table(ui: &Ui, cx: &mut TestAppContext, tab: &gpui_kit::Entity<jnana_query::QueryTab>, events: Vec<jnana_db::StreamEvent>) {
    let tab = tab.clone();
    ui.act(cx, move |window, cx| tab.update(cx, |t, cx| t.replay_table_run(jnana_db::Engine::Postgres, events, window, cx)));
}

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
    // The sort is a chip in Filter's popover, with Clear all for it.
    ui.look(cx, |w, _| assert!(!shown(w, "sort-chip"), "one line: nothing set stands on it"));
    ui.click(cx, "table-query-bar-filter");
    ui.look(cx, |w, _| assert!(shown(w, "sort-chip") && shown(w, "table-set-clear")));

    // Clear all goes back to the plain table query and closes the popover,
    // the keyboard on Filter.
    ui.click(cx, "table-set-clear");
    cx.run_until_parked();
    let runs = ui.run_requests(cx, &tab);
    assert_eq!(runs.last().map(String::as_str), Some("SELECT * FROM public.orders LIMIT 1000;"));
    ui.look(cx, |w, _| {
        assert!(!shown(w, "table-set-clear"));
        assert_eq!(w.find("table-query-bar-filter").focused(), Some(true));
    });
}

/// A condition typed while grouped stays on its column when the grouping
/// stops and the result's columns change under the open popover.
#[gpui_kit::test]
fn a_typed_condition_keeps_its_column_when_grouping_stops(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    ui.settle_connection(cx);
    replay_table(&ui, cx, &tab, orders(0));
    ui.act(cx, |w, cx| w.within("results-grid").right_click(header(1), cx));
    ui.click_label(cx, "Group by status");
    ui.settle_connection(cx);
    let grouped = rows(0, "SELECT status, count(*) FROM public.orders GROUP BY status", &[("status", "text"), ("count", "int8")], &[&[Some("paid"), Some("1")]], false);
    replay_table(&ui, cx, &tab, grouped);

    ui.click(cx, "table-query-bar-filter");
    ui.type_text(cx, "paid");
    ui.click(cx, "group-chip-remove");
    ui.settle_connection(cx);
    replay_table(&ui, cx, &tab, orders(0));

    ui.click(cx, ("filter-value", 1usize));
    ui.press(cx, "enter");
    cx.run_until_parked();
    let last = ui.run_requests(cx, &tab).last().cloned().unwrap_or_default();
    assert!(last.contains("status") && last.contains("paid") && !last.contains("id ="), "on status still: {last}");
}

/// Filter's popover by keys: a condition applied with ↵ leaves the keyboard
/// on Filter, which says how many there are; the × of an applied condition
/// takes it out and runs at once, as its chip did.
#[gpui_kit::test]
fn a_table_tabs_condition_is_counted_and_removed_in_filters_popover(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    ui.settle_connection(cx);
    replay_table(&ui, cx, &tab, orders(0));
    let last = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        let last = ui.run_requests(cx, &tab).last().cloned().unwrap_or_default();
        ui.settle_connection(cx);
        replay_table(&ui, cx, &tab, orders(0));
        last
    };

    // The click puts the keyboard in the new condition's value: what is
    // typed at once is what is applied.
    ui.click(cx, "table-query-bar-filter");
    ui.type_text(cx, "1");
    ui.press(cx, "enter");
    assert!(last(cx).contains("WHERE"), "applied");
    ui.look(cx, |w, _| assert_eq!(w.find("table-query-bar-filter").focused(), Some(true), "back on the button"));

    ui.click(cx, "table-query-bar-filter");
    ui.click(cx, "remove-condition-2");
    assert!(!last(cx).contains("WHERE"), "gone and run at once");
    ui.press(cx, "escape");
    ui.look(cx, |w, _| {
        assert!(!shown(w, "add-condition"), "Esc still closes the popover");
        assert_eq!(w.find("table-query-bar-filter").focused(), Some(true));
    });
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
    // The lane was idle for t1, so one read of it runs; t2–t4 were passed:
    // each was replaced in its shared slot before it ran. The front tab's
    // two reads wait: its edit check and Table details, which a table tab
    // opens. The schema's foreign keys wait once, for all five tabs.
    assert_eq!(fake.started(), vec!["objects".to_string(), "public.t1".to_string()]);
    assert_eq!(fake.queued(), 3, "the front tab's reads and the schema's keys only");
    for tab in &tabs[1..4] {
        assert_eq!(check(cx, tab), "superseded");
    }
    assert_eq!(check(cx, &tabs[4]), "loading");

    // Answers: the front tab's check ends without any clock moving.
    fake.release();
    for _ in 0..400 {
        cx.run_until_parked();
        if check(cx, &tabs[4]) == "started" && fake.started().len() >= 5 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(check(cx, &tabs[4]), "started");
    let started = fake.started();
    assert_eq!(
        started[..5],
        ["objects", "public.t1", "public.t5", "public.t5", "foreign keys of public"],
        "nothing read for the tabs passed; the keys once, after everything in hand"
    );
    // The fake answers part by part: Table details' next one may follow.
    assert!(started[5..].iter().all(|read| read == "public.t5"), "{started:?}");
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
        assert_eq!(items.get(2).map(String::as_str), Some("Show whole value"), "{items:?}");
        assert_eq!(items.get(3).map(String::as_str), Some("Copy value"), "{items:?}");
    });
    ui.click_label(cx, "Filter by this value");
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        assert!(shown(w, "filter-chip-0"), "the value is a filter pill");
        assert_eq!(w.find("fetched-note").label(), Some("on 3 fetched rows"));
    });
}

/// ⇧F10 opens the selected cell's menu; Esc closes it and gives the grid its
/// keys again.
#[gpui_kit::test]
fn shift_f10_opens_the_selected_cells_menu(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.replay_customers(cx, &tab);
    ui.act(cx, |w, cx| w.within("results-grid").click(ElementId::Name("table-cell-1:2".into()), cx));
    let items = |ui: &Ui, cx: &mut TestAppContext| {
        ui.look(cx, |w, _| w.find_all_by_role(gpui_kit::Role::MenuItem).iter().filter_map(|e| e.label().map(str::to_string)).collect::<Vec<_>>())
    };
    assert!(!items(&ui, cx).iter().any(|i| i == "Copy value"));
    ui.press(cx, "shift-f10");
    assert!(items(&ui, cx).iter().any(|i| i == "Copy value"), "{:?}", items(&ui, cx));
    ui.press(cx, "escape");
    assert!(!items(&ui, cx).iter().any(|i| i == "Copy value"));
    ui.press(cx, "shift-f10");
    assert!(items(&ui, cx).iter().any(|i| i == "Copy value"), "the grid has the keyboard again");
}

#[gpui_kit::test]
fn running_the_table_query_in_edit_mode_keeps_the_changes(cx: &mut TestAppContext) {
    // Phase 22: a table tab has no statement of your own (⌘↵ runs its table
    // query). Phase 32: the open changes stay and follow their rows.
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

    // Open changes: it runs without a question and keeps them.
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
    assert_eq!(ui.run_requests(cx, &tab).len(), runs + 1, "the table query runs");
    ui.look(cx, |w, _| assert!(!shown(w, "leave-keep"), "nothing is asked"));
    assert!(pending(cx), "the changes are kept");
}

/// Esc stops a Commit the server has not answered only once it has waited,
/// and says so when the cancel can't be sent.
#[gpui_kit::test]
fn stop_reaches_a_commit_under_way(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.settle_connection(cx);
    ui.replay(cx, &tab, 1, orders(0));
    let db = jnana_query::StandInEdits::default();
    cx.update(|cx| controls.update(cx, |c, _| c.set_edit_stand_in_for_test(&db)));
    let edit = controls.clone();
    ui.act(cx, move |window, cx| edit.update(cx, |c, cx| c.edit_for_test(vec!["id".into()], window, cx)));
    let change = controls.clone();
    ui.act(cx, move |_, cx| change.update(cx, |c, cx| c.set_cell_for_test(0, 0, "99", cx)));
    cx.run_until_parked();
    let stops = |db: &jnana_query::StandInEdits| db.calls().iter().filter(|c| *c == "stop end").count();
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.cancel(cx)));
    cx.run_until_parked();
    assert_eq!(stops(&db), 0);

    db.hold();
    let commit = controls.clone();
    ui.act(cx, move |_, cx| commit.update(cx, |c, cx| c.commit_edits(cx)));
    cx.run_until_parked();
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.cancel(cx)));
    cx.run_until_parked();
    assert_eq!(stops(&db), 0, "a stray Esc leaves a quick Commit alone");
    ui.look(cx, |w, _| assert!(!shown(w, "edit-note")));

    cx.executor().advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    ui.look(cx, |w, _| assert_eq!(w.find("edit-note").label(), Some("Esc stops waiting")));
    db.fail_next("stop end", jnana_db::EditFailureKind::NotRun, "no way to reach the server");
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.cancel(cx)));
    cx.run_until_parked();
    assert_eq!(stops(&db), 1, "{:?}", db.calls());
    ui.look(cx, |w, _| assert!(shown(w, "edit-band"), "the failed cancel is said"));
}

/// A grid edit waiting for a lock is stopped by Esc as by the band's button.
#[gpui_kit::test]
fn esc_stops_a_slow_grid_edit(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.settle_connection(cx);
    ui.replay(cx, &tab, 1, orders(0));
    let db = jnana_query::StandInEdits::default();
    cx.update(|cx| controls.update(cx, |c, _| c.set_edit_stand_in_for_test(&db)));
    let edit = controls.clone();
    ui.act(cx, move |window, cx| edit.update(cx, |c, cx| c.edit_for_test(vec!["id".into()], window, cx)));
    let change = controls.clone();
    ui.act(cx, move |_, cx| change.update(cx, |c, cx| c.set_cell_for_test(0, 0, "99", cx)));
    cx.run_until_parked();
    db.hold();
    db.lock_rows();
    let change = controls.clone();
    ui.act(cx, move |_, cx| change.update(cx, |c, cx| c.set_cell_for_test(1, 0, "98", cx)));
    cx.run_until_parked();
    cx.executor().advance_clock(std::time::Duration::from_secs(4));
    cx.run_until_parked();
    ui.look(cx, |w, _| assert!(shown(w, "edit-band-act"), "the button is offered"));
    ui.press(cx, "escape");
    cx.run_until_parked();
    assert!(db.calls().iter().any(|c| c == "stop"), "{:?}", db.calls());
}

/// For a user who may not cancel, the first Esc only says so, and the words
/// before it say that, not that it stops the wait.
#[gpui_kit::test]
fn where_a_user_may_not_cancel_the_first_esc_is_said_to_inform(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.settle_connection(cx);
    ui.replay(cx, &tab, 1, orders(0));
    let db = jnana_query::StandInEdits::default();
    db.may_not_cancel();
    cx.update(|cx| controls.update(cx, |c, _| c.set_edit_stand_in_for_test(&db)));
    let edit = controls.clone();
    ui.act(cx, move |window, cx| edit.update(cx, |c, cx| c.edit_for_test(vec!["id".into()], window, cx)));
    let change = controls.clone();
    ui.act(cx, move |_, cx| change.update(cx, |c, cx| c.set_cell_for_test(0, 0, "99", cx)));
    cx.run_until_parked();
    db.hold();
    let commit = controls.clone();
    ui.act(cx, move |_, cx| commit.update(cx, |c, cx| c.commit_edits(cx)));
    cx.run_until_parked();
    cx.executor().advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    ui.look(cx, |w, _| assert_eq!(w.find("edit-note").label(), Some("Esc says why this can’t be cancelled")));
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.cancel(cx)));
    cx.run_until_parked();
    ui.look(cx, |w, _| assert_eq!(w.find("edit-note").label(), Some("Esc stops waiting")));
}

/// Oracle cancels by a break, which ends no wait by itself: nothing says Esc
/// stops waiting until the break has gone unanswered, and then it does.
#[gpui_kit::test]
fn on_oracle_stop_is_offered_only_once_the_break_went_unanswered(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.settle_connection(cx);
    ui.replay(cx, &tab, 1, orders(0));
    let db = jnana_query::StandInEdits::default();
    db.cancel_by_break();
    cx.update(|cx| controls.update(cx, |c, _| c.set_edit_stand_in_for_test(&db)));
    let edit = controls.clone();
    ui.act(cx, move |window, cx| edit.update(cx, |c, cx| c.edit_for_test(vec!["id".into()], window, cx)));
    let change = controls.clone();
    ui.act(cx, move |_, cx| change.update(cx, |c, cx| c.set_cell_for_test(0, 0, "99", cx)));
    cx.run_until_parked();
    db.hold();
    let commit = controls.clone();
    ui.act(cx, move |_, cx| commit.update(cx, |c, cx| c.commit_edits(cx)));
    cx.run_until_parked();
    let stops = |db: &jnana_query::StandInEdits| db.calls().iter().filter(|c| *c == "stop end").count();
    let wait = |cx: &mut TestAppContext, secs| {
        cx.executor().advance_clock(std::time::Duration::from_secs(secs));
        cx.run_until_parked();
    };
    let esc = |cx: &mut TestAppContext| {
        ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.cancel(cx)));
        cx.run_until_parked();
    };
    let said = |cx: &mut TestAppContext| ui.look(cx, |w, _| shown(w, "edit-note").then(|| w.find("edit-note").label().map(str::to_string)).flatten());

    ui.look(cx, |w, _| assert!(!shown(w, "edit-open"), "nothing of undoing while it commits"));
    wait(cx, 3);
    assert_eq!(said(cx), None, "Esc would end nothing yet");
    esc(cx);
    assert_eq!(stops(&db), 1, "the break goes");
    esc(cx);
    assert_eq!((stops(&db), said(cx).as_deref()), (1, Some("Cancel sent; waiting for the server.")), "and is given its time");
    wait(cx, 30);
    assert_eq!(
        said(cx).as_deref(),
        Some("The server hasn’t answered the cancel; it may still be rolling back. Closing doesn’t make that faster. Esc again stops waiting.")
    );
    esc(cx);
    assert_eq!(stops(&db), 2, "{:?}", db.calls());
}

/// A table query whose connection closed before it was sent (a reconnect)
/// is said, with Try again: never an empty tab that checks for ever.
#[gpui_kit::test]
fn a_table_whose_query_was_never_sent_says_so(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    ui.settle_connection(cx);
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.simulate_never_sent(cx)));
    ui.look(cx, |w, _| {
        assert!(shown(w, "table-load-problem") && shown(w, "table-retry"));
    });
    let problem = tab.read_with(cx, |t, _| t.load_problem()).expect("said");
    assert_eq!(problem.error.as_deref(), Some("The connection was closed before the query was sent"));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    let availability = controls.read_with(cx, |c, cx| c.edit_availability(cx));
    assert!(matches!(&availability, jnana_query::EditAvailability::Disabled(why) if why.contains("couldn’t be loaded")), "{availability:?}");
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
    ui.click(cx, "edit-done");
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

#[gpui_kit::test]
fn f2_in_a_table_tabs_grid_edits_the_cell_in_edit_mode_and_does_nothing_otherwise(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.settle_connection(cx);
    ui.replay(cx, &tab, 1, orders(0));
    cx.update(|cx| controls.update(cx, |c, _| c.set_edit_stand_in_for_test(&jnana_query::StandInEdits::default())));
    ui.click(cx, "table-cell-0:2");
    ui.press(cx, "f2");
    ui.look(cx, |w, _| {
        assert!(!shown(w, "rename-ok"), "not edit mode: a table tab is not renamed");
        assert!(!shown(w, "open-cell"));
    });

    ui.act(cx, |window, cx| controls.update(cx, |c, cx| c.edit_for_test(vec!["id".into()], window, cx)));
    // Another cell, past the ticks: a second click on the selected one would
    // pick its row.
    ui.click(cx, "table-cell-1:3");
    ui.press(cx, "f2");
    ui.look(cx, |w, _| {
        assert!(shown(w, "open-cell"), "F2 types into the cell");
        assert!(!shown(w, "rename-ok"));
    });
}

/// Rename is a query tab's: a table tab greys it in the menu bar, leaves it
/// out of the palette, and F2 opens nothing.
#[gpui_kit::test]
fn a_table_tab_offers_no_rename_and_a_query_tab_does(cx: &mut TestAppContext) {
    use jnana_ui::actions::RenameTab;
    let ui = boot(cx);
    let offers = |ui: &Ui, cx: &mut TestAppContext| {
        let menu = ui.look(cx, |window, cx| window.is_action_available(&RenameTab, cx));
        ui.press(cx, "secondary-k");
        ui.type_text(cx, "Rename tab");
        let palette = ui.look(cx, |w, _| has_visible_label(w, "Rename tab\u{2026}"));
        ui.press(cx, "escape");
        ui.press(cx, "f2");
        let dialog = ui.look(cx, |w, _| shown(w, "rename-ok"));
        if dialog {
            ui.press(cx, "escape");
        }
        (menu, palette, dialog)
    };
    ui.press(cx, "secondary-t");
    assert_eq!(offers(&ui, cx), (true, true, true), "a query tab");
    ui.open_table(cx, "public", "orders");
    assert_eq!(offers(&ui, cx), (false, false, false), "a table tab");
}

#[gpui_kit::test]
fn edit_rows_from_the_palette_leaves_the_keyboard_in_the_grid(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.settle_connection(cx);
    ui.replay(cx, &tab, 1, orders(0));
    cx.update(|cx| controls.update(cx, |c, _| c.set_edit_stand_in_for_test(&jnana_query::StandInEdits::default())));
    // Edit mode once, so what the table can be edited by is known.
    ui.act(cx, |window, cx| controls.update(cx, |c, cx| c.edit_for_test(vec!["id".into()], window, cx)));
    ui.act(cx, |window, cx| controls.update(cx, |c, cx| c.done(window, cx)));
    ui.click(cx, "table-cell-0:2");
    ui.press(cx, "secondary-k");
    ui.type_text(cx, "Edit rows");
    ui.press(cx, "enter");
    assert!(controls.read_with(cx, |c, _| c.is_editing()), "edit mode is on");
    let grid = tab.read_with(cx, |t, _| t.shown_results()).expect("a grid");
    assert_eq!(grid.read_with(cx, |g, _| g.selected_cell()), Some((0, 3)), "the same cell, past the ticks");
    assert!(ui.look(cx, |window, cx| grid.focus_handle(cx).is_focused(window)));
    ui.press(cx, "enter");
    ui.look(cx, |w, _| assert!(shown(w, "open-cell"), "Enter reaches the grid"));
}

/// Phase 36: the result's commands stand under the query line, on the result's
/// tabs, and stay whole in a narrow window; a copy turns the button into a
/// tick without growing it, and the words stand under the rows.
#[gpui_kit::test]
fn a_table_tabs_commands_stand_on_the_results_tabs_and_do_not_grow(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    ui.settle_connection(cx);
    ui.replay(cx, &tab, 1, orders(0));
    for width in [1440., 800.] {
        cx.simulate_window_resize(ui.window, gpui_kit::size(gpui_kit::px(width), gpui_kit::px(900.)));
        cx.run_until_parked();
        ui.look(cx, |w, _| {
            let line = w.find("table-query-bar").bounds();
            for id in ["edit-mode", "raw-results", "copy-results", "export"] {
                let button = w.find(id).bounds();
                assert!(button.top() >= line.bottom(), "{id} at {width}: under the query line");
                assert!(button.right() <= gpui_kit::px(width), "{id} at {width}: in the window");
            }
        });
    }
    let rest = ui.look(cx, |w, _| w.find("copy-results").bounds());
    ui.press(cx, "secondary-shift-c");
    ui.look(cx, |w, _| {
        assert_eq!(w.find("copy-results").label(), Some("Copied 3 rows as TSV"));
        assert_eq!(w.find("copy-results").bounds().size, rest.size, "it keeps its size");
        assert!(shown(w, "copy-said"), "the words are under the rows");
    });
}
