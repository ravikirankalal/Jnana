//! Headless tests of a table tab's trail (docs/PHASE33.md), through the tab's
//! public calls and what it draws.
//!
//! Not here: following from a cell (`table_query`), choosing a table in the
//! Database panel, restore and reopen (the app's tests).

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, Entity, EntityId, TestAppContext, VisualTestContext};
use jnana_db::sql::{Filter, FilterOp};
use jnana_db::{ConnectionProfile, Engine};

use super::test_support::rows;
use super::ui_tests::setup;
use super::{QueryTab, TableTarget};
use crate::table_load::LoadProblemKind;
use crate::table_query::StandInEdits;
use crate::table_state::TableState;

const COLUMNS: &[(&str, &str)] = &[("id", "int4"), ("name", "text")];
const DATA: &[&[Option<&str>]] = &[&[Some("1"), Some("a")], &[Some("2"), Some("b")], &[Some("3"), Some("c")]];

/// A table tab on public.orders whose every table query returns three rows.
fn orders(cx: &mut TestAppContext) -> (Entity<QueryTab>, VisualTestContext) {
    setup(cx);
    let profile = ConnectionProfile::new(Engine::Postgres);
    let id = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let (handle, tab) = cx
        .update(|cx| {
            gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                cx.new(|cx| {
                    let mut tab = QueryTab::new_table(id, TableTarget::new("public", "orders"), window, cx);
                    tab.simulate(std::rc::Rc::new(|script: &str, _, _| Some(jnana_db::Gated::Ran(rows(0, script, COLUMNS, DATA, false)))));
                    tab
                })
            })
        })
        .expect("open the test window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.run_until_parked();
    (tab, vcx)
}

fn follow(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext, table: &str, id: &str) {
    let target = TableTarget::new("public", table.to_string());
    let filter = Filter::new("id", "int4", FilterOp::Eq, id);
    let said = format!("id = {id}");
    tab.update_in(vcx, |t, window, cx| t.follow_to(target, vec![filter], said, window, cx));
    vcx.run_until_parked();
}

fn back(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> bool {
    let went = tab.update_in(vcx, |t, window, cx| t.step_back(window, cx));
    vcx.run_until_parked();
    went
}

fn forward(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> bool {
    let went = tab.update_in(vcx, |t, window, cx| t.step_forward(window, cx));
    vcx.run_until_parked();
    went
}

fn on_show(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> (String, String) {
    tab.read_with(vcx, |t, _| (t.table_target().expect("a table tab").name().to_string(), t.title().to_string()))
}

/// The grid on show and its rows.
fn grid(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> (EntityId, usize) {
    tab.read_with(vcx, |t, cx| {
        let grid = t.shown_results().expect("rows");
        (grid.entity_id(), grid.read(cx).delegate().row_count())
    })
}

fn label(vcx: &mut VisualTestContext, id: &'static str) -> Option<String> {
    vcx.update(|window, cx| {
        window.render_frame(cx);
        window.try_find(id).and_then(|e| e.label().map(str::to_string))
    })
}

fn click(vcx: &mut VisualTestContext, id: &'static str) {
    vcx.update(|window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    });
    vcx.run_until_parked();
}

/// Following names both tables in the tab and draws the trail; going back
/// shows the same grid, with its selection and filter, and runs nothing.
#[gpui_kit::test]
fn going_back_shows_a_table_as_it_was_left(cx: &mut TestAppContext) {
    let (tab, mut vcx) = orders(cx);
    let held = TableState { filters: vec![Filter::new("name", "text", FilterOp::Eq, "held")], ..TableState::default() };
    tab.update_in(&mut vcx, |t, window, cx| t.set_table_state(held.clone(), window, cx));
    vcx.run_until_parked();
    assert_eq!(label(&mut vcx, "table-trail-stop-0"), None, "no trail before a key is followed");
    let table = tab.read_with(&vcx, |t, _| t.shown_results().expect("rows"));
    table.update(&mut vcx, |t, cx| t.set_selected_cell(2, 1, cx));
    let was = grid(&tab, &mut vcx);

    follow(&tab, &mut vcx, "customers", "2");
    assert_eq!(on_show(&tab, &mut vcx), ("customers".into(), "orders › customers".into()));
    assert_eq!(tab.read_with(&vcx, |t, _| t.home_target().map(|h| h.name().to_string())), Some("orders".into()));
    assert_eq!(tab.read_with(&vcx, |t, _| t.run_requests().last().cloned()), Some("SELECT * FROM public.customers WHERE id = 2 LIMIT 1000;".into()));
    assert_eq!(label(&mut vcx, "table-trail-stop-0"), Some("Back to orders name = 'held'".into()));
    assert_eq!(label(&mut vcx, "table-trail-stop-1"), Some("customers id = 2, shown".into()));

    let sent = tab.read_with(&vcx, |t, _| t.run_requests().len());
    click(&mut vcx, "table-trail-stop-0");
    assert_eq!(on_show(&tab, &mut vcx), ("orders".into(), "orders".into()));
    assert_eq!(grid(&tab, &mut vcx), was, "the same grid, its rows and scroll with it");
    assert_eq!(table.read_with(&vcx, |t, _| t.selected_cell()), Some((2, 1)));
    let filters = tab.read_with(&vcx, |t, cx| t.results_controls().read(cx).query().filters.clone());
    assert_eq!(filters, held.filters);
    assert!(!back(&tab, &mut vcx), "at the start the key means the previous tab");
    assert!(forward(&tab, &mut vcx));
    assert_eq!(on_show(&tab, &mut vcx).0, "customers");
    assert_eq!(tab.read_with(&vcx, |t, _| t.run_requests().len()), sent, "nothing was sent");
}

/// Rows that arrive for a table left behind land there, not on the one shown.
#[gpui_kit::test]
fn late_rows_land_in_their_own_stop(cx: &mut TestAppContext) {
    let (tab, mut vcx) = orders(cx);
    let home = grid(&tab, &mut vcx);
    follow(&tab, &mut vcx, "customers", "1");
    let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
    tab.update(&mut vcx, |t, cx| t.simulate_running(handle, false, cx));
    assert!(back(&tab, &mut vcx));
    let late = rows(0, "SELECT 1", COLUMNS, &[&[Some("9"), Some("late")]], false);
    tab.update_in(&mut vcx, |t, window, cx| t.play_events(Engine::Postgres, late, window, cx));
    vcx.run_until_parked();
    assert_eq!(grid(&tab, &mut vcx), home, "orders is untouched");
    assert!(forward(&tab, &mut vcx));
    assert_eq!(grid(&tab, &mut vcx).1, 1, "the row is customers'");
}

/// Following while a table still loads stops that load, and the table says so.
#[gpui_kit::test]
fn following_stops_the_load_it_leaves(cx: &mut TestAppContext) {
    let (tab, mut vcx) = orders(cx);
    let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
    tab.update(&mut vcx, |t, cx| t.simulate_running(handle, false, cx));
    follow(&tab, &mut vcx, "customers", "1");
    assert!(!tab.read_with(&vcx, |t, _| t.is_running()));
    assert!(back(&tab, &mut vcx));
    assert_eq!(tab.read_with(&vcx, |t, _| t.load_problem().map(|p| p.kind)), Some(LoadProblemKind::Cancelled));
}

/// Changes not committed are asked about before the tab shows another table.
#[gpui_kit::test]
fn open_changes_are_asked_about_before_leaving(cx: &mut TestAppContext) {
    let (tab, mut vcx) = orders(cx);
    let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());
    let db = StandInEdits::default();
    controls.update_in(&mut vcx, |c, window, cx| {
        c.set_edit_stand_in_for_test(&db);
        c.edit_for_test(vec!["id".into()], window, cx);
    });
    controls.update(&mut vcx, |c, cx| c.set_cell_for_test(0, 1, "z", cx));
    vcx.run_until_parked();
    assert!(tab.read_with(&vcx, |t, cx| t.has_unapplied_edits(cx)));

    follow(&tab, &mut vcx, "customers", "1");
    assert_eq!(label(&mut vcx, "leave-changes"), Some("Commit 1 change before leaving this table?".into()));
    assert_eq!(on_show(&tab, &mut vcx).0, "orders");
    click(&mut vcx, "leave-keep");
    assert_eq!(on_show(&tab, &mut vcx).0, "orders");
    assert!(tab.read_with(&vcx, |t, cx| t.has_unapplied_edits(cx)), "nothing was committed or rolled back");

    follow(&tab, &mut vcx, "customers", "1");
    click(&mut vcx, "leave-rollback");
    assert_eq!(on_show(&tab, &mut vcx).0, "customers");
    assert!(!tab.read_with(&vcx, |t, cx| t.has_unapplied_edits(cx)));
}

/// The twenty-first table drops the oldest after the start.
#[gpui_kit::test]
fn a_trail_keeps_twenty_tables_and_always_the_start(cx: &mut TestAppContext) {
    let (tab, mut vcx) = orders(cx);
    for n in 1..=20 {
        follow(&tab, &mut vcx, &format!("t{n}"), "1");
    }
    let names = tab.read_with(&vcx, |t, _| t.stops().iter().map(|s| s.target().name().to_string()).collect::<Vec<_>>());
    assert_eq!(names.len(), 20);
    assert_eq!((names[0].as_str(), names[1].as_str(), names[19].as_str()), ("orders", "t2", "t20"));
    assert_eq!(tab.read_with(&vcx, |t, _| t.stop_at()), 19);
}
