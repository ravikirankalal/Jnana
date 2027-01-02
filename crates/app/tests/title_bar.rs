//! The title bar of canvas 7.13 as phase 21 made it (one tab bar): the
//! Preferences gear at the right end, Table details beside it, with room to
//! drag the window between the tabs' "+ ▾" and the bar's end; connections
//! are picked in the header's switcher, by name. Its own test binary: it
//! saves a dozen profiles the other suites shouldn't see.


use crate::common::*;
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
        // The tabs end with "+" and its ▾; the bar's end (Table details and
        // Preferences) comes after the room to drag.
        let tabs_end = window.find("new-tab-menu").bounds();
        let bar_end = window.find("title-bar-end").bounds();
        let details = window.find("toggle-details").bounds();
        let width = window.viewport_size().width;
        assert!((gear.center().y - tabs_end.center().y).abs() < gpui_kit::px(3.), "the gear is in the title bar row");
        assert!(bar_end.left() - tabs_end.right() >= gpui_kit::px(96.), "at least 96px to drag by: tabs end {tabs_end:?}, bar end {bar_end:?}");
        assert!(width - gear.right() < gpui_kit::px(24.), "at the right end: {gear:?} in {width:?}");
        assert!((details.center().y - gear.center().y).abs() < gpui_kit::px(3.) && details.right() <= gear.left(), "Table details just before the gear, in the title bar: {details:?}, {gear:?}");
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
fn the_switcher_lists_the_names_and_a_pick_brings_one_forward(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let extra = open_many(&ui, cx, 14);
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()), Some(profile().id));
    // Many connections never crowd the bar: "+ ▾" and the gear stay in the
    // window, 96px of room between the tabs and the bar's end.
    ui.look(cx, |window, _| {
        let width = window.viewport_size().width;
        let tabs_end = window.find("new-tab-menu").bounds();
        let bar_end = window.find("title-bar-end").bounds();
        let gear = window.find("preferences").bounds();
        assert!(tabs_end.right() <= width && gear.right() <= width, "+ ▾ {tabs_end:?} and gear {gear:?} in {width:?}");
        assert!(bar_end.left() - tabs_end.right() >= gpui_kit::px(96.), "room to drag: {tabs_end:?}, {bar_end:?}");
    });
    ui.click(cx, "connection-switcher");
    assert!(ui.workspace.read_with(cx, |ws, _| ws.switcher_open()), "the header's ▾ opens the switcher");
    ui.look(cx, |window, _| {
        // Every open connection has its row, by name; never the kit's "Unnamed".
        assert!(!has_visible_label(window, "Unnamed"));
        for id in std::iter::once(profile().id).chain(extra.iter().map(|(id, _)| *id)) {
            let row = window.try_find(format!("switcher-row-{id}"));
            assert!(row.is_some(), "a row for {id}");
        }
        let first = window.find(format!("switcher-row-{}", profile().id));
        // A value and no label: the menu's item takes its name from it, once.
        assert!(first.value().is_some_and(|l| l.starts_with(PROFILE_NAME)) && first.label().is_none(), "named: {first:?}");
        assert_eq!(first.role(), Some(gpui_kit::Role::Label));
    });
    // The last one, found by its name in the switcher's search.
    let (last_id, last_name) = extra.last().cloned().expect("connections");
    ui.type_text(cx, &last_name);
    ui.press(cx, "enter");
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()), Some(last_id), "the pick is in front");
}

/// The connection header's engine mark stands beside both lines, centred on
/// them, and opens the switcher as the name does.
#[gpui_kit::test]
fn the_headers_mark_stands_beside_both_lines(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    ui.look(cx, |window, _| {
        let of = |id: &'static str| window.find(id).bounds();
        let (header, mark, name, state) = (of("connection-header"), of("connection-header-mark"), of("connection-header-name"), of("connection-header-state"));
        assert_eq!(mark.size.height, gpui_kit::px(28.));
        assert!(mark.right() <= name.left() && mark.right() <= state.left(), "{mark:?} {name:?} {state:?}");
        let lines = (name.top() + state.bottom()) / 2.;
        assert!((mark.center().y - lines).abs() < gpui_kit::px(3.),"centred on the two: {mark:?} {name:?} {state:?}");
        assert!(mark.top() >= header.top() && mark.bottom() <= header.bottom());
    });
    ui.click(cx, "connection-header-mark");
    assert!(ui.workspace.read_with(cx, |ws, _| ws.switcher_open()));
}

#[gpui_kit::test]
fn the_header_names_its_url_and_state_for_assistive_technology(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let p = profile();
    let url = format!("{}@{}", p.user, p.target());
    // The test's server is unreachable: a state other than Connected says
    // its words on line 2 (the URL shows only while Connected, see below).
    ui.look(cx, |window, _| {
        let line2 = window.find("connection-header-state").label().map(str::to_string).unwrap_or_default();
        assert!(line2.ends_with("isn\u{2019}t answering"), "a down connection says so on line 2: {line2}");
        let group = window.find("connection-header").label().map(str::to_string).unwrap_or_default();
        assert!(group.contains(&url), "the header as a whole still carries the URL: {group}");
        assert!(window.find("connection-header-dot").label().is_some_and(|l| !l.is_empty()), "the state dot says its state");
    });
    // Connected (simulated session): line 2 is the URL, with no state word.
    let id = p.id;
    ui.act(cx, move |_, cx| {
        jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.simulate_session(id, cx);
            let snap = jnana_db::SessionSnapshot { rev: 0, link: jnana_db::Link::Connected, txn: None, running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
            c.push_session_events(id, vec![jnana_db::SessionEvent::State(snap)], cx);
        })
    });
    ui.look(cx, |window, _| {
        assert_eq!(window.find("connection-header-state").label(), Some(url.as_str()), "line 2 reads as the URL, with no state word");
        let group = window.find("connection-header").label().map(str::to_string).unwrap_or_default();
        assert!(group.contains(&url), "the header as a whole carries the URL: {group}");
        assert!(window.find("connection-header-dot").label().is_some_and(|l| !l.is_empty()), "the state dot says its state");
    });
}
