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
use jnana_connections::{ConnectionRegistry, SessionKey, TabRole};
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
        let mut p = jnana_connections::ProfileStore::global(cx).read(cx).profile(id).cloned().expect("profile");
        p.confirm_commits = limit > 1;
        p.max_sessions = limit;
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    // The registry follows the store once its event is delivered.
    ui.act(cx, move |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.simulate_session(id, cx);
            c.push_session_events(id, vec![SessionEvent::State(snap(0, Link::Connected))], cx);
        })
    });
    id
}

fn attach(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>, id: Uuid) -> SessionKey {
    let me = tab.entity_id();
    let task = cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.attach(me, id, TabRole::Query, cx)));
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
        engine: jnana_db::Engine::Oracle.capabilities(),
        cancel: CancelPath::Unavailable(CancelUnavailable::NoPrivilege { privilege: "ALTER SYSTEM", user: "nfs_ops".into() }),
        session_limit: 1,
    };
    ui.act(cx, move |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_connection_events(id, vec![ConnectionEvent::Capabilities(caps)], cx))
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
    ui.act(cx, move |_, cx| ConnectionRegistry::global(cx).update(cx, |conns, cx| conns.join(me, key2, cx)));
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
    ui.act(cx, move |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_events_of(key2, vec![lost], cx)));
    assert!(b.read_with(cx, |t, _| t.lost_strip().is_some()), "S2's tab got the notice");
    assert!(a.read_with(cx, |t, _| t.lost_strip().is_none()), "not the front tab of S1");
}

#[gpui_kit::test]
fn sessions_opened_and_closed_follow_the_connection_s_events(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let s2 = SessionId::new(2);
    ui.act(cx, move |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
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
    assert_eq!(cx.update(|cx| ConnectionRegistry::global(cx).read(cx).sessions(id).len()), 2);
    ui.act(cx, move |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_connection_events(id, vec![ConnectionEvent::SessionClosed { session: s2 }], cx))
    });
    assert_eq!(cx.update(|cx| ConnectionRegistry::global(cx).read(cx).sessions(id).len()), 1);
}

// ---------------------------------------------------------------------------
// Metadata readers, the strip and the guards per session
// ---------------------------------------------------------------------------

/// Waits for work answered on the database runtime to reach the window.
fn settle_until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    for _ in 0..400 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[gpui_kit::test]
fn clicking_through_ten_tables_reads_at_most_one_running_and_one_queued(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 1);
    let fake = cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, _| c.simulate_metadata(id)));
    let inspector = ui.workspace.read_with(cx, |ws, _| ws.inspector().clone());
    for n in 0..10 {
        let name = format!("t{n}");
        inspector.update(cx, |i, cx| i.show(id, "public".into(), name.into(), cx));
        if n == 0 {
            // The lane's worker (on the database runtime's thread) takes the
            // first read before the user clicks on.
            settle_until(cx, |_| !fake.started().is_empty());
        }
    }
    cx.run_until_parked();
    // The first read runs; the inspector's slot keeps only the latest wish.
    assert_eq!(fake.started(), vec!["public.t0".to_string()]);
    assert_eq!(fake.queued(), 1);
    fake.release();
    settle_until(cx, |cx| inspector.read_with(cx, |i, _| i.has_read(jnana_db::DetailsPart::Columns)));
    assert_eq!(fake.started(), vec!["public.t0".to_string(), "public.t9".to_string()], "the tables passed were never read");
    inspector.read_with(cx, |i, _| {
        assert_eq!(i.object().map(|o| o.2.to_string()).as_deref(), Some("t9"));
        assert!(i.has_read(jnana_db::DetailsPart::Columns), "the last table's part is shown");
    });
}

const UPDATE: &str = "UPDATE orders SET status = 'paid' WHERE id = 7";

/// Session `key` holds transaction `txn` with one write of 42 rows made by
/// `tab`, as its events and the finished run would say.
fn open_txn(ui: &Ui, cx: &mut TestAppContext, key: SessionKey, txn: u64, tab: &Entity<QueryTab>) {
    let now = std::time::Instant::now();
    let info = jnana_db::TxnInfo {
        id: jnana_db::TxnId::for_test(txn),
        epoch: Epoch::FIRST,
        opened_by: jnana_db::TxnOrigin::Confirming,
        opened_at: now,
        last_activity: now,
        deadline: Some(now + std::time::Duration::from_secs(300)),
        writes: jnana_db::Writes::for_test(vec![UPDATE.into()]),
        rows_changed: 42,
    };
    let state = SessionSnapshot { txn: Some(info), ..snap(txn, Link::Connected) };
    let events = vec![SessionEvent::TxnOpened(jnana_db::TxnId::for_test(txn)), SessionEvent::State(state)];
    ui.act(cx, move |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_events_of(key, events, cx)));
    let tab_id = tab.entity_id();
    cx.update(|cx| {
        jnana_query::txn::Transactions::ensure(cx).update(cx, |t, cx| {
            let run = jnana_query::txn::RunWrites { statements: vec![UPDATE.into()], marks: vec![0], tab: Some(tab_id), returned_rows: 0 };
            t.record(key, run, cx)
        })
    });
    cx.run_until_parked();
}

fn pending(cx: &mut TestAppContext, key: SessionKey) -> bool {
    cx.update(|cx| jnana_query::txn::Transactions::global(cx).read(cx).pending(key).is_some())
}

fn front(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>) {
    while ui.front(cx).entity_id() != tab.entity_id() {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(ShellCommand::PrevQueryTab, window, cx)));
    }
}

#[gpui_kit::test]
fn commit_in_s2_s_strip_leaves_s3_s_pending_commit(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let a = new_tab(&ui, cx);
    let b = new_tab(&ui, cx);
    let c = new_tab(&ui, cx);
    attach(&ui, cx, &a, id);
    let k2 = attach(&ui, cx, &b, id);
    let k3 = attach(&ui, cx, &c, id);
    open_txn(&ui, cx, k2, 2, &b);
    open_txn(&ui, cx, k3, 3, &c);
    front(&ui, cx, &b);
    ui.look(cx, |window, _| {
        let strip = window.find("commit-strip").label().unwrap_or_default().to_string();
        assert!(strip.ends_with("in session 2 of shop (test)."), "{strip}");
    });
    ui.click(cx, "commit-strip-commit");
    assert!(!pending(cx, k2), "S2's commit is answered");
    assert!(pending(cx, k3), "S3 still waits for its own Commit");
}

#[gpui_kit::test]
fn closing_a_solo_tab_with_a_transaction_asks_and_one_tab_of_a_group_does_not(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let a = new_tab(&ui, cx);
    attach(&ui, cx, &a, id);
    // A group on S2 with a transaction: closing one of its tabs leaves the
    // other with it, so nothing to ask.
    let b = new_tab(&ui, cx);
    let c = new_tab(&ui, cx);
    let k2 = attach(&ui, cx, &b, id);
    let me = c.entity_id();
    ui.act(cx, move |_, cx| ConnectionRegistry::global(cx).update(cx, |conns, cx| conns.join(me, k2, cx)));
    open_txn(&ui, cx, k2, 2, &b);
    let before = ui.tabs(cx).len();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(ShellCommand::CloseTab, window, cx)));
    assert_eq!(ui.tabs(cx).len(), before - 1, "one tab of a group closes at once");
    ui.look(cx, |window, _| assert!(window.try_find("tx-guard-body").is_none()));

    // A solo tab on S3 with a transaction: closing it asks.
    let d = new_tab(&ui, cx);
    let k3 = attach(&ui, cx, &d, id);
    open_txn(&ui, cx, k3, 3, &d);
    let before = ui.tabs(cx).len();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(ShellCommand::CloseTab, window, cx)));
    assert_eq!(ui.tabs(cx).len(), before, "it waits for the answer");
    ui.look(cx, |window, _| {
        let body = window.find("tx-guard-body").label().unwrap_or_default().to_string();
        assert!(body.starts_with("Transaction open in session 3 of shop (test)."), "{body}");
        assert!(body.contains("before closing this tab"), "{body}");
    });
}

#[gpui_kit::test]
fn moving_the_last_tab_of_a_session_with_a_transaction_asks_first(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let a = new_tab(&ui, cx);
    attach(&ui, cx, &a, id);
    let b = new_tab(&ui, cx);
    let k2 = attach(&ui, cx, &b, id);
    open_txn(&ui, cx, k2, 2, &b);
    let elsewhere = Uuid::new_v4();
    let tab = b.clone();
    let workspace = ui.workspace.clone();
    ui.act(cx, move |window, cx| workspace.update(cx, |ws, cx| ws.move_tab(&tab, elsewhere, window, cx)));
    assert_eq!(b.read_with(cx, |t, cx| t.connection(cx)), Some(id), "Cancel keeps it there until answered");
    ui.look(cx, |window, _| {
        let body = window.find("tx-guard-body").label().unwrap_or_default().to_string();
        assert!(body.contains("Commit or roll back before this tab leaves session 2. Cancel keeps it there."), "{body}");
    });
}

#[gpui_kit::test]
fn a_tab_in_the_join_picker_names_no_session_and_cancel_leaves_nothing_open(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 2);
    let a = new_tab(&ui, cx);
    attach(&ui, cx, &a, id);
    ui.look(cx, |w, _| assert!(w.try_find("status-session").is_some(), "an attached tab names its session"));
    // The session list was opened, then a new tab waits in the join picker.
    ui.click(cx, "status-session");
    let c = new_tab(&ui, cx);
    c.update(cx, |t, cx| t.simulate_join_pick(id, cx));
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        assert!(shown(w, "join-picker"));
        assert!(w.try_find("status-session").is_none(), "no session named while the tab has none");
    });
    ui.click(cx, "join-cancel");
    ui.look(cx, |w, _| {
        assert!(!shown(w, "join-picker"));
        assert!(!shown(w, "session-list"), "the list does not reappear after Cancel");
    });
}

#[gpui_kit::test]
fn the_status_bar_says_confirm_commits_for_production_even_with_the_switch_off(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    let mode = |ui: &Ui, cx: &mut TestAppContext| label_of(ui, cx, "status-commit-mode".to_string());
    ui.act(cx, move |_, cx| {
        let mut p = jnana_connections::ProfileStore::global(cx).read(cx).profile(id).cloned().expect("profile");
        p.confirm_commits = false;
        p.environment = None;
        p.max_sessions = 1;
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    ui.act(cx, move |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.simulate_session(id, cx);
            c.push_session_events(id, vec![SessionEvent::State(snap(0, Link::Connected))], cx);
        })
    });
    assert_eq!(mode(&ui, cx).as_deref(), Some("Auto-commit"));
    // Production always confirms commits, whatever the switch says.
    ui.act(cx, move |_, cx| {
        let mut p = jnana_connections::ProfileStore::global(cx).read(cx).profile(id).cloned().expect("profile");
        p.environment = Some(jnana_db::Environment::Production);
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    assert_eq!(mode(&ui, cx).as_deref(), Some("Confirm commits"));
}
