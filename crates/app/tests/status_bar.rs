//! Headless tests of the connection's name at the front of the status bar:
//! there on every kind of tab with the left panel closed, once when the
//! state's words carry it, and cut when long without leaving the bar.
//! Sessions are simulated (`Connections::simulate_session`).
//!
//! Not here: the state's words themselves (`session_events`, `connections`).

use crate::common::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use jnana::ShellCommand;
use jnana_connections::ConnectionRegistry;
use jnana_db::{ConnectionProfile, Engine, Environment, Link, SessionEvent, SessionSnapshot};
use jnana_ui::intent::Intent;
use uuid::Uuid;

fn push(ui: &Ui, cx: &mut TestAppContext, id: Uuid, rev: u64, link: Link) {
    let snap = SessionSnapshot { rev, link, txn: None, running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
    ui.act(cx, move |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, vec![SessionEvent::State(snap)], cx)));
}

fn connect(ui: &Ui, cx: &mut TestAppContext, id: Uuid) {
    ui.act(cx, move |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    push(ui, cx, id, 0, Link::Connected);
}

/// The name's own part of the bar, and the state's words.
fn bar(ui: &Ui, cx: &mut TestAppContext) -> (Option<String>, String) {
    ui.look(cx, |w, _| {
        let named = w.try_find("status-connection-name").and_then(|e| e.label().map(str::to_string));
        let state = w.find("status-connection-state").label().unwrap_or_default().to_string();
        (named, state)
    })
}

/// A screen reader hears the bar's words: each has a role, or it would be
/// left out of the accessibility tree.
#[gpui_kit::test]
fn the_bars_words_have_a_role(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    connect(&ui, cx, profile().id);
    ui.look(cx, |w, _| {
        for id in ["status-connection-state", "status-connection-name", "status-cursor", "status-limit"] {
            assert_eq!(w.find(id).role(), Some(gpui_kit::Role::Label), "{id}");
        }
        assert_eq!(w.find("status-limit").label().map(|l| l.starts_with("Limit ")), Some(true));
    });
}

#[gpui_kit::test]
fn the_name_stands_on_every_kind_of_tab_with_the_panel_closed(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let (id, name) = (profile().id, profile().display_name());
    // "shop (test) isn’t answering …" says the name: not twice.
    let (named, state) = bar(&ui, cx);
    assert!(named.is_none() && state.contains(&name), "{named:?} {state}");

    connect(&ui, cx, id);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(ShellCommand::ToggleSidebar, window, cx)));
    let there = |cx: &mut TestAppContext, what: &str| {
        let (named, state) = bar(&ui, cx);
        assert!(named.as_deref() == Some(name.as_str()) || (named.is_none() && state.contains(&name)), "{what}: {named:?} {state}");
    };
    there(cx, "a query tab");
    ui.open_table(cx, "public", "orders");
    there(cx, "a table tab");
    for (what, intent) in [
        ("a schema tab", Intent::OpenSchema { connection: id, schema: "public".into(), name: "orders".into() }),
        ("an Edit schema tab", Intent::EditSchema { connection: id, schema: "public".into(), name: "orders".into(), column: None }),
    ] {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx)));
        there(cx, what);
    }
    // "Session lost" doesn't say whose.
    push(&ui, cx, id, 1, Link::Lost);
    let (named, state) = bar(&ui, cx);
    assert!(named.as_deref() == Some(name.as_str()) && state.starts_with("Session lost"), "lost: {named:?} {state}");
    push(&ui, cx, id, 2, Link::Connected);
    ui.press(cx, "ctrl-`");
    there(cx, "a terminal");
}

#[gpui_kit::test]
fn a_long_production_name_is_cut_and_stays_on_a_narrow_bar(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let mut long = ConnectionProfile::new(Engine::Postgres);
    long.name = "orders-and-billing-primary-eu-west-readwrite-for-the-reporting-team".into();
    long.environment = Some(Environment::Production);
    long.host = "127.0.0.1".into();
    long.port = 1;
    let (id, name) = (long.id, long.name.clone());
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(long, cx)));
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    ui.settle_connection(cx);
    connect(&ui, cx, id);
    for width in [1440., 620.] {
        cx.simulate_window_resize(ui.window, gpui_kit::size(gpui_kit::px(width), gpui_kit::px(700.)));
        cx.run_until_parked();
        ui.look(cx, |_, _| ());
        ui.look(cx, |w, _| {
            let named = w.find("status-connection-name");
            // Whole for a screen reader, with what it is.
            assert_eq!(named.label(), Some(format!("{name}, Production").as_str()), "{width}");
            let at = named.bounds();
            assert!(at.size.width > gpui_kit::px(0.) && at.size.width <= gpui_kit::px(257.), "{width}: cut at 16 rem, {at:?}");
            assert!(at.right() <= gpui_kit::px(width), "{width}: in the window, {at:?}");
            // On the bar's row, not wrapped out of sight below it.
            assert!(at.center().y > gpui_kit::px(700. - 30.) && at.bottom() <= gpui_kit::px(700.), "{width}: {at:?}");
            assert!(shown(w, "status-connection-env"), "{width}: Production is never cut");
        });
    }
}
