//! The Mocks window: one of it, and the board chosen in it stays chosen.
//!
//! Not here: how the boards draw (`crates/mocks`).

use crate::common::*;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext, px, size};

/// "Show mocks", as the palette runs it.
fn show_mocks(cx: &mut TestAppContext) {
    cx.update(jnana::mocks_view::open);
    cx.run_until_parked();
}

/// The windows besides the app's own.
fn others(cx: &mut TestAppContext, ui: &Ui) -> Vec<AnyWindowHandle> {
    cx.update(|cx| cx.windows()).into_iter().filter(|w| *w != ui.window).collect()
}

fn shown_board(cx: &mut TestAppContext, window: AnyWindowHandle) -> String {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find("mocks-shown").label().expect("a board is shown").to_string()
    })
    .expect("the Mocks window is open")
}

/// Opens the window and picks a board that isn't the first.
fn choose_a_board(cx: &mut TestAppContext, ui: &Ui) -> (AnyWindowHandle, String) {
    let id = jnana_mocks::boards()[2].id;
    show_mocks(cx);
    let window = others(cx, ui)[0];
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(gpui_kit::SharedString::from(format!("mock-{id}")), cx);
    })
    .expect("the Mocks window is open");
    cx.run_until_parked();
    let board = format!("Board {id}");
    assert_eq!(shown_board(cx, window), board);
    (window, board)
}

#[gpui_kit::test]
fn showing_mocks_again_keeps_the_one_window(cx: &mut TestAppContext) {
    let ui = boot(cx);
    show_mocks(cx);
    let first = others(cx, &ui);
    assert_eq!(first.len(), 1);
    show_mocks(cx);
    show_mocks(cx);
    assert_eq!(others(cx, &ui), first);
}

#[gpui_kit::test]
fn the_chosen_board_stays_through_a_resize(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (window, board) = choose_a_board(cx, &ui);
    cx.simulate_window_resize(window, size(px(1900.), px(1200.)));
    cx.run_until_parked();
    assert_eq!(shown_board(cx, window), board);
    show_mocks(cx);
    assert_eq!(shown_board(cx, window), board, "nor does showing it again move it");
}

#[gpui_kit::test]
fn a_closed_mocks_window_reopens_on_the_board_last_chosen(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (window, board) = choose_a_board(cx, &ui);
    cx.update_window(window, |_, window, _| window.remove_window()).expect("open");
    cx.run_until_parked();
    show_mocks(cx);
    let again = others(cx, &ui);
    assert_eq!(again.len(), 1);
    assert_ne!(again[0], window);
    assert_eq!(shown_board(cx, again[0]), board);
}
