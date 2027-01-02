//! What an agent is told when its call did less, or other, than it might
//! think: a COMMIT with nothing open, a file the user changed, and `text`
//! for a file that exists. Through the tools, with no database.
//!
//! Run: `cargo test -p jnana --test app agent_truth::`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use crate::common::*;
use gpui_kit::{TestAppContext, Task};
use jnana_connections::ConnectionRegistry;
use jnana_db::{Gated, Outcome, StatementKind, StatementResult};
use serde_json::{Value, json};

const AGENT: &str = "Claude Code";

fn hold(ui: &Ui, cx: &mut TestAppContext) {
    let id = profile().id;
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    cx.update(|cx| {
        jnana::agents::hold_for_test(AGENT, id, cx);
        jnana::agents::register_name_for_test("RaviBot", cx);
    });
    cx.run_until_parked();
    ui.look(cx, |_, _| ());
}

/// The agent runs a file of `text` in a transaction that then ends by
/// `cause`, and runs it again; `lost`: whether that second run is refused.
fn file_run_after_a_rollback(cx: &mut TestAppContext, text: &str, cause: jnana_db::RollbackCause, lost: bool) {
    let ui = boot(cx);
    hold(&ui, cx);
    let (window, workspace) = (ui.window, ui.workspace.clone());
    cx.update(|cx| jnana::agents::follow_registry_for_test(window, workspace, cx));
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, true, "2026-12-23 10:00")));
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    cx.update(|cx| jnana::agents::give_terminal_for_test(&terminal, cx));
    let open = json!({ "path": "agent-lost.sql", "text": text, "connection": PROFILE_NAME, "reason": "Freeze" });
    let opened = answer(&ui, cx, "open_file", open);
    let holds = |cx: &mut TestAppContext| ui.tabs(cx).into_iter().find(|t| t.read_with(cx, |t, cx| t.sql(cx).contains("status = 'x'")));
    pump(&ui, cx, |cx| holds(cx).is_some());
    let file = holds(cx).expect("the file's tab");
    let sent: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = sent.clone();
    ui.act(cx, |_, cx| {
        file.update(cx, |t, _| {
            t.simulate(Rc::new(move |script: &str, _, _| {
                seen.borrow_mut().push(script.to_string());
                None
            }))
        })
    });
    let run = json!({ "file": opened["handle"], "reason": "Freeze the accounts" });
    let id = profile().id;
    let txn = jnana_db::TxnId::for_test(9);
    let published = |rev: u64, open: bool| {
        let now = std::time::Instant::now();
        let txn = open.then(|| jnana_db::TxnInfo {
            id: txn,
            epoch: jnana_db::Epoch::FIRST,
            opened_by: jnana_db::TxnOrigin::Confirming,
            opened_at: now,
            last_activity: now,
            deadline: None,
            writes: jnana_db::Writes::for_test(vec!["update accounts set status = 'x'".into()]),
            rows_changed: 1,
        });
        let snapshot = jnana_db::SessionSnapshot { rev, link: jnana_db::Link::Connected, txn, running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
        jnana_db::SessionEvent::State(snapshot)
    };
    let push = |cx: &mut TestAppContext, events: Vec<jnana_db::SessionEvent>| {
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
        cx.run_until_parked();
    };
    // The agent's own run comes first: a transaction open before it had run
    // anything here would be the user's.
    let mine = answer(&ui, cx, "run_file", run.clone());
    assert_eq!(sent.borrow().len(), 1, "{mine}");
    push(cx, vec![jnana_db::SessionEvent::TxnOpened(txn), published(1, true)]);
    let first = answer(&ui, cx, "run_file", run.clone());
    assert_eq!(sent.borrow().len(), 2, "{first}");
    let ended = jnana_db::SessionEvent::TxnRolledBack { txn, cause, statements: 1, rows_changed: 1 };
    push(cx, vec![ended, published(2, false)]);
    let out = answer(&ui, cx, "run_file", run.clone());
    if !lost {
        assert_eq!(sent.borrow().len(), 3, "its own answer said it: {out}");
    } else {
        assert_eq!((out["code"].as_str(), out["status"].as_str()), (Some("transaction_lost"), Some("not_run")), "{out}");
        assert_eq!(sent.borrow().len(), 2, "{:?}", sent.borrow());
        let again = answer(&ui, cx, "run_file", run);
        assert_eq!(sent.borrow().len(), 3, "told once: {again}");
    }
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, false, "")));
}

/// A run_file refused for the user's transaction is seen in Agent activity,
/// as a refused run in a terminal is.
#[gpui_kit::test]
fn a_file_run_refused_for_the_users_transaction_has_its_line(cx: &mut TestAppContext) {
    let ui = boot(cx);
    hold(&ui, cx);
    let id = profile().id;
    let open = json!({ "path": "agent-refused.sql", "text": "select 1;", "connection": PROFILE_NAME, "reason": "Look" });
    let opened = answer(&ui, cx, "open_file", open);
    // Open before the agent ran anything there: the user's.
    let txn = jnana_db::TxnId::for_test(9);
    let now = std::time::Instant::now();
    let info = jnana_db::TxnInfo {
        id: txn,
        epoch: jnana_db::Epoch::FIRST,
        opened_by: jnana_db::TxnOrigin::User,
        opened_at: now,
        last_activity: now,
        deadline: None,
        writes: jnana_db::Writes::for_test(vec!["update accounts set status = 'x'".into()]),
        rows_changed: 1,
    };
    let snapshot = jnana_db::SessionSnapshot { rev: 1, link: jnana_db::Link::Connected, txn: Some(info), running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
    let events = vec![jnana_db::SessionEvent::TxnOpened(txn), jnana_db::SessionEvent::State(snapshot)];
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
    cx.run_until_parked();
    let out = answer(&ui, cx, "run_file", json!({ "file": opened["handle"], "reason": "Count them" }));
    assert_eq!(out["code"], "needs_user", "{out}");
    let seen = cx.update(|cx| {
        jnana::agent_steps::AgentSteps::global(cx)
            .read(cx)
            .entries(id)
            .iter()
            .any(|e| e.title.starts_with("Run ") && e.outcome.as_deref() == Some("not run: you have a transaction open in this tab") && e.reason == "Count them")
    });
    assert!(seen, "its line is in Agent activity");
}

/// A file's run after the agent's writes there were rolled back behind it
/// is not sent, once.
#[gpui_kit::test]
fn a_file_run_after_a_rollback_behind_the_agent_is_refused_once(cx: &mut TestAppContext) {
    file_run_after_a_rollback(cx, "update accounts set status = 'x';", jnana_db::RollbackCause::Timeout, true);
}

/// A COMMIT the server turned into a rollback says so itself: the next run
/// is not refused for it again.
#[gpui_kit::test]
fn a_commit_the_server_rolled_back_is_not_refused_again(cx: &mut TestAppContext) {
    file_run_after_a_rollback(cx, "update accounts set status = 'x';\ncommit;", jnana_db::RollbackCause::Server, false);
}

/// Reading the schema of a connection another agent holds leaves the panel
/// that agent's; the read's row is the reader's own.
#[gpui_kit::test]
fn a_catalog_read_on_anothers_connection_leaves_it_theirs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let fake = cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, _| c.simulate_metadata(id)));
    fake.set_objects(vec![jnana_db::DbObject { schema: "public".into(), name: "orders".into(), kind: jnana_db::ObjectKind::Table, row_estimate: None, size_bytes: None }]);
    fake.ungate_objects();
    hold(&ui, cx);
    cx.update(|cx| {
        jnana::agents::hold_by_another_for_test("OtherBot", id, cx);
        jnana::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| s.set_agent(id, "OtherBot", cx));
    });
    let out = answer(&ui, cx, "search_objects", json!({ "query": "ord", "connection": PROFILE_NAME, "reason": "Find the orders table" }));
    assert!(out["step"].is_u64(), "{out}");
    cx.update(|cx| {
        let steps = jnana::agent_steps::AgentSteps::global(cx);
        let steps = steps.read(cx);
        assert_eq!(steps.agent(id), Some("OtherBot"));
        let row = steps.entries(id).iter().rev().find(|e| e.step.is_some()).expect("the read's row");
        assert!(row.agent_name.as_deref().is_some_and(|n| n != "OtherBot"), "{:?}", row.agent_name);
    });
}

/// A catalog read with no terminal open stands in Agent activity all the
/// same, and its answer names the connection it read.
#[gpui_kit::test]
fn a_catalog_read_with_no_terminal_is_seen_and_names_its_connection(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let fake = cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, _| c.simulate_metadata(id)));
    fake.set_objects(vec![jnana_db::DbObject { schema: "public".into(), name: "orders".into(), kind: jnana_db::ObjectKind::Table, row_estimate: None, size_bytes: None }]);
    fake.ungate_objects();
    hold(&ui, cx);
    let out = answer(&ui, cx, "search_objects", json!({ "query": "ord", "reason": "Find the orders table" }));
    assert_eq!((out["connection"].as_str(), out["found"].as_u64()), (Some(PROFILE_NAME), Some(1)), "{out}");
    assert!(out["step"].is_u64(), "{out}");
    let seen = cx.update(|cx| {
        let steps = jnana::agent_steps::AgentSteps::global(cx);
        steps.read(cx).entries(id).iter().any(|e| e.title == "Searched for “ord”" && e.reason == "Find the orders table" && e.outcome.as_deref() == Some("1 found") && e.step.is_some())
    });
    assert!(seen, "its line is in Agent activity");
    // One that fails has its line too, in the words the agent got, and no
    // second one.
    let lines = |cx: &mut TestAppContext| cx.update(|cx| jnana::agent_steps::AgentSteps::global(cx).read(cx).entries(id).len());
    let before = lines(cx);
    let out = answer(&ui, cx, "describe", json!({ "object": "ordes", "reason": "Read its columns" }));
    let message = out["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("no table or view ordes"), "{out}");
    assert_eq!(lines(cx), before + 1, "one line for the call");
    let failed = cx.update(|cx| {
        let steps = jnana::agent_steps::AgentSteps::global(cx);
        let steps = steps.read(cx);
        let ix = steps.entries(id).len() - 1;
        let e = &steps.entries(id)[ix];
        e.title == "Describe ordes" && e.outcome.as_deref() == Some("failed") && e.reason == "Read its columns" && steps.told(id, ix).is_some_and(|t| t.failed && t.sub == message)
    });
    assert!(failed, "the failed read's line");
}

fn call(ui: &Ui, cx: &mut TestAppContext, tool: &str, args: Value) -> Task<Result<Value, Value>> {
    let (window, workspace) = (ui.window, ui.workspace.clone());
    cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, tool, args, cx))
}

/// Lets the call's waits pass until `done`.
fn pump(ui: &Ui, cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    for _ in 0..600 {
        if done(cx) {
            return;
        }
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        ui.look(cx, |_, _| ());
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the call didn't get there");
}

fn answer(ui: &Ui, cx: &mut TestAppContext, tool: &str, args: Value) -> Value {
    let task = call(ui, cx, tool, args);
    wait_for(ui, cx, task)
}

fn wait_for(ui: &Ui, cx: &mut TestAppContext, task: Task<Result<Value, Value>>) -> Value {
    let done: Rc<RefCell<Option<Value>>> = Rc::default();
    let out = done.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            let answer = task.await.unwrap_or_else(|refused| refused);
            *out.borrow_mut() = Some(answer);
        })
        .detach()
    });
    pump(ui, cx, |_| done.borrow().is_some());
    done.borrow_mut().take().expect("answered")
}

/// While the transaction open in a terminal is the user's, the agent runs
/// nothing there, whatever the text, and asks Jnana to roll back nothing of
/// it. With nothing open, and for its own BEGIN; …; ROLLBACK, everything runs
/// as before.
#[gpui_kit::test]
fn an_agent_ends_nothing_of_the_users_transaction(cx: &mut TestAppContext) {
    use jnana_db::Engine;
    let ui = boot(cx);
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, true, "2026-12-23 10:00")));
    let cases: [(Engine, &[&str], &str); 3] = [
        (Engine::Postgres, &["SELECT nope;", "SELECT 1;", "ROLLBACK;", "ROLLBACK TO SAVEPOINT a;"], "BEGIN; UPDATE t SET a = 1; ROLLBACK;"),
        (Engine::MySql, &["SELECT 1;", "BEGIN;", "/*! ROLLBACK */;", "/*! COMMIT */;"], "BEGIN; UPDATE t SET a = 1; ROLLBACK;"),
        (Engine::Oracle, &["SELECT 1 FROM dual;", "ROLLBACK;", "BEGIN p; END;\n/"], "UPDATE t SET a = 1; ROLLBACK;"),
    ];
    for (engine, refused, own) in cases {
        let mut p = jnana_db::ConnectionProfile::new(engine);
        p.name = format!("users {}", engine.label());
        let id = p.id;
        cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
        cx.update(|cx| {
            jnana::agents::hold_for_test(AGENT, id, cx);
            jnana::agents::register_name_for_test("RaviBot", cx);
        });
        let workspace = ui.workspace.clone();
        let mut opened = None;
        ui.act(cx, |window, cx| opened = workspace.update(cx, |w, cx| w.open_agent_terminal_for_test(id, AGENT, true, window, cx)));
        cx.run_until_parked();
        let terminal = opened.expect("the agent's terminal");
        let sent: Rc<RefCell<Vec<String>>> = Rc::default();
        let seen = sent.clone();
        cx.update(|cx| {
            jnana::agents::give_terminal_for_test(&terminal, cx);
            terminal.update(cx, |t, _| {
                t.force_session_key_for_test(jnana_connections::SessionKey::first(id));
                t.simulate(Rc::new(move |sql: &str| {
                    seen.borrow_mut().push(sql.to_string());
                    Some(Gated::Ran(StatementResult { sql: sql.to_string(), outcome: Outcome::Affected(0), elapsed: Duration::from_millis(3), error_kind: None, note: None, kind: StatementKind::Write, warnings: 0, sent: None }))
                }));
            });
        });
        // A write waits on its card for the user: not long here.
        let run = |sql: &str| json!({ "sql": sql, "terminal": terminal.entity_id().as_u64(), "reason": "Tidy up", "wait_ms": 1000 });
        // Nothing open: they run.
        let out = answer(&ui, cx, "run", run("ROLLBACK;"));
        assert_eq!(sent.borrow().len(), 1, "{engine:?}: {out}");
        let out = answer(&ui, cx, "run", run(own));
        assert!(sent.borrow().len() > 1, "{engine:?}: {out}");
        // A write and its COMMIT on their way as the user's transaction
        // opens: refused right before the send, the COMMIT too.
        let held = call(&ui, cx, "run", json!({ "sql": own.replace("ROLLBACK", "COMMIT"), "terminal": terminal.entity_id().as_u64(), "reason": "Tidy up", "preview_ms": 3000 }));
        cx.run_until_parked();
        let before_call = sent.borrow().len();
        // The user's transaction.
        let txn = jnana_db::TxnId::for_test(9);
        let now = std::time::Instant::now();
        let info = jnana_db::TxnInfo {
            id: txn,
            epoch: jnana_db::Epoch::FIRST,
            opened_by: jnana_db::TxnOrigin::User,
            opened_at: now,
            last_activity: now,
            deadline: None,
            // Nothing counted in it: still the user's.
            writes: jnana_db::Writes::for_test(Vec::new()),
            rows_changed: 0,
        };
        let snapshot = jnana_db::SessionSnapshot { rev: 1, link: jnana_db::Link::Connected, txn: Some(info), running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
        let events = vec![jnana_db::SessionEvent::TxnOpened(txn), jnana_db::SessionEvent::State(snapshot)];
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
        cx.run_until_parked();
        let out = wait_for(&ui, cx, held);
        // Its own terminal: it can wait there too.
        assert!(out["message"].as_str().is_some_and(|m| m.contains("nothing was run") && m.contains("or call wait_transaction")), "{engine:?}: {out}");
        let before = sent.borrow().len();
        assert_eq!(before, before_call, "{engine:?}: {:?}", sent.borrow());
        for sql in refused {
            let out = answer(&ui, cx, "run", run(sql));
            // The executable comments may wait as writes instead.
            if !sql.starts_with("/*!") && !sql.starts_with("BEGIN p") {
                assert!(out["message"].as_str().is_some_and(|m| m.contains("nothing was run")), "{engine:?} {sql}: {out}");
            }
            assert_eq!(sent.borrow().len(), before, "{engine:?} {sql}: {:?}", sent.borrow());
        }
        // Nor rolled back for the agent, though it holds nothing.
        let out = answer(&ui, cx, "wait_transaction", json!({ "terminal": terminal.entity_id().as_u64(), "rollback": true, "reason": "Nothing to keep" }));
        assert!(out["message"].as_str().is_some_and(|m| m.contains("isn't only yours")), "{engine:?}: {out}");
    }
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, false, "")));
}

/// A file tab whose open transaction isn't the agent's own: `run_file` sends
/// nothing into it, reads too, and with nothing open it runs.
#[gpui_kit::test]
fn a_file_run_sends_nothing_into_the_users_transaction(cx: &mut TestAppContext) {
    let ui = boot(cx);
    hold(&ui, cx);
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    cx.update(|cx| jnana::agents::give_terminal_for_test(&terminal, cx));
    let open = json!({ "path": "agent-read.sql", "text": "select 'x';", "connection": PROFILE_NAME, "reason": "Look" });
    let opened = answer(&ui, cx, "open_file", open);
    let holds = |cx: &mut TestAppContext| ui.tabs(cx).into_iter().find(|t| t.read_with(cx, |t, cx| t.sql(cx).contains("select 'x'")));
    pump(&ui, cx, |cx| holds(cx).is_some());
    let file = holds(cx).expect("the file's tab");
    let sent: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = sent.clone();
    ui.act(cx, |_, cx| {
        file.update(cx, |t, _| {
            t.simulate(Rc::new(move |script: &str, _, _| {
                seen.borrow_mut().push(script.to_string());
                None
            }))
        })
    });
    let run = json!({ "file": opened["handle"], "reason": "Look" });
    let id = profile().id;
    let txn = jnana_db::TxnId::for_test(9);
    let now = std::time::Instant::now();
    let info = jnana_db::TxnInfo {
        id: txn,
        epoch: jnana_db::Epoch::FIRST,
        opened_by: jnana_db::TxnOrigin::User,
        opened_at: now,
        last_activity: now,
        deadline: None,
        writes: jnana_db::Writes::for_test(Vec::new()),
        rows_changed: 0,
    };
    let snapshot = jnana_db::SessionSnapshot { rev: 1, link: jnana_db::Link::Connected, txn: Some(info), running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
    let events = vec![jnana_db::SessionEvent::TxnOpened(txn), jnana_db::SessionEvent::State(snapshot)];
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
    cx.run_until_parked();
    // No run of the agent's opened it: the user's.
    let out = answer(&ui, cx, "run_file", run.clone());
    assert!(out["message"].as_str().is_some_and(|m| m.contains("nothing was run")), "{out}");
    assert!(sent.borrow().is_empty(), "{:?}", sent.borrow());
    // They end it: the same call runs.
    let snapshot = jnana_db::SessionSnapshot { rev: 2, link: jnana_db::Link::Connected, txn: None, running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
    let events = vec![jnana_db::SessionEvent::TxnCommitted(txn), jnana_db::SessionEvent::State(snapshot)];
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
    cx.run_until_parked();
    let out = answer(&ui, cx, "run_file", run);
    assert_eq!(sent.borrow().len(), 1, "{out}");
}

/// Refused in the user's own terminal, the agent is told only what it can do
/// there: `wait_transaction` takes an agent's terminals alone.
#[gpui_kit::test]
fn a_refusal_in_the_users_terminal_names_no_wait(cx: &mut TestAppContext) {
    let ui = boot(cx);
    hold(&ui, cx);
    let id = profile().id;
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("the user's terminal");
    cx.update(|cx| {
        terminal.update(cx, |t, _| {
            t.force_session_key_for_test(jnana_connections::SessionKey::first(id));
            t.simulate(Rc::new(|_: &str| None));
        })
    });
    users_txn(cx, jnana_db::TxnId::for_test(9));
    let terminal_id = terminal.entity_id().as_u64();
    for sql in ["select 1;", "commit;"] {
        let out = answer(&ui, cx, "run", json!({ "sql": sql, "terminal": terminal_id, "reason": "Look", "wait_ms": 1000 }));
        let said = out.to_string();
        assert!(!said.contains("wait_transaction"), "{sql}: {out}");
    }
    let refused = answer(&ui, cx, "wait_transaction", json!({ "terminal": terminal_id, "reason": "See" }));
    assert_eq!(refused["code"], "no_terminal", "why it isn't named: {refused}");
}

/// A transaction in the user's terminal that holds only the agent's own
/// writes is the agent's to end, in list_tabs as in its run answers.
#[gpui_kit::test]
fn list_tabs_says_the_agents_own_transaction_in_the_users_terminal(cx: &mut TestAppContext) {
    let ui = boot(cx);
    hold(&ui, cx);
    let id = profile().id;
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, true, "2026-12-23 10:00")));
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("the user's terminal");
    cx.update(|cx| {
        terminal.update(cx, |t, _| {
            t.force_session_key_for_test(jnana_connections::SessionKey::first(id));
            t.simulate(Rc::new(|sql: &str| {
                Some(Gated::Ran(StatementResult { sql: sql.to_string(), outcome: Outcome::Affected(1), elapsed: Duration::from_millis(1), error_kind: None, note: None, kind: StatementKind::Write, warnings: 0, sent: None }))
            }));
        })
    });
    answer(&ui, cx, "run", json!({ "sql": "update accounts set status = 'x';", "terminal": terminal.entity_id().as_u64(), "reason": "Freeze", "preview_ms": 0 }));
    users_txn(cx, jnana_db::TxnId::for_test(9));
    // A write into it: noted as this session's.
    answer(&ui, cx, "run", json!({ "sql": "update accounts set status = 'y';", "terminal": terminal.entity_id().as_u64(), "reason": "Freeze more", "preview_ms": 0 }));
    let out = answer(&ui, cx, "list_tabs", json!({}));
    let txn = out["terminals"].as_array().and_then(|ts| ts.iter().find(|t| t["session"] == "not yours")).map(|t| t["transaction"].clone()).unwrap_or_default();
    assert_eq!((txn["opened_by"].as_str(), txn["next"].as_str()), (Some("agent"), Some("COMMIT")), "{out}");
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, false, "")));
}

/// A file's COMMIT held for the user: nothing is "done" while it waits.
#[gpui_kit::test]
fn a_file_run_whose_commit_waits_for_the_user_is_not_done(cx: &mut TestAppContext) {
    let ui = boot(cx);
    hold(&ui, cx);
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    cx.update(|cx| jnana::agents::give_terminal_for_test(&terminal, cx));
    let open = json!({ "path": "agent-commit.sql", "text": "commit;", "connection": PROFILE_NAME, "reason": "Keep it" });
    let opened = answer(&ui, cx, "open_file", open);
    let holds = |cx: &mut TestAppContext| ui.tabs(cx).into_iter().find(|t| t.read_with(cx, |t, cx| t.sql(cx).contains("commit")));
    pump(&ui, cx, |cx| holds(cx).is_some());
    let file = holds(cx).expect("the file's tab");
    let sent: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = sent.clone();
    ui.act(cx, |_, cx| {
        file.update(cx, |t, _| {
            t.simulate(Rc::new(move |script: &str, _, _| {
                seen.borrow_mut().push(script.to_string());
                None
            }))
        })
    });
    let (window, workspace) = (ui.window, ui.workspace.clone());
    cx.update(|cx| jnana::agents::follow_registry_for_test(window, workspace, cx));
    let txn = jnana_db::TxnId::for_test(9);
    users_txn(cx, txn);
    let out = answer(&ui, cx, "run_file", json!({ "file": opened["handle"], "reason": "Keep it" }));
    assert_eq!((out["status"].as_str(), out["commit"]["status"].as_str()), (Some("waits_for_user"), Some("waits_for_user")), "{out}");
    assert!(sent.borrow().is_empty(), "{:?}", sent.borrow());
    // The user commits: the line says so, and waits no longer.
    let id = profile().id;
    let line = |cx: &mut TestAppContext| {
        cx.update(|cx| jnana::agent_steps::AgentSteps::global(cx).read(cx).entries(id).iter().rev().find(|e| e.reason == "Keep it").and_then(|e| e.outcome.as_deref().map(str::to_string)))
    };
    assert_eq!(line(cx).as_deref(), Some("waits for the user"));
    let snapshot = jnana_db::SessionSnapshot { rev: 2, link: jnana_db::Link::Connected, txn: None, running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
    let events = vec![jnana_db::SessionEvent::TxnCommitted(txn), jnana_db::SessionEvent::State(snapshot)];
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
    cx.run_until_parked();
    assert_eq!(line(cx).as_deref(), Some("committed"));
    let by = cx.update(|cx| jnana::agent_steps::AgentSteps::global(cx).read(cx).entries(id).iter().rev().find(|e| e.reason == "Keep it").and_then(|e| e.ended_by.clone()));
    assert_eq!(by.as_deref(), Some("you"), "the user ended it, not the agent");
}

/// Another tab's lost session stops no `run_file` and no `open_table` (#258);
/// with the whole connection lost both say so.
#[gpui_kit::test]
fn another_tabs_lost_session_stops_no_agent(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    // Manual: nothing is reconnected behind the test, only told.
    cx.update(|cx| {
        let mut p = jnana_connections::ProfileStore::global(cx).read(cx).profile(id).cloned().expect("saved");
        p.reconnect = jnana_db::ReconnectMode::Manual;
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    // The other tab, whose session will be lost.
    ui.open_table(cx, "public", "orders");
    let other_tab = ui.front(cx).entity_id();
    let fake = cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, _| c.simulate_metadata(id)));
    let table = |name: &str| jnana_db::DbObject { schema: "public".into(), name: name.into(), kind: jnana_db::ObjectKind::Table, row_estimate: None, size_bytes: None };
    fake.set_objects(vec![table("orders"), table("users")]);
    fake.ungate_objects();
    hold(&ui, cx);
    let (first, other) = cx.update(|cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| (c.open_session_for_test(id, 1, None, cx), c.open_session_for_test(id, 2, Some(other_tab), cx)))
    });
    let open = json!({ "path": "agent-other.sql", "text": "select 'z';", "connection": PROFILE_NAME, "reason": "Look" });
    let opened = answer(&ui, cx, "open_file", open);
    let holds = |cx: &mut TestAppContext| ui.tabs(cx).into_iter().find(|t| t.read_with(cx, |t, cx| t.sql(cx).contains("select 'z'")));
    pump(&ui, cx, |cx| holds(cx).is_some());
    let file = holds(cx).expect("the file's tab");
    let sent: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = sent.clone();
    ui.act(cx, |_, cx| {
        file.update(cx, |t, _| {
            t.simulate(Rc::new(move |script: &str, _, _| {
                seen.borrow_mut().push(script.to_string());
                None
            }))
        })
    });
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.lose_session_for_test(other, cx)));
    cx.run_until_parked();
    let run = json!({ "file": opened["handle"], "reason": "Look" });
    let out = answer(&ui, cx, "run_file", run.clone());
    assert_eq!(sent.borrow().len(), 1, "{out}");
    // A table that isn't there: refused by the catalog, so the call got past
    // the connection's state, and no table's rows are waited for.
    let shown = answer(&ui, cx, "open_table", json!({ "table": "public.missing", "connection": PROFILE_NAME, "reason": "Read" }));
    assert!(shown["message"].as_str().is_some_and(|m| m.contains("No table or view")), "{shown}");
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.lose_session_for_test(first, cx)));
    cx.run_until_parked();
    let out = answer(&ui, cx, "run_file", run);
    assert_eq!(out["status"], "not_connected", "{out}");
    let shown = answer(&ui, cx, "open_table", json!({ "table": "public.orders", "connection": PROFILE_NAME, "reason": "Read" }));
    assert_eq!(shown["status"], "not_connected", "{shown}");
    // Manual: the answer promises no reconnect by a call.
    assert!(shown["message"].as_str().is_some_and(|m| m.contains("reconnect by hand")), "{shown}");
    assert_eq!(sent.borrow().len(), 1, "nothing more was sent");
}

/// A transaction of the user's is open on the connection's first session.
fn users_txn(cx: &mut TestAppContext, txn: jnana_db::TxnId) {
    let id = profile().id;
    let now = std::time::Instant::now();
    let info = jnana_db::TxnInfo {
        id: txn,
        epoch: jnana_db::Epoch::FIRST,
        opened_by: jnana_db::TxnOrigin::User,
        opened_at: now,
        last_activity: now,
        deadline: None,
        writes: jnana_db::Writes::for_test(vec!["update accounts set status = 'x'".into()]),
        rows_changed: 1,
    };
    let snapshot = jnana_db::SessionSnapshot { rev: 1, link: jnana_db::Link::Connected, txn: Some(info), running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
    let events = vec![jnana_db::SessionEvent::TxnOpened(txn), jnana_db::SessionEvent::State(snapshot)];
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
    cx.run_until_parked();
}

/// A mere SELECT of the user's in a file tab's transaction the agent's run
/// opened makes it theirs alone.
#[gpui_kit::test]
fn a_select_of_the_users_takes_a_file_tabs_transaction(cx: &mut TestAppContext) {
    let ui = boot(cx);
    hold(&ui, cx);
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    cx.update(|cx| jnana::agents::give_terminal_for_test(&terminal, cx));
    let open = json!({ "path": "agent-taken.sql", "text": "select 'y';", "connection": PROFILE_NAME, "reason": "Look" });
    let opened = answer(&ui, cx, "open_file", open);
    let holds = |cx: &mut TestAppContext| ui.tabs(cx).into_iter().find(|t| t.read_with(cx, |t, cx| t.sql(cx).contains("select 'y'")));
    pump(&ui, cx, |cx| holds(cx).is_some());
    let file = holds(cx).expect("the file's tab");
    let sent: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = sent.clone();
    ui.act(cx, |_, cx| {
        file.update(cx, |t, _| {
            t.simulate(Rc::new(move |script: &str, _, _| {
                seen.borrow_mut().push(script.to_string());
                None
            }))
        })
    });
    let run = json!({ "file": opened["handle"], "reason": "Look" });
    // The agent's run, with nothing open: what opens now is its own.
    answer(&ui, cx, "run_file", run.clone());
    let (id, txn) = (profile().id, jnana_db::TxnId::for_test(9));
    let now = std::time::Instant::now();
    let info = jnana_db::TxnInfo {
        id: txn,
        epoch: jnana_db::Epoch::FIRST,
        opened_by: jnana_db::TxnOrigin::User,
        opened_at: now,
        last_activity: now,
        deadline: None,
        writes: jnana_db::Writes::for_test(Vec::new()),
        rows_changed: 0,
    };
    let snapshot = jnana_db::SessionSnapshot { rev: 1, link: jnana_db::Link::Connected, txn: Some(info), running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
    let events = vec![jnana_db::SessionEvent::TxnOpened(txn), jnana_db::SessionEvent::State(snapshot)];
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
    cx.run_until_parked();
    answer(&ui, cx, "run_file", run.clone());
    assert_eq!(sent.borrow().len(), 2, "its own: {:?}", sent.borrow());
    ui.act(cx, |window, cx| file.update(cx, |t, cx| t.run_script(window, cx)));
    let out = answer(&ui, cx, "run_file", run);
    assert!(out["message"].as_str().is_some_and(|m| m.contains("The user ran a statement in this transaction")), "{out}");
    assert_eq!(sent.borrow().len(), 3, "only the user's was sent since: {:?}", sent.borrow());
}

/// On MySQL "0 writes" is no proof of none: closing a terminal over such a
/// transaction is never said to lose nothing.
#[gpui_kit::test]
fn a_mysql_transaction_with_nothing_counted_is_never_said_to_hold_nothing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let mut p = jnana_db::ConnectionProfile::new(jnana_db::Engine::MySql);
    p.name = "users MySQL".into();
    let id = p.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    cx.update(|cx| {
        jnana::agents::hold_for_test(AGENT, id, cx);
        jnana::agents::register_name_for_test("RaviBot", cx);
    });
    let workspace = ui.workspace.clone();
    let mut opened = None;
    ui.act(cx, |window, cx| opened = workspace.update(cx, |w, cx| w.open_agent_terminal_for_test(id, AGENT, true, window, cx)));
    cx.run_until_parked();
    let terminal = opened.expect("the agent's terminal");
    cx.update(|cx| {
        jnana::agents::give_terminal_for_test(&terminal, cx);
        terminal.update(cx, |t, _| t.force_session_key_for_test(jnana_connections::SessionKey::first(id)));
    });
    let txn = jnana_db::TxnId::for_test(9);
    let now = std::time::Instant::now();
    let info = jnana_db::TxnInfo {
        id: txn,
        epoch: jnana_db::Epoch::FIRST,
        opened_by: jnana_db::TxnOrigin::User,
        opened_at: now,
        last_activity: now,
        deadline: None,
        writes: jnana_db::Writes::for_test(Vec::new()),
        rows_changed: 0,
    };
    let snapshot = jnana_db::SessionSnapshot { rev: 1, link: jnana_db::Link::Connected, txn: Some(info), running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
    let events = vec![jnana_db::SessionEvent::TxnOpened(txn), jnana_db::SessionEvent::State(snapshot)];
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
    cx.run_until_parked();
    let out = answer(&ui, cx, "close_terminal", json!({ "terminal": terminal.entity_id().as_u64() }));
    let said = out.to_string();
    assert!(said.contains("isn't known") && !said.contains("loses nothing"), "{out}");
}

/// The user edits the file while its write card waits, then Allows (or
/// chooses Always allow): nothing is sent, and both are told why.
fn allowed_after_an_edit(cx: &mut TestAppContext, path: &str, always: bool) {
    let ui = boot(cx);
    hold(&ui, cx);
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    cx.update(|cx| jnana::agents::give_terminal_for_test(&terminal, cx));
    // An agent whose writes ask.
    let asking = jnana_db::AgentSession { name: AGENT.into(), read_only: false, ask_writes: true };
    cx.update(|cx| terminal.update(cx, |t, cx| t.set_agent(asking, cx)));
    let open = json!({ "path": path, "text": "update accounts set status = 'x';", "connection": PROFILE_NAME, "reason": "Freeze" });
    let opened = answer(&ui, cx, "open_file", open);
    // Opened behind the agent's terminal, which is in front.
    let holds = |cx: &mut TestAppContext| ui.tabs(cx).into_iter().find(|t| t.read_with(cx, |t, cx| t.sql(cx).contains("status = 'x'")));
    pump(&ui, cx, |cx| holds(cx).is_some());
    let file = holds(cx).expect("the file's tab");
    let sent: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = sent.clone();
    ui.act(cx, |_, cx| {
        file.update(cx, |t, _| {
            t.simulate(Rc::new(move |script: &str, _, _| {
                seen.borrow_mut().push(script.to_string());
                None
            }))
        })
    });
    let run = call(&ui, cx, "run_file", json!({ "file": opened["handle"], "reason": "Freeze the accounts" }));
    pump(&ui, cx, |cx| terminal.read_with(cx, |t, _| t.awaits_approval()));
    let line = file.read_with(cx, |t, cx| t.sql(cx).lines().position(|l| l.contains("status = 'x'")).expect("the line") + 1);
    ui.act(cx, |window, cx| {
        file.update(cx, |t, cx| t.replace_lines(line, line, "update accounts set status = 'gone';", window, cx).expect("replaced"));
    });
    ui.act(cx, |_, cx| {
        terminal.update(cx, |t, cx| if always { t.answer_always(cx) } else { t.answer_approval(true, cx) })
    });
    let out = wait_for(&ui, cx, run);
    assert!(sent.borrow().is_empty(), "nothing was sent: {:?}", sent.borrow());
    assert_eq!(out["status"], "not_run", "{out}");
    assert_eq!(out["changed_under_card"]["now"], "update accounts set status = 'gone';", "{out}");
    let message = out["message"].as_str().unwrap_or_default();
    assert!(message.contains("changed while the approval card waited") && message.contains("nothing ran"), "{out}");
    assert_eq!(message.contains("Always allow stands"), always, "{out}");
    assert!(file.read_with(cx, |t, _| t.not_sent_notes().iter().any(|n| n.title == "Not run: the file changed")));
    if always {
        let allowed = cx.update(|cx| jnana_ui::AppPrefs::global(cx).prefs().agents.allowed(AGENT, jnana_db::AllowKind::Writes).is_some());
        assert!(allowed, "the grant stands");
        cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, false, "")));
    }
}

#[gpui_kit::test]
fn an_allow_is_only_for_the_file_the_card_showed(cx: &mut TestAppContext) {
    allowed_after_an_edit(cx, "agent-card.sql", false);
}

#[gpui_kit::test]
fn always_allow_on_a_stale_card_does_not_send(cx: &mut TestAppContext) {
    allowed_after_an_edit(cx, "agent-card-always.sql", true);
}

/// Delete on a card whose file the user typed in meanwhile deletes nothing.
#[gpui_kit::test]
fn a_delete_card_does_not_take_text_typed_while_it_waited(cx: &mut TestAppContext) {
    let ui = boot(cx);
    hold(&ui, cx);
    let open = json!({ "path": "agent-delete.sql", "text": "select 1;", "connection": PROFILE_NAME, "reason": "Count" });
    let opened = answer(&ui, cx, "open_file", open);
    let file = ui.front(cx);
    pump(&ui, cx, |cx| file.read_with(cx, |t, cx| t.sql(cx).contains("select 1;")));
    let path = file.read_with(cx, |t, _| t.file_path().expect("a file").to_path_buf());
    let delete = call(&ui, cx, "delete_file", json!({ "file": opened["handle"], "reason": "Not needed" }));
    pump(&ui, cx, |cx| file.read_with(cx, |t, _| t.delete_asking().is_some()));
    ui.act(cx, |window, cx| {
        file.update(cx, |t, cx| t.replace_lines(1, 1, "-- keep this", window, cx).expect("replaced"));
    });
    ui.act(cx, |_, cx| file.update(cx, |t, cx| t.answer_delete(true, cx)));
    let out = wait_for(&ui, cx, delete);
    assert_eq!(out["status"], "not_run", "{out}");
    assert!(path.exists(), "kept");
}

/// A file changed on disk while the delete card waits: the card says so and
/// its Delete is off.
#[gpui_kit::test]
fn a_delete_card_says_the_file_changed_on_disk(cx: &mut TestAppContext) {
    let ui = boot(cx);
    hold(&ui, cx);
    let open = json!({ "path": "agent-delete-disk.sql", "text": "select 1;", "connection": PROFILE_NAME, "reason": "Count" });
    let opened = answer(&ui, cx, "open_file", open);
    let file = ui.front(cx);
    pump(&ui, cx, |cx| file.read_with(cx, |t, cx| t.sql(cx).contains("select 1;")));
    let path = file.read_with(cx, |t, _| t.file_path().expect("a file").to_path_buf());
    let delete = call(&ui, cx, "delete_file", json!({ "file": opened["handle"], "reason": "Not needed" }));
    pump(&ui, cx, |cx| file.read_with(cx, |t, _| t.delete_asking().is_some()));
    cx.update(|cx| file.update(cx, |t, cx| t.simulate_changed_on_disk("select 2;", cx)));
    cx.run_until_parked();
    assert!(ui.look(cx, |w, _| shown(w, "query-delete-held")), "the card says so");
    ui.click(cx, "query-delete-confirm");
    assert!(file.read_with(cx, |t, _| t.delete_asking().is_some()) && path.exists(), "Delete is off");
    ui.click(cx, "query-delete-decline");
    let out = wait_for(&ui, cx, delete);
    assert_eq!(out["status"], "declined", "{out}");
}

/// A COMMIT with nothing open in the terminal is never a success.
#[gpui_kit::test]
fn a_commit_with_nothing_open_is_not_done(cx: &mut TestAppContext) {
    let ui = boot(cx);
    hold(&ui, cx);
    ui.press(cx, "ctrl-`");
    let tab = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    ui.act(cx, |_, cx| {
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(|sql: &str| {
                Some(Gated::Ran(StatementResult {
                    sql: sql.to_string(),
                    outcome: Outcome::Affected(0),
                    elapsed: Duration::from_millis(1),
                    error_kind: None,
                    note: None,
                    kind: StatementKind::Write,
                    warnings: 0,
                    sent: None,
                }))
            }))
        })
    });
    cx.update(|cx| jnana::agents::give_terminal_for_test(&tab, cx));
    let out = answer(&ui, cx, "run", json!({ "sql": "commit;", "reason": "Keep the change", "preview_ms": 0 }));
    assert_eq!(out["status"], "nothing_to_commit", "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("No transaction was open in this tab")), "{out}");
}

/// The user's edits are told on the agent's next edit, and `text` for a file
/// that exists is said not to be written.
#[gpui_kit::test]
fn the_agent_is_told_what_the_user_changed(cx: &mut TestAppContext) {
    let ui = boot(cx);
    hold(&ui, cx);
    let open = json!({ "path": "agent-truth.sql", "text": "select 1;\nselect 2;\n", "connection": PROFILE_NAME, "reason": "Count" });
    let opened = answer(&ui, cx, "open_file", open);
    let handle = opened["handle"].clone();
    let file = ui.front(cx);
    pump(&ui, cx, |cx| file.read_with(cx, |t, cx| t.sql(cx).contains("select 2;")));
    let again = answer(&ui, cx, "open_file", json!({ "path": "agent-truth.sql", "text": "select 7;", "connection": PROFILE_NAME, "reason": "Count" }));
    assert!(again["message"].as_str().is_some_and(|m| m.contains("NOT written")), "{again}");
    // The user's edit of the second statement.
    let line = file.read_with(cx, |t, cx| t.sql(cx).lines().position(|l| l == "select 2;").expect("the line") + 1);
    ui.act(cx, |window, cx| {
        file.update(cx, |t, cx| t.replace_lines(line, line, "select 3;", window, cx).expect("replaced"));
    });
    let edited = answer(&ui, cx, "edit_file", json!({ "file": handle, "start_line": line, "text": "select 9;", "reason": "Count again" }));
    let changed = &edited["changed_by_user"];
    assert_eq!((changed["from_line"].as_u64(), changed["was"].as_str(), changed["now"].as_str()), (Some(line as u64), Some("select 2;"), Some("select 3;")), "{edited}");
}
