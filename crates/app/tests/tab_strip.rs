//! Headless UI tests of the tab row's widths: the strip of tabs stops where
//! the bar's end begins (at narrow and wide windows, with 1, 5 and 30 tabs),
//! a name is shortened only when the row does not fit, the tab in front is
//! never shortened, terminal names are stable, and the "+" shows its label.
//!
//! Run: `cargo test -p jnana --test app tab_strip::`.

use std::time::Duration;

use crate::common::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{TestAppContext, px, size};

/// Draws a few frames: the strip's room follows last frame's layout.
fn settle(ui: &Ui, cx: &mut TestAppContext) {
    for _ in 0..6 {
        ui.look(cx, |_, _| ());
        cx.run_until_parked();
    }
}

fn resize(ui: &Ui, cx: &mut TestAppContext, width: f32) {
    cx.simulate_window_resize(ui.window, size(px(width), px(900.)));
    settle(ui, cx);
}

/// Opens `n` table tabs with names long enough to need room.
fn open_tables(ui: &Ui, cx: &mut TestAppContext, n: usize) {
    for i in 0..n {
        ui.open_table(cx, "public", &format!("a_table_with_a_long_name_{i:02}"));
    }
    settle(ui, cx);
}

fn labels(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    ui.workspace.read_with(cx, |ws, _| ws.tab_labels_shown().into_iter().map(|(_, l)| l).collect())
}

fn titles(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    let tabs = ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs());
    tabs.iter().map(|t| t.read_with(cx, |t, _| t.title().to_string())).collect()
}

fn assert_strip_ends_before_the_bar_end(ui: &Ui, cx: &mut TestAppContext, what: &str) {
    ui.look(cx, |window, _| {
        let strip = window.find("tab-strip").bounds();
        let end = window.find("bar-end").bounds();
        assert!(strip.right() <= end.left(), "{what}: the strip {strip:?} ends before the bar's end {end:?}");
        // What the strip holds stays inside it too: the "+ ▾" at the tab
        // bar's end sit left of the bar's end (a tab bar that kept its
        // whole width pushed them past it).
        let (plus, more) = (window.find("new-tab").bounds(), window.find("new-tab-menu").bounds());
        assert!(plus.right() <= end.left() && more.right() <= end.left(), "{what}: + {plus:?} and ▾ {more:?} end before the bar's end {end:?}");
    });
}

#[gpui_kit::test]
fn the_strip_never_reaches_under_the_bars_end(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    for count in [1usize, 5, 30] {
        let have = ui.tabs(cx).len();
        if count > have {
            open_tables(&ui, cx, count - have);
        }
        for width in [520., 900., 1440.] {
            resize(&ui, cx, width);
            assert_strip_ends_before_the_bar_end(&ui, cx, &format!("{count} tabs at {width}px"));
        }
    }
}

#[gpui_kit::test]
fn names_shorten_only_when_the_row_does_not_fit(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    resize(&ui, cx, 1440.);
    open_tables(&ui, cx, 3);
    let titles: Vec<String> = ui.tabs(cx).iter().map(|t| ui.title(cx, t)).collect();
    let shown = labels(&ui, cx);
    for title in titles.iter().filter(|t| t.contains("a_table_with")) {
        assert!(shown.contains(title), "{title:?} is whole while the row fits: {shown:?}");
    }
    // Thirty of them do not fit: the front tab (the last opened) stays whole.
    open_tables(&ui, cx, 27);
    let front_tab = ui.front(cx);
    let front = ui.title(cx, &front_tab);
    let shown = labels(&ui, cx);
    assert!(shown.contains(&front), "the front tab's name is whole: {front:?} in {shown:?}");
    assert!(shown.iter().any(|l| l.contains('…')), "the others are shortened: {shown:?}");
}

#[gpui_kit::test]
fn a_terminal_keeps_its_name_when_another_closes(cx: &mut TestAppContext) {
    let ui = boot(cx);
    for _ in 0..5 {
        ui.press(cx, "ctrl-`");
    }
    assert_eq!(titles(&ui, cx), ["Terminal", "Terminal 2", "Terminal 3", "Terminal 4", "Terminal 5"]);
    let fourth = ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs())[3].clone();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_terminal(&fourth, window, cx)));
    assert_eq!(titles(&ui, cx), ["Terminal", "Terminal 2", "Terminal 3", "Terminal 5"], "the fifth is still Terminal 5");
    ui.press(cx, "ctrl-`");
    assert_eq!(titles(&ui, cx).last().map(String::as_str), Some("Terminal 6"), "a new one goes past the highest");
}

#[gpui_kit::test]
fn the_plus_sits_right_after_the_last_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    resize(&ui, cx, 1440.);
    open_tables(&ui, cx, 3);
    let last = ui.front(cx);
    ui.look(cx, |window, _| {
        let close = window.find(("close-tab", last.entity_id().as_u64())).bounds();
        let plus = window.find("new-tab").bounds();
        let gap = plus.left() - close.right();
        // The open tab's close button is in its flow; back tabs reserve no
        // room for theirs, so nothing else lies between a last tab and "+".
        assert!(gap >= px(0.) && gap < px(12.), "the + follows the last tab's close button closely: {close:?}, {plus:?}");
        // The ▾ lies against the "+": its box starts no further right than
        // the "+"'s ends (the glyphs are then 4 px apart, not 8).
        let menu = window.find("new-tab-menu").bounds();
        assert!(menu.left() <= plus.right(), "the ▾ sits against the +: {plus:?}, {menu:?}");
        assert!(menu.left() >= plus.left() + plus.size.width / 2., "the ▾ does not cover the +: {plus:?}, {menu:?}");
    });
}

/// The count a hidden-tabs chip says ("3 more tabs to the right"), or None
/// when the side has no chip.
fn hidden_count(ui: &Ui, cx: &mut TestAppContext, side: &str) -> Option<usize> {
    ui.look(cx, |window, _| {
        shown(window, format!("hidden-tabs-{side}")).then(|| {
            let said = window.find(format!("hidden-tabs-{side}-body")).label().expect("a named chip").to_string();
            said.split_whitespace().next().and_then(|n| n.parse().ok()).expect("it starts with the count")
        })
    })
}

#[gpui_kit::test]
fn chips_count_the_tabs_out_of_view_and_a_click_scrolls_toward_them(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    resize(&ui, cx, 900.);
    // Few tabs fit: no chip on either side.
    open_tables(&ui, cx, 2);
    assert_eq!((hidden_count(&ui, cx, "left"), hidden_count(&ui, cx, "right")), (None, None), "nothing is hidden");
    // Many tabs, the last in front: the strip is at its end, so only the
    // left holds hidden tabs, and not all of them.
    open_tables(&ui, cx, 28);
    let all = ui.tabs(cx).len();
    let at_end = hidden_count(&ui, cx, "left").expect("tabs hidden on the left");
    assert_eq!(hidden_count(&ui, cx, "right"), None, "nothing hidden on the right at the end");
    assert!(at_end < all, "the count is of tabs, never more than there are ({at_end} of {all})");
    // One node carries the chip's name: no second node under the same id.
    ui.look(cx, |window, _| {
        assert_eq!(window.find_all("hidden-tabs-left-body").len(), 1, "one named node per chip");
        assert_eq!(window.find_all("hidden-tabs-left").len(), 1, "one chip node per chip");
    });
    // A click on the left chip scrolls one page toward the start.
    ui.click(cx, "hidden-tabs-left-body");
    settle(&ui, cx);
    let after = hidden_count(&ui, cx, "left");
    assert!(after.is_none_or(|n| n < at_end), "fewer hidden on the left after the click: {at_end} then {after:?}");
    let right = hidden_count(&ui, cx, "right").expect("the tabs it scrolled past are hidden on the right");
    assert!(right > 0 && right + after.unwrap_or(0) < all, "counts of the two sides stay below the tab count");
    // And back toward the end.
    ui.click(cx, "hidden-tabs-right-body");
    settle(&ui, cx);
    assert!(hidden_count(&ui, cx, "left").is_some_and(|n| n > after.unwrap_or(0)), "the right chip scrolls back toward the end");
}

/// Closes `tab` with its × button, hovering it first (the button shows on
/// hover), as the pointer does.
fn close_with_the_button(ui: &Ui, cx: &mut TestAppContext, tab: &gpui_kit::Entity<jnana_query::QueryTab>) {
    let title = ui.title(cx, tab);
    ui.hover_label(cx, &title);
    settle(ui, cx);
    ui.click(cx, ("close-tab", tab.entity_id().as_u64()));
    settle(ui, cx);
}

#[gpui_kit::test]
fn closing_a_back_tab_leaves_the_open_tab_open(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    resize(&ui, cx, 1440.);
    open_tables(&ui, cx, 3);
    let all = ui.tabs(cx);
    let (a, b, c) = (all[all.len() - 3].clone(), all[all.len() - 2].clone(), all[all.len() - 1].clone());
    // B is the open tab.
    let title_b = ui.title(cx, &b);
    ui.click_label(cx, &title_b);
    settle(&ui, cx);
    assert_eq!(ui.front(cx).entity_id(), b.entity_id(), "B is open");
    let before = ui.tabs(cx).len();
    close_with_the_button(&ui, cx, &c);
    assert_eq!(ui.tabs(cx).len(), before - 1, "C closed");
    assert_eq!(ui.front(cx).entity_id(), b.entity_id(), "closing C (after B) leaves B open");
    close_with_the_button(&ui, cx, &a);
    assert_eq!(ui.tabs(cx).len(), before - 2, "A closed");
    assert_eq!(ui.front(cx).entity_id(), b.entity_id(), "closing A (before B) leaves B open too");
}

#[gpui_kit::test]
fn no_button_on_the_top_bar_slides_its_label_out(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    open_tables(&ui, cx, 30);
    resize(&ui, cx, 900.);
    for id in ["toggle-sidebar", "navigate-back", "navigate-forward", "new-tab", "tab-list", "tab-more", "toggle-details", "preferences"] {
        let rest = ui.look(cx, |window, _| window.find(id).bounds());
        ui.act(cx, |window, cx| window.hover(id, cx));
        cx.executor().advance_clock(Duration::from_millis(400));
        settle(&ui, cx);
        let out = ui.look(cx, |window, _| window.find(id).bounds());
        assert_eq!(out.size.width, rest.size.width, "{id} keeps its size on hover: {rest:?} then {out:?}");
    }
    assert_strip_ends_before_the_bar_end(&ui, cx, "after the hovers");
}
