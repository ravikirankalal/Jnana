//! A stop that lands between the user's Allow and the statement being sent
//! keeps it back, for the agent's `stop` and the user's Esc; one that lands
//! after it was sent says what became of it. Through the tools, on a
//! simulated terminal (no database): what would be sent is recorded, and its
//! runs never finish by themselves.
//!
//! Run: `cargo test -p jnana --test app agent_stop::`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use crate::common::*;
use gpui_kit::{Entity, Task, TestAppContext};
use jnana_connections::ConnectionRegistry;
use jnana_db::{Gated, Outcome, StatementKind, StatementResult};
use jnana_terminal::TerminalTab;
use serde_json::{Value, json};

const AGENT: &str = "Claude Code";
const WRITE: &str = "update accounts set status = 'x';";

type Sent = Rc<RefCell<Vec<String>>>;

fn setup(ui: &Ui, cx: &mut TestAppContext) -> (Entity<TerminalTab>, Sent) {
    let id = profile().id;
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    ui.press(cx, "ctrl-`");
    let tab = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    let sent: Sent = Rc::default();
    let seen = sent.clone();
    ui.act(cx, |_, cx| {
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(move |sql: &str| {
                seen.borrow_mut().push(sql.to_string());
                None
            }))
        })
    });
    cx.update(|cx| {
        jnana::agents::hold_for_test(AGENT, id, cx);
        jnana::agents::give_terminal_for_test(&tab, cx);
        jnana::agents::register_name_for_test("RaviBot", cx);
    });
    cx.run_until_parked();
    (tab, sent)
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

fn answer(ui: &Ui, cx: &mut TestAppContext, task: Task<Result<Value, Value>>) -> Value {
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

fn card_up(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<TerminalTab>) -> Task<Result<Value, Value>> {
    let run = call(ui, cx, "run", json!({ "sql": WRITE, "reason": "Freeze the account", "preview_ms": 0 }));
    pump(ui, cx, |cx| tab.read_with(cx, |t, _| t.awaits_approval()));
    run
}

fn allow(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<TerminalTab>) {
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.answer_approval(true, cx)));
}

#[gpui_kit::test]
fn the_agents_stop_after_allow_keeps_the_statement_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    let run = card_up(&ui, cx, &tab);
    // Allow and stop in the same moment: nothing has been polled between.
    cx.update(|cx| tab.update(cx, |t, cx| t.answer_approval(true, cx)));
    let stop = call(&ui, cx, "stop", json!({}));
    let stop = answer(&ui, cx, stop);
    let ran = answer(&ui, cx, run);
    assert!(sent.borrow().is_empty(), "nothing was sent: {:?}", sent.borrow());
    assert!(!tab.read_with(cx, |t, _| t.is_running()));
    assert_eq!(ran["status"], "cancelled", "{ran}");
    assert_eq!(stop["stopped"], true, "{stop}");
}

#[gpui_kit::test]
fn the_users_esc_after_allow_keeps_the_statement_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    let run = card_up(&ui, cx, &tab);
    allow(&ui, cx, &tab);
    ui.press(cx, "escape");
    let ran = answer(&ui, cx, run);
    assert!(sent.borrow().is_empty(), "nothing was sent: {:?}", sent.borrow());
    assert_eq!(ran["status"], "cancelled", "{ran}");
    assert!(ran["message"].as_str().is_some_and(|m| m.contains("Not sent")), "{ran}");
}

#[gpui_kit::test]
fn a_stop_after_the_statement_was_sent_says_so(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    let run = card_up(&ui, cx, &tab);
    allow(&ui, cx, &tab);
    pump(&ui, cx, |_| !sent.borrow().is_empty());
    let stop = call(&ui, cx, "stop", json!({}));
    let stop = answer(&ui, cx, stop);
    assert_eq!(stop["stopped"], true, "{stop}");
    assert!(stop.get("block").is_some_and(|b| !b.is_null()), "what became of it is said: {stop}");
    let ran = answer(&ui, cx, run);
    assert!(!ran["message"].as_str().is_some_and(|m| m.contains("Not sent")), "it was sent: {ran}");
}

/// A time limit that passes with the statement left running: the agent's
/// call answers then, with the words the block shows the user.
#[gpui_kit::test]
fn the_agent_is_told_when_a_time_limit_leaves_its_statement_running(cx: &mut TestAppContext) {
    const WORDS: &str = "The time limit of 30 s has passed.";
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    let run = card_up(&ui, cx, &tab);
    allow(&ui, cx, &tab);
    pump(&ui, cx, |_| !sent.borrow().is_empty());
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.simulate_past_limit(WORDS, cx)));
    let ran = answer(&ui, cx, run);
    assert_eq!((ran["timed_out"].clone(), ran["time_limit_passed"].clone()), (json!(true), json!(WORDS)), "{ran}");
    assert!(ran["blocks"][0]["output"].as_str().is_some_and(|o| o.contains(WORDS) && o.contains("Press Esc to stop it.")), "{ran}");
    assert!(tab.read_with(cx, |t, _| t.is_running()), "it runs on");
}

/// Where the server can't be told and only the person may close the
/// connection, the agent's stop says the statement runs on.
#[gpui_kit::test]
fn an_agents_stop_that_stops_nothing_says_so(cx: &mut TestAppContext) {
    const WHY: &str = "Jnana can’t stop this statement without closing the connection, which would undo your open change.";
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    let run = card_up(&ui, cx, &tab);
    allow(&ui, cx, &tab);
    pump(&ui, cx, |_| !sent.borrow().is_empty());
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.simulate_stop_refusal(WHY)));
    let stop = call(&ui, cx, "stop", json!({}));
    let stop = answer(&ui, cx, stop);
    assert_eq!((stop["stopped"].clone(), stop["status"].clone()), (json!(false), json!("running")), "{stop}");
    let said = stop["message"].as_str().unwrap_or_default();
    assert!(said.contains("runs on") && said.contains(WHY) && said.contains("Only the person can close the connection"), "{stop}");
    assert!(tab.read_with(cx, |t, _| t.is_running()), "and it does");
    drop(run);
}

/// The person types `sql` in the agent's terminal and runs it, then the agent
/// closes that terminal with force.
fn person_runs_then_agent_force_closes(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<TerminalTab>, sent: &Sent, sql: &str) -> Value {
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit(sql, window, cx)));
    pump(ui, cx, |_| !sent.borrow().is_empty());
    let title = tab.read_with(cx, |t, _| t.title().to_string());
    let close = call(ui, cx, "close_terminal", json!({ "terminal": title, "force": true }));
    let answer = answer(ui, cx, close);
    let front = ui.workspace.read_with(cx, |ws, _| ws.front_terminal());
    assert_eq!(front.as_ref(), Some(tab), "the terminal is still there: {answer}");
    answer
}

/// Cancelling the person's statement would abort their transaction on
/// PostgreSQL: an agent's `stop` leaves it running.
#[gpui_kit::test]
fn an_agents_stop_leaves_the_persons_statement_running(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit("select 1;", window, cx)));
    pump(&ui, cx, |_| !sent.borrow().is_empty());
    let stop = call(&ui, cx, "stop", json!({}));
    let stop = answer(&ui, cx, stop);
    assert_eq!(stop["stopped"], json!(false), "{stop}");
    assert_eq!(stop["message"], json!("The statement running there is the user's: not stopped."), "{stop}");
    assert!(tab.read_with(cx, |t, _| t.is_running() && t.persons_run_under_way()), "and it runs on");
}

/// A command of the user's settings sheet waiting behind the agent's run is
/// not what runs: the agent's `stop` stops its own, and theirs runs after.
#[gpui_kit::test]
fn an_agents_stop_stops_its_own_and_leaves_what_waits_for_the_user(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = always_allowed(&ui, cx);
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.hold_answer_for_stop_for_test()));
    let task = call(&ui, cx, "run", json!({ "sql": WRITE, "reason": "Freeze", "preview_ms": 0 }));
    pump(&ui, cx, |_| !sent.borrow().is_empty());
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.run_setting_for_test("SET statement_timeout = 0;", window, cx)));
    let stop = call(&ui, cx, "stop", json!({}));
    let stop = answer(&ui, cx, stop);
    assert_ne!(stop["message"], json!("The statement running there is the user's: not stopped."), "{stop}");
    pump(&ui, cx, |_| sent.borrow().iter().any(|s| s.contains("statement_timeout")));
    answer(&ui, cx, task);
}

/// Any statement of the user's in the agent's own transaction, a mere SELECT
/// too, makes it a shared one: the agent works on in it and is told so.
#[gpui_kit::test]
fn a_statement_of_the_users_makes_the_agents_transaction_shared(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = always_allowed(&ui, cx);
    ran_opening(&ui, cx, &tab, &sent, WRITE, jnana_db::Writes::for_test(vec![WRITE.into()]));
    let read = call(&ui, cx, "run", json!({ "sql": "select 2;", "reason": "Look", "preview_ms": 0 }));
    let read = answer(&ui, cx, read);
    assert!(sent.borrow().iter().any(|s| s.contains("select 2")), "its own: {read}");
    let before = sent.borrow().len();
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit("SELECT count(*) FROM accounts;", window, cx)));
    pump(&ui, cx, |cx| sent.borrow().len() > before && !tab.read_with(cx, |t, _| t.is_running()));
    let shared = call(&ui, cx, "run", json!({ "sql": "select 3;", "reason": "Look", "preview_ms": 0 }));
    let shared = answer(&ui, cx, shared);
    assert!(sent.borrow().iter().any(|s| s.contains("select 3")), "{:?}", sent.borrow());
    // Who ran what is the session's record, which a stand-in hasn't.
    assert_eq!(shared["transaction"]["opened_by"], json!("user"), "{shared}");
    // Closing the terminal doesn't end it.
    let title = tab.read_with(cx, |t, _| t.title().to_string());
    let close = call(&ui, cx, "close_terminal", json!({ "terminal": title, "force": true }));
    let close = answer(&ui, cx, close);
    assert!(close.to_string().contains("only the user can close this terminal"), "{close}");
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).as_ref(), Some(&tab), "still there");
}

#[gpui_kit::test]
fn an_agent_cannot_force_close_over_the_persons_running_statement(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    let answer = person_runs_then_agent_force_closes(&ui, cx, &tab, &sent, "select 1;");
    let said = answer.to_string();
    assert!(said.contains("a statement the user ran is still running there") && said.contains("only the user"), "{said}");
    assert!(tab.read_with(cx, |t, _| t.is_running()), "and runs on");
}

#[gpui_kit::test]
fn an_agent_cannot_force_close_over_the_persons_open_change(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    let seen = sent.clone();
    ui.act(cx, |_, cx| {
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(move |sql: &str| {
                seen.borrow_mut().push(sql.to_string());
                Some(Gated::Ran(StatementResult {
                    sql: sql.to_string(),
                    outcome: Outcome::Affected(1),
                    elapsed: Duration::from_millis(1),
                    error_kind: None,
                    note: None,
                    kind: StatementKind::Write,
                    warnings: 0,
                    sent: None,
                }))
            }));
            t.force_session_key_for_test(jnana_connections::SessionKey::first(profile().id));
            t.simulate_txn_open(true);
        })
    });
    let open = jnana_db::TxnId::for_test(9);
    push(cx, vec![jnana_db::SessionEvent::TxnOpened(open), published(1, Some(open))]);
    let answer = person_runs_then_agent_force_closes(&ui, cx, &tab, &sent, WRITE);
    let said = answer.to_string();
    assert!(said.contains("the transaction open there is the user's"), "{said}");
    assert!(tab.read_with(cx, |t, _| t.persons_change_open()), "the change is still there");
}

/// The server answers every statement, and a stop arrives after it ran the
/// next one, before its answer is taken.
fn answers_before_the_stop(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<TerminalTab>, sent: &Sent, outcome: fn() -> Outcome) {
    let seen = sent.clone();
    ui.act(cx, |_, cx| {
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(move |sql: &str| {
                seen.borrow_mut().push(sql.to_string());
                Some(Gated::Ran(StatementResult {
                    sql: sql.to_string(),
                    outcome: outcome(),
                    elapsed: Duration::from_millis(3),
                    error_kind: None,
                    note: None,
                    kind: StatementKind::Write,
                    warnings: 0,
                    sent: None,
                }))
            }));
            t.hold_answer_for_stop_for_test();
        })
    });
}

/// A stop that came after the server ran the statement: never "Cancelled.",
/// and what it left unsent is listed.
#[gpui_kit::test]
fn a_statement_that_ran_before_the_stop_is_told_as_ran(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    answers_before_the_stop(&ui, cx, &tab, &sent, || Outcome::Affected(1));
    let task = call(&ui, cx, "run", json!({ "sql": "update accounts set status = 'x'; update accounts set status = 'y';", "reason": "Freeze", "preview_ms": 0 }));
    pump(&ui, cx, |cx| tab.read_with(cx, |t, _| t.awaits_approval()));
    allow(&ui, cx, &tab);
    pump(&ui, cx, |_| !sent.borrow().is_empty());
    let stop = call(&ui, cx, "stop", json!({}));
    let stop = answer(&ui, cx, stop);
    assert_eq!((stop["stopped"].clone(), stop["status"].clone(), stop["rows_changed"].clone()), (json!(false), json!("ok"), json!(1)), "{stop}");
    let said = stop["message"].as_str().unwrap_or_default();
    assert!(said.contains("already run before the stop: 1 row changed") && said.contains("Nothing more of it is sent"), "{stop}");
    let ran = answer(&ui, cx, task);
    let block = &ran["blocks"][0];
    assert_eq!(block["status"], "ok", "{ran}");
    let output = block["output"].as_str().unwrap_or_default();
    assert!(output.contains("UPDATE 1") && !output.contains("Cancelled"), "{ran}");
    assert!(output.contains("the rest of the input was not run (1 step)"), "{ran}");
    assert_eq!(ran["not_run"], json!(["update accounts set status = 'y';"]), "{ran}");
    assert_eq!(sent.borrow().len(), 1, "nothing more was sent: {:?}", sent.borrow());
}

/// An unknown outcome is never told as cancelled, which would say it didn't
/// happen.
#[gpui_kit::test]
fn an_unknown_outcome_is_not_told_as_cancelled(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    answers_before_the_stop(&ui, cx, &tab, &sent, || Outcome::Unknown("Outcome unknown. The connection dropped.".into()));
    let task = card_up(&ui, cx, &tab);
    allow(&ui, cx, &tab);
    pump(&ui, cx, |_| !sent.borrow().is_empty());
    // The user's Esc.
    ui.press(cx, "escape");
    let ran = answer(&ui, cx, task);
    assert_ne!(ran["blocks"][0]["status"], "cancelled", "{ran}");
    assert!(ran.to_string().contains("Outcome unknown"), "{ran}");
}

/// Always allow on the card is kept under the program's name, which every
/// later check asks by, not under the name the agent registered.
#[gpui_kit::test]
fn always_allow_on_the_card_is_kept_for_the_program(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _sent) = setup(&ui, cx);
    // An agent whose writes ask, as the card offers Always allow to.
    let asking = jnana_db::AgentSession { name: AGENT.into(), read_only: false, ask_writes: true };
    cx.update(|cx| tab.update(cx, |t, cx| t.set_agent(asking, cx)));
    let _call = card_up(&ui, cx, &tab);
    let allowed = |name: &str, cx: &mut TestAppContext| cx.update(|cx| jnana_ui::AppPrefs::global(cx).prefs().agents.allowed(name, jnana_db::AllowKind::Writes).is_some());
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.answer_always(cx)));
    pump(&ui, cx, |cx| allowed(AGENT, cx));
    assert!(!allowed("RaviBot", cx), "not under the name it chose for itself");
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, false, "")));
}

/// Starts `code` and answers paused once `wait_ms` passed, with the run.
fn paused_code(ui: &Ui, cx: &mut TestAppContext, code: &str) -> Value {
    let task = call(ui, cx, "codemode", json!({ "code": code, "reason": "Freeze the account", "wait_ms": 300 }));
    let paused = answer(ui, cx, task);
    assert_eq!(paused["status"], "paused", "{paused}");
    paused
}

fn stop_run(ui: &Ui, cx: &mut TestAppContext, run: &Value) {
    let stop = call(ui, cx, "stop", json!({ "run": run }));
    answer(ui, cx, stop);
}

/// Lets the waits see what happened, well past any poll.
fn settle(ui: &Ui, cx: &mut TestAppContext) {
    for _ in 0..40 {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        ui.look(cx, |_, _| ());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A write held while the user decides never goes out for a run stopped
/// meanwhile, and no card follows once they are done.
#[gpui_kit::test]
fn a_call_held_when_its_run_stops_is_never_sent(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    ui.press(cx, if cfg!(target_os = "macos") { "cmd-," } else { "ctrl-," });
    let code = format!("async () => await jnana.run({{ sql: \"{WRITE}\", reason: \"Freeze\", preview_ms: 0 }})");
    let paused = paused_code(&ui, cx, &code);
    stop_run(&ui, cx, &paused["run"]);
    ui.press(cx, "escape");
    settle(&ui, cx);
    assert!(!tab.read_with(cx, |t, _| t.awaits_approval()), "no card for a run that stopped");
    assert!(sent.borrow().is_empty(), "{:?}", sent.borrow());
}

/// A statement handed to the user leaves their prompt when the run stops.
#[gpui_kit::test]
fn a_handed_over_statement_leaves_with_its_run(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    let code = "async () => await jnana.ask_to_run({ sql: \"select 1;\", name: \"Look\", reason: \"Look\" })";
    let paused = paused_code(&ui, cx, code);
    pump(&ui, cx, |cx| tab.read_with(cx, |t, _| t.ask().is_some()));
    stop_run(&ui, cx, &paused["run"]);
    pump(&ui, cx, |cx| tab.read_with(cx, |t, _| t.ask().is_none()));
    assert!(sent.borrow().is_empty(), "{:?}", sent.borrow());
}

/// Code that returns with a write still asked for takes its card with it.
#[gpui_kit::test]
fn a_card_left_by_code_that_returned_closes(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    let code = format!("async () => {{ await jnana.run({{ sql: \"{WRITE}\", reason: \"Freeze\", preview_ms: 0, async: true }}); return 1; }}");
    let task = call(&ui, cx, "codemode", json!({ "code": code, "reason": "Freeze" }));
    let done = answer(&ui, cx, task);
    assert_eq!(done["result"], 1, "{done}");
    settle(&ui, cx);
    assert!(!tab.read_with(cx, |t, _| t.awaits_approval()), "its run is over");
    assert!(sent.borrow().is_empty(), "{:?}", sent.borrow());
}

/// The agent's terminal with a session whose events the test pushes, runs
/// that finish, and writes always allowed.
fn always_allowed(ui: &Ui, cx: &mut TestAppContext) -> (Entity<TerminalTab>, Sent) {
    let (tab, sent) = setup(ui, cx);
    // As the service does: what ends a transaction is followed, before any
    // event is pushed.
    let (window, workspace) = (ui.window, ui.workspace.clone());
    cx.update(|cx| jnana::agents::follow_registry_for_test(window, workspace, cx));
    let seen = sent.clone();
    ui.act(cx, |_, cx| {
        tab.update(cx, |t, _| {
            t.force_session_key_for_test(jnana_connections::SessionKey::first(profile().id));
            t.simulate(Rc::new(move |sql: &str| {
                seen.borrow_mut().push(sql.to_string());
                Some(Gated::Ran(StatementResult {
                    sql: sql.to_string(),
                    outcome: Outcome::Affected(1),
                    elapsed: Duration::from_millis(3),
                    error_kind: None,
                    note: None,
                    kind: StatementKind::Write,
                    warnings: 0,
                    sent: None,
                }))
            }));
        })
    });
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, true, "2026-12-23 10:00")));
    (tab, sent)
}

fn published(rev: u64, txn: Option<jnana_db::TxnId>) -> jnana_db::SessionEvent {
    holding(rev, txn, jnana_db::Writes::for_test(vec![WRITE.into()]))
}

fn holding(rev: u64, txn: Option<jnana_db::TxnId>, writes: jnana_db::Writes) -> jnana_db::SessionEvent {
    let now = std::time::Instant::now();
    let txn = txn.map(|id| jnana_db::TxnInfo {
        id,
        epoch: jnana_db::Epoch::FIRST,
        opened_by: jnana_db::TxnOrigin::Confirming,
        opened_at: now,
        last_activity: now,
        deadline: None,
        writes,
        rows_changed: 1,
    });
    let snapshot = jnana_db::SessionSnapshot { rev, link: jnana_db::Link::Connected, txn, running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
    jnana_db::SessionEvent::State(snapshot)
}

fn push(cx: &mut TestAppContext, events: Vec<jnana_db::SessionEvent>) {
    let id = profile().id;
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
    cx.run_until_parked();
}

/// Runs `sql` for the agent and, as the server does before it answers, has
/// the session publish transaction 9 holding `writes`.
fn ran_opening(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<TerminalTab>, sent: &Sent, sql: &str, writes: jnana_db::Writes) {
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.hold_answer_for_stop_for_test()));
    let task = call(ui, cx, "run", json!({ "sql": sql, "reason": "Freeze", "preview_ms": 0 }));
    pump(ui, cx, |_| !sent.borrow().is_empty());
    let txn = jnana_db::TxnId::for_test(9);
    push(cx, vec![jnana_db::SessionEvent::TxnOpened(txn), holding(1, Some(txn), writes)]);
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.release_answer_for_test()));
    answer(ui, cx, task);
}

/// The agent's write, and the transaction it left open.
fn wrote(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<TerminalTab>, sent: &Sent) {
    ran_opening(ui, cx, tab, sent, WRITE, jnana_db::Writes::for_test(vec![WRITE.into()]));
}

fn write_again(ui: &Ui, cx: &mut TestAppContext) -> Value {
    let task = call(ui, cx, "run", json!({ "sql": WRITE, "reason": "Go on", "preview_ms": 0 }));
    answer(ui, cx, task)
}

fn forget_always(cx: &mut TestAppContext) {
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, false, "")));
}

/// The idle limit rolls it back.
fn idle_rollback(cx: &mut TestAppContext) {
    let txn = jnana_db::TxnId::for_test(9);
    let ended = jnana_db::SessionEvent::TxnRolledBack { txn, cause: jnana_db::RollbackCause::Timeout, statements: 1, rows_changed: 1 };
    push(cx, vec![ended, published(2, None)]);
}

fn refused_for_the_loss(out: &Value) {
    assert_eq!((out["code"].as_str(), out["status"].as_str()), (Some("transaction_lost"), Some("not_run")), "{out}");
    let message = out["message"].as_str().unwrap_or_default();
    assert!(message.contains("your earlier changes (1) were rolled back at") && message.contains("nothing of them is saved"), "{out}");
}

/// A rollback behind the agent during a read: its COMMIT is not sent, once,
/// and then things go on as usual.
#[gpui_kit::test]
fn a_commit_after_a_rollback_behind_the_agent_is_refused_once(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = always_allowed(&ui, cx);
    wrote(&ui, cx, &tab, &sent);
    let read = call(&ui, cx, "run", json!({ "sql": "select 1;", "reason": "Look", "preview_ms": 0 }));
    let read = answer(&ui, cx, read);
    assert_eq!(sent.borrow().len(), 2, "{read}");
    idle_rollback(cx);
    let commit = call(&ui, cx, "run", json!({ "sql": "commit;", "reason": "Save", "preview_ms": 0 }));
    let commit = answer(&ui, cx, commit);
    refused_for_the_loss(&commit);
    assert_eq!(sent.borrow().len(), 2, "{:?}", sent.borrow());
    let again = call(&ui, cx, "run", json!({ "sql": WRITE, "reason": "Start again", "preview_ms": 0 }));
    let again = answer(&ui, cx, again);
    assert_eq!(sent.borrow().len(), 3, "told once: {again}");
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, false, "")));
}

/// A reading call goes through after the rollback; the next write still
/// isn't sent.
#[gpui_kit::test]
fn a_read_goes_through_and_the_next_write_does_not(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = always_allowed(&ui, cx);
    wrote(&ui, cx, &tab, &sent);
    idle_rollback(cx);
    let read = call(&ui, cx, "run", json!({ "sql": "select 1;", "reason": "Look", "preview_ms": 0 }));
    let read = answer(&ui, cx, read);
    assert_eq!(sent.borrow().len(), 2, "{read}");
    let write = call(&ui, cx, "run", json!({ "sql": WRITE, "reason": "Go on", "preview_ms": 0 }));
    let write = answer(&ui, cx, write);
    refused_for_the_loss(&write);
    assert_eq!(sent.borrow().len(), 2, "{:?}", sent.borrow());
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, false, "")));
}

/// Held while the user decides, allowed by Always allow with no card: the
/// rollback that came meanwhile keeps it back.
#[gpui_kit::test]
fn a_held_write_is_not_sent_over_a_rollback(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = always_allowed(&ui, cx);
    wrote(&ui, cx, &tab, &sent);
    ui.press(cx, if cfg!(target_os = "macos") { "cmd-," } else { "ctrl-," });
    let held = call(&ui, cx, "run", json!({ "sql": WRITE, "reason": "Go on", "preview_ms": 0 }));
    settle(&ui, cx);
    idle_rollback(cx);
    ui.press(cx, "escape");
    let out = answer(&ui, cx, held);
    refused_for_the_loss(&out);
    assert_eq!(sent.borrow().len(), 1, "{:?}", sent.borrow());
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, false, "")));
}

/// Once the agent's transaction committed, one the user opens and rolls back
/// there is theirs.
#[gpui_kit::test]
fn a_users_rollback_after_the_agents_commit_is_not_its_loss(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = always_allowed(&ui, cx);
    wrote(&ui, cx, &tab, &sent);
    let mine = jnana_db::TxnId::for_test(9);
    push(cx, vec![jnana_db::SessionEvent::TxnCommitted(mine), published(2, None)]);
    let theirs = jnana_db::TxnId::for_test(10);
    push(cx, vec![jnana_db::SessionEvent::TxnOpened(theirs), published(3, Some(theirs))]);
    let ended = jnana_db::SessionEvent::TxnRolledBack { txn: theirs, cause: jnana_db::RollbackCause::User, statements: 1, rows_changed: 1 };
    push(cx, vec![ended, published(4, None)]);
    let next = write_again(&ui, cx);
    assert_eq!(sent.borrow().len(), 2, "{next}");
    forget_always(cx);
}

/// The agent's run committed its own: a later read of the agent's inside a
/// transaction the user opened there does not make that one the agent's.
#[gpui_kit::test]
fn a_read_in_the_users_transaction_does_not_take_it_for_the_agents(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = always_allowed(&ui, cx);
    let mine = jnana_db::TxnId::for_test(9);
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.hold_answer_for_stop_for_test()));
    let task = call(&ui, cx, "run", json!({ "sql": WRITE, "reason": "Freeze", "preview_ms": 0 }));
    pump(&ui, cx, |_| !sent.borrow().is_empty());
    push(cx, vec![jnana_db::SessionEvent::TxnOpened(mine), published(1, Some(mine))]);
    push(cx, vec![jnana_db::SessionEvent::TxnCommitted(mine), published(2, None)]);
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.release_answer_for_test()));
    answer(&ui, cx, task);
    let theirs = jnana_db::TxnId::for_test(10);
    push(cx, vec![jnana_db::SessionEvent::TxnOpened(theirs), published(3, Some(theirs))]);
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.hold_answer_for_stop_for_test()));
    let read = call(&ui, cx, "run", json!({ "sql": "select 1;", "reason": "Look", "preview_ms": 0 }));
    pump(&ui, cx, |_| sent.borrow().len() > 1);
    push(cx, vec![published(4, Some(theirs))]);
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.release_answer_for_test()));
    answer(&ui, cx, read);
    let ended = jnana_db::SessionEvent::TxnRolledBack { txn: theirs, cause: jnana_db::RollbackCause::User, statements: 1, rows_changed: 1 };
    push(cx, vec![ended, published(5, None)]);
    let next = write_again(&ui, cx);
    assert_eq!(sent.borrow().len(), 3, "{next}");
    forget_always(cx);
}

/// `ROLLBACK; UPDATE …` leaves a transaction of the agent's: the user
/// rolling that one back is a loss, not the agent's own ROLLBACK.
#[gpui_kit::test]
fn a_rollback_before_the_writes_does_not_claim_the_users_later_one(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = always_allowed(&ui, cx);
    ran_opening(&ui, cx, &tab, &sent, &format!("rollback; {WRITE}"), jnana_db::Writes::for_test(vec![WRITE.into()]));
    let before = sent.borrow().len();
    let txn = jnana_db::TxnId::for_test(9);
    let ended = jnana_db::SessionEvent::TxnRolledBack { txn, cause: jnana_db::RollbackCause::User, statements: 1, rows_changed: 1 };
    push(cx, vec![ended, published(2, None)]);
    let next = write_again(&ui, cx);
    assert_eq!(next["code"], "transaction_lost", "{next}");
    assert_eq!(sent.borrow().len(), before, "{:?}", sent.borrow());
    forget_always(cx);
}

/// Writes the server holds that none were counted of (a CALL, a DO block)
/// are lost all the same.
#[gpui_kit::test]
fn uncounted_writes_rolled_back_are_a_loss(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = always_allowed(&ui, cx);
    ran_opening(&ui, cx, &tab, &sent, WRITE, jnana_db::Writes::uncounted_for_test());
    let txn = jnana_db::TxnId::for_test(9);
    let ended = jnana_db::SessionEvent::TxnRolledBack { txn, cause: jnana_db::RollbackCause::Timeout, statements: 0, rows_changed: 0 };
    push(cx, vec![ended, published(2, None)]);
    let next = write_again(&ui, cx);
    assert_eq!(next["code"], "transaction_lost", "{next}");
    assert!(next["message"].as_str().is_some_and(|m| m.contains("your earlier changes were rolled back")), "{next}");
    forget_always(cx);
}

/// The tab that lost them is closed: the next write on the connection is
/// refused, once.
#[gpui_kit::test]
fn a_loss_in_a_closed_terminal_stops_the_next_write_on_the_connection(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = always_allowed(&ui, cx);
    wrote(&ui, cx, &tab, &sent);
    idle_rollback(cx);
    let title = tab.read_with(cx, |t, _| t.title().to_string());
    let close = call(&ui, cx, "close_terminal", json!({ "terminal": title, "force": true }));
    answer(&ui, cx, close);
    ui.press(cx, "ctrl-`");
    let next = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    assert_ne!(next, tab);
    let more: Sent = Rc::default();
    let seen = more.clone();
    ui.act(cx, |_, cx| {
        next.update(cx, |t, _| {
            t.simulate(Rc::new(move |sql: &str| {
                seen.borrow_mut().push(sql.to_string());
                None
            }))
        })
    });
    cx.update(|cx| jnana::agents::give_terminal_for_test(&next, cx));
    cx.run_until_parked();
    let out = write_again(&ui, cx);
    assert_eq!(out["code"], "transaction_lost", "{out}");
    assert!(more.borrow().is_empty(), "{:?}", more.borrow());
    let task = call(&ui, cx, "run", json!({ "sql": WRITE, "reason": "Start again", "preview_ms": 0 }));
    pump(&ui, cx, |_| !more.borrow().is_empty());
    drop(task);
    forget_always(cx);
}

/// An agent's statement that only lacks its `;` is sent with it, and said;
/// one that ends inside a string is not sent.
#[gpui_kit::test]
fn a_missing_terminator_is_added_and_said(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (_tab, sent) = always_allowed(&ui, cx);
    let task = call(&ui, cx, "run", json!({ "sql": "update accounts set status = 'x' where id = 1", "reason": "Freeze", "preview_ms": 0 }));
    let ran = answer(&ui, cx, task);
    assert_eq!(ran["terminator_added"], true, "{ran}");
    assert_eq!(*sent.borrow(), ["update accounts set status = 'x' where id = 1"], "{ran}");
    assert_eq!(ran["blocks"][0]["input"], "update accounts set status = 'x' where id = 1;", "the user sees it as sent");
    // With no WHERE it may be one cut off: the agent ends it itself.
    let task = call(&ui, cx, "run", json!({ "sql": "delete from accounts", "reason": "Empty", "preview_ms": 0 }));
    let cut = answer(&ui, cx, task);
    assert_eq!(cut["status"], "incomplete", "{cut}");
    assert!(cut["message"].as_str().is_some_and(|m| m.contains("end it with ; yourself: it has no WHERE")), "{cut}");
    assert_eq!(sent.borrow().len(), 1, "{:?}", sent.borrow());
    let task = call(&ui, cx, "run", json!({ "sql": "select 'abc", "reason": "Look", "preview_ms": 0 }));
    let open = answer(&ui, cx, task);
    assert_eq!(open["status"], "incomplete", "{open}");
    assert!(open["message"].as_str().is_some_and(|m| m.contains("a quoted string")), "{open}");
    assert!(open.get("terminator_added").is_none(), "{open}");
    assert_eq!(sent.borrow().len(), 1, "{:?}", sent.borrow());
    forget_always(cx);
}

/// The stop is never held by the card it cancels.
#[gpui_kit::test]
fn stop_is_not_held_by_the_card(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, sent) = setup(&ui, cx);
    let run = card_up(&ui, cx, &tab);
    let stop = call(&ui, cx, "stop", json!({}));
    let stop = answer(&ui, cx, stop);
    assert_ne!(stop["status"], "needs_user", "{stop}");
    assert!(!tab.read_with(cx, |t, _| t.awaits_approval()), "its card is gone");
    let ran = answer(&ui, cx, run);
    assert_eq!(ran["status"], "cancelled", "{ran}");
    assert!(sent.borrow().is_empty());
}
