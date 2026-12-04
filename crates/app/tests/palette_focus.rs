//! Headless UI tests for where the keyboard goes after a palette pick
//! (#75, the owner's report on build 00a0187): once the palette's exit
//! transition is over, the tab a pick brought to the front has the
//! keyboard. For a recent query, that is its editor with the statement
//! selected. No display and no database: recent
//! queries are written to the test process's History first.
//!
//! Run: `cargo test -p jnana --test palette_focus`.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::*;
use gpui_kit::{Entity, Focusable as _, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use jnana_db::HistoryEntry;
use jnana_query::QueryTab;

/// Writes one run of `sql` on the test connection to History, from `file`
/// when given, and waits until it is stored.
fn remember(ui: &Ui, cx: &mut TestAppContext, sql: &str, file: Option<PathBuf>) {
    let history = ui
        .workspace
        .read_with(cx, |_, cx| jnana_connections::StatementLog::global(cx).read(cx).history())
        .expect("History is open in the test process");
    history
        .record(HistoryEntry {
            at: chrono::Local::now(),
            connection: profile().id,
            sql: sql.to_string(),
            elapsed: Duration::from_millis(12),
            summary: "1 row".into(),
            ok: true,
            file,
        })
        .expect("record the run");
    history.flush();
}

/// Opens the palette in the `!` scope and types `text`.
fn find_query(ui: &Ui, cx: &mut TestAppContext, text: &str) {
    ui.press(cx, "secondary-k");
    ui.look(cx, |w, _| assert!(shown(w, "command"), "⌘K opens the palette"));
    ui.type_text(cx, &format!("!{text}"));
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Scope: Recent queries")));
}

/// Lets the palette's exit transition (and anything it scheduled) finish.
fn after_exit(cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(600));
    cx.run_until_parked();
}

/// Whether `tab`'s editor has the keyboard, and the text it has selected.
fn editor_state(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>) -> (bool, String) {
    ui.look(cx, |window, cx| {
        let editor = tab.read(cx).editor().read(cx);
        let text = editor.value().to_string();
        let selected = text.get(editor.selected_range()).unwrap_or_default().to_string();
        (editor.focus_handle(cx).is_focused(window), selected)
    })
}

#[gpui_kit::test]
fn a_recent_query_from_a_file_lands_in_its_editor_with_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let folder = ui.workspace.read_with(cx, |_, cx| jnana::scripts::jnana_folder(profile().id, cx));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("focus_report.sql");
    let sql = "SELECT 4242 AS focus_from_file;";
    std::fs::write(&path, format!("-- report\nSELECT 1;\n\n{sql}\n")).unwrap();
    remember(&ui, cx, sql, Some(path.clone()));

    find_query(&ui, cx, "focus_from_file");
    // The row goes back to its file (History kept the run's file, and the
    // file is there).
    ui.press(cx, "secondary-k");
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Open in focus_report.sql"), "the pick opens its file"));
    ui.press(cx, "escape");
    ui.look(cx, |w, _| assert!(shown(w, "command"), "Esc closed only the actions"));
    ui.press(cx, "enter");
    let file_of = |tab: &Entity<QueryTab>, cx: &mut TestAppContext| tab.read_with(cx, |t, _| t.file_path().map(|p| p.to_path_buf()));
    let tabs = ui.tabs(cx);
    let opened: Vec<_> = tabs.iter().map(|t| file_of(t, cx)).collect();
    assert!(opened.contains(&Some(path.clone())), "the file has a tab right after the pick: {opened:?}");
    let front = ui.front(cx);
    assert_eq!(file_of(&front, cx), Some(path.clone()), "its file is in front right after the pick");
    after_exit(cx);

    ui.look(cx, |w, _| assert!(!shown(w, "command"), "the palette closed"));
    let front = ui.front(cx);
    assert_eq!(file_of(&front, cx), Some(path), "its file is still in front after the palette left");
    let (focused, selected) = editor_state(&ui, cx, &front);
    assert!(focused, "the file's editor has the keyboard after the palette left");
    assert_eq!(selected, sql, "with the statement selected");
}

#[gpui_kit::test]
fn a_recent_query_without_a_file_lands_in_the_scratch_editor_with_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let sql = "SELECT 4243 AS focus_from_scratch";
    remember(&ui, cx, sql, None);

    find_query(&ui, cx, "focus_from_scratch");
    ui.press(cx, "enter");
    after_exit(cx);

    let front = ui.front(cx);
    assert!(ui.workspace.read_with(cx, |ws, _| ws.is_scratch_tab(&front)), "the scratch tab is in front");
    let (focused, selected) = editor_state(&ui, cx, &front);
    assert!(focused, "the scratch editor has the keyboard after the palette left");
    assert_eq!(selected, sql, "with the statement selected");
}

#[gpui_kit::test]
fn a_query_tab_chosen_in_the_palette_has_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let first = ui.front(cx);
    ui.press(cx, "secondary-t");
    assert_ne!(ui.front(cx), first);
    // ⌘K ↵: the previous tab is preselected.
    ui.press(cx, "secondary-k");
    ui.press(cx, "enter");
    after_exit(cx);

    assert_eq!(ui.front(cx), first);
    let (focused, _) = editor_state(&ui, cx, &first);
    assert!(focused, "the tab switched to has the keyboard after the palette left");
}
