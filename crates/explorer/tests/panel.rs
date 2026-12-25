//! Headless test of the Connections panel's cost. It is drawn again with
//! every key typed anywhere in the window, so what a draw works out from the
//! whole list is paid per key.
//!
//! Run: `cargo test -p jnana-explorer --test panel`.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, TestAppContext, WindowBounds, WindowOptions, px, size};
use jnana_connections::ProfileStore;
use jnana_db::{ConnectionProfile, Engine};
use jnana_explorer::ConnectionsPage;
use uuid::Uuid;

/// Settings in a temporary directory of this test process, and nothing read
/// from this computer.
fn config_dir() {
    let dir = std::env::temp_dir().join(format!("jnana-panel-tests-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("create the test config dir");
    // SAFETY: set once (one test), before any App of this process reads them.
    unsafe {
        std::env::set_var("JNANA_CONFIG_DIR", &dir);
        std::env::set_var("JNANA_NO_KEYCHAIN", "1");
        std::env::set_var("JNANA_NO_DISCOVERY", "1");
        std::env::set_var("JNANA_NO_SESSION", "1");
    }
}

fn draw(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).expect("draw");
    cx.run_until_parked();
}

/// Ten draws of a panel with 200 connections compare no targets.
#[gpui_kit::test]
fn redrawing_200_rows_compares_no_targets(cx: &mut TestAppContext) {
    config_dir();
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        jnana_ui::init(cx);
        jnana_connections::init(cx);
        jnana_explorer::init(cx);
        ProfileStore::global(cx).update(cx, |s, cx| {
            for n in 0..200 {
                let mut p = ConnectionProfile::new(Engine::Postgres);
                p.host = "db.example.com".into();
                p.database = format!("d{n}");
                s.save(p, cx);
            }
        });
    });
    let (window, page) = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(320.), px(900.))))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| ConnectionsPage::new(window, cx))).expect("open the test window")
    });
    let window: AnyWindowHandle = window.into();
    cx.run_until_parked();
    draw(cx, window);

    let before = jnana_db::found::keys_built();
    for _ in 0..10 {
        cx.update(|cx| page.update(cx, |_, cx| cx.notify()));
        draw(cx, window);
    }
    assert_eq!(jnana_db::found::keys_built(), before);
}
