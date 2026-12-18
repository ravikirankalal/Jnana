//! Headless UI tests for phase 4 batch C: Review with bound values (C2),
//! the Activity pane read by cursor (C3, 7.2), typed intents (7.3) and the
//! engine labels read from capabilities. No database: runs are replayed and
//! the log is written directly (see `common`).
//!
//! Run: `cargo test -p jnana --test app batch_c::`.


use std::time::Instant;

use crate::common::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use jnana_connections::StatementLog;
use jnana_query::{QueryTab, ReviewPanel, ReviewView};
use jnana_ui::intent::{Intent, TabTarget};

fn orders(stmt: usize) -> Vec<jnana_db::StreamEvent> {
    rows(
        stmt,
        "SELECT * FROM public.orders LIMIT 100",
        &[("id", "int8"), ("status", "text"), ("total", "numeric")],
        &[&[Some("10"), Some("paid"), Some("1068.81")], &[Some("25"), Some("shipped"), Some("748.52")]],
        false,
    )
}

/// A table tab on public.orders in edit mode with its first row deleted,
/// and the Review dialog open.
fn review(ui: &Ui, cx: &mut TestAppContext) -> (Entity<QueryTab>, Entity<ReviewPanel>) {
    let tab = ui.open_table(cx, "public", "orders");
    ui.replay(cx, &tab, 1, orders(0));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    let c = controls.clone();
    ui.act(cx, move |window, cx| c.update(cx, |c, cx| c.edit_for_test(vec!["id".into()], window, cx)));
    let c = controls.clone();
    ui.act(cx, move |_, cx| c.update(cx, |c, cx| c.delete_first_row_for_test(cx)));
    let c = controls.clone();
    ui.act(cx, move |window, cx| c.update(cx, |c, cx| c.review(window, cx)));
    let panel = controls.read_with(cx, |c, _| c.review_panel()).expect("the Review dialog is open");
    (tab, panel)
}

#[gpui_kit::test]
fn review_shows_sql_and_values_then_the_literal_preview(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (_, panel) = review(&ui, cx);
    // SQL and values: what runs, the values named under each statement.
    let bound = panel.read_with(cx, |p, _| p.text(ReviewView::SqlAndValues)).unwrap();
    assert_eq!(bound, "BEGIN;\nDELETE FROM public.orders WHERE id = $1;\n-- $1 id = 10\nCOMMIT;");
    ui.look(cx, |w, _| {
        assert!(shown(w, "review-sql"));
        assert!(!shown(w, "review-bind-error"));
    });
    // Literal SQL: today's script, for copying.
    ui.act(cx, {
        let panel = panel.clone();
        move |_, cx| panel.update(cx, |p, cx| p.set_view(ReviewView::Literal, cx))
    });
    let literal = panel.read_with(cx, |p, _| p.text(ReviewView::Literal)).unwrap();
    assert_eq!(literal, "BEGIN;\nDELETE FROM public.orders WHERE id = 10;\nCOMMIT;");
    // Copy copies the tab shown and reads "Copied".
    ui.click(cx, "review-copy");
    assert_eq!(ui.clipboard(cx).as_deref(), Some(literal.as_str()));
    assert!(panel.read_with(cx, |p, _| p.copied()));
    ui.look(cx, |w, _| assert!(shown(w, "review-copied")));
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
    assert!(!panel.read_with(cx, |p, _| p.copied()), "Copy comes back after two seconds");
}

#[gpui_kit::test]
fn apply_hands_on_the_plan_review_showed(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (_, panel) = review(&ui, cx);
    let shown_plan = panel.read_with(cx, |p, _| p.plan().cloned()).unwrap();
    ui.click(cx, "review-apply");
    let applied = jnana_query::test_support::applied_plans();
    assert_eq!(applied.last(), Some(&shown_plan), "the same plan, not a rebuilt one");
}

#[gpui_kit::test]
fn a_value_that_cant_be_bound_stops_review(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let err = jnana_db::BindError::NotANumber { column: "AMOUNT".into(), value: "1,5".into() };
    let panel = ui.workspace.update(cx, |_, cx| {
        cx.new(|_| ReviewPanel::new(jnana_db::Engine::Oracle, "1 change", Err(err), jnana_db::LiteralStyle::default()))
    });
    panel.read_with(cx, |p, _| {
        assert_eq!(
            p.bind_error().as_deref(),
            Some("AMOUNT needs a number, so these changes weren’t applied. Fix the value in the grid and review again.")
        );
        assert!(p.plan().is_none(), "Apply has nothing to run");
        assert!(p.text(ReviewView::SqlAndValues).is_none(), "no SQL in place of the error");
    });
}

/// Logs `n` statements as the user's, as a session's tracer would.
fn log(cx: &mut TestAppContext, n: usize) {
    cx.update(|cx| {
        let tracer = jnana_db::Tracer::new(StatementLog::global(cx).read(cx).activity().clone(), "shop".into(), None);
        for i in 0..n {
            tracer.record(jnana_db::Origin::User, &format!("SELECT {i}"), Instant::now(), Ok("1 row".into()));
        }
    });
    cx.executor().advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn activity_reads_only_what_it_has_not_seen_and_only_when_shown(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let made = std::rc::Rc::new(std::cell::RefCell::new(None));
    let slot = made.clone();
    ui.act(cx, move |window, cx| *slot.borrow_mut() = jnana_ui::panes::activity(window, cx));
    let pane = made.borrow_mut().take().expect("the app registers the Activity pane");
    let view = pane.view.downcast::<jnana_activity::ActivityView>().expect("an Activity view");
    let reads = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.reads());
    let first = reads(cx);
    // Not drawn: three appends read nothing yet.
    log(cx, 3);
    assert_eq!(reads(cx), first, "a pane nobody shows reads nothing");
    // Another pane being drawn changes nothing for this one. Phase 23: the
    // front tab's own Activity is the docked panel its bottom line's toggle
    // opens. It keeps only rows the tab's own runs logged, so these three
    // (logged outside any run, no tab tag) are not among its rows; what
    // matters here is that drawing it leaves the standalone pane unread.
    let tab = ui.front(cx);
    ui.act(cx, move |window, cx| tab.update(cx, |t, cx| t.toggle_docked(window, cx)));
    ui.look(cx, |w, _| assert!(shown(w, "table-activity")));
    cx.run_until_parked();
    // The badge counts the log whether or not a pane was drawn.
    assert_eq!(cx.update(|cx| (pane.count)(cx)), 3);
    // The standalone pane is still not drawn: more appends read nothing.
    log(cx, 1);
    assert_eq!(reads(cx), first, "never drawn: never read");
    assert_eq!(cx.update(|cx| (pane.count)(cx)), 4);
    // Clear resets every view.
    cx.update(|cx| StatementLog::global(cx).update(cx, |l, cx| l.clear(cx)));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, cx| v.count(cx)), 0);
}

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
    cx.update(|cx| {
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
        log.push(row("SELECT 1", None));
        let stmt = jnana_db::BoundStatement {
            sql: "UPDATE public.orders SET status = $1 WHERE id = $2".into(),
            binds: vec![
                jnana_db::Bind::new("status", "text", Some("cancelled".into())),
                jnana_db::Bind::new("id", "int8", Some("10".into())),
            ],
        };
        log.push(row(&stmt.sql.clone(), Some(stmt)));
    });
    cx.executor().advance_clock(std::time::Duration::from_millis(16));
    cx.run_until_parked();
    ui.act(cx, move |window, cx| tab.update(cx, |t, cx| t.toggle_docked(window, cx)));
    ui.look(cx, |w, _| assert!(shown(w, "table-activity")));
    // Newest first: row 0 is the bound UPDATE, row 1 the plain SELECT. Each
    // query is a QueryRow; its ⋯ opens the row's menu (as right-click does).
    let more = |row: usize| gpui_kit::ElementId::from(("activity-more", row));
    ui.act(cx, move |w, cx| w.within("table-activity").click(more(1), cx));
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Copy SQL"), "the row's menu"));
    ui.look(cx, |w, _| assert!(!has_visible_label(w, "Copy as literal SQL"), "nothing literal on a row without values (C3)"));
    ui.press(cx, "escape");
    ui.act(cx, move |w, cx| w.within("table-activity").click(more(0), cx));
    ui.look(cx, |w, _| assert!(has_visible_label(w, "Copy as literal SQL"), "the bound row's menu"));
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
