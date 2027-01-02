//! Phase 15c: a merge moves what the merged-away copy has open to the kept
//! connection, in place; Undo moves it back. No database: the twin is a
//! second saved copy of the fixture's connection, merged into it, so the
//! suite's shared profile list is the same before and after.
//!
//! Run: `cargo test -p jnana --test app merge::`.

use crate::common::*;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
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

/// The pass at start runs in the same update as the list's load, so the
/// window hears of the changed list before it hears of the merge: the
/// merged-away copy's tabs still move, and it keeps its place in front.
#[gpui_kit::test]
fn a_merge_announced_after_the_list_changed_keeps_the_tabs(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (kept, dropped) = own_pair(cx, "Shop start", |_| {});
    let ws = ui.workspace.clone();
    ui.act(cx, {
        let ws = ws.clone();
        move |window, cx| ws.update(cx, |ws, cx| ws.open_sql_on(dropped, "select 42".into(), false, window, cx))
    });
    let tab = ui.front(cx);

    ui.act(cx, move |_, cx| {
        let plan = MergePlan::Ask { keep: kept, drop: dropped, differences: Vec::new(), password: PasswordPick::Kept };
        ProfileStore::global(cx).update(cx, |s, cx| {
            // Queued before the merge's own events, with the merge done by
            // the time it is heard: as at start.
            cx.emit(jnana_connections::ProfileEvent::Changed);
            s.merge(&plan, MergeChoice::Stricter { password: PasswordPick::Kept }, true, cx);
        });
    });

    assert!(ui.tabs(cx).contains(&tab), "the tab is still there");
    assert_eq!(cx.update(|cx| tab.read(cx).connection(cx)), Some(kept));
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()), Some(kept));
    assert_eq!(ui.front(cx), tab, "and still in front");

    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.delete(kept, cx)));
}

/// A file open on both copies, restored and unused, stays open twice where
/// one of the two holds text the file doesn't.
#[gpui_kit::test]
fn a_merge_closes_no_tab_that_holds_text_its_file_does_not(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (kept, dropped) = own_pair(cx, "Shop held text", |_| {});
    let path = config_dir().join(format!("merge-held-{}.sql", Uuid::new_v4()));
    std::fs::write(&path, "SELECT 1;").unwrap();
    let open = |ui: &Ui, cx: &mut TestAppContext, id: Uuid| {
        ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_script(id, &path, window, cx)));
        let tab = ui.front(cx);
        // As restored at launch, and not used since.
        cx.update(|cx| tab.update(cx, |t, cx| t.set_held(true, cx)));
        tab
    };
    let ours = open(&ui, cx, kept);
    let theirs = open(&ui, cx, dropped);
    cx.update(|cx| theirs.update(cx, |t, cx| t.simulate_changed_on_disk("SELECT 2;", cx)));
    cx.run_until_parked();

    ui.act(cx, move |_, cx| {
        let plan = MergePlan::Ask { keep: kept, drop: dropped, differences: Vec::new(), password: PasswordPick::Kept };
        ProfileStore::global(cx).update(cx, |s, cx| s.merge(&plan, MergeChoice::Stricter { password: PasswordPick::Kept }, true, cx));
    });
    let tabs = ui.workspace.read_with(cx, |ws, _| ws.all_query_tabs());
    assert!(tabs.contains(&ours) && tabs.contains(&theirs), "both stay");

    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.delete(kept, cx)));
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

/// Lets the sheet's slide and the toast's fade finish (animations run on
/// the executor's clock), then draws a frame.
fn settle(ui: &Ui, cx: &mut TestAppContext) {
    ui.look(cx, |_, _| ());
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    ui.look(cx, |_, _| ());
}

fn sheet_open(ui: &Ui, cx: &mut TestAppContext) -> bool {
    ui.look(cx, |w, cx| w.has_active_sheet(cx))
}

/// The two path radios (only elements with a role are observed, so the
/// cards' radios stand for them; a click on one lands on its card's row).
const MERGE_RADIO: (&str, usize) = ("merge-path-merge", 2);
const KEEP_RADIO: (&str, usize) = ("merge-path-keep", 2);

/// What the last frame drew of the sheet (for a failure message).
fn sheet_drawn(ui: &Ui, cx: &mut TestAppContext) -> String {
    ui.look(cx, |w, _| format!("merge radio: {:?}\nkeep radio: {:?}", w.find_all(MERGE_RADIO), w.find_all(KEEP_RADIO)))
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
    // As saved now (opening it at boot stamped its last use).
    let before = saved(cx, kept);

    ui.act(cx, move |window, cx| jnana::merge::open_sheet(kept, twin, window, cx));
    settle(&ui, cx);
    assert!(sheet_open(&ui, cx), "the sheet opens");
    let drawn = sheet_drawn(&ui, cx);
    ui.look(cx, |w, _| assert!(shown(w, MERGE_RADIO) && shown(w, KEEP_RADIO), "the sheet shows both paths: {drawn}"));
    ui.press(cx, "escape");
    settle(&ui, cx);
    assert!(!sheet_open(&ui, cx), "Esc closes it");
    assert!(saved(cx, twin).is_some(), "and nothing changed: both copies stay");
    assert_eq!(saved(cx, kept), before, "the kept one is as it was");

    ui.act(cx, move |window, cx| jnana::merge::open_sheet(kept, twin, window, cx));
    settle(&ui, cx);
    assert!(sheet_open(&ui, cx));
    ui.press(cx, "enter");
    settle(&ui, cx);
    assert!(!sheet_open(&ui, cx), "↵ merges and closes");
    assert!(saved(cx, twin).is_none(), "the copy is merged away");
    assert!(saved(cx, kept).is_some(), "into the older one");
    assert_eq!(cx.update(|cx| ProfileStore::global(cx).read(cx).resolve(twin)), kept);

    cx.update(|cx| assert!(ProfileStore::global(cx).update(cx, |s, cx| s.undo_merge_of(kept, cx))));
    clean_up(cx, twin);
}

/// Tabs to `id` (at most 60 presses) and presses Space there.
fn press_with_keyboard(ui: &Ui, cx: &mut TestAppContext, id: (&'static str, usize)) {
    let focused = |ui: &Ui, cx: &mut TestAppContext| ui.look(cx, |w, _| w.find_all(id).iter().any(|e| e.focused() == Some(true)));
    for _ in 0..60 {
        if focused(ui, cx) {
            break;
        }
        ui.press(cx, "tab");
    }
    let drawn = ui.look(cx, |w, _| format!("{:?}", w.find_all(id)));
    assert!(focused(ui, cx), "Tab reaches {id:?}: {drawn}");
    ui.press(cx, "space");
    settle(ui, cx);
}

/// QA D-D: the environment and safety radios take a press of their own.
#[gpui_kit::test]
fn the_environment_and_safety_radios_take_a_keyboard_press(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let kept = profile().id;
    let twin = save_twin(cx, "Shop staging", |p| {
        p.read_only = !profile().read_only;
        p.environment = Some(jnana_db::Environment::Staging);
    });
    ui.act(cx, move |window, cx| jnana::merge::open_sheet(kept, twin, window, cx));
    settle(&ui, cx);
    for id in [("merge-env-radio", 1usize), ("merge-env-radio", 0), ("merge-safety-radio", 1), ("merge-safety-radio", 0)] {
        let shown_now = ui.look(cx, |w, _| shown(w, id));
        if !shown_now {
            continue;
        }
        let was = ui.look(cx, |w, _| w.find_all(id).iter().any(pressed));
        if was {
            continue;
        }
        press_with_keyboard(&ui, cx, id);
        ui.look(cx, |w, _| assert!(w.find_all(id).iter().any(pressed), "Space picks {id:?}"));
    }
    ui.look(cx, |w, _| assert!(shown(w, ("merge-env-radio", 0usize)) && shown(w, ("merge-safety-radio", 0usize)), "both questions were asked"));
    ui.press(cx, "escape");
    settle(&ui, cx);
    clean_up(cx, twin);
}

/// QA D-B: a merge undone elsewhere (the row menu) takes its toast away,
/// so the toast's Undo can't claim the connection was edited.
#[gpui_kit::test]
fn the_toast_goes_when_its_merge_is_undone_from_the_row_menu(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let kept = profile().id;
    let twin = save_twin(cx, "Shop menu", |_| {});
    ui.act(cx, |_, cx| ProfileStore::global(cx).update(cx, |s, cx| s.run_pass(cx)));
    settle(&ui, cx);
    ui.look(cx, |w, _| assert!(shown(w, "merge-undo"), "the toast offers Undo"));
    // QA D-H: the toast sits above the status bar.
    cx.update(|cx| {
        use gpui_kit::component::ActiveTheme as _;
        assert_eq!(cx.theme().notification.margins.bottom, jnana_ui::NOTIFICATION_BOTTOM);
    });
    ui.act(cx, move |_, cx| assert!(ProfileStore::global(cx).update(cx, |s, cx| s.undo_merge_of(kept, cx))));
    settle(&ui, cx);
    ui.look(cx, |w, _| assert!(!shown(w, "merge-undo"), "the toast went with its merge"));
    clean_up(cx, twin);
}

/// Last QA: two copies with the same safety (only a non-Production label
/// differs) get no safety radios; the sheet says it is the same.
#[gpui_kit::test]
fn the_same_safety_on_both_offers_no_safety_choice(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (kept, twin) = own_pair(cx, "Shop same", |p| p.environment = Some(jnana_db::Environment::Staging));
    ui.act(cx, move |window, cx| jnana::merge::open_sheet(kept, twin, window, cx));
    settle(&ui, cx);
    ui.look(cx, |w, _| {
        assert!(shown(w, "merge-safety-same"), "it says both are the same");
        assert!(!shown(w, ("merge-safety-radio", 0usize)) && !shown(w, "merge-choose-each"), "nothing to choose");
    });
    ui.act(cx, |window, cx| window.close_sheet(cx));
    cx.update(|cx| {
        ProfileStore::global(cx).update(cx, |s, cx| {
            s.delete(twin, cx);
            s.delete(kept, cx);
        })
    });
}

/// QA D-A: an agent holding the merged-away copy keeps its hold, now on
/// the kept connection, and every answer for the old id (success or
/// refusal) carries `connection_merged`; a refusal names the kept one.
#[gpui_kit::test]
fn an_agent_holding_the_dropped_copy_follows_the_merge(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let kept = profile().id;
    let twin = save_twin(cx, "Shop held", |_| {});
    cx.update(|cx| jnana::agents::hold_for_test("Claude Code", twin, cx));
    assert!(cx.update(|cx| jnana::agents::holder(twin, cx)).is_some());

    ui.act(cx, move |window, cx| jnana::merge::open_sheet(kept, twin, window, cx));
    settle(&ui, cx);
    ui.press(cx, "enter");
    settle(&ui, cx);
    assert_eq!(cx.update(|cx| ProfileStore::global(cx).read(cx).resolve(twin)), kept, "merged");
    assert_eq!(cx.update(|cx| jnana::agents::holder(kept, cx)).map(|(n, _)| n).as_deref(), Some("Claude Code"), "the hold moved");

    // QA D-A2: the next answer through a terminal handle (no connection
    // argument) says so, once.
    let first = cx.update(|cx| jnana::agents::next_answer_for_test(Ok(serde_json::json!({ "handle": "t1" })), cx)).expect("an answer");
    assert_eq!(first["connection_merged"]["was"], serde_json::json!(twin.to_string()), "{first}");
    let second = cx.update(|cx| jnana::agents::next_answer_for_test(Ok(serde_json::json!({ "handle": "t1" })), cx)).expect("an answer");
    assert!(second.get("connection_merged").is_none(), "told once: {second}");

    let args = serde_json::json!({ "connection": twin.to_string() });
    let ok = cx.update(|cx| jnana::agents::answer_for_test(&args, Ok(serde_json::json!({ "ok": true })), cx)).expect("an answer");
    assert_eq!(ok["connection_merged"]["now"], serde_json::json!(kept.to_string()));
    let busy = jnana::agents::errors::err(jnana::agents::errors::Code::ConnectionBusy, "Codex is working there.");
    let refused = cx.update(|cx| jnana::agents::answer_for_test(&args, Err(busy), cx)).expect_err("a refusal");
    let json = refused.to_json();
    assert_eq!(json["connection_merged"]["now"], serde_json::json!(kept.to_string()), "{json}");
    let kept_name = saved(cx, kept).expect("kept").name;
    assert!(refused.message.contains(&kept_name), "names the kept connection: {}", refused.message);

    cx.update(|cx| assert!(ProfileStore::global(cx).update(cx, |s, cx| s.undo_merge_of(kept, cx))));
    clean_up(cx, twin);
}

/// QA D8: a path radio takes a press of its own (Tab to it, Space), as an
/// accessibility press does, not only a click on its card's row.
#[gpui_kit::test]
fn a_path_radio_takes_a_keyboard_press(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let kept = profile().id;
    let twin = save_twin(cx, "Shop pressed", |p| p.read_only = true);
    ui.act(cx, move |window, cx| jnana::merge::open_sheet(kept, twin, window, cx));
    settle(&ui, cx);
    let focused = |ui: &Ui, cx: &mut TestAppContext| ui.look(cx, |w, _| w.find_all(KEEP_RADIO).iter().any(|e| e.focused() == Some(true)));
    for _ in 0..40 {
        if focused(&ui, cx) {
            break;
        }
        ui.press(cx, "tab");
    }
    let drawn = sheet_drawn(&ui, cx);
    assert!(focused(&ui, cx), "Tab reaches the Keep both radio: {drawn}");
    ui.press(cx, "space");
    settle(&ui, cx);
    let drawn = sheet_drawn(&ui, cx);
    ui.look(cx, |w, _| assert!(w.find_all(KEEP_RADIO).iter().any(pressed), "Space picks Keep both: {drawn}"));
    ui.press(cx, "escape");
    settle(&ui, cx);
    clean_up(cx, twin);
}

#[gpui_kit::test]
fn keep_both_keeps_the_two_and_a_copy_that_becomes_production_asks_before_commits(cx: &mut TestAppContext) {
    let ui = boot(cx);
    // A pair of its own, not the fixture: Keep both makes the kept copy
    // Production, and the store is shared with tests running meanwhile
    // (they'd see the fixture as Production).
    let (kept, twin) = own_pair(cx, "Shop base", |p| p.environment = Some(jnana_db::Environment::Production));
    assert!(!matches!(saved(cx, kept).and_then(|p| p.environment), Some(jnana_db::Environment::Production)), "the base isn't Production");

    ui.act(cx, move |window, cx| jnana::merge::open_sheet(kept, twin, window, cx));
    settle(&ui, cx);
    let drawn = sheet_drawn(&ui, cx);
    ui.look(cx, |w, _| assert!(shown(w, KEEP_RADIO), "the Keep both card shows: {drawn}"));
    ui.click(cx, KEEP_RADIO);
    ui.look(cx, |w, _| assert!(w.find_all(KEEP_RADIO).iter().any(pressed), "Keep both is picked"));
    ui.click(cx, "merge-primary");
    settle(&ui, cx);
    assert!(!sheet_open(&ui, cx));

    let (a, b) = (saved(cx, kept).expect("the fixture stays"), saved(cx, twin).expect("the copy stays"));
    assert_eq!(a.environment, Some(jnana_db::Environment::Production), "both take the environment the sheet picked");
    assert_eq!(b.environment, Some(jnana_db::Environment::Production));
    assert!(a.confirms_commits(), "the copy that became Production asks before commits (by itself, board AC)");
    assert!(cx.update(|cx| ProfileStore::global(cx).read(cx).kept_both_with(kept)).contains(&twin), "the pair is kept both");

    cx.update(|cx| {
        ProfileStore::global(cx).update(cx, |s, cx| {
            s.forget_kept_both(kept, twin, cx);
            s.delete(twin, cx);
            s.delete(kept, cx);
        })
    });
}

/// Two saved copies of a target no other test uses (the fixture's server,
/// a database of their own): the base, then its twin changed by `edit`.
fn own_pair(cx: &mut TestAppContext, name: &str, edit: impl FnOnce(&mut jnana_db::ConnectionProfile)) -> (Uuid, Uuid) {
    let mut base = profile().clone();
    base.id = Uuid::new_v4();
    base.name = name.into();
    base.database = format!("merge_{}", base.id.simple());
    let mut twin = base.clone();
    twin.id = Uuid::new_v4();
    twin.name = format!("{name} twin");
    edit(&mut twin);
    let (a, b) = (base.id, twin.id);
    cx.update(|cx| {
        ProfileStore::global(cx).update(cx, |s, cx| {
            s.save(base, cx);
            s.save(twin, cx);
        })
    });
    (a, b)
}

#[gpui_kit::test]
fn the_launch_pass_toast_names_the_merge_and_its_undo_splits_it_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let twin = save_twin(cx, "Shop again", |_| {});

    // The automatic pass (launch, scan, import) merges a copy with no
    // safety difference and says so in one toast.
    ui.act(cx, |_, cx| ProfileStore::global(cx).update(cx, |s, cx| s.run_pass(cx)));
    assert!(saved(cx, twin).is_none(), "merged");
    settle(&ui, cx);
    ui.look(cx, |w, _| assert!(shown(w, "merge-undo"), "the toast offers Undo"));

    // QA D1: the kept connection is used meanwhile (as restored tabs
    // reconnecting at launch do); Undo still works.
    let kept = profile().id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.touch(kept, cx)));
    ui.click(cx, "merge-undo");
    assert!(saved(cx, twin).is_some(), "Undo brings the copy back");
    assert_eq!(cx.update(|cx| ProfileStore::global(cx).read(cx).resolve(twin)), twin);
    settle(&ui, cx);
    ui.look(cx, |w, _| assert!(!shown(w, "merge-undo"), "and the toast goes"));
    // QA D2: "Undo keeps both": the next pass leaves the two apart.
    assert!(cx.update(|cx| ProfileStore::global(cx).read(cx).kept_both_with(kept)).contains(&twin));
    ui.act(cx, |_, cx| ProfileStore::global(cx).update(cx, |s, cx| s.run_pass(cx)));
    // The pair only: copies other tests saved to the shared store may merge
    // with either of them meanwhile.
    let (a, b) = cx.update(|cx| {
        let s = ProfileStore::global(cx).read(cx);
        (s.resolve(twin), s.resolve(kept))
    });
    assert!(a != kept && b != twin, "the pair isn't merged again");

    clean_up(cx, twin);
}

#[gpui_kit::test]
fn the_start_view_notice_compares_and_is_back_after_a_restart(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let open = profile().id;
    // The notice stands under the list of every saved connection, and the
    // other tests of this program save theirs into the same folder: a window
    // tall enough for all of them.
    let tall = || gpui_kit::size(gpui_kit::px(1440.), gpui_kit::px(6000.));
    cx.simulate_window_resize(ui.window, tall());
    cx.run_until_parked();
    // A copy that differs in safety: the pass asks instead of merging. On a
    // database no other test uses: a copy another test saves at the same
    // moment, with no difference, would be merged with it.
    let (kept, twin) = own_pair(cx, "Shop read only", |p| p.read_only = !p.read_only);
    ui.disconnect(cx, open);
    ui.act(cx, |_, cx| ProfileStore::global(cx).update(cx, |s, cx| s.run_pass(cx)));
    assert!(saved(cx, twin).is_some(), "not merged: it asks");
    ui.look(cx, |w, _| assert!(shown(w, "start-twin-notice"), "the start view says so"));

    ui.click(cx, "start-twin-compare");
    settle(&ui, cx);
    assert!(sheet_open(&ui, cx), "Compare… opens the sheet");
    ui.press(cx, "escape");
    settle(&ui, cx);
    assert!(!sheet_open(&ui, cx));

    // A restart: a fresh window, the launch pass again.
    let (window, workspace) = cx.update(|cx| {
        let options = gpui_kit::WindowOptions {
            window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(Default::default(), tall()))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| jnana::Workspace::new(window, cx))).expect("a second window")
    });
    cx.run_until_parked();
    let ui2 = Ui { window, workspace };
    // The headless suite keeps no session file, so nothing comes back at
    // this launch; disconnect only if the connection is open after all.
    if ui2.workspace.read_with(cx, |ws, _| ws.open_connections().contains(&open)) {
        ui2.disconnect(cx, open);
    }
    ui2.act(cx, |_, cx| ProfileStore::global(cx).update(cx, |s, cx| s.run_pass(cx)));
    ui2.look(cx, |w, _| assert!(shown(w, "start-twin-notice"), "the notice is back after a restart"));

    clean_up(cx, twin);
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.delete(kept, cx)));
}
