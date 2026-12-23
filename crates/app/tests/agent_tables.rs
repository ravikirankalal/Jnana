//! An agent in a table tab, through its tools: what it is told of the user's
//! uncommitted changes, that its edits run nothing while they are being
//! rebuilt, and whose its queries are in Activity. No database: the tab's runs
//! are simulated, edits go to a stand-in, and every answer is also held to its
//! tool's declared shape (`call_tool_for_test`).
//!
//! Run: `cargo test -p jnana --test app agent_tables::`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use crate::common::*;
use gpui_kit::{Entity, Task, TestAppContext};
use jnana_connections::ConnectionRegistry;
use jnana_db::{Engine, Gated};
use jnana_query::{QueryTab, StandInEdits};
use serde_json::{Value, json};

const AGENT: &str = "Claude Code";
const COLUMNS: &[(&str, &str)] = &[("id", "int4"), ("name", "text")];
const DATA: &[&[Option<&str>]] = &[&[Some("1"), Some("a")], &[Some("2"), Some("b")]];

/// public.users open in a table tab with two rows, `id` the key, in edit mode
/// with a stand-in for the session, and the test agent registered.
fn setup(ui: &Ui, cx: &mut TestAppContext) -> (Entity<QueryTab>, StandInEdits) {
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
    let db = StandInEdits::default();
    let stand_in = db.clone();
    ui.act(cx, |window, cx| {
        controls.update(cx, |c, cx| {
            c.set_edit_stand_in_for_test(&stand_in);
            c.edit_for_test(vec!["id".into()], window, cx);
        })
    });
    cx.update(|cx| {
        jnana::agents::hold_for_test(AGENT, id, cx);
        jnana::agents::register_name_for_test("RaviBot", cx);
    });
    cx.run_until_parked();
    (tab, db)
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

/// Editing by agents is being rebuilt: both tools say so, and nothing runs.
#[gpui_kit::test]
fn an_agents_edit_is_refused_and_runs_nothing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    for (tool, args) in [
        ("table_edit", json!({ "cells": [{ "row": 0, "column": "name", "value": "x" }] })),
        ("table_edit", json!({ "delete": [0] })),
        ("table_review", json!({ "wait_ms": 500 })),
    ] {
        let out = call(&ui, cx, &tab, tool, args);
        assert!(out["message"].as_str().is_some_and(|m| m.contains("being rebuilt") && m.contains("nothing was run")), "{out}");
    }
    assert!(db.calls().is_empty(), "{:?}", db.calls());
}

/// The user's uncommitted changes are told truthfully, and a re-query waits.
#[gpui_kit::test]
fn the_users_uncommitted_changes_are_told(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.set_cell_for_test(0, 1, "mine", cx)));
    cx.run_until_parked();
    let read = call(&ui, cx, &tab, "table_read", json!({}));
    assert_eq!(read["rows"], json!([["1", "mine"], ["2", "b"]]), "{read}");
    assert_eq!(read["unsaved_changes"], 1, "{read}");
    assert_eq!(read["pending_changes"][0]["by"], "user", "{read}");
    assert_eq!(read["pending_changes"][0]["state"], "ran", "{read}");
    assert_eq!(read["pending_changes"][0]["old"], "a", "{read}");
    let out = call(&ui, cx, &tab, "table_query", json!({ "limit": 5 }));
    assert_eq!(out["code"], "unsaved_changes", "{out}");
}

/// Point 3 and 5: more on the server is what the tab knows, and the queries
/// an agent's call runs are the agent's in Activity.
#[gpui_kit::test]
fn an_agents_queries_are_its_own(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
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
    let (tab, _db) = setup(&ui, cx);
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

/// Typing in a cell: an agent's terminal opens behind, and its card is
/// answered by no key pressed in the grid.
#[gpui_kit::test]
fn a_cell_being_typed_in_keeps_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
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
    let (tab, _db) = setup(&ui, cx);
    let out = call(&ui, cx, &tab, "table_read", json!({ "where": "id = 1" }));
    assert_eq!(out["code"], "bad_args", "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("table_read has no argument \"where\"")), "{out}");
}
