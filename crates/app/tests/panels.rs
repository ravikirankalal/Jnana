//! Which side panels follow the user and an agent from tab to tab, and the
//! tabs Jnana brings back for an agent's call: a terminal for `run`, a
//! closed file or table. Through clicks, keys and the tools; no database.
//!
//! Run: `cargo test -p jnana --test app panels::`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use crate::common::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, Task, TestAppContext};
use jnana::agent_steps::AgentSteps;
use jnana::workspace::{ShellCommand, SidebarView};
use jnana_connections::{ConnectionRegistry, ProfileStore};
use jnana_db::{ConnectionProfile, Engine, Gated, Outcome, StatementKind, StatementResult};
use jnana_query::QueryTab;
use jnana_terminal::TerminalTab;
use serde_json::{Value, json};

const AGENT: &str = "Claude Code";

/// The sidebar's view, whether it shows, and whether Table details does.
fn panels(ui: &Ui, cx: &mut TestAppContext) -> (SidebarView, bool, bool) {
    ui.workspace.read_with(cx, |ws, cx| (ws.shown_sidebar_view(cx), ws.is_sidebar_visible(), ws.is_inspector_visible()))
}

/// Long enough after a key for the user to count as not typing.
fn pause(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
}

fn command(ui: &Ui, cx: &mut TestAppContext, command: ShellCommand) {
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.run_command(command, window, cx)));
}

/// The test agent, registered, on the fixture's connection.
fn agent(ui: &Ui, cx: &mut TestAppContext) {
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

fn pump(ui: &Ui, cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    for _ in 0..800 {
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

fn wait_for(ui: &Ui, cx: &mut TestAppContext, task: Task<Result<Value, Value>>) -> Value {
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

fn answer(ui: &Ui, cx: &mut TestAppContext, tool: &str, args: Value) -> Value {
    let task = call(ui, cx, tool, args);
    wait_for(ui, cx, task)
}

/// public.orders in a table tab with its rows loaded, as a server would
/// answer its first query (no database here, so a table tool would wait for
/// rows that never come).
fn open_loaded_table(ui: &Ui, cx: &mut TestAppContext) -> Entity<QueryTab> {
    const COLUMNS: &[(&str, &str)] = &[("id", "int4")];
    const DATA: &[&[Option<&str>]] = &[&[Some("1")]];
    let workspace = ui.workspace.clone();
    let id = profile().id;
    ui.act(cx, move |window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.handle_intent(&jnana_ui::intent::Intent::OpenTable { connection: id, schema: "public".into(), name: "orders".into() }, window, cx);
        });
        // Before the tab's first query is sent.
        let tab = workspace.read(cx).front_query().expect("the table tab");
        tab.update(cx, |t, _| t.simulate(Rc::new(|script: &str, _, _| Some(Gated::Ran(rows(0, script, COLUMNS, DATA, false))))));
    });
    let tab = ui.front(cx);
    let loaded = tab.clone();
    ui.act(cx, |window, cx| {
        loaded.update(cx, |t, cx| t.replay_table_run(Engine::Postgres, rows(0, "SELECT * FROM public.orders", COLUMNS, DATA, false), window, cx));
    });
    tab
}

/// Gives the terminal a call opens a stand-in session once it is there: the
/// link reads open, and each statement answers at once.
fn stand_in_terminal(ui: &Ui, cx: &mut TestAppContext) -> Entity<TerminalTab> {
    let first = |cx: &mut TestAppContext| ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs().first().cloned());
    pump(ui, cx, |cx| first(cx).is_some());
    let tab = first(cx).expect("the terminal");
    ui.act(cx, |_, cx| {
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(|sql: &str| {
                Some(Gated::Ran(StatementResult {
                    sql: sql.to_string(),
                    outcome: Outcome::Affected(0),
                    elapsed: Duration::from_millis(1),
                    error_kind: None,
                    note: None,
                    kind: StatementKind::Read,
                    warnings: 0,
                    sent: None,
                }))
            }));
            t.force_link_state_for_test(Some(jnana_terminal::LinkState::Open));
        })
    });
    tab
}

fn open_file(ui: &Ui, cx: &mut TestAppContext, path: &str) -> Value {
    answer(ui, cx, "open_file", json!({ "path": path, "text": "select 1;", "connection": PROFILE_NAME, "reason": "Count" }))
}

fn file_names(ui: &Ui, cx: &mut TestAppContext) -> Vec<String> {
    ui.tabs(cx).iter().filter_map(|t| t.read_with(cx, |t, _| t.file_path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()))).collect()
}

#[gpui_kit::test]
fn a_first_start_opens_on_connections(cx: &mut TestAppContext) {
    let ui = boot_bare(cx, true);
    assert_eq!(panels(&ui, cx), (SidebarView::Connections, true, false));
}

/// A second saved connection, `name`.
fn add_profile(cx: &mut TestAppContext, name: &str) -> uuid::Uuid {
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = name.into();
    p.host = "127.0.0.1".into();
    p.port = 1;
    let id = p.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    id
}

fn remove_profile(cx: &mut TestAppContext, id: uuid::Uuid) {
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.delete(id, cx)));
}

fn open(ui: &Ui, cx: &mut TestAppContext, id: uuid::Uuid) {
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
}

fn close(ui: &Ui, cx: &mut TestAppContext, id: uuid::Uuid) {
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_fresh_connection_opens_on_an_empty_tab_beside_database(cx: &mut TestAppContext) {
    let ui = boot_bare(cx, true);
    command(&ui, cx, ShellCommand::ToggleSidebar);
    open(&ui, cx, profile().id);
    assert_eq!(panels(&ui, cx), (SidebarView::Database, true, false));
    let first = ui.front(cx);
    assert_eq!(first.read_with(cx, |t, cx| t.sql(cx)), "");
    // Acting in it turns to Scripts.
    ui.type_text(cx, "select 1");
    assert_eq!(panels(&ui, cx).0, SidebarView::Scripts);
}

#[gpui_kit::test]
fn a_connection_comes_back_as_it_was_closed(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.open_table(cx, "public", "orders");
    command(&ui, cx, ShellCommand::ShowScriptsView);
    command(&ui, cx, ShellCommand::ToggleDetails);
    assert_eq!(panels(&ui, cx), (SidebarView::Scripts, true, false));
    close(&ui, cx, id);
    open(&ui, cx, id);
    assert!(ui.front(cx).read_with(cx, |t, _| t.is_table_tab()), "its front tab");
    assert_eq!(panels(&ui, cx), (SidebarView::Scripts, true, false));
    // It is the user's own choice there: a click in the tab changes nothing.
    ui.click(cx, "table-query-bar-sql");
    assert_eq!(panels(&ui, cx), (SidebarView::Scripts, true, false));
}

#[gpui_kit::test]
fn a_fresh_tab_waits_for_the_user_through_a_switch(cx: &mut TestAppContext) {
    let ui = boot_bare(cx, true);
    let second = add_profile(cx, "panels-switch");
    open(&ui, cx, profile().id);
    open(&ui, cx, second);
    open(&ui, cx, profile().id);
    assert_eq!(panels(&ui, cx).0, SidebarView::Database);
    ui.type_text(cx, "select 1");
    assert_eq!(panels(&ui, cx).0, SidebarView::Scripts);
    remove_profile(cx, second);
}

#[gpui_kit::test]
fn the_connections_panel_is_no_connections_view(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let first = profile().id;
    ui.open_table(cx, "public", "orders");
    command(&ui, cx, ShellCommand::ShowScriptsView);
    let second = add_profile(cx, "panels-picked");
    let show_connections = |ui: &Ui, cx: &mut TestAppContext| ui.act(cx, |window, cx| window.dispatch_action(Box::new(jnana_ui::actions::ShowConnectionsView), cx));
    // Picked from the Connections panel: a fresh one shows Database.
    show_connections(&ui, cx);
    open(&ui, cx, second);
    assert_eq!(panels(&ui, cx).0, SidebarView::Database);
    // Back the same way: the first one's own view, not Connections.
    show_connections(&ui, cx);
    open(&ui, cx, first);
    assert_eq!(panels(&ui, cx).0, SidebarView::Scripts);
    remove_profile(cx, second);
}

#[gpui_kit::test]
fn a_blank_tab_keeps_its_panels_and_reopening_off_opens_as_fresh(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    command(&ui, cx, ShellCommand::ShowScriptsView);
    command(&ui, cx, ShellCommand::ToggleSidebar);
    close(&ui, cx, id);
    open(&ui, cx, id);
    assert_eq!(panels(&ui, cx), (SidebarView::Scripts, false, false), "a blank tab keeps its panels");

    ui.open_table(cx, "public", "orders");
    command(&ui, cx, ShellCommand::ShowScriptsView);
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.reopen_tabs = false));
    close(&ui, cx, id);
    open(&ui, cx, id);
    assert_eq!(panels(&ui, cx).0, SidebarView::Database, "reopening is off");
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.reopen_tabs = true));
}

#[gpui_kit::test]
fn each_open_connection_keeps_its_own_panels(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let first = profile().id;
    ui.open_table(cx, "public", "orders");
    let second = add_profile(cx, "panels-other");
    open(&ui, cx, second);
    assert_eq!(panels(&ui, cx).0, SidebarView::Database, "a fresh one");
    command(&ui, cx, ShellCommand::ShowScriptsView);
    command(&ui, cx, ShellCommand::ToggleDetails);
    let left = panels(&ui, cx);
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.switch_connection(first, window, cx)));
    assert_eq!(panels(&ui, cx), (SidebarView::Database, true, true));
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.switch_connection(second, window, cx)));
    assert_eq!(panels(&ui, cx), left);
    remove_profile(cx, second);
}

#[gpui_kit::test]
fn the_agent_page_the_user_chose_comes_back_without_an_agent(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.open_table(cx, "public", "orders");
    command(&ui, cx, ShellCommand::ShowAgentActivity);
    assert_eq!(panels(&ui, cx).0, SidebarView::Agent);
    close(&ui, cx, id);
    open(&ui, cx, id);
    assert_eq!(panels(&ui, cx).0, SidebarView::Agent);
}

/// A blank tab isn't saved; the panel beside it still comes back.
#[gpui_kit::test]
fn a_connection_with_only_a_blank_tab_keeps_its_panel(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    command(&ui, cx, ShellCommand::ShowScriptsView);
    close(&ui, cx, id);
    open(&ui, cx, id);
    assert_eq!(panels(&ui, cx).0, SidebarView::Scripts);
}

#[gpui_kit::test]
fn an_agent_opening_a_connection_shows_its_tab_and_the_agent_page(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent(&ui, cx);
    let second = add_profile(cx, "panels-agents");
    answer(&ui, cx, "open_file", json!({ "path": "panels-there.sql", "text": "select 1;", "connection": "panels-agents", "reason": "Look" }));
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()), Some(second));
    assert_eq!(panels(&ui, cx).0, SidebarView::Agent);
    remove_profile(cx, second);
}

#[gpui_kit::test]
fn the_panels_follow_the_users_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    assert_eq!(panels(&ui, cx), (SidebarView::Database, true, true), "a table tab: Database and Table details");
    ui.press(cx, "secondary-t");
    assert_eq!(panels(&ui, cx), (SidebarView::Scripts, true, true), "a query tab: Scripts, Table details as it was");
    command(&ui, cx, ShellCommand::NewTerminal);
    assert_eq!(panels(&ui, cx), (SidebarView::Scripts, true, true), "a terminal tab: both stay");
}

#[gpui_kit::test]
fn a_panel_the_user_hid_stays_until_the_tab_changes(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    command(&ui, cx, ShellCommand::ToggleSidebar);
    command(&ui, cx, ShellCommand::ToggleDetails);
    ui.click(cx, "table-query-bar-sql");
    let (_, sidebar, details) = panels(&ui, cx);
    assert!(!sidebar && !details, "the same tab: hidden stays hidden");
    ui.open_table(cx, "public", "customers");
    assert_eq!(panels(&ui, cx), (SidebarView::Database, true, true));
}

/// Phase 38: an agent's background tab leaves the chosen table; a tab it
/// brings to the front is another tab, and the panel is about that one.
#[gpui_kit::test]
fn an_agents_background_tab_leaves_the_chosen_table(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    ui.press(cx, "secondary-t");
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| {
        let chosen = jnana_ui::intent::Intent::ShowDetails { connection: profile().id, schema: "public".into(), name: "customers".into() };
        ws.update(cx, |ws, cx| ws.handle_intent(&chosen, window, cx));
    });
    agent(&ui, cx);
    let mine = ui.front(cx);
    ui.type_text(cx, "select 2");
    open_file(&ui, cx, "details-agent.sql");
    assert_eq!(ui.front(cx), mine, "typing: the agent's tab stays behind");
    let about = |cx: &mut TestAppContext| (ui.inspected(cx).map(|(_, name)| name), ui.workspace.read_with(cx, |ws, _| ws.details_kept()));
    assert_eq!(about(cx), (Some("customers".to_string()), true));
    pause(cx);
    answer(&ui, cx, "read_file", json!({ "file": "details-agent.sql" }));
    assert_ne!(ui.front(cx), mine);
    assert_eq!(about(cx), (Some("orders".to_string()), false), "another tab in front");
}

/// A file changed on disk under the tab's text: whatever would write, run,
/// edit, move or delete it is refused with the reason; the file and the
/// tab's text stay as they are, and reading still works.
#[gpui_kit::test]
fn an_agent_leaves_a_file_changed_on_disk_to_the_user(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent(&ui, cx);
    open_file(&ui, cx, "disk-agent.sql");
    let tab = ui.front(cx);
    cx.update(|cx| tab.update(cx, |t, cx| t.simulate_changed_on_disk("select 2;", cx)));
    cx.run_until_parked();
    let path = tab.read_with(cx, |t, _| t.file_path().expect("a file").to_path_buf());
    let text = tab.read_with(cx, |t, cx| t.sql(cx));
    let file = "disk-agent.sql";
    let calls = [
        ("save_file", json!({ "file": file, "reason": "Keep it" })),
        ("run_file", json!({ "file": file, "reason": "Keep it" })),
        ("edit_file", json!({ "file": file, "reason": "Keep it", "start_line": 1, "text": "select 3;" })),
        ("rename_file", json!({ "file": file, "reason": "Keep it", "new_name": "other" })),
        ("move_file", json!({ "file": file, "reason": "Keep it", "folder": "sub" })),
        ("delete_file", json!({ "file": file, "reason": "Keep it" })),
    ];
    for (tool, args) in calls {
        let out = answer(&ui, cx, tool, args);
        assert_eq!(out["code"], "unsaved_changes", "{tool}: {out}");
        assert!(out.to_string().contains("changed on disk") && out.to_string().contains("read_file"), "{tool}: {out}");
        assert_eq!(std::fs::read_to_string(&path).expect("the file"), "select 2;", "{tool}");
        assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), text, "{tool}");
    }
    let read = answer(&ui, cx, "read_file", json!({ "file": "disk-agent.sql" }));
    assert!(read.to_string().contains("select 1;") && !read.to_string().contains("select 2;"), "the tab's text: {read}");
}

/// F49 (#280): the file is gone, and an agent's edit is refused as its save
/// is; the file stays gone and the tab's text as it was.
#[gpui_kit::test]
fn f49_an_agent_does_not_edit_a_deleted_file(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent(&ui, cx);
    open_file(&ui, cx, "gone-agent.sql");
    let tab = ui.front(cx);
    let path = tab.read_with(cx, |t, _| t.file_path().expect("a file").to_path_buf());
    let text = tab.read_with(cx, |t, cx| t.sql(cx));
    std::fs::remove_file(&path).expect("deleted");
    let calls = [
        ("edit_file", "nothing was edited", json!({ "file": "gone-agent.sql", "reason": "Keep it", "start_line": 1, "text": "select 3;" })),
        ("save_file", "nothing was saved", json!({ "file": "gone-agent.sql", "reason": "Keep it" })),
    ];
    for (tool, what, args) in calls {
        let out = answer(&ui, cx, tool, args);
        assert_eq!(out["code"], "unsaved_changes", "{tool}: {out}");
        assert!(out.to_string().contains("deleted or moved") && out.to_string().contains(what), "{tool}: {out}");
        assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), text, "{tool}");
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert!(!path.exists(), "{tool}: not brought back");
    }
}

/// F55: the text changes while an agent's edit shows its lines: nothing is
/// edited, and the agent is told to read again.
#[gpui_kit::test]
fn f55_an_agents_edit_in_the_moment_of_a_change_edits_nothing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent(&ui, cx);
    open_file(&ui, cx, "moved-agent.sql");
    let tab = ui.front(cx);
    let task = call(&ui, cx, "edit_file", json!({ "file": "moved-agent.sql", "reason": "Keep it", "start_line": 1, "text": "select 3;" }));
    // The lines are shown for a moment (test time stands still here).
    cx.run_until_parked();
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.insert_at_cursor("-- meanwhile\n", window, cx)));
    let text = tab.read_with(cx, |t, cx| t.sql(cx));
    let out = wait_for(&ui, cx, task);
    assert_eq!(out["code"], "unsaved_changes", "{out}");
    assert!(out.to_string().contains("nothing was edited") && out.to_string().contains("read_file"), "{out}");
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), text);
}

/// A script that isn't UTF-8: an agent reads it, and neither edits nor saves
/// over its bytes.
#[gpui_kit::test]
fn an_agent_never_writes_a_file_that_isnt_utf8(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent(&ui, cx);
    let latin: &[u8] = b"-- Ums\xe4tze\nselect 1;\n";
    let folder = cx.update(|cx| jnana::scripts::jnana_folder(profile().id, cx));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("latin-agent.sql");
    std::fs::write(&path, latin).unwrap();
    open_file(&ui, cx, "latin-agent.sql");
    let file = "latin-agent.sql";
    let edit = answer(&ui, cx, "edit_file", json!({ "file": file, "reason": "Keep it", "start_line": 2, "text": "select 3;" }));
    assert_eq!(edit["code"], "unsaved_changes", "{edit}");
    assert!(edit.to_string().contains("UTF-8"), "{edit}");
    let save = answer(&ui, cx, "save_file", json!({ "file": file, "reason": "Keep it" }));
    assert!(save.to_string().contains("nothing was written"), "never \"saved\": {save}");
    assert_eq!(std::fs::read(&path).unwrap(), latin);
    // A statement with letters that couldn't be read is not sent.
    let path = folder.join("latin-run.sql");
    std::fs::write(&path, b"select 'M\xfcller';\n").unwrap();
    open_file(&ui, cx, "latin-run.sql");
    let run = answer(&ui, cx, "run_file", json!({ "file": "latin-run.sql", "reason": "Find them" }));
    assert!(run.to_string().contains("Nothing was sent"), "{run}");
}

#[gpui_kit::test]
fn connections_chosen_by_hand_stays_while_on_the_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.open_table(cx, "public", "orders");
    ui.act(cx, |window, cx| window.dispatch_action(Box::new(jnana_ui::actions::ShowConnectionsView), cx));
    ui.click(cx, "table-query-bar-sql");
    assert_eq!(panels(&ui, cx).0, SidebarView::Connections);
}

#[gpui_kit::test]
fn an_agents_step_shows_the_agent_page_and_the_user_takes_the_panels_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent(&ui, cx);
    let table = open_loaded_table(&ui, cx);
    ui.press(cx, "secondary-t");
    pause(cx);
    // A table tab: the Agent page, Table details as it was.
    answer(&ui, cx, "table_read", json!({ "file": table.entity_id().as_u64() }));
    assert_eq!(ui.front(cx), table);
    assert_eq!(panels(&ui, cx), (SidebarView::Agent, true, true));
    // The user acts there.
    ui.click(cx, "table-query-bar-sql");
    assert_eq!(panels(&ui, cx), (SidebarView::Database, true, true));
    // A query tab.
    open_file(&ui, cx, "panels-agent.sql");
    assert_eq!(panels(&ui, cx).0, SidebarView::Agent);
    command(&ui, cx, ShellCommand::RunStatement);
    assert_eq!(panels(&ui, cx).0, SidebarView::Scripts, "the user ran there");
    // The agent starts there again, and the user hides the panel: its next
    // step on the same tab leaves it hidden.
    pause(cx);
    answer(&ui, cx, "read_file", json!({ "file": "panels-agent.sql" }));
    assert_eq!(panels(&ui, cx).0, SidebarView::Agent);
    command(&ui, cx, ShellCommand::ToggleSidebar);
    answer(&ui, cx, "read_file", json!({ "file": "panels-agent.sql" }));
    assert!(!panels(&ui, cx).1, "the user's hidden sidebar is kept");
    // Another tab: it opens again.
    open_file(&ui, cx, "panels-agent-2.sql");
    assert_eq!(panels(&ui, cx).0, SidebarView::Agent);
    assert!(panels(&ui, cx).1);
}

#[gpui_kit::test]
fn nothing_an_agent_does_moves_the_view_or_a_panel_while_the_user_types(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent(&ui, cx);
    let mine = ui.front(cx);
    ui.type_text(cx, "select 2");
    open_file(&ui, cx, "panels-typing.sql");
    assert_eq!(ui.front(cx), mine);
    assert_eq!(panels(&ui, cx), (SidebarView::Database, true, false));
    // It catches up on the agent's next step after a pause.
    pause(cx);
    answer(&ui, cx, "read_file", json!({ "file": "panels-typing.sql" }));
    assert_ne!(ui.front(cx), mine);
    assert_eq!(panels(&ui, cx).0, SidebarView::Agent);
}

#[gpui_kit::test]
fn run_with_no_terminal_opens_one_on_the_only_connection_and_says_so(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent(&ui, cx);
    let run = call(&ui, cx, "run", json!({ "sql": "select 1;", "reason": "Count", "preview_ms": 0 }));
    stand_in_terminal(&ui, cx);
    let out = wait_for(&ui, cx, run);
    assert!(out["opened_terminal"].is_object(), "{out}");
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs().len()), 1, "{out}");
    assert_eq!(panels(&ui, cx).0, SidebarView::Agent);
    // The same terminal again.
    let out = answer(&ui, cx, "run", json!({ "sql": "select 2;", "reason": "Count", "preview_ms": 0 }));
    assert!(out.get("opened_terminal").is_none(), "{out}");
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs().len()), 1, "{out}");
}

#[gpui_kit::test]
fn run_with_no_terminal_and_two_connections_asks_which(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent(&ui, cx);
    let id = add_profile(cx, "panels-second");
    // A file on each: the session works on both.
    open_file(&ui, cx, "panels-one.sql");
    answer(&ui, cx, "open_file", json!({ "path": "panels-two.sql", "text": "select 1;", "connection": "panels-second", "reason": "Count" }));
    let out = answer(&ui, cx, "run", json!({ "sql": "select 1;", "reason": "Count" }));
    let message = out["message"].as_str().unwrap_or_default();
    assert!(message.contains(PROFILE_NAME) && message.contains("panels-second") && message.contains("Nothing was run"), "{out}");
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.terminal_tabs().len()), 0, "{out}");
    // Named, it opens there.
    let out = answer(&ui, cx, "run", json!({ "sql": "select 1;", "reason": "Count", "connection": "panels-second", "preview_ms": 0 }));
    assert_eq!(out["opened_terminal"]["connection"], "panels-second", "{out}");
    remove_profile(cx, id);
}

/// A write with no terminal open: the terminal opens and its card waits
/// there.
#[gpui_kit::test]
fn a_write_with_no_terminal_waits_on_its_card_in_the_one_opened(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent(&ui, cx);
    let run = call(&ui, cx, "run", json!({ "sql": "delete from t where id = 1;", "reason": "Tidy", "preview_ms": 0 }));
    let tab = stand_in_terminal(&ui, cx);
    pump(&ui, cx, |cx| tab.read_with(cx, |t, _| t.awaits_approval()));
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.answer_approval(false, cx)));
    let out = wait_for(&ui, cx, run);
    assert_eq!(out["status"], "declined", "{out}");
    assert!(out["opened_terminal"].is_object(), "{out}");
}

/// A ROLLBACK the user denied on its card never reads, in Activity, as one
/// that happened: not in its words, its glyph's name or its outcome.
#[gpui_kit::test]
fn a_denied_rollback_never_reads_as_rolled_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent(&ui, cx);
    // With a write, so the card comes without a transaction of the user's.
    let run = call(&ui, cx, "run", json!({ "sql": "rollback;\ndelete from t where id = 1;", "reason": "Undo", "preview_ms": 0 }));
    let tab = stand_in_terminal(&ui, cx);
    pump(&ui, cx, |cx| tab.read_with(cx, |t, _| t.awaits_approval()));
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.answer_approval(false, cx)));
    let out = wait_for(&ui, cx, run);
    assert_eq!(out["status"], "declined", "{out}");
    let id = profile().id;
    let ix = cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).iter().position(|e| e.outcome.as_deref() == Some("declined"))).expect("its entry");
    command(&ui, cx, ShellCommand::ShowAgentActivity);
    ui.look(cx, |w, _| {
        assert_eq!(w.find(format!("agent-entry-{ix}-kind")).label(), Some("Roll back"));
        assert_eq!(w.find(format!("agent-entry-{ix}-outcome")).label(), Some("Not run"));
        assert_eq!(w.find(format!("agent-entry-{ix}")).label(), Some("Roll back"));
    });
}

#[gpui_kit::test]
fn a_closed_file_and_table_are_opened_again(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent(&ui, cx);
    let opened = open_file(&ui, cx, "panels-closed.sql");
    ui.press(cx, "secondary-w");
    assert!(!file_names(&ui, cx).contains(&"panels-closed.sql".to_string()));
    pause(cx);
    let out = answer(&ui, cx, "read_file", json!({ "file": opened["handle"] }));
    assert!(out["reopened"].is_object(), "{out}");
    assert!(out["text"].as_str().is_some_and(|t| t.contains("select 1")), "{out}");
    assert!(file_names(&ui, cx).contains(&"panels-closed.sql".to_string()));

    let table = ui.open_table(cx, "public", "orders");
    let id = table.entity_id().as_u64();
    pause(cx);
    // Listed, so the agent knows it.
    answer(&ui, cx, "list_tabs", json!({}));
    ui.press(cx, "secondary-w");
    pause(cx);
    // A mark opens it again and stops there: the closed tab's rows aren't
    // in this one. (A read would wait for rows no database will send.)
    let out = answer(&ui, cx, "table_mark", json!({ "file": id, "rows": [], "reason": "Point" }));
    assert!(out["reopened"].is_object() && out["code"] == "tab_changed", "{out}");
    assert!(ui.front(cx).read_with(cx, |t, _| t.is_table_tab()), "{out}");
}

/// The tab opened again for a `table_query` starts its own query first: the
/// call waits for it and then runs, and is not refused as busy. Cancelled by
/// the user instead, nothing of the call runs.
#[gpui_kit::test]
fn a_reopened_tables_own_query_is_waited_for(cx: &mut TestAppContext) {
    const COLUMNS: &[(&str, &str)] = &[("id", "int4")];
    const DATA: &[&[Option<&str>]] = &[&[Some("1")]];
    let ui = boot(cx);
    agent(&ui, cx);
    let table = open_loaded_table(&ui, cx);
    let mut file = table.entity_id().as_u64();
    pause(cx);
    answer(&ui, cx, "list_tabs", json!({}));
    for cancel in [false, true] {
        ui.press(cx, "secondary-w");
        pause(cx);
        let task = call(&ui, cx, "table_query", json!({ "file": file, "reason": "Look" }));
        let reopened = |cx: &mut TestAppContext| ui.tabs(cx).into_iter().find(|t| t.read_with(cx, |t, _| t.is_table_tab() && t.is_waiting_for_connection()));
        pump(&ui, cx, |cx| reopened(cx).is_some());
        let tab = reopened(cx).expect("the reopened tab, its first query on the way");
        file = tab.entity_id().as_u64();
        let loading = tab.clone();
        ui.act(cx, |window, cx| {
            loading.update(cx, |t, cx| {
                if cancel {
                    t.cancel(cx);
                } else {
                    t.simulate(Rc::new(|script: &str, _, _| Some(Gated::Ran(rows(0, script, COLUMNS, DATA, false)))));
                    t.replay_table_run(Engine::Postgres, rows(0, "SELECT * FROM public.orders", COLUMNS, DATA, false), window, cx);
                }
            });
        });
        let out = wait_for(&ui, cx, task);
        assert!(out["reopened"].is_object(), "{out}");
        assert_ne!(out["code"], "busy", "{out}");
        if cancel {
            assert_eq!(out["status"], "not_run", "{out}");
        } else {
            assert_eq!(out["shown"], 1, "{out}");
        }
    }
}

/// Closed while the call ran: the user took it back.
#[gpui_kit::test]
fn a_file_closed_during_the_call_is_not_opened_again(cx: &mut TestAppContext) {
    let ui = boot(cx);
    agent(&ui, cx);
    let opened = open_file(&ui, cx, "panels-taken.sql");
    let batch = call(
        &ui,
        cx,
        "batch",
        json!({ "stop_on_error": false, "steps": [
            { "tool": "edit_file", "args": { "file": opened["handle"], "start_line": 1, "text": "select 2;", "reason": "Change" } },
            { "tool": "read_file", "args": { "file": opened["handle"] } },
        ] }),
    );
    // The edit shows its lines for a moment before it changes them.
    cx.run_until_parked();
    ui.press(cx, "secondary-w");
    let out = wait_for(&ui, cx, batch);
    assert!(!file_names(&ui, cx).contains(&"panels-taken.sql".to_string()), "{out}");
    assert!(out["results"][1].to_string().contains("may have closed it"), "{out}");
    // A later call may open it.
    pause(cx);
    let out = answer(&ui, cx, "read_file", json!({ "file": opened["handle"] }));
    assert!(out["reopened"].is_object(), "{out}");
}
