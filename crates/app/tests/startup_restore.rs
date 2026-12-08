//! Headless test of the session file at startup (phase 11f): relaunch
//! always shows the start view; what `session.txt` lists does not reopen,
//! and nothing connects. The other test binaries set
//! `JNANA_NO_SESSION` (their windows share one settings folder); this one
//! has a single test, so it can use the file.
//!
//! Run: `cargo test -p jnana --test startup_restore`.

mod common;

use common::*;
use gpui_kit::TestAppContext;
use jnana::restore::SESSION_FILE;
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
fn relaunch_shows_the_start_view_whatever_the_session_file_lists(cx: &mut TestAppContext) {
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
    let text = format!(
        "front {prod}\n\
         connection {shop}\n\
         file {shop} {script}\n\
         file {shop} {missing}\n\
         connection {unknown}\n\
         file {unknown} {script}\n\
         connection {prod}\n\
         table {prod} public\torders\n\
         a line from a newer version\n",
        prod = prod.id,
        shop = shop.id,
        script = script.display(),
        missing = missing.display(),
    );
    std::fs::write(dir.join(SESSION_FILE), text).unwrap();

    let ui = boot_bare(cx, true);

    // Nothing reopens and nothing connects: the start view.
    let open = ui.workspace.read_with(cx, |ws, _| ws.open_connections());
    assert!(open.is_empty(), "no connection reopens at launch: {open:?}");
    for id in [shop.id, prod.id] {
        assert_eq!(ui.workspace.read_with(cx, |ws, cx| ws.connection_state(id, cx)), ConnState::Idle, "nothing connects at launch");
    }
    ui.look(cx, |w, _| assert!(shown(w, "start-view"), "relaunch shows the start view"));
}
