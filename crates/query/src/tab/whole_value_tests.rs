//! Headless tests of the panel with a cell's whole value (board
//! `whole-value`): opening and closing it, following the cell, reading, and
//! typing a long value there.
//!
//! Not here: typing into a cell itself (`long_cell_tests`, `edit_tests`), the
//! panel's and the value's look (`jnana_ui::system`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::table::TableState;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext, px, size};
use jnana_db::Engine;

use super::{QueryTab, TableTarget};
use crate::table_query::{ResultsControls, StandInEdits};
use super::long_cell_tests::{changes, draw, editing, key, open, release, type_in};
use super::test_support::rows;
use super::ui_tests::setup;
use crate::grid::ResultsGrid;

const DETAILS: &str = r#"{"gift":true,"notes":["ring twice"],"weight":12.50}"#;

/// A result with a long note, JSON and a NULL, its first cell chosen and the
/// keyboard in the rows. Columns after the row numbers: id, note, details.
fn reading(cx: &mut TestAppContext) -> (Entity<QueryTab>, Entity<TableState<ResultsGrid>>, &mut VisualTestContext) {
    setup(cx);
    let sql = "SELECT id, note, details FROM t";
    let (tab, cx) = cx.add_window_view(|window, cx| QueryTab::new(None, sql.into(), false, window, cx));
    let long = "leave it at the side door ".repeat(20);
    let events = rows(
        0,
        sql,
        &[("id", "int4"), ("note", "text"), ("details", "json")],
        &[&[Some("1"), Some(long.trim_end()), Some(DETAILS)], &[Some("2"), None, Some("{}")]],
        false,
    );
    tab.update_in(cx, |t, window, cx| t.replay_run(Engine::Postgres, 1, events, window, cx));
    cx.run_until_parked();
    let table = tab.read_with(cx, |t, _| t.selected_table().expect("the grid"));
    choose(&table, cx, 0, 2);
    (tab, table, cx)
}

fn choose(table: &Entity<TableState<ResultsGrid>>, vcx: &mut VisualTestContext, row: usize, col: usize) {
    table.update_in(vcx, |t, window, cx| {
        t.set_selected_cell(row, col, cx);
        t.focus_handle(cx).focus(window, cx);
    });
    draw(vcx);
}

/// The words beside the column's name, or `None` with no panel.
fn context(vcx: &mut VisualTestContext) -> Option<String> {
    vcx.update(|window, cx| {
        window.render_frame(cx);
        window.try_find("whole-value-context").and_then(|e| e.label().or_else(|| e.value()).map(str::to_string))
    })
}

/// The text the panel's reading field holds.
fn read(table: &Entity<TableState<ResultsGrid>>, vcx: &mut VisualTestContext) -> String {
    table.update_in(vcx, |t, window, cx| {
        ResultsGrid::whole_view(t, window, cx).map(|view| view.area.read(cx).value().to_string()).unwrap_or_default()
    })
}

fn click(vcx: &mut VisualTestContext, id: &'static str) {
    vcx.update(|window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    });
    draw(vcx);
}

#[gpui_kit::test]
fn shift_enter_opens_the_panel_which_follows_the_cell_and_closes_it(cx: &mut TestAppContext) {
    let (_tab, table, vcx) = reading(cx);
    assert_eq!(context(vcx), None);
    key(vcx, "shift-enter");
    assert_eq!(context(vcx).as_deref(), Some("text · 519 characters"));
    key(vcx, "down");
    assert_eq!(context(vcx).as_deref(), Some("text · NULL"));
    choose(&table, vcx, 1, 3);
    assert_eq!(context(vcx).as_deref(), Some("json · 2 characters"));
    key(vcx, "shift-enter");
    assert_eq!(context(vcx), None);
}

#[gpui_kit::test]
fn laid_out_json_only_adds_whitespace_and_copy_gives_the_value(cx: &mut TestAppContext) {
    let (_tab, table, vcx) = reading(cx);
    choose(&table, vcx, 0, 3);
    key(vcx, "shift-enter");
    assert_eq!(read(&table, vcx), DETAILS);
    click(vcx, "whole-value-lay-out");
    let laid = read(&table, vcx);
    assert!(laid.contains("\n  \"gift\": true,\n"), "{laid}");
    assert!(laid.contains("\"ring twice\"") && laid.contains("12.50"), "{laid}");
    assert_eq!(laid.replace(char::is_whitespace, ""), DETAILS.replace(char::is_whitespace, ""));
    click(vcx, "whole-value-copy");
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(DETAILS));
}

/// The cut cell chosen offers the rest by a button at its end, and the ×
/// closes the panel.
#[gpui_kit::test]
fn a_cut_cell_offers_the_whole_value(cx: &mut TestAppContext) {
    let (_tab, table, vcx) = reading(cx);
    // Data row 0, data column 1.
    click(vcx, "whole-0-1");
    assert_eq!(context(vcx).as_deref(), Some("text · 519 characters"));
    click(vcx, "whole-value-close");
    assert_eq!(context(vcx), None);
    let in_rows = vcx.update(|window, cx| table.read(cx).focus_handle(cx).is_focused(window));
    assert!(in_rows, "the keyboard is back in the rows");
}

#[gpui_kit::test]
fn a_long_value_is_typed_in_the_panel_and_closing_keeps_it(cx: &mut TestAppContext) {
    let (table, controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 0, 3);
    assert!(context(&mut vcx).is_some_and(|c| c.ends_with("300 characters")), "the panel, not the cell");
    type_in(&mut vcx, "z");
    assert!(context(&mut vcx).is_some_and(|c| c.ends_with("301 characters")));
    click(&mut vcx, "whole-value-close");
    assert_eq!(context(&mut vcx), None);
    assert!(!table.read_with(&vcx, |t, _| t.delegate().is_typing()));
    assert_eq!(changes(&controls, &mut vcx), [format!("0 name={}z", "a".repeat(300))]);
}

#[gpui_kit::test]
fn escape_in_the_panel_takes_the_typing_back_and_another_cell_keeps_it(cx: &mut TestAppContext) {
    let (table, controls, mut vcx) = editing(cx);
    // Chosen, as a double click would: the panel reads it after Esc.
    choose(&table, &mut vcx, 0, 3);
    open(&controls, &mut vcx, 0, 3);
    type_in(&mut vcx, "z");
    key(&mut vcx, "escape");
    assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new());
    assert!(context(&mut vcx).is_some(), "still open, now read");
    open(&controls, &mut vcx, 0, 3);
    type_in(&mut vcx, "y");
    table.update(&mut vcx, |t, cx| t.set_selected_cell(2, 3, cx));
    draw(&mut vcx);
    assert_eq!(changes(&controls, &mut vcx), [format!("0 name={}y", "a".repeat(300))]);
}

/// A table tab in edit mode (`read_only`: a read-only connection, not
/// edited), its rows "1, `note`" and "2, two". Table columns after the row
/// numbers (and the ticks): id, note.
fn table_tab(cx: &mut TestAppContext, note: String, read_only: bool) -> (Entity<QueryTab>, Entity<ResultsControls>, VisualTestContext) {
    table_tab_moving(cx, Rc::new(RefCell::new(note)), read_only, Default::default())
}

/// [`table_tab`] over a server whose rows the test changes: `note` is read
/// at each run of the table query, and once `moved` is set "2, two" is found
/// under the key 7.
fn table_tab_moving(
    cx: &mut TestAppContext,
    note: Rc<RefCell<String>>,
    read_only: bool,
    moved: Rc<Cell<bool>>,
) -> (Entity<QueryTab>, Entity<ResultsControls>, VisualTestContext) {
    setup(cx);
    let mut profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
    profile.read_only = read_only;
    let id = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let (handle, tab) = cx
        .update(|cx| {
            gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                cx.new(|cx| {
                    let mut tab = QueryTab::new_table(id, TableTarget::new("public", "users"), window, cx);
                    tab.simulate(std::rc::Rc::new(move |script: &str, _, _| {
                        let second = if moved.get() { "7" } else { "2" };
                        let note = note.borrow();
                        // An empty note: the server fails this run.
                        if note.is_empty() {
                            return None;
                        }
                        let data: &[&[Option<&str>]] = &[&[Some("1"), Some(note.as_str())], &[Some(second), Some("two")]];
                        Some(jnana_db::Gated::Ran(rows(0, script, &[("id", "int4"), ("note", "text")], data, false)))
                    }));
                    tab
                })
            })
        })
        .expect("open the test window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.simulate_resize(size(px(900.), px(600.)));
    vcx.run_until_parked();
    let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());
    if !read_only {
        controls.update_in(&mut vcx, |c, window, cx| {
            c.set_edit_stand_in_for_test(&StandInEdits::default());
            c.edit_for_test(vec!["id".into()], window, cx);
        });
    }
    draw(&mut vcx);
    (tab, controls, vcx)
}

fn grid(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> Entity<TableState<ResultsGrid>> {
    tab.read_with(vcx, |t, _| t.selected_table().expect("the grid"))
}

fn run_again(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) {
    tab.update_in(vcx, |t, window, cx| t.run_table_query(window, cx));
    draw(vcx);
}

#[gpui_kit::test]
fn copy_while_typing_gives_what_is_typed(cx: &mut TestAppContext) {
    let (_table, controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 0, 3);
    type_in(&mut vcx, "z");
    click(&mut vcx, "whole-value-copy");
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied, Some(format!("{}z", "a".repeat(300))));
}

/// A value over 262,144 characters opens for typing only when asked, so no
/// typed letter replaces it; typed into then, its end is kept.
#[gpui_kit::test]
fn a_very_long_value_is_typed_into_only_when_asked_and_keeps_its_end(cx: &mut TestAppContext) {
    let long = format!("{}END", "a".repeat(262_144));
    let (tab, controls, mut vcx) = table_tab(cx, long.clone(), false);
    let table = grid(&tab, &mut vcx);
    open(&controls, &mut vcx, 0, 3);
    assert!(!table.read_with(&vcx, |t, _| t.delegate().is_typing()));
    assert!(context(&mut vcx).is_some_and(|c| c.ends_with("bytes")), "the panel reads it");
    choose(&table, &mut vcx, 0, 3);
    key(&mut vcx, "q");
    assert!(!table.read_with(&vcx, |t, _| t.delegate().is_typing()), "a letter opens nothing");
    assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new());
    click(&mut vcx, "whole-value-value-offer-1");
    assert!(table.read_with(&vcx, |t, _| t.delegate().is_typing()), "Edit all of it");
    type_in(&mut vcx, "z");
    click(&mut vcx, "whole-value-close");
    assert_eq!(changes(&controls, &mut vcx), [format!("0 note={long}z")]);
}

#[gpui_kit::test]
fn breaks_tabs_and_trailing_blanks_left_alone_make_no_change(cx: &mut TestAppContext) {
    let (_tab, controls, mut vcx) = table_tab(cx, "a\r\nb\tc  \n  ".into(), false);
    open(&controls, &mut vcx, 0, 3);
    click(&mut vcx, "whole-value-close");
    assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new());
}

#[gpui_kit::test]
fn a_rerun_while_typing_keeps_the_text_and_the_panel_on_its_row(cx: &mut TestAppContext) {
    let note = "n".repeat(100);
    let server = Rc::new(RefCell::new(note.clone()));
    let (tab, controls, mut vcx) = table_tab_moving(cx, server.clone(), false, Default::default());
    choose(&grid(&tab, &mut vcx), &mut vcx, 0, 3);
    open(&controls, &mut vcx, 0, 3);
    type_in(&mut vcx, "z");
    // The change runs when the typing is kept: the rows read again, in its
    // transaction, hold it.
    *server.borrow_mut() = format!("{note}z");
    run_again(&tab, &mut vcx);
    assert_eq!(changes(&controls, &mut vcx), [format!("0 note={note}z")]);
    assert_eq!(context(&mut vcx).as_deref(), Some("text · 101 characters"));
}

#[gpui_kit::test]
fn commit_while_typing_keeps_the_text_and_the_panel(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    choose(&grid(&tab, &mut vcx), &mut vcx, 0, 3);
    open(&controls, &mut vcx, 0, 3);
    type_in(&mut vcx, "z");
    click(&mut vcx, "edit-commit");
    assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new(), "committed");
    assert_eq!(context(&mut vcx).as_deref(), Some("text · 101 characters"));
}

/// ⌘Z in the panel: while typing it undoes the typing; once the value is
/// kept it is the cell's own, from the rows or from the value read.
#[gpui_kit::test]
fn undo_in_the_panel_undoes_typing_and_then_the_change(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    let undo = if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" };
    choose(&table, &mut vcx, 0, 3);
    open(&controls, &mut vcx, 0, 3);
    type_in(&mut vcx, "z");
    key(&mut vcx, undo);
    assert_eq!(context(&mut vcx).as_deref(), Some("text · 100 characters"), "the typing");
    // With nothing typed left, ⌘Z never takes the value itself away.
    key(&mut vcx, undo);
    assert_eq!(context(&mut vcx).as_deref(), Some("text · 100 characters"));
    assert!(table.read_with(&vcx, |t, _| t.delegate().is_typing()), "still typed into");
    assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new());
    for from_the_value in [false, true] {
        open(&controls, &mut vcx, 0, 3);
        type_in(&mut vcx, "y");
        // Another cell keeps it; back on the first, in the rows.
        choose(&table, &mut vcx, 1, 3);
        choose(&table, &mut vcx, 0, 3);
        assert_eq!(changes(&controls, &mut vcx).len(), 1, "kept");
        if from_the_value {
            table.update_in(&mut vcx, |t, window, cx| {
                let area = ResultsGrid::whole_view(t, window, cx).expect("open").area;
                area.update(cx, |area, cx| area.focus(window, cx));
            });
            draw(&mut vcx);
        }
        key(&mut vcx, undo);
        assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new(), "from the value: {from_the_value}");
    }
}

/// ⌘↵ and ⌘⇧↵ (Ctrl off macOS).
const KEEP: &str = if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" };
const SCRIPT: &str = if cfg!(target_os = "macos") { "cmd-shift-enter" } else { "ctrl-shift-enter" };

fn runs(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> usize {
    tab.read_with(vcx, |t, _| t.run_requests().len())
}

fn header_keys(vcx: &mut VisualTestContext) -> String {
    vcx.update(|window, cx| {
        window.render_frame(cx);
        let said = window.find("whole-value-hint");
        said.label().or_else(|| said.value()).unwrap_or_default().to_string()
    })
}

fn rows_have_keyboard(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> bool {
    let table = grid(tab, vcx);
    vcx.update(|window, cx| table.read(cx).focus_handle(cx).is_focused(window))
}

/// In the panel ↵ and ⇧↵ are new lines, ⌘⇧↵ does nothing, and ⌘↵ keeps and
/// goes back to the cell with the panel open; nothing runs.
#[gpui_kit::test]
fn enter_in_the_panel_is_a_new_line_and_the_keep_key_keeps(cx: &mut TestAppContext) {
    let note = "n".repeat(100);
    let (tab, controls, mut vcx) = table_tab(cx, note.clone(), false);
    open(&controls, &mut vcx, 0, 3);
    assert!(header_keys(&mut vcx).contains("new line"), "{}", header_keys(&mut vcx));
    let before = runs(&tab, &mut vcx);
    type_in(&mut vcx, "a");
    key(&mut vcx, "enter");
    type_in(&mut vcx, "b");
    key(&mut vcx, "shift-enter");
    type_in(&mut vcx, "c");
    key(&mut vcx, SCRIPT);
    assert!(context(&mut vcx).is_some(), "the panel stays over the typed text");
    assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new(), "still typed into");
    key(&mut vcx, KEEP);
    assert_eq!(changes(&controls, &mut vcx), [format!("0 note={note}a\nb\nc")]);
    assert_eq!(runs(&tab, &mut vcx), before, "nothing ran");
    assert!(context(&mut vcx).is_some(), "the panel is open");
    assert!(rows_have_keyboard(&tab, &mut vcx));
    assert_eq!(grid(&tab, &mut vcx).read_with(&vcx, |t, _| t.selected_cell()), Some((0, 3)));
}

#[gpui_kit::test]
fn the_keep_key_on_an_unchanged_value_makes_no_change(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    open(&controls, &mut vcx, 0, 3);
    key(&mut vcx, KEEP);
    assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new());
    assert!(rows_have_keyboard(&tab, &mut vcx));
}

/// ↵ types the value's own line end.
#[gpui_kit::test]
fn a_new_line_in_a_crlf_value_is_crlf(cx: &mut TestAppContext) {
    let (_tab, controls, mut vcx) = table_tab(cx, "a\r\nb".into(), false);
    open(&controls, &mut vcx, 0, 3);
    key(&mut vcx, "enter");
    type_in(&mut vcx, "c");
    key(&mut vcx, KEEP);
    assert_eq!(changes(&controls, &mut vcx), ["0 note=a\r\nb\r\nc"]);
}

/// A number too long for its cell has no lines: ↵ in the panel keeps it and
/// goes down, as in a cell.
#[gpui_kit::test]
fn enter_keeps_a_long_number_as_in_its_cell(cx: &mut TestAppContext) {
    let (_table, controls, mut vcx) = editing(cx);
    // `qty`, a whole number: typed in its cell first.
    open(&controls, &mut vcx, 2, 4);
    let digits = "7".repeat(90);
    type_in(&mut vcx, &digits);
    key(&mut vcx, "enter");
    open(&controls, &mut vcx, 2, 4);
    assert!(header_keys(&mut vcx).contains("keep"), "{}", header_keys(&mut vcx));
    assert!(!header_keys(&mut vcx).contains("new line"));
    type_in(&mut vcx, "1");
    key(&mut vcx, "enter");
    assert_eq!(changes(&controls, &mut vcx), [format!("2 qty={digits}1")]);
}

/// ⌘↵ in an open cell keeps the value, runs the table query and leaves the
/// keyboard on the cell.
#[gpui_kit::test]
fn the_keep_key_in_a_cell_runs_and_keeps_the_keyboard_on_it(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    open(&controls, &mut vcx, 1, 3);
    type_in(&mut vcx, "z");
    let before = runs(&tab, &mut vcx);
    key(&mut vcx, KEEP);
    assert_eq!(runs(&tab, &mut vcx), before + 1);
    assert_eq!(changes(&controls, &mut vcx).len(), 1, "kept");
    assert!(rows_have_keyboard(&tab, &mut vcx));
    assert_eq!(grid(&tab, &mut vcx).read_with(&vcx, |t, _| t.selected_cell()), Some((1, 3)));
}

/// A server that answers late: the run takes the rows away, the tab holds
/// the keyboard, and what is pressed meanwhile counts.
fn answer_late(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) {
    tab.update(vcx, |t, _| t.answer_late(Duration::from_millis(500)));
}

fn arrive(vcx: &mut VisualTestContext) {
    vcx.executor().advance_clock(Duration::from_millis(600));
    draw(vcx);
}

fn chosen(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> Option<(usize, usize)> {
    grid(tab, vcx).read_with(vcx, |t, _| t.selected_cell())
}

#[gpui_kit::test]
fn the_keyboard_and_the_cell_stay_over_a_run_that_takes_time(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    answer_late(&tab, &mut vcx);
    key(&mut vcx, KEEP);
    arrive(&mut vcx);
    assert!(rows_have_keyboard(&tab, &mut vcx));
    assert_eq!(chosen(&tab, &mut vcx), Some((1, 3)));
}

#[gpui_kit::test]
fn an_arrow_pressed_while_the_rows_load_moves_the_cell_once_they_are_here(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 0, 3);
    answer_late(&tab, &mut vcx);
    key(&mut vcx, KEEP);
    key(&mut vcx, "down");
    arrive(&mut vcx);
    assert!(rows_have_keyboard(&tab, &mut vcx));
    assert_eq!(chosen(&tab, &mut vcx), Some((1, 3)));
}

#[gpui_kit::test]
fn a_keyboard_put_elsewhere_while_the_rows_load_stays_there(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    answer_late(&tab, &mut vcx);
    key(&mut vcx, KEEP);
    let elsewhere = vcx.update(|window, cx| {
        let other = cx.focus_handle();
        other.focus(window, cx);
        other
    });
    arrive(&mut vcx);
    assert!(!rows_have_keyboard(&tab, &mut vcx));
    assert!(vcx.update(|window, _| elsewhere.is_focused(window)));
}

#[gpui_kit::test]
fn the_keep_key_in_a_cell_keeps_the_keyboard_over_a_run_that_takes_time(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    open(&controls, &mut vcx, 1, 3);
    type_in(&mut vcx, "z");
    answer_late(&tab, &mut vcx);
    key(&mut vcx, KEEP);
    arrive(&mut vcx);
    assert!(rows_have_keyboard(&tab, &mut vcx));
    assert_eq!(chosen(&tab, &mut vcx), Some((1, 3)));
}

/// The run that waited for a free connection is given up: nothing is held,
/// and the next arrow moves in the rows.
#[gpui_kit::test]
fn a_wait_given_up_gives_the_keyboard_back_to_the_rows(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 0, 3);
    tab.update_in(&mut vcx, |t, window, cx| {
        let id = t.connection(cx).expect("the tab's connection");
        t.hold_rows_keyboard(window, cx);
        t.simulate_waiting(id, None, cx);
    });
    draw(&mut vcx);
    key(&mut vcx, "escape");
    assert!(rows_have_keyboard(&tab, &mut vcx));
    key(&mut vcx, "down");
    assert_eq!(chosen(&tab, &mut vcx), Some((1, 3)));
}

const FIND: &str = if cfg!(target_os = "macos") { "cmd-f" } else { "ctrl-f" };

fn found_words(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> String {
    let controls = tab.read_with(vcx, |t, _| t.results_controls().clone());
    controls.read_with(vcx, |c, cx| c.find_bar().read(cx).query(cx))
}

/// ⌘F while the rows load opens Find, which has the keyboard and keeps it:
/// what is typed goes there, and no cell changes.
#[gpui_kit::test]
fn find_opens_while_the_rows_load_and_no_cell_is_typed_into(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    answer_late(&tab, &mut vcx);
    key(&mut vcx, KEEP);
    key(&mut vcx, FIND);
    key(&mut vcx, "1");
    key(&mut vcx, "2");
    arrive(&mut vcx);
    key(&mut vcx, "3");
    key(&mut vcx, "enter");
    assert_eq!(found_words(&tab, &mut vcx), "123");
    assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new());
    assert!(!grid(&tab, &mut vcx).read_with(&vcx, |t, _| t.delegate().is_typing()));
}

/// Letters typed while the rows weren't there don't run on into a cell.
#[gpui_kit::test]
fn letters_typed_while_the_rows_load_never_open_a_cell(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    answer_late(&tab, &mut vcx);
    key(&mut vcx, KEEP);
    key(&mut vcx, "1");
    arrive(&mut vcx);
    assert!(rows_have_keyboard(&tab, &mut vcx));
    key(&mut vcx, "3");
    assert!(!grid(&tab, &mut vcx).read_with(&vcx, |t, _| t.delegate().is_typing()));
    assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new());
    // A key that is no letter, pressed now, is meant; so are letters after it.
    key(&mut vcx, "up");
    key(&mut vcx, "3");
    assert!(grid(&tab, &mut vcx).read_with(&vcx, |t, _| t.delegate().is_typing()));
}

/// The new grid has the keyboard before the chosen cell's row is in it: a
/// letter typed then is blind too.
#[gpui_kit::test]
fn letters_typed_before_the_chosen_row_arrives_never_open_a_cell(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    tab.update(&mut vcx, |t, _| t.answer_rows_late(Duration::from_millis(500)));
    key(&mut vcx, KEEP);
    assert!(rows_have_keyboard(&tab, &mut vcx));
    assert_eq!(chosen(&tab, &mut vcx), None, "its row isn't here");
    key(&mut vcx, "1");
    arrive(&mut vcx);
    assert_eq!(chosen(&tab, &mut vcx), Some((1, 3)));
    key(&mut vcx, "2");
    assert!(!typing_now(&tab, &mut vcx));
    assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new());
}

/// ↵, F2 or Space among blind letters is part of the typing: it neither opens
/// the cell nor ends it.
#[gpui_kit::test]
fn enter_among_blind_letters_opens_no_cell(cx: &mut TestAppContext) {
    for among in ["enter", "f2", "space", "backspace"] {
        let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
        let table = grid(&tab, &mut vcx);
        choose(&table, &mut vcx, 1, 3);
        answer_late(&tab, &mut vcx);
        key(&mut vcx, KEEP);
        key(&mut vcx, "1");
        key(&mut vcx, "2");
        arrive(&mut vcx);
        key(&mut vcx, among);
        key(&mut vcx, "3");
        key(&mut vcx, "4");
        assert!(!typing_now(&tab, &mut vcx), "{among}");
        assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new(), "{among}");
        key(&mut vcx, "up");
        key(&mut vcx, "enter");
        assert!(typing_now(&tab, &mut vcx), "{among}: ↵ is meant after an arrow");
    }
}

/// Taking blind typing back (⌘⌫, ⌘Z) touches no row.
#[gpui_kit::test]
fn taking_blind_typing_back_changes_nothing(cx: &mut TestAppContext) {
    let mac = cfg!(target_os = "macos");
    for back in [if mac { "cmd-backspace" } else { "ctrl-backspace" }, if mac { "cmd-z" } else { "ctrl-z" }] {
        let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
        let table = grid(&tab, &mut vcx);
        choose(&table, &mut vcx, 1, 3);
        answer_late(&tab, &mut vcx);
        key(&mut vcx, KEEP);
        key(&mut vcx, "1");
        key(&mut vcx, "2");
        arrive(&mut vcx);
        key(&mut vcx, back);
        assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new(), "{back}");
    }
}

/// A run cancelled with its new grid already drawn: the next one takes the
/// keyboard and chooses the same cell again.
#[gpui_kit::test]
fn the_run_after_a_cancelled_one_keeps_the_keyboard_and_the_cell(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 0, 3);
    tab.update(&mut vcx, |t, _| t.answer_rows_late(Duration::from_millis(500)));
    key(&mut vcx, KEEP);
    assert!(rows_have_keyboard(&tab, &mut vcx), "the empty grid");
    // Esc on a run the server has begun (a simulated run has no canceller).
    tab.update_in(&mut vcx, |t, window, cx| t.cancel_late(window, cx));
    draw(&mut vcx);
    arrive(&mut vcx);
    key(&mut vcx, KEEP);
    arrive(&mut vcx);
    assert!(rows_have_keyboard(&tab, &mut vcx));
    assert_eq!(chosen(&tab, &mut vcx), Some((0, 3)));
    key(&mut vcx, "down");
    assert_eq!(chosen(&tab, &mut vcx), Some((1, 3)));
}

/// After a cancelled run the keyboard is in Activity: the next run leaves it.
#[gpui_kit::test]
fn a_run_leaves_the_keyboard_in_activity(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 0, 3);
    tab.update(&mut vcx, |t, _| t.answer_rows_late(Duration::from_millis(500)));
    key(&mut vcx, KEEP);
    tab.update_in(&mut vcx, |t, window, cx| t.cancel_late(window, cx));
    draw(&mut vcx);
    arrive(&mut vcx);
    tab.update_in(&mut vcx, |t, window, cx| t.show_activity(window, cx));
    draw(&mut vcx);
    let list = vcx.update(|window, cx| window.focused(cx).expect("Activity's list"));
    run_again(&tab, &mut vcx);
    arrive(&mut vcx);
    assert!(vcx.update(|window, _| list.is_focused(window)));
}

/// A run that waited for a connection comes through its start again with the
/// person in another tab: the rows still take the keyboard and the cell.
#[gpui_kit::test]
fn a_run_started_again_while_away_keeps_the_keyboard_and_the_cell(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    answer_late(&tab, &mut vcx);
    key(&mut vcx, KEEP);
    let was = vcx.update(|window, cx| window.focused(cx).expect("the tab's"));
    // Kept: a handle let go at once leaves the window with no focus at all.
    let elsewhere = vcx.update(|_, cx| cx.focus_handle());
    vcx.update(|window, cx| elsewhere.focus(window, cx));
    draw(&mut vcx);
    run_again(&tab, &mut vcx);
    arrive(&mut vcx);
    vcx.update(|window, cx| was.focus(window, cx));
    draw(&mut vcx);
    assert!(rows_have_keyboard(&tab, &mut vcx));
    assert_eq!(chosen(&tab, &mut vcx), Some((1, 3)));
}

/// ⌘J to Activity and back gives the keyboard back to the rows that had it,
/// and not to rows that didn't.
#[gpui_kit::test]
fn activity_and_back_returns_the_keyboard_to_the_rows(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 0, 3);
    let toggle = |vcx: &mut VisualTestContext| {
        tab.update_in(vcx, |t, window, cx| t.toggle_activity(window, cx));
        draw(vcx);
    };
    toggle(&mut vcx);
    toggle(&mut vcx);
    assert!(rows_have_keyboard(&tab, &mut vcx));
    key(&mut vcx, "down");
    assert_eq!(chosen(&tab, &mut vcx), Some((1, 3)));
    tab.update_in(&mut vcx, |t, window, cx| gpui_kit::Focusable::focus_handle(t, cx).focus(window, cx));
    draw(&mut vcx);
    toggle(&mut vcx);
    toggle(&mut vcx);
    assert!(!rows_have_keyboard(&tab, &mut vcx), "the keyboard was on the tab");
}

/// With no cell chosen, an arrow starts again where the last one was.
#[gpui_kit::test]
fn an_arrow_after_escape_chooses_the_last_cell_again(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    for arrow in ["down", "up", "left", "right"] {
        choose(&table, &mut vcx, 1, 3);
        key(&mut vcx, "escape");
        assert_eq!(chosen(&tab, &mut vcx), None);
        key(&mut vcx, arrow);
        assert_eq!(chosen(&tab, &mut vcx), Some((1, 3)), "{arrow}");
    }
}

/// The rows arrive while the keyboard is outside the tab (the palette,
/// another tab): back in the tab, it goes on into them.
#[gpui_kit::test]
fn rows_that_arrive_while_the_keyboard_is_away_take_it_when_it_is_back(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 0, 3);
    answer_late(&tab, &mut vcx);
    key(&mut vcx, KEEP);
    let was = vcx.update(|window, cx| window.focused(cx).expect("the tab's"));
    vcx.update(|window, cx| cx.focus_handle().focus(window, cx));
    arrive(&mut vcx);
    assert!(!rows_have_keyboard(&tab, &mut vcx));
    vcx.update(|window, cx| was.focus(window, cx));
    draw(&mut vcx);
    assert!(rows_have_keyboard(&tab, &mut vcx));
    key(&mut vcx, "down");
    assert_eq!(chosen(&tab, &mut vcx), Some((1, 3)));
}

/// A run that brings no rows (it failed, or was stopped): the next rows take
/// the keyboard.
#[gpui_kit::test]
fn the_rows_after_a_run_that_brought_none_take_the_keyboard(cx: &mut TestAppContext) {
    let server = Rc::new(RefCell::new("n".repeat(100)));
    let (tab, _controls, mut vcx) = table_tab_moving(cx, server.clone(), false, Default::default());
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    server.borrow_mut().clear();
    key(&mut vcx, KEEP);
    *server.borrow_mut() = "n".repeat(100);
    run_again(&tab, &mut vcx);
    assert!(rows_have_keyboard(&tab, &mut vcx));
    assert_eq!(chosen(&tab, &mut vcx), Some((1, 3)));
}

/// Presses `keys` and leaves them down: pressed again without coming up,
/// they are the held key's repeats.
fn hold(vcx: &mut VisualTestContext, keys: &str) {
    vcx.simulate_keystrokes(keys);
    draw(vcx);
}

fn typing_now(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> bool {
    grid(tab, vcx).read_with(vcx, |t, _| t.delegate().is_typing())
}

/// ↵ and ⌘⇧N held since the rows were loading never act on them; pressed
/// anew they do.
#[gpui_kit::test]
fn a_key_held_since_the_load_never_acts_on_the_rows(cx: &mut TestAppContext) {
    let null = if cfg!(target_os = "macos") { "cmd-shift-n" } else { "ctrl-shift-n" };
    for held in ["enter", "f2", null] {
        let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
        let table = grid(&tab, &mut vcx);
        choose(&table, &mut vcx, 1, 3);
        answer_late(&tab, &mut vcx);
        key(&mut vcx, KEEP);
        hold(&mut vcx, held);
        arrive(&mut vcx);
        hold(&mut vcx, held);
        assert!(!typing_now(&tab, &mut vcx), "{held}: a repeat");
        assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new(), "{held}");
        release(&mut vcx, held);
        key(&mut vcx, held);
        let acted = typing_now(&tab, &mut vcx) || !changes(&controls, &mut vcx).is_empty();
        assert!(acted, "{held}: a press");
    }
}

/// ⌘↵ held a moment too long in the panel keeps once and runs nothing.
#[gpui_kit::test]
fn the_keep_key_held_in_the_panel_runs_nothing(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    open(&controls, &mut vcx, 0, 3);
    type_in(&mut vcx, "z");
    let before = runs(&tab, &mut vcx);
    hold(&mut vcx, KEEP);
    hold(&mut vcx, KEEP);
    hold(&mut vcx, KEEP);
    assert_eq!(changes(&controls, &mut vcx).len(), 1, "kept");
    assert_eq!(runs(&tab, &mut vcx), before, "nothing ran");
    release(&mut vcx, KEEP);
    key(&mut vcx, KEEP);
    assert_eq!(runs(&tab, &mut vcx), before + 1, "pressed anew");
}

/// macOS sends no key-up while ⌘ is held: ⌘↵ pressed twice runs twice all
/// the same, and marks no plain ↵.
#[gpui_kit::test]
fn the_run_key_acts_every_time_with_no_key_up(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    let before = runs(&tab, &mut vcx);
    hold(&mut vcx, KEEP);
    hold(&mut vcx, KEEP);
    assert_eq!(runs(&tab, &mut vcx), before + 2);
    key(&mut vcx, "enter");
    assert!(typing_now(&tab, &mut vcx), "a plain ↵ acts");
}

/// A key held with ⌘ is released when ⌘ comes up, as macOS tells it.
#[gpui_kit::test]
fn command_coming_up_releases_a_key_held_with_it(cx: &mut TestAppContext) {
    let null = if cfg!(target_os = "macos") { "cmd-shift-n" } else { "ctrl-shift-n" };
    let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    answer_late(&tab, &mut vcx);
    key(&mut vcx, KEEP);
    hold(&mut vcx, null);
    arrive(&mut vcx);
    // ⌘ (Ctrl) comes up with no key-up for the N.
    vcx.simulate_modifiers_change(gpui_kit::Modifiers::default());
    hold(&mut vcx, null);
    assert_eq!(changes(&controls, &mut vcx).len(), 1, "a press");
}

/// A letter's repeat never types over a chosen cell.
#[gpui_kit::test]
fn a_repeating_letter_never_types_over_a_cell(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    let keystroke = gpui_kit::Keystroke::parse("q").expect("a key").with_simulated_ime();
    vcx.simulate_event(gpui_kit::KeyDownEvent { keystroke, is_held: true, prefer_character_input: false });
    draw(&mut vcx);
    assert!(!typing_now(&tab, &mut vcx));
    assert_eq!(changes(&controls, &mut vcx), Vec::<String>::new());
}

/// A table tab answers the key too, edited or not.
#[gpui_kit::test]
fn shift_enter_opens_and_closes_the_panel_in_a_table_tab(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), true);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 0, 2);
    key(&mut vcx, "shift-enter");
    assert_eq!(context(&mut vcx).as_deref(), Some("text · 100 characters"));
    key(&mut vcx, "shift-enter");
    assert_eq!(context(&mut vcx), None);
}

#[gpui_kit::test]
fn the_panel_stays_over_a_rerun_on_the_same_row(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), false);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    key(&mut vcx, "shift-enter");
    assert_eq!(context(&mut vcx).as_deref(), Some("text · 3 characters"));
    run_again(&tab, &mut vcx);
    assert_eq!(context(&mut vcx).as_deref(), Some("text · 3 characters"));
    let table = grid(&tab, &mut vcx);
    assert_eq!(table.read_with(&vcx, |t, _| t.selected_cell()), Some((1, 3)));
}

#[gpui_kit::test]
fn a_read_only_table_says_so_under_the_value(cx: &mut TestAppContext) {
    let (tab, _controls, mut vcx) = table_tab(cx, "n".repeat(100), true);
    let table = grid(&tab, &mut vcx);
    // No ticks without edit mode: note is table column 2.
    choose(&table, &mut vcx, 0, 2);
    key(&mut vcx, "shift-enter");
    let note = vcx.update(|window, cx| {
        window.render_frame(cx);
        let said = window.find("whole-value-value-note");
        said.label().or_else(|| said.value()).unwrap_or_default().to_string()
    });
    assert!(note.contains("read-only"), "{note}");
}

/// The row chosen is gone from the new result (its key is another now): the
/// panel stays and no other row is taken for it.
#[gpui_kit::test]
fn a_rerun_without_the_row_chooses_nothing(cx: &mut TestAppContext) {
    let moved = Rc::new(Cell::new(false));
    let (tab, _controls, mut vcx) = table_tab_moving(cx, Rc::new(RefCell::new("n".repeat(100))), false, moved.clone());
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 1, 3);
    key(&mut vcx, "shift-enter");
    assert_eq!(context(&mut vcx).as_deref(), Some("text · 3 characters"));
    moved.set(true);
    run_again(&tab, &mut vcx);
    let table = grid(&tab, &mut vcx);
    assert_eq!(table.read_with(&vcx, |t, _| t.selected_cell()), None);
    assert!(table.read_with(&vcx, |t, _| t.delegate().whole_open()), "still open");
    assert_eq!(read(&table, &mut vcx), "");
}

#[gpui_kit::test]
fn all_of_a_cut_value_selected_and_copied_is_the_whole_value(cx: &mut TestAppContext) {
    let long = format!("{}END", "a".repeat(262_144));
    let (tab, _controls, mut vcx) = table_tab(cx, long.clone(), true);
    let table = grid(&tab, &mut vcx);
    choose(&table, &mut vcx, 0, 2);
    key(&mut vcx, "shift-enter");
    assert!(!read(&table, &mut vcx).ends_with("END"), "only its start is shown");
    // ↵ puts the keyboard into the value.
    key(&mut vcx, "enter");
    let secondary = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    key(&mut vcx, &format!("{secondary}-a"));
    key(&mut vcx, &format!("{secondary}-c"));
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied, Some(long));
}

/// A double click on a pinned column leaves the others scrolled where they
/// are.
#[gpui_kit::test]
fn a_double_click_on_a_pinned_column_keeps_the_others_in_place(cx: &mut TestAppContext) {
    let (table, controls, mut vcx) = editing(cx);
    draw(&mut vcx);
    // `qty`, the third column of the result.
    table.update(&mut vcx, |t, cx| ResultsGrid::change_pins(t, cx, |g| g.toggle_pin(2)));
    draw(&mut vcx);
    table.update(&mut vcx, |t, cx| t.scroll_to_col(5, cx));
    draw(&mut vcx);
    let offset = |vcx: &mut VisualTestContext| table.read_with(vcx, |t, _| t.horizontal_scroll_handle.offset().x);
    let before = offset(&mut vcx);
    assert!(before < px(0.), "scrolled: {before:?}");
    // Pinned, it is the first after the row numbers and ticks.
    open(&controls, &mut vcx, 2, 2);
    assert!(table.read_with(&vcx, |t, _| t.delegate().is_typing()));
    assert_eq!(offset(&mut vcx), before);
}

/// A value typed in the panel doesn't close when its row scrolls away.
#[gpui_kit::test]
fn scrolling_leaves_the_panel_typing(cx: &mut TestAppContext) {
    let (table, controls, mut vcx) = editing(cx);
    open(&controls, &mut vcx, 0, 3);
    type_in(&mut vcx, "z");
    table.update(&mut vcx, |t, cx| t.scroll_to_row(50, cx));
    draw(&mut vcx);
    assert!(table.read_with(&vcx, |t, _| t.delegate().is_typing()));
}
