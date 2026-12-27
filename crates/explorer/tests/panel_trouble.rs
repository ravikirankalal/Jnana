//! Headless test of the Connections panel's count where saved connections
//! couldn't be read or saved (board "unread-connections").
//!
//! Run: `cargo test -p jnana-explorer --test panel_trouble`.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, TestAppContext, WindowBounds, WindowOptions, px, size};
use jnana_connections::ProfileStore;
use jnana_db::store::{ConnectionsTrouble, FileWhy};
use jnana_db::{ConnectionProfile, Engine};
use jnana_explorer::ConnectionsPage;
use uuid::Uuid;

/// Settings in a temporary directory of this test process, and nothing read
/// from this computer.
fn config_dir() {
    let dir = std::env::temp_dir().join(format!("jnana-panel-trouble-tests-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("create the test config dir");
    // SAFETY: set once (one test), before any App of this process reads them.
    unsafe {
        std::env::set_var("JNANA_CONFIG_DIR", &dir);
        std::env::set_var("JNANA_NO_KEYCHAIN", "1");
        std::env::set_var("JNANA_NO_DISCOVERY", "1");
        std::env::set_var("JNANA_NO_SESSION", "1");
    }
}

/// What the "All connections" header says under `trouble`.
fn header(cx: &mut TestAppContext, window: AnyWindowHandle, trouble: Option<ConnectionsTrouble>) -> String {
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.set_trouble_for_test(trouble, cx)));
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.find("connections-page-section-all-group").label().unwrap_or_default().to_string()
    })
    .expect("draw")
}

#[gpui_kit::test]
fn the_count_says_what_the_list_leaves_out(cx: &mut TestAppContext) {
    config_dir();
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        jnana_ui::init(cx);
        jnana_connections::init(cx);
        jnana_explorer::init(cx);
    });
    let window: AnyWindowHandle = cx
        .update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(320.), px(900.))))),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| ConnectionsPage::new(window, cx))).expect("open the test window").0
        })
        .into();
    cx.run_until_parked();

    let unread = |n: usize| Some(ConnectionsTrouble::SomeUnread { names: vec![None; n] });
    assert_eq!(header(cx, window, unread(1)), "All connections, not read");
    assert_eq!(header(cx, window, Some(ConnectionsTrouble::Damaged { line: 1 })), "All connections, not read");
    cx.update(|cx| {
        ProfileStore::global(cx).update(cx, |s, cx| {
            for name in ["a", "b", "c"] {
                let mut p = ConnectionProfile::new(Engine::Postgres);
                p.name = name.into();
                s.insert_for_test(p, cx);
            }
        })
    });
    cx.run_until_parked();
    assert_eq!(header(cx, window, unread(1)), "All connections, 3 shown, 1 not read");
    assert_eq!(header(cx, window, Some(ConnectionsTrouble::NotSaved(FileWhy::DiskFull))), "All connections, 3, not saved");
    let kept = Some(ConnectionsTrouble::KeptBeside { copy: "connections-unreadable.json".into() });
    assert_eq!(header(cx, window, kept), "All connections, 3");
    assert_eq!(header(cx, window, None), "All connections, 3");
}
