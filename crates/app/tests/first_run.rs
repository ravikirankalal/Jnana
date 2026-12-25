//! First run: with no saved connections the window shows the start view
//! in the usual shell (board `start-view`, nothing found): paste, New
//! connection… and, when DBeaver couldn't be read, Find DBeaver….
//! Its own test binary, because it deletes the saved profile the other
//! suites share.

mod common;

use common::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;

#[gpui_kit::test]
fn without_saved_connections_the_start_view_offers_a_new_one(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    ui.look(cx, |window, _| assert!(shown(window, "sidebar-rail"), "a saved connection: the workspace"));
    let id = profile().id;
    ui.disconnect(cx, id);
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.delete(id, cx)));
    cx.run_until_parked();
    ui.look(cx, |window, _| {
        assert!(shown(window, "start-view"));
        assert!(shown(window, "start-nothing"), "nothing saved or found: the two ways in");
        assert!(shown(window, "start-paste") && shown(window, "start-new-connection"));
        assert!(shown(window, "start-scan-line"));
        // Looking is off in tests (JNANA_NO_DISCOVERY): said, never "found
        // nothing"; and no Find DBeaver… without an unread DBeaver.
        assert_eq!(
            window.find("start-none").value(),
            Some("Looking for databases on this computer is off for this run. Paste a connection string, or fill in the details yourself.")
        );
        assert!(!shown(window, "start-find-dbeaver"));
    });
}
