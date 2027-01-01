//! Headless UI tests for phase 4 batch C: the Activity pane read by cursor
//! (C3, 7.2), typed intents (7.3) and the engine labels read from
//! capabilities. No database: runs are replayed and
//! the log is written directly (see `common`).
//!
//! Run: `cargo test -p jnana --test app batch_c::`.


use crate::common::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::TestAppContext;
use jnana_connections::StatementLog;
use jnana_ui::intent::{Intent, TabTarget};

#[gpui_kit::test]
fn intents_navigate_from_one_place(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let table = ui.open_table(cx, "public", "orders");
    // A new query tab, then Go to tab brings the table tab back.
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| {
        ws.update(cx, |ws, cx| {
            ws.handle_intent(&Intent::OpenSql { connection: profile().id, sql: "SELECT 1".into(), run: false }, window, cx)
        })
    });
    assert_ne!(ui.front(cx).entity_id(), table.entity_id());
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&Intent::GoToTab(TabTarget::LastTableTab), window, cx)));
    assert_eq!(ui.front(cx).entity_id(), table.entity_id(), "Go to tab");
    // Insert column name never reaches a table tab (phase 22: no editor)...
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&Intent::InsertText("status".into()), window, cx)));
    assert!(!table.read_with(cx, |t, cx| t.sql(cx)).contains("status"));
    // ...and reaches the front query tab's editor.
    ui.click(cx, "navigate-back");
    let query = ui.front(cx);
    assert_ne!(query.entity_id(), table.entity_id());
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&Intent::InsertText("status".into()), window, cx)));
    assert!(query.read_with(cx, |t, cx| t.sql(cx)).contains("status"));
    // Hide details closes the inspector.
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.handle_intent(&Intent::HideDetails, window, cx)));
    ui.look(cx, |w, _| assert!(!shown(w, "inspector")));
}

#[gpui_kit::test]
fn session_ids_read_the_engines_noun(cx: &mut TestAppContext) {
    let _ui = boot(cx);
    use jnana_db::Engine;
    assert_eq!(jnana_connections::session_id_label(Engine::Postgres, "48213").as_ref(), "pid 48213");
    assert_eq!(jnana_connections::session_id_label(Engine::MySql, "12").as_ref(), "thread 12");
    assert_eq!(jnana_connections::session_id_label(Engine::Oracle, "123,45").as_ref(), "SID 123,45");
}

#[gpui_kit::test]
fn an_activity_row_with_values_has_copy_as_literal_sql(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let tab = ui.front(cx);
    // Phase 23: the tab's Activity keeps the rows its own runs logged, which
    // carry its tag (a run's `RunRequest::tab`, its entity id). A Tracer
    // outside a run tags nothing, so the rows are logged as the run would.
    let tag = tab.entity_id().as_u64();
    let (plain, bound) = cx.update(|cx| {
        let log = StatementLog::global(cx).read(cx).activity().clone();
        let row = |sql: &str, binds: Option<jnana_db::BoundStatement>| jnana_db::ActivityEntry {
            at: chrono::Local::now(),
            connection: "shop".into(),
            origin: jnana_db::Origin::User,
            sql: sql.into(),
            status: Ok("1 row".into()),
            binds: binds.map(std::sync::Arc::new),
            engine: Some(jnana_db::Engine::Postgres),
            tab: Some(tag),
            ..Default::default()
        };
        let plain = log.push(row("SELECT 1", None));
        let stmt = jnana_db::BoundStatement {
            sql: "UPDATE public.orders SET status = $1 WHERE id = $2".into(),
            binds: vec![
                jnana_db::Bind::new("status", "text", Some("cancelled".into())),
                jnana_db::Bind::new("id", "int8", Some("10".into())),
            ],
        };
        let bound = log.push(row(&stmt.sql.clone(), Some(stmt)));
        (plain, bound)
    });
    cx.executor().advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    ui.act(cx, move |window, cx| tab.update(cx, |t, cx| t.show_activity(window, cx)));
    ui.look(cx, |w, _| assert!(shown(w, "activity-log")));
    // A right-click on a block opens its commands.
    let block = |seq: u64| gpui_kit::SharedString::from(format!("log-{seq}"));
    ui.act(cx, move |w, cx| w.right_click(block(plain), cx));
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Copy statement"), "the block's commands"));
    ui.look(cx, |w, _| assert!(!has_visible_label(w, "Copy as literal SQL"), "nothing literal on a block without values (C3)"));
    ui.press(cx, "escape");
    ui.act(cx, move |w, cx| w.right_click(block(bound), cx));
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Copy as literal SQL"), "the bound block's commands"));
    ui.click_label(cx, "Copy as literal SQL");
    assert_eq!(ui.clipboard(cx).as_deref(), Some("UPDATE public.orders SET status = 'cancelled' WHERE id = 10"));
}

#[gpui_kit::test]
fn the_inspector_follows_the_connection_in_front(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let first = profile().id;
    // The first connection's table, inspected from the tree.
    let inspector = ui.workspace.read_with(cx, |ws, _| ws.inspector().clone());
    inspector.update(cx, |i, cx| i.show(first, "public".into(), "customers".into(), cx));
    // A second connection with nothing selected: its tab shows nothing of the first's.
    let mut other = jnana_db::ConnectionProfile::new(jnana_db::Engine::MySql);
    other.name = "shop (mariadb)".into();
    other.host = "127.0.0.1".into();
    other.port = 1;
    let second = other.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(other, cx)));
    cx.run_until_parked();
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.open_connection(second, window, cx)));
    assert_eq!(inspector.read_with(cx, |i, _| i.object().cloned()), None, "not the first connection's customers");
    // Back on the first connection: its table tab context returns (none here), nothing stale either.
    let ws = ui.workspace.clone();
    ui.act(cx, move |window, cx| ws.update(cx, |ws, cx| ws.open_connection(first, window, cx)));
    assert!(inspector.read_with(cx, |i, _| i.object().is_none_or(|o| o.0 == first)));
}
