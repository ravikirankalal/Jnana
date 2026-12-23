//! Headless tests of editing a table tab (docs/PHASE32.md), through the
//! screen: each edit runs as it is made, Commit or Roll back ends them, and
//! nothing typed is lost unasked. A stand-in answers for the session.
//!
//! Not here: Tab in a cell (`cell_tab_tests`), the statements on a server
//! (`jnana_db`), the order rules (`table_query::journal`).

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use jnana_db::{ConnectionProfile, EditFailureKind, Engine, Environment};

use super::test_support::rows;
use super::ui_tests::setup;
use super::{QueryTab, TableTarget};
use crate::table_query::{PendingState, ResultsControls, StandInEdits};
use crate::txn::TxEvent;

const COLUMNS: &[(&str, &str)] = &[("id", "int4"), ("name", "text"), ("note", "text")];

/// A table tab on public.users showing three rows in edit mode, `id` the key,
/// with a stand-in for the session.
fn editing_on(cx: &mut TestAppContext, environment: Option<Environment>) -> (Entity<QueryTab>, Entity<ResultsControls>, StandInEdits, VisualTestContext) {
    setup(cx);
    let mut profile = ConnectionProfile::new(Engine::Postgres);
    profile.environment = environment;
    let id = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let (handle, tab) = cx
        .update(|cx| {
            gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                cx.new(|cx| {
                    let mut tab = QueryTab::new_table(id, TableTarget::new("public", "users"), window, cx);
                    tab.simulate(std::rc::Rc::new(|script: &str, _, _| {
                        let data: &[&[Option<&str>]] =
                            &[&[Some("1"), Some("a"), Some("x")], &[Some("2"), Some("b"), Some("x")], &[Some("3"), Some("c"), Some("x")]];
                        Some(jnana_db::Gated::Ran(rows(0, script, COLUMNS, data, false)))
                    }));
                    tab
                })
            })
        })
        .expect("open the test window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.run_until_parked();
    let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());
    let db = StandInEdits::default();
    let stand_in = db.clone();
    controls.update_in(&mut vcx, |c, window, cx| {
        c.set_edit_stand_in_for_test(&stand_in);
        c.edit_for_test(vec!["id".into()], window, cx);
    });
    vcx.run_until_parked();
    (tab, controls, db, vcx)
}

fn editing(cx: &mut TestAppContext) -> (Entity<QueryTab>, Entity<ResultsControls>, StandInEdits, VisualTestContext) {
    editing_on(cx, None)
}

fn set(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext, row: usize, col: usize, value: &str) {
    controls.update(vcx, |c, cx| c.set_cell_for_test(row, col, value, cx));
    vcx.run_until_parked();
}

fn click(vcx: &mut VisualTestContext, id: &'static str) {
    vcx.update(|window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    });
    vcx.run_until_parked();
}

fn found(vcx: &mut VisualTestContext, id: &'static str) -> bool {
    vcx.update(|window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some()
    })
}

fn label(vcx: &mut VisualTestContext, id: &'static str) -> String {
    vcx.update(|window, cx| {
        window.render_frame(cx);
        window.find(id).label().unwrap_or_default().to_string()
    })
}

fn shown(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext) -> Vec<String> {
    let grid = controls.read_with(vcx, |c, cx| c.agent_rows(20, cx)).expect("rows");
    grid.rows.iter().map(|r| r.iter().map(|v| v.clone().unwrap_or_else(|| "NULL".into())).collect::<Vec<_>>().join(",")).collect()
}

/// "row column old>new state" for each uncommitted change.
fn open_changes(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext) -> Vec<String> {
    let changes = controls.read_with(vcx, |c, cx| c.agent_pending_changes(cx));
    changes
        .iter()
        .map(|c| {
            let state = match c.state {
                PendingState::Ran => "ran",
                PendingState::Running => "running",
                PendingState::NotRun => "not run",
            };
            let value = |v: &Option<String>| v.clone().unwrap_or_else(|| "NULL".into());
            format!("{} {} {}>{} {state}", c.row.unwrap_or_default(), c.column, value(&c.old), value(&c.new))
        })
        .collect()
}

fn runs(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> usize {
    tab.read_with(vcx, |t, _| t.run_requests().len())
}

#[gpui_kit::test]
fn a_cell_left_unchanged_sends_nothing(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    controls.update_in(&mut vcx, |c, window, cx| c.begin_typing_for_test(0, 1, window, cx));
    vcx.run_until_parked();
    vcx.update(|window, cx| window.render_frame(cx));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    set(&controls, &mut vcx, 0, 1, "a");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
    assert!(!found(&mut vcx, "edit-commit"), "nothing to commit");
}

#[gpui_kit::test]
fn edits_run_in_order_as_they_are_made_and_the_table_is_not_queried(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    let before = runs(&tab, &mut vcx);
    db.hold();
    set(&controls, &mut vcx, 1, 1, "B");
    set(&controls, &mut vcx, 2, 1, "C");
    assert_eq!(shown(&controls, &mut vcx)[1], "2,B,x", "shown at once");
    assert_eq!(open_changes(&controls, &mut vcx), ["1 name b>B running", "2 name c>C running"]);
    db.release_all();
    vcx.run_until_parked();
    let calls = db.calls();
    assert_eq!(calls.len(), 3, "one BEGIN, two statements: {calls:?}");
    assert!(calls[1].contains("'B'") && calls[2].contains("'C'"), "{calls:?}");
    assert_eq!(open_changes(&controls, &mut vcx), ["1 name b>B ran", "2 name c>C ran"]);
    assert!(found(&mut vcx, "edit-commit") && found(&mut vcx, "edit-rollback") && found(&mut vcx, "edit-open"));
    assert_eq!(runs(&tab, &mut vcx), before, "the table query is not run again");
}

#[gpui_kit::test]
fn a_row_takes_the_servers_values(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    db.answer_row(&["2", "BY THE SERVER", "touched"]);
    set(&controls, &mut vcx, 1, 1, "typed");
    assert_eq!(shown(&controls, &mut vcx)[1], "2,BY THE SERVER,touched");
    assert_eq!(open_changes(&controls, &mut vcx), ["1 name b>BY THE SERVER ran"]);
}

#[gpui_kit::test]
fn a_refusal_keeps_every_value_and_run_again_sends_the_retyped_one(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 1, "kept");
    db.fail_next("run", EditFailureKind::Refused, "ERROR: too long");
    set(&controls, &mut vcx, 1, 1, "bad");
    assert_eq!(open_changes(&controls, &mut vcx), ["0 name a>kept not run", "1 name b>bad not run"]);
    let words = label(&mut vcx, "edit-band-words");
    assert!(words.contains("Row 2, name: ERROR: too long.") && words.contains("2 changes are kept"), "{words}");
    assert!(!found(&mut vcx, "edit-commit"), "kept values are not committable");
    let sent = db.statements().len();
    set(&controls, &mut vcx, 1, 1, "good");
    assert_eq!(db.statements().len(), sent, "nothing is sent until Run again");
    click(&mut vcx, "edit-again");
    let again = db.statements().split_off(sent);
    assert!(again.len() == 2 && again[0].contains("'kept'") && again[1].contains("'good'"), "{again:?}");
    assert!(!found(&mut vcx, "edit-band"));
}

#[gpui_kit::test]
fn forgetting_the_kept_changes_leaves_the_rows_as_they_were(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    db.fail_next("run", EditFailureKind::Refused, "ERROR: no");
    set(&controls, &mut vcx, 1, 1, "bad");
    click(&mut vcx, "edit-forget");
    assert!(open_changes(&controls, &mut vcx).is_empty());
    assert_eq!(shown(&controls, &mut vcx)[1], "2,b,x");
}

#[gpui_kit::test]
fn commit_waits_and_takes_only_what_was_there(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    db.hold();
    set(&controls, &mut vcx, 0, 1, "first");
    click(&mut vcx, "edit-commit");
    set(&controls, &mut vcx, 1, 1, "later");
    assert_eq!(db.calls(), ["begin"], "Commit waits for the statement");
    db.release_all();
    vcx.run_until_parked();
    let calls = db.calls();
    assert_eq!(calls.len(), 5, "{calls:?}");
    assert!(calls[1].contains("'first'") && calls[2] == "commit" && calls[3] == "begin" && calls[4].contains("'later'"), "{calls:?}");
    assert_eq!(open_changes(&controls, &mut vcx), ["1 name b>later ran"], "the committed one is not open");
}

#[gpui_kit::test]
fn roll_back_restores_the_old_values(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    db.answer_row(&["2", "B", "touched"]);
    set(&controls, &mut vcx, 1, 1, "B");
    click(&mut vcx, "edit-rollback");
    assert_eq!(db.calls().last().map(String::as_str), Some("roll back"));
    assert_eq!(shown(&controls, &mut vcx)[1], "2,b,x");
    assert!(open_changes(&controls, &mut vcx).is_empty());
    assert!(!found(&mut vcx, "edit-open") && found(&mut vcx, "edit-done"));
}

#[gpui_kit::test]
fn a_commit_on_production_asks_first(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing_on(cx, Some(Environment::Production));
    set(&controls, &mut vcx, 0, 1, "A");
    click(&mut vcx, "edit-commit");
    assert!(!db.calls().contains(&"commit".to_string()), "asked first");
    click(&mut vcx, "edit-guard-confirm");
    assert!(db.calls().contains(&"commit".to_string()));
    assert!(open_changes(&controls, &mut vcx).is_empty());
}

#[gpui_kit::test]
fn the_idle_rollback_keeps_the_typed_values(cx: &mut TestAppContext) {
    let (tab, controls, _db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 1, 1, "B");
    let connection = tab.read_with(&vcx, |t, cx| t.connection(cx)).expect("a connection");
    let event = TxEvent::RolledBack {
        connection: jnana_connections::SessionKey::new(connection, jnana_db::SessionId::FIRST),
        // The stand-in's first transaction.
        txn: jnana_db::TxnId::for_test(1),
        cause: jnana_db::RollbackCause::Timeout,
        tab: None,
        held: Default::default(),
    };
    controls.update(&mut vcx, |c, cx| c.edit_txn_event(&event, cx));
    vcx.run_until_parked();
    assert_eq!(open_changes(&controls, &mut vcx), ["1 name b>B not run"]);
    let words = label(&mut vcx, "edit-band-words");
    assert!(words.starts_with("Rolled back after 5 minutes without activity."), "{words}");
    assert!(found(&mut vcx, "edit-again") && !found(&mut vcx, "edit-open"));
}

#[gpui_kit::test]
fn leaving_edit_mode_with_changes_asks(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 1, "A");
    click(&mut vcx, "edit-done");
    click(&mut vcx, "leave-keep");
    assert!(controls.read_with(&vcx, |c, _| c.is_editing()));
    assert_eq!(open_changes(&controls, &mut vcx).len(), 1);
    // A re-run of the table query asks the same, and runs once they are ended.
    let before = runs(&tab, &mut vcx);
    tab.update_in(&mut vcx, |t, window, cx| t.run_table_query(window, cx));
    vcx.run_until_parked();
    assert!(found(&mut vcx, "leave-commit"));
    assert_eq!(runs(&tab, &mut vcx), before, "nothing runs before the answer");
    click(&mut vcx, "leave-rollback");
    assert_eq!(db.calls().last().map(String::as_str), Some("roll back"));
    assert_eq!(runs(&tab, &mut vcx), before + 1);
    assert!(open_changes(&controls, &mut vcx).is_empty());
}
