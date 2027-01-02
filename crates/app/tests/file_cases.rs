//! Rows of docs/CASES.md, table B (what a file holds and what its tab does),
//! on real files with the watcher running; each test is named after its row.
//!
//! Not here: the bar, saving and agents' refusals (`close_connection.rs`,
//! `panels.rs` and the query crate's own tests).

use std::path::PathBuf;
use std::time::Duration;

use crate::common::*;
use gpui_kit::{Entity, TestAppContext};
#[allow(unused_imports)]
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use jnana_db::{ConnectionProfile, Engine};
use jnana_query::QueryTab;
use uuid::Uuid;

const BOM: &str = "\u{feff}";

/// A script open in a tab, followed on disk.
struct Case {
    ui: Ui,
    tab: Entity<QueryTab>,
    path: PathBuf,
}

impl Case {
    fn open(cx: &mut TestAppContext, holds: &[u8]) -> Self {
        let ui = boot(cx);
        let id = profile().id;
        ui.settle_connection(cx);
        let dir = config_dir().join(format!("cases-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("case.sql");
        std::fs::write(&path, holds).unwrap();
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_script(id, &path, window, cx)));
        let tab = ui.front(cx);
        Self { ui, tab, path }
    }

    fn sql(&self, cx: &mut TestAppContext) -> String {
        self.tab.read_with(cx, |t, cx| t.sql(cx))
    }

    fn file(&self) -> String {
        std::fs::read_to_string(&self.path).unwrap_or_default()
    }

    /// Another program writes `text`.
    fn write(&self, text: &str) {
        std::fs::write(&self.path, text).unwrap();
    }

    fn gone(&self, cx: &mut TestAppContext) -> bool {
        self.tab.read_with(cx, |t, _| t.file_gone())
    }

    fn asks(&self, cx: &mut TestAppContext) -> Option<String> {
        self.tab.read_with(cx, |t, _| t.disk_version().map(str::to_string))
    }

    fn saved(&self, cx: &mut TestAppContext) -> bool {
        self.tab.read_with(cx, |t, cx| !t.is_unsaved(cx))
    }

    /// Waits, in the test's time and the watcher's own, until `done`.
    fn until(&self, cx: &mut TestAppContext, what: &str, done: impl Fn(&Self, &mut TestAppContext) -> bool) {
        for _ in 0..600 {
            cx.run_until_parked();
            if done(self, cx) {
                return;
            }
            cx.executor().advance_clock(Duration::from_millis(50));
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("never: {what}; the tab holds {:?}, the file {:?}", self.sql(cx), self.file());
    }

    /// Long enough for a report, and a save, that must change nothing.
    fn a_while(&self, cx: &mut TestAppContext) {
        for _ in 0..60 {
            cx.run_until_parked();
            cx.executor().advance_clock(Duration::from_millis(50));
            std::thread::sleep(Duration::from_millis(10));
        }
        cx.run_until_parked();
    }

    /// Types at the cursor and waits until the file has it.
    fn type_and_save(&self, cx: &mut TestAppContext, text: &str) -> String {
        self.ui.type_text(cx, text);
        self.until(cx, "typing saved", |c, cx| c.file().trim_start_matches(BOM) == c.sql(cx) && c.saved(cx));
        self.sql(cx)
    }

    /// Another program writes `text`; the tab takes it without asking.
    fn takes(&self, cx: &mut TestAppContext, text: &str) {
        self.write(text);
        self.until(cx, "taken quietly", |c, cx| c.sql(cx) == text.trim_start_matches(BOM));
        assert_eq!(self.asks(cx), None);
        assert!(self.saved(cx));
    }

    fn delete(&self, cx: &mut TestAppContext) {
        std::fs::remove_file(&self.path).unwrap();
        self.until(cx, "called gone", |c, cx| c.gone(cx));
    }

    /// Undo brings `typed` back, and it is saved as the user's own edit.
    fn undo_brings_back(&self, cx: &mut TestAppContext, typed: &str) {
        self.ui.press(cx, "secondary-z");
        assert_eq!(self.sql(cx), typed, "one Undo");
        self.until(cx, "the undone text saved", |c, cx| c.file().trim_start_matches(BOM) == typed && c.saved(cx));
        assert_eq!(self.asks(cx), None);
    }
}

#[gpui_kit::test]
fn f02_a_branch_away_and_back_is_taken_both_times(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    case.takes(cx, "SELECT 2;");
    case.takes(cx, "SELECT 1;");
}

#[gpui_kit::test]
fn f03_a_file_made_anew_at_once_is_never_called_gone(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    std::fs::remove_file(&case.path).unwrap();
    case.takes(cx, "SELECT 2;");
    assert!(!case.gone(cx));
}

#[gpui_kit::test]
fn f05_back_from_gone_with_the_same_text_is_saved(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    case.delete(cx);
    case.write("SELECT 1;");
    case.until(cx, "back", |c, cx| !c.gone(cx));
    assert_eq!(case.asks(cx), None);
    assert!(case.saved(cx));
}

#[gpui_kit::test]
fn f06_back_from_gone_with_another_text_is_taken(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    case.delete(cx);
    case.takes(cx, "SELECT 2;");
    // And with one the tab held before.
    case.delete(cx);
    case.takes(cx, "SELECT 1;");
}

#[gpui_kit::test]
fn f11_another_program_writing_the_tabs_own_text_leaves_it_saved(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    case.ui.type_text(cx, "-- mine\n");
    let typed = case.sql(cx);
    case.write(&typed);
    case.a_while(cx);
    assert_eq!(case.asks(cx), None);
    assert!(case.saved(cx));
    assert_eq!((case.sql(cx), case.file()), (typed.clone(), typed));
}

#[gpui_kit::test]
fn f12_typing_on_over_a_gone_file_writes_it_again(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    case.delete(cx);
    case.ui.type_text(cx, "-- more\n");
    assert!(!case.saved(cx), "not Saved before it is written");
    case.until(cx, "written again", |c, cx| c.file() == c.sql(cx) && !c.gone(cx) && c.saved(cx));
}

#[gpui_kit::test]
fn f17_a_restore_of_an_earlier_text_is_taken_and_undo_has_the_typed_one(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    let typed = case.type_and_save(cx, "-- mine\n");
    case.takes(cx, "SELECT 1;");
    case.undo_brings_back(cx, &typed);
    // The same after the file was gone in between.
    case.delete(cx);
    case.takes(cx, "SELECT 1;");
    case.undo_brings_back(cx, &typed);
}

/// The earlier text put back after the tab's write reached the file and
/// before the tab was told: no report of it is needed to take it.
#[gpui_kit::test]
fn f17_an_earlier_text_put_back_as_the_write_lands_is_taken(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    case.ui.type_text(cx, "-- mine\n");
    let typed = case.sql(cx);
    cx.executor().advance_clock(jnana_scripts::Autosaver::DELAY);
    while case.file() != typed {
        assert!(cx.executor().tick(), "the text is written");
    }
    assert!(!case.saved(cx), "the tab hasn't been told yet");
    case.write("SELECT 1;");
    // No time passes, so the watcher's report, were there one, is not in yet.
    cx.run_until_parked();
    assert_eq!(case.sql(cx), "SELECT 1;");
    assert_eq!(case.asks(cx), None);
    assert!(case.saved(cx));
}

#[gpui_kit::test]
fn f18_a_text_never_held_is_taken_and_undo_has_the_typed_one(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    let typed = case.type_and_save(cx, "-- mine\n");
    case.takes(cx, "SELECT 9;");
    case.undo_brings_back(cx, &typed);
    // The next outside change is taken as any.
    case.takes(cx, "SELECT 10;");
}

#[gpui_kit::test]
fn f56_two_switches_in_a_row_take_two_undos(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    let typed = case.type_and_save(cx, "-- mine\n");
    case.takes(cx, "SELECT 2;");
    case.takes(cx, "SELECT 3;");
    case.ui.press(cx, "secondary-z");
    assert_eq!(case.sql(cx), "SELECT 2;");
    case.undo_brings_back(cx, &typed);
}

#[gpui_kit::test]
fn f19_stash_and_pop_switch_the_tab_without_asking(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    let typed = case.type_and_save(cx, "-- mine\n");
    case.takes(cx, "SELECT 1;");
    case.takes(cx, &typed);
}

/// The case's file open in a second tab too, under another connection; that
/// tab (in front) and the connection to delete afterwards.
fn twin(case: &Case, cx: &mut TestAppContext) -> (Entity<QueryTab>, Uuid) {
    let second = Uuid::new_v4();
    cx.update(|cx| {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.id = second;
        p.name = "second".into();
        p.database = "shop_two".into();
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    case.ui.act(cx, |window, cx| case.ui.workspace.update(cx, |ws, cx| ws.open_script(second, &case.path, window, cx)));
    let tab = case.ui.front(cx);
    assert_ne!(tab, case.tab);
    (tab, second)
}

fn delete_connection(id: Uuid, cx: &mut TestAppContext) {
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.delete(id, cx)));
}

#[gpui_kit::test]
fn f52_another_programs_write_reaches_both_tabs_of_a_file(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    let (other, second) = twin(&case, cx);
    // Away, back, and back again to a text a tab here wrote.
    case.ui.type_text(cx, "-- mine\n");
    let typed = other.read_with(cx, |t, cx| t.sql(cx));
    case.until(cx, "saved and shown in both", |c, cx| c.file() == typed && c.sql(cx) == typed);
    for text in ["SELECT 2;", typed.as_str(), "SELECT 1;"] {
        case.write(text);
        case.until(cx, "both take it", |c, cx| c.sql(cx) == text && other.read_with(cx, |t, cx| t.sql(cx)) == text);
        assert_eq!(case.asks(cx), None);
        assert!(other.read_with(cx, |t, cx| t.disk_version().is_none() && !t.is_unsaved(cx)));
    }
    // Neither writes it over again.
    case.a_while(cx);
    assert_eq!(case.file(), "SELECT 1;");
    delete_connection(second, cx);
}

#[gpui_kit::test]
fn f52_a_tab_with_unsaved_text_asks_while_its_twin_takes_the_write(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    let (other, second) = twin(&case, cx);
    // Typed in the tab in front, not yet written.
    case.ui.type_text(cx, "-- mine\n");
    let typed = other.read_with(cx, |t, cx| t.sql(cx));
    case.write("SELECT 2;");
    case.until(cx, "one takes, one asks", |c, cx| {
        c.sql(cx) == "SELECT 2;" && other.read_with(cx, |t, _| t.disk_version() == Some("SELECT 2;"))
    });
    case.a_while(cx);
    assert_eq!(other.read_with(cx, |t, cx| t.sql(cx)), typed);
    assert_eq!(case.file(), "SELECT 2;");
    delete_connection(second, cx);
}

/// Keys 300 ms apart in the tab in front: no pause the autosave sees.
fn type_without_a_pause(case: &Case, cx: &mut TestAppContext, keys: usize) {
    for _ in 0..keys {
        case.ui.type_text(cx, "x");
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn f57_a_second_tab_takes_the_text_at_the_pause(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    let (typing, second) = twin(&case, cx);
    type_without_a_pause(&case, cx, 14);
    assert!(case.file().contains("xxxxxxxx"), "the file has it on the way");
    assert_eq!(case.sql(cx), "SELECT 1;", "the other tab waits for the pause");
    let typed = typing.read_with(cx, |t, cx| t.sql(cx));
    case.until(cx, "taken at the pause", |c, cx| c.sql(cx) == typed);
    assert_eq!(case.asks(cx), None);
    assert!(typing.read_with(cx, |t, _| t.disk_version().is_none()), "the typing tab is never asked");
    delete_connection(second, cx);
}

#[gpui_kit::test]
fn f58_one_undo_in_the_second_tab_takes_all_of_the_typing_back(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    let (typing, second) = twin(&case, cx);
    type_without_a_pause(&case, cx, 34);
    let typed = typing.read_with(cx, |t, cx| t.sql(cx));
    case.until(cx, "taken at the pause", |c, cx| c.sql(cx) == typed);
    // Opening it again brings its tab to the front.
    let id = profile().id;
    case.ui.act(cx, |window, cx| case.ui.workspace.update(cx, |ws, cx| ws.open_script(id, &case.path, window, cx)));
    assert_eq!(case.ui.front(cx), case.tab);
    case.ui.press(cx, "secondary-z");
    assert_eq!(case.sql(cx), "SELECT 1;", "one Undo");
    delete_connection(second, cx);
}

/// A tab with typed text over a file another program wrote: the bar asks.
fn a_bar_up(case: &Case, cx: &mut TestAppContext) -> String {
    case.ui.type_text(cx, "-- newer\n");
    let typed = case.sql(cx);
    case.write("SELECT 2;");
    case.until(cx, "asks", |c, cx| c.asks(cx).is_some());
    typed
}

#[gpui_kit::test]
fn f26_the_bar_is_about_the_newest_text(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    let typed = a_bar_up(&case, cx);
    case.write("SELECT 3;");
    case.until(cx, "the newest", |c, cx| c.asks(cx).as_deref() == Some("SELECT 3;"));
    assert_eq!((case.sql(cx), case.file()), (typed, "SELECT 3;".to_string()));
}

#[gpui_kit::test]
fn f27_the_file_back_at_the_last_save_is_never_offered_stale(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"SELECT 1;");
    let last_saved = case.type_and_save(cx, "-- mine\n");
    let typed = a_bar_up(&case, cx);
    case.write(&last_saved);
    case.a_while(cx);
    assert_eq!(case.sql(cx), typed, "the newer typing stays until the user answers");
    assert_eq!(case.file(), last_saved);
    case.ui.click(cx, "disk-reload");
    case.until(cx, "what is there", |c, cx| c.sql(cx) == last_saved);
}

#[gpui_kit::test]
fn f32_a_badly_read_file_made_utf8_is_taken_and_undo_asks(cx: &mut TestAppContext) {
    let case = Case::open(cx, b"select 'M\xfcller';\n");
    let unread = case.sql(cx);
    case.write("select 'Müller';\n");
    case.until(cx, "taken", |c, cx| c.sql(cx) == "select 'Müller';\n");
    assert_eq!(case.asks(cx), None);
    assert!(case.tab.read_with(cx, |t, cx| !t.not_utf8() && !t.unreadable(&t.sql(cx))));
    // The text is a good one: the sign typed there is the user's own.
    assert!(case.tab.read_with(cx, |t, _| !t.unreadable("select '\u{FFFD}'")));
    // Undo brings the unread letters back: they are not written unasked.
    case.ui.press(cx, "secondary-z");
    assert_eq!(case.sql(cx), unread);
    case.a_while(cx);
    assert_eq!(case.file(), "select 'Müller';\n");
    assert!(case.asks(cx).is_some());
}

#[gpui_kit::test]
fn f35_a_byte_order_mark_stays_through_a_quiet_reload_and_its_undo(cx: &mut TestAppContext) {
    let case = Case::open(cx, format!("{BOM}SELECT 1;").as_bytes());
    let typed = case.type_and_save(cx, "-- mine\n");
    case.takes(cx, &format!("{BOM}SELECT 2;"));
    case.undo_brings_back(cx, &typed);
    assert_eq!(case.file(), format!("{BOM}{typed}"));
}
