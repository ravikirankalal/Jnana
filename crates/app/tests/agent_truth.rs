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
