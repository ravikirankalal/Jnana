//! Headless test of the session file at startup: what `session.txt` lists
//! comes back when the window opens, without connecting, and the window
//! writes it again as things change. The other test binaries set
//! `JNANA_NO_SESSION` (their windows share one settings folder); this one
//! has a single test, so it can use the file.
//!
//! Run: `cargo test -p jnana --test startup_restore`.

mod common;

use common::*;
use gpui_kit::TestAppContext;
use jnana::restore::{SESSION_FILE, SavedSession, SavedTab};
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
fn the_session_file_comes_back_at_startup_and_is_written_again(cx: &mut TestAppContext) {
    let dir = config_dir().to_path_buf();
    let shop = profile().clone();
    let prod = production();
    jnana_db::Store::at(&dir).save_profiles(&[shop.clone(), prod.clone()]).expect("seed the saved profiles");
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

    let ui = boot(cx);

    // The saved connections come back in order; one no longer saved doesn't.
    let open = ui.workspace.read_with(cx, |ws, _| ws.open_connections());
    assert_eq!(open, vec![shop.id, prod.id]);
    assert_eq!(ui.workspace.read_with(cx, |ws, _| ws.front_connection()), Some(prod.id), "the front one in front");

    // Production in front waits for a click; the other connects on first use.
    for id in [shop.id, prod.id] {
        assert_eq!(ui.workspace.read_with(cx, |ws, cx| ws.connection_state(id, cx)), ConnState::Idle, "nothing connects at launch");
    }

    // Its tabs: the scratch tab first, then the table tab.
    let tabs = ui.tabs(cx);
    assert_eq!(tabs.len(), 2, "scratch + the table");
    assert!(ui.workspace.read_with(cx, |ws, _| ws.is_scratch_tab(&tabs[0])));
    assert_eq!(
        tabs[1].read_with(cx, |t, _| t.table_target().map(|t| (t.schema().to_string(), t.name().to_string()))),
        Some(("public".into(), "orders".into()))
    );

    // The other connection's script came back with its file; the missing one didn't.
    let files: Vec<_> = ui.workspace.read_with(cx, |ws, cx| {
        ws.all_query_tabs().iter().filter_map(|t| t.read(cx).file_path().map(|p| p.to_path_buf())).collect()
    });
    assert_eq!(files.iter().filter(|p| **p == script).count(), 1, "the script, once: {files:?}");
    assert!(!files.contains(&missing), "a file that is gone is skipped");

    // A change writes the file again: closing a connection drops it.
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.request_close_connection(shop.id, window, cx)));
    cx.run_until_parked();
    let saved = SavedSession::parse(&std::fs::read_to_string(dir.join(SESSION_FILE)).unwrap());
    assert_eq!(saved.front, Some(prod.id));
    assert_eq!(saved.connections.iter().map(|c| c.id).collect::<Vec<_>>(), vec![prod.id], "the closed one is gone");
    assert!(
        saved.connections[0].tabs.contains(&SavedTab::Table { schema: "public".into(), name: "orders".into() }),
        "{:?}",
        saved.connections[0].tabs
    );
}
