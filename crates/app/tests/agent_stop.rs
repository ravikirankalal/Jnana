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
