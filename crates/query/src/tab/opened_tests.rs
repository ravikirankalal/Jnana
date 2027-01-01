//! Headless tests of Activity's results and the tabs opened from them (board
//! `activity-open`), through the tab on screen.
//!
//! Not here: the rest of Activity and the result tabs (`ui_tests`), the block
//! and the row of tabs themselves (`jnana_ui::system`), the Terminal's
//! "Show all" (its own tests).

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, Entity, Role, SharedString, TestAppContext, VisualTestContext};
use jnana_db::Engine;

use super::QueryTab;
use super::log::Key;
use super::results_ui::CopyScope;
use super::test_support::{affected, rows};
use super::ui_tests::setup;

fn file_tab(cx: &mut TestAppContext) -> (Entity<QueryTab>, VisualTestContext) {
    setup(cx);
    // Activity's ↵ is bound there.
    cx.update(jnana_terminal::init);
    let (handle, tab) = cx
        .update(|cx| gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| QueryTab::new(None, "SELECT 1;".into(), false, window, cx))))
        .expect("open the test window");
    let vcx = VisualTestContext::from_window(handle, cx);
    vcx.run_until_parked();
    (tab, vcx)
}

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

/// The statement `sql` in the tab's log, as a run of its would put it.
fn logged(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext, sql: &str) -> u64 {
    let tag = tab.read_with(vcx, |t, _| t.activity_tag());
    let seq = vcx.update(|_, cx| {
        let log = jnana_connections::StatementLog::try_global(cx).expect("the statement log");
        log.read(cx).activity().push(jnana_db::ActivityEntry { sql: sql.into(), tab: Some(tag), ..Default::default() })
    });
    tab.update(vcx, |t, cx| {
        t.sync_log(cx);
        cx.notify();
    });
    settle(tab, vcx);
    seq
}

/// A finished run of `sql` returning `n` numbered rows, and its log entry.
fn ran(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext, sql: &str, n: usize) -> u64 {
    let ids: Vec<String> = (0..n).map(|i| format!("{i}")).collect();
    let cells: Vec<[Option<&str>; 1]> = ids.iter().map(|i| [Some(i.as_str())]).collect();
    let refs: Vec<&[Option<&str>]> = cells.iter().map(|c| c.as_slice()).collect();
    let events = rows(0, sql, &[("id", "int4")], &refs, false);
    tab.update_in(vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, events, window, cx));
    vcx.run_until_parked();
    logged(tab, vcx, sql)
}

fn show_activity(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) {
    tab.update_in(vcx, |t, window, cx| t.show_activity(window, cx));
    settle(tab, vcx);
}

fn there(vcx: &mut VisualTestContext, id: impl Into<SharedString>) -> bool {
    let id: SharedString = id.into();
    vcx.update(|window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some()
    })
}

fn click(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext, id: impl Into<SharedString>) {
    let id: SharedString = id.into();
    vcx.update(|window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    });
    settle(tab, vcx);
}

fn says(vcx: &mut VisualTestContext, words: &str) -> bool {
    vcx.update(|window, cx| {
        window.render_frame(cx);
        window.find_all_by_role(Role::Label).iter().any(|e| e.value() == Some(words) || e.label() == Some(words))
    })
}

/// Name, rows kept, of how many, and whether on screen, of each opened tab.
fn opened(tab: &Entity<QueryTab>, vcx: &VisualTestContext) -> Vec<(String, usize, usize, bool)> {
    tab.read_with(vcx, |t, _| t.opened_summary().into_iter().map(|(name, _, kept, total, front)| (name, kept, total, front)).collect())
}

/// Whether what is on screen is the latest run's own grid.
fn latest_in_front(tab: &Entity<QueryTab>, vcx: &VisualTestContext) -> bool {
    tab.read_with(vcx, |t, _| !t.activity_front() && t.front_results() == t.shown_results())
}

#[gpui_kit::test]
fn a_result_in_activity_is_five_rows_its_count_and_open_which_chooses_the_runs_tab(cx: &mut TestAppContext) {
    let (tab, mut vcx) = file_tab(cx);
    let seq = ran(&tab, &mut vcx, "SELECT id FROM a;", 8);
    show_activity(&tab, &mut vcx);
    assert!(there(&mut vcx, format!("log-{seq}-raw")) && there(&mut vcx, format!("log-{seq}-open")));
    assert!(says(&mut vcx, "8 rows"));
    let printed = vcx.update(|window, _| window.find(SharedString::from(format!("log-{seq}-raw"))).label().map(str::to_string).unwrap_or_default());
    assert_eq!(printed.lines().count(), 7, "the headings, their rule and five rows: {printed}");
    assert!(printed.lines().next().is_some_and(|l| l.trim() == "id"), "{printed}");
    assert!(!printed.contains("rows)"), "no count line of the client's: {printed}");
    for gone in ["grid", "show-all", "bar", "view-less"] {
        assert!(!there(&mut vcx, format!("log-{seq}-{gone}")), "no {gone}");
    }
    click(&tab, &mut vcx, format!("log-{seq}-open"));
    assert!(latest_in_front(&tab, &vcx));
    assert!(opened(&tab, &vcx).is_empty(), "its tab is there already");
}

#[gpui_kit::test]
fn open_on_an_older_result_adds_one_tab_that_stays_through_later_runs_until_closed(cx: &mut TestAppContext) {
    let (tab, mut vcx) = file_tab(cx);
    let first = ran(&tab, &mut vcx, "SELECT id FROM a;", 8);
    ran(&tab, &mut vcx, "SELECT id FROM b;", 3);
    show_activity(&tab, &mut vcx);
    click(&tab, &mut vcx, format!("log-{first}-open"));
    assert_eq!(opened(&tab, &vcx), [("Statement 1".to_string(), 8, 8, true)]);
    assert!(there(&mut vcx, "opened-grid") && says(&mut vcx, "8 rows"));
    let from = tab.read_with(&vcx, |t, _| t.opened_summary()[0].1.clone());
    assert_eq!(from.len(), 5, "a clock time: {from}");
    // Copy takes the rows on screen, not the latest run's.
    tab.update_in(&mut vcx, |t, window, cx| t.copy_results(None, CopyScope::Remembered, window, cx));
    let copied = vcx.read_from_clipboard().and_then(|c| c.text()).expect("copied");
    assert!(copied.contains('7'), "{copied}");
    // An agent reads the latest run's result, whatever is on screen.
    tab.read_with(&vcx, |t, cx| assert_eq!(t.shown_results().expect("the latest").read(cx).delegate().row_count(), 3));

    show_activity(&tab, &mut vcx);
    click(&tab, &mut vcx, format!("log-{first}-open"));
    assert_eq!(opened(&tab, &vcx).len(), 1, "the same tab again");

    // Your run comes forward as it does from any result tab.
    ran(&tab, &mut vcx, "SELECT id FROM c;", 2);
    assert_eq!(opened(&tab, &vcx), [("Statement 1".to_string(), 8, 8, false)], "it stays through a later run");
    assert!(latest_in_front(&tab, &vcx));
    tab.read_with(&vcx, |t, cx| assert_eq!(t.shown_results().expect("the latest").read(cx).delegate().row_count(), 2));

    // One tab for the latest run, then the opened one: closing the chosen
    // one chooses its neighbour.
    tab.update_in(&mut vcx, |t, window, cx| t.select_result_tab(2, window, cx));
    settle(&tab, &mut vcx);
    click(&tab, &mut vcx, "output-kind-close-1");
    assert!(opened(&tab, &vcx).is_empty());
    assert!(latest_in_front(&tab, &vcx));
}

#[gpui_kit::test]
fn a_statement_without_rows_has_no_open(cx: &mut TestAppContext) {
    let (tab, mut vcx) = file_tab(cx);
    let none = ran(&tab, &mut vcx, "SELECT id FROM a WHERE false;", 0);
    tab.update_in(&mut vcx, |t, window, cx| t.replay_run(Engine::Postgres, 1, affected(0, "UPDATE a SET x = 1;", 9), window, cx));
    let update = logged(&tab, &mut vcx, "UPDATE a SET x = 1;");
    let commit = logged(&tab, &mut vcx, "COMMIT;");
    show_activity(&tab, &mut vcx);
    for seq in [none, update, commit] {
        assert!(!there(&mut vcx, format!("log-{seq}-open")), "{seq}");
    }
    assert!(says(&mut vcx, "0 rows"));
}

#[gpui_kit::test]
fn enter_opens_the_chosen_blocks_result(cx: &mut TestAppContext) {
    let (tab, mut vcx) = file_tab(cx);
    let first = ran(&tab, &mut vcx, "SELECT id FROM a;", 8);
    ran(&tab, &mut vcx, "SELECT id FROM b;", 3);
    let commit = logged(&tab, &mut vcx, "COMMIT;");
    show_activity(&tab, &mut vcx);
    let choose = |vcx: &mut VisualTestContext, seq: u64| {
        tab.update(vcx, |t, cx| {
            t.log.selected = Some(Key::Entry(seq));
            cx.notify();
        });
        settle(&tab, vcx);
    };
    choose(&mut vcx, commit);
    vcx.simulate_keystrokes("enter");
    settle(&tab, &mut vcx);
    assert!(tab.read_with(&vcx, |t, _| t.activity_front()), "a block without Open opens its menu");
    vcx.simulate_keystrokes("escape");
    settle(&tab, &mut vcx);
    show_activity(&tab, &mut vcx);
    choose(&mut vcx, first);
    vcx.simulate_keystrokes("enter");
    settle(&tab, &mut vcx);
    assert_eq!(opened(&tab, &vcx), [("Statement 1".to_string(), 8, 8, true)]);
}

#[gpui_kit::test]
fn a_result_kept_in_part_says_so_and_offers_to_run_a_read_again(cx: &mut TestAppContext) {
    let (tab, mut vcx) = file_tab(cx);
    let read = ran(&tab, &mut vcx, "SELECT id FROM a;", 600);
    let write = ran(&tab, &mut vcx, "DELETE FROM a RETURNING id;", 600);
    ran(&tab, &mut vcx, "SELECT id FROM b;", 3);
    show_activity(&tab, &mut vcx);
    click(&tab, &mut vcx, format!("log-{write}-open"));
    assert!(says(&mut vcx, "500 of 600 rows kept"));
    assert!(!there(&mut vcx, "run-opened-again"), "a write is never run again from its rows");

    show_activity(&tab, &mut vcx);
    click(&tab, &mut vcx, format!("log-{read}-open"));
    assert!(says(&mut vcx, "500 of 600 rows kept"));
    // No connection here: it says why nothing ran.
    click(&tab, &mut vcx, "run-opened-again");
    assert!(tab.read_with(&vcx, |t, _| t.messages().iter().any(|m| m.title == "Not connected")));
}
