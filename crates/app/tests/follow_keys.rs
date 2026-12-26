//! Headless UI tests of following foreign keys in the window (phase 33): Back
//! and Forward along a table tab's trail and then across tabs, and a followed
//! key opened in a second tab of a table already open.
//! No display and no database: see `common` for the fixtures.
//!
//! Run: `cargo test -p jnana --test app follow_keys::`.

use crate::common::*;
use gpui_kit::{Entity, TestAppContext};
use gpui_kit::test::TestWindowExt as _;
use jnana_db::sql::{Filter, FilterOp};
use jnana_query::{QueryTab, TableTarget};

fn id_is_1() -> Filter {
    Filter::new("id", "int4", FilterOp::Eq, "1")
}

fn shows(tab: &Entity<QueryTab>, cx: &mut TestAppContext) -> String {
    tab.read_with(cx, |t, _| t.table_target().map(|t| t.name().to_string()).unwrap_or_default())
}

/// Whether the title bar's Back and Forward can be pressed.
fn arrows(ui: &Ui, cx: &mut TestAppContext) -> (bool, bool) {
    ui.look(cx, |w, _| (w.find("navigate-back").disabled() != Some(true), w.find("navigate-forward").disabled() != Some(true)))
}

#[gpui_kit::test]
fn back_and_forward_step_the_trail_first_then_the_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let first = ui.front(cx);
    let orders = ui.open_table(cx, "public", "orders");
    let target = TableTarget::new("public", "customers");
    ui.act(cx, |window, cx| orders.update(cx, |t, cx| t.follow_to(target, vec![id_is_1()], "id = 1", window, cx)));
    assert_eq!(shows(&orders, cx), "customers");
    assert_eq!(arrows(&ui, cx), (true, false));

    ui.press(cx, "secondary-[");
    assert_eq!((ui.front(cx), shows(&orders, cx)), (orders.clone(), "orders".into()), "the trail first");
    assert_eq!(arrows(&ui, cx), (true, true));
    ui.press(cx, "secondary-[");
    assert_eq!(ui.front(cx), first, "at its start, the tab before");
    assert_eq!(arrows(&ui, cx), (false, true));

    ui.press(cx, "secondary-]");
    assert_eq!((ui.front(cx), shows(&orders, cx)), (orders.clone(), "orders".into()));
    ui.press(cx, "secondary-]");
    assert_eq!((ui.front(cx), shows(&orders, cx)), (orders.clone(), "customers".into()));
    assert_eq!(arrows(&ui, cx), (true, false));
}

#[gpui_kit::test]
fn a_followed_key_gets_a_new_tab_and_leaves_the_open_one_alone(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let orders = ui.open_table(cx, "public", "orders");
    let before = ui.tabs(cx).len();
    let workspace = ui.workspace.clone();
    ui.act(cx, |window, cx| {
        workspace.update(cx, |ws, cx| ws.open_followed(profile().id, TableTarget::new("public", "orders"), vec![id_is_1()], None, window, cx))
    });
    let second = ui.front(cx);
    assert_ne!(second, orders);
    assert_eq!(ui.tabs(cx).len(), before + 1);
    let filters = |tab: &Entity<QueryTab>, cx: &mut TestAppContext| tab.read_with(cx, |t, cx| t.table_state(cx).map(|s| s.filters.len()));
    assert_eq!(filters(&second, cx), Some(1));
    assert!(second.read_with(cx, |t, _| t.table_query_sql()).is_some_and(|sql| sql.contains("id = 1")));
    assert_eq!(filters(&orders, cx), Some(0), "never filtered again");
}
