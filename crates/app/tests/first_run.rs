//! First run: with no saved connections the start screen is the window
//! itself (board "FirstRun"): the title bar with Preferences, and the start
//! view; no rail, sidebar, tabs or status bar. Its own test binary, because
//! it deletes the saved profile the other suites share.

mod common;

use common::*;
use gpui_kit::TestAppContext;
use jnana_connections::Connections;

#[gpui_kit::test]
fn without_saved_connections_the_start_screen_is_the_window(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    ui.look(cx, |window, _| assert!(shown(window, "sidebar-rail"), "a saved connection: the workspace"));
    cx.update(|cx| Connections::global(cx).update(cx, |c, cx| c.delete_profile(profile().id, cx)));
    cx.run_until_parked();
    ui.look(cx, |window, _| {
        assert!(shown(window, "first-run"));
        assert!(shown(window, "first-run-preferences"));
        assert!(!shown(window, "sidebar-rail"));
        assert!(!shown(window, "status-connection-state"));
    });
}
