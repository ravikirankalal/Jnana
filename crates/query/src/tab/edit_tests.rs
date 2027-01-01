//! Headless tests of editing a table tab (docs/PHASE32.md), through the
//! screen: each edit runs as it is made, Commit or Roll back ends them, and
//! nothing typed is lost unasked. A stand-in answers for the session.
//!
//! Not here: Tab in a cell (`cell_tab_tests`), the statements on a server
//! (`jnana_db`), the order rules (`table_query::journal`).

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};
use jnana_db::{ConnectionProfile, EditFailureKind, Engine, Environment, SessionEnd};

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
                            &[&[Some("1"), Some("a"), Some("x")], &[Some("2"), Some("b"), Some("x")], &[Some("3"), Some("c"), None]];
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

pub(super) fn editing(cx: &mut TestAppContext) -> (Entity<QueryTab>, Entity<ResultsControls>, StandInEdits, VisualTestContext) {
    editing_on(cx, None)
}

pub(super) fn set(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext, row: usize, col: usize, value: &str) {
    controls.update(vcx, |c, cx| c.set_cell_for_test(row, col, value, cx));
    vcx.run_until_parked();
}

pub(super) fn click(vcx: &mut VisualTestContext, id: &'static str) {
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
                PendingState::Unknown => "unknown",
            };
            let value = |v: &Option<String>| v.clone().unwrap_or_else(|| "NULL".into());
            format!("{} {} {}>{} {state}", c.row.unwrap_or_default(), c.column.as_deref().unwrap_or(c.kind), value(&c.old), value(&c.new))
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

fn open_cell(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext, row: usize, col: usize) {
    controls.update_in(vcx, |c, window, cx| c.begin_typing_for_test(row, col, window, cx));
}

fn press(vcx: &mut VisualTestContext, keys: &str) {
    vcx.run_until_parked();
    vcx.update(|window, cx| window.render_frame(cx));
    vcx.simulate_keystrokes(keys);
    super::long_cell_tests::release(vcx, keys);
    vcx.run_until_parked();
}

#[gpui_kit::test]
fn a_cell_opened_and_entered_at_once_sends_nothing(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    open_cell(&controls, &mut vcx, 0, 1);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    // Left for another cell before any frame.
    controls.update_in(&mut vcx, |c, window, cx| {
        c.begin_typing_for_test(1, 1, window, cx);
        c.begin_typing_for_test(2, 1, window, cx);
    });
    press(&mut vcx, "enter");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
    assert_eq!(shown(&controls, &mut vcx)[0], "1,a,x");
}

#[gpui_kit::test]
fn tabbing_through_cells_and_a_null_send_nothing(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    open_cell(&controls, &mut vcx, 1, 0);
    for keys in ["tab", "tab", "tab", "shift-tab", "enter"] {
        press(&mut vcx, keys);
    }
    // NULL stays NULL, never ''.
    open_cell(&controls, &mut vcx, 2, 2);
    press(&mut vcx, "enter");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
    assert_eq!(shown(&controls, &mut vcx)[2], "3,c,NULL");
}

#[gpui_kit::test]
fn typing_back_to_the_same_value_sends_nothing(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    open_cell(&controls, &mut vcx, 0, 1);
    vcx.run_until_parked();
    vcx.update(|window, cx| window.render_frame(cx));
    vcx.simulate_input("q");
    press(&mut vcx, "backspace");
    vcx.simulate_input("a");
    press(&mut vcx, "enter");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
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
    assert!(words.contains("Row 2, name was refused.") && words.contains("2 changes are kept"), "{words}");
    assert_eq!(label(&mut vcx, "edit-band-detail"), "ERROR: too long", "the server's words, on their own line");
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
    tab.update(&mut vcx, |t, cx| t.on_tx_event(&event, cx));
    vcx.run_until_parked();
    assert!(!tab.read_with(&vcx, |t, _| t.activity_front()), "the grid and its band stay in front");
    assert_eq!(open_changes(&controls, &mut vcx), ["1 name b>B not run"]);
    let words = label(&mut vcx, "edit-band-words");
    assert!(words.starts_with("Rolled back after 5 minutes without activity."), "{words}");
    assert!(found(&mut vcx, "edit-again") && !found(&mut vcx, "edit-open"));
}

#[gpui_kit::test]
fn leaving_edit_mode_with_changes_asks(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 1, "A");
    click(&mut vcx, "edit-done");
    click(&mut vcx, "leave-keep");
    assert!(controls.read_with(&vcx, |c, _| c.is_editing()));
    assert_eq!(open_changes(&controls, &mut vcx).len(), 1);
    click(&mut vcx, "edit-done");
    click(&mut vcx, "leave-rollback");
    assert_eq!(db.calls().last().map(String::as_str), Some("roll back"));
    assert!(open_changes(&controls, &mut vcx).is_empty() && !controls.read_with(&vcx, |c, _| c.is_editing()));
}

/// Selects the cell at a shown row and table column, with the keyboard in the
/// grid.
fn select(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext, row: usize, col: usize) {
    let table = tab.read_with(vcx, |t, _| t.shown_results()).expect("a grid");
    table.update_in(vcx, |t, window, cx| {
        t.set_selected_cell(row, col, cx);
        gpui_kit::Focusable::focus_handle(t, cx).focus(window, cx);
    });
    vcx.run_until_parked();
}

/// ⌘⌫ (Ctrl elsewhere).
const DELETE: &str = if cfg!(target_os = "macos") { "cmd-backspace" } else { "ctrl-backspace" };

/// Table columns in edit mode: the row number, the checkbox, id, name, note.
const NAME: usize = 3;

fn type_in(vcx: &mut VisualTestContext, text: &str) {
    vcx.run_until_parked();
    vcx.update(|window, cx| window.render_frame(cx));
    vcx.simulate_input(text);
    vcx.run_until_parked();
}

#[gpui_kit::test]
fn ticked_rows_are_deleted_as_one_statement_and_commit_asks(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    click(&mut vcx, "pick-row-0");
    click(&mut vcx, "pick-row-2");
    assert!(db.calls().is_empty(), "a checkbox only selects");
    click(&mut vcx, "edit-delete");
    let sent = db.statements();
    assert!(sent.len() == 1 && sent[0].starts_with("DELETE") && sent[0].contains("IN (1, 3)"), "{sent:?}");
    assert_eq!(shown(&controls, &mut vcx).len(), 3, "the rows stay, struck");
    assert_eq!(label(&mut vcx, "edit-counts"), "2 deletes");
    assert!(!found(&mut vcx, "pick-row-0") && found(&mut vcx, "pick-row-1"), "a deleted row has no checkbox");
    click(&mut vcx, "edit-commit");
    assert!(!db.calls().contains(&"commit".to_string()), "asked first");
    click(&mut vcx, "edit-guard-confirm");
    assert!(db.calls().contains(&"commit".to_string()));
    assert_eq!(shown(&controls, &mut vcx).len(), 3, "they stay until Done");
    click(&mut vcx, "edit-done");
    assert_eq!(shown(&controls, &mut vcx), ["2,b,x"]);
}

#[gpui_kit::test]
fn the_delete_key_takes_the_selected_row_but_not_while_typing(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    open_cell(&controls, &mut vcx, 0, 1);
    press(&mut vcx, DELETE);
    press(&mut vcx, "escape");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
    select(&tab, &mut vcx, 1, NAME);
    press(&mut vcx, "delete");
    press(&mut vcx, "backspace");
    assert!(db.calls().is_empty(), "plain Delete does nothing: {:?}", db.calls());
    press(&mut vcx, DELETE);
    let sent = db.statements();
    assert!(sent.len() == 1 && sent[0].starts_with("DELETE"), "{sent:?}");
    click(&mut vcx, "edit-rollback");
    assert_eq!(shown(&controls, &mut vcx)[1], "2,b,x");
    assert!(found(&mut vcx, "pick-row-1"), "the row is back");
}

#[gpui_kit::test]
fn a_new_row_is_inserted_when_it_is_left(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    click(&mut vcx, "edit-add-row");
    type_in(&mut vcx, "9");
    press(&mut vcx, "tab");
    type_in(&mut vcx, "zed");
    press(&mut vcx, "enter");
    assert!(db.calls().is_empty(), "not cell by cell: {:?}", db.calls());
    assert_eq!(label(&mut vcx, "edit-counts"), "1 insert");
    // The third column was left to the database: its cell never says NULL.
    use gpui_kit::component::table::TableDelegate as _;
    let table = tab.read_with(&vcx, |t, _| t.shown_results()).expect("a grid");
    let third = |vcx: &VisualTestContext| table.read_with(vcx, |t, cx| t.delegate().cell_label(3, NAME + 1, cx)).unwrap_or_default().to_string();
    assert!(third(&vcx).starts_with("default"), "{}", third(&vcx));
    db.answer_row(&["9", "ZED", "filled"]);
    select(&tab, &mut vcx, 0, NAME);
    assert!(third(&vcx).starts_with("filled"), "{}", third(&vcx));
    let sent = db.statements();
    assert!(sent.len() == 1 && sent[0].starts_with("INSERT") && sent[0].contains("'zed'"), "{sent:?}");
    assert_eq!(shown(&controls, &mut vcx)[3], "9,ZED,filled", "the server's values");
    // Changed again, by the key the server gave it.
    set(&controls, &mut vcx, 3, 1, "again");
    let sent = db.statements();
    assert!(sent.len() == 2 && sent[1].starts_with("UPDATE") && sent[1].contains("id = 9"), "{sent:?}");
    click(&mut vcx, "edit-rollback");
    assert_eq!(shown(&controls, &mut vcx).len(), 3, "the new row goes");
}

#[gpui_kit::test]
fn undoing_an_added_row_leaves_the_selection_on_a_row(cx: &mut TestAppContext) {
    let (tab, controls, _db, mut vcx) = editing(cx);
    click(&mut vcx, "edit-add-row");
    type_in(&mut vcx, "9");
    press(&mut vcx, "enter");
    select(&tab, &mut vcx, 3, NAME);
    press(&mut vcx, UNDO);
    assert_eq!(shown(&controls, &mut vcx).len(), 3, "the added row is gone");
    let table = tab.read_with(&vcx, |t, _| t.shown_results()).expect("a grid");
    assert_eq!(table.read_with(&vcx, |t, _| t.selected_cell()), Some((2, NAME)));
}

#[gpui_kit::test]
fn commit_sends_the_row_still_typed_unless_it_lacks_a_value(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    controls.update(&mut vcx, |c, _| c.set_required_for_test(vec!["name".into()]));
    click(&mut vcx, "edit-add-row");
    type_in(&mut vcx, "9");
    press(&mut vcx, "enter");
    click(&mut vcx, "edit-commit");
    assert!(db.calls().is_empty(), "nothing sent, nothing committed: {:?}", db.calls());
    let words = label(&mut vcx, "edit-band-words");
    assert!(words.contains("name has no default"), "{words}");
    set(&controls, &mut vcx, 3, 1, "zed");
    click(&mut vcx, "edit-commit");
    let calls = db.calls();
    assert!(calls.len() == 3 && calls[1].starts_with("INSERT") && calls[2] == "commit", "{calls:?}");
}

#[gpui_kit::test]
fn enter_and_the_arrows_keep_the_value_and_open_the_next_row(cx: &mut TestAppContext) {
    let (_tab, controls, _db, mut vcx) = editing(cx);
    open_cell(&controls, &mut vcx, 0, 1);
    type_in(&mut vcx, "q");
    press(&mut vcx, "enter");
    type_in(&mut vcx, "r");
    press(&mut vcx, "down");
    type_in(&mut vcx, "s");
    // Nothing below the last row: the value is kept, the field closed.
    press(&mut vcx, "enter");
    assert_eq!(open_changes(&controls, &mut vcx), ["0 name a>q ran", "1 name b>r ran", "2 name c>s ran"]);
    assert!(!found(&mut vcx, "open-cell"));
}

#[gpui_kit::test]
fn a_selected_cell_opens_on_enter_or_a_character_and_takes_null(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    select(&tab, &mut vcx, 0, NAME);
    press(&mut vcx, "z");
    press(&mut vcx, "enter");
    assert_eq!(open_changes(&controls, &mut vcx), ["0 name a>z ran"]);
    select(&tab, &mut vcx, 1, NAME);
    press(&mut vcx, "f2");
    assert!(found(&mut vcx, "open-cell"));
    press(&mut vcx, "escape");
    assert!(!found(&mut vcx, "open-cell"));
    select(&tab, &mut vcx, 1, NAME + 1);
    press(&mut vcx, if cfg!(target_os = "macos") { "cmd-shift-n" } else { "ctrl-shift-n" });
    assert!(db.statements()[1].contains("note = NULL"), "{:?}", db.statements());
}

/// With only a keyboard: ↓ chooses a row, → goes into its cells, and typing
/// opens the one reached.
#[gpui_kit::test]
fn the_arrows_reach_a_cell_with_no_click(cx: &mut TestAppContext) {
    let (tab, controls, _db, mut vcx) = editing(cx);
    let table = tab.read_with(&vcx, |t, _| t.shown_results()).expect("a grid");
    table.update_in(&mut vcx, |t, window, cx| gpui_kit::Focusable::focus_handle(t, cx).focus(window, cx));
    press(&mut vcx, "down");
    press(&mut vcx, "down");
    press(&mut vcx, "right");
    let chosen = table.read_with(&vcx, |t, _| t.selected_cell());
    assert_eq!(chosen, Some((1, NAME - 1)), "the chosen row's first value");
    press(&mut vcx, "right");
    press(&mut vcx, "z");
    press(&mut vcx, "enter");
    assert_eq!(open_changes(&controls, &mut vcx), ["1 name b>z ran"]);
}

/// Turned on by its action (⌘K, the View menu, its key), edit mode takes the
/// keyboard into the grid, where typing on a cell reached by the arrows
/// works as after a click; off, the keyboard is back where it was.
#[gpui_kit::test]
fn edit_mode_takes_the_keyboard_into_the_grid_and_gives_it_back(cx: &mut TestAppContext) {
    let (tab, controls, _db, mut vcx) = editing(cx);
    let table = tab.read_with(&vcx, |t, _| t.shown_results()).expect("a grid");
    let in_grid = |vcx: &mut VisualTestContext| vcx.update(|window, cx| gpui_kit::Focusable::focus_handle(table.read(cx), cx).contains_focused(window, cx));
    let on_tab = |vcx: &mut VisualTestContext| vcx.update(|window, cx| gpui_kit::Focusable::focus_handle(tab.read(cx), cx).is_focused(window));
    let toggle = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| window.render_frame(cx));
        vcx.dispatch_action(jnana_ui::actions::ToggleEditMode);
        vcx.run_until_parked();
    };
    tab.update_in(&mut vcx, |t, window, cx| gpui_kit::Focusable::focus_handle(t, cx).focus(window, cx));
    toggle(&mut vcx);
    assert!(!controls.read_with(&vcx, |c, _| c.is_edit_mode()), "off: nothing was changed");
    toggle(&mut vcx);
    assert!(in_grid(&mut vcx), "on: into the grid");
    toggle(&mut vcx);
    assert!(on_tab(&mut vcx), "off: back where it was");
    toggle(&mut vcx);
    press(&mut vcx, "down");
    press(&mut vcx, "right");
    press(&mut vcx, "right");
    press(&mut vcx, "z");
    press(&mut vcx, "enter");
    assert_eq!(open_changes(&controls, &mut vcx), ["0 name a>z ran"]);
}

/// The id column is a whole number.
#[gpui_kit::test]
fn a_value_the_column_cant_take_is_not_sent_and_rolls_nothing_back(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 1, "A");
    set(&controls, &mut vcx, 1, 0, "abc");
    assert_eq!(db.statements().len(), 1, "{:?}", db.calls());
    assert!(!db.calls().contains(&"roll back".to_string()));
    click(&mut vcx, "edit-commit");
    assert!(!db.calls().contains(&"commit".to_string()), "it would be left out unseen");
    let words = label(&mut vcx, "edit-band-words");
    assert!(words.contains("id is a whole number"), "{words}");
    click(&mut vcx, "edit-band-act");
    assert_eq!(shown(&controls, &mut vcx)[1], "2,b,x");
    click(&mut vcx, "edit-commit");
    assert!(db.calls().contains(&"commit".to_string()));
}

/// ⌘↵ (Ctrl+Enter).
const KEEP: &str = if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" };

/// A value of several lines keeps them, however it is typed into or pasted.
#[gpui_kit::test]
fn a_value_of_several_lines_keeps_its_breaks(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    // Pasted into a one-line cell: the field turns into several lines.
    open_cell(&controls, &mut vcx, 0, 1);
    vcx.update(|_, cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("a\nb".into())));
    press(&mut vcx, if cfg!(target_os = "macos") { "cmd-v" } else { "ctrl-v" });
    // In the panel ↵ is a new line; ⌘↵ keeps.
    press(&mut vcx, KEEP);
    assert!(db.statements()[0].contains("'a\nb'"), "{:?}", db.statements());
    // Opened again and typed at its end.
    open_cell(&controls, &mut vcx, 0, 1);
    type_in(&mut vcx, "c");
    press(&mut vcx, KEEP);
    assert!(db.statements()[1].contains("'a\nbc'"), "{:?}", db.statements());
    // Opened and left: nothing.
    open_cell(&controls, &mut vcx, 0, 1);
    press(&mut vcx, KEEP);
    assert_eq!(db.statements().len(), 2);
    // A break typed with Alt-Enter.
    open_cell(&controls, &mut vcx, 1, 1);
    type_in(&mut vcx, "x");
    press(&mut vcx, "alt-enter");
    type_in(&mut vcx, "y");
    press(&mut vcx, KEEP);
    assert!(db.statements()[2].contains("'x\ny'"), "{:?}", db.statements());
}

/// A short value opens all selected: lines pasted or typed over it are one
/// step, and ⌘Z brings the old text back.
#[gpui_kit::test]
fn undo_after_a_break_over_the_selection_brings_the_value_back(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    let undo = if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" };
    let paste = if cfg!(target_os = "macos") { "cmd-v" } else { "ctrl-v" };
    for keys in [paste, "alt-enter"] {
        open_cell(&controls, &mut vcx, 0, 1);
        vcx.update(|_, cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("a\nb".into())));
        press(&mut vcx, keys);
        press(&mut vcx, undo);
        press(&mut vcx, KEEP);
        assert_eq!(open_changes(&controls, &mut vcx), Vec::<String>::new(), "{keys}");
        assert!(db.statements().is_empty(), "{keys}: {:?}", db.statements());
    }
}

#[gpui_kit::test]
fn the_diff_table_lists_only_what_changed_and_leads_back(cx: &mut TestAppContext) {
    let (tab, controls, _db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 1, "A");
    select(&tab, &mut vcx, 2, NAME);
    press(&mut vcx, DELETE);
    let at = vcx.update(|window, cx| {
        window.render_frame(cx);
        window.find_by_label("Diff table").bounds().center()
    });
    vcx.simulate_click(at, Default::default());
    vcx.run_until_parked();
    assert_eq!(label(&mut vcx, "edit-diff-row-0"), "Edit: id 1, name a → A, note x");
    assert_eq!(label(&mut vcx, "edit-diff-row-1"), "Delete: id 3, name c, note NULL");
    assert!(!found(&mut vcx, "edit-diff-row-2"), "only the changed rows");
    click(&mut vcx, "edit-diff-cell-0-1");
    assert!(!found(&mut vcx, "edit-diff") && found(&mut vcx, "results-grid"));
}

/// Runs the table query again; the server now answers `data`.
fn run_again_on(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext, data: &'static [&'static [Option<&'static str>]]) {
    tab.update_in(vcx, |t, window, cx| {
        t.simulate(std::rc::Rc::new(move |script: &str, _, _| Some(jnana_db::Gated::Ran(rows(0, script, COLUMNS, data, false)))));
        t.run_table_query(window, cx);
    });
    vcx.run_until_parked();
}

#[gpui_kit::test]
fn a_run_keeps_each_change_on_its_row_by_key(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 1, 1, "B");
    // The server's order has changed: row 2 comes first.
    run_again_on(&tab, &mut vcx, &[&[Some("2"), Some("B"), Some("x")], &[Some("3"), Some("c"), None], &[Some("1"), Some("a"), Some("x")]]);
    assert_eq!(shown(&controls, &mut vcx), ["2,B,x", "3,c,NULL", "1,a,x"]);
    assert_eq!(open_changes(&controls, &mut vcx), ["0 name b>B ran"], "no question, and on its row");
    assert!(found(&mut vcx, "edit-commit") && !found(&mut vcx, "leave-commit"));
    // Still edited by its own key.
    set(&controls, &mut vcx, 0, 1, "BB");
    assert!(db.statements()[1].contains("id = 2"), "{:?}", db.statements());
    click(&mut vcx, "edit-rollback");
    assert_eq!(shown(&controls, &mut vcx)[0], "2,b,x");
}

#[gpui_kit::test]
fn a_changed_key_is_found_by_the_key_it_has_now(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 0, "9");
    run_again_on(&tab, &mut vcx, &[&[Some("2"), Some("b"), Some("x")], &[Some("3"), Some("c"), None], &[Some("9"), Some("a"), Some("x")]]);
    assert_eq!(open_changes(&controls, &mut vcx), ["2 id 1>9 ran"]);
    set(&controls, &mut vcx, 2, 1, "z");
    assert!(db.statements()[1].contains("id = 9"), "{:?}", db.statements());
}

#[gpui_kit::test]
fn a_changed_row_not_in_the_results_stays_counted_and_in_the_diff(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 1, 1, "B");
    select(&tab, &mut vcx, 2, NAME);
    press(&mut vcx, DELETE);
    run_again_on(&tab, &mut vcx, &[&[Some("1"), Some("a"), Some("x")]]);
    assert_eq!(shown(&controls, &mut vcx), ["1,a,x"]);
    assert_eq!(label(&mut vcx, "edit-counts"), "1 edit · 1 delete");
    let at = vcx.update(|window, cx| {
        window.render_frame(cx);
        window.find_by_label("Diff table").bounds().center()
    });
    vcx.simulate_click(at, Default::default());
    vcx.run_until_parked();
    assert_eq!(label(&mut vcx, "edit-diff-row-0"), "Edit: id 2, name b → B, note x");
    assert_eq!(label(&mut vcx, "edit-diff-row-1"), "Delete: id 3, name c, note NULL");
    // Rolled back, the table has them as they were: they show again.
    click(&mut vcx, "edit-rollback");
    assert_eq!(db.calls().last().map(String::as_str), Some("roll back"));
    assert_eq!(shown(&controls, &mut vcx), ["1,a,x", "2,b,x", "3,c,NULL"]);
}

#[gpui_kit::test]
fn a_cell_left_open_goes_in_before_the_run(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    open_cell(&controls, &mut vcx, 0, 1);
    type_in(&mut vcx, "q");
    run_again_on(&tab, &mut vcx, &[&[Some("1"), Some("q"), Some("x")]]);
    assert!(db.statements().len() == 1 && db.statements()[0].contains("'q'"), "{:?}", db.statements());
    assert_eq!(open_changes(&controls, &mut vcx), ["0 name a>q ran"]);
}

#[gpui_kit::test]
fn a_run_waits_for_the_statement_on_its_way_and_the_rest_waits_for_the_run(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    db.hold();
    set(&controls, &mut vcx, 0, 1, "A");
    set(&controls, &mut vcx, 1, 1, "B");
    let before = runs(&tab, &mut vcx);
    run_again_on(&tab, &mut vcx, &[&[Some("1"), Some("A"), Some("x")], &[Some("2"), Some("b"), Some("x")]]);
    assert_eq!(runs(&tab, &mut vcx), before, "after the statement in flight");
    db.release_all();
    vcx.run_until_parked();
    assert_eq!(runs(&tab, &mut vcx), before + 1);
    assert_eq!(open_changes(&controls, &mut vcx), ["0 name a>A ran", "1 name b>B ran"]);
    assert_eq!(shown(&controls, &mut vcx), ["1,A,x", "2,B,x"]);
}

/// Without a primary key a key can repeat, so no row could be told apart:
/// such a table isn't edited, and there is nothing to keep.
#[gpui_kit::test]
fn a_table_without_a_primary_key_takes_no_edits(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    click(&mut vcx, "edit-done");
    controls.update_in(&mut vcx, |c, window, cx| c.edit_for_test(Vec::new(), window, cx));
    vcx.run_until_parked();
    assert!(!controls.read_with(&vcx, |c, _| c.is_editing()));
    run_again_on(&tab, &mut vcx, &[&[Some("1"), Some("a"), Some("x")], &[Some("1"), Some("a"), Some("x")]]);
    assert!(db.calls().is_empty() && open_changes(&controls, &mut vcx).is_empty());
}

/// Lets `secs` pass for the screen's timers.
fn pass(vcx: &mut VisualTestContext, secs: u64) {
    vcx.executor().advance_clock(std::time::Duration::from_secs(secs));
    vcx.run_until_parked();
}

#[gpui_kit::test]
fn typing_in_a_cell_keeps_the_transaction_open(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 1, "A");
    assert!(!db.calls().contains(&"keep open".to_string()));
    open_cell(&controls, &mut vcx, 1, 1);
    type_in(&mut vcx, "z");
    type_in(&mut vcx, "z");
    assert_eq!(db.calls().iter().filter(|c| *c == "keep open").count(), 1, "once in a while, not per key: {:?}", db.calls());
}

#[gpui_kit::test]
fn a_statement_waiting_for_a_lock_is_said_and_stop_keeps_the_values(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 1, "A");
    db.hold();
    db.lock_rows();
    db.fail_next("run", EditFailureKind::Stopped, "");
    set(&controls, &mut vcx, 1, 1, "B");
    pass(&mut vcx, 1);
    assert!(!found(&mut vcx, "edit-band"), "not at once");
    pass(&mut vcx, 3);
    assert_eq!(label(&mut vcx, "edit-band-words"), "Waiting for a lock held by another session.");
    click(&mut vcx, "edit-band-act");
    assert!(db.calls().contains(&"stop".to_string()), "{:?}", db.calls());
    assert_eq!(db.agents_stops(), 0, "the band's button is the person's own");
    db.release_all();
    vcx.run_until_parked();
    let words = label(&mut vcx, "edit-band-words");
    assert!(words.starts_with("Cancelled and rolled back.") && words.contains("2 changes are kept"), "{words}");
}

#[gpui_kit::test]
fn a_change_left_running_past_its_time_limit_is_said_with_stop(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 1, "A");
    db.hold();
    set(&controls, &mut vcx, 1, 1, "B");
    db.pass_time_limit("The time limit of 30 s has passed.");
    pass(&mut vcx, 1);
    assert_eq!(label(&mut vcx, "edit-band-words"), "The time limit of 30 s has passed.");
    click(&mut vcx, "edit-band-act");
    assert!(db.calls().contains(&"stop".to_string()), "{:?}", db.calls());
}

#[gpui_kit::test]
fn a_statement_never_sent_still_offers_roll_back(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 1, "A");
    db.fail_next("run", EditFailureKind::NotRun, "The connection is busy.");
    set(&controls, &mut vcx, 1, 1, "B");
    assert!(found(&mut vcx, "edit-again") && found(&mut vcx, "edit-rollback") && !found(&mut vcx, "edit-commit"));
    click(&mut vcx, "edit-rollback");
    assert_eq!(db.calls().last().map(String::as_str), Some("roll back"));
    assert!(open_changes(&controls, &mut vcx).is_empty());
}

#[gpui_kit::test]
fn a_lost_commit_offers_reload(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 1, "A");
    db.fail_next("commit", EditFailureKind::CommitUnknown, "");
    click(&mut vcx, "edit-commit");
    let words = label(&mut vcx, "edit-band-words");
    assert!(words.contains("may or may not have committed"), "{words}");
    let (before, sent) = (runs(&tab, &mut vcx), db.statements().len());
    click(&mut vcx, "edit-band-act");
    assert_eq!(runs(&tab, &mut vcx), before + 1);
    assert_eq!(db.statements().len(), sent, "reading sends no change");
    // The cell, and what an agent is told, say what the band says.
    assert_eq!(open_changes(&controls, &mut vcx), ["0 name a>A unknown"]);
    let grid = tab.read_with(&vcx, |t, _| t.shown_results()).expect("a grid");
    let cell = grid.read_with(&vcx, |t, cx| gpui_kit::component::table::TableDelegate::cell_label(t.delegate(), 0, NAME, cx));
    assert!(cell.as_ref().is_some_and(|c| c.contains("may or may not have committed") && !c.contains("not run")), "{cell:?}");
}

#[gpui_kit::test]
fn the_band_says_what_ended_the_session(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 1, "A");
    db.session_ends(SessionEnd::Stop);
    db.fail_next("commit", EditFailureKind::CommitUnknown, "early eof");
    click(&mut vcx, "edit-commit");
    let words = label(&mut vcx, "edit-band-words");
    assert!(words.contains("Cancelling closed the connection during COMMIT"), "{words}");
}

/// A table tab whose first `lost` reads find the session gone before they are
/// sent; the reads after them answer.
fn opened_on_a_lost_session(cx: &mut TestAppContext, lost: usize) -> (Entity<QueryTab>, VisualTestContext) {
    setup(cx);
    let profile = ConnectionProfile::new(Engine::Oracle);
    let id = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let (handle, tab) = cx
        .update(|cx| {
            gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                cx.new(|cx| {
                    let mut tab = QueryTab::new_table(id, TableTarget::new("public", "users"), window, cx);
                    let asked = std::cell::Cell::new(0);
                    tab.simulate(std::rc::Rc::new(move |script: &str, _, _| {
                        asked.set(asked.get() + 1);
                        Some(jnana_db::Gated::Ran(if asked.get() <= lost {
                            super::test_support::not_sent(0, script)
                        } else {
                            rows(0, script, COLUMNS, &[&[Some("1"), Some("a"), Some("x")]], false)
                        }))
                    }));
                    tab
                })
            })
        })
        .expect("open the test window");
    let vcx = VisualTestContext::from_window(handle, cx);
    vcx.run_until_parked();
    (tab, vcx)
}

#[gpui_kit::test]
fn a_table_read_never_sent_is_sent_again_after_the_reconnect(cx: &mut TestAppContext) {
    let (tab, mut vcx) = opened_on_a_lost_session(cx, 1);
    assert_eq!(runs(&tab, &mut vcx), 2);
    let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());
    assert_eq!(shown(&controls, &mut vcx), ["1,a,x"]);
    assert_eq!(tab.read_with(&vcx, |t, _| t.session_notice().cloned()), None);
}

#[gpui_kit::test]
fn a_table_read_is_sent_again_only_once(cx: &mut TestAppContext) {
    let (tab, mut vcx) = opened_on_a_lost_session(cx, usize::MAX);
    assert_eq!(runs(&tab, &mut vcx), 2);
}

#[gpui_kit::test]
fn a_table_that_could_not_be_loaded_says_so_on_the_edit_button(cx: &mut TestAppContext) {
    setup(cx);
    let profile = ConnectionProfile::new(Engine::Postgres);
    let id = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let (handle, tab) = cx
        .update(|cx| {
            gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                cx.new(|cx| {
                    let mut tab = QueryTab::new_table(id, TableTarget::new("public", "users"), window, cx);
                    tab.simulate(std::rc::Rc::new(|script: &str, _, _| {
                        Some(jnana_db::Gated::Ran(super::test_support::failed(0, script, "permission denied for table users")))
                    }));
                    tab
                })
            })
        })
        .expect("open the test window");
    let vcx = VisualTestContext::from_window(handle, cx);
    vcx.run_until_parked();
    let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());
    let said = controls.read_with(&vcx, |c, cx| c.edit_availability(cx));
    assert_eq!(said, crate::table_query::EditAvailability::Disabled("public.users couldn’t be loaded, so its rows can’t be edited.".into()));
}

/// ⌘Z (Ctrl elsewhere).
const UNDO: &str = if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" };

#[gpui_kit::test]
fn undoing_an_earlier_change_runs_the_later_ones_again(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 1, "A");
    set(&controls, &mut vcx, 1, 1, "B");
    select(&tab, &mut vcx, 0, NAME);
    press(&mut vcx, UNDO);
    let calls = db.calls();
    assert_eq!(calls.len(), 5, "{calls:?}");
    assert_eq!(calls[3], "undo to 1: edit of 1 cell");
    assert!(calls[4].contains("'B'"), "{calls:?}");
    assert_eq!(shown(&controls, &mut vcx)[..2], ["1,a,x", "2,B,x"]);
    assert_eq!(open_changes(&controls, &mut vcx), ["1 name b>B ran"]);
    // Nothing left to undo there.
    press(&mut vcx, UNDO);
    assert_eq!(db.calls().len(), 5);
}

#[gpui_kit::test]
fn a_struck_rows_undo_brings_it_back_and_closes_an_empty_transaction(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    select(&tab, &mut vcx, 1, NAME);
    press(&mut vcx, DELETE);
    click(&mut vcx, "undo-row-1");
    let calls = db.calls();
    assert_eq!(&calls[2..], ["undo to 1: delete of 1 row", "roll back"], "{calls:?}");
    assert!(open_changes(&controls, &mut vcx).is_empty());
    assert!(found(&mut vcx, "pick-row-1") && !found(&mut vcx, "edit-open"));
}

#[gpui_kit::test]
fn a_change_is_undone_from_the_diff_table(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 0, 1, "A");
    set(&controls, &mut vcx, 1, 1, "B");
    let at = vcx.update(|window, cx| {
        window.render_frame(cx);
        window.find_by_label("Diff table").bounds().center()
    });
    vcx.simulate_click(at, Default::default());
    vcx.run_until_parked();
    click(&mut vcx, "edit-diff-undo-1");
    assert_eq!(db.calls().last().map(String::as_str), Some("undo to 2: edit of 1 cell"));
    assert_eq!(shown(&controls, &mut vcx)[..2], ["1,A,x", "2,b,x"]);
}

#[gpui_kit::test]
fn a_change_that_never_ran_is_just_removed(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    db.fail_next("run", EditFailureKind::Refused, "ERROR: no");
    set(&controls, &mut vcx, 1, 1, "bad");
    let sent = db.calls().len();
    select(&tab, &mut vcx, 1, NAME);
    press(&mut vcx, UNDO);
    assert_eq!(db.calls().len(), sent, "{:?}", db.calls());
    assert!(open_changes(&controls, &mut vcx).is_empty());
    assert_eq!(shown(&controls, &mut vcx)[1], "2,b,x");
    assert!(!found(&mut vcx, "edit-band"));
}

#[gpui_kit::test]
fn a_row_a_trigger_fills_can_be_added_anyway(cx: &mut TestAppContext) {
    let (_tab, controls, db, mut vcx) = editing(cx);
    controls.update(&mut vcx, |c, _| c.set_required_for_test(vec!["name".into()]));
    click(&mut vcx, "edit-add-row");
    type_in(&mut vcx, "9");
    press(&mut vcx, "enter");
    click(&mut vcx, "edit-commit");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
    click(&mut vcx, "edit-band-act");
    let sent = db.statements();
    assert!(sent.len() == 1 && sent[0].starts_with("INSERT"), "{sent:?}");
}

#[gpui_kit::test]
fn a_refused_delete_is_kept_and_can_be_given_up(cx: &mut TestAppContext) {
    let (tab, controls, db, mut vcx) = editing(cx);
    db.fail_next("run", EditFailureKind::Refused, "ERROR: still referenced");
    select(&tab, &mut vcx, 1, NAME);
    press(&mut vcx, DELETE);
    let words = label(&mut vcx, "edit-band-detail");
    assert!(words.contains("still referenced"), "{words}");
    assert!(!found(&mut vcx, "edit-commit"));
    click(&mut vcx, "edit-forget");
    assert_eq!(shown(&controls, &mut vcx)[1], "2,b,x");
    assert!(found(&mut vcx, "pick-row-1"), "no longer to be deleted");
}

/// An inactive window never says a field lost the keyboard: a click on another
/// cell settles the open one all the same, keeping what was typed.
#[gpui_kit::test]
fn a_cell_left_open_without_the_keyboard_is_settled_by_a_click_elsewhere(cx: &mut TestAppContext) {
    let (_tab, controls, _db, mut vcx) = editing(cx);
    vcx.deactivate_window();
    // Past the ticks and the row numbers: name is table column 3, note 4.
    click(&mut vcx, "table-cell-0:3");
    press(&mut vcx, "enter");
    vcx.simulate_input("q");
    press(&mut vcx, "enter");
    assert!(found(&mut vcx, "open-cell"), "Enter goes on to the row below");
    click(&mut vcx, "table-cell-2:4");
    assert!(!found(&mut vcx, "open-cell"), "nothing typed: it just closes");
    assert_eq!(open_changes(&controls, &mut vcx), ["0 name a>q ran"]);

    press(&mut vcx, "enter");
    vcx.simulate_input("n");
    vcx.run_until_parked();
    click(&mut vcx, "table-cell-1:2");
    assert!(!found(&mut vcx, "open-cell"));
    assert_eq!(shown(&controls, &mut vcx)[2], "3,c,n", "what was typed is kept");
    assert_eq!(open_changes(&controls, &mut vcx).len(), 2, "kept once");
}

/// Esc that reaches the grid, the open cell's field not having the keyboard,
/// settles the cell.
#[gpui_kit::test]
fn esc_settles_a_cell_left_open_without_the_keyboard(cx: &mut TestAppContext) {
    let (tab, controls, _db, mut vcx) = editing(cx);
    vcx.deactivate_window();
    click(&mut vcx, "table-cell-0:3");
    press(&mut vcx, "enter");
    vcx.simulate_input("q");
    vcx.run_until_parked();
    let grid = tab.read_with(&vcx, |t, _| t.shown_results().expect("rows"));
    vcx.update(|window, cx| grid.focus_handle(cx).focus(window, cx));
    press(&mut vcx, "escape");
    assert!(!found(&mut vcx, "open-cell"));
    assert_eq!(open_changes(&controls, &mut vcx), ["0 name a>q ran"]);
}
