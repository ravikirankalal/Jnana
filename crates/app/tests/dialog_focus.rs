//! Nothing behind an open dialog takes keys (the user, 15 Dec: "you should
//! not be able to write query or run, when preferences page is open").
//! Preferences open, a field focused, then another section (the field goes
//! away): typing, ⌘↵ and ⌘⇧↵ reach neither the query editor nor the
//! terminal prompt behind it, and nothing runs. Done hands focus back.
//!
//! Run: `cargo test -p jnana --test app dialog_focus::`.

use std::cell::RefCell;
use std::rc::Rc;

use crate::common::*;
use gpui_kit::{AppContext as _, Focusable as _, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};

/// Opens Preferences, focuses Row limit, then switches section, so the
/// focused field leaves the dialog (the user's case).
fn preferences_with_a_field_gone(ui: &Ui, cx: &mut TestAppContext) {
    ui.press(cx, "secondary-,");
    ui.look(cx, |w, _| assert!(shown(w, "pref-done"), "Preferences is open"));
    ui.click(cx, "pref-General");
    ui.click(cx, "pref-row-limit");
    ui.click(cx, "pref-Results");
    cx.run_until_parked();
}

/// Keys a user might press behind the dialog: words, ⌘↵, ⌘⇧↵. (Not
/// Return: in a kit dialog it is Confirm, which closes Preferences like
/// Done; after that the tab rightly takes keys again.)
fn type_and_run(ui: &Ui, cx: &mut TestAppContext) {
    ui.type_text(cx, "zz");
    ui.press(cx, "secondary-enter");
    ui.press(cx, "secondary-shift-enter");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn nothing_types_or_runs_in_a_query_tab_behind_preferences(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.act(cx, |window, cx| tab.focus_handle(cx).focus(window, cx));
    ui.type_text(cx, "SELECT 1");
    let before = tab.read_with(cx, |t, cx| t.sql(cx));
    let runs = ui.run_requests(cx, &tab).len();

    preferences_with_a_field_gone(&ui, cx);
    type_and_run(&ui, cx);
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), before, "nothing typed into the editor behind Preferences");
    assert_eq!(ui.run_requests(cx, &tab).len(), runs, "nothing ran behind Preferences");
    ui.look(cx, |w, _| assert!(shown(w, "pref-done"), "Preferences is still open"));

    // Done: the tab takes the keyboard again, as before.
    ui.click(cx, "pref-done");
    cx.run_until_parked();
    ui.type_text(cx, "2");
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), format!("{before}2"), "the editor types again after Done");
}

/// Run 6 (1 in 13 on screen): the section switch and the first key in the
/// same frame, no frame or deferred task between them. The dialog has the
/// keyboard already when the click returns, so the key stays in it.
#[gpui_kit::test]
fn a_key_in_the_same_frame_as_the_section_switch_stays_in_preferences(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    ui.act(cx, |window, cx| tab.focus_handle(cx).focus(window, cx));
    ui.type_text(cx, "select 1 as probe");
    let before = tab.read_with(cx, |t, cx| t.sql(cx));
    let runs = ui.run_requests(cx, &tab).len();
    ui.press(cx, "secondary-,");
    ui.click(cx, "pref-General");
    ui.click(cx, "pref-row-limit");
    cx.update_window(ui.window, |_, window, cx| {
        window.click("pref-Results", cx);
        window.input("x", cx);
        window.press("secondary-enter", cx);
        window.press("secondary-shift-enter", cx);
    })
    .expect("window is open");
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), before, "no letter reached the editor behind Preferences");
    assert_eq!(ui.run_requests(cx, &tab).len(), runs, "nothing ran behind Preferences");
}

#[gpui_kit::test]
fn nothing_types_or_runs_in_a_terminal_behind_preferences(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    let sent: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = sent.clone();
    ui.act(cx, |_, cx| {
        terminal.update(cx, |t, _| {
            t.simulate(Rc::new(move |sql| {
                seen.borrow_mut().push(sql.to_string());
                None
            }))
        })
    });
    ui.act(cx, |window, cx| terminal.update(cx, |t, cx| t.focus_prompt(window, cx)));
    ui.type_text(cx, "select 1");
    let before = terminal.read_with(cx, |t, cx| t.input(cx));

    preferences_with_a_field_gone(&ui, cx);
    type_and_run(&ui, cx);
    assert_eq!(terminal.read_with(cx, |t, cx| t.input(cx)), before, "nothing typed into the prompt behind Preferences");
    assert!(sent.borrow().is_empty(), "nothing ran behind Preferences: {:?}", sent.borrow());
    ui.look(cx, |w, _| assert!(shown(w, "pref-done"), "Preferences is still open"));
}
