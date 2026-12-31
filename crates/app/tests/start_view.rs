//! The start view (board `start-view`): with no connection tab open the
//! window shows every connection, one lit; connections a scan finds land in
//! the list as they arrive; the palette's "New connection…" shows the same
//! page over open tabs. Its own test binary, because it adds and deletes
//! saved profiles the other suites share.

mod common;

use std::time::{Duration, SystemTime};

use common::*;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{ClickOptions, TestWindowExt as _};
use gpui_kit::{ClipboardItem, ElementId, Focusable as _, TestAppContext};
use jnana_connections::{ConnectionRegistry, Discovery, ProfileStore};
use jnana_db::found::reach::Reach;
use jnana_db::found::{Candidate, ScanEvent, SignIn, SourceRef};
use jnana_db::store::{ConnectionsTrouble, FileWhy};
use jnana_db::{ConnectionProfile, Engine};
use uuid::Uuid;

fn id(text: String) -> ElementId {
    ElementId::Name(text.into())
}

fn row(of: Uuid) -> ElementId {
    id(format!("start-row-{of}"))
}

fn part(of: Uuid, name: &str) -> ElementId {
    id(format!("start-row-{of}-{name}"))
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

/// Saves a connection of this test's own.
fn save(cx: &mut TestAppContext, name: &str, port: u16) -> Uuid {
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = name.into();
    p.host = "127.0.0.1".into();
    p.port = port;
    p.user = "jnana".into();
    p.database = name.into();
    let id = p.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    cx.run_until_parked();
    id
}

fn forget(cx: &mut TestAppContext, ids: &[Uuid]) {
    for id in ids {
        cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.delete(*id, cx)));
    }
    cx.run_until_parked();
}

/// The fixture's server doesn't answer: this makes its connection a live one.
fn connected(cx: &mut TestAppContext, of: Uuid) {
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(of, cx)));
    cx.run_until_parked();
}

/// The rows that carry ⋯: there is only ever one lit row.
fn lit(ui: &Ui, cx: &mut TestAppContext) -> Vec<Uuid> {
    let all: Vec<Uuid> = cx.update(|cx| ProfileStore::global(cx).read(cx).profiles().iter().map(|p| p.id).collect());
    ui.look(cx, |w, _| all.iter().copied().filter(|id| shown(w, part(*id, "more"))).collect())
}

fn top(ui: &Ui, cx: &mut TestAppContext, of: Uuid) -> gpui_kit::Pixels {
    ui.look(cx, |w, _| w.find(row(of)).bounds().top())
}

/// "New connection…" picked in the palette, through its keys.
fn pick_new_connection(ui: &Ui, cx: &mut TestAppContext) {
    ui.press(cx, "secondary-k");
    ui.type_text(cx, ">");
    ui.type_text(cx, "new connection");
    ui.press(cx, "enter");
    ui.look(cx, |w, _| {
        assert!(!shown(w, "command"), "the palette closed");
        assert!(shown(w, "start-view"), "the first page");
        assert!(shown(w, "connections-page-name"), "with the Connections panel beside it");
    });
}

fn covered(ui: &Ui, cx: &mut TestAppContext) -> bool {
    ui.workspace.read_with(cx, |ws, _| ws.start_page_open())
}

#[gpui_kit::test]
fn without_an_open_tab_the_start_view_shows_and_found_connections_land_under_the_rest(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = profile().id;
    let other = save(cx, "arrivals-other", 5481);
    ui.disconnect(cx, saved);
    ui.look(cx, |w, _| {
        assert!(shown(w, "start-view"), "no tab open: the start view");
        assert!(shown(w, row(saved)) && shown(w, row(other)), "the saved connections are listed");
        assert!(shown(w, "start-scan-line"));
        assert!(!shown(w, "status-scan"), "no scan running");
    });
    ui.click(cx, "start-find");
    ui.press(cx, "down");
    let selected = lit(&ui, cx);
    assert_eq!(selected.len(), 1);
    let at = top(&ui, cx, selected[0]);

    // With a password, its sign-in starts at once; without one it would
    // wait for the scan's end.
    let mut candidate = found("reports", 5433);
    candidate.profile.password = "made-up".into();
    let new = candidate.profile.id;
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
        let p = ProfileStore::global(cx).read(cx).profile(new).cloned().expect("saved to the store at once");
        assert_eq!(p.origin.as_ref().map(|o| o.key.as_str()), Some(candidate.key.as_str()));
        let d = Discovery::global(cx);
        assert!(d.read(cx).is_fresh(new));
        assert_eq!(d.read(cx).sign_in(new), SignIn::Trying);
    });
    ui.look(cx, |w, _| {
        assert!(shown(w, part(new, "trying")) && !shown(w, part(new, "go")), "signing in: no button yet");
        assert!(shown(w, "start-stop"), "the scan's line has Stop");
    });
    assert_eq!(lit(&ui, cx), selected, "the selected row stays selected");
    assert_eq!(top(&ui, cx, selected[0]), at, "and does not move");
    let under = top(&ui, cx, new);
    assert!(under > top(&ui, cx, saved) && under > top(&ui, cx, other), "it lands under the others");

    // The same key again merges, never duplicates.
    cx.update(|cx| Discovery::global(cx).update(cx, |d, cx| d.apply(ScanEvent::Found(candidate.clone()), cx)));
    // By its own key: tests beside this one share the settings folder, and
    // what they find is loaded here too.
    let of_this = |p: &&ConnectionProfile| p.origin.as_ref().is_some_and(|o| o.key == candidate.key);
    cx.update(|cx| {
        let n = ProfileStore::global(cx).read(cx).profiles().iter().filter(of_this).count();
        assert_eq!(n, 1);
    });
    cx.update(|cx| {
        Discovery::global(cx).update(cx, |d, cx| d.signed_in(new, SignIn::Ok { user: "jnana".into(), server: "PostgreSQL 16.4".into() }, cx))
    });
    cx.update(|cx| {
        assert!(!Discovery::global(cx).read(cx).is_fresh(new));
        let p = ProfileStore::global(cx).read(cx).profile(new).cloned().expect("still saved");
        assert!(p.origin.and_then(|o| o.last_sign_in).is_some());
    });

    // Forget deletes it; the same key found again is skipped.
    cx.update(|cx| Discovery::global(cx).update(cx, |d, cx| d.forget(new, cx)));
    cx.update(|cx| Discovery::global(cx).update(cx, |d, cx| d.apply(ScanEvent::Found(found("reports", 5433)), cx)));
    cx.update(|cx| {
        let any = ProfileStore::global(cx).read(cx).profiles().iter().any(|p| of_this(&p));
        assert!(!any, "a forgotten key stays forgotten");
        Discovery::global(cx).update(cx, |d, cx| d.apply(ScanEvent::Finished, cx));
    });
    forget(cx, &[other]);
}

/// A found entry whose password box is open when the scan ends is not taken
/// into another: what is typed is saved to it and connects it.
#[gpui_kit::test]
fn an_open_password_box_keeps_a_found_entry(cx: &mut TestAppContext) {
    let ui = boot(cx);
    // A private address from a .pgpass line, then the same through a tunnel.
    let mut line = found("boxed", 5432);
    line.profile.host = "10.255.255.1".into();
    line.profile.database = "boxed".into();
    line.key = jnana_db::found::key(&line.profile);
    let id = line.profile.id;
    let mut tunnel = found("boxed", 5432);
    tunnel.profile.host = line.profile.host.clone();
    tunnel.profile.database = "boxed".into();
    tunnel.profile.ssh = Some(jnana_db::SshTunnel::new("gate.example.net", "ops"));
    tunnel.sources = vec![SourceRef { place: "env", label: ".env".into(), detail: None, has_password: false }];
    tunnel.key = jnana_db::found::key(&tunnel.profile);
    cx.update(|cx| {
        Discovery::global(cx).update(cx, |d, cx| {
            d.hold_sign_ins(true);
            d.begin_simulated(cx);
            d.apply(ScanEvent::Found(line), cx);
        })
    });
    cx.run_until_parked();
    ui.act(cx, |window, cx| jnana_connections::password_prompt::enter_password(id, window, cx));
    cx.update(|cx| {
        Discovery::global(cx).update(cx, |d, cx| {
            d.apply(ScanEvent::Found(tunnel), cx);
            d.apply(ScanEvent::Finished, cx);
        })
    });
    cx.run_until_parked();
    ui.type_text(cx, "typed");
    ui.press(cx, "enter");
    let boxed: Vec<Uuid> = cx.update(|cx| {
        let p = ProfileStore::global(cx).read(cx).profile(id).cloned().expect("still there");
        assert_eq!(p.password, "typed");
        let status = ConnectionRegistry::global(cx).read(cx).status(id);
        assert!(status != jnana_connections::ConnStatus::Idle, "it connects: {status:?}");
        ProfileStore::global(cx).read(cx).profiles().iter().filter(|p| p.database == "boxed").map(|p| p.id).collect()
    });
    assert_eq!(boxed.len(), 2, "the tunnelled one is added beside it");
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.cancel_connect(id, cx)));
    forget(cx, &boxed);
}

/// A scan that takes an entry into another at its end leaves the keyboard in
/// the field the person is typing in.
#[gpui_kit::test]
fn a_scan_ending_leaves_the_focus_in_the_find_field(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = profile().id;
    ui.disconnect(cx, saved);
    ui.click(cx, "start-find");
    ui.type_text(cx, "mo");
    // A line without SSH and the same through a tunnel: the line's entry goes.
    let mut line = found("moved", 5432);
    line.profile.host = "10.255.255.2".into();
    line.profile.database = "moved".into();
    line.key = jnana_db::found::key(&line.profile);
    let mut tunnel = found("moved", 5432);
    tunnel.profile.host = line.profile.host.clone();
    tunnel.profile.database = "moved".into();
    tunnel.profile.ssh = Some(jnana_db::SshTunnel::new("gate.example.net", "ops"));
    tunnel.sources = vec![SourceRef { place: "env", label: ".env".into(), detail: None, has_password: false }];
    tunnel.key = jnana_db::found::key(&tunnel.profile);
    cx.update(|cx| {
        Discovery::global(cx).update(cx, |d, cx| {
            d.hold_sign_ins(true);
            d.begin_simulated(cx);
            d.apply(ScanEvent::Found(line), cx);
            d.apply(ScanEvent::Found(tunnel), cx);
            d.apply(ScanEvent::Finished, cx);
        })
    });
    cx.run_until_parked();
    ui.type_text(cx, "ved");
    ui.look(cx, |w, _| assert_eq!(w.find("start-find").value(), Some("moved"), "the keys kept arriving"));
    let moved: Vec<Uuid> = cx.update(|cx| ProfileStore::global(cx).read(cx).profiles().iter().filter(|p| p.database == "moved").map(|p| p.id).collect());
    assert_eq!(moved.len(), 1, "one was taken into the other");
    forget(cx, &moved);
}

/// The user's report: keys on the first page were slow with many
/// connections. The panel beside it is not built again for them.
#[gpui_kit::test]
fn ten_keys_in_the_find_field_build_no_connections_panel(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = profile().id;
    let other = save(cx, "panel-keys", 5491);
    ui.disconnect(cx, saved);
    ui.click(cx, "start-find");
    // The first key after the pointer draws the whole window once.
    let key = |cx: &mut TestAppContext, key: &str| {
        cx.simulate_input(ui.window, key);
        cx.run_until_parked();
    };
    key(cx, "p");
    let built = jnana_explorer::panel_draws();
    assert!(built > 0, "the panel is there");
    for ch in "anel-keys1".chars() {
        key(cx, &ch.to_string());
    }
    assert_eq!(jnana_explorer::panel_draws(), built);
    ui.look(cx, |w, _| assert_eq!(w.find("start-find").value(), Some("panel-keys1"), "the keys arrived"));
    forget(cx, &[other]);
}

#[gpui_kit::test]
fn one_row_is_lit_and_no_row_changes_its_height(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = profile().id;
    let other = save(cx, "height-other", 5482);
    ui.disconnect(cx, saved);
    let height = |ui: &Ui, cx: &mut TestAppContext, of: Uuid| ui.look(cx, |w, _| w.find(row(of)).bounds().size.height);
    let before = (height(&ui, cx, saved), height(&ui, cx, other));
    assert_eq!(before.0, before.1, "rows are one height");
    let first = lit(&ui, cx);
    assert_eq!(first.len(), 1);
    ui.click(cx, "start-find");
    ui.press(cx, "down");
    assert_ne!(lit(&ui, cx), first, "the arrows move the lit row from the find field");
    assert_eq!((height(&ui, cx, saved), height(&ui, cx, other)), before, "selection opens nothing");
    ui.look(cx, |w, _| {
        let target = gpui_kit::px(23.5);
        for of in [saved, other] {
            assert!(w.find(part(of, "go")).bounds().size.height >= target, "a 24 px target");
        }
        assert_eq!(w.find(part(saved, "database")).label(), Some("PostgreSQL"), "the mark is named for its database");
        let (mark, name, line) = (w.find(part(saved, "database")).bounds(), w.find(part(saved, "title")).bounds(), w.find(part(saved, "summary")).bounds());
        assert_eq!(mark.size.height, gpui_kit::px(28.));
        assert!(mark.right() <= name.left() && name.left() == line.left(), "beside both lines: {mark:?} {name:?} {line:?}");
        assert!((mark.center().y - (name.top() + line.bottom()) / 2.).abs() < gpui_kit::px(2.), "centred on them: {mark:?} {name:?} {line:?}");
    });
    forget(cx, &[other]);
}

#[gpui_kit::test]
fn used_last_first_trouble_last_and_each_trouble_has_its_button(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = profile().id;
    let used = save(cx, "order-used", 5483);
    let away = save(cx, "order-away", 5484);
    let locked = save(cx, "order-locked", 5485);
    let refused = save(cx, "order-refused", 5486);
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.touch(used, cx)));
    cx.update(|cx| {
        Discovery::global(cx).update(cx, |d, cx| {
            d.note_reach(away, Reach::NotAnswering { at: SystemTime::now(), detail: "Connection refused".into() }, cx);
            d.signed_in(locked, SignIn::NoPassword, cx);
            d.signed_in(refused, SignIn::Refused { message: "no".into(), server: None }, cx);
        })
    });
    ui.disconnect(cx, saved);
    assert!(top(&ui, cx, used) < top(&ui, cx, away), "trouble comes last");
    assert!(top(&ui, cx, used) < top(&ui, cx, locked) && top(&ui, cx, saved) < top(&ui, cx, refused));
    ui.look(cx, |w, _| {
        assert_eq!(w.find(part(away, "go")).label(), Some("order-away: Check again"));
        assert_eq!(w.find(part(locked, "go")).label(), Some("order-locked: Enter password…"));
        assert_eq!(w.find(part(refused, "go")).label(), Some("order-refused: Enter password…"));
        assert_eq!(w.find(part(used, "go")).label(), Some("order-used: Connect"));
        assert_eq!(w.find(part(away, "summary")).value(), Some("Nothing answers on 127.0.0.1:5484. The server is probably stopped."));
        assert_eq!(w.find(part(locked, "summary")).value(), Some("127.0.0.1:5485 needs a password"));
    });

    // The menu of the row that doesn't answer: Delete last.
    ui.click(cx, row(away));
    ui.click(cx, part(away, "more"));
    ui.look(cx, |w, _| {
        let tops: Vec<_> = ["start-menu-edit", "start-menu-copy", "start-menu-duplicate", "start-menu-move", "start-menu-anyway", "start-menu-delete"]
            .iter()
            .map(|item| w.find(*item).bounds().top())
            .collect();
        assert!(tops.windows(2).all(|two| two[0] < two[1]), "in this order: {tops:?}");
        assert!(!shown(w, "start-menu-password"));
    });
    forget(cx, &[used, away, locked, refused]);
}

#[gpui_kit::test]
fn finding_pasting_and_enter_work_from_the_field(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = profile().id;
    let other = save(cx, "findable-zebra", 5487);
    ui.disconnect(cx, saved);
    ui.click(cx, "start-find");
    ui.type_text(cx, "zebra");
    ui.look(cx, |w, _| assert!(shown(w, row(other)) && !shown(w, row(saved))));
    ui.press(cx, "escape");
    ui.look(cx, |w, _| assert!(shown(w, row(saved)), "Esc empties the field"));
    // A real paste: typed text would open the form at its first readable part.
    cx.write_to_clipboard(ClipboardItem::new_string("postgres://jnana@db.example.com:5432/pasted".into()));
    ui.press(cx, "secondary-v");
    ui.look(cx, |w, _| assert!(shown(w, "address-input"), "a pasted string opens the form"));
    ui.press(cx, "escape");
    forget(cx, &[other]);
}

/// Closing the last tab leaves the keys in the page's find field, not on the
/// bare window: what is typed next, and its Enter, reach it without a click.
#[gpui_kit::test]
fn an_address_typed_without_a_click_opens_the_form(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.disconnect(cx, profile().id);
    ui.look(cx, |_, _| {});
    ui.type_text(cx, "postgres://app@127.0.0.1:1/typed");
    ui.press(cx, "enter");
    assert!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()).is_none(), "the lit row is not connected");
    ui.look(cx, |w, cx| assert!(w.has_active_dialog(cx), "the form"));
}

#[gpui_kit::test]
fn a_running_scan_shows_in_the_status_bar(cx: &mut TestAppContext) {
    // Phase 21 removed the connection strip and its + (and the + 's dot
    // while scanning); the status bar tells the scan.
    // Known gap from phase 21 (mockup question): no scanning mark on the switcher's "+".
    let ui = boot(cx);
    ui.look(cx, |w, _| assert!(!shown(w, "status-scan")));
    cx.update(|cx| {
        Discovery::global(cx).update(cx, |d, cx| {
            d.hold_sign_ins(true);
            d.begin_simulated(cx);
        })
    });
    ui.look(cx, |w, _| assert!(shown(w, "status-scan"), "the scan's progress in the status bar"));
    cx.update(|cx| Discovery::global(cx).update(cx, |d, cx| d.stop(cx)));
    ui.look(cx, |w, _| assert!(!shown(w, "status-scan")));
}

#[gpui_kit::test]
fn new_connection_opens_the_palette_at_connections(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "secondary-n");
    ui.look(cx, |w, _| assert!(shown(w, "command"), "⌘N opens the palette (at Connections)"));
}

/// An address typed into the palette's Connections list is its first row,
/// and New opens filled in from it: nothing typed is lost. (↵ connects at
/// once, so it isn't pressed here.)
#[gpui_kit::test]
fn an_address_typed_in_the_palettes_connections_is_connected_with(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "secondary-n");
    ui.type_text(cx, "postgres://app:made-up@127.0.0.1:1/shop");
    ui.look(cx, |w, _| {
        assert_eq!(
            w.find("palette-address").label(),
            Some("Connect with this connection string: postgres://app@127.0.0.1:1/shop"),
            "without its password"
        );
    });
    ui.press(cx, "secondary-n");
    ui.look(cx, |w, _| assert!(!shown(w, "command") && shown(w, "address-input"), "New, filled in"));
}

#[gpui_kit::test]
fn the_palettes_new_connection_covers_open_tabs_and_esc_goes_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "secondary-t");
    let tab = ui.front(cx);
    let tabs = ui.tabs(cx).len();
    connected(cx, profile().id);
    pick_new_connection(&ui, cx);
    assert!(covered(&ui, cx));
    ui.look(cx, |w, _| {
        assert_eq!(w.find(part(profile().id, "go")).label(), Some(format!("{PROFILE_NAME}: Go to tab").as_str()));
    });

    // Nothing runs, saves or closes behind the page.
    ui.press(cx, "secondary-enter");
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.run_command(jnana::ShellCommand::RunStatement, window, cx)));
    assert!(ui.run_requests(cx, &tab).is_empty());
    assert!(covered(&ui, cx));
    ui.press(cx, "secondary-w");
    assert!(!covered(&ui, cx), "⌘W closes the page");
    assert_eq!(ui.tabs(cx).len(), tabs, "and no tab");

    pick_new_connection(&ui, cx);
    ui.press(cx, "escape");
    assert!(!covered(&ui, cx));
    assert_eq!(ui.front(cx), tab);
    ui.look(cx, |w, cx| {
        assert!(!shown(w, "start-view"));
        assert!(tab.focus_handle(cx).contains_focused(w, cx), "the keyboard is where it was");
    });
}

fn tell(cx: &mut TestAppContext, trouble: Option<ConnectionsTrouble>) {
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.set_trouble_for_test(trouble, cx)));
    cx.run_until_parked();
}

fn bar_words(ui: &Ui, cx: &mut TestAppContext) -> Option<String> {
    ui.look(cx, |w, _| w.try_find("status-connections").and_then(|b| b.label().map(str::to_string)))
}

#[gpui_kit::test]
fn with_tabs_open_the_status_bar_says_it_and_a_press_shows_the_page(cx: &mut TestAppContext) {
    let ui = boot(cx);
    assert_eq!(bar_words(&ui, cx), None);
    tell(cx, Some(ConnectionsTrouble::NotSaved(FileWhy::DiskFull)));
    assert_eq!(bar_words(&ui, cx).as_deref(), Some("Connections couldn’t be saved"));
    tell(cx, Some(ConnectionsTrouble::SomeUnread { names: vec![Some("Billing".into())] }));
    assert_eq!(bar_words(&ui, cx).as_deref(), Some("1 connection couldn’t be read"));

    ui.click(cx, "status-connections");
    assert!(covered(&ui, cx), "the first page over the tabs");
    ui.look(cx, |w, _| assert!(shown(w, "start-unread-error")));
    assert_eq!(bar_words(&ui, cx), None, "the note says it there");

    ui.press(cx, "escape");
    assert!(bar_words(&ui, cx).is_some());
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.hide_trouble(cx)));
    cx.run_until_parked();
    assert_eq!(bar_words(&ui, cx), None);
}

#[gpui_kit::test]
fn from_no_connection_the_palette_shows_the_page_and_its_connect_leaves_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = profile().id;
    ui.disconnect(cx, saved);
    pick_new_connection(&ui, cx);
    // Its server doesn't answer (port 1), so its button may be Check again:
    // a double click connects whatever the button says.
    let twice = row(saved);
    ui.act(cx, move |window, cx| window.click_with_options(twice, ClickOptions::new().with_count(2), cx));
    ui.look(cx, |w, _| assert!(!shown(w, "start-view")));
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()), Some(saved));

    // From a tab: Go to tab leaves it too.
    connected(cx, saved);
    pick_new_connection(&ui, cx);
    ui.click(cx, part(saved, "go"));
    assert!(!covered(&ui, cx));
}

#[gpui_kit::test]
fn an_agents_step_brings_its_tab_forward_but_never_while_the_user_types(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let open_agent = |cx: &mut TestAppContext| {
        let ws = ui.workspace.clone();
        ui.act(cx, move |window, cx| {
            ws.update(cx, |ws, cx| {
                ws.open_agent_terminal_for_test(profile().id, "Claude Code", true, window, cx);
            })
        });
    };
    pick_new_connection(&ui, cx);
    ui.type_text(cx, "sho");
    open_agent(cx);
    assert!(covered(&ui, cx), "typing: the page stays");
    cx.executor().advance_clock(Duration::from_secs(6));
    open_agent(cx);
    assert!(!covered(&ui, cx), "its tab comes forward");
}

#[gpui_kit::test]
fn a_typed_connection_name_connects_and_only_new_connection_leads_to_the_page(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = profile().id;
    // A name that "New connection…" matches too.
    let east = save(cx, "New connection east", 5488);
    ui.disconnect(cx, saved);
    for open in ["secondary-k", "secondary-n"] {
        ui.press(cx, open);
        ui.type_text(cx, "new connection");
        ui.press(cx, "enter");
        assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()), Some(east), "{open}: ↵ connects it");
        assert!(!covered(&ui, cx));
        ui.look(cx, |w, _| assert!(!shown(w, "start-view"), "no page in between"));
        ui.disconnect(cx, east);
    }
    // Nothing but New connection… matches: ↵ leads to the page.
    ui.press(cx, "secondary-n");
    ui.type_text(cx, "qqqqqq");
    ui.press(cx, "enter");
    ui.look(cx, |w, _| {
        assert!(!shown(w, "command") && shown(w, "start-view"));
        assert!(!shown(w, "address-input"), "the page, not the form");
    });
    forget(cx, &[east]);
}

#[gpui_kit::test]
fn find_dbeaver_shows_only_when_the_scan_could_not_read_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = profile().id;
    ui.disconnect(cx, saved);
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
