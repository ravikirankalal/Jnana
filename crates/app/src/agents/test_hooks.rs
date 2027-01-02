//! Hooks the headless tests use to drive the agents hub without a socket
//! (compiled for tests and the `test-support` feature only).
//!
//! Not here: anything the product itself calls (the other agents modules).

use gpui_kit::{App, AppContext as _, Entity, WeakEntity};
use jnana_terminal::TerminalTab;
use serde_json::Value;

use super::errors::AgentError;
use super::{ClientId, GlobalHub, Hub, reconnect, session_state, tools};

/// For the headless tests (QA D-A): an agent session `name` holding
/// `connection`, with the hub (made as `start` makes it, without the
/// socket) following merges.
#[doc(hidden)]
pub fn hold_for_test(name: &str, connection: uuid::Uuid, cx: &mut App) {
    let hub = match Hub::try_global(cx) {
        Some(hub) => hub,
        None => {
            let hub = cx.new(|_| Hub::default());
            cx.set_global(GlobalHub(hub.clone()));
            super::service::follow_profile_merges(&hub, cx);
            hub
        }
    };
    hub.update(cx, |h, _| {
        let now = chrono::Utc::now();
        let token = h.sessions.issue(name, "/test", TEST_CLIENT, now);
        h.sessions.hold(&token, connection, now);
    });
}

/// For the headless tests: `connection` passes to another agent's session,
/// named `name`, so [`hold_for_test`]'s agent finds it held.
#[doc(hidden)]
pub fn hold_by_another_for_test(name: &str, connection: uuid::Uuid, cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    hub.update(cx, |h, _| {
        let now = chrono::Utc::now();
        h.sessions.release(connection, now);
        let token = h.sessions.issue(name, "/other", TEST_CLIENT + 1, now);
        h.sessions.hold(&token, connection, now);
    });
}

/// For the headless tests: [`hold_for_test`]'s agent has a client that is
/// connected (one end of a socket pair), which the status bar names.
#[doc(hidden)]
pub fn connect_for_test(name: &str, cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    let (stream, _) = std::os::unix::net::UnixStream::pair().expect("a socket pair");
    hub.update(cx, |h, cx| {
        h.clients.push(super::Client { id: TEST_CLIENT, name: name.to_string(), path: "/test".into(), stream });
        cx.notify();
    });
}

/// The client id [`hold_for_test`]'s session is held by.
const TEST_CLIENT: ClientId = 9_000;

/// For the headless tests (QA round 2): terminal `tab` becomes the own
/// terminal of [`hold_for_test`]'s agent, as `open_terminal` makes it (its
/// session's, with the agent's name on it).
#[doc(hidden)]
pub fn give_terminal_for_test(tab: &Entity<TerminalTab>, cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    let Some((name, token)) = hub.read(cx).sessions.of_client(TEST_CLIENT).map(|s| (s.name.clone(), s.token.clone())) else { return };
    let agent = jnana_db::AgentSession { name: name.as_str().into(), read_only: false, ask_writes: false };
    tab.update(cx, |t, cx| t.set_agent(agent, cx));
    hub.update(cx, |h, cx| h.add_terminal(TEST_CLIENT, tab, cx));
    tab.update(cx, |t, cx| t.set_last_agent(Some(jnana_terminal::LastAgent { name, session: Some(token), display: None }), cx));
}

/// For the headless tests (QA round 2): [`hold_for_test`]'s agent's client
/// goes, as when its socket closes: what Jnana does then (its terminals
/// say it left, the log says "left", the session waits for the grace).
#[doc(hidden)]
pub fn leave_for_test(cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    hub.update(cx, |h, cx| {
        let name = h.sessions.of_client(TEST_CLIENT).map(|s| s.name.clone()).unwrap_or_default();
        h.client_left(TEST_CLIENT, &name, cx);
    });
}

/// For the headless tests (QA Run 11b): [`hold_for_test`]'s agent says
/// goodbye (a clean leave): its session ends at once unless a terminal of
/// its own has its transaction open.
#[doc(hidden)]
pub fn goodbye_for_test(cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    hub.update(cx, |h, cx| {
        let Some((token, name)) = h.sessions.of_client(TEST_CLIENT).map(|s| (s.token.clone(), s.name.clone())) else { return };
        let txn: Vec<uuid::Uuid> = h
            .live
            .get(&token)
            .map(|l| l.terminals.iter().filter_map(WeakEntity::upgrade).filter(|t| t.read(cx).agent_own_txn().is_some()).map(|t| t.read(cx).connection()).collect())
            .unwrap_or_default();
        h.ending = Some(TEST_CLIENT);
        h.client_left(TEST_CLIENT, &name, cx);
        h.ending = None;
        if let Some(s) = h.sessions.get_mut(&token) {
            s.end_clean(chrono::Utc::now(), txn);
        }
        let gone = h.expire(cx);
        drop(gone);
    });
}

/// For the headless tests (Run 12d): [`hold_for_test`]'s agent registers
/// `name` (17g), as `register` does.
#[doc(hidden)]
pub fn register_name_for_test(name: &str, cx: &mut App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    hub.update(cx, |h, _| {
        let Some(token) = h.sessions.of_client(TEST_CLIENT).map(|s| s.token.clone()) else { return };
        if let Some(s) = h.sessions.get_mut(&token) {
            s.identity.name = Some(name.to_string());
        }
    });
}

/// For the headless tests (the stuck-terminal fix): what a call that runs
/// `sql` in `tab` answers at once on a terminal it can't run in.
#[doc(hidden)]
pub fn not_connected_for_test(tab: &Entity<TerminalTab>, sql: &str, cx: &App) -> Option<Value> {
    tools::not_connected_answer(tab, sql, cx).or_else(|| session_state::closed_terminal_answer(tab, sql, cx))
}

/// The same for a query file's or table tab's run.
#[doc(hidden)]
pub fn tab_not_connected_for_test(tab: &Entity<jnana_query::QueryTab>, cx: &App) -> Option<Value> {
    session_state::tab_not_connected(tab, serde_json::json!([{ "sql": "select 1" }]), cx)
}

/// The `connection_state` and `transaction` an answer about terminal `tab`
/// carries.
#[doc(hidden)]
pub fn run_state_for_test(tab: &Entity<TerminalTab>, cx: &App) -> (Value, Value) {
    (session_state::terminal_state(tab, cx), session_state::terminal_transaction(tab, cx))
}

/// The `app_state` of the first answer of [`hold_for_test`]'s agent.
#[doc(hidden)]
pub fn app_state_for_test(workspace: Entity<crate::Workspace>, cx: &mut App) -> Value {
    session_state::app_state(TEST_CLIENT, false, Some(workspace), None, cx)
}

/// For the headless tests (QA round 2, item 5): Jnana commits by itself
/// after step `step` of the agent in its terminal `tab` (Always allow
/// commits), answering `answer` (JSON text): Jnana's line on the agent's
/// thread.
#[doc(hidden)]
pub fn note_commit_for_test(tab: &Entity<TerminalTab>, step: Option<u32>, answer: &str, cx: &mut App) {
    let connection = tab.read(cx).connection();
    let agent = tab.read(cx).agent_name().unwrap_or("Agent").to_string();
    let answer: Value = serde_json::from_str(answer).unwrap_or(Value::Null);
    tools::note_jnana_commit(tab, connection, &agent, step, &answer, cx);
}

/// For the headless tests: a saved-code step (`tool` is `codemode.save`,
/// `codemode.get`, ...) of [`hold_for_test`]'s agent, named `name`, as the
/// code run's host records it; its step number on the Agent page.
#[doc(hidden)]
pub fn saved_step_for_test(tool: &str, name: &str, cx: &mut App) -> Option<u32> {
    // The step is recorded for a connected client: give the test agent one.
    let hub = Hub::try_global(cx)?;
    hub.update(cx, |h, _| join_test_client(h));
    let args = serde_json::json!({ "name": name, "reason": "test" });
    let result = Ok(serde_json::json!({ "status": "ok" }));
    super::code::record_saved_step(TEST_CLIENT, jnana_terminal::CodeRunStep::new("c1", 1), tool, &args, &result, cx)
}

/// Gives the test agent a connected client, as a socket's would be.
fn join_test_client(h: &mut Hub) {
    if h.client_name(TEST_CLIENT).is_none()
        && let Ok((stream, _other)) = std::os::unix::net::UnixStream::pair()
    {
        let agent = h.sessions.of_client(TEST_CLIENT).map(|s| s.name.clone()).unwrap_or_default();
        h.clients.push(super::Client { id: TEST_CLIENT, name: agent, path: "/test".into(), stream });
    }
}

/// For the headless tests: [`hold_for_test`]'s agent calls `tool` with
/// `args` as over its socket, in the test window; its answer, or its
/// refusal as JSON.
#[doc(hidden)]
pub fn call_tool_for_test(
    window: gpui_kit::AnyWindowHandle,
    workspace: Entity<crate::Workspace>,
    tool: &str,
    args: Value,
    cx: &mut App,
) -> gpui_kit::Task<Result<Value, Value>> {
    call_for_test(window, workspace, tool, args, false, cx)
}

/// [`call_tool_for_test`] with what the service puts on every answer that
/// leaves: `app_state` on the first, then `since_last_call` and `now`.
#[doc(hidden)]
pub fn call_tool_told_for_test(
    window: gpui_kit::AnyWindowHandle,
    workspace: Entity<crate::Workspace>,
    tool: &str,
    args: Value,
    cx: &mut App,
) -> gpui_kit::Task<Result<Value, Value>> {
    call_for_test(window, workspace, tool, args, true, cx)
}

/// The registry is followed already.
struct FollowingForTest;
impl gpui_kit::Global for FollowingForTest {}

/// Follows what ends a transaction and what changes between calls, as the
/// service does from its start: for a test that pushes session events and
/// calls tools without the told form.
#[doc(hidden)]
pub fn follow_registry_for_test(window: gpui_kit::AnyWindowHandle, workspace: Entity<crate::Workspace>, cx: &mut App) {
    if cx.try_global::<FollowingForTest>().is_some() {
        return;
    }
    let startup = cx.new(|_| crate::startup::Startup::of_workspace(workspace));
    let target = super::Target { window, startup };
    cx.set_global(FollowingForTest);
    session_state::news::start(&target, cx);
    let registry = jnana_connections::ConnectionRegistry::global(cx);
    cx.subscribe(&registry, move |_, event: &jnana_connections::RegistryEvent, cx| {
        super::wait_tools::on_registry(event, &target, cx);
        super::held_commits::on_registry(event, cx);
        super::reconnect::on_registry(event, cx);
    })
    .detach();
}

fn call_for_test(
    window: gpui_kit::AnyWindowHandle,
    workspace: Entity<crate::Workspace>,
    tool: &str,
    args: Value,
    told: bool,
    cx: &mut App,
) -> gpui_kit::Task<Result<Value, Value>> {
    if let Some(hub) = Hub::try_global(cx) {
        hub.update(cx, |h, _| join_test_client(h));
    }
    let startup = cx.new(|_| crate::startup::Startup::of_workspace(workspace));
    let target = super::Target { window, startup };
    if told {
        follow_registry_for_test(window, target.startup.read(cx).workspace().expect("the workspace"), cx);
    }
    let tool = tool.to_string();
    cx.spawn(async move |cx| {
        let mut result = tools::run(TEST_CLIENT, &tool, &args, &target, cx).await;
        if told {
            cx.update(|cx| {
                if Hub::try_global(cx).is_some_and(|h| h.update(cx, |h, _| h.first_answer(TEST_CLIENT))) {
                    session_state::put_app_state(TEST_CLIENT, false, &mut result, &target, cx);
                }
                session_state::news::stamp(TEST_CLIENT, &mut result, &target, cx);
            });
        }
        let answer = result.map_err(|e| e.to_json());
        // Every answer a test gets is of its tool's declared shape.
        if let Ok(v) = &answer
            && super::code::did_nothing(v).is_none()
            && let Some(shape) = super::answers::schema(&tool)
            && let Some(wrong) = super::answers::mismatch(&shape, v, &tool)
        {
            panic!("an answer of {tool} is not as declared: {wrong}\n{v}");
        }
        answer
    })
}

/// For the headless tests (QA D-A2): the answer [`hold_for_test`]'s agent
/// gets next for a call that ran to `result` with no connection argument
/// (a terminal handle), as [`tools::run`] marks it.
#[doc(hidden)]
pub fn next_answer_for_test(result: Result<Value, AgentError>, cx: &mut App) -> Result<Value, AgentError> {
    let since = Hub::try_global(cx).map(|h| h.update(cx, |h, _| h.take_merged_since(TEST_CLIENT))).unwrap_or_default();
    tools::merged_since_note(result, &since, cx)
}

/// For the headless tests (QA D-A): the answer a tool call with `args`
/// gives when it ran to `result`, as [`tools::run`] marks it for a
/// merged-away connection id.
#[doc(hidden)]
pub fn answer_for_test(args: &Value, result: Result<Value, AgentError>, cx: &App) -> Result<Value, AgentError> {
    match tools::merged_connection_arg(args, cx) {
        Some((was, now, name)) => tools::mark_merged(result, was, now, &name),
        None => result,
    }
}

/// For the headless tests (canvas terminal-offline): `agent`'s reconnect
/// of `connection` with `why`, answered as the tool answers it.
#[doc(hidden)]
pub async fn reconnect_connection_for_test(agent: &str, connection: uuid::Uuid, why: &str, cx: &mut gpui_kit::AsyncApp) -> Result<Value, AgentError> {
    let name = cx.update(|cx| {
        jnana_connections::ProfileStore::global(cx).read(cx).profile(connection).map(tools::agent_name).unwrap_or_default()
    });
    let outcome = reconnect::reconnect_connection_now(agent, connection, why, cx).await;
    reconnect::answer(&outcome, &name)
}
