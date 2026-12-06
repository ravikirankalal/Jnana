//! The start view (phase 11b, boards `ConnStart*`): with no connection tab
//! open the window shows saved and found connections and the places column;
//! connections a scan finds land in the list as they arrive. Its own test
//! binary, because it adds and deletes saved profiles the other suites share.

mod common;

use common::*;
use gpui_kit::{ElementId, TestAppContext};
use jnana_connections::Discovery;
use jnana_db::found::{Candidate, ScanEvent, SignIn, SourceRef};
use jnana_db::{ConnectionProfile, Engine};

fn row(id: uuid::Uuid) -> ElementId {
    ElementId::Name(format!("start-row-{id}").into())
}

fn found(name: &str, port: u16) -> Candidate {
    let mut profile = ConnectionProfile::new(Engine::Postgres);
    profile.name = name.into();
    profile.host = "127.0.0.1".into();
    profile.port = port;
    profile.database = "shop".into();
    profile.user = "jnana".into();
    Candidate {
        key: jnana_db::found::key(&profile),
        profile,
        sources: vec![SourceRef { place: "pgpass", label: "~/.pgpass".into(), detail: None, has_password: true }],
        needs_you: Vec::new(),
        scripts: 0,
        history: 0,
    }
}

#[gpui_kit::test]
fn without_an_open_tab_the_start_view_shows_and_found_connections_land_in_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = profile().id;
    ui.click(cx, ElementId::Name(format!("close-connection-{saved}").into()));
    ui.look(cx, |w, _| {
        assert!(shown(w, "start-view"), "no tab open: the start view");
        assert!(shown(w, row(saved)), "the saved connection is listed");
        assert!(shown(w, "start-places"));
        assert!(!shown(w, "status-scan"), "no scan running");
    });

    // A scan starts; a connection arrives: it is in the store and the list
    // at once, tinted "just found" while its sign-in is tried.
    let candidate = found("reports", 5433);
    let id = candidate.profile.id;
    cx.update(|cx| {
        Discovery::global(cx).update(cx, |d, cx| {
            d.hold_sign_ins(true);
            d.begin_simulated(cx);
            d.apply(ScanEvent::PlaceStarted("pgpass"), cx);
            d.apply(ScanEvent::Found(candidate.clone()), cx);
        })
    });
    cx.run_until_parked();
    cx.update(|cx| {
        let store = jnana_connections::ProfileStore::global(cx);
        let p = store.read(cx).profile(id).cloned().expect("saved to the store at once");
        assert_eq!(p.origin.as_ref().map(|o| o.key.as_str()), Some(candidate.key.as_str()));
        let d = Discovery::global(cx);
        assert!(d.read(cx).is_fresh(id));
        assert_eq!(d.read(cx).sign_in(id), SignIn::Trying);
    });
    ui.look(cx, |w, _| {
        assert!(shown(w, row(id)), "the found connection is in the list");
        // No Found/Saved split (phase 11f): just connections.
        assert!(!shown(w, "start-group-found") && !shown(w, "start-group-saved"));
    });

    // The same key again merges, never duplicates.
    cx.update(|cx| Discovery::global(cx).update(cx, |d, cx| d.apply(ScanEvent::Found(candidate.clone()), cx)));
    cx.update(|cx| {
        let n = jnana_connections::ProfileStore::global(cx).read(cx).profiles().iter().filter(|p| p.origin.is_some()).count();
        assert_eq!(n, 1);
    });

    // The sign-in try ends: settled, and remembered on the profile.
    cx.update(|cx| {
        Discovery::global(cx).update(cx, |d, cx| {
            d.signed_in(id, SignIn::Ok { user: "jnana".into(), server: "PostgreSQL 16.4".into() }, cx)
        })
    });
    cx.update(|cx| {
        assert!(!Discovery::global(cx).read(cx).is_fresh(id));
        let p = jnana_connections::ProfileStore::global(cx).read(cx).profile(id).cloned().expect("still saved");
        assert!(p.origin.and_then(|o| o.last_sign_in).is_some());
    });

    // Forget deletes it; the same key found again is skipped.
    cx.update(|cx| Discovery::global(cx).update(cx, |d, cx| d.forget(id, cx)));
    cx.update(|cx| Discovery::global(cx).update(cx, |d, cx| d.apply(ScanEvent::Found(found("reports", 5433)), cx)));
    cx.update(|cx| {
        let any = jnana_connections::ProfileStore::global(cx).read(cx).profiles().iter().any(|p| p.origin.is_some());
        assert!(!any, "a forgotten key stays forgotten");
        Discovery::global(cx).update(cx, |d, cx| d.apply(ScanEvent::Finished, cx));
    });
}

#[gpui_kit::test]
fn a_running_scan_shows_in_the_status_bar_and_on_the_plus(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.look(cx, |w, _| {
        assert!(!shown(w, "status-scan"));
        assert!(!shown(w, "open-connection-dot"));
    });
    cx.update(|cx| {
        Discovery::global(cx).update(cx, |d, cx| {
            d.hold_sign_ins(true);
            d.begin_simulated(cx);
        })
    });
    ui.look(cx, |w, _| {
        assert!(shown(w, "status-scan"), "the scan's progress in the status bar");
        assert!(shown(w, "open-connection-dot"), "a dot on + while scanning");
    });
    cx.update(|cx| Discovery::global(cx).update(cx, |d, cx| d.stop(cx)));
    ui.look(cx, |w, _| assert!(!shown(w, "status-scan")));
}

#[gpui_kit::test]
fn new_connection_opens_the_palette_at_connections(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "secondary-n");
    ui.look(cx, |w, _| assert!(shown(w, "command"), "⌘N opens the palette (at Connections)"));
}

#[gpui_kit::test]
fn find_dbeaver_shows_only_when_the_scan_could_not_read_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = profile().id;
    ui.click(cx, ElementId::Name(format!("close-connection-{saved}").into()));
    ui.look(cx, |w, _| assert!(!shown(w, "start-find-dbeaver"), "DBeaver read (or never looked at): no door"));
    cx.update(|cx| {
        Discovery::global(cx).update(cx, |d, cx| {
            d.begin_simulated(cx);
            d.apply(ScanEvent::PlaceDone { place: "dbeaver", found: 0, note: Some("Couldn't read data-sources.json".into()) }, cx);
            d.apply(ScanEvent::Finished, cx);
        })
    });
    ui.look(cx, |w, _| assert!(shown(w, "start-find-dbeaver"), "unread: Find DBeaver… opens the import"));
    ui.click(cx, "start-find-dbeaver");
    ui.look(cx, |w, _| assert!(shown(w, "import-dbeaver"), "the Import from DBeaver dialog"));
}

#[gpui_kit::test]
fn where_jnana_looks_lists_every_place_with_its_two_switches(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.act(cx, |window, cx| jnana::dialogs::where_jnana_looks(window, cx));
    ui.look(cx, |w, _| {
        assert!(shown(w, "where-jnana-looks"));
        assert!(shown(w, "where-shell-history"));
        assert!(shown(w, "where-project-folders"));
        assert!(shown(w, "where-dbeaver"));
    });
}

#[gpui_kit::test]
fn the_start_view_lists_connections_by_group_and_folds_them(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = profile().id;
    ui.click(cx, ElementId::Name(format!("close-connection-{saved}").into()));
    let mut other = ConnectionProfile::new(Engine::Postgres);
    other.name = "billing".into();
    other.host = "127.0.0.1".into();
    other.port = 5499;
    let other_id = other.id;
    cx.update(|cx| {
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| {
            s.save(other, cx);
            s.set_group(other_id, Some("Billing".into()), cx);
        })
    });
    ui.look(cx, |w, _| {
        assert!(shown(w, "start-group-Billing"), "a group heads its connections");
        assert!(shown(w, "start-group-none"), "the rest under No group");
        assert!(shown(w, row(other_id)));
    });
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.set_folded("Billing", true, cx)));
    ui.look(cx, |w, _| assert!(!shown(w, row(other_id)), "a folded group hides its rows"));
    cx.update(|cx| {
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| {
            s.set_folded("Billing", false, cx);
            s.delete_group("Billing", true, cx);
        })
    });
}
