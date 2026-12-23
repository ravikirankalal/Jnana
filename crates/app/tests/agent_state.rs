//! What an agent is told about state: a run on a connection nothing can run
//! on answers at once as not run, run answers carry the connection and the
//! transaction, and a session's first answer carries `app_state`. No server:
//! link and connection states are forced.
//!
//! Not here: the Agent page (`agent_page.rs`), reconnecting (`reconnect.rs`).
//!
//! Run: `cargo test -p jnana --test app agent_state::`.

use std::rc::Rc;

use crate::common::*;
use gpui_kit::{Entity, TestAppContext};
use jnana_connections::{ConnectionRegistry, ProfileStore};
use jnana_terminal::{LinkState, TerminalTab};

const AGENT: &str = "Claude Code";

fn agent_with_terminal(ui: &Ui, cx: &mut TestAppContext) -> Entity<TerminalTab> {
    let id = profile().id;
    ui.press(cx, "ctrl-`");
    let tab = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.simulate(Rc::new(|_| None))));
    cx.update(|cx| {
        jnana::agents::hold_for_test(AGENT, id, cx);
        jnana::agents::give_terminal_for_test(&tab, cx);
    });
    cx.run_until_parked();
    tab
}

/// Every state a terminal can't run in answers at once, the SQL as not run;
/// the run state says which it is.
#[cfg(unix)]
#[gpui_kit::test]
fn a_terminal_that_cannot_run_answers_not_run(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let terminal = agent_with_terminal(&ui, cx);
    let (state, transaction) = cx.update(|cx| jnana::agents::run_state_for_test(&terminal, cx));
    assert_eq!(state["state"], "connected", "{state}");
    assert_eq!(state["read_only"], false, "{state}");
    assert!(state.get("autocommit").is_none(), "there is no autocommit: {state}");
    assert_eq!(transaction["open"], false, "{transaction}");
    for (link, word, status) in [
        (LinkState::Lost, "lost", "not_connected"),
        (LinkState::Connecting { since: std::time::Instant::now() }, "connecting", "reconnecting"),
        (LinkState::Failed("Connection refused".into()), "failed", "not_connected"),
        (LinkState::Closed, "not_connected", "not_connected"),
    ] {
        terminal.update(cx, |t, _| t.force_link_state_for_test(Some(link)));
        let answer = cx.update(|cx| jnana::agents::not_connected_for_test(&terminal, "select 1", cx)).expect("answered");
        assert_eq!(answer["status"], status, "{answer}");
        assert_eq!(answer["not_run"][0]["sql"], "select 1", "{answer}");
        let (state, transaction) = cx.update(|cx| jnana::agents::run_state_for_test(&terminal, cx));
        assert_eq!(state["state"], word, "{state}");
        assert_eq!(transaction["open"], false, "{transaction}");
        assert_eq!(transaction.get("note").is_some(), word == "lost", "{transaction}");
    }
}

/// A query tab and a table tab: a connect in flight answers at once; a
/// failed one is left to the run to connect, unless only the user may.
#[gpui_kit::test]
fn a_file_or_table_tab_that_cannot_run_answers_not_run(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let query = ui.front(cx);
    let table = ui.open_table(cx, "public", "orders");
    for tab in [&query, &table] {
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.connecting_for_test(id, cx)));
        let answer = cx.update(|cx| jnana::agents::tab_not_connected_for_test(tab, cx)).expect("answered");
        assert_eq!(answer["status"], "reconnecting", "{answer}");
        assert!(answer["not_run"].is_array(), "{answer}");
        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.fail_for_test(id, "refused", std::time::SystemTime::now(), cx)));
        assert_eq!(cx.update(|cx| jnana::agents::tab_not_connected_for_test(tab, cx)), None, "the run connects it");
    }
    // Production is no different: the agent's call connects it.
    cx.update(|cx| {
        let mut production = profile().clone();
        production.environment = Some(jnana_db::Environment::Production);
        ProfileStore::global(cx).update(cx, |s, cx| s.save(production, cx));
    });
    cx.run_until_parked();
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.fail_for_test(id, "refused", std::time::SystemTime::now(), cx)));
    for tab in [&query, &table] {
        assert_eq!(cx.update(|cx| jnana::agents::tab_not_connected_for_test(tab, cx)), None, "the run connects it");
    }
    // A tab still held never opens its own session: it says what to do,
    // never that only the user may.
    for tab in [&query, &table] {
        tab.update(cx, |t, cx| t.set_held(true, cx));
        let answer = cx.update(|cx| jnana::agents::tab_not_connected_for_test(tab, cx)).expect("held");
        assert_eq!(answer["status"], "not_connected", "{answer}");
        assert!(answer.get("needs").is_none(), "{answer}");
        assert!(answer["message"].as_str().is_some_and(|m| m.contains("call reconnect")), "{answer}");
    }
}

/// A session's first answer says its connections and tabs.
#[cfg(unix)]
#[gpui_kit::test]
fn app_state_lists_the_agents_connections_and_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let _terminal = agent_with_terminal(&ui, cx);
    let workspace = ui.workspace.clone();
    let state = cx.update(|cx| jnana::agents::app_state_for_test(workspace, cx));
    let id = profile().id.to_string();
    let listed = state["connections"].as_array().and_then(|all| all.iter().find(|c| c["id"] == id.as_str())).expect("the connection");
    assert!(listed["state"].is_string(), "{state}");
    assert_eq!(state["your_terminals"].as_array().map(Vec::len), Some(1), "{state}");
    assert_eq!(state["your_terminals"][0]["connection_state"]["state"], "connected", "{state}");
}
