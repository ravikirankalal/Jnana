//! Headless tests for phase 30's quitting: everything is saved and Jnana
//! quits without asking, unless quitting would lose something. ⌘Q, a focused
//! dialog and the close button take one path.
//!
//! Run: `cargo test -p jnana --test app leaving::`.

use crate::common::*;
use gpui_kit::{TestAppContext, VisualTestContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};

fn quitting(cx: &mut TestAppContext) -> bool {
    cx.update(|cx| jnana::quit_requested(cx))
}

fn warned(ui: &Ui, cx: &mut TestAppContext) -> bool {
    ui.look(cx, |w, _| shown(w, "quit-warning"))
}

/// A table tab with one cell edited: run in its transaction, not committed.
/// Returns the stand-in it ran on.
fn unapplied_edit(ui: &Ui, cx: &mut TestAppContext) -> jnana_query::StandInEdits {
    let tab = ui.open_table(cx, "public", "orders");
    ui.settle_connection(cx);
    let orders = rows(0, "SELECT * FROM public.orders", &[("id", "int8")], &[&[Some("10")]], false);
    ui.replay(cx, &tab, 1, orders);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    let c = controls.clone();
    let db = jnana_query::StandInEdits::default();
    let stand_in = db.clone();
    ui.act(cx, move |window, cx| {
        c.update(cx, |c, cx| {
            c.set_edit_stand_in_for_test(&stand_in);
            c.edit_for_test(vec!["id".into()], window, cx);
        })
    });
    ui.act(cx, move |_, cx| controls.update(cx, |c, cx| c.set_cell_for_test(0, 0, "11", cx)));
    cx.run_until_parked();
    db
}

#[gpui_kit::test]
fn a_rollback_nothing_answers_holds_quitting_for_three_seconds_only(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let db = unapplied_edit(&ui, cx);
    db.hold();
    ui.press(cx, "secondary-q");
    ui.click(cx, "quit-warning-primary");
    assert_eq!(db.calls().last().map(String::as_str), Some("roll back"));
    assert!(!quitting(cx), "the answer is given its time");
    cx.executor().advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    assert!(quitting(cx), "the server rolls back when the socket closes");
}

#[gpui_kit::test]
fn a_commit_under_way_is_not_said_to_roll_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let db = unapplied_edit(&ui, cx);
    db.hold();
    let tab = ui.front(cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, move |_, cx| controls.update(cx, |c, cx| c.commit_edits(cx)));
    cx.run_until_parked();
    ui.press(cx, "secondary-q");
    assert!(warned(&ui, cx) && !quitting(cx));
    ui.click(cx, "quit-warning-primary");
    assert!(quitting(cx), "nothing to wait for: the question said the outcome will be unknown");
    assert_eq!(db.calls().last().map(String::as_str), Some("commit"), "no roll back behind a commit");
}

/// What a log out or the Dock's Quit finds.
fn from_outside(ui: &Ui, cx: &mut TestAppContext) -> bool {
    let mut held = false;
    ui.act(cx, |_, _| ());
    cx.update(|cx| held = jnana::hold_outside_quit(cx));
    cx.run_until_parked();
    held
}

#[gpui_kit::test]
fn a_quit_from_outside_goes_on_when_nothing_is_at_stake(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    assert!(!from_outside(&ui, cx));
    assert!(!warned(&ui, cx) && !quitting(cx), "the system quits it: nothing asked, nothing of its own");
}

#[gpui_kit::test]
fn a_quit_from_outside_is_held_for_the_open_transaction_once(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (id, tab) = crate::connections::confirming_session(&ui, cx);
    crate::connections::open_txn(cx, id, &tab, vec![0]);
    assert!(from_outside(&ui, cx), "held for the question ⌘Q shows");
    assert!(!quitting(cx));
    // Asked again with the question up: Jnana goes, and asks nothing more.
    assert!(!from_outside(&ui, cx));
}

#[gpui_kit::test]
fn a_quit_from_outside_is_held_for_an_edit_not_applied(cx: &mut TestAppContext) {
    let ui = boot(cx);
    unapplied_edit(&ui, cx);
    assert!(from_outside(&ui, cx));
    assert!(warned(&ui, cx) && !quitting(cx));
    ui.click(cx, "quit-warning-primary");
    assert!(quitting(cx), "answered, Jnana quits by itself");
}

#[gpui_kit::test]
fn a_quit_during_an_install_goes_on_only_once_it_has_stood_thirty_seconds(cx: &mut TestAppContext) {
    let ui = boot(cx);
    cx.update(|cx| jnana::update::updater(cx).update(cx, |u, cx| u.installing(cx)));
    assert!(from_outside(&ui, cx));
    assert!(from_outside(&ui, cx), "two quick presses don't end a swap under way");
    cx.executor().advance_clock(std::time::Duration::from_secs(30));
    assert!(!from_outside(&ui, cx), "an install that hangs needs no Force Quit");
}

/// A quit from outside while the app is in the middle of something.
fn from_outside_while_busy(ui: &Ui, cx: &mut TestAppContext) -> (bool, bool) {
    let window = ui.window;
    let held = cx.update(|cx| {
        let mut app = cx.to_async();
        (jnana::quit_events::outside_quit(&mut app, window), jnana::quit_events::outside_quit(&mut app, window))
    });
    cx.run_until_parked();
    held
}

#[gpui_kit::test]
fn a_quit_while_the_app_is_busy_is_asked_about_when_it_is_free(cx: &mut TestAppContext) {
    let ui = boot(cx);
    unapplied_edit(&ui, cx);
    // Held, and a second one goes through.
    assert_eq!(from_outside_while_busy(&ui, cx), (true, false));
    assert!(warned(&ui, cx) && !quitting(cx), "the question, once the app was free");
}

#[gpui_kit::test]
fn a_quit_while_the_app_is_busy_quits_when_nothing_is_at_stake(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    assert!(from_outside_while_busy(&ui, cx).0);
    assert!(quitting(cx) && !warned(&ui, cx));
}

#[gpui_kit::test]
fn with_nothing_at_stake_it_quits_without_asking(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "secondary-q");
    assert!(quitting(cx));
    assert!(!warned(&ui, cx));
}

#[gpui_kit::test]
fn an_edit_not_applied_is_named_and_cancel_stays(cx: &mut TestAppContext) {
    let ui = boot(cx);
    unapplied_edit(&ui, cx);
    ui.press(cx, "secondary-q");
    assert!(warned(&ui, cx) && !quitting(cx));
    // Asking again does not stack a second question.
    ui.press(cx, "secondary-q");
    ui.click(cx, "quit-warning-quiet");
    assert!(!warned(&ui, cx) && !quitting(cx), "one question, and Cancel stays");
    ui.press(cx, "secondary-q");
    ui.click(cx, "quit-warning-primary");
    assert!(quitting(cx));
}

#[cfg(unix)]
#[gpui_kit::test]
fn quit_from_a_focused_dialog_still_asks(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.act(cx, |_, cx| jnana::agents::code::add_run_for_test(1, profile().id, "Claude Code", "tidy", &[], None, cx));
    ui.press(cx, "secondary-,");
    ui.press(cx, "secondary-q");
    assert!(warned(&ui, cx) && !quitting(cx), "the running code is not dropped unasked");
}

#[gpui_kit::test]
fn the_close_button_takes_the_same_path(cx: &mut TestAppContext) {
    let ui = boot(cx);
    unapplied_edit(&ui, cx);
    let mut window = VisualTestContext::from_window(ui.window, cx);
    window.simulate_close();
    cx.run_until_parked();
    assert!(warned(&ui, cx) && !quitting(cx), "the window stays and asks");
}

#[gpui_kit::test]
fn text_typed_at_a_terminal_prompt_comes_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "ctrl-`");
    ui.type_text(cx, "SELECT 41 + 1");
    let id = profile().id;
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs()).into_iter().next().expect("the terminal is back");
    assert_eq!(terminal.read_with(cx, |t, cx| t.input(cx)), "SELECT 41 + 1");
}
