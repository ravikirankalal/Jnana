//! Headless tests of finding the changes of a scrolled grid (docs/PHASE32.md,
//! boards `edit-edges` and `edge-sides`), through the screen: the buttons at
//! the grid's edges and on the line under the rows,
//! the ticks, the keys to the next and previous change, and the strip's hidden
//! columns.
//!
//! Not here: making and ending changes (`edit_tests`), the buttons' own look
//! (`jnana_ui::system`).

use gpui_kit::component::table::TableState;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};
use jnana_db::Engine;

use super::test_support::rows;
use super::ui_tests::setup;
use super::{QueryTab, TableTarget};
use crate::grid::ResultsGrid;
use crate::table_query::{ResultsControls, StandInEdits};

const COLUMNS: [&str; 14] = ["id", "c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8", "c9", "c10", "c11", "c12", "c13"];
const ROWS: usize = 200;
/// The last data column, far off to the right.
const LAST: usize = 13;
/// Table columns before the data ones: the row number and the checkbox.
const LEAD: usize = 2;

type Grid = Entity<TableState<ResultsGrid>>;

/// A table tab in edit mode on 200 wide rows.
fn editing(cx: &mut TestAppContext) -> (Entity<QueryTab>, Entity<ResultsControls>, StandInEdits, Grid, VisualTestContext) {
    setup(cx);
    let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
    let id = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let (handle, tab) = cx
        .update(|cx| {
            gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                cx.new(|cx| {
                    let mut tab = QueryTab::new_table(id, TableTarget::new("public", "wide"), window, cx);
                    tab.simulate(std::rc::Rc::new(|script: &str, _, _| {
                        let values: Vec<Vec<String>> = (0..ROWS)
                            .map(|r| (0..COLUMNS.len()).map(|c| if c == 0 { (r + 1).to_string() } else { format!("value {r} {c} with rather more words after it") }).collect())
                            .collect();
                        let cells: Vec<Vec<Option<&str>>> = values.iter().map(|r| r.iter().map(|v| Some(v.as_str())).collect()).collect();
                        let data: Vec<&[Option<&str>]> = cells.iter().map(Vec::as_slice).collect();
                        let columns = COLUMNS.map(|name| (name, if name == "id" { "int4" } else { "text" }));
                        Some(jnana_db::Gated::Ran(rows(0, script, &columns, &data, false)))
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
    let grid = tab.read_with(&vcx, |t, _| t.shown_results()).expect("a grid");
    draw(&mut vcx);
    (tab, controls, db, grid, vcx)
}

fn draw(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| window.render_frame(cx));
    vcx.run_until_parked();
    vcx.update(|window, cx| window.render_frame(cx));
}

fn set(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext, row: usize, col: usize, value: &str) {
    controls.update(vcx, |c, cx| c.set_cell_for_test(row, col, value, cx));
    draw(vcx);
}

/// What the button or the ticks `id` are named; `None` when not drawn.
fn named(vcx: &mut VisualTestContext, id: &'static str) -> Option<String> {
    draw(vcx);
    vcx.update(|window, _| window.try_find(id).map(|e| e.label().unwrap_or_default().to_string()))
}

fn click(vcx: &mut VisualTestContext, id: &'static str) {
    draw(vcx);
    vcx.update(|window, cx| window.click(id, cx));
    draw(vcx);
}

fn press(vcx: &mut VisualTestContext, keys: &str) {
    draw(vcx);
    vcx.simulate_keystrokes(keys);
    draw(vcx);
}

/// Selects the cell at a shown row and data column, with the keyboard in the
/// grid.
fn select(grid: &Grid, vcx: &mut VisualTestContext, row: usize, col: usize) {
    grid.update_in(vcx, |t, window, cx| {
        t.set_selected_cell(row, col + LEAD, cx);
        t.focus_handle(cx).focus(window, cx);
    });
    draw(vcx);
}

/// The selected cell: shown row and data column.
fn at(grid: &Grid, vcx: &mut VisualTestContext) -> (usize, usize) {
    let (row, col) = grid.read_with(vcx, |t, _| t.selected_cell()).expect("a selected cell");
    (row, col - LEAD)
}

/// ⌘⌫ (Ctrl elsewhere).
const DELETE: &str = if cfg!(target_os = "macos") { "cmd-backspace" } else { "ctrl-backspace" };

#[gpui_kit::test]
fn no_change_no_button_and_a_change_in_view_has_none(cx: &mut TestAppContext) {
    let (_tab, controls, _db, _grid, mut vcx) = editing(cx);
    assert_eq!(named(&mut vcx, "edit-edges-track"), None);
    set(&controls, &mut vcx, 1, 1, "B");
    assert_eq!(named(&mut vcx, "edit-edges-track").as_deref(), Some("1 changed row marked along 200"));
    for edge in ["edit-edges-above", "edit-edges-below", "edit-sides-left", "edit-sides-right"] {
        assert_eq!(named(&mut vcx, edge), None, "{edge}");
    }
    // Committed: nothing left to find.
    click(&mut vcx, "edit-commit");
    assert_eq!(named(&mut vcx, "edit-edges-track"), None);
}

#[gpui_kit::test]
fn changes_below_and_above_are_counted_by_kind_and_gone_to_one_by_one(cx: &mut TestAppContext) {
    let (_tab, controls, _db, grid, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 100, 1, "first");
    // A value of several lines takes no more room than another.
    set(&controls, &mut vcx, 150, 2, "two\nlines");
    select(&grid, &mut vcx, 180, 1);
    press(&mut vcx, DELETE);
    assert_eq!(named(&mut vcx, "edit-edges-below").as_deref(), Some("Go to the next change below: 2 edits · 1 delete"));
    assert_eq!(named(&mut vcx, "edit-edges-above"), None);
    click(&mut vcx, "edit-edges-below");
    assert_eq!(at(&grid, &mut vcx), (100, 1));
    assert_eq!(named(&mut vcx, "edit-edges-below").as_deref(), Some("Go to the next change below: 1 edit · 1 delete"));
    click(&mut vcx, "edit-edges-below");
    assert_eq!(at(&grid, &mut vcx), (150, 2));
    assert_eq!(named(&mut vcx, "edit-edges-above").as_deref(), Some("Go to the next change above: 1 edit"));
    click(&mut vcx, "edit-edges-above");
    assert_eq!(at(&grid, &mut vcx), (100, 1));
}

#[gpui_kit::test]
fn changed_columns_out_of_view_are_counted_and_gone_to(cx: &mut TestAppContext) {
    let (_tab, controls, _db, grid, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 2, LAST, "far");
    assert_eq!(named(&mut vcx, "edit-sides-right").as_deref(), Some("Go to the next change to the right: 1 changed column"));
    assert_eq!(named(&mut vcx, "edit-sides-left"), None);
    // On the line under the rows, beside "Add row": over no cell.
    vcx.update(|window, _| {
        let (side, add) = (window.find("edit-sides-right").bounds(), window.find("edit-add-row").bounds());
        assert!(side.center().y > add.top() && side.center().y < add.bottom(), "{side:?} beside {add:?}");
        assert!(side.left() > add.right(), "{side:?} after {add:?}");
    });
    click(&mut vcx, "edit-sides-right");
    assert_eq!(at(&grid, &mut vcx), (2, LAST));
    assert_eq!(named(&mut vcx, "edit-sides-right"), None, "in view now");
    // Scrolled there, a change left behind is said on the other side.
    set(&controls, &mut vcx, 3, 1, "near");
    assert_eq!(named(&mut vcx, "edit-sides-left").as_deref(), Some("Go to the next change to the left: 1 changed column"));
    click(&mut vcx, "edit-sides-left");
    assert_eq!(at(&grid, &mut vcx), (3, 1));
    // Pinned, it is in view wherever the others are.
    grid.update(&mut vcx, |t, cx| ResultsGrid::relayout(t, cx, |g| {
        g.toggle_pin(1);
        g.toggle_pin(LAST);
    }));
    select(&grid, &mut vcx, 0, 0);
    for edge in ["edit-sides-left", "edit-sides-right"] {
        assert_eq!(named(&mut vcx, edge), None, "{edge}");
    }
}

#[gpui_kit::test]
fn a_change_in_a_hidden_column_is_said_on_the_strip_and_gone_to(cx: &mut TestAppContext) {
    let (_tab, controls, _db, grid, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 120, 2, "hidden");
    grid.update(&mut vcx, |t, cx| ResultsGrid::relayout(t, cx, |g| g.hide_column(2)));
    assert!(named(&mut vcx, "edit-hidden").is_some());
    // It is still counted below: its row is changed.
    assert_eq!(named(&mut vcx, "edit-edges-below").as_deref(), Some("Go to the next change below: 1 edit"));
    click(&mut vcx, "edit-hidden");
    assert_eq!(at(&grid, &mut vcx), (120, 2));
    assert_eq!(grid.read_with(&vcx, |t, _| t.delegate().hidden_count()), 0);
}

#[gpui_kit::test]
fn the_keys_step_through_the_changes_and_wrap(cx: &mut TestAppContext) {
    let (_tab, controls, _db, grid, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 5, 3, "b");
    set(&controls, &mut vcx, 5, 1, "a");
    set(&controls, &mut vcx, 150, LAST, "d");
    select(&grid, &mut vcx, 100, 2);
    press(&mut vcx, DELETE);
    select(&grid, &mut vcx, 0, 0);
    let mut seen = Vec::new();
    for _ in 0..5 {
        press(&mut vcx, "alt-down");
        seen.push(at(&grid, &mut vcx).0);
    }
    assert_eq!(seen, [5, 5, 100, 150, 5]);
    assert_eq!(at(&grid, &mut vcx), (5, 1), "column by column within a row");
    press(&mut vcx, "alt-up");
    assert_eq!(at(&grid, &mut vcx), (150, LAST), "it wraps backwards too");
}

#[gpui_kit::test]
fn the_keys_do_nothing_while_a_cell_is_typed_into(cx: &mut TestAppContext) {
    let (_tab, controls, _db, grid, mut vcx) = editing(cx);
    set(&controls, &mut vcx, 100, 1, "there");
    controls.update_in(&mut vcx, |c, window, cx| c.begin_typing_for_test(0, 1, window, cx));
    draw(&mut vcx);
    vcx.simulate_input("typed");
    press(&mut vcx, "alt-down");
    assert!(grid.read_with(&vcx, |t, _| t.delegate().is_typing()), "still typing");
    assert_eq!(grid.read_with(&vcx, |t, _| t.selected_cell()).map(|(row, _)| row).unwrap_or(0), 0);
    // A button keeps what is typed, then goes.
    click(&mut vcx, "edit-edges-below");
    assert_eq!(at(&grid, &mut vcx), (100, 1));
    let first = controls.read_with(&vcx, |c, cx| c.agent_rows(1, cx)).expect("rows").rows[0][1].clone();
    assert_eq!(first.as_deref(), Some("typed"));
}
