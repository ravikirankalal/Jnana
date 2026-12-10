//! Phase 15c: a merge moves what the merged-away copy has open to the kept
//! connection, in place; Undo moves it back. No database: the twin is a
//! second saved copy of the fixture's connection, merged into it, so the
//! suite's shared profile list is the same before and after.
//!
//! Run: `cargo test -p jnana --test app merge::`.

use crate::common::*;
use gpui_kit::TestAppContext;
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
