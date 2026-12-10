//! Phase 15c: a merge moves what the merged-away copy has open to the kept
//! connection, in place; Undo moves it back. No database: the twin is a
//! second saved copy of the fixture's connection, merged into it, so the
//! suite's shared profile list is the same before and after.
//!
//! Run: `cargo test -p jnana --test app merge::`.

use crate::common::*;
use gpui_kit::{AppContext as _, TestAppContext};
use jnana_connections::ProfileStore;
use jnana_connections::merge::{MergeChoice, MergePlan, PasswordPick};
use uuid::Uuid;

#[gpui_kit::test]
fn a_merge_moves_the_tabs_in_place_and_undo_moves_them_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let kept = profile().id;
    let mut twin = profile().clone();
    twin.id = Uuid::new_v4();
    twin.name = "Shop twin".into();
    let dropped = twin.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(twin, cx)));
    let ws = ui.workspace.clone();
    ui.act(cx, {
        let ws = ws.clone();
        move |window, cx| ws.update(cx, |ws, cx| ws.open_sql_on(dropped, "select 42".into(), false, window, cx))
    });
    let tab = cx.update(|cx| ws.read(cx).all_query_tabs().into_iter().find(|t| t.read(cx).sql(cx).contains("select 42"))).expect("the twin's tab");
    assert_eq!(cx.update(|cx| tab.read(cx).connection(cx)), Some(dropped));

    // Merge the twin into the fixture's connection.
    ui.act(cx, move |_, cx| {
        let plan = MergePlan::Ask { keep: kept, drop: dropped, differences: Vec::new(), password: PasswordPick::Kept };
        ProfileStore::global(cx).update(cx, |s, cx| s.merge(&plan, MergeChoice::Stricter { password: PasswordPick::Kept }, false, cx));
    });
    let open = cx.update(|cx| ws.read(cx).open_connections());
    assert!(!open.contains(&dropped), "the strip shows one connection");
    assert!(open.contains(&kept));
    assert_eq!(cx.update(|cx| tab.read(cx).connection(cx)), Some(kept), "the tab is on the kept connection");
    assert!(cx.update(|cx| tab.read(cx).sql(cx).contains("select 42")), "and keeps its text");

    // Undo: both connections, the tab back on the twin.
    ui.act(cx, move |_, cx| {
        assert!(ProfileStore::global(cx).update(cx, |s, cx| s.undo_merge_of(kept, cx)));
    });
    assert!(cx.update(|cx| ProfileStore::global(cx).read(cx).profile(dropped).is_some()));
    assert_eq!(cx.update(|cx| tab.read(cx).connection(cx)), Some(dropped));
    assert!(cx.update(|cx| ws.read(cx).open_connections()).contains(&dropped));

    // Leave the shared list as it was.
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.delete(dropped, cx)));
}

/// A second saved copy of the fixture's connection, changed by `edit`.
fn save_twin(cx: &mut TestAppContext, name: &str, edit: impl FnOnce(&mut jnana_db::ConnectionProfile)) -> Uuid {
    let mut twin = profile().clone();
    twin.id = Uuid::new_v4();
    twin.name = name.into();
    edit(&mut twin);
    let id = twin.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(twin, cx)));
    id
}

fn saved(cx: &mut TestAppContext, id: Uuid) -> Option<jnana_db::ConnectionProfile> {
    cx.update(|cx| ProfileStore::global(cx).read(cx).profile(id).cloned())
}

/// Puts the fixture's connection back as it was and removes `twin`.
fn clean_up(cx: &mut TestAppContext, twin: Uuid) {
    let kept = profile().clone();
    cx.update(|cx| {
        ProfileStore::global(cx).update(cx, |s, cx| {
            s.forget_kept_both(kept.id, twin, cx);
            s.delete(twin, cx);
            s.save(kept, cx);
        })
    });
}

#[gpui_kit::test]
fn the_sheet_closes_on_esc_with_nothing_changed_and_merges_on_enter(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let kept = profile().id;
    let twin = save_twin(cx, "Shop copy", |_| {});

    ui.act(cx, move |window, cx| jnana::merge::open_sheet(kept, twin, window, cx));
    ui.look(cx, |w, _| assert!(shown(w, "merge-sheet"), "the sheet opens"));
    ui.press(cx, "escape");
    ui.look(cx, |w, _| assert!(!shown(w, "merge-sheet"), "Esc closes it"));
    assert!(saved(cx, twin).is_some(), "and nothing changed: both copies stay");
    assert_eq!(saved(cx, kept).as_ref(), Some(profile()));

    ui.act(cx, move |window, cx| jnana::merge::open_sheet(kept, twin, window, cx));
    ui.press(cx, "enter");
    ui.look(cx, |w, _| assert!(!shown(w, "merge-sheet"), "↵ merges and closes"));
    assert!(saved(cx, twin).is_none(), "the copy is merged away");
    assert!(saved(cx, kept).is_some(), "into the older one");
    assert_eq!(cx.update(|cx| ProfileStore::global(cx).read(cx).resolve(twin)), kept);

    cx.update(|cx| assert!(ProfileStore::global(cx).update(cx, |s, cx| s.undo_merge_of(kept, cx))));
    clean_up(cx, twin);
}

#[gpui_kit::test]
fn keep_both_keeps_the_two_and_a_copy_that_becomes_production_asks_before_commits(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let kept = profile().id;
    assert!(!matches!(profile().environment, Some(jnana_db::Environment::Production)), "the fixture isn't Production");
    let twin = save_twin(cx, "Shop live", |p| p.environment = Some(jnana_db::Environment::Production));

    ui.act(cx, move |window, cx| jnana::merge::open_sheet(kept, twin, window, cx));
    ui.click(cx, ("merge-path-keep", 1usize));
    ui.click(cx, "merge-primary");
    ui.look(cx, |w, _| assert!(!shown(w, "merge-sheet")));

    let (a, b) = (saved(cx, kept).expect("the fixture stays"), saved(cx, twin).expect("the copy stays"));
    assert_eq!(a.environment, Some(jnana_db::Environment::Production), "both take the environment the sheet picked");
    assert_eq!(b.environment, Some(jnana_db::Environment::Production));
    assert!(a.confirm_commits, "the copy that became Production asks before commits");
    assert!(cx.update(|cx| ProfileStore::global(cx).read(cx).kept_both_with(kept)).contains(&twin), "the pair is kept both");

    clean_up(cx, twin);
}

#[gpui_kit::test]
fn the_launch_pass_toast_names_the_merge_and_its_undo_splits_it_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let twin = save_twin(cx, "Shop again", |_| {});

    // The automatic pass (launch, scan, import) merges a copy with no
    // safety difference and says so in one toast.
    ui.act(cx, |_, cx| ProfileStore::global(cx).update(cx, |s, cx| s.run_pass(cx)));
    assert!(saved(cx, twin).is_none(), "merged");
    ui.look(cx, |w, _| assert!(shown(w, "merge-undo"), "the toast offers Undo"));

    ui.click(cx, "merge-undo");
    assert!(saved(cx, twin).is_some(), "Undo brings the copy back");
    assert_eq!(cx.update(|cx| ProfileStore::global(cx).read(cx).resolve(twin)), twin);
    ui.look(cx, |w, _| assert!(!shown(w, "merge-undo"), "and the toast goes"));

    clean_up(cx, twin);
}

#[gpui_kit::test]
fn the_start_view_notice_compares_hides_and_is_back_after_a_restart(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let kept = profile().id;
    // A copy that differs in safety: the pass asks instead of merging.
    let twin = save_twin(cx, "Shop read only", |p| p.read_only = !profile().read_only);
    ui.click(cx, gpui_kit::ElementId::Name(format!("close-connection-{kept}").into()));
    ui.act(cx, |_, cx| ProfileStore::global(cx).update(cx, |s, cx| s.run_pass(cx)));
    assert!(saved(cx, twin).is_some(), "not merged: it asks");
    ui.look(cx, |w, _| assert!(shown(w, "start-twin-notice"), "the start view says so"));

    ui.click(cx, "start-twin-compare");
    ui.look(cx, |w, _| assert!(shown(w, "merge-sheet"), "Compare… opens the sheet"));
    ui.press(cx, "escape");

    ui.click(cx, "start-twin-dismiss");
    ui.look(cx, |w, _| assert!(!shown(w, "start-twin-notice"), "× hides it"));

    // A restart: a fresh window, the launch pass again.
    let (window, workspace) = cx.update(|cx| {
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(Default::default(), gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(900.))))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| jnana::Workspace::new(window, cx))).expect("a second window")
    });
    cx.run_until_parked();
    let ui2 = Ui { window, workspace };
    let close = gpui_kit::ElementId::Name(format!("close-connection-{kept}").into());
    if ui2.look(cx, |w, _| shown(w, close.clone())) {
        ui2.click(cx, close);
    }
    ui2.act(cx, |_, cx| ProfileStore::global(cx).update(cx, |s, cx| s.run_pass(cx)));
    ui2.look(cx, |w, _| assert!(shown(w, "start-twin-notice"), "the notice is back after a restart"));

    clean_up(cx, twin);
}
