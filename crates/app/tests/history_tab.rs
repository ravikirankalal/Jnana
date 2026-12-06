//! Headless UI integration tests for result history tabs (phase 7,
//! decisions 7 and 8): Show result history opens one tab per (connection,
//! query) in the connection's strip, after its terminals, titled
//! "Results · " and the query's first words; showing the same query again
//! brings that tab to the front; ⌘W closes the one in front; a query tab
//! chosen comes back in front; ⌘Y opens Recent queries, never a tab. No
//! display and no database.
//!
//! Run: `cargo test -p jnana --test app history_tab::`.


use crate::common::*;
use gpui_kit::{Entity, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use jnana_db::QueryKey;
use jnana_history::HistoryTab;

fn histories(ui: &Ui, cx: &mut TestAppContext) -> Vec<Entity<HistoryTab>> {
    ui.workspace.read_with(cx, |ws, _| ws.history_tabs())
}

fn front_history(ui: &Ui, cx: &mut TestAppContext) -> Option<Entity<HistoryTab>> {
    ui.workspace.read_with(cx, |ws, _| ws.front_history())
}

/// Show history of `sql` on the test connection, as a query tab asks.
fn show(ui: &Ui, cx: &mut TestAppContext, sql: &str) {
    let connection = profile().id;
    let key = QueryKey::of(connection, profile().engine, sql);
    let sql = sql.to_string();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.show_history(connection, key, Some(sql), window, cx)));
}

#[gpui_kit::test]
fn show_history_opens_one_tab_per_query(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let queries = ui.tabs(cx);
    show(&ui, cx, "select status, count(*) from orders group by status");
    let first = front_history(&ui, cx).expect("in front");
    assert_eq!(first.read_with(cx, |t, _| t.connection()), profile().id);
    let (title, tooltip) = first.read_with(cx, |t, _| (t.title(), t.tooltip()));
    assert!(title.starts_with("Results · select status"), "\"Results · \" and the query's first words: {title}");
    assert_eq!(tooltip.as_ref(), "Result history: select status, count(*) from orders group by status");
    // The same query, written differently, is the same history.
    show(&ui, cx, "SELECT status, count(*)\n  FROM orders\n GROUP BY status;");
    assert_eq!(histories(&ui, cx), vec![first.clone()], "no second tab for the same query");
    show(&ui, cx, "select count(*) from customers");
    assert_eq!(histories(&ui, cx).len(), 2, "another query, another tab");
    assert_ne!(front_history(&ui, cx), Some(first.clone()), "the newer one is in front");
    show(&ui, cx, "select status, count(*) from orders group by status");
    assert_eq!(front_history(&ui, cx), Some(first), "showing it again brings it to the front");
    assert_eq!(ui.tabs(cx), queries, "the query tabs stay as they were");
}

#[gpui_kit::test]
fn a_new_query_tab_comes_in_front_of_the_history_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    show(&ui, cx, "select 1");
    assert!(front_history(&ui, cx).is_some());
    ui.press(cx, "secondary-t");
    assert_eq!(front_history(&ui, cx), None, "the query tab is in front");
    assert_eq!(histories(&ui, cx).len(), 1, "the history tab stays in the strip");
}

#[gpui_kit::test]
fn close_tab_closes_the_history_tab_in_front(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let queries = ui.tabs(cx);
    show(&ui, cx, "select 1");
    let first = histories(&ui, cx)[0].clone();
    show(&ui, cx, "select 2");
    ui.press(cx, "secondary-w");
    assert_eq!(histories(&ui, cx), vec![first], "the one in front closed");
    assert_eq!(ui.tabs(cx), queries, "no query tab closed");
}

#[gpui_kit::test]
fn secondary_y_opens_no_history_tab(cx: &mut TestAppContext) {
    // Decision 8: ⌘Y is Recent queries (the palette), in a query tab too;
    // Show result history has no key.
    let ui = boot(cx);
    ui.press(cx, "secondary-y");
    assert!(histories(&ui, cx).is_empty());
}

#[gpui_kit::test]
fn an_unknown_connection_opens_nothing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let stranger = uuid::Uuid::new_v4();
    let key = QueryKey::of(stranger, profile().engine, "select 1");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.show_history(stranger, key, None, window, cx)));
    assert!(histories(&ui, cx).is_empty());
}
