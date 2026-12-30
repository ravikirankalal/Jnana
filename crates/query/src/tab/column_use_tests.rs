//! Headless tests of which column uses a table tab tells History
//! (docs/PHASE38.md), with the test run's own throwaway `history.db`.
//!
//! Not here: how they are kept and ranked (`jnana_db`).

use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use jnana_db::history::ColumnsOf;
use jnana_db::sql::{Filter, FilterOp};
use uuid::Uuid;

use super::QueryTab;
use super::edit_tests::{click, editing, set};

/// The counts History holds for public.users on the tab's connection, by name.
fn used(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> Vec<(String, u32)> {
    let connection: Uuid = tab.read_with(vcx, |tab, cx| tab.connection(cx)).expect("a connection");
    let history = vcx.update(|_, cx| jnana_connections::StatementLog::global(cx).read(cx).history()).expect("a history");
    history.flush();
    let columns: Vec<String> = ["id", "name", "note"].map(String::from).to_vec();
    let of = ColumnsOf { schema: "public", table: "users", columns: &columns, unqualified: true };
    let mut found = history.frequent_columns(connection, &of, 30, 10).expect("read");
    found.sort();
    found
}

fn counts(of: &[(&str, u32)]) -> Vec<(String, u32)> {
    of.iter().map(|(column, uses)| (column.to_string(), *uses)).collect()
}

#[gpui_kit::test]
fn a_new_filter_or_sort_counts_once_and_what_is_put_back_counts_nothing(cx: &mut TestAppContext) {
    let (tab, controls, _db, mut vcx) = editing(cx);
    assert_eq!(used(&tab, &mut vcx), counts(&[]));
    let name = jnana_db::Column::new("name", "text");
    for _ in 0..2 {
        controls.update_in(&mut vcx, |c, window, cx| c.filter_by_value(&name, Some("a".into()), false, window, cx));
        vcx.run_until_parked();
    }
    assert_eq!(used(&tab, &mut vcx), counts(&[("name", 1)]), "the same again is no new use");
    controls.update_in(&mut vcx, |c, window, cx| c.agent_query(None, Some(vec![("id".into(), false)]), None, window, cx)).expect("sorted");
    vcx.run_until_parked();
    assert_eq!(used(&tab, &mut vcx), counts(&[("id", 1), ("name", 1)]));
    // A restored bar, and a landing on it.
    let filters = vec![Filter::new("note", "text", FilterOp::Eq, "x")];
    let state = crate::table_state::TableState { filters, ..Default::default() };
    tab.update_in(&mut vcx, |tab, window, cx| tab.set_table_state(state, window, cx));
    vcx.run_until_parked();
    controls.update(&mut vcx, |c, cx| c.set_landing(None, cx));
    controls.update_in(&mut vcx, |c, window, cx| c.agent_query(None, None, Some(Some(100)), window, cx)).expect("limited");
    vcx.run_until_parked();
    assert_eq!(used(&tab, &mut vcx), counts(&[("id", 1), ("name", 1)]), "neither counts, nor does a limit after them");
}

/// "Filter by this value" on a cell that only stands in for its value makes
/// no filter, so nothing is run or counted.
#[gpui_kit::test]
fn a_value_not_shown_makes_no_filter(cx: &mut TestAppContext) {
    let (tab, controls, _db, mut vcx) = editing(cx);
    let note = jnana_db::Column::new("note", "BLOB");
    let marker = jnana_db::not_shown("2000000 bytes of binary data");
    controls.update_in(&mut vcx, |c, window, cx| c.filter_by_value(&note, Some(marker.clone()), false, window, cx));
    vcx.run_until_parked();
    assert_eq!(used(&tab, &mut vcx), counts(&[]));
}

#[gpui_kit::test]
fn a_commit_counts_each_column_it_wrote_once(cx: &mut TestAppContext) {
    let (tab, controls, _db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 2, "one");
    set(&controls, &mut vcx, 1, 2, "two");
    assert_eq!(used(&tab, &mut vcx), counts(&[]), "nothing before the commit");
    click(&mut vcx, "edit-commit");
    assert_eq!(used(&tab, &mut vcx), counts(&[("note", 1)]));
}
