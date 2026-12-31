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
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use jnana::dialogs::{EditSection, edit_connection};
use jnana_connections::{Asked, ConnStatus, ConnectionRegistry, ProfileStore, SshAsks, password_prompt};
use jnana_db::{SshAuth, SshTunnel};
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

/// Until the SSH card is up, and past the moment it ignores keys.
fn card(ui: &Ui, cx: &mut TestAppContext) {
    let started = Instant::now();
    while !ui.look(cx, |w, _| shown(w, "ssh-card")) {
        assert!(started.elapsed() < Duration::from_secs(15), "no SSH card");
        std::thread::sleep(Duration::from_millis(10));
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
}

/// Types `password` into the SSH card that "Enter password…" opens, and lets
/// the sign-in end.
fn enter(ui: &Ui, cx: &mut TestAppContext, id: Uuid, password: &str) {
    ui.click(cx, "explorer-enter-password");
    card(ui, cx);
    ui.type_text(cx, password);
    ui.click(cx, "ssh-card-primary");
    settle(cx, id);
}

/// A refused SSH password: Enter password… asks for it, and only what is
/// typed reaches the SSH host, the same again included.
#[gpui_kit::test]
fn enter_password_after_a_refused_ssh_password_asks_for_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    // Headless tests follow no desk of their own accord: no card would open.
    cx.update(SshAsks::follow_desk_for_test);
    let (port, tried) = jnana_db::fake_ssh("right");
    let mut p = profile().clone();
    p.id = Uuid::new_v4();
    p.name = "Shop Tunnelled".into();
    p.password = "db".into();
    p.tls_mode = jnana_db::TlsMode::Off;
    let mut tunnel = SshTunnel::new("127.0.0.1", "ann");
    tunnel.port = port;
    tunnel.auth = SshAuth::Password;
    tunnel.secret = "old".into();
    p.ssh = Some(tunnel);
    let id = p.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    let passwords = || tried.lock().clone();
    let ws = ui.workspace.clone();
    // The person's Connect, then its tab: opening a tab alone connects by
    // itself, which never asks.
    ui.act(cx, |window, cx| {
        ConnectionRegistry::global(cx).update(cx, |r, cx| r.connect(id, Asked::ByPerson, cx));
        ws.update(cx, |ws, cx| ws.open_connection(id, window, cx));
    });
    card(&ui, cx);
    ui.click(cx, "ssh-card-other");
    settle(cx, id);
    assert_eq!(passwords(), ["old"]);

    ui.click(cx, "explorer-enter-password");
    card(&ui, cx);
    assert_eq!(passwords(), ["old"], "nothing goes before it is typed");
    ui.look(cx, |w, _| {
        let value = |id: &'static str| w.find(id).value().unwrap_or_default().to_string();
        assert_eq!(value("ssh-card-title"), format!("Sign in to 127.0.0.1:{port}"));
        assert_eq!(value("ssh-card-line-0"), "The SSH password saved for ann on this server didn’t sign in.");
    });
    ui.type_text(cx, "nope");
    ui.click(cx, "ssh-card-primary");
    settle(cx, id);
    assert_eq!(passwords(), ["old", "nope"]);
    enter(&ui, cx, id, "nope");
    assert_eq!(passwords(), ["old", "nope", "nope"], "typed anew, sent once more");

    let failed = |cx: &mut TestAppContext, said: &str| {
        let error = format!("127.0.0.1 refused the sign-in. Check the user and the key or password for this host.\n{said}");
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.fail_for_test(id, &error, std::time::SystemTime::now(), cx)));
        cx.run_until_parked();
    };
    // Which hop refused isn't known: nothing is left out and nothing lifted.
    failed(cx, "Through gate.example.com: gate.example.com refused the password for ann.");
    ui.click(cx, "explorer-enter-password");
    settle(cx, id);
    assert_eq!(passwords(), ["old", "nope", "nope"], "the saved one stays held");

    // A server's own words say nothing of which hop it was.
    failed(cx, "127.0.0.1 refused the password for ann. The server said: “Through the gate”.");
    enter(&ui, cx, id, "right");
    assert_eq!(passwords(), ["old", "nope", "nope", "right"]);
}

/// A refused SSH key: no surface offers a password, and what still calls for
/// one opens the SSH settings and connects nothing.
#[gpui_kit::test]
fn a_refused_ssh_key_gets_the_settings_not_a_password_box(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    let refused = "bastion.example.com refused the sign-in. Check the user and the key or password for this host.\n\
                   bastion.example.com refused the key for app. It accepts: publickey, password.";
    cx.update(|cx| {
        ProfileStore::global(cx).update(cx, |s, cx| {
            let mut p = s.profile(id).expect("the test profile").clone();
            let mut tunnel = SshTunnel::new("bastion.example.com", "app");
            tunnel.auth = SshAuth::KeyFile("/nowhere/id_ed25519".into());
            p.ssh = Some(tunnel);
            s.save(p, cx);
        })
    });
    cx.run_until_parked();
    ui.act(cx, |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |r, cx| {
            r.fail_for_test(id, refused, std::time::SystemTime::now(), cx);
            r.set_failed_by_for_test(id, jnana_db::Speaker::Ssh, cx);
        })
    });
    ui.press(cx, "secondary-shift-d");
    ui.look(cx, |w, _| {
        assert!(!has_visible_label(w, "Enter password…"), "no password would help");
        assert!(shown(w, "explorer-edit-connection"));
    });
    ui.act(cx, |window, cx| password_prompt::enter_password(id, window, cx));
    ui.look(cx, |w, cx| {
        assert!(w.has_active_dialog(cx), "the settings");
        assert!(!shown(w, "ask-password") && !shown(w, "ssh-card"), "no password box");
    });
    let status = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id));
    assert!(matches!(status, ConnStatus::Failed(_)), "nothing was connected: {status:?}");
}
