//! Headless tests of the panel with a cell's whole value (board
//! `whole-value`): opening and closing it, following the cell, reading, and
//! typing a long value there.
//!
//! Not here: typing into a cell itself (`long_cell_tests`, `edit_tests`), the
//! panel's and the value's look (`jnana_ui::system`).

use gpui_kit::component::table::TableState;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use jnana_db::Engine;

use super::QueryTab;
use super::long_cell_tests::{changes, draw, editing, key, open, type_in};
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
        window.try_find("whole-value-context").and_then(|e| e.label().map(str::to_string))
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
