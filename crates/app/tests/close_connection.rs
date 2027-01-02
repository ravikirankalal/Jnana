//! Headless UI tests of Close connection (board `close-connection`): the ✕ on
//! an open row of the Connections panel and the switcher, when it asks, the
//! status bar's Reopen, what stays on disk, and what an agent is told.
//!
//! Run: `cargo test -p jnana --test app close_connection::`.

use crate::common::*;
use gpui_kit::{ElementId, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use jnana::ShellCommand;
use jnana_db::{ConnectionProfile, Engine};
use jnana_ui::AppPrefs;
use uuid::Uuid;

const TWO: Uuid = Uuid::from_u128(0x636c_6f73_6500_0000_0000_0000_0000_0002);
const TWO_NAME: &str = "shop two";

fn command(ui: &Ui, cx: &mut TestAppContext, command: ShellCommand) {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(command, window, cx)));
}

/// ⌘⇧O: the Connections panel.
fn connections_panel(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |window, cx| window.dispatch_action(Box::new(jnana_ui::actions::ShowConnectionsView), cx));
    cx.run_until_parked();
}

fn open(ui: &Ui, cx: &mut TestAppContext, id: Uuid) {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    cx.run_until_parked();
}

fn ask(ui: &Ui, cx: &mut TestAppContext, id: Uuid) {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    cx.run_until_parked();
}

fn is_open(ui: &Ui, cx: &mut TestAppContext, id: Uuid) -> bool {
    ui.workspace.read_with(cx, |ws, _| ws.open_connections().contains(&id))
}

fn there(ui: &Ui, cx: &mut TestAppContext, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    ui.look(cx, |w, _| shown(w, id))
}

fn panel_close(id: Uuid) -> ElementId {
    ElementId::Name(format!("connections-page-close-{id}").into())
}

fn switcher_close(id: Uuid) -> ElementId {
    ElementId::Name(format!("switcher-close-{id}").into())
}

fn note(ui: &Ui, cx: &mut TestAppContext) -> Option<String> {
    ui.look(cx, |w, _| w.try_find("closed-note").and_then(|e| e.label().map(str::to_string)))
}

/// A second saved connection, opened and in front.
fn open_two(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |_, cx| {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.id = TWO;
        p.name = TWO_NAME.into();
        p.host = "127.0.0.1".into();
        p.port = 1;
        // Its own database: the merge tests share the saved list, and a copy
        // of theirs would be merged.
        p.database = "shop_two".into();
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    open(ui, cx, TWO);
}

fn texts(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    ui.tabs(cx).iter().map(|t| t.read_with(cx, |q, cx| q.sql(cx))).collect()
}

/// An untitled tab with its own text and a terminal with an unrun prompt.
fn type_two_things(ui: &Ui, cx: &mut TestAppContext) -> String {
    let id = profile().id;
    let text = format!("SELECT 'typed {}';", Uuid::new_v4().simple());
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_sql_tab(id, text.clone(), window, cx)));
    ui.press(cx, "ctrl-`");
    ui.type_text(cx, "SELECT 41 + 1");
    text
}

fn typed_is_back(ui: &Ui, cx: &mut TestAppContext, text: &str) {
    assert!(texts(ui, cx).iter().any(|t| t == text), "the untitled text is back");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs()).into_iter().next().expect("the terminal is back");
    assert_eq!(terminal.read_with(cx, |t, cx| t.input(cx)), "SELECT 41 + 1", "with its unrun prompt");
}

#[gpui_kit::test]
fn the_only_connection_closes_at_once_and_reopen_brings_it_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    connections_panel(&ui, cx);
    ui.click(cx, panel_close(id));
    assert!(!is_open(&ui, cx, id), "closed");
    assert!(!there(&ui, cx, "close-go"), "nothing at stake: no question");
    assert_eq!(note(&ui, cx), Some(format!("Closed {PROFILE_NAME}")));
    assert!(there(&ui, cx, "no-connection"), "the start view");
    assert!(there(&ui, cx, "connections-page-name"), "the Connections panel beside it");
    ui.click(cx, "closed-reopen");
    assert!(is_open(&ui, cx, id), "reopened");
    assert_eq!(note(&ui, cx), None);
}

#[gpui_kit::test]
fn the_x_of_a_connection_behind_closes_it_without_selecting_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    open_two(&ui, cx);
    connections_panel(&ui, cx);
    ui.click(cx, panel_close(id));
    assert!(!is_open(&ui, cx, id), "the one behind closed");
    assert!(is_open(&ui, cx, TWO));
    ui.state_words(cx, TWO);
    assert!(there(&ui, cx, "connections-page-name"), "still in the panel");
    // A second close replaces the note.
    ui.click(cx, panel_close(TWO));
    assert_eq!(note(&ui, cx), Some(format!("Closed {TWO_NAME}")));
}

#[gpui_kit::test]
fn the_switchers_x_closes_without_switching(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    open_two(&ui, cx);
    ui.click(cx, "connection-switcher");
    ui.click(cx, switcher_close(id));
    assert!(!is_open(&ui, cx, id));
    assert!(is_open(&ui, cx, TWO));
    ui.state_words(cx, TWO);
    assert!(!ui.workspace.read_with(cx, |ws, _| ws.switcher_open()));
}

#[gpui_kit::test]
fn a_new_tab_ends_the_offer_to_reopen(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    open_two(&ui, cx);
    ask(&ui, cx, id);
    assert!(note(&ui, cx).is_some());
    command(&ui, cx, ShellCommand::NewTab);
    assert_eq!(note(&ui, cx), None);
}

#[gpui_kit::test]
fn the_palette_reopens_what_was_just_closed(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ask(&ui, cx, id);
    ui.press(cx, "secondary-k");
    ui.type_text(cx, "Reopen shop");
    ui.press(cx, "enter");
    assert!(is_open(&ui, cx, id));
}

#[gpui_kit::test]
fn the_x_is_reached_with_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.press(cx, "secondary-shift-o");
    let focused = |ui: &Ui, cx: &mut TestAppContext| ui.look(cx, |w, _| w.find(panel_close(id)).focused() == Some(true));
    for _ in 0..40 {
        if focused(&ui, cx) {
            break;
        }
        ui.press(cx, "tab");
    }
    assert!(focused(&ui, cx), "Tab reaches the ✕");
    ui.press(cx, "enter");
    assert!(!is_open(&ui, cx, id), "Enter closes, and does not open the selected row instead");
}

/// Two tables of one name are told apart by their schema, in the tab list
/// and in what closing would cost.
#[gpui_kit::test]
fn two_tables_of_one_name_are_told_apart(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    for schema in ["public", "lab"] {
        let tab = ui.open_table(cx, schema, "orders");
        let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        tab.update(cx, |t, cx| t.simulate_running(handle, false, cx));
    }
    ui.click(cx, "tab-list");
    ui.look(cx, |w, _| {
        // Each row's name is its value, which the menu's item takes.
        let rows: Vec<String> = (0..8).filter_map(|ix| w.try_find(format!("tab-list-row-{ix}")).and_then(|row| row.value().map(str::to_string))).collect();
        for name in ["public.orders", "lab.orders"] {
            assert!(rows.iter().any(|row| row == name), "{name} in the list: {rows:?}");
        }
    });
    ui.press(cx, "escape");
    ask(&ui, cx, id);
    ui.look(cx, |w, _| {
        let lines: Vec<String> = (0..).map_while(|i| w.try_find(ElementId::Name(format!("close-line-{i}").into())).and_then(|e| e.value().map(str::to_string))).collect();
        for name in ["public.orders", "lab.orders"] {
            assert!(lines.contains(&format!("The query running in {name} stops")), "{lines:?}");
        }
    });
}

#[gpui_kit::test]
fn a_running_query_is_asked_about_and_shown(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = profile().id;
    let tab = ui.front(cx);
    let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
    tab.update(cx, |t, cx| t.simulate_running(handle, false, cx));
    command(&ui, cx, ShellCommand::NewTab);
    ask(&ui, cx, id);
    ui.look(cx, |w, _| assert_eq!(w.find("close-line-0").value(), Some("The running query stops")));
    ui.click(cx, "close-show-0");
    assert!(is_open(&ui, cx, id), "Show closes nothing");
    assert_eq!(ui.front(cx), tab, "the running tab in front");
    ask(&ui, cx, id);
    ui.click(cx, "close-go");
    assert!(!is_open(&ui, cx, id));
}

/// An agent that said goodbye loses nothing: no question.
#[cfg(unix)]
#[gpui_kit::test]
fn an_agent_that_left_is_not_asked_about(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    cx.update(|cx| {
        jnana::agents::hold_for_test("Claude Code", id, cx);
        jnana::agents::register_name_for_test("RaviBot", cx);
    });
    cx.update(jnana::agents::goodbye_for_test);
    cx.run_until_parked();
    ask(&ui, cx, id);
    assert!(!is_open(&ui, cx, id), "closed at once");
}

/// One that dropped without a goodbye still has its hold, and is not
/// connected: no question.
#[cfg(unix)]
#[gpui_kit::test]
fn an_agent_that_dropped_is_not_asked_about(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    cx.update(|cx| {
        jnana::agents::hold_for_test("Claude Code", id, cx);
        jnana::agents::register_name_for_test("RaviBot", cx);
    });
    cx.update(jnana::agents::leave_for_test);
    cx.run_until_parked();
    assert!(cx.update(|cx| jnana::agents::holder(id, cx)).is_some(), "its hold is still there");
    ask(&ui, cx, id);
    assert!(!is_open(&ui, cx, id), "closed at once");
}

#[cfg(unix)]
#[gpui_kit::test]
fn an_agents_hold_is_asked_about(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    cx.update(|cx| {
        jnana::agents::hold_for_test("Claude Code", id, cx);
        jnana::agents::register_name_for_test("RaviBot", cx);
    });
    cx.run_until_parked();
    ask(&ui, cx, id);
    ui.look(cx, |w, _| assert_eq!(w.find("close-line-0").value(), Some("RaviBot loses the connection")));
    ui.click(cx, "close-go");
    assert!(!is_open(&ui, cx, id));
}

#[gpui_kit::test]
fn nothing_typed_is_lost(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let text = type_two_things(&ui, cx);
    ask(&ui, cx, id);
    assert!(!is_open(&ui, cx, id), "typed text is no stake: no question");
    open(&ui, cx, id);
    typed_is_back(&ui, cx, &text);
    // And again, from the drafts the tabs came back from.
    ask(&ui, cx, id);
    open(&ui, cx, id);
    typed_is_back(&ui, cx, &text);
}

#[gpui_kit::test]
fn nothing_typed_is_lost_with_reopening_off(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    cx.update(|cx| AppPrefs::update(cx, |p| p.reopen_tabs = false));
    let text = type_two_things(&ui, cx);
    ui.open_table(cx, "public", "orders");
    ask(&ui, cx, id);
    // Reopen: everything, as it was left.
    ui.click(cx, "closed-reopen");
    typed_is_back(&ui, cx, &text);
    assert!(ui.tabs(cx).iter().any(|t| t.read_with(cx, |q, _| q.table_target().is_some())), "the table tab too");
    // Opened any other way: what was typed, and no more.
    ask(&ui, cx, id);
    connections_panel(&ui, cx);
    open(&ui, cx, id);
    typed_is_back(&ui, cx, &text);
    assert!(ui.tabs(cx).iter().all(|t| t.read_with(cx, |q, _| q.table_target().is_none())));
    cx.update(|cx| AppPrefs::update(cx, |p| p.reopen_tabs = true));
}

#[gpui_kit::test]
fn a_draft_that_cannot_be_written_keeps_the_connection_open_and_says_so(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let text = type_two_things(&ui, cx);
    // A file where the drafts folder would be.
    let base = config_dir().join(format!("nodrafts-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join("drafts"), "in the way").unwrap();
    ui.act(cx, |_, cx| jnana::restore::drafts::set_root(base.join("drafts"), cx));
    ask(&ui, cx, id);
    assert!(is_open(&ui, cx, id), "still open");
    assert!(texts(&ui, cx).iter().any(|t| t == &text));
    let said = ui.look(cx, |w, _| w.find("save-status").label().map(str::to_string)).unwrap_or_default();
    assert!(said.starts_with(&format!("{PROFILE_NAME} stays open.")), "{said}");
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_file_whose_edits_cannot_be_saved_is_named(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let dir = config_dir().join(format!("unsavable-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("daily.sql");
    std::fs::write(&path, "SELECT 1;").unwrap();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_script(id, &path, window, cx)));
    let tab = ui.front(cx);
    // A folder where the file was: the next save fails.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    ui.type_text(cx, " -- more");
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, cx| t.edits_unsavable(cx)), "the save failed");
    ask(&ui, cx, id);
    let line = ui.look(cx, |w, _| w.find("close-line-0").value().map(str::to_string)).unwrap_or_default();
    assert!(line.starts_with("daily") && line.contains("couldn’t be saved: "), "{line}");
    assert!(line.contains("Its latest edits are lost"), "{line}");
    ui.click(cx, "close-cancel");
    assert!(is_open(&ui, cx, id));
}

#[gpui_kit::test]
fn a_tab_named_after_its_query_keeps_that_name_when_it_comes_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.press(cx, "secondary-t");
    let tab = ui.front(cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.insert_at_cursor("-- jnana: Row ids and names\nSELECT 1;", window, cx)));
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(ui.title(cx, &tab), "Row ids and names");

    ui.press(cx, "secondary-w");
    ui.press(cx, "secondary-shift-t");
    let back = ui.front(cx);
    assert_eq!(ui.title(cx, &back), "Row ids and names", "reopened");

    ask(&ui, cx, id);
    ui.confirm_close(cx);
    open(&ui, cx, id);
    let titles: Vec<String> = ui.tabs(cx).iter().map(|t| ui.title(cx, t)).collect();
    assert!(titles.iter().any(|t| t == "Row ids and names"), "after the connection was closed: {titles:?}");
}

/// A tab nothing names (an Oracle block gets no name, and this one was never
/// typed into, so it has no file) keeps its number.
#[gpui_kit::test]
fn a_tab_with_no_name_and_no_file_keeps_its_number_when_it_comes_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let text = "BEGIN DBMS_SESSION.SLEEP(30); END;";
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_sql_tab(id, text.to_string(), window, cx)));
    cx.run_until_parked();
    let title = |ui: &Ui, cx: &mut TestAppContext| {
        ui.tabs(cx).iter().find(|t| t.read_with(cx, |q, cx| q.sql(cx)) == text).map(|t| ui.title(cx, t)).expect("the tab")
    };
    let before = title(&ui, cx);
    assert!(before.starts_with("Query "), "{before}");

    ask(&ui, cx, id);
    ui.confirm_close(cx);
    open(&ui, cx, id);
    assert_eq!(title(&ui, cx), before);
}

#[gpui_kit::test]
fn a_closed_tab_with_no_name_is_reopened_under_its_number_or_the_next_free_one(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let open_block = |ui: &Ui, cx: &mut TestAppContext| {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_sql_tab(id, "BEGIN NULL; END;".to_string(), window, cx)));
        cx.run_until_parked();
        ui.front(cx)
    };
    let tab = open_block(&ui, cx);
    let before = ui.title(cx, &tab);
    ui.press(cx, "secondary-w");
    ui.press(cx, "secondary-shift-t");
    let back = ui.front(cx);
    assert_eq!(ui.title(cx, &back), before);

    // Another tab has taken the number meanwhile.
    ui.press(cx, "secondary-w");
    let other = open_block(&ui, cx);
    let number: usize = before.strip_prefix("Query ").and_then(|n| n.parse().ok()).expect("a numbered tab");
    ui.act(cx, |_, cx| other.update(cx, |t, cx| t.restore_number(number, cx)));
    ui.press(cx, "secondary-shift-t");
    let back = ui.front(cx);
    let after = ui.title(cx, &back);
    assert_ne!(after, before, "two tabs are never called the same");
    assert!(after.starts_with("Query "), "{after}");
}

#[gpui_kit::test]
fn a_name_given_to_a_tab_with_no_file_comes_back_with_it(cx: &mut TestAppContext) {
    use jnana::scripts::{SaveNewMode, set_save_new_mode};
    let ui = boot(cx);
    let id = profile().id;
    ui.act(cx, |_, cx| set_save_new_mode(SaveNewMode::Ask, cx));
    ui.press(cx, "secondary-t");
    let tab = ui.front(cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.insert_at_cursor("SELECT 1;", window, cx)));
    ui.press(cx, "f2");
    ui.type_text(cx, "My report");
    ui.click(cx, "rename-ok");
    assert_eq!(ui.title(cx, &tab), "My report");

    ui.press(cx, "secondary-w");
    ui.click(cx, "unsaved-dont-save");
    ui.press(cx, "secondary-shift-t");
    let back = ui.front(cx);
    assert_eq!(ui.title(cx, &back), "My report", "reopened");

    ask(&ui, cx, id);
    ui.confirm_close(cx);
    open(&ui, cx, id);
    let titles: Vec<String> = ui.tabs(cx).iter().map(|t| ui.title(cx, t)).collect();
    assert!(titles.iter().any(|t| t == "My report"), "from its draft: {titles:?}");
    ui.act(cx, |_, cx| set_save_new_mode(SaveNewMode::JnanaFolder, cx));
}

#[cfg(unix)]
#[gpui_kit::test]
fn closing_a_tab_whose_save_fails_asks_and_loses_nothing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let dir = config_dir().join(format!("unsavable-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("daily.sql");
    std::fs::write(&path, "SELECT 1;").unwrap();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_script(id, &path, window, cx)));
    let tab = ui.front(cx);
    // A folder where the file was: every save fails.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    ui.type_text(cx, " -- more");
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    let text = tab.read_with(cx, |t, cx| t.sql(cx));

    ui.press(cx, "secondary-w");
    assert!(ui.look(cx, |w, _| shown(w, "close-unsaved")), "it asks");
    ui.click(cx, "close-unsaved-quiet");
    assert_eq!(ui.front(cx), tab, "Cancel keeps the tab");
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), text, "and its text");

    ui.press(cx, "secondary-w");
    ui.click(cx, "close-unsaved-primary");
    assert!(!ui.tabs(cx).contains(&tab), "closed");
    ui.press(cx, "secondary-shift-t");
    let back = ui.front(cx);
    assert_eq!(back.read_with(cx, |t, cx| t.sql(cx)), text, "reopened with what was typed");
}

/// Whether some words drawn now contain `text`.
fn says(ui: &Ui, cx: &mut TestAppContext, text: &str) -> bool {
    ui.look(cx, |w, _| w.find_all_by_role(gpui_kit::Role::Label).iter().any(|e| e.value().is_some_and(|v| v.contains(text))))
}

const CHANGED: &str = "changed on disk; your edits aren’t saved";

/// A script open in a tab with an edit of the tab's own, its file written
/// elsewhere meanwhile; the tab, the file and the tab's text.
fn a_script_changed_on_disk(ui: &Ui, cx: &mut TestAppContext, name: &str) -> (gpui_kit::Entity<jnana_query::QueryTab>, std::path::PathBuf, String) {
    let id = profile().id;
    let dir = config_dir().join(format!("changed-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, "SELECT 1;").unwrap();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_script(id, &path, window, cx)));
    let tab = ui.front(cx);
    ui.type_text(cx, " -- mine");
    cx.update(|cx| tab.update(cx, |t, cx| t.simulate_changed_on_disk("SELECT 2;", cx)));
    cx.run_until_parked();
    let text = tab.read_with(cx, |t, cx| t.sql(cx));
    (tab, path, text)
}

#[gpui_kit::test]
fn a_file_changed_on_disk_is_asked_about_and_keeps_its_text(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let (tab, path, text) = a_script_changed_on_disk(&ui, cx, "daily.sql");
    let disk = |path: &std::path::Path| std::fs::read_to_string(path).unwrap();

    // Closing the tab asks; Cancel keeps it.
    ui.press(cx, "secondary-w");
    assert!(says(&ui, cx, CHANGED), "close asks");
    ui.click(cx, "close-unsaved-quiet");
    assert!(ui.tabs(cx).contains(&tab));
    ui.press(cx, "secondary-w");
    ui.click(cx, "close-unsaved-primary");
    assert!(!ui.tabs(cx).contains(&tab), "closed");

    // It comes back with what was typed, still asking, the file as it was.
    ui.press(cx, "secondary-shift-t");
    let back = ui.front(cx);
    assert_eq!(back.read_with(cx, |t, cx| t.sql(cx)), text);
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    assert!(back.read_with(cx, |t, _| t.changed_on_disk()), "Reload or Keep mine");
    assert_eq!(disk(&path), "SELECT 2;");
}

/// Quitting keeps the text typed over a changed file: it asks nothing, and
/// the tab comes back with it, still asking Reload or Keep mine.
#[gpui_kit::test]
fn quitting_keeps_the_text_of_a_file_changed_on_disk(cx: &mut TestAppContext, next: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.settle_connection(cx);
    let (_tab, path, text) = a_script_changed_on_disk(&ui, cx, "kept.sql");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_quit(window, cx)));
    assert!(!there(&ui, cx, "quit-warning"), "nothing is lost");
    let saved = ui.workspace.read_with(cx, |ws, cx| ws.saved_tabs_of(id, cx)).expect("open");
    assert!(saved.tabs.iter().any(|t| matches!(t, jnana::restore::SavedTab::Draft(_))), "{saved:?}");

    let again = boot_bare(next, false);
    let session = jnana::restore::SavedSession { connections: vec![saved], front: Some(id) };
    again.act(next, |window, cx| again.workspace.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
    next.run_until_parked();
    let back = again
        .tabs(next)
        .into_iter()
        .find(|t| t.read_with(next, |t, _| t.file_path() == Some(path.as_path())))
        .expect("the file's tab");
    assert_eq!(back.read_with(next, |t, cx| t.sql(cx)), text);
    assert!(back.read_with(next, |t, _| t.asks_about_disk()), "Reload or Keep mine");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 2;");
}

/// Closing the connection loses none of it, so it asks nothing; reopened,
/// the file's tab is back with the text, asking Reload or Keep mine.
#[gpui_kit::test]
fn closing_the_connection_keeps_the_text_of_a_file_changed_on_disk(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.settle_connection(cx);
    let (_tab, path, text) = a_script_changed_on_disk(&ui, cx, "closed.sql");
    ask(&ui, cx, id);
    assert!(!is_open(&ui, cx, id), "closed without asking");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 2;", "not written over");

    open(&ui, cx, id);
    let back = ui
        .tabs(cx)
        .into_iter()
        .find(|t| t.read_with(cx, |t, _| t.file_path() == Some(path.as_path())))
        .expect("the file's tab");
    assert_eq!(back.read_with(cx, |t, cx| t.sql(cx)), text);
    assert!(back.read_with(cx, |t, _| t.asks_about_disk()), "Reload or Keep mine");
}

/// [`a_script_changed_on_disk`], with nobody told: the other program wrote
/// while the edit still waited to be saved.
fn a_script_changed_unseen(ui: &Ui, cx: &mut TestAppContext, name: &str) -> (std::path::PathBuf, String) {
    let id = profile().id;
    let dir = config_dir().join(format!("unseen-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, "SELECT 1;").unwrap();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_script(id, &path, window, cx)));
    let tab = ui.front(cx);
    ui.type_text(cx, " -- mine");
    std::fs::write(&path, "SELECT 2;").unwrap();
    let text = tab.read_with(cx, |t, cx| t.sql(cx));
    (path, text)
}

/// The tab of `path`, asking, with `text`; the file left as the other
/// program wrote it.
fn came_back_asking(ui: &Ui, cx: &mut TestAppContext, path: &std::path::Path, text: &str) {
    let back = ui.tabs(cx).into_iter().find(|t| t.read_with(cx, |t, _| t.file_path() == Some(path))).expect("the file's tab");
    assert_eq!(back.read_with(cx, |t, cx| t.sql(cx)), text);
    assert!(back.read_with(cx, |t, _| t.asks_about_disk()), "Reload or Keep mine");
    assert_eq!(std::fs::read_to_string(path).unwrap(), "SELECT 2;", "not written over");
}

/// Quit, Close connection and Close tab find a change nobody reported, and
/// keep the text as they keep a known changed file's.
#[gpui_kit::test]
fn a_change_nobody_reported_keeps_the_text_through_quit(cx: &mut TestAppContext, next: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.settle_connection(cx);
    let (path, text) = a_script_changed_unseen(&ui, cx, "quit.sql");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_quit(window, cx)));
    assert!(!there(&ui, cx, "quit-warning"), "nothing is lost");
    let saved = ui.workspace.read_with(cx, |ws, cx| ws.saved_tabs_of(id, cx)).expect("open");

    let again = boot_bare(next, false);
    let session = jnana::restore::SavedSession { connections: vec![saved], front: Some(id) };
    again.act(next, |window, cx| again.workspace.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
    next.run_until_parked();
    came_back_asking(&again, next, &path, &text);
}

#[gpui_kit::test]
fn a_change_nobody_reported_keeps_the_text_through_closing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.settle_connection(cx);

    let (path, text) = a_script_changed_unseen(&ui, cx, "tab.sql");
    ui.press(cx, "secondary-w");
    assert!(says(&ui, cx, CHANGED), "close asks");
    ui.click(cx, "close-unsaved-primary");
    ui.press(cx, "secondary-shift-t");
    came_back_asking(&ui, cx, &path, &text);

    let (path, text) = a_script_changed_unseen(&ui, cx, "connection.sql");
    ask(&ui, cx, id);
    assert!(!is_open(&ui, cx, id), "closed without asking");
    open(&ui, cx, id);
    came_back_asking(&ui, cx, &path, &text);
}

/// `-- Umsätze für März` as Latin-1 writes it.
const LATIN_1: &[u8] = b"-- Ums\xe4tze f\xfcr M\xe4rz\nselect 1;\n";

/// A script that isn't UTF-8 keeps its bytes through typing and quitting,
/// and what was typed comes back.
#[gpui_kit::test]
fn a_file_that_isnt_utf8_is_never_written(cx: &mut TestAppContext, next: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.settle_connection(cx);
    let dir = config_dir().join(format!("latin-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("umsatz.sql");
    std::fs::write(&path, LATIN_1).unwrap();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_script(id, &path, window, cx)));
    let tab = ui.front(cx);
    assert!(there(&ui, cx, "not-utf8-save-as"), "the bar says so");
    ui.type_text(cx, " -- mine");
    let text = tab.read_with(cx, |t, cx| t.sql(cx));
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(std::fs::read(&path).unwrap(), LATIN_1, "autosave");

    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_quit(window, cx)));
    assert!(!there(&ui, cx, "quit-warning"), "the text is kept");
    assert_eq!(std::fs::read(&path).unwrap(), LATIN_1, "quit");
    let saved = ui.workspace.read_with(cx, |ws, cx| ws.saved_tabs_of(id, cx)).expect("open");

    let again = boot_bare(next, false);
    let session = jnana::restore::SavedSession { connections: vec![saved], front: Some(id) };
    again.act(next, |window, cx| again.workspace.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
    next.run_until_parked();
    let back = again.tabs(next).into_iter().find(|t| t.read_with(next, |t, _| t.file_path() == Some(path.as_path()))).expect("the file's tab");
    assert_eq!(back.read_with(next, |t, cx| t.sql(cx)), text);
    assert!(back.read_with(next, |t, _| t.not_utf8() && !t.asks_about_disk()));
    assert_eq!(std::fs::read(&path).unwrap(), LATIN_1);
}

/// One file open under two connections: what one tab writes reaches the
/// other, and neither writes over the other's unsaved text.
#[gpui_kit::test]
fn one_file_in_two_tabs_never_loses_either_text(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let first = profile().id;
    let second = Uuid::new_v4();
    cx.update(|cx| {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.id = second;
        p.name = "second".into();
        p.database = "shop_two".into();
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    let dir = config_dir().join(format!("twice-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("shared.sql");
    std::fs::write(&path, "SELECT 1;").unwrap();
    let open = |ui: &Ui, cx: &mut TestAppContext, id: Uuid| {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_script(id, &path, window, cx)));
        ui.front(cx)
    };
    let a = open(&ui, cx, first);
    let b = open(&ui, cx, second);
    assert_ne!(a, b);
    let later = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(std::time::Duration::from_secs(2));
        cx.run_until_parked();
    };
    let sql = |cx: &mut TestAppContext, t: &gpui_kit::Entity<jnana_query::QueryTab>| t.read_with(cx, |t, cx| t.sql(cx));

    ui.type_text(cx, " -- from b");
    later(cx);
    assert_eq!(sql(cx, &a), sql(cx, &b), "the other tab takes it");

    // Both with text not yet written: the first saved wins the file, the
    // other keeps its text and asks.
    ui.type_text(cx, " -- b again");
    cx.executor().advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    ui.act(cx, |window, cx| a.update(cx, |t, cx| t.insert_at_cursor("-- a\n", window, cx)));
    let (mine_a, mine_b) = (sql(cx, &a), sql(cx, &b));
    cx.executor().advance_clock(std::time::Duration::from_millis(450));
    cx.run_until_parked();
    later(cx);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), mine_b);
    assert!(a.read_with(cx, |t, _| t.asks_about_disk()));
    assert_eq!(sql(cx, &a), mine_a);
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.delete(second, cx)));
}

/// Text a changed file may not take is drafted while it is typed, so that a
/// crash doesn't lose it.
#[gpui_kit::test]
fn held_text_is_drafted_while_typing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.settle_connection(cx);
    let (tab, path, _) = a_script_changed_on_disk(&ui, cx, "typing.sql");
    ui.type_text(cx, " -- more");
    let text = tab.read_with(cx, |t, cx| t.sql(cx));
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    // Nothing quit or closed: what the session names is what a crash leaves.
    let saved = ui.workspace.read_with(cx, |ws, cx| ws.saved_tabs_of(id, cx)).expect("open");
    let draft = saved.tabs.iter().find_map(|t| match t {
        jnana::restore::SavedTab::Draft(draft) => Some(draft.clone()),
        _ => None,
    });
    assert_eq!(draft.map(|d| std::fs::read_to_string(d).unwrap()), Some(text));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 2;");
}

/// F16, held text: typing without a pause reaches the draft too.
#[gpui_kit::test]
fn f16_unbroken_typing_reaches_the_draft(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.settle_connection(cx);
    let (_, path, _) = a_script_changed_on_disk(&ui, cx, "unbroken.sql");
    for _ in 0..20 {
        ui.type_text(cx, "x");
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
    }
    let saved = ui.workspace.read_with(cx, |ws, cx| ws.saved_tabs_of(id, cx)).expect("open");
    let draft = saved.tabs.iter().find_map(|t| match t {
        jnana::restore::SavedTab::Draft(draft) => Some(draft.clone()),
        _ => None,
    });
    let kept = draft.map(|d| std::fs::read_to_string(d).unwrap()).expect("a draft");
    assert!(kept.contains("xxxxxxxxxx"), "6 s of typing, no pause: {kept:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 2;", "a held file keeps a draft, not a write");
}

/// A file opened by its name and through a link is one file to both tabs.
#[cfg(unix)]
#[gpui_kit::test]
fn two_spellings_of_a_file_are_one(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.settle_connection(cx);
    let dir = config_dir().join(format!("linked-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let (path, link) = (dir.join("real.sql"), dir.join("link.sql"));
    std::fs::write(&path, "SELECT 1;").unwrap();
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let open = |cx: &mut TestAppContext, path: &std::path::Path| {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_script(id, path, window, cx)));
        ui.front(cx)
    };
    let a = open(cx, &path);
    let b = open(cx, &link);
    assert_ne!(a, b);
    ui.type_text(cx, " -- through the link");
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(a.read_with(cx, |t, cx| t.sql(cx)), b.read_with(cx, |t, cx| t.sql(cx)));
}

/// The cursor comes back where it stood, after a quit and a new start.
#[gpui_kit::test]
fn the_cursor_comes_back_where_it_was(cx: &mut TestAppContext, next: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.settle_connection(cx);
    let dir = config_dir().join(format!("place-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("place.sql");
    std::fs::write(&path, "SELECT 1;\nSELECT 2;\nSELECT 3;\n").unwrap();
    // Tests beside this one write the shared places file with their own tabs.
    cx.update(|cx| jnana::keep_places_in_for_test(dir.clone(), cx));
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_script(id, &path, window, cx)));
    let tab = ui.front(cx);
    ui.act(cx, |_, cx| {
        let editor = tab.read(cx).editor().clone();
        editor.update(cx, |editor, cx| editor.set_selected_range(14..14, cx));
    });
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_quit(window, cx)));
    let saved = ui.workspace.read_with(cx, |ws, cx| ws.saved_tabs_of(id, cx)).expect("open");

    let again = boot_bare(next, false);
    next.update(|cx| jnana::keep_places_in_for_test(dir.clone(), cx));
    let session = jnana::restore::SavedSession { connections: vec![saved], front: Some(id) };
    again.act(next, |window, cx| again.workspace.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
    next.run_until_parked();
    let back = again.tabs(next).into_iter().find(|t| t.read_with(next, |t, _| t.file_path() == Some(path.as_path()))).expect("the file's tab");
    assert_eq!(back.read_with(next, |t, cx| t.editor().read(cx).cursor()), 14, "the place was kept and read");
    // A tab closed and reopened comes back at its place too.
    again.press(next, "secondary-w");
    again.press(next, "secondary-shift-t");
    let reopened = again.front(next);
    assert_eq!(reopened.read_with(next, |t, cx| t.editor().read(cx).cursor()), 14);
}

/// A script another program deleted: closing asks and never brings the file
/// back, quitting keeps the text, ⌘S writes it again at its place.
#[gpui_kit::test]
fn a_deleted_file_s_text_is_never_lost_nor_brought_back_unasked(cx: &mut TestAppContext, next: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.settle_connection(cx);
    let dir = config_dir().join(format!("deleted-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let open_deleted = |cx: &mut TestAppContext, name: &str| {
        let path = dir.join(name);
        std::fs::write(&path, "SELECT 1;").unwrap();
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_script(id, &path, window, cx)));
        std::fs::remove_file(&path).unwrap();
        path
    };

    let closed = open_deleted(cx, "closed.sql");
    ui.press(cx, "secondary-w");
    assert!(there(&ui, cx, "unsaved-save"), "closing asks");
    ui.click(cx, "unsaved-dont-save");
    assert!(!closed.exists());

    let saved_again = open_deleted(cx, "saved.sql");
    ui.press(cx, "secondary-s");
    assert_eq!(std::fs::read_to_string(&saved_again).unwrap(), "SELECT 1;");

    let quit = open_deleted(cx, "quit.sql");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_quit(window, cx)));
    assert!(!there(&ui, cx, "quit-warning"), "the text is kept");
    assert!(!quit.exists(), "not brought back");
    let saved = ui.workspace.read_with(cx, |ws, cx| ws.saved_tabs_of(id, cx)).expect("open");
    let again = boot_bare(next, false);
    let session = jnana::restore::SavedSession { connections: vec![saved], front: Some(id) };
    again.act(next, |window, cx| again.workspace.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
    next.run_until_parked();
    assert!(again.tabs(next).iter().any(|t| t.read_with(next, |t, cx| t.file_path().is_none() && t.sql(cx) == "SELECT 1;")), "the text came back");
    assert!(!quit.exists());
}

/// Delete connection says when text typed there goes with it, and only then.
#[gpui_kit::test]
fn deleting_a_connection_says_its_drafts_are_lost(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let id = Uuid::new_v4();
    cx.update(|cx| {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.id = id;
        p.name = "to delete".into();
        p.database = "shop_gone".into();
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    let said = |ui: &Ui, cx: &mut TestAppContext| {
        ui.act(cx, |window, cx| jnana_connections::confirm_delete_connection(id, window, cx));
        let text = ui.look(cx, |w, _| w.find("delete-connection-text").value().map(str::to_string)).unwrap_or_default();
        ui.press(cx, "escape");
        text
    };
    let lost = "Text typed there and not saved to a file is lost.";
    assert!(!said(&ui, cx).contains(lost));
    cx.update(|cx| jnana::restore::drafts::write(id, "SELECT 'typed';", None, cx)).expect("a draft");
    let text = said(&ui, cx);
    assert!(text.contains("settings and saved password") && text.ends_with(lost), "{text}");
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.delete(id, cx)));
}

/// Text typed a moment ago in an open connection, no draft written yet, is
/// said too, and by Delete group as by Delete connection.
#[gpui_kit::test]
fn deleting_says_text_typed_in_an_open_connection_is_lost(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    // Untitled text is in no file.
    cx.update(|cx| jnana_scripts::Scripts::global(cx).update(cx, |s, cx| s.set_save_new_mode(jnana_scripts::SaveNewMode::Ask, cx)));
    let id = Uuid::new_v4();
    cx.update(|cx| {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.id = id;
        p.name = "to delete, open".into();
        p.host = "127.0.0.1".into();
        p.port = 1;
        p.database = "shop_open".into();
        p.group = Some("doomed".into());
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    open(&ui, cx, id);
    let lost = "Text typed there and not saved to a file is lost.";
    let said = |ui: &Ui, cx: &mut TestAppContext, part: &'static str| {
        let text = ui.look(cx, |w, _| w.find(part).value().map(str::to_string)).unwrap_or_default();
        ui.press(cx, "escape");
        text
    };
    let delete = |ui: &Ui, cx: &mut TestAppContext| {
        ui.act(cx, |window, cx| jnana_connections::confirm_delete_connection(id, window, cx));
        said(ui, cx, "delete-connection-text")
    };
    // With "Delete its connections too" ticked, or not.
    let group = |ui: &Ui, cx: &mut TestAppContext, too: bool| {
        ui.act(cx, |window, cx| jnana_connections::groups_ui::confirm_delete_group("doomed".into(), window, cx));
        if too {
            ui.click(cx, "delete-group-connections");
        }
        said(ui, cx, "delete-group-note")
    };
    assert!(!delete(&ui, cx).contains(lost), "a blank tab holds nothing");
    assert!(!group(&ui, cx, true).contains(lost));

    let tab = ui.front(cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.insert_at_cursor("SELECT 'just typed';", window, cx)));
    assert!(delete(&ui, cx).ends_with(lost));
    assert!(!group(&ui, cx, false).contains(lost), "they stay, and the text with them");
    assert!(group(&ui, cx, true).ends_with(lost));
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.delete_by_user(id, cx)));
}

/// "Close tabs to the right" and "Close other tabs" name a changed file in
/// their one question; Cancel closes nothing.
#[gpui_kit::test]
fn closing_several_asks_about_a_changed_file_and_cancel_stops_there(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let first = ui.front(cx);
    let (changed, path, _) = a_script_changed_on_disk(&ui, cx, "nightly.sql");
    ui.press(cx, "secondary-t");
    let last = ui.front(cx);
    command(&ui, cx, ShellCommand::PrevQueryTab);
    command(&ui, cx, ShellCommand::PrevQueryTab);
    assert_eq!(ui.front(cx), first);

    ui.click(cx, ElementId::from(("tab-menu", first.entity_id().as_u64())));
    ui.click_label(cx, "Close tabs to the right");
    // The file is named in the one question, not asked about by itself.
    let line = ui.look(cx, |w, _| w.find("close-line-0").value().map(str::to_string)).unwrap_or_default();
    assert_eq!(line, "Edits not saved: nightly.sql changed on disk");
    ui.click(cx, "close-cancel");
    assert!(ui.tabs(cx).contains(&changed) && ui.tabs(cx).contains(&last), "nothing closed");

    command(&ui, cx, ShellCommand::CloseOtherTabs);
    ui.click(cx, "close-go");
    assert!(!there(&ui, cx, "close-unsaved"), "one answer");
    assert_eq!(ui.tabs(cx), vec![first]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 2;");
}

/// Where closing several would stop something, one question first, as Close
/// connection's; with nothing to stop there is none.
#[gpui_kit::test]
fn closing_several_asks_once_about_what_would_stop(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let first = ui.front(cx);
    ui.press(cx, "secondary-t");
    let running = ui.front(cx);
    let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
    cx.update(|cx| running.update(cx, |t, cx| t.simulate_running(handle, false, cx)));
    ui.press(cx, "secondary-t");

    let title = |ui: &Ui, cx: &mut TestAppContext| ui.look(cx, |w, _| w.find("close-title").value().map(str::to_string));
    command(&ui, cx, ShellCommand::CloseOtherTabs);
    assert_eq!(title(&ui, cx).as_deref(), Some("Close 2 other tabs?"));
    ui.click(cx, "close-cancel");
    assert_eq!(ui.tabs(cx).len(), 3);
    command(&ui, cx, ShellCommand::CloseOtherTabs);
    ui.click(cx, "close-go");
    assert_eq!(ui.tabs(cx).len(), 1);
    assert!(!ui.tabs(cx).contains(&running) && !ui.tabs(cx).contains(&first));

    // Nothing to stop: no question.
    ui.press(cx, "secondary-t");
    command(&ui, cx, ShellCommand::CloseOtherTabs);
    assert!(!there(&ui, cx, "close-title"));
    assert_eq!(ui.tabs(cx).len(), 1);
}

/// A statement that starts while the question is up is asked about before
/// anything closes.
#[gpui_kit::test]
fn a_statement_started_during_the_question_is_asked_about_too(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let run = |ui: &Ui, cx: &mut TestAppContext, tab: &gpui_kit::Entity<jnana_query::QueryTab>| {
        let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        cx.update(|cx| tab.update(cx, |t, cx| t.simulate_running(handle, false, cx)));
        cx.run_until_parked();
        ui.look(cx, |_, _| ());
    };
    let first = ui.front(cx);
    ui.press(cx, "secondary-t");
    let running = ui.front(cx);
    run(&ui, cx, &running);
    ui.press(cx, "secondary-t");
    command(&ui, cx, ShellCommand::CloseOtherTabs);
    assert!(there(&ui, cx, "close-title"));
    run(&ui, cx, &first);
    ui.click(cx, "close-go");
    assert!(there(&ui, cx, "close-title"), "asked again");
    assert_eq!(ui.tabs(cx).len(), 3, "nothing closed yet");
    ui.click(cx, "close-go");
    assert_eq!(ui.tabs(cx).len(), 1);
}

/// Save all leaves a file changed on disk alone and says which; ⌘S asks
/// before the tab's text takes its place, and the bar's Keep mine does not.
#[gpui_kit::test]
fn saving_over_a_changed_file_asks_first(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let (tab, path, _) = a_script_changed_on_disk(&ui, cx, "orders.sql");
    let disk = |path: &std::path::Path| std::fs::read_to_string(path).unwrap();
    let said = |ui: &Ui, cx: &mut TestAppContext| ui.look(cx, |w, _| w.find("save-status").label().map(str::to_string)).unwrap_or_default();

    command(&ui, cx, ShellCommand::SaveAll);
    assert_eq!(said(&ui, cx), "orders.sql changed on disk: not saved");
    assert_eq!(disk(&path), "SELECT 2;");

    assert!(!there(&ui, cx, "status-saved"), "its file hasn't the tab's text");

    // The output maximized: the bar is out of sight, and comes back with
    // the question. Cancel writes nothing and gives the editor the keys.
    command(&ui, cx, ShellCommand::MaximizeOutput);
    assert!(!there(&ui, cx, "disk-keep"));
    command(&ui, cx, ShellCommand::SaveScript);
    assert!(there(&ui, cx, "replace-title"));
    assert!(there(&ui, cx, "disk-keep"), "the editor came back with it");
    ui.click(cx, "cancel");
    assert_eq!(disk(&path), "SELECT 2;", "not written");
    assert!(there(&ui, cx, "disk-keep"));
    ui.type_text(cx, " kept");
    assert!(tab.read_with(cx, |t, cx| t.sql(cx)).contains("kept"), "the keys are the editor's");

    // The file changes while the question stands, and no watcher says so:
    // it is read before writing, and asked about.
    command(&ui, cx, ShellCommand::SaveScript);
    std::fs::write(&path, "SELECT 3;").unwrap();
    ui.click(cx, "ok");
    assert_eq!(disk(&path), "SELECT 3;", "the answer was about another version");
    ui.click(cx, "ok");
    assert!(disk(&path).contains("mine"), "Replace");
    assert!(!there(&ui, cx, "disk-keep"));
    assert!(!there(&ui, cx, "save-status"), "Save all's \"not saved\" is no longer true");

    // The bar's own button is the answer.
    cx.update(|cx| tab.update(cx, |t, cx| t.simulate_changed_on_disk("SELECT 4;", cx)));
    cx.run_until_parked();
    std::fs::write(&path, "SELECT 5;").unwrap();
    ui.click(cx, "disk-keep");
    assert_eq!(disk(&path), "SELECT 5;", "a version the bar wasn't about is left");
    assert!(there(&ui, cx, "disk-keep"));
    ui.click(cx, "disk-keep");
    assert!(!there(&ui, cx, "replace-title"));
    assert!(disk(&path).contains("mine"), "Keep mine");
}

/// An agent's run that is going on when the user closes the connection ends
/// saying so, and never as done.
#[cfg(unix)]
#[gpui_kit::test]
fn an_agents_running_call_is_told_the_connection_closed(cx: &mut TestAppContext) {
    use std::cell::RefCell;
    use std::rc::Rc;

    let ui = boot(cx);
    let id = profile().id;
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    cx.update(|cx| jnana::agents::hold_for_test("Claude Code", id, cx));
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    cx.update(|cx| jnana::agents::give_terminal_for_test(&terminal, cx));
    // Its runs never finish.
    ui.act(cx, |_, cx| terminal.update(cx, |t, _| t.simulate(Rc::new(|_| None))));

    let (window, workspace) = (ui.window, ui.workspace.clone());
    let args = serde_json::json!({ "sql": "select 1;", "reason": "Check", "connection": PROFILE_NAME });
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "run", args, cx));
    let done: Rc<RefCell<Option<serde_json::Value>>> = Rc::default();
    let out = done.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            let answer = task.await.unwrap_or_else(|refused| refused);
            *out.borrow_mut() = Some(answer);
        })
        .detach()
    });
    let pump = |ui: &Ui, cx: &mut TestAppContext, until: &dyn Fn(&mut TestAppContext) -> bool| {
        for _ in 0..600 {
            if until(cx) {
                return;
            }
            cx.executor().advance_clock(std::time::Duration::from_millis(50));
            cx.run_until_parked();
            ui.look(cx, |_, _| ());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the call didn't get there");
    };
    pump(&ui, cx, &|cx| terminal.read_with(cx, |t, _| t.is_running()));
    // A second thing running, so the question names each: the agent's
    // terminal as its tab does.
    command(&ui, cx, ShellCommand::NewTab);
    let tab = ui.front(cx);
    let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
    tab.update(cx, |t, cx| t.simulate_running(handle, false, cx));
    ask(&ui, cx, id);
    let lines = lines(&ui, cx);
    assert!(lines.iter().any(|l| l.starts_with("The query running in ") && l.ends_with(" \u{00B7} Terminal 1 stops")), "{lines:?}");
    ui.click(cx, "close-go");
    pump(&ui, cx, &|_| done.borrow().is_some());
    let answer = done.borrow_mut().take().expect("answered");
    let said = answer["message"].as_str().unwrap_or_default();
    assert!(said.starts_with("The user closed the connection"), "{answer}");
    // Every part of the answer agrees: ended, outcome unknown, not done.
    assert_eq!(answer["status"], "failed", "{answer}");
    assert_eq!(answer["running"], false, "{answer}");
    assert!(answer.get("next").is_none(), "{answer}");
    for block in answer["blocks"].as_array().expect("its block") {
        assert_eq!(block["status"], "unknown", "{answer}");
        assert!(block.get("next").is_none(), "{answer}");
    }
}

/// The question's lines, in order.
fn lines(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    ui.look(cx, |w, _| {
        (0..8)
            .map_while(|i| w.try_find(ElementId::Name(format!("close-line-{i}").into())).and_then(|e| e.value().map(str::to_string)))
            .collect()
    })
}

/// An agent's write waiting at its card when the connection goes is answered
/// at once: not run, and why. `end`: End session in place of Close.
#[cfg(unix)]
fn a_waiting_write_is_answered(cx: &mut TestAppContext, end: bool) {
    use std::cell::RefCell;
    use std::rc::Rc;

    let ui = boot(cx);
    let id = profile().id;
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    cx.update(|cx| jnana::agents::hold_for_test("Claude Code", id, cx));
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    cx.update(|cx| jnana::agents::give_terminal_for_test(&terminal, cx));
    let asking = jnana_db::AgentSession { name: "Claude Code".into(), read_only: false, ask_writes: true };
    cx.update(|cx| terminal.update(cx, |t, cx| t.set_agent(asking, cx)));
    ui.act(cx, |_, cx| terminal.update(cx, |t, _| t.simulate(Rc::new(|_| None))));

    let (window, workspace) = (ui.window, ui.workspace.clone());
    let args = serde_json::json!({ "sql": "update accounts set status = 'x';", "reason": "Freeze", "connection": PROFILE_NAME });
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "run", args, cx));
    let done: Rc<RefCell<Option<serde_json::Value>>> = Rc::default();
    let out = done.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            let answer = task.await.unwrap_or_else(|refused| refused);
            *out.borrow_mut() = Some(answer);
        })
        .detach()
    });
    let pump = |ui: &Ui, cx: &mut TestAppContext, until: &dyn Fn(&mut TestAppContext) -> bool| {
        for _ in 0..600 {
            if until(cx) {
                return;
            }
            cx.executor().advance_clock(std::time::Duration::from_millis(50));
            cx.run_until_parked();
            ui.look(cx, |_, _| ());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the call didn't get there");
    };
    pump(&ui, cx, &|cx| terminal.read_with(cx, |t, _| t.awaits_approval()));
    let why = if end {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_disconnect(id, window, cx)));
        "the user ended the connection's session"
    } else {
        ask(&ui, cx, id);
        let lines = lines(&ui, cx);
        assert!(lines.iter().any(|l| l.ends_with("statement waiting for your answer won\u{2019}t run")), "{lines:?}");
        ui.click(cx, "close-go");
        "the user closed the connection"
    };
    pump(&ui, cx, &|_| done.borrow().is_some());
    let answer = done.borrow_mut().take().expect("answered");
    assert_eq!(answer["status"], "not_run", "{answer}");
    assert!(answer["message"].as_str().unwrap_or_default().contains(why), "{answer}");
    assert!(!terminal.read_with(cx, |t, _| t.awaits_approval()), "no card waits");
}

#[cfg(unix)]
#[gpui_kit::test]
fn closing_answers_a_write_waiting_at_its_card(cx: &mut TestAppContext) {
    a_waiting_write_is_answered(cx, false);
}

#[cfg(unix)]
#[gpui_kit::test]
fn ending_the_session_answers_a_write_waiting_at_its_card(cx: &mut TestAppContext) {
    a_waiting_write_is_answered(cx, true);
}

#[gpui_kit::test]
fn the_closed_note_is_read(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ask(&ui, cx, id);
    let said = format!("Closed {PROFILE_NAME}");
    let read = ui.look(cx, |w, _| w.find_all_by_role(gpui_kit::Role::Label).iter().any(|e| e.value() == Some(said.as_str())));
    assert!(read, "the note is in the accessibility tree");
}
