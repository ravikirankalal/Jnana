//! Headless tests of what a table tab's grid does with an applied Review: the
//! saved rows stay, show the server's values and can be edited again, and the
//! table query is not run.
//!
//! Not here: Tab in a cell (`cell_tab_tests`), the statements and the read of
//! the saved rows (`jnana_db`).

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use jnana_db::{AppliedEdits, Column, Engine, SavedRow};

use super::test_support::rows;
use super::ui_tests::setup;
use super::{QueryTab, TableTarget};
use crate::table_query::ResultsControls;

const SQL: &str = "SELECT * FROM public.users LIMIT 1000;";
const COLUMNS: &[(&str, &str)] = &[("id", "int4"), ("name", "text"), ("note", "text")];

/// A table tab on public.users showing three rows in edit mode, `id` the key.
/// Every run is answered with the same three rows.
fn editing(cx: &mut TestAppContext) -> (Entity<QueryTab>, Entity<ResultsControls>, VisualTestContext) {
    setup(cx);
    let profile = jnana_db::ConnectionProfile::new(Engine::Postgres);
    let id = profile.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    let (handle, tab) = cx
        .update(|cx| {
            gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                cx.new(|cx| {
                    let mut tab = QueryTab::new_table(id, TableTarget::new("public", "users"), window, cx);
                    tab.simulate(std::rc::Rc::new(|script: &str, _, _| {
                        let data: &[&[Option<&str>]] =
                            &[&[Some("1"), Some("a"), Some("x")], &[Some("2"), Some("b"), Some("x")], &[Some("3"), Some("c"), Some("x")]];
                        Some(jnana_db::Gated::Ran(rows(0, script, COLUMNS, data, false)))
                    }));
                    tab
                })
            })
        })
        .expect("open the test window");
    let mut vcx = VisualTestContext::from_window(handle, cx);
    vcx.run_until_parked();
    let controls = tab.read_with(&vcx, |t, _| t.results_controls().clone());
    controls.update_in(&mut vcx, |c, window, cx| c.edit_for_test(vec!["id".into()], window, cx));
    vcx.run_until_parked();
    (tab, controls, vcx)
}

fn shown(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext) -> Vec<String> {
    let grid = controls.read_with(vcx, |c, cx| c.agent_rows(20, cx)).expect("rows");
    grid.rows.iter().map(|r| r.iter().map(|v| v.clone().unwrap_or_else(|| "NULL".into())).collect::<Vec<_>>().join(",")).collect()
}

fn edit(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext, row: usize, column: &str, value: &str) -> Result<usize, String> {
    let edits = crate::AgentEdits { cells: vec![(crate::RowRef::Shown(row), column.into(), Some(value.into()))], ..Default::default() };
    controls.update_in(vcx, |c, window, cx| c.agent_edit(edits, "Claude Code", window, cx)).map(|done| done.pending).map_err(|r| r.message)
}

fn saved(change: usize, id: &str, name: &str, note: &str) -> SavedRow {
    let cells = [id, name, note].into_iter().map(|v| Some(Box::from(v))).collect();
    SavedRow { change, key: Some(vec![Some(id.into())]), cells: Some(cells) }
}

/// What the server answers: the changes are committed and `rows` read back.
fn apply(controls: &Entity<ResultsControls>, vcx: &mut VisualTestContext, rows: Vec<SavedRow>, unread: Option<&str>) {
    let applied = AppliedEdits {
        statements: rows.len(),
        saved: rows,
        columns: if unread.is_none() { COLUMNS.iter().map(|(n, _)| n.to_string()).collect() } else { Vec::new() },
        unread: unread.map(str::to_string),
    };
    controls.update(vcx, |c, cx| c.finish_apply_for_test(applied, cx));
    vcx.run_until_parked();
}

fn line_says(vcx: &mut VisualTestContext, words: &str) -> bool {
    vcx.update(|window, cx| {
        window.render_frame(cx);
        window
            .within("paging")
            .elements()
            .iter()
            .any(|e| e.label().is_some_and(|l| l.contains(words)) || e.value().is_some_and(|v| v.contains(words)))
    })
}

fn runs(tab: &Entity<QueryTab>, vcx: &mut VisualTestContext) -> usize {
    tab.read_with(vcx, |t, _| t.run_requests().len())
}

#[gpui_kit::test]
fn an_updated_row_stays_where_it_is_with_the_servers_values(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = editing(cx);
    let before = runs(&tab, &mut vcx);
    edit(&controls, &mut vcx, 1, "name", "typed").expect("edit");
    apply(&controls, &mut vcx, vec![saved(0, "2", "TYPED BY THE SERVER", "x")], None);
    assert_eq!(shown(&controls, &mut vcx), ["1,a,x", "2,TYPED BY THE SERVER,x", "3,c,x"]);
    assert_eq!(runs(&tab, &mut vcx), before, "the table query is not run again");
    assert!(!tab.read_with(&vcx, |t, cx| t.table_run_pending(cx)), "no dot for a save");
    assert!(controls.read_with(&vcx, |c, _| c.is_editing()), "still in edit mode");

    // The server's value is what the next edit replaces.
    edit(&controls, &mut vcx, 1, "name", "again").expect("edit again");
    let changes = controls.read_with(&vcx, |c, cx| c.agent_pending_changes(cx));
    assert_eq!(changes.first().and_then(|c| c.old.as_deref()), Some("TYPED BY THE SERVER"));
}

#[gpui_kit::test]
fn a_deleted_row_leaves_and_a_new_one_stays_as_an_ordinary_row(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = editing(cx);
    let before = runs(&tab, &mut vcx);
    controls.update(&mut vcx, |c, cx| {
        c.delete_first_row_for_test(cx);
        c.insert_row_for_test(vec![(1, "new")], cx);
    });
    apply(&controls, &mut vcx, vec![saved(1, "4", "new", "default")], None);
    assert_eq!(shown(&controls, &mut vcx), ["2,b,x", "3,c,x", "4,new,default"]);
    assert_eq!(runs(&tab, &mut vcx), before);
    edit(&controls, &mut vcx, 2, "name", "renamed").expect("its key is known, so it can be edited");
    let changes = controls.read_with(&vcx, |c, cx| c.agent_pending_changes(cx));
    assert_eq!(changes.first().and_then(|c| c.old.as_deref()), Some("new"));
}

#[gpui_kit::test]
fn a_failed_read_keeps_the_typed_values_and_says_so(cx: &mut TestAppContext) {
    let (_tab, controls, mut vcx) = editing(cx);
    edit(&controls, &mut vcx, 0, "name", "typed").expect("edit");
    let unread = SavedRow { change: 0, key: Some(vec![Some("1".into())]), cells: None };
    apply(&controls, &mut vcx, vec![unread], Some("permission denied"));
    assert_eq!(shown(&controls, &mut vcx)[0], "1,typed,x");
    assert!(line_says(&mut vcx, "not read back"));
    assert!(line_says(&mut vcx, "permission denied"));
}

/// Oracle's identity: the row stays, and can't be edited under a key nobody knows.
#[gpui_kit::test]
fn a_new_row_with_an_unsaid_key_stays_but_is_not_editable(cx: &mut TestAppContext) {
    let (_tab, controls, mut vcx) = editing(cx);
    controls.update(&mut vcx, |c, cx| c.insert_row_for_test(vec![(1, "new")], cx));
    apply(&controls, &mut vcx, vec![SavedRow { change: 0, key: None, cells: None }], None);
    assert_eq!(shown(&controls, &mut vcx)[3], "NULL,new,NULL");
    assert!(edit(&controls, &mut vcx, 3, "name", "other").is_err());
    assert!(line_says(&mut vcx, "key is the server’s"));
}

/// Updates, a new row and a delete under a filter: rows that no longer match
/// stay, and the line says so.
#[gpui_kit::test]
fn saved_rows_outside_the_filter_stay_and_are_counted(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = editing(cx);
    controls.update_in(&mut vcx, |c, window, cx| c.filter_by_value(&Column::new("note", "text"), Some("x".into()), false, window, cx));
    vcx.run_until_parked();
    let before = runs(&tab, &mut vcx);

    edit(&controls, &mut vcx, 1, "note", "y").expect("edit");
    apply(&controls, &mut vcx, vec![saved(0, "2", "b", "y")], None);
    assert!(line_says(&mut vcx, "1 saved row no longer matches the filter"));
    assert_eq!(shown(&controls, &mut vcx), ["1,a,x", "2,b,y", "3,c,x"]);

    controls.update(&mut vcx, |c, cx| {
        c.delete_first_row_for_test(cx);
        c.insert_row_for_test(vec![(2, "z")], cx);
    });
    apply(&controls, &mut vcx, vec![saved(1, "4", "d", "z")], None);
    assert!(line_says(&mut vcx, "2 saved rows no longer match the filter"));
    assert_eq!(shown(&controls, &mut vcx), ["2,b,y", "3,c,x", "4,d,z"]);
    assert_eq!(runs(&tab, &mut vcx), before);
}

/// An updated row comes again in a next page (it moved on the server): it is
/// not shown twice.
#[gpui_kit::test]
fn a_next_page_never_repeats_a_row_after_a_save(cx: &mut TestAppContext) {
    let (_tab, controls, mut vcx) = editing(cx);
    edit(&controls, &mut vcx, 0, "name", "A").expect("edit");
    apply(&controls, &mut vcx, vec![saved(0, "1", "A", "x")], None);
    let page: &[&[Option<&str>]] = &[&[Some("1"), Some("A"), Some("x")], &[Some("4"), Some("d"), Some("x")]];
    let events = rows(0, SQL, COLUMNS, page, false);
    controls.update(&mut vcx, |c, cx| c.page_for_test(1000, events, cx));
    assert_eq!(shown(&controls, &mut vcx), ["1,A,x", "2,b,x", "3,c,x", "4,d,x"]);
}

#[gpui_kit::test]
fn a_failed_apply_changes_nothing_and_keeps_the_edits(cx: &mut TestAppContext) {
    let (tab, controls, mut vcx) = editing(cx);
    let before = runs(&tab, &mut vcx);
    edit(&controls, &mut vcx, 0, "name", "typed").expect("edit");
    controls.update_in(&mut vcx, |c, window, cx| c.review(window, cx));
    vcx.run_until_parked();
    controls.update(&mut vcx, |c, cx| c.fail_apply_for_test("duplicate key", cx));
    assert!(controls.read_with(&vcx, |c, cx| c.has_pending_changes(cx)));
    assert_eq!(shown(&controls, &mut vcx)[0], "1,typed,x", "the pending value, still unsaved");
    assert_eq!(runs(&tab, &mut vcx), before);
}
