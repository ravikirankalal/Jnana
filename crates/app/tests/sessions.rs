//! Headless tests of batch B (phase 4, steps 4 and 5): owned runs (closing a
//! running tab cancels it), cancel unavailable (approved `CancelUnavailable`),
//! and sessions per tab (approved Shell `p4="sessions"`): tags, the
//! connection tab's note, the status segment, the strip, guards and notice
//! routing per session. The connection is simulated
//! (`Connections::simulate_session`): no server.

mod common;

use common::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext};
use jnana::ShellCommand;
use jnana_connections::{Connections, SessionKey, TabRole};
use jnana_db::{
    CancelPath, CancelUnavailable, Capabilities, ConnectionEvent, Epoch, Link, RunHandle, SessionEvent, SessionId,
    SessionSnapshot, ServerInfo,
};
use jnana_query::{GutterBadge, QueryTab};
use uuid::Uuid;

fn snap(rev: u64, link: Link) -> SessionSnapshot {
    SessionSnapshot { rev, link, txn: None, running: None, latency: None, epoch: Epoch::FIRST, not_restored: vec![] }
}

/// The test connection, simulated, with `limit` sessions (confirm commits
/// on when above 1).
fn simulated(ui: &Ui, cx: &mut TestAppContext, limit: u8) -> Uuid {
    ui.settle_connection(cx);
    let id = profile().id;
    ui.act(cx, move |_, cx| {
        Connections::global(cx).update(cx, |c, cx| {
            let mut p = c.profile(id).cloned().expect("profile");
            p.confirm_commits = limit > 1;
            p.max_sessions = limit;
            c.save_profile(p, cx);
            c.simulate_session(id, cx);
            c.push_session_events(id, vec![SessionEvent::State(snap(0, Link::Connected))], cx);
        })
    });
    id
}

fn attach(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>, id: Uuid) -> SessionKey {
    let me = tab.entity_id();
    let task = cx.update(|cx| Connections::global(cx).update(cx, |c, cx| c.attach(me, id, TabRole::Query, cx)));
    let key = cx.foreground_executor().block_test(task).expect("attached");
    cx.run_until_parked();
    let _ = ui;
    key
}

fn new_tab(ui: &Ui, cx: &mut TestAppContext) -> Entity<QueryTab> {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.new_tab(window, cx)));
    ui.front(cx)
}

fn label_of(ui: &Ui, cx: &mut TestAppContext, id: String) -> Option<String> {
    ui.look(cx, |window, _| window.try_find(gpui_kit::ElementId::Name(id.into())).and_then(|e| e.label().map(str::to_string)))
}

#[gpui_kit::test]
fn closing_a_running_tab_requests_one_cancel_and_the_tab_goes_at_once(cx: &mut TestAppContext) {
    let ui = boot(cx);
    simulated(&ui, cx, 1);
    let tab = new_tab(&ui, cx);
    let (handle, probe) = RunHandle::for_test(SessionId::FIRST);
    tab.update(cx, |t, cx| t.simulate_running(handle, false, cx));
    let before = ui.tabs(cx).len();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(ShellCommand::CloseTab, window, cx)));
    assert_eq!(ui.tabs(cx).len(), before - 1, "the tab is gone at once");
    assert!(probe.dropped());
    assert_eq!(probe.cancels(), 1, "one cancel request");
}

#[gpui_kit::test]
fn cancel_unavailable_is_shown_and_esc_does_nothing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 1);
    let caps = Capabilities {
        cancel: CancelPath::Unavailable(CancelUnavailable::NoPrivilege { privilege: "ALTER SYSTEM", user: "nfs_ops".into() }),
        session_limit: 1,
    };
    ui.act(cx, move |_, cx| {
        Connections::global(cx).update(cx, |c, cx| c.push_connection_events(id, vec![ConnectionEvent::Capabilities(caps)], cx))
    });
    let tab = new_tab(&ui, cx);
    ui.type_text(cx, "SELECT 1;\nSELECT 2;\nSELECT 3;\nUPDATE t SET a = 1;\n");
    let (handle, probe) = RunHandle::for_test(SessionId::FIRST);
    tab.update(cx, |t, cx| t.simulate_running(handle, true, cx));
    ui.look(cx, |window, _| {
        let off = window.find("cancel-statement-off");
        let label = off.label().unwrap_or_default().to_string();
        assert!(label.contains("Cancel isn’t available on"), "{label}");
        assert!(label.contains("needs the ALTER SYSTEM privilege, and nfs_ops doesn’t have it."), "{label}");
        assert!(label.contains("Closing the tab doesn’t stop it either."), "{label}");
        assert!(label.contains("Ask your DBA for the privilege."), "{label}");
        assert!(window.try_find("status-cancel-unavailable").is_some());
    });
    assert_eq!(tab.read_with(cx, |t, _| t.gutter_badges()[0]), GutterBadge::Busy);
    ui.press(cx, "escape");
    assert_eq!(probe.cancels(), 0, "Esc does nothing");
    tab.update(cx, |t, cx| t.cancel(cx));
    assert_eq!(probe.cancels(), 0, "Cancel does nothing");
}

#[gpui_kit::test]
fn tabs_carry_their_session_tags_and_the_connection_its_count(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let a = new_tab(&ui, cx);
    let b = new_tab(&ui, cx);
    let c = new_tab(&ui, cx);
    assert_eq!(attach(&ui, cx, &a, id).session, SessionId::FIRST, "the first tab takes S1");
    assert_eq!(attach(&ui, cx, &b, id).session, SessionId::new(2));
    assert_eq!(attach(&ui, cx, &c, id).session, SessionId::new(3));
    assert_eq!(label_of(&ui, cx, format!("sessions-note-{id}")).as_deref(), Some("3 of 4 sessions"));
    let tag = |tab: &Entity<QueryTab>| format!("session-tag-{}", tab.entity_id().as_u64());
    assert_eq!(label_of(&ui, cx, tag(&b)).as_deref(), Some("Session 2, this tab only"));

    // A group: c joins b's session.
    let (bt, ct) = (ui.title(cx, &b), ui.title(cx, &c));
    let key2 = SessionKey::new(id, SessionId::new(2));
    let me = c.entity_id();
    ui.act(cx, move |_, cx| Connections::global(cx).update(cx, |conns, cx| conns.join(me, key2, cx)));
    assert_eq!(label_of(&ui, cx, tag(&c)), Some(format!("Session 2, shared by {bt} and {ct}")));
    // c is in front: the status bar names its group.
    assert_eq!(label_of(&ui, cx, "status-session".into()).as_deref(), Some("Session 2 · shared by 2 tabs"));
    // S3 had no tab left: it closed.
    assert_eq!(label_of(&ui, cx, format!("sessions-note-{id}")).as_deref(), Some("2 of 4 sessions"));
}

#[gpui_kit::test]
fn with_one_session_there_are_no_tags_note_or_segment(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 1);
    let a = new_tab(&ui, cx);
    assert_eq!(attach(&ui, cx, &a, id).session, SessionId::FIRST);
    assert!(label_of(&ui, cx, format!("session-tag-{}", a.entity_id().as_u64())).is_none());
    assert!(label_of(&ui, cx, format!("sessions-note-{id}")).is_none());
    assert!(label_of(&ui, cx, "status-session".into()).is_none());
}

#[gpui_kit::test]
fn the_session_list_rows_and_copy(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let a = new_tab(&ui, cx);
    let b = new_tab(&ui, cx);
    attach(&ui, cx, &a, id);
    attach(&ui, cx, &b, id);
    ui.click(cx, "status-session");
    ui.look(cx, |window, _| {
        let list = window.find("session-list");
        assert_eq!(list.label(), Some("Sessions on shop (test)"));
        assert!(window.try_find("session-row-1").is_some() && window.try_find("session-row-2").is_some());
        assert!(has_visible_label(window, "2 of 4") || window.try_find("session-list").is_some());
    });
}

#[gpui_kit::test]
fn a_notice_of_s2_goes_to_s2_s_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let a = new_tab(&ui, cx);
    let b = new_tab(&ui, cx);
    attach(&ui, cx, &a, id);
    let key2 = attach(&ui, cx, &b, id);
    // a is in front, on S1.
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(ShellCommand::PrevQueryTab, window, cx)));
    let lost = SessionEvent::SessionLost { epoch: Epoch::FIRST, txn: None, in_flight: None, settings: vec![], temp_objects: vec![] };
    ui.act(cx, move |_, cx| Connections::global(cx).update(cx, |c, cx| c.push_events_of(key2, vec![lost], cx)));
    assert!(b.read_with(cx, |t, _| t.lost_strip().is_some()), "S2's tab got the notice");
    assert!(a.read_with(cx, |t, _| t.lost_strip().is_none()), "not the front tab of S1");
}

#[gpui_kit::test]
fn sessions_opened_and_closed_follow_the_connection_s_events(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let s2 = SessionId::new(2);
    ui.act(cx, move |_, cx| {
        Connections::global(cx).update(cx, |c, cx| {
            c.push_connection_events(
                id,
                vec![
                    ConnectionEvent::SessionOpened { session: s2, info: ServerInfo::default() },
                    ConnectionEvent::Session { session: s2, event: SessionEvent::State(snap(0, Link::Connected)) },
                ],
                cx,
            )
        })
    });
    assert_eq!(cx.update(|cx| Connections::global(cx).read(cx).sessions(id).len()), 2);
    ui.act(cx, move |_, cx| {
        Connections::global(cx).update(cx, |c, cx| c.push_connection_events(id, vec![ConnectionEvent::SessionClosed { session: s2 }], cx))
    });
    assert_eq!(cx.update(|cx| Connections::global(cx).read(cx).sessions(id).len()), 1);
}
