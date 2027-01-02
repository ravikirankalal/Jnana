//! Agent activity across a restart: what was in the panel comes back from
//! History, ended and in true words, without values, and goes with History's
//! own controls. A restart here is what it does to memory: the record is
//! written, then forgotten (`restart_for_test`).
//!
//! Each test uses a connection of its own: the suite shares one History.
//!
//! Run: `cargo test -p jnana --test app agent_kept::`.

use crate::common::*;
use gpui_kit::TestAppContext;
use jnana::agent_steps::{AgentState, AgentSteps, Entry, LOST_CARD, LOST_WAITING, QUIT_RUNNING, QUIT_WAITING, Told};
use jnana_terminal::RunBy;
use jnana_ui::HistoryCleared;
use uuid::Uuid;

const AGENT: &str = "Claude Code";
const SQL: &str = "select * from customers where email = 'secret@example.com'";

/// A boot with keeping on, and a saved connection no other test uses.
fn kept(cx: &mut TestAppContext) -> (Ui, Uuid) {
    let ui = boot(cx);
    let id = Uuid::new_v4();
    cx.update(|cx| {
        let mut p = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
        p.id = id;
        p.name = format!("kept-{}", id.simple());
        p.host = "127.0.0.1".into();
        p.port = 1;
        p.database = "shop".into();
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
        AgentSteps::global(cx).update(cx, |s, _| s.set_keeping_for_test(true));
    });
    (ui, id)
}

fn history(ui: &Ui, cx: &mut TestAppContext) -> std::sync::Arc<jnana_db::History> {
    seed_history(ui, cx, Uuid::new_v4(), &[])
}

fn step(n: u32, title: &str, sql: Option<&str>) -> Entry {
    Entry {
        step: Some(n),
        by: RunBy::Agent,
        actor: Some(AGENT.into()),
        agent_name: Some("RaviBot".into()),
        title: title.into(),
        reason: "see who it is".into(),
        sql: sql.map(Into::into),
        ..Entry::default()
    }
}

/// A finished step with what the agent was told, values and all.
fn add_done(id: Uuid, n: u32, cx: &mut TestAppContext) {
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            let told = Told { sub: String::new(), answer: r#"{"status":"ok","rows":[["secret@example.com"]]}"#.into(), at: chrono::Local::now(), failed: false };
            let n = s.next_step(id).max(n);
            s.push_told(id, step(n, SQL, Some(SQL)), told, cx);
        })
    });
    cx.run_until_parked();
}

/// Quit, start, and show the connection's panel.
fn restart(id: Uuid, cx: &mut TestAppContext) {
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.restart_for_test(true, cx);
            s.ensure(id, &[], &[], cx);
        })
    });
    cx.run_until_parked();
}

fn entries(id: Uuid, cx: &mut TestAppContext) -> Vec<Entry> {
    cx.update(|cx| AgentSteps::global(cx).read(cx).entries(id).to_vec())
}

#[gpui_kit::test]
fn the_rows_come_back_without_values_and_count_as_nothing_new(cx: &mut TestAppContext) {
    let (ui, id) = kept(cx);
    let history = history(&ui, cx);
    history
        .record(jnana_db::HistoryEntry {
            at: chrono::Local::now(),
            connection: id,
            sql: SQL.into(),
            elapsed: std::time::Duration::from_millis(3),
            summary: "1 row".into(),
            ok: true,
            file: None,
        })
        .expect("record the run");
    add_done(id, 1, cx);
    restart(id, cx);

    let rows = entries(id, cx);
    let row = rows.first().expect("the row is back");
    assert_eq!((row.step, row.reason.as_str(), row.agent_name.as_deref()), (Some(1), "see who it is", Some("RaviBot")));
    assert_eq!(row.sql.as_deref(), Some(SQL), "its statement is read from History");
    assert!(row.tab.is_none() && row.file.is_none(), "no link to what isn't there");
    history.flush();
    let stored = history.activity(id).unwrap();
    assert!(stored.iter().all(|r| !r.data.contains("secret")), "no SQL or values of its own: {stored:?}");
    cx.update(|cx| {
        let steps = AgentSteps::global(cx);
        let s = steps.read(cx);
        assert_eq!(s.restored(id), 1);
        let facts = s.facts(id);
        assert!(facts.last_step.is_none() && facts.step_times.is_empty() && facts.waiting_since.is_none());
        assert_eq!(s.state(id), AgentState::default());
        assert!(!s.has(id), "no agent worked there since the start");
    });

    // A session that goes on, goes on in the same list.
    add_done(id, 0, cx);
    let rows = entries(id, cx);
    assert_eq!(rows.iter().map(|e| e.step).collect::<Vec<_>>(), [Some(1), Some(2)]);
}

#[gpui_kit::test]
fn what_was_running_or_waiting_comes_back_ended(cx: &mut TestAppContext) {
    let (_ui, id) = kept(cx);
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.push(id, step(1, "Ran a statement", None), cx);
            s.set_state(id, AgentState::Working("Running a statement".into()), cx);
        })
    });
    cx.run_until_parked();
    restart(id, cx);
    assert_eq!(entries(id, cx)[0].outcome.as_deref(), Some(QUIT_RUNNING));

    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.push(id, Entry { tag: Some("waiting".into()), ..step(2, "Asked to update orders", None) }, cx);
            s.set_state(id, AgentState::WaitingOk("It wants to update 3 rows".into()), cx);
        })
    });
    cx.run_until_parked();
    restart(id, cx);
    let rows = entries(id, cx);
    assert_eq!(rows[1].outcome.as_deref(), Some(QUIT_WAITING));
    assert_ne!(rows[1].tag.as_deref(), Some("waiting"), "nothing old waits for the user");
    cx.update(|cx| assert!(AgentSteps::global(cx).read(cx).facts(id).waiting_since.is_none()));
}

/// With no clean quit the file holds only what reached it: no firm word.
#[gpui_kit::test]
fn after_a_crash_what_waited_is_not_said_to_have_not_run(cx: &mut TestAppContext) {
    let (_ui, id) = kept(cx);
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.push(id, Entry { tag: Some("waiting".into()), ..step(1, "Asked to update orders", None) }, cx);
            s.set_state(id, AgentState::WaitingOk("It wants to update 3 rows".into()), cx);
        })
    });
    cx.run_until_parked();
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.restart_for_test(false, cx);
            s.ensure(id, &[], &[], cx);
        })
    });
    assert_eq!(entries(id, cx)[0].outcome.as_deref(), Some(LOST_WAITING));
}

/// A write card has no step until it is answered: it is kept by itself,
/// and gone once answered.
#[gpui_kit::test]
fn a_waiting_write_card_comes_back_as_not_run(cx: &mut TestAppContext) {
    let (_ui, id) = kept(cx);
    let card = move || jnana::agent_steps::Card {
        connection: id,
        sql: "UPDATE orders SET status = 'paid'".into(),
        name: Some("Mark paid".into()),
        reason: "they are paid".into(),
        actor: Some(AGENT.into()),
        agent_name: "RaviBot".into(),
        terminal: Uuid::new_v4(),
        place: "Terminal 2".into(),
        code: None,
    };
    let answered = cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.card_waits(card(), cx))).expect("kept");
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.card_gone(answered, cx)));
    restart(id, cx);
    assert!(entries(id, cx).is_empty(), "an answered card leaves no row of its own");

    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.card_waits(card(), cx))).expect("kept");
    restart(id, cx);
    let rows = entries(id, cx);
    assert_eq!((rows.len(), rows[0].name.as_deref(), rows[0].outcome.as_deref()), (1, Some("Mark paid"), Some(QUIT_WAITING)));

    // After a crash: its own sentence, the same state as after a quit.
    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.card_waits(card(), cx))).expect("kept");
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.restart_for_test(false, cx);
            s.ensure(id, &[], &[], cx);
        })
    });
    assert_eq!(entries(id, cx).last().and_then(|e| e.outcome.clone()).as_deref(), Some(LOST_CARD));
}

#[gpui_kit::test]
fn clear_history_takes_them(cx: &mut TestAppContext) {
    let (ui, id) = kept(cx);
    let history = history(&ui, cx);
    add_done(id, 1, cx);
    history.flush();
    history.clear_connection(id).unwrap();
    cx.update(|cx| HistoryCleared::notify(Some(id), cx));
    cx.run_until_parked();
    cx.update(|cx| {
        let steps = AgentSteps::global(cx);
        assert_eq!(steps.read(cx).hidden(id), 1, "no longer shown");
    });
    restart(id, cx);
    assert!(entries(id, cx).is_empty());
}

#[gpui_kit::test]
fn a_merged_connection_takes_them_and_a_deleted_one_loses_them(cx: &mut TestAppContext) {
    let (ui, from) = kept(cx);
    let history = history(&ui, cx);
    let to = Uuid::new_v4();
    add_done(from, 1, cx);
    history.flush();
    history.move_connection(from, to, jnana_db::Engine::Postgres).unwrap();
    restart(to, cx);
    assert_eq!(entries(to, cx).len(), 1);
    assert!(history.activity(from).unwrap().is_empty());

    cx.update(|cx| AgentSteps::global(cx).update(cx, |s, cx| s.forget_connection(to, cx)));
    history.flush();
    assert!(history.activity(to).unwrap().is_empty());
}
