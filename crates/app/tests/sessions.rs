//! Headless tests of owned runs (closing a running tab cancels it), cancel
//! unavailable (approved `CancelUnavailable`), and the query connection pool
//! (phase 5a, approved Shell `p5`): the pin on a tab, the status bar's pid,
//! Connections segment and popover, the waiting panel, the strip, guards and
//! notice routing per connection. The connection is simulated
//! (`Connections::simulate_session`) and its pool published as events: no
//! server.


use crate::common::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext};
use jnana::ShellCommand;
use jnana_connections::{ConnectionRegistry, SessionKey};
use jnana_db::{
    Borrower, CancelPath, CancelUnavailable, Capabilities, ConnectionEvent, Epoch, Link, Pin, PoolSnapshot, PooledConn, RunHandle,
    SessionEvent, SessionId, SessionSnapshot, ServerInfo,
};
use jnana_query::{GutterBadge, QueryTab};
use uuid::Uuid;

fn snap(rev: u64, link: Link) -> SessionSnapshot {
    SessionSnapshot { rev, link, txn: None, running: None, latency: None, epoch: Epoch::FIRST, not_restored: vec![], ended: None }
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

/// Publishes the pool of `id`: query connections S1..Sn open (S2 and up
/// opened with pid 25400 + n), each free or held by a tab with its pin, and
/// the tabs waiting. Returns each connection's key.
fn pool(
    ui: &Ui,
    cx: &mut TestAppContext,
    id: Uuid,
    limit: u8,
    conns: Vec<(Option<&Entity<QueryTab>>, Option<Pin>)>,
    waiting: Vec<&Entity<QueryTab>>,
) -> Vec<SessionKey> {
    let mut events = Vec::new();
    let mut pooled = Vec::new();
    let mut keys = Vec::new();
    for (ix, (holder, pin)) in conns.into_iter().enumerate() {
        let session = SessionId::new(ix as u8 + 1);
        if ix > 0 {
            let info = ServerInfo { session_id: format!("{}", 25400 + ix + 1), ..ServerInfo::default() };
            events.push(ConnectionEvent::SessionOpened { session, info });
            events.push(ConnectionEvent::Session { session, event: SessionEvent::State(snap(0, Link::Connected)) });
        }
        let holder = holder.map(|t| Borrower(t.entity_id().as_u64()));
        pooled.push(PooledConn {
            session,
            holder,
            last_holder: holder,
            busy: holder.is_some() && pin.is_none(),
            busy_since: None,
            pin,
            idle_since: holder.is_none().then(std::time::Instant::now),
        });
        keys.push(SessionKey::new(id, session));
    }
    let waiting = waiting.into_iter().map(|t| Borrower(t.entity_id().as_u64())).collect();
    events.push(ConnectionEvent::Pool(PoolSnapshot { limit, conns: pooled, waiting, opening: 0, terminals: Vec::new() }));
    ui.act(cx, move |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_connection_events(id, events, cx)));
    cx.run_until_parked();
    keys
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

/// Run and Run file are two icons of one size in the path row; while a
/// statement runs, Cancel stands where Run was.
#[gpui_kit::test]
fn run_and_run_file_are_icons_and_cancel_takes_the_place_of_run(cx: &mut TestAppContext) {
    let ui = boot(cx);
    simulated(&ui, cx, 1);
    let tab = new_tab(&ui, cx);
    let place = ui.look(cx, |window, _| {
        let (run, file) = (window.find("run-statement"), window.find("run-file"));
        assert!(run.label().is_some_and(|l| l.starts_with("Run,")), "{:?}", run.label());
        assert!(file.label().is_some_and(|l| l.starts_with("Run file,")), "{:?}", file.label());
        assert_eq!(run.bounds().size, file.bounds().size, "no words on either");
        assert!(run.bounds().right() <= file.bounds().left());
        run.bounds()
    });
    let (handle, probe) = RunHandle::for_test(SessionId::FIRST);
    tab.update(cx, |t, cx| t.simulate_running(handle, false, cx));
    ui.look(cx, |window, _| {
        assert_eq!(window.find("cancel-statement").bounds(), place);
        assert!(window.try_find("run-statement").is_none() && window.try_find("run-file").is_some());
    });
    ui.click(cx, "cancel-statement");
    assert_eq!(probe.cancels(), 1);
}

#[gpui_kit::test]
fn cancel_unavailable_is_said_and_stop_still_reaches_the_database(cx: &mut TestAppContext) {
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
        let stop = window.find("cancel-statement");
        let label = stop.label().unwrap_or_default().to_string();
        assert!(label.contains("Cancel isn’t available on"), "{label}");
        assert!(label.contains("needs the ALTER SYSTEM privilege, and nfs_ops doesn’t have it."), "{label}");
        assert!(label.contains("Press Cancel twice to close the connection instead"), "{label}");
        assert!(label.contains("Ask your DBA for the privilege."), "{label}");
        assert!(window.try_find("status-cancel-unavailable").is_some());
    });
    assert_eq!(tab.read_with(cx, |t, _| t.gutter_badges()[0]), GutterBadge::Cancel);
    ui.click(cx, "cancel-statement");
    cx.run_until_parked();
    assert_eq!(probe.cancels(), 1, "the database says it can’t be told; the next one closes");
}

#[gpui_kit::test]
fn a_pinned_tab_shows_its_pin_and_the_status_bar_its_pool_and_pid(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let a = new_tab(&ui, cx);
    let b = new_tab(&ui, cx);
    pool(&ui, cx, id, 4, vec![(None, None), (Some(&b), Some(Pin::State("SET search_path".into())))], vec![]);
    let pin = |tab: &Entity<QueryTab>| format!("tab-pin-{}", tab.entity_id().as_u64());
    assert_eq!(label_of(&ui, cx, pin(&b)).as_deref(), Some("Pinned to pid 25402: SET search_path."));
    assert!(label_of(&ui, cx, pin(&a)).is_none(), "a tab holding nothing has no pin");
    assert_eq!(label_of(&ui, cx, "pool-segment".into()).as_deref(), Some("Connections 2 · 1 idle"));
    // b is in front and holds S2: the bar names its pid.
    assert_eq!(label_of(&ui, cx, "status-pid".into()).as_deref(), Some("pid 25402"));
    // a holds nothing: no pid.
    front(&ui, cx, &a);
    assert!(label_of(&ui, cx, "status-pid".into()).is_none());
}

#[gpui_kit::test]
fn the_connections_popover_opens_from_the_segment_and_esc_closes_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let a = new_tab(&ui, cx);
    pool(&ui, cx, id, 4, vec![(None, None), (Some(&a), Some(Pin::Transaction))], vec![]);
    ui.click(cx, "pool-segment");
    ui.look(cx, |window, _| {
        assert!(shown(window, "pool-popover"));
        let label = window.find("pool-popover").label().unwrap_or_default().to_string();
        assert!(label.starts_with("Connections to "), "{label}");
    });
    ui.press(cx, "escape");
    ui.look(cx, |window, _| assert!(!shown(window, "pool-popover")));
}

#[gpui_kit::test]
fn a_waiting_run_shows_the_panel_and_esc_leaves_the_line(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 2);
    let a = new_tab(&ui, cx);
    let b = new_tab(&ui, cx);
    let c = new_tab(&ui, cx);
    pool(&ui, cx, id, 2, vec![(Some(&a), None), (Some(&b), Some(Pin::Transaction))], vec![&c]);
    c.update(cx, |t, cx| t.simulate_waiting(id, Some(0), cx));
    cx.run_until_parked();
    assert_eq!(label_of(&ui, cx, "pool-segment".into()).as_deref(), Some("Connections 2 · 2 of 2 busy · 1 waiting"));
    ui.look(cx, |window, _| {
        assert!(shown(window, "waiting-panel"));
        let label = window.find("waiting-panel").label().unwrap_or_default().to_string();
        assert!(label.starts_with("Waiting for a connection (2 of 2 busy)"), "{label}");
        assert!(has_visible_label(window, "Show connections"));
    });
    ui.press(cx, "escape");
    assert!(c.read_with(cx, |t, _| t.waiting_for().is_none()), "Esc leaves the line");
    ui.look(cx, |window, _| assert!(!shown(window, "waiting-panel")));
}

#[gpui_kit::test]
fn a_notice_of_s2_goes_to_the_tab_holding_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let a = new_tab(&ui, cx);
    let b = new_tab(&ui, cx);
    let keys = pool(&ui, cx, id, 4, vec![(None, None), (Some(&b), Some(Pin::Transaction))], vec![]);
    let key2 = keys[1];
    front(&ui, cx, &a);
    let lost = SessionEvent::SessionLost { epoch: Epoch::FIRST, txn: None, in_flight: None, settings: vec![], temp_objects: vec![], end: jnana_db::SessionEnd::Unknown };
    ui.act(cx, move |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_events_of(key2, vec![lost], cx)));
    assert!(b.read_with(cx, |t, _| t.lost_strip().is_some()), "S2's tab got the notice");
    assert!(a.read_with(cx, |t, _| t.lost_strip().is_none()), "not the front tab");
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
    // The fake answers part by part, so the last table's keys may follow.
    let mut read = fake.started();
    read.dedup();
    assert_eq!(read, vec!["public.t0".to_string(), "public.t9".to_string()], "the tables passed were never read");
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
            let run = jnana_query::txn::RunWrites { statements: vec![UPDATE.into()], marks: vec![0], tab: Some(tab_id), by: None };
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
    let _a = new_tab(&ui, cx);
    let b = new_tab(&ui, cx);
    let c = new_tab(&ui, cx);
    let keys = pool(&ui, cx, id, 4, vec![(None, None), (Some(&b), Some(Pin::Transaction)), (Some(&c), Some(Pin::Transaction))], vec![]);
    let (k2, k3) = (keys[1], keys[2]);
    open_txn(&ui, cx, k2, 2, &b);
    open_txn(&ui, cx, k3, 3, &c);
    front(&ui, cx, &b);
    ui.look(cx, |window, _| {
        let strip = window.find("commit-strip").label().unwrap_or_default().to_string();
        assert!(strip.ends_with("in shop (test)."), "{strip}");
    });
    ui.click(cx, "commit-strip-commit");
    assert!(!pending(cx, k2), "S2's commit is answered");
    assert!(pending(cx, k3), "S3 still waits for its own Commit");
}

/// A tab whose own session is gone, or that never had one, offers no other
/// tab's change to commit.
#[gpui_kit::test]
fn a_tab_offers_commit_for_its_own_session_only(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let a = new_tab(&ui, cx);
    let b = new_tab(&ui, cx);
    let c = new_tab(&ui, cx);
    let keys = pool(&ui, cx, id, 4, vec![(Some(&c), Some(Pin::Transaction))], vec![]);
    open_txn(&ui, cx, keys[0], 2, &c);
    // b's last run went to a session that has since closed.
    let gone = SessionKey::new(id, SessionId::new(2));
    ui.act(cx, |_, cx| b.update(cx, |t, cx| t.set_own_session_for_test(gone, cx)));
    for tab in [&b, &a] {
        front(&ui, cx, tab);
        ui.look(cx, |window, _| assert!(window.try_find("commit-strip").is_none(), "another tab's change"));
        assert!(!tab.update(cx, |t, cx| t.show_commit_bar(cx)));
    }
    front(&ui, cx, &c);
    ui.look(cx, |window, _| assert!(window.try_find("commit-strip-commit").is_some()));
    assert!(pending(cx, keys[0]));
}

/// What a Stop was answered stands in the running line, a second press
/// reaches the database, and one that didn't count adds to the cost.
#[gpui_kit::test]
fn a_stops_cost_stands_in_the_running_line_and_every_press_is_heard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    simulated(&ui, cx, 1);
    let tab = new_tab(&ui, cx);
    let (handle, probe) = RunHandle::for_test(SessionId::FIRST);
    tab.update(cx, |t, cx| t.simulate_running(handle, false, cx));
    // The first press is on its way (nothing answered): the second still goes.
    ui.click(cx, "cancel-statement");
    ui.click(cx, "cancel-statement");
    cx.run_until_parked();
    assert_eq!(probe.cancels(), 2);
    probe.answers(jnana_db::CancelError::Unreached { costs: jnana_db::Closing::Undoes });
    ui.click(cx, "cancel-statement");
    cx.run_until_parked();
    let line = label_of(&ui, cx, "running-line".into()).unwrap_or_default();
    assert!(line.contains("Press Cancel again to close the connection."), "{line}");
    probe.answers(jnana_db::CancelError::TooSoon { first: true, key: None });
    ui.click(cx, "cancel-statement");
    cx.run_until_parked();
    let line = label_of(&ui, cx, "running-line".into()).unwrap_or_default();
    assert!(line.contains("close the connection.") && line.contains("that press didn’t count"), "{line}");
    // One that goes through: the line stops asking for another.
    probe.takes_cancels();
    ui.click(cx, "cancel-statement");
    cx.run_until_parked();
    let line = label_of(&ui, cx, "running-line".into()).unwrap_or_default();
    assert!(!line.contains("again"), "{line}");
}

/// A table tab with no session of its own writes its filter as the server
/// reads it at sign-in, not as another tab's session does now.
#[gpui_kit::test]
fn a_filter_is_quoted_for_the_tabs_own_session_never_another_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.settle_connection(cx);
    ui.act(cx, move |_, cx| {
        let mut p = jnana_connections::ProfileStore::global(cx).read(cx).profile(id).cloned().expect("profile");
        p.engine = jnana_db::Engine::MySql;
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    simulated(&ui, cx, 4);
    let a = ui.open_table(cx, "public", "orders");
    let b = ui.open_table(cx, "public", "users");
    let keys = pool(&ui, cx, id, 4, vec![(Some(&a), Some(Pin::Transaction))], vec![]);
    let plain = jnana_db::LiteralStyle { mysql_backslash_escapes: false };
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |c, _| c.set_literal_style_for_test(keys[0], plain)));
    // The value a\b'c.
    let state = jnana_query::TableState::from_line("limit=50\tany=0\tview=pills\tfilter=name|varchar|eq|a\\\\b'c|");
    assert_eq!(state.filters.len(), 1, "{state:?}");
    for tab in [&a, &b] {
        let state = state.clone();
        ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.set_table_state(state, window, cx)));
    }
    let written = |tab: &Entity<QueryTab>, cx: &mut TestAppContext| tab.read_with(cx, |t, _| t.table_query_sql()).expect("a table query").to_string();
    let (own, other) = (written(&a, cx), written(&b, cx));
    assert!(own.contains("a\\b") && !own.contains("a\\\\b"), "its session takes a backslash as it is: {own}");
    assert!(other.contains("a\\\\b"), "the server's default at sign-in: {other}");
}

#[gpui_kit::test]
fn closing_a_tab_holding_a_transaction_asks_and_one_holding_nothing_does_not(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let _a = new_tab(&ui, cx);
    let b = new_tab(&ui, cx);
    let d = new_tab(&ui, cx);
    let keys = pool(&ui, cx, id, 4, vec![(None, None), (None, None), (Some(&d), Some(Pin::Transaction))], vec![]);
    open_txn(&ui, cx, keys[2], 3, &d);
    // d holds S3 with a transaction: closing it asks.
    let before = ui.tabs(cx).len();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(ShellCommand::CloseTab, window, cx)));
    assert_eq!(ui.tabs(cx).len(), before, "it waits for the answer");
    ui.look(cx, |window, _| {
        let body = window.find("tx-guard-body").label().unwrap_or_default().to_string();
        assert!(body.starts_with("Transaction open on shop (test)."), "{body}");
        assert!(body.contains("before closing this tab"), "{body}");
    });
    // b holds nothing: it closes at once.
    ui.press(cx, "escape");
    front(&ui, cx, &b);
    let before = ui.tabs(cx).len();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(ShellCommand::CloseTab, window, cx)));
    assert_eq!(ui.tabs(cx).len(), before - 1, "a tab holding nothing closes at once");
}

#[gpui_kit::test]
fn moving_a_tab_holding_a_transaction_asks_first(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx, 4);
    let _a = new_tab(&ui, cx);
    let b = new_tab(&ui, cx);
    let keys = pool(&ui, cx, id, 4, vec![(None, None), (Some(&b), Some(Pin::Transaction))], vec![]);
    open_txn(&ui, cx, keys[1], 2, &b);
    let elsewhere = Uuid::new_v4();
    let tab = b.clone();
    let workspace = ui.workspace.clone();
    ui.act(cx, move |window, cx| workspace.update(cx, |ws, cx| ws.move_tab(&tab, elsewhere, window, cx)));
    assert_eq!(b.read_with(cx, |t, cx| t.connection(cx)), Some(id), "Cancel keeps it there until answered");
    ui.look(cx, |window, _| {
        let body = window.find("tx-guard-body").label().unwrap_or_default().to_string();
        assert!(body.contains("Commit or roll back before this tab leaves its connection. Cancel keeps it there."), "{body}");
    });
}
