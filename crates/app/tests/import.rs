//! Headless tests of Import from DBeaver… (last Phase 15 QA, D1 and D2):
//! two DBeaver connections that resolve to one saved connection (Ledger
//! and ledger-dev, one saved Ledger) keep rows, ticks and ids of their own,
//! and the counts say what is imported.

use crate::common::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use jnana_db::import::dbeaver::{Imported, PlanRow};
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

#[gpui_kit::test]
fn two_rows_for_one_saved_connection_keep_their_own_ticks_and_ids(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let saved = Uuid::new_v4();
    // Shown as: Billing, Ledger, ledger-dev, Shop (by name, ignoring case).
    let plan = vec![row("Shop", "shop", None), row("ledger-dev", "ledger", Some(saved)), row("Ledger", "ledger", Some(saved)), row("Billing", "billing", None)];
    let view = ui.look(cx, |window, cx| jnana::import_dbeaver::open_plan_for_test(plan, window, cx));
    settle(&ui, cx);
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
}
