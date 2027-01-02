//! Headless tests of an agent's reconnect of a connection (canvas
//! "terminal not connected", boards f1–f4): a refused password is not
//! tried again until it changes, Stop ends the attempts at once, the
//! status bar says it while it runs, and Activity keeps who, why and the
//! exact answer. Each test uses a connection of its own (the store is
//! shared with tests running meanwhile).

use std::cell::RefCell;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::common::*;
use gpui_kit::TestAppContext;
use jnana::agents::reconnect::{Key, status_line, stop};
use jnana_connections::{ConnStatus, ConnectionRegistry, ProfileStore};
use serde_json::Value;
use uuid::Uuid;

/// A saved connection of this test's own (the fixture's dead server, a
/// database only it uses), changed by `edit`.
fn own(cx: &mut TestAppContext, name: &str, edit: impl FnOnce(&mut jnana_db::ConnectionProfile)) -> Uuid {
    let mut p = profile().clone();
    p.id = Uuid::new_v4();
    p.name = name.into();
    p.database = format!("reconnect_{}", p.id.simple());
    edit(&mut p);
    let id = p.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    id
}

fn forget(cx: &mut TestAppContext, id: Uuid) {
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.delete(id, cx)));
}

type Answer = Rc<RefCell<Option<Result<Value, jnana::agents::errors::AgentError>>>>;

/// Starts Claude Code's reconnect of `id`; its answer lands in the cell.
fn start(cx: &mut TestAppContext, id: Uuid, why: &'static str) -> Answer {
    let out: Answer = Rc::default();
    let cell = out.clone();
    cx.spawn(move |mut cx| async move {
        let answer = jnana::agents::reconnect_connection_for_test("Claude Code", id, why, &mut cx).await;
        *cell.borrow_mut() = Some(answer);
    })
    .detach();
    cx.run_until_parked();
    out
}

fn json_of(answer: &Answer) -> Value {
    match answer.borrow().as_ref().expect("answered") {
        Ok(v) => v.clone(),
        Err(e) => e.to_json(),
    }
}

/// Activity's last entry on `id`: its header and the answer it keeps.
fn last_told(cx: &mut TestAppContext, id: Uuid) -> (String, String) {
    cx.update(|cx| {
        let steps = jnana::agent_steps::AgentSteps::global(cx);
        let steps = steps.read(cx);
        let ix = steps.entries(id).len().checked_sub(1).expect("an Activity entry");
        (steps.entries(id)[ix].title.clone(), steps.told(id, ix).expect("what it was told").answer.clone())
    })
}

/// A refused SSH key is told as one: nothing about a password, and nothing
/// is sent.
#[gpui_kit::test]
fn a_refused_ssh_key_is_not_called_a_password(cx: &mut TestAppContext) {
    let _ui = boot(cx);
    let id = own(cx, "Shop Keyed", |_| {});
    let error = "bastion refused the sign-in. Check the user and the key or password for this host.\nbastion refused the key for ops.";
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.fail_for_test(id, error, SystemTime::now(), cx)));

    let v = json_of(&start(cx, id, "check the orders count again"));
    assert_eq!((v["status"].as_str(), v["reason"].as_str(), v["detail"].as_str()), (Some("not_run"), Some("ssh_sign_in_refused"), Some("Key refused")), "{v}");
    let note = v["note"].as_str().unwrap();
    assert!(note.contains("SSH settings") && !note.contains("password"), "{note}");
    assert!(matches!(cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id)), ConnStatus::Failed(ref e) if e == error), "nothing was sent");
    forget(cx, id);
}

#[gpui_kit::test]
fn a_refused_password_is_not_tried_again_until_the_user_changes_it(cx: &mut TestAppContext) {
    let _ui = boot(cx);
    let id = own(cx, "Shop Refused", |p| p.password = "wrong".into());
    let refused_at = SystemTime::now() - Duration::from_secs(60);
    let error = "FATAL 28P01: password authentication failed for user \"postgres\"";
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.fail_for_test(id, error, refused_at, cx)));

    let answer = start(cx, id, "check the orders count again");
    let v = json_of(&answer);
    assert_eq!(v["code"], "needs_user", "{v}");
    assert_eq!((v["status"].as_str(), v["reason"].as_str()), (Some("not_run"), Some("password_refused")), "{v}");
    assert_eq!(v["refused_at"], chrono::DateTime::<chrono::Local>::from(refused_at).format("%H:%M %:z").to_string());
    assert!(matches!(cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id)), ConnStatus::Failed(ref e) if e == error), "nothing was sent");
    let (head, told) = last_told(cx, id);
    assert_eq!(head, "Claude Code’s reconnect: not run");
    assert!(told.contains("password_refused"), "Activity keeps the exact answer: {told}");

    // The user enters a new password: now it may try (and the status bar
    // says so), and Stop ends it at once.
    cx.update(|cx| {
        let mut p = ProfileStore::global(cx).read(cx).profile(id).cloned().expect("saved");
        p.password = "right".into();
        ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    let answer = start(cx, id, "the user entered the password");
    assert!(answer.borrow().is_none(), "still trying");
    assert_eq!(cx.update(|cx| status_line(cx)).as_deref(), Some("Claude Code is reconnecting Shop Refused · attempt 1 of 3"));
    assert!(cx.update(|cx| stop(Key::Connection(id), cx)), "a reconnect to stop");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let v = json_of(&answer);
    assert_eq!((v["status"].as_str(), v["by"].as_str(), v["attempts"].as_u64()), (Some("stopped"), Some("user"), Some(1)), "{v}");
    assert_eq!(v["note"], "The user stopped your reconnect. Nothing ran.");
    assert_eq!(cx.update(|cx| status_line(cx)), None, "off the status bar");
    let status = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id));
    assert!(matches!(status, ConnStatus::Failed(_)), "nothing opened behind the user's back: {status:?}");
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    let status = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id));
    assert!(matches!(status, ConnStatus::Failed(_)), "nor later: {status:?}");
    let (head, _) = last_told(cx, id);
    assert_eq!(head, "You stopped Claude Code’s reconnect");
    forget(cx, id);
}

#[gpui_kit::test]
fn an_idle_production_connection_is_connected_by_an_agents_call_in_sight(cx: &mut TestAppContext) {
    let _ui = boot(cx);
    let id = own(cx, "Orders prod", |p| p.environment = Some(jnana_db::Environment::Production));
    let answer = start(cx, id, "count today's orders");
    assert!(answer.borrow().is_none(), "connecting, not refused");
    assert_eq!(cx.update(|cx| status_line(cx)).as_deref(), Some("Claude Code is reconnecting Orders prod · attempt 1 of 3"));
    assert!(cx.update(|cx| stop(Key::Connection(id), cx)), "the user can stop it");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let v = json_of(&answer);
    assert_eq!((v["status"].as_str(), v["by"].as_str()), (Some("stopped"), Some("user")), "{v}");
    forget(cx, id);
}

#[gpui_kit::test]
fn a_connected_connection_answers_connected_without_trying(cx: &mut TestAppContext) {
    let _ui = boot(cx);
    let id = own(cx, "Shop Up", |_| {});
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    let answer = start(cx, id, "check it");
    let v = json_of(&answer);
    assert_eq!((v["status"].as_str(), v["attempts"].as_u64()), (Some("connected"), Some(0)), "{v}");
    assert_eq!(v["connection"], "Shop Up");
    // QA N2: even a reconnect that had nothing to do is in Activity, as a
    // step, with the exact answer.
    let (head, told) = last_told(cx, id);
    assert_eq!(head, "Claude Code’s reconnect: already connected");
    assert!(told.contains("\"connected\""), "{told}");
    let step = cx.update(|cx| jnana::agent_steps::AgentSteps::global(cx).read(cx).entries(id).last().and_then(|e| e.step));
    assert!(step.is_some(), "it counts as a step");
    forget(cx, id);
}

/// A TCP proxy on a local port to `to`, as QA's 5499→5432; `kill` stops
/// it: the port refuses and every open socket is shut (the sessions
/// through it are dead, though nothing told them).
struct Proxy {
    port: u16,
    stop: Arc<AtomicBool>,
    open: Arc<Mutex<Vec<TcpStream>>>,
}

impl Proxy {
    fn start(to: &'static str) -> Proxy {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        listener.set_nonblocking(true).expect("non-blocking");
        let port = listener.local_addr().expect("its address").port();
        let stop = Arc::new(AtomicBool::new(false));
        let open: Arc<Mutex<Vec<TcpStream>>> = Arc::default();
        let (s, o) = (stop.clone(), open.clone());
        std::thread::spawn(move || {
            while !s.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((client, _)) => {
                        let Ok(server) = TcpStream::connect(to) else { continue };
                        _ = client.set_nonblocking(false);
                        for (mut from, mut into) in [(client.try_clone().expect("clone"), server.try_clone().expect("clone")), (server.try_clone().expect("clone"), client.try_clone().expect("clone"))] {
                            std::thread::spawn(move || {
                                _ = std::io::copy(&mut from, &mut into);
                                _ = into.shutdown(Shutdown::Both);
                            });
                        }
                        o.lock().expect("lock").extend([client, server]);
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
            // The listener closes here: the port refuses.
        });
        Proxy { port, stop, open }
    }

    fn kill(&self) {
        self.stop.store(true, Ordering::SeqCst);
        for s in self.open.lock().expect("lock").drain(..) {
            _ = s.shutdown(Shutdown::Both);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Runs the app and the real sockets until `done`, advancing the app's
/// clock as it goes; whether `done` came within `secs`.
fn pump_until(cx: &mut TestAppContext, secs: u64, mut done: impl FnMut(&mut TestAppContext) -> bool) -> bool {
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_secs(secs) {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        if done(cx) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// QA N1, recheck 3: the local Postgres through a proxy, connected; the
/// proxy dies (the app's sockets are dead, nothing has noticed yet). The
/// agent's reconnect must not say connected (it did: the pid saved at
/// connect, and an attempt that closed the lost session counted as
/// connected with no pid). It makes its attempts against the refused
/// port and says not connected. Needs the local test Postgres
/// (postgres/jnana@localhost:5432/shop); skipped without it.
#[gpui_kit::test]
fn a_dropped_connection_through_a_dead_proxy_is_not_called_connected(cx: &mut TestAppContext) {
    const SERVER: &str = "127.0.0.1:5432";
    if TcpStream::connect_timeout(&SERVER.parse().expect("an address"), Duration::from_millis(300)).is_err() {
        eprintln!("skipped: no local Postgres at {SERVER}");
        return;
    }
    let _ui = boot(cx);
    let proxy = Proxy::start(SERVER);
    let port = proxy.port;
    let id = own(cx, "Shop Proxy", |p| {
        p.engine = jnana_db::Engine::Postgres;
        p.host = "127.0.0.1".into();
        p.port = port;
        p.database = "shop".into();
        p.user = "postgres".into();
        p.password = "jnana".into();
        p.environment = None;
    });
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connect(id, jnana_connections::Asked::ByItself, cx)));
    let connected = pump_until(cx, 30, |cx| cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id)) == ConnStatus::Connected);
    assert!(connected, "connects through the proxy: {:?}", cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id)));

    proxy.kill();
    let answer = start(cx, id, "the orders query failed");
    assert!(pump_until(cx, 90, |_| answer.borrow().is_some()), "answers");
    let v = json_of(&answer);
    assert_ne!(v["status"], "connected", "the server is gone: {v}");
    assert_eq!((v["status"].as_str(), v["attempts"].as_u64()), (Some("not_connected"), Some(3)), "{v}");
    let (head, _) = last_told(cx, id);
    assert_ne!(head, "Claude Code’s reconnect: already connected");

    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.disconnect(id, cx)));
    pump_until(cx, 2, |_| false);
    forget(cx, id);
}

/// QA N1: a connection whose session went away (found lost) is not
/// "already connected": the reconnect makes its attempts and says how
/// they ended.
#[gpui_kit::test]
fn a_connection_whose_session_dropped_is_reconnected_not_called_connected(cx: &mut TestAppContext) {
    use jnana_db::{Link, SessionEvent, SessionSnapshot};
    let _ui = boot(cx);
    let id = own(cx, "Shop Dropped", |_| {});
    cx.update(|cx| {
        ConnectionRegistry::global(cx).update(cx, |r, cx| {
            r.simulate_session(id, cx);
            let lost = SessionSnapshot { rev: 1, link: Link::Lost, txn: None, running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
            r.push_session_events(id, vec![SessionEvent::State(lost)], cx);
        })
    });
    assert!(cx.update(|cx| ConnectionRegistry::global(cx).read(cx).connection_lost(id)), "the session was found lost");

    let answer = start(cx, id, "the orders query failed");
    assert!(answer.borrow().is_none(), "it tries instead of answering connected");
    assert_eq!(cx.update(|cx| status_line(cx)).as_deref(), Some("Claude Code is reconnecting Shop Dropped · attempt 1 of 3"));
    for gap in [2, 5] {
        cx.executor().advance_clock(Duration::from_secs(gap));
        cx.run_until_parked();
    }
    let v = json_of(&answer);
    assert_eq!((v["status"].as_str(), v["attempts"].as_u64()), (Some("not_connected"), Some(3)), "{v}");
    assert_ne!(v["status"], "connected");
    let (head, told) = last_told(cx, id);
    assert_eq!(head, "Claude Code’s reconnect: still not answering");
    assert!(told.contains("not_connected"), "{told}");
    forget(cx, id);
}
