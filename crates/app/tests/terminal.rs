//! Headless UI integration tests for terminal tabs (phase 6 step 4): ⌃`
//! opens one on the connection in front, in its tab strip after the query
//! tabs; several are numbered; a query tab chosen comes back in front; ⌘W
//! closes the terminal in front; a run that never finishes is stopped with
//! Esc. No display and no database: runs are simulated (see `common`).
//!
//! Run: `cargo test -p jnana --test terminal`.

mod common;

use std::rc::Rc;

use common::*;
use gpui_kit::{Entity, Keystroke, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use jnana_terminal::TerminalTab;

fn terminals(ui: &Ui, cx: &mut TestAppContext) -> Vec<Entity<TerminalTab>> {
    ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs())
}

fn front_terminal(ui: &Ui, cx: &mut TestAppContext) -> Option<Entity<TerminalTab>> {
    ui.workspace.read_with(cx, |ws, _| ws.front_terminal())
}

fn titles(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    terminals(ui, cx).iter().map(|t| t.read_with(cx, |t, _| t.title().to_string())).collect()
}

/// Opens a terminal with ⌃` whose runs are simulated and never finish.
fn open_simulated(ui: &Ui, cx: &mut TestAppContext) -> Entity<TerminalTab> {
    ui.press(cx, "ctrl-`");
    let tab = front_terminal(ui, cx).expect("⌃` brings the new terminal in front");
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.simulate(Rc::new(|_| None))));
    tab
}

#[gpui_kit::test]
fn ctrl_backtick_opens_numbered_terminals_on_the_front_connection(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let queries = ui.tabs(cx);
    ui.press(cx, "ctrl-`");
    let first = front_terminal(&ui, cx).expect("in front");
    assert_eq!(first.read_with(cx, |t, _| t.connection()), profile().id, "on the connection in front");
    assert_eq!(ui.tabs(cx), queries, "the query tabs stay as they were");
    ui.press(cx, "ctrl-`");
    assert_eq!(titles(&ui, cx), vec!["Terminal", "Terminal 2"]);
    assert_ne!(front_terminal(&ui, cx), Some(first), "the newer one is in front");
}

#[gpui_kit::test]
fn a_new_query_tab_comes_in_front_of_the_terminal(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "ctrl-`");
    assert!(front_terminal(&ui, cx).is_some());
    ui.press(cx, "secondary-t");
    assert_eq!(front_terminal(&ui, cx), None, "the query tab is in front");
    assert_eq!(terminals(&ui, cx).len(), 1, "the terminal stays in the strip");
}

#[gpui_kit::test]
fn close_tab_closes_the_terminal_in_front_and_renumbers_the_rest(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let queries = ui.tabs(cx);
    ui.press(cx, "ctrl-`");
    let first = terminals(&ui, cx)[0].clone();
    ui.press(cx, "ctrl-`");
    ui.act(cx, |window, cx| {
        ui.workspace.update(cx, |ws, cx| ws.run_command(jnana::workspace::ShellCommand::CloseTab, window, cx))
    });
    assert_eq!(terminals(&ui, cx), vec![first], "the one in front closed");
    assert_eq!(titles(&ui, cx), vec!["Terminal"]);
    assert_eq!(ui.tabs(cx), queries, "no query tab closed");
}

#[gpui_kit::test]
fn esc_stops_a_run_that_never_finishes(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = open_simulated(&ui, cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.submit("select pg_sleep(600);", window, cx)));
    assert!(tab.read_with(cx, |t, _| t.is_running()), "running");
    assert_eq!(tab.read_with(cx, |t, _| t.blocks().len()), 1, "one block for the statement");
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.cancel(cx)));
    assert!(!tab.read_with(cx, |t, _| t.is_running()), "stopped");
}

/// Sends one key through the window's own dispatch (as the automation
/// driver's `press` does) and says whether a binding took it, with the
/// focused key contexts and the bindings the key resolved to there.
fn press_and_explain(ui: &Ui, cx: &mut TestAppContext, key: &str) -> (bool, String) {
    let mut out = (false, String::new());
    ui.act(cx, |window, cx| {
        window.render_frame(cx);
        let keystroke = Keystroke::parse_with_os(key, cx.platform_info().os).expect("a valid key");
        let contexts = window.context_stack();
        let (bindings, _) = cx.key_bindings().borrow().bindings_for_input(&[keystroke.clone()], &contexts);
        let bound: Vec<String> = bindings
            .iter()
            .map(|b| format!("{} in {}", b.action().name(), b.predicate().map_or("any".to_string(), |p| p.to_string())))
            .collect();
        let handled = window.dispatch_keystroke(keystroke, cx);
        out = (handled, format!("contexts {contexts:?}, bindings {bound:?}"));
    });
    out
}

#[gpui_kit::test]
fn esc_and_ctrl_c_stop_a_run_from_the_prompt(cx: &mut TestAppContext) {
    let ui = boot(cx);
    for key in ["escape", "ctrl-c"] {
        let tab = open_simulated(&ui, cx);
        // As the driver's terminal_send: the text in the prompt, then Enter.
        ui.act(cx, |window, cx| {
            tab.update(cx, |t, cx| {
                t.type_input("select pg_sleep(600);", window, cx);
                t.enter(window, cx);
            })
        });
        assert!(tab.read_with(cx, |t, _| t.is_running()), "{key}: running");
        let (handled, why) = press_and_explain(&ui, cx, key);
        assert!(handled, "{key} was not handled: {why}");
        assert!(!tab.read_with(cx, |t, _| t.is_running()), "{key} stops the run: {why}");
    }
}
