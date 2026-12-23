//! Headless test of launch with "Reopen a connection's tabs" off (phase 30):
//! quitting never asks about untitled text, so its draft still comes back;
//! the other tabs don't. It reads the session file, which the `app` binary's
//! tests switch off, so it is a binary of its own with a single test.
//!
//! Run: `cargo test -p jnana --test reopen_off`.

mod common;

use common::*;
use gpui_kit::TestAppContext;
use jnana::restore::SESSION_FILE;

const DRAFT: &str = "SELECT 'typed, never saved';";

#[gpui_kit::test]
fn untitled_text_comes_back_with_reopening_off(cx: &mut TestAppContext) {
    let dir = config_dir().to_path_buf();
    let id = profile().id;
    // SAFETY: before any App of this process reads it, and the only test here.
    unsafe { std::env::remove_var("JNANA_NO_SESSION") };
    let store = jnana_db::Store::at(&dir);
    store.save_preferences(&jnana_db::Preferences { reopen_tabs: false, ..Default::default() }).expect("turn reopening off");
    let drafts = dir.join("drafts").join(id.to_string());
    std::fs::create_dir_all(&drafts).unwrap();
    let draft = drafts.join("kept.sql");
    std::fs::write(&draft, DRAFT).unwrap();
    let session = format!("front {id}\nconnection {id}\ntable {id} public\torders\ndraft {id} {}\n", draft.display());
    std::fs::write(dir.join(SESSION_FILE), session).unwrap();

    // Not reset: the preference written above is the one in force.
    let ui = boot_bare(cx, false);

    let tabs = ui.tabs(cx);
    let texts: Vec<String> = tabs.iter().map(|t| t.read_with(cx, |q, cx| q.sql(cx))).collect();
    assert!(texts.iter().any(|t| t == DRAFT), "the draft is back: {texts:?}");
    assert!(tabs.iter().all(|t| t.read_with(cx, |q, _| q.table_target().is_none())), "the other tabs are not");
    assert!(draft.is_file(), "kept until something replaces it");
}
