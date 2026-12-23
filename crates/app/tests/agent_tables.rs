//! An agent in a table tab, through its tools: what it is told after an
//! Apply and a failed one, the user's values it may not touch, rows added,
//! deleted and taken back, and whose its queries are in Activity. No
//! database: the tab's runs are simulated, and every answer is also held to
//! its tool's declared shape (`call_tool_for_test`).
//!
//! Run: `cargo test -p jnana --test app agent_tables::`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use crate::common::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, Task, TestAppContext};
use jnana_connections::ConnectionRegistry;
use jnana_db::{AppliedEdits, Engine, Gated, SavedRow};
use jnana_query::QueryTab;
use serde_json::{Value, json};

const AGENT: &str = "Claude Code";
const COLUMNS: &[(&str, &str)] = &[("id", "int4"), ("name", "text")];
const DATA: &[&[Option<&str>]] = &[&[Some("1"), Some("a")], &[Some("2"), Some("b")]];

/// public.users open in a table tab with two rows, `id` the key, and the
/// test agent registered.
fn setup(ui: &Ui, cx: &mut TestAppContext) -> Entity<QueryTab> {
    let id = profile().id;
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    let workspace = ui.workspace.clone();
    ui.act(cx, move |window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.handle_intent(&jnana_ui::intent::Intent::OpenTable { connection: id, schema: "public".into(), name: "users".into() }, window, cx);
        });
        // Before the tab's first query is sent.
        let tab = workspace.read(cx).front_query().expect("the table tab");
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(|script: &str, _, _| Some(Gated::Ran(rows(0, script, COLUMNS, DATA, false)))))
        });
    });
    let tab = ui.front(cx);
    // The tab's first load, as a server would answer it.
    let loaded = tab.clone();
    ui.act(cx, |window, cx| {
        loaded.update(cx, |t, cx| t.replay_table_run(Engine::Postgres, rows(0, "SELECT * FROM public.users", COLUMNS, DATA, false), window, cx));
    });
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |window, cx| controls.update(cx, |c, cx| c.edit_for_test(vec!["id".into()], window, cx)));
    cx.update(|cx| {
        jnana::agents::hold_for_test(AGENT, id, cx);
        jnana::agents::register_name_for_test("RaviBot", cx);
    });
    cx.run_until_parked();
    tab
}

fn start(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>, tool: &str, mut args: Value) -> Task<Result<Value, Value>> {
    args["file"] = json!(tab.entity_id().as_u64());
    let (window, workspace) = (ui.window, ui.workspace.clone());
    cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, tool, args, cx))
}

fn pump(ui: &Ui, cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    for _ in 0..600 {
        if done(cx) {
            return;
        }
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        ui.look(cx, |_, _| ());
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the call didn't get there");
}

fn finish(ui: &Ui, cx: &mut TestAppContext, task: Task<Result<Value, Value>>) -> Value {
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

fn call(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>, tool: &str, args: Value) -> Value {
    let task = start(ui, cx, tab, tool, args);
    finish(ui, cx, task)
}

/// Opens Review for the agent and waits for it to be up.
fn reviewing(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>) -> Task<Result<Value, Value>> {
    let task = start(ui, cx, tab, "table_review", json!({ "wait_ms": 60_000 }));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_reviewing()));
    task
}

/// Point 4 and 7: the user's own value is never replaced, and nothing else of
/// the call is applied; their typing too.
#[gpui_kit::test]
fn the_users_unsaved_value_is_kept_and_the_whole_call_refused(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = setup(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.set_cell_for_test(0, 1, "mine", cx)));
    let out = call(
        &ui,
        cx,
        &tab,
        "table_edit",
        json!({ "cells": [{ "row": 1, "column": "name", "value": "x" }, { "row": 0, "column": "name", "value": "theirs" }] }),
    );
    assert_eq!(out["code"], "unsaved_changes", "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("row 0 name") && m.contains("\"mine\"")), "{out}");
    let read = call(&ui, cx, &tab, "table_read", json!({}));
    assert_eq!(read["rows"], json!([["1", "mine"], ["2", "b"]]), "nothing of the call applied: {read}");
    assert_eq!(read["pending_changes"][0]["by"], "user", "{read}");

    ui.act(cx, |window, cx| controls.update(cx, |c, cx| c.begin_typing_for_test(1, 1, window, cx)));
    let out = call(&ui, cx, &tab, "table_edit", json!({ "cells": [{ "row": 1, "column": "name", "value": "x" }] }));
    assert!(out["message"].as_str().is_some_and(|m| m.contains("typing")), "{out}");

    let out = call(&ui, cx, &tab, "table_edit", json!({ "delete": [1] }));
    assert_eq!(out["code"], "unsaved_changes", "the row is being typed in: {out}");
}

/// Added and deleted rows, whose they are, numbers that don't shift, and
/// taking back only one's own.
#[gpui_kit::test]
fn rows_are_added_deleted_and_taken_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = setup(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    cx.update(|cx| controls.update(cx, |c, _| c.set_required_for_test(vec!["name".into()])));

    let out = call(&ui, cx, &tab, "table_edit", json!({ "add": [{ "id": 3 }] }));
    assert!(out["message"].as_str().is_some_and(|m| m.contains("needs name")), "{out}");
    let out = call(&ui, cx, &tab, "table_edit", json!({ "delete": [9] }));
    assert!(out["message"].as_str().is_some_and(|m| m.contains("past the rows shown") && m.contains("add:")), "{out}");

    let out = call(&ui, cx, &tab, "table_edit", json!({ "add": [{ "name": "c" }], "delete": [0] }));
    assert_eq!(out["added"], json!(["new1"]), "{out}");
    assert_eq!(out["unsaved_changes"], 2, "{out}");
    let read = call(&ui, cx, &tab, "table_read", json!({}));
    assert_eq!(read["rows"][1], json!(["2", "b"]), "a deleted row keeps its number: {read}");
    let pending = read["pending_changes"].as_array().expect("pending");
    assert!(pending.iter().any(|p| p["kind"] == "delete" && p["row"] == 0 && p["by"] == "you"), "{read}");
    assert!(pending.iter().any(|p| p["kind"] == "insert" && p["row"] == "new1" && p["by"] == "you"), "{read}");

    let out = call(&ui, cx, &tab, "table_edit", json!({ "undo": [0, "new1"] }));
    assert_eq!(out["unsaved_changes"], 0, "{out}");

    // The user's deletion and their empty new row: listed, and not the
    // agent's to take back.
    cx.update(|cx| {
        controls.update(cx, |c, cx| {
            c.delete_first_row_for_test(cx);
            c.insert_row_for_test(Vec::new(), cx);
        })
    });
    let read = call(&ui, cx, &tab, "table_read", json!({}));
    assert_eq!(read["unsaved_changes"], 2, "{read}");
    assert!(
        read["pending_changes"].as_array().is_some_and(|p| p.iter().any(|p| p["kind"] == "insert" && p["column"].is_null() && p["by"] == "user")),
        "an empty new row is listed: {read}"
    );
    let out = call(&ui, cx, &tab, "table_edit", json!({ "undo": [0] }));
    assert_eq!(out["code"], "unsaved_changes", "{out}");
}

/// Point 2 and 10: a failed Apply is told, the next call waits on the open
/// Review, and `last_review` keeps the failure after the user cancels.
#[gpui_kit::test]
fn a_failed_apply_is_told_and_kept(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = setup(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    call(&ui, cx, &tab, "table_edit", json!({ "cells": [{ "row": 0, "column": "name", "value": "x" }] }));
    let review = reviewing(&ui, cx, &tab);
    // A ↵ meant for something else neither applies nor closes Review.
    ui.press(cx, "enter");
    cx.run_until_parked();
    ui.look(cx, |w, _| assert!(w.try_find("review-apply").is_some(), "Review is still open"));
    assert!(controls.read_with(cx, |c, _| c.agent_reviewing()));
    cx.update(|cx| controls.update(cx, |c, cx| c.fail_apply_for_test("ERROR 22P02: invalid input syntax", cx)));
    let out = finish(&ui, cx, review);
    assert_eq!(out["status"], "apply_failed", "{out}");
    let message = out["message"].as_str().expect("a message");
    for want in ["22P02", "Nothing was saved", "Review is still open"] {
        assert!(message.contains(want), "{want}: {message}");
    }
    assert_eq!(out["unsaved_changes"], 1, "{out}");

    // The same Review again: waited on, never held or opened anew.
    let again = start(&ui, cx, &tab, "table_review", json!({ "wait_ms": 60_000 }));
    cx.run_until_parked();
    ui.click(cx, "review-cancel");
    let out = finish(&ui, cx, again);
    assert_eq!(out["status"], "cancelled", "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("Apply failed")), "{out}");
    let read = call(&ui, cx, &tab, "table_read", json!({}));
    assert_eq!(read["last_review"]["apply_error"], "ERROR 22P02: invalid input syntax", "{read}");
}

/// A COMMIT whose outcome never came is never told as nothing saved.
#[gpui_kit::test]
fn an_unknown_commit_is_told_as_unknown(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = setup(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    call(&ui, cx, &tab, "table_edit", json!({ "cells": [{ "row": 0, "column": "name", "value": "x" }] }));
    let review = reviewing(&ui, cx, &tab);
    cx.update(|cx| controls.update(cx, |c, cx| c.lose_commit_for_test("the link dropped", cx)));
    let out = finish(&ui, cx, review);
    assert_eq!(out["status"], "apply_unknown", "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("unknown") && !m.contains("Nothing was saved")), "{out}");
    assert!(out["review"]["committed"].is_null(), "{out}");
    ui.click(cx, "review-cancel");
}

/// Point 1: after an Apply the answers say which rows show what was typed,
/// and where added and deleted rows went.
#[gpui_kit::test]
fn after_apply_the_agent_hears_what_the_rows_are(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = setup(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    call(&ui, cx, &tab, "table_edit", json!({ "add": [{ "name": "c" }], "delete": [0] }));
    // The Apply, as the server would answer it: the key of the new row not
    // known, nothing read back.
    let applied = AppliedEdits {
        statements: 2,
        saved: vec![SavedRow { change: 1, key: None, cells: None }],
        columns: Vec::new(),
        unread: Some("no read back".into()),
    };
    cx.update(|cx| controls.update(cx, |c, cx| c.finish_apply_for_test(applied, cx)));
    cx.run_until_parked();
    let read = call(&ui, cx, &tab, "table_read", json!({}));
    assert_eq!(read["rows_match_sql"], false, "{read}");
    let after = &read["after_save"];
    assert_eq!(after["deleted_rows"], json!([0]), "{read}");
    assert_eq!(after["rows_moved"], true, "{read}");
    assert_eq!(after["new_rows"][0], json!({ "was": "new1", "row": 1, "key": null }), "{read}");
    assert_eq!(after["shows_typed_values"], json!([1]), "{read}");
    assert!(after["message"].as_str().is_some_and(|m| m.contains("what you typed")), "{read}");
}

/// Point 3 and 5: more on the server is what the tab knows, and the queries
/// an agent's call runs are the agent's in Activity.
#[gpui_kit::test]
fn an_agents_queries_are_its_own(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = setup(&ui, cx);
    let out = call(&ui, cx, &tab, "table_query", json!({ "limit": 2, "reason": "Two of them" }));
    assert_eq!(out["more_on_server"], true, "the limit was reached: {out}");
    let out = call(&ui, cx, &tab, "table_query", json!({ "limit": 10 }));
    assert_eq!(out["more_on_server"], false, "{out}");
    let agents = tab.read_with(cx, |t, _| t.table_run_agents().to_vec());
    let last = agents.last().and_then(|a| a.as_ref()).expect("the agent's run");
    assert_eq!(last.agent_name.as_deref(), Some("RaviBot"));
}

/// Points 8 and 9: with no terminal `open_table` asks for the connection
/// rather than guessing one, and a missing table tab says how to open one.
#[gpui_kit::test]
fn a_refusal_says_how_to_go_on(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = setup(&ui, cx);
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "open_table", json!({ "table": "users", "reason": "look" }), cx));
    let out = finish(&ui, cx, task);
    assert!(out["message"].as_str().is_some_and(|m| m.contains("connection is required")), "{out}");
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "table_read", json!({ "file": "no such tab" }), cx));
    let out = finish(&ui, cx, task);
    assert!(out.to_string().contains("open_table { table, connection }"), "{out}");
    drop(tab);
}

/// A Review is a dialog, so an agent's waits while the user types.
#[gpui_kit::test]
fn review_waits_while_the_user_types(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = setup(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    call(&ui, cx, &tab, "table_edit", json!({ "cells": [{ "row": 0, "column": "name", "value": "x" }] }));
    ui.act(cx, |window, cx| controls.update(cx, |c, cx| c.begin_typing_for_test(1, 1, window, cx)));
    cx.run_until_parked();
    ui.press(cx, "z");
    let out = call(&ui, cx, &tab, "table_review", json!({ "wait_ms": 500 }));
    assert_eq!(out["status"], "needs_user", "{out}");
    assert!(out["open"].as_str().is_some_and(|w| w.contains("typing")), "{out}");
    assert!(!controls.read_with(cx, |c, _| c.agent_reviewing()), "no dialog over their typing");
}

/// Typing in a cell: an agent's terminal opens behind, and its card is
/// answered by no key pressed in the grid.
#[gpui_kit::test]
fn a_cell_being_typed_in_keeps_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = setup(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |window, cx| controls.update(cx, |c, cx| c.begin_typing_for_test(1, 1, window, cx)));
    cx.run_until_parked();
    ui.press(cx, "z");
    let workspace = ui.workspace.clone();
    let mut opened = None;
    ui.act(cx, |window, cx| {
        opened = workspace.update(cx, |w, cx| w.open_agent_terminal_for_test(profile().id, AGENT, true, window, cx));
    });
    cx.run_until_parked();
    assert!(controls.read_with(cx, |c, cx| c.agent_user_typing(cx)), "the cell is still being typed in");
    assert_eq!(ui.workspace.read_with(cx, |w, _| w.front_terminal()), None);
    let terminal = opened.expect("the agent's terminal");
    ui.act(cx, |window, cx| {
        terminal.update(cx, |t, cx| {
            t.ask_approval("delete from orders where id = 4", "void order 4", Some(1), jnana_terminal::ApprovalKind::Real { commits: false }, None, None, window, cx)
                .expect("the card waits");
        });
    });
    for key in ["enter", "secondary-enter"] {
        ui.press(cx, key);
        cx.run_until_parked();
    }
    assert!(terminal.read_with(cx, |t, _| t.card_waits() && t.approval_answer().is_none()), "a key in the grid answered the card");
}

/// E7: an argument the tool doesn't take is named, and nothing runs.
#[gpui_kit::test]
fn an_unknown_argument_is_refused_by_name(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = setup(&ui, cx);
    let out = call(&ui, cx, &tab, "table_read", json!({ "where": "id = 1" }));
    assert_eq!(out["code"], "bad_args", "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("table_read has no argument \"where\"")), "{out}");
}
