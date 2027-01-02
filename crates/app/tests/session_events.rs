//! Headless tests of the shell on session events (phase 4, 1.2 and 3.0):
//! the connection's state in the tab, the sidebar header and the status bar
//! follows only what the session publishes, and a session notice reaches
//! only the tab whose session it is (it last ran on it, or holds it): the lost
//! strip, the not-restored panel with Replay, refusals, unknown outcomes
//! and the drift note. The
//! session is simulated (`Connections::simulate_session`): no server, no
//! background threads.


use crate::common::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use jnana_connections::ConnectionRegistry;
use jnana_db::{Link, SessionEvent, SessionSnapshot};
use uuid::Uuid;

fn state_label(ui: &Ui, cx: &mut TestAppContext, id: Uuid) -> String {
    ui.state_words(cx, id)
}

fn snap(rev: u64, link: Link) -> SessionSnapshot {
    SessionSnapshot { rev, link, txn: None, running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None }
}

fn push(ui: &Ui, cx: &mut TestAppContext, id: Uuid, events: Vec<SessionEvent>) {
    ui.act(cx, move |_, cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
}

/// The test connection with a simulated session in place of its failed one,
/// held by the tab in front: what happens to it is that tab's to be told.
fn simulated(ui: &Ui, cx: &mut TestAppContext) -> Uuid {
    ui.settle_connection(cx);
    let id = profile().id;
    let front = ui.front(cx).entity_id();
    ui.act(cx, move |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.simulate_session(id, cx);
            c.open_session_for_test(id, 1, Some(front), cx);
        })
    });
    id
}

/// A lost session no query tab holds or ran on (a terminal's, or one the
/// pool took back) is told to no tab: the one in front goes on running, on
/// Manual too.
#[gpui_kit::test]
fn a_lost_session_nobody_holds_is_not_the_front_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    manual(&ui, cx);
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    let stray = cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.open_session_for_test(id, 2, None, cx)));
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.lose_session_for_test(stray, cx)));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, cx| t.lost_strip().is_none() && !t.session_is_lost() && t.refuses_runs(cx).is_none()), "nothing of this tab's went");
    ui.look(cx, |w, _| assert!(w.try_find("lost-strip").is_none()));
}

/// Its own session lost: the tab is told, once, also when another tab is in
/// front and the pool takes the session back.
#[gpui_kit::test]
fn a_tab_is_told_of_its_own_lost_session_once(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx);
    let mine = ui.front(cx);
    ui.press(cx, "secondary-t");
    let front = ui.front(cx);
    assert_ne!(front.entity_id(), mine.entity_id());
    let holder = mine.entity_id();
    let key = cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.open_session_for_test(id, 1, Some(holder), cx)));
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.lose_session_for_test(key, cx)));
    cx.run_until_parked();
    assert!(mine.read_with(cx, |t, _| t.session_is_lost()), "told");
    assert!(front.read_with(cx, |t, _| t.lost_strip().is_none()), "not the tab in front");
    let told = |cx: &mut TestAppContext| mine.read_with(cx, |t, _| t.lost_strip().map(|s| s.text()));
    let first = told(cx);
    cx.update(|cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.release_session_for_test(key, cx);
            c.close_session_for_test(key, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(told(cx), first, "once, and it stays said");
}

#[gpui_kit::test]
fn the_state_follows_the_session_s_events(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx);
    assert_eq!(state_label(&ui, cx, id), "Connected");
    // Found lost by its keep-alive: every surface says so, with no poll.
    push(&ui, cx, id, vec![SessionEvent::State(snap(1, Link::Lost))]);
    assert_eq!(state_label(&ui, cx, id), "Session lost");
    ui.look(cx, |window, _| {
        // Down, the sidebar header only names the connection: the panel
        // below it holds the state and Try again (phase 11f).
        assert!(window.try_find("sidebar-connection-state").is_none());
        let status = window.find("status-connection-state");
        assert!(status.label().unwrap().starts_with("Session lost"), "{status:?}");
        // Reconnect beside it (3.0d).
        assert!(window.try_find("status-reconnect").is_some());
    });
    push(&ui, cx, id, vec![SessionEvent::State(snap(2, Link::Reconnecting))]);
    assert_eq!(state_label(&ui, cx, id), "Reconnecting…");
    push(&ui, cx, id, vec![SessionEvent::State(snap(3, Link::Connected))]);
    assert_eq!(state_label(&ui, cx, id), "Connected");
}

/// Board CS row 3: another session of the connection lost: the
/// connection stays Connected, the switcher counts the lost one with
/// Reconnect; every session lost is the connection's own state.
#[gpui_kit::test]
fn one_lost_session_is_counted_not_the_connection_s_state(cx: &mut TestAppContext) {
    use jnana_db::{ConnectionEvent, ServerInfo, SessionId};
    let ui = boot(cx);
    let id = simulated(&ui, cx);
    let s2 = SessionId::new(2);
    ui.act(cx, move |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.push_connection_events(id, vec![ConnectionEvent::SessionOpened { session: s2, info: ServerInfo::default() }], cx);
            c.push_events_of(jnana_connections::SessionKey::new(id, s2), vec![SessionEvent::State(snap(0, Link::Lost))], cx);
        })
    });
    assert_eq!(state_label(&ui, cx, id), "Connected", "one lost session never makes the connection lost");
    ui.look(cx, |window, _| {
        // Line 2 is the URL now (the dot says Connected); the count is its own button.
        let p = profile();
        assert_eq!(window.find("connection-header-state").label(), Some(format!("{}@{}", p.user, p.target()).as_str()));
        assert!(shown(window, "connection-header-lost"), "the count, which fronts the lost tab");
        assert_eq!(window.find("connection-header-lost").label(), Some("1 session lost"), "the user is told the count");
        assert!(shown(window, "connection-header-connect"), "Reconnect");
    });
    // Every session lost: the connection's own state, red, Reconnect.
    push(&ui, cx, id, vec![SessionEvent::State(snap(1, Link::Lost))]);
    assert_eq!(state_label(&ui, cx, id), "Session lost");
    ui.look(cx, |window, _| assert_eq!(window.find("connection-header-state").label(), Some("Session lost")));
}

/// Another tab's lost session is not a table tab's Retry's to reconnect: the
/// load runs, and the connection is left as it is.
#[gpui_kit::test]
fn a_retry_leaves_another_tabs_lost_session_alone(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    let table = ui.front(cx);
    ui.act(cx, |_, cx| table.update(cx, |t, _| t.simulate(std::rc::Rc::new(|_: &str, _: Option<usize>, _: bool| Some(jnana_db::Gated::Ran(Vec::new()))))));
    ui.press(cx, "secondary-t");
    let other = ui.front(cx).entity_id();
    assert_ne!(other, table.entity_id(), "a tab of its own");
    let theirs = cx.update(|cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.open_session_for_test(id, 1, None, cx);
            c.open_session_for_test(id, 2, Some(other), cx)
        })
    });
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.lose_session_for_test(theirs, cx)));
    cx.run_until_parked();
    let runs = table.read_with(cx, |t, _| t.run_requests().len());
    ui.act(cx, |window, cx| table.update(cx, |t, cx| t.retry_table_load(window, cx)));
    assert!(table.read_with(cx, |t, _| t.run_requests().len()) > runs, "the load ran");
    let status = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id));
    assert_eq!(status, jnana_connections::ConnStatus::Connected, "no reconnect of the connection");
}

/// A tab whose own lost session the pool closed takes a new one of its own:
/// it doesn't reconnect the connection for another tab's lost one.
#[gpui_kit::test]
fn a_tabs_reconnect_does_not_wait_for_another_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    let (mine, other) = (tab.entity_id(), ui.workspace.entity_id());
    let (own, theirs) = cx.update(|cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.open_session_for_test(id, 1, None, cx);
            (c.open_session_for_test(id, 2, Some(mine), cx), c.open_session_for_test(id, 3, Some(other), cx))
        })
    });
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.lose_session_for_test(own, cx)));
    cx.run_until_parked();
    cx.update(|cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.release_session_for_test(own, cx);
            c.close_session_for_test(own, cx);
            c.lose_session_for_test(theirs, cx);
        })
    });
    cx.run_until_parked();
    ui.click(cx, "lost-strip-reconnect");
    let status = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id));
    assert_eq!(status, jnana_connections::ConnStatus::Connected, "no reconnect of the connection");
}

fn lost(txn: Option<jnana_db::LostTxn>, settings: Vec<String>, temp_objects: Vec<String>) -> SessionEvent {
    SessionEvent::SessionLost { epoch: jnana_db::Epoch::FIRST, txn, in_flight: None, settings, temp_objects, end: jnana_db::SessionEnd::Unknown }
}

fn reconnected(not_restored: Vec<String>) -> SessionEvent {
    SessionEvent::Reconnected { epoch: jnana_db::Epoch::for_test(2), not_restored }
}

fn lost_txn(id: u64, writes: &[&str], rows: u64) -> jnana_db::LostTxn {
    jnana_db::LostTxn {
        id: jnana_db::TxnId::for_test(id),
        statements: writes.len(),
        rows_changed: rows,
        writes: jnana_db::Writes::for_test(writes.iter().map(|w| w.to_string()).collect()),
    }
}

#[gpui_kit::test]
fn an_automatic_reconnect_without_a_transaction_is_news_in_the_front_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    push(&ui, cx, id, vec![lost(None, vec![], vec![]), reconnected(vec![]), SessionEvent::State(snap(1, Link::Connected))]);
    let text = tab.read_with(cx, |t, _| t.lost_strip().map(|s| (s.text(), s.is_info())));
    assert_eq!(
        text,
        Some((("shop (test) lost its session and reconnected.".to_string(), "No transaction was open, so nothing was undone.".to_string()), true))
    );
    ui.look(cx, |window, _| assert!(window.try_find("lost-strip").is_some()));
    // Nothing to restore: no panel.
    assert!(tab.read_with(cx, |t, _| t.not_restored().is_none()));
    ui.click(cx, "lost-strip-dismiss");
    assert!(tab.read_with(cx, |t, _| t.lost_strip().is_none()));
}

/// A lost session with an agent holding the connection: the tab's red bar is
/// a bar high, the connection's box stays two lines (the agent's mark beside
/// Reconnect), and the lines under both meet.
#[cfg(unix)]
#[gpui_kit::test]
fn the_lines_left_and_right_meet_when_the_session_is_lost(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    cx.update(|cx| jnana::agents::hold_for_test("CardBot", id, cx));
    push(&ui, cx, id, vec![lost(None, vec![], vec![]), SessionEvent::State(snap(1, Link::Lost))]);
    ui.look(cx, |window, _| {
        let strip = window.find("lost-strip").bounds();
        let query = window.find("table-query-bar").bounds();
        let header = window.find("connection-header").bounds();
        assert_eq!(strip.size.height, jnana_ui::BAR_HEIGHT, "{strip:?}");
        assert_eq!(header.size.height, jnana_ui::BAR_HEIGHT * 2., "{header:?}");
        assert_eq!(strip.top(), header.top(), "the bar stands first");
        assert_eq!(query.bottom(), header.bottom(), "the lines meet");
        let button = window.find("connection-header-connect").bounds();
        let agent = window.find("connection-header-agent").bounds();
        assert!(agent.left() >= button.right() && agent.top() < button.bottom(), "beside {button:?}: {agent:?}");
        assert!(window.try_find("connection-header-agent-name").is_none(), "the mark alone");
        assert_eq!(window.find("connection-header-agent").label(), Some("CardBot holds this connection, open Agent"));
    });
    // A press goes to the Agent page, where Release… is.
    ui.click(cx, "connection-header-agent");
    let view = ui.workspace.read_with(cx, |ws, cx| ws.shown_sidebar_view(cx));
    assert_eq!(view, jnana::workspace::SidebarView::Agent);
}

/// The longest the lost strip says, in a narrow window: still one bar, cut,
/// with both buttons whole inside it and the whole sentence in its name.
#[gpui_kit::test]
fn a_long_lost_strip_is_one_line_with_its_buttons_whole(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    let txn = lost_txn(7, &["UPDATE a SET x = 1", "DELETE FROM b WHERE y"], 42);
    push(&ui, cx, id, vec![lost(Some(txn), vec![], vec![]), SessionEvent::State(snap(1, Link::Lost))]);
    cx.simulate_window_resize(ui.window, gpui_kit::size(gpui_kit::px(1100.), gpui_kit::px(700.)));
    cx.run_until_parked();
    ui.look(cx, |window, _| {
        let strip = window.find("lost-strip").bounds();
        assert_eq!(strip.size.height, jnana_ui::BAR_HEIGHT, "{strip:?}");
        for button in ["lost-strip-activity", "lost-strip-reconnect"] {
            let at = window.find(button).bounds();
            assert!(at.left() >= strip.left() && at.right() <= strip.right(), "{button}: {at:?} in {strip:?}");
        }
        let said = window.find("lost-strip").label().unwrap_or_default().to_string();
        assert!(said.starts_with("Transaction 7 was rolled back by the server. ") && said.contains("are undone"), "{said}");
    });
}

/// The tab's session is gone and the connection lives (the pool closes a
/// lost one): the window says so of the tab, Reconnect is seen to act at
/// once, says why when it fails, and clears what waited when it works.
#[gpui_kit::test]
fn reconnect_on_the_lost_bar_acts_and_says_so(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    push(&ui, cx, id, vec![lost(Some(lost_txn(7, &["UPDATE a SET x = 1"], 1)), vec![], vec![])]);
    ui.look(cx, |w, _| {
        assert_eq!(w.find("connection-header-this-terminal").label(), Some("this tab: Session lost"));
        assert_eq!(w.find("status-connection-state").label(), Some("orders: Session lost"));
        assert!(shown(w, "status-reconnect"));
    });
    ui.click(cx, "lost-strip-reconnect");
    ui.look(cx, |w, _| {
        assert_eq!(w.find("lost-strip-reconnect").label(), Some("Reconnecting\u{2026}"));
        // The wait's Cancel stays with it: nothing dismisses the bar meanwhile.
        assert!(shown(w, "lost-strip-cancel") && !shown(w, "lost-strip-dismiss"));
    });
    let finish = |ui: &Ui, cx: &mut TestAppContext, outcome: Result<(), String>| {
        ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.finish_reconnect_for_test(outcome, window, cx)));
    };
    finish(&ui, cx, Err("connection refused".into()));
    ui.look(cx, |w, _| {
        let said = w.find("lost-strip").label().unwrap_or_default().to_string();
        assert!(said.starts_with("Couldn’t reconnect to shop (test).") && said.contains("connection refused"), "{said}");
        // The box never says "Connected" over it.
        assert_eq!(w.find("connection-header-state").label(), Some("Couldn’t reconnect"));
        assert_eq!(w.find("connection-header-dot").label(), Some("Session lost"));
        assert_eq!(w.find("status-connection-state").label(), Some("orders: Couldn’t reconnect"));
    });
    // The status bar's button does the same, and what was undone is told.
    ui.click(cx, "status-reconnect");
    finish(&ui, cx, Ok(()));
    ui.look(cx, |w, _| {
        let said = w.find("lost-strip").label().unwrap_or_default().to_string();
        assert!(said.starts_with("Transaction 7 was rolled back by the server.") && said.contains("Jnana reconnected"), "{said}");
        assert!(!shown(w, "lost-strip-reconnect") && !shown(w, "connection-header-this-terminal"));
    });
}

/// "Nothing was undone" is never said over a loss: not for another session's
/// loss after it, and not for a statement whose outcome isn't known.
#[gpui_kit::test]
fn the_lost_strip_never_says_nothing_was_undone_over_a_loss(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    let said = |ui: &Ui, cx: &mut TestAppContext| ui.look(cx, |w, _| w.find("lost-strip").label().unwrap_or_default().to_string());
    let mut running = lost(None, vec![], vec![]);
    if let SessionEvent::SessionLost { in_flight, .. } = &mut running {
        *in_flight = Some(jnana_db::InFlight::Unknown { statement: "UPDATE a SET x = 1".into() });
    }
    push(&ui, cx, id, vec![running]);
    let words = said(&ui, cx);
    assert!(words.contains("whether it took effect isn’t known") && !words.contains("nothing was undone"), "{words}");
    // A transaction lost, then an idle session of the connection too.
    push(&ui, cx, id, vec![lost(Some(lost_txn(7, &["DELETE FROM b"], 1)), vec![], vec![]), lost(None, vec![], vec![])]);
    let words = said(&ui, cx);
    assert!(words.starts_with("Transaction 7 was rolled back by the server."), "{words}");
    assert!(words.contains("Whether an earlier statement took effect isn’t known."), "the statement stays said: {words}");
    // A reconnect that fails and then works still tells what was undone,
    // also when an idle session is lost while it stands failed.
    push(&ui, cx, id, vec![SessionEvent::ReconnectFailed { message: "refused".into(), by: Default::default() }, lost(None, vec![], vec![]), reconnected(vec![])]);
    let words = said(&ui, cx);
    assert!(words.starts_with("Transaction 7 was rolled back by the server.") && !words.contains("nothing was undone"), "{words}");
}

/// A Reconnect that waits can be given up, by Esc or the strip's Cancel;
/// a second lost transaction is said beside the first.
#[gpui_kit::test]
fn a_waiting_reconnect_is_cancelled_and_two_losses_are_both_said(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    push(&ui, cx, id, vec![lost(Some(lost_txn(7, &["DELETE FROM b"], 1)), vec![], vec![])]);
    for how in ["button", "escape"] {
        ui.click(cx, "lost-strip-reconnect");
        assert!(tab.read_with(cx, |t, _| t.is_reconnecting()), "{how}");
        match how {
            "button" => ui.click(cx, "lost-strip-cancel"),
            _ => ui.press(cx, "escape"),
        }
        assert!(!tab.read_with(cx, |t, _| t.is_reconnecting()), "{how} ends the wait");
        ui.look(cx, |w, _| assert_eq!(w.find("lost-strip-reconnect").label(), Some("Reconnect"), "{how}: still lost"));
    }
    push(&ui, cx, id, vec![lost(Some(lost_txn(9, &["UPDATE a SET x = 1"], 1)), vec![], vec![])]);
    ui.look(cx, |w, _| {
        let said = w.find("lost-strip").label().unwrap_or_default().to_string();
        assert!(said.starts_with("Transaction 9 was rolled back by the server.") && said.ends_with("Transaction 7 was rolled back too."), "{said}");
    });
    // Reconnected, then lost with nothing open: "lost again", and never
    // "nothing was undone" beside what was.
    ui.click(cx, "lost-strip-reconnect");
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.finish_reconnect_for_test(Ok(()), window, cx)));
    push(&ui, cx, id, vec![lost(None, vec![], vec![])]);
    ui.look(cx, |w, _| {
        let said = w.find("lost-strip").label().unwrap_or_default().to_string();
        assert!(said.starts_with("shop (test) lost its session again at "), "{said}");
        assert!(said.contains("Before that, transaction 9 was rolled back.") && said.contains("Before that, transaction 7 was rolled back."), "{said}");
        assert!(!said.contains("nothing was undone") && !said.contains("rolled back too"), "{said}");
    });
}

/// The fixture's connection set to reconnect only when the user chooses.
fn manual(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |_, cx| {
        let mut p = profile().clone();
        p.reconnect = jnana_db::ReconnectMode::Manual;
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
}

/// Manual: after a lost session nothing runs until Reconnect, whether a
/// statement was running or a transaction was lost, again and again. The
/// bar says why a pressed run didn't go.
#[gpui_kit::test]
fn manual_reconnect_holds_runs_after_every_loss(cx: &mut TestAppContext) {
    let ui = boot(cx);
    manual(&ui, cx);
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    ui.type_text(cx, "SELECT 1");
    let mut running = lost(None, vec![], vec![]);
    if let SessionEvent::SessionLost { in_flight, .. } = &mut running {
        *in_flight = Some(jnana_db::InFlight::Unknown { statement: "UPDATE a SET x = 1".into() });
    }
    for (nth, event) in [running, lost(Some(lost_txn(7, &["DELETE FROM b"], 1)), vec![], vec![])].into_iter().enumerate() {
        push(&ui, cx, id, vec![event]);
        ui.press(cx, "secondary-enter");
        ui.look(cx, |w, _| {
            let said = w.find("lost-strip").label().unwrap_or_default().to_string();
            assert!(said.starts_with("Not run: choose Reconnect first."), "loss {nth}: {said}");
        });
        assert!(!tab.read_with(cx, |t, _| t.is_running()), "loss {nth}: nothing was sent");
        ui.click(cx, "lost-strip-reconnect");
        ui.look(cx, |w, _| {
            let said = w.find("lost-strip").label().unwrap_or_default().to_string();
            assert!(!said.contains("Reconnect to continue"), "not beside Reconnecting…: {said}");
        });
        ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.finish_reconnect_for_test(Ok(()), window, cx)));
        assert!(tab.read_with(cx, |t, cx| t.refuses_runs(cx)).is_none(), "loss {nth}: runs go again");
        ui.look(cx, |w, _| {
            let status = w.find("status-connection-state").label().unwrap_or_default().to_string();
            assert!(!status.contains("Session lost"), "loss {nth}: {status}");
        });
    }
}

/// While the tab reconnects, a pressed run is said on the bar, which takes no
/// key: the first Esc ends the wait.
#[gpui_kit::test]
fn a_run_pressed_while_reconnecting_is_said_on_the_bar(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    push(&ui, cx, id, vec![lost(Some(lost_txn(7, &["DELETE FROM b"], 1)), vec![], vec![])]);
    ui.click(cx, "lost-strip-reconnect");
    ui.press(cx, "secondary-0");
    ui.look(cx, |w, _| {
        let said = w.find("lost-strip").label().unwrap_or_default().to_string();
        assert!(said.starts_with("Not run: still reconnecting."), "{said}");
        assert!(shown(w, "lost-strip-cancel"), "nothing covers Cancel");
    });
    ui.press(cx, "escape");
    assert!(!tab.read_with(cx, |t, _| t.is_reconnecting()), "the first Esc ends the wait");
}

/// Load more would read on a fresh session: held like a run, and said.
#[gpui_kit::test]
fn load_more_waits_for_a_manual_reconnect(cx: &mut TestAppContext) {
    let ui = boot(cx);
    manual(&ui, cx);
    let tab = ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    ui.replay(cx, &tab, 1, rows(0, "SELECT * FROM public.orders", &[("id", "int8")], &[&[Some("10")]], false));
    push(&ui, cx, id, vec![lost(None, vec![], vec![])]);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    let c = controls.clone();
    ui.act(cx, move |window, cx| c.update(cx, |c, cx| c.press_load_more(false, window, cx)));
    ui.look(cx, |w, _| {
        let said = w.find("lost-strip").label().unwrap_or_default().to_string();
        assert!(said.starts_with("Not run: choose Reconnect first."), "{said}");
    });
    assert!(!controls.read_with(cx, |c, _| c.is_paging()));
}

/// Commit pressed while the bar waits sends nothing and leaves nothing to go
/// by itself: the change is kept until the user runs it again.
#[gpui_kit::test]
fn commit_waits_for_a_manual_reconnect_and_never_goes_by_itself(cx: &mut TestAppContext) {
    let ui = boot(cx);
    manual(&ui, cx);
    let tab = ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    ui.replay(cx, &tab, 1, rows(0, "SELECT * FROM public.orders", &[("id", "int8")], &[&[Some("10")]], false));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    let db = jnana_query::StandInEdits::default();
    let (c, stand_in) = (controls.clone(), db.clone());
    ui.act(cx, move |window, cx| {
        c.update(cx, |c, cx| {
            c.set_edit_stand_in_for_test(&stand_in);
            c.edit_for_test(vec!["id".into()], window, cx);
        })
    });
    push(&ui, cx, id, vec![lost(None, vec![], vec![])]);
    let c = controls.clone();
    ui.act(cx, move |_, cx| c.update(cx, |c, cx| c.set_cell_for_test(0, 0, "11", cx)));
    cx.run_until_parked();
    let c = controls.clone();
    ui.act(cx, move |_, cx| c.update(cx, |c, cx| c.commit_edits(cx)));
    cx.run_until_parked();
    assert!(db.calls().is_empty(), "nothing is sent: {:?}", db.calls());
    ui.look(cx, |w, _| {
        let said = w.find("lost-strip").label().unwrap_or_default().to_string();
        assert!(said.starts_with("Not run: choose Reconnect first."), "{said}");
    });
    ui.click(cx, "lost-strip-reconnect");
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.finish_reconnect_for_test(Ok(()), window, cx)));
    cx.run_until_parked();
    assert!(db.calls().is_empty(), "nothing goes by itself: {:?}", db.calls());
    let c = controls.clone();
    ui.act(cx, move |window, cx| c.update(cx, |c, cx| c.run_edits_again(window, cx)));
    cx.run_until_parked();
    assert_eq!(db.statements().len(), 1, "the change was kept");
    assert!(!db.calls().iter().any(|call| call == "commit"), "and Commit is the user's to press");
}

/// A tab reconnecting with no bar of its own (the loss was told elsewhere):
/// a Commit is held and said, from inside the grid's own update, the change
/// is kept and the rows stay on show.
#[gpui_kit::test]
fn commit_while_reconnecting_without_a_bar_is_said_and_kept(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    ui.replay(cx, &tab, 1, rows(0, "SELECT * FROM public.orders", &[("id", "int8")], &[&[Some("10")]], false));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    let db = jnana_query::StandInEdits::default();
    let (c, stand_in) = (controls.clone(), db.clone());
    ui.act(cx, move |window, cx| {
        c.update(cx, |c, cx| {
            c.set_edit_stand_in_for_test(&stand_in);
            c.edit_for_test(vec!["id".into()], window, cx);
        })
    });
    // Lost, and no strip here: Retry starts the reconnect.
    push(&ui, cx, id, vec![SessionEvent::State(snap(1, Link::Lost))]);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.retry_table_load(window, cx)));
    assert!(tab.read_with(cx, |t, _| t.is_reconnecting() && !t.session_is_lost()));
    let c = controls.clone();
    ui.act(cx, move |_, cx| c.update(cx, |c, cx| c.set_cell_for_test(0, 0, "11", cx)));
    cx.run_until_parked();
    let c = controls.clone();
    ui.act(cx, move |_, cx| c.update(cx, |c, cx| c.commit_edits(cx)));
    cx.run_until_parked();
    assert!(db.calls().is_empty(), "nothing is sent: {:?}", db.calls());
    ui.look(cx, |w, _| {
        assert_eq!(w.find("session-not-run").label(), Some("Not run: still reconnecting."));
        assert!(shown(w, "edit-again"), "the change is kept, to run again");
        assert!(!shown(w, "table-load-problem"), "the rows stay on show");
    });
}

/// A silent tunnel with a change open and a tab that lost its session: the
/// window asks once, and the tab's part waits for the answer.
#[gpui_kit::test]
fn reconnect_with_a_lost_tab_on_a_silent_tunnel_asks_once(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    push(&ui, cx, id, vec![lost(None, vec![], vec![])]);
    assert!(tab.read_with(cx, |t, _| t.session_is_lost()));
    let silent = jnana_db::SilentSession { session: jnana_db::SessionId::new(2), epoch: jnana_db::Epoch::FIRST, txn: None, open: true };
    ui.act(cx, move |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.set_tunnel_silent_for_test(id, true, cx);
            c.set_silent_sessions_for_test(id, vec![silent], cx);
        })
    });
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.request_reconnect(id, window, cx)));
    ui.look(cx, |w, _| assert!(shown(w, "tx-guard-body")));
    assert!(!tab.read_with(cx, |t, _| t.is_reconnecting()), "nothing before the answer");
    ui.click(cx, "tx-guard-go");
    ui.look(cx, |w, _| assert!(!shown(w, "tx-guard-body"), "no second question"));
}

/// "Reconnect and run again" is the user's own Reconnect: the session comes
/// back, the kept change runs, and the bar stops saying nothing has.
#[gpui_kit::test]
fn reconnect_and_run_again_does_both_on_a_manual_profile(cx: &mut TestAppContext) {
    let ui = boot(cx);
    manual(&ui, cx);
    let tab = ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    ui.replay(cx, &tab, 1, rows(0, "SELECT * FROM public.orders", &[("id", "int8")], &[&[Some("10")]], false));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    let db = jnana_query::StandInEdits::default();
    let (c, stand_in) = (controls.clone(), db.clone());
    ui.act(cx, move |window, cx| {
        c.update(cx, |c, cx| {
            c.set_edit_stand_in_for_test(&stand_in);
            c.edit_for_test(vec!["id".into()], window, cx);
        })
    });
    db.fail_next("run", jnana_db::EditFailureKind::ConnectionLost, "server closed the connection");
    let c = controls.clone();
    ui.act(cx, move |_, cx| c.update(cx, |c, cx| c.set_cell_for_test(0, 0, "11", cx)));
    cx.run_until_parked();
    push(&ui, cx, id, vec![lost(Some(lost_txn(7, &["UPDATE a SET x = 1"], 1)), vec![], vec![])]);
    ui.look(cx, |w, _| assert_eq!(w.find("edit-again").label(), Some("Reconnect and run again")));
    ui.click(cx, "edit-again");
    assert!(tab.read_with(cx, |t, _| t.is_reconnecting()), "the button reconnects");
    assert_eq!(db.statements().len(), 1, "nothing is sent before the session is there");
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.finish_reconnect_for_test(Ok(()), window, cx)));
    cx.run_until_parked();
    assert_eq!(db.statements().len(), 2, "then the change runs");
    ui.look(cx, |w, _| {
        let said = w.find("lost-strip").label().unwrap_or_default().to_string();
        assert!(!said.contains("nothing has run since") && !said.contains("Not run"), "{said}");
    });
}

/// No rows on show, no line about them: a newer query's load was cut by the
/// loss and the tab is reconnecting, with the earlier grid still held.
#[gpui_kit::test]
fn no_older_rows_line_over_no_rows(cx: &mut TestAppContext) {
    let ui = boot(cx);
    manual(&ui, cx);
    let tab = ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    let loaded = rows(0, "SELECT * FROM public.orders", &[("id", "int8")], &[&[Some("10")]], false);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.replay_table_run(jnana_db::Engine::Postgres, loaded, window, cx)));
    push(&ui, cx, id, vec![lost(None, vec![], vec![])]);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, move |window, cx| controls.update(cx, |c, cx| c.agent_query(None, None, Some(Some(7)), window, cx).expect("set")));
    ui.look(cx, |w, _| assert!(shown(w, "table-older-rows"), "the rows are the earlier query's"));
    let cut = jnana_query::test_support::unknown(0, "SELECT * FROM public.orders LIMIT 7");
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.replay_table_run(jnana_db::Engine::Postgres, cut, window, cx)));
    ui.click(cx, "lost-strip-reconnect");
    assert!(tab.read_with(cx, |t, _| t.is_reconnecting()));
    ui.look(cx, |w, _| assert!(!shown(w, "table-older-rows")));
}

/// A table's own load cut short is a read: nothing to check.
#[gpui_kit::test]
fn a_lost_table_load_says_nothing_was_changed(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.open_table(cx, "public", "orders");
    let id = simulated(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    let sql = controls.read_with(cx, |c, cx| c.table_sql(cx)).expect("a table tab");
    let mut event = lost(None, vec![], vec![]);
    if let SessionEvent::SessionLost { in_flight, .. } = &mut event {
        *in_flight = Some(jnana_db::InFlight::Unknown { statement: sql });
    }
    push(&ui, cx, id, vec![event]);
    ui.look(cx, |w, _| {
        let said = w.find("lost-strip").label().unwrap_or_default().to_string();
        assert!(said.contains("The rows didn’t load; nothing was changed."), "{said}");
        assert!(!said.contains("Check the data") && !said.contains("took effect"), "{said}");
    });
}

/// A run that worked is proof of a session: the window stops saying lost, and
/// the bar keeps what was lost without asking for a Reconnect.
#[gpui_kit::test]
fn a_run_that_works_clears_session_lost(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    push(&ui, cx, id, vec![lost(Some(lost_txn(7, &["DELETE FROM b"], 1)), vec![], vec![])]);
    ui.replay_customers(cx, &tab);
    ui.look(cx, |w, _| {
        let status = w.find("status-connection-state").label().unwrap_or_default().to_string();
        assert!(!status.contains("Session lost"), "{status}");
        assert!(!shown(w, "connection-header-this-terminal"));
        let said = w.find("lost-strip").label().unwrap_or_default().to_string();
        assert!(said.starts_with("Transaction 7 was rolled back") && !said.contains("Reconnect to continue"), "{said}");
    });
}

/// A table tab's query line can't be typed in: no line and column for it.
#[gpui_kit::test]
fn a_table_tab_has_no_cursor_in_the_status_bar(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.look(cx, |w, _| assert!(shown(w, "status-cursor")));
    ui.open_table(cx, "public", "orders");
    ui.look(cx, |w, _| assert!(!shown(w, "status-cursor")));
}

#[gpui_kit::test]
fn a_lost_transaction_says_what_the_server_undid(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    let txn = lost_txn(7, &["UPDATE a SET x = 1", "DELETE FROM b WHERE y", "UPDATE c SET z = 2"], 42);
    push(&ui, cx, id, vec![lost(Some(txn), vec![], vec![]), reconnected(vec![])]);
    let (bold, text) = tab.read_with(cx, |t, _| t.lost_strip().unwrap().text());
    assert_eq!(bold, "Transaction 7 was rolled back by the server.");
    assert!(text.starts_with("shop (test) lost its session at "), "{text}");
    assert!(text.ends_with(", so its 3 writes (42 rows) are undone. Jnana reconnected; nothing has run since."), "{text}");
    ui.look(cx, |window, _| assert!(window.try_find("lost-strip-activity").is_some()));
    // Activity is the output's first tab; the strip's link brings it forward.
    ui.click(cx, "lost-strip-activity");
    assert!(tab.read_with(cx, |t, _| t.activity_front()), "the strip's Activity link brings the tab's Activity forward");
}

#[gpui_kit::test]
fn settings_a_fresh_session_did_not_restore_offer_replay(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    let settings: Vec<String> = [
        "SET search_path TO nfs, public",
        "SET ROLE recon_analyst",
        "SET statement_timeout = '5min'",
        "SET TIME ZONE 'Asia/Kolkata'",
        "SET work_mem = '64MB'",
        "SET application_name = 'recon'",
    ]
    .map(String::from)
    .to_vec();
    let temp = vec!["tmp_late_disputes".to_string(), "tmp_recon_diff".to_string()];
    push(&ui, cx, id, vec![lost(None, settings.clone(), temp), reconnected(settings)]);
    let (title, foot) = tab.read_with(cx, |t, _| {
        let p = t.not_restored().expect("the panel shows");
        (p.title(), p.foot())
    });
    assert_eq!(title, "Reconnected to shop (test). 6 session settings and 2 temporary tables weren’t restored.");
    assert_eq!(foot.as_deref(), Some("Temporary tables are gone and aren’t replayed: tmp_late_disputes, tmp_recon_diff."));
    ui.look(cx, |window, _| {
        assert!(window.try_find("not-restored-replay").is_some());
        assert!(window.try_find("not-restored-more").is_some(), "4 shown, then Show 2 more");
    });
    ui.click(cx, "not-restored-more");
    assert!(tab.read_with(cx, |t, _| t.not_restored().unwrap().expanded));
    // A refused setting does not stop the rest: "k of K settings restored".
    let result = |sql: &str, err: Option<&str>| jnana_db::StatementResult {
        kind: jnana_db::StatementKind::Write,
        sql: sql.into(),
        outcome: match err {
            Some(e) => jnana_db::Outcome::Error(e.into()),
            None => jnana_db::Outcome::Affected(0),
        },
        elapsed: std::time::Duration::ZERO,
        error_kind: err.map(|_| jnana_db::ErrorKind::Refused),
        note: None,
        warnings: 0,
        sent: None,
    };
    let results = vec![
        result("SET search_path TO nfs, public", None),
        result("SET ROLE recon_analyst", Some("shop (test) is read-only. This statement would turn read-only mode off, so it was not run.")),
        result("SET statement_timeout = '5min'", None),
        result("SET TIME ZONE 'Asia/Kolkata'", None),
        result("SET work_mem = '64MB'", None),
        result("SET application_name = 'recon'", None),
    ];
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.apply_replay(jnana_db::Gated::Ran(results), cx)));
    assert_eq!(
        tab.read_with(cx, |t, _| t.not_restored().unwrap().replay_title()),
        Some("5 of 6 settings restored on shop (test).".to_string())
    );
    // Lost again before Replay ran: nothing was replayed.
    let refusal = jnana_db::Refusal {
        reason: jnana_db::RefuseReason::SessionLost,
        statement: String::new(),
        message: "shop (test) lost its session. Reconnect to continue.".into(),
    };
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.apply_replay(jnana_db::Gated::Refused(refusal), cx)));
    assert_eq!(tab.read_with(cx, |t, _| t.not_restored().unwrap().replay_title()), Some("Nothing was replayed.".to_string()));
    ui.look(cx, |window, _| assert!(window.try_find("not-restored-copy").is_some()));
    ui.click(cx, "not-restored-dismiss");
    assert!(tab.read_with(cx, |t, _| t.not_restored().is_none()));
}

#[gpui_kit::test]
fn a_failed_reconnect_offers_try_again(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    push(
        &ui,
        cx,
        id,
        vec![lost(None, vec![], vec![]), SessionEvent::ReconnectFailed { message: "db.internal:5432 refused the connection".into(), by: Default::default() }],
    );
    let strip = tab.read_with(cx, |t, _| t.lost_strip().cloned()).expect("the strip shows");
    assert_eq!(
        strip.text(),
        ("Couldn’t reconnect to shop (test).".to_string(), "db.internal:5432 refused the connection. Your tabs and scripts are kept.".to_string())
    );
    assert_eq!(strip.action(), Some("Try again"));
    ui.look(cx, |window, _| assert!(window.try_find("lost-strip-reconnect").is_some()));
}

#[gpui_kit::test]
fn a_refused_run_says_nothing_was_sent(cx: &mut TestAppContext) {
    let ui = boot(cx);
    simulated(&ui, cx);
    let tab = ui.front(cx);
    let refusal = jnana_db::Refusal {
        reason: jnana_db::RefuseReason::OutsideTransaction { verb: "VACUUM".into() },
        statement: "VACUUM ANALYZE nfs.nfs_cbk_acceptance_log".into(),
        message: "nfs-prod confirms commits, and VACUUM can’t run inside a transaction. Run it on a connection without Confirm commits.".into(),
    };
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.replay_gate(jnana_db::Gated::Refused(refusal), 1, window, cx)));
    let last = tab.read_with(cx, |t, _| t.messages().last().cloned()).expect("a message");
    assert_eq!(last.tone, jnana_query::Tone::Error);
    assert!(last.title.contains("VACUUM can’t run inside a transaction"));
    assert_eq!(last.sql.as_deref(), Some("VACUUM ANALYZE nfs.nfs_cbk_acceptance_log"));
    assert_eq!(last.note.as_deref(), Some("Nothing in this run was sent."));
    // Phase 23: Messages is gone; the refusal is a row the user can read in
    // the tab's Activity, saying why, never a selected tab over an empty pane.
    let rows = tab.update(cx, |t, cx| t.not_sent_text_for_test(cx));
    assert!(rows.iter().any(|r| r.contains("VACUUM can’t run inside a transaction")), "the refusal is a row in Activity: {rows:?}");
}

#[gpui_kit::test]
fn a_statement_in_flight_when_the_link_dropped_reads_outcome_unknown(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    let sql = "UPDATE nfs.queue SET reviewed = true WHERE created_at < current_date - 90";
    ui.act(cx, |window, cx| {
        tab.update(cx, |t, cx| t.replay_run(jnana_db::Engine::Postgres, 1, jnana_query::test_support::unknown(0, sql), window, cx))
    });
    let m = tab.read_with(cx, |t, _| t.messages().first().cloned()).expect("a message");
    assert_eq!((m.tone, m.title.as_str()), (jnana_query::Tone::Unknown, "Outcome unknown"));
    assert_eq!(m.detail.as_ref().unwrap().title, "The connection dropped while this statement ran.");
    assert!(m.copy_sql);
    // The session says it ran inside transaction 7: undone with it.
    let in_flight = jnana_db::InFlight::RolledBack { statement: sql.into(), txn: jnana_db::TxnId::for_test(7) };
    let txn = lost_txn(7, &[sql, "DELETE FROM b WHERE y", "UPDATE c SET z = 2"], 42);
    push(
        &ui,
        cx,
        id,
        vec![SessionEvent::SessionLost {
            end: jnana_db::SessionEnd::Unknown,
            epoch: jnana_db::Epoch::FIRST,
            txn: Some(txn),
            in_flight: Some(in_flight),
            settings: vec![],
            temp_objects: vec![],
        }],
    );
    let m = tab.read_with(cx, |t, _| t.messages().first().cloned()).unwrap();
    assert_eq!((m.tone, m.title.as_str()), (jnana_query::Tone::Muted, "Rolled back with transaction 7"));
    assert_eq!(
        m.detail.unwrap().body,
        "It ran inside transaction 7, which the server rolls back, so it has no effect. Neither do the transaction’s other 2 writes."
    );
}

#[gpui_kit::test]
fn a_drift_note_follows_its_statement(cx: &mut TestAppContext) {
    let ui = boot(cx);
    simulated(&ui, cx);
    let tab = ui.front(cx);
    let note = "The server’s read-only mode was turned off by this statement and has been turned back on.";
    ui.act(cx, |window, cx| {
        tab.update(cx, |t, cx| {
            t.replay_run(jnana_db::Engine::MySql, 1, jnana_query::test_support::with_drift(0, "SET @@tx_read_only = 0", note), window, cx)
        })
    });
    let titles: Vec<_> = tab.read_with(cx, |t, _| t.messages().iter().map(|m| (m.tone, m.title.clone())).collect());
    assert_eq!(titles.len(), 2);
    assert_eq!(titles[1], (jnana_query::Tone::Warning, note.to_string()));
}

#[gpui_kit::test]
fn run_again_is_offered_only_when_nothing_of_the_run_was_sent(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = simulated(&ui, cx);
    let tab = ui.front(cx);
    // Statement 1 ran (and committed); statement 2 found the session lost.
    let mut events = jnana_query::test_support::affected(0, "INSERT INTO t VALUES (1)", 1);
    events.extend(jnana_query::test_support::not_sent(1, "SELECT 1"));
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.replay_run(jnana_db::Engine::Postgres, 2, events, window, cx)));
    let lost = tab.read_with(cx, |t, _| t.messages().iter().find(|m| m.session_lost).cloned()).expect("the lost message");
    assert!(!lost.offers_run_again, "the INSERT already ran: no Run again of the whole run");
    push(&ui, cx, id, vec![lost_event_free_reconnect()]);
    assert_eq!(tab.read_with(cx, |t, _| t.session_notice().cloned()), None, "no \"did not run; run it again\" notice");
    // Nothing sent at all: Run again is offered.
    ui.act(cx, |window, cx| {
        tab.update(cx, |t, cx| t.replay_run(jnana_db::Engine::Postgres, 1, jnana_query::test_support::not_sent(0, "SELECT 1"), window, cx))
    });
    let lost = tab.read_with(cx, |t, _| t.messages().iter().find(|m| m.session_lost).cloned()).expect("the lost message");
    assert!(lost.offers_run_again);
}

/// A reconnect after a loss the session found between runs (no statement
/// in flight).
fn lost_event_free_reconnect() -> SessionEvent {
    reconnected(vec![])
}
