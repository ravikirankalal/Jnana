//! First run: with no saved connections the window shows the start view
//! in the usual shell (board ConnStartNothing when no scan found anything):
//! the New connection panel with engine tiles, paste and Find DBeaver….
//! Its own test binary, because it deletes the saved profile the other
//! suites share.

mod common;

use common::*;
use gpui_kit::TestAppContext;

#[gpui_kit::test]
fn without_saved_connections_the_start_view_offers_a_new_one(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    ui.look(cx, |window, _| assert!(shown(window, "sidebar-rail"), "a saved connection: the workspace"));
    let id = profile().id;
    ui.click(cx, gpui_kit::ElementId::Name(format!("close-connection-{id}").into()));
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.delete(id, cx)));
    cx.run_until_parked();
    ui.look(cx, |window, _| {
        assert!(shown(window, "start-view"));
        assert!(shown(window, "start-nothing"), "nothing saved or found: the New connection panel");
        // "Find DBeaver…" shows only after a scan that could not read DBeaver;
        // tests run with no scan (JNANA_NO_DISCOVERY), so it is absent here.
        assert!(shown(window, "start-places"));
    });
}
