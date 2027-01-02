//! Headless UI tests of the phase 3 shell: connection states in the tab, the
//! sidebar header and the status bar; restore on launch with Production
//! waiting for a click; the Production commit strip, the Uncommitted pill,
//! pending gutter marks and the open-transaction guard; the DDL question;
//! the keep-alive notice; read-only connections.
//!
//! Besides the shared test profile (`shop (test)`, which fails to connect at
//! once), these tests save a second one, `nfs-prod` (Production, read-only),
//! with a fixed id, also on a port where nothing listens. Saving it again is
//! harmless, so tests of this binary may run in any order.


use std::time::{Duration, Instant};

use crate::common::*;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::TestAppContext;
use jnana_connections::{ConnectionRegistry, SessionKey};
use jnana_db::{
    ConnectionProfile, Engine, Environment, Link, RollbackCause, SessionEvent, SessionSnapshot, TxnId, TxnInfo,
    TxnOrigin, Writes,
};
use jnana_query::txn::{RunWrites, Transactions};
use jnana_query::{GutterBadge, QueryTab};
use jnana::restore::{SavedConnection, SavedSession, SavedTab};
use uuid::Uuid;

const PROD_ID: Uuid = Uuid::from_u128(0x6e66_7370_726f_6400_0000_0000_0000_0001);

/// Saves the Production profile (idempotent) and returns its id.
fn add_prod(cx: &mut TestAppContext) -> Uuid {
    cx.update(|cx| {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.id = PROD_ID;
        p.name = "nfs-prod".into();
        p.host = "127.0.0.1".into();
        p.port = 1;
        p.database = "shop".into();
        p.environment = Some(Environment::Production);
        p.read_only = true;
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    PROD_ID
}

/// Brings back `shop (test)` and `nfs-prod` as if relaunched, Production in front.
fn restore_with_prod_in_front(ui: &Ui, cx: &mut TestAppContext) -> Uuid {
    let prod = add_prod(cx);
    let session = SavedSession {
        connections: vec![
            SavedConnection { id: profile().id, tabs: Vec::new() },
            SavedConnection { id: prod, tabs: vec![SavedTab::Table { schema: "public".into(), name: "orders".into(), state: None }] },
        ],
        front: Some(prod),
    };
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
    prod
}

fn state_label(ui: &Ui, cx: &mut TestAppContext, id: Uuid) -> String {
    ui.state_words(cx, id)
}

/// A connection that confirms commits (not Production, not read-only),
/// with a fixed id; saved again harmlessly by each test that needs it.
const CONFIRM_ID: Uuid = Uuid::from_u128(0x7368_6f70_636f_6e66_0000_0000_0000_0001);
const UPDATE: &str = "UPDATE orders SET status = 'refunded' WHERE id < 43";

fn snap(rev: u64, txn: Option<TxnInfo>) -> SessionSnapshot {
    SessionSnapshot { rev, link: Link::Connected, txn, running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None }
}

fn push(cx: &mut TestAppContext, id: Uuid, events: Vec<SessionEvent>) {
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
    cx.run_until_parked();
}

/// `shop (confirm)` in front with a simulated session (no server), and
/// its query tab.
pub(crate) fn confirming_session(ui: &Ui, cx: &mut TestAppContext) -> (Uuid, gpui_kit::Entity<QueryTab>) {
    ui.settle_connection(cx);
    ui.act(cx, |_, cx| {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.id = CONFIRM_ID;
        p.name = "shop (confirm)".into();
        p.host = "127.0.0.1".into();
        p.port = 1;
        p.database = "shop".into();
        p.confirm_commits = true;
        // One session: the strip names the connection, not a session (C1).
        p.max_sessions = 1;
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    // The registry follows the store once its event is delivered.
    ui.act(cx, |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.activate_idle(CONFIRM_ID, cx);
            c.simulate_session(CONFIRM_ID, cx);
        });
    });
    push(cx, CONFIRM_ID, vec![SessionEvent::State(snap(0, None))]);
    // A query tab of these tests' own, which they close.
    ui.press(cx, "secondary-t");
    (CONFIRM_ID, ui.front(cx))
}

/// The session publishes an open transaction holding the UPDATE (42 rows,
/// rolling back by itself in 5 min), and `tab`'s run records its writes.
pub(crate) fn open_txn(cx: &mut TestAppContext, connection: Uuid, tab: &gpui_kit::Entity<QueryTab>, marks: Vec<usize>) -> TxnId {
    let txn = TxnId::for_test(1);
    let now = Instant::now();
    let info = TxnInfo {
        id: txn,
        epoch: jnana_db::Epoch::FIRST,
        opened_by: TxnOrigin::Confirming,
        opened_at: now,
        last_activity: now,
        deadline: Some(now + Duration::from_secs(300)),
        writes: Writes::for_test(vec![UPDATE.into()]),
        rows_changed: 42,
    };
    push(cx, connection, vec![SessionEvent::TxnOpened(txn), SessionEvent::State(snap(1, Some(info)))]);
    let tab_id = tab.entity_id();
    cx.update(|cx| {
        Transactions::ensure(cx).update(cx, |t, cx| {
            let run = RunWrites { statements: vec![UPDATE.into()], marks, tab: Some(tab_id), by: None };
            t.record(SessionKey::first(connection), run, cx)
        })
    });
    cx.run_until_parked();
    txn
}

#[gpui_kit::test]
fn closing_a_connection_with_an_open_transaction_asks_and_names_the_rollback(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    open_txn(cx, id, &tab, vec![0]);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.look(cx, |window, _| assert_eq!(window.find("close-line-0").value(), Some("1 change rolls back")));
    ui.click(cx, "close-cancel");
    assert!(ui.workspace.read_with(cx, |ws, _| ws.open_connections().contains(&id)), "Cancel keeps it open");
}

#[gpui_kit::test]
fn each_state_shows_its_shape_and_words_in_the_tab_the_sidebar_and_the_status_bar(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    // Nothing listens on the test port: the server isn't answering (phase
    // 11f: ochre, named once; the header only names the connection).
    assert_eq!(state_label(&ui, cx, profile().id), "Not answering");
    ui.look(cx, |window, _| {
        assert!(!shown(window, "sidebar-connection-state"), "the header only names the connection");
        let status = window.find("status-connection-state");
        assert!(status.label().unwrap().starts_with("shop (test) isn’t answering · tried at "), "{status:?}");
        // Board CS row 6: Retry in the status bar too.
        assert!(shown(window, "status-reconnect"), "Retry beside it");
        assert!(!shown(window, "sidebar-reconnect") && !shown(window, "sidebar-edit-connection"));
    });
    // Try again: connecting again, then not answering again.
    let id = profile().id;
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.request_reconnect(id, window, cx)));
    ui.settle_connection(cx);
    assert_eq!(state_label(&ui, cx, profile().id), "Not answering");
}

#[gpui_kit::test]
fn cancel_beside_connecting_ends_it_with_no_error_and_nothing_sent(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    let tab = ui.front(cx);
    // A connect in flight after a failed one (the port answers nothing).
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connecting_for_test(id, cx)));
    cx.run_until_parked();
    ui.type_text(cx, "select 1");
    ui.press(cx, "secondary-enter");

    ui.click(cx, "connection-header-cancel");
    assert_eq!(state_label(&ui, cx, id), "Not connected", "not the earlier failure");
    ui.look(cx, |window, _| {
        assert!(!shown(window, "connection-header-cancel"));
        assert_eq!(window.find("connection-header-connect").label(), Some("Connect"));
    });
    // Connected later: the statement that waited is not sent then. (The key
    // press itself is on record; a send would start the run again.)
    let asked = ui.run_requests(cx, &tab);
    assert_eq!(asked.len(), 1, "the press, waiting for the connect");
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    cx.run_until_parked();
    assert_eq!(ui.run_requests(cx, &tab), asked, "nothing sent since");
    assert!(!tab.read_with(cx, |t, _| t.is_running()));
}

#[gpui_kit::test]
fn production_restored_at_launch_waits_for_a_click(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let prod = restore_with_prod_in_front(&ui, cx);
    // Restored, not connected, and in front: the card asks.
    assert_eq!(state_label(&ui, cx, prod), "Not connected");
    assert!(ui.workspace.read_with(cx, |ws, cx| ws.shows_restore_card(cx)));
    ui.look(cx, |window, _| {
        assert!(shown(window, "restore-card"));
        assert!(has_visible_label(window, "nfs-prod · Waits for you"));
        // The primary button has the default focus.
        assert_eq!(window.find("restore-connect-front").focused(), Some(true));
    });
    // Its table tab holds its table query until connected.
    let front = ui.front(cx);
    assert!(front.read_with(cx, |t, _| t.is_held()));
    // Connect all except Production leaves Production waiting.
    ui.click(cx, "restore-connect-others");
    ui.settle_connection(cx);
    assert_eq!(state_label(&ui, cx, prod), "Not connected");
    // The click connects it, and its tabs run again.
    ui.click(cx, "restore-connect-front");
    assert!(!front.read_with(cx, |t, _| t.is_held()));
    assert_ne!(state_label(&ui, cx, prod), "Not connected");
    assert!(!ui.workspace.read_with(cx, |ws, cx| ws.shows_restore_card(cx)));
}

#[gpui_kit::test]
fn pending_writes_show_the_pill_the_strip_and_gutter_marks_until_rolled_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    ui.type_text(cx, &format!("SELECT 1;\n{UPDATE};"));
    open_txn(cx, id, &tab, vec![1]);
    ui.look(cx, |window, _| {
        // Since phase 21 the connection header says so (the Uncommitted
        // mark and its words, a click to the Commit bar), not a tab pill.
        assert!(shown(window, "connection-header-txn"), "the connection header shows the open transaction");
        let strip = window.find("commit-strip");
        assert_eq!(strip.label(), Some("Not committed yet: only you can see this. UPDATE changed 42 rows in shop (confirm)."));
        assert!(has_visible_label(window, "Roll back") || shown(window, "commit-strip-rollback"));
        assert!(shown(window, "commit-strip-commit"));
    });
    assert_eq!(tab.read_with(cx, |t, _| t.gutter_badges()[1]), GutterBadge::Pending);
    // The countdown reads the session's deadline.
    let remaining = cx.update(|cx| Transactions::global(cx).read(cx).pending(SessionKey::first(id)).unwrap().remaining(Instant::now()).unwrap());
    assert!(remaining > Duration::from_secs(290) && remaining <= Duration::from_secs(300), "{remaining:?}");
    // No server behind the session: Roll back drops the pending commit, and with it the strip.
    ui.click(cx, "commit-strip-rollback");
    ui.look(cx, |window, _| assert!(!shown(window, "commit-strip")));
    // The header follows the session, which says the transaction ended (a
    // server would publish this after the rollback).
    push(cx, id, vec![SessionEvent::State(snap(2, None))]);
    ui.look(cx, |window, _| assert!(!shown(window, "connection-header-txn"), "the header no longer shows a transaction"));
    assert_ne!(tab.read_with(cx, |t, _| t.gutter_badges()[1]), GutterBadge::Pending);
}

#[gpui_kit::test]
fn a_pending_commit_ends_when_the_session_rolls_it_back_by_itself(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    let txn = open_txn(cx, id, &tab, vec![]);
    assert!(cx.update(|cx| Transactions::global(cx).read(cx).pending(SessionKey::first(id)).is_some()));
    // The session's own auto-rollback: the UI only follows it.
    push(
        cx,
        id,
        vec![
            SessionEvent::TxnRolledBack { txn, cause: RollbackCause::Timeout, statements: 1, rows_changed: 42 },
            SessionEvent::State(snap(2, None)),
        ],
    );
    assert!(cx.update(|cx| Transactions::global(cx).read(cx).pending(SessionKey::first(id)).is_none()));
    ui.look(cx, |window, _| assert!(!shown(window, "commit-strip")));
}

/// "Close other tabs" from a schema tab asks about the change open in a
/// query tab behind it, as closing that tab would; Cancel closes nothing.
#[gpui_kit::test]
fn close_other_tabs_asks_about_an_open_change_first(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    open_txn(cx, id, &tab, vec![]);
    // Opens the schema tab, or brings it forward.
    let show_schema = |ui: &Ui, cx: &mut TestAppContext| {
        ui.act(cx, |window, cx| {
            let intent = jnana_ui::intent::Intent::OpenSchema { connection: id, schema: "public".into(), name: "orders".into() };
            ui.workspace.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx));
        });
    };
    show_schema(&ui, cx);
    let before = ui.workspace.read_with(cx, |ws, _| ws.bar_order_ids());
    let schema = *before.last().expect("the schema tab");
    let close_others = |ui: &Ui, cx: &mut TestAppContext| {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(jnana::ShellCommand::CloseOtherTabs, window, cx)));
    };
    close_others(&ui, cx);
    ui.click(cx, "tx-guard-cancel");
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.bar_order_ids()), before, "nothing closed");
    assert!(cx.update(|cx| Transactions::global(cx).read(cx).pending(SessionKey::first(id)).is_some()));

    // The question left the tab it asked about in front.
    show_schema(&ui, cx);
    close_others(&ui, cx);
    ui.click(cx, "tx-guard-rollback");
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.bar_order_ids()), vec![schema], "the schema tab alone");
}

/// A change Roll back has just ended, which the session still publishes, is
/// not asked about again.
#[gpui_kit::test]
fn a_change_just_ended_is_not_asked_about_again(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    open_txn(cx, id, &tab, vec![]);
    cx.update(|cx| Transactions::ensure(cx).update(cx, |t, cx| t.simulate_end_unpublished(SessionKey::first(id), cx)));
    ui.press(cx, "secondary-w");
    ui.look(cx, |window, _| assert!(!shown(window, "tx-guard-body")));
    assert!(!ui.tabs(cx).contains(&tab), "closed");
}

/// A COMMIT under way is asked about first, as closing its tab alone does:
/// no Roll back is offered for it.
#[gpui_kit::test]
fn close_other_tabs_asks_about_a_commit_under_way(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    open_txn(cx, id, &tab, vec![]);
    ui.press(cx, "secondary-t");
    cx.update(|cx| Transactions::ensure(cx).update(cx, |t, cx| t.simulate_commit_under_way(SessionKey::first(id), cx)));
    let before = ui.tabs(cx);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(jnana::ShellCommand::CloseOtherTabs, window, cx)));
    ui.look(cx, |window, _| {
        let body = window.find("tx-guard-body").label().unwrap_or_default().to_string();
        assert!(body.contains("unknown") && !shown(window, "tx-guard-rollback"), "{body}");
    });
    ui.click(cx, "tx-guard-cancel");
    assert_eq!(ui.tabs(cx), before);
}

#[gpui_kit::test]
fn closing_with_writes_pending_asks_with_cancel_focused(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    open_txn(cx, id, &tab, vec![]);
    ui.press(cx, "secondary-w");
    ui.look(cx, |window, _| {
        let body = window.find("tx-guard-body").label().unwrap_or_default().to_string();
        assert!(
            body.starts_with("Transaction open on shop (confirm). Commit or roll back before closing this tab. Cancel keeps it open. Otherwise it is undone in 4:5")
                || body.ends_with("in 5:00 unless you commit."),
            "{body}"
        );
        assert_eq!(window.find("tx-guard-cancel").focused(), Some(true), "Cancel has the default focus, never Commit");
        assert!(shown(window, "tx-guard-rollback") && shown(window, "tx-guard-commit"));
    });
    // Cancel keeps the tab and the pending commit.
    ui.press(cx, "enter");
    assert!(ui.tabs(cx).contains(&tab));
    assert!(cx.update(|cx| Transactions::global(cx).read(cx).pending(SessionKey::first(id)).is_some()));
    // Roll back, then the tab closes.
    ui.press(cx, "secondary-w");
    ui.click(cx, "tx-guard-rollback");
    assert!(!ui.tabs(cx).contains(&tab));
}

#[gpui_kit::test]
fn the_guards_answer_never_covers_a_transaction_opened_since(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    let a = open_txn(cx, id, &tab, vec![]);
    ui.press(cx, "secondary-w");
    // While the dialog is up, A ends and B opens (another run on the connection).
    let b = TxnId::for_test(2);
    let now = Instant::now();
    let info = TxnInfo {
        id: b,
        epoch: jnana_db::Epoch::FIRST,
        opened_by: TxnOrigin::Implicit,
        opened_at: now,
        last_activity: now,
        deadline: None,
        writes: Writes::for_test(vec![UPDATE.into()]),
        rows_changed: 1,
    };
    push(
        cx,
        id,
        vec![
            SessionEvent::TxnRolledBack { txn: a, cause: RollbackCause::Timeout, statements: 1, rows_changed: 42 },
            SessionEvent::TxnOpened(b),
            SessionEvent::State(snap(2, Some(info))),
        ],
    );
    // Rolling back A, as answered, does not close the tab with B open.
    ui.click(cx, "tx-guard-rollback");
    assert!(ui.tabs(cx).contains(&tab));
    assert!(cx.update(|cx| Transactions::global(cx).read(cx).open(SessionKey::first(id)).is_some_and(|p| p.id() == b)));
}

#[gpui_kit::test]
fn implicit_commit_ddl_asks_before_it_runs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let ran = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = ran.clone();
    ui.act(cx, move |window, cx| {
        let verb = jnana_db::gate::implicit_commit_verb("ALTER TABLE disputes ADD reviewed_by VARCHAR2(30)");
        jnana_query::txn::confirm_implicit_commit(&verb, Engine::Oracle, "nfs-ora (Production)", window, cx, move |_, _| {
            flag.set(true)
        });
    });
    ui.look(cx, |window, _| {
        assert_eq!(
            window.find("implicit-commit-body").label(),
            Some("ALTER TABLE commits immediately on Oracle and can’t be rolled back. Run it on nfs-ora (Production)?")
        );
        assert_eq!(window.find("implicit-commit-cancel").focused(), Some(true));
    });
    ui.click(cx, "implicit-commit-run");
    assert!(ran.get());
}

/// Tabs until `id` has the focus.
fn tab_to(ui: &Ui, cx: &mut TestAppContext, id: &'static str) {
    for _ in 0..8 {
        if ui.look(cx, |window, _| window.find(id).focused()) == Some(true) {
            return;
        }
        ui.press(cx, "tab");
    }
    panic!("Tab never reaches {id}");
}

/// A connection of `engine` with a simulated session (no server), the
/// user's terminal on it in front, and a transaction of theirs open there
/// with no write counted.
fn terminal_with_an_empty_transaction(ui: &Ui, cx: &mut TestAppContext, engine: Engine) -> gpui_kit::Entity<jnana_terminal::TerminalTab> {
    ui.settle_connection(cx);
    let mut p = ConnectionProfile::new(engine);
    p.name = "users shop".into();
    p.host = "127.0.0.1".into();
    p.port = 1;
    p.database = "shop".into();
    let id = p.id;
    ui.act(cx, |_, cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    ui.act(cx, |_, cx| {
        _ = Transactions::ensure(cx);
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.activate_idle(id, cx);
            c.simulate_session(id, cx);
        });
    });
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.open_terminal(Some(id), window, cx)));
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("the terminal");
    cx.update(|cx| terminal.update(cx, |t, _| t.force_session_key_for_test(SessionKey::first(id))));
    let txn = TxnId::for_test(3);
    let now = Instant::now();
    let info = TxnInfo {
        id: txn,
        epoch: jnana_db::Epoch::FIRST,
        opened_by: TxnOrigin::User,
        opened_at: now,
        last_activity: now,
        deadline: None,
        writes: Writes::for_test(Vec::new()),
        rows_changed: 0,
    };
    push(cx, id, vec![SessionEvent::TxnOpened(txn), SessionEvent::State(snap(1, Some(info)))]);
    terminal
}

/// What the open-transaction question says, when it is up.
fn asked(ui: &Ui, cx: &mut TestAppContext) -> Option<String> {
    ui.look(cx, |window, _| {
        shown(window, "tx-guard-body").then(|| window.find("tx-guard-body").label().map(|l| l.to_string()).unwrap_or_default())
    })
}

/// MySQL and MariaDB never say whether a transaction wrote: one with nothing
/// counted is asked about like one with a write, and no write is claimed.
#[gpui_kit::test]
fn quitting_over_a_mysql_transaction_with_nothing_counted_asks(cx: &mut TestAppContext) {
    let ui = boot(cx);
    terminal_with_an_empty_transaction(&ui, cx, Engine::MySql);
    ui.press(cx, "secondary-q");
    let said = asked(&ui, cx).expect("the question");
    assert!(said.contains("Whether it holds changes isn’t known.") && !said.contains("1 write"), "{said}");
    assert!(!cx.update(|cx| jnana::quit_requested(cx)));
}

#[gpui_kit::test]
fn closing_the_tab_of_a_mysql_transaction_with_nothing_counted_says_it_isnt_known(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let terminal = terminal_with_an_empty_transaction(&ui, cx, Engine::MySql);
    ui.press(cx, "secondary-w");
    let said = asked(&ui, cx).expect("the question");
    assert!(said.contains("Whether it holds changes isn’t known."), "{said}");
    assert!(ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs().contains(&terminal)), "nothing closed yet");
}

#[gpui_kit::test]
fn quitting_over_postgres_transaction_with_nothing_written_does_not_ask(cx: &mut TestAppContext) {
    let ui = boot(cx);
    terminal_with_an_empty_transaction(&ui, cx, Engine::Postgres);
    ui.press(cx, "secondary-q");
    assert_eq!(asked(&ui, cx), None);
    assert!(cx.update(|cx| jnana::quit_requested(cx)));
}

/// An automatic rollback, or a lost server, of a MySQL transaction with
/// nothing counted is said too, in words that claim neither.
#[gpui_kit::test]
fn a_mysql_rollback_nobody_asked_for_says_it_isnt_known_what_it_held(cx: &mut TestAppContext) {
    let ui = boot(cx);
    for cause in [RollbackCause::Timeout, RollbackCause::SessionLost] {
        let terminal = terminal_with_an_empty_transaction(&ui, cx, Engine::MySql);
        let id = cx.update(|cx| terminal.read(cx).session_key()).expect("its session").connection;
        push(cx, id, vec![SessionEvent::TxnRolledBack { txn: TxnId::for_test(3), cause, statements: 0, rows_changed: 0 }, SessionEvent::State(snap(2, None))]);
        let said = cx.update(|cx| terminal.read(cx).rolled_back_note().map(|n| n.text.clone())).expect("the line");
        assert!(said.contains("whether it held changes isn’t known"), "{said}");
    }
}

#[gpui_kit::test]
fn a_query_tab_is_told_of_a_mysql_idle_rollback_with_nothing_counted(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let terminal = terminal_with_an_empty_transaction(&ui, cx, Engine::MySql);
    let id = cx.update(|cx| terminal.read(cx).session_key()).expect("its session").connection;
    ui.press(cx, "secondary-t");
    let tab = ui.front(cx);
    let ended = SessionEvent::TxnRolledBack { txn: TxnId::for_test(3), cause: RollbackCause::Timeout, statements: 0, rows_changed: 0 };
    push(cx, id, vec![ended, SessionEvent::State(snap(2, None))]);
    let rows = cx.update(|cx| tab.update(cx, |t, cx| t.not_sent_text_for_test(cx)));
    assert!(rows.iter().any(|r| r.contains("Whether it held changes isn’t known.")), "{rows:?}");
}

/// The open-transaction question, answered with `key` on each button.
fn the_guard_takes(cx: &mut TestAppContext, key: &str) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    open_txn(cx, id, &tab, vec![]);
    let pending = |cx: &mut TestAppContext| cx.update(|cx| Transactions::global(cx).read(cx).pending(SessionKey::first(id)).is_some());

    ui.press(cx, "secondary-w");
    tab_to(&ui, cx, "tx-guard-cancel");
    ui.press(cx, key);
    ui.look(cx, |window, _| assert!(!shown(window, "tx-guard-commit")));
    assert!(ui.tabs(cx).contains(&tab) && pending(cx), "{key} on Cancel changes nothing");

    ui.press(cx, "secondary-w");
    tab_to(&ui, cx, "tx-guard-commit");
    ui.press(cx, key);
    // The simulated session has no server: the COMMIT is asked for, fails,
    // and the tab stays. Before, the question closed and nothing was asked.
    assert!(!pending(cx), "{key} on Commit answers");
    assert!(ui.tabs(cx).contains(&tab));
}

#[gpui_kit::test]
fn enter_on_the_guards_buttons_presses_them(cx: &mut TestAppContext) {
    the_guard_takes(cx, "enter");
}

#[gpui_kit::test]
fn space_on_the_guards_buttons_presses_them(cx: &mut TestAppContext) {
    the_guard_takes(cx, "space");
}

#[gpui_kit::test]
fn enter_and_space_on_the_guards_roll_back_roll_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    open_txn(cx, id, &tab, vec![]);
    ui.press(cx, "secondary-w");
    tab_to(&ui, cx, "tx-guard-rollback");
    ui.press(cx, "enter");
    assert!(!ui.tabs(cx).contains(&tab), "rolled back, so the tab closes");
}

#[gpui_kit::test]
fn the_implicit_commit_question_takes_enter_and_space_on_its_buttons(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let ran = std::rc::Rc::new(std::cell::Cell::new(0));
    let ask = |cx: &mut TestAppContext| {
        let flag = ran.clone();
        ui.act(cx, move |window, cx| {
            let verb = jnana_db::gate::implicit_commit_verb("ALTER TABLE disputes ADD reviewed_by VARCHAR2(30)");
            jnana_query::txn::confirm_implicit_commit(&verb, Engine::Oracle, "nfs-ora (Production)", window, cx, move |_, _| flag.set(flag.get() + 1));
        });
    };
    let open = |cx: &mut TestAppContext| ui.look(cx, |window, _| shown(window, "implicit-commit-run"));
    for (n, key) in ["enter", "space"].into_iter().enumerate() {
        ask(cx);
        ui.press(cx, key);
        assert_eq!((ran.get(), open(cx)), (n, false), "{key} on the focused Cancel");
        ask(cx);
        tab_to(&ui, cx, "implicit-commit-run");
        ui.press(cx, key);
        assert_eq!((ran.get(), open(cx)), (n + 1, false), "{key} on Run");
    }
}

/// The close question, answered with `key` on each button.
fn the_close_question_takes(cx: &mut TestAppContext, key: &str) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    open_txn(cx, id, &tab, vec![0]);
    let ask = |cx: &mut TestAppContext| ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    let open = |cx: &mut TestAppContext| ui.workspace.read_with(cx, |ws, _| ws.open_connections().contains(&id));

    ask(cx);
    // Enter with the focus on no button says nothing.
    ui.press(cx, "enter");
    ui.look(cx, |window, _| assert!(shown(window, "close-go"), "still asking"));
    assert!(open(cx));
    tab_to(&ui, cx, "close-cancel");
    ui.press(cx, key);
    ui.look(cx, |window, _| assert!(!shown(window, "close-go")));
    assert!(open(cx), "{key} on Cancel");

    ask(cx);
    tab_to(&ui, cx, "close-go");
    ui.press(cx, key);
    assert!(!open(cx), "{key} on Close connection");
}

#[gpui_kit::test]
fn enter_on_the_close_questions_buttons_presses_them(cx: &mut TestAppContext) {
    the_close_question_takes(cx, "enter");
}

#[gpui_kit::test]
fn space_on_the_close_questions_buttons_presses_them(cx: &mut TestAppContext) {
    the_close_question_takes(cx, "space");
}

#[gpui_kit::test]
fn a_reconnected_session_says_once_that_the_statement_did_not_run(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let tab = ui.front(cx);
    let t = tab.clone();
    ui.act(cx, move |_, cx| t.update(cx, |t, cx| t.note_reconnected("nfs-prod", cx)));
    ui.look(cx, |window, _| {
        assert_eq!(
            window.find("session-notice").label(),
            Some("Reconnected to nfs-prod. Your last statement did not run; run it again.")
        );
        assert!(shown(window, "session-notice-run"));
    });
    ui.click(cx, "session-notice-dismiss");
    ui.look(cx, |window, _| assert!(!shown(window, "session-notice")));
    assert!(tab.read_with(cx, |t, _| t.session_notice().is_none()));
}

#[gpui_kit::test]
fn restored_table_tabs_run_their_query_only_once_shown(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let prod = add_prod(cx);
    let table = |name: &str| SavedTab::Table { schema: "public".into(), name: name.into(), state: None };
    let session = SavedSession {
        connections: vec![
            SavedConnection { id: profile().id, tabs: Vec::new() },
            SavedConnection { id: prod, tabs: vec![table("orders"), table("customers"), table("products")] },
        ],
        front: Some(prod),
    };
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
    ui.look(cx, |_, _| ());
    cx.run_until_parked();

    let front = ui.front(cx);
    let tabs: Vec<_> = ui.tabs(cx).into_iter().filter(|t| t.read_with(cx, |t, _| t.is_table_tab())).collect();
    assert_eq!(tabs.len(), 3, "the three restored table tabs");
    for tab in &tabs {
        let asked = ui.run_requests(cx, tab).len();
        if *tab == front {
            assert_eq!(asked, 1, "the tab in front runs its table query");
        } else {
            assert_eq!(asked, 0, "{}: a tab not yet shown runs nothing", ui.title(cx, tab));
            assert!(tab.read_with(cx, |t, _| t.waits_to_be_shown()));
        }
    }

    // Brought forward, a hidden one runs, once.
    let hidden = tabs.iter().find(|t| **t != front).cloned().expect("a hidden table tab");
    let target = hidden.read_with(cx, |t, _| t.table_target().cloned()).expect("a table tab");
    let ws = ui.workspace.clone();
    let (schema, name) = (target.schema().to_string(), target.name().to_string());
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&jnana_ui::intent::Intent::OpenTable { connection: prod, schema: schema.into(), name: name.into() }, window, cx)));
    assert_eq!(ui.front(cx), hidden);
    ui.look(cx, |_, _| ());
    cx.run_until_parked();
    ui.look(cx, |_, _| ());
    cx.run_until_parked();
    assert_eq!(ui.run_requests(cx, &hidden).len(), 1, "shown, it runs its table query once");
    assert!(!hidden.read_with(cx, |t, _| t.waits_to_be_shown()));
}

#[gpui_kit::test]
fn a_read_only_connection_says_so_and_disables_edit(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let prod = add_prod(cx);
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&jnana_ui::intent::Intent::OpenTable { connection: prod, schema: "public".into(), name: "orders".into() }, window, cx)));
    // The status bar says it after the name, in every tab kind; a table tab
    // has no line of its own for it.
    ui.look(cx, |window, _| {
        let word = window.find("status-read-only");
        assert_eq!(word.label(), Some("Read-only"));
        assert_eq!(word.role(), Some(gpui_kit::Role::Label), "a screen reader says it");
        // Where the state's own words say the name, the word stands alone.
        if let Some(name) = window.try_find("status-connection-name") {
            assert!(word.bounds().left() >= name.bounds().right(), "after the name: {:?} {:?}", name.bounds(), word.bounds());
        }
        assert!(window.try_find("path-read-only").is_none());
    });
    let tab = ui.front(cx);
    let availability = tab.read_with(cx, |t, cx| t.results_controls().read(cx).edit_availability(cx));
    let availability = format!("{availability:?}");
    assert!(availability.starts_with("Disabled") && availability.contains("nfs-prod is read-only, so rows can’t be edited."), "{availability}");
    // A query tab keeps its own word on the path line too.
    ui.press(cx, "secondary-t");
    ui.look(cx, |window, _| assert!(window.try_find("status-read-only").is_some() && window.try_find("path-read-only").is_some()));
}

#[gpui_kit::test]
fn the_header_menu_reconnects_and_offers_edit_and_duplicate(cx: &mut TestAppContext) {
    // Phase 21: the connection tab's menu is the connection header's ▾
    // (the switcher), whose last part is the current connection's commands;
    // Close connection is the menu's last line.
    let ui = boot(cx);
    ui.settle_connection(cx);
    ui.click(cx, "connection-switcher");
    ui.look(cx, |window, _| {
        let edit = format!("Edit {PROFILE_NAME}…");
        for label in ["Reconnect", edit.as_str(), "Duplicate connection…", "Close connection"] {
            assert!(has_visible_label(window, label), "{label}");
        }
    });
}

const STG_ID: Uuid = Uuid::from_u128(0x6e66_7373_7467_0000_0000_0000_0000_0001);

/// Brings back `shop (test)` and `nfs-stg` (Staging), Staging in front.
fn restore_with_staging_in_front(ui: &Ui, cx: &mut TestAppContext) {
    cx.update(|cx| {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.id = STG_ID;
        p.name = "nfs-stg".into();
        p.host = "127.0.0.1".into();
        p.port = 1;
        p.database = "shop".into();
        p.environment = Some(Environment::Staging);
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    let session = SavedSession {
        connections: vec![
            SavedConnection { id: profile().id, tabs: Vec::new() },
            SavedConnection { id: STG_ID, tabs: vec![SavedTab::Table { schema: "public".into(), name: "orders".into(), state: None }] },
        ],
        front: Some(STG_ID),
    };
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
}

/// Canvas 6.16 v14, as phase 21 left it: the connection strip is gone (the
/// connection header names the connection), so one line, on the selected
/// document tab, in the front connection's environment colour (one colour,
/// from one place), muted while the window is inactive.
fn assert_tab_lines(ui: &Ui, cx: &mut TestAppContext, env: Environment, expected: fn(&gpui_kit::component::Theme) -> gpui_kit::Hsla) {
    let ws = ui.workspace.clone();
    ui.look(cx, |window, cx| {
        let visible: Vec<_> = window.find_all(jnana_ui::ACTIVE_TAB_LINE_ID).into_iter().filter(|e| e.visible()).collect();
        assert_eq!(visible.len(), 1, "only the selected document tab has a line");
        let ws = ws.read(cx);
        assert_eq!(ws.front_environment(cx), Some(env));
        let theme = cx.theme().clone();
        assert_eq!(jnana_ui::tab_line_env_color(Some(env), cx), expected(&theme), "{env:?}");
        let now = if window.is_window_active() { expected(&theme) } else { theme.muted_foreground };
        assert_eq!(ws.active_tab_line_color(window, cx), now, "both bars draw this colour");
    });
}

#[gpui_kit::test]
fn the_tab_lines_take_the_front_environment_colour(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    restore_with_prod_in_front(&ui, cx);
    assert_tab_lines(&ui, cx, Environment::Production, |t| t.danger);
    restore_with_staging_in_front(&ui, cx);
    assert_tab_lines(&ui, cx, Environment::Staging, |t| t.warning);
    cx.update(|cx| {
        assert_eq!(jnana_ui::tab_line_env_color(Some(Environment::Local), cx), cx.theme().ring);
        assert_eq!(jnana_ui::tab_line_env_color(None, cx), cx.theme().ring);
    });
}

/// ⇧F10 in the Connections panel opens the selected row's menu.
#[gpui_kit::test]
fn shift_f10_opens_the_selected_connections_menu(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    ui.act(cx, |window, cx| window.dispatch_action(Box::new(jnana_ui::actions::ShowConnectionsView), cx));
    let shows = |ui: &Ui, cx: &mut TestAppContext| ui.look(cx, |w, _| has_visible_label(w, "Copy connection string"));
    ui.press(cx, "down");
    assert!(!shows(&ui, cx));
    ui.press(cx, "shift-f10");
    assert!(shows(&ui, cx));
    ui.press(cx, "escape");
    assert!(!shows(&ui, cx));
}

/// The Connections panel: "Production" stays whole and the name gives way;
/// a narrow panel says "Prod", so that the name keeps its room.
#[gpui_kit::test]
fn a_narrow_connections_panel_shortens_the_environment_word(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let prod = add_prod(cx);
    ui.act(cx, |window, cx| window.dispatch_action(Box::new(jnana_ui::actions::ShowConnectionsView), cx));
    let word = |ui: &Ui, cx: &mut TestAppContext| {
        ui.workspace.update(cx, |_, cx| cx.notify());
        ui.look(cx, |w, _| {
            let env = w.find(gpui_kit::ElementId::Name(format!("connections-page-conn-{prod}-env").into()));
            assert_eq!(env.label(), Some("Production"), "always its full name for assistive technology");
            env.bounds().size.width
        })
    };
    cx.update(|cx| jnana_ui::PaneLayout::update(cx, |l| l.set_sidebar_width(gpui_kit::px(300.))));
    let whole = word(&ui, cx);
    cx.update(|cx| jnana_ui::PaneLayout::update(cx, |l| l.set_sidebar_width(gpui_kit::px(200.))));
    let short = word(&ui, cx);
    assert!(short < whole * 0.7, "{short:?} narrow, {whole:?} wide");
    cx.update(|cx| jnana_ui::PaneLayout::update(cx, |l| l.set_sidebar_width(gpui_kit::px(300.))));
}

/// An open connection whose tunnel says nothing is not shown as working in
/// the Connections panel either.
#[gpui_kit::test]
fn a_silent_tunnel_is_said_on_the_panels_row(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_tunnel_silent_for_test(id, true, cx)));
    ui.press(cx, "secondary-shift-o");
    ui.look(cx, |w, _| {
        let row = w.find(gpui_kit::SharedString::from(format!("connections-page-open-{id}"))).label().map(str::to_string);
        assert!(row.as_deref().is_some_and(|l| l.ends_with("not answering")), "{row:?}");
    });
}

/// Reconnect over a change on a session the server has stopped answering:
/// asked first, saying it gives the change up, and Cancel reconnects
/// nothing.
#[gpui_kit::test]
fn reconnect_asks_before_giving_up_a_change_on_a_silent_session(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    let silent = jnana_db::SilentSession {
        session: jnana_db::SessionId::FIRST,
        epoch: jnana_db::Epoch::FIRST,
        txn: None,
        open: true,
    };
    ui.act(cx, move |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_silent_sessions_for_test(id, vec![silent], cx)));
    let before = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id));
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.request_reconnect(id, window, cx)));
    ui.look(cx, |window, _| {
        let body = window.find("tx-guard-body").label().unwrap_or_default().to_string();
        assert!(body.contains("isn’t answering") && body.contains("Reconnect gives it up"), "{body}");
    });
    ui.click(cx, "tx-guard-cancel");
    ui.look(cx, |window, _| assert!(!shown(window, "tx-guard-body")));
    assert_eq!(cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id)), before);
}

/// Two tabs with a change open on one silent SSH tunnel: a tab's own
/// Reconnect (the registry's, asking nothing itself) gets one question for
/// both, and Cancel gives up neither.
#[gpui_kit::test]
fn a_reconnect_on_a_silent_tunnel_asks_once_for_every_open_change(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    let open = |n: u8| jnana_db::SilentSession {
        session: jnana_db::SessionId::new(n),
        epoch: jnana_db::Epoch::FIRST,
        txn: None,
        open: true,
    };
    ui.act(cx, move |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.set_tunnel_silent_for_test(id, true, cx);
            c.set_silent_sessions_for_test(id, vec![open(1), open(2)], cx);
        })
    });
    let before = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id));
    ui.act(cx, move |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.reconnect(id, jnana_connections::Asked::ByPerson, cx))
    });
    ui.look(cx, |window, _| {
        let body = window.find("tx-guard-body").label().unwrap_or_default().to_string();
        assert!(body.starts_with("2 tabs have open changes on ") && body.contains("Reconnect gives it up"), "{body}");
    });
    ui.click(cx, "tx-guard-cancel");
    ui.look(cx, |window, _| assert!(!shown(window, "tx-guard-body")));
    assert_eq!(cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id)), before);
    assert_eq!(cx.update(|cx| ConnectionRegistry::global(cx).read(cx).silent_sessions(id).len()), 2);
}

/// Closing over a Commit that waits for a silent server: it is said not to
/// have been sent, never that its outcome will be unknown.
#[gpui_kit::test]
fn closing_over_a_waiting_commit_says_it_was_not_sent(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    open_txn(cx, id, &tab, vec![]);
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_commit_unsent_for_test(SessionKey::first(id), cx)));
    ui.press(cx, "secondary-w");
    ui.look(cx, |window, _| {
        let body = window.find("tx-guard-body").label().unwrap_or_default().to_string();
        assert!(body.contains("It hasn’t been sent") && !body.contains("unknown"), "{body}");
    });
    ui.click(cx, "tx-guard-cancel");
    assert!(ui.tabs(cx).contains(&tab));
}

/// Close connection over that Commit says the same.
#[gpui_kit::test]
fn closing_the_connection_over_a_waiting_commit_says_it_was_not_sent(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    open_txn(cx, id, &tab, vec![]);
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_commit_unsent_for_test(SessionKey::first(id), cx)));
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.look(cx, |window, _| {
        let line = window.find("close-line-0").value().unwrap_or_default().to_string();
        assert!(line.starts_with("A commit is waiting") && line.contains("It hasn’t been sent") && !line.contains("unknown"), "{line}");
    });
}

/// An open change takes the header's line, and a silent tunnel is still said:
/// beside it where there's room, in its tooltip and name always.
#[gpui_kit::test]
fn the_header_says_not_answering_beside_an_open_change(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    open_txn(cx, id, &tab, vec![1]);
    let silent = |silent: bool, cx: &mut TestAppContext| {
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_tunnel_silent_for_test(id, silent, cx)));
        cx.run_until_parked();
    };
    let header = |ui: &Ui, cx: &mut TestAppContext| {
        ui.look(cx, |w, _| {
            let named = w.find("connection-header-txn").label().unwrap_or_default().contains("Not answering");
            (named, w.try_find("connection-header-txn-silent").is_some())
        })
    };
    assert_eq!(header(&ui, cx), (false, false));
    silent(true, cx);
    assert_eq!(header(&ui, cx), (true, true));
    cx.update(|cx| jnana_ui::PaneLayout::update(cx, |l| l.set_sidebar_width(gpui_kit::px(200.))));
    assert_eq!(header(&ui, cx), (true, false), "narrow: in its tooltip and name");
    silent(false, cx);
    assert_eq!(header(&ui, cx), (false, false));
}

/// A database saved while the connection is open (a change in it, say) isn't
/// named above the editor until the connection is opened on it.
#[gpui_kit::test]
fn the_path_names_the_database_the_session_is_on(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = confirming_session(&ui, cx);
    open_txn(cx, id, &tab, vec![1]);
    let named = |ui: &Ui, cx: &mut TestAppContext| ui.look(cx, |w, _| w.find("path-database").label().map(str::to_string));
    assert_eq!(named(&ui, cx).as_deref(), Some("shop"));
    ui.act(cx, |_, cx| {
        let store = jnana_connections::ProfileStore::global(cx);
        let mut p = store.read(cx).profile(id).cloned().expect("saved");
        p.database = "reporting".into();
        store.update(cx, |s, cx| s.save(p, cx));
    });
    assert_eq!(named(&ui, cx).as_deref(), Some("shop"), "the session is still on it");
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    assert_eq!(named(&ui, cx).as_deref(), Some("reporting"), "opened again");
}

/// Every button of the header, the tab's strip, the connect box and the
/// panel's row that reaches back into the window or the registry, pressed as
/// a person presses it: none may update the window from inside its own update.
#[gpui_kit::test]
fn every_connection_button_can_be_pressed(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    let refused = |ui: &Ui, cx: &mut TestAppContext| {
        ui.act(cx, |_, cx| {
            let why = "password authentication failed for user \"postgres\"";
            ConnectionRegistry::global(cx).update(cx, |r, cx| r.fail_for_test(id, why, std::time::SystemTime::now(), cx));
        });
    };
    // The header's Enter password… and Retry.
    refused(&ui, cx);
    ui.click(cx, "connection-header-connect");
    ui.press(cx, "escape");
    ui.click(cx, "connection-header-action-1");
    ui.settle_connection(cx);
    // Cancel beside "Connecting to …".
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connecting_for_test(id, cx)));
    ui.click(cx, "connection-header-cancel");

    // The box over the tabs: Try again, Copy details, Hide steps, Stop.
    let steps = |state: jnana_db::SshStepState| vec![jnana_db::SshStep { label: "SSH app@bastion.example.com:22".into(), state }];
    let failed = || jnana_db::SshStepState::Failed { detail: "Password refused".into(), help: "Refused.".into(), said: None, ms: 4 };
    refused(&ui, cx);
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.set_connect_steps_for_test(id, steps(failed()), cx)));
    ui.click(cx, "connect-box-steps-0-fix");
    ui.settle_connection(cx);
    refused(&ui, cx);
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.set_connect_steps_for_test(id, steps(failed()), cx)));
    ui.click(cx, "connect-box-copy");
    ui.click(cx, "connect-box-hide");
    ui.act(cx, |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |r, cx| {
            r.connecting_for_test(id, cx);
            r.set_connect_steps_for_test(id, steps(jnana_db::SshStepState::Running { said: None }), cx);
        })
    });
    ui.click(cx, "connect-box-stop");

    // The header's Retry of a tunnel that isn't answering.
    ui.act(cx, |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |r, cx| {
            r.simulate_session(id, cx);
            r.set_tunnel_silent_for_test(id, true, cx);
        })
    });
    ui.click(cx, "connection-header-connect");
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.set_tunnel_silent_for_test(id, false, cx)));

    // Answer…, in the header, the strip and the panel's row.
    let asks = |ui: &Ui, cx: &mut TestAppContext| {
        ui.act(cx, |_, cx| {
            let waiting = jnana_db::SshWaiting {
                id: 41,
                profile: id,
                connection: PROFILE_NAME.into(),
                question: jnana_db::SshQuestion::NewServer {
                    server: jnana_db::SshServer { host: "bastion.example.com".into(), port: 22, reached: "directly".into(), hop: 0 },
                    key_type: "ED25519".into(),
                    fingerprint: "SHA256:made-up".into(),
                    known_hosts: "/home/dana/.ssh/known_hosts".into(),
                },
                live: false,
                stopped: false,
            };
            jnana_connections::SshAsks::global(cx).update(cx, |asks, cx| {
                asks.stand_in(vec![waiting], std::rc::Rc::new(|_, _| Ok(jnana_db::SshAnswered::Sent)), std::rc::Rc::new(|_| {}), cx);
            });
        });
    };
    let row = gpui_kit::SharedString::from(format!("connections-page-open-{id}-answer"));
    // A card takes no answer for a moment after it opens, and stays on screen
    // for a moment after it closes (its fade).
    let settle = |ui: &Ui, cx: &mut TestAppContext| {
        ui.look(cx, |_, _| ());
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        ui.look(cx, |_, _| ());
    };
    let header = gpui_kit::SharedString::from("connection-header-answer");
    // Cancel by the mouse first: the last one leaves the tabs for the page.
    for (button, cancel) in [(header.clone(), true), (header, false), ("ssh-strip-answer".into(), false), (row, false)] {
        asks(&ui, cx);
        if button.starts_with("connections-page") {
            ui.press(cx, "secondary-shift-o");
        }
        ui.click(cx, button.clone());
        ui.look(cx, |w, _| assert!(shown(w, "ssh-card"), "{button} opens the card"));
        settle(&ui, cx);
        if cancel {
            ui.click(cx, "ssh-card-quiet");
        } else {
            ui.press(cx, "escape");
        }
        settle(&ui, cx);
        ui.look(cx, |w, _| assert!(!shown(w, "ssh-card"), "{button}: the card closes"));
    }
}

/// After a tunnel's failure the box has the one Try again, and the Database
/// panel blames the SSH host, not the database's server.
#[gpui_kit::test]
fn a_failed_tunnel_has_one_try_again_and_blames_its_own_host(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    ui.act(cx, |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |r, cx| {
            r.fail_for_test(id, "bastion.example.com refused the sign-in. Check the user and the key or password for this host.", std::time::SystemTime::now(), cx);
            r.set_failed_by_for_test(id, jnana_db::Speaker::Ssh, cx);
            let state = jnana_db::SshStepState::Failed { detail: "Password refused".into(), help: String::new(), said: None, ms: 4 };
            r.set_connect_steps_for_test(id, vec![jnana_db::SshStep { label: "SSH app@bastion.example.com:22".into(), state }], cx);
        })
    });
    ui.press(cx, "secondary-shift-d");
    let others = |ui: &Ui, cx: &mut TestAppContext| {
        ui.look(cx, |w, _| (shown(w, "explorer-retry-connect"), shown(w, "connection-header-action-1"), shown(w, "status-action-1")))
    };
    ui.look(cx, |w, _| {
        assert_eq!(w.find("explorer-connect-cause").label(), Some("bastion.example.com refused the sign-in."));
        assert!(shown(w, "connect-box-steps-0-fix"), "the box's Try again");
        assert!(shown(w, "explorer-enter-password"), "asks the tunnel's question");
    });
    assert_eq!(others(&ui, cx), (false, false, false), "the other places give way");
    ui.click(cx, "connect-box-hide");
    let (panel, header, _) = others(&ui, cx);
    assert!(panel && header, "put away, they offer it again");
}

/// The header's tooltip goes with the state it spoke of: after Cancel,
/// "Connecting to …" doesn't stay over "Not connected".
#[gpui_kit::test]
fn the_headers_tooltip_goes_with_its_state(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connecting_for_test(id, cx)));
    let tip = ui.look(cx, |w, _| {
        let said = w.find("connection-header-state").label().unwrap_or_default().to_string();
        assert!(said.starts_with("Connecting to "), "{said}");
        gpui_kit::SharedString::from(format!("tip-{said}"))
    });
    ui.look(cx, |w, _| assert!(shown(w, tip.clone()), "the tooltip's box is named by the state"));
    ui.click(cx, "connection-header-cancel");
    ui.look(cx, |w, _| assert!(!shown(w, tip.clone()), "gone with it, and its open tooltip with it"));
}

/// An agent holds the connection in front while another waits for you: they
/// share line 2, the agent's mark alone (its name in the tooltip, never cut
/// to a letter) and "1 other needs you" whole, down to the narrowest panel.
#[gpui_kit::test]
fn the_agents_name_never_covers_the_others_that_need_you(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    let other = add_prod(cx);
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.open_connection(other, window, cx)));
    let tab = ui.front(cx);
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(other, cx)));
    push(cx, other, vec![SessionEvent::State(snap(0, None))]);
    open_txn(cx, other, &tab, vec![1]);
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.switch_connection(id, window, cx)));
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    cx.update(|cx| jnana::agents::hold_for_test("CardBot the very thorough reviewer", id, cx));
    cx.run_until_parked();

    let mut whole = Vec::new();
    for width in [340., 280., 260., 230., 188.] {
        cx.update(|cx| jnana_ui::PaneLayout::update(cx, |l| l.set_sidebar_width(gpui_kit::px(width))));
        cx.run_until_parked();
        ui.look(cx, |w, _| {
            let header = w.find("connection-header").bounds();
            let others = w.find("connection-header-others").bounds();
            assert_eq!(header.size.height, jnana_ui::BAR_HEIGHT * 2., "as high as two lines of a tab");
            assert!(others.right() <= header.right() && others.left() >= header.left(), "{width}: {others:?} in {header:?}");
            assert!(w.try_find("connection-header-agent-name").is_none(), "{width}: no name cut short");
            if let Some(agent) = w.try_find("connection-header-agent") {
                // What is drawn of it: the left part cuts off what sticks out.
                let agent = agent.bounds().intersect(&w.find("connection-header-left").bounds());
                assert!(agent.size.width >= gpui_kit::px(12.), "{width}: something of it always shows: {agent:?}");
                assert!(agent.right() <= others.left() || agent.bottom() <= others.top(), "{width}: {agent:?} over {others:?}");
            }
            if width > 220. {
                whole.push(others.size.width);
            }
        });
    }
    assert!(whole.windows(2).all(|pair| pair[0] == pair[1]), "its words are never cut: {whole:?}");
}

/// With two buttons to offer, line 2's words keep a line of their own, and
/// both stay inside the header.
#[gpui_kit::test]
fn two_buttons_in_the_header_stand_under_its_words(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    let refused = "password authentication failed for user \"postgres\"";
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.fail_for_test(id, refused, std::time::SystemTime::now(), cx)));
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        let header = w.find("connection-header").bounds();
        let line = w.find("connection-header-state").bounds();
        let (first, second) = (w.find("connection-header-connect").bounds(), w.find("connection-header-action-1").bounds());
        assert!(first.right() <= header.right() && second.right() <= header.right(), "inside the header: {first:?} {second:?} in {header:?}");
        assert!(first.top() > line.top(), "under the words: {first:?} in {line:?}");
        assert!(line.size.height > first.size.height, "two lines: {line:?}");
    });
}

/// Board LN2: your own transaction, nobody waiting: header line 2 shows
/// the ring and "Transaction open 0:00 · 1 write", no pause mark, no
/// agent; narrow "Txn open"; a click brings its tab forward (the status
/// bar's "Transaction open" path).
#[gpui_kit::test]
fn line_2_shows_your_transaction_without_a_pause_mark(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    let tab = ui.front(cx);
    ui.act(cx, |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    push(cx, id, vec![SessionEvent::State(snap(0, None))]);
    open_txn(cx, id, &tab, vec![1]);
    let lead = |ui: &Ui, cx: &mut TestAppContext| {
        ui.look(cx, |w, _| {
            (
                w.try_find("connection-header-txn").map(|e| e.label().unwrap_or_default().to_string()),
                w.try_find("connection-header-waiting").is_some(),
                w.try_find("connection-header-agent").is_some(),
            )
        })
    };
    let (words, waiting, agent) = lead(&ui, cx);
    let words = words.expect("line 2 shows your transaction");
    assert!(words.starts_with("Transaction open ") && words.ends_with(" · 1 write"), "{words:?}");
    assert!(!waiting, "nobody waits: no pause mark");
    assert!(!agent, "no agent on your transaction");
    ui.look(cx, |w, _| assert!(w.within("connection-header-txn").try_find("state-mark-uncommitted").is_some(), "the ring"));
    ui.look(cx, |w, _| {
        let dot = w.find("connection-header-dot").bounds();
        for part in ["connection-header-txn-time", "connection-header-txn-writes"] {
            let said = w.find(part).bounds();
            assert!(said.right() <= dot.left(), "whole and clear of the dot: {part} {said:?}, dot {dot:?}");
        }
    });
    // Another tab in front; the click brings the transaction's tab back.
    ui.press(cx, "secondary-t");
    assert_ne!(ui.front(cx).entity_id(), tab.entity_id());
    ui.click(cx, "connection-header-txn");
    assert_eq!(ui.front(cx).entity_id(), tab.entity_id(), "its tab, with its Commit bar");
    // Narrow: "Txn open" and the time; the full words stay its label.
    cx.update(|cx| jnana_ui::PaneLayout::update(cx, |l| l.set_sidebar_width(gpui_kit::px(200.))));
    let (words, _, _) = lead(&ui, cx);
    assert!(words.is_some_and(|w| w.ends_with(" · 1 write")), "full words for assistive technology");
}

/// A question of an SSH tunnel that nobody pressed for waits wherever the
/// connection is shown, and opens only from there.
#[gpui_kit::test]
fn a_waiting_ssh_question_is_offered_where_the_connection_is(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    let waiting = jnana_db::SshWaiting {
        id: 41,
        profile: id,
        connection: PROFILE_NAME.into(),
        question: jnana_db::SshQuestion::NewServer {
            server: jnana_db::SshServer { host: "bastion.example.com".into(), port: 22, reached: "directly".into(), hop: 0 },
            key_type: "ED25519".into(),
            fingerprint: "SHA256:made-up".into(),
            known_hosts: "/home/dana/.ssh/known_hosts".into(),
        },
        live: false,
        stopped: false,
    };
    cx.update(|cx| {
        jnana_connections::SshAsks::global(cx).update(cx, |asks, cx| {
            asks.stand_in(vec![waiting], std::rc::Rc::new(|_, _| Ok(jnana_db::SshAnswered::Sent)), std::rc::Rc::new(|_| {}), cx);
        })
    });
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        assert!(!shown(w, "ssh-card"), "nothing pops up by itself");
        assert_eq!(w.find("connection-header-ssh").label(), Some("bastion.example.com is new"));
        assert!(shown(w, "connection-header-answer"), "the header");
        assert_eq!(w.find("ssh-strip").label(), Some("Not connected: bastion.example.com is new, and waits for your answer."));
        assert!(shown(w, "ssh-strip-answer"), "the tab's strip");
    });
    // The Connections panel's row, under Open for the tab there is.
    ui.press(cx, "secondary-shift-o");
    ui.look(cx, |w, _| {
        assert!(shown(w, gpui_kit::SharedString::from(format!("connections-page-open-{id}-answer"))), "the panel's row");
        let name = w.find(gpui_kit::SharedString::from(format!("connections-page-open-{id}-line-title"))).bounds();
        assert!(name.size.width > gpui_kit::px(30.), "a waiting row keeps its name: {name:?}");
    });
    // The palette's row: ↵ answers it, and the card opens then.
    ui.press(cx, "secondary-n");
    // The whole name: the tests share saved connections, others say "shop".
    ui.type_text(cx, PROFILE_NAME);
    ui.look(cx, |w, _| {
        let primary = w.find("palette-primary").label().map(str::to_string);
        assert!(primary.as_deref().is_some_and(|l| l.contains("Answer…")), "the palette: {primary:?}");
    });
    ui.press(cx, "enter");
    ui.look(cx, |w, _| assert!(shown(w, "ssh-card") && !shown(w, "command")));
}
