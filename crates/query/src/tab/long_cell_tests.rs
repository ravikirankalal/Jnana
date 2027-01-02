//! Headless tests of typing into a cell that holds long or several-line text:
//! what opening and typing do to the value, the field staying inside the
//! grid, and a cell scrolled out of sight.
//!
//! Not here: Tab between cells (`cell_tab_tests`), running the changes
//! (`edit_tests`).

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::component::table::TableState;
use gpui_kit::{AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext, px, size};
use jnana_db::Engine;

use super::test_support::rows;
use super::ui_tests::setup;
use super::{QueryTab, TableTarget};
use crate::grid::ResultsGrid;
use crate::table_query::{ResultsControls, StandInEdits};

/// Table columns: the row number, the checkbox, then id, name, qty, note.
const NAME: usize = 3;
const QTY: usize = 4;
const NOTE: usize = 5;

const ROWS: usize = 60;

/// ⌘↵ (Ctrl+Enter).
const KEEP: &str = if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" };

fn long() -> String {
    "a".repeat(300)
}

/// A table of [`ROWS`] rows in edit mode: row 0 holds long text in `name`
/// (typed in the panel), row 1 two lines in `name`; `note` holds 80
/// characters in the first and last rows (typed in the cell).
pub(super) fn editing(cx: &mut TestAppContext) ->(Entity<TableState<ResultsGrid>>, Entity<ResultsControls>, VisualTestContext) {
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
                        let data: Vec<[String; 4]> = (0..ROWS)
                            .map(|row| {
                                let name = match row {
                                    0 => long(),
                                    1 => "one\ntwo".to_string(),
                                    _ => "b".to_string(),
                                };
                                let note = match row {
                                    // The longest a cell itself takes.
                                    0 => "n".repeat(80),
                                    r if r == ROWS - 1 => "n".repeat(80),
                                    _ => "x".to_string(),
                                };
                                [(row + 1).to_string(), name, "5".to_string(), note]
                            })
                            .collect();
                        let data: Vec<Vec<Option<&str>>> = data.iter().map(|r| r.iter().map(|v| Some(v.as_str())).collect()).collect();
                        let data: Vec<&[Option<&str>]> = data.iter().map(Vec::as_slice).collect();
                        let columns = [("id", "int4"), ("name", "text"), ("qty", "int4"), ("note", "text")];
                        Some(jnana_db::Gated::Ran(rows(0, script, &columns, &data, false)))
                    }));
                    tab
                })
            })
        })
        .expect("open the test window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.simulate_resize(size(px(700.), px(420.)));
    vcx.run_until_parked();
    let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());
    controls.update_in(&mut vcx, |c, window, cx| {
        c.set_edit_stand_in_for_test(&StandInEdits::default());
        c.edit_for_test(vec!["id".into()], window, cx);
    });
    vcx.run_until_parked();
    let table = tab.read_with(&vcx, |t, _| t.selected_table().expect("the grid"));
    (table, controls, vcx)
}

/// Twice: the field's room follows from where its cell was last drawn.
pub(super) fn draw(vcx: &mut VisualTestContext) {
    for _ in 0..2 {
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.render_frame(cx);
        });
    }
    vcx.run_until_parked();
}

pub(super) fn open(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext, row: usize, col: usize) {
    draw(vcx);
    controls.update_in(vcx, |c, window, cx| c.on_double_click(row, col, window, cx));
    draw(vcx);
}

pub(super) fn type_in(vcx: &mut VisualTestContext, text: &str) {
    vcx.simulate_input(text);
    draw(vcx);
}

pub(super) fn key(vcx: &mut VisualTestContext, keys: &str) {
    vcx.simulate_keystrokes(keys);
    release(vcx, keys);
    draw(vcx);
}

/// The keys come up again, as a person's do (`simulate_keystrokes` only
/// presses them: a key not released is one held).
pub(super) fn release(vcx: &mut VisualTestContext, keys: &str) {
    for key in keys.split(' ') {
        // `parse` takes only text that lasts: a test's few keys may leak.
        let keystroke = gpui_kit::Keystroke::parse(Box::leak(key.into())).expect("a key");
        vcx.simulate_event(gpui_kit::KeyUpEvent { keystroke });
    }
}

/// "row column=value" for each uncommitted change.
pub(super) fn changes(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext) -> Vec<String> {
    let changes = controls.read_with(vcx, |c, cx| c.agent_pending_changes(cx));
    changes
        .iter()
        .map(|c| format!("{} {}={}", c.row.unwrap_or_default(), c.column.as_deref().unwrap_or(c.kind), c.new.as_deref().unwrap_or("NULL")))
        .collect()
}

fn typing(table: &Entity<TableState<ResultsGrid>>, vcx: &mut VisualTestContext) -> bool {
    table.read_with(vcx, |t, _| t.delegate().is_typing())
}

/// The open cell lies inside the grid, as drawn.
fn assert_inside(table: &Entity<TableState<ResultsGrid>>, vcx: &mut VisualTestContext) {
    let grid = table.read_with(vcx, |t, _| t.delegate().viewport.get()).expect("the grid was drawn");
    let cell = vcx.update(|window, _| window.find("open-cell").bounds());
    let slack = px(1.);
    assert!(cell.left() >= grid.left() - slack && cell.right() <= grid.right() + slack, "across: {cell:?} in {grid:?}");
    assert!(cell.top() >= grid.top() - slack && cell.bottom() <= grid.bottom() + slack, "down: {cell:?} in {grid:?}");
}

fn assert_kept_and_closed(table: &Entity<TableState<ResultsGrid>>, vcx: &mut VisualTestContext) {
    assert!(!typing(table, vcx), "the cell closed");
    let focused = vcx.update(|window, cx| table.read(cx).focus_handle(cx).is_focused(window));
    assert!(focused, "the grid keeps the keyboard");
}

#[gpui_kit::test]
fn a_cell_scrolled_out_of_its_rows_keeps_what_was_typed(cx: &mut TestAppContext) {
    let (table, controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 2, NAME);
    type_in(&mut vcx, "z");
    assert!(typing(&table, &mut vcx), "in sight, it stays open");
    table.update(&mut vcx, |t, cx| t.scroll_to_row(ROWS - 1, cx));
    draw(&mut vcx);
    assert_kept_and_closed(&table, &mut vcx);
    assert_eq!(changes(&controls, &mut vcx), ["2 name=z"]);
}

#[gpui_kit::test]
fn a_cell_scrolled_out_of_its_columns_keeps_what_was_typed(cx: &mut TestAppContext) {
    let (table, controls, mut vcx) = editing(cx);
    // Narrow enough that the last column pushes `name` right out.
    vcx.simulate_resize(size(px(400.), px(420.)));
    open(&controls, &mut vcx, 2, NAME);
    type_in(&mut vcx, "z");
    table.update(&mut vcx, |t, cx| t.scroll_to_col(NOTE, cx));
    draw(&mut vcx);
    let seen = table.read_with(&vcx, |t, cx| {
        let sideways = &t.horizontal_scroll_handle;
        (sideways.offset().x, sideways.bounds().size.width, crate::grid::column_widths(t, cx), t.delegate().viewport.get())
    });
    assert!(!typing(&table, &mut vcx), "offset, room, column widths and grid: {seen:?}");
    assert_kept_and_closed(&table, &mut vcx);
    assert_eq!(changes(&controls, &mut vcx), ["2 name=z"]);
}

/// Typing on after the scroll closed the cell adds to it, never replaces.
#[gpui_kit::test]
fn typing_on_after_scrolling_away_adds_to_the_value(cx: &mut TestAppContext) {
    let (table, controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 2, NAME);
    type_in(&mut vcx, "z");
    table.update(&mut vcx, |t, cx| t.scroll_to_row(ROWS - 1, cx));
    draw(&mut vcx);
    assert!(!typing(&table, &mut vcx));
    key(&mut vcx, "q");
    assert!(typing(&table, &mut vcx), "open again, scrolled back into view");
    type_in(&mut vcx, "r");
    key(&mut vcx, "enter");
    assert_eq!(changes(&controls, &mut vcx), ["2 name=zqr"]);
}

#[gpui_kit::test]
fn once_the_selection_has_moved_a_key_replaces_again(cx: &mut TestAppContext) {
    let (table, controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 2, NAME);
    type_in(&mut vcx, "z");
    table.update(&mut vcx, |t, cx| t.scroll_to_row(ROWS - 1, cx));
    draw(&mut vcx);
    for row in [3, 2] {
        table.update(&mut vcx, |t, cx| t.set_selected_cell(row, NAME, cx));
        draw(&mut vcx);
    }
    key(&mut vcx, "q");
    key(&mut vcx, "enter");
    assert_eq!(changes(&controls, &mut vcx), ["2 name=q"]);
}

/// A hidden column's cell closes too, and a key then replaces nothing in the
/// column that took its place.
#[gpui_kit::test]
fn a_cell_whose_column_is_hidden_keeps_what_was_typed(cx: &mut TestAppContext) {
    let (table, controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 2, NAME);
    type_in(&mut vcx, "z");
    table.update(&mut vcx, |t, cx| ResultsGrid::relayout(t, cx, |g| g.hide_column(1)));
    draw(&mut vcx);
    assert_kept_and_closed(&table, &mut vcx);
    key(&mut vcx, "q");
    assert!(!typing(&table, &mut vcx));
    assert_eq!(changes(&controls, &mut vcx), ["2 name=z"]);
}

#[gpui_kit::test]
fn one_key_adds_to_a_long_value_and_replaces_a_short_one(cx: &mut TestAppContext) {
    let (_table, controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 0, NAME);
    type_in(&mut vcx, "z");
    // In the panel ⌘↵ keeps; ↵ would be a new line.
    key(&mut vcx, KEEP);
    assert_eq!(changes(&controls, &mut vcx), [format!("0 name={}z", long())]);
    open(&controls, &mut vcx, 2, NAME);
    type_in(&mut vcx, "z");
    key(&mut vcx, "enter");
    assert_eq!(changes(&controls, &mut vcx)[1], "2 name=z");
}

#[gpui_kit::test]
fn the_field_stays_inside_the_grid(cx: &mut TestAppContext) {
    let (table, controls, mut vcx) = editing(cx);
    // A value as long as a cell takes, in the last column.
    open(&controls, &mut vcx, 0, NOTE);
    assert_inside(&table, &mut vcx);
    key(&mut vcx, "escape");
    // And in the last row.
    table.update(&mut vcx, |t, cx| t.scroll_to_row(ROWS - 1, cx));
    open(&controls, &mut vcx, ROWS - 1, NOTE);
    assert_inside(&table, &mut vcx);
}

#[gpui_kit::test]
fn a_wrong_value_is_quoted_short_and_on_one_line(cx: &mut TestAppContext) {
    let (table, controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 2, QTY);
    type_in(&mut vcx, &"q".repeat(200));
    let why = table.read_with(&vcx, |t, cx| t.delegate().typing(cx).and_then(|c| c.misfit)).expect("a number takes no words");
    assert!(why.contains(&format!("“{}…”", "q".repeat(40))), "{why}");
}

#[gpui_kit::test]
fn a_key_on_a_selected_cell_of_several_lines_replaces_it(cx: &mut TestAppContext) {
    let (table, controls, mut vcx) = editing(cx);
    draw(&mut vcx);
    table.update_in(&mut vcx, |t, window, cx| {
        t.set_selected_cell(1, NAME, cx);
        t.focus_handle(cx).focus(window, cx);
    });
    draw(&mut vcx);
    key(&mut vcx, "z");
    key(&mut vcx, KEEP);
    assert_eq!(changes(&controls, &mut vcx), ["1 name=z"]);
}

#[gpui_kit::test]
fn the_old_value_is_told_on_one_line(cx: &mut TestAppContext) {
    let (table, controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 1, NAME);
    type_in(&mut vcx, "z");
    let was = table.read_with(&vcx, |t, cx| t.delegate().typing(cx).and_then(|c| c.was));
    assert_eq!(was.as_deref(), Some("one two"));
}
