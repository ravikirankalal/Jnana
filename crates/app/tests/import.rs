//! Headless tests of Import from DBeaver… (last Phase 15 QA, D1 and D2):
//! two DBeaver connections that resolve to one saved connection (Ledger
//! and ledger-dev, one saved Ledger) keep rows, ticks and ids of their own,
//! and the counts say what is imported.

use crate::common::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext};
use jnana::import_dbeaver::ImportDialog;
use jnana_connections::{Discovery, SignInQueue};
use jnana_db::found::{Candidate, ScanEvent, SignIn, SignInKind, SourceRef};
use jnana_db::import::dbeaver::{Imported, PlanRow, Script};
use jnana_db::{ConnectionProfile, Engine, Environment};
use uuid::Uuid;

/// A step 2 row: `name` with plan key `key`, saved as `existing` when
/// Jnana has it.
fn row(name: &str, key: &str, existing: Option<Uuid>) -> PlanRow {
    let mut profile = ConnectionProfile::new(Engine::Postgres);
    profile.name = name.into();
    profile.host = "db.example.internal".into();
    profile.port = 5432;
    profile.database = "ledger".into();
    PlanRow {
        imported: Imported {
            project: "General".into(),
            dbeaver_id: name.into(),
            folder: None,
            description: String::new(),
            profile,
            open_in: None,
            brings: Vec::new(),
            needs_you: Vec::new(),
        },
        key: key.into(),
        existing,
        scripts: 1,
        statements: 2,
        environment: Environment::Development,
    }
}

fn settle(ui: &Ui, cx: &mut TestAppContext) {
    ui.look(cx, |_, _| ());
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    ui.look(cx, |_, _| ());
}

fn label(ui: &Ui, cx: &mut TestAppContext, id: &'static str) -> String {
    ui.look(cx, |w, _| w.find(id).label().unwrap_or_default().to_string())
}

/// A bringing cut short before it was noted goes on: what it had copied is
/// not copied again, though the person has edited it since, and a script that
/// can't be read is counted and holds up no other.
#[gpui_kit::test]
fn what_a_bringing_had_copied_is_not_copied_again(cx: &mut TestAppContext) {
    let _ui = boot(cx);
    let mut p = profile().clone();
    p.id = Uuid::new_v4();
    p.name = "Shop Scripts".into();
    let id = p.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
    let from = std::env::temp_dir().join(format!("jnana-bring-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&from).expect("DBeaver's folder");
    std::fs::write(from.join("a.sql"), "select 1;").expect("a script");
    std::fs::write(from.join("b.sql"), "select 2;").expect("a script");
    let script = |name: &str| Script { path: from.join(name), relative: name.into(), connection: None, modified: None, bytes: 9 };
    let bring = |cx: &mut TestAppContext, scripts: Vec<Script>| {
        let missed: std::rc::Rc<std::cell::Cell<usize>> = Default::default();
        let said = missed.clone();
        cx.update(|cx| {
            let task = jnana::dbeaver::bring(id, Engine::Postgres, scripts, cx);
            cx.spawn(async move |_| said.set(task.await.missed.len())).detach();
        });
        cx.run_until_parked();
        missed.get()
    };
    assert_eq!(bring(cx, vec![script("gone.sql"), script("a.sql")]), 1);
    let folder = cx.update(|cx| jnana_scripts::Scripts::global(cx).read(cx).jnana_folder(id, cx));
    std::fs::write(folder.join("a.sql"), "select 'mine';").expect("edited");
    assert_eq!(bring(cx, vec![script("a.sql"), script("b.sql")]), 0);
    let mut names: Vec<String> = std::fs::read_dir(&folder).expect("the folder").flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["a.sql", "b.sql"], "no second copy of the edited one");
    assert_eq!(std::fs::read_to_string(folder.join("a.sql")).expect("a.sql"), "select 'mine';");

    // Said as missing: a scan drops what is in the folder by hand since, and
    // what a connection that is gone misses. The scan also merges this
    // connection into its twin, and the file stays in its own folder.
    let discovery = cx.update(|cx| jnana_connections::Discovery::global(cx));
    let gone = Uuid::new_v4();
    cx.update(|cx| {
        discovery.update(cx, |d, cx| {
            d.bringing_missed(id, vec![("by-hand.sql".into(), from.join("a.sql"))], cx);
            d.bringing_missed(gone, vec![("c.sql".into(), from.join("a.sql"))], cx);
        })
    });
    std::fs::write(folder.join("by-hand.sql"), "select 3;").expect("copied by hand");
    cx.update(|cx| {
        discovery.update(cx, |d, cx| {
            d.begin_simulated(cx);
            d.apply(jnana_db::found::ScanEvent::Finished, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(jnana_connections::ProfileStore::global(cx).read(cx).profile(id).is_none(), "merged away");
        assert_eq!(discovery.read(cx).missing_scripts(), Vec::new());
    });
}

/// Undo import leaves a connection with typed text whole, its copied scripts
/// and statements too, and takes back the rest.
#[gpui_kit::test]
fn undo_import_leaves_a_connection_with_typed_text_whole(cx: &mut TestAppContext) {
    let _ui = boot(cx);
    let from = std::env::temp_dir().join(format!("jnana-undo-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&from).expect("DBeaver's folder");
    std::fs::write(from.join("a.sql"), "select 1;").expect("a script");
    // A connection as the import made it, with a script it brought.
    let made = |cx: &mut TestAppContext, name: &str| {
        let mut p = profile().clone();
        p.id = Uuid::new_v4();
        p.name = name.into();
        p.database = format!("undo_{}", p.id.simple());
        let id = p.id;
        cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
        let script = Script { path: from.join("a.sql"), relative: "a.sql".into(), connection: None, modified: None, bytes: 9 };
        let brought: std::rc::Rc<std::cell::RefCell<jnana::dbeaver::Brought>> = Default::default();
        let out = brought.clone();
        cx.update(|cx| {
            let task = jnana::dbeaver::bring(id, Engine::Postgres, vec![script], cx);
            cx.spawn(async move |_| *out.borrow_mut() = task.await).detach();
        });
        cx.run_until_parked();
        (id, brought.take())
    };
    let (typed, its) = made(cx, "Typed in");
    let (untouched, other) = made(cx, "Untouched");
    cx.update(|cx| jnana::restore::drafts::write(typed, "select 'typed';", None, cx)).expect("a draft");

    let lines = cx.update(|cx| {
        let mut record = jnana::dbeaver::ImportRecord { profiles: vec![typed, untouched], connections: vec![typed, untouched], ..Default::default() };
        for (id, brought) in [(typed, &its), (untouched, &other)] {
            record.files.extend(brought.files.iter().map(|f| (id, f.clone())));
            record.roots.extend(brought.root.clone());
        }
        let ix = jnana::dbeaver::remember(record, cx);
        jnana::dbeaver::undo(ix, cx)
    });
    cx.run_until_parked();

    assert!(lines.len() == 1 && lines[0].starts_with("Typed in stays"), "{lines:?}");
    assert!(its.files.iter().all(|f| f.is_file()), "its scripts stay");
    assert!(other.files.iter().all(|f| !f.exists()), "the other's go");
    let history = cx.update(|cx| jnana_connections::StatementLog::global(cx).read(cx).history()).expect("a history");
    assert!(history.remove_imported(jnana::dbeaver::FROM, typed).expect("counted") > 0, "its statements stay");
    assert_eq!(history.remove_imported(jnana::dbeaver::FROM, untouched).expect("counted"), 0);
    cx.update(|cx| {
        let store = jnana_connections::ProfileStore::global(cx);
        assert!(store.read(cx).profile(typed).is_some() && store.read(cx).profile(untouched).is_none());
        store.update(cx, |s, cx| s.delete(typed, cx));
    });
}

/// A step 2 row of this computer with a saved password, an account of its
/// own: Jnana tries it. Of its own among the tests too: an account is tried
/// by itself once, noted in the settings folder they share.
fn local(name: &str) -> PlanRow {
    let mut row = row(name, name, None);
    row.imported.profile.host = "localhost".into();
    row.imported.profile.database = name.into();
    row.imported.profile.user = format!("{name}-{}", Uuid::new_v4());
    row.imported.profile.password = "made-up".into();
    row
}

type Answers = Vec<(Uuid, futures::channel::oneshot::Sender<Option<SignIn>>)>;

/// Step 2 with `plan`, its passwords being tried: 4 in flight, each answered
/// by hand, the rest waiting.
fn trying(ui: &Ui, cx: &mut TestAppContext, plan: Vec<PlanRow>) -> (Entity<ImportDialog>, Answers) {
    let view = ui.look(cx, |window, cx| jnana::import_dbeaver::open_plan_for_test(plan, window, cx));
    settle(ui, cx);
    ui.click(cx, "import-back");
    settle(ui, cx);
    ui.click(cx, "import-next");
    settle(ui, cx);
    let answers = view.update(cx, |d, cx| SignInQueue::start_held(d, cx));
    (view, answers)
}

fn signed_in() -> Option<SignIn> {
    Some(SignIn::Ok { user: "jnana".into(), server: "PostgreSQL 16".into() })
}

/// A cancelled import gives back what it never got to try, and what was in
/// flight once it ends (#274): a later scan tries them all.
#[gpui_kit::test]
fn a_cancelled_import_gives_its_tries_back(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let plan: Vec<PlanRow> = ["a", "b", "c", "d", "e", "f"].iter().map(|name| local(name)).collect();
    let rows: Vec<ConnectionProfile> = plan.iter().map(|r| r.imported.profile.clone()).collect();
    let (view, answers) = trying(&ui, cx, plan);
    assert_eq!(answers.len(), 4, "4 at once, e and f wait");
    ui.click(cx, "import-cancel");
    let weak = view.downgrade();
    drop(view);
    settle(&ui, cx);
    assert!(weak.upgrade().is_none(), "the window's dialog is gone");

    let discovery = cx.update(|cx| Discovery::global(cx));
    // Still in flight: no second try beside it.
    cx.update(|cx| discovery.update(cx, |d, _| assert!(!d.claim_sign_in(&rows[0]))));
    for (_, answer) in answers {
        answer.send(signed_in()).expect("the try is still listening");
    }
    cx.run_until_parked();

    let again: Vec<ConnectionProfile> = rows
        .iter()
        .map(|p| {
            let mut found = p.clone();
            found.id = Uuid::new_v4();
            found
        })
        .collect();
    cx.update(|cx| {
        discovery.update(cx, |d, cx| {
            d.hold_sign_ins(true);
            d.begin_simulated(cx);
            for p in &again {
                let found = Candidate {
                    key: jnana_db::found::key(p),
                    profile: p.clone(),
                    sources: vec![SourceRef { place: "pgpass", label: "~/.pgpass".into(), detail: None, has_password: true }],
                    needs_you: Vec::new(),
                    scripts: 0,
                    history: 0,
                };
                d.apply(ScanEvent::Found(found), cx);
            }
            for p in &again {
                assert_eq!(d.sign_in(p.id), SignIn::Trying, "{}", p.user);
            }
        })
    });
}

/// Import pressed with tries in flight: each answer is kept on its
/// connection, whether it comes with the window open or after it closed.
#[gpui_kit::test]
fn importing_in_the_middle_of_a_try_keeps_its_answer(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (view, mut answers) = trying(&ui, cx, vec![local("a"), local("b")]);
    ui.click(cx, "import-go");
    settle(&ui, cx);
    let (first, answer) = answers.remove(0);
    answer.send(signed_in()).expect("in flight");
    cx.run_until_parked();

    ui.act(cx, |window, cx| gpui_kit::component::WindowExt::close_dialog(window, cx));
    let weak = view.downgrade();
    drop(view);
    settle(&ui, cx);
    assert!(weak.upgrade().is_none(), "the window's dialog is gone");
    let (second, answer) = answers.remove(0);
    answer.send(signed_in()).expect("still in flight");
    cx.run_until_parked();

    cx.update(|cx| {
        let discovery = Discovery::global(cx);
        let store = jnana_connections::ProfileStore::global(cx);
        for id in [first, second] {
            assert!(matches!(discovery.read(cx).sign_in(id), SignIn::Ok { .. }));
            let kept = store.read(cx).profile(id).and_then(|p| p.origin.as_ref()).and_then(|o| o.last_sign_in).map(|(kind, _)| kind);
            assert_eq!(kept, Some(SignInKind::Ok));
        }
    });
}

#[gpui_kit::test]
fn two_rows_for_one_saved_connection_keep_their_own_ticks_and_ids(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = Uuid::new_v4();
    // Shown as: Billing, Ledger, ledger-dev, Shop (by name, ignoring case).
    let plan = vec![row("Shop", "shop", None), row("ledger-dev", "ledger", Some(saved)), row("Ledger", "ledger", Some(saved)), row("Billing", "billing", None)];
    let view = ui.look(cx, |window, cx| jnana::import_dbeaver::open_plan_for_test(plan, window, cx));
    settle(&ui, cx);
    // While the window is open a scan brings nothing by itself.
    let claim = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let id = jnana_connections::ProfileStore::global(cx).read(cx).profiles().first().map(|p| p.id);
            let discovery = jnana_connections::Discovery::try_global(cx);
            id.zip(discovery).map(|(id, d)| d.update(cx, |d, cx| d.claim_bringing(id, cx)))
        })
    };
    assert_eq!(claim(cx), Some(false));
    // The user's rule: every row ticked at first, the saved ones too.
    assert_eq!(label(&ui, cx, "import-go"), "Import 4 connections", "every row is ticked");
    assert_eq!(label(&ui, cx, "import-counts"), "4 selected · 2 already saved, their scripts come along · 2 passwords not saved · 0 need you");

    // D2: unticking ledger-dev unticks it only, and the counts follow
    // (QA N3); passwords are counted for the new ones only.
    ui.click(cx, ("import-tick", 2usize));
    settle(&ui, cx);
    ui.look(cx, |w, _| {
        assert!(!w.find_all(("import-tick", 2usize)).iter().any(pressed), "ledger-dev is unticked");
        assert!(w.find_all(("import-tick", 1usize)).iter().any(pressed), "Ledger, with the same key, stays ticked");
    });
    assert_eq!(label(&ui, cx, "import-go"), "Import 3 connections");
    assert_eq!(label(&ui, cx, "import-counts"), "3 selected · 2 already saved, 1 add their scripts · 2 passwords not saved · 0 need you");
    ui.click(cx, ("import-tick", 1usize));
    settle(&ui, cx);
    assert_eq!(label(&ui, cx, "import-go"), "Import 2 connections", "Ledger unticked too");
    assert_eq!(label(&ui, cx, "import-counts"), "2 selected · 2 already saved, nothing added to them · 2 passwords not saved · 0 need you");
    ui.click(cx, ("import-tick", 1usize));
    settle(&ui, cx);

    // D1 and QA N3: step 3 lists what came in: the two new ones, and
    // Ledger as scripts added to the saved one; unticked ledger-dev isn't
    // listed. Each row and Open has an id of its own.
    cx.update(|cx| jnana::import_dbeaver::show_done_for_test(&view, cx));
    settle(&ui, cx);
    ui.look(cx, |w, _| {
        for ix in 0..3usize {
            assert_eq!(w.find_all(("import-done-row", ix)).len(), 1, "row {ix}");
            assert_eq!(w.find_all(("import-open", ix)).len(), 1, "Open {ix}");
        }
        assert!(w.find_all(("import-open", 3usize)).is_empty(), "nothing unticked is listed");
    });
    assert_eq!(label(&ui, cx, "import-done-heading"), "Imported 2 connections · scripts added to 1 already saved");

    // Closed: the next scan brings as usual.
    drop(view);
    ui.act(cx, |window, cx| gpui_kit::component::WindowExt::close_dialog(window, cx));
    settle(&ui, cx);
    assert_eq!(claim(cx), Some(true));
}
