//! Headless UI integration tests for life without the scratch tab: the old
//! scratch files become scripts and a session that names one comes back,
//! every tab closes and reopens, a connection with no tab has a way on, what
//! used to go to the scratch tab opens a new one, and an agent that asks for
//! it is told. No display and no database: see `common` for the fixtures.
//!
//! Run: `cargo test -p jnana --test app tabs_without_scratch::`.

use std::path::{Path, PathBuf};

use crate::common::*;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use jnana::restore::{SavedConnection, SavedSession, SavedTab};
use jnana_query::QueryTab;
use uuid::Uuid;

/// A folder of the test's own standing for the old `scratch/`.
fn old_folder() -> PathBuf {
    let dir = config_dir().join(format!("old-{}", Uuid::new_v4())).join("scratch");
    std::fs::create_dir_all(&dir).expect("the old folder");
    dir
}

fn move_files(ui: &Ui, cx: &mut TestAppContext, dir: &Path) -> Vec<String> {
    let said = cx
        .update_window(ui.window, |_, window, cx| ui.workspace.update(cx, |ws, cx| ws.move_scratch_files(dir, window, cx)))
        .expect("window is open");
    cx.run_until_parked();
    said
}

/// The fixture connection's scripts folder and the scripts root.
fn folders(ui: &Ui, cx: &mut TestAppContext) -> (PathBuf, PathBuf) {
    ui.workspace.read_with(cx, |_, cx| (jnana::scripts::jnana_folder(profile().id, cx), jnana::scripts::jnana_root(cx)))
}

fn previous_tab(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(jnana::ShellCommand::PrevQueryTab, window, cx)));
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn file_of(cx: &mut TestAppContext, tab: &Entity<QueryTab>) -> Option<PathBuf> {
    tab.read_with(cx, |t, _| t.file_path().map(Path::to_path_buf))
}

#[gpui_kit::test]
fn old_scratch_files_become_scripts_once_and_nothing_is_written_over(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (folder, root) = folders(&ui, cx);
    let old = old_folder();
    let mine = old.join(format!("{}.sql", profile().id));
    let kept = old.join("old shop scratch.sql");
    let empty = old.join(format!("{}.sql", Uuid::new_v4()));
    std::fs::write(&mine, "select 'mine';").unwrap();
    std::fs::write(&kept, "select 'old';").unwrap();
    std::fs::write(&empty, "  \n").unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("scratch.sql"), "select 'theirs';").unwrap();

    let said = move_files(&ui, cx, &old).join(" ");

    assert_eq!(read(&folder.join("scratch.sql")).as_deref(), Some("select 'theirs';"), "never over another file");
    assert_eq!(read(&folder.join("scratch 2.sql")).as_deref(), Some("select 'mine';"));
    assert_eq!(read(&root.join("old shop scratch.sql")).as_deref(), Some("select 'old';"), "a deleted connection's keeps its name");
    assert!(!mine.exists() && !kept.exists() && !empty.exists());
    assert!(said.contains("scratch 2.sql") && said.contains("old shop scratch.sql"), "{said}");
    assert!(move_files(&ui, cx, &old).is_empty(), "once");
    assert!(!folder.join("scratch 3.sql").exists());
}

#[gpui_kit::test]
fn a_move_that_fails_keeps_the_old_file_says_so_and_is_tried_again(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let old = old_folder();
    let mine = old.join(format!("{}.sql", profile().id));
    std::fs::write(&mine, "select 'mine';").unwrap();
    // A file where the scripts folder would be.
    let blocked = config_dir().join(format!("blocked-{}", Uuid::new_v4()));
    std::fs::write(&blocked, "in the way").unwrap();
    ui.act(cx, |_, cx| jnana_scripts::Scripts::global(cx).update(cx, |s, cx| s.set_root(Some(blocked.join("Jnana")), cx)));

    let said = move_files(&ui, cx, &old).join(" ");
    assert_eq!(read(&mine).as_deref(), Some("select 'mine';"), "kept");
    assert!(said.contains("is kept as it was") && said.contains("tries again"), "{said}");

    let root = config_dir().join(format!("Jnana-{}", Uuid::new_v4()));
    ui.act(cx, |_, cx| jnana_scripts::Scripts::global(cx).update(cx, |s, cx| s.set_root(Some(root), cx)));
    move_files(&ui, cx, &old);
    let (folder, _) = folders(&ui, cx);
    assert_eq!(read(&folder.join("scratch.sql")).as_deref(), Some("select 'mine';"));
    assert!(!mine.exists());
}

#[gpui_kit::test]
fn a_session_that_had_the_scratch_tab_open_gets_the_script_in_its_place(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let old = old_folder();
    let scratch = old.join(format!("{id}.sql"));
    std::fs::write(&scratch, "select 'kept';").unwrap();
    move_files(&ui, cx, &old);
    let (folder, _) = folders(&ui, cx);
    let other = folder.join("orders.sql");
    std::fs::write(&other, "select 1;").unwrap();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);

    let session = SavedSession {
        connections: vec![SavedConnection { id, tabs: vec![SavedTab::File(other.clone()), SavedTab::File(scratch)] }],
        front: Some(id),
    };
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
    cx.run_until_parked();

    let tabs = ui.tabs(cx);
    let files: Vec<_> = tabs.iter().map(|t| file_of(cx, t)).collect();
    assert_eq!(files, vec![Some(other), Some(folder.join("scratch.sql"))], "in its place");
    assert_eq!(tabs[1].read_with(cx, |t, cx| t.sql(cx)), "select 'kept';");
}

#[gpui_kit::test]
fn a_session_naming_a_scratch_file_that_held_nothing_still_leaves_somewhere_to_type(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);
    let session = SavedSession {
        connections: vec![SavedConnection { id, tabs: vec![SavedTab::File(old_folder().join(format!("{id}.sql")))] }],
        front: Some(id),
    };
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
    assert_eq!(ui.tabs(cx).len(), 1);
    let tab = ui.front(cx);
    assert_eq!(file_of(cx, &tab), None);
}

#[gpui_kit::test]
fn a_connection_opens_with_one_empty_tab_every_tab_closes_and_none_is_no_dead_end(cx: &mut TestAppContext) {
    let ui = boot(cx);
    assert_eq!(ui.tabs(cx).len(), 1, "somewhere to type at once");
    let first = ui.front(cx);
    assert_eq!(file_of(cx, &first), None);
    assert!(first.read_with(cx, |t, cx| t.sql(cx).is_empty()));
    ui.press(cx, "secondary-t");
    // The first one closes like any other.
    previous_tab(&ui, cx);
    assert_eq!(ui.front(cx), first);
    ui.press(cx, "secondary-w");
    assert_eq!(ui.tabs(cx).len(), 1);
    ui.press(cx, "secondary-w");
    assert!(ui.tabs(cx).is_empty(), "the last one too");
    ui.look(cx, |w, _| assert!(shown(w, "empty-new-tab"), "a way on"));
    ui.press(cx, "secondary-t");
    assert_eq!(ui.tabs(cx).len(), 1);
}

#[gpui_kit::test]
fn a_closed_first_tab_comes_back_where_it_stood(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let first = ui.front(cx);
    ui.act(cx, |window, cx| first.update(cx, |t, cx| t.insert_at_cursor("SELECT 'first'", window, cx)));
    ui.press(cx, "secondary-t");
    previous_tab(&ui, cx);
    ui.press(cx, "secondary-w");
    ui.confirm_close(cx);
    ui.press(cx, "secondary-shift-t");
    let tabs = ui.tabs(cx);
    assert_eq!(tabs.len(), 2);
    assert!(tabs[0].read_with(cx, |t, cx| t.sql(cx).contains("'first'")), "first again");
}

#[gpui_kit::test]
fn a_query_with_no_tab_or_file_opens_a_new_tab_selected_and_unrun(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let sql = "SELECT count(*) FROM orders;";
    let before = ui.tabs(cx);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_query_where_it_lives(Some(id), sql, Some("Count orders"), false, window, cx)));
    let tabs = ui.tabs(cx);
    assert_eq!(tabs.len(), before.len() + 1, "a tab of its own");
    assert_eq!(before[0].read_with(cx, |t, cx| t.sql(cx)), "", "nothing added to another tab");
    let tab = ui.front(cx);
    let (text, selected) = tab.read_with(cx, |t, cx| {
        let editor = t.editor().read(cx);
        let text = editor.value().to_string();
        let selected = text[editor.selected_range()].to_string();
        (text, selected)
    });
    assert_eq!(text, format!("{} Count orders\n{sql}", jnana_db::names::PREFIX));
    assert_eq!(selected, sql, "the name line stays above, unselected");
    assert!(!tab.read_with(cx, |t, _| t.is_running()), "Open never runs it");
}

#[cfg(unix)]
#[gpui_kit::test]
fn an_agent_that_asks_for_the_scratch_tab_is_told_what_to_use(cx: &mut TestAppContext) {
    use std::cell::RefCell;
    use std::rc::Rc;

    let ui = boot(cx);
    let id = profile().id;
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    cx.update(|cx| jnana::agents::hold_for_test("Claude Code", id, cx));
    let before = ui.tabs(cx).len();
    for args in [
        serde_json::json!({ "file": "Scratch", "reason": "Look" }),
        serde_json::json!({ "file": format!("{PROFILE_NAME} scratch"), "reason": "Look" }),
    ] {
        let (window, workspace) = (ui.window, ui.workspace.clone());
        let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "open_file", args, cx));
        let done: Rc<RefCell<Option<String>>> = Rc::default();
        let out = done.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| *out.borrow_mut() = Some(task.await.unwrap_or_else(|refused| refused).to_string())).detach()
        });
        for _ in 0..200 {
            if done.borrow().is_some() {
                break;
            }
            cx.executor().advance_clock(std::time::Duration::from_millis(50));
            cx.run_until_parked();
        }
        let said = done.borrow_mut().take().expect("answered");
        assert!(said.contains("no scratch tab any more") && said.contains("scratch.sql"), "{said}");
    }
    assert_eq!(ui.tabs(cx).len(), before, "no other tab in its place");
}
