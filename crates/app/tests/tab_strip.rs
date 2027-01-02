//! Headless UI tests of the tab row's widths: the strip of tabs stops where
//! the bar's end begins (at narrow and wide windows, with 1, 5 and 30 tabs),
//! a name is shortened only when the row does not fit, the tab in front is
//! never shortened, terminal names are stable, and the "+" shows its label.
//!
//! Run: `cargo test -p jnana --test app tab_strip::`.

use std::time::Duration;

use crate::common::*;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{TestAppContext, px, size};
use jnana_db::{RunHandle, SessionId};
use jnana_ui::intent::{Intent, TabTarget};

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
        let end = window.find("title-bar-end").bounds();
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
        // With the panel open, from the window's narrowest (880) up.
        for width in [880., 1100., 1440.] {
            resize(&ui, cx, width);
            assert_strip_ends_before_the_bar_end(&ui, cx, &format!("{count} tabs at {width}px"));
        }
        ui.press(cx, "secondary-b");
        for width in [520., 900.] {
            resize(&ui, cx, width);
            assert_strip_ends_before_the_bar_end(&ui, cx, &format!("{count} tabs at {width}px, no panel"));
        }
        ui.press(cx, "secondary-b");
    }
}

/// Where the tabs start, and where the piece before them and the left
/// panel end.
fn edges(ui: &Ui, cx: &mut TestAppContext) -> (gpui_kit::Pixels, gpui_kit::Pixels, Option<gpui_kit::Pixels>) {
    ui.look(cx, |window, _| {
        let panel = shown(window, "connection-header").then(|| window.find("connection-header").bounds().right());
        (window.find("tab-strip").bounds().left(), window.find("title-bar-start").bounds().right(), panel)
    })
}

/// The tabs start right after the panel's border line, which stands on the
/// first pixel past the panel.
fn assert_tabs_start_at_the_line(ui: &Ui, cx: &mut TestAppContext, what: &str) -> gpui_kit::Pixels {
    let (tabs, start, panel) = edges(ui, cx);
    let panel = panel.expect("the panel is open");
    assert!((tabs - panel - px(1.)).abs() <= px(0.5), "{what}: the tabs at {tabs:?}, the panel ends at {panel:?}");
    assert!((start - tabs).abs() <= px(0.5), "{what}: nothing between the line {start:?} and the tabs {tabs:?}");
    tabs
}

#[gpui_kit::test]
fn the_tabs_start_at_the_panels_line_and_follow_it(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, VisualTestContext, point};

    let ui = boot(cx);
    ui.settle_connection(cx);
    resize(&ui, cx, 1440.);
    let open = assert_tabs_start_at_the_line(&ui, cx, "open");

    // Dragged wider: the tabs go with the line before the button is let go.
    let line = open - px(0.5);
    {
        let mut visual = VisualTestContext::from_window(ui.window, cx);
        visual.simulate_mouse_down(point(line, px(500.)), MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(point(line + px(20.), px(500.)), MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(point(line + px(60.), px(500.)), MouseButton::Left, Modifiers::default());
    }
    ui.look(cx, |_, _| ());
    let dragged = assert_tabs_start_at_the_line(&ui, cx, "dragged");
    assert!(dragged > open + px(30.), "{open:?} then {dragged:?}");
    {
        let mut visual = VisualTestContext::from_window(ui.window, cx);
        visual.simulate_mouse_up(point(line + px(60.), px(500.)), MouseButton::Left, Modifiers::default());
    }
    settle(&ui, cx);
    assert_tabs_start_at_the_line(&ui, cx, "let go");

    // Closed: the tabs follow the controls, as before.
    ui.press(cx, "secondary-b");
    settle(&ui, cx);
    let (tabs, start, panel) = edges(&ui, cx);
    assert_eq!(panel, None);
    assert!((start - tabs).abs() <= px(0.5) && tabs < open, "after the controls: {tabs:?}");
    ui.press(cx, "secondary-b");
    settle(&ui, cx);

    // Full screen: the line is the same; only the toggle moves, over the rail.
    ui.act(cx, |window, _| window.toggle_fullscreen());
    settle(&ui, cx);
    assert_tabs_start_at_the_line(&ui, cx, "full screen");
    ui.look(cx, |window, _| {
        let toggle = window.find("toggle-sidebar").bounds();
        let centre = toggle.left() + toggle.size.width / 2.;
        assert!((centre - jnana_ui::RAIL_WIDTH / 2.).abs() <= px(0.5), "on the rail's axis: {centre:?}");
    });
    // The state of the window is this test's own.
}

#[gpui_kit::test]
fn names_shorten_only_when_the_row_does_not_fit(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    resize(&ui, cx, 1700.);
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

#[gpui_kit::test]
fn the_plus_stands_at_the_same_height_with_no_tab_open(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    settle(&ui, cx);
    let plus = |cx: &mut TestAppContext| ui.look(cx, |window, _| (window.find("new-tab").bounds(), window.find("new-tab-menu").bounds()));
    let with_a_tab = plus(cx);
    ui.press(cx, "secondary-w");
    ui.confirm_close(cx);
    settle(&ui, cx);
    assert!(ui.tabs(cx).is_empty(), "no tab open");
    let without = plus(cx);
    assert_eq!((without.0.top(), without.1.top()), (with_a_tab.0.top(), with_a_tab.1.top()), "{with_a_tab:?} then {without:?}");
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
    resize(&ui, cx, 1100.);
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
    // A table tab is named with its schema.
    let title = format!("{} in public", ui.title(cx, tab));
    ui.hover_label(cx, &title);
    settle(ui, cx);
    ui.click(cx, ("close-tab", tab.entity_id().as_u64()));
    settle(ui, cx);
}

/// A back tab's × is out of sight until hovered, and still takes a press with
/// no pointer having come first, as a screen reader sends it.
#[gpui_kit::test]
fn a_back_tabs_close_takes_a_press_while_out_of_sight(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    resize(&ui, cx, 1440.);
    open_tables(&ui, cx, 2);
    let all = ui.tabs(cx);
    let (back, count) = (all[all.len() - 2].entity_id().as_u64(), all.len());
    let at = ui.look(cx, |w, _| w.find(("close-tab", back)).bounds().center());
    ui.act(cx, move |window, cx| {
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    });
    settle(&ui, cx);
    assert_eq!(ui.tabs(cx).len(), count - 1);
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
    ui.click_label(cx, &format!("{title_b} in public"));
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
    for id in ["toggle-sidebar", "navigate-back", "navigate-forward", "new-tab", "tab-list", "toggle-details", "preferences"] {
        let rest = ui.look(cx, |window, _| window.find(id).bounds());
        ui.act(cx, |window, cx| window.hover(id, cx));
        cx.executor().advance_clock(Duration::from_millis(400));
        settle(&ui, cx);
        let out = ui.look(cx, |window, _| window.find(id).bounds());
        assert_eq!(out.size.width, rest.size.width, "{id} keeps its size on hover: {rest:?} then {out:?}");
    }
    assert_strip_ends_before_the_bar_end(&ui, cx, "after the hovers");
}

/// The drawn boxes of every element with `id`.
fn all(ui: &Ui, cx: &mut TestAppContext, id: &'static str) -> Vec<gpui_kit::Bounds<gpui_kit::Pixels>> {
    ui.look(cx, |w, _| w.find_all(id).into_iter().map(|e| e.bounds()).collect())
}

/// The box of the tab named `label`.
fn tab_bounds(ui: &Ui, cx: &mut TestAppContext, label: &str) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    ui.look(cx, |w, _| visible_label(w, label).bounds())
}

/// The tab list stands after Forward and before the tabs: over the panel's
/// Refresh while the panel is open.
#[gpui_kit::test]
fn the_tab_list_stands_over_the_panels_refresh(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    // Refresh is offered once connected.
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(profile().id, cx)));
    cx.run_until_parked();
    for width in [880., 1100., 1440.] {
        resize(&ui, cx, width);
        ui.look(cx, |w, _| {
            let list = w.find("tab-list").bounds();
            let refresh = w.find("sidebar-refresh").bounds();
            let forward = w.find("navigate-forward").bounds();
            assert!((list.center().x - refresh.center().x).abs() <= px(0.5), "{width}: {list:?} over {refresh:?}");
            assert!(forward.right() <= list.left() && list.right() <= w.find("tab-strip").bounds().left(), "{width}: {forward:?}, {list:?}");
        });
    }
    // The panel closed: after Forward, before the tabs.
    ui.press(cx, "secondary-b");
    settle(&ui, cx);
    ui.look(cx, |w, _| {
        let list = w.find("tab-list").bounds();
        let forward = w.find("navigate-forward").bounds();
        let tabs = w.find("tab-strip").bounds();
        assert!(forward.right() <= list.left() && list.right() <= tabs.left(), "{forward:?}, {list:?}, {tabs:?}");
    });
    ui.press(cx, "secondary-b");
}

#[gpui_kit::test]
fn with_no_connection_there_is_no_tab_list(cx: &mut TestAppContext) {
    let ui = boot_bare(cx, true);
    ui.look(cx, |w, _| assert!(!shown(w, "tab-list")));
}

#[gpui_kit::test]
fn the_hidden_tabs_chip_never_touches_the_tab_list(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    open_tables(&ui, cx, 30);
    let apart = |ui: &Ui, cx: &mut TestAppContext, what: &str| {
        settle(ui, cx);
        ui.look(cx, |w, _| {
            let list = w.find("tab-list").bounds();
            let chip = w.find("hidden-tabs-left").bounds();
            assert!(chip.left() - list.right() >= px(4.), "{what}: the button {list:?} and the chip {chip:?}");
        });
    };
    resize(&ui, cx, 880.);
    apart(&ui, cx, "panel open");
    ui.press(cx, "secondary-b");
    resize(&ui, cx, 520.);
    apart(&ui, cx, "panel closed");
    ui.press(cx, "secondary-b");
}

/// Every kind's tab menu has "Close tabs to the right", which closes what
/// stands after it and nothing else; on the last tab it does nothing.
#[gpui_kit::test]
fn close_tabs_to_the_right_from_each_kind_of_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    resize(&ui, cx, 1440.);
    let id = profile().id;
    let handle = |ui: &Ui, cx: &mut TestAppContext, intent: Intent| {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx)));
    };
    handle(&ui, cx, Intent::OpenSchema { connection: id, schema: "public".into(), name: "orders".into() });
    handle(&ui, cx, Intent::EditSchema { connection: id, schema: "public".into(), name: "items".into(), column: None });
    ui.press(cx, "ctrl-`");
    ui.open_table(cx, "public", "customers");
    ui.settle_connection(cx);
    ui.press(cx, "secondary-t");
    settle(&ui, cx);
    let bar = |ui: &Ui, cx: &mut TestAppContext| ui.workspace.read_with(cx, |ws, _| ws.bar_order_ids());
    let all = bar(&ui, cx);
    // Query, schema, Edit schema, terminal, table, query.
    assert_eq!(all.len(), 6, "{all:?}");
    let close_right = |ui: &Ui, cx: &mut TestAppContext, tab: gpui_kit::EntityId| {
        ui.click(cx, gpui_kit::ElementId::from(("tab-menu", tab.as_u64())));
        ui.click_label(cx, "Close tabs to the right");
        settle(ui, cx);
    };
    close_right(&ui, cx, all[5]);
    assert_eq!(bar(&ui, cx), all, "nothing right of the last tab");
    ui.press(cx, "escape");
    for ix in (0..5).rev() {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(jnana::ShellCommand::PrevQueryTab, window, cx)));
        settle(&ui, cx);
        close_right(&ui, cx, all[ix]);
        assert_eq!(bar(&ui, cx), all[..=ix], "right of tab {ix}");
    }
}

/// The tab in front stays, a terminal or a schema tab as much as a query
/// tab, and every other kind closes, the query tab behind it too.
#[gpui_kit::test]
fn close_other_tabs_keeps_the_tab_in_front_whatever_its_kind(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    let handle = |ui: &Ui, cx: &mut TestAppContext, intent: Intent| {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx)));
    };
    let command = |ui: &Ui, cx: &mut TestAppContext, command: jnana::ShellCommand| {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(command, window, cx)));
        settle(ui, cx);
    };
    let bar = |ui: &Ui, cx: &mut TestAppContext| ui.workspace.read_with(cx, |ws, _| ws.bar_order_ids());

    // Query, schema, terminal, table; back to the terminal.
    handle(&ui, cx, Intent::OpenSchema { connection: id, schema: "public".into(), name: "orders".into() });
    ui.press(cx, "ctrl-`");
    ui.open_table(cx, "public", "customers");
    ui.settle_connection(cx);
    let before = bar(&ui, cx);
    assert_eq!(before.len(), 4, "{before:?}");
    command(&ui, cx, jnana::ShellCommand::PrevQueryTab);
    command(&ui, cx, jnana::ShellCommand::CloseOtherTabs);
    assert_eq!(bar(&ui, cx), vec![before[2]], "the terminal alone");

    // From a schema tab, through its own menu.
    ui.press(cx, "secondary-t");
    handle(&ui, cx, Intent::OpenSchema { connection: id, schema: "public".into(), name: "items".into() });
    settle(&ui, cx);
    let before = bar(&ui, cx);
    let schema = *before.last().expect("the schema tab");
    ui.click(cx, gpui_kit::ElementId::from(("tab-menu", schema.as_u64())));
    ui.click_label(cx, "Close other tabs");
    settle(&ui, cx);
    assert_eq!(bar(&ui, cx), vec![schema], "the schema tab alone");
}

/// Under the pointer, the ✕ of a tab behind covers no title and no state
/// mark, whatever the tab's kind, and the tab is as wide as before.
#[gpui_kit::test]
fn the_close_button_of_a_tab_behind_covers_no_title_and_moves_nothing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    resize(&ui, cx, 1440.);
    let id = profile().id;
    let first = ui.front(cx);
    let handle =|ui: &Ui, cx: &mut TestAppContext, intent: Intent| {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx)));
    };
    ui.press(cx, "secondary-t");
    let query = ui.front(cx);
    ui.press(cx, "secondary-t");
    let running = ui.front(cx);
    let (run, _probe) = RunHandle::for_test(SessionId::FIRST);
    ui.act(cx, |_, cx| running.update(cx, |t, cx| t.simulate_running(run, false, cx)));
    let table = ui.open_table(cx, "public", "customers");
    ui.settle_connection(cx);
    handle(&ui, cx, Intent::OpenSchema { connection: id, schema: "public".into(), name: "orders".into() });
    handle(&ui, cx, Intent::EditSchema { connection: id, schema: "public".into(), name: "items".into(), column: None });
    ui.press(cx, "ctrl-`");
    handle(&ui, cx, Intent::GoToTab(TabTarget::Tab(first.entity_id())));
    settle(&ui, cx);

    let (terminal, schema, edit) = ui.workspace.read_with(cx, |ws, cx| {
        let terminal = ws.terminal_tabs()[0].clone();
        let schema = ws.schema_tabs()[0].clone();
        let edit = ws.edit_tabs()[0].clone();
        (
            (terminal.entity_id(), terminal.read(cx).title().to_string()),
            (schema.entity_id(), schema.read(cx).full_title().to_string()),
            (edit.entity_id(), edit.read(cx).full_title().to_string()),
        )
    });
    let tabs = [
        ("close-tab", query.entity_id(), ui.title(cx, &query)),
        ("close-tab", running.entity_id(), ui.title(cx, &running)),
        ("close-tab", table.entity_id(), format!("{} in public", ui.title(cx, &table))),
        ("close-terminal", terminal.0, terminal.1),
        ("close-schema", schema.0, schema.1),
        ("close-edit", edit.0, edit.1),
    ];
    assert!(!all(&ui, cx, "tab-mark").is_empty(), "the running tab has its mark");
    for (close, tab, label) in tabs {
        let rest = tab_bounds(&ui, cx, &label);
        ui.hover_label(cx, &label);
        settle(&ui, cx);
        let hovered = tab_bounds(&ui, cx, &label);
        assert_eq!(hovered, rest, "{label}: hovering moves and grows nothing");
        let button = ui.look(cx, |w, _| w.find((close, tab.as_u64())).bounds());
        assert!(button.left() >= hovered.left() && button.right() <= hovered.right(), "{label}: {button:?} in {hovered:?}");
        for drawn in all(&ui, cx, "tab-title").into_iter().chain(all(&ui, cx, "tab-mark")) {
            assert!(!drawn.intersects(&button), "{label}: the ✕ {button:?} covers {drawn:?}");
        }
    }
    // Every kind icon keeps the same box.
    for icon in all(&ui, cx, "tab-icon") {
        assert_eq!((icon.size.width, icon.size.height), (px(16.), px(16.)), "{icon:?}");
    }
}

/// A title stands where it stood when its tab comes to the front.
#[gpui_kit::test]
fn a_title_does_not_jump_when_its_tab_comes_to_the_front(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    resize(&ui, cx, 1440.);
    let first = ui.front(cx);
    ui.press(cx, "secondary-t");
    let query = ui.front(cx);
    settle(&ui, cx);
    let label = ui.title(cx, &query);
    let inset = |ui: &Ui, cx: &mut TestAppContext| {
        let tab = tab_bounds(ui, cx, &label);
        let title = all(ui, cx, "tab-title").into_iter().find(|t| tab.intersects(t)).expect("its title");
        title.left() - tab.left()
    };
    let in_front = inset(&ui, cx);
    ui.act(cx, |window, cx| {
        ui.workspace.update(cx, |ws, cx| ws.handle_intent(&Intent::GoToTab(TabTarget::Tab(first.entity_id())), window, cx))
    });
    settle(&ui, cx);
    assert_eq!(inset(&ui, cx), in_front);
}
