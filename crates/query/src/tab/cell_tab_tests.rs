//! Headless tests of Tab and Shift-Tab while a cell is typed into, at the
//! level of the screen: keys and text in, pending changes out.
//!
//! Not here: what a save does to the rows (`saved_rows_tests`).

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use jnana_db::Engine;

use super::test_support::rows;
use super::ui_tests::setup;
use super::{QueryTab, TableTarget};
use crate::table_query::ResultsControls;

/// Table columns in edit mode: row number, checkbox, then id, name, note.
const ID: usize = 2;
const NAME: usize = 3;
const NOTE: usize = 4;

fn editing(cx: &mut TestAppContext) -> (Entity<ResultsControls>, VisualTestContext) {
    setup(cx);
    let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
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
                        let columns = [("id", "int4"), ("name", "text"), ("note", "text")];
                        Some(jnana_db::Gated::Ran(rows(0, script, &columns, data, false)))
                    }));
                    tab
                })
            })
        })
        .expect("open the test window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.run_until_parked();
    let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());
    controls.update_in(&mut vcx, |c, window, cx| c.edit_for_test(vec!["id".into()], window, cx));
    vcx.run_until_parked();
    (controls, vcx)
}

fn draw(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| window.render_frame(cx));
}

fn open(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext, row: usize, col: usize) {
    draw(vcx);
    controls.update_in(vcx, |c, window, cx| c.on_double_click(row, col, window, cx));
    draw(vcx);
}

fn type_in(vcx: &mut VisualTestContext, text: &str) {
    draw(vcx);
    vcx.simulate_input(text);
}

fn key(vcx: &mut VisualTestContext, keys: &str) {
    draw(vcx);
    vcx.simulate_keystrokes(keys);
    draw(vcx);
}

/// "row column=value" for each pending change, new rows after the fetched.
fn changes(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext) -> Vec<String> {
    let changes = controls.read_with(vcx, |c, cx| c.agent_pending_changes(cx));
    changes
        .iter()
        .map(|c| format!("{} {}={}", c.row.unwrap_or_default(), c.column.as_deref().unwrap_or_default(), c.new.as_deref().unwrap_or("NULL")))
        .collect()
}

#[gpui_kit::test]
fn a_new_row_filled_with_tab_keeps_every_value(cx: &mut TestAppContext) {
    let (controls, mut vcx) = editing(cx);
    draw(&mut vcx);
    controls.update_in(&mut vcx, |c, window, cx| c.add_row(window, cx));
    type_in(&mut vcx, "9001");
    key(&mut vcx, "tab");
    type_in(&mut vcx, "NEW ROW");
    key(&mut vcx, "tab");
    type_in(&mut vcx, "n");
    key(&mut vcx, "enter");
    assert_eq!(changes(&controls, &mut vcx), ["3 id=9001", "3 name=NEW ROW", "3 note=n"]);
}

#[gpui_kit::test]
fn tab_goes_on_to_the_next_cell_and_shift_tab_back(cx: &mut TestAppContext) {
    let (controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 0, NAME);
    type_in(&mut vcx, "q");
    key(&mut vcx, "tab");
    type_in(&mut vcx, "r");
    key(&mut vcx, "enter");
    assert_eq!(changes(&controls, &mut vcx), ["0 name=q", "0 note=r"]);

    open(&controls, &mut vcx, 1, NAME);
    key(&mut vcx, "shift-tab");
    type_in(&mut vcx, "7");
    key(&mut vcx, "enter");
    assert!(changes(&controls, &mut vcx).contains(&"1 id=7".to_string()));
}

/// Past the row's end, over the row number and checkbox, which take no text.
#[gpui_kit::test]
fn tab_at_a_rows_end_goes_to_the_next_rows_first_cell(cx: &mut TestAppContext) {
    let (controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 0, NOTE);
    key(&mut vcx, "tab");
    type_in(&mut vcx, "9");
    key(&mut vcx, "enter");
    assert_eq!(changes(&controls, &mut vcx), ["1 id=9"]);
}

/// A row marked for deletion takes no text: Shift-Tab passes it and, with no
/// cell before it, closes the editor.
#[gpui_kit::test]
fn tab_skips_a_row_that_cant_be_edited(cx: &mut TestAppContext) {
    let (controls, mut vcx) = editing(cx);
    draw(&mut vcx);
    controls.update(&mut vcx, |c, cx| c.delete_first_row_for_test(cx));
    open(&controls, &mut vcx, 1, ID);
    key(&mut vcx, "shift-tab");
    type_in(&mut vcx, "lost");
    assert_eq!(changes(&controls, &mut vcx).len(), 1, "only the deletion");
}

#[gpui_kit::test]
fn tab_in_the_last_cell_keeps_the_value_and_adds_no_row(cx: &mut TestAppContext) {
    let (controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 2, NOTE);
    type_in(&mut vcx, "z");
    key(&mut vcx, "tab");
    // The keyboard is in the grid, on no button: Enter adds nothing.
    key(&mut vcx, "enter");
    assert_eq!(changes(&controls, &mut vcx), ["2 note=z"]);
}

#[gpui_kit::test]
fn cells_passed_unchanged_are_not_edits(cx: &mut TestAppContext) {
    let (controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 0, ID);
    for _ in 0..4 {
        key(&mut vcx, "tab");
    }
    key(&mut vcx, "escape");
    assert!(changes(&controls, &mut vcx).is_empty());
}
