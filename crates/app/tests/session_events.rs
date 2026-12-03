//! Headless tests of the shell on session events (phase 4, 1.2): the
//! connection's state in the tab, the sidebar header and the status bar
//! follows only what the session publishes, and a session notice reaches
//! the tab that last ran on the connection (else its front tab). The
//! session is simulated (`Connections::simulate_session`): no server, no
//! background threads.

mod common;

use common::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use jnana_connections::Connections;
use jnana_db::{Link, SessionEvent, SessionSnapshot};
use uuid::Uuid;

fn state_label(ui: &Ui, cx: &mut TestAppContext, id: Uuid) -> String {
    ui.look(cx, |window, _| {
        window.find(gpui_kit::ElementId::Name(format!("connection-state-{id}").into())).label().unwrap_or_default().to_string()
    })
}

fn snap(rev: u64, link: Link) -> SessionSnapshot {
    SessionSnapshot { rev, link, txn: None, running: None, latency: None }
}

fn push(ui: &Ui, cx: &mut TestAppContext, id: Uuid, events: Vec<SessionEvent>) {
    ui.act(cx, move |_, cx| Connections::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
}

/// The test connection with a simulated session in place of its failed one.
fn simulated(ui: &Ui, cx: &mut TestAppContext) -> Uuid {
    ui.settle_connection(cx);
    let id = profile().id;
    ui.act(cx, move |_, cx| Connections::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    push(ui, cx, id, vec![SessionEvent::State(snap(0, Link::Connected))]);
    id
}

#[gpui_kit::test]
fn the_state_follows_the_session_s_events(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx);
    assert_eq!(state_label(&ui, cx, id), "Connected");
    // Found lost by its keep-alive: every surface says so, with no poll.
    push(&ui, cx, id, vec![SessionEvent::State(snap(1, Link::Lost))]);
    assert_eq!(state_label(&ui, cx, id), "Connection lost");
    ui.look(cx, |window, _| {
        assert_eq!(window.find("sidebar-connection-state").label(), Some("Connection lost"));
        let status = window.find("status-connection-state");
        assert!(status.label().unwrap().starts_with("Connection lost"), "{status:?}");
    });
    push(&ui, cx, id, vec![SessionEvent::State(snap(2, Link::Reconnecting))]);
    assert_eq!(state_label(&ui, cx, id), "Reconnecting…");
    push(&ui, cx, id, vec![SessionEvent::State(snap(3, Link::Connected))]);
    assert_eq!(state_label(&ui, cx, id), "Connected");
}

#[gpui_kit::test]
fn a_reconnect_notice_goes_to_the_front_tab_without_a_run(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    push(
        &ui,
        cx,
        id,
        vec![
            SessionEvent::Reconnected { statement: Some("SELECT 1".into()), lost_txn: None },
            SessionEvent::State(snap(1, Link::Connected)),
        ],
    );
    assert_eq!(
        tab.read_with(cx, |t, _| t.session_notice().map(|n| n.to_string())),
        Some("Reconnected to shop (test). Your last statement did not run; run it again.".to_string())
    );
}
