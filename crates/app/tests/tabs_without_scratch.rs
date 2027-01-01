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
    let moving = cx
        .update_window(ui.window, |_, window, cx| ui.workspace.update(cx, |ws, cx| ws.move_scratch_files(dir, window, cx)))
        .expect("window is open");
    cx.run_until_parked();
    cx.foreground_executor().block_test(moving)
}

/// Calls `open_file` as an agent would and gives its answer.
#[cfg(unix)]
fn ask(ui: &Ui, cx: &mut TestAppContext, args: serde_json::Value) -> String {
    use std::cell::RefCell;
    use std::rc::Rc;

    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "open_file", args, cx));
    let done: Rc<RefCell<Option<String>>> = Rc::default();
    let out = done.clone();
    cx.update(|cx| cx.spawn(async move |_| *out.borrow_mut() = Some(task.await.unwrap_or_else(|refused| refused).to_string())).detach());
    for _ in 0..200 {
        if done.borrow().is_some() {
            break;
        }
        cx.executor().advance_clock(std::time::Duration::from_millis(50));
        cx.run_until_parked();
    }
    done.borrow_mut().take().expect("answered")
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
    assert!(said.contains(PROFILE_NAME) && !said.contains(&profile().id.to_string()), "by the connection's name: {said}");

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
    // First in the bar (the strip itself keeps the order tabs were added).
    let order = ui.workspace.read_with(cx, |ws, _| ws.bar_order_ids());
    let tabs = ui.tabs(cx);
    assert_eq!(tabs.len(), 2);
    let first_in_bar = tabs.iter().find(|t| Some(&t.entity_id()) == order.first()).expect("the bar's first tab");
    assert!(first_in_bar.read_with(cx, |t, cx| t.sql(cx).contains("'first'")), "first again");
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
    let ui = boot(cx);
    let id = profile().id;
    let (folder, _) = folders(&ui, cx);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("scratch.sql"), "select 'theirs';").unwrap();
    let old = old_folder();
    let mine = old.join(format!("{id}.sql"));
    std::fs::write(&mine, "select 'mine';").unwrap();
    move_files(&ui, cx, &old);
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    cx.update(|cx| jnana::agents::hold_for_test("Claude Code", id, cx));
    let before = ui.tabs(cx).len();

    let said = ask(&ui, cx, serde_json::json!({ "path": mine.display().to_string(), "reason": "Look" }));
    assert!(said.contains("no scratch tab any more") && said.contains("scratch 2.sql"), "the real file: {said}");
    for args in [
        serde_json::json!({ "file": "Scratch", "reason": "Look" }),
        serde_json::json!({ "file": format!("{PROFILE_NAME} scratch"), "reason": "Look" }),
    ] {
        let said = ask(&ui, cx, args);
        assert!(said.contains("no scratch tab any more"), "{said}");
    }
    assert_eq!(ui.tabs(cx).len(), before, "no other tab in its place");
}

#[gpui_kit::test]
fn the_scripts_panel_follows_the_move(cx: &mut TestAppContext) {
    let ui = boot(cx);
    // Listed, and empty, before the move.
    ui.click(cx, "rail-scripts");
    let old = old_folder();
    std::fs::write(old.join(format!("{}.sql", profile().id)), "select 'kept';").unwrap();
    move_files(&ui, cx, &old);
    ui.look(cx, |w, _| assert!(has_visible_label(w, "scratch.sql"), "without a refresh"));
}

#[cfg(unix)]
#[gpui_kit::test]
fn an_agent_that_asks_for_a_deleted_connections_scratch_is_told_where_it_is(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let old = old_folder();
    let doomed = old.join("Doomed scratch.sql");
    std::fs::write(&doomed, "select 'doomed';").unwrap();
    move_files(&ui, cx, &old);
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    cx.update(|cx| jnana::agents::hold_for_test("Claude Code", id, cx));

    let said = ask(&ui, cx, serde_json::json!({ "path": doomed.display().to_string(), "reason": "Look" }));
    assert!(said.contains("Doomed scratch.sql") && said.contains("File"), "{said}");
}

#[gpui_kit::test]
fn what_a_cut_short_move_left_and_a_later_save_both_become_scripts(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (folder, _) = folders(&ui, cx);
    let old = old_folder();
    let mine = old.join(format!("{}.sql", profile().id));
    let left = old.join(format!("{}.sql.moving", profile().id));
    std::fs::write(&left, "select 'first';").unwrap();
    std::fs::write(&mine, "select 'saved later';").unwrap();

    move_files(&ui, cx, &old);

    assert_eq!(read(&folder.join("scratch.sql")).as_deref(), Some("select 'first';"));
    assert_eq!(read(&folder.join("scratch 2.sql")).as_deref(), Some("select 'saved later';"));
    assert!(!mine.exists() && !left.exists());
}

#[gpui_kit::test]
fn two_moves_at_once_make_one_copy_and_no_warning(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (folder, _) = folders(&ui, cx);
    let old = old_folder();
    std::fs::write(old.join(format!("{}.sql", profile().id)), "select 'once';").unwrap();

    // Both list the file before either runs.
    let (first, second) = cx
        .update_window(ui.window, |_, window, cx| {
            ui.workspace.update(cx, |ws, cx| (ws.move_scratch_files(&old, window, cx), ws.move_scratch_files(&old, window, cx)))
        })
        .expect("window is open");
    cx.run_until_parked();
    let mut said = [cx.foreground_executor().block_test(first), cx.foreground_executor().block_test(second)].concat();

    assert_eq!(said.len(), 1, "said once: {said:?}");
    assert!(!said.pop().unwrap().contains("kept as it was"));
    assert_eq!(read(&folder.join("scratch.sql")).as_deref(), Some("select 'once';"));
    assert!(!folder.join("scratch 2.sql").exists());
}

#[gpui_kit::test]
fn a_restored_tab_waits_for_the_move_and_takes_its_place(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let (folder, _) = folders(&ui, cx);
    std::fs::create_dir_all(&folder).unwrap();
    let other = folder.join("orders.sql");
    std::fs::write(&other, "select 1;").unwrap();
    let old = old_folder();
    let scratch = old.join(format!("{id}.sql"));
    std::fs::write(&scratch, "select 'kept';").unwrap();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);

    let session = SavedSession {
        connections: vec![SavedConnection { id, tabs: vec![SavedTab::File(scratch), SavedTab::File(other.clone())] }],
        front: Some(id),
    };
    // The session comes back while the move has yet to run.
    ui.act(cx, |window, cx| {
        ui.workspace.update(cx, |ws, cx| {
            ws.move_scratch_files(&old, window, cx).detach();
            ws.restore_session(session, window, cx);
        })
    });
    cx.run_until_parked();

    let order = ui.workspace.read_with(cx, |ws, _| ws.bar_order_ids());
    let tabs = ui.tabs(cx);
    let files: Vec<_> = order.iter().filter_map(|id| tabs.iter().find(|t| t.entity_id() == *id)).map(|t| file_of(cx, t)).collect();
    assert_eq!(files, vec![Some(folder.join("scratch.sql")), Some(other.clone())], "in its place");
    let front = ui.front(cx);
    assert_eq!(file_of(cx, &front), Some(other), "the front tab stays");
}

#[gpui_kit::test]
fn what_is_typed_while_the_move_runs_keeps_the_keyboard(cx: &mut TestAppContext) {
    use gpui_kit::Focusable as _;

    let ui = boot(cx);
    let id = profile().id;
    let (folder, _) = folders(&ui, cx);
    let old = old_folder();
    let scratch = old.join(format!("{id}.sql"));
    std::fs::write(&scratch, "select 'kept';").unwrap();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);

    let session = SavedSession { connections: vec![SavedConnection { id, tabs: vec![SavedTab::File(scratch)] }], front: Some(id) };
    // Restored and typed into while the move has yet to run.
    let waiting = cx
        .update_window(ui.window, |_, window, cx| {
            ui.workspace.update(cx, |ws, cx| {
                ws.move_scratch_files(&old, window, cx).detach();
                ws.restore_session(session, window, cx);
                let waiting = ws.query_tabs()[0].clone();
                let editor = waiting.read(cx).editor().focus_handle(cx);
                editor.focus(window, cx);
                waiting.update(cx, |t, cx| t.insert_at_cursor("select 'typed'", window, cx));
                waiting
            })
        })
        .expect("window is open");
    cx.run_until_parked();

    assert_eq!(ui.front(cx), waiting, "still in front");
    let focused = cx
        .update_window(ui.window, |_, window, cx| waiting.read(cx).editor().focus_handle(cx).is_focused(window))
        .expect("window is open");
    assert!(focused, "and still holds the keyboard");
    assert_eq!(waiting.read_with(cx, |t, cx| t.sql(cx)), "select 'typed'");
    let files: Vec<_> = ui.tabs(cx).iter().map(|t| file_of(cx, t)).collect();
    assert!(files.contains(&Some(folder.join("scratch.sql"))), "the script opened beside it: {files:?}");
}

#[gpui_kit::test]
fn a_filled_tab_leaves_the_keyboard_in_a_panels_filter(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let old = old_folder();
    let scratch = old.join(format!("{id}.sql"));
    std::fs::write(&scratch, "select 'kept';").unwrap();
    // The connection comes back with the Scripts panel, as it was closed.
    ui.click(cx, "rail-scripts");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);

    let session = SavedSession { connections: vec![SavedConnection { id, tabs: vec![SavedTab::File(scratch)] }], front: Some(id) };
    // The move has yet to run: nothing here lets it.
    cx.update_window(ui.window, |_, window, cx| {
        ui.workspace.update(cx, |ws, cx| {
            ws.move_scratch_files(&old, window, cx).detach();
            ws.restore_session(session, window, cx);
        })
    })
    .expect("window is open");
    let filter = ui.look(cx, |w, cx| {
        w.click("scripts-filter", cx);
        w.render_frame(cx);
        w.focused(cx)
    });
    assert!(filter.is_some());
    cx.run_until_parked();

    let front = ui.front(cx);
    assert!(file_of(cx, &front).is_some(), "the script is in the waiting tab's place");
    assert_eq!(ui.tabs(cx).len(), 1);
    assert_eq!(ui.look(cx, |w, cx| w.focused(cx)), filter, "the keyboard stays in the filter");
}

#[gpui_kit::test]
fn a_restored_connection_with_only_a_schema_tab_shows_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);
    // The blank tab in front was not kept.
    let session = SavedSession {
        connections: vec![SavedConnection { id, tabs: vec![SavedTab::Schema { schema: "public".into(), name: "orders".into() }] }],
        front: Some(id),
    };
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
    ui.look(cx, |w, _| assert!(!shown(w, "empty-new-tab"), "the schema tab is in front"));
}

#[gpui_kit::test]
fn what_is_typed_in_an_untitled_tab_is_kept_as_a_draft_when_jnana_asks_where_to_save(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.act(cx, |_, cx| jnana_scripts::Scripts::global(cx).update(cx, |s, cx| s.set_save_new_mode(jnana_scripts::SaveNewMode::Ask, cx)));
    let marker = Uuid::new_v4().to_string();
    let tab = ui.front(cx);
    let drafts = |cx: &mut TestAppContext| -> Vec<String> {
        let dir = cx.update(|cx| jnana::restore::drafts::dir(id, cx));
        let entries = std::fs::read_dir(dir).into_iter().flatten().filter_map(Result::ok).map(|e| e.path());
        entries.filter(|p| p.extension().is_some_and(|x| x == "sql")).filter_map(|p| read(&p)).filter(|t| t.contains(&marker)).collect()
    };
    let pause = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
    };

    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.insert_at_cursor(&format!("select '{marker}'"), window, cx)));
    pause(cx);
    assert_eq!(drafts(cx), vec![format!("select '{marker}'")]);
    assert_eq!(file_of(cx, &tab), None, "no script is made");

    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.insert_at_cursor(" as a", window, cx)));
    pause(cx);
    assert_eq!(drafts(cx), vec![format!("select '{marker}' as a")], "the older draft goes");
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_merge_keeps_a_blank_tab_an_agent_holds(cx: &mut TestAppContext) {
    use jnana_connections::ProfileStore;
    use jnana_connections::merge::{MergeChoice, MergePlan, PasswordPick};

    let ui = boot(cx);
    let pair: Vec<Uuid> = ["Held keep", "Held drop"]
        .into_iter()
        .map(|name| {
            let mut copy = profile().clone();
            copy.id = Uuid::new_v4();
            copy.name = name.into();
            let id = copy.id;
            cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(copy, cx)));
            id
        })
        .collect();
    let (kept, dropped) = (pair[0], pair[1]);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(dropped, window, cx)));
    cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(dropped, cx)));
    cx.update(|cx| jnana::agents::hold_for_test("Claude Code", dropped, cx));
    let said = ask(&ui, cx, serde_json::json!({ "connection": dropped.to_string(), "reason": "Draft a query" }));
    let held = ui.front(cx);
    assert_eq!(held.read_with(cx, |t, cx| t.connection(cx)), Some(dropped), "{said}");

    ui.act(cx, move |_, cx| {
        let plan = MergePlan::Ask { keep: kept, drop: dropped, differences: Vec::new(), password: PasswordPick::Kept };
        ProfileStore::global(cx).update(cx, |s, cx| s.merge(&plan, MergeChoice::Stricter { password: PasswordPick::Kept }, false, cx));
    });

    let all = ui.workspace.read_with(cx, |ws, _| ws.all_query_tabs());
    assert!(all.contains(&held), "the agent's blank tab stays");
    assert_eq!(held.read_with(cx, |t, cx| t.connection(cx)), Some(kept));
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.delete(kept, cx)));
}
