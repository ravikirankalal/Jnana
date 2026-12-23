//! An agent never takes the user's keyboard: a tab it opens stays behind
//! while the user types in an editor or a cell, and its write card there is
//! answered by no key typed elsewhere.
//!
//! Run: `cargo test -p jnana --test app agent_keys::`.

use crate::common::*;
use gpui_kit::{Entity, Focusable as _, TestAppContext};
use jnana_connections::ConnectionRegistry;
use jnana_query::QueryTab;
use jnana_terminal::{ApprovalKind, TerminalTab};

fn simulate(ui: &Ui, cx: &mut TestAppContext) {
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(profile().id, cx)));
    ui.look(cx, |_, _| ());
}

/// An agent opens a terminal and asks to have it in front.
fn agent_opens_terminal(ui: &Ui, cx: &mut TestAppContext) -> Entity<TerminalTab> {
    let workspace = ui.workspace.clone();
    let mut opened = None;
    ui.act(cx, |window, cx| {
        opened = workspace.update(cx, |w, cx| w.open_agent_terminal_for_test(profile().id, "Claude Code", true, window, cx));
    });
    cx.run_until_parked();
    ui.look(cx, |_, _| ());
    opened.expect("the agent's terminal")
}

fn editor_focused(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>) -> bool {
    ui.look(cx, |window, cx| tab.read(cx).editor().focus_handle(cx).is_focused(window))
}

#[gpui_kit::test]
fn an_agents_terminal_stays_behind_while_the_user_types_and_takes_no_key(cx: &mut TestAppContext) {
    let ui = boot(cx);
    simulate(&ui, cx);
    let tab = ui.front(cx);
    ui.act(cx, |window, cx| tab.read(cx).editor().focus_handle(cx).focus(window, cx));
    cx.run_until_parked();
    ui.press(cx, "s");
    let terminal = agent_opens_terminal(&ui, cx);
    assert!(editor_focused(&ui, cx, &tab), "the keyboard stays in the editor");
    assert_eq!(ui.workspace.read_with(cx, |w, _| w.front_terminal()), None, "the tab stays in front");

    // Its card comes mid-word; the user goes on typing.
    let t = terminal.clone();
    ui.act(cx, |window, cx| {
        t.update(cx, |t, cx| {
            t.ask_approval("delete from orders where id = 4", "void order 4", Some(1), ApprovalKind::Real { commits: false }, None, None, window, cx).expect("the card waits");
        });
    });
    for key in ["enter", "secondary-enter", "escape"] {
        ui.press(cx, key);
        cx.run_until_parked();
    }
    assert!(terminal.read_with(cx, |t, _| t.card_waits() && t.approval_answer().is_none()), "a key in the editor answered the card");
    assert!(editor_focused(&ui, cx, &tab));
}
