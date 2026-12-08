//! Headless UI tests of the editor side of a query tab: statement numbers
//! and gutter badges, ⌘1–⌘9, file runs' marks, table tabs without the
//! read-only line, and file-backed tabs (first save, autosave, Ask mode,
//! a change on disk under unsaved edits).
//!
//! They run on GPUI's test platform (the workspace's test build enables
//! gpui-kit's `test-support`), with settings in a temporary folder and
//! script files in another.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use jnana_db::Engine;
use jnana_scripts::{DiskChange, SaveNewMode, SaveState, Scripts};
use uuid::Uuid;

use super::test_support::{affected, failed, rows};
use super::{GutterBadge, QueryTab, TableTarget};
use crate::SaveOutcome;

const FILE: &str = "-- Daily totals\nSELECT 1;\n\nSELECT 2;\n\nUPDATE t SET a = 1 WHERE b;\n";

/// A fresh folder under the system's temporary one.
fn temp_dir(what: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jnana-editor-{what}-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("create a temp folder");
    dir
}

fn setup(cx: &mut TestAppContext) {
    static CONFIG: OnceLock<PathBuf> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let dir = temp_dir("config");
        // SAFETY: set once, before any App of this process reads them.
        unsafe {
            std::env::set_var("JNANA_CONFIG_DIR", &dir);
            std::env::set_var("JNANA_NO_KEYCHAIN", "1");
            // No scan for databases on this computer: it would save what it finds
            // into the shared config folder (other tests then see an active
            // connection) and wake the test scheduler from its own thread.
            std::env::set_var("JNANA_NO_DISCOVERY", "1");
        }
        dir
    });
    cx.update(|cx| {
        gpui_kit::init(cx);
        jnana_ui::init(cx);
        jnana_connections::init(cx);
        jnana_scripts::init(cx);
        let root = temp_dir("scripts");
        Scripts::global(cx).update(cx, |scripts, cx| {
            scripts.set_root(Some(root), cx);
            scripts.set_save_new_mode(SaveNewMode::JnanaFolder, cx);
        });
    });
}

fn open(cx: &mut TestAppContext, build: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::Context<QueryTab>) -> QueryTab + 'static) -> (Entity<QueryTab>, &mut VisualTestContext) {
    setup(cx);
    let (tab, cx) = cx.add_window_view(build);
    cx.run_until_parked();
    (tab, cx)
}

fn focus_editor(tab: &Entity<QueryTab>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| tab.read(cx).editor().focus_handle(cx).focus(window, cx));
    cx.run_until_parked();
}

fn move_cursor_to(tab: &Entity<QueryTab>, offset: usize, cx: &mut VisualTestContext) {
    let editor = tab.read_with(cx, |t, _| t.editor().clone());
    editor.update(cx, |editor, cx| editor.set_selected_range(offset..offset, cx));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn statements_are_numbered_and_the_cursor_statement_shows_run(cx: &mut TestAppContext) {
    let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, FILE.into(), false, window, cx));
    tab.read_with(cx, |t, _| {
        assert_eq!(t.statement_count(), 3);
        assert_eq!(t.cursor_statement_number(), Some(1));
        assert_eq!(t.gutter_badges(), vec![GutterBadge::Run, GutterBadge::Number, GutterBadge::Number]);
    });
    move_cursor_to(&tab, FILE.find("UPDATE").unwrap() + 2, cx);
    tab.read_with(cx, |t, _| {
        assert_eq!(t.cursor_statement_number(), Some(3));
        assert_eq!(t.gutter_badges(), vec![GutterBadge::Number, GutterBadge::Number, GutterBadge::Run]);
    });
    // Hovering a number turns it into a run triangle.
    tab.update(cx, |t, cx| t.set_gutter_hover(0, true, cx));
    assert_eq!(tab.read_with(cx, |t, _| t.gutter_badges()[0]), GutterBadge::Run);
    tab.update(cx, |t, cx| t.set_gutter_hover(0, false, cx));
    assert_eq!(tab.read_with(cx, |t, _| t.gutter_badges()[0]), GutterBadge::Number);
}

#[gpui_kit::test]
fn writes_and_schema_changes_carry_their_kind_in_the_gutter(cx: &mut TestAppContext) {
    use crate::StatementKind::{Ddl, Read, Write};
    let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, FILE.into(), false, window, cx));
    assert_eq!(tab.read_with(cx, |t, _| t.statement_kinds()), vec![Read, Read, Write]);
    assert_eq!(super::gutter::run_label(3, Write), "Run statement 3 · writes data");
    assert_eq!(super::gutter::run_label(4, Ddl), "Run statement 4 · changes schema");
    assert_eq!(super::gutter::run_label(1, Read), "Run statement 1");
    // A new statement at the end is classed as it is typed.
    move_cursor_to(&tab, FILE.len(), cx);
    focus_editor(&tab, cx);
    cx.simulate_input("ALTER TABLE t ADD c int;");
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.statement_kinds()), vec![Read, Read, Write, Ddl]);
}

#[gpui_kit::test]
fn secondary_digit_runs_statement_n(cx: &mut TestAppContext) {
    let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, FILE.into(), false, window, cx));
    focus_editor(&tab, cx);
    let key = if cfg!(target_os = "macos") { "cmd-2" } else { "ctrl-2" };
    cx.simulate_keystrokes(key);
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.run_requests().to_vec()), vec!["Statement 2".to_string()]);
    // No statement 9: nothing runs.
    let key = if cfg!(target_os = "macos") { "cmd-9" } else { "ctrl-9" };
    cx.simulate_keystrokes(key);
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.run_requests().len()), 1);
}

#[gpui_kit::test]
fn a_file_run_marks_its_statements_until_the_next_edit(cx: &mut TestAppContext) {
    let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, FILE.into(), false, window, cx));
    let mut events = rows(0, "SELECT 1", &[("?column?", "int4")], &[&[Some("1")]], false);
    events.extend(failed(1, "SELECT 2", "boom"));
    cx.update(|window, cx| tab.update(cx, |t, cx| t.replay_file_run(Engine::Postgres, events, window, cx)));
    tab.read_with(cx, |t, _| {
        assert_eq!(t.gutter_badges(), vec![GutterBadge::Done, GutterBadge::Failed, GutterBadge::Number]);
        // Results are numbered as the file's statements.
        assert!(t.shown_statement_number().is_some());
    });
    focus_editor(&tab, cx);
    cx.simulate_input(" ");
    cx.run_until_parked();
    let badges = tab.read_with(cx, |t, _| t.gutter_badges());
    assert!(!badges.contains(&GutterBadge::Done) && !badges.contains(&GutterBadge::Failed), "{badges:?}");
}

#[gpui_kit::test]
fn a_single_statement_result_is_numbered_as_in_the_file(cx: &mut TestAppContext) {
    let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, FILE.into(), false, window, cx));
    cx.update(|window, cx| {
        tab.update(cx, |t, cx| {
            t.run_base = Some(2);
            t.replay_run(Engine::Postgres, 1, affected(0, "UPDATE t SET a = 1 WHERE b", 4), window, cx);
        })
    });
    assert_eq!(tab.read_with(cx, |t, _| t.shown_statement_number()), Some(3));
}

#[gpui_kit::test]
fn table_tabs_have_no_read_only_line(cx: &mut TestAppContext) {
    let conn = Uuid::new_v4();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::new_table(conn, TableTarget::new("public", "orders"), window, cx));
    tab.read_with(cx, |t, cx| {
        assert!(t.is_table_tab());
        assert_eq!(t.table_query_sql().as_deref(), Some("SELECT * FROM public.orders LIMIT 100;"));
        assert!(t.sql(cx).is_empty(), "the table query is not in the editor");
        assert!(!t.is_table_query_active());
        assert_eq!(t.title().as_ref(), "orders");
    });
    assert_eq!(tab.read_with(cx, |t, _| t.run_requests().to_vec()), vec!["SELECT * FROM public.orders LIMIT 100;".to_string()]);
    // The grid's bar sets another table query; ⌘0 runs it.
    tab.update(cx, |t, cx| t.set_table_query_sql("SELECT * FROM public.orders WHERE id = 1 LIMIT 100;", cx));
    focus_editor(&tab, cx);
    let key = if cfg!(target_os = "macos") { "cmd-0" } else { "ctrl-0" };
    cx.simulate_keystrokes(key);
    cx.run_until_parked();
    assert_eq!(
        tab.read_with(cx, |t, _| t.run_requests().last().cloned()),
        Some("SELECT * FROM public.orders WHERE id = 1 LIMIT 100;".to_string())
    );
}

#[gpui_kit::test]
fn the_first_edit_creates_query_n_and_autosave_follows(cx: &mut TestAppContext) {
    let conn = Uuid::new_v4();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::new(Some(conn), String::new(), false, window, cx));
    assert!(tab.read_with(cx, |t, _| t.file_path().is_none()));
    focus_editor(&tab, cx);
    cx.simulate_input("SELECT 1;");
    cx.run_until_parked();
    let path = tab.read_with(cx, |t, _| t.file_path().map(|p| p.to_path_buf())).expect("the first edit made a file");
    let name = path.file_name().unwrap().to_string_lossy().to_string();
    assert!(name.starts_with("Query ") && name.ends_with(".sql"), "{name}");
    assert_eq!(tab.read_with(cx, |t, _| t.title().to_string()), name, "the tab is titled with the file name");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 1;");
    cx.simulate_input(" SELECT 2;");
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, cx| t.is_unsaved(cx)), "the dot shows while a save is pending");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(!tab.read_with(cx, |t, cx| t.is_unsaved(cx)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 1; SELECT 2;");
}

#[gpui_kit::test]
fn ask_mode_needs_a_location_then_save_as_adopts_it(cx: &mut TestAppContext) {
    let conn = Uuid::new_v4();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::new(Some(conn), String::new(), false, window, cx));
    cx.update(|_, cx| Scripts::global(cx).update(cx, |s, cx| s.set_save_new_mode(SaveNewMode::Ask, cx)));
    focus_editor(&tab, cx);
    cx.simulate_input("SELECT 3;");
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.file_path().is_none()), "nothing is written in Ask mode");
    assert!(tab.read_with(cx, |t, cx| t.needs_location(cx)));
    assert!(tab.read_with(cx, |t, cx| t.is_unsaved(cx)), "the dot shows until the first save");
    assert_eq!(tab.update(cx, |t, cx| t.save_now(cx)), SaveOutcome::NeedsLocation);
    let path = temp_dir("ask").join("mine.sql");
    assert_eq!(tab.update(cx, |t, cx| t.save_as(path.clone(), cx)), SaveOutcome::Saved);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 3;");
    tab.read_with(cx, |t, cx| {
        assert_eq!(t.file_path(), Some(path.as_path()));
        assert_eq!(t.title().as_ref(), "mine.sql");
        assert!(!t.needs_location(cx));
        assert!(!t.is_unsaved(cx));
    });
    assert_eq!(tab.update(cx, |t, cx| t.save_now(cx)), SaveOutcome::NothingToSave);
}

#[gpui_kit::test]
fn a_change_on_disk_under_pending_edits_asks_and_keep_mine_writes(cx: &mut TestAppContext) {
    let path = temp_dir("disk").join("chargebacks_daily.sql");
    std::fs::write(&path, "SELECT 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    assert_eq!(tab.read_with(cx, |t, _| t.title().to_string()), "chargebacks_daily.sql");
    focus_editor(&tab, cx);
    cx.simulate_input("-- mine\n");
    cx.run_until_parked();
    // Written elsewhere: the tab checks the file once its own writes have
    // landed, and only then asks.
    std::fs::write(&path, "SELECT 99;").unwrap();
    tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Changed("SELECT 99;".into()), cx));
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    tab.read_with(cx, |t, cx| {
        assert!(t.file.as_ref().unwrap().disk_change.is_some(), "the bar asks");
        assert!(t.is_unsaved(cx));
    });
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 99;", "nothing is written while the bar asks");
    tab.update(cx, |t, cx| t.keep_mine(cx));
    cx.run_until_parked();
    let mine = tab.read_with(cx, |t, cx| t.sql(cx));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), mine);
    assert!(!tab.read_with(cx, |t, cx| t.is_unsaved(cx)));
}

/// QA round 3: an edit, then a run straight away (its name written above
/// the statement before the first autosave lands). The watcher can read the
/// file between Jnana's own writes: the text the tab opened with, or one it
/// wrote earlier. None of it is a change made elsewhere: no bar, no stuck
/// dot, and the file ends up holding the tab's text.
fn own_writes_never_ask(tab: &Entity<QueryTab>, path: &std::path::Path, cx: &mut gpui_kit::VisualTestContext) {
    let opened = std::fs::read_to_string(path).unwrap();
    focus_editor(tab, cx);
    cx.simulate_input("select id from orders;");
    cx.run_until_parked();
    let edited = tab.read_with(cx, |t, cx| t.sql(cx));
    // The name a run writes, as one replacement, with no pause.
    tab.update_in(cx, |t, window, cx| {
        t.editor.update(cx, |editor, cx| {
            editor.set_selected_range(0..0, cx);
            editor.replace("-- jnana: Order ids\n", window, cx);
        });
    });
    cx.run_until_parked();
    let named = tab.read_with(cx, |t, cx| t.sql(cx));
    assert!(named.starts_with("-- jnana: Order ids\n"), "{named:?}");
    // Late reads of the file between our writes.
    for stale in [opened.clone(), edited.clone()] {
        tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Changed(stale), cx));
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    }
    // A read the tab cannot place: it checks the file itself, which holds
    // its own text (what it opened with), so it carries on saving.
    tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Changed("select 1; -- half a write".into()), cx));
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    tab.read_with(cx, |t, _| {
        let file = t.file.as_ref().unwrap();
        assert!(file.disk_change.is_none(), "our own writes never show \"changed on disk\"");
        assert!(!file.checking);
    });
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(!tab.read_with(cx, |t, cx| t.is_unsaved(cx)), "no stuck dot");
    assert_eq!(std::fs::read_to_string(path).unwrap(), named, "the file holds the named text");
}

#[gpui_kit::test]
fn a_file_tab_edited_and_run_at_once_never_reports_its_own_writes(cx: &mut TestAppContext) {
    let path = temp_dir("own-file").join("Query 2 (2).sql");
    std::fs::write(&path, "select 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    own_writes_never_ask(&tab, &path, cx);
}

#[gpui_kit::test]
fn a_scratch_tab_edited_and_run_at_once_never_reports_its_own_writes(cx: &mut TestAppContext) {
    let path = temp_dir("own-scratch").join(format!("{}.sql", Uuid::new_v4()));
    std::fs::write(&path, "select 2;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    tab.update(cx, |t, cx| {
        t.set_custom_title(Some("Shop Postgres scratch".into()), cx);
        t.set_scratch(true);
    });
    own_writes_never_ask(&tab, &path, cx);
}

#[gpui_kit::test]
fn a_scratch_file_is_named_by_its_connection_on_the_disk_bar(cx: &mut TestAppContext) {
    let path = temp_dir("scratch-bar").join(format!("{}.sql", Uuid::new_v4()));
    std::fs::write(&path, "select 3;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    tab.update(cx, |t, cx| {
        t.set_custom_title(Some("Shop Postgres scratch".into()), cx);
        t.set_scratch(true);
    });
    focus_editor(&tab, cx);
    cx.simulate_input("-- mine\n");
    cx.run_until_parked();
    std::fs::write(&path, "select 99;").unwrap();
    tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Changed("select 99;".into()), cx));
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.file.as_ref().unwrap().disk_change.is_some()), "written elsewhere: the bar asks");
    assert_eq!(tab.read_with(cx, |t, _| t.file_display_name().to_string()), "Shop Postgres scratch", "never the id");
    // Keep mine takes the bar away.
    tab.update(cx, |t, cx| t.keep_mine(cx));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.file.as_ref().unwrap().disk_change.is_none()));
}

#[gpui_kit::test]
fn a_change_on_disk_without_edits_reloads_quietly(cx: &mut TestAppContext) {
    let path = temp_dir("quiet").join("q.sql");
    std::fs::write(&path, "SELECT 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Changed("SELECT 1;\nSELECT 2;".into()), cx));
    cx.run_until_parked();
    tab.read_with(cx, |t, cx| {
        assert_eq!(t.sql(cx), "SELECT 1;\nSELECT 2;");
        assert_eq!(t.statement_count(), 2);
        assert!(!t.is_unsaved(cx));
        assert_eq!(t.save_state(cx), Some(SaveState::Saved));
    });
}

#[gpui_kit::test]
fn a_header_for_a_table_that_is_gone_opens_a_query_tab(cx: &mut TestAppContext) {
    setup(cx);
    // Without a schema snapshot the header is trusted: a table tab.
    let path = temp_dir("header").join("orders.sql");
    std::fs::write(&path, "-- jnana: table-tab connection=x database=shop table=public.orders\nSELECT 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = cx.add_window_view(move |window, cx| QueryTab::open_file(file, conn, window, cx));
    cx.run_until_parked();
    // No profile for this connection: the header's connection does not
    // match, so it opens as a regular script with the header in the text.
    tab.read_with(cx, |t, cx| {
        assert!(!t.is_table_tab());
        assert!(t.sql(cx).starts_with("-- jnana: table-tab"));
        assert_eq!(t.title().as_ref(), "orders.sql");
    });
}

#[gpui_kit::test]
fn a_script_jnana_named_asks_for_its_name_and_renaming_moves_pending_text(cx: &mut TestAppContext) {
    let conn = Uuid::new_v4();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::new(Some(conn), String::new(), false, window, cx));
    focus_editor(&tab, cx);
    cx.simulate_input("SELECT 1;");
    cx.run_until_parked();
    let given = tab.read_with(cx, |t, _| t.file_path().map(|p| p.to_path_buf())).expect("the first edit made a file");
    assert!(tab.read_with(cx, |t, _| t.needs_name()), "Jnana chose `{}`", given.display());
    // An edit still waiting for autosave when the name is confirmed.
    cx.simulate_input(" SELECT 2;");
    let moved = tab.update(cx, |t, cx| t.rename_file("daily", cx)).expect("renamed");
    let named = given.with_file_name("daily.sql");
    assert_eq!(moved, Some((given.clone(), named.clone())));
    tab.read_with(cx, |t, _| {
        assert_eq!(t.file_path(), Some(named.as_path()));
        assert_eq!(t.title().as_ref(), "daily.sql");
        assert!(!t.needs_name(), "the name is the user's now");
    });
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(!given.exists(), "nothing is left under the old name");
    assert_eq!(std::fs::read_to_string(&named).unwrap(), "SELECT 1; SELECT 2;");
    // A taken name is refused; nothing moves.
    std::fs::write(named.with_file_name("taken.sql"), "").unwrap();
    let refused = tab.update(cx, |t, cx| t.rename_file("taken", cx));
    assert_eq!(refused, Err("“taken.sql” already exists in this folder.".to_string()));
    assert_eq!(tab.read_with(cx, |t, _| t.file_path().map(|p| p.to_path_buf())), Some(named.clone()));
    // Confirming the same name keeps it.
    assert_eq!(tab.update(cx, |t, cx| t.rename_file("daily", cx)), Ok(None));
}

#[gpui_kit::test]
fn a_name_given_before_the_first_edit_names_the_script(cx: &mut TestAppContext) {
    let conn = Uuid::new_v4();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::new(Some(conn), String::new(), false, window, cx));
    tab.update(cx, |t, cx| t.set_custom_title(Some("Orders report".into()), cx));
    focus_editor(&tab, cx);
    cx.simulate_input("SELECT 1;");
    cx.run_until_parked();
    let path = tab.read_with(cx, |t, _| t.file_path().map(|p| p.to_path_buf())).expect("the first edit made a file");
    assert_eq!(path.file_name().unwrap(), "Orders report.sql");
    tab.read_with(cx, |t, _| {
        assert!(!t.needs_name(), "the user named it");
        assert_eq!(t.title().as_ref(), "Orders report.sql", "titled after its file, as the Scripts tree shows it");
        assert!(t.custom_title().is_none());
    });
}

#[gpui_kit::test]
fn a_tab_follows_its_file_when_renamed_and_keeps_its_text_when_trashed(cx: &mut TestAppContext) {
    let dir = temp_dir("rename");
    let path = dir.join("a.sql");
    std::fs::write(&path, "SELECT 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    let renamed = dir.join("b.sql");
    std::fs::rename(&path, &renamed).unwrap();
    tab.update(cx, |t, cx| t.set_file_path(renamed.clone(), cx));
    assert_eq!(tab.read_with(cx, |t, _| t.title().to_string()), "b.sql");
    focus_editor(&tab, cx);
    cx.simulate_input("-- x\n");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let text = tab.read_with(cx, |t, cx| t.sql(cx));
    assert_eq!(std::fs::read_to_string(&renamed).unwrap(), text, "autosave writes to the new path");
    assert!(!path.exists());
    std::fs::remove_file(&renamed).unwrap();
    tab.update(cx, |t, cx| t.detach_file(cx));
    tab.read_with(cx, |t, cx| {
        assert!(t.file_path().is_none());
        assert_eq!(t.sql(cx), text, "the text stays");
        assert!(!t.title().ends_with(".sql"));
        assert!(t.is_unsaved(cx), "the dot shows");
    });
    // Typing never recreates a trashed file.
    cx.simulate_input("SELECT 2;");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.file_path().is_none()));
    assert!(!renamed.exists());
    assert!(tab.read_with(cx, |t, cx| t.is_unsaved(cx)));
    // An explicit save does (a new script in the Jnana folder).
    assert_eq!(tab.update(cx, |t, cx| t.save_now(cx)), SaveOutcome::Saved);
    let saved = tab.read_with(cx, |t, _| t.file_path().map(|p| p.to_path_buf())).expect("saved anew");
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), tab.read_with(cx, |t, cx| t.sql(cx)));
    assert!(!tab.read_with(cx, |t, cx| t.is_unsaved(cx)));
}

#[gpui_kit::test]
fn a_trashed_table_script_is_not_written_back_by_autosave(cx: &mut TestAppContext) {
    let path = temp_dir("trash-table").join("orders.sql");
    std::fs::write(&path, "SELECT 1;").unwrap();
    let conn = Uuid::new_v4();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::new_table(conn, TableTarget::new("public", "orders"), window, cx));
    // Stand-in for the table script (no profile here, so no Jnana-folder path).
    tab.update(cx, |t, cx| t.attach_file(path.clone(), None, cx));
    std::fs::remove_file(&path).unwrap();
    tab.update(cx, |t, cx| t.detach_file(cx));
    focus_editor(&tab, cx);
    cx.simulate_input("SELECT 5;");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(!path.exists(), "autosave did not recreate the table script");
    tab.read_with(cx, |t, cx| {
        assert!(t.is_table_tab());
        assert!(t.file_path().is_none());
        assert!(t.is_unsaved(cx));
    });
}

#[gpui_kit::test]
fn a_table_script_opened_as_a_file_gets_the_table_query_bar(cx: &mut TestAppContext) {
    setup(cx);
    // No profile here: the connection's name is empty, and so is the
    // header's, so the header is this connection's. No schema snapshot yet:
    // the header is trusted.
    let path = temp_dir("open-table").join("orders.sql");
    std::fs::write(&path, "-- jnana: table-tab connection=\"\" database=shop table=public.orders\nSELECT 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = cx.add_window_view(move |window, cx| QueryTab::open_file(file, conn, window, cx));
    cx.run_until_parked();
    tab.read_with(cx, |t, cx| {
        assert!(t.is_table_tab());
        assert_eq!(t.sql(cx), "SELECT 1;", "the header stays out of the editor");
        assert_eq!(t.title().as_ref(), "orders");
        assert!(t.results_ui.read(cx).table_sql().is_some(), "the grid's table query bar knows the table");
    });
    assert_eq!(
        tab.read_with(cx, |t, _| t.run_requests().to_vec()),
        vec!["SELECT * FROM public.orders LIMIT 100;".to_string()],
        "the table query runs when the tab opens"
    );
}

#[gpui_kit::test]
fn an_unsaved_tab_runs_from_itself_by_title(cx: &mut TestAppContext) {
    use jnana_db::history::RunSource;

    let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, FILE.into(), false, window, cx));
    tab.read_with(cx, |t, cx| {
        assert_eq!(t.run_source(), RunSource::QueryTab { title: "Daily totals".into() });
        let req = t.run_request(cx);
        assert_eq!(req.source, Some(RunSource::QueryTab { title: "Daily totals".into() }));
        assert_eq!(req.source_file, None);
    });
}

#[gpui_kit::test]
fn a_file_tab_runs_from_its_file_and_the_scratch_tab_from_its_scratch_file(cx: &mut TestAppContext) {
    use jnana_db::history::RunSource;

    let path = temp_dir("source").join("a.sql");
    std::fs::write(&path, "SELECT 1;").unwrap();
    let file = path.clone();
    let conn = Uuid::new_v4();
    let (file_tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    file_tab.read_with(cx, |t, cx| {
        assert_eq!(t.run_source(), RunSource::File(path.clone()));
        let req = t.run_request(cx);
        assert_eq!(req.source, Some(RunSource::File(path.clone())));
        assert_eq!(req.source_file.as_deref(), Some(path.as_path()));
    });
    file_tab.update(cx, |t, _| t.set_scratch(true));
    file_tab.read_with(cx, |t, cx| {
        assert!(t.is_scratch());
        assert_eq!(t.run_request(cx).source, Some(RunSource::Scratch(path.clone())));
    });
}

#[gpui_kit::test]
fn a_palette_run_records_the_palette_until_it_is_sent(cx: &mut TestAppContext) {
    use jnana_db::history::RunSource;

    let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, FILE.into(), false, window, cx));
    tab.update(cx, |t, _| t.set_next_run_source(RunSource::Palette));
    tab.read_with(cx, |t, cx| {
        let req = t.run_request(cx);
        assert_eq!(req.source, Some(RunSource::Palette));
        // The tab's own source is unchanged.
        assert_eq!(t.run_source(), RunSource::QueryTab { title: "Daily totals".into() });
    });
    // No connection: nothing is sent, so the palette source stays for the run.
    tab.update_in(cx, |t, window, cx| t.run_statement(window, cx));
    assert_eq!(tab.read_with(cx, |t, cx| t.run_request(cx).source), Some(RunSource::Palette));
}

/// The labels of the menu items drawn in the window.
fn menu_items(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.find_all_by_role(gpui_kit::Role::MenuItem).iter().filter_map(|e| e.label().map(str::to_string)).collect()
    })
}

#[gpui_kit::test]
fn right_clicking_a_result_cell_opens_the_cell_menu(cx: &mut TestAppContext) {
    let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, "SELECT id, name FROM t".into(), false, window, cx));
    let events = rows(0, "SELECT id, name FROM t", &[("id", "int4"), ("name", "text")], &[&[Some("1"), Some("Ada")], &[Some("2"), None]], false);
    tab.update_in(cx, |t, window, cx| t.replay_run(Engine::Postgres, 1, events, window, cx));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.context_menu.is_none()));
    // Table column 0 holds the row numbers: column 2 is Ada's name.
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.within("results-grid").right_click(gpui_kit::ElementId::Name("table-cell-0:2".into()), cx);
    });
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.context_menu.is_some()), "the cell menu opens");
    let items = menu_items(cx);
    assert!(items.iter().any(|i| i == "Copy value"), "{items:?}");
    assert!(items.iter().any(|i| i == "Pin column"), "{items:?}");
}

#[gpui_kit::test]
fn the_column_menu_offers_the_pin_and_pins_its_own_column(cx: &mut TestAppContext) {
    let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, "SELECT id, name FROM t".into(), false, window, cx));
    let events = rows(0, "SELECT id, name FROM t", &[("id", "int4"), ("name", "text")], &[&[Some("1"), Some("Ada")]], false);
    tab.update_in(cx, |t, window, cx| t.replay_run(Engine::Postgres, 1, events, window, cx));
    cx.run_until_parked();
    // The ⌄ of the name column (data column 1).
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.within("results-grid").click(("column-menu", 1usize), cx);
    });
    cx.run_until_parked();
    let items = menu_items(cx);
    assert!(items.iter().any(|i| i == "Pin column"), "{items:?}");
    let pinned = |cx: &mut VisualTestContext| {
        tab.read_with(cx, |t, cx| t.selected_table().map(|table| table.read(cx).delegate().is_pinned(1)))
    };
    assert_eq!(pinned(cx), Some(false));
    cx.update(|window, cx| {
        window.render_frame(cx);
        let item = window.find_all_by_label("Pin column").into_iter().find(|e| e.visible()).expect("Pin column is drawn");
        let at = item.bounds().center();
        window.pointer_move(at, None, cx);
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    });
    cx.run_until_parked();
    assert_eq!(pinned(cx), Some(true), "the header's own column is pinned");
}

#[gpui_kit::test]
fn show_history_needs_a_connection_and_a_statement(cx: &mut TestAppContext) {
    // No connection (and so no engine): nothing to show.
    let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, FILE.into(), false, window, cx));
    assert_eq!(tab.read_with(cx, |t, cx| t.history_target(cx)), None);
}

// --- Suggestions in the editor (phase 13b): the key table -------------------

mod suggestions {
    use super::*;
    use crate::suggest::{Cont, Found, Recent, Row, Word, first_word_end};

    const WHERE: &str = "select id, total from orders where ";
    const PAID: &str = "status = 'paid' and placed_at >= now()";

    fn text(tab: &Entity<QueryTab>, cx: &mut VisualTestContext) -> String {
        tab.read_with(cx, |t, cx| t.editor().read(cx).value().to_string())
    }

    fn cont(insert: &str, strong: bool) -> Cont {
        Cont { insert: insert.into(), first_word: 0..first_word_end(insert), strong, dominant: true, time: Some("07:12".into()) }
    }

    /// A tab holding `sql`, the caret at its end, the editor focused and
    /// `found` suggested there.
    fn suggested<'a>(cx: &'a mut TestAppContext, sql: &str, prefix: &str, found: Found) -> (Entity<QueryTab>, &'a mut VisualTestContext) {
        let sql = sql.to_string();
        let end = sql.len();
        let (tab, cx) = open(cx, move |window, cx| QueryTab::new(None, sql, false, window, cx));
        move_cursor_to(&tab, end, cx);
        focus_editor(&tab, cx);
        tab.update(cx, |t, cx| t.show_suggestions_for_test(prefix, found, cx));
        cx.run_until_parked();
        (tab, cx)
    }

    fn segment(statement_end: usize) -> Found {
        Found {
            continuations: vec![cont(PAID, true), cont("customer_id = 42", false)],
            recent: vec![Recent { sql: "select * from customers".into(), name: Some("All customers".into()), hits: vec![], time: None }],
            statement: 0..statement_end,
            ..Found::default()
        }
    }

    const TAKE_ALL: &str = if cfg!(target_os = "macos") { "cmd-right" } else { "ctrl-right" };

    #[gpui_kit::test]
    fn tab_takes_one_word_and_take_all_the_rest(cx: &mut TestAppContext) {
        let (tab, cx) = suggested(cx, WHERE, "", segment(WHERE.len()));
        assert!(tab.read_with(cx, |t, _| t.suggestions().grey().is_some()), "history leads with grey text");
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        assert_eq!(text(&tab, cx), format!("{WHERE}status"));
        cx.simulate_keystrokes(TAKE_ALL);
        cx.run_until_parked();
        assert_eq!(text(&tab, cx), format!("{WHERE}{PAID}"));
    }

    #[gpui_kit::test]
    fn right_at_a_line_end_takes_all(cx: &mut TestAppContext) {
        let (tab, cx) = suggested(cx, WHERE, "", segment(WHERE.len()));
        cx.simulate_keystrokes("right");
        cx.run_until_parked();
        assert_eq!(text(&tab, cx), format!("{WHERE}{PAID}"));
    }

    #[gpui_kit::test]
    fn without_suggestions_tab_and_arrows_reach_the_editor(cx: &mut TestAppContext) {
        let (tab, cx) = suggested(cx, WHERE, "", Found { statement: 0..WHERE.len(), ..Found::default() });
        assert!(tab.read_with(cx, |t, _| t.suggestions().is_empty()));
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        let after = text(&tab, cx);
        assert!(after.len() > WHERE.len() && !after.contains("status"), "Tab indents: {after:?}");
    }

    #[gpui_kit::test]
    fn down_chooses_up_gives_the_caret_back_and_enter_inserts(cx: &mut TestAppContext) {
        let (tab, cx) = suggested(cx, WHERE, "", segment(WHERE.len()));
        cx.simulate_keystrokes("down down");
        cx.run_until_parked();
        assert_eq!(tab.read_with(cx, |t, _| t.suggestions().chosen()), Some(1));
        cx.simulate_keystrokes("up up");
        cx.run_until_parked();
        assert_eq!(tab.read_with(cx, |t, _| t.suggestions().chosen()), None, "the caret again");
        assert_eq!(text(&tab, cx), WHERE, "the arrows never moved the caret");
        cx.simulate_keystrokes("down down enter");
        cx.run_until_parked();
        assert_eq!(text(&tab, cx), format!("{WHERE}customer_id = 42"));
        assert!(tab.read_with(cx, |t, _| t.suggestions().rows().is_empty()), "the list is done");
    }

    #[gpui_kit::test]
    fn a_chosen_whole_query_replaces_the_statement(cx: &mut TestAppContext) {
        let sql = format!("select 1;\n{WHERE}");
        let first = "select 1;\n".len();
        let mut found = segment(sql.len());
        found.statement = first..sql.len();
        let (tab, cx) = suggested(cx, &sql, "", found);
        cx.simulate_keystrokes("down down down");
        cx.run_until_parked();
        assert!(tab.read_with(cx, |t, _| t.suggestions().chosen_row().is_some_and(Row::is_query)));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(text(&tab, cx), "select 1;\nselect * from customers");
    }

    #[gpui_kit::test]
    fn escape_unchooses_then_hides_the_list_then_the_grey_text(cx: &mut TestAppContext) {
        let (tab, cx) = suggested(cx, WHERE, "", segment(WHERE.len()));
        cx.simulate_keystrokes("down escape");
        cx.run_until_parked();
        tab.read_with(cx, |t, _| {
            assert_eq!(t.suggestions().chosen(), None);
            assert!(!t.suggestions().rows().is_empty());
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        tab.read_with(cx, |t, _| {
            assert!(t.suggestions().rows().is_empty());
            assert!(t.suggestions().grey().is_some());
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(tab.read_with(cx, |t, _| t.suggestions().is_empty()));
        assert_eq!(text(&tab, cx), WHERE);
    }

    #[gpui_kit::test]
    fn mid_word_the_top_word_leads_and_tab_completes_it(cx: &mut TestAppContext) {
        let sql = "select * from ord";
        let start = sql.len() - 3;
        let found = Found {
            words: vec![
                Word { insert: "orders".into(), kind: "table · often used".into(), start },
                Word { insert: "order_items".into(), kind: "table".into(), start },
            ],
            continuations: vec![cont("orders o join customers c on c.id = o.customer_id", false)],
            statement: 0..sql.len(),
            ..Found::default()
        };
        let (tab, cx) = suggested(cx, sql, "ord", found);
        tab.read_with(cx, |t, _| {
            assert_eq!(t.suggestions().grey().map(|g| g.text().to_string()), Some("ers".into()));
            assert!(t.suggestions().rows()[0].is_word(), "words lead mid-word");
        });
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        assert_eq!(text(&tab, cx), "select * from orders");
    }

    #[gpui_kit::test]
    fn mid_line_there_is_no_grey_text_and_tab_reaches_the_editor(cx: &mut TestAppContext) {
        let sql = format!("{WHERE} -- note");
        let (tab, cx) = open(cx, {
            let sql = sql.clone();
            move |window, cx| QueryTab::new(None, sql, false, window, cx)
        });
        move_cursor_to(&tab, WHERE.len(), cx);
        focus_editor(&tab, cx);
        tab.update(cx, |t, cx| t.show_suggestions_for_test("", segment(sql.len()), cx));
        assert!(tab.read_with(cx, |t, _| t.suggestions().grey().is_none()));
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        let after = text(&tab, cx);
        assert!(!after.contains("status"), "no suggestion taken: {after:?}");
        // The editor took the Tab itself (an indent), the line kept as typed.
        assert_ne!(after, sql, "Tab reached the editor");
        assert!(after.ends_with(" -- note") && after.contains(WHERE.trim_end()), "{after:?}");
    }

    #[gpui_kit::test]
    fn a_run_closes_the_list_and_the_grey_text(cx: &mut TestAppContext) {
        let (tab, cx) = suggested(cx, WHERE, "", segment(WHERE.len()));
        assert!(tab.read_with(cx, |t, _| !t.suggestions().is_empty()));
        cx.dispatch_action(jnana_ui::actions::RunStatement);
        cx.run_until_parked();
        assert!(tab.read_with(cx, |t, _| t.suggestions().is_empty()), "closed on run");
        tab.update(cx, |t, cx| t.show_suggestions_for_test("", segment(WHERE.len()), cx));
        cx.dispatch_action(jnana_ui::actions::RunScript);
        cx.run_until_parked();
        assert!(tab.read_with(cx, |t, _| t.suggestions().is_empty()), "closed on run script");
    }

    #[gpui_kit::test]
    fn the_focus_out_handler_closes_the_suggestions(cx: &mut TestAppContext) {
        // Tests the handler, not the wiring: the editor's focus-out listener
        // calls it, but a test window does not deliver focus-out events (the
        // wiring was checked in the real app on :97).
        let (tab, cx) = suggested(cx, WHERE, "", segment(WHERE.len()));
        assert!(tab.read_with(cx, |t, _| !t.suggestions().is_empty()));
        tab.update(cx, |t, cx| t.on_editor_focus_out(cx));
        cx.run_until_parked();
        assert!(tab.read_with(cx, |t, _| t.suggestions().is_empty()), "closed on blur");
    }

    #[gpui_kit::test]
    fn clearing_history_drops_the_rows_shown_from_it(cx: &mut TestAppContext) {
        let (tab, cx) = suggested(cx, WHERE, "", segment(WHERE.len()));
        assert!(tab.read_with(cx, |t, _| !t.suggestions().is_empty()));
        // Another connection's history: this tab (no connection) keeps its rows.
        cx.update(|_, cx| jnana_ui::HistoryCleared::notify(Some(uuid::Uuid::new_v4()), cx));
        cx.run_until_parked();
        assert!(tab.read_with(cx, |t, _| !t.suggestions().is_empty()), "kept: not this tab's history");
        // All history: the rows go.
        cx.update(|_, cx| jnana_ui::HistoryCleared::notify(None, cx));
        cx.run_until_parked();
        assert!(tab.read_with(cx, |t, _| t.suggestions().is_empty()), "dropped with the history");
    }

    #[gpui_kit::test]
    fn a_row_click_inserts_after_focus_out_cleared_the_list(cx: &mut TestAppContext) {
        // Review M3: a mouse-down on the list blurs the editor, whose
        // focus-out clears the model before the click lands. The row's click
        // carries its edit and the text and caret it is for, so it still
        // inserts; a click for text that changed since does nothing.
        let (tab, cx) = suggested(cx, WHERE, "", segment(WHERE.len()));
        let (effect, at) = tab.read_with(cx, |t, cx| {
            let editor = t.editor().read(cx);
            (t.suggestions().insert_row(0).expect("a row"), (editor.value().to_string(), editor.cursor()))
        });
        tab.update(cx, |t, cx| t.on_editor_focus_out(cx));
        assert!(tab.read_with(cx, |t, _| t.suggestions().is_empty()), "the blur cleared the list");
        let stale = (format!("{WHERE}x"), at.1);
        tab.update_in(cx, |t, window, cx| t.click_suggestion(effect.clone(), &stale, window, cx));
        assert_eq!(text(&tab, cx), WHERE, "a click for other text does nothing");
        tab.update_in(cx, |t, window, cx| t.click_suggestion(effect, &at, window, cx));
        cx.run_until_parked();
        let after = text(&tab, cx);
        assert_ne!(after, WHERE, "the row was inserted");
    }
}

// ---------------------------------------------------------------------------
// #111: the Commit bar under an agent's strip
// ---------------------------------------------------------------------------

/// A connection that confirms commits, simulated, with its first session
/// holding transaction 1: one counted UPDATE, or (14n) writes the server
/// holds that the parser could not count.
fn confirming_connection_with_txn(cx: &mut TestAppContext, uncounted: bool) -> Uuid {
    use jnana_db::{ConnectionProfile, Epoch, Link, SessionEvent, SessionSnapshot, TxnId, TxnInfo, TxnOrigin, Writes};
    setup(cx);
    let mut profile = ConnectionProfile::new(Engine::Postgres);
    profile.name = "shop".into();
    profile.confirm_commits = true;
    let id = profile.id;
    cx.update(|cx| {
        crate::txn::Transactions::ensure(cx);
        // In memory only: every test of this process shares the config
        // folder, and `jnana_connections::init` connects the first saved
        // profile, which would put another test's connection work on the
        // jnana-db thread (non-deterministic).
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx));
    });
    cx.run_until_parked();
    let now = std::time::Instant::now();
    let writes = if uncounted { Writes::for_test(Vec::new()).with_uncounted() } else { Writes::for_test(vec!["UPDATE orders SET status = 'paid' WHERE id = 7".into()]) };
    let info = TxnInfo {
        id: TxnId::for_test(1),
        epoch: Epoch::FIRST,
        opened_by: if uncounted { TxnOrigin::Implicit } else { TxnOrigin::Confirming },
        opened_at: now,
        last_activity: now,
        deadline: Some(now + Duration::from_secs(300)),
        writes,
        rows_changed: if uncounted { 0 } else { 1 },
    };
    let state = SessionSnapshot { rev: 1, link: Link::Connected, txn: Some(info), running: None, latency: None, epoch: Epoch::FIRST, not_restored: vec![] };
    cx.update(|cx| {
        jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.simulate_session(id, cx);
            c.push_session_events(id, vec![SessionEvent::TxnOpened(TxnId::for_test(1)), SessionEvent::State(state)], cx);
        })
    });
    cx.run_until_parked();
    id
}

/// A query tab with an agent's strip above its editor still shows the
/// Commit bar after a write, counted or not.
fn commit_bar_shows_with_an_agent_strip(cx: &mut TestAppContext, uncounted: bool) {
    let id = confirming_connection_with_txn(cx, uncounted);
    let (tab, cx) = cx.add_window_view(move |window, cx| QueryTab::new(Some(id), "UPDATE orders SET status = 'paid' WHERE id = 7;".into(), false, window, cx));
    tab.update(cx, |t, cx| t.set_agent_strip(Some(("Claude", Some(3), "is working in this file with you. Its edits are undone with ⌘Z.")), cx));
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("query-agent-strip").is_some(), "the agent's strip shows");
        let strip = window.try_find("commit-strip").expect("the Commit bar shows under the agent's strip");
        let label = strip.label().unwrap_or_default().to_string();
        let expected = if uncounted { "writes not counted" } else { "UPDATE changed 1 row" };
        assert!(label.starts_with("Not committed yet.") && label.contains(expected), "{label}");
        assert!(window.try_find("commit-strip-commit").is_some() && window.try_find("commit-strip-rollback").is_some());
    });
}

#[gpui_kit::test]
fn the_commit_bar_shows_under_an_agent_strip_after_a_counted_write(cx: &mut TestAppContext) {
    commit_bar_shows_with_an_agent_strip(cx, false);
}

#[gpui_kit::test]
fn the_commit_bar_shows_under_an_agent_strip_after_an_uncounted_write(cx: &mut TestAppContext) {
    commit_bar_shows_with_an_agent_strip(cx, true);
}
