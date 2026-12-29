//! Headless UI integration tests for scratch files: each connection's one
//! scratch tab (first in its strip, never closed on its own, the same tab
//! whichever way its file is opened), recent queries with no file going to
//! it, and what Delete connection does with the file. No display and no
//! database: see `common` for the fixtures.
//!
//! Run: `cargo test -p jnana --test app scratch::`.


use std::path::PathBuf;

use crate::common::*;
use gpui_kit::{Entity, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use jnana_query::QueryTab;
use uuid::Uuid;

fn scratch_path(ui: &Ui, cx: &mut TestAppContext, id: Uuid) -> PathBuf {
    ui.workspace.read_with(cx, |_, cx| jnana::scratch::path(id, cx))
}

/// The tabs of every open connection that show `path`.
fn tabs_on(ui: &Ui, cx: &mut TestAppContext, path: &PathBuf) -> Vec<Entity<QueryTab>> {
    ui.workspace.read_with(cx, |ws, cx| {
        ws.all_query_tabs().into_iter().filter(|t| t.read(cx).file_path() == Some(path.as_path())).collect()
    })
}

/// There is one tab on the scratch file, it is the scratch tab, and it is
/// in front.
fn assert_one_scratch_in_front(ui: &Ui, cx: &mut TestAppContext, path: &PathBuf, how: &str) {
    let tabs = tabs_on(ui, cx, path);
    assert_eq!(tabs.len(), 1, "{how}: one scratch tab, never two");
    assert_eq!(ui.front(cx), tabs[0], "{how}: it comes forward");
    assert!(ui.workspace.read_with(cx, |ws, _| ws.is_scratch_tab(&tabs[0])), "{how}: held as the scratch tab");
    assert_eq!(ui.tabs(cx).first(), Some(&tabs[0]), "{how}: first in the strip");
}

fn editor_text_and_selection(cx: &mut TestAppContext, tab: &Entity<QueryTab>) -> (String, String) {
    tab.read_with(cx, |tab, cx| {
        let editor = tab.editor().read(cx);
        let text = editor.value().to_string();
        let selected = text[editor.selected_range()].to_string();
        (text, selected)
    })
}

#[gpui_kit::test]
fn opening_a_connection_shows_its_scratch_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let path = scratch_path(&ui, cx, profile().id);
    let front = ui.front(cx);
    assert_eq!(ui.title(cx, &front), format!("{PROFILE_NAME} scratch"), "named after the connection");
    assert_eq!(front.read_with(cx, |t, _| t.file_path().map(PathBuf::from)), Some(path.clone()));
    assert!(path.is_file(), "made on first use");
    assert_eq!(ui.tabs(cx).len(), 1, "not an empty untitled tab beside it");
    // Its location row is `connection / database`, never the id-named file
    // (module sweep, headless shots).
    ui.look(cx, |w, _| assert!(!shown(w, "path-file"), "no file part for the scratch tab"));
    // ⌘T still makes a regular tab, after it.
    ui.press(cx, "secondary-t");
    assert_eq!(ui.tabs(cx).len(), 2);
    assert_eq!(ui.tabs(cx)[0], front);
}

#[gpui_kit::test]
fn a_scratch_file_that_cannot_be_made_leaves_an_unsaved_tab_and_says_so(cx: &mut TestAppContext) {
    // A newcomer: the connection has never been opened here.
    let ui = boot_bare(cx, true);
    let id = profile().id;
    // A file where the scratch folder would be.
    let blocked = config_dir().join(format!("noscratch-{}", Uuid::new_v4()));
    std::fs::write(&blocked, "in the way").unwrap();
    ui.act(cx, |_, cx| jnana::scratch::set_dir(blocked.join("scratch"), cx));
    let open = |ui: &Ui, cx: &mut TestAppContext| {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    };
    let check = |ui: &Ui, cx: &mut TestAppContext, how: &str| {
        assert_eq!(ui.tabs(cx).len(), 1, "{how}: one tab to type in");
        assert_eq!(ui.front(cx).read_with(cx, |t, _| t.file_path().map(PathBuf::from)), None, "{how}");
        // Drawn as "Not saved: {reason}"; its accessible name is the whole
        // sentence, the tooltip's.
        let said = ui.look(cx, |w, _| w.find("save-status").label().map(str::to_string)).unwrap_or_default();
        assert!(said.starts_with("The scratch file couldn’t be made: "), "{how}: {said}");
        assert!(said.ends_with("This tab isn’t saved to a file."), "{how}: {said}");
    };
    open(&ui, cx);
    check(&ui, cx, "first open");
    // Said for as long as it is true, not for a few seconds.
    cx.executor().advance_clock(std::time::Duration::from_secs(120));
    cx.run_until_parked();
    check(&ui, cx, "two minutes later");
    // Closed and opened again, it comes back the same way.
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);
    open(&ui, cx);
    check(&ui, cx, "opened again");
    // Typing gives the tab a script in the Jnana folder: a save that works.
    let tab = ui.front(cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.insert_at_cursor("SELECT 1", window, cx)));
    cx.executor().advance_clock(std::time::Duration::from_secs(5));
    cx.run_until_parked();
    ui.look(cx, |w, _| assert!(!shown(w, "save-status"), "gone once a save works"));
}

#[gpui_kit::test]
fn a_file_that_cannot_be_written_is_said_for_as_long_and_quitting_asks(cx: &mut TestAppContext) {
    let ui = boot_bare(cx, true);
    let id = profile().id;
    // A file where the scratch folder and the Jnana folder would be.
    let blocked = config_dir().join(format!("nowrite-{}", Uuid::new_v4()));
    std::fs::write(&blocked, "in the way").unwrap();
    ui.act(cx, |_, cx| jnana::scratch::set_dir(blocked.join("scratch"), cx));
    ui.act(cx, |_, cx| {
        jnana_scripts::Scripts::global(cx).update(cx, |s, cx| s.set_root(Some(blocked.join("Jnana")), cx));
    });
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    let tab = ui.front(cx);
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.insert_at_cursor("SELECT 1", window, cx)));
    cx.executor().advance_clock(std::time::Duration::from_secs(120));
    cx.run_until_parked();
    let said = ui.look(cx, |w, _| w.find("save-status").label().map(str::to_string)).unwrap_or_default();
    assert!(said.starts_with("Couldn’t save ") || said.ends_with("This tab isn’t saved to a file."), "{said}");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_quit(window, cx)));
    ui.look(cx, |w, _| assert!(shown(w, "quit-warning"), "nothing is lost without a word"));
}

#[gpui_kit::test]
fn the_scratch_tab_closes_only_with_its_connection(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let scratch = ui.front(cx);
    ui.press(cx, "secondary-w");
    assert_eq!(ui.tabs(cx), vec![scratch.clone()], "⌘W does nothing on it");
    ui.press(cx, "secondary-t");
    ui.press(cx, "secondary-t");
    let last = ui.front(cx);
    ui.act(cx, |window, cx| {
        ui.workspace.update(cx, |ws, cx| ws.run_command(jnana::workspace::ShellCommand::CloseOtherTabs, window, cx))
    });
    assert_eq!(ui.tabs(cx), vec![scratch.clone(), last], "Close other tabs keeps it");
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.rename_tab(scratch.clone(), window, cx)));
    assert_eq!(ui.title(cx, &scratch), format!("{PROFILE_NAME} scratch"), "and its name");
}

#[gpui_kit::test]
fn every_way_of_opening_the_scratch_file_brings_the_one_tab_forward(cx: &mut TestAppContext) {
    use jnana::restore::{SavedConnection, SavedSession, SavedTab};
    let ui = boot(cx);
    let id = profile().id;
    let path = scratch_path(&ui, cx, id);
    let away = |ui: &Ui, cx: &mut TestAppContext| ui.press(cx, "secondary-t");

    away(&ui, cx);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    // Opening the connection again leaves its strip as it was: the new tab in front.
    assert_eq!(tabs_on(&ui, cx, &path).len(), 1, "open connection");

    away(&ui, cx);
    ui.press(cx, "secondary-k");
    ui.type_text(cx, "/scratch");
    let scratch_row = format!("{PROFILE_NAME} scratch");
    ui.look(cx, |w, _| assert!(has_visible_label(w, &scratch_row), "/ lists the scratch file"));
    ui.press(cx, "enter");
    assert_one_scratch_in_front(&ui, cx, &path, "/ in the palette");

    away(&ui, cx);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_in_scratch(id, "SELECT 1;", false, window, cx)));
    assert_one_scratch_in_front(&ui, cx, &path, "a recent query with no file (Open)");

    away(&ui, cx);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_in_scratch(id, "SELECT 2;", true, window, cx)));
    assert_one_scratch_in_front(&ui, cx, &path, "a recent query with no file (Run)");

    away(&ui, cx);
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_script(id, &path, window, cx)));
    assert_one_scratch_in_front(&ui, cx, &path, "File › Open on the scratch file");

    // A restored session puts it back first, once, whatever it lists.
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    ui.confirm_close(cx);
    assert!(tabs_on(&ui, cx, &path).is_empty(), "it closes with its connection");
    let session = SavedSession {
        connections: vec![SavedConnection { id, tabs: vec![SavedTab::File(path.clone())] }],
        front: Some(id),
    };
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.restore_session(session, window, cx)));
    assert_eq!(tabs_on(&ui, cx, &path).len(), 1, "session restore");
    let tabs = ui.tabs(cx);
    assert_eq!(tabs.len(), 1);
    assert!(ui.workspace.read_with(cx, |ws, _| ws.is_scratch_tab(&tabs[0])));
}

#[gpui_kit::test]
fn a_recent_query_with_no_file_is_added_at_the_end_of_scratch_and_selected(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_in_scratch(id, "SELECT 1;", false, window, cx)));
    let tab = ui.front(cx);
    assert_eq!(editor_text_and_selection(cx, &tab), ("SELECT 1;".into(), "SELECT 1;".into()));
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_in_scratch(id, "SELECT 2;", false, window, cx)));
    assert_eq!(
        editor_text_and_selection(cx, &tab),
        ("SELECT 1;\n\nSELECT 2;".into(), "SELECT 2;".into()),
        "after a blank line, selected"
    );
}

/// Activity's Open on a query no open tab holds: the scratch file takes it
/// under its `-- jnana:` name, only the statement selected, never run (as
/// the palette does), and no new tab opens.
#[gpui_kit::test]
fn activity_open_with_no_tab_holding_it_goes_to_scratch_unrun(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let before = ui.tabs(cx).len();
    let sql = "SELECT count(*) FROM orders;";
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_query_where_it_lives(Some(id), sql, Some("Count orders"), false, window, cx)));
    let tab = ui.front(cx);
    assert!(ui.workspace.read_with(cx, |ws, _| ws.is_scratch_tab(&tab)), "the scratch file, not a new tab");
    assert!(ui.tabs(cx).len() <= before.max(1), "no new tab");
    let (text, selected) = editor_text_and_selection(cx, &tab);
    assert!(text.ends_with(&format!("{} Count orders\n{sql}", jnana_db::names::PREFIX)), "{text}");
    assert_eq!(selected, sql, "the name line stays above, unselected");
    assert!(!tab.read_with(cx, |t, _| t.is_running()), "Open never runs it");
}

/// A second saved connection, open, with something in its scratch file.
fn add_connection(ui: &Ui, cx: &mut TestAppContext, name: &str) -> (Uuid, PathBuf) {
    let id = Uuid::new_v4();
    cx.update(|cx| {
        let mut p = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
        p.id = id;
        p.name = name.into();
        p.host = "127.0.0.1".into();
        p.port = 1;
        p.database = "shop".into();
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_connection(id, window, cx)));
    let path = scratch_path(ui, cx, id);
    std::fs::write(&path, "SELECT 'kept';").unwrap();
    (id, path)
}

#[gpui_kit::test]
fn deleting_a_connection_keeps_its_scratch_file_or_removes_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let dir = ui.workspace.read_with(cx, |_, cx| jnana::scratch::dir(cx));
    let name = format!("keep-{}", Uuid::new_v4().simple());
    let (kept, kept_path) = add_connection(&ui, cx, &name);
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.delete_by_user(kept, true, cx)));
    cx.run_until_parked();
    assert!(!kept_path.exists(), "no longer named by the deleted connection");
    let renamed = dir.join(format!("{name} scratch.sql"));
    assert_eq!(std::fs::read_to_string(&renamed).ok().as_deref(), Some("SELECT 'kept';"), "kept as “{name} scratch”");
    // Still listed in / in the palette.
    ui.press(cx, "secondary-k");
    ui.type_text(cx, &format!("/{name}"));
    ui.look(cx, |w, _| assert!(has_visible_label(w, &format!("{name} scratch"))));
    ui.press(cx, "escape");

    let (gone, gone_path) = add_connection(&ui, cx, &format!("remove-{}", Uuid::new_v4().simple()));
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.delete_by_user(gone, false, cx)));
    cx.run_until_parked();
    assert!(!gone_path.exists(), "removed when the box is unticked");
}
