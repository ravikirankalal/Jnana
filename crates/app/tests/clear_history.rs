//! Headless test of Preferences › History › Clear history…: the menu asks
//! first; Cancel keeps everything, Clear removes one connection's history
//! or everyone's. Its own binary: clearing all would empty the History
//! the other tests of a binary share.
//!
//! Run: `cargo test -p jnana --test app clear_history::`.


use crate::common::*;
use gpui_kit::TestAppContext;
use uuid::Uuid;

/// A second saved connection, so the menu lists two.
fn add_connection(cx: &mut TestAppContext, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    cx.update(|cx| {
        let mut p = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
        p.id = id;
        p.name = name.into();
        p.host = "127.0.0.1".into();
        p.port = 1;
        p.database = "crm".into();
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    id
}

/// Opens Clear history… and picks `item` from its menu: the confirmation is up.
fn ask_to_clear(ui: &Ui, cx: &mut TestAppContext, item: &str) {
    ui.click(cx, "history-clear");
    ui.click_label(cx, item);
    ui.look(cx, |w, _| assert!(shown(w, "ok") && shown(w, "cancel"), "{item} asks first"));
}

#[gpui_kit::test]
fn clear_history_asks_then_clears_one_connection_or_all(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let shop = profile().id;
    let other_name = format!("crm-{}", Uuid::new_v4().simple());
    let other = add_connection(cx, &other_name);
    let history = seed_history(&ui, cx, shop, &SAMPLE_HISTORY);
    seed_history(&ui, cx, other, &SAMPLE_HISTORY[..2]);
    let count = |id: Uuid| history.recent(Some(id), 1000).len();
    let (shop_runs, other_runs) = (count(shop), count(other));
    assert!(shop_runs > 0 && other_runs > 0, "seeded");

    ui.press(cx, "secondary-,");
    ui.click(cx, "pref-History");

    // Cancel keeps everything.
    ask_to_clear(&ui, cx, "All connections…");
    ui.click(cx, "cancel");
    cx.run_until_parked();
    history.flush();
    assert_eq!((count(shop), count(other)), (shop_runs, other_runs), "Cancel clears nothing");
    ui.look(cx, |w, _| assert!(shown(w, "pref-done"), "and Preferences stays open"));

    // One connection: only its runs go.
    ask_to_clear(&ui, cx, &format!("{other_name}…"));
    ui.click(cx, "ok");
    cx.run_until_parked();
    history.flush();
    assert_eq!(count(other), 0, "{other_name}'s history is cleared");
    assert_eq!(count(shop), shop_runs, "the other connection's is kept");

    // All connections.
    ask_to_clear(&ui, cx, "All connections…");
    ui.click(cx, "ok");
    cx.run_until_parked();
    history.flush();
    assert_eq!(count(shop), 0, "everyone's history is cleared");
    assert!(history.recent(None, 1000).is_empty());
}
