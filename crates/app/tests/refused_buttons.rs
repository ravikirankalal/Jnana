//! After a server refused a password, every place that offers Try again,
//! Reconnect or Connect really tries, once per press, and nothing tries by
//! itself; counted at a fake server. A new place that asks the registry
//! must say `Asked::ByPerson` to compile; give it a line here too.
//!
//! Not here: what a refusal covers (`jnana-db`'s `refused` tests).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::common::*;
use gpui_kit::TestAppContext;
use jnana::dialogs::{EditSection, edit_connection};
use jnana_connections::{Asked, ConnStatus, ConnectionRegistry, ProfileStore, password_prompt};
use jnana_ui::status::ConnAction;
use uuid::Uuid;

/// A PostgreSQL that refuses every sign-in, and how many reached it.
fn refusing() -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let count = count.clone();
            std::thread::spawn(move || {
                let mut said = [0u8; 4096];
                // The reach check says nothing: not a sign-in.
                if socket.read(&mut said).is_ok_and(|n| n > 0) {
                    count.fetch_add(1, Ordering::SeqCst);
                    let body = "SFATAL\0VFATAL\0C28P01\0Mpassword authentication failed for user \"ann\"\0\0";
                    let mut packet = vec![b'E'];
                    packet.extend((body.len() as u32 + 4).to_be_bytes());
                    packet.extend(body.bytes());
                    let _ = socket.write_all(&packet);
                }
            });
        }
    });
    (port, asked)
}

/// Lets the sign-in under way end.
fn settle(cx: &mut TestAppContext, id: Uuid) {
    let started = Instant::now();
    let mut quiet = 0;
    while quiet < 20 && started.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(10));
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        let busy = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id) == ConnStatus::Connecting);
        quiet = if busy { 0 } else { quiet + 1 };
    }
}

/// The refusal is in before the runs come (a restored window's own connect
/// ended first, as under load): six runs send nothing, Try again sends once.
#[gpui_kit::test]
fn runs_after_a_refusal_send_nothing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (port, asked) = refusing();
    let mut p = profile().clone();
    p.id = Uuid::new_v4();
    p.name = "Shop Restored".into();
    p.port = port;
    p.user = "ann".into();
    p.password = "stale-restored".into();
    p.tls_mode = jnana_db::TlsMode::Off;
    let id = p.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    let count = || asked.load(Ordering::SeqCst);
    let ws = ui.workspace.clone();
    ui.act(cx, |window, cx| ws.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    settle(cx, id);
    assert_eq!(count(), 1);

    for run in 1..=6 {
        ui.press(cx, "secondary-t");
        ui.type_text(cx, "select 1");
        ui.press(cx, "secondary-enter");
        settle(cx, id);
        assert_eq!(count(), 1, "run {run}");
    }
    ui.act(cx, |window, cx| ws.update(cx, |ws, cx| ws.request_reconnect(id, window, cx)));
    settle(cx, id);
    assert_eq!(count(), 2, "Try again");
}

#[gpui_kit::test]
fn every_try_again_after_a_refusal_really_tries(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (port, asked) = refusing();
    let mut p = profile().clone();
    p.id = Uuid::new_v4();
    p.name = "Shop Stale".into();
    p.port = port;
    p.user = "ann".into();
    p.password = "stale".into();
    p.tls_mode = jnana_db::TlsMode::Off;
    let id = p.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    let count = || asked.load(Ordering::SeqCst);
    let ws = ui.workspace.clone();

    // By itself: the first goes, and nothing after it.
    let by_itself = |cx: &mut TestAppContext| {
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connect(id, Asked::ByItself, cx)));
        settle(cx, id);
    };
    by_itself(cx);
    assert_eq!(count(), 1);
    ui.act(cx, |window, cx| ws.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    settle(cx, id);
    by_itself(cx);
    assert_eq!(count(), 1, "nothing sends it again by itself");

    // Each place the person can press. Every one sends once.
    let tried = |cx: &mut TestAppContext, place: &str, before: usize| {
        settle(cx, id);
        assert_eq!(count(), before + 1, "{place}");
    };

    let before = count();
    ui.click(cx, "explorer-retry-connect");
    tried(cx, "the sidebar's Try again", before);

    // The header, the switcher and the connection tab's menu.
    let before = count();
    ui.act(cx, |window, cx| ws.update(cx, |ws, cx| ws.request_reconnect(id, window, cx)));
    tried(cx, "Reconnect in the header and menus", before);

    let before = count();
    ui.act(cx, |window, cx| password_prompt::enter_password(id, window, cx));
    ui.type_text(cx, "stale");
    ui.press(cx, "enter");
    by_itself(cx);
    assert_eq!(count(), before + 1, "Enter password…, typed the same");

    ui.act(cx, |window, cx| ws.update(cx, |ws, cx| ws.open_terminal(Some(id), window, cx)));
    settle(cx, id);
    let terminal = ws.read_with(cx, |ws, _| ws.terminal_tabs()).pop().expect("a terminal");
    let before = count();
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.run_conn_action(ConnAction::Retry, window, cx)));
    tried(cx, "the terminal's Try again", before);

    let before = count();
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.run_conn_action(ConnAction::Connect, window, cx)));
    tried(cx, "the terminal's Connect", before);

    let before = count();
    ui.act(cx, |window, cx| edit_connection(id, EditSection::Connection, window, cx));
    ui.click(cx, "test-only");
    tried(cx, "the dialog's Test", before);

    by_itself(cx);
    assert_eq!(count(), before + 1, "and still nothing by itself");
}
