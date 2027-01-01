//! Headless test of the session file at startup (phase 21, replacing
//! 11f's start view): the saved connections `session.txt` lists come back
//! with the current one in front, and nothing connects. The other test binaries set
//! `JNANA_NO_SESSION` (their windows share one settings folder); this one
//! has a single test, so it can use the file.
//!
//! Run: `cargo test -p jnana --test startup_restore`.

mod common;

use common::*;
use gpui_kit::TestAppContext;
use jnana::restore::SESSION_FILE;
use jnana::workspace::SidebarView;
use jnana_db::{ConnectionProfile, Engine, Environment};
use jnana_ui::status::ConnState;
use uuid::Uuid;

/// A saved Production connection beside the fixture's.
fn production() -> ConnectionProfile {
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = "nfs-prod".into();
    p.host = "127.0.0.1".into();
    p.port = 1;
    p.database = "shop".into();
    p.environment = Some(Environment::Production);
    p
}

#[gpui_kit::test]
fn relaunch_brings_back_the_listed_connections_and_connects_nothing(cx: &mut TestAppContext, next: &mut TestAppContext, third: &mut TestAppContext) {
    let dir = config_dir().to_path_buf();
    let shop = profile().clone();
    let prod = production();
    jnana_db::Store::at(&dir).with_password_storage(jnana_db::store::PasswordStorage::File).save_profiles(&[shop.clone(), prod.clone()]).expect("seed the saved profiles");
    // SAFETY: before any App of this process reads it, and the only test here.
    unsafe { std::env::remove_var("JNANA_NO_SESSION") };

    let script = dir.join(format!("restore-{}.sql", Uuid::new_v4().simple()));
    std::fs::write(&script, "SELECT 1;").unwrap();
    let missing = dir.join("gone-since.sql");
    let unknown = Uuid::new_v4();
    // An earlier version's scratch tab was open too.
    let old = dir.join("scratch").join(format!("{}.sql", shop.id));
    std::fs::create_dir_all(dir.join("scratch")).unwrap();
    std::fs::write(&old, "SELECT 'from scratch';").unwrap();
    let text = format!(
        "front {prod}\n\
         connection {shop}\n\
         file {shop} {script}\n\
         file {shop} {missing}\n\
         file {shop} {old}\n\
         connection {unknown}\n\
         file {unknown} {script}\n\
         connection {prod}\n\
         table {prod} public\torders\n\
         panels {prod} scripts 0 1\n\
         a line from a newer version\n",
        prod = prod.id,
        shop = shop.id,
        script = script.display(),
        missing = missing.display(),
        old = old.display(),
    );
    std::fs::write(dir.join(SESSION_FILE), text).unwrap();

    let ui = boot_bare(cx, true);
    cx.run_until_parked();

    // The scratch file became a script, and the session names that now.
    let kept = std::fs::read_to_string(dir.join(SESSION_FILE)).unwrap();
    assert!(!old.exists(), "moved");
    assert!(kept.contains("scratch.sql") && !kept.contains(&old.display().to_string()), "{kept}");

    // Phase 21 (contract: restore after restart): the saved connections the
    // file lists come back, in order, with the current one in front; one
    // Jnana doesn't know is skipped. Production in front waits for a click,
    // and the other waits, held: nothing connects.
    let open = ui.workspace.read_with(cx, |ws, _| ws.open_connections());
    assert_eq!(open, vec![shop.id, prod.id], "the listed saved connections reopen, the unknown one doesn't");
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()), Some(prod.id), "the current one in front");
    for id in [shop.id, prod.id] {
        assert_eq!(ui.workspace.read_with(cx, |ws, cx| ws.connection_state(id, cx)), ConnState::Idle, "nothing connects at launch");
    }
    assert!(ui.workspace.read_with(cx, |ws, cx| ws.shows_restore_card(cx)), "Production in front asks before connecting");
    ui.look(cx, |w, _| assert!(!shown(w, "start-view"), "the restored connections, not the start view"));
    // The panels of the connection in front come back as they were left.
    let panels = |ws: &jnana::Workspace, cx: &gpui_kit::App| (ws.shown_sidebar_view(cx), ws.is_sidebar_visible(), ws.is_inspector_visible());
    assert_eq!(ui.workspace.read_with(cx, panels), (SidebarView::Scripts, false, true));

    // A change is kept for the next start.
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.run_command(jnana::ShellCommand::ShowDatabaseView, window, cx)));
    let again = boot_bare(next, false);
    assert_eq!(again.workspace.read_with(next, panels), (SidebarView::Database, true, true));

    // Only a blank tab was open: nothing of it is saved, its panel is.
    for (line, view) in [("scripts", SidebarView::Scripts), ("agent-chosen", SidebarView::Agent)] {
        let text = format!("front {id}\nconnection {id}\npanels {id} {line} 1 0\n", id = shop.id);
        std::fs::write(dir.join(SESSION_FILE), text).unwrap();
        let blank = boot_bare(third, false);
        assert_eq!(blank.workspace.read_with(third, panels), (view, true, false), "{line}");
    }
}
