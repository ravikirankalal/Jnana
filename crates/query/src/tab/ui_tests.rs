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
use gpui_kit::{AppContext as _, Entity, EntityInputHandler as _, Focusable as _, TestAppContext, VisualTestContext};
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

pub(super) fn setup(cx: &mut TestAppContext) {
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

/// Gives the keyboard to the tab (a table tab has no editor).
fn focus_tab(tab: &Entity<QueryTab>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| tab.read(cx).focus_handle(cx).focus(window, cx));
    cx.run_until_parked();
}

fn move_cursor_to(tab: &Entity<QueryTab>, offset: usize, cx: &mut VisualTestContext) {
    let editor = tab.read_with(cx, |t, _| t.editor().clone());
    editor.update(cx, |editor, cx| editor.set_selected_range(offset..offset, cx));
    cx.run_until_parked();
}

/// "Reconnecting…" is what is happening, not a record: once the connect ends
/// it says so, also when no run waits for it any more.
#[gpui_kit::test]
fn a_reconnecting_row_turns_into_what_happened(cx: &mut TestAppContext) {
    use gpui_kit::AppContext as _;
    setup(cx);
    let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
    let id = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let (handle, tab) = cx
        .update(|cx| gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| QueryTab::new(None, "SELECT 1;".into(), false, window, cx))))
        .expect("open the test window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.run_until_parked();
    let registry = |vcx: &mut VisualTestContext| vcx.update(|_, cx| jnana_connections::ConnectionRegistry::global(cx));
    let connections = registry(&mut vcx);
    vcx.update(|_, cx| connections.update(cx, |c, cx| c.fail_for_test(id, "Connection refused", std::time::SystemTime::now(), cx)));
    let rows = |vcx: &mut VisualTestContext| tab.read_with(vcx, |t, _| t.not_sent_notes().into_iter().map(|n| n.title).collect::<Vec<_>>());
    // The run asks for the connection again; the connect is dropped before it
    // can reach anything, and a stand-in session answers instead.
    tab.update_in(&mut vcx, |t, window, cx| {
        t.set_connection(Some(id), cx);
        t.run_statement(window, cx);
        assert!(t.not_sent_notes().iter().any(|n| n.title == "Reconnecting…"), "while it connects");
        jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.cancel_connect(id, cx);
            c.simulate_session(id, cx);
        });
    });
    vcx.run_until_parked();
    let said = rows(&mut vcx);
    assert!(said.contains(&"Reconnected".to_string()) && !said.contains(&"Reconnecting…".to_string()), "{said:?}");
}

/// In a narrow editor the naming note wraps; its mark never stands alone.
#[gpui_kit::test]
fn a_narrow_naming_note_keeps_its_mark_beside_its_words(cx: &mut TestAppContext) {
    use gpui_kit::AppContext as _;
    setup(cx);
    let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
    let id = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    const UNNAMED: &str = "SELECT * FROM orders WHERE status = 'paid';\n\nSELECT * FROM customers;\n";
    let (handle, tab) = cx
        .update(|cx| gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| QueryTab::new(None, UNNAMED.into(), false, window, cx))))
        .expect("open the test window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.run_until_parked();
    vcx.simulate_resize(gpui_kit::size(gpui_kit::px(150.), gpui_kit::px(700.)));
    tab.update_in(&mut vcx, |t, window, cx| {
        t.set_connection(Some(id), cx);
        t.name_queries_in_file(window, cx);
    });
    // The first frame measures the editor, the next draws the narrow note.
    for _ in 0..2 {
        vcx.update(|window, cx| window.render_frame(cx));
        vcx.run_until_parked();
    }
    vcx.update(|window, _| {
        let (note, star, headline) = (window.find("query-name-note").bounds(), window.find("name-note-star").bounds(), window.find("name-note-headline").bounds());
        assert_eq!(star.top(), headline.top(), "on one line: {star:?} {headline:?}");
        assert!(star.right() <= headline.left() && headline.right() <= note.right(), "{star:?} {headline:?} in {note:?}");
    });
}

/// Format, Wrap and Find stand in the editor's corner while it has the
/// keyboard; not outside it, not over the line being typed, not over Find; and
/// a naming note stands left of them.
#[gpui_kit::test]
fn the_editors_tools_stand_in_its_corner_while_it_is_typed_in(cx: &mut TestAppContext) {
    use gpui_kit::AppContext as _;
    setup(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
    let id = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let (handle, tab) = cx
        .update(|cx| gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| QueryTab::new(None, String::new(), false, window, cx))))
        .expect("open the test window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.simulate_resize(gpui_kit::size(gpui_kit::px(700.), gpui_kit::px(700.)));
    // A few frames: what reaches the corner is measured, then drawn.
    let there = |vcx: &mut VisualTestContext| {
        for _ in 0..3 {
            vcx.update(|window, cx| window.render_frame(cx));
            vcx.run_until_parked();
        }
        vcx.update(|window, _| window.try_find("query-editor-tools").is_some())
    };
    let type_in = |vcx: &mut VisualTestContext, text: &str| {
        let text = text.to_string();
        tab.update_in(vcx, |t, window, cx| {
            t.editor().focus_handle(cx).focus(window, cx);
            t.insert_at_cursor(&text, window, cx);
        });
    };
    type_in(&mut vcx, "SELECT 1");
    assert!(there(&mut vcx), "while typing");
    vcx.update(|window, cx| window.blur(cx));
    assert!(!there(&mut vcx), "gone with the keyboard outside the editor");

    type_in(&mut vcx, &" , a_rather_long_column_name".repeat(6));
    assert!(!there(&mut vcx), "the line being typed reaches them");
    type_in(&mut vcx, "\n");
    assert!(there(&mut vcx), "the caret left that line");

    tab.update_in(&mut vcx, |t, window, cx| t.open_find(window, cx));
    assert!(!there(&mut vcx), "Find stands there");

    let (handle, tab) = cx
        .update(|cx| gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| QueryTab::new(None, "SELECT * FROM orders;\n".into(), false, window, cx))))
        .expect("open a second window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.run_until_parked();
    tab.update_in(&mut vcx, |t, window, cx| {
        t.set_connection(Some(id), cx);
        t.editor().focus_handle(cx).focus(window, cx);
        t.name_queries_in_file(window, cx);
    });
    // Down off the named first line, so nothing reaches the corner.
    vcx.simulate_keystrokes("down down down");
    assert!(there(&mut vcx));
    vcx.update(|window, _| {
        let (note, tools) = (window.find("query-name-note").bounds(), window.find("query-editor-tools").bounds());
        assert!(note.right() <= tools.left(), "the note stands left of them: {note:?} {tools:?}");
    });
}

/// The note after naming goes by itself after 6 s; the pointer over it stops
/// that time, and a newer note has its own.
#[gpui_kit::test]
fn the_naming_note_leaves_by_itself(cx: &mut TestAppContext) {
    use gpui_kit::AppContext as _;
    setup(cx);
    let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
    let id = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let (handle, tab) = cx
        .update(|cx| gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| QueryTab::new(None, "SELECT * FROM orders;\n".into(), false, window, cx))))
        .expect("open the test window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.run_until_parked();
    tab.update_in(&mut vcx, |t, window, cx| {
        t.set_connection(Some(id), cx);
        t.name_queries_in_file(window, cx);
    });
    // Where the note is, if it is drawn.
    let note = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        let at = vcx.update(|window, cx| {
            window.render_frame(cx);
            window.try_find("query-name-note").map(|_| window.find("query-name-note").bounds().center())
        });
        vcx.run_until_parked();
        at
    };
    let pass = |vcx: &mut VisualTestContext, ms: u64| {
        vcx.executor().advance_clock(Duration::from_millis(ms));
        vcx.run_until_parked();
    };
    assert!(note(&mut vcx).is_some());
    pass(&mut vcx, 5_900);
    assert!(note(&mut vcx).is_some(), "not yet");
    pass(&mut vcx, 200);
    assert!(note(&mut vcx).is_none(), "gone after 6 s");

    // A second note, while the first's time would still be running, lives its
    // own full time.
    let name_another = |vcx: &mut VisualTestContext, sql: &'static str| {
        tab.update_in(vcx, |t, window, cx| {
            t.replace_lines(1, 0, sql, window, cx).expect("the editor takes it");
            t.name_queries_in_file(window, cx);
        });
    };
    name_another(&mut vcx, "SELECT * FROM customers;");
    assert!(note(&mut vcx).is_some());
    pass(&mut vcx, 4_000);
    name_another(&mut vcx, "SELECT * FROM products;");
    assert!(note(&mut vcx).is_some());
    pass(&mut vcx, 5_000);
    let at = note(&mut vcx).expect("the newer note stays its own 6 s");

    vcx.simulate_mouse_move(at, None, gpui_kit::Modifiers::default());
    pass(&mut vcx, 30_000);
    assert!(note(&mut vcx).is_some(), "kept under the pointer");
    vcx.simulate_mouse_move(gpui_kit::point(gpui_kit::px(1.), gpui_kit::px(600.)), None, gpui_kit::Modifiers::default());
    pass(&mut vcx, 5_900);
    assert!(note(&mut vcx).is_some());
    pass(&mut vcx, 200);
    assert!(note(&mut vcx).is_none(), "let go, it leaves");
}

/// A window that shows a query tab, or not: the tab in front, or behind.
struct Behind {
    tab: Entity<QueryTab>,
    front: bool,
}

impl gpui_kit::Render for Behind {
    fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
        use gpui_kit::{ParentElement as _, Styled as _};
        gpui_kit::div().size_full().children(self.front.then(|| self.tab.clone()))
    }
}

/// A note made in a tab behind waits until the tab is shown, then has its
/// whole 6 s.
#[gpui_kit::test]
fn a_naming_note_behind_waits_until_its_tab_is_shown(cx: &mut TestAppContext) {
    use gpui_kit::AppContext as _;
    setup(cx);
    let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
    let id = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let (handle, host) = cx
        .update(|cx| {
            gpui_kit::open_window(Default::default(), cx, |window, cx| {
                let tab = cx.new(|cx| QueryTab::new(None, "SELECT * FROM orders;\n".into(), false, window, cx));
                cx.new(|_| Behind { tab, front: false })
            })
        })
        .expect("open the test window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.run_until_parked();
    let tab = host.read_with(&vcx, |h, _| h.tab.clone());
    tab.update_in(&mut vcx, |t, window, cx| {
        t.set_connection(Some(id), cx);
        t.name_queries_in_file(window, cx);
    });
    let pass = |vcx: &mut VisualTestContext, ms: u64| {
        vcx.executor().advance_clock(Duration::from_millis(ms));
        vcx.run_until_parked();
    };
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        let there = vcx.update(|window, cx| {
            window.render_frame(cx);
            window.try_find("query-name-note").is_some()
        });
        vcx.run_until_parked();
        there
    };
    pass(&mut vcx, 60_000);
    host.update(&mut vcx, |h, cx| {
        h.front = true;
        cx.notify();
    });
    assert!(shown(&mut vcx), "it waited");
    pass(&mut vcx, 5_900);
    assert!(shown(&mut vcx), "its whole time from now");
    pass(&mut vcx, 200);
    assert!(!shown(&mut vcx));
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
        assert_eq!(t.table_query_sql().as_deref(), Some("SELECT * FROM public.orders LIMIT 1000;"));
        assert!(t.sql(cx).is_empty(), "the table query is not in the editor");
        assert!(!t.is_table_query_active());
        assert_eq!(t.title().as_ref(), "orders");
    });
    assert_eq!(tab.read_with(cx, |t, _| t.run_requests().to_vec()), vec!["SELECT * FROM public.orders LIMIT 1000;".to_string()]);
    // The grid's bar sets another table query; ⌘0 runs it.
    tab.update(cx, |t, cx| t.set_table_query_sql("SELECT * FROM public.orders WHERE id = 1 LIMIT 100;", cx));
    focus_tab(&tab, cx);
    let key = if cfg!(target_os = "macos") { "cmd-0" } else { "ctrl-0" };
    cx.simulate_keystrokes(key);
    cx.run_until_parked();
    assert_eq!(
        tab.read_with(cx, |t, _| t.run_requests().last().cloned()),
        Some("SELECT * FROM public.orders WHERE id = 1 LIMIT 100;".to_string())
    );
    // ⌘↵ runs it too: a table tab has no editor (phase 22, TT15).
    let before = tab.read_with(cx, |t, _| t.run_requests().len());
    let key = if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" };
    cx.simulate_keystrokes(key);
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.run_requests().len()), before + 1, "⌘↵ ran the table query");
}

#[gpui_kit::test]
fn a_failed_table_load_shows_in_place_of_the_grid_with_retry(cx: &mut TestAppContext) {
    let conn = Uuid::new_v4();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::new_table(conn, TableTarget::new("public", "orders"), window, cx));
    let sql = "SELECT * FROM public.orders LIMIT 100;";
    cx.update(|window, cx| {
        tab.update(cx, |t, cx| {
            t.replay_table_run(Engine::Postgres, failed(0, sql, "ERROR: permission denied for table orders"), window, cx)
        })
    });
    cx.run_until_parked();
    let problem = tab.read_with(cx, |t, _| {
        t.load_problem().ok_or_else(|| {
            format!(
                "running {} waiting {} pending {:?} reconnect {} messages {:?}",
                t.running.is_some(),
                t.waiting.is_some(),
                t.pending,
                t.awaiting_reconnect.is_some(),
                t.messages.iter().map(|m| (m.title.clone(), m.problem)).collect::<Vec<_>>()
            )
        })
    });
    let problem = problem.unwrap_or_else(|state| panic!("the failure is shown: {state}"));
    assert_eq!(problem.kind, crate::LoadProblemKind::Failed);
    assert_eq!(problem.title, "Couldn’t load orders");
    assert_eq!(problem.error.as_deref(), Some("ERROR: permission denied for table orders"));
    assert!(tab.read_with(cx, |t, cx| t.table_run_pending(cx)), "Run carries its dot");
    // No commands while no rows are shown: there is nothing to act on.
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("result-commands").is_none() && window.try_find("raw-results").is_none());
        // It ran and failed: Run says so, and the server's words are read out.
        assert_eq!(window.find("table-query-bar-run").label(), Some("Run, the last run failed"));
        assert_eq!(window.find("table-load-error").value(), Some("ERROR: permission denied for table orders"));
    });
    // Retry runs the table query again.
    let before = tab.read_with(cx, |t, _| t.run_requests().len());
    cx.update(|window, cx| tab.update(cx, |t, cx| t.retry_table_load(window, cx)));
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.run_requests().len()), before + 1);
    // An agent can't edit text the user can't see.
    let refused = cx.update(|window, cx| tab.update(cx, |t, cx| t.replace_lines(1, 0, "SELECT 1;", window, cx)));
    assert_eq!(refused.unwrap_err(), crate::tab::TABLE_TAB_HAS_NO_EDITOR);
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
    assert_eq!(tab.read_with(cx, |t, _| t.title().to_string()), name.trim_end_matches(".sql"), "Jnana's own name, as before there was a file");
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
    // An edit taken out again (the Oracle retest's typo): the text is what
    // the file holds, so no dot, even before the pending save lands.
    cx.simulate_input("x");
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, cx| t.is_unsaved(cx)));
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    assert!(!tab.read_with(cx, |t, cx| t.is_unsaved(cx)), "back to the saved text");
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

/// A draft put back over a longer file: the statements are the draft's, and
/// the gutter settles (it looped for ever, at every start). The count is
/// what fails it, not a hang.
#[gpui_kit::test]
fn a_draft_shorter_than_its_file_does_not_loop(cx: &mut TestAppContext) {
    let path = temp_dir("draft").join("orders.sql");
    std::fs::write(&path, "SELECT id, total FROM orders o;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    let editor = tab.read_with(cx, |t, _| t.editor.clone());
    let mut told = 0;
    cx.update(|_, cx| {
        cx.observe(&editor, move |_, _| {
            told += 1;
            assert!(told < 100, "the editor is told of itself for ever");
        })
        .detach();
    });
    // Shorter, as long, longer.
    for draft in ["SELECT id, total FROM orders", "SELECT id, total FROM others o;", "SELECT id, total FROM orders o LIMIT 5;"] {
        tab.update_in(cx, |t, window, cx| t.restore_unwritten(draft.into(), true, window, cx));
        cx.run_until_parked();
        assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), draft);
        assert_eq!(tab.read_with(cx, |t, _| t.cursor_statement_number()), Some(1));
    }
}

/// Neither the autosave nor ⌘S writes over a version the watcher never
/// reported (no watcher runs here): the bar comes, nothing is written.
#[gpui_kit::test]
fn a_write_never_replaces_a_version_nobody_reported(cx: &mut TestAppContext) {
    for plain_save in [false, true] {
        let path = temp_dir("unseen").join("unseen.sql");
        std::fs::write(&path, "select 1;").unwrap();
        let conn = Uuid::new_v4();
        let file = path.clone();
        let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
        focus_editor(&tab, cx);
        cx.simulate_input("-- mine\n");
        cx.run_until_parked();
        std::fs::write(&path, "select 99;").unwrap();
        if plain_save {
            assert!(matches!(tab.update(cx, |t, cx| t.save_now(cx)), SaveOutcome::Failed(_)));
        }
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "select 99;", "plain ⌘S: {plain_save}");
        tab.read_with(cx, |t, cx| {
            assert_eq!(t.disk_version(), Some("select 99;"), "the bar asks");
            assert!(t.is_unsaved(cx));
        });
        // The answer writes.
        tab.update(cx, |t, cx| t.keep_mine(cx));
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), tab.read_with(cx, |t, cx| t.sql(cx)));
    }
}

/// A script that isn't UTF-8 keeps its bytes: neither the autosave, ⌘S,
/// closing nor Save as onto itself writes it; Save as elsewhere writes UTF-8.
#[gpui_kit::test]
fn a_file_that_isnt_utf8_keeps_its_bytes(cx: &mut TestAppContext) {
    const LATIN_1: &[u8] = b"-- Ums\xe4tze f\xfcr M\xe4rz\nselect 1;\n";
    let dir = temp_dir("latin");
    let path = dir.join("umsatz.sql");
    std::fs::write(&path, LATIN_1).unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    assert!(tab.read_with(cx, |t, cx| t.not_utf8() && !t.is_unsaved(cx)));
    focus_editor(&tab, cx);
    cx.simulate_input("x");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(std::fs::read(&path).unwrap(), LATIN_1, "autosave");
    assert!(tab.read_with(cx, |t, cx| t.is_unsaved(cx) && t.holds_text(cx)));
    assert!(matches!(tab.update(cx, |t, cx| t.save_now(cx)), SaveOutcome::Failed(_)));
    assert_eq!(tab.update(cx, |t, cx| t.save_for_close(cx)), Some(crate::NotWritten::NotUtf8));
    assert!(matches!(tab.update(cx, |t, cx| t.save_as(path.clone(), cx)), SaveOutcome::Failed(_)));
    assert_eq!(std::fs::read(&path).unwrap(), LATIN_1);
    let copy = dir.join("umsatz-utf8.sql");
    assert_eq!(tab.update(cx, |t, cx| t.save_as(copy.clone(), cx)), SaveOutcome::Saved);
    assert!(std::fs::read_to_string(&copy).is_ok());
    assert!(tab.read_with(cx, |t, cx| !t.not_utf8() && !t.is_unsaved(cx)));
}

/// A byte order mark is no part of the text, and a save writes it back.
#[gpui_kit::test]
fn a_byte_order_mark_stays_in_the_file_and_out_of_the_text(cx: &mut TestAppContext) {
    let path = temp_dir("bom").join("windows.sql");
    std::fs::write(&path, "\u{feff}select 1;\n").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), "select 1;\n");
    focus_editor(&tab, cx);
    cx.simulate_input("-- x\n");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    let written = std::fs::read_to_string(&path).unwrap();
    assert_eq!(written, format!("\u{feff}{}", tab.read_with(cx, |t, cx| t.sql(cx))));
    assert!(!tab.read_with(cx, |t, cx| t.is_unsaved(cx)));
}

/// Reload takes the file's text, and Undo gives the user's back.
#[gpui_kit::test]
fn undo_brings_the_text_back_after_reload(cx: &mut TestAppContext) {
    let path = temp_dir("undo-reload").join("mine.sql");
    std::fs::write(&path, "select 1;\n").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    focus_editor(&tab, cx);
    cx.simulate_input("-- mine\n");
    cx.run_until_parked();
    let mine = tab.read_with(cx, |t, cx| t.sql(cx));
    std::fs::write(&path, "select 2;\n").unwrap();
    tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Changed("select 2;\n".into()), cx));
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click("disk-reload", cx);
    });
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), "select 2;\n");
    focus_editor(&tab, cx);
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" });
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), mine);
}

/// Undo after Reload brings a badly read text back over a file that reads
/// well by now: it is asked about, never written unasked. A kept text never
/// brings a byte order mark with it; a deleted file is said.
#[gpui_kit::test]
fn a_badly_read_text_undone_back_is_asked_about(cx: &mut TestAppContext) {
    let path = temp_dir("undo-unread").join("names.sql");
    std::fs::write(&path, b"select 'M\xfcller';\n").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    focus_editor(&tab, cx);
    cx.simulate_input("-- x\n");
    cx.run_until_parked();
    std::fs::write(&path, "select 'Müller';\n").unwrap();
    tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Changed("select 'Müller';\n".into()), cx));
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click("disk-reload", cx);
    });
    cx.run_until_parked();
    focus_editor(&tab, cx);
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" });
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "select 'Müller';\n", "not written unasked");
    assert!(tab.read_with(cx, |t, _| t.disk_version().is_some()), "the bar asks");

    tab.update_in(cx, |t, window, cx| t.restore_unwritten("\u{feff}select 3;\n".into(), false, window, cx));
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), "select 3;\n");

    tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Removed, cx));
    assert!(tab.read_with(cx, |t, _| t.file_gone()));
}

/// Another program makes a badly read file UTF-8 under typed text: the tab
/// still holds the badly read letters, so they stay unsendable until Reload
/// or Keep mine.
#[gpui_kit::test]
fn unread_letters_stay_unsent_until_reload_or_keep_mine(cx: &mut TestAppContext) {
    let path = temp_dir("unread-utf8").join("names.sql");
    std::fs::write(&path, b"select 'M\xfcller';\n").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    focus_editor(&tab, cx);
    cx.simulate_input("-- x\n");
    cx.run_until_parked();
    std::fs::write(&path, "select 'Müller';\n").unwrap();
    tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Changed("select 'Müller';\n".into()), cx));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, cx| t.disk_version().is_some() && t.unreadable(&t.sql(cx))));
    tab.update(cx, |t, cx| t.keep_mine(cx));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, cx| !t.unreadable(&t.sql(cx))), "the file holds this text now");
}

/// Another tab of the same file writes back a text this one once held: it is
/// the other's change, not this tab's own.
#[gpui_kit::test]
fn a_text_held_once_and_written_back_by_another_tab_is_taken(cx: &mut TestAppContext) {
    let path = temp_dir("back").join("back.sql");
    std::fs::write(&path, "SELECT 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    focus_editor(&tab, cx);
    cx.simulate_input("-- newer\n");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    // The other tab goes back and saves.
    std::fs::write(&path, "SELECT 1;").unwrap();
    tab.update(cx, |t, cx| t.written_by_another_tab(cx));
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), "SELECT 1;");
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
fn a_file_changed_elsewhere_asks_and_keep_mine_takes_the_bar_away(cx: &mut TestAppContext) {
    let path = temp_dir("disk-bar").join("bar.sql");
    std::fs::write(&path, "select 3;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    focus_editor(&tab, cx);
    cx.simulate_input("-- mine\n");
    cx.run_until_parked();
    std::fs::write(&path, "select 99;").unwrap();
    tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Changed("select 99;".into()), cx));
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(tab.read_with(cx, |t, _| t.file.as_ref().unwrap().disk_change.is_some()), "written elsewhere: the bar asks");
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
    another_program_writes(&tab, &path, "SELECT 1;\nSELECT 2;", cx);
    tab.read_with(cx, |t, cx| {
        assert_eq!(t.sql(cx), "SELECT 1;\nSELECT 2;");
        assert_eq!(t.statement_count(), 2);
        assert!(!t.is_unsaved(cx));
        assert_eq!(t.save_state(cx), Some(SaveState::Saved));
    });
    // Put back as it was (a branch switched back): quiet again.
    another_program_writes(&tab, &path, "SELECT 1;", cx);
    tab.read_with(cx, |t, cx| {
        assert_eq!(t.sql(cx), "SELECT 1;");
        assert!(t.disk_version().is_none());
    });
}

/// Writes `text` over the file and reports it, as the watcher would.
fn another_program_writes(tab: &Entity<QueryTab>, path: &std::path::Path, text: &str, cx: &mut gpui_kit::VisualTestContext) {
    std::fs::write(path, text).unwrap();
    tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Changed(text.into()), cx));
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
}

/// The bar asks, the tab keeps `kept` and the file keeps `found`.
fn asks(tab: &Entity<QueryTab>, path: &std::path::Path, kept: &str, found: &str, cx: &mut gpui_kit::VisualTestContext) {
    tab.read_with(cx, |t, cx| {
        assert_eq!(t.disk_version(), Some(found), "the bar asks");
        assert_eq!(t.sql(cx), kept);
        assert!(t.is_unsaved(cx), "never \"Saved\"");
    });
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(path).unwrap(), found, "nothing is written unasked");
}

/// A tab on "select 1;" with a line typed and saved and another not saved
/// yet, then the first text put back by another program: the bar asks.
/// Returns what was typed.
fn put_back_over_unsaved_text(
    tab: &Entity<QueryTab>,
    path: &std::path::Path,
    cx: &mut gpui_kit::VisualTestContext,
) -> String {
    focus_editor(tab, cx);
    cx.simulate_input("-- mine\n");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    cx.simulate_input("-- more\n");
    cx.run_until_parked();
    let typed = tab.read_with(cx, |t, cx| t.sql(cx));
    another_program_writes(tab, path, "select 1;", cx);
    asks(tab, path, &typed, "select 1;", cx);
    typed
}

fn press_reload(cx: &mut gpui_kit::VisualTestContext) {
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.click("disk-reload", cx);
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn the_bar_goes_when_the_file_holds_the_tabs_text_again(cx: &mut TestAppContext) {
    let path = temp_dir("popped").join("q.sql");
    std::fs::write(&path, "select 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    let typed = put_back_over_unsaved_text(&tab, &path, cx);
    another_program_writes(&tab, &path, &typed, cx);
    tab.read_with(cx, |t, cx| {
        assert!(t.disk_version().is_none() && !t.is_unsaved(cx));
        assert_eq!(t.sql(cx), typed);
    });
}

#[gpui_kit::test]
fn reload_takes_what_the_file_holds_when_pressed(cx: &mut TestAppContext) {
    let path = temp_dir("reload-now").join("q.sql");
    std::fs::write(&path, "select 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    let typed = put_back_over_unsaved_text(&tab, &path, cx);
    // Gone: nothing is taken, and the bar stays.
    std::fs::remove_file(&path).unwrap();
    press_reload(cx);
    tab.read_with(cx, |t, cx| {
        assert_eq!(t.sql(cx), typed, "the tab keeps its text");
        assert!(t.disk_version().is_some());
    });
    // Written again, not yet reported.
    std::fs::write(&path, "select 2;").unwrap();
    press_reload(cx);
    tab.read_with(cx, |t, cx| {
        assert_eq!(t.sql(cx), "select 2;");
        assert!(t.disk_version().is_none() && !t.is_unsaved(cx));
    });
}

#[gpui_kit::test]
fn saving_over_an_earlier_text_put_back_asks(cx: &mut TestAppContext) {
    let path = temp_dir("save-back").join("q.sql");
    std::fs::write(&path, "select 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    focus_editor(&tab, cx);
    cx.simulate_input("-- mine\n");
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    // More typed, not saved yet; the first text is put back, unreported.
    cx.simulate_input("-- more\n");
    cx.run_until_parked();
    std::fs::write(&path, "select 1;").unwrap();
    assert!(matches!(tab.update(cx, |t, cx| t.save_now(cx)), SaveOutcome::Failed(_)));
    let typed = tab.read_with(cx, |t, cx| t.sql(cx));
    asks(&tab, &path, &typed, "select 1;", cx);
}

#[gpui_kit::test]
fn saving_while_a_landed_write_is_not_yet_recorded_does_not_ask(cx: &mut TestAppContext) {
    let path = temp_dir("landed").join("q.sql");
    std::fs::write(&path, "select 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    // Edits that leave the executor alone, so the write can be stopped
    // between landing and being recorded.
    let type_at_cursor = |text: &'static str, cx: &mut gpui_kit::VisualTestContext| {
        tab.update_in(cx, |t, window, cx| t.editor.update(cx, |editor, cx| editor.replace(text, window, cx)));
    };
    type_at_cursor("-- a\n", cx);
    let first = tab.read_with(cx, |t, cx| t.sql(cx));
    tab.update(cx, |t, cx| t.file.as_ref().unwrap().saver.update(cx, |saver, cx| saver.flush(cx)));
    while std::fs::read_to_string(&path).unwrap() != first {
        assert!(cx.executor().tick(), "the write lands");
    }
    type_at_cursor("b", cx);
    assert_eq!(tab.update(cx, |t, cx| t.save_now(cx)), SaveOutcome::Saved);
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    let typed = tab.read_with(cx, |t, cx| t.sql(cx));
    assert!(tab.read_with(cx, |t, cx| t.disk_version().is_none() && !t.is_unsaved(cx)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), typed);
}

/// F54: a letter typed after the switch was decided and before it is made.
#[gpui_kit::test]
fn f54_a_letter_typed_in_the_moment_of_the_switch_is_kept_and_asks(cx: &mut TestAppContext) {
    let path = temp_dir("moment").join("q.sql");
    std::fs::write(&path, "select 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    std::fs::write(&path, "select 2;").unwrap();
    tab.update_in(cx, |t, window, cx| {
        t.on_disk_change(DiskChange::Changed("select 2;".into()), cx);
        t.editor.update(cx, |editor, cx| editor.replace("x", window, cx));
    });
    cx.run_until_parked();
    let typed = tab.read_with(cx, |t, cx| t.sql(cx));
    assert!(typed.contains('x'), "{typed:?}");
    asks(&tab, &path, &typed, "select 2;", cx);
}

/// F54: a dead accent or an input method still composing when the switch is
/// due: it waits, then asks about what was composed.
#[gpui_kit::test]
fn f54_a_switch_waits_for_a_composition_to_end(cx: &mut TestAppContext) {
    let path = temp_dir("composing").join("q.sql");
    std::fs::write(&path, "select 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    std::fs::write(&path, "select 2;").unwrap();
    tab.update_in(cx, |t, window, cx| {
        t.on_disk_change(DiskChange::Changed("select 2;".into()), cx);
        t.editor.update(cx, |editor, cx| editor.replace_and_mark_text_in_range(None, "\u{b4}", None, window, cx));
    });
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    tab.read_with(cx, |t, cx| {
        assert!(t.sql(cx).contains('\u{b4}'), "the composition stands");
        assert!(t.disk_version().is_none());
    });
    tab.update_in(cx, |t, window, cx| {
        t.editor.update(cx, |editor, cx| editor.replace_text_in_range(None, "\u{e9}", window, cx));
    });
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    let typed = tab.read_with(cx, |t, cx| t.sql(cx));
    assert!(typed.contains('\u{e9}'), "{typed:?}");
    asks(&tab, &path, &typed, "select 2;", cx);
}

/// Two reports close together, neither switch made yet: no question.
#[gpui_kit::test]
fn two_switches_at_once_do_not_ask(cx: &mut TestAppContext) {
    let path = temp_dir("twice-quiet").join("q.sql");
    std::fs::write(&path, "select 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    for text in ["select 2;", "select 3;"] {
        std::fs::write(&path, text).unwrap();
        tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Changed(text.into()), cx));
    }
    cx.run_until_parked();
    tab.read_with(cx, |t, cx| {
        assert_eq!(t.sql(cx), "select 3;");
        assert!(t.disk_version().is_none() && !t.is_unsaved(cx));
    });
}

/// F16: typing without a pause is written too, about every 3 s, so that a
/// crash costs the last moments only; the status stays unsaved meanwhile.
#[gpui_kit::test]
fn f16_unbroken_typing_reaches_the_file(cx: &mut TestAppContext) {
    let path = temp_dir("unbroken").join("q.sql");
    std::fs::write(&path, "").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    focus_editor(&tab, cx);
    for i in 1..=40 {
        cx.simulate_input("x");
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        assert_eq!(tab.read_with(cx, |t, cx| t.save_state(cx)), Some(SaveState::Pending), "never Saved between keys ({i})");
        // Never more than 3 s of keys away from the file.
        let written = std::fs::read_to_string(&path).unwrap().len();
        assert!(written + 11 >= i, "key {i}: {written} written");
    }
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "x".repeat(40));
    assert_eq!(tab.read_with(cx, |t, cx| t.save_state(cx)), Some(SaveState::Saved));
}

/// F57: 4 s of typing reaches the file on the way, and all of it is undone
/// without a pause. The tab, looked at at once, is unsaved, and `save` (⌘S,
/// or what closing and quitting do) writes the file.
fn undone_while_typing_is_unsaved(cx: &mut TestAppContext, dir: &str, save: fn(&mut QueryTab, &mut gpui_kit::Context<QueryTab>)) {
    let path = temp_dir(dir).join("q.sql");
    std::fs::write(&path, "select 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    focus_editor(&tab, cx);
    for _ in 0..14 {
        cx.simulate_input("x");
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
    }
    assert_ne!(std::fs::read_to_string(&path).unwrap(), "select 1;", "written on the way");
    for _ in 0..20 {
        if tab.read_with(cx, |t, cx| t.sql(cx)) == "select 1;" {
            break;
        }
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-z" } else { "ctrl-z" });
    }
    assert_eq!(tab.read_with(cx, |t, cx| t.sql(cx)), "select 1;", "all undone");
    assert!(tab.read_with(cx, |t, cx| t.is_unsaved(cx)), "the file holds the longer text");
    tab.update(cx, save);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "select 1;");
}

#[gpui_kit::test]
fn f57_text_undone_while_typing_is_unsaved_and_saved_by_cmd_s(cx: &mut TestAppContext) {
    undone_while_typing_is_unsaved(cx, "undone-save", |t, cx| {
        assert_eq!(t.save_now(cx), SaveOutcome::Saved);
    });
}

#[gpui_kit::test]
fn f57_text_undone_while_typing_is_written_by_closing_and_quitting(cx: &mut TestAppContext) {
    undone_while_typing_is_unsaved(cx, "undone-close", |t, cx| {
        assert!(t.save_for_close(cx).is_none());
    });
}

/// A program that saves by deleting and writing anew, within the watcher's
/// settling time (it reports the new text alone).
#[gpui_kit::test]
fn a_file_made_anew_at_once_reloads_quietly(cx: &mut TestAppContext) {
    let path = temp_dir("anew").join("q.sql");
    std::fs::write(&path, "select 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    std::fs::remove_file(&path).unwrap();
    another_program_writes(&tab, &path, "select 2;", cx);
    tab.read_with(cx, |t, cx| {
        assert_eq!(t.sql(cx), "select 2;");
        assert!(t.disk_version().is_none() && !t.is_unsaved(cx));
    });
}

#[gpui_kit::test]
fn twenty_quick_saves_of_the_tab_never_ask(cx: &mut TestAppContext) {
    let path = temp_dir("twenty").join("q.sql");
    std::fs::write(&path, "select 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    focus_editor(&tab, cx);
    let mut before = "select 1;".to_string();
    for i in 0..20 {
        cx.simulate_input("x");
        // Reports arrive late, about an earlier save or before this one.
        tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Changed(before.clone()), cx));
        // Past the autosave's pause, every other time; else still pending.
        cx.executor().advance_clock(Duration::from_millis(if i % 2 == 0 { 700 } else { 100 }));
        cx.run_until_parked();
        tab.update(cx, |t, cx| t.on_disk_change(DiskChange::Changed(before.clone()), cx));
        assert!(tab.read_with(cx, |t, _| t.disk_version().is_none()), "save {i}");
        before = std::fs::read_to_string(&path).unwrap();
    }
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    let typed = tab.read_with(cx, |t, cx| t.sql(cx));
    assert!(tab.read_with(cx, |t, cx| t.disk_version().is_none() && !t.is_unsaved(cx)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), typed);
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
fn a_comment_names_a_tab_whose_file_jnana_named(cx: &mut TestAppContext) {
    let conn = Uuid::new_v4();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::new(Some(conn), String::new(), false, window, cx));
    focus_editor(&tab, cx);
    cx.simulate_input("-- monthly sales");
    cx.run_until_parked();
    // A later edit, with the file made and never run.
    cx.simulate_input("\nSELECT 1;");
    cx.run_until_parked();
    tab.read_with(cx, |t, _| {
        assert!(t.needs_name(), "Jnana chose the file's name");
        assert_eq!(t.title().as_ref(), "monthly sales");
    });
}

/// Writes `text` into a new tab, then opens the file it made again, as a
/// restart does: the tab's title before and after.
fn titles_before_and_after_reopening(cx: &mut TestAppContext, text: &str) -> (String, String) {
    let conn = Uuid::new_v4();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::new(Some(conn), String::new(), false, window, cx));
    focus_editor(&tab, cx);
    cx.simulate_input(text);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let path = tab.read_with(cx, |t, _| t.file_path().map(|p| p.to_path_buf())).expect("the first edit made a file");
    let before = tab.read_with(cx, |t, _| t.title().to_string());
    let again = cx.update(|window, cx| cx.new(|cx| QueryTab::open_file(path, conn, window, cx)));
    cx.run_until_parked();
    (before, again.read_with(cx, |t, _| t.title().to_string()))
}

#[gpui_kit::test]
fn a_tab_with_no_name_is_called_the_same_after_reopening(cx: &mut TestAppContext) {
    let (before, after) = titles_before_and_after_reopening(cx, "SELECT 1;");
    assert!(before.starts_with("Query ") && !before.ends_with(".sql"), "{before}");
    assert_eq!(after, before);
}

#[gpui_kit::test]
fn a_tab_named_by_its_comment_is_called_the_same_after_reopening(cx: &mut TestAppContext) {
    let (before, after) = titles_before_and_after_reopening(cx, "-- monthly sales\n\nSELECT 1;");
    assert_eq!((before.as_str(), after.as_str()), ("monthly sales", "monthly sales"));
}

#[gpui_kit::test]
fn a_script_led_by_a_named_query_is_called_by_the_name_alone(cx: &mut TestAppContext) {
    let (before, after) = titles_before_and_after_reopening(cx, "-- jnana: Customers\nSELECT 1;\nSELECT 2;");
    assert_eq!((before.as_str(), after.as_str()), ("Customers", "Customers"));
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
fn an_agents_untitled_tab_makes_no_file_until_saved_with_a_path(cx: &mut TestAppContext) {
    let conn = Uuid::new_v4();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::new_agent_untitled(conn, "RaviBot", window, cx));
    tab.read_with(cx, |t, cx| {
        assert!(t.is_agent_untitled());
        assert!(t.title().starts_with("Query "), "{}", t.title());
        assert_eq!(t.line_count(cx), 0);
        assert!(t.file_path().is_none());
    });
    focus_editor(&tab, cx);
    cx.simulate_input("SELECT 1;");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    tab.read_with(cx, |t, cx| {
        assert!(t.file_path().is_none(), "no Query N.sql behind the agent's back");
        assert!(t.needs_location(cx) && t.is_unsaved(cx), "the dot shows; ⌘S asks where");
        assert_eq!(t.line_count(cx), 1);
    });
    assert_eq!(tab.update(cx, |t, cx| t.save_now(cx)), SaveOutcome::NeedsLocation);
    let path = temp_dir("agent-untitled").join("revenue.sql");
    assert_eq!(tab.update(cx, |t, cx| t.save_as(path.clone(), cx)), SaveOutcome::Saved);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "SELECT 1;");
    tab.read_with(cx, |t, _| {
        assert!(!t.is_agent_untitled());
        assert_eq!(t.title().as_ref(), "revenue.sql");
    });
}

#[gpui_kit::test]
fn the_strip_names_a_code_runs_step(cx: &mut TestAppContext) {
    let conn = Uuid::new_v4();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::new_agent_untitled(conn, "RaviBot", window, cx));
    let step = crate::CodeRunStep { run: "c20".into(), step: 3, chip: Some("3 steps · 6 s".into()) };
    tab.update(cx, |t, cx| t.set_code_run_step(Some(step.clone()), cx));
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.code_run_step().cloned()), Some(step));
    assert_eq!(tab.read_with(cx, |t, _| t.code_run_state()), Some("Running code"));
    // The run asks in another tab: this one says so too.
    tab.update(cx, |t, cx| t.set_code_run_waiting(true, cx));
    assert_eq!(tab.read_with(cx, |t, _| t.code_run_state()), Some("Waiting for your OK"));
    tab.update(cx, |t, cx| t.set_code_run_waiting(false, cx));
    assert_eq!(tab.read_with(cx, |t, _| t.code_run_state()), Some("Running code"));
    // The Step chip: the run's step, not the session's counter.
    tab.update(cx, |t, cx| t.set_agent_strip(Some(("RaviBot", Some(12), "is working in this file with you.")), cx));
    assert_eq!(tab.read_with(cx, |t, _| t.strip_step_label()), Some(3));
    tab.update(cx, |t, cx| t.set_code_run_step(None, cx));
    assert_eq!(tab.read_with(cx, |t, _| t.code_run_state()), None);
    assert_eq!(tab.read_with(cx, |t, _| t.strip_step_label()), Some(3), "the ended run's last step stays");
    tab.update(cx, |t, cx| t.set_agent_strip(Some(("RaviBot", Some(13), "is working in this file with you.")), cx));
    assert_eq!(tab.read_with(cx, |t, _| t.strip_step_label()), Some(13), "the agent's next step");
    assert!(tab.read_with(cx, |t, _| t.code_run_step().is_none()));
}

#[gpui_kit::test]
fn the_delete_card_asks_and_esc_is_dont_delete(cx: &mut TestAppContext) {
    use std::cell::RefCell;
    use std::rc::Rc;
    let dir = temp_dir("delete");
    let path = dir.join("old_totals.sql");
    std::fs::write(&path, "SELECT 1;").unwrap();
    let conn = Uuid::new_v4();
    let file = path.clone();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::open_file(file, conn, window, cx));
    let answers: Rc<RefCell<Vec<crate::DeleteAnswer>>> = Rc::default();
    let ask = |answers: &Rc<RefCell<Vec<crate::DeleteAnswer>>>, tab: &Entity<QueryTab>, cx: &mut VisualTestContext| {
        let answers = answers.clone();
        cx.update(|window, cx| {
            tab.update(cx, |t, cx| {
                t.ask_delete("RaviBot", "reports/old_totals.sql", "replaced by monthly_revenue.sql", move |a, _| answers.borrow_mut().push(a), window, cx)
            })
        })
    };
    assert_eq!(ask(&answers, &tab, cx), Ok(()));
    cx.run_until_parked();
    assert_eq!(tab.read_with(cx, |t, _| t.delete_asking().map(str::to_string)), Some("RaviBot".into()));
    assert_eq!(ask(&answers, &tab, cx), Err(crate::DeleteRefusal::AlreadyAsking));
    // Esc while the keyboard is elsewhere (a popover such as AgentDetails,
    // which Esc closes) answers nothing: the card still asks.
    let elsewhere = cx.update(|window, cx| {
        let h = cx.focus_handle();
        h.focus(window, cx);
        h
    });
    cx.run_until_parked();
    cx.dispatch_action(jnana_ui::actions::CancelRun);
    cx.run_until_parked();
    assert!(answers.borrow().is_empty(), "an Esc outside the card is not Don't delete: {:?}", answers.borrow());
    assert_eq!(tab.read_with(cx, |t, _| t.delete_asking().map(str::to_string)), Some("RaviBot".into()));
    assert!(cx.update(|window, cx| !tab.read(cx).delete_esc_answers_for_test(window, cx)));
    drop(elsewhere);
    // Nor from the editor: the card took no focus, and an Esc typed there
    // was not meant for it.
    focus_editor(&tab, cx);
    cx.dispatch_action(jnana_ui::actions::CancelRun);
    cx.run_until_parked();
    assert!(answers.borrow().is_empty(), "an Esc in the editor is not Don't delete: {:?}", answers.borrow());
    // A rename while the card asks: it asks in the new name.
    tab.update(cx, |t, cx| t.rename_agent_strip("OpsBot", cx));
    assert_eq!(tab.read_with(cx, |t, _| t.delete_asking().map(str::to_string)), Some("OpsBot".into()));
    // Back on the card (Don't delete has the keyboard).
    cx.update(|window, cx| tab.update(cx, |t, cx| t.focus_delete_card_for_test(window, cx)));
    cx.run_until_parked();
    // Esc: Don't delete. The file stays.
    cx.dispatch_action(jnana_ui::actions::CancelRun);
    cx.run_until_parked();
    assert_eq!(answers.borrow().as_slice(), [crate::DeleteAnswer::Declined]);
    assert!(tab.read_with(cx, |t, _| t.delete_asking().is_none()));
    assert!(path.exists());
    // Taken back by the app: no answer.
    assert_eq!(ask(&answers, &tab, cx), Ok(()));
    tab.update(cx, |t, cx| t.set_agent_strip(Some(("RaviBot", Some(4), "wants to delete this file. Delete or Don't delete.")), cx));
    tab.update(cx, |t, cx| t.cancel_delete_ask(cx));
    assert_eq!(answers.borrow().last(), Some(&crate::DeleteAnswer::NoAnswer));
    // The strip no longer asks: it says what happened.
    let strip = tab.read_with(cx, |t, _| t.agent_strip_text()).unwrap_or_default();
    assert!(strip.starts_with("Not deleted: ") && !strip.contains("Delete or"), "{strip}");
    // A rename swaps the name only.
    tab.update(cx, |t, cx| t.rename_agent_strip("OpsBot", cx));
    assert_eq!(tab.read_with(cx, |t, _| t.agent_strip_text()), Some(strip.clone()), "the text stays");
    tab.update(cx, |t, cx| t.set_agent_strip(None, cx));
    tab.update(cx, |t, cx| t.rename_agent_strip("OpsBot", cx));
    assert_eq!(tab.read_with(cx, |t, _| t.agent_strip_text()), None, "no strip, nothing shown");
    // Unsaved changes: refused, nothing asked.
    focus_editor(&tab, cx);
    cx.simulate_input("x");
    cx.run_until_parked();
    assert!(matches!(ask(&answers, &tab, cx), Err(crate::DeleteRefusal::UnsavedChanges | crate::DeleteRefusal::UserTyping)));
    assert!(tab.read_with(cx, |t, _| t.delete_asking().is_none()));
}

#[gpui_kit::test]
fn an_agents_step_marks_the_tabs_runs_with_its_note(cx: &mut TestAppContext) {
    let conn = Uuid::new_v4();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::new_agent_untitled(conn, "RaviBot", window, cx));
    assert!(tab.read_with(cx, |t, cx| t.run_request(cx).who.note().is_none()));
    let note = jnana_db::AgentNote { name: "Claude Code".into(), agent_name: Some("RaviBot".into()), ..Default::default() };
    tab.update(cx, |t, _| t.set_agent_note(Some(note.clone())));
    assert_eq!(tab.read_with(cx, |t, cx| t.run_request(cx).who.note()), Some(note));
    tab.update(cx, |t, _| t.set_agent_note(None));
    assert!(tab.read_with(cx, |t, cx| t.run_request(cx).who.note().is_none()));
}

#[gpui_kit::test]
fn an_untitled_tab_has_no_file_to_delete(cx: &mut TestAppContext) {
    let conn = Uuid::new_v4();
    let (tab, cx) = open(cx, move |window, cx| QueryTab::new_agent_untitled(conn, "RaviBot", window, cx));
    let refused = cx.update(|window, cx| tab.update(cx, |t, cx| t.ask_delete("RaviBot", "Query 1", "", |_, _| {}, window, cx)));
    assert_eq!(refused, Err(crate::DeleteRefusal::NoFile));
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
fn a_table_script_opens_as_a_file_tab(cx: &mut TestAppContext) {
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
    // Phase 22: a table tab has no editor and never follows a script, so the
    // script is a file tab holding the text below its header; nothing runs.
    tab.read_with(cx, |t, cx| {
        assert!(!t.is_table_tab());
        assert_eq!(t.sql(cx), "SELECT 1;", "the header stays out of the editor");
        assert_eq!(t.file_path(), Some(path.as_path()));
    });
    assert!(tab.read_with(cx, |t, _| t.run_requests().is_empty()), "nothing runs when it opens");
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
fn a_file_tab_runs_from_its_file(cx: &mut TestAppContext) {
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

/// A query tab's headers are plain until the pointer is at the grid: no ⌄,
/// and nothing moves when it comes.
#[gpui_kit::test]
fn a_query_tab_s_header_gets_its_button_when_pointed_at(cx: &mut TestAppContext) {
    let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, "SELECT id, name FROM t".into(), false, window, cx));
    let events = rows(0, "SELECT id, name FROM t", &[("id", "int4"), ("name", "text")], &[&[Some("1"), Some("Ada")]], false);
    tab.update_in(cx, |t, window, cx| t.replay_run(Engine::Postgres, 1, events, window, cx));
    cx.run_until_parked();
    let header = gpui_kit::ElementId::NamedInteger("sort-header".into(), 1);
    let plain = cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.within("results-grid").try_find("column-menu-1").is_none(), "no ⌄ while plain");
        window.within("results-grid").find(header.clone()).bounds()
    });
    cx.simulate_mouse_move(plain.center(), None, gpui_kit::Modifiers::default());
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(window.within("results-grid").try_find("column-menu-1").is_some(), "pointed at, the ⌄ is there");
        assert_eq!(window.within("results-grid").find(header.clone()).bounds(), plain, "nothing moved");
    });
}

#[gpui_kit::test]
fn the_column_menu_offers_the_pin_and_pins_its_own_column(cx: &mut TestAppContext) {
    let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, "SELECT id, name FROM t".into(), false, window, cx));
    let events = rows(0, "SELECT id, name FROM t", &[("id", "int4"), ("name", "text")], &[&[Some("1"), Some("Ada")]], false);
    tab.update_in(cx, |t, window, cx| t.replay_run(Engine::Postgres, 1, events, window, cx));
    cx.run_until_parked();
    // The ⌄ of the name column (data column 1).
    // The ⌄ shows only while its header is hovered, so the pointer goes there first.
    cx.update(|window, cx| {
        window.render_frame(cx);
        let header = window.within("results-grid").find(gpui_kit::ElementId::NamedInteger("sort-header".into(), 1)).bounds().center();
        window.pointer_move(header, None, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.within("results-grid").click("column-menu-1", cx);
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

// --- Foreign keys over a table tab's rows (phase 33) -------------------------

mod foreign_keys;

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
    connection_with_txn(cx, uncounted, true)
}

/// [`confirming_connection_with_txn`] on a connection that confirms
/// commits or not.
fn connection_with_txn(cx: &mut TestAppContext, uncounted: bool, confirm_commits: bool) -> Uuid {
    use jnana_db::Writes;
    let writes = if uncounted { Writes::for_test(Vec::new()).with_uncounted() } else { Writes::for_test(vec!["UPDATE orders SET status = 'paid' WHERE id = 7".into()]) };
    connection_with_writes(cx, writes, if uncounted { 0 } else { 1 }, uncounted, confirm_commits)
}

/// A connection whose session holds transaction 1 with `writes` (Jnana's
/// BEGIN opened it, or a statement by itself when `implicit`).
fn connection_with_writes(cx: &mut TestAppContext, writes: jnana_db::Writes, rows_changed: u64, implicit: bool, confirm_commits: bool) -> Uuid {
    use jnana_db::{ConnectionProfile, Epoch, Link, SessionEvent, SessionSnapshot, TxnId, TxnInfo, TxnOrigin};
    let uncounted = implicit;
    setup(cx);
    let mut profile = ConnectionProfile::new(Engine::Postgres);
    profile.name = "shop".into();
    profile.confirm_commits = confirm_commits;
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
    let info = TxnInfo {
        id: TxnId::for_test(1),
        epoch: Epoch::FIRST,
        opened_by: if uncounted { TxnOrigin::Implicit } else { TxnOrigin::Confirming },
        opened_at: now,
        last_activity: now,
        deadline: Some(now + Duration::from_secs(300)),
        writes,
        rows_changed,
    };
    let state = SessionSnapshot { rev: 1, link: Link::Connected, txn: Some(info), running: None, latency: None, epoch: Epoch::FIRST, not_restored: vec![], ended: None };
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
        assert!(label.starts_with("Not committed yet:") && label.contains(expected), "{label}");
        assert!(window.try_find("commit-strip-commit").is_some() && window.try_find("commit-strip-rollback").is_some());
    });
}

/// A `CALL` that may have written: the tab holds it for Commit and gives no
/// number of rows.
#[gpui_kit::test]
fn a_call_nobody_can_count_is_held_without_a_row_count(cx: &mut TestAppContext) {
    let writes = jnana_db::Writes::for_test(vec!["CALL refresh_totals()".into()]).with_uncounted();
    let id = connection_with_writes(cx, writes, 0, true, true);
    let (_tab, cx) = cx.add_window_view(move |window, cx| QueryTab::new(Some(id), "CALL refresh_totals();".into(), false, window, cx));
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        let strip = window.try_find("commit-strip").expect("the Commit bar shows");
        let label = strip.label().unwrap_or_default().to_string();
        assert!(label.contains("writes not counted") && !label.contains("changed"), "{label}");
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

/// Board AC: the Commit bar never offers Always allow, for the user's own
/// transaction or an agent's: the user's commits follow the Autocommit
/// tick, an agent's follow its allowed writes.
#[gpui_kit::test]
fn the_commit_strip_offers_no_always_allow(cx: &mut TestAppContext) {
    let id = confirming_connection_with_txn(cx, false);
    let (tab, cx) = cx.add_window_view(move |window, cx| QueryTab::new(Some(id), "UPDATE orders SET status = 'paid' WHERE id = 7;".into(), false, window, cx));
    let key = jnana_connections::SessionKey::new(id, jnana_db::SessionId::FIRST);
    let me = tab.entity_id();
    let record = |cx: &mut VisualTestContext, by: Option<&str>| {
        let run = crate::txn::RunWrites {
            statements: vec!["UPDATE orders SET status = 'paid' WHERE id = 7".into()],
            tab: Some(me),
            by: by.map(str::to_string),
            ..Default::default()
        };
        cx.update(|_, cx| crate::txn::Transactions::ensure(cx).update(cx, |t, cx| t.record(key, run, cx)));
        cx.run_until_parked();
    };
    let always = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("commit-strip-commit").is_some(), "the strip shows");
            window.try_find("commit-strip-always").map(|b| b.label().unwrap_or_default().to_string())
        })
    };
    assert_eq!(always(cx), None, "no run tied to it yet");
    record(cx, None);
    assert_eq!(always(cx), None, "the user's own transaction: Commit and Roll back only");
    record(cx, Some("Claude"));
    assert_eq!(always(cx), None, "an agent's write too");
}

/// Board LK / LN4: an agent waiting on the tab's transaction (its lock
/// wait) is named on the Commit bar with its step; Roll back and Commit
/// stay; clearing it (or the transaction ending) restores the bar.
#[gpui_kit::test]
fn the_commit_bar_names_the_agent_waiting_on_it(cx: &mut TestAppContext) {
    let id = confirming_connection_with_txn(cx, false);
    let (tab, cx) = cx.add_window_view(move |window, cx| QueryTab::new(Some(id), "UPDATE orders SET status = 'paid' WHERE id = 7;".into(), false, window, cx));
    let key = jnana_connections::SessionKey::new(id, jnana_db::SessionId::FIRST);
    let run = crate::txn::RunWrites {
        statements: vec!["UPDATE orders SET status = 'paid' WHERE id = 7".into()],
        tab: Some(tab.entity_id()),
        by: None,
        ..Default::default()
    };
    cx.update(|_, cx| crate::txn::Transactions::ensure(cx).update(cx, |t, cx| t.record(key, run, cx)));
    cx.run_until_parked();
    let bar = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            window.render_frame(cx);
            let label = window.try_find("commit-strip").map(|s| s.label().unwrap_or_default().to_string()).unwrap_or_default();
            assert!(window.try_find("commit-strip-commit").is_some() && window.try_find("commit-strip-rollback").is_some());
            (label, window.try_find("commit-strip-always").is_some())
        })
    };
    let (label, always) = bar(cx);
    assert!(label.starts_with("Not committed yet:") && !always, "{label}");
    tab.update(cx, |t, cx| t.set_commit_waiter(Some("Qa21Bot".into()), Some("Bump row 1".into()), cx));
    assert_eq!(bar(cx), ("Qa21Bot is waiting for your Commit or Roll back · Bump row 1".to_string(), false));
    assert_eq!(tab.read_with(cx, |t, _| t.commit_waiter().map(|(a, s)| (a.to_string(), s.map(|s| s.to_string())))), Some(("Qa21Bot".into(), Some("Bump row 1".into()))));
    tab.update(cx, |t, cx| t.set_commit_waiter(None, None, cx));
    let (label, _) = bar(cx);
    assert!(label.starts_with("Not committed yet:"), "{label}");
}

/// P0 (Oracle retest): with Confirm commits off, an open transaction with
/// writes (an agent's DELETE, say) still shows the Commit bar, so the user
/// can end what the agent waits on; no Always allow there (nothing waits
/// for Commit by rule). Collapsed, the bar stays under the output bar, and
/// the status bar's "Transaction open" opens the panel.
#[gpui_kit::test]
fn an_open_transaction_shows_the_commit_bar_without_confirm_commits(cx: &mut TestAppContext) {
    let id = connection_with_txn(cx, false, false);
    let (tab, cx) = cx.add_window_view(move |window, cx| QueryTab::new(Some(id), "DELETE FROM jnana_q;".into(), false, window, cx));
    let key = jnana_connections::SessionKey::new(id, jnana_db::SessionId::FIRST);
    let me = tab.entity_id();
    let run = crate::txn::RunWrites {
        statements: vec!["UPDATE orders SET status = 'paid' WHERE id = 7".into()],
        tab: Some(me),
        by: Some("Claude Code".into()),
        ..Default::default()
    };
    cx.update(|_, cx| crate::txn::Transactions::ensure(cx).update(cx, |t, cx| t.record(key, run, cx)));
    cx.run_until_parked();
    let found = |cx: &mut VisualTestContext, id: &'static str| {
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
    };
    assert!(found(cx, "commit-strip-commit") && found(cx, "commit-strip-rollback"), "Commit and Roll back show");
    assert!(!found(cx, "commit-strip-always"), "no Always allow where commits don't wait");
    cx.update(|window, cx| {
        window.render_frame(cx);
        // The deadline is the real clock's, so not to the second.
        let clock = window.find("commit-strip-clock").label().unwrap_or_default().to_string();
        assert!(clock.starts_with("Undone in ") && clock.ends_with(" unless you commit"), "{clock}");
        assert_eq!(window.find("commit-strip-clock-keep").label(), Some("Keep open 5 min"));
    });
    tab.update(cx, |t, cx| t.set_panel(super::PanelSize::Collapsed, cx));
    assert!(found(cx, "commit-strip-commit"), "still there with the output collapsed");
    assert!(tab.update(cx, |t, cx| t.show_commit_bar(cx)));
    assert_eq!(tab.read_with(cx, |t, _| t.panel), super::PanelSize::Normal);
}

/// P0 (Postgres retest): a transaction with no writes, here aborted by a
/// failed statement after Jnana's BEGIN, still shows the bar: Roll back
/// (primary) and no Commit; one only begun shows Commit and Roll back.
#[gpui_kit::test]
fn an_empty_or_aborted_transaction_shows_the_bar(cx: &mut TestAppContext) {
    let writes = jnana_db::Writes::for_test(Vec::new()).with_aborted();
    let id = connection_with_writes(cx, writes, 0, false, true);
    let (tab, cx) = cx.add_window_view(move |window, cx| QueryTab::new(Some(id), "SELEC 1;".into(), false, window, cx));
    let found = |cx: &mut VisualTestContext, id: &'static str| {
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
    };
    assert!(found(cx, "commit-strip-rollback"), "Roll back shows");
    assert!(!found(cx, "commit-strip-commit"), "no Commit for an aborted transaction");
    assert!(!found(cx, "commit-strip-always"));
    assert!(tab.update(cx, |t, cx| t.show_commit_bar(cx)));
}

/// Agent status (canvas, approved 9 Dec): the strip carries the app's
/// state chip and ⋯; after a release the strip says the file is the
/// user's again, until an agent works here again.
#[gpui_kit::test]
fn the_agent_strip_gives_way_to_the_released_line(cx: &mut TestAppContext) {
    let id = confirming_connection_with_txn(cx, false);
    let (tab, cx) = cx.add_window_view(move |window, cx| QueryTab::new(Some(id), "SELECT 1;".into(), false, window, cx));
    let shown = |cx: &mut VisualTestContext, id: &'static str| {
        cx.update(|window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
    };
    tab.update(cx, |t, cx| {
        t.set_agent_strip(Some(("Claude Code", None, "is working in this file with you.")), cx);
        t.set_agent_chip(Some(jnana_ui::AgentChip { tone: jnana_ui::AgentTone::Active, text: "Active · 4 s ago".into() }), true, cx);
    });
    assert!(shown(cx, "query-agent-strip") && shown(cx, "query-agent-more"));
    tab.update(cx, |t, cx| t.set_released(Some(("Claude Code", "15:20")), cx));
    assert!(!shown(cx, "query-agent-strip"), "the agent's strip is gone");
    assert!(shown(cx, "query-agent-released"));
    tab.update(cx, |t, cx| t.set_agent_strip(Some(("Claude Code", None, "is working in this file with you.")), cx));
    assert!(shown(cx, "query-agent-strip") && !shown(cx, "query-agent-released"));
}

// ---------------------------------------------------------------------------
// Phase 14 QA: uncommitted grid edits survive a re-query; the agent's view of them
// ---------------------------------------------------------------------------

mod pending_edits {
    use super::*;
    use crate::PendingState;
    use crate::table_query::ResultsControls;

    const SQL: &str = "SELECT * FROM public.users LIMIT 100;";

    /// A table tab on public.users in a real gpui-kit window (dialogs need
    /// its window layers), showing two rows, in edit mode with `id` as the
    /// key and `email` NOT NULL.
    fn editing(cx: &mut TestAppContext) -> (Entity<QueryTab>, Entity<ResultsControls>, VisualTestContext) {
        setup(cx);
        let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
        let id = profile.id;
        cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
        // Every run (the tab's own first run, deferred from `new_table`; ⌘0;
        // a filter after Discard) is answered here, never by a real connect:
        // with a profile in the store, the first run would otherwise connect,
        // and that connect's end wakes the test from the jnana-db thread
        // (the scheduler's "not deterministic" panic, timing-dependent). So
        // the answers are in place before the window's first update ends.
        let (handle, tab) = cx
            .update(|cx| {
                gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                    cx.new(|cx| {
                        let mut tab = QueryTab::new_table(id, TableTarget::new("public", "users"), window, cx);
                        tab.simulate(std::rc::Rc::new(|script: &str, _, _| {
                            Some(jnana_db::Gated::Ran(rows(0, script, &[("id", "int4"), ("email", "text")], &[&[Some("1"), Some("a@x.org")], &[Some("2"), Some("b@x.org")]], false)))
                        }));
                        tab
                    })
                })
            })
            .expect("open the test window");
        let mut vcx = VisualTestContext::from_window(handle, cx);
        vcx.run_until_parked();
        assert_eq!(tab.read_with(&vcx, |t, _| t.run_requests().len()), 1, "the tab's first run");
        let status = vcx.update(|_, cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).status(id));
        assert_eq!(status, jnana_connections::ConnStatus::Idle, "no real connect was started");
        let events = rows(0, SQL, &[("id", "int4"), ("email", "text")], &[&[Some("1"), Some("a@x.org")], &[Some("2"), Some("b@x.org")]], false);
        tab.update_in(&mut vcx, |t, window, cx| t.replay_table_run(Engine::Postgres, events, window, cx));
        let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());
        controls.update_in(&mut vcx, |c, window, cx| {
            c.set_edit_stand_in_for_test(&crate::table_query::StandInEdits::default());
            c.edit_for_test(vec!["id".into()], window, cx);
            c.set_not_null_for_test(vec!["email".into()], cx);
        });
        vcx.run_until_parked();
        (tab, controls, vcx)
    }

    fn shown(vcx: &mut VisualTestContext, id: &'static str) -> bool {
        vcx.update(|window, cx| {
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
    }

    fn pending(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext) -> usize {
        controls.read_with(vcx, |c, cx| c.agent_pending(cx))
    }

    #[gpui_kit::test]
    fn an_agent_reads_the_uncommitted_changes(cx: &mut TestAppContext) {
        let (_tab, controls, mut vcx) = editing(cx);
        controls.update(&mut vcx, |c, cx| c.set_cell_for_test(0, 1, "new@x.org", cx));
        vcx.run_until_parked();
        assert_eq!(pending(&controls, &mut vcx), 1);
        let rows = controls.read_with(&vcx, |c, cx| c.agent_rows(10, cx)).expect("rows");
        assert_eq!(rows.columns, ["id", "email"]);
        assert_eq!(rows.types, ["int4", "text"]);
        assert_eq!(rows.keys, ["id"]);
        assert_eq!(rows.not_null, [false, true]);
        assert_eq!(rows.rows[0][1].as_deref(), Some("new@x.org"), "the new value");
        assert_eq!(rows.pending, [true, false]);
        let changes = controls.read_with(&vcx, |c, cx| c.agent_pending_changes(cx));
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!((change.state, change.row, change.column.as_deref()), (PendingState::Ran, Some(0), Some("email")));
        assert_eq!((change.old.as_deref(), change.new.as_deref()), (Some("a@x.org"), Some("new@x.org")));
    }

    /// The edit strip belongs to the rows: not over Activity, while the query
    /// block is over both.
    #[gpui_kit::test]
    fn the_edit_strip_stays_with_the_rows(cx: &mut TestAppContext) {
        let (tab, _, mut vcx) = editing(cx);
        assert!(shown(&mut vcx, "edit-done") && shown(&mut vcx, "table-query-bar"));
        tab.update_in(&mut vcx, |t, window, cx| t.show_activity(window, cx));
        vcx.run_until_parked();
        assert!(!shown(&mut vcx, "edit-done"), "no strip over Activity");
        assert!(shown(&mut vcx, "table-query-bar"));
    }

    #[gpui_kit::test]
    fn set_to_null_leaves_a_not_null_column_of_a_fetched_row(cx: &mut TestAppContext) {
        let (_tab, controls, mut vcx) = editing(cx);
        assert!(controls.read_with(&vcx, |c, _| c.is_not_null("EMAIL") && !c.is_not_null("id")));
        // Every table column of row 0, after the row numbers and checkboxes.
        controls.update(&mut vcx, |c, cx| (0..4).for_each(|col| c.set_null(0, col, cx)));
        vcx.run_until_parked();
        let changes = controls.read_with(&vcx, |c, cx| c.agent_pending_changes(cx));
        assert!(changes.iter().all(|c| c.column.as_deref() != Some("email")), "{changes:?}");
        assert!(changes.iter().any(|c| c.column.as_deref() == Some("id") && c.new.is_none()), "a nullable column still takes NULL: {changes:?}");
    }

    #[gpui_kit::test]
    fn agent_query_runs_and_keeps_uncommitted_changes(cx: &mut TestAppContext) {
        let (_tab, controls, mut vcx) = editing(cx);
        controls.update(&mut vcx, |c, cx| c.set_cell_for_test(0, 1, "mine", cx));
        vcx.run_until_parked();
        let answer = controls.update_in(&mut vcx, |c, window, cx| c.agent_query(Some((Vec::new(), false)), None, None, window, cx));
        assert_eq!(answer, Ok(()));
        vcx.run_until_parked();
        assert_eq!(pending(&controls, &mut vcx), 1, "the edit is kept");
    }

    /// table_read's note: the table tab says when the rows on show were
    /// fetched. Its load's completion sets it; a refresh that returns the
    /// same rows into the same grid moves it on; a new run's grid has its
    /// own.
    #[gpui_kit::test]
    fn the_table_tab_knows_when_its_rows_were_loaded(cx: &mut TestAppContext) {
        let (tab, controls, mut vcx) = editing(cx);
        let loaded = |vcx: &mut VisualTestContext| controls.read_with(vcx, |c, cx| c.loaded_at(cx));
        let first = loaded(&mut vcx).expect("the load completed");
        std::thread::sleep(std::time::Duration::from_millis(2));
        controls.update(&mut vcx, |c, cx| c.refetch_same_rows_for_test(cx));
        let again = loaded(&mut vcx).expect("still loaded");
        assert!(again > first, "the same rows fetched again: a later time ({first} → {again})");
        // A new run of the table query: its own grid, its own time.
        std::thread::sleep(std::time::Duration::from_millis(2));
        let events = rows(0, SQL, &[("id", "int4"), ("email", "text")], &[&[Some("1"), Some("a@x.org")]], false);
        tab.update_in(&mut vcx, |t, window, cx| t.replay_table_run(Engine::Postgres, events, window, cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
        let rerun = loaded(&mut vcx).expect("the re-run completed");
        assert!(rerun > again, "{again} → {rerun}");
    }

    #[gpui_kit::test]
    fn a_filter_over_uncommitted_changes_runs_and_keeps_them(cx: &mut TestAppContext) {
        let (tab, controls, mut vcx) = editing(cx);
        controls.update(&mut vcx, |c, cx| c.set_cell_for_test(0, 1, "mine", cx));
        vcx.run_until_parked();
        let before = tab.read_with(&vcx, |t, _| t.run_requests().len());
        let email = jnana_db::Column::new("email", "text");
        controls.update_in(&mut vcx, |c, window, cx| c.filter_by_value(&email, Some("b@x.org".into()), false, window, cx));
        vcx.run_until_parked();
        assert_eq!(pending(&controls, &mut vcx), 1, "kept, and nothing is asked");
        assert_eq!(controls.read_with(&vcx, |c, _| c.query().filters.len()), 1);
        assert_eq!(tab.read_with(&vcx, |t, _| t.run_requests().len()), before + 1);
    }
}

// ---------------------------------------------------------------------------
// Phase 14 QA: run_file receipts carry each statement's error and grid
// ---------------------------------------------------------------------------

#[gpui_kit::test]
fn receipts_carry_the_error_and_the_grid(cx: &mut TestAppContext) {
    let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, "SELECT 1;\nSELEC 2;\n".into(), false, window, cx));
    let mut events = rows(0, "SELECT 1", &[("?column?", "int4")], &[&[Some("1")]], false);
    events.extend(failed(1, "SELEC 2", "ERROR 42601: syntax error at or near \"SELEC\"\nPOSITION: 1"));
    tab.update_in(cx, |t, window, cx| t.replay_file_run(Engine::Postgres, events, window, cx));
    let (receipts, _) = tab.read_with(cx, |t, cx| t.output_receipts(cx));
    assert_eq!(receipts.len(), 2);
    assert!(receipts[0].grid.is_some() && receipts[0].error.is_none());
    assert!(receipts[1].grid.is_none());
    let error = receipts[1].error.as_ref().expect("the parsed error");
    assert_eq!(error.sqlstate.as_deref(), Some("42601"));
    assert_eq!(error.position, Some(0));
    assert!(receipts[1].error_text.as_deref().is_some_and(|t| !t.contains("POSITION")), "{:?}", receipts[1].error_text);
}

// ---------------------------------------------------------------------------
// Phase 14: a confirmation stops a file run there; agents see it open
// ---------------------------------------------------------------------------

mod confirmation_stop {
    use super::*;
    use crate::{ConfirmAnswer, QueryTabEvent};
    use jnana_db::{Confirmation, Gated, Reason};

    const FILE: &str = "SELECT 1;\nSELECT 2;\nUPDATE orders SET status = 'x';\nSELECT 4;\nSELECT 5;\n";

    fn unbounded() -> Reason {
        Reason::UnboundedWrite { verb: "UPDATE".into(), table: Some("orders".into()) }
    }

    fn confirmation(reasons: Vec<Reason>) -> Confirmation {
        match Gated::<()>::confirm_for_test(reasons, 7) {
            Gated::NeedsConfirmation(c) => c,
            _ => unreachable!(),
        }
    }

    /// A file tab in a real gpui-kit window (the dialogs need its layers).
    fn file_tab(cx: &mut TestAppContext) -> (Entity<QueryTab>, VisualTestContext) {
        setup(cx);
        let (handle, tab) = cx
            .update(|cx| gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| QueryTab::new(None, FILE.into(), false, window, cx))))
            .expect("open the test window");
        let vcx = VisualTestContext::from_window(handle, cx);
        vcx.run_until_parked();
        (tab, vcx)
    }

    fn click(vcx: &mut VisualTestContext, id: &'static str) {
        vcx.update(|window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        });
        vcx.run_until_parked();
    }

    fn titles(tab: &Entity<QueryTab>, vcx: &VisualTestContext) -> Vec<String> {
        tab.read_with(vcx, |t, _| t.messages().iter().map(|m| m.title.clone()).collect())
    }

    fn update_events() -> Vec<jnana_db::StreamEvent> {
        affected(0, "UPDATE orders SET status = 'x'", 9)
    }

    fn statements_run(tab: &Entity<QueryTab>, vcx: &VisualTestContext) -> Vec<Option<usize>> {
        tab.read_with(vcx, |t, cx| t.output_receipts(cx).0.iter().map(|r| r.statement).collect())
    }

    #[gpui_kit::test]
    fn a_file_run_asks_and_on_yes_runs_that_statement_and_the_rest(cx: &mut TestAppContext) {
        let (tab, mut vcx, sent) = simulated_tab(cx);
        let opened = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = opened.clone();
        vcx.update(|_, cx| {
            cx.subscribe(&tab, move |_, e: &QueryTabEvent, _| {
                if matches!(e, QueryTabEvent::ConfirmOpened) {
                    seen.set(seen.get() + 1);
                }
            })
            .detach()
        });
        tab.update_in(&mut vcx, |t, window, cx| t.run_script(window, cx));
        vcx.run_until_parked();
        // Statements 1 and 2 ran; statement 3 asks, alone.
        let info = tab.read_with(&vcx, |t, _| t.confirming().cloned()).expect("the question is open");
        assert_eq!((info.statement, info.reasons.clone()), (Some(2), vec![unbounded()]));
        assert_eq!(statements_run(&tab, &vcx), [Some(0), Some(1)]);
        // A screen reader is told what is asked.
        vcx.update(|window, cx| {
            window.render_frame(cx);
            assert_eq!(window.find("confirm-title").value(), Some("Run UPDATE on every row of orders?"));
            assert_eq!(window.find("confirm-text").value(), Some("The statement has no WHERE clause, so it changes the whole table."));
        });
        click(&mut vcx, "ok");
        assert_eq!(opened.get(), 1);
        assert_eq!(statements_run(&tab, &vcx), [Some(0), Some(1), Some(2), Some(3), Some(4)], "the file's numbers");
        let sent = sent.borrow().clone();
        assert_eq!(sent.iter().map(|s| (s.1, s.2)).collect::<Vec<_>>(), [(Some(0), false), (Some(2), false), (Some(2), true), (Some(3), false)], "{sent:?}");
        assert_eq!(sent.iter().filter(|s| s.0.contains("SELECT 1")).count(), 1, "nothing runs twice: {sent:?}");
        assert!(tab.read_with(&vcx, |t, _| t.not_run_numbers_for_test().is_empty() && !t.is_running()));
    }

    const TWO_ASK: &str = "SELECT 1;\nUPDATE a SET x = 1;\nSELECT 3;\nUPDATE b SET x = 2;\nSELECT 5;\n";

    #[gpui_kit::test]
    fn a_file_run_asks_again_at_the_next_and_cancel_leaves_the_rest(cx: &mut TestAppContext) {
        let (tab, mut vcx, sent) = simulated_tab_with(cx, TWO_ASK, false);
        tab.update_in(&mut vcx, |t, window, cx| t.run_script(window, cx));
        vcx.run_until_parked();
        click(&mut vcx, "ok");
        let info = tab.read_with(&vcx, |t, _| t.confirming().cloned()).expect("the second question");
        assert_eq!(info.statement, Some(3));
        click(&mut vcx, "cancel");
        assert_eq!(statements_run(&tab, &vcx), [Some(0), Some(1), Some(2)], "what ran stays");
        assert!(!sent.borrow().iter().any(|s| s.0.contains("SELECT 5")), "{:?}", sent.borrow());
        let body = tab.read_with(&vcx, |t, _| t.messages().iter().find(|m| m.title == "Statement 4 wasn’t run").and_then(|m| m.body.clone()));
        assert_eq!(body.as_deref(), Some("Its confirmation was cancelled, so the run stopped there: it and the statement after it weren’t run."));
        assert!(tab.read_with(&vcx, |t, _| t.not_run_numbers_for_test().contains(&5) && !t.is_running()));
    }

    #[gpui_kit::test]
    fn a_confirmed_statement_that_fails_stops_the_file_run(cx: &mut TestAppContext) {
        let (tab, mut vcx, _) = simulated_tab(cx);
        tab.update(&mut vcx, |t, _| {
            t.simulate(std::rc::Rc::new(|script: &str, _: Option<usize>, confirmed: bool| {
                if script.contains("UPDATE") {
                    return Some(if confirmed {
                        Gated::Ran(failed(0, "UPDATE orders SET status = 'x'", "ERROR: no"))
                    } else {
                        Gated::confirm_for_test(vec![unbounded()], 9)
                    });
                }
                let mut events = Vec::new();
                for (i, s) in jnana_db::sql::split_statements(script, Engine::Postgres).iter().enumerate() {
                    events.extend(rows(i, s.trim().trim_end_matches(';'), &[("?column?", "int4")], &[&[Some("1")]], false));
                }
                Some(Gated::Ran(events))
            }))
        });
        tab.update_in(&mut vcx, |t, window, cx| t.run_script(window, cx));
        vcx.run_until_parked();
        click(&mut vcx, "ok");
        assert_eq!(statements_run(&tab, &vcx), [Some(0), Some(1), Some(2)]);
        assert!(titles(&tab, &vcx).contains(&"Script stopped after statement 3 of 5".to_string()), "{:?}", titles(&tab, &vcx));
        assert_eq!(tab.read_with(&vcx, |t, _| t.not_run_numbers_for_test()), [4, 5]);
    }

    /// From a file that isn't UTF-8, a file run stops before the first
    /// statement with a letter that couldn't be read, and says so.
    #[gpui_kit::test]
    fn a_statement_with_unread_letters_is_never_sent(cx: &mut TestAppContext) {
        let (tab, mut vcx, sent) = simulated_tab_with(cx, "SELECT 1;\nSELECT 'M\u{FFFD}ller';\nSELECT 3;", false);
        let path = super::temp_dir("unread").join("names.sql");
        std::fs::write(&path, b"SELECT 1;\nSELECT 'M\xfcller';\nSELECT 3;").unwrap();
        tab.update(&mut vcx, |t, cx| t.attach_file(path.clone(), None, cx));
        tab.update_in(&mut vcx, |t, window, cx| t.run_script(window, cx));
        vcx.run_until_parked();
        assert!(!sent.borrow().is_empty() && sent.borrow().iter().all(|s| s.0.contains("SELECT 1") && !s.0.contains('\u{FFFD}') && !s.0.contains("SELECT 3")), "{:?}", sent.borrow());
        assert!(titles(&tab, &vcx).contains(&"Statement 2 wasn’t sent".to_string()), "{:?}", titles(&tab, &vcx));
        assert!(tab.read_with(&vcx, |t, _| t.not_run_numbers_for_test().contains(&3)));
    }

    #[gpui_kit::test]
    fn a_file_edited_while_its_run_asks_sends_no_more_of_it(cx: &mut TestAppContext) {
        let (tab, mut vcx, sent) = simulated_tab(cx);
        tab.update_in(&mut vcx, |t, window, cx| t.run_script(window, cx));
        vcx.run_until_parked();
        let editor = tab.read_with(&vcx, |t, _| t.editor().clone());
        editor.update(&mut vcx, |editor, cx| editor.set_selected_range(0..0, cx));
        tab.update_in(&mut vcx, |t, window, cx| t.insert_at_cursor("SELECT 0;\n", window, cx));
        vcx.run_until_parked();
        click(&mut vcx, "ok");
        assert!(!sent.borrow().iter().any(|s| s.0.contains("SELECT 4")), "{:?}", sent.borrow());
        assert!(titles(&tab, &vcx).contains(&"The rest of the file wasn’t run".to_string()), "{:?}", titles(&tab, &vcx));
        assert!(tab.read_with(&vcx, |t, _| t.not_run_numbers_for_test().ends_with(&[4, 5]) && !t.is_running()));
    }

    #[gpui_kit::test]
    fn cancelling_the_question_says_it_and_the_rest_were_not_run(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let before = rows(0, "SELECT 1", &[("?column?", "int4")], &[&[Some("1")]], false);
        tab.update_in(&mut vcx, |t, window, cx| {
            t.replay_file_stopped(Engine::Postgres, 1, 3, before, confirmation(vec![unbounded()]), update_events(), window, cx)
        });
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.confirming().is_some()));
        click(&mut vcx, "cancel");
        assert!(tab.read_with(&vcx, |t, _| t.confirming().is_none()));
        assert_eq!(tab.read_with(&vcx, |t, _| t.confirm_answer()), Some(ConfirmAnswer::Cancelled));
        assert!(!tab.read_with(&vcx, |t, _| t.run_requests().iter().any(|r| r == "Confirmed")), "nothing was sent");
        let body = tab.read_with(&vcx, |t, _| t.messages().iter().find(|m| m.title == "Statement 2 wasn’t run").and_then(|m| m.body.clone()));
        assert_eq!(body.as_deref(), Some("Its confirmation was cancelled, so the run stopped there: it and the 3 statements after it weren’t run."));
        assert_eq!(tab.read_with(&vcx, |t, cx| t.output_receipts(cx).0.len()), 1, "statement 1's result stays");
        assert!(!tab.read_with(&vcx, |t, _| t.is_running()));
    }

    #[gpui_kit::test]
    fn an_answer_given_before_sends_it_without_asking_again(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        // The approval card's yes, for statement 3's unbounded UPDATE.
        tab.update(&mut vcx, |t, _| t.set_preconfirmed_for_test(2, vec![unbounded()]));
        tab.update_in(&mut vcx, |t, window, cx| t.replay_confirmation(Engine::Postgres, confirmation(vec![unbounded()]), Some(2), update_events(), window, cx));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.confirming().is_none()), "no dialog");
        assert_eq!(tab.read_with(&vcx, |t, _| t.confirm_answer()), Some(ConfirmAnswer::AnsweredBefore));
        assert!(tab.read_with(&vcx, |t, _| t.run_requests().iter().any(|r| r == "Confirmed")), "sent with the token");
        assert!(vcx.update(|window, cx| {
            window.render_frame(cx);
            window.try_find("ok").is_none()
        }));
        // Another statement, or a reason it didn't cover, still asks.
        tab.update(&mut vcx, |t, _| t.set_preconfirmed_for_test(2, vec![unbounded()]));
        let ddl = Reason::ImplicitCommit { verb: "CREATE TABLE".into(), engine: Engine::MySql };
        tab.update_in(&mut vcx, |t, window, cx| t.replay_confirmation(Engine::Postgres, confirmation(vec![unbounded(), ddl]), Some(2), update_events(), window, cx));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.confirming().is_some()), "asked as usual");
    }

    #[gpui_kit::test]
    fn dbms_output_lands_in_messages_and_the_receipt(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let sql = "BEGIN DBMS_OUTPUT.PUT_LINE('hello'); END;";
        let mut events = affected(0, sql, 0);
        if let Some(jnana_db::StreamEvent::Done { summary, .. }) = events.last_mut() {
            summary.notices = ["hello", "world"]
                .iter()
                .map(|m| jnana_db::Notice { severity: crate::messages::OUTPUT_SEVERITY, message: (*m).into(), detail: None, hint: None })
                .collect();
        }
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Oracle, 1, events, window, cx));
        let output = tab.read_with(&vcx, |t, _| t.messages().iter().find(|m| m.title == "DBMS_OUTPUT").and_then(|m| m.body.clone()));
        assert_eq!(output.as_deref(), Some("hello\nworld"));
        let (receipts, _) = tab.read_with(&vcx, |t, cx| t.output_receipts(cx));
        assert_eq!(receipts[0].output, ["hello", "world"]);
        assert_eq!(receipts[0].notices.len(), 2);
    }

    /// An agent's step waits in the tab: what you run meanwhile is recorded
    /// as yours, and its own run as the agent's.
    #[gpui_kit::test]
    fn your_run_during_an_agents_step_is_not_the_agents(cx: &mut TestAppContext) {
        let (tab, mut vcx, _) = simulated_tab_with(cx, "SELECT 1;", false);
        let note = jnana_db::AgentNote { name: "Claude Code".into(), agent_name: Some("RaviBot".into()), ..Default::default() };
        tab.update(&mut vcx, |t, _| t.set_agent_note(Some(note.clone())));
        tab.update_in(&mut vcx, |t, window, cx| t.run_script(window, cx));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, cx| t.run_request(cx).who.note().is_none()));
        tab.update_in(&mut vcx, |t, window, cx| {
            t.set_next_run_reason(Some("Count".into()));
            t.run_script(window, cx);
        });
        vcx.run_until_parked();
        assert_eq!(tab.read_with(&vcx, |t, cx| t.run_request(cx).who.note()), Some(note));
    }

    /// A file tab on a simulated session (no server) whose runs `simulate`
    /// answers: an UPDATE without WHERE asks until sent with the yes; every
    /// other script runs, one result per statement. Returns what each run
    /// sent: (script, statement, confirmed).
    #[allow(clippy::type_complexity)]
    fn simulated_tab(cx: &mut TestAppContext) -> (Entity<QueryTab>, VisualTestContext, std::rc::Rc<std::cell::RefCell<Vec<(String, Option<usize>, bool)>>>) {
        simulated_tab_with(cx, FILE, false)
    }

    /// [`simulated_tab`] with its own file text, on a connection that
    /// confirms commits or not.
    #[allow(clippy::type_complexity)]
    fn simulated_tab_with(
        cx: &mut TestAppContext,
        text: &str,
        confirm_commits: bool,
    ) -> (Entity<QueryTab>, VisualTestContext, std::rc::Rc<std::cell::RefCell<Vec<(String, Option<usize>, bool)>>>) {
        setup(cx);
        let mut profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
        profile.confirm_commits = confirm_commits;
        let id = profile.id;
        let text = text.to_string();
        cx.update(|cx| {
            crate::txn::Transactions::ensure(cx);
            jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx));
        });
        cx.run_until_parked();
        cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
        cx.run_until_parked();
        let (handle, tab) = cx
            .update(|cx| gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| QueryTab::new(Some(id), text.clone(), false, window, cx))))
            .expect("open the test window");
        let mut vcx = VisualTestContext::from_window(handle, cx);
        let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = sent.clone();
        tab.update(&mut vcx, |t, _| {
            t.simulate(std::rc::Rc::new(move |script: &str, statement: Option<usize>, confirmed: bool| {
                log.borrow_mut().push((script.to_string(), statement, confirmed));
                if script.contains("UPDATE") && !confirmed {
                    return Some(Gated::confirm_for_test(vec![unbounded()], 9));
                }
                let mut events = Vec::new();
                for (i, s) in jnana_db::sql::split_statements(script, Engine::Postgres).iter().enumerate() {
                    let sql = s.trim().trim_end_matches(';').trim();
                    if sql.starts_with("UPDATE") {
                        events.extend(affected(i, sql, 9));
                    } else {
                        events.extend(rows(i, sql, &[("?column?", "int4")], &[&[Some("1")]], false));
                    }
                }
                Some(Gated::Ran(events))
            }))
        });
        vcx.run_until_parked();
        (tab, vcx, sent)
    }

    /// An Oracle tab over `text` whose runs are answered without a server,
    /// and the scripts they send.
    fn oracle_tab(cx: &mut TestAppContext, text: &str) -> (Entity<QueryTab>, VisualTestContext, std::rc::Rc<std::cell::RefCell<Vec<String>>>) {
        setup(cx);
        let profile = jnana_db::ConnectionProfile::new(Engine::Oracle);
        let id = profile.id;
        let text = text.to_string();
        cx.update(|cx| {
            crate::txn::Transactions::ensure(cx);
            jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx));
        });
        cx.run_until_parked();
        cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
        cx.run_until_parked();
        let (handle, tab) = cx
            .update(|cx| gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| QueryTab::new(Some(id), text.clone(), false, window, cx))))
            .expect("open the test window");
        let mut vcx = VisualTestContext::from_window(handle, cx);
        let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = sent.clone();
        tab.update(&mut vcx, |t, _| {
            t.simulate(std::rc::Rc::new(move |script: &str, _: Option<usize>, _: bool| {
                log.borrow_mut().push(script.to_string());
                let mut events = Vec::new();
                for (i, s) in jnana_db::sql::split_statements(script, Engine::Oracle).iter().enumerate() {
                    events.extend(rows(i, s, &[("X", "NUMBER")], &[&[Some("1")]], false));
                }
                Some(Gated::Ran(events))
            }))
        });
        vcx.run_until_parked();
        (tab, vcx, sent)
    }

    fn not_sent(tab: &Entity<QueryTab>, vcx: &VisualTestContext) -> Vec<(String, String)> {
        tab.read_with(vcx, |t, _| t.not_sent_notes().into_iter().map(|n| (n.key, n.title)).collect())
    }

    #[gpui_kit::test]
    fn a_sqlplus_command_is_not_sent_and_says_why(cx: &mut TestAppContext) {
        let (tab, mut vcx, sent) = oracle_tab(cx, "set serveroutput on\nSELECT 1 FROM dual;\n");
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement_number(1, window, cx));
        vcx.run_until_parked();
        assert!(sent.borrow().is_empty(), "nothing is sent");
        let stop = tab.read_with(&vcx, |t, _| t.sqlplus_stop().cloned()).expect("said");
        assert!(stop.first);
        assert_eq!(stop.title, "SET is a SQL*Plus command, not SQL, so it wasn’t sent.");
        assert!(stop.help.starts_with("A query tab already shows DBMS_OUTPUT.") && stop.help.contains("The lines under it"), "{}", stop.help);
        assert_eq!(not_sent(&tab, &vcx), [("sqlplus".to_string(), stop.title.clone())]);
    }

    #[gpui_kit::test]
    fn a_script_stops_at_a_sqlplus_command_and_lists_what_it_did_not_run(cx: &mut TestAppContext) {
        let (tab, mut vcx, sent) = oracle_tab(cx, "SELECT 1 FROM dual;\nSHOW USER;\nSELECT 2 FROM dual;\n");
        tab.update_in(&mut vcx, |t, window, cx| t.start(crate::tab::RunKind::Script, window, cx));
        vcx.run_until_parked();
        assert_eq!(sent.borrow().len(), 1);
        assert!(sent.borrow()[0].contains("SELECT 1") && !sent.borrow()[0].contains("SHOW"), "{:?}", sent.borrow());
        let keys: Vec<String> = not_sent(&tab, &vcx).into_iter().map(|(key, _)| key).collect();
        assert_eq!(keys, ["sqlplus", "not-run-3"]);
        assert!(tab.read_with(&vcx, |t, _| t.sqlplus_stop().is_some_and(|s| !s.first && s.statement == Some(1))));
    }

    /// The tab over rows kept from an earlier run is named for them, not for
    /// the query that failed after.
    #[gpui_kit::test]
    fn kept_rows_keep_their_querys_name(cx: &mut TestAppContext) {
        let (tab, mut vcx, _) = simulated_tab_with(cx, "-- jnana: Orders\nSELECT 1;\n", false);
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement_number(1, window, cx));
        vcx.run_until_parked();
        // Another query takes its place in the file, and fails.
        let (editor, len) = tab.read_with(&vcx, |t, cx| (t.editor().clone(), t.sql(cx).len()));
        editor.update(&mut vcx, |editor, cx| editor.set_selected_range(0..len, cx));
        tab.update_in(&mut vcx, |t, window, cx| t.insert_at_cursor("-- jnana: No such table\nSELECT * FROM nope;\n", window, cx));
        tab.update(&mut vcx, |t, _| {
            t.simulate(std::rc::Rc::new(|_: &str, _: Option<usize>, _: bool| Some(Gated::Ran(failed(0, "SELECT * FROM nope", "ERROR: no such table")))))
        });
        vcx.run_until_parked();
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement_number(1, window, cx));
        vcx.run_until_parked();
        tab.update_in(&mut vcx, |t, window, cx| t.select_result_tab(1, window, cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.render_frame(cx);
            let said = window.find("output-kind-value").label().unwrap_or_default().to_string();
            assert!(said.contains("Orders") && !said.contains("No such table"), "{said}");
        });
    }

    #[gpui_kit::test]
    fn a_simulated_range_pauses_at_the_question_and_sends_it_alone(cx: &mut TestAppContext) {
        let (tab, mut vcx, sent) = simulated_tab(cx);
        tab.update_in(&mut vcx, |t, window, cx| t.run_statements(1..=5, window, cx));
        vcx.run_until_parked();
        // Statements 1-2 ran as one run; statement 3 was sent alone and asks.
        {
            let sent = sent.borrow();
            assert_eq!(sent.len(), 2, "{sent:?}");
            assert!(sent[0].0.contains("SELECT 2") && !sent[0].0.contains("UPDATE"), "{sent:?}");
            assert_eq!(sent[0].1, Some(0));
            assert_eq!((sent[1].1, sent[1].2), (Some(2), false));
            assert!(sent[1].0.contains("UPDATE") && !sent[1].0.contains("SELECT"), "{sent:?}");
        }
        let info = tab.read_with(&vcx, |t, _| t.confirming().cloned()).expect("the question is open");
        assert_eq!(info.statement, Some(2));
        click(&mut vcx, "ok");
        let sent = sent.borrow().clone();
        assert_eq!(sent.len(), 4, "{sent:?}");
        assert_eq!((sent[2].1, sent[2].2), (Some(2), true), "sent again with the yes");
        assert_eq!((sent[3].1, sent[3].2), (Some(3), false), "then the rest of the range");
        assert_eq!(statements_run(&tab, &vcx), [Some(0), Some(1), Some(2), Some(3), Some(4)]);
        assert!(!tab.read_with(&vcx, |t, _| t.is_running()));
    }

    /// Postgres retest P0: run alone (⌘2, the gutter, run_file's statement),
    /// an UPDATE without WHERE asks the tab's own question, as the
    /// terminal does; nothing goes with the yes until it is answered.
    #[gpui_kit::test]
    fn a_simulated_statement_alone_asks_before_it_is_sent(cx: &mut TestAppContext) {
        let (tab, mut vcx, sent) = simulated_tab(cx);
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement_number(3, window, cx));
        vcx.run_until_parked();
        let info = tab.read_with(&vcx, |t, _| t.confirming().cloned()).expect("the question is open");
        assert_eq!((info.statement, info.reasons.clone()), (Some(2), vec![unbounded()]));
        assert_eq!(sent.borrow().iter().map(|s| s.2).collect::<Vec<_>>(), [false], "not sent with a yes");
        // The words an approval card must use to count as this answer.
        let (title, description, ok) = crate::confirmation_question(&info.reasons).expect("a question");
        assert_eq!(title, "Run UPDATE on every row of orders?");
        assert_eq!(description, "The statement has no WHERE clause, so it changes the whole table.");
        assert_eq!(ok, "Run anyway");
        click(&mut vcx, "cancel");
        assert_eq!(sent.borrow().len(), 1, "cancelled: nothing more was sent");
    }

    /// Board AC: the user has no Always allow. With an agent's Always allow
    /// writes on, the user's own UPDATE with no WHERE still asks (Run
    /// anyway), and nothing is covered for them.
    #[gpui_kit::test]
    fn the_users_own_question_always_asks(cx: &mut TestAppContext) {
        let (tab, mut vcx, _sent) = simulated_tab(cx);
        vcx.update(|_, cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed("Claude Code", jnana_db::AllowKind::Writes, true, "2026-12-09T15:00:00+05:30")));
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement_number(3, window, cx));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.confirming().is_some()), "the user's own run asks");
        assert!(!titles(&tab, &vcx).iter().any(|t| t.starts_with("Ran without asking")), "{:?}", titles(&tab, &vcx));
        click(&mut vcx, "cancel");
    }

    /// Board AN (no Agent mode): an agent works in a query tab under the
    /// same rules as anywhere; its write's one ask is the app's write card,
    /// before the run reaches the tab. The tab adds no gate of its own: the
    /// agent's INSERT runs as sent, with no question and no hold.
    #[gpui_kit::test]
    fn an_agents_write_in_a_query_tab_has_no_tab_gate(cx: &mut TestAppContext) {
        let (tab, mut vcx, sent) = simulated_tab_with(cx, COMMIT_TEXT, false);
        as_agent(&tab, &mut vcx);
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement_number(2, window, cx));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.confirming().is_none()), "no question in the tab");
        assert_eq!(sent.borrow().len(), 1, "{:?}", sent.borrow());
        assert!(sent.borrow()[0].0.contains("INSERT"));
        assert!(tab.read_with(&vcx, |t, _| t.held_commit().is_none()));
    }

    /// The user's rule: SQL an agent put in the tab (its strip is up) that
    /// the user runs is the user's run. No agent permission applies: it
    /// asks the user's safety question (Run anyway), is sent as the user's,
    /// and the user's COMMIT in it is never held as an agent's.
    #[gpui_kit::test]
    fn the_users_run_of_an_agents_sql_is_the_users(cx: &mut TestAppContext) {
        const TEXT: &str = "SELECT 1;\nINSERT INTO t VALUES (1);\nCOMMIT;\nUPDATE orders SET status = 'paid';\n";
        let (tab, mut vcx, sent) = simulated_tab_with(cx, TEXT, true);
        vcx.update(|_, cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed("Claude Code", jnana_db::AllowKind::Writes, true, "2026-12-09T15:00:00+05:30")));
        // The agent is working here, but the user runs statements 3 and 4
        // (⌘3, ⌘4; no agent reason is set for these runs).
        tab.update(&mut vcx, |t, cx| t.set_agent_strip(Some(("Claude Code", None, "is working in this file with you.")), cx));
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement_number(3, window, cx));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.held_commit().is_none()), "the user's COMMIT isn't held as an agent's");
        assert!(sent.borrow().iter().any(|s| s.0.contains("COMMIT")), "{:?}", sent.borrow());
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement_number(4, window, cx));
        vcx.run_until_parked();
        let info = tab.read_with(&vcx, |t, _| t.confirming().cloned()).expect("the user's safety question");
        let (_, _, ok) = crate::confirmation_question(&info.reasons).expect("a question");
        assert_eq!(ok, "Run anyway");
        click(&mut vcx, "cancel");
    }

    const COMMIT_TEXT: &str = "SELECT 1;\nINSERT INTO t VALUES (1);\nCOMMIT;\nSELECT 4;\n";

    fn as_agent(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) {
        tab.update(vcx, |t, cx| {
            t.set_agent_strip(Some(("Claude Code", None, "is working in this file with you.")), cx);
            t.set_next_run_reason(Some("Add the order".into()));
        })
    }

    /// An agent never asks to commit: on a connection that confirms
    /// commits, its own COMMIT after its (allowed) writes runs with the
    /// rest of its file run, with no Always allow set.
    #[gpui_kit::test]
    fn an_agents_own_commit_runs_without_asking(cx: &mut TestAppContext) {
        let (tab, mut vcx, sent) = simulated_tab_with(cx, COMMIT_TEXT, true);
        as_agent(&tab, &mut vcx);
        tab.update_in(&mut vcx, |t, window, cx| t.run_script(window, cx));
        vcx.run_until_parked();
        let sent = sent.borrow();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(sent[0].0.contains("COMMIT") && sent[0].0.contains("SELECT 4"), "{sent:?}");
        assert!(tab.read_with(&vcx, |t, _| t.held_commit().is_none()));
    }

    /// With the user's writes in the open transaction too, the agent's
    /// COMMIT in a file run is held: what comes before it runs, it and what
    /// follows aren't sent, and Messages says so. The user's own COMMIT
    /// runs.
    #[gpui_kit::test]
    fn an_agents_commit_waits_when_the_user_wrote_too(cx: &mut TestAppContext) {
        let id = confirming_connection_with_txn(cx, false);
        let (handle, tab) = cx
            .update(|cx| gpui_kit::open_window(Default::default(), cx, move |window, cx| cx.new(|cx| QueryTab::new(Some(id), COMMIT_TEXT.into(), false, window, cx))))
            .expect("open the test window");
        let mut vcx = VisualTestContext::from_window(handle, cx);
        let key = jnana_connections::SessionKey::new(id, jnana_db::SessionId::FIRST);
        // The open transaction's write is the user's.
        let run = crate::txn::RunWrites {
            statements: vec!["UPDATE orders SET status = 'paid' WHERE id = 7".into()],
            tab: Some(tab.entity_id()),
            by: None,
            ..Default::default()
        };
        vcx.update(|_, cx| crate::txn::Transactions::ensure(cx).update(cx, |t, cx| t.record(key, run, cx)));
        vcx.run_until_parked();
        let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let log = sent.clone();
        tab.update(&mut vcx, |t, _| {
            t.simulate(std::rc::Rc::new(move |script: &str, _, _| {
                log.borrow_mut().push(script.to_string());
                let mut events = Vec::new();
                for (i, s) in jnana_db::sql::split_statements(script, Engine::Postgres).iter().enumerate() {
                    let sql = s.trim().trim_end_matches(';').trim();
                    if sql.starts_with("INSERT") {
                        events.extend(affected(i, sql, 1));
                    } else {
                        events.extend(rows(i, sql, &[("?column?", "int4")], &[&[Some("1")]], false));
                    }
                }
                Some(Gated::Ran(events))
            }))
        });
        as_agent(&tab, &mut vcx);
        tab.update_in(&mut vcx, |t, window, cx| t.run_script(window, cx));
        vcx.run_until_parked();
        {
            let sent = sent.borrow();
            assert_eq!(sent.len(), 1, "{sent:?}");
            assert!(sent[0].contains("INSERT") && !sent[0].contains("COMMIT") && !sent[0].contains("SELECT 4"), "{sent:?}");
        }
        let held = tab.read_with(&vcx, |t, _| t.held_commit().cloned()).expect("the COMMIT is held");
        assert_eq!((held.statement, held.sql.trim_end_matches(';'), held.rest), (2, "COMMIT", 1));
        assert!(titles(&tab, &vcx).contains(&"Not run: Claude Code’s COMMIT · waits for your Commit".to_string()), "{:?}", titles(&tab, &vcx));
        assert!(!tab.read_with(&vcx, |t, _| t.is_running()));
        // The COMMIT alone: nothing is sent.
        sent.borrow_mut().clear();
        as_agent(&tab, &mut vcx);
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement_number(3, window, cx));
        vcx.run_until_parked();
        assert!(sent.borrow().is_empty(), "{:?}", sent.borrow());
        assert_eq!(tab.read_with(&vcx, |t, _| t.held_commit().map(|h| (h.statement, h.rest))), Some((2, 0)));
        // The user's own COMMIT runs.
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement_number(3, window, cx));
        vcx.run_until_parked();
        assert_eq!(sent.borrow().len(), 1, "{:?}", sent.borrow());
        assert!(tab.read_with(&vcx, |t, _| t.held_commit().is_none()));
    }

    /// Phase 15g: merging duplicate connections moves the tab, keeping its
    /// text, cursor and results; a tab in the middle of a run (here asking
    /// its question) stays on the dropped connection until that ends.
    #[gpui_kit::test]
    fn a_merged_connections_tab_moves_and_keeps_what_it_shows(cx: &mut TestAppContext) {
        let (tab, mut vcx, _sent) = simulated_tab(cx);
        let from = tab.read_with(&vcx, |t, cx| t.connection(cx)).expect("its connection");
        let to = Uuid::from_u128(0x15);
        tab.update_in(&mut vcx, |t, window, cx| t.run_statements(1..=2, window, cx));
        vcx.run_until_parked();
        let shown = |tab: &Entity<QueryTab>, vcx: &mut VisualTestContext| {
            tab.read_with(vcx, |t, cx| (t.sql(cx), t.editor().read(cx).cursor(), t.output_receipts(cx).0.len()))
        };
        let before = shown(&tab, &mut vcx);
        assert_eq!(before.2, 2, "two results");
        // Idle: it moves at once and keeps what it shows.
        assert!(tab.update(&mut vcx, |t, cx| t.move_connection(from, to, cx)));
        vcx.run_until_parked();
        assert!(!tab.read_with(&vcx, |t, _| t.is_moving()));
        assert_eq!(tab.read_with(&vcx, |t, cx| t.connection(cx)), Some(to));
        assert_eq!(shown(&tab, &mut vcx), before, "text, cursor and results kept");
        // Statement 3 asks (a new run: it starts its own output): a merge
        // now waits for the answer.
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement_number(3, window, cx));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.confirming().is_some()));
        let asking = shown(&tab, &mut vcx);
        assert!(tab.update(&mut vcx, |t, cx| t.move_connection(to, from, cx)));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.is_moving()));
        assert_eq!(tab.read_with(&vcx, |t, cx| t.connection(cx)), Some(to), "stays while it asks");
        click(&mut vcx, "cancel");
        vcx.run_until_parked();
        assert!(!tab.read_with(&vcx, |t, _| t.is_moving()));
        assert_eq!(tab.read_with(&vcx, |t, cx| t.connection(cx)), Some(from), "moved once it was answered");
        assert_eq!(shown(&tab, &mut vcx), asking, "text, cursor and results kept");
        // A tab on another connection isn't moved.
        assert!(!tab.update(&mut vcx, |t, cx| t.move_connection(to, Uuid::from_u128(0x16), cx)));
    }

    #[gpui_kit::test]
    fn a_simulated_statement_with_an_answer_given_before_asks_nothing(cx: &mut TestAppContext) {
        let (tab, mut vcx, sent) = simulated_tab(cx);
        // The agent's press, as run_file makes it: answers are only its.
        tab.update_in(&mut vcx, |t, window, cx| {
            t.set_next_run_reason(Some("Fix".into()));
            t.run_statement_confirmed(3, vec![unbounded()], window, cx);
            t.end_agent_press();
        });
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.confirming().is_none()), "no dialog");
        assert_eq!(tab.read_with(&vcx, |t, _| t.confirm_answer()), Some(ConfirmAnswer::AnsweredBefore));
        let sent = sent.borrow().clone();
        assert_eq!(sent.iter().map(|s| (s.1, s.2)).collect::<Vec<_>>(), [(Some(2), false), (Some(2), true)]);
        assert_eq!(tab.read_with(&vcx, |t, cx| t.output_receipts(cx).0[0].affected), Some(9));
    }
}

// ---------------------------------------------------------------------------
// Phase 22 QA: a table tab's refused load, and its keys behind an open wait
// ---------------------------------------------------------------------------

mod table_tab_states {
    use super::*;
    use crate::table_load::LoadProblemKind;
    use jnana_db::{Gated, RefuseReason, Refusal};

    const REFUSED: &str = "This connection is read only: the table query was not sent.";

    /// A table tab on public.users in a real window, its runs answered by
    /// `answer` (never a real connect).
    fn table_tab(
        cx: &mut TestAppContext,
        answer: super::super::test_support::SimulatedRuns,
    ) -> (Entity<QueryTab>, Uuid, VisualTestContext) {
        setup(cx);
        let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
        let id = profile.id;
        cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
        let (handle, tab) = cx
            .update(|cx| {
                gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                    cx.new(|cx| {
                        let mut tab = QueryTab::new_table(id, TableTarget::new("public", "users"), window, cx);
                        tab.simulate(answer);
                        tab
                    })
                })
            })
            .expect("open the test window");
        let vcx = VisualTestContext::from_window(handle, cx);
        vcx.run_until_parked();
        (tab, id, vcx)
    }

    fn two_rows() -> super::super::test_support::SimulatedRuns {
        std::rc::Rc::new(|script: &str, _, _| {
            Some(Gated::Ran(rows(0, script, &[("id", "int4"), ("email", "text")], &[&[Some("1"), Some("a@x.org")], &[Some("2"), Some("b@x.org")]], false)))
        })
    }

    fn focus_tab(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) {
        let tab = tab.clone();
        vcx.update(|window, cx| {
            window.render_frame(cx);
            let focus = tab.read(cx).focus_handle(cx);
            focus.focus(window, cx);
        });
        vcx.run_until_parked();
    }

    /// Activity is a tab, not a panel: Esc has nothing to close there and
    /// cancels at once, as in a query tab.
    #[gpui_kit::test]
    fn esc_cancels_at_once_with_activity_in_front_in_a_table_tab(cx: &mut TestAppContext) {
        let (tab, _, mut vcx) = table_tab(cx, two_rows());
        tab.update_in(&mut vcx, |t, window, cx| {
            t.show_activity(window, cx);
            // Pending, not running: it reaches `cancel_by` but returns
            // before the hop to tokio, so the test stays deterministic.
            t.pending = Some(crate::tab::RunKind::Statement);
            cx.notify();
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
        assert!(tab.read_with(&vcx, |t, _| t.activity_front()), "precondition: Activity is in front");

        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert_eq!(tab.read_with(&vcx, |t, _| t.cancel_requests_for_test()), 1, "one Esc cancels");
        assert!(tab.read_with(&vcx, |t, _| t.activity_front()), "and Activity stays in front");
    }

    /// A refused run shows the gate's reason verbatim where the grid would
    /// be, with Retry and Copy error, and says nothing was sent.
    #[gpui_kit::test]
    fn a_refused_load_shows_its_reason_verbatim_in_place_of_the_grid(cx: &mut TestAppContext) {
        let answer: super::super::test_support::SimulatedRuns = std::rc::Rc::new(|script: &str, _, _| {
            Some(Gated::Refused(Refusal { reason: RefuseReason::ReadOnly, statement: script.to_string(), message: REFUSED.to_string() }))
        });
        let (tab, _, mut vcx) = table_tab(cx, answer);
        let problem = tab.read_with(&vcx, |t, _| t.load_problem()).expect("the load says what happened");
        assert_eq!(problem.kind, LoadProblemKind::Refused);
        assert_eq!(problem.error.as_deref(), Some(REFUSED), "the reason, verbatim");
        assert!(problem.line.starts_with(crate::messages::NOTHING_SENT), "{}", problem.line);
        vcx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("table-load-problem").is_some(), "in place of the grid");
            assert!(window.try_find("table-retry").is_some() && window.try_find("table-copy-error").is_some());
            assert!(window.try_find("results-grid").is_none(), "no grid for a load that didn't happen");
        });
    }

    /// While the tab's run waits (for a connection, or for the user), ⌘↵
    /// and ⌘0 start nothing; the wait panel stays where the grid was.
    #[gpui_kit::test]
    fn keys_run_nothing_while_the_tab_waits(cx: &mut TestAppContext) {
        let (tab, id, mut vcx) = table_tab(cx, two_rows());
        let runs = |vcx: &mut VisualTestContext| tab.read_with(vcx, |t, _| t.run_requests().len());
        let before = runs(&mut vcx);
        tab.update(&mut vcx, |t, cx| t.simulate_waiting(id, None, cx));
        focus_tab(&tab, &mut vcx);
        vcx.dispatch_action(jnana_ui::actions::RunStatement);
        vcx.dispatch_action(jnana_ui::actions::RunTableQuery);
        vcx.run_until_parked();
        tab.update_in(&mut vcx, |t, window, cx| t.run_table_query(window, cx));
        vcx.run_until_parked();
        assert_eq!(runs(&mut vcx), before, "nothing ran behind the wait");
        assert_eq!(tab.read_with(&vcx, |t, _| t.waiting_for()), Some(id), "still waiting");
    }

    /// A load that failed gave no columns: Filter's popover says why, with no
    /// condition and no "Not in these results".
    #[gpui_kit::test]
    fn filter_says_why_there_are_no_columns_after_a_failed_load(cx: &mut TestAppContext) {
        let (tab, _, mut vcx) = table_tab(cx, std::rc::Rc::new(|script: &str, _, _| Some(Gated::Ran(failed(0, script, "ERROR: permission denied for table users")))));
        let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());
        controls.update_in(&mut vcx, |c, window, cx| c.open_filters(None, window, cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.render_frame(cx);
            let said = window.find("filter-no-columns").label().unwrap_or_default().to_string();
            assert!(said.contains("ERROR: permission denied for table users"), "{said}");
            assert!(window.try_find(("filter-gone", 1usize)).is_none() && window.try_find(("filter-value", 1usize)).is_none());
        });
    }

    /// The query line's words and Run's, as drawn.
    fn query_block(vcx: &mut VisualTestContext) -> (String, String) {
        vcx.update(|window, cx| {
            window.render_frame(cx);
            let words = |id: &'static str| window.find(id).label().unwrap_or_default().to_string();
            (words("table-query-bar-sql"), words("table-query-bar-run"))
        })
    }

    /// Filters `id` to 1, as the cell menu does.
    fn filter_id(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) {
        let controls = tab.read_with(vcx, |t, _| t.results_controls().clone());
        controls.update_in(vcx, |c, window, cx| c.filter_by_value(&jnana_db::Column::new("id", "int4"), Some("1".into()), false, window, cx));
        vcx.run_until_parked();
    }

    /// The query and its controls are there with Activity in front; a filter
    /// changed there, and Run, run the query and leave Activity in front. The
    /// query line follows every filter, sort and limit change.
    #[gpui_kit::test]
    fn the_query_is_changed_and_run_with_activity_in_front(cx: &mut TestAppContext) {
        let (tab, _, mut vcx) = table_tab(cx, two_rows());
        tab.update_in(&mut vcx, |t, window, cx| t.show_activity(window, cx));
        vcx.run_until_parked();
        assert_eq!(query_block(&mut vcx), ("SELECT * FROM public.users LIMIT 1000;".to_string(), "Run".to_string()));

        filter_id(&tab, &mut vcx);
        let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());
        controls.update_in(&mut vcx, |c, window, cx| c.agent_query(None, Some(vec![("id".into(), true)]), Some(Some(100)), window, cx)).expect("the agent's change");
        vcx.run_until_parked();
        let sql = "SELECT * FROM public.users WHERE id = 1 ORDER BY id DESC LIMIT 100;";
        assert_eq!(query_block(&mut vcx), (sql.to_string(), "Run".to_string()));
        assert_eq!(tab.read_with(&vcx, |t, _| t.run_requests().last().cloned()), Some(sql.to_string()), "it ran");
        assert!(tab.read_with(&vcx, |t, _| t.activity_front()), "from Activity, staying there");

        let runs = tab.read_with(&vcx, |t, _| t.run_requests().len());
        vcx.update(|window, cx| {
            window.render_frame(cx);
            window.click("table-query-bar-run", cx);
        });
        vcx.run_until_parked();
        assert_eq!(tab.read_with(&vcx, |t, _| t.run_requests().len()), runs + 1, "Run ran it");
        assert!(tab.read_with(&vcx, |t, _| t.activity_front()), "and Activity stays in front");
    }

    /// A query the gate refuses keeps Run's dot, which says so.
    #[gpui_kit::test]
    fn run_keeps_its_dot_after_a_refusal(cx: &mut TestAppContext) {
        let answer: super::super::test_support::SimulatedRuns = std::rc::Rc::new(|script: &str, _, _| {
            Some(Gated::Refused(Refusal { reason: RefuseReason::ReadOnly, statement: script.to_string(), message: REFUSED.to_string() }))
        });
        let (_tab, _, mut vcx) = table_tab(cx, answer);
        assert_eq!(query_block(&mut vcx).1, "Run, the last run was refused");
    }

    /// A change the tab doesn't send (rows loading, an open question, a run
    /// going) shows on the query line, and Run says it has not been run.
    #[gpui_kit::test]
    fn run_keeps_its_dot_while_the_tab_takes_no_run(cx: &mut TestAppContext) {
        let (tab, _, mut vcx) = table_tab(cx, two_rows());
        let changed = "SELECT * FROM public.users WHERE id = 1 LIMIT 1000;";
        let held = |vcx: &mut VisualTestContext, runs: usize, why: &str| {
            assert_eq!(query_block(vcx), (changed.to_string(), "Run, not yet run".to_string()), "{why}");
            assert_eq!(tab.read_with(vcx, |t, _| t.run_requests().len()), runs, "{why}: not sent");
        };
        let runs = tab.read_with(&vcx, |t, _| t.run_requests().len());
        let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());

        let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        let _server = controls.update(&mut vcx, |c, cx| c.page_stream_for_test(handle, 1000, cx)).expect("a grid to page");
        filter_id(&tab, &mut vcx);
        held(&mut vcx, runs, "rows are loading");
        tab.update(&mut vcx, |t, cx| t.cancel(cx));
        vcx.run_until_parked();

        tab.update(&mut vcx, |t, cx| {
            t.confirm_stop = Some(crate::tab::ConfirmStop { at: 0, rest: 0, prefix: false });
            cx.notify();
        });
        tab.update_in(&mut vcx, |t, window, cx| t.run_table_query(window, cx));
        held(&mut vcx, runs, "a question is open");
        tab.update(&mut vcx, |t, cx| {
            t.confirm_stop = None;
            cx.notify();
        });

        let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        tab.update(&mut vcx, |t, cx| t.simulate_running(handle, false, cx));
        tab.update_in(&mut vcx, |t, window, cx| t.run_table_query(window, cx));
        held(&mut vcx, runs, "a statement is running");
    }

    /// Without a connection nothing is sent: the dot stays.
    #[gpui_kit::test]
    fn run_keeps_its_dot_without_a_connection(cx: &mut TestAppContext) {
        let conn = Uuid::new_v4();
        let (tab, vcx) = open(cx, move |window, cx| QueryTab::new_table(conn, TableTarget::new("public", "orders"), window, cx));
        assert_eq!(query_block(vcx), ("SELECT * FROM public.orders LIMIT 1000;".to_string(), "Run, not yet run".to_string()));
        assert!(tab.read_with(vcx, |t, cx| t.table_run_pending(cx)));
    }

    /// ⌘F from anywhere in a table tab opens find in results, drawn in
    /// the tab (QA 5: it opened nothing).
    #[gpui_kit::test]
    fn find_opens_in_a_table_tab(cx: &mut TestAppContext) {
        let (tab, _, mut vcx) = table_tab(cx, two_rows());
        let events = rows(0, "SELECT * FROM public.users LIMIT 100;", &[("id", "int4"), ("email", "text")], &[&[Some("1"), Some("a@x.org")]], false);
        tab.update_in(&mut vcx, |t, window, cx| t.replay_table_run(Engine::Postgres, events, window, cx));
        vcx.run_until_parked();
        focus_tab(&tab, &mut vcx);
        vcx.dispatch_action(jnana_ui::actions::FindInResults);
        vcx.run_until_parked();
        // (`is_find_open` is the editor's Find in SQL; this is the results'.)
        assert!(tab.read_with(&vcx, |t, cx| t.results_controls().read(cx).find_bar().read(cx).is_open()), "find in results is open");
        // Phase 36: the field opens on the line under the rows, and the
        // commands stand with the result's tabs.
        vcx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("result-commands").is_some());
        });
    }

    /// Phase 36: the commands are those of what is in front.
    #[gpui_kit::test]
    fn the_commands_stand_with_the_result_and_go_with_activity(cx: &mut TestAppContext) {
        let (tab, _, mut vcx) = table_tab(cx, two_rows());
        let events = rows(0, "SELECT * FROM public.users LIMIT 100;", &[("id", "int4")], &[&[Some("1")]], false);
        tab.update_in(&mut vcx, |t, window, cx| t.replay_table_run(Engine::Postgres, events, window, cx));
        vcx.run_until_parked();
        let there = |vcx: &mut VisualTestContext| {
            vcx.update(|window, cx| {
                window.render_frame(cx);
                ["edit-mode", "raw-results", "copy-results", "export"].map(|id| window.try_find(id).is_some())
            })
        };
        assert_eq!(there(&mut vcx), [true; 4]);
        tab.update_in(&mut vcx, |t, window, cx| t.show_activity(window, cx));
        vcx.run_until_parked();
        assert_eq!(there(&mut vcx), [false; 4], "nothing to act on");
        tab.update_in(&mut vcx, |t, window, cx| t.select_result_tab(1, window, cx));
        vcx.run_until_parked();
        assert_eq!(there(&mut vcx), [true; 4]);
    }

}

// ---------------------------------------------------------------------------
// Phase 23: the query tab's lower pane is the table tab's
// ---------------------------------------------------------------------------

mod query_results {
    use super::*;
    use gpui_kit::SharedString;

    const FILE: &str = "SELECT 1;\n";

    /// A query tab in a real gpui-kit window, with no connection: its runs
    /// are replayed ([`QueryTab::replay_run`]).
    fn file_tab(cx: &mut TestAppContext) -> (Entity<QueryTab>, VisualTestContext) {
        file_tab_with(cx, FILE)
    }

    /// A tab holding `text`: the editor takes it at construction, as a tab
    /// opened on a file does.
    fn file_tab_with(cx: &mut TestAppContext, text: &str) -> (Entity<QueryTab>, VisualTestContext) {
        setup(cx);
        let text = text.to_string();
        let (handle, tab) = cx
            .update(|cx| {
                gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| QueryTab::new(None, text.into(), false, window, cx)))
            })
            .expect("open the test window");
        let vcx = VisualTestContext::from_window(handle, cx);
        vcx.run_until_parked();
        (tab, vcx)
    }

    /// `SELECT FROM generate_series(1,3)` returns three rows with no
    /// columns: they send no cells, and the screen says three, as the
    /// server does.
    #[gpui_kit::test]
    fn rows_without_columns_are_counted_on_screen(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let events = rows(0, "SELECT FROM generate_series(1,3)", &[], &[&[], &[], &[]], false);
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, events, window, cx));
        vcx.run_until_parked();
        let (shown, fetched) = tab.read_with(&vcx, |t, cx| {
            let grid = t.shown_results().expect("a grid");
            let grid = grid.read(cx).delegate();
            (grid.row_count(), grid.fetched_rows())
        });
        assert_eq!((shown, fetched), (3, 3), "the grid and its tab");
    }

    /// A CALL's further result sets each have a tab of their own, and the
    /// receipts an agent reads carry them all.
    #[gpui_kit::test]
    fn every_result_set_of_a_call_is_shown(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let mut events = rows(0, "CALL p()", &[("id", "int4")], &[&[Some("1")], &[Some("2")]], false);
        if let Some(jnana_db::StreamEvent::Done { summary, .. }) = events.last_mut() {
            let second = jnana_db::ResultSet { columns: vec![jnana_db::Column::new("name", "text")], cells: vec![Some("a".into())], truncated: false };
            summary.more = vec![jnana_db::MoreResult::Rows(second), jnana_db::MoreResult::Affected(0)];
        }
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::MySql, 1, events, window, cx));
        vcx.run_until_parked();
        let first_column = |t: &QueryTab, cx: &gpui_kit::App| t.shown_results().and_then(|g| g.read(cx).delegate().column_names().next().map(str::to_string));
        assert_eq!(tab.read_with(&vcx, |t, cx| first_column(t, cx)).as_deref(), Some("id"));
        tab.update_in(&mut vcx, |t, window, cx| t.select_result_tab(2, window, cx));
        assert_eq!(tab.read_with(&vcx, |t, cx| first_column(t, cx)).as_deref(), Some("name"));
        let (receipts, _) = tab.read_with(&vcx, |t, cx| t.output_receipts(cx));
        assert_eq!((receipts.len(), receipts[0].rows, receipts[0].more.len()), (1, Some(2), 1), "one statement, two results");
    }

    /// An Oracle block's implicit results come after its own count: each has
    /// a tab, and the receipts an agent reads carry them all.
    #[gpui_kit::test]
    fn every_implicit_result_of_a_block_is_shown(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let set = |column: &str| jnana_db::MoreResult::Rows(jnana_db::ResultSet { columns: vec![jnana_db::Column::new(column, "VARCHAR2")], cells: vec![Some("a".into())], truncated: false });
        let mut events = failed(0, "BEGIN p; END;", "");
        if let Some(jnana_db::StreamEvent::Done { summary, .. }) = events.last_mut() {
            summary.outcome = jnana_db::StreamOutcome::Affected(0);
            summary.more = vec![set("first"), set("second")];
        }
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Oracle, 1, events, window, cx));
        vcx.run_until_parked();
        let first_column = |t: &QueryTab, cx: &gpui_kit::App| t.shown_results().and_then(|g| g.read(cx).delegate().column_names().next().map(str::to_string));
        assert_eq!(tab.read_with(&vcx, |t, cx| first_column(t, cx)).as_deref(), Some("first"));
        tab.update_in(&mut vcx, |t, window, cx| t.select_result_tab(2, window, cx));
        assert_eq!(tab.read_with(&vcx, |t, cx| first_column(t, cx)).as_deref(), Some("second"));
        let (receipts, _) = tab.read_with(&vcx, |t, cx| t.output_receipts(cx));
        assert_eq!((receipts.len(), receipts[0].rows, receipts[0].more.len()), (1, Some(1), 1), "one block, two results");
    }

    /// Copy never passes a marker off as the value: no INSERT writes it, and
    /// the button says so.
    #[gpui_kit::test]
    fn a_copy_of_values_that_could_not_be_shown_says_so(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let stand_in = jnana_db::not_shown("CLOB of 9 characters");
        let events = rows(0, "SELECT doc FROM t;", &[("doc", "CLOB")], &[&[Some(stand_in.as_str())], &[Some("a")]], false);
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Oracle, 1, events, window, cx));
        vcx.run_until_parked();
        tab.update_in(&mut vcx, |t, window, cx| t.copy_results(Some(crate::TextFormat::SqlInsert), crate::tab::CopyScope::Remembered, window, cx));
        let text = vcx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        assert!(text.contains("'a'") && !text.contains("<not shown") && !text.contains(jnana_db::STAND_IN), "{text}");
        let said = tab.read_with(&vcx, |t, _| t.copied.as_ref().map(|c| c.0.to_string()));
        assert_eq!(said.as_deref(), Some("Copied 1 row as SQL INSERT · 1 row left out, 1 value not shown"));
    }

    /// A large copy is written in the background; whatever was copied
    /// meanwhile stays, and the tab says the large one stopped.
    #[gpui_kit::test]
    fn a_large_copy_never_lands_on_a_later_one(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let row: &[Option<&str>] = &[Some("a")];
        let many = crate::grid::BACKGROUND_ROWS + 1;
        let events = rows(0, "SELECT a FROM t;", &[("a", "text")], &vec![row; many], false);
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, events, window, cx));
        vcx.run_until_parked();
        let said = |vcx: &VisualTestContext| tab.read_with(vcx, |t, _| t.copied.as_ref().map(|c| c.0.to_string()));
        let held = |vcx: &mut VisualTestContext| vcx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();

        tab.update_in(&mut vcx, |t, window, cx| t.copy_results(Some(crate::TextFormat::Tsv), crate::tab::CopyScope::Remembered, window, cx));
        assert!(said(&vcx).is_some_and(|s| s.starts_with("Copying ")), "{:?}", said(&vcx));
        // Another application copies.
        vcx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("theirs".into()));
        vcx.run_until_parked();
        assert_eq!(held(&mut vcx), "theirs");
        assert_eq!(said(&vcx).as_deref(), Some("Copy stopped: something else was copied"));

        // Left alone, it lands.
        tab.update_in(&mut vcx, |t, window, cx| t.copy_results(None, crate::tab::CopyScope::Remembered, window, cx));
        vcx.run_until_parked();
        assert!(held(&mut vcx).starts_with("a\na"));
        assert!(said(&vcx).is_some_and(|s| s.starts_with("Copied ")), "{:?}", said(&vcx));
    }

    /// The window's root, holding a tab that can be closed.
    struct Held(Option<Entity<QueryTab>>);

    impl gpui_kit::Render for Held {
        fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
            use gpui_kit::{ParentElement as _, Styled as _};
            gpui_kit::div().size_full().children(self.0.clone())
        }
    }

    /// An export outlives its tab and the window says how it ended; one that
    /// fails leaves what was there, and no part of a file.
    #[gpui_kit::test]
    fn a_closed_tabs_export_still_says_how_it_ended(cx: &mut TestAppContext) {
        use gpui_kit::component::WindowExt as _;
        setup(cx);
        let folder = std::env::temp_dir().join(format!("jnana-export-test-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("taken.csv")).expect("a folder where the file is to go");
        for (at, name) in ["orders.csv", "taken.csv"].into_iter().enumerate() {
            let (handle, held) = cx
                .update(|cx| {
                    gpui_kit::open_window(Default::default(), cx, |window, cx| {
                        let tab = cx.new(|cx| QueryTab::new(None, FILE.into(), false, window, cx));
                        cx.new(|_| Held(Some(tab)))
                    })
                })
                .expect("open the test window");
            let mut vcx = VisualTestContext::from_window(handle, cx);
            vcx.run_until_parked();
            let tab = held.read_with(&vcx, |h, _| h.0.clone()).expect("the tab");
            let events = rows(0, "SELECT a FROM t;", &[("a", "text")], &[&[Some("1")]], false);
            tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, events, window, cx));
            vcx.run_until_parked();
            tab.update_in(&mut vcx, |t, window, cx| t.export(crate::ExportFormat::Csv, window, cx));
            let path = folder.join(name);
            let chosen = path.clone();
            vcx.simulate_new_path_selection(move |_| Some(chosen));
            held.update(&mut vcx, |h, cx| {
                h.0 = None;
                cx.notify();
            });
            drop(tab);
            vcx.run_until_parked();
            let said = vcx.update(|_, cx| crate::export::said_for_test(cx));
            let expected = if at == 0 { "Exported 1 row to " } else { "Couldn’t export 1 row to " };
            assert!(said.last().is_some_and(|s| s.starts_with(expected)), "{said:?}");
            assert_eq!(vcx.update(|window, cx| window.notifications(cx).len()), 1, "from the window");
            assert!(vcx.update(|_, cx| crate::running_exports(cx)).is_empty());
        }
        assert!(std::fs::read_to_string(folder.join("orders.csv")).is_ok_and(|t| t.starts_with('a')));
        assert!(folder.join("taken.csv").is_dir(), "what was there stays");
        let mut left: Vec<_> = std::fs::read_dir(&folder).expect("the folder").flatten().map(|e| e.file_name()).collect();
        left.sort();
        assert_eq!(left, ["orders.csv", "taken.csv"], "no part of a file");
        std::fs::remove_dir_all(&folder).expect("tidy up");
    }

    /// Closing a tab mid-run cancels in the user's name; an agent's run is
    /// still heard out, so the agent can be told how it ended.
    #[gpui_kit::test]
    fn closing_a_tab_mid_run_names_the_user_and_hears_an_agents_run_out(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        for (agent, listens) in [(Some("LedgerBot"), true), (None, false)] {
            let (handle, probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
            tab.update(&mut vcx, |t, cx| {
                // An agent's run is one it gave a reason for.
                t.set_next_run_reason(agent.map(|a| format!("{a}’s check")));
                t.simulate_running(handle, false, cx);
                t.leave_run(cx);
            });
            assert_eq!(probe.cancelled_by(), Some(jnana_db::CancelledBy::User));
            assert_eq!(probe.cancels(), 1);
            assert_eq!(tab.read_with(&vcx, |t, _| (t.is_running(), t.left())), (listens, Some(crate::Left::TabClosed)));
        }
    }

    /// A filter kept through the next run says so beside the count.
    #[gpui_kit::test]
    fn a_filtered_result_says_how_many_of_its_rows_show(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let three = || rows(0, "SELECT 1;", &[("id", "int4")], &[&[Some("1")], &[Some("2")], &[Some("3")]], false);
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, three(), window, cx));
        vcx.run_until_parked();
        let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());
        controls.update_in(&mut vcx, |c, window, cx| c.filter_by_value(&jnana_db::Column::new("id", "int4"), Some("2".into()), false, window, cx));
        vcx.run_until_parked();
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, three(), window, cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.render_frame(cx);
            let said = window.find_all_by_role(gpui_kit::Role::Label);
            assert!(said.iter().any(|l| l.value() == Some("1 of 3 rows, filtered")), "{:?}", said.iter().filter_map(|l| l.value()).collect::<Vec<_>>());
        });
    }

    /// A run that failed keeps the rows the user was reading — clearing
    /// would throw them away for an error that has its own place — and the
    /// bottom line labels them with their time, so kept rows can never pass
    /// for fresh ones (board q23-run-failed, decisions 1 and 2).
    #[gpui_kit::test]
    fn a_failed_run_keeps_the_last_good_rows_and_says_when_they_are_from(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let good = rows(0, "SELECT 1;", &[("?column?", "int4")], &[&[Some("1")]], false);
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, good, window, cx));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.shows_rows()), "the run's own rows show");
        assert!(tab.read_with(&vcx, |t, _| t.stale_rows_at().is_none()), "a run's own rows are never labelled stale");

        let bad = failed(0, "SELECT o.totl FROM orders o;", "ERROR:  column o.totl does not exist");
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, bad, window, cx));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.shows_rows()), "the grid keeps the last good rows after a failure");
        let at = tab.read_with(&vcx, |t, _| t.stale_rows_at().cloned()).expect("the kept rows say when they are from");
        assert_eq!(at.len(), 5, "a clock time, as 15:18: {at}");
        // Back on the kept rows' own tab, the line is told the same time, so
        // the two surfaces agree.
        tab.update_in(&mut vcx, |t, window, cx| t.select_result_tab(1, window, cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
        let line = tab.read_with(&vcx, |t, cx| t.results_controls().read(cx).stale().cloned());
        assert_eq!(line, Some(crate::StaleRows::LastRunFailed { at: at.clone() }), "the bottom line says the rows are from {at}");
    }

    /// The events of `sql` returning `n` numbered rows, its end last.
    fn run_of(sql: &str, n: usize) -> Vec<jnana_db::StreamEvent> {
        let ids: Vec<String> = (0..n).map(|i| i.to_string()).collect();
        let cells: Vec<[Option<&str>; 1]> = ids.iter().map(|i| [Some(i.as_str())]).collect();
        let refs: Vec<&[Option<&str>]> = cells.iter().map(|c| c.as_slice()).collect();
        rows(0, sql, &[("id", "int4")], &refs, false)
    }

    /// Those events without the end: rows still arriving.
    fn arriving(sql: &str, n: usize) -> Vec<jnana_db::StreamEvent> {
        let mut events = run_of(sql, n);
        events.pop();
        events
    }

    /// Whether the bottom line says `words` now. A button is named by its
    /// label; plain words are a label's value, and the line joins what it
    /// says of the rows to the run's time with " · ".
    fn line_says(vcx: &mut VisualTestContext, words: &'static str) -> bool {
        vcx.update(|window, cx| {
            window.render_frame(cx);
            if window.try_find("paging").is_none() {
                return false;
            }
            window.within("paging").elements().iter().any(|e| {
                e.label() == Some(words)
                    || (e.role() == Some(gpui_kit::Role::Label) && e.value().is_some_and(|said| said.split(" · ").any(|part| part == words)))
            })
        })
    }

    /// Rows show as they arrive, counted and said to be loading; a stop keeps
    /// them, and the line does not claim they are all.
    #[gpui_kit::test]
    fn rows_arriving_say_loading_and_a_stop_keeps_them(cx: &mut TestAppContext) {
        let conn = Uuid::new_v4();
        let (tab, vcx) = open(cx, move |window, cx| QueryTab::new_table(conn, TableTarget::new("public", "orders"), window, cx));
        let sql = "SELECT * FROM public.orders LIMIT 1000;";
        let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        tab.update_in(vcx, |t, window, cx| {
            t.pending = None;
            t.simulate_running(handle, false, cx);
            t.run_kind = Some(crate::tab::RunKind::Table);
            t.play_events(Engine::Postgres, arriving(sql, 340), window, cx);
        });
        assert!(line_says(vcx, "340 rows") && line_says(vcx, "Loading…"));
        // The next rows of the same statement.
        let more = arriving(sql, 340).pop().expect("the rows");
        tab.update_in(vcx, |t, window, cx| t.play_events(Engine::Postgres, vec![more], window, cx));
        assert!(line_says(vcx, "680 rows"), "the count grows");

        let stopped = failed(0, sql, "ERROR: canceling statement due to user request").pop().expect("its end");
        tab.update_in(vcx, |t, window, cx| {
            // As Esc leaves it, without the request a real one sends off.
            t.running.as_mut().expect("still running").cancelling = true;
            t.play_events(Engine::Postgres, vec![stopped], window, cx);
            t.finish(1, window, cx);
        });
        for words in ["First 680 rows", "stopped before the end", "Load 1,000 more"] {
            assert!(line_says(vcx, words), "the bottom line says {words:?}");
        }
        assert!(!line_says(vcx, "Loading…"));
        assert!(tab.read_with(vcx, |t, _| t.load_problem().is_none()), "the grid stays up");
    }

    /// "Load 1,000 more" adds its page as it arrives; an error part-way keeps
    /// what came and still offers the rest.
    #[gpui_kit::test]
    fn a_page_streams_into_the_grid_and_an_error_keeps_what_came(cx: &mut TestAppContext) {
        let conn = Uuid::new_v4();
        let (tab, vcx) = open(cx, move |window, cx| QueryTab::new_table(conn, TableTarget::new("public", "orders"), window, cx));
        let sql = "SELECT * FROM public.orders LIMIT 1000;";
        ran_rows(&tab, vcx, sql, 1000);
        let controls = tab.read_with(vcx, |t, _| t.results_controls().clone());
        controls.update(vcx, |c, cx| c.page_for_test(1000, arriving(sql, 340), cx));
        assert!(line_says(vcx, "1,340 rows") && line_says(vcx, "Loading…"));

        let broke = failed(0, sql, "ERROR: connection timed out").pop().expect("its end");
        controls.update(vcx, |c, cx| c.page_for_test(1000, vec![broke], cx));
        assert!(line_says(vcx, "First 1,340 rows") && line_says(vcx, "Load 1,000 more"));

        controls.update(vcx, |c, cx| c.page_for_test(1000, run_of(sql, 50), cx));
        assert!(line_says(vcx, "1,390 rows") && !line_says(vcx, "Load 1,000 more"), "that was the last of them");
    }

    /// While a page loads nothing else runs in the tab; Cancel (Esc) cancels
    /// it on the server, keeps what came, and the tab is free at once.
    #[gpui_kit::test]
    fn cancel_stops_a_page_which_holds_the_tab_until_then(cx: &mut TestAppContext) {
        let conn = Uuid::new_v4();
        let (tab, vcx) = open(cx, move |window, cx| QueryTab::new_table(conn, TableTarget::new("public", "orders"), window, cx));
        let sql = "SELECT * FROM public.orders LIMIT 1000;";
        ran_rows(&tab, vcx, sql, 1000);
        let controls = tab.read_with(vcx, |t, _| t.results_controls().clone());
        let (handle, probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        let server = controls.update(vcx, |c, cx| c.page_stream_for_test(handle, 1000, cx)).expect("a grid to page");
        let mut events = arriving(sql, 340).into_iter();
        for event in events.by_ref() {
            server.try_send(event).expect("the page is listening");
        }
        vcx.run_until_parked();
        assert!(line_says(vcx, "1,340 rows") && line_says(vcx, "Loading…"));
        assert!(tab.read_with(vcx, |t, cx| t.is_paging(cx)));

        let asked = tab.read_with(vcx, |t, _| t.run_requests().len());
        tab.update_in(vcx, |t, window, cx| t.run_table_query(window, cx));
        assert_eq!(tab.read_with(vcx, |t, _| t.run_requests().len()), asked, "blocked, and not queued");

        tab.update(vcx, |t, cx| t.cancel(cx));
        vcx.run_until_parked();
        assert_eq!(probe.cancels(), 1, "cancelled on the server");
        assert!(!tab.read_with(vcx, |t, cx| t.is_paging(cx)));
        for words in ["First 1,340 rows", "cancelled before the end", "Load 1,000 more"] {
            assert!(line_says(vcx, words), "the bottom line says {words:?}");
        }
        let late = arriving(sql, 340).pop().expect("the rows");
        assert!(server.try_send(late).is_err(), "nothing more of it can arrive");
        assert_eq!(tab.read_with(vcx, |t, _| t.run_requests().len()), asked, "the blocked press never runs");
        tab.update_in(vcx, |t, window, cx| t.run_table_query(window, cx));
        assert_eq!(tab.read_with(vcx, |t, _| t.run_requests().len()), asked + 1, "the next run works straight away");
    }

    /// A query tab's page runs the statement again: stopping it leaves the
    /// rows that were there as they were.
    #[gpui_kit::test]
    fn cancel_of_a_statements_page_leaves_its_rows(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        ran_rows(&tab, &mut vcx, "SELECT 1;", 3);
        let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());
        let (handle, probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        let _server = controls.update(&mut vcx, |c, cx| c.page_stream_for_test(handle, 1000, cx)).expect("a grid to page");
        vcx.run_until_parked();
        tab.update(&mut vcx, |t, cx| t.cancel(cx));
        vcx.run_until_parked();
        assert_eq!(probe.cancels(), 1);
        assert!(!tab.read_with(&vcx, |t, cx| t.is_paging(cx)));
        assert!(line_says(&mut vcx, "3 rows") && !line_says(&mut vcx, "before the end"));
        assert!(line_says(&mut vcx, "Load more cancelled by you"), "who cancelled it, beside the rows loaded");
        tab.read_with(&vcx, |t, _| {
            assert!(t.messages().iter().any(|m| m.title == "Load more cancelled by you: 3 rows are loaded."));
        });
    }

    #[gpui_kit::test]
    fn run_pressed_while_a_statement_runs_says_why_nothing_started(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        ran_rows(&tab, &mut vcx, "SELECT 1;", 3);
        let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        tab.update(&mut vcx, |t, cx| t.simulate_running(handle, false, cx));
        vcx.run_until_parked();
        let line = |vcx: &mut VisualTestContext| {
            vcx.update(|window, cx| {
                window.render_frame(cx);
                window.find("running-line").label().map(|l| l.to_string())
            })
        };
        const WHY: &str = "Nothing else runs until it ends (Esc stops it).";
        assert!(line(&mut vcx).is_some_and(|l| !l.ends_with(WHY)));
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement(window, cx));
        vcx.run_until_parked();
        assert!(line(&mut vcx).is_some_and(|l| l.ends_with(WHY)));
    }

    /// A time limit that passed with the statement left running: the line
    /// says so, and Stop beside it cancels as Esc does.
    #[gpui_kit::test]
    fn a_statement_left_running_past_its_limit_is_said_with_stop(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let (handle, probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        tab.update(&mut vcx, |t, cx| {
            t.simulate_running(handle, false, cx);
            t.simulate_past_limit("The time limit of 30 s has passed.", cx);
        });
        vcx.run_until_parked();
        let line = vcx.update(|window, cx| {
            window.render_frame(cx);
            window.find("running-line").label().map(|l| l.to_string())
        });
        assert_eq!(line.as_deref(), Some("The time limit of 30 s has passed."));
        vcx.update(|window, cx| {
            window.render_frame(cx);
            window.click("past-limit-stop", cx);
        });
        vcx.run_until_parked();
        assert_eq!(probe.cancels(), 1);
    }

    /// What a Stop was answered is read whole in a narrow tab: it wraps, and
    /// its button stays inside the window.
    #[gpui_kit::test]
    fn a_long_running_line_wraps_and_is_never_cut(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        const SAID: &str = "The server hasn’t taken the cancel. Press Stop again to close the connection. Changes not yet committed are undone, and whether the COMMIT went through is then unknown.";
        vcx.simulate_resize(gpui_kit::size(gpui_kit::px(600.), gpui_kit::px(700.)));
        tab.update(&mut vcx, |t, cx| {
            t.simulate_running(handle, false, cx);
            t.simulate_past_limit(SAID, cx);
        });
        for _ in 0..2 {
            vcx.run_until_parked();
            vcx.update(|window, cx| window.render_frame(cx));
        }
        vcx.update(|window, _| {
            let line = window.find("running-line");
            assert_eq!(line.label(), Some(SAID), "whole, in the tree");
            let (said, stop, width) = (line.bounds(), window.find("past-limit-stop").bounds(), window.bounds().size.width);
            assert!(said.size.height > gpui_kit::px(30.), "more than one line: {said:?}");
            assert!(said.right() <= stop.left() + gpui_kit::px(0.5) && stop.right() <= width, "{said:?} {stop:?} in {width:?}");
        });
    }

    /// Quick Stops answered with the same failure are said once.
    #[gpui_kit::test]
    fn the_same_failed_stop_is_said_once(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let (handle, probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        probe.answers(jnana_db::CancelError::Failed("The control session did not open.".into()));
        tab.update(&mut vcx, |t, cx| {
            t.simulate_running(handle, false, cx);
            t.cancel(cx);
            t.cancel(cx);
        });
        vcx.run_until_parked();
        assert_eq!(probe.cancels(), 2);
        let said = tab.read_with(&vcx, |t, _| t.messages().iter().filter(|m| m.title == "Couldn’t cancel the statement").count());
        assert_eq!(said, 1);
    }

    /// While an agent's run goes on, the same line says whose it is.
    #[gpui_kit::test]
    fn run_pressed_during_an_agents_run_names_whose_it_is(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        tab.update(&mut vcx, |t, cx| {
            t.set_agent_strip(Some(("RaviBot", None, "is running this file.")), cx);
            t.set_next_run_reason(Some("Count the orders".into()));
            t.simulate_running(handle, false, cx);
        });
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement(window, cx));
        vcx.run_until_parked();
        let line = vcx.update(|window, cx| {
            window.render_frame(cx);
            window.find("running-line").label().map(|l| l.to_string())
        });
        assert!(line.as_deref().is_some_and(|l| l.ends_with("This is RaviBot’s run. Nothing else runs until it ends (Esc stops it).")), "{line:?}");
    }

    /// Under a sort of the fetched rows, rows arriving slot in and the chosen
    /// cell goes with its value.
    #[gpui_kit::test]
    fn the_chosen_cell_keeps_its_value_as_rows_arrive(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        let columns = [("n", "int4")];
        let mut first = rows(0, "SELECT n;", &columns, &[&[Some("3")], &[Some("1")]], false);
        first.pop();
        tab.update_in(&mut vcx, |t, window, cx| {
            t.simulate_running(handle, false, cx);
            t.play_events(Engine::Postgres, first, window, cx);
        });
        let table = tab.read_with(&vcx, |t, _| t.selected_table()).expect("its grid");
        table.update(&mut vcx, |t, cx| {
            t.delegate_mut().cycle_sort(0);
            t.set_selected_cell(0, 1, cx);
        });
        let mut next = rows(0, "SELECT n;", &columns, &[&[Some("0")]], false);
        next.pop();
        let next = next.pop().expect("the rows");
        tab.update_in(&mut vcx, |t, window, cx| t.play_events(Engine::Postgres, vec![next], window, cx));
        table.read_with(&vcx, |t, _| {
            let (row, _) = t.selected_cell().expect("still chosen");
            assert_eq!((row, t.delegate().value(row, 0)), (1, Some("1")));
        });
    }

    /// Finishes a run of `sql` returning `n` rows: the tab's table query when
    /// the tab is a table tab, else the editor's statement.
    fn ran_rows(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext, sql: &str, n: usize) {
        let events = run_of(sql, n);
        if !tab.read_with(vcx, |t, _| t.is_table_tab()) {
            tab.update_in(vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, events, window, cx));
            vcx.run_until_parked();
            return;
        }
        let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        tab.update_in(vcx, |t, _, cx| {
            t.pending = None;
            t.simulate_running(handle, false, cx);
            t.run_kind = Some(crate::tab::RunKind::Table);
        });
        // Each event in an update of its own, as the run's stream delivers
        // them: the result line watches the grid from the one that makes it.
        for event in events {
            tab.update_in(vcx, |t, window, cx| t.play_events(Engine::Postgres, vec![event], window, cx));
        }
        tab.update_in(vcx, |t, window, cx| t.finish(1, window, cx));
        vcx.run_until_parked();
    }

    /// The rows Activity kept of the run of `sql` just finished, and of how
    /// many.
    fn kept_of(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext, sql: &str) -> (usize, usize) {
        let tag = tab.read_with(vcx, |t, _| t.activity_tag());
        vcx.update(|_, cx| {
            let log = jnana_connections::StatementLog::try_global(cx).expect("the statement log");
            log.read(cx).activity().push(jnana_db::ActivityEntry { sql: sql.into(), tab: Some(tag), ..Default::default() });
        });
        tab.update(vcx, |t, cx| {
            t.sync_log(cx);
            let kept = t.log.results.values().next_back().expect("a kept result");
            (kept.cells.len() / kept.columns.len(), kept.total)
        })
    }

    /// A table tab's grid holds its page of 1,000; its Activity keeps 100 of
    /// them.
    #[gpui_kit::test]
    fn activity_keeps_100_rows_of_a_table_tabs_result(cx: &mut TestAppContext) {
        let conn = Uuid::new_v4();
        let (table, vcx) = open(cx, move |window, cx| QueryTab::new_table(conn, TableTarget::new("public", "orders"), window, cx));
        let sql = "SELECT * FROM public.orders LIMIT 1000;";
        ran_rows(&table, vcx, sql, 1000);
        assert_eq!(kept_of(&table, vcx, sql), (100, 1000));
    }

    #[gpui_kit::test]
    fn activity_keeps_500_rows_of_a_query_tabs_result(cx: &mut TestAppContext) {
        let (query, mut vcx) = file_tab(cx);
        ran_rows(&query, &mut vcx, "SELECT 1;", 600);
        assert_eq!(kept_of(&query, &mut vcx, "SELECT 1;"), (500, 600));
    }

    /// The bottom line of a table tab says it holds the first rows while the
    /// server has more, and the count alone once it has them all.
    #[gpui_kit::test]
    fn a_table_tab_with_more_on_the_server_says_first_rows(cx: &mut TestAppContext) {
        let conn = Uuid::new_v4();
        let (tab, vcx) = open(cx, move |window, cx| QueryTab::new_table(conn, TableTarget::new("public", "orders"), window, cx));
        let sql = "SELECT * FROM public.orders LIMIT 1000;";
        ran_rows(&tab, vcx, sql, 1000);
        for said in ["First 1,000 rows", "Load 1,000 more", "Load all"] {
            assert!(line_says(vcx, said), "the bottom line says {said:?}");
        }
        ran_rows(&tab, vcx, sql, 150);
        assert!(line_says(vcx, "150 rows"), "all of them: the count alone");
        assert!(!line_says(vcx, "Load 1,000 more"));
    }

    /// From the first row's top to the second's, in the grid on show.
    fn row_pitch(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> gpui_kit::Pixels {
        settle(tab, vcx);
        vcx.update(|window, cx| {
            window.render_frame(cx);
            window.find("table-cell:1:0").bounds().top() - window.find("table-cell:0:0").bounds().top()
        })
    }

    /// Board `compact-rows`: more than 50 rows are compact, 50 are not.
    #[gpui_kit::test]
    fn a_result_of_more_than_50_rows_is_compact(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        ran_rows(&tab, &mut vcx, "SELECT 1;", 51);
        assert_eq!(row_pitch(&tab, &mut vcx), gpui_kit::px(22.));
        ran_rows(&tab, &mut vcx, "SELECT 1;", 50);
        assert_eq!(row_pitch(&tab, &mut vcx), gpui_kit::px(30.));
    }

    /// The first rows decide: more arriving change nothing, and neither does
    /// Load more.
    #[gpui_kit::test]
    fn the_row_height_stays_as_the_first_rows_decided_it(cx: &mut TestAppContext) {
        let conn = Uuid::new_v4();
        let (tab, vcx) = open(cx, move |window, cx| QueryTab::new_table(conn, TableTarget::new("public", "orders"), window, cx));
        let sql = "SELECT * FROM public.orders LIMIT 1000;";
        let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
        tab.update_in(vcx, |t, _, cx| {
            t.pending = None;
            t.simulate_running(handle, false, cx);
            t.run_kind = Some(crate::tab::RunKind::Table);
        });
        for event in arriving(sql, 40) {
            tab.update_in(vcx, |t, window, cx| t.play_events(Engine::Postgres, vec![event], window, cx));
        }
        assert_eq!(row_pitch(&tab, vcx), gpui_kit::px(30.));
        let more = arriving(sql, 340).pop().expect("the rows");
        tab.update_in(vcx, |t, window, cx| t.play_events(Engine::Postgres, vec![more], window, cx));
        assert_eq!(row_pitch(&tab, vcx), gpui_kit::px(30.), "380 rows by now");

        ran_rows(&tab, vcx, sql, 1000);
        assert_eq!(row_pitch(&tab, vcx), gpui_kit::px(22.));
        let controls = tab.read_with(vcx, |t, _| t.results_controls().clone());
        controls.update(vcx, |c, cx| c.page_for_test(1000, run_of(sql, 50), cx));
        assert!(line_says(vcx, "1,050 rows"));
        assert_eq!(row_pitch(&tab, vcx), gpui_kit::px(22.));
    }

    /// A run with rows brings its result forward; a failed one brings
    /// Activity, where the server's own words are.
    #[gpui_kit::test]
    fn rows_bring_the_result_forward_and_a_failure_brings_activity(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let good = rows(0, "SELECT 1;", &[("?column?", "int4")], &[&[Some("1")]], false);
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, good, window, cx));
        vcx.run_until_parked();
        assert!(!tab.read_with(&vcx, |t, _| t.activity_front()), "the rows are what is read next");
        vcx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("paging").is_some(), "the bottom line is drawn");
        });

        let bad = failed(0, "SELECT o.totl FROM orders o;", "ERROR:  column o.totl does not exist");
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, bad, window, cx));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.activity_front()), "a failed run brings Activity forward");
        vcx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("activity-log").is_some(), "drawn in the result's place");
            assert!(window.try_find("paging").is_none(), "with no result's bottom line under it");
        });
    }

    /// Several statements bring Activity forward, which shows them all, with
    /// a result tab for each; one alone brings its result.
    #[gpui_kit::test]
    fn several_statements_bring_activity_forward(cx: &mut TestAppContext) {
        use crate::tab::RunKind;
        let (tab, mut vcx) = file_tab_with(cx, "SELECT 1;\nSELECT 2;\n");
        let answer: super::super::test_support::SimulatedRuns = std::rc::Rc::new(|script: &str, _, _| {
            let statements = script.lines().filter(|l| !l.trim().is_empty());
            Some(jnana_db::Gated::Ran(statements.enumerate().flat_map(|(ix, sql)| rows(ix, sql, &[("n", "int4")], &[&[Some("1")]], false)).collect()))
        });
        let run = |vcx: &mut VisualTestContext, kind: RunKind| {
            tab.update_in(vcx, |t, window, cx| t.start_simulated(kind, answer.clone(), window, cx));
            vcx.run_until_parked();
            tab.read_with(vcx, |t, cx| (t.activity_front(), t.output_receipts(cx).0.len()))
        };
        assert_eq!(run(&mut vcx, RunKind::Script), (true, 2), "the whole file");
        assert_eq!(run(&mut vcx, RunKind::Numbered(1)), (false, 1), "one statement: its rows");
        assert_eq!(run(&mut vcx, RunKind::Range(0, 1)), (true, 2), "a few of them");
    }

    /// Before any run the panel lists what can be done; in a narrow window
    /// the list takes the panel's width, nothing past its sides.
    #[gpui_kit::test]
    fn the_start_commands_stay_inside_a_narrow_panel(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        for width in [1000., 300.] {
            vcx.simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(700.)));
            settle(&tab, &mut vcx);
            vcx.update(|window, _| {
                let panel = window.find("start-commands").bounds();
                for id in ["start-table", "start-run", "start-history", "start-palette", "start-explain", "start-connection"] {
                    let at = window.find(id).bounds();
                    assert!(at.left() >= panel.left() && at.right() <= panel.right(), "{width}: {id} {at:?} in {panel:?}");
                }
            });
        }
    }

    /// Board "table-result-bar", the query tab: the commands stand on the
    /// result's tabs, before the panel's own, and go with Activity; as the
    /// bar narrows Raw and Export, then Copy, move into ⋯.
    #[gpui_kit::test]
    fn the_commands_stand_on_the_row_and_move_into_the_options_as_it_narrows(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let good = rows(0, "SELECT 1;", &[("?column?", "int4")], &[&[Some("1")]], false);
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, good, window, cx));
        let ids = ["raw-results", "copy-results", "copy-as", "export", "panel-options"];
        let at = |vcx: &mut VisualTestContext, width: f32| {
            vcx.simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(700.)));
            settle(&tab, vcx);
            vcx.update(|window, _| ids.map(|id| window.try_find(id).map(|e| e.bounds())))
        };

        let wide = at(&mut vcx, 1000.).map(|b| b.expect("all on a wide bar"));
        for pair in wide.windows(2) {
            // Copy and its arrow touch; layout rounds each to half a pixel.
            let past = pair[0].right() - pair[1].left();
            assert!(past < gpui_kit::px(1.) && pair[0].top() == pair[1].top(), "in order on one row: {pair:?}");
        }
        tab.update_in(&mut vcx, |t, window, cx| t.show_activity(window, cx));
        assert_eq!(at(&mut vcx, 1000.).map(|b| b.is_some()), [false, false, false, false, true], "nothing to act on");
        tab.update_in(&mut vcx, |t, window, cx| t.select_result_tab(1, window, cx));

        assert_eq!(at(&mut vcx, 420.).map(|b| b.is_some()), [false, true, true, false, true]);
        assert_eq!(at(&mut vcx, 280.).map(|b| b.is_some()), [false, false, false, false, true]);
        vcx.update(|window, cx| window.click("panel-options", cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.render_frame(cx);
            for label in ["Copy", "Show raw results", "Export…"] {
                assert!(window.try_find_by_label(label).is_some(), "{label} is in the options");
            }
        });
    }

    /// A result's tab says its statement, rows and whether more wait on the
    /// server; its Raw, Copy and Export stand on the same row, and go where a
    /// statement only changed rows.
    #[gpui_kit::test]
    fn the_row_names_the_result_and_carries_its_commands(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let good = rows(0, "SELECT 1;", &[("?column?", "int4")], &[&[Some("1")]], true);
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, good, window, cx));
        settle(&tab, &mut vcx);
        vcx.update(|window, _| {
            assert_eq!(window.find("output-kind-value").label(), Some("Statement 1, more than 1 row selected"));
            assert!(window.try_find("raw-results").is_some() && window.try_find("copy-results").is_some());
        });

        let write = affected(0, "UPDATE t SET a = 1 WHERE b;", 9);
        tab.update_in(&mut vcx, |t, window, cx| {
            t.replay_run(Engine::Postgres, 1, write, window, cx);
            t.select_result_tab(1, window, cx);
        });
        settle(&tab, &mut vcx);
        vcx.update(|window, _| {
            assert!(window.try_find("raw-results").is_none(), "no rows to show raw or copy");
        });
    }

    /// A file run whose statement the user cancelled says the rest was
    /// stopped; the same error nobody asked for (a server's own statement
    /// timeout answers 57014 too) says it failed.
    #[gpui_kit::test]
    fn a_cancelled_run_says_stopped_and_a_timeout_says_failed(cx: &mut TestAppContext) {
        for (asked, why) in [(true, crate::Unsent::Stopped), (false, crate::Unsent::Failed)] {
            let (tab, mut vcx) = file_tab_with(cx, "SELECT pg_sleep(9);\nSELECT 2;\n");
            let (run, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
            tab.update_in(&mut vcx, |t, window, cx| {
                t.simulate_running(run, false, cx);
                if asked {
                    t.cancel(cx);
                }
                t.play_events(Engine::Postgres, failed(0, "SELECT pg_sleep(9);", "ERROR: 57014 canceling statement"), window, cx);
                t.finish(2, window, cx);
            });
            settle(&tab, &mut vcx);
            let said: Vec<String> = tab.read_with(&vcx, |t, _| t.not_sent_notes().into_iter().filter(|n| n.not_run).map(|n| n.sentence).collect());
            assert_eq!(said, [why.sentence()], "asked to stop: {asked}");
        }
    }

    /// Forty results: the chosen one is brought into view and the ones out of
    /// view are counted at the end they lie at.
    #[gpui_kit::test]
    fn many_results_scroll_to_the_chosen_one_and_count_the_rest(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let many: Vec<_> = (0..40).flat_map(|n| rows(n, "SELECT 1;", &[("?column?", "int4")], &[&[Some("1")]], false)).collect();
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 40, many, window, cx));
        settle(&tab, &mut vcx);
        vcx.update(|window, _| {
            assert!(window.try_find("output-kind-before").is_some(), "the last one is chosen: the first are out of view");
            assert!(window.try_find("output-kind-after").is_none());
        });
        tab.update_in(&mut vcx, |t, window, cx| t.select_result_tab(1, window, cx));
        settle(&tab, &mut vcx);
        vcx.update(|window, _| {
            assert!(window.try_find("output-kind-after").is_some(), "now the last are");
            assert!(window.try_find("output-kind-before").is_none());
        });
    }

    /// A pane made narrower keeps the tab in front in what room is left.
    #[gpui_kit::test]
    fn a_narrower_pane_keeps_the_chosen_result_in_view(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let many: Vec<_> = (0..40).flat_map(|n| rows(n, "SELECT 1;", &[("?column?", "int4")], &[&[Some("1")]], false)).collect();
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 40, many, window, cx));
        settle(&tab, &mut vcx);
        tab.update_in(&mut vcx, |t, window, cx| t.select_result_tab(20, window, cx));
        settle(&tab, &mut vcx);
        for width in [900., 620.] {
            vcx.simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(700.)));
            settle(&tab, &mut vcx);
            vcx.update(|window, _| {
                let chosen = window.find("output-kind-tab-19").bounds();
                let before = window.find("output-kind-before").bounds();
                let after = window.find("output-kind-after").bounds();
                assert!(chosen.left() >= before.right() && chosen.left() < after.left(), "at {width}: {chosen:?} between {before:?} and {after:?}");
            });
        }
    }

    /// What lands in Activity while a result is in front is counted as new on
    /// its tab, and is not once Activity has been looked at.
    #[gpui_kit::test]
    fn the_activity_tab_counts_what_has_not_been_looked_at(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let good = rows(0, "SELECT 1;", &[("?column?", "int4")], &[&[Some("1")]], false);
        tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, good, window, cx));
        settle(&tab, &mut vcx);
        logged(&tab, &mut vcx);
        settle(&tab, &mut vcx);
        vcx.update(|window, _| {
            window.find_by_label("Activity, 1 statement, 1 new");
        });
        tab.update_in(&mut vcx, |t, window, cx| t.select_result_tab(0, window, cx));
        settle(&tab, &mut vcx);
        tab.update_in(&mut vcx, |t, window, cx| t.select_result_tab(1, window, cx));
        settle(&tab, &mut vcx);
        vcx.update(|window, _| {
            window.find_by_label("Activity, 1 statement");
        });
    }

    /// Draws a few frames, running what each asks for in the next.
    fn settle(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) {
        for _ in 0..4 {
            tab.update(vcx, |_, cx| cx.notify());
            vcx.run_until_parked();
            vcx.update(|window, cx| {
                window.render_frame(cx);
                window.simulate_next_frame(cx);
            });
        }
    }

    /// One more statement of this tab's in the log.
    fn logged(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> u64 {
        let tag = tab.read_with(vcx, |t, _| t.activity_tag());
        vcx.update(|_, cx| {
            let log = jnana_connections::StatementLog::try_global(cx).expect("the statement log");
            log.read(cx).activity().push(jnana_db::ActivityEntry { sql: "select * from orders".into(), tab: Some(tag), ..Default::default() })
        })
    }

    /// Another part of the window, to ask for frames from.
    #[derive(Default)]
    struct Pane {
        renders: usize,
    }

    impl gpui_kit::Render for Pane {
        fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
            self.renders += 1;
            gpui_kit::div()
        }
    }

    /// A window with a tab and, beside it, another pane.
    struct Beside {
        view: gpui_kit::AnyView,
        pane: Entity<Pane>,
    }

    impl gpui_kit::Render for Beside {
        fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
            use gpui_kit::{ParentElement as _, Styled as _, div};
            div()
                .flex()
                .size_full()
                .child(div().flex_1().h_full().child(self.view.clone()))
                .child(div().flex_1().h_full().child(self.pane.clone()))
        }
    }

    fn beside(
        cx: &mut TestAppContext,
        view: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> gpui_kit::AnyView + 'static,
    ) -> (gpui_kit::AnyView, Entity<Pane>, VisualTestContext) {
        let (handle, host) = cx
            .update(|cx| {
                gpui_kit::open_window(Default::default(), cx, |window, cx| {
                    let view = view(window, cx);
                    let pane = cx.new(|_| Pane::default());
                    cx.new(|_| Beside { view, pane })
                })
            })
            .expect("open the test window");
        let vcx = VisualTestContext::from_window(handle, cx);
        vcx.run_until_parked();
        let (view, pane) = host.read_with(&vcx, |b, _| (b.view.clone(), b.pane.clone()));
        (view, pane, vcx)
    }

    /// The other pane changes: one frame of the window.
    fn frame_beside(pane: &Entity<Pane>, vcx: &mut VisualTestContext) {
        pane.update(vcx, |_, cx| cx.notify());
        vcx.run_until_parked();
    }

    fn log_renders(tab: &Entity<QueryTab>, vcx: &VisualTestContext) -> usize {
        tab.read_with(vcx, |t, cx| t.log_view.read(cx).renders)
    }

    /// Activity is drawn once for what changes it: a frame provoked in
    /// another part of the window reuses it.
    #[gpui_kit::test]
    fn a_frame_provoked_elsewhere_does_not_draw_activity_again(cx: &mut TestAppContext) {
        setup(cx);
        let (view, pane, mut vcx) = beside(cx, |window, cx| cx.new(|cx| QueryTab::new(None, FILE.into(), false, window, cx)).into());
        let tab = view.downcast::<QueryTab>().ok().expect("the query tab");
        logged(&tab, &mut vcx);
        tab.update_in(&mut vcx, |t, window, cx| t.show_activity(window, cx));
        settle(&tab, &mut vcx);
        let (drawn, frames) = (log_renders(&tab, &vcx), pane.read_with(&vcx, |p, _| p.renders));
        assert!(drawn > 0, "Activity is drawn by its own view");
        frame_beside(&pane, &mut vcx);
        frame_beside(&pane, &mut vcx);
        assert!(pane.read_with(&vcx, |p, _| p.renders) > frames, "the window drew again");
        assert_eq!(log_renders(&tab, &vcx), drawn, "and reused Activity");
        tab.update(&mut vcx, |_, cx| cx.notify());
        vcx.run_until_parked();
        assert_eq!(log_renders(&tab, &vcx), drawn, "nor does the tab's notify when nothing Activity shows changed");
    }

    /// `change`, then the frames it brings on its own, draw Activity again.
    fn draws(tab: &Entity<QueryTab>, what: &str, vcx: &mut VisualTestContext, change: impl FnOnce(&mut VisualTestContext)) {
        let before = log_renders(tab, vcx);
        change(vcx);
        vcx.run_until_parked();
        assert!(log_renders(tab, vcx) > before, "{what} draws Activity");
    }

    /// Typing and moving in the tab's editor leave Activity as drawn; what it
    /// shows draws it again. Each step ends in `run_until_parked` alone:
    /// `render_frame` would redraw everything.
    #[gpui_kit::test]
    fn activity_is_drawn_again_only_for_what_it_shows(cx: &mut TestAppContext) {
        use crate::tab::log::{KeptResult, Key};
        let (tab, mut vcx) = file_tab(cx);
        let seq = logged(&tab, &mut vcx);
        tab.update_in(&mut vcx, |t, window, cx| {
            let cells = (0..8).map(|i| Some(i.to_string().into())).collect();
            t.log.results.insert(seq, KeptResult::of(vec![jnana_db::Column::new("id", "int4")], cells, 8));
            t.show_activity(window, cx);
        });
        settle(&tab, &mut vcx);
        focus_editor(&tab, &mut vcx);
        // The first key after the pointer redraws the whole window (gpui).
        vcx.simulate_input("x");
        settle(&tab, &mut vcx);

        let drawn = log_renders(&tab, &vcx);
        let text = tab.read_with(&vcx, |t, cx| t.sql(cx));
        vcx.simulate_input("select 2");
        vcx.simulate_keystrokes("left left up");
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
        assert_ne!(tab.read_with(&vcx, |t, cx| t.sql(cx)), text, "the editor took the typing");
        assert_eq!(log_renders(&tab, &vcx), drawn, "typing and the cursor don't draw Activity");

        draws(&tab, "a new statement of a run", &mut vcx, |vcx| {
            logged(&tab, vcx);
            // The statement log announces what it got once a frame.
            vcx.executor().advance_clock(Duration::from_secs(1));
        });
        draws(&tab, "choosing a block", &mut vcx, |vcx| {
            tab.update(vcx, |t, cx| {
                t.log.selected = Some(Key::Entry(seq));
                cx.notify();
            });
        });
    }

    /// Two rows of two columns, in front as the result of a run.
    fn with_a_result(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) {
        tab.update_in(vcx, |t, window, cx| {
            let data: [&[Option<&str>]; 2] = [&[Some("1"), Some("a")], &[Some("2"), Some("b")]];
            t.replay_run(Engine::Postgres, 1, rows(0, "SELECT 1;", &[("id", "int4"), ("name", "text")], &data, false), window, cx);
        });
        settle(tab, vcx);
    }

    /// The grid is drawn once for what changes it: a frame provoked in
    /// another part of the window, or typing in the tab's editor, reuses it.
    /// Each step ends in `run_until_parked` alone: `render_frame` would
    /// redraw everything.
    #[gpui_kit::test]
    fn the_result_grid_is_drawn_again_only_for_what_it_shows(cx: &mut TestAppContext) {
        use crate::grid_view::draws;
        setup(cx);
        let (view, pane, mut vcx) = beside(cx, |window, cx| cx.new(|cx| QueryTab::new(None, FILE.into(), false, window, cx)).into());
        let tab = view.downcast::<QueryTab>().ok().expect("the query tab");
        with_a_result(&tab, &mut vcx);
        let drawn = draws();
        assert!(drawn > 0, "the grid is drawn by its own view");
        let frames = pane.read_with(&vcx, |p, _| p.renders);
        frame_beside(&pane, &mut vcx);
        frame_beside(&pane, &mut vcx);
        assert!(pane.read_with(&vcx, |p, _| p.renders) > frames, "the window drew again");
        tab.update(&mut vcx, |_, cx| cx.notify());
        vcx.run_until_parked();
        assert_eq!(draws(), drawn, "neither a frame beside the tab nor the tab's notify draws the grid");

        focus_editor(&tab, &mut vcx);
        // The first key after the pointer redraws the whole window (gpui).
        vcx.simulate_input("x");
        settle(&tab, &mut vcx);
        let drawn = draws();
        let text = tab.read_with(&vcx, |t, cx| t.sql(cx));
        vcx.simulate_input("select 2");
        vcx.simulate_keystrokes("left left up");
        vcx.run_until_parked();
        assert_ne!(tab.read_with(&vcx, |t, cx| t.sql(cx)), text, "the editor took the typing");
        assert_eq!(draws(), drawn, "typing and the cursor don't draw the grid");

        let table = tab.read_with(&vcx, |t, _| t.shown_results()).expect("the result's grid");
        let draws_again = |what: &str, vcx: &mut VisualTestContext, change: &dyn Fn(&mut VisualTestContext)| {
            let before = draws();
            change(vcx);
            vcx.run_until_parked();
            assert!(draws() > before, "{what} draws the grid");
        };
        draws_again("a change to its rows' marks", &mut vcx, &|vcx| {
            table.update(vcx, |t, cx| {
                t.delegate_mut().set_marked(&[1]);
                cx.notify();
            });
        });
        draws_again("a selected cell", &mut vcx, &|vcx| {
            table.update(vcx, |t, cx| t.set_selected_cell(1, 1, cx));
        });
        draws_again("a preference", &mut vcx, &|vcx| {
            vcx.update(|_, cx| jnana_ui::AppPrefs::update(cx, |p| p.show_column_types = !p.show_column_types));
        });
        draws_again("the theme", &mut vcx, &|vcx| {
            vcx.update(|_, cx| {
                let _ = cx.global_mut::<gpui_kit::component::Theme>();
            });
        });
    }

    /// A Terminal block's grid is reused too, when only something beside the
    /// Terminal changes (its transcript itself is not cached).
    #[gpui_kit::test]
    fn a_frame_provoked_elsewhere_does_not_draw_a_terminal_blocks_grid_again(cx: &mut TestAppContext) {
        use jnana_db::{Gated, Outcome, ResultSet, StatementResult};
        use jnana_terminal::TerminalTab;
        setup(cx);
        cx.executor().allow_parking();
        cx.update(|cx| {
            jnana_terminal::init(cx);
            jnana_terminal::grid_host::ResultGridFactory::new(crate::mounted_grid).install(cx);
        });
        let (view, pane, mut vcx) = beside(cx, |window, cx| cx.new(|cx| TerminalTab::new(Uuid::new_v4(), Uuid::new_v4(), true, window, cx)).into());
        let terminal = view.downcast::<TerminalTab>().ok().expect("the terminal");
        terminal.update(&mut vcx, |t, _| {
            t.simulate(std::rc::Rc::new(|text: &str| {
                let result = ResultSet { columns: vec![jnana_db::Column::new("id", "int4")], cells: vec![Some("1".into())], truncated: false };
                Some(Gated::Ran(StatementResult {
                    sql: text.into(),
                    outcome: Outcome::Rows(result),
                    elapsed: Duration::ZERO,
                    error_kind: None,
                    note: None,
                    kind: jnana_db::StatementKind::Read,
                    warnings: 0,
                    sent: None,
                }))
            }))
        });
        terminal.update_in(&mut vcx, |t, window, cx| t.submit("select 1;", window, cx));
        vcx.run_until_parked();
        // A new result is Raw: its switch gives the grid.
        terminal.update(&mut vcx, |t, cx| {
            let id = t.blocks().last().map(|b| b.id).expect("the block");
            t.set_show_as(id, jnana_terminal::ShowAs::Grid, cx).expect("it returned rows");
        });
        for _ in 0..10 {
            vcx.update(|window, cx| {
                window.render_frame(cx);
                window.simulate_next_frame(cx);
            });
            vcx.run_until_parked();
        }
        let drawn = crate::grid_view::draws();
        assert!(drawn > 0, "the block's grid is drawn by its own view");
        frame_beside(&pane, &mut vcx);
        frame_beside(&pane, &mut vcx);
        assert_eq!(crate::grid_view::draws(), drawn, "and reused");
    }

    /// Not a pin: what a frame costs with a long Activity, beside it and in
    /// it, with a result in front, and in the Terminal with as much behind
    /// it. No real text shaping or GPU here, so compare, don't quote.
    ///
    /// cargo test -p jnana-query time_a_frame -- --ignored --nocapture
    #[gpui_kit::test]
    #[ignore = "a timing, read by eye"]
    fn time_a_frame_beside_a_long_activity(cx: &mut TestAppContext) {
        use jnana_db::{Gated, Origin, Outcome, ResultSet, StatementResult};
        use jnana_terminal::TerminalTab;
        const FRAMES: u32 = 20;
        fn sql(i: usize) -> String {
            format!("select o.id, c.name, sum(l.qty * l.price) as total\nfrom orders o\njoin customers c on c.id = o.customer_id\njoin lines l on l.order_id = o.id\nwhere o.id > {i}\ngroup by o.id, c.name\norder by total desc;")
        }
        fn columns(n: usize) -> Vec<jnana_db::Column> {
            (1..=n).map(|c| jnana_db::Column::new(format!("column_{c}"), "text")).collect()
        }
        fn cells(n: usize) -> Vec<Option<Box<str>>> {
            vec![Some("a value here".into()); n]
        }
        // 12 of the 64 are the user's, 9 of those with rows, one 31 wide.
        let mine = |i: usize| i % 5 == 0 && i < 60;
        let width = |i: usize| match i / 5 {
            0 => Some(31),
            1..=8 => Some(5),
            _ => None,
        };
        fn timed(label: &str, vcx: &mut VisualTestContext, mut frame: impl FnMut(&mut VisualTestContext)) {
            let began = std::time::Instant::now();
            for _ in 0..FRAMES {
                frame(vcx);
            }
            eprintln!("{label}: {:.2} ms a frame", began.elapsed().as_secs_f64() * 1000. / f64::from(FRAMES));
        }

        setup(cx);
        cx.executor().allow_parking();
        cx.update(|cx| {
            jnana_ui::AppPrefs::update(cx, |p| p.show_internal_activity = true);
            jnana_terminal::init(cx);
            jnana_terminal::grid_host::ResultGridFactory::new(crate::mounted_grid).install(cx);
        });
        {
            let (view, pane, mut vcx) = beside(cx, |window, cx| cx.new(|cx| QueryTab::new(None, FILE.into(), false, window, cx)).into());
            let tab = view.downcast::<QueryTab>().ok().expect("the query tab");
            let tag = tab.read_with(&vcx, |t, _| t.activity_tag());
            let seqs: Vec<u64> = vcx.update(|_, cx| {
                let log = jnana_connections::StatementLog::try_global(cx).expect("the statement log");
                (0..64)
                    .map(|i| {
                        let origin = if mine(i) { Origin::User } else { Origin::Internal };
                        log.read(cx).activity().push(jnana_db::ActivityEntry { sql: sql(i), origin, tab: Some(tag), ..Default::default() })
                    })
                    .collect()
            });
            tab.update_in(&mut vcx, |t, window, cx| {
                for (i, seq) in seqs.iter().enumerate() {
                    if mine(i) && let Some(n) = width(i) {
                        t.log.results.insert(*seq, crate::tab::log::KeptResult::of(columns(n), cells(n * 5), 5));
                    }
                }
                let names: Vec<String> = (1..=31).map(|c| format!("column_{c}")).collect();
                let header: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "text")).collect();
                let line: Vec<Option<&str>> = vec![Some("a value here"); 31];
                let all: Vec<&[Option<&str>]> = vec![&line[..]; 100];
                t.replay_run(Engine::Postgres, 1, rows(0, "SELECT 1;", &header, &all, false), window, cx);
            });
            settle(&tab, &mut vcx);
            timed("result in front, a frame beside the tab", &mut vcx, |vcx| frame_beside(&pane, vcx));
            focus_editor(&tab, &mut vcx);
            // The first key after the pointer redraws the whole window.
            vcx.simulate_input("x");
            settle(&tab, &mut vcx);
            let before = crate::grid_view::draws();
            timed("result in front, a key in the editor", &mut vcx, |vcx| {
                vcx.simulate_input("a");
                vcx.run_until_parked();
            });
            eprintln!("  the grid drawn {} times in {FRAMES} keys", crate::grid_view::draws() - before);
            tab.update_in(&mut vcx, |t, window, cx| t.show_activity(window, cx));
            // Older blocks are measured over several frames.
            for _ in 0..10 {
                settle(&tab, &mut vcx);
            }
            let before = log_renders(&tab, &vcx);
            timed("Activity in front, a frame beside the tab", &mut vcx, |vcx| frame_beside(&pane, vcx));
            eprintln!("  Activity drawn {} times in {FRAMES} frames", log_renders(&tab, &vcx) - before);
            let before = log_renders(&tab, &vcx);
            timed("Activity in front, the whole window redrawn (every frame cost this before)", &mut vcx, |vcx| {
                vcx.update(|window, cx| window.render_frame(cx));
            });
            eprintln!("  Activity drawn {} times in {FRAMES} frames", log_renders(&tab, &vcx) - before);
        }

        let (view, pane, mut vcx) = beside(cx, |window, cx| cx.new(|cx| TerminalTab::new(Uuid::new_v4(), Uuid::new_v4(), true, window, cx)).into());
        let terminal = view.downcast::<TerminalTab>().ok().expect("the terminal");
        terminal.update(&mut vcx, |t, _| {
            t.simulate(std::rc::Rc::new(move |text: &str| {
                let n: Option<usize> = text.split("o.id > ").nth(1).and_then(|s| s.split_whitespace().next()).and_then(|s| s.parse().ok());
                let outcome = match n.and_then(width) {
                    Some(n) => Outcome::Rows(ResultSet { columns: columns(n), cells: cells(n * 5), truncated: false }),
                    None => Outcome::Affected(1),
                };
                Some(Gated::Ran(StatementResult {
                    sql: text.into(),
                    outcome,
                    elapsed: Duration::ZERO,
                    error_kind: None,
                    note: None,
                    kind: jnana_db::StatementKind::Read,
                    warnings: 0,
                    sent: None,
                }))
            }))
        });
        // The same 12 statements of the user's: Jnana's own are not there.
        for i in (0..64).filter(|i| mine(*i)) {
            terminal.update_in(&mut vcx, |t, window, cx| t.submit(&sql(i), window, cx));
            vcx.run_until_parked();
        }
        for _ in 0..10 {
            vcx.update(|window, cx| {
                window.render_frame(cx);
                window.simulate_next_frame(cx);
            });
            vcx.run_until_parked();
        }
        eprintln!("terminal blocks: {}", terminal.read_with(&vcx, |t, _| t.blocks().len()));
        timed("Terminal in front, a frame beside the tab", &mut vcx, |vcx| frame_beside(&pane, vcx));
        terminal.update_in(&mut vcx, |t, window, cx| t.focus_prompt(window, cx));
        vcx.run_until_parked();
        // The first key after the pointer redraws the whole window.
        vcx.simulate_input("x");
        vcx.run_until_parked();
        let before = crate::grid_view::draws();
        timed("Terminal in front, a key in the prompt", &mut vcx, |vcx| {
            vcx.simulate_input("a");
            vcx.run_until_parked();
        });
        eprintln!("  the grids drawn {} times in {FRAMES} keys", crate::grid_view::draws() - before);
    }

    /// The `i`th logged statement of the scrolling tests.
    fn ordered(i: usize) -> String {
        format!("SELECT id, name, total, status, city, created_at\nFROM orders\nWHERE id > {i}\nORDER BY id;")
    }

    /// Forty statements over some three hundred lines.
    fn script() -> String {
        (0..40).map(|i| format!("-- report {i}\nSELECT o.id, o.total,\n       c.name, c.city\nFROM orders o\nJOIN customers c ON c.id = o.customer_id\nWHERE o.id > {i}\nORDER BY o.id;\n\n")).collect()
    }

    /// Twenty rows of six columns.
    fn page() -> (Vec<jnana_db::Column>, Vec<Option<Box<str>>>) {
        ((1..=6).map(|c| jnana_db::Column::new(format!("column_{c}"), "text")).collect(), vec![Some("a value here".into()); 120])
    }

    /// `n` statements of the user's in the tab's log, the newest fifty with
    /// their rows (as many as a tab keeps).
    fn log_statements(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext, n: usize) -> Vec<u64> {
        let tag = tab.read_with(vcx, |t, _| t.activity_tag());
        let seqs: Vec<u64> = vcx.update(|_, cx| {
            let log = jnana_connections::StatementLog::try_global(cx).expect("the statement log");
            (0..n)
                .map(|i| {
                    let entry = jnana_db::ActivityEntry { sql: ordered(i), origin: jnana_db::Origin::User, engine: Some(Engine::Postgres), tab: Some(tag), ..Default::default() };
                    log.read(cx).activity().push(entry)
                })
                .collect()
        });
        tab.update(vcx, |t, _| {
            for seq in seqs.iter().skip(n.saturating_sub(50)) {
                let (columns, cells) = page();
                t.log.results.insert(*seq, crate::tab::log::KeptResult::of(columns, cells, 20));
            }
        });
        seqs
    }

    /// Frames until every one of `n` blocks has been built once.
    fn settle_log(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext, n: usize) {
        for _ in 0..40 {
            settle(tab, vcx);
            if tab.read_with(vcx, |t, _| t.log.measured.len()) >= n {
                break;
            }
        }
        assert!(tab.read_with(vcx, |t, _| t.log.measured.len()) >= n, "every block has its height");
    }

    thread_local! {
        /// Next-frame callbacks the wheel steps have run on this thread.
        static NEXT_FRAME: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// One wheel step at `at`, and the frame a platform would bring after it.
    /// No `render_frame`: it would redraw everything.
    fn wheel(vcx: &mut VisualTestContext, at: gpui_kit::Point<gpui_kit::Pixels>, by: f32) {
        let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(by)));
        vcx.simulate_event(gpui_kit::ScrollEvent { position: at, delta, ..Default::default() });
        let asked = vcx.update(|window, cx| window.simulate_next_frame(cx));
        NEXT_FRAME.with(|n| n.set(n.get() + asked));
        vcx.run_until_parked();
    }

    /// The log's scroll offset and how far it can go, in pixels.
    fn log_offset(tab: &Entity<QueryTab>, vcx: &VisualTestContext) -> (f32, f32) {
        tab.read_with(vcx, |t, _| (f32::from(t.log.scroll.offset().y), f32::from(t.log.scroll.max_offset().y)))
    }

    /// A hundred wheel steps from the foot to the top and a hundred back,
    /// each timed: the median and the worst (ms), and what `counted` went up
    /// by in the worst. Fails unless the wheel moved what `offset` reads all
    /// the way both times.
    fn time_wheel<const N: usize>(
        vcx: &mut VisualTestContext,
        at: gpui_kit::Point<gpui_kit::Pixels>,
        offset: &dyn Fn(&mut VisualTestContext) -> f32,
        counted: &dyn Fn(&mut VisualTestContext) -> [usize; N],
    ) -> (f64, f64, [usize; N]) {
        vcx.simulate_mouse_move(at, None, gpui_kit::Modifiers::default());
        let foot = offset(vcx);
        assert!(foot < -50., "there is something to scroll: {foot}");
        let step = -foot / 100.;
        let mut times = Vec::new();
        let mut worst = (0., [0; N]);
        for (by, end) in [(step, 0.), (-step, foot)] {
            for _ in 0..100 {
                let before = counted(vcx);
                let began = std::time::Instant::now();
                wheel(vcx, at, by);
                let took = began.elapsed().as_secs_f64() * 1000.;
                if took > worst.0 {
                    let after = counted(vcx);
                    worst = (took, std::array::from_fn(|i| after[i] - before[i]));
                }
                times.push(took);
            }
            let now = offset(vcx);
            assert!((now - end).abs() < -foot / 10., "the wheel moved the view: at {now}, wanted {end}");
        }
        times.sort_by(f64::total_cmp);
        (times[times.len() / 2], worst.0, worst.1)
    }

    /// What 200 steps built in grids since `before`, a step.
    fn parts_a_step(before: [usize; 3]) -> String {
        let after = crate::grid::drawn_parts();
        let [rows, cells, headers] = std::array::from_fn(|i| (after[i] - before[i]) as f64 / 200.);
        format!("    a step builds {rows:.1} table rows, {cells:.1} cells, {headers:.1} column headers")
    }

    /// The window holds one block's grid and nothing else, or nothing.
    struct Bare {
        grid: Option<jnana_terminal::grid_host::MountedGrid>,
        rows: usize,
    }

    impl gpui_kit::Render for Bare {
        fn render(&mut self, _: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
            use gpui_kit::{ParentElement as _, Styled as _};
            let grid = self.grid.as_ref().map(|g| gpui_kit::div().w_full().h(g.height(self.rows, cx).0).child(g.element()));
            gpui_kit::div().size_full().children(grid)
        }
    }

    /// What a redraw costs with one block's grid of `rows` rows, or with no
    /// grid (`None`), the pointer at it or away: the median of a hundred, and
    /// the parts one builds.
    fn time_bare_grid(cx: &mut TestAppContext, rows: Option<usize>, pointed: bool) -> (f64, [usize; 3]) {
        let (_view, _pane, mut vcx) = beside(cx, move |window, cx| {
            let grid = rows.map(|n| {
                let (columns, mut cells) = page();
                cells.truncate(n * columns.len());
                crate::mounted_grid(jnana_db::ResultSet { columns, cells, truncated: false }, window, cx)
            });
            cx.new(|_| Bare { grid, rows: rows.unwrap_or(0) }).into()
        });
        if pointed {
            vcx.simulate_mouse_move(gpui_kit::point(gpui_kit::px(20.), gpui_kit::px(20.)), None, gpui_kit::Modifiers::default());
        }
        for _ in 0..5 {
            vcx.update(|window, cx| window.render_frame(cx));
            vcx.run_until_parked();
        }
        let before = crate::grid::drawn_parts();
        let mut times: Vec<f64> = (0..100)
            .map(|_| {
                let began = std::time::Instant::now();
                vcx.update(|window, cx| window.render_frame(cx));
                began.elapsed().as_secs_f64() * 1000.
            })
            .collect();
        let after = crate::grid::drawn_parts();
        times.sort_by(f64::total_cmp);
        (times[times.len() / 2], std::array::from_fn(|i| (after[i] - before[i]) / 100))
    }

    /// What a wheel step costs over a long Activity and over a Terminal tab
    /// with the same statements. No real text shaping or GPU here, so
    /// compare the lines with each other, don't quote them.
    ///
    /// cargo test -p jnana-query time_scrolling -- --ignored --nocapture
    #[gpui_kit::test]
    #[ignore = "a timing, read by eye"]
    fn time_scrolling_a_long_activity(cx: &mut TestAppContext) {
        use jnana_db::{Gated, Outcome, ResultSet, StatementResult};
        use jnana_terminal::TerminalTab;

        /// What differs from the plain case: a 300-line script, five rows
        /// a result, the output under the editor.
        #[derive(Clone, Copy, PartialEq)]
        enum Variant {
            Plain,
            Maximized,
            OneLineFile,
            NoResults,
        }

        setup(cx);
        cx.executor().allow_parking();
        cx.update(|cx| {
            jnana_terminal::init(cx);
            jnana_terminal::grid_host::ResultGridFactory::new(crate::mounted_grid).install(cx);
        });

        // One block's grid and nothing else: what it adds to a redraw.
        let (empty, _) = time_bare_grid(cx, None, false);
        for (rows, pointed) in [(0, false), (0, true), (5, false), (5, true)] {
            let (took, [built, cells, headers]) = time_bare_grid(cx, Some(rows), pointed);
            let how = if pointed { "live" } else { "still" };
            eprintln!(
                "one block grid, {rows} rows, {how}: {:.2} ms a redraw over an empty window's {empty:.2} ms; {built} table rows, {cells} cells, {headers} column headers",
                took - empty,
            );
        }

        // The reference: a result tab in front with 5,000 rows of the same
        // six columns, under the same script, the output as tall.
        {
            const ROWS: usize = 5000;
            let (view, pane, mut vcx) = beside(cx, |window, cx| cx.new(|cx| QueryTab::new(None, script().into(), false, window, cx)).into());
            let tab = view.downcast::<QueryTab>().ok().expect("the query tab");
            tab.update_in(&mut vcx, |t, window, cx| {
                let (columns, _) = page();
                let names: Vec<String> = columns.iter().map(|c| c.name.to_string()).collect();
                let header: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "text")).collect();
                let line: Vec<Option<&str>> = vec![Some("a value here"); header.len()];
                let all: Vec<&[Option<&str>]> = vec![&line[..]; ROWS];
                t.replay_run(Engine::Postgres, 1, rows(0, "SELECT 1;", &header, &all, false), window, cx);
            });
            settle(&tab, &mut vcx);
            let table = tab.read_with(&vcx, |t, _| t.shown_results()).expect("the result's grid");
            // Today's 30 px rows, then the compact ones a result this long
            // gets.
            for (compact, height) in [(false, 30), (true, 22)] {
                table.update(&mut vcx, |t, cx| {
                    t.delegate_mut().set_compact(compact);
                    cx.notify();
                });
                settle(&tab, &mut vcx);
                table.update(&mut vcx, |t, cx| t.scroll_to_row(ROWS - 1, cx));
                settle(&tab, &mut vcx);
                let grid = vcx.update(|window, _| window.find("results-grid").bounds());
                let (frames, grids, parts) = (pane.read_with(&vcx, |p, _| p.renders), crate::grid_view::draws(), crate::grid::drawn_parts());
                let (median, worst, [drawn, windows]) = time_wheel(
                    &mut vcx,
                    grid.center(),
                    &|vcx| table.read_with(vcx, |t, _| f32::from(t.vertical_scroll_handle.0.borrow().base_handle.offset().y)),
                    &|vcx| [crate::grid_view::draws(), pane.read_with(vcx, |p, _| p.renders)],
                );
                eprintln!("a {ROWS}-row result in front, {height} px rows (grid {:.0} px tall): median {median:.2} ms a step, worst {worst:.2} ms", f32::from(grid.size.height));
                eprintln!(
                    "    a step draws the window {:.2} times, grids {:.2}; the worst step drew {drawn} grids in {windows} window frames",
                    (pane.read_with(&vcx, |p, _| p.renders) - frames) as f64 / 200.,
                    (crate::grid_view::draws() - grids) as f64 / 200.,
                );
                eprintln!("{}", parts_a_step(parts));
            }
        }

        for n in [10, 64] {
            for (what, variant) in [
                ("Activity under a 300-line script", Variant::Plain),
                ("Activity, output maximized (no editor)", Variant::Maximized),
                ("Activity under a one-line file", Variant::OneLineFile),
                ("Activity, no results", Variant::NoResults),
            ] {
                let text = if variant == Variant::OneLineFile { FILE.to_string() } else { script() };
                let (view, pane, mut vcx) = beside(cx, move |window, cx| cx.new(|cx| QueryTab::new(None, text.into(), false, window, cx)).into());
                let tab = view.downcast::<QueryTab>().ok().expect("the query tab");
                log_statements(&tab, &mut vcx, n);
                tab.update_in(&mut vcx, |t, window, cx| {
                    match variant {
                        Variant::NoResults => t.log.results.clear(),
                        Variant::Maximized => t.toggle_maximize_output(cx),
                        Variant::Plain | Variant::OneLineFile => {}
                    }
                    t.show_activity(window, cx);
                });
                settle_log(&tab, &mut vcx, n);
                let at = tab.read_with(&vcx, |t, _| t.log.scroll.bounds().center());
                let counts = |vcx: &VisualTestContext| {
                    let window = pane.read_with(vcx, |p, _| p.renders);
                    let grids = crate::grid_view::draws();
                    let logs = log_renders(&tab, vcx);
                    tab.read_with(vcx, |t, _| (window, t.log.work.tabs, logs, grids, t.log.work.tab_spent, t.log.work.spent))
                };
                // Twice over the same log: what only the first pass asks for
                // ends with it.
                for pass in ["first", "second"] {
                    let before = counts(&vcx);
                    let extra = |vcx: &VisualTestContext| {
                        let (spacers, next) = (crate::tab::log_ui::SPACER_FRAMES.with(std::cell::Cell::get), NEXT_FRAME.with(std::cell::Cell::get));
                        let refits = tab.read_with(vcx, |t, _| t.log.work.refits);
                        [crate::grid_view::width_frames(), refits, spacers, next]
                    };
                    let asked = extra(&vcx);
                    let parts = crate::grid::drawn_parts();
                    let (median, worst, [drawn, frames]) = time_wheel(&mut vcx, at, &|vcx| log_offset(&tab, vcx).0, &|vcx| {
                        [crate::grid_view::draws(), pane.read_with(vcx, |p, _| p.renders)]
                    });
                    let after = counts(&vcx);
                    let now = extra(&vcx);
                    let [width, refits, spacers, next] = std::array::from_fn(|i| now[i] - asked[i]);
                    let built = tab.read_with(&vcx, |t, _| t.log.work.built);
                    let per = |n: usize| n as f64 / 200.;
                    eprintln!("{n} statements, {what}, {pass} pass: median {median:.2} ms a step, worst {worst:.2} ms");
                    eprintln!(
                        "    a step draws the window {:.2} times, the tab {:.2}, the log {:.2}, grids {:.2}; the tab's render {:.3} ms, render_log {:.3} ms; {built} blocks built",
                        per(after.0 - before.0),
                        per(after.1 - before.1),
                        per(after.2 - before.2),
                        per(after.3 - before.3),
                        (after.4 - before.4).as_secs_f64() * 5.,
                        (after.5 - before.5).as_secs_f64() * 5.,
                    );
                    eprintln!("    the worst step drew {drawn} grids, in {frames} window frames");
                    eprintln!(
                        "    in 200 steps: {next} next-frame callbacks; frames asked for: {width} for a grid's new width, {refits} by the log (blocks to measure), {spacers} by a spacer on screen",
                    );
                    eprintln!("{}", parts_a_step(parts));
                    let tall = tab.read_with(&vcx, |t, _| t.log.scroll.bounds().size.height);
                    eprintln!("    the log is {:.0} px tall", f32::from(tall));
                }
            }

            // Its 10 rows of 20, and 5 a result to compare with Activity.
            for returned in [20, 5] {
                let (view, pane, mut vcx) = beside(cx, |window, cx| cx.new(|cx| TerminalTab::new(Uuid::new_v4(), Uuid::new_v4(), true, window, cx)).into());
                let terminal = view.downcast::<TerminalTab>().ok().expect("the terminal");
                terminal.update(&mut vcx, |t, _| {
                    t.simulate(std::rc::Rc::new(move |text: &str| {
                        let (columns, mut cells) = page();
                        cells.truncate(returned * columns.len());
                        Some(Gated::Ran(StatementResult {
                            sql: text.into(),
                            outcome: Outcome::Rows(ResultSet { columns, cells, truncated: false }),
                            elapsed: Duration::ZERO,
                            error_kind: None,
                            note: None,
                            kind: jnana_db::StatementKind::Read,
                            warnings: 0,
                            sent: None,
                        }))
                    }))
                });
                for i in 0..n {
                    terminal.update_in(&mut vcx, |t, window, cx| t.submit(&ordered(i), window, cx));
                    vcx.run_until_parked();
                }
                for _ in 0..20 {
                    vcx.update(|window, cx| {
                        window.render_frame(cx);
                        window.simulate_next_frame(cx);
                    });
                    vcx.run_until_parked();
                }
                // The left half of the window is the Terminal's.
                let at = vcx.update(|window, _| gpui_kit::point(window.viewport_size().width * 0.25, window.viewport_size().height * 0.5));
                for pass in ["first", "second"] {
                    let (frames, grids) = (pane.read_with(&vcx, |p, _| p.renders), crate::grid_view::draws());
                    let (next, width) = (NEXT_FRAME.with(std::cell::Cell::get), crate::grid_view::width_frames());
                    let parts = crate::grid::drawn_parts();
                    let (median, worst, [drawn, windows]) = time_wheel(
                        &mut vcx,
                        at,
                        &|vcx| terminal.read_with(vcx, |t, _| f32::from(t.scroll_offsets_for_test(0).0.y)),
                        &|vcx| [crate::grid_view::draws(), pane.read_with(vcx, |p, _| p.renders)],
                    );
                    let rows = returned.min(10);
                    eprintln!("{n} statements, Terminal tab ({rows} rows a result), {pass} pass: median {median:.2} ms a step, worst {worst:.2} ms");
                    eprintln!(
                        "    a step draws the window {:.2} times, grids {:.2}; the worst step drew {drawn} grids in {windows} window frames",
                        (pane.read_with(&vcx, |p, _| p.renders) - frames) as f64 / 200.,
                        (crate::grid_view::draws() - grids) as f64 / 200.,
                    );
                    eprintln!(
                        "    in 200 steps: {} next-frame callbacks, {} frames for a grid's new width",
                        NEXT_FRAME.with(std::cell::Cell::get) - next,
                        crate::grid_view::width_frames() - width,
                    );
                    eprintln!("{}", parts_a_step(parts));
                }
            }
        }

        // What the build before 861fed50 did besides, for every block it
        // drew, every frame.
        let theme = cx.update(|cx| {
            use gpui_kit::component::ActiveTheme as _;
            cx.theme().highlight_theme.clone()
        });
        let sql = ordered(1);
        let began = std::time::Instant::now();
        for _ in 0..20 {
            let mut highlighter = gpui_kit::component::highlighter::SyntaxHighlighter::new("sql");
            highlighter.update(None, &gpui_kit::component::input::Rope::from(sql.as_str()), None);
            std::hint::black_box(highlighter.styles(&(0..sql.len()), &*theme));
        }
        let each = began.elapsed().as_secs_f64() * 1000. / 20.;
        eprintln!("a new highlighter and one statement: {each:.2} ms; for 10 blocks drawn, {:.1} ms a frame", each * 10.);
    }

    /// A Terminal tab, its real grid installed, that answers any statement
    /// with five rows.
    fn answering_terminal(cx: &mut TestAppContext) -> (Entity<jnana_terminal::TerminalTab>, VisualTestContext) {
        use jnana_db::{Gated, Outcome, ResultSet, StatementResult};
        setup(cx);
        cx.executor().allow_parking();
        cx.update(|cx| {
            jnana_terminal::init(cx);
            jnana_terminal::grid_host::ResultGridFactory::new(crate::mounted_grid).install(cx);
        });
        let (view, _pane, mut vcx) = beside(cx, |window, cx| cx.new(|cx| jnana_terminal::TerminalTab::new(Uuid::new_v4(), Uuid::new_v4(), true, window, cx)).into());
        let terminal = view.downcast::<jnana_terminal::TerminalTab>().ok().expect("the terminal");
        terminal.update(&mut vcx, |t, _| {
            t.simulate(std::rc::Rc::new(|text: &str| {
                let (columns, mut cells) = page();
                cells.truncate(5 * columns.len());
                Some(Gated::Ran(StatementResult {
                    sql: text.into(),
                    outcome: Outcome::Rows(ResultSet { columns, cells, truncated: false }),
                    elapsed: Duration::ZERO,
                    error_kind: None,
                    note: None,
                    kind: jnana_db::StatementKind::Read,
                    warnings: 0,
                    sent: None,
                }))
            }))
        });
        vcx.update(|window, cx| window.render_frame(cx));
        (terminal, vcx)
    }

    /// One statement run at the prompt, and the draw that shows it.
    fn submit_and_draw(terminal: &Entity<jnana_terminal::TerminalTab>, vcx: &mut VisualTestContext, i: usize) {
        terminal.update_in(vcx, |t, window, cx| t.submit(&ordered(i), window, cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
    }

    /// Running statement after statement builds no highlighter: the prompt
    /// keeps its own through being emptied, and the blocks share one.
    #[gpui_kit::test]
    fn each_statement_run_in_a_terminal_builds_no_highlighter(cx: &mut TestAppContext) {
        let (terminal, mut vcx) = answering_terminal(cx);
        submit_and_draw(&terminal, &mut vcx, 0);
        assert_eq!(jnana_ui::sql_hl::counters().0, 2, "the prompt's and the blocks'");
        for i in 1..6 {
            submit_and_draw(&terminal, &mut vcx, i);
        }
        assert_eq!(jnana_ui::sql_hl::counters().0, 2);
    }

    /// What adding one result to a Terminal costs. No real text shaping or
    /// GPU here, so compare runs, don't quote them. The highlighter count is
    /// only of those Jnana builds (`jnana_ui::sql_hl`).
    ///
    /// cargo test -p jnana-query time_submitting -- --ignored --nocapture
    #[gpui_kit::test]
    #[ignore = "a timing, read by eye"]
    fn time_submitting_to_a_terminal(cx: &mut TestAppContext) {
        let (terminal, mut vcx) = answering_terminal(cx);
        submit_and_draw(&terminal, &mut vcx, 0);
        let (built, spent) = jnana_ui::sql_hl::counters();
        let mut times: Vec<f64> = (1..=20)
            .map(|i| {
                let began = std::time::Instant::now();
                submit_and_draw(&terminal, &mut vcx, i);
                began.elapsed().as_secs_f64() * 1000.
            })
            .collect();
        let (now_built, now_spent) = jnana_ui::sql_hl::counters();
        times.sort_by(f64::total_cmp);
        eprintln!("submit and draw, 20 statements: median {:.2} ms, worst {:.2} ms", times[10], times[19]);
        eprintln!(
            "    {} highlighters built; {:.3} ms a submit in highlight_with",
            now_built - built,
            (now_spent - spent).as_secs_f64() * 1000. / 20.,
        );
    }

    /// A 5,000-line statement in Activity: at the foot, its first lines are
    /// held by their place, not built.
    #[gpui_kit::test]
    fn a_very_long_statement_in_activity_builds_only_the_lines_near_the_view(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        vcx.update(|_, cx| jnana_terminal::init(cx));
        let sql = (0..5000).map(|n| format!("select {n}")).collect::<Vec<_>>().join("\n");
        let tag = tab.read_with(&vcx, |t, _| t.activity_tag());
        vcx.update(|_, cx| {
            let entry = jnana_db::ActivityEntry { sql, origin: jnana_db::Origin::User, engine: Some(Engine::Postgres), tab: Some(tag), ..Default::default() };
            jnana_connections::StatementLog::try_global(cx).expect("the statement log").read(cx).activity().push(entry);
        });
        tab.update_in(&mut vcx, |t, window, cx| t.show_activity(window, cx));
        settle_log(&tab, &mut vcx, 1);
        settle(&tab, &mut vcx);
        vcx.update(|window, cx| {
            use gpui_kit::test::TestWindowExt as _;
            window.render_frame(cx);
            assert!(window.try_find("statement-run-0-0").is_some(), "the first run only holds its place");
        });
        let (offset, max) = log_offset(&tab, &vcx);
        assert!(max > 50_000. && offset <= 1. - max, "every line keeps its room, the view at the foot: {offset} of {max}");
    }

    /// Scrolling a long Activity highlights no statement again, prints no
    /// result again and builds only the blocks near the view.
    #[gpui_kit::test]
    fn scrolling_a_long_activity_repeats_no_work(cx: &mut TestAppContext) {
        const N: usize = 60;
        let (tab, mut vcx) = file_tab(cx);
        vcx.update(|_, cx| jnana_terminal::init(cx));
        log_statements(&tab, &mut vcx, N);
        tab.update_in(&mut vcx, |t, window, cx| t.show_activity(window, cx));
        settle_log(&tab, &mut vcx, N);
        let at = tab.read_with(&vcx, |t, _| t.log.scroll.bounds().center());
        vcx.simulate_mouse_move(at, None, gpui_kit::Modifiers::default());

        // To the top and back; the most blocks any draw built.
        let pass = |vcx: &mut VisualTestContext| {
            let mut most = 0;
            for by in [150., -150.] {
                for _ in 0..600 {
                    let (offset, max) = log_offset(&tab, vcx);
                    if (by > 0. && offset >= -1.) || (by < 0. && offset <= 1. - max) {
                        break;
                    }
                    wheel(vcx, at, by);
                    most = most.max(tab.read_with(vcx, |t, _| t.log.work.built));
                }
                let (offset, max) = log_offset(&tab, vcx);
                assert!(if by > 0. { offset >= -1. } else { offset <= 1. - max }, "the wheel reaches the end: {offset} of {max}");
            }
            most
        };
        let work = |vcx: &VisualTestContext| tab.read_with(vcx, |t, _| (t.log.work.styled.get(), t.log.words.borrow().len()));

        let drawn = log_renders(&tab, &vcx);
        pass(&mut vcx);
        assert!(log_renders(&tab, &vcx) > drawn, "the wheel draws the log");
        let first = work(&vcx);
        assert_eq!(first, (N, 50), "each statement coloured once, and each kept result printed once");
        let most = pass(&mut vcx);
        assert_eq!(work(&vcx), first, "a second look colours and prints nothing");
        assert!(most > 0 && most <= N / 2, "only blocks near the view are built: {most} of {N}");
    }

    /// A block's grid at its full height in a box that scrolls, as a long
    /// result sits in its log.
    struct Tall {
        grid: jnana_terminal::grid_host::MountedGrid,
        rows: usize,
        scroll: gpui_kit::ScrollHandle,
    }

    impl gpui_kit::Render for Tall {
        fn render(&mut self, _: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
            use gpui_kit::{InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _};
            let grid = gpui_kit::div().flex_none().w_full().h(self.grid.height(self.rows, cx).0).child(self.grid.element());
            gpui_kit::div().id("tall").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(grid)
        }
    }

    /// What a wheel step costs with the pointer resting over one grid of
    /// 5,000 rows and 31 columns: a query tab's, scrolling its own rows, and a
    /// block's at full height, scrolling in the box around it. Compare a run
    /// with another of the same test, don't quote it.
    ///
    /// cargo test -p jnana-query time_scrolling_one_wide_grid -- --ignored --nocapture
    #[gpui_kit::test]
    #[ignore = "a timing, read by eye"]
    fn time_scrolling_one_wide_grid(cx: &mut TestAppContext) {
        const ROWS: usize = 5000;
        const COLUMNS: usize = 31;
        setup(cx);
        let names: Vec<String> = (0..COLUMNS).map(|c| format!("column_{c}")).collect();

        {
            let (view, pane, mut vcx) = beside(cx, |window, cx| cx.new(|cx| QueryTab::new(None, "SELECT 1;".into(), false, window, cx)).into());
            let tab = view.downcast::<QueryTab>().ok().expect("the query tab");
            tab.update_in(&mut vcx, |t, window, cx| {
                let header: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "text")).collect();
                let line: Vec<Option<&str>> = vec![Some("a value here"); COLUMNS];
                let all: Vec<&[Option<&str>]> = vec![&line[..]; ROWS];
                t.replay_run(Engine::Postgres, 1, rows(0, "SELECT 1;", &header, &all, false), window, cx);
            });
            settle(&tab, &mut vcx);
            let table = tab.read_with(&vcx, |t, _| t.shown_results()).expect("the result's grid");
            table.update(&mut vcx, |t, cx| t.scroll_to_row(ROWS - 1, cx));
            settle(&tab, &mut vcx);
            let grid = vcx.update(|window, _| window.find("results-grid").bounds());
            let parts = crate::grid::drawn_parts();
            let (median, worst, _) = time_wheel(
                &mut vcx,
                grid.center(),
                &|vcx| table.read_with(vcx, |t, _| f32::from(t.vertical_scroll_handle.0.borrow().base_handle.offset().y)),
                &|vcx| [pane.read_with(vcx, |p, _| p.renders)],
            );
            eprintln!("a {ROWS} x {COLUMNS} result, the pointer over it: median {median:.2} ms a step, worst {worst:.2} ms");
            eprintln!("{}", parts_a_step(parts));
        }

        {
            let scroll = gpui_kit::ScrollHandle::new();
            let held = scroll.clone();
            let columns: Vec<jnana_db::Column> = names.iter().map(|n| jnana_db::Column::new(n.clone(), "text")).collect();
            let (_view, pane, mut vcx) = beside(cx, move |window, cx| {
                let cells = vec![Some(Box::from("a value here")); ROWS * COLUMNS];
                let grid = crate::mounted_grid(jnana_db::ResultSet { columns, cells, truncated: false }, window, cx);
                cx.new(|_| Tall { grid, rows: ROWS, scroll: held }).into()
            });
            scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), -scroll.max_offset().y));
            vcx.update(|window, cx| window.render_frame(cx));
            let at = vcx.update(|_, _| scroll.bounds().center());
            let parts = crate::grid::drawn_parts();
            let (median, worst, _) = time_wheel(&mut vcx, at, &|_| f32::from(scroll.offset().y), &|vcx| [pane.read_with(vcx, |p, _| p.renders)]);
            eprintln!("a {ROWS} x {COLUMNS} block scrolled in its box, the pointer over it: median {median:.2} ms a step, worst {worst:.2} ms");
            eprintln!("{}", parts_a_step(parts));
        }

        // Flicks with 200 ms between them down an opened result: each pause
        // draws it live again.
        {
            const OPENED: usize = 500;
            let scroll = gpui_kit::ScrollHandle::new();
            let held = scroll.clone();
            let columns: Vec<jnana_db::Column> = names.iter().map(|n| jnana_db::Column::new(n.clone(), "text")).collect();
            let (_view, _pane, mut vcx) = beside(cx, move |window, cx| {
                let cells = vec![Some(Box::from("a value here")); OPENED * COLUMNS];
                let grid = crate::mounted_grid(jnana_db::ResultSet { columns, cells, truncated: false }, window, cx);
                cx.new(|_| Tall { grid, rows: OPENED, scroll: held }).into()
            });
            let at = vcx.update(|_, _| scroll.bounds().center());
            vcx.simulate_mouse_move(at, None, gpui_kit::Modifiers::default());
            let mut slowest = 0.0_f64;
            let mut timed = |vcx: &mut VisualTestContext, step: &dyn Fn(&mut VisualTestContext)| {
                let began = std::time::Instant::now();
                step(vcx);
                vcx.update(|window, cx| window.render_frame(cx));
                slowest = slowest.max(began.elapsed().as_secs_f64() * 1000.);
            };
            for _ in 0..20 {
                for _ in 0..5 {
                    timed(&mut vcx, &|vcx| wheel(vcx, at, -60.));
                }
                timed(&mut vcx, &|vcx| {
                    vcx.executor().advance_clock(Duration::from_millis(200));
                    vcx.run_until_parked();
                });
            }
            eprintln!("flicks down an opened {OPENED} x {COLUMNS} result: slowest frame {slowest:.2} ms");
        }
    }

    /// A block not built yet stands in at the height it will have, so nothing
    /// jumps when it is built: with column types off (a 22 px grid header) and
    /// on (two lines).
    #[gpui_kit::test]
    fn a_block_s_estimate_is_its_height(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        vcx.update(|_, cx| jnana_terminal::init(cx));
        log_statements(&tab, &mut vcx, 3);
        tab.update_in(&mut vcx, |t, window, cx| t.show_activity(window, cx));
        settle_log(&tab, &mut vcx, 3);
        for types in [false, true] {
            vcx.update(|_, cx| jnana_ui::AppPrefs::update(cx, |p| p.show_column_types = types));
            settle_log(&tab, &mut vcx, 3);
            let rem = vcx.update(|window, _| window.rem_size());
            tab.read_with(&vcx, |t, cx| {
                let blocks = t.log.blocks(&t.not_sent, true);
                let built = t.log.scroll.bounds_for_item(1).expect("the block").size.height;
                let guessed = t.log_estimate(&blocks[1], rem, cx);
                assert!((built - guessed).abs() <= gpui_kit::px(1.5), "types {types}: built {built:?}, guessed {guessed:?}");
            });
        }
    }

    /// A long log draws only what is near the view; no block on screen is a
    /// blank; and it follows new blocks only from its foot.
    #[gpui_kit::test]
    fn a_long_activity_log_draws_and_follows_like_the_terminal(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let seqs: Vec<u64> = (0..40).map(|_| logged(&tab, &mut vcx)).collect();
        let (first, late, last) = (seqs[0], seqs[37], seqs[39]);
        tab.update_in(&mut vcx, |t, window, cx| {
            for seq in &seqs {
                let rows = crate::tab::log::KeptResult::of(vec![jnana_db::Column::new("id", "int4")], vec![Some("1".into())], 1);
                t.log.results.insert(*seq, rows);
            }
            t.show_activity(window, cx);
        });
        settle(&tab, &mut vcx);
        let there = |vcx: &mut VisualTestContext, id: String| vcx.update(|window, _| window.try_find(SharedString::from(id)).is_some());
        assert!(there(&mut vcx, format!("log-{last}-outcome")), "the newest, at the foot");
        assert!(there(&mut vcx, format!("activity-spacer-{first}")), "far above: a spacer");
        assert!(!there(&mut vcx, format!("activity-spacer-{late}")), "near the view: drawn");
        assert!(there(&mut vcx, format!("log-{last}-raw")), "its rows, printed");

        // Scrolled up to read: nothing on screen is blank, and a new block
        // leaves the view where it is.
        tab.update(&mut vcx, |t, _| t.log.scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.))));
        settle(&tab, &mut vcx);
        assert!(there(&mut vcx, format!("log-{first}-outcome")), "drawn when scrolled to");
        assert!(!there(&mut vcx, format!("activity-spacer-{first}")));
        logged(&tab, &mut vcx);
        settle(&tab, &mut vcx);
        assert_eq!(tab.read_with(&vcx, |t, _| t.log.scroll.offset().y), gpui_kit::px(0.), "it stays put");

        // From the foot it follows.
        tab.update(&mut vcx, |t, _| t.log.scroll.scroll_to_bottom());
        settle(&tab, &mut vcx);
        let newest = logged(&tab, &mut vcx);
        settle(&tab, &mut vcx);
        assert!(there(&mut vcx, format!("log-{newest}-outcome")));
        let (offset, max) = tab.read_with(&vcx, |t, _| (t.log.scroll.offset().y, t.log.scroll.max_offset().y));
        assert!(max + offset <= gpui_kit::px(2.), "at the foot: {offset:?} of {max:?}");
    }

    /// Activity takes the terminal's keys: ⌘↑ / ⌘↓ step through its blocks
    /// and bring them into view.
    #[gpui_kit::test]
    fn activity_steps_through_its_blocks_by_keyboard_like_the_terminal(cx: &mut TestAppContext) {
        use crate::tab::log::Key;
        let (tab, mut vcx) = file_tab(cx);
        vcx.update(|_, cx| jnana_terminal::init(cx));
        let seqs: Vec<u64> = (0..40).map(|_| logged(&tab, &mut vcx)).collect();
        tab.update_in(&mut vcx, |t, window, cx| t.show_activity(window, cx));
        settle(&tab, &mut vcx);
        for _ in 0..30 {
            vcx.simulate_keystrokes("secondary-up");
            settle(&tab, &mut vcx);
        }
        assert!(tab.read_with(&vcx, |t, _| t.log.selected == Some(Key::Entry(seqs[10]))), "thirty up from none");
        let drawn = |vcx: &mut VisualTestContext, seq: u64| vcx.update(|window, _| window.try_find(SharedString::from(format!("log-{seq}-outcome"))).is_some());
        assert!(drawn(&mut vcx, seqs[10]), "the chosen block is in view");
        let (offset, max) = tab.read_with(&vcx, |t, _| (t.log.scroll.offset().y, t.log.scroll.max_offset().y));
        assert!(max + offset > gpui_kit::px(2.), "scrolled away from the foot: {offset:?} of {max:?}");

        for _ in 0..29 {
            vcx.simulate_keystrokes("secondary-down");
            settle(&tab, &mut vcx);
        }
        assert!(tab.read_with(&vcx, |t, _| t.log.selected == Some(Key::Entry(seqs[39]))));
        let (offset, max) = tab.read_with(&vcx, |t, _| (t.log.scroll.offset().y, t.log.scroll.max_offset().y));
        assert!(max + offset <= gpui_kit::px(2.), "the newest goes to the foot: {offset:?} of {max:?}");
    }

    /// A chosen block draws no bar; its commands are in a menu ↵ opens (a
    /// right-click opens the same: the library's test).
    #[gpui_kit::test]
    fn the_chosen_blocks_commands_open_from_the_keyboard(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        vcx.update(|_, cx| jnana_terminal::init(cx));
        logged(&tab, &mut vcx);
        tab.update_in(&mut vcx, |t, window, cx| t.show_activity(window, cx));
        settle(&tab, &mut vcx);
        vcx.simulate_keystrokes("secondary-up");
        settle(&tab, &mut vcx);
        let offers = |vcx: &mut VisualTestContext| vcx.update(|window, _| window.try_find_by_label("Go to statement").is_some());
        assert!(!offers(&mut vcx), "no bar on the chosen block");
        vcx.simulate_keystrokes("enter");
        settle(&tab, &mut vcx);
        assert!(offers(&mut vcx), "the menu");
    }

    /// Switching to Activity: the newest entries and their printed rows are
    /// there in the first frame, and a second switch makes no colours again.
    #[gpui_kit::test]
    fn a_second_switch_to_activity_makes_nothing_new(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        let seqs: Vec<u64> = (0..40).map(|_| logged(&tab, &mut vcx)).collect();
        let last = seqs[39];
        tab.update_in(&mut vcx, |t, window, cx| {
            for seq in &seqs {
                let rows = crate::tab::log::KeptResult::of(vec![jnana_db::Column::new("id", "int4")], vec![Some("1".into())], 1);
                t.log.results.insert(*seq, rows);
            }
            t.show_activity(window, cx);
        });
        vcx.update(|window, cx| {
            window.render_frame(cx);
            assert!(window.try_find(SharedString::from(format!("log-{last}-raw"))).is_some(), "the newest result, in the first frame");
        });
        for _ in 0..8 {
            settle(&tab, &mut vcx);
        }
        let made = tab.read_with(&vcx, |t, _| t.log.styles.borrow().1.len());

        tab.update_in(&mut vcx, |t, window, cx| t.toggle_activity(window, cx));
        settle(&tab, &mut vcx);
        assert!(!tab.read_with(&vcx, |t, _| t.activity_front()));
        tab.update_in(&mut vcx, |t, window, cx| t.toggle_activity(window, cx));
        settle(&tab, &mut vcx);
        assert_eq!(tab.read_with(&vcx, |t, _| t.log.styles.borrow().1.len()), made);
    }

    /// Nothing reached the server, so nothing may be read as a run: the
    /// tab says it in its own Activity instead, and opens it (phase 23).
    #[gpui_kit::test]
    fn what_was_never_sent_gets_its_own_row_and_brings_activity_forward(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        // No connection: the run never leaves the tab.
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement(window, cx));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.activity_front()), "the user is told without having to look for it");
        vcx.update(|window, cx| {
            window.render_frame(cx);
            // Jnana's own block, with its fixed outcome word.
            assert!(window.try_find("log-unsent-0-name").is_some(), "a block of Jnana's own");
            assert!(window.try_find("log-unsent-0-outcome").is_some(), "with Not sent as its outcome");
        });
    }

    /// A gate refusal partway through a file lists the statements behind it
    /// as "Not run". They are not a *failure*, so `complete_run`'s own
    /// listing never covered them, and before phase 23 they were listed
    /// nowhere at all — the user saw a refusal and no account of the rest.
    #[gpui_kit::test]
    fn a_refusal_partway_through_a_file_lists_what_never_got_that_far(cx: &mut TestAppContext) {
        use jnana_db::{Gated, Refusal, RefuseReason};

        // Connected: `start_checked` asks for a connection before it looks
        // at the statements, so an unconnected tab never reaches the gate.
        //
        // All reads on purpose. A write Jnana asks about (an unbounded
        // DELETE) is stopped by `first_confirming` *before* the gate is
        // consulted, which turns the run into a single-statement one and
        // tests the confirmation path instead of this one. The simulator
        // refuses whatever it is given, so the SQL need not be a write.
        let (tab, mut vcx) = connected_tab(cx, "select 1;\nselect 2;\nselect 3;\nselect 4;\n");
        // The gate refuses the run; nothing of it reaches the server.
        tab.update_in(&mut vcx, |t, window, cx| {
            t.simulate(std::rc::Rc::new(|_sql: &str, _st: Option<usize>, _yes: bool| {
                Some(Gated::Refused(Refusal {
                    reason: RefuseReason::ReadOnly,
                    statement: "select 1".into(),
                    message: "This connection is read only.".into(),
                }))
            }));
            t.run_script(window, cx);
        });
        vcx.run_until_parked();

        let rows = tab.update_in(&mut vcx, |t, _, cx| t.not_sent_text_for_test(cx));
        // Each one named, so the user sees which they were and not only how
        // many — the point of a per-statement row over a count.
        for n in [2, 3, 4] {
            assert!(rows.iter().any(|r| r.starts_with(&format!("Statement {n} "))), "statement {n} is listed: {rows:?}");
        }
        // The refused statement itself has the refusal's own row saying why;
        // listing it again as "Not run" would say it twice, in two voices.
        assert!(!rows.iter().any(|r| r.starts_with("Statement 1 ")), "the refused one is not listed twice: {rows:?}");
    }

    /// Activity is a tab, so Esc closes nothing there: it cancels at once,
    /// from the editor and from inside Activity alike.
    ///
    /// Asserted through `cancel_requests_for_test`, not a run probe:
    /// `cancel_by` hands the request to a tokio thread, outside gpui's
    /// deterministic scheduler. The counter is taken as `cancel_by` is
    /// entered, which is the moment the tab decides.
    #[gpui_kit::test]
    fn esc_cancels_at_once_with_activity_in_front(cx: &mut TestAppContext) {
        let (tab, vcx) = open(cx, |window, cx| QueryTab::new(None, FILE.into(), false, window, cx));
        let cancels = |vcx: &mut VisualTestContext| tab.read_with(vcx, |t, _| t.cancel_requests_for_test());
        tab.update_in(vcx, |t, _, cx| {
            t.push_not_sent(crate::tab::not_sent::nothing_to_run(), cx);
            // A run asked for but not yet started: it reaches `cancel_by`
            // like a running one, but returns before the hop to tokio.
            t.pending = Some(crate::tab::RunKind::Statement);
            cx.notify();
        });
        vcx.run_until_parked();
        assert!(tab.read_with(vcx, |t, _| t.activity_front()), "precondition: Activity is in front");
        focus_editor(&tab, vcx);
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert_eq!(cancels(vcx), 1, "one Esc cancels from the editor");

        tab.update_in(vcx, |t, window, cx| {
            // The first cancel dropped the held run: ask for another.
            t.pending = Some(crate::tab::RunKind::Statement);
            t.show_activity(window, cx);
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert_eq!(cancels(vcx), 2, "and from inside Activity");
        assert!(tab.read_with(vcx, |t, _| t.activity_front()), "which stays in front");
    }

    /// What the agent is told is read off the panel, not assembled
    /// separately (QA 24): a connect failure left the agent with the
    /// driver's line alone while the panel said what had not been sent.
    #[gpui_kit::test]
    fn the_agent_reads_the_same_rows_the_panel_shows(cx: &mut TestAppContext) {
        use jnana_db::{Gated, Refusal, RefuseReason};

        let (tab, mut vcx) = connected_tab(cx, "select 1;\nselect 2;\nselect 3;\n");
        tab.update_in(&mut vcx, |t, window, cx| {
            t.simulate(std::rc::Rc::new(|_: &str, _: Option<usize>, _: bool| {
                Some(Gated::Refused(Refusal {
                    reason: RefuseReason::ReadOnly,
                    statement: "select 1".into(),
                    message: "This connection is read only.".into(),
                }))
            }));
            t.run_script(window, cx);
        });
        vcx.run_until_parked();

        let (notes, shown) = tab.update_in(&mut vcx, |t, _, cx| (t.not_sent_notes(), t.not_sent_text_for_test(cx)));
        assert_eq!(notes.len(), shown.len(), "one note per row, no more and no fewer");
        for (note, row) in notes.iter().zip(&shown) {
            assert_eq!(format!("{} {}", note.title, note.sentence), *row, "the agent's words are the row's words");
        }
        // The kinds are distinguishable without matching on a sentence the
        // user may yet reword.
        assert!(notes.iter().any(|n| n.key == "refused" && !n.not_run), "the refusal is there and is not a Not run row");
        assert!(notes.iter().filter(|n| n.not_run).count() == 2, "and statements 2 and 3 are: {notes:?}");
    }

    /// A connect failure sends nothing at all, so the first statement never
    /// sent is statement 1 — and its row is the connect row itself, which
    /// already carries statement 1's SQL. Every statement after it gets its
    /// own "Not run" row, with the approved sentence, read back through the
    /// agent's own path.
    ///
    /// QA 24d found the panel holding the connect row alone: statements 2
    /// and 3 had no row and the sentence appeared nowhere. The cause is not
    /// here — `list_unsent_in_tab` (crates/app) calls this only when the
    /// first statement not sent is 2 or later, and on a connect failure it
    /// is 1, so the call was skipped. This pins what that call must produce
    /// once it is made.
    #[gpui_kit::test]
    fn a_connect_failure_lists_every_statement_after_the_connect_row(cx: &mut TestAppContext) {
        use crate::tab::not_sent::{from_driver, Unsent};

        let (tab, mut vcx) = file_tab_with(cx, "select 1;\nselect 2;\nselect 3;\n");
        tab.update_in(&mut vcx, |t, _, cx| {
            let row = from_driver("Couldn’t connect to shop", Default::default(), "connection refused (os error 61)").statement(t.statement_sql(0, cx));
            t.push_not_sent(row, cx);
            // What the connect path must ask for: nothing ran, so the list
            // starts after statement 1 and covers the rest of the file.
            t.list_unsent(0, 2, Unsent::Connect, cx);
        });

        let (notes, shown) = tab.update_in(&mut vcx, |t, _, cx| (t.not_sent_notes(), t.not_sent_text_for_test(cx)));
        assert_eq!(notes.len(), shown.len(), "one note per row, no more and no fewer");
        let connect = notes.iter().find(|n| n.key == "connect").unwrap_or_else(|| panic!("the connect row is missing: {notes:?}"));
        assert!(!connect.not_run, "it stands for statement 1, which the run never sent");
        let not_run: Vec<_> = notes.iter().filter(|n| n.not_run).collect();
        assert_eq!(not_run.len(), 2, "statements 2 and 3 each get a row: {notes:?}");
        for (note, number) in not_run.iter().zip([2, 3]) {
            assert_eq!(note.title, format!("Statement {number}"));
            assert_eq!(note.sentence, "Not sent: Jnana couldn’t connect, so nothing in this run was sent.");
        }
    }

    /// A tab whose connection is still coming up, with a run already asked
    /// for: the run is held (`pending`) until the connection is up or
    /// fails. Nothing has been sent.
    fn connecting_tab(cx: &mut TestAppContext, text: &str) -> (Uuid, Entity<QueryTab>, VisualTestContext) {
        setup(cx);
        let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
        let id = profile.id;
        let text = text.to_string();
        cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
        cx.run_until_parked();
        cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.connecting_for_test(id, cx)));
        cx.run_until_parked();
        let (handle, tab) = cx
            .update(|cx| gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| QueryTab::new(Some(id), text.clone(), false, window, cx))))
            .expect("open the test window");
        let mut vcx = VisualTestContext::from_window(handle, cx);
        vcx.run_until_parked();
        tab.update_in(&mut vcx, |t, window, cx| t.run_script(window, cx));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.is_waiting_for_connection()), "the run is held for the connection");
        assert!(!tab.read_with(&vcx, |t, _| t.is_running()), "and is not running: nothing is on the server");
        (id, tab, vcx)
    }

    /// The connection comes up: the wait is over and the held statement is
    /// sent.
    ///
    /// `run_file` decides a part has finished once the tab is not running
    /// and its two seconds are up. A run held for a slow connect is not
    /// running — nothing is on the server yet — so without this accessor
    /// run_file sends the next part while the first is still waiting, and
    /// the agent is told nothing went wrong (QA 24d).
    ///
    /// The simulator goes on **after** the run is held and before the
    /// connect lands, which is the only arrangement that matches what the
    /// tab sees. `simulate_session` makes the registry's *status*
    /// `Connected` but leaves `connection(id)` `None`, and `start_checked`
    /// reads the connection, not the status: without the simulator the tab
    /// is handed a connection that does not exist, decides it must connect
    /// after all, and holds the run again — correctly. The first version of
    /// this test did exactly that and failed, and the accessor was right
    /// both times.
    #[gpui_kit::test]
    fn a_run_held_for_a_connection_stops_saying_so_once_it_connects(cx: &mut TestAppContext) {
        let (id, tab, mut vcx) = connecting_tab(cx, "select 1;\n");
        let started = std::rc::Rc::new(std::cell::Cell::new(false));
        let sent = started.clone();
        tab.update_in(&mut vcx, |t, _, _| {
            t.simulate(std::rc::Rc::new(move |sql: &str, _: Option<usize>, _: bool| {
                sent.set(sql.contains("select 1"));
                Some(jnana_db::Gated::Ran(Vec::new()))
            }));
        });
        assert!(!started.get(), "precondition: nothing has been sent while the connect is still going");

        vcx.update(|_, cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
        vcx.run_until_parked();
        assert!(!tab.read_with(&vcx, |t, _| t.is_waiting_for_connection()), "the connection came up, so the wait is over");
        assert!(started.get(), "and the statement the tab was holding is the one that then went");
    }

    /// Your run waits for its connection: an agent's press doesn't join it,
    /// and it goes out as yours though the agent's step is here.
    #[gpui_kit::test]
    fn a_run_held_for_a_connection_stays_its_starters(cx: &mut TestAppContext) {
        let (id, tab, mut vcx) = connecting_tab(cx, "select 1;\n");
        let note = jnana_db::AgentNote { name: "Claude Code".into(), agent_name: Some("RaviBot".into()), ..Default::default() };
        tab.update_in(&mut vcx, |t, window, cx| {
            t.set_agent_note(Some(note));
            t.set_next_run_reason(Some("Count".into()));
            t.run_script(window, cx);
        });
        tab.update_in(&mut vcx, |t, _, _| t.simulate(std::rc::Rc::new(|_: &str, _: Option<usize>, _: bool| Some(jnana_db::Gated::Ran(Vec::new())))));
        assert!(tab.read_with(&vcx, |t, _| t.users_run_waits()));
        vcx.update(|_, cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, cx| t.run_request(cx).who.note().is_none()), "yours");
    }

    /// An agent's run waits for its connection and you press Run: yours takes
    /// its place, and the agent can be told its run didn't start.
    #[gpui_kit::test]
    fn your_press_takes_the_place_of_an_agents_waiting_run(cx: &mut TestAppContext) {
        let (id, tab, mut vcx) = connecting_tab(cx, "select 1;\nselect 2;\n");
        // The wait `connecting_tab` made is ended, so the agent's is the one.
        tab.update_in(&mut vcx, |t, _, cx| t.cancel(cx));
        tab.update_in(&mut vcx, |t, window, cx| {
            t.set_next_run_reason(Some("Count".into()));
            t.run_script(window, cx);
            t.end_agent_press();
        });
        assert!(!tab.read_with(&vcx, |t, _| t.users_run_waits() || t.agent_wait_replaced()));
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement_number(2, window, cx));
        assert!(tab.read_with(&vcx, |t, _| t.users_run_waits() && t.agent_wait_replaced()));
        vcx.update(|_, cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
    }

    /// The agent's answered questions don't answer yours: you take its
    /// waiting run's place on the same statement and are still asked.
    #[gpui_kit::test]
    fn your_press_on_the_agents_answered_statement_still_asks(cx: &mut TestAppContext) {
        asked_after_the_agents_wait(cx, false);
    }

    /// Nor after you end its wait with Esc and run the statement yourself.
    #[gpui_kit::test]
    fn your_run_after_ending_the_agents_wait_still_asks(cx: &mut TestAppContext) {
        asked_after_the_agents_wait(cx, true);
    }

    /// The agent's answered statement waits for its connection; you press
    /// Run on it, after Esc when `esc`.
    fn asked_after_the_agents_wait(cx: &mut TestAppContext, esc: bool) {
        let (_, tab, mut vcx) = connecting_tab(cx, "update orders set a = 1;\n");
        tab.update_in(&mut vcx, |t, _, cx| t.cancel(cx));
        let unbounded = || jnana_db::Reason::UnboundedWrite { verb: "UPDATE".into(), table: Some("orders".into()) };
        tab.update_in(&mut vcx, |t, window, cx| {
            t.set_next_run_reason(Some("Fix".into()));
            t.run_statement_confirmed(1, vec![unbounded()], window, cx);
            t.end_agent_press();
        });
        if esc {
            tab.update_in(&mut vcx, |t, _, cx| t.cancel(cx));
        }
        tab.update_in(&mut vcx, |t, window, cx| t.run_statement_number(1, window, cx));
        let jnana_db::Gated::NeedsConfirmation(asks) = jnana_db::Gated::<()>::confirm_for_test(vec![unbounded()], 7) else { unreachable!() };
        tab.update_in(&mut vcx, |t, window, cx| t.replay_confirmation(Engine::Postgres, asks, Some(0), Vec::new(), window, cx));
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.confirming().is_some()), "you are asked");
    }

    /// A reason whose press reached no start marks no later run.
    #[gpui_kit::test]
    fn an_agents_unused_reason_marks_no_run(cx: &mut TestAppContext) {
        let (_, tab, mut vcx) = connecting_tab(cx, "select 1;\n");
        tab.update_in(&mut vcx, |t, _, cx| t.cancel(cx));
        tab.update_in(&mut vcx, |t, window, cx| {
            t.set_next_run_reason(Some("Count".into()));
            t.run_statement_number(9, window, cx);
            t.end_agent_press();
        });
        tab.update_in(&mut vcx, |t, window, cx| t.run_script(window, cx));
        assert!(tab.read_with(&vcx, |t, _| t.users_run_waits()), "yours");
    }

    /// The connect fails: the wait is over too, and the panel's connect row
    /// is what the user and the agent read instead.
    #[gpui_kit::test]
    fn a_run_held_for_a_connection_stops_saying_so_when_the_connect_fails(cx: &mut TestAppContext) {
        let (id, tab, mut vcx) = connecting_tab(cx, "select 1;\n");
        vcx.update(|_, cx| {
            jnana_connections::ConnectionRegistry::global(cx)
                .update(cx, |c, cx| c.fail_for_test(id, "connection refused (os error 61)", std::time::SystemTime::now(), cx))
        });
        vcx.run_until_parked();
        assert!(!tab.read_with(&vcx, |t, _| t.is_waiting_for_connection()), "the connect failed, so nothing is waiting");
        let notes = tab.read_with(&vcx, |t, _| t.not_sent_notes());
        assert!(notes.iter().any(|n| n.key == "connect"), "and the panel says so: {notes:?}");
    }

    /// The user gives up waiting. A run_file must not go on waiting for a
    /// connection its user has already abandoned, so the accessor reads
    /// false from the keystroke, not from whatever the connect does later.
    #[gpui_kit::test]
    fn esc_ends_a_run_held_for_a_connection(cx: &mut TestAppContext) {
        let (_, tab, mut vcx) = connecting_tab(cx, "select 1;\n");
        // With no queue to leave, `on_cancel` reaches `cancel`, which drops
        // the held run before anything hops off this thread.
        focus_editor(&tab, &mut vcx);
        let editor = vcx.update(|_, cx| tab.read(cx).editor().focus_handle(cx));
        assert!(vcx.update(|window, _| editor.is_focused(window)), "the keyboard is in the editor");
        vcx.simulate_keystrokes("escape");
        assert!(!tab.read_with(&vcx, |t, _| t.is_waiting_for_connection()), "the user stopped waiting");
    }

    /// A row is marked by the transaction it ran in, never by its SQL or
    /// its time: a statement that ran in a different transaction, or in
    /// none, is left alone however alike it looks (phase 23).
    #[gpui_kit::test]
    fn only_the_rolled_back_transactions_own_rows_are_marked(cx: &mut TestAppContext) {
        use jnana_db::{ActivityEntry, TxnId};
        use jnana_ui::system::TxnEnding;

        let (tab, mut vcx) = file_tab(cx);
        let (undone, other) = (TxnId::for_test(7), TxnId::for_test(8));
        tab.update_in(&mut vcx, |t, _, cx| t.mark_txn_ended(undone, TxnEnding::RolledBack, cx));

        let row = |txn: Option<TxnId>| ActivityEntry { sql: "update orders set paid = true".into(), txn, ..Default::default() };
        tab.read_with(&vcx, |t, _| {
            assert_eq!(t.txn_ending_of(&row(Some(undone))), Some(TxnEnding::RolledBack));
            // Same SQL, same tab, different transaction: a mark here would
            // be a new false fact invented by the feature meant to remove
            // them.
            assert_eq!(t.txn_ending_of(&row(Some(other))), None);
            assert_eq!(t.txn_ending_of(&row(None)), None, "and a row in no transaction is never marked");
        });
    }

    /// Messages is gone, so nothing may reach the user only through it: a
    /// run with nothing to run still says so, in the panel, which opens
    /// (phase 23).
    #[gpui_kit::test]
    fn nothing_to_run_still_reaches_the_user_without_messages(cx: &mut TestAppContext) {
        // Connected and simulated, so the run gets past "Choose a connection
        // first" and reaches the empty editor without waiting on a lease.
        let (tab, mut vcx) = connected_tab(cx, "");
        tab.update_in(&mut vcx, |t, window, cx| {
            t.simulate(std::rc::Rc::new(|_: &str, _: Option<usize>, _: bool| None));
            t.run_statement(window, cx);
        });
        vcx.run_until_parked();
        assert!(tab.read_with(&vcx, |t, _| t.activity_front()), "Activity comes forward on it");
        let rows = tab.update_in(&mut vcx, |t, _, cx| t.not_sent_text_for_test(cx));
        assert!(rows.iter().any(|r| r.contains("Nothing to run")), "and the row is there: {rows:?}");
        // The destination it used to need no longer exists; Results is all
        // the lower pane has besides a plan.
        assert_eq!(tab.read_with(&vcx, |t, _| t.output_kind()), crate::OutputKind::Results);
    }

    /// A file run is still the agent's between its statements, and a stop
    /// there ends the continuation: a statement that started after the run
    /// owning it had ended would be an agent's work with no agent behind it
    /// (phase 23).
    #[gpui_kit::test]
    fn an_agents_file_run_is_still_its_own_between_statements(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        // The state a file run is in between segments: nothing on the
        // server, the rest about to start.
        tab.update_in(&mut vcx, |t, _, cx| t.set_between_statements_for_test(Some("LedgerBot"), cx));
        assert!(tab.read_with(&vcx, |t, _| t.is_running()), "the run is not over");
        assert!(tab.read_with(&vcx, |t, _| t.is_agent_run()), "and it is still the agent's, so a code run ending stops it");

        tab.update_in(&mut vcx, |t, _, cx| t.cancel_by(jnana_db::CancelledBy::Jnana, cx));
        vcx.run_until_parked();
        assert!(!tab.read_with(&vcx, |t, _| t.is_running()), "the rest never starts");
        assert!(!tab.read_with(&vcx, |t, _| t.is_agent_run()));
    }

    /// The user's own file run is never the agent's, in the gap or out of
    /// it: that is what makes tightening the gap safe.
    #[gpui_kit::test]
    fn the_users_own_file_run_is_never_taken_for_an_agents(cx: &mut TestAppContext) {
        let (tab, mut vcx) = file_tab(cx);
        tab.update_in(&mut vcx, |t, _, cx| t.set_between_statements_for_test(None, cx));
        assert!(tab.read_with(&vcx, |t, _| t.is_running()), "it is running");
        assert!(!tab.read_with(&vcx, |t, _| t.is_agent_run()), "but nobody's code run may stop it");
    }

    /// A query tab on a simulated session, so naming has an engine and a
    /// connection to record against.
    fn connected_tab(cx: &mut TestAppContext, text: &str) -> (Entity<QueryTab>, VisualTestContext) {
        setup(cx);
        let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
        let id = profile.id;
        let text = text.to_string();
        cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
        cx.run_until_parked();
        cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
        cx.run_until_parked();
        let (handle, tab) = cx
            .update(|cx| gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| QueryTab::new(Some(id), text.clone(), false, window, cx))))
            .expect("open the test window");
        let vcx = VisualTestContext::from_window(handle, cx);
        vcx.run_until_parked();
        (tab, vcx)
    }

    /// Every statement of one whole-file run is recorded under one author,
    /// and the author is the one the agent is told: names the agent wrote
    /// are the agent's, names Jnana generated on its behalf are Jnana's
    /// (phase 23, defect 4 — three authors for one run). Nothing asserted
    /// this before, which is how the original bug survived.
    #[gpui_kit::test]
    fn one_run_records_one_author_for_each_statement_it_names(cx: &mut TestAppContext) {
        use std::cell::RefCell;
        use std::rc::Rc;

        use jnana_db::history::NamedBy;

        // Four statements, each starting ten bytes after the last.
        let (tab, mut vcx) = connected_tab(cx, "SELECT 1;\nSELECT 2;\nSELECT 3;\nSELECT 4;\n");
        let seen: Rc<RefCell<Vec<NamedBy>>> = Rc::new(RefCell::new(Vec::new()));
        let s = seen.clone();
        let _sub = vcx.update(|_, cx| jnana_ui::QueryRenamed::observe(cx, move |r, _| s.borrow_mut().push(r.by.clone())));

        // The fourth name is one Jnana generated on the agent's behalf: it
        // is Jnana's, as the agent is told, not the agent's. Named first and
        // then backwards, because each name written above a statement moves
        // every byte after it.
        tab.update_in(&mut vcx, |t, window, cx| t.name_statement_by(30, "fours", NamedBy::Jnana, window, cx));
        vcx.run_until_parked();
        let by = seen.borrow().clone();
        assert_eq!(by.as_slice(), [NamedBy::Jnana], "a name Jnana made is stored as Jnana's, not the agent's: {by:?}");

        // The other three the agent wrote itself: all three are the agent's.
        // One at a time, as the agent names them: each is its own tool call,
        // and each rewrites the editor, so the tab has to settle before the
        // next lookup. Three in one block would ask the stale statement list
        // where the next one starts.
        seen.borrow_mut().clear();
        for (start, name) in [(20, "threes"), (10, "twos"), (0, "ones")] {
            let outcome = tab.update_in(&mut vcx, |t, window, cx| t.name_statement_by(start, name, NamedBy::Agent("LedgerBot".into()), window, cx));
            assert_eq!(outcome, crate::AgentNameOutcome::Written, "statement at {start} was named");
            vcx.run_until_parked();
        }
        let by = seen.borrow().clone();
        assert_eq!(by.len(), 3, "one record per statement: {by:?}");
        assert!(by.iter().all(|b| *b == NamedBy::Agent("LedgerBot".into())), "one author for the whole run, the agent's: {by:?}");
        assert!(
            !by.iter().any(|b| matches!(b, NamedBy::User) || matches!(b, NamedBy::Agent(a) if a.contains("client"))),
            "never the user, never the raw MCP client name: {by:?}"
        );
    }

    /// A file tab's statement is run, its file there or deleted first: the
    /// tab's text afterwards, and the file's path. The run is simulated (a
    /// simulated connection has no session to send on) and must get as far
    /// as sending, past where queries are named.
    fn run_over_a_file(cx: &mut TestAppContext, deleted: bool) -> (String, std::path::PathBuf) {
        let (tab, mut vcx) = connected_tab(cx, "SELECT 1;\n");
        let path = temp_dir("gone-run").join("q.sql");
        assert_eq!(tab.update(&mut vcx, |t, cx| t.save_as(path.clone(), cx)), crate::SaveOutcome::Saved);
        vcx.run_until_parked();
        if deleted {
            std::fs::remove_file(&path).unwrap();
        }
        let sent = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = sent.clone();
        tab.update_in(&mut vcx, |t, window, cx| {
            t.simulate_naming(std::rc::Rc::new(move |_: &str, _: Option<usize>, _: bool| {
                counted.set(counted.get() + 1);
                None
            }));
            t.run_statement(window, cx);
        });
        vcx.executor().advance_clock(std::time::Duration::from_secs(2));
        vcx.run_until_parked();
        assert_eq!(sent.get(), 1, "the run got as far as sending");
        (tab.read_with(&vcx, |t, cx| t.sql(cx)), path)
    }

    #[gpui_kit::test]
    fn a_run_names_the_queries_of_a_file_that_is_there(cx: &mut TestAppContext) {
        let (text, path) = run_over_a_file(cx, false);
        assert!(text.starts_with("-- jnana: "), "{text:?}");
        assert_eq!(std::fs::read_to_string(path).unwrap(), text);
    }

    /// F53: no name is written into a file another program deleted: writing
    /// it would bring the file back.
    #[gpui_kit::test]
    fn f53_a_run_writes_no_name_into_a_deleted_file(cx: &mut TestAppContext) {
        let (text, path) = run_over_a_file(cx, true);
        assert_eq!(text, "SELECT 1;\n");
        assert!(!path.exists(), "not brought back");
    }
}

/// The grid's empty body: drawn by the grid, or left to the host.
mod empty_body {
    use gpui_kit::component::table::{DataTable, TableState};
    use gpui_kit::{Context, IntoElement, ParentElement as _, Render, Styled as _, Window};

    use super::*;
    use crate::grid::ResultsGrid;

    /// Nothing but the table, so what the tree holds is the grid's doing.
    /// It fills the window: an unsized table lays out at no height and
    /// draws no body at all, which would let the "nothing is drawn" test
    /// pass without the option doing anything.
    struct Mounted(Entity<TableState<ResultsGrid>>);

    impl Render for Mounted {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui_kit::div().size_full().child(DataTable::new(&self.0))
        }
    }

    fn mount(cx: &mut TestAppContext, empty_state: bool) -> &mut VisualTestContext {
        setup(cx);
        let (_, vcx) = cx.add_window_view(move |window, cx| {
            let columns = vec![jnana_db::Column::new("id", "int4"), jnana_db::Column::new("note", "text")];
            // Columns and no cells: a query that ran and matched nothing.
            let rs = jnana_db::ResultSet { columns, cells: Vec::new(), truncated: false };
            let mut grid = ResultsGrid::new(rs, window, cx);
            grid.set_empty_state(empty_state);
            let table = cx.new(|cx| TableState::new(grid, window, cx));
            Mounted(table)
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
        vcx
    }

    /// The query tab and the table tab are unchanged: an empty body still
    /// says what happened.
    #[gpui_kit::test]
    fn an_empty_body_says_no_rows_by_default(cx: &mut TestAppContext) {
        let vcx = mount(cx, true);
        vcx.update(|window, _| {
            assert!(window.try_find("grid-empty-title").is_some(), "the empty state is drawn unless a host turns it off");
            assert!(window.try_find("grid-empty-description").is_some(), "with its line");
            assert!(window.try_find_by_label("id").is_some(), "and the header, as always");
        });
    }

    /// A host that says it itself gets a grid that draws nothing in the
    /// body: the terminal mounts it in a box one header tall and writes its
    /// own centred line below, and the empty state laid out in that body
    /// put a table icon in the middle of the header band (phase 24).
    #[gpui_kit::test]
    fn the_empty_state_can_be_left_to_the_host(cx: &mut TestAppContext) {
        let vcx = mount(cx, false);
        vcx.update(|window, _| {
            assert!(window.try_find("grid-empty-title").is_none(), "nothing of the empty state is drawn, icon included");
            assert!(window.try_find("grid-empty-description").is_none(), "its line is gone too");
            // The header is what the host mounted the grid for.
            assert!(window.try_find_by_label("id").is_some(), "the header still shows");
            assert!(window.try_find_by_label("note").is_some());
        });
    }
}

/// A block's grid while nothing is at it: a still picture of the table.
mod still_grid {
    use gpui_kit::component::table::TableState;
    use gpui_kit::{
        Bounds, Context, ElementId, InteractiveElement as _, IntoElement, Modifiers, MouseButton, ParentElement as _, Pixels, Render,
        ScrollDelta, ScrollEvent, ScrollHandle, StatefulInteractiveElement as _, Styled as _, TouchPhase, Window, point, px, rems,
    };

    use super::*;
    use crate::grid::{ResultsGrid, drawn_parts, take_painted};
    use crate::grid_view::CachedGrid;

    /// One grid of four rows in a box narrower than its columns: a block's,
    /// or with `large` a query tab's.
    struct Blocked {
        table: Entity<TableState<ResultsGrid>>,
        header: Pixels,
        large: bool,
    }

    impl Render for Blocked {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let grid = if self.large { CachedGrid::tab(&self.table) } else { CachedGrid::block(&self.table) };
            let header = if self.large { self.header } else { crate::mounted::block_header(cx) };
            gpui_kit::div().size_full().child(gpui_kit::div().w(px(500.)).h(header + px(120.)).child(grid))
        }
    }

    /// cargo test -p jnana-query time_plain_and_live_headers -- --ignored --nocapture
    #[gpui_kit::test]
    #[ignore = "a timing, read by eye"]
    fn time_plain_and_live_headers(cx: &mut TestAppContext) {
        for pointed in [false, true] {
            let (_, mut vcx) = window(cx, true);
            if pointed {
                vcx.simulate_mouse_move(point(px(200.), px(60.)), None, Modifiers::default());
            }
            vcx.run_until_parked();
            let mut times: Vec<f64> = (0..100)
                .map(|_| {
                    let began = std::time::Instant::now();
                    vcx.update(|window, cx| window.render_frame(cx));
                    began.elapsed().as_secs_f64() * 1000.
                })
                .collect();
            times.sort_by(f64::total_cmp);
            let how = if pointed { "live" } else { "plain" };
            eprintln!("a query tab's grid, {how} headers: {:.2} ms a redraw", times[times.len() / 2]);
        }
    }

    const LONG: &str = "a value far longer than its column can ever be wide enough to show";

    fn blocked(cx: &mut TestAppContext) -> (Entity<TableState<ResultsGrid>>, VisualTestContext) {
        window(cx, false)
    }

    /// Twelve columns, the third pinned and the first sorted.
    fn window(cx: &mut TestAppContext, large: bool) -> (Entity<TableState<ResultsGrid>>, VisualTestContext) {
        setup(cx);
        let (handle, host) = cx
            .update(|cx| {
                gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                    let types = ["int4", "text", "numeric"];
                    let columns = (0..12).map(|c| jnana_db::Column::new(format!("c{c}"), types[c % 3])).collect();
                    let cells = (0..4)
                        .flat_map(|r| {
                            (0..12).map(move |c| match c % 3 {
                                2 if r == 1 => None,
                                1 => Some(LONG.into()),
                                _ => Some(format!("{r}{c}").into_boxed_str()),
                            })
                        })
                        .collect();
                    let mut grid = ResultsGrid::new(jnana_db::ResultSet { columns, cells, truncated: false }, window, cx);
                    grid.set_empty_state(false);
                    grid.toggle_pin(2);
                    grid.cycle_sort(0);
                    let table = cx.new(|cx| {
                        TableState::new(grid, window, cx).cell_selectable(true).row_selectable(true).row_header(false).col_selectable(false).sortable(true)
                    });
                    let header = rems(2.5).to_pixels(window.rem_size());
                    cx.new(|_| Blocked { table, header, large })
                })
            })
            .expect("open the test window");
        let vcx = VisualTestContext::from_window(handle, cx);
        vcx.run_until_parked();
        let table = host.read_with(&vcx, |h, _| h.table.clone());
        (table, vcx)
    }

    /// The cells and headers the still grid laid out in a fresh frame.
    fn painted(vcx: &mut VisualTestContext) -> Vec<(String, Bounds<Pixels>, String)> {
        vcx.run_until_parked();
        take_painted();
        vcx.update(|window, cx| window.render_frame(cx));
        take_painted()
    }

    fn element(id: &str) -> ElementId {
        let numbered = |prefix: &'static str| id.strip_prefix(prefix).and_then(|i| i.strip_prefix(':')).and_then(|i| i.parse::<usize>().ok()).map(|i| (prefix, i));
        match numbered("col-header").or_else(|| numbered("column-name")) {
            Some(numbered) => ElementId::from(numbered),
            None => ElementId::Name(id.to_string().into()),
        }
    }

    /// A short number column (`id`) is as wide as its name and values need,
    /// not its header's menu, and the name ends where the values do.
    #[gpui_kit::test]
    fn a_narrow_number_column_s_name_ends_on_its_values(cx: &mut TestAppContext) {
        let (tab, cx) = open(cx, |window, cx| QueryTab::new(None, "SELECT id, name FROM t".into(), false, window, cx));
        let events = rows(0, "SELECT id, name FROM t", &[("id", "int4"), ("name", "text")], &[&[Some("1"), Some("Ada")]], false);
        tab.update_in(cx, |t, window, cx| t.replay_run(Engine::Postgres, 1, events, window, cx));
        cx.run_until_parked();
        // A query tab's grid is always the table, never the still drawing.
        let (id, next, name) = cx.update(|window, cx| {
            window.render_frame(cx);
            let at = |id: &str| window.find(element(id)).bounds();
            (at("col-header:1"), at("col-header:2"), at("column-name:0"))
        });
        assert!(id.size.width <= px(60.), "no room kept for the menu: {:?}", id.size.width);
        assert!(id.size.width < next.size.width);
        // The values end one cell pad inside the column, and so does the name.
        assert!((id.right() - name.right() - px(6.)).abs() < px(1.), "name {name:?} in {id:?}");
    }

    fn live(vcx: &mut VisualTestContext) -> bool {
        vcx.update(|window, _| window.try_find(("col-header", 1usize)).is_some())
    }

    fn middle(painted: &[(String, Bounds<Pixels>, String)], id: &str) -> gpui_kit::Point<Pixels> {
        painted.iter().find(|p| p.0 == id).unwrap_or_else(|| panic!("{id} is painted")).1.center()
    }

    #[gpui_kit::test]
    fn a_still_grid_s_cells_sit_where_the_live_one_s_do(cx: &mut TestAppContext) {
        cells_stay_put_going_live(cx, false);
    }

    /// Compact rows (board `compact-rows`) too: same height, header and text
    /// boxes still and live.
    #[gpui_kit::test]
    fn a_compact_still_grid_s_cells_sit_where_the_live_one_s_do(cx: &mut TestAppContext) {
        cells_stay_put_going_live(cx, true);
    }

    fn cells_stay_put_going_live(cx: &mut TestAppContext, compact: bool) {
        let (table, mut vcx) = blocked(cx);
        table.update(&mut vcx, |t, cx| {
            t.delegate_mut().set_compact(compact);
            cx.notify();
        });
        let still = painted(&mut vcx);
        let top = |id: &str| still.iter().find(|p| p.0 == id).unwrap_or_else(|| panic!("{id} is painted")).1.top();
        assert_eq!(top("table-cell:1:0") - top("table-cell:0:0"), if compact { px(22.) } else { px(30.) });
        assert!(!live(&mut vcx), "nothing is at it");
        let words = |id: &str| still.iter().find(|p| p.0 == id).map(|p| p.2.clone());
        // Row numbers, then the pinned column, fixed at the left.
        assert_eq!(words("table-cell:0:0").as_deref(), Some("1"));
        assert_eq!(words("table-cell:1:1").as_deref(), Some("NULL"));
        assert!(still.iter().any(|p| p.2 == LONG), "the long value");
        assert!(!still.iter().any(|p| p.0 == "col-header:12"), "only the columns in view");

        vcx.simulate_mouse_move(point(px(200.), px(60.)), None, Modifiers::default());
        vcx.run_until_parked();
        for _ in 0..2 {
            vcx.update(|window, cx| {
                window.render_frame(cx);
                window.simulate_next_frame(cx);
            });
        }
        assert!(live(&mut vcx), "pointed at, it is the table");
        vcx.update(|window, _| {
            for (id, at, _) in &still {
                let there = window.try_find(element(id)).unwrap_or_else(|| panic!("{id} is in the live grid")).bounds();
                let near = |a: Pixels, b: Pixels| (a - b).abs() < px(1.);
                assert!(
                    near(there.origin.x, at.origin.x) && near(there.origin.y, at.origin.y) && near(there.size.width, at.size.width) && near(there.size.height, at.size.height),
                    "{id}: still {at:?}, live {there:?}"
                );
            }
        });
        // And still again when the pointer leaves.
        vcx.simulate_mouse_move(point(px(900.), px(600.)), None, Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
        assert!(!live(&mut vcx));
    }

    /// A grid of 200 rows in a box that itself scrolls, as in a log: a
    /// query tab's (`large`), in a box of 120 px, or a block's, at the full
    /// height of its rows.
    struct Logged {
        table: Entity<TableState<ResultsGrid>>,
        header: Pixels,
        large: bool,
        log: ScrollHandle,
    }

    impl Render for Logged {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let grid = if self.large { CachedGrid::tab(&self.table) } else { CachedGrid::block(&self.table) };
            let header = if self.large { self.header } else { crate::mounted::block_header(cx) };
            let table = self.table.read(cx).delegate();
            let rows = if self.large { px(120.) } else { table.row_size().table_row_height() * table.row_count() as f32 };
            gpui_kit::div()
                .id("log")
                .w(px(500.))
                .h(px(300.))
                .overflow_y_scroll()
                .track_scroll(&self.log)
                .child(gpui_kit::div().flex_none().w_full().h(header + rows).child(grid))
                .child(gpui_kit::div().flex_none().h(px(600.)))
        }
    }

    /// Where the pointer rests: a cell of a [`Logged`] grid.
    fn over() -> gpui_kit::Point<Pixels> {
        point(px(100.), px(100.))
    }

    /// A [`Logged`] grid with the pointer resting over it: live. `marks`
    /// gives it a table tab's headers.
    fn pointed(cx: &mut TestAppContext, large: bool, marks: bool) -> (Entity<TableState<ResultsGrid>>, ScrollHandle, VisualTestContext) {
        setup(cx);
        let log = ScrollHandle::new();
        let held = log.clone();
        let (handle, host) = cx
            .update(|cx| {
                gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                    let columns = (0..12).map(|c| jnana_db::Column::new(format!("c{c}"), "int4")).collect();
                    let cells = (0..200).flat_map(|r| (0..12).map(move |c| Some(format!("{r}.{c}").into_boxed_str()))).collect();
                    let mut grid = ResultsGrid::new(jnana_db::ResultSet { columns, cells, truncated: false }, window, cx);
                    grid.cycle_sort(0);
                    if marks {
                        grid.set_header_marks(Some(Default::default()));
                    }
                    let table = cx.new(|cx| {
                        TableState::new(grid, window, cx).cell_selectable(true).row_selectable(true).row_header(false).col_selectable(false).sortable(true)
                    });
                    let header = rems(if marks { 3.25 } else { 2.5 }).to_pixels(window.rem_size());
                    cx.new(|_| Logged { table, header, large, log: held })
                })
            })
            .expect("open the test window");
        let mut vcx = VisualTestContext::from_window(handle, cx);
        vcx.run_until_parked();
        let table = host.read_with(&vcx, |h, _| h.table.clone());
        vcx.simulate_mouse_move(over(), None, Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
        assert!(live(&mut vcx), "pointed at, it is the table");
        (table, log, vcx)
    }

    /// One wheel step over the grid, drawn.
    fn turn(vcx: &mut VisualTestContext, by: f32) {
        let delta = ScrollDelta::Pixels(point(px(0.), px(by)));
        vcx.simulate_event(ScrollEvent { position: over(), delta, ..Default::default() });
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
    }

    fn rest(vcx: &mut VisualTestContext) {
        vcx.executor().advance_clock(std::time::Duration::from_millis(200));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
    }

    fn down(table: &Entity<TableState<ResultsGrid>>, vcx: &VisualTestContext) -> Pixels {
        table.read_with(vcx, |t, _| t.vertical_scroll_handle.0.borrow().base_handle.offset().y)
    }

    /// A query tab's grid scrolls its own rows; a block's leaves the wheel to
    /// its log.
    fn scrolling_is_still(cx: &mut TestAppContext, large: bool) {
        let (table, log, mut vcx) = pointed(cx, large, false);
        let (rows, around) = if large { (1., 0.) } else { (0., 1.) };
        for step in 1..=3 {
            turn(&mut vcx, -60.);
            assert!(!live(&mut vcx), "no live cells while it scrolls");
            assert_eq!(down(&table, &vcx), px(-60. * step as f32 * rows), "a tab's rows move");
            assert_eq!(log.offset().y, px(-60. * step as f32 * around), "a block's log moves");
        }
        let still = painted(&mut vcx);
        assert!(still.iter().any(|p| p.2 == "10.0"), "the rows scrolled to are painted");
        assert!(!still.iter().any(|p| p.2 == "0.0"), "the first is out of view");
        rest(&mut vcx);
        assert!(live(&mut vcx), "rested, it is the table again");
        assert_eq!(down(&table, &vcx), px(-180. * rows));
    }

    /// The pointer resting over a block's grid: while its log moves it, it
    /// is the still picture.
    #[gpui_kit::test]
    fn a_scrolling_block_grid_has_no_live_cells(cx: &mut TestAppContext) {
        scrolling_is_still(cx, false);
    }

    /// A query tab's grid too.
    #[gpui_kit::test]
    fn a_scrolling_tab_grid_has_no_live_cells(cx: &mut TestAppContext) {
        scrolling_is_still(cx, true);
    }

    /// At the grid's end the wheel goes on to what is around it, as over the
    /// live table.
    #[gpui_kit::test]
    fn past_its_end_a_still_grid_gives_the_wheel_away(cx: &mut TestAppContext) {
        let (_, log, mut vcx) = pointed(cx, true, false);
        turn(&mut vcx, -100_000.);
        assert_eq!(log.offset().y, px(0.));
        turn(&mut vcx, -60.);
        assert!(log.offset().y < px(0.), "the box around it scrolls");
    }

    /// Mid-scroll a press is the live grid's, on the cell under it; the
    /// selection then stays through the next scroll, and a key moves it.
    #[gpui_kit::test]
    fn a_press_and_a_key_mid_scroll_reach_the_grid(cx: &mut TestAppContext) {
        let (table, _, mut vcx) = pointed(cx, false, false);
        turn(&mut vcx, -60.);
        let cell = middle(&painted(&mut vcx), "table-cell-4:2");
        vcx.simulate_mouse_down(cell, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_up(cell, MouseButton::Left, Modifiers::default());
        vcx.run_until_parked();
        assert_eq!(table.read_with(&vcx, |t, _| t.selected_cell()), Some((4, 2)));
        assert!(live(&mut vcx), "a press makes it the table at once");

        turn(&mut vcx, -22.);
        assert!(!live(&mut vcx), "a selection does not keep a scrolling grid live");
        assert_eq!(table.read_with(&vcx, |t, _| t.selected_cell()), Some((4, 2)));
        vcx.simulate_keystrokes("down");
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
        assert_eq!(table.read_with(&vcx, |t, _| t.selected_cell()), Some((5, 2)), "the key reached the table");
        assert!(live(&mut vcx));
    }

    /// A selection does not keep a block's grid live while its log moves it.
    #[gpui_kit::test]
    fn a_selected_grid_is_still_while_its_log_moves(cx: &mut TestAppContext) {
        let (table, log, mut vcx) = pointed(cx, false, false);
        vcx.simulate_mouse_down(over(), MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_up(over(), MouseButton::Left, Modifiers::default());
        vcx.run_until_parked();
        let picked = table.read_with(&vcx, |t, _| t.selected_cell());
        assert!(picked.is_some());
        // Low in the grid: the box around it scrolls.
        let delta = ScrollDelta::Pixels(point(px(0.), px(-30.)));
        vcx.simulate_event(ScrollEvent { position: point(px(100.), px(250.)), delta, ..Default::default() });
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.render_frame(cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
        });
        assert!(log.offset().y < px(0.));
        assert!(!live(&mut vcx), "moving, it is the still picture");
        assert_eq!(table.read_with(&vcx, |t, _| t.selected_cell()), picked);
        rest(&mut vcx);
        assert!(live(&mut vcx), "rested, the selection keeps it live");
    }

    /// A table tab's still headers put their marks where the live ones do.
    #[gpui_kit::test]
    fn a_scrolling_table_tab_keeps_its_headers(cx: &mut TestAppContext) {
        let (_, _, mut vcx) = pointed(cx, true, true);
        let mark = ElementId::NamedChild(std::sync::Arc::new(ElementId::Name("th-0-c0".into())), "sort".into());
        let at = |vcx: &mut VisualTestContext| vcx.update(|window, _| window.try_find(mark.clone()).expect("the sort mark").bounds());
        let live_at = at(&mut vcx);
        turn(&mut vcx, -60.);
        assert!(!live(&mut vcx));
        let still_at = at(&mut vcx);
        assert!((still_at.origin.x - live_at.origin.x).abs() < px(1.) && (still_at.origin.y - live_at.origin.y).abs() < px(1.), "{still_at:?} {live_at:?}");
    }

    /// A log 500 × 300 holding Terminal grids of 31 columns at their full
    /// height, with room above and below them.
    struct Long {
        grids: Vec<Entity<TableState<ResultsGrid>>>,
        above: Pixels,
        below: Pixels,
        log: ScrollHandle,
    }

    impl Render for Long {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let header = crate::mounted::block_header(cx);
            let grids: Vec<_> = self
                .grids
                .iter()
                .map(|table| {
                    let grid = table.read(cx).delegate();
                    let rows = grid.row_size().table_row_height() * grid.row_count() as f32;
                    gpui_kit::div().flex_none().w_full().h(header + rows).child(CachedGrid::block(table))
                })
                .collect();
            gpui_kit::div()
                .id("long-log")
                .w(px(500.))
                .h(px(300.))
                .overflow_y_scroll()
                .track_scroll(&self.log)
                .child(gpui_kit::div().flex_none().h(self.above))
                .children(grids)
                .child(gpui_kit::div().flex_none().h(self.below))
        }
    }

    /// Cell `r`, `c` of a [`Long`] grid is named `r.c`.
    fn long(cx: &mut TestAppContext, sizes: &[usize], above: f32, below: f32) -> (Vec<Entity<TableState<ResultsGrid>>>, ScrollHandle, VisualTestContext) {
        setup(cx);
        let log = ScrollHandle::new();
        let (held, sizes) = (log.clone(), sizes.to_vec());
        let (handle, host) = cx
            .update(|cx| {
                gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                    let grids = sizes
                        .iter()
                        .map(|&rows| {
                            let columns = (0..31).map(|c| jnana_db::Column::new(format!("c{c}"), "int4")).collect();
                            let cells = (0..rows).flat_map(|r| (0..31).map(move |c| Some(format!("{r}.{c}").into_boxed_str()))).collect();
                            let mut grid = ResultsGrid::new(jnana_db::ResultSet { columns, cells, truncated: false }, window, cx);
                            grid.set_compact(true);
                            cx.new(|cx| {
                                TableState::new(grid, window, cx).cell_selectable(true).row_selectable(true).row_header(false).col_selectable(false).sortable(true)
                            })
                        })
                        .collect();
                    cx.new(|_| Long { grids, above: px(above), below: px(below), log: held })
                })
            })
            .expect("open the test window");
        let mut vcx = VisualTestContext::from_window(handle, cx);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
        let grids = host.read_with(&vcx, |h, _| h.grids.clone());
        (grids, log, vcx)
    }

    /// Scrolls the log as nothing with a wheel does, and draws.
    fn log_to(vcx: &mut VisualTestContext, log: &ScrollHandle, y: Pixels) {
        log.set_offset(point(px(0.), y));
        vcx.update(|window, cx| window.render_frame(cx));
        vcx.run_until_parked();
    }

    fn hover(vcx: &mut VisualTestContext, at: gpui_kit::Point<Pixels>) {
        vcx.simulate_mouse_move(at, None, Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
    }

    fn wheel_at(vcx: &mut VisualTestContext, at: gpui_kit::Point<Pixels>, by: gpui_kit::Point<Pixels>, phase: TouchPhase) {
        vcx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Pixels(by), touch_phase: phase, ..Default::default() });
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
    }

    /// Where cell or header `id` is, live or still.
    fn place(vcx: &mut VisualTestContext, id: &str) -> Bounds<Pixels> {
        match vcx.update(|window, _| window.try_find(element(id)).map(|e| e.bounds())) {
            Some(bounds) => bounds,
            None => painted(vcx).into_iter().find(|p| p.0 == id).unwrap_or_else(|| panic!("{id} is shown")).1,
        }
    }

    fn near(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
        let close = |a: Pixels, b: Pixels| (a - b).abs() < px(1.);
        close(a.origin.x, b.origin.x) && close(a.origin.y, b.origin.y) && close(a.size.width, b.size.width) && close(a.size.height, b.size.height)
    }

    /// Cells built by live tables while `f` ran.
    fn built(vcx: &mut VisualTestContext, f: impl FnOnce(&mut VisualTestContext)) -> usize {
        let before = drawn_parts()[1];
        f(vcx);
        drawn_parts()[1] - before
    }

    /// The most cells one drawn frame builds for a [`Long`] grid: the rows
    /// that show (22 px each in 300 px) and two or three more, every column.
    const SHOWN: usize = 19 * 32;

    /// A wheel going on past an end of the log, over more than a rest: the
    /// grid changes between live and still once each way, or not at all, and
    /// nothing moves.
    #[gpui_kit::test]
    fn past_either_end_of_its_log_a_grid_does_not_flash(cx: &mut TestAppContext) {
        for (rows, top, changes) in [(5, true, 0), (5, false, 0), (500, true, 2), (500, false, 2)] {
            let (_, log, mut vcx) = long(cx, &[rows], if top { 0. } else { 600. }, if top { 600. } else { 0. });
            if !top {
                let end = -log.max_offset().y;
                log_to(&mut vcx, &log, end);
            }
            let at = point(px(100.), px(if top { 100. } else { 200. }));
            hover(&mut vcx, at);
            assert!(live(&mut vcx), "pointed at, it is the table");
            let cell = format!("table-cell-{}:2", if top { 0 } else { rows - 1 });
            let (held, offset) = (place(&mut vcx, &cell), log.offset().y);
            let (mut was, mut changed) = (true, 0);
            for step in 0..20 {
                vcx.executor().advance_clock(std::time::Duration::from_millis(20));
                let phase = if step == 0 { TouchPhase::Started } else { TouchPhase::Moved };
                wheel_at(&mut vcx, at, point(px(0.), px(if top { 10. } else { -10. })), phase);
                let now = live(&mut vcx);
                changed += usize::from(now != was);
                was = now;
                assert!(near(place(&mut vcx, &cell), held), "{rows} rows, top {top}, step {step}: the rows stay");
                assert_eq!(log.offset().y, offset);
            }
            rest(&mut vcx);
            changed += usize::from(live(&mut vcx) != was);
            assert!(live(&mut vcx), "rested, it is the table");
            assert_eq!(changed, changes, "{rows} rows, top {top}");
        }
    }

    /// An opened result in the middle of its log: the wheel over it is the
    /// log's, dispatched again once a gesture, and a sideways one still the
    /// columns'. A gesture that began up or down stays the log's.
    #[gpui_kit::test]
    fn a_wheel_over_an_opened_grid_scrolls_the_log(cx: &mut TestAppContext) {
        use crate::grid_view::dispatched_again;
        let (grids, log, mut vcx) = long(cx, &[500], 300., 300.);
        let table = &grids[0];
        log_to(&mut vcx, &log, px(-400.));
        let at = point(px(100.), px(100.));
        hover(&mut vcx, at);
        let again = dispatched_again();
        for step in 1..=4 {
            wheel_at(&mut vcx, at, point(px(0.), px(-60.)), TouchPhase::Moved);
            assert_eq!(log.offset().y, px(-400. - 60. * step as f32));
            assert_eq!(down(table, &vcx), px(0.), "its own rows never scroll");
        }
        assert_eq!(dispatched_again(), again + 1, "once, not for every wheel");
        // A sideways drift in that gesture leaves the columns alone.
        let across = |vcx: &VisualTestContext| table.read_with(vcx, |t, _| t.horizontal_scroll_handle.offset().x);
        wheel_at(&mut vcx, at, point(px(-60.), px(0.)), TouchPhase::Moved);
        assert_eq!(across(&vcx), px(0.));
        // A new gesture, sideways.
        rest(&mut vcx);
        let held = log.offset().y;
        wheel_at(&mut vcx, at, point(px(-60.), px(0.)), TouchPhase::Started);
        assert!(across(&vcx) < px(0.), "the columns scroll");
        assert_eq!(log.offset().y, held, "and not the log");
    }

    /// A grid that is never the still picture (an agent's marked rows, as
    /// with a reader of the accessibility tree) costs what it shows, and
    /// still gives its wheel to the log.
    #[gpui_kit::test]
    fn an_opened_grid_that_stays_live_builds_only_what_shows(cx: &mut TestAppContext) {
        use crate::grid_view::dispatched_again;
        let (grids, log, mut vcx) = long(cx, &[500], 0., 0.);
        let table = &grids[0];
        table.update(&mut vcx, |t, cx| {
            t.delegate_mut().set_marked(&[0]);
            cx.notify();
        });
        vcx.run_until_parked();
        for y in [0., -22., -4000., -10_000.] {
            let cells = built(&mut vcx, |vcx| {
                log.set_offset(point(px(0.), px(y)));
                vcx.update(|window, cx| window.render_frame(cx));
            });
            assert!(cells > 0 && cells <= SHOWN, "at {y}: {cells} cells");
            assert!(live(&mut vcx), "it is never still");
        }
        let at = point(px(100.), px(100.));
        hover(&mut vcx, at);
        let (before, again) = (log.offset().y, dispatched_again());
        wheel_at(&mut vcx, at, point(px(0.), px(-60.)), TouchPhase::Moved);
        assert!(log.offset().y < before, "the log takes it");
        assert_eq!(dispatched_again(), again + 1);
        rest(&mut vcx);
        assert!(live(&mut vcx));
        // The block's box is not short of anything for the part drawn.
        let end = -log.max_offset().y;
        log_to(&mut vcx, &log, end);
        let short = table.read_with(&vcx, |t, _| t.delegate().overflow.get());
        assert!(short < px(22.), "{short:?}");
    }

    /// An opened result at rest under the pointer builds the rows that show,
    /// after a hover, a press and a key too.
    #[gpui_kit::test]
    fn an_opened_grid_under_the_pointer_builds_only_what_shows(cx: &mut TestAppContext) {
        let (grids, log, mut vcx) = long(cx, &[500], 0., 0.);
        let table = &grids[0];
        log_to(&mut vcx, &log, px(-4000.));
        rest(&mut vcx);
        let at = point(px(100.), px(100.));
        hover(&mut vcx, at);
        let frame = |vcx: &mut VisualTestContext| {
            built(vcx, |vcx| {
                vcx.update(|window, cx| window.render_frame(cx));
            })
        };
        let cells = frame(&mut vcx);
        assert!(cells > 0 && cells <= SHOWN, "pointed at: {cells} cells");
        vcx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        vcx.run_until_parked();
        assert!(table.read_with(&vcx, |t, _| t.selected_cell()).is_some());
        let cells = frame(&mut vcx);
        assert!(cells > 0 && cells <= SHOWN, "selected: {cells} cells");
        vcx.simulate_keystrokes("down");
        vcx.run_until_parked();
        let cells = frame(&mut vcx);
        assert!(cells > 0 && cells <= SHOWN, "after a key: {cells} cells");
    }

    /// Rows, row numbers, stripes and the header are where they are in the
    /// still picture, at the top, middle and end of an opened grid.
    #[gpui_kit::test]
    fn an_opened_grid_is_in_the_same_place_live_and_still(cx: &mut TestAppContext) {
        let (_, log, mut vcx) = long(cx, &[500], 0., 0.);
        let end = -log.max_offset().y;
        for y in [px(0.), px(-5007.), end] {
            hover(&mut vcx, point(px(900.), px(600.)));
            log_to(&mut vcx, &log, y);
            rest(&mut vcx);
            let still = painted(&mut vcx);
            assert!(!still.is_empty() && !live(&mut vcx), "at {y:?}, still");
            hover(&mut vcx, point(px(100.), px(100.)));
            assert!(live(&mut vcx));
            for (id, at, _) in &still {
                // Scrolled out of view, the header is where nothing sees it.
                if y != px(0.) && !id.starts_with("table-cell") {
                    continue;
                }
                let there = place(&mut vcx, id);
                assert!(near(there, *at), "at {y:?}, {id}: still {at:?}, live {there:?}");
            }
        }
    }

    /// A click, a right click, the keyboard past the part drawn, a selection
    /// across it: all on the right rows, and no row moves.
    #[gpui_kit::test]
    fn an_opened_grid_s_input_hits_the_right_rows(cx: &mut TestAppContext) {
        let (grids, log, mut vcx) = long(cx, &[500], 0., 0.);
        let table = &grids[0];
        log_to(&mut vcx, &log, px(-4400.));
        rest(&mut vcx);
        hover(&mut vcx, point(px(100.), px(100.)));
        let press = |vcx: &mut VisualTestContext, id: &str, button: MouseButton, held: Modifiers| {
            let at = place(vcx, id).center();
            vcx.simulate_mouse_down(at, button, held);
            vcx.simulate_mouse_up(at, button, held);
            vcx.run_until_parked();
            vcx.update(|window, cx| window.render_frame(cx));
        };
        press(&mut vcx, "table-cell-205:2", MouseButton::Left, Modifiers::default());
        assert_eq!(table.read_with(&vcx, |t, _| t.selected_cell()), Some((205, 2)));
        let held = place(&mut vcx, "table-cell-205:2");
        for _ in 0..30 {
            vcx.simulate_keystrokes("down");
            vcx.run_until_parked();
            vcx.update(|window, cx| window.render_frame(cx));
        }
        assert_eq!(table.read_with(&vcx, |t, _| t.selected_cell()), Some((235, 2)), "past the part drawn");
        assert_eq!(log.offset().y, px(-4400.));
        assert!(near(place(&mut vcx, "table-cell-205:2"), held), "no row moves for the one out of view");
        press(&mut vcx, "table-cell-204:2", MouseButton::Left, Modifiers::default());
        log_to(&mut vcx, &log, px(-4600.));
        rest(&mut vcx);
        press(&mut vcx, "table-cell-214:2", MouseButton::Left, Modifiers::shift());
        assert_eq!(table.read_with(&vcx, |t, _| t.delegate().picked_rows()), (204..=214).collect::<Vec<_>>());
        press(&mut vcx, "table-cell-215:2", MouseButton::Right, Modifiers::default());
        assert_eq!(table.read_with(&vcx, |t, _| t.right_clicked_cell()), Some((215, 2)));
    }

    /// Among several grids, one opened and one with a selection left from an
    /// earlier press, none is live while the log scrolls under the pointer.
    #[gpui_kit::test]
    fn no_grid_of_a_scrolling_log_is_live(cx: &mut TestAppContext) {
        let (grids, log, mut vcx) = long(cx, &[5, 500, 5, 5], 0., 0.);
        grids[0].update(&mut vcx, |t, cx| t.set_selected_cell(1, 2, cx));
        log_to(&mut vcx, &log, px(-400.));
        rest(&mut vcx);
        let at = point(px(100.), px(100.));
        hover(&mut vcx, at);
        for _ in 0..2 {
            wheel_at(&mut vcx, at, point(px(0.), px(-60.)), TouchPhase::Moved);
        }
        let cells = built(&mut vcx, |vcx| {
            for _ in 0..30 {
                vcx.executor().advance_clock(std::time::Duration::from_millis(20));
                wheel_at(vcx, at, point(px(0.), px(-60.)), TouchPhase::Moved);
            }
        });
        assert_eq!(cells, 0);
    }

    /// The pointer stirring by a pixel between two wheels of a gesture wakes
    /// nothing.
    #[gpui_kit::test]
    fn a_pointer_that_stirs_mid_gesture_wakes_no_grid(cx: &mut TestAppContext) {
        let (_, log, mut vcx) = long(cx, &[500], 0., 0.);
        log_to(&mut vcx, &log, px(-400.));
        rest(&mut vcx);
        let at = point(px(100.), px(100.));
        hover(&mut vcx, at);
        wheel_at(&mut vcx, at, point(px(0.), px(-60.)), TouchPhase::Started);
        let cells = built(&mut vcx, |vcx| {
            for step in 0..10 {
                hover(vcx, point(px(100. + (step % 2) as f32), px(100.)));
                wheel_at(vcx, at, point(px(0.), px(-60.)), TouchPhase::Moved);
            }
        });
        assert_eq!(cells, 0);
        rest(&mut vcx);
        assert!(live(&mut vcx));
    }

    /// Row numbers that have outgrown their column are painted whole while
    /// scrolling, as the live cells draw them, in both row heights.
    #[gpui_kit::test]
    fn a_still_grid_never_cuts_a_row_number(cx: &mut TestAppContext) {
        for compact in [true, false] {
            let (grids, log, mut vcx) = long(cx, &[5], 0., 0.);
            grids[0].update(&mut vcx, |t, cx| {
                let grid = t.delegate_mut();
                grid.set_compact(compact);
                // Its column stays as wide as five rows needed.
                let more = (5..5002).flat_map(|r| (0..31).map(move |c| Some(format!("{r}.{c}").into_boxed_str()))).collect();
                grid.append_rows(more, false);
                cx.notify();
            });
            vcx.run_until_parked();
            hover(&mut vcx, point(px(900.), px(600.)));
            let end = -log.max_offset().y;
            log_to(&mut vcx, &log, end);
            rest(&mut vcx);
            let still = painted(&mut vcx);
            let numbers: Vec<_> = still.iter().filter(|p| p.0.starts_with("table-cell:") && p.0.ends_with(":0")).collect();
            assert!(numbers.len() > 5, "rows in view");
            for (id, _, words) in numbers {
                let row: usize = id.split(':').nth(1).and_then(|r| r.parse().ok()).expect("its row");
                assert_eq!(*words, (row + 1).to_string(), "compact {compact}");
            }
        }
    }

    /// A press that finds the grid still does what it does on the live one.
    #[gpui_kit::test]
    fn the_first_press_on_a_still_grid_counts(cx: &mut TestAppContext) {
        let press = |vcx: &mut VisualTestContext, at: gpui_kit::Point<Pixels>, button: MouseButton| {
            vcx.simulate_mouse_down(at, button, Modifiers::default());
            vcx.simulate_mouse_up(at, button, Modifiers::default());
            vcx.run_until_parked();
        };
        let (table, mut vcx) = blocked(cx);
        let still = painted(&mut vcx);
        press(&mut vcx, middle(&still, "table-cell-0:2"), MouseButton::Left);
        assert!(table.read_with(&vcx, |t, _| t.selected_cell().is_some()), "a left press selects the cell");
        assert!(live(&mut vcx), "and a selection keeps it live");

        let (table, mut vcx) = blocked(cx);
        let still = painted(&mut vcx);
        press(&mut vcx, middle(&still, "col-header:3"), MouseButton::Left);
        assert!(table.read_with(&vcx, |t, _| t.delegate().data_col(3).and_then(|c| t.delegate().sort_of(c))).is_some(), "a header press sorts");

        let (_, mut vcx) = blocked(cx);
        let still = painted(&mut vcx);
        press(&mut vcx, middle(&still, "col-header:3"), MouseButton::Right);
        let items = menu_items(&mut vcx);
        assert!(items.iter().any(|i| i == "Sort ascending"), "a right press opens the column menu: {items:?}");
    }
}

/// A temporal column shows its whole value, however late a longer one comes.
mod temporal_widths {
    use gpui_kit::component::table::TableState;
    use gpui_kit::{Context, IntoElement, Modifiers, MouseButton, ParentElement as _, Pixels, Render, Styled as _, Window, point, px};

    use super::*;
    use crate::grid::ResultsGrid;
    use crate::grid_view::CachedGrid;

    const SHORT: &str = "2026-12-27 10:00:00";
    const LONG: &str = "2026-12-27 10:00:00.123456+05:30";

    struct Drawn(Entity<TableState<ResultsGrid>>);

    impl Render for Drawn {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui_kit::div().size_full().child(CachedGrid::tab(&self.0))
        }
    }

    /// `(id, at)` rows, `at` as given.
    fn cells(values: &[&str]) -> Vec<Option<Box<str>>> {
        values.iter().enumerate().flat_map(|(n, at)| [Some(n.to_string().into_boxed_str()), Some((*at).into())]).collect()
    }

    /// A grid drawn in a window of its own; the test sets the app up once.
    fn window(cx: &mut TestAppContext, values: Vec<&'static str>) -> (Entity<TableState<ResultsGrid>>, VisualTestContext) {
        let (handle, host) = cx
            .update(|cx| {
                gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                    let columns = vec![jnana_db::Column::new("id", "int4"), jnana_db::Column::new("at", "timestamptz")];
                    let grid = ResultsGrid::new(jnana_db::ResultSet { columns, cells: cells(&values), truncated: false }, window, cx);
                    let table = cx.new(|cx| TableState::new(grid, window, cx).row_header(false));
                    cx.new(|_| Drawn(table))
                })
            })
            .expect("open the test window");
        let vcx = VisualTestContext::from_window(handle, cx);
        vcx.run_until_parked();
        let table = host.read_with(&vcx, |h, _| h.0.clone());
        (table, vcx)
    }

    /// Table columns 1 (id) and 2 (at), as drawn.
    fn widths(table: &Entity<TableState<ResultsGrid>>, vcx: &mut VisualTestContext) -> (Pixels, Pixels) {
        vcx.run_until_parked();
        vcx.update(|window, cx| window.render_frame(cx));
        table.read_with(vcx, |t, _| (t.col_width(1).expect("id"), t.col_width(2).expect("at")))
    }

    /// The width a grid holding `LONG` from the start gives the column.
    fn whole(cx: &mut TestAppContext) -> Pixels {
        let (table, mut vcx) = window(cx, vec![LONG]);
        widths(&table, &mut vcx).1
    }

    #[gpui_kit::test]
    fn a_longer_value_past_the_sample_is_measured(cx: &mut TestAppContext) {
        setup(cx);
        let mut values = vec![SHORT; 200];
        values.push(LONG);
        let want = whole(cx);
        let (table, mut vcx) = window(cx, values);
        assert_eq!(widths(&table, &mut vcx).1, want);
    }

    #[gpui_kit::test]
    fn a_second_chunk_and_a_next_page_widen_the_column_alone(cx: &mut TestAppContext) {
        setup(cx);
        let want = whole(cx);
        let (table, mut vcx) = window(cx, vec![SHORT]);
        let (id, at) = widths(&table, &mut vcx);
        assert!(at < want);
        table.update(&mut vcx, |t, cx| ResultsGrid::add_arrived(t, cells(&[LONG]), cx));
        assert_eq!(widths(&table, &mut vcx), (id, want));

        let (table, mut vcx) = window(cx, vec![SHORT]);
        table.update(&mut vcx, |t, cx| {
            t.delegate_mut().replace_rows(cells(&[SHORT, LONG]), false);
            cx.notify();
        });
        assert_eq!(widths(&table, &mut vcx), (id, want), "a next page");
        // It never narrows again.
        table.update(&mut vcx, |t, cx| {
            t.delegate_mut().replace_rows(cells(&[SHORT]), false);
            cx.notify();
        });
        assert_eq!(widths(&table, &mut vcx).1, want);
    }

    /// A large result is sorted off the window's thread: the rows follow, and
    /// the chosen row goes with its data.
    #[gpui_kit::test]
    fn a_large_result_sorts_in_the_background(cx: &mut TestAppContext) {
        setup(cx);
        let last = crate::grid::BACKGROUND_ROWS;
        let (table, mut vcx) = window(cx, vec![SHORT; last + 1]);
        table.update(&mut vcx, |t, cx| {
            t.set_selected_row(0, cx);
            t.delegate_mut().choose_sort(0, gpui_kit::component::table::ColumnSort::Descending, cx);
            assert_eq!(t.delegate().value(0, 0), Some("0"), "not on the window's thread");
        });
        vcx.run_until_parked();
        table.read_with(&vcx, |t, _| {
            assert_eq!(t.delegate().value(0, 0), Some(last.to_string().as_str()));
            assert_eq!(t.selected_row(), Some(last), "the same row");
        });
    }

    #[gpui_kit::test]
    fn a_column_the_user_dragged_narrower_stays(cx: &mut TestAppContext) {
        setup(cx);
        let (table, mut vcx) = window(cx, vec![SHORT]);
        let (_, at) = widths(&table, &mut vcx);
        // The handle stands at the header's right edge.
        let header = vcx.update(|window, _| window.find(("sort-header", 1usize)).bounds());
        let from = point(header.right() + px(4.), header.center().y);
        let to = point(from.x - px(40.), from.y);
        vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(point(from.x - px(10.), from.y), MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        let dragged = widths(&table, &mut vcx).1;
        assert!(dragged < at, "the drag took: {dragged:?} from {at:?}");
        table.update(&mut vcx, |t, cx| ResultsGrid::add_arrived(t, cells(&[LONG]), cx));
        assert_eq!(widths(&table, &mut vcx).1, dragged);
    }
}
