//! An agent in a table tab, through its tools: its edits under the
//! terminal's rules, what it is told of the user's uncommitted changes, and
//! whose its queries are in Activity. No database: the tab's runs
//! are simulated, edits go to a stand-in, and every answer is also held to its
//! tool's declared shape (`call_tool_for_test`).
//!
//! Run: `cargo test -p jnana --test app agent_tables::`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use crate::common::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, Task, TestAppContext};
use jnana_connections::ConnectionRegistry;
use jnana_db::{Engine, Gated};
use jnana_query::{QueryTab, StandInEdits};
use serde_json::{Value, json};

const AGENT: &str = "Claude Code";
const COLUMNS: &[(&str, &str)] = &[("id", "int4"), ("name", "text")];
const DATA: &[&[Option<&str>]] = &[&[Some("1"), Some("a")], &[Some("2"), Some("b")]];

/// public.users open in a table tab with two rows, `id` the key, in edit mode
/// with a stand-in for the session, and the test agent registered.
fn setup(ui: &Ui, cx: &mut TestAppContext) -> (Entity<QueryTab>, StandInEdits) {
    setup_on(ui, cx, profile().id)
}

/// [`setup`] on the saved connection `id`.
fn setup_on(ui: &Ui, cx: &mut TestAppContext, id: uuid::Uuid) -> (Entity<QueryTab>, StandInEdits) {
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    let workspace = ui.workspace.clone();
    ui.act(cx, move |window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.handle_intent(&jnana_ui::intent::Intent::OpenTable { connection: id, schema: "public".into(), name: "users".into() }, window, cx);
        });
        // Before the tab's first query is sent.
        let tab = workspace.read(cx).front_query().expect("the table tab");
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(|script: &str, _, _| Some(Gated::Ran(rows(0, script, COLUMNS, DATA, false)))))
        });
    });
    let tab = ui.front(cx);
    // The tab's first load, as a server would answer it.
    let loaded = tab.clone();
    ui.act(cx, |window, cx| {
        loaded.update(cx, |t, cx| t.replay_table_run(Engine::Postgres, rows(0, "SELECT * FROM public.users", COLUMNS, DATA, false), window, cx));
    });
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    let db = StandInEdits::default();
    let stand_in = db.clone();
    ui.act(cx, |window, cx| {
        controls.update(cx, |c, cx| {
            c.set_edit_stand_in_for_test(&stand_in);
            c.edit_for_test(vec!["id".into()], window, cx);
        })
    });
    cx.update(|cx| {
        jnana::agents::hold_for_test(AGENT, id, cx);
        jnana::agents::register_name_for_test("RaviBot", cx);
    });
    cx.run_until_parked();
    (tab, db)
}

fn start(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>, tool: &str, mut args: Value) -> Task<Result<Value, Value>> {
    args["file"] = json!(tab.entity_id().as_u64());
    let (window, workspace) = (ui.window, ui.workspace.clone());
    cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, tool, args, cx))
}

fn pump(ui: &Ui, cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    for _ in 0..600 {
        if done(cx) {
            return;
        }
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        ui.look(cx, |_, _| ());
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the call didn't get there");
}

fn finish(ui: &Ui, cx: &mut TestAppContext, task: Task<Result<Value, Value>>) -> Value {
    let done: Rc<RefCell<Option<Value>>> = Rc::default();
    let out = done.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            let answer = task.await.unwrap_or_else(|refused| refused);
            *out.borrow_mut() = Some(answer);
        })
        .detach()
    });
    pump(ui, cx, |_| done.borrow().is_some());
    done.borrow_mut().take().expect("answered")
}

fn call(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>, tool: &str, args: Value) -> Value {
    let task = start(ui, cx, tab, tool, args);
    finish(ui, cx, task)
}

/// A query the line holds and the rows don't: the answer gives the rows' own
/// query, names the other and why it has not run, and the tab says so too.
#[gpui_kit::test]
fn rows_are_told_with_their_own_query_not_a_newer_one_that_did_not_run(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    ui.act(cx, |_, cx| {
        let mut p = profile().clone();
        p.reconnect = jnana_db::ReconnectMode::Manual;
        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx));
    });
    let (tab, _db) = setup(&ui, cx);
    let id = profile().id;
    let lost = jnana_db::SessionEvent::SessionLost {
        epoch: jnana_db::Epoch::FIRST,
        txn: None,
        in_flight: None,
        settings: vec![],
        temp_objects: vec![],
        end: jnana_db::SessionEnd::Unknown,
    };
    // The table tab's own session: a loss of one it never held is not its own.
    let holder = tab.entity_id();
    ui.act(cx, move |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.open_session_for_test(id, 1, Some(holder), cx);
            c.push_session_events(id, vec![lost], cx);
        })
    });
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, move |window, cx| controls.update(cx, |c, cx| c.agent_query(None, None, Some(Some(7)), window, cx).expect("set")));
    let answer = call(&ui, cx, &tab, "table_read", json!({}));
    let sql = answer["sql"].as_str().expect("the rows' query");
    assert!(!sql.contains('7'), "{sql}");
    assert!(answer["not_run_query"].as_str().is_some_and(|q| q.contains('7')), "{answer}");
    assert!(answer["note"].as_str().is_some_and(|n| n.contains("has not run") && n.contains("Reconnect")), "{answer}");
    assert_eq!(answer["tab_state"]["query"]["not_run"]["limit"], json!(7));
    ui.look(cx, |w, _| {
        assert_eq!(w.find("table-older-rows").label(), Some("These rows are from before this query, which has not run."));
    });
}

/// A call answered as the service sends it: with `now` and `since_last_call`.
fn told(ui: &Ui, cx: &mut TestAppContext, tool: &str, args: Value) -> Value {
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_told_for_test(window, workspace, tool, args, cx));
    finish(ui, cx, task)
}

fn read_told(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>) -> Value {
    told(ui, cx, "table_read", json!({ "file": tab.entity_id().as_u64() }))
}

fn session(cx: &mut TestAppContext, events: Vec<jnana_db::SessionEvent>) {
    let id = profile().id;
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.push_session_events(id, events, cx)));
    cx.run_until_parked();
}

fn published(rev: u64, link: jnana_db::Link, txn: Option<jnana_db::TxnId>) -> jnana_db::SessionEvent {
    let now = std::time::Instant::now();
    let txn = txn.map(|id| jnana_db::TxnInfo {
        id,
        epoch: jnana_db::Epoch::FIRST,
        opened_by: jnana_db::TxnOrigin::Confirming,
        opened_at: now,
        last_activity: now,
        deadline: None,
        writes: jnana_db::Writes::for_test(vec!["UPDATE users SET name = 'x'".into()]),
        rows_changed: 1,
    });
    let snapshot = jnana_db::SessionSnapshot { rev, link, txn, running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
    jnana_db::SessionEvent::State(snapshot)
}

/// The words of `since_last_call`, each as "by: what".
fn news(answer: &Value) -> Vec<String> {
    answer["since_last_call"]
        .as_array()
        .map(|list| list.iter().map(|e| format!("{}: {}", e["by"].as_str().unwrap_or_default(), e["what"].as_str().unwrap_or_default())).collect())
        .unwrap_or_default()
}

/// The first answer lists connections and tabs in `app_state` alone; the next
/// has them in `now`, small, with nothing open said as such; and with nothing
/// having happened, no `since_last_call`.
#[gpui_kit::test]
fn every_answer_says_where_things_stand(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    let first = read_told(&ui, cx, &tab);
    assert!(first["app_state"].is_object(), "{first}");
    assert_eq!(first["now"]["connections_and_tabs"], "in app_state", "{first}");
    assert_eq!(first["now"]["transactions"], "none", "{first}");
    assert!(first.get("since_last_call").is_none(), "{first}");
    let second = read_told(&ui, cx, &tab);
    let now = &second["now"];
    assert_eq!(now["transactions"], "none", "{second}");
    assert_eq!(now["connections"][0]["state"], "connected", "{second}");
    assert_eq!(now["connections"][0]["access"], "ask_writes", "{second}");
    assert_eq!(now["tabs"][0]["kind"], "table", "{second}");
    assert_eq!(now["worked_in"], now["tabs"][0]["handle"], "{second}");
    assert!(now.to_string().len() < 600, "{now}");
    assert!(second.get("since_last_call").is_none(), "its own reads are no news: {second}");
}

#[gpui_kit::test]
fn the_users_commit_between_two_calls_is_told(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    let txn = jnana_db::TxnId::for_test(9);
    session(cx, vec![jnana_db::SessionEvent::TxnOpened(txn), published(1, jnana_db::Link::Connected, Some(txn))]);
    let before = read_told(&ui, cx, &tab);
    assert_eq!(before["now"]["transactions"].as_array().map(Vec::len), Some(1), "{before}");
    // What the Commit bar writes down when the user presses it.
    let pressed = tab.entity_id();
    cx.update(|cx| jnana_connections::acts::by_user(pressed, jnana_connections::acts::Did::Ended, cx));
    session(cx, vec![jnana_db::SessionEvent::TxnCommitted(txn), published(2, jnana_db::Link::Connected, None)]);
    let after = read_told(&ui, cx, &tab);
    assert!(news(&after).iter().any(|n| n.starts_with("user: the open transaction was committed")), "{after}");
    assert_eq!(after["now"]["transactions"], "none", "{after}");
    let again = read_told(&ui, cx, &tab);
    assert!(again.get("since_last_call").is_none(), "told once: {again}");
}

#[gpui_kit::test]
fn an_idle_rollback_is_told_as_jnanas(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    let txn = jnana_db::TxnId::for_test(9);
    session(cx, vec![jnana_db::SessionEvent::TxnOpened(txn), published(1, jnana_db::Link::Connected, Some(txn))]);
    read_told(&ui, cx, &tab);
    let ended = jnana_db::SessionEvent::TxnRolledBack { txn, cause: jnana_db::RollbackCause::Timeout, statements: 1, rows_changed: 1 };
    session(cx, vec![ended, published(2, jnana_db::Link::Connected, None)]);
    let after = read_told(&ui, cx, &tab);
    assert!(news(&after).iter().any(|n| n.starts_with("jnana: the open transaction was rolled back (1 write)")), "{after}");
}

/// A rollback asked of Jnana by an agent (`wait_transaction`) is not a press
/// of the user's: nothing writes it down as theirs.
#[gpui_kit::test]
fn a_rollback_through_transactions_is_not_the_users_press(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    let txn = jnana_db::TxnId::for_test(9);
    session(cx, vec![jnana_db::SessionEvent::TxnOpened(txn), published(1, jnana_db::Link::Connected, Some(txn))]);
    let key = jnana_connections::SessionKey::first(profile().id);
    let pending = tab.entity_id();
    cx.update(|cx| {
        jnana_query::txn::Transactions::ensure(cx).update(cx, |t, cx| {
            let run = jnana_query::txn::RunWrites { statements: vec!["UPDATE users SET name = 'x'".into()], marks: vec![], tab: Some(pending), by: None };
            t.record(key, run, cx);
            t.rollback(key, txn, cx);
        })
    });
    cx.run_until_parked();
    let users = cx.update(|cx| jnana_connections::acts::since(0, cx).into_iter().filter(|a| a.did == jnana_connections::acts::Did::Ended).count());
    assert_eq!(users, 0);
}

/// A press explains one end: the next, unexplained, names nobody.
#[gpui_kit::test]
fn a_press_counts_for_one_transaction(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    let pressed = tab.entity_id();
    cx.update(|cx| jnana_connections::acts::by_user(pressed, jnana_connections::acts::Did::Ended, cx));
    for (rev, n) in [(1, 11), (3, 12)] {
        let txn = jnana_db::TxnId::for_test(n);
        session(cx, vec![jnana_db::SessionEvent::TxnOpened(txn), published(rev, jnana_db::Link::Connected, Some(txn))]);
        session(cx, vec![jnana_db::SessionEvent::TxnCommitted(txn), published(rev + 1, jnana_db::Link::Connected, None)]);
    }
    let after = read_told(&ui, cx, &tab);
    let ends: Vec<String> = news(&after).into_iter().filter(|n| n.contains("was committed")).collect();
    assert_eq!(ends.iter().map(|n| n.split(':').next().unwrap_or_default()).collect::<Vec<_>>(), ["user", ""], "{after}");
}

/// A query name Jnana writes, with the keyboard in the editor, is not the
/// user's typing.
#[gpui_kit::test]
fn a_name_jnana_writes_is_not_the_users_edit(cx: &mut TestAppContext) {
    use jnana_connections::acts::{Did, Who};
    let ui = boot(cx);
    ui.settle_connection(cx);
    let tab = ui.front(cx);
    ui.type_text(cx, "SELECT * FROM orders;");
    let before = cx.update(|cx| jnana_connections::acts::since(0, cx).last().map_or(0, |a| a.seq));
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.name_queries_in_file(window, cx)));
    cx.run_until_parked();
    let after = cx.update(|cx| jnana_connections::acts::since(before, cx));
    let edits: Vec<Option<Who>> = after.into_iter().filter(|a| a.did == Did::Edited).map(|a| a.by).collect();
    assert_eq!(edits, [Some(Who::Jnana)]);
}

/// An agent's statement on a connection this session no longer holds is
/// another agent's, and is told during this session's own call.
#[gpui_kit::test]
fn another_agents_run_is_not_this_sessions_own(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let mut args = set_name("x");
    args["file"] = json!(tab.entity_id().as_u64());
    let task = cx.update(|cx| jnana::agents::call_tool_told_for_test(window, workspace, "table_edit", args, cx));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    cx.update(|cx| jnana::agents::hold_by_another_for_test("OtherBot", profile().id, cx));
    let (handle, _probe) = jnana_db::RunHandle::for_test(jnana_db::SessionId::FIRST);
    tab.update(cx, |t, cx| {
        t.set_next_run_reason(Some("theirs".into()));
        t.simulate_running(handle, false, cx);
    });
    let txn = jnana_db::TxnId::for_test(9);
    let ended = jnana_db::SessionEvent::TxnRolledBack { txn, cause: jnana_db::RollbackCause::User, statements: 1, rows_changed: 1 };
    session(cx, vec![jnana_db::SessionEvent::TxnOpened(txn), published(1, jnana_db::Link::Connected, Some(txn)), ended, published(2, jnana_db::Link::Connected, None)]);
    if controls.read_with(cx, |c, _| c.agent_asking()) {
        ui.click(cx, "table-agent-card-deny");
    }
    let out = finish(&ui, cx, task);
    assert!(news(&out).iter().any(|n| n.starts_with("agent: the open transaction was rolled back")), "{out}");
}

/// Two ends alike are two things that happened.
#[gpui_kit::test]
fn two_transaction_ends_are_both_told(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    for (rev, n) in [(1, 11), (3, 12)] {
        let txn = jnana_db::TxnId::for_test(n);
        session(cx, vec![jnana_db::SessionEvent::TxnOpened(txn), published(rev, jnana_db::Link::Connected, Some(txn))]);
        session(cx, vec![jnana_db::SessionEvent::TxnCommitted(txn), published(rev + 1, jnana_db::Link::Connected, None)]);
    }
    let after = read_told(&ui, cx, &tab);
    assert_eq!(news(&after).iter().filter(|n| n.contains("was committed")).count(), 2, "{after}");
}

#[gpui_kit::test]
fn a_closed_tab_is_told(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    ui.press(cx, "secondary-w");
    let after = told(&ui, cx, "list_connections", json!({}));
    assert!(news(&after).iter().any(|n| n == "user: the tab was closed"), "{after}");
    assert!(after["now"].get("tabs").is_none(), "{after}");
}

/// A refused call is no way into a tab: nothing of it is told afterwards.
#[gpui_kit::test]
fn a_refused_call_does_not_follow_the_tab(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    told(&ui, cx, "list_connections", json!({}));
    let refused = told(&ui, cx, "table_read", json!({ "file": tab.entity_id().as_u64(), "where": "id = 1" }));
    assert_eq!(refused["code"], "bad_args", "{refused}");
    ui.press(cx, "secondary-w");
    let after = told(&ui, cx, "list_connections", json!({}));
    assert!(after.get("since_last_call").is_none(), "{after}");
}

/// Released tabs are the user's: said once, then no more of them.
#[gpui_kit::test]
fn a_released_tab_is_not_followed(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    cx.update(|cx| jnana::agents::release(profile().id, cx));
    cx.run_until_parked();
    let told_release = told(&ui, cx, "list_connections", json!({}));
    // `released` is the service's own field; no news repeats it.
    assert!(told_release.get("since_last_call").is_none(), "{told_release}");
    ui.press(cx, "secondary-w");
    let after = told(&ui, cx, "list_connections", json!({}));
    assert!(after.get("since_last_call").is_none(), "{after}");
    assert!(after["now"].get("tabs").is_none(), "{after}");
}

/// The loss says who only where the session's end does.
#[gpui_kit::test]
fn a_lost_session_the_server_ended_is_told_as_the_servers(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    let mut lost = published(1, jnana_db::Link::Lost, None);
    if let jnana_db::SessionEvent::State(snapshot) = &mut lost {
        snapshot.ended = Some(jnana_db::SessionEnd::Server(None));
    }
    session(cx, vec![lost]);
    let after = read_told(&ui, cx, &tab);
    assert!(news(&after).iter().any(|n| n == "server: the session was lost"), "{after}");
    assert_eq!(after["now"]["connections"][0]["state"], "lost", "{after}");
}

#[gpui_kit::test]
fn an_automatic_reconnect_is_told_as_jnanas(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    let lost = jnana_db::SessionEvent::SessionLost {
        epoch: jnana_db::Epoch::FIRST,
        txn: None,
        in_flight: None,
        settings: vec![],
        temp_objects: vec![],
        end: jnana_db::SessionEnd::Unknown,
    };
    session(cx, vec![lost, published(1, jnana_db::Link::Lost, None)]);
    let first = read_told(&ui, cx, &tab);
    assert!(news(&first).iter().any(|n| n == ": the session was lost"), "nobody is guessed: {first}");
    let back = jnana_db::SessionEvent::Reconnected { epoch: jnana_db::Epoch::for_test(2), not_restored: vec![] };
    session(cx, vec![back, published(2, jnana_db::Link::Connected, None)]);
    let after = read_told(&ui, cx, &tab);
    assert!(news(&after).iter().any(|n| n == "jnana: reconnected"), "{after}");
}

#[gpui_kit::test]
fn another_agents_act_is_not_the_users(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    let id = tab.entity_id().as_u64();
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, move |window, cx| {
        // What another agent's query writes down (a table tab takes no name
        // of its own, so a rename can't stand for it).
        let other = jnana_connections::acts::Who::Agent("another-session".into());
        jnana_connections::acts::record(jnana_connections::acts::Subject::Tab(id), jnana_connections::acts::Did::Queried, Some(other), cx);
        controls.update(cx, |c, cx| c.agent_query(None, None, Some(Some(7)), window, cx).expect("set"));
    });
    let after = read_told(&ui, cx, &tab);
    assert!(news(&after).iter().any(|n| n == "agent: the table's filter, sort or limit changed"), "{after}");
}

#[gpui_kit::test]
fn a_denied_card_is_told_as_denied(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    let mut args = set_name("x");
    args["file"] = json!(tab.entity_id().as_u64());
    args["async"] = json!(true);
    told(&ui, cx, "table_edit", args);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    ui.click(cx, "table-agent-card-deny");
    pump(&ui, cx, |cx| !controls.read_with(cx, |c, _| c.agent_asking()));
    let after = read_told(&ui, cx, &tab);
    assert!(news(&after).iter().any(|n| n == "user: a card or question was denied"), "{after}");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
}

/// As an agent's code goes: the request is not collected, the user denies
/// while the script reads on, and the script's answer says so.
#[gpui_kit::test]
fn a_deny_of_an_uncollected_request_is_news_to_the_code_that_reads_on(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    let file = tab.entity_id().as_u64();
    let code = format!(
        "async () => {{ await jnana.table_edit({{ file: {file}, cells: [{{ row: 0, column: 'name', value: 'x' }}], reason: 'Fix the name', async: true }}); for (let i = 0; i < 150; i++) await jnana.table_read({{ file: {file} }}); }}"
    );
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_told_for_test(window, workspace, "codemode", json!({ "code": code, "reason": "Fix it" }), cx));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    ui.click(cx, "table-agent-card-deny");
    let out = finish(&ui, cx, task);
    assert!(news(&out).iter().any(|n| n == "user: a card or question was denied"), "{out}");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
}

/// A request still on its card when the code ends closes with it, and the
/// code's answer never says it is pending.
#[gpui_kit::test]
fn a_request_left_on_its_card_is_said_to_have_ended_with_the_code(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    let file = tab.entity_id().as_u64();
    let code = format!(
        "async () => {{ const r = await jnana.table_edit({{ file: {file}, cells: [{{ row: 0, column: 'name', value: 'x' }}], reason: 'Fix the name', async: true }}); for (let i = 0; i < 20; i++) await jnana.table_read({{ file: {file} }}); return r; }}"
    );
    let out = told(&ui, cx, "codemode", json!({ "code": code, "reason": "Fix it" }));
    assert_eq!(out["result"]["status"], "not_run", "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("won't run")), "{out}");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
}

/// Two requests in one script: the first is allowed and runs, the second's
/// card is up as the script ends. Only the second is said not to have run.
#[gpui_kit::test]
fn only_the_request_still_waiting_ends_with_the_code(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    let file = tab.entity_id().as_u64();
    let edit = |value: &str, row: usize| {
        format!("jnana.table_edit({{ file: {file}, cells: [{{ row: {row}, column: 'name', value: '{value}' }}], reason: 'Fix the name', async: true }})")
    };
    let code = format!(
        "async () => {{ const a = await {}; const b = await {}; for (let i = 0; i < 60; i++) await jnana.table_read({{ file: {file} }}); return [a, b]; }}",
        edit("x", 0),
        edit("y", 1)
    );
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_told_for_test(window, workspace, "codemode", json!({ "code": code, "reason": "Fix them" }), cx));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    db.answer_row(&["1", "x"]);
    ui.click(cx, "table-agent-card-allow");
    let out = finish(&ui, cx, task);
    let results = out["result"].as_array().expect("both");
    let said = |ix: usize| results[ix]["status"].as_str().unwrap_or_default().to_string();
    let not_run: Vec<usize> = (0..2).filter(|ix| said(*ix) == "not_run").collect();
    assert_eq!(not_run.len(), 1, "one waited, one ran: {out}");
    let ran = 1 - not_run[0];
    assert!(matches!(said(ran).as_str(), "ran" | "running"), "what was sent is told as it is: {out}");
    assert!(db.calls().iter().any(|c| c.starts_with("begin")), "{:?}", db.calls());
}

/// An undo is sent without a card: as the code ends it is never said not
/// to have run once anything of it went.
#[gpui_kit::test]
fn an_undo_that_was_sent_is_not_said_to_have_not_run(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    let task = asked(&ui, cx, &tab, "x");
    db.answer_row(&["1", "x"]);
    ui.click(cx, "table-agent-card-allow");
    let id = finish(&ui, cx, task)["changes"][0]["id"].clone();
    let before = db.calls().len();
    let file = tab.entity_id().as_u64();
    let code = format!(
        "async () => {{ const r = await jnana.table_edit({{ file: {file}, undo: [{id}], reason: 'Take it back', async: true }}); await jnana.table_read({{ file: {file} }}); return r; }}"
    );
    let out = told(&ui, cx, "codemode", json!({ "code": code, "reason": "Undo it" }));
    if db.calls().len() > before {
        assert_ne!(out["result"]["status"], "not_run", "{out} {:?}", db.calls());
    }
}

/// With no live connection to read the columns on, the edit check never
/// starts: a change is answered at once, not waited out as a timeout.
#[gpui_kit::test]
fn an_edit_check_that_cannot_start_is_not_waited_for(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, cx| r.simulate_session(id, cx)));
    let workspace = ui.workspace.clone();
    ui.act(cx, move |window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.handle_intent(&jnana_ui::intent::Intent::OpenTable { connection: id, schema: "public".into(), name: "users".into() }, window, cx);
        });
        let tab = workspace.read(cx).front_query().expect("the table tab");
        tab.update(cx, |t, _| t.simulate(Rc::new(|script: &str, _, _| Some(Gated::Ran(rows(0, script, COLUMNS, DATA, false))))));
    });
    let tab = ui.front(cx);
    let loaded = tab.clone();
    ui.act(cx, |window, cx| {
        loaded.update(cx, |t, cx| t.replay_table_run(Engine::Postgres, rows(0, "SELECT * FROM public.users", COLUMNS, DATA, false), window, cx));
    });
    cx.update(|cx| {
        jnana::agents::hold_for_test(AGENT, id, cx);
        jnana::agents::register_name_for_test("RaviBot", cx);
    });
    cx.run_until_parked();
    let mut args = set_name("x");
    args["wait_ms"] = json!(2000);
    let out = call(&ui, cx, &tab, "table_edit", args);
    assert_ne!(out["code"], "timeout", "{out}");
}

/// An ask a stopped code run takes back counts as not run, not as waiting.
#[gpui_kit::test]
fn a_stopped_runs_ask_counts_as_not_run(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    ui.act(cx, |_, cx| terminal.update(cx, |t, _| t.simulate(Rc::new(|_| None))));
    let code = "async () => await jnana.ask_to_run({ sql: 'delete from users where id = 2;', name: 'Drop a user', reason: 'They asked' })";
    let paused = told(&ui, cx, "codemode", json!({ "code": code, "reason": "Ask them", "wait_ms": 500 }));
    assert_eq!(paused["status"], "paused", "{paused}");
    let stopped = told(&ui, cx, "stop", json!({ "run": paused["run"] }));
    assert_eq!(stopped["status"], "stopped", "{stopped}");
    assert!(stopped["steps"]["waiting"].as_u64().unwrap_or(0) == 0, "{stopped}");
    terminal.read_with(cx, |t, _| {
        assert!(t.ask().is_none());
        assert!(matches!(t.ask_outcome(), None | Some(jnana_terminal::AskOutcome::NoAnswer)), "taken by the call, or no answer");
    });
}

/// A statement handed over with `ask_to_run` and never run: the code's end
/// takes it back, and the answer never says it runs.
#[gpui_kit::test]
fn an_ask_left_open_as_the_code_ends_is_not_said_to_run(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    // A terminal of the user's in front, for the statement to be put in.
    ui.press(cx, "ctrl-`");
    let terminal = ui.workspace.read_with(cx, |ws, _| ws.front_terminal()).expect("a terminal in front");
    ui.act(cx, |_, cx| terminal.update(cx, |t, _| t.simulate(Rc::new(|_| None))));
    let code = "async () => await jnana.ask_to_run({ sql: 'delete from users where id = 2;', name: 'Drop a user', reason: 'They asked', async: true })";
    let out = told(&ui, cx, "codemode", json!({ "code": code, "reason": "Ask them" }));
    assert_eq!(out["result"]["status"], "not_run", "{out}");
    let words = out["result"]["message"].as_str().unwrap_or_default();
    assert!(words.contains("won't run") && !words.contains("was sent"), "{out}");
}

/// What happens to the tab during the agent's own call, and not by it, is
/// still news on that call's answer.
#[gpui_kit::test]
fn what_others_do_during_a_call_is_told(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let mut args = set_name("x");
    args["file"] = json!(tab.entity_id().as_u64());
    let task = cx.update(|cx| jnana::agents::call_tool_told_for_test(window, workspace, "table_edit", args, cx));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    session(cx, vec![published(1, jnana_db::Link::Lost, None)]);
    // The loss may already have taken the card back.
    if controls.read_with(cx, |c, _| c.agent_asking()) {
        ui.click(cx, "table-agent-card-deny");
    }
    let out = finish(&ui, cx, task);
    assert!(news(&out).iter().any(|n| n.ends_with(": the session was lost")), "{out}");
}

/// A code run's own answer has them; its steps' answers stay small.
#[gpui_kit::test]
fn a_code_run_says_where_things_stand_once(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    let file = tab.entity_id().as_u64();
    let code = format!("async () => await jnana.table_read({{ file: {file} }})");
    let out = told(&ui, cx, "codemode", json!({ "code": code, "reason": "Look" }));
    assert_eq!(out["status"], "completed", "{out}");
    assert_eq!(out["now"]["transactions"], "none", "{out}");
    assert!(out["result"].get("now").is_none() && out["result"].get("since_last_call").is_none(), "{out}");
}

fn set_name(value: &str) -> Value {
    json!({ "cells": [{ "row": 0, "column": "name", "value": value }], "reason": "Fix the name" })
}

/// Starts an edit and waits for its write card.
fn asked(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>, value: &str) -> Task<Result<Value, Value>> {
    let task = start(ui, cx, tab, "table_edit", set_name(value));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    task
}

/// The terminal's rules in a table tab: nothing is sent before Allow; then it
/// runs as the agent's, and the agent commits it with no card.
#[gpui_kit::test]
fn an_allowed_edit_runs_and_the_agent_commits_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = asked(&ui, cx, &tab, "x");
    assert!(db.calls().is_empty(), "no transaction before Allow: {:?}", db.calls());
    db.answer_row(&["1", "x"]);
    ui.click(cx, "table-agent-card-allow");
    let out = finish(&ui, cx, task);
    assert_eq!((out["status"].as_str(), &out["changes"][0]["before"], &out["changes"][0]["after"]), (Some("ran"), &json!({ "name": "a" }), &json!({ "name": "x" })), "{out}");
    let txn = &out["transaction"];
    assert_eq!((&txn["status"], &txn["changes"], &txn["waits_for_user"], &txn["next"]), (&json!("open"), &json!({ "you": 1 }), &json!(false), &json!("table_commit")), "{out}");
    let out = call(&ui, cx, &tab, "table_commit", json!({ "reason": "Keep it" }));
    assert_eq!(out["status"], "committed", "{out}");
    let calls = db.calls();
    assert_eq!((calls.first().map(String::as_str), calls.last().map(String::as_str)), (Some("begin for RaviBot"), Some("commit for RaviBot")), "{calls:?}");
}

/// `now` says of the agent's own open change what the table's answers say,
/// and its own commit is never news from nobody.
#[gpui_kit::test]
fn the_agents_own_open_change_and_commit_are_told_as_its_own(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    read_told(&ui, cx, &tab);
    let task = asked(&ui, cx, &tab, "x");
    db.answer_row(&["1", "x"]);
    ui.click(cx, "table-agent-card-allow");
    finish(&ui, cx, task);

    let read = read_told(&ui, cx, &tab);
    assert_eq!(read["transaction"]["next"], "table_commit", "{read}");
    let open = &read["now"]["transactions"][0];
    assert_eq!((&open["by"], &open["next"], &open["writes"]), (&json!("you"), &json!("table_commit"), &json!(1)), "{read}");

    let out = told(&ui, cx, "table_commit", json!({ "file": tab.entity_id().as_u64(), "reason": "Keep it" }));
    assert_eq!(out["status"], "committed", "{out}");
    assert!(news(&out).iter().all(|n| !n.contains("committed")), "its own act is no news: {out}");
    // The session's end, as the server's events arrive after the answer.
    let txn = jnana_db::TxnId::for_test(9);
    session(cx, vec![jnana_db::SessionEvent::TxnOpened(txn), published(1, jnana_db::Link::Connected, Some(txn))]);
    session(cx, vec![jnana_db::SessionEvent::TxnCommitted(txn), published(2, jnana_db::Link::Connected, None)]);
    let after = read_told(&ui, cx, &tab);
    assert!(news(&after).iter().any(|n| n.starts_with("agent: the open transaction was committed")), "{after}");
}

/// Deny runs nothing, and `table_review` says it is gone.
#[gpui_kit::test]
fn a_denied_edit_runs_nothing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = asked(&ui, cx, &tab, "x");
    ui.click(cx, "table-agent-card-deny");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "declined", "{out}");
    let out = call(&ui, cx, &tab, "table_review", json!({}));
    assert!(out["message"].as_str().is_some_and(|m| m.contains("no longer exists") && m.contains("Nothing was run")), "{out}");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
}

/// One card at a time, each its own call's: a second call waits in line, and
/// the Allow given to its card runs it alone.
#[gpui_kit::test]
fn an_allow_runs_only_the_call_whose_card_it_was(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let first = asked(&ui, cx, &tab, "x");
    let second = start(&ui, cx, &tab, "table_edit", set_name("y"));
    ui.click(cx, "table-agent-card-deny");
    let out = finish(&ui, cx, first);
    assert_eq!(out["status"], "declined", "{out}");
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    assert!(db.calls().is_empty(), "the second has had no Allow: {:?}", db.calls());
    db.answer_row(&["1", "y"]);
    ui.click(cx, "table-agent-card-allow");
    let out = finish(&ui, cx, second);
    assert_eq!((out["status"].as_str(), &out["changes"][0]["after"]), (Some("ran"), &json!({ "name": "y" })), "{out}");
    assert_eq!(db.statements().len(), 1, "{:?}", db.statements());
}

/// The user types elsewhere after allowing: the write waits for them, sends
/// nothing beside their change, and needs no second card.
#[gpui_kit::test]
fn an_allowed_write_waits_for_what_the_user_typed_since(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = asked(&ui, cx, &tab, "x");
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    // Before the call has looked at the answer.
    ui.click(cx, "table-agent-card-allow");
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.set_cell_for_test(1, 1, "mine", cx)));
    for _ in 0..5 {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    }
    assert_eq!(db.statements().len(), 1, "only the user's: {:?}", db.statements());
    assert_eq!(controls.read_with(cx, |c, _| c.uncommitted_changes()), (1, 0), "theirs ran and is not stopped");
    db.answer_row(&["1", "x"]);
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.roll_back_edits(cx)));
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "ran", "{out}");
}

/// What was typed and not yet taken is the user's, and is there before the
/// agent's is made; and a change is its session's, whatever the names say.
#[gpui_kit::test]
fn a_typed_value_is_never_lost_and_ownership_is_the_session(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    let note = || jnana_db::AgentNote { name: "Claude Code".into(), ..Default::default() };
    let cell = |row, value: &str| jnana_query::AgentEdit { cells: vec![jnana_query::AgentCell { row, column: "name".into(), value: Some(value.into()) }], ..Default::default() };
    ui.act(cx, |window, cx| {
        controls.update(cx, |c, cx| {
            let plan = c.agent_plan_edit(&cell(0, "agent's"), "s1", cx).expect("planned");
            // Typed in this same update: nothing has taken it yet.
            c.set_cell_for_test(1, 1, "mine", cx);
            let made = c.agent_run_edit(&plan, note(), "s1", window, cx);
            assert_eq!(made, Err(jnana_query::AgentRunRefused::Wait));
        })
    });
    cx.run_until_parked();
    let changes = controls.read_with(cx, |c, cx| c.agent_pending_changes(cx));
    assert_eq!(changes.iter().map(|c| (c.new.as_deref(), c.by.as_deref())).collect::<Vec<_>>(), [(Some("mine"), None)]);
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.roll_back_edits(cx)));
    cx.run_until_parked();
    ui.act(cx, |window, cx| {
        controls.update(cx, |c, cx| {
            let plan = c.agent_plan_edit(&cell(0, "one"), "s1", cx).expect("planned");
            c.agent_run_edit(&plan, note(), "s1", window, cx).expect("made");
        })
    });
    cx.run_until_parked();
    ui.act(cx, |_, cx| {
        controls.update(cx, |c, cx| {
            assert!(c.agent_owns_all("s1") && !c.agent_owns_all("s2"));
            assert!(!c.agent_end(true, note(), "s2", cx), "another session of the same name can't commit it");
        })
    });
}

/// While the user's changes are uncommitted an agent's write waits with no
/// card, and it never ends their transaction. A change under it since it
/// looked stops the call.
#[gpui_kit::test]
fn the_users_transaction_is_the_users(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.set_cell_for_test(0, 1, "mine", cx)));
    cx.run_until_parked();
    let out = call(&ui, cx, &tab, "table_edit", set_name("theirs"));
    assert_eq!(out["code"], "tab_changed", "the row changed since it looked: {out}");
    let mut held = json!({ "cells": [{ "row": 1, "column": "name", "value": "y" }], "reason": "r", "wait_ms": 300 });
    let out = call(&ui, cx, &tab, "table_edit", held.take());
    assert_eq!(out["status"], "not_run", "{out}");
    let out = call(&ui, cx, &tab, "table_commit", json!({ "reason": "r" }));
    assert_eq!((out["status"].as_str(), out["waits_for_user"].as_bool()), (Some("not_run"), Some(true)), "{out}");
    assert!(!db.calls().iter().any(|c| c.contains("commit") || c.contains("RaviBot")), "{:?}", db.calls());
}

/// The user's uncommitted changes are told truthfully, and a re-query keeps
/// them.
#[gpui_kit::test]
fn the_users_uncommitted_changes_are_told(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.set_cell_for_test(0, 1, "mine", cx)));
    cx.run_until_parked();
    let read = call(&ui, cx, &tab, "table_read", json!({}));
    assert_eq!(read["rows"], json!([["1", "mine"], ["2", "b"]]), "{read}");
    assert_eq!(read["uncommitted_changes"].as_array().map(Vec::len), Some(1), "{read}");
    assert_eq!(read["uncommitted_changes"][0]["by"], "user", "{read}");
    assert_eq!(read["uncommitted_changes"][0]["state"], "ran", "{read}");
    assert_eq!(read["uncommitted_changes"][0]["old"], "a", "{read}");
    assert_eq!(read["tab_state"]["held_by"], "user", "{read}");
    let out = call(&ui, cx, &tab, "table_query", json!({ "limit": 5 }));
    assert_eq!((&out["code"], out["uncommitted_changes"].as_array().map(Vec::len)), (&Value::Null, Some(1)), "{out}");
    assert_eq!((out["uncommitted_changes"][0]["by"].as_str(), out["uncommitted_changes"][0]["row"].as_u64()), (Some("user"), Some(0)), "{out}");
}

/// What the server returns from the next run of the table query on.
fn returns(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>, data: &'static [&'static [Option<&'static str>]]) {
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.simulate(Rc::new(move |script: &str, _, _| Some(Gated::Ran(rows(0, script, COLUMNS, data, false)))))));
}

/// The user runs the table query again.
fn run_again(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>) {
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.run_table_query(window, cx)));
    cx.run_until_parked();
    ui.look(cx, |_, _| ());
}

/// Runs the agent's change of row `id=2` to "x" and leaves it uncommitted:
/// the change's id.
fn edited_second(ui: &Ui, cx: &mut TestAppContext, tab: &Entity<QueryTab>, db: &StandInEdits) -> Value {
    let task = start(ui, cx, tab, "table_edit", json!({ "cells": [{ "key": { "id": "2" }, "column": "name", "value": "x" }], "reason": "r" }));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    db.answer_row(&["2", "x"]);
    ui.click(cx, "table-agent-card-allow");
    let out = finish(ui, cx, task);
    assert_eq!(out["status"], "ran", "{out}");
    out["changes"][0]["id"].clone()
}

/// A query while an edit's statement is on its way waits for it, and answers
/// with rows only once they are there.
#[gpui_kit::test]
fn a_query_waits_for_the_edits_statement(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    db.hold();
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.set_cell_for_test(0, 1, "mine", cx)));
    cx.run_until_parked();
    let task = start(&ui, cx, &tab, "table_query", json!({ "limit": 5 }));
    pump(&ui, cx, |cx| tab.read_with(cx, |t, cx| t.is_table_run_waiting(cx)));
    db.release_all();
    let out = finish(&ui, cx, task);
    assert_eq!((&out["status"], out["shown"].as_u64()), (&Value::Null, Some(2)), "{out}");
    assert_eq!(out["uncommitted_changes"].as_array().map(Vec::len), Some(1), "{out}");
}

/// Rows moved by a run between the card and the Allow: the row named by key
/// is changed, and the answer tells its own values and its number now.
#[gpui_kit::test]
fn a_run_under_the_card_never_moves_the_change_to_another_row(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = start(&ui, cx, &tab, "table_edit", json!({ "cells": [{ "key": { "id": "2" }, "column": "name", "value": "x" }], "reason": "r" }));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    returns(&ui, cx, &tab, &[&[Some("2"), Some("b")], &[Some("1"), Some("a")]]);
    run_again(&ui, cx, &tab);
    db.answer_row(&["2", "x"]);
    ui.click(cx, "table-agent-card-allow");
    let out = finish(&ui, cx, task);
    let change = &out["changes"][0];
    assert_eq!((out["status"].as_str(), &change["key"], change["row"].as_u64()), (Some("ran"), &json!({ "id": "2" }), Some(0)), "{out}");
    assert_eq!((&change["before"], &change["after"]), (&json!({ "name": "b" }), &json!({ "name": "x" })), "{out}");
}

/// What the card showed changed under it: the Allow runs nothing.
#[gpui_kit::test]
fn an_allow_never_covers_a_row_that_changed_under_the_card(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = start(&ui, cx, &tab, "table_edit", json!({ "cells": [{ "key": { "id": "2" }, "column": "name", "value": "x" }], "reason": "r" }));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    returns(&ui, cx, &tab, &[&[Some("1"), Some("a")], &[Some("2"), Some("theirs")]]);
    run_again(&ui, cx, &tab);
    ui.click(cx, "table-agent-card-allow");
    let out = finish(&ui, cx, task);
    assert_eq!(out["code"], "tab_changed", "{out}");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
}

/// A run of the query moves row numbers: a call by number is stopped, also
/// after a later answer that gave no rows.
#[gpui_kit::test]
fn a_row_number_from_before_a_run_is_refused(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    returns(&ui, cx, &tab, &[&[Some("2"), Some("b")], &[Some("1"), Some("a")]]);
    run_again(&ui, cx, &tab);
    call(&ui, cx, &tab, "table_mark", json!({ "rows": [] }));
    let out = call(&ui, cx, &tab, "table_edit", set_name("x"));
    assert_eq!(out["code"], "tab_changed", "{out}");
    assert!(out.to_string().contains("ran again"), "{out}");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
}

/// The user follows a key in the agent's tab: it is told the table on show
/// and the trail, never the tab's own table as if it were still there, and
/// its next call runs nothing.
#[gpui_kit::test]
fn a_step_along_the_trail_is_told_and_stops_the_next_call(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    let read = call(&ui, cx, &tab, "table_read", json!({}));
    assert_eq!(read["tab_state"]["table"], "public.users", "{read}");
    assert!(read["tab_state"].get("trail").is_none(), "{read}");

    let target = jnana_query::TableTarget::new("public", "customers");
    let filter = jnana_db::sql::Filter::new("id", "int4", jnana_db::sql::FilterOp::Eq, "1");
    ui.act(cx, |window, cx| tab.update(cx, |t, cx| t.follow_to(target, vec![filter], "id = 1", window, cx)));

    let out = call(&ui, cx, &tab, "table_mark", json!({ "rows": [] }));
    assert_eq!(out["code"], "tab_changed", "{out}");
    assert!(out.to_string().contains("another table"), "{out}");
    let read = call(&ui, cx, &tab, "table_read", json!({}));
    let state = &read["tab_state"];
    assert_eq!(state["table"], "public.customers", "{read}");
    assert_eq!(state["trail"], json!(["public.users", "public.customers"]), "{read}");
    assert_eq!(state["trail_at"], 1, "{read}");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
}

/// The user takes back the agent's only change: the transaction that held it
/// is closed. The agent's next edit is told once; the one after asks as
/// usual, waiting on nobody. The stand-in publishes no session events, so
/// what is told here is the tab's own `tab_changed`; on a server's session
/// the transaction's end says `transaction_lost` and why.
#[gpui_kit::test]
fn after_the_user_undoes_the_agents_only_change_its_next_edit_goes_on(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = start(&ui, cx, &tab, "table_edit", json!({ "delete": [{ "key": { "id": "2" } }], "reason": "r" }));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    ui.click(cx, "table-agent-card-allow");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "ran", "{out}");
    ui.click(cx, "undo-row-1");
    pump(&ui, cx, |_| db.calls().iter().any(|c| c.starts_with("roll back")));
    assert!(!controls.read_with(cx, |c, _| c.agent_users_hand()), "nothing open is nobody's");
    let told = call(&ui, cx, &tab, "table_edit", set_name("x"));
    assert_eq!(told["code"], "tab_changed", "{told}");
    assert!(told["changed_since"].to_string().contains("the transaction ended"), "{told}");
    let task = asked(&ui, cx, &tab, "x");
    db.answer_row(&["1", "x"]);
    ui.click(cx, "table-agent-card-allow");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "ran", "{out}");
}

/// A changed row the query no longer returns is told by its key, can't be
/// named by it until shown, and is still the agent's to undo by id.
#[gpui_kit::test]
fn a_change_not_in_the_results_is_told_and_undone_by_id(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let id = edited_second(&ui, cx, &tab, &db);
    returns(&ui, cx, &tab, &[&[Some("1"), Some("a")]]);
    let out = call(&ui, cx, &tab, "table_query", json!({ "limit": 5 }));
    let change = &out["uncommitted_changes"][0];
    assert_eq!((&change["row"], &change["in_results"], &change["key"]), (&Value::Null, &json!(false), &json!({ "id": "2" })), "{out}");
    assert_eq!(out["shown"].as_u64(), Some(1), "{out}");
    let refused = call(&ui, cx, &tab, "table_edit", json!({ "cells": [{ "key": { "id": "2" }, "column": "name", "value": "y" }], "reason": "r" }));
    assert_eq!(refused["code"], "bad_args", "{refused}");
    let out = call(&ui, cx, &tab, "table_edit", json!({ "undo": [id.clone()], "reason": "r" }));
    assert_eq!((out["status"].as_str(), &out["undid"]), (Some("ran"), &json!([id])), "{out}");
}

/// Point 3 and 5: more on the server is what the tab knows, and the queries
/// an agent's call runs are the agent's in Activity.
#[gpui_kit::test]
fn an_agents_queries_are_its_own(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    let out = call(&ui, cx, &tab, "table_query", json!({ "limit": 2, "reason": "Two of them" }));
    assert_eq!(out["more_on_server"], true, "the limit was reached: {out}");
    let out = call(&ui, cx, &tab, "table_query", json!({ "limit": 10 }));
    assert_eq!(out["more_on_server"], false, "{out}");
    let agents = tab.read_with(cx, |t, _| t.table_run_agents().to_vec());
    let last = agents.last().and_then(|a| a.as_ref()).expect("the agent's run");
    assert_eq!(last.agent_name.as_deref(), Some("RaviBot"));
}

/// A load you ask for while an agent's step is on the table tab is yours.
#[gpui_kit::test]
fn your_reload_during_an_agents_step_is_yours(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_query", json!({ "limit": 2, "reason": "Two of them" }));
    let note = jnana_db::AgentNote { name: "Claude Code".into(), agent_name: Some("RaviBot".into()), ..Default::default() };
    ui.act(cx, |_, cx| tab.update(cx, |t, _| t.set_agent_note(Some(note))));
    let before = tab.read_with(cx, |t, _| t.table_run_agents().len());
    run_again(&ui, cx, &tab);
    let agents = tab.read_with(cx, |t, _| t.table_run_agents().to_vec());
    assert_eq!(agents.len(), before + 1, "your load ran");
    assert_eq!(agents.last(), Some(&None));
}

/// public.users open with its rows and nothing read of its columns: the edit
/// check has only the fake metadata lane to answer it.
fn unchecked(ui: &Ui, cx: &mut TestAppContext) -> (Entity<QueryTab>, std::sync::Arc<jnana_db::FakeMeta>) {
    let id = profile().id;
    let fake = cx.update(|cx| {
        ConnectionRegistry::global(cx).update(cx, |r, cx| {
            r.simulate_session(id, cx);
            r.simulate_metadata(id)
        })
    });
    let workspace = ui.workspace.clone();
    ui.act(cx, move |window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.handle_intent(&jnana_ui::intent::Intent::OpenTable { connection: id, schema: "public".into(), name: "users".into() }, window, cx);
        });
        let tab = workspace.read(cx).front_query().expect("the table tab");
        tab.update(cx, |t, _| {
            t.simulate(Rc::new(|script: &str, _, _| Some(Gated::Ran(rows(0, script, COLUMNS, DATA, false)))))
        });
    });
    let tab = ui.front(cx);
    let loaded = tab.clone();
    ui.act(cx, |window, cx| {
        loaded.update(cx, |t, cx| t.replay_table_run(Engine::Postgres, rows(0, "SELECT * FROM public.users", COLUMNS, DATA, false), window, cx));
    });
    cx.update(|cx| {
        jnana::agents::hold_for_test(AGENT, id, cx);
        jnana::agents::register_name_for_test("RaviBot", cx);
    });
    cx.run_until_parked();
    // An edit needs a tab the agent has seen.
    _ = call(ui, cx, &tab, "table_read", json!({}));
    (tab, fake)
}

/// An edit of a table whose columns are still being read waits for them: it is
/// never told the table has no primary key.
#[gpui_kit::test]
fn an_edit_waits_for_the_edit_check(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, fake) = unchecked(&ui, cx);
    let task = start(&ui, cx, &tab, "table_edit", set_name("x"));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    let mut steps = 0;
    pump(&ui, cx, |_| {
        steps += 1;
        steps > 80
    });
    assert!(!controls.read_with(cx, |c, _| c.agent_asking()), "no card before the check has answered");
    fake.release();
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    ui.click(cx, "table-agent-card-deny");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "declined", "{out}");
}

/// A check that failed is said as that, and the next call asks again.
#[gpui_kit::test]
fn a_failed_edit_check_is_not_no_primary_key(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, fake) = unchecked(&ui, cx);
    fake.fail_columns(Some("permission denied"));
    fake.release();
    let out = call(&ui, cx, &tab, "table_edit", set_name("x"));
    let said = out.to_string();
    assert!(said.contains("read the columns") && said.contains("permission denied") && !said.contains("primary key"), "{out}");
    fake.fail_columns(None);
    let task = asked(&ui, cx, &tab, "x");
    ui.click(cx, "table-agent-card-deny");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "declined", "{out}");
}

/// Points 8 and 9: with no terminal `open_table` asks for the connection
/// rather than guessing one, and a missing table tab says how to open one.
#[gpui_kit::test]
fn a_refusal_says_how_to_go_on(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "open_table", json!({ "table": "users", "reason": "look" }), cx));
    let out = finish(&ui, cx, task);
    assert!(out["message"].as_str().is_some_and(|m| m.contains("connection is required")), "{out}");
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "table_read", json!({ "file": "no such tab" }), cx));
    let out = finish(&ui, cx, task);
    assert!(out.to_string().contains("open_table { table, connection }"), "{out}");
    drop(tab);
}

/// Typing in a cell: an agent's terminal opens behind, and its card is
/// answered by no key pressed in the grid.
#[gpui_kit::test]
fn a_cell_being_typed_in_keeps_the_keyboard(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |window, cx| controls.update(cx, |c, cx| c.begin_typing_for_test(1, 1, window, cx)));
    cx.run_until_parked();
    ui.press(cx, "z");
    let workspace = ui.workspace.clone();
    let mut opened = None;
    ui.act(cx, |window, cx| {
        opened = workspace.update(cx, |w, cx| w.open_agent_terminal_for_test(profile().id, AGENT, true, window, cx));
    });
    cx.run_until_parked();
    assert!(controls.read_with(cx, |c, cx| c.agent_user_typing(cx)), "the cell is still being typed in");
    assert_eq!(ui.workspace.read_with(cx, |w, _| w.front_terminal()), None);
    let terminal = opened.expect("the agent's terminal");
    ui.act(cx, |window, cx| {
        terminal.update(cx, |t, cx| {
            t.ask_approval("delete from orders where id = 4", "void order 4", Some(1), jnana_terminal::ApprovalKind::Real { commits: false }, None, None, window, cx)
                .expect("the card waits");
        });
    });
    for key in ["enter", "secondary-enter"] {
        ui.press(cx, key);
        cx.run_until_parked();
    }
    assert!(terminal.read_with(cx, |t, _| t.card_waits() && t.approval_answer().is_none()), "a key in the grid answered the card");
}

/// Rows added and deleted are one call: one card, one action, the new row
/// named "new…" with the server's key; a change that has run isn't undone by
/// itself.
#[gpui_kit::test]
fn a_call_adds_and_deletes_rows_under_one_card(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = start(&ui, cx, &tab, "table_edit", json!({ "add": [{ "id": "3", "name": "c" }], "delete": [{ "key": { "id": "2" } }], "reason": "Replace a row" }));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    assert!(db.calls().is_empty(), "nothing before Allow: {:?}", db.calls());
    ui.click(cx, "table-agent-card-allow");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "ran", "{out}");
    let changes = out["changes"].as_array().expect("changes");
    assert_eq!(changes.iter().map(|c| c["kind"].as_str()).collect::<Vec<_>>(), [Some("delete"), Some("insert")], "{out}");
    assert_eq!(changes[0]["before"], json!({ "id": "2", "name": "b" }), "{out}");
    assert!(changes[1]["added"].as_str().is_some_and(|n| n.starts_with("new")), "{out}");
    assert_eq!(changes[0]["id"], changes[1]["id"], "one action: {out}");
    // The agent takes its own change back, run as it has.
    let id = changes[0]["id"].clone();
    let out = call(&ui, cx, &tab, "table_edit", json!({ "undo": [id.clone()], "reason": "Take it back" }));
    assert_eq!((out["status"].as_str(), &out["undid"]), (Some("ran"), &json!([id])), "{out}");
    assert_eq!(out["transaction"], json!({ "open": false }), "{out}");
    // The transaction it emptied is closed as the agent's own, so the end is
    // never its loss: its next change goes on.
    pump(&ui, cx, |_| db.calls().iter().any(|c| c.starts_with("roll back")));
    assert!(db.calls().iter().any(|c| c == "roll back for RaviBot"), "{:?}", db.calls());
    let task = asked(&ui, cx, &tab, "x");
    db.answer_row(&["1", "x"]);
    ui.click(cx, "table-agent-card-allow");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "ran", "{out}");
}

/// Once the user has a change of their own in the transaction it is theirs:
/// the agent undoes and commits nothing in it.
#[gpui_kit::test]
fn an_agent_undoes_nothing_beside_the_users_changes(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = asked(&ui, cx, &tab, "x");
    db.answer_row(&["1", "x"]);
    ui.click(cx, "table-agent-card-allow");
    let id = finish(&ui, cx, task)["changes"][0]["id"].clone();
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.set_cell_for_test(1, 1, "mine", cx)));
    cx.run_until_parked();
    let sent = db.calls().len();
    call(&ui, cx, &tab, "table_read", json!({}));
    let out = call(&ui, cx, &tab, "table_edit", json!({ "undo": [id], "reason": "r" }));
    assert_eq!(out["status"], "not_run", "{out}");
    let out = call(&ui, cx, &tab, "table_commit", json!({ "reason": "r" }));
    assert_eq!((out["status"].as_str(), out["waits_for_user"].as_bool()), (Some("not_run"), Some(true)), "{out}");
    assert_eq!(db.calls().len(), sent, "nothing more was sent: {:?}", db.calls());
}

/// One row that can't be changed refuses the whole call: nothing is set.
#[gpui_kit::test]
fn a_call_with_one_bad_change_makes_none(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let out = call(&ui, cx, &tab, "table_edit", json!({ "cells": [{ "row": 0, "column": "name", "value": "x" }], "delete": [0], "reason": "r" }));
    assert_eq!(out["code"], "bad_args", "{out}");
    let out = call(&ui, cx, &tab, "table_edit", json!({ "add": [{ "nope": "1" }], "reason": "r" }));
    assert_eq!(out["code"], "bad_args", "{out}");
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    assert!(controls.read_with(cx, |c, cx| c.agent_pending_changes(cx).is_empty()) && db.calls().is_empty(), "{:?}", db.calls());
}

/// The user's Stop on the strip reaches the agent's edit whatever it waits
/// for: its card, or the user's own Commit. Nothing is sent, and it is told.
#[gpui_kit::test]
fn the_users_stop_ends_a_waiting_edit(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = asked(&ui, cx, &tab, "x");
    ui.click(cx, "query-agent-stop");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "cancelled", "nobody chose Deny: {out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("the user chose Stop")), "{out}");
    assert!(db.calls().is_empty(), "{:?}", db.calls());

    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.set_cell_for_test(0, 1, "mine", cx)));
    cx.run_until_parked();
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = start(&ui, cx, &tab, "table_edit", json!({ "cells": [{ "row": 1, "column": "name", "value": "y" }], "reason": "r" }));
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    }
    ui.look(cx, |window, _| assert_eq!(window.find("table-agent-held-0").label(), Some("RaviBot waits to edit 1 cell"), "the user sees what waits"));
    ui.click(cx, "query-agent-stop");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "not_run", "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("the user chose Stop")), "{out}");
    ui.look(cx, |window, _| assert!(window.try_find("table-agent-held-0").is_none(), "nothing waits any more"));
}

/// The user's Stop for a call whose action has run already leaves the user's
/// own statement, on its way after it, alone.
#[gpui_kit::test]
fn the_users_stop_never_cancels_the_users_own_statement(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    let note = || jnana_db::AgentNote { name: "Claude Code".into(), ..Default::default() };
    let mut id = 0;
    ui.act(cx, |window, cx| {
        controls.update(cx, |c, cx| {
            let cells = vec![jnana_query::AgentCell { row: 0, column: "name".into(), value: Some("agent's".into()) }];
            let plan = c.agent_plan_edit(&jnana_query::AgentEdit { cells, ..Default::default() }, "s1", cx).expect("planned");
            id = c.agent_run_edit(&plan, note(), "s1", window, cx).expect("made").expect("something to send").action;
        })
    });
    cx.run_until_parked();
    db.hold();
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.set_cell_for_test(1, 1, "mine", cx)));
    cx.run_until_parked();
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| assert!(!c.agent_user_stop_action(id, "s1", cx), "it has run")));
    cx.run_until_parked();
    assert!(!db.calls().iter().any(|c| c.contains("stop") || c.contains("roll back")), "{:?}", db.calls());
    db.release_all();
    cx.run_until_parked();
    let changes = controls.read_with(cx, |c, cx| c.agent_pending_changes(cx));
    assert_eq!(changes.iter().map(|c| (c.new.as_deref(), c.state)).collect::<Vec<_>>(), [(Some("agent's"), jnana_query::PendingState::Ran), (Some("mine"), jnana_query::PendingState::Ran)]);
}

/// What an agent is told after a transaction ends and while the user types:
/// how it ended and by whom, the committed rows still on show, and the cell
/// being typed in. Its line stays over the grid and opens its step.
#[gpui_kit::test]
fn the_end_and_the_users_typing_are_told(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = asked(&ui, cx, &tab, "x");
    db.answer_row(&["1", "x"]);
    ui.click(cx, "table-agent-card-allow");
    finish(&ui, cx, task);
    call(&ui, cx, &tab, "table_commit", json!({ "reason": "Keep it" }));
    let read = call(&ui, cx, &tab, "table_read", json!({}));
    assert_eq!((read["last_end"]["end"].as_str(), read["last_end"]["by"].as_str(), read["last_end"]["rows"].as_u64()), (Some("committed"), Some("you"), Some(1)), "{read}");
    assert_eq!(read["tab_state"]["committed_shown"], json!({ "changed": 1 }), "{read}");
    ui.look(cx, |window, _| assert!(window.try_find("table-agent-line-1-open").is_some(), "the committed call's line stays"));

    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |window, cx| controls.update(cx, |c, cx| c.begin_typing_for_test(1, 1, window, cx)));
    cx.run_until_parked();
    let read = call(&ui, cx, &tab, "table_read", json!({}));
    assert_eq!(read["tab_state"]["typing"], json!({ "key": { "id": "2" }, "column": "name" }), "{read}");
}

/// The words of every label drawn.
fn said(window: &gpui_kit::Window) -> Vec<String> {
    use gpui_kit::test::TestQueryExt as _;
    window.find_all_by_role(gpui_kit::Role::Label).iter().filter_map(|e| e.value().map(str::to_string)).collect()
}

/// The strip says how many changed rows are the agent's, each row carries its
/// mark, before and after Commit, and the line under the rows counts what was
/// committed until the next edit.
#[gpui_kit::test]
fn an_agents_rows_are_marked_before_and_after_commit(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = start(&ui, cx, &tab, "table_edit", json!({ "cells": [{ "row": 0, "column": "name", "value": "x" }, { "row": 1, "column": "name", "value": "y" }], "reason": "r" }));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    ui.click(cx, "table-agent-card-allow");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "ran", "{out}");
    ui.look(cx, |window, _| {
        assert_eq!(window.find("edit-note").label(), Some("2 by RaviBot"));
        assert_eq!(window.find("table-agent-line-1").label(), Some("RaviBot edited 2 cells"));
        assert!(window.try_find("agent-row-0").is_some() && window.try_find("agent-row-1").is_some());
    });
    let out = call(&ui, cx, &tab, "table_commit", json!({ "reason": "Keep it" }));
    assert_eq!(out["status"], "committed", "{out}");
    assert_eq!(db.calls().last().map(String::as_str), Some("commit for RaviBot"), "{:?}", db.calls());
    ui.look(cx, |window, _| {
        assert!(window.try_find("agent-row-0").is_some() && window.try_find("agent-row-1").is_some(), "the marks stay after Commit");
        assert_eq!(window.find("table-agent-line-1").label(), Some("RaviBot committed 2 cells"));
        assert!(said(window).iter().any(|l| l.contains("2 rows committed")), "{:?}", said(window));
    });
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.set_cell_for_test(0, 1, "mine", cx)));
    cx.run_until_parked();
    ui.look(cx, |window, _| assert!(!said(window).iter().any(|l| l.contains("rows committed")), "gone with the next edit"));
}

/// An agent's edit the server refuses: its line says it failed, the band gives
/// the reason and the server's words, and both go with the next edit.
#[gpui_kit::test]
fn an_agents_failed_edit_is_seen(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    db.fail_next("run", jnana_db::EditFailureKind::Refused, "ERROR: too long");
    let task = asked(&ui, cx, &tab, "x");
    ui.click(cx, "table-agent-card-allow");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "failed", "{out}");
    ui.look(cx, |window, _| {
        assert_eq!(window.find("table-agent-line-1").label(), Some("RaviBot’s edit failed; rolled back"));
        assert_eq!(window.find("table-agent-failed-1-words").label(), Some("Row 1, name was refused. Nothing of yours was in the transaction."));
        assert_eq!(window.find("table-agent-failed-1-detail").label(), Some("ERROR: too long"));
    });
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.set_cell_for_test(1, 1, "mine", cx)));
    cx.run_until_parked();
    ui.look(cx, |window, _| assert!(window.try_find("table-agent-line-1").is_none() && window.try_find("table-agent-failed-1-words").is_none()));
}

/// An agent's refused edit takes its earlier one with it: the band says both.
#[gpui_kit::test]
fn an_agents_earlier_edit_is_told_gone_too(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    edited_second(&ui, cx, &tab, &db);
    db.fail_next("run", jnana_db::EditFailureKind::Refused, "ERROR: too long");
    let task = asked(&ui, cx, &tab, "y");
    ui.click(cx, "table-agent-card-allow");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "failed", "{out}");
    ui.look(cx, |window, _| {
        assert_eq!(
            window.find("table-agent-failed-2-words").label(),
            Some("Row 1, name was refused. Nothing of yours was in the transaction. RaviBot’s earlier edit rolled back with it.")
        );
    });
}

/// The user rolls back between two calls: the commit is stopped, and
/// wait_transaction says who ended it, not the tab's session.
#[gpui_kit::test]
fn a_rollback_between_two_calls_is_told(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = asked(&ui, cx, &tab, "x");
    db.answer_row(&["1", "x"]);
    ui.click(cx, "table-agent-card-allow");
    finish(&ui, cx, task);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.roll_back_edits(cx)));
    cx.run_until_parked();
    let out = call(&ui, cx, &tab, "table_commit", json!({ "reason": "Keep it" }));
    assert_eq!(out["code"], "tab_changed", "{out}");
    let out = call(&ui, cx, &tab, "wait_transaction", json!({ "reason": "See how it ended" }));
    assert_eq!((out["status"].as_str(), out["last_end"]["by"].as_str()), (Some("rolled_back"), Some("user")), "{out}");
    assert!(!db.calls().iter().any(|c| c.contains("commit")), "{:?}", db.calls());
}

/// On a connection marked read only an agent's edit is refused, with no card.
#[gpui_kit::test]
fn a_read_only_connection_refuses_an_edit(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let mut twin = profile().clone();
    twin.id = uuid::Uuid::new_v4();
    twin.name = "Shop read only".into();
    twin.read_only = true;
    let id = twin.id;
    cx.update(|cx| jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| s.save(twin, cx)));
    cx.run_until_parked();
    let (tab, db) = setup_on(&ui, cx, id);
    let out = call(&ui, cx, &tab, "table_edit", set_name("x"));
    assert_eq!(out["code"], "read_only", "{out}");
    assert!(!tab.read_with(cx, |t, cx| t.results_controls().read(cx).agent_asking()) && db.calls().is_empty(), "{:?}", db.calls());
}

/// Always allow writes: the edit runs with no card, and says why.
#[gpui_kit::test]
fn an_always_allowed_edit_runs_with_no_card(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, true, "2026-12-23 10:00")));
    call(&ui, cx, &tab, "table_read", json!({}));
    db.answer_row(&["1", "x"]);
    let out = call(&ui, cx, &tab, "table_edit", set_name("x"));
    assert_eq!((out["status"].as_str(), out["by"].as_str()), (Some("ran"), Some("always_allow")), "{out}");
    ui.look(cx, |window, _| {
        assert!(window.try_find("table-agent-card-allow").is_none());
        assert!(window.try_find("query-agent-allowed").is_some(), "the strip says what is always allowed");
    });
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, false, "")));
}

/// The idle limit rolls the agent's transaction back while its next card
/// waits: the card goes, and nothing of it can run.
#[gpui_kit::test]
fn an_idle_rollback_takes_the_waiting_card_away(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = asked(&ui, cx, &tab, "x");
    db.answer_row(&["1", "x"]);
    ui.click(cx, "table-agent-card-allow");
    finish(&ui, cx, task);
    let task = asked(&ui, cx, &tab, "y");
    let sent = db.calls().len();
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.idle_rollback_for_test(cx)));
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "not_run", "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("rolled back while the card waited")), "{out}");
    assert!(!controls.read_with(cx, |c, _| c.agent_asking()));
    assert_eq!(db.calls().len(), sent, "{:?}", db.calls());
}

/// A connection another agent's session holds is its own: the refusal names it.
#[gpui_kit::test]
fn another_agents_connection_is_refused_by_name(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    cx.update(|cx| jnana::agents::hold_by_another_for_test("OtherBot", profile().id, cx));
    let out = call(&ui, cx, &tab, "table_edit", set_name("x"));
    assert_eq!(out["code"], "connection_busy", "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("OtherBot")), "{out}");
    assert!(db.calls().is_empty(), "{:?}", db.calls());
}

/// The agent leaves while its code waits on a card: the run ends as the
/// agent's own doing, the card goes, and nothing is sent.
#[gpui_kit::test]
fn an_agent_that_leaves_mid_run_takes_its_card_along(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let file = tab.entity_id().as_u64();
    let code = format!(
        "async () => {{ await jnana.table_read({{ file: {file} }}); return await jnana.table_edit({{ file: {file}, cells: [{{ row: 0, column: 'name', value: 'x' }}], reason: 'Fix the name' }}); }}"
    );
    let _run = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "codemode", json!({ "code": code, "reason": "Fix the name" }), cx));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    cx.update(jnana::agents::goodbye_for_test);
    pump(&ui, cx, |cx| !controls.read_with(cx, |c, _| c.agent_asking()));
    ui.look(cx, |window, _| assert!(window.try_find("query-agent-stop-run").is_none(), "nothing runs there any more"));
    assert!(db.calls().is_empty(), "{:?}", db.calls());
}

/// A code run whose `table_edit` waits on its card answers paused, saying so,
/// and the strip of the user's tab, which this run is the first to work in,
/// names the run and can stop it.
#[gpui_kit::test]
fn a_code_run_pauses_on_the_table_card(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let file = tab.entity_id().as_u64();
    let code = format!(
        "async () => {{ await jnana.table_read({{ file: {file} }}); return await jnana.table_edit({{ file: {file}, cells: [{{ row: 0, column: 'name', value: 'x' }}], reason: 'Fix the name' }}); }}"
    );
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "codemode", json!({ "code": code, "reason": "Fix the name", "wait_ms": 4000 }), cx));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    // The code runs on a thread of its own, in real time.
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    let out = finish(&ui, cx, task);
    assert_eq!((out["status"].as_str(), out["pending"][0]["waits_for"].as_str()), (Some("paused"), Some("approval")), "{out}");
    assert_eq!(out["pending"][0]["request"]["card"], "table_card", "{out}");
    ui.look(cx, |window, _| assert!(window.try_find("query-agent-stop-run").is_some(), "the strip can stop the run"));
    assert!(db.calls().is_empty(), "{:?}", db.calls());
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "stop", json!({ "run": out["run"] }), cx));
    finish(&ui, cx, task);
}

/// A user who takes their time doesn't break the script: answered after more
/// than a card's ten minutes, the step goes on and the code commits.
#[gpui_kit::test]
fn a_card_answered_after_eleven_minutes_lets_the_code_go_on(cx: &mut TestAppContext) {
    let ui = boot(cx);
    // Or the waiting card's animation draws every frame of the eleven
    // minutes the clock jumps.
    cx.update(|cx| cx.set_reduce_motion(true));
    let (tab, db) = setup(&ui, cx);
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let file = tab.entity_id().as_u64();
    let code = format!(
        "async () => {{ await jnana.table_read({{ file: {file} }}); await jnana.table_edit({{ file: {file}, cells: [{{ row: 0, column: 'name', value: 'x' }}], reason: 'Fix the name' }}); return await jnana.table_commit({{ file: {file}, reason: 'Keep it' }}); }}"
    );
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "codemode", json!({ "code": code, "reason": "Fix the name", "wait_ms": 4000 }), cx));
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    pump(&ui, cx, |cx| controls.read_with(cx, |c, _| c.agent_asking()));
    let paused = finish(&ui, cx, task);
    assert_eq!(paused["status"], "paused", "{paused}");
    cx.executor().advance_clock(Duration::from_secs(11 * 60));
    cx.run_until_parked();
    assert!(controls.read_with(cx, |c, _| c.agent_asking()), "the card still waits");
    db.answer_row(&["1", "x"]);
    ui.click(cx, "table-agent-card-allow");
    let (window, workspace) = (ui.window, ui.workspace.clone());
    let task = cx.update(|cx| jnana::agents::call_tool_for_test(window, workspace, "wait", json!({ "run": paused["run"] }), cx));
    let out = finish(&ui, cx, task);
    assert_eq!((out["status"].as_str(), out["result"]["status"].as_str()), (Some("completed"), Some("committed")), "{out}");
    assert_eq!(db.calls().last().map(String::as_str), Some("commit for RaviBot"), "{:?}", db.calls());
}

/// Rolled back behind the agent between two edits: the next is not sent, once.
#[gpui_kit::test]
fn an_edit_after_a_rollback_behind_the_agent_is_refused_once(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    let (window, workspace) = (ui.window, ui.workspace.clone());
    cx.update(|cx| jnana::agents::follow_registry_for_test(window, workspace, cx));
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, true, "2026-12-23 10:00")));
    call(&ui, cx, &tab, "table_read", json!({}));
    db.answer_row(&["1", "x"]);
    // The session publishes the transaction before the change answers.
    let asked = db.calls().len();
    db.hold();
    let task = start(&ui, cx, &tab, "table_edit", set_name("x"));
    pump(&ui, cx, |_| db.calls().len() > asked);
    let txn = jnana_db::TxnId::for_test(9);
    session(cx, vec![jnana_db::SessionEvent::TxnOpened(txn), published(1, jnana_db::Link::Connected, Some(txn))]);
    db.release_all();
    let first = finish(&ui, cx, task);
    assert_eq!(first["status"], "ran", "{first}");
    call(&ui, cx, &tab, "table_read", json!({}));
    let ended = jnana_db::SessionEvent::TxnRolledBack { txn, cause: jnana_db::RollbackCause::Timeout, statements: 1, rows_changed: 1 };
    session(cx, vec![ended, published(2, jnana_db::Link::Connected, None)]);
    let controls = tab.read_with(cx, |t, _| t.results_controls().clone());
    ui.act(cx, |_, cx| controls.update(cx, |c, cx| c.idle_rollback_for_test(cx)));
    let sent = db.calls().len();
    let out = call(&ui, cx, &tab, "table_edit", set_name("y"));
    assert_eq!((out["code"].as_str(), out["status"].as_str()), (Some("transaction_lost"), Some("not_run")), "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("were rolled back at") && m.contains("nothing of them is saved")), "{out}");
    assert_eq!(db.calls().len(), sent, "{:?}", db.calls());
    call(&ui, cx, &tab, "table_read", json!({}));
    db.answer_row(&["1", "y"]);
    // The tab still keeps the rolled-back change, the agent's own: both
    // refusals say whose it is and how it is forgotten.
    assert!(out["message"].as_str().is_some_and(|m| m.contains("table_rollback forgets them")), "{out}");
    call(&ui, cx, &tab, "table_read", json!({}));
    let kept = call(&ui, cx, &tab, "table_edit", set_name("y"));
    assert_eq!(kept["code"], "unsaved_changes", "told the loss once: {kept}");
    let message = kept["message"].as_str().unwrap_or_default();
    assert!(message.contains("your own changes are kept") && message.contains("table_rollback forgets them"), "{kept}");
    assert!(!message.contains("user's values"), "nothing of the user's stands there: {kept}");
    let forgot = call(&ui, cx, &tab, "table_rollback", json!({ "reason": "Start again" }));
    assert_eq!(forgot["status"], "rolled_back", "{forgot}");
    call(&ui, cx, &tab, "table_read", json!({}));
    db.answer_row(&["1", "y"]);
    let again = call(&ui, cx, &tab, "table_edit", set_name("y"));
    assert_eq!(again["status"], "ran", "{again}");
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, false, "")));
}

/// The agent's own table_rollback is no loss: its next edit runs.
#[gpui_kit::test]
fn an_agents_own_rollback_is_not_told_as_a_loss(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    let (window, workspace) = (ui.window, ui.workspace.clone());
    cx.update(|cx| jnana::agents::follow_registry_for_test(window, workspace, cx));
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, true, "2026-12-23 10:00")));
    call(&ui, cx, &tab, "table_read", json!({}));
    db.answer_row(&["1", "x"]);
    let asked = db.calls().len();
    db.hold();
    let task = start(&ui, cx, &tab, "table_edit", set_name("x"));
    pump(&ui, cx, |_| db.calls().len() > asked);
    let txn = jnana_db::TxnId::for_test(9);
    session(cx, vec![jnana_db::SessionEvent::TxnOpened(txn), published(1, jnana_db::Link::Connected, Some(txn))]);
    db.release_all();
    assert_eq!(finish(&ui, cx, task)["status"], "ran");
    let back = call(&ui, cx, &tab, "table_rollback", json!({ "reason": "Not that one" }));
    assert_eq!(back["status"], "rolled_back", "{back}");
    let ended = jnana_db::SessionEvent::TxnRolledBack { txn, cause: jnana_db::RollbackCause::Agent, statements: 1, rows_changed: 1 };
    session(cx, vec![ended, published(2, jnana_db::Link::Connected, None)]);
    call(&ui, cx, &tab, "table_read", json!({}));
    db.answer_row(&["1", "y"]);
    let again = call(&ui, cx, &tab, "table_edit", set_name("y"));
    assert_eq!(again["status"], "ran", "{again}");
    cx.update(|cx| jnana_ui::AppPrefs::update(cx, |p| p.agents.set_allowed(AGENT, jnana_db::AllowKind::Writes, false, "")));
}

/// Puts the keyboard on the card's button `id`: a click on the card, then
/// Tab until it has it.
fn tab_to(ui: &Ui, cx: &mut TestAppContext, id: &'static str) {
    ui.click(cx, "table-agent-card");
    for _ in 0..6 {
        if ui.look(cx, |window, _| window.find(id).focused() == Some(true)) {
            return;
        }
        ui.press(cx, "tab");
    }
    panic!("Tab doesn't reach {id}");
}

/// ↵ on a focused button of the card presses that button, and nothing else.
#[gpui_kit::test]
fn enter_on_a_card_button_presses_that_button(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, db) = setup(&ui, cx);
    call(&ui, cx, &tab, "table_read", json!({}));
    let task = asked(&ui, cx, &tab, "x");
    tab_to(&ui, cx, "table-agent-card-deny");
    ui.press(cx, "enter");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "declined", "{out}");
    assert!(db.calls().is_empty(), "{:?}", db.calls());

    let task = asked(&ui, cx, &tab, "x");
    db.answer_row(&["1", "x"]);
    tab_to(&ui, cx, "table-agent-card-allow");
    ui.press(cx, "enter");
    let out = finish(&ui, cx, task);
    assert_eq!(out["status"], "ran", "{out}");
}

/// E7: an argument the tool doesn't take is named, and nothing runs.
#[gpui_kit::test]
fn an_unknown_argument_is_refused_by_name(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let (tab, _db) = setup(&ui, cx);
    let out = call(&ui, cx, &tab, "table_read", json!({ "where": "id = 1" }));
    assert_eq!(out["code"], "bad_args", "{out}");
    assert!(out["message"].as_str().is_some_and(|m| m.contains("table_read has no argument \"where\"")), "{out}");
}
