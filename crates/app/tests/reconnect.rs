//! Headless tests of an agent's reconnect of a connection (canvas
//! "terminal not connected", boards f1–f4): a refused password is not
//! tried again until it changes, Stop ends the attempts at once, the
//! status bar says it while it runs, and Activity keeps who, why and the
//! exact answer. Each test uses a connection of its own (the store is
//! shared with tests running meanwhile).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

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
    assert_eq!(v["refused_at"], jnana_ui::status::clock(refused_at));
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
fn a_production_connection_waiting_for_connect_is_not_reconnected(cx: &mut TestAppContext) {
    let _ui = boot(cx);
    let id = own(cx, "Orders prod", |p| p.environment = Some(jnana_db::Environment::Production));
    let answer = start(cx, id, "count today's orders");
    let v = json_of(&answer);
    assert_eq!((v["status"].as_str(), v["reason"].as_str()), (Some("not_run"), Some("waits_for_connect")), "{v}");
    assert_eq!(cx.update(|cx| ConnectionRegistry::global(cx).read(cx).status(id)), ConnStatus::Idle, "not connected behind the user's back");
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
            let lost = SessionSnapshot { rev: 1, link: Link::Lost, txn: None, running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![] };
            r.push_session_events(id, vec![SessionEvent::State(lost)], cx);
        })
    });
    assert!(cx.update(|cx| ConnectionRegistry::global(cx).read(cx).is_lost(id)), "the session was found lost");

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
