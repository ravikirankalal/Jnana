//! Headless UI tests for where the keyboard goes after a palette pick
//! (#75, the owner's report on build 00a0187): once the palette's exit
//! transition is over, the tab a pick brought to the front has the
//! keyboard. For a recent query, that is its editor with the statement
//! selected. No display and no database: recent
//! queries are written to the test process's History first.
//!
//! Run: `cargo test -p jnana --test app palette_focus::`.


use std::path::PathBuf;
use std::time::Duration;

use crate::common::*;
use gpui_kit::{Entity, Focusable as _, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use jnana_db::HistoryEntry;
use jnana_query::QueryTab;

/// One test at a time. Each test's app opens its own History on this
/// process's history.db and numbers runs from the largest id it saw at
/// opening; two opened together hand out the same ids, and the later run
/// is refused (its query stays, without the run and so without its file).
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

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
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Scope: Queries")));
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
    let _serial = serial();
    let ui = boot(cx);
    let folder = ui.workspace.read_with(cx, |_, cx| jnana::scripts::jnana_folder(profile().id, cx));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("focus_report.sql");
    let sql = "SELECT 4242 AS focus_from_file;";
    std::fs::write(&path, format!("-- report\nSELECT 1;\n\n{sql}\n")).unwrap();
    remember(&ui, cx, sql, Some(path.clone()));
    // History has the run with its file (what the palette reads).
    let history = ui
        .workspace
        .read_with(cx, |_, cx| jnana_connections::StatementLog::global(cx).read(cx).history())
        .expect("History is open in the test process");
    let found = history.search_queries("focus_from_file", None, 10).expect("search");
    assert_eq!(found.len(), 1, "one query: {found:?}");
    let runs = history.runs(found[0].key, &Default::default(), None, 8).expect("runs").runs;
    let sources: Vec<_> = runs.iter().map(|r| r.source.clone()).collect();
    assert!(sources.contains(&jnana_db::history::RunSource::File(path.clone())), "the run's file is kept: {sources:?}");
    assert!(path.is_file(), "the file is there: {}", path.display());

    find_query(&ui, cx, "focus_from_file");
    ui.look(cx, |w, _| assert!(has_visible_label(w, sql), "the query is listed"));
    // The row goes back to its file (History kept the run's file, and the
    // file is there).
    ui.press(cx, "secondary-k");
    // Phase 12: Run it (⌘↵) after Open, as the boards draw them.
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Run it"), "⌘K shows the row's actions"));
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

/// A query with no tab or file left opens at the end of its connection's
/// scratch (5b12e76, replacing phase 12's new tab), which has the keyboard.
#[gpui_kit::test]
fn a_recent_query_without_a_file_lands_in_a_new_tab_with_the_keyboard(cx: &mut TestAppContext) {
    let _serial = serial();
    let ui = boot(cx);
    let first = ui.front(cx);
    let sql = "SELECT 4243 AS focus_from_scratch";
    remember(&ui, cx, sql, None);

    find_query(&ui, cx, "focus_from_scratch");
    ui.press(cx, "enter");
    after_exit(cx);

    ui.look(cx, |w, _| assert!(!shown(w, "command"), "the palette closed"));
    let front = ui.front(cx);
    assert!(ui.workspace.read_with(cx, |ws, _| ws.is_scratch_tab(&front)), "the connection's scratch is in front (first tab: {first:?})");
    let text = ui.look(cx, |_, cx| front.read(cx).sql(cx));
    assert!(text.contains(sql), "the scratch holds the query at its end: {text:?}");
    let (focused, _) = editor_state(&ui, cx, &front);
    assert!(focused, "the scratch's editor has the keyboard after the palette left");
}

#[gpui_kit::test]
fn a_query_tab_chosen_in_the_palette_has_the_keyboard(cx: &mut TestAppContext) {
    let _serial = serial();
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
