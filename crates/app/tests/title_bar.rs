//! The title bar of canvas 7.13: the Preferences gear at the right end of
//! the connection strip, with room to drag the window before it, and our own
//! overflow menu listing the connections by name (the kit's lists
//! `Tab::label`, which our 12px tabs leave empty). Its own test binary: it
//! saves a dozen profiles the other suites shouldn't see.

mod common;

use common::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use jnana::restore::{SavedConnection, SavedSession};
use jnana_db::{ConnectionProfile, Engine};
use uuid::Uuid;

#[gpui_kit::test]
fn the_gear_ends_the_title_bar_after_room_to_drag(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    ui.look(cx, |window, _| {
        let gear = window.find("preferences").bounds();
        // The strip ends with its "+".
        let strip = window.find("open-connection").bounds();
        let details = window.find("toggle-details").bounds();
        let width = window.viewport_size().width;
        assert!((gear.center().y - strip.center().y).abs() < gpui_kit::px(3.), "the gear is in the title bar row");
        assert!(gear.left() - strip.right() >= gpui_kit::px(96.), "at least 96px to drag by: strip {strip:?}, gear {gear:?}");
        assert!(width - gear.right() < gpui_kit::px(24.), "at the right end: {gear:?} in {width:?}");
        assert!(details.top() >= gear.bottom(), "the query-tab row below keeps only Table details");
    });
    // The gear opens Preferences.
    ui.click(cx, "preferences");
    ui.look(cx, |window, _| assert!(shown(window, "pref-done"), "Preferences is open"));
}

/// Saves `n` more connections and opens them all, `front` in front.
fn open_many(ui: &Ui, cx: &mut TestAppContext, n: usize) -> Vec<(Uuid, String)> {
    let extra: Vec<(Uuid, String)> = (1..=n).map(|i| (Uuid::new_v4(), format!("conn-{i:02}"))).collect();
    cx.update(|cx| {
        for (id, name) in &extra {
            let mut p = ConnectionProfile::new(Engine::Postgres);
            p.id = *id;
            p.name = name.clone();
            p.host = "127.0.0.1".into();
            p.port = 1;
            p.database = "shop".into();
            jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
        }
    });
    let mut connections = vec![SavedConnection { id: profile().id, tabs: Vec::new() }];
    connections.extend(extra.iter().map(|(id, _)| SavedConnection { id: *id, tabs: Vec::new() }));
    let session = SavedSession { connections, front: Some(profile().id) };
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
    extra
}

#[gpui_kit::test]
fn the_overflow_menu_lists_the_names_and_a_pick_brings_one_forward(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    // Too few tabs for the strip to overflow: no chevron.
    ui.look(cx, |window, _| assert!(!shown(window, "more"), "no overflow menu with one connection"));
    let extra = open_many(&ui, cx, 14);
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()), Some(profile().id));
    ui.look(cx, |window, cx| {
        let open = jnana_connections::ConnectionRegistry::global(cx).read(cx).profiles().len();
        let more: Vec<_> = window.find_all("more").iter().map(|e| (e.path().to_vec(), e.bounds(), e.visible())).collect();
        let plus = window.find("open-connection").bounds();
        let width = window.viewport_size().width;
        assert!(
            shown(window, "more"),
            "the strip overflows and offers its menu: {open} profiles, viewport {width:?}, + at {plus:?}, more: {more:?}"
        );
        // Many tabs scroll; "+" and the gear stay in the window, 96px apart.
        let gear = window.find("preferences").bounds();
        assert!(plus.right() <= width && gear.right() <= width, "+ {plus:?} and gear {gear:?} in {width:?}");
        assert!(gear.left() - plus.right() >= gpui_kit::px(96.), "room to drag: + {plus:?}, gear {gear:?}");
    });
    ui.click(cx, "more");
    ui.look(cx, |window, _| {
        // Every connection by name; never the kit's "Unnamed".
        assert!(!has_visible_label(window, "Unnamed"));
        assert!(has_visible_label(window, PROFILE_NAME));
    });
    // The last one is off the end of the strip: only its menu item shows.
    let (last_id, last_name) = extra.last().cloned().expect("connections");
    ui.click_label(cx, &last_name);
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()), Some(last_id), "the pick is in front");
}
