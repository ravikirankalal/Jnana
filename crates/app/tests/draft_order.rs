//! Headless test of the order a draft and the session file are written in, so
//! that a crash between leaves the text somewhere: an older draft goes only
//! once the session file stops naming it. It needs the session file, which
//! the other binaries turn off, so this one has a single test.
//!
//! Not here: what comes back after a quit (`close_connection.rs`,
//! `reopen_tabs.rs`).
//!
//! Run: `cargo test -p jnana --test draft_order`.

mod common;

use common::*;
use gpui_kit::TestAppContext;
use jnana::restore::SESSION_FILE;

/// The drafts the session file names now.
fn named() -> Vec<std::path::PathBuf> {
    let text = std::fs::read_to_string(config_dir().join(SESSION_FILE)).unwrap_or_default();
    text.lines().filter_map(|l| l.strip_prefix("draft ")?.split_once(' ').map(|(_, path)| path.into())).collect()
}

#[gpui_kit::test]
fn an_older_draft_goes_only_once_the_session_file_stops_naming_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    // SAFETY: this binary's only test, and no other thread reads it here.
    unsafe { std::env::remove_var("JNANA_NO_SESSION") };
    let id = profile().id;
    let session = config_dir().join(SESSION_FILE);
    // Drafts alone, as quitting writes them; the session file is written here
    // only when a draft is replaced (quitting writes it again right after).
    let keep = |ui: &Ui, cx: &mut TestAppContext| ui.act(cx, |_, cx| _ = ui.workspace.update(cx, |ws, cx| ws.keep_drafts_for_leaving(cx)));
    // "Ask where to save": untitled text is kept as a draft, never a file.
    cx.update(|cx| jnana_scripts::Scripts::global(cx).update(cx, |s, cx| s.set_save_new_mode(jnana_scripts::SaveNewMode::Ask, cx)));

    // An untitled tab's text, quit over twice and cancelled: the second draft
    // replaces the first, and the session file names it.
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_sql_tab(id, "SELECT 'kept';".into(), window, cx)));
    keep(&ui, cx);
    keep(&ui, cx);
    let [first] = named().try_into().expect("one draft named");
    assert!(first.is_file());

    // The session file can't be written: the older draft stays.
    std::fs::remove_file(&session).unwrap();
    std::fs::create_dir(&session).unwrap();
    keep(&ui, cx);
    assert!(first.is_file(), "still the only one a session could name");
    std::fs::remove_dir(&session).unwrap();

    // A file changed on disk, its text held in a draft; Reload chooses.
    let path = config_dir().join(format!("draft-order-{}.sql", uuid::Uuid::new_v4()));
    std::fs::write(&path, "SELECT 1;").unwrap();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.open_script(id, &path, window, cx)));
    let tab = ui.front(cx);
    ui.type_text(cx, " -- mine");
    cx.update(|cx| tab.update(cx, |t, cx| t.simulate_changed_on_disk("SELECT 2;", cx)));
    cx.run_until_parked();
    keep(&ui, cx);
    let held = named().into_iter().find(|p| std::fs::read_to_string(p).is_ok_and(|t| t.contains("mine"))).expect("the held draft is named");

    ui.click(cx, "disk-reload");
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    assert!(!named().contains(&held), "the session file lets go of it");
    assert!(!held.exists(), "then it goes");

    // Closing the connection writes new drafts: while the session file can't
    // be written, the one it names stays.
    let untitled = named().into_iter().find(|p| std::fs::read_to_string(p).is_ok_and(|t| t.contains("kept"))).expect("the untitled draft is named");
    std::fs::remove_file(&session).unwrap();
    std::fs::create_dir(&session).unwrap();
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.request_close_connection(id, window, cx)));
    cx.run_until_parked();
    assert!(!ui.workspace.read_with(cx, |ws, _| ws.open_connections()).contains(&id), "closed");
    assert!(untitled.is_file(), "still the one the session could name");
    std::fs::remove_dir(&session).unwrap();
}
