//! The tools an agent gets (docs/AGENTS.md, docs/PHASE9.md). Smaller than
//! the debug test driver's on purpose: an allowed agent sees connections
//! and works in any terminal tab, its own or the user's, under one set of
//! rules (board AN: no agent mode); it never clicks, reads passwords or
//! changes settings. It types into the user's prompt only to ask them to
//! run something (`collab_tools`).

use std::time::{Duration, Instant};

use gpui_kit::{App, AppContext as _, AsyncApp, Entity};
use jnana_connections::{ConnStatus, ConnectionRegistry, StatementLog};
use super::access::{AgentAccess, access_of};
use jnana_db::{ConnectionProfile, Engine};
use jnana_terminal::{Block, TerminalTab};
use jnana_ui::AppPrefs;
use serde_json::{Value, json};
use uuid::Uuid;

use super::errors::{AgentError, Code, bad_args, busy, client_gone, err, still_opening, window_gone};
use super::{ClientId, Hub, Target};
use crate::Workspace;

/// Phase 8's tools, in the order `tools/list` gives them (phase 9's follow,
/// [`super::collab_tools::TOOLS`]).
pub const TOOLS: [&str; 6] = ["list_connections", "open_terminal", "run", "read_terminal", "stop", "recent_runs"];

/// Whether `name` is one of the agents' tools (phase 8's or phase 9's).
pub fn is_tool(name: &str) -> bool {
    TOOLS.contains(&name) || super::code::TOOLS.contains(&name) || super::identity::TOOLS.contains(&name) || super::collab_tools::TOOLS.contains(&name) || super::object_tools::TOOLS.contains(&name) || super::file_tools::TOOLS.contains(&name) || super::result_tools::TOOLS.contains(&name) || super::table_tools::TOOLS.contains(&name) || super::wait_tools::TOOLS.contains(&name) || super::check_tools::TOOLS.contains(&name) || super::catalog_tools::TOOLS.contains(&name) || super::reconnect::TOOLS.contains(&name)
}

const OPEN_TIMEOUT: Duration = Duration::from_secs(30);
/// open_terminal's default wait (QA Run 12 item 9): the connection's own
/// sign-in deadline and then the terminal's for its own session, so a
/// cold connect that fails answers with its reason, never "still
/// opening" a moment before the failure.
const OPEN_TERMINAL_WAIT: Duration = jnana_db::connect::SIGN_IN_TIMEOUT.saturating_add(jnana_terminal::CONNECT_TIMEOUT);
/// How long `run` waits for the run to end, by default.
const RUN_WAIT_MS: u64 = 120_000;
/// How long the agent's input shows on its line before it runs, by
/// default: long enough to see, short enough not to slow the agent down
/// (the user asked for fast and transparent). `preview_ms` changes it.
const PREVIEW_MS: u64 = 150;
const MAX_PREVIEW_MS: u64 = 3_000;
/// How often `run` looks whether its block ended.
const POLL: Duration = Duration::from_millis(20);
/// Output lines returned per block; the rest is counted.
const MAX_LINES: usize = 200;

/// A tool's answer, or its refusal in the one shape (phase 14d).
pub(super) type Res = Result<Value, AgentError>;

/// Every tool call. Phase 15c (decision 10): a connection id that was
/// merged away is read as the connection it was merged into, and the
/// answer says so in `connection_merged`. It isn't an error and carries no
/// hint to retry: the call ran on the kept connection.
pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let mark = super::record::mark(cx);
    let result = run_marked(client, tool, args, t, cx).await;
    // The log shows what the agent was told (canvas agent activity).
    super::record::after_call(client, tool, args, &result, mark, t, cx).await;
    result
}

async fn run_marked(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let result = match cx.update(|cx| merged_connection_arg(args, cx)) {
        None => run_tool(client, tool, args, t, cx).await,
        Some((was, now, name)) => {
            let mut args = args.clone();
            args["connection"] = json!(now.to_string());
            let result = run_tool(client, tool, &args, t, cx).await;
            mark_merged(result, was, now, &name)
        }
    };
    // QA D-A2: a merge that moved this session's hold (and its terminals)
    // is told on its next answer, even one through a terminal handle.
    let since = cx.update(|cx| Hub::try_global(cx).map(|h| h.update(cx, |h, _| h.take_merged_since(client))).unwrap_or_default());
    cx.update(|cx| merged_since_note(result, &since, cx))
}

/// `result` with `connection_merged` for the first of `since` it doesn't
/// carry yet (a call naming the old id already has it).
pub(super) fn merged_since_note(result: Res, since: &[(Uuid, Uuid)], cx: &App) -> Res {
    let carried = |r: &Res| match r {
        Ok(v) => v.get("connection_merged").is_some(),
        Err(e) => e.extra.as_ref().is_some_and(|x| x.get("connection_merged").is_some()),
    };
    let Some(&(was, now)) = since.first() else { return result };
    if carried(&result) {
        return result;
    }
    let name = jnana_connections::ProfileStore::try_global(cx)
        .and_then(|s| s.read(cx).profile(now).map(agent_name))
        .unwrap_or_else(|| now.to_string());
    mark_merged(result, was, now, &name)
}

/// QA D-A: every answer for a merged-away id says so, a refusal too.
pub(super) fn mark_merged(result: Res, was: Uuid, now: Uuid, name: &str) -> Res {
    match result {
        Ok(mut out) => {
            if let Some(o) = out.as_object_mut() {
                o.insert("connection_merged".into(), connection_merged_json(was, now, name));
            }
            Ok(out)
        }
        Err(e) => Err(merged_refusal(e, was, now, name)),
    }
}

/// A refusal for a call on a merged-away id: it carries
/// `connection_merged` and names the kept connection it was tried on.
pub(super) fn merged_refusal(mut e: AgentError, was: Uuid, now: Uuid, name: &str) -> AgentError {
    let mut extra = match e.extra.take() {
        Some(Value::Object(o)) => o,
        _ => serde_json::Map::new(),
    };
    extra.insert("connection_merged".into(), connection_merged_json(was, now, name));
    e.extra = Some(Value::Object(extra));
    if !e.message.contains(name) {
        e.message = format!("{} (on {name}: the connection id {was} was merged into it, id {now})", e.message.trim_end_matches('.'));
    }
    e
}

/// `args.connection` when it is the id of a connection merged into another:
/// (the old id, the kept id, the kept connection's name).
pub(super) fn merged_connection_arg(args: &Value, cx: &App) -> Option<(Uuid, Uuid, String)> {
    let was = Uuid::parse_str(str_arg(args, "connection")?.trim()).ok()?;
    let store = jnana_connections::ProfileStore::try_global(cx)?;
    let store = store.read(cx);
    if store.profile(was).is_some() {
        return None;
    }
    let now = store.resolve(was);
    let kept = store.profile(now)?;
    (now != was).then(|| (was, now, agent_name(kept)))
}

/// The note on an answer given for a merged-away id.
pub(super) fn connection_merged_json(was: Uuid, now: Uuid, name: &str) -> Value {
    json!({
        "was": was.to_string(),
        "now": now.to_string(),
        "note": format!("The user's two saved copies of this connection were merged into {name}; this ran on {name} ({now}). Use that id from now on."),
    })
}

async fn run_tool(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    // The user's rule (16 Dec): no agent action starts while the user is
    // deciding (Preferences, any dialog, sheet or popover, a waiting
    // prompt). The call holds until they are done, then goes on.
    let hold = super::hold::hold(client, tool, args, t, cx).await;
    if let super::hold::Hold::Answer(answer) = hold {
        return Ok(answer);
    }
    // Run 9: the time it waited goes with its run (its block's timing) and
    // into its answer (held_ms).
    let marked = hold.mark(args);
    let mut result = run_free(client, tool, marked.as_ref().unwrap_or(args), t, cx).await;
    if let Ok(v) = &mut result {
        if let Some(marked) = &marked {
            super::hold::note_on_answer(v, marked);
        }
        // QA Run 11 (a4): a statement that failed is said at the top.
        if matches!(tool, "run" | "run_file" | "ask_to_run") {
            say_failures(v);
        }
    }
    result
}

/// An answer whose blocks failed says so at its top (QA Run 11: only the
/// block said "error"): `status` "failed" when every statement failed,
/// "completed_with_errors" when some did; `failed` (how many) and a
/// one-line `message` ("1 of 1 statement failed: ERROR: …"). A status that
/// already says what happened (cancelled, declined, needs_user, running,
/// …) stays; the blocks keep their own detail.
pub(crate) fn say_failures(v: &mut Value) {
    // ask_to_run's answer carries its one block under `block`.
    let blocks: Vec<Value> = match (v.get("blocks").and_then(Value::as_array), v.get("block").filter(|b| b.is_object())) {
        (Some(bs), _) => bs.clone(),
        (None, Some(b)) => vec![b.clone()],
        _ => return,
    };
    let failed =|b: &Value| matches!(b.get("status").and_then(Value::as_str), Some("error" | "failed" | "dry_run_failed"));
    let statements = |b: &Value| b.get("statements").and_then(Value::as_array).map_or(1, |s| s.len().max(1));
    let bad: Vec<&Value> = blocks.iter().filter(|b| failed(b)).collect();
    let Some(first) = bad.first() else { return };
    let total: usize = blocks.iter().map(statements).sum();
    let n: usize = bad.iter().map(|b| statements(b)).sum::<usize>().min(total);
    let why = first
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .map(|m| format!(": {}", m.trim()))
        .unwrap_or_default();
    let noun = if total == 1 { "statement" } else { "statements" };
    let message = format!("{n} of {total} {noun} failed{why}");
    let plain = v.get("status").and_then(Value::as_str).is_none_or(|s| matches!(s, "done" | "ok" | "completed" | "approved" | "ran"));
    if plain {
        v["status"] = json!(if bad.len() == blocks.len() { "failed" } else { "completed_with_errors" });
    }
    v["failed"] = json!(n);
    if v.get("message").is_none_or(Value::is_null) {
        v["message"] = json!(message);
    } else {
        v["failed_message"] = json!(message);
    }
}

/// A call no longer held.
async fn run_free(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    // The user's rule: a confirmation (Run anyway, Run it, a typed name)
    // blocks the window; nothing acts there behind it.
    if super::prompts::guarded(tool, args)
        && let Some(prompt) = cx.update(|cx| super::prompts::open_prompt(t, cx))
    {
        return Err(super::prompts::refusal(&prompt));
    }
    // Canvas terminal-offline (f1): run reconnects by itself when its
    // terminal's server wasn't answering, within reconnect's limits, in
    // plain sight; the answer says so in `reconnected`.
    if tool == "run"
        && args.get("_request").is_none()
        && let Ok((tab, _)) = runnable_terminal(client, args, t, cx)
    {
        let reason = str_arg(args, "reason").unwrap_or("").to_string();
        if let Some(reconnected) = super::reconnect::before_run(client, &tab, &reason, t, cx).await {
            let reconnected = reconnected?;
            let mut out = Box::pin(run_tool_now(client, tool, args, t, cx)).await;
            match &mut out {
                Ok(v) if v.is_object() => v["reconnected"] = reconnected,
                Err(e) => {
                    let mut extra = match e.extra.take() {
                        Some(Value::Object(o)) => o,
                        _ => serde_json::Map::new(),
                    };
                    extra.insert("reconnected".into(), reconnected);
                    e.extra = Some(Value::Object(extra));
                }
                _ => {}
            }
            return out;
        }
    }
    run_tool_now(client, tool, args, t, cx).await
}

async fn run_tool_now(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    // 17b: codemode, and wait or stop on a code run.
    if let Some(res) = Box::pin(super::code::intercept(client, tool, args, t, cx)).await {
        return res;
    }
    // 14b: async: true runs a waiting tool as a request of the session.
    if super::requests::wants_request(tool, args) {
        return super::wait_tools::start_request(client, tool, args, t, cx);
    }
    // A run that comes to wait for the user's Run it (or Run anyway)
    // answers after its wait_ms as a pending request, never blocking past
    // it.
    if matches!(tool, "run" | "run_file") && args.get("_request").is_none() {
        return run_within_wait(client, tool, args, t, cx).await;
    }
    match tool {
        "list_connections" => Ok(cx.update(|cx| list_connections(client, cx))),
        // 17g: names the session (the gate before every other tool is the hub's).
        "register" => cx.update(|cx| super::register_call(client, args, cx)),
        "open_terminal" => open_terminal(client, args, t, cx).await,
        "run" => run_input(client, args, t, cx).await,
        "read_terminal" => {
            let tab = readable_terminal(client, args, t, cx)?;
            let since = args.get("since_block").and_then(Value::as_u64);
            Ok(cx.update(|cx| {
                let handle = Hub::global(cx).update(cx, |h, _| h.handle(client, super::handles::Kind::Terminal, tab.entity_id().as_u64()));
                let mut out = read(&tab, since, cx);
                out["handle"] = json!(handle);
                out
            }))
        }
        "stop" => {
            let tab = cx.update(|cx| own_terminal(client, args, cx))?;
            // Phase 23: the stop is the agent's, by its registered name
            // ("Stopped by LedgerBot"), never the user's and never the
            // program's name. Unregistered, nothing is stopped.
            let by = cx.update(|cx| Hub::global(cx).read(cx).cancelled_by(client)).ok_or_else(super::identity::needs_name)?;
            show_tab(&tab, t, cx)?;
            let (running, block) = cx.update(|cx| {
                tab.update(cx, |t, cx| {
                    let running = t.is_running();
                    let block = running.then(|| t.blocks().last().map(|b| b.id)).flatten();
                    t.cancel_by(by, cx);
                    (running, block)
                })
            });
            if let Some(id) = block {
                cx.update(|cx| remember_agent_stop(tab.entity_id(), id, cx));
            }
            // The run ends when the server answers the cancel: wait a
            // moment so the answer says how it ended.
            let begun = Instant::now();
            while running && begun.elapsed() < STOP_WAIT && cx.update(|cx| tab.read(cx).is_running()) {
                sleep(cx, POLL).await;
            }
            let read_block = |cx: &mut AsyncApp| block.and_then(|id| cx.update(|cx| tab.read(cx).block_by_id(id).map(|b| tab_block_json(tab.entity_id(), b, cx))));
            let mut shown = read_block(cx);
            // Then a moment more for the server's error (ORA-01013…).
            let settling = Instant::now();
            while shown.as_ref().is_some_and(stop_awaits_server) && settling.elapsed() < STOP_SETTLE {
                sleep(cx, POLL).await;
                shown = read_block(cx);
            }
            // A write waiting for the user's Run it is stopped too: it
            // never runs.
            let cancelled = cx.update(|cx| super::approval::cancel_approvals(&tab, "you called stop", cx));
            // So is a statement waiting at Jnana's question: stop is Esc.
            let left = cx.update(|cx| {
                tab.update(cx, |t, cx| {
                    let asked = t.confirming();
                    if asked {
                        t.dismiss_confirm(cx);
                    }
                    asked
                })
            });
            let mut out = with_cancelled(stop_answer(running, shown.as_ref()), cancelled);
            if left {
                out["stopped"] = json!(true);
                out["cancelled_confirmation"] = json!(true);
                out["message"] = json!("The statement waiting at Jnana's question (Run anyway, or Esc) was left, as Esc would: it won't run.");
            }
            Ok(out)
        }
        "recent_runs" => recent_runs(args, cx),
        other => match super::collab_tools::run(client, other, args, t, cx).await {
            Some(res) => res,
            None => match Box::pin(super::object_tools::run(client, other, args, t, cx)).await {
                Some(res) => res,
                None => match Box::pin(super::file_tools::run(client, other, args, t, cx)).await {
                    Some(res) => res,
                    None => match Box::pin(super::result_tools::run(client, other, args, t, cx)).await {
                        Some(res) => res,
                        None => match Box::pin(super::table_tools::run(client, other, args, t, cx)).await {
                            Some(res) => res,
                            None => match Box::pin(super::wait_tools::run(client, other, args, t, cx)).await {
                                Some(res) => res,
                                None => match Box::pin(super::check_tools::run(client, other, args, t, cx)).await {
                                    Some(res) => res,
                                    None => match Box::pin(super::catalog_tools::run(client, other, args, t, cx)).await {
                                        Some(res) => res,
                                        None => match Box::pin(super::reconnect::run(client, other, args, t, cx)).await {
                                            Some(res) => res,
                                            None => Err(bad_args("tool", format!("unknown tool {other}"))),
                                        },
                                    },
                                },
                            },
                        },
                    },
                },
            },
        },
    }
}

fn engine_word(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "postgres",
        Engine::MySql => "mysql",
        Engine::Oracle => "oracle",
    }
}

pub(super) fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// The connections an agent may see: every saved one, Production too
/// (16 Dec: no access by environment).
fn visible(cx: &App) -> Vec<(ConnectionProfile, AgentAccess)> {
    ConnectionRegistry::global(cx).read(cx).profiles().iter().map(|p| (p.clone(), access_of(p))).collect()
}

/// The connection's status as list_connections says it (the shared
/// connection, not a terminal's own session).
fn status_word(s: ConnStatus) -> &'static str {
    match s {
        ConnStatus::Idle => "not connected",
        ConnStatus::Connecting => "connecting",
        ConnStatus::Connected => "connected",
        ConnStatus::Failed(_) => "failed",
    }
}

fn connection_status(connection: Uuid, cx: &App) -> &'static str {
    status_word(ConnectionRegistry::global(cx).read(cx).status(connection))
}

fn list_connections(client: ClientId, cx: &mut App) -> Value {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let hub = Hub::global(cx).read(cx);
    let shown = visible(cx);
    let names: Vec<String> = shown.iter().map(|(p, _)| agent_name(p)).collect();
    let rows: Vec<Value> = shown
        .into_iter()
        .map(|(p, access)| {
            let status = status_word(registry.status(p.id));
            let mut row = json!({
                "id": p.id.to_string(),
                "name": agent_name(&p),
                "engine": engine_word(p.engine),
                "database": p.database,
                "environment": p.environment.map(|e| e.label()),
                "access": access.word(),
                "status": status,
            });
            // 14g: pass the id when the name can't tell it apart.
            let name = agent_name(&p);
            if names.iter().filter(|n| n.eq_ignore_ascii_case(&name)).count() > 1 {
                row["duplicate_name"] = json!(true);
            }
            if p.name.trim().is_empty() {
                row["name_empty"] = json!(true);
            }
            // 14i: who works on it now (one agent per connection).
            let holder = hub.holder(Some(client), p.id);
            row["held_by_you"] = json!(holder.as_ref().is_some_and(|(_, _, mine)| *mine));
            // The user's Always allow for you (Jnana-wide, board AC): kinds
            // with since; none on a read-only connection, which refuses
            // writes whatever is allowed.
            row["always_allow"] = match hub.client_name(client) {
                Some(agent) if !p.read_only => super::allow::always_allow_json(&agent.to_string(), cx),
                _ => json!([]),
            };
            row["busy_by"] = match holder {
                Some((agent, since, false)) => busy_by_json(&agent, since, hub.holder_left(p.id)),
                _ => Value::Null,
            };
            row
        })
        .collect();
    json!({ "connections": rows })
}

/// A run's answer kept by a request, as it is now: one that answered
/// `timed_out` (its statement still ran then) is read again from its
/// terminal, so `wait` never hands back a stale copy (a run stopped or
/// ended since says so, cancelled with `cancelled_by`).
pub(super) fn refreshed(client: ClientId, mut answer: Value, cx: &App) -> Value {
    if answer["timed_out"] != json!(true) {
        return answer;
    }
    let Some(id) = answer["id"].as_u64() else { return answer };
    let Some(tab) = Hub::global(cx).read(cx).terminals(client).into_iter().find(|t| t.entity_id().as_u64() == id) else { return answer };
    let t = tab.read(cx);
    if let Some(blocks) = answer.get_mut("blocks").and_then(Value::as_array_mut) {
        for b in blocks.iter_mut() {
            let name = b["name"].clone();
            if let Some(now) = b["block"].as_u64().and_then(|n| t.block_by_id(n)) {
                *b = tab_block_json(tab.entity_id(), now, cx);
                // The name the answer gave (an incomplete block's too).
                if b["name"].is_null() {
                    b["name"] = name;
                }
            }
        }
    }
    let running = t.is_running();
    answer["running"] = json!(running);
    let still = answer["blocks"].as_array().is_some_and(|bs| bs.iter().any(|b| b["status"] == "running"));
    if running && still {
        still_running(&mut answer);
        return answer;
    }
    settle(&mut answer);
    if answer["approved"] == json!(true) || answer["blocks"].as_array().is_some_and(|bs| bs.iter().any(|b| b["status"] == "cancelled")) {
        answer["transaction"] = transaction_in(t, cx).unwrap_or_else(no_open_transaction);
    }
    answer
}

/// A request's run collected while its statement still runs: running, not
/// timed out (that was the run's own wait, not this one), and what to do.
fn still_running(answer: &mut Value) {
    answer["status"] = json!("running");
    answer["timed_out"] = json!(false);
    answer["still_running"] = json!(true);
    answer["next"] = json!("read_terminal to see it end, or stop to cancel it");
}

/// A refreshed run answer whose blocks all ended: no longer timed out;
/// its status the outcome (`cancelled` when it was stopped, else as an
/// approved run's: `failed` or `approved`).
fn settle(answer: &mut Value) {
    answer["timed_out"] = json!(false);
    if let Some(o) = answer.as_object_mut() {
        o.remove("next");
    }
    let cancelled = answer["blocks"].as_array().and_then(|bs| bs.iter().find(|b| b["status"] == "cancelled")).cloned();
    if let Some(b) = cancelled {
        answer["status"] = json!("cancelled");
        answer["error"] = b["error"].clone();
        if !b["error"]["cancelled_by"].is_null() {
            answer["cancelled_by"] = b["error"]["cancelled_by"].clone();
        }
    } else if answer["approved"] == json!(true) {
        approved_outcome(answer);
    } else if answer["status"] == json!("running") {
        answer["status"] = json!("done");
    }
}

/// The `transaction` of a write that left none open.
fn no_open_transaction() -> Value {
    json!({ "open": false })
}

/// A run that wrote and left no transaction open (and ended none itself):
/// the session commits each statement by itself (MySQL / MariaDB by
/// default, PostgreSQL outside BEGIN), so each write was saved at once.
/// Said on `transaction` (live MariaDB retest: nothing said so).
pub(super) fn say_autocommit(out: &mut Value, wrote: bool, engine: jnana_db::Engine) {
    let txn = &out["transaction"];
    // Oracle never autocommits a session: only its DDL commits by itself.
    if engine == jnana_db::Engine::Oracle || !wrote || txn["open"] != json!(false) || txn.get("ended").is_some_and(|e| !e.is_null()) {
        return;
    }
    out["transaction"]["autocommit"] = json!(true);
    out["transaction"]["message"] = json!("The session commits each statement by itself (autocommit), so every write here was saved at once: there is nothing to commit or roll back.");
}

/// A COMMIT (`ending` "committed") or ROLLBACK ("rolled_back") that ran
/// with no transaction open: nothing ended.
fn nothing_to_end(ending: &str) -> Value {
    let verb = if ending == "committed" { "COMMIT" } else { "ROLLBACK" };
    json!({
        "open": false,
        "ended": null,
        "message": format!("No transaction was open, so your {verb} ended nothing: your earlier statements had already been saved one by one (autocommit), or ended before."),
    })
}

/// list_connections' `busy_by`: the agent and since when; a holder that
/// left says so (`detached`, `left_at`) and when it frees (`frees_at`).
fn busy_by_json(agent: &str, since: chrono::DateTime<chrono::Utc>, left: Option<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)>) -> Value {
    let mut v = json!({ "agent": agent, "since": super::sessions::ist(since), "detached": left.is_some() });
    if let Some((at, frees)) = left {
        v["left_at"] = json!(super::sessions::ist(at));
        v["frees_at"] = json!(super::sessions::ist(frees));
    }
    v
}

/// A connection the agent may use, by id or name.
pub(super) fn resolve_connection(arg: &str, cx: &App) -> Result<(ConnectionProfile, AgentAccess), AgentError> {
    let shown = visible(cx);
    let named: Vec<(Uuid, String)> = shown.iter().map(|(p, _)| (p.id, agent_name(p))).collect();
    let id = pick_connection(arg, &named)?;
    Ok(shown.into_iter().find(|(p, _)| p.id == id).expect("picked from shown"))
}

/// The name agents see for a connection: its name, or (14g) `user@host/db`
/// when it has none.
pub(super) fn agent_name(p: &ConnectionProfile) -> String {
    if !p.name.trim().is_empty() {
        return p.name.clone();
    }
    if p.database.trim().is_empty() { format!("{}@{}", p.user, p.host) } else { format!("{}@{}/{}", p.user, p.host, p.database) }
}

/// The connection `arg` names among `shown` (id, name): by id, or by a name
/// only one has (14g: an ambiguous name is refused, listing the ids).
fn pick_connection(arg: &str, shown: &[(Uuid, String)]) -> Result<Uuid, AgentError> {
    if let Ok(id) = Uuid::parse_str(arg)
        && shown.iter().any(|(i, _)| *i == id)
    {
        return Ok(id);
    }
    let hits: Vec<&Uuid> = shown.iter().filter(|(_, n)| n.trim().eq_ignore_ascii_case(arg.trim())).map(|(i, _)| i).collect();
    match hits.as_slice() {
        [one] => Ok(**one),
        [] => Err(err(Code::NoAccess, format!("no connection {arg} that agents may use; list_connections shows them"))),
        many => Err(bad_args("connection", format!("{} connections are named {arg}; pass the id", many.len()))
            .hint(format!("argument: connection; one of {}", many.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(", ")))),
    }
}

fn workspace(t: &Target, cx: &mut AsyncApp) -> Result<Entity<Workspace>, AgentError> {
    cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(still_opening)
}

/// Brings `tab` to the front before the agent acts in it: an agent never
/// works in a tab the user can't see.
pub(super) fn show_tab(tab: &Entity<TerminalTab>, t: &Target, cx: &mut AsyncApp) -> Result<(), AgentError> {
    let ws = workspace(t, cx)?;
    cx.update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.show_agent_tab(tab, window, cx))).map_err(window_gone)
}

pub(super) async fn sleep(cx: &mut AsyncApp, d: Duration) {
    cx.background_executor().timer(d).await;
}

/// `open_terminal`: a terminal of the agent's own on any connection (board
/// AN: no agent mode; allowing the agent once is the permission).
async fn open_terminal(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let mut out = open_terminal_inner(client, args, t, cx).await?;
    // Phase 19: `autocommit` sets the agent's own Autocommit mode in the
    // terminal it got (as set_autocommit does, without a step of its own).
    if let Some(on) = args.get("autocommit").and_then(Value::as_bool)
        && out.get("id").is_some_and(Value::is_u64)
    {
        let set = cx.update(|cx| {
            let tab = own_terminal(client, &json!({ "terminal": out["id"].clone() }), cx)?;
            Ok::<_, AgentError>(tab.update(cx, |tb, cx| {
                let agent = tb.agent_name().unwrap_or_default().to_string();
                tb.set_agent_autocommit(&agent, on, cx).map(|_| tb.agent_autocommit(&agent, cx))
            }))
        })?;
        match set {
            Ok(now) => out["autocommit"] = json!(now),
            Err(m) => out["autocommit_refused"] = json!({ "code": "transaction_open", "message": m }),
        }
    }
    Ok(out)
}

async fn open_terminal_inner(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let arg = str_arg(args, "connection").ok_or_else(|| bad_args("connection", "\"connection\" is required: its name or id from list_connections"))?.to_string();
    let ws = workspace(t, cx)?;
    let (profile, access) = cx.update(|cx| resolve_connection(&arg, cx))?;
    let name = cx.update(|cx| Hub::global(cx).read(cx).client_name(client)).ok_or_else(client_gone)?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    // 14i: one agent per connection.
    cx.update(|cx| super::check_hold(client, profile.id, cx))?;
    // How long to wait for the connection to open.
    let wait_ms = args.get("wait_ms").and_then(Value::as_u64);
    // The terminal's session opens with the agent's access as it is now.
    let agent = cx.update(|cx| AppPrefs::global(cx).prefs().agents.session_for(&name, &profile));
    let open_wait = wait_ms.map_or(OPEN_TERMINAL_WAIT, Duration::from_millis);
    let new = args.get("new").and_then(Value::as_bool).unwrap_or(false);
    let focus = args.get("focus").and_then(Value::as_bool).unwrap_or(false);
    // 14k: reuse first, adopt before adding, more only on purpose.
    let mine = cx.update(|cx| Hub::global(cx).read(cx).session_terminals_on(client, profile.id, cx));
    let cap = usize::from(cx.update(|cx| AppPrefs::global(cx).prefs().agents.terminals_per_connection()));
    let adopt = if !new && mine.is_empty() { cx.update(|cx| adoptable(client, profile.id, &ws, cx)) } else { None };
    let pick = pick_terminal(new, mine.len(), cap, adopt.is_some());
    if pick == Pick::TooMany {
        let handles: Vec<String> = cx.update(|cx| {
            let hub = Hub::global(cx).read(cx);
            mine.iter().map(|t| hub.handle_of(client, super::handles::Kind::Terminal, t.entity_id().as_u64()).unwrap_or_else(|| t.read(cx).title().to_string())).collect()
        });
        return Err(too_many_terminals(&profile.name, cap, &handles));
    } else if pick == Pick::Reuse
        && let Some(tab) = mine.last().cloned()
    {
        // QA Run 11b: the user's view moves only when the call asks.
        if focus {
            show_tab(&tab, t, cx)?;
        }
        cx.update(|cx| Hub::global(cx).update(cx, |h, cx| h.hold(client, profile.id, cx)));
        // A reused terminal whose connect failed or closed opens again,
        // and the answer waits for it like a fresh one.
        cx.update(|cx| tab.update(cx, |tab, cx| tab.open_now(cx)));
        super::collab_tools::set_state(&tab, opening(&profile), cx);
        let waited = wait_open(&tab, open_wait, cx).await;
        super::collab_tools::set_state(&tab, crate::agent_steps::AgentState::Idle, cx);
        return Ok(cx.update(|cx| {
            let mut out = terminal_answer(client, &tab, &profile, access, cx);
            mark_taken(&mut out, true, false);
            said_wait(&mut out, waited, &tab, cx);
            out
        }));
    } else if pick == Pick::Adopt
        && let Some(tab) = adopt
    {
        cx.update(|cx| {
            let token = Hub::global(cx).read(cx).session_token(client).unwrap_or_default();
            super::forget_terminal(&tab, cx);
            super::retag(&tab, &name, &token, cx);
            Hub::global(cx).update(cx, |h, cx| {
                h.add_terminal(client, &tab, cx);
                h.hold(client, profile.id, cx);
                // An earlier session of this agent's: opened by it.
                h.note_opened(tab.entity_id().as_u64(), &name);
            });
        });
        if focus {
            show_tab(&tab, t, cx)?;
        }
        let title = cx.update(|cx| format!("Took over {}", tab.read(cx).title()));
        // Working while it opens (live retest 4: "idle" during the call).
        let (step, entry) = super::collab_tools::begin_step(&tab, jnana_terminal::RunBy::Agent, &title, &reason, opening(&profile), cx);
        // A restored terminal opens when shown: wait_ms covers its
        // connecting too, as for a fresh one.
        cx.update(|cx| tab.update(cx, |tab, cx| tab.open_now(cx)));
        let waited = wait_open(&tab, open_wait, cx).await;
        say_open_failed(&tab, entry, cx);
        super::collab_tools::set_state(&tab, crate::agent_steps::AgentState::Idle, cx);
        return Ok(cx.update(|cx| {
            let mut out = terminal_answer(client, &tab, &profile, access, cx);
            mark_taken(&mut out, false, true);
            said_wait(&mut out, waited, &tab, cx);
            if let Some(o) = out.as_object_mut() {
                o.entry("step").or_insert(json!(step));
            }
            let blocks = tab.read(cx).blocks();
            out["blocks"] = json!(blocks[blocks.len().saturating_sub(ADOPTED_BLOCKS)..].iter().map(|b| tab_block_json(tab.entity_id(), b, cx)).collect::<Vec<_>>());
            out
        }));
    }
    let tab = cx
        .update_window(t.window, |_, window, cx| {
            // D2: its registered name on the tab before it opens; QA Run
            // 11b: the user's view stays unless the call asks for focus.
            let identity = Hub::global(cx).read(cx).session_token(client).and_then(|token| super::details::identity_of(&token, cx));
            ws.update(cx, |w, cx| w.open_agent_terminal(profile.id, agent, identity, focus, window, cx))
        })
        .map_err(window_gone)?
        .ok_or_else(|| err(Code::Disconnected, "the connection is gone"))?;
    cx.update(|cx| {
        Hub::global(cx).update(cx, |h, cx| {
            h.add_terminal(client, &tab, cx);
            h.hold(client, profile.id, cx);
            h.note_opened(tab.entity_id().as_u64(), &name);
        });
        super::collab_tools::note_opened_now(tab.entity_id(), cx);
    });
    let title = cx.update(|cx| format!("Opened {}", tab.read(cx).title()));
    let (step, entry) = super::collab_tools::begin_step(&tab, jnana_terminal::RunBy::Agent, &title, &reason, opening(&profile), cx);
    // Opened now, not when its window is next shown (live retest 5: a
    // fresh terminal stayed unopened through three 30 s waits).
    cx.update(|cx| tab.update(cx, |tab, cx| tab.open_now(cx)));
    let waited = wait_open(&tab, open_wait, cx).await;
    say_open_failed(&tab, entry, cx);
    super::collab_tools::set_state(&tab, crate::agent_steps::AgentState::Idle, cx);
    Ok(cx.update(|cx| {
        let mut out = terminal_answer(client, &tab, &profile, access, cx);
        said_wait(&mut out, waited, &tab, cx);
        // Its step on the Agent page, as every other step's answer says it
        // (QA P20-1: without it a code run's open_terminal step had no page
        // step, and its row sat above the run's head).
        if let Some(o) = out.as_object_mut() {
            o.entry("step").or_insert(json!(step));
        }
        out
    }))
}

/// QA Run 12 (c217, c219, c222): an open_terminal whose terminal didn't
/// connect says so on its Agent page line, with why ("× Failed · didn't
/// connect: Can't reach 10.255.255.1:5432"), never a plain "Opened".
fn say_open_failed(tab: &Entity<TerminalTab>, entry: usize, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let t = tab.read(cx);
        let Some(error) = t.open_error().filter(|_| !session_ready(t)) else { return };
        // Defect 4: the user's Esc is "stopped", never "failed".
        let outcome = if t.stopped_by_user() { "stopped".to_string() } else { open_failed_outcome(error) };
        let connection = t.connection();
        crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, entry, |e| e.outcome = Some(outcome), cx));
    });
}

/// "failed: didn't connect: Can't reach …" (its first line).
pub(crate) fn open_failed_outcome(error: &str) -> String {
    let why = error.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no answer");
    format!("{} {why}", crate::agent_log::OPEN_FAILED)
}

/// The status while open_terminal waits for the terminal's session:
/// "Opening a terminal on Local Postgres…" (canvas agent-status: Working).
fn opening(profile: &ConnectionProfile) -> crate::agent_steps::AgentState {
    crate::agent_steps::AgentState::Working(format!("Opening a terminal on {}…", profile.display_name()))
}

/// Waits up to `wait` for `tab`'s own session to open or fail. The wait
/// covers the keychain prompt too, like the agent-mode prompt: connected
/// once the user answers, `waiting_for: keychain` after `wait`.
async fn wait_open(tab: &Entity<TerminalTab>, wait: Duration, cx: &mut AsyncApp) -> Duration {
    let started = Instant::now();
    let mut kicked = Instant::now();
    loop {
        // Live retest 4 (P0): a taken-over or reused terminal whose session
        // was opened for another agent session or access is never "ready"
        // here (it reopens on the next run, not on open_now), and a closed
        // one never opens: neither is waited on. The answer says which.
        let (done, idle) = cx.update(|cx| {
            let t = tab.read(cx);
            // A connect that timed out while macOS's keychain prompt is up
            // isn't the end: wait_ms covers the user's answer to it (live
            // MariaDB retest: waiting_for keychain well before wait_ms).
            let keychain = ConnectionRegistry::global(cx).read(cx).waits_for_keychain(t.connection());
            // Run 12e: the user's Esc ends the wait at once, keychain or
            // not, so the step stops saying Working right away.
            let failed = (t.open_error().is_some() && !keychain) || t.stopped_by_user();
            // Stuck fix: a lost session is not open; a connect past the
            // terminal's own 25 s deadline is not waited on any longer.
            let gave_up = matches!(t.link_state(), jnana_terminal::LinkState::Connecting { since } if since.elapsed() > TERMINAL_CONNECT + Duration::from_secs(1));
            let done = open_wait_over(session_ready(t), failed) || linked(t) || t.is_held() || gave_up;
            (done, !t.is_opening())
        });
        if done || started.elapsed() > wait {
            break;
        }
        // Not opening at all (a terminal that opens when shown, in a
        // window in the background): open it, so wait_ms waits for a
        // connect that is actually going (live retest 5).
        if idle && kicked.elapsed() >= Duration::from_secs(1) {
            cx.update(|cx| tab.update(cx, |tab, cx| tab.open_now(cx)));
            kicked = Instant::now();
        }
        sleep(cx, Duration::from_millis(100)).await;
    }
    started.elapsed()
}

/// What open_terminal waited, when its terminal is still opening: how
/// long, and what it is opening on (live retest 5: three answers said
/// "call again" with nothing about the wait already done).
fn said_wait(out: &mut Value, waited: Duration, tab: &Entity<TerminalTab>, cx: &App) {
    let ms = waited.as_millis() as u64;
    // Always said, an open terminal's 0 too (explore-pg: the reused path
    // had none).
    out["waited_ms"] = json!(ms);
    if out.get("waiting_for") == Some(&json!("keychain")) {
        let name = ConnectionRegistry::global(cx).read(cx).profile(tab.read(cx).connection()).map(|p| p.display_name()).unwrap_or_default();
        out["waited_ms"] = json!(ms);
        out["message"] = json!(format!(
            "Waited {:.1} s (your whole wait_ms) for macOS keychain access for {name}: the user hasn't answered the keychain prompt yet. Call open_terminal again with wait_ms to keep waiting.",
            ms as f64 / 1000.0
        ));
        return;
    }
    if out.get("waiting_for") != Some(&json!("connection")) {
        return;
    }
    let status = connection_status(tab.read(cx).connection(), cx);
    out["waited_ms"] = json!(ms);
    out["message"] = json!(format!(
        "Waited {:.1} s; the terminal's own session is still opening (the connection itself is {status}; a terminal opens a session of its own on it). Call open_terminal again with a longer wait_ms, or call run: a run waits for it too.",
        ms as f64 / 1000.0
    ));
}

/// Whether `open_terminal`'s wait is over before its `wait_ms`: the
/// session opened (`ready`) or failed. Waiting on the keychain is not an
/// end: the user may answer within the wait.
fn open_wait_over(ready: bool, failed: bool) -> bool {
    ready || failed
}

/// The terminal's own session is open, for the access it has now: one
/// opened for another agent or access reopens on the next run, so it
/// doesn't count as connected.
fn session_ready(t: &TerminalTab) -> bool {
    t.session().is_some_and(|s| opened_for(s.agent(), t.agent()))
}

/// Whether a session opened for `session_agent` serves the terminal's
/// agent `agent` as it is (the terminal's rule: same name, same
/// read-only). Ask before writes and Always allow are per run, so they
/// never make it reopen.
fn opened_for(session_agent: Option<&jnana_db::AgentSession>, agent: Option<&jnana_db::AgentSession>) -> bool {
    match agent {
        Some(a) => session_agent.is_some_and(|s| s.name == a.name && s.read_only == a.read_only),
        None => true,
    }
}

/// The last blocks an adopted terminal's answer gives.
const ADOPTED_BLOCKS: usize = 5;

/// `open_terminal`'s answer.
fn terminal_answer(client: ClientId, tab: &Entity<TerminalTab>, profile: &ConnectionProfile, access: AgentAccess, cx: &App) -> Value {
    let session = Hub::global(cx).read(cx).session_token(client);
    let handle = Hub::global(cx).read(cx).handle_of(client, super::handles::Kind::Terminal, tab.entity_id().as_u64());
    let t = tab.read(cx);
    let waiting = !linked(t) && ConnectionRegistry::global(cx).read(cx).waits_for_keychain(t.connection());
    let answer = json!({
        // 14g: pass it as terminal (the id stays for one release).
        "handle": handle,
        "terminal": t.title().to_string(),
        "id": tab.entity_id().as_u64(),
        // 14j: keep it; resume { session } takes your tabs back after a
        // new connection.
        "session": session,
        "connection": profile.name,
        "engine": engine_word(profile.engine),
        "access": access.word(),
        // Phase 19: your own Autocommit mode here (set_autocommit, or
        // open_terminal's autocommit); it starts as the connection's.
        "autocommit": t.own_agent_autocommit(cx).unwrap_or_else(|| t.agent_autocommit(t.agent_name().unwrap_or_default(), cx)),
        // The tab's own session is open, as run and read_terminal say it
        // (live retest 5: open_terminal said false while they said true).
        // `connection_status` is the connection's, as list_connections
        // says it.
        // A lost or still-connecting session is never connected.
        "connected": linked(t),
        "connection_status": connection_status(t.connection(), cx),
        "error": t.open_error(),
        // QA D-I: no "shop=>" while not connected.
        "prompt": prompt_shown(linked(t), t.native_prompt(cx)),
        // Set to true by the reuse and adopt paths; false on a fresh open.
        "reused": false,
        "adopted": false,
    });
    let stale = t.session().is_some() && !session_ready(t);
    let mut answer = with_keychain_wait(answer, waiting);
    if stale {
        // Opened for another agent session or access (a terminal taken
        // over or kept from before): it reopens for you on your first run.
        answer["reopens_on_first_run"] = json!(true);
        answer["message"] = json!(reopens_message(false, false));
    } else if t.is_held() && t.session().is_none() {
        answer["waiting_for"] = json!("user");
        answer["message"] = json!("This terminal is closed or waits for the user's Connect; call open_terminal with new: true for a fresh one.");
    } else if !linked(t) && t.stopped_by_user() {
        stopped_by_user_answer(&mut answer, t.open_error());
    } else if !linked(t)
        && !waiting
        && let Some(e) = t.open_error()
    {
        // QA run 24: a connect that failed read as an ordinary answer
        // (connected false), while its step and the code run counted it
        // failed. Said as what it is: failed, nothing can run here yet.
        answer["status"] = json!("failed");
        answer["message"] = json!(format!(
            "The terminal opened, but Jnana couldn't connect it to {}: {e}. Nothing can run in it until it connects.",
            profile.name
        ));
    }
    with_open_wait(answer)
}

/// QA Run 12 (continued, defect 4): the user pressed Esc while the
/// terminal opened. Their choice, never the agent's error: `stopped`, by
/// the user, with the terminal's own line as the message.
fn stopped_by_user_answer(answer: &mut Value, line: Option<&str>) {
    answer["status"] = json!("stopped");
    answer["by"] = json!("user");
    answer["cancelled_by"] = json!("user");
    answer["error"] = Value::Null;
    answer["message"] = json!(line.unwrap_or("The user pressed Esc before the terminal connected. Nothing was sent."));
    answer["next"] = json!("The user stopped this open. Don't open it again on your own; ask the user, or wait for them to press Retry.");
}

/// The terminal's own connect deadline (jnana_terminal's CONNECT_TIMEOUT,
/// 25 s): a run waiting on a connect gives up there, never at wait_ms.
pub(super) const TERMINAL_CONNECT: Duration = jnana_terminal::CONNECT_TIMEOUT;

/// The terminal's own session is open now (not lost, not connecting).
pub(super) fn linked(t: &TerminalTab) -> bool {
    t.link_state() == jnana_terminal::LinkState::Open
}

/// The stuck-terminal fix: a call that would run `sql` on terminal `tab`
/// whose session was lost, or which is still connecting, answers at once:
/// `not_connected` or `reconnecting`, naming the connection and what is
/// happening, when to try again, and the SQL as not run. Nothing is sent
/// and nothing waits out the call's wait_ms. `None` while it is open (or
/// merely closed: the caller opens it as before).
pub(super) fn not_connected_answer(tab: &Entity<TerminalTab>, sql: &str, cx: &App) -> Option<Value> {
    use jnana_terminal::LinkState;
    let t = tab.read(cx);
    let name = ConnectionRegistry::global(cx).read(cx).profile(t.connection()).map(|p| p.display_name()).unwrap_or_default();
    let not_run = json!([{ "sql": sql, "why": "not connected: nothing was sent" }]);
    match t.link_state() {
        LinkState::Lost => Some(json!({
            "status": "not_connected",
            "connection": name,
            "terminal": t.title().to_string(),
            "message": format!("{name}: this terminal's session was lost (the server ended it or the network dropped). Nothing was sent. Calling open_terminal or run again opens a new session; an open transaction there was lost with it."),
            "retry_after_ms": 1000,
            "not_run": not_run,
        })),
        LinkState::Connecting { since } => {
            let left = TERMINAL_CONNECT.saturating_sub(since.elapsed());
            Some(json!({
                "status": "reconnecting",
                "connection": name,
                "terminal": t.title().to_string(),
                "message": format!("Jnana is connecting this terminal to {name} (for {} s so far; it gives up at 25 s). Nothing was sent: call wait, or run again after retry_after_ms.", since.elapsed().as_secs()),
                "retry_after_ms": (left.as_millis() as u64).clamp(500, 5000),
                "not_run": not_run,
            }))
        }
        _ => None,
    }
}

/// QA Run 12 (c218): a statement [`not_connected_answer`] kept back is
/// still the agent's step: its line on the Agent page (under its code
/// run's head when a run made it) says it didn't run and why.
pub(super) fn not_run_step(tab: &Entity<TerminalTab>, args: &Value, title: &str, reason: &str, answer: &Value, cx: &mut AsyncApp) -> u32 {
    let (step, entry) = super::collab_tools::begin_step(tab, jnana_terminal::RunBy::Agent, title, reason, crate::agent_steps::AgentState::Idle, cx);
    super::record::claim_tab(args, tab, entry, cx);
    let outcome = not_run_outcome(answer);
    cx.update(|cx| {
        let connection = tab.read(cx).connection();
        crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, entry, |e| e.outcome = Some(outcome), cx));
    });
    step
}

/// The outcome word of a step kept back by [`not_connected_answer`] or
/// [`connection_not_connected`]: "not run: not connected" (lost),
/// "not run: still connecting".
pub(crate) fn not_run_outcome(answer: &Value) -> String {
    match answer.get("status").and_then(Value::as_str) {
        Some("reconnecting") => crate::agent_log::NOT_RUN_CONNECTING.to_string(),
        _ => crate::agent_log::NOT_RUN_NOT_CONNECTED.to_string(),
    }
}

/// The same for a file's or table's run on `connection`'s shared session
/// (run_file, open_table, table_read): lost, or still connecting.
pub(super) fn connection_not_connected(connection: Uuid, not_run: Value, cx: &App) -> Option<Value> {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let name = registry.profile(connection).map(|p| p.display_name()).unwrap_or_default();
    if registry.is_lost(connection) {
        return Some(json!({
            "status": "not_connected",
            "connection": name,
            "message": format!("{name}: the connection's session was lost (the server ended it or the network dropped). Nothing was sent. Jnana reconnects it when the user or a call opens it again."),
            "retry_after_ms": 1000,
            "not_run": not_run,
        }));
    }
    if registry.status(connection) == ConnStatus::Connecting {
        return Some(json!({
            "status": "reconnecting",
            "connection": name,
            "message": format!("Jnana is connecting to {name} now (it gives up at 25 s). Nothing was sent: call again after retry_after_ms."),
            "retry_after_ms": 2000,
            "not_run": not_run,
        }));
    }
    None
}

/// The terminal's prompt for an answer: the engine client's while its
/// session is open, "(not connected)" otherwise (QA D-I).
fn prompt_shown(connected: bool, native: String) -> String {
    if connected { native } else { "(not connected)".into() }
}

/// QA D-E: why a terminal's open session reopens on the first run, by how
/// the terminal came to the agent: a reused or adopted one was opened for
/// an earlier session; a new one opened before its access was set.
fn reopens_message(reused: bool, adopted: bool) -> &'static str {
    match (reused, adopted) {
        (false, false) => {
            "This new terminal's session opened before your access was set on it; it reopens with your access when you first run something. Nothing to wait for: call run."
        }
        _ => {
            "This terminal's session is open but was opened for an earlier agent session or another access; it reopens for you when you first run something. Nothing to wait for: call run."
        }
    }
}

/// Marks `out` as a reused or adopted terminal's answer, with the matching
/// reopen line.
fn mark_taken(out: &mut Value, reused: bool, adopted: bool) {
    out["reused"] = json!(reused);
    out["adopted"] = json!(adopted);
    if out.get("reopens_on_first_run") == Some(&json!(true)) {
        out["message"] = json!(reopens_message(reused, adopted));
    }
}

/// `answer` not connected yet, not failed and not waiting on the keychain:
/// says so, and when to call again (never `connected: true` early).
fn with_open_wait(mut answer: Value) -> Value {
    // A stopped open (the user's Esc) waits for nothing.
    if answer["connected"] == json!(false) && answer["error"].is_null() && answer.get("waiting_for").is_none() && answer.get("status") != Some(&json!("stopped")) {
        answer["waiting_for"] = json!("connection");
        answer["message"] = json!("The terminal's connection hasn't opened yet; call open_terminal again to wait for it.");
        answer["retry_after_ms"] = json!(OPEN_RETRY_MS);
    }
    answer
}

/// How long an agent waits before calling again while the keychain waits.
pub(super) const KEYCHAIN_RETRY_MS: u64 = 3000;

/// `run` while the connection waits for the keychain: `connecting`, why,
/// and when to call again.
pub(super) fn keychain_wait() -> AgentError {
    err(Code::Connecting, jnana_connections::KEYCHAIN_WAIT)
        .hint("the user answers macOS's keychain prompt; call again then (list_tabs says connected)")
        .retry_after(KEYCHAIN_RETRY_MS)
}

/// [`keychain_wait`] naming the connection: "waiting for macOS keychain
/// access for Local MariaDB; nothing runs until then".
pub(super) fn keychain_wait_on(name: &str) -> AgentError {
    err(Code::Connecting, format!("{} (waiting for macOS keychain access for {name}); nothing runs and no approval card is shown until then", jnana_connections::KEYCHAIN_WAIT))
        .hint("the user answers macOS's keychain prompt; call again then (list_tabs says connected)")
        .retry_after(KEYCHAIN_RETRY_MS)
}

/// How long an agent waits before calling again when the terminal's
/// connection hadn't opened.
pub(super) const OPEN_RETRY_MS: u64 = 2000;

/// A run that never reached the database: the terminal's connection hadn't
/// opened (`open_error`: why it didn't, when it failed).
pub(super) fn not_open_yet(open_error: Option<&str>) -> AgentError {
    let message = match open_error {
        Some(why) => format!("Not run: the terminal's connection hadn't opened ({why})"),
        None => "Not run: the terminal's connection hadn't opened".to_string(),
    };
    err(Code::Connecting, message)
        .hint("nothing was sent; call run again (open_terminal waits for the connection and says connected)")
        .retry_after(OPEN_RETRY_MS)
}

/// A block stopped before its statement was sent: cancelled, with the
/// terminal's "Not run: the terminal's connection …" line.
fn cancelled_unsent(b: &Block) -> bool {
    b.mark == jnana_terminal::Mark::Cancelled
        && b.lines.iter().any(|l| matches!(l.kind, jnana_terminal::LineKind::Refused) && l.text.starts_with("Not run: the terminal's connection"))
}

/// `answer` (it says `connected: false`) with `waiting_for: "keychain"`,
/// why, and when to call again, while the keychain waits.
pub(super) fn with_keychain_wait(mut answer: Value, waiting: bool) -> Value {
    if waiting {
        answer["waiting_for"] = json!("keychain");
        answer["message"] = json!(jnana_connections::KEYCHAIN_WAIT);
        answer["retry_after_ms"] = json!(KEYCHAIN_RETRY_MS);
    }
    answer
}

/// What `open_terminal` does (14k).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    /// Gives back the session's terminal there.
    Reuse,
    /// Takes over one an earlier session of this client left there.
    Adopt,
    /// Opens a new one.
    Open,
    /// `new: true` past the cap.
    TooMany,
}

/// Reuse first, adopt before adding, more only on purpose (`new`), at most
/// `cap` of the session's own on one connection.
fn pick_terminal(new: bool, mine: usize, cap: usize, can_adopt: bool) -> Pick {
    match (new, mine) {
        (true, n) if n >= cap => Pick::TooMany,
        (true, _) => Pick::Open,
        (false, 0) if can_adopt => Pick::Adopt,
        (false, 0) => Pick::Open,
        (false, _) => Pick::Reuse,
    }
}

/// Whether a terminal another session left may be adopted: the same
/// client name, nothing running, and its session gone or waiting to be
/// resumed (never one a connected agent has).
fn may_adopt(same_name: bool, running: bool, left: Left) -> bool {
    same_name && !running && left != Left::Held
}

/// What became of the session a terminal was left by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Left {
    /// Expired, or never had one (before 14j).
    Gone,
    /// This client's, waiting within the grace; no socket holds it.
    Resumable,
    /// Another live session's.
    Held,
}

/// 14k: past the cap on `new: true`.
pub(super) fn too_many_terminals(connection: &str, cap: usize, handles: &[String]) -> AgentError {
    let reuse = match handles {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    };
    err(Code::TooManyTerminals, format!("you have {cap} terminals on {connection}, as many as you may open"))
        .hint(format!("reuse {reuse}, or close_terminal one"))
}

/// 14k: a terminal on `connection` that client `client`'s earlier session
/// left there (same client name; its session expired, or is resumable and
/// not held by a connected agent), running nothing.
fn adoptable(client: ClientId, connection: Uuid, ws: &Entity<Workspace>, cx: &App) -> Option<Entity<TerminalTab>> {
    ws.read(cx).terminals_of(connection).into_iter().rev().find(|tab| left_of(client, tab, cx).is_some_and(|(_, ok)| ok))
}

/// What became of the session terminal `tab` was left by, and whether
/// `client` may take it over (`None`: no agent ever ran there).
fn left_of(client: ClientId, tab: &Entity<TerminalTab>, cx: &App) -> Option<(Left, bool)> {
    let hub = Hub::global(cx).read(cx);
    let (name, path) = hub.client_of(client)?;
    let own = hub.session_token(client);
    let now = chrono::Utc::now();
    let t = tab.read(cx);
    let last = t.last_agent()?;
    let left = match hub.live_session_of(tab).or(last.session) {
        None => Left::Gone,
        Some(token) if hub.sessions().get(&token).is_none_or(|s| s.expired(now)) => Left::Gone,
        Some(token) if hub.sessions().resumable(&name, &path, own.as_deref(), now).iter().any(|s| s.token == token) => Left::Resumable,
        Some(_) => Left::Held,
    };
    Some((left, may_adopt(last.name == name, t.is_running(), left)))
}

/// list_tabs { resumable: true }: the terminals of yours whose session
/// expired (not resumable), which open_terminal on their connection takes
/// over instead of opening a new one (live retest 4: resumable said [] and
/// open_terminal then took one over).
pub(super) fn left_terminals(client: ClientId, t: &Target, cx: &App) -> Vec<Value> {
    let Some(ws) = t.startup.read(cx).workspace() else { return Vec::new() };
    ws.read(cx)
        .terminal_tabs()
        .into_iter()
        .filter(|tab| left_of(client, tab, cx).is_some_and(|(left, ok)| ok && left == Left::Gone))
        .map(|tab| {
            let r = tab.read(cx);
            let connection = ConnectionRegistry::global(cx).read(cx).profile(r.connection()).map(|p| p.display_name());
            json!({
                "id": tab.entity_id().as_u64(),
                "title": r.title().to_string(),
                "connection": connection,
                "blocks": r.blocks().len(),
                "note": "Yours from a session that ended: open_terminal on this connection takes it over (its blocks stay); pass new: true for a fresh one.",
            })
        })
        .collect()
}

/// One of the client's own terminals, by `terminal` (id or title, or 14g handle); the
/// latest it opened when absent.
pub(super) fn own_terminal(client: ClientId, args: &Value, cx: &App) -> Result<Entity<TerminalTab>, AgentError> {
    let mine = Hub::global(cx).read(cx).terminals(client);
    if mine.is_empty() {
        return Err(no_terminal("you have no terminal open; call open_terminal first"));
    }
    match args.get("terminal") {
        None | Some(Value::Null) => Ok(mine.last().cloned().expect("not empty")),
        Some(v) => {
            let key = terminal_key(v)?;
            let by_handle = Hub::global(cx).read(cx).resolve_handle(client, super::handles::Kind::Terminal, &key);
            mine.into_iter()
                .find(|t| by_handle == Some(t.entity_id().as_u64()) || t.entity_id().as_u64().to_string() == key || t.read(cx).title().as_ref() == key)
                .ok_or_else(|| no_terminal(format!("no terminal {key} of yours (the user may have closed it)")))
        }
    }
}

/// `no_terminal`, with where to look (acceptance: it had no hint).
pub(super) fn no_terminal(message: impl Into<String>) -> AgentError {
    err(Code::NoTerminal, message).hint("see list_tabs for your terminals (t1, t2…)")
}

/// The `terminal` argument as the key a tab is found by: its id or title.
fn terminal_key(v: &Value) -> Result<String, AgentError> {
    match v {
        Value::Number(n) => Ok(n.to_string()),
        Value::String(s) => Ok(s.trim().to_string()),
        other => Err(bad_args("terminal", format!("\"terminal\" must be an id or a title, not {other}"))),
    }
}

/// A terminal the agent may use: one of its own, or (by id or title) one
/// of the user's terminals (board AN: no agent mode).
pub(super) fn readable_terminal(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Entity<TerminalTab>, AgentError> {
    let own = cx.update(|cx| own_terminal(client, args, cx));
    if own.is_ok() || args.get("terminal").is_none_or(Value::is_null) {
        return own;
    }
    let key = match &args["terminal"] {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().to_string(),
        _ => return own,
    };
    let ws = workspace(t, cx)?;
    cx.update(|cx| {
        let shared = ws.read(cx).shared_terminals(cx);
        let by_handle = Hub::global(cx).read(cx).resolve_handle(client, super::handles::Kind::Terminal, &key);
        shared.into_iter().find(|tab| by_handle == Some(tab.entity_id().as_u64()) || tab.entity_id().as_u64().to_string() == key || tab.read(cx).title().as_ref() == key)
    })
    .ok_or_else(|| no_terminal(format!("no terminal {key}: see list_tabs for yours and the user's (the user may have closed it)")))
}

/// A terminal the agent may run in: its own, or (board AN5) any of the
/// user's, under the same rules: reads run, each write gets the write card
/// unless Always allow writes, Read-only refuses its writes. The second
/// value is the agent's name as a guest in the user's terminal (its blocks
/// carry it), `None` in its own.
pub(super) fn runnable_terminal(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<(Entity<TerminalTab>, Option<String>), AgentError> {
    if let Ok(own) = cx.update(|cx| own_terminal(client, args, cx)) {
        return Ok((own, None));
    }
    let tab = readable_terminal(client, args, t, cx)?;
    let mine = cx.update(|cx| Hub::global(cx).read(cx).terminals(client).contains(&tab));
    if mine {
        return Ok((tab, None));
    }
    let name = cx.update(|cx| Hub::global(cx).read(cx).client_name(client)).ok_or_else(client_gone)?;
    Ok((tab, Some(name)))
}

/// `run`'s required arguments: the input and the reason (at most 300
/// characters).
fn sql_and_reason(args: &Value) -> Result<(String, String), AgentError> {
    let sql = args.get("sql").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or_else(|| bad_args("sql", "\"sql\" is required"))?.to_string();
    let reason = str_arg(args, "reason")
        .ok_or_else(|| bad_args("reason", "\"reason\" is required: say in one sentence why you run this. The user reads it above the statement."))?
        .chars()
        .take(300)
        .collect::<String>();
    Ok((sql, reason))
}

/// What a dry run left behind, as the statements that undo it (`added`:
/// the lines Jnana put around it, ending in its ROLLBACK, or ROLLBACK TO
/// SAVEPOINT and RELEASE). Inside the user's transaction (a savepoint) the
/// terminal undoes errors and refusals itself; only a question still
/// waiting (`confirming`) needs it here. Its own BEGIN: whenever the
/// question waits or a transaction is still open (`txn_open`) after it.
pub(super) fn dry_run_leftover(added: &[String], confirming: bool, txn_open: bool) -> Option<Vec<String>> {
    let upper = |l: &String| l.trim_start().to_ascii_uppercase();
    let savepoint = added.iter().any(|l| upper(l).starts_with("SAVEPOINT"));
    let needed = if savepoint { confirming } else { confirming || txn_open };
    if !needed {
        return None;
    }
    let undo: Vec<String> = added.iter().filter(|l| upper(l).starts_with("ROLLBACK") || upper(l).starts_with("RELEASE")).cloned().collect();
    Some(if undo.is_empty() { vec!["ROLLBACK;".to_string()] } else { undo })
}


pub(super) async fn run_input(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let (sql, reason) = sql_and_reason(args)?;
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(RUN_WAIT_MS));
    let (tab, guest) = runnable_terminal(client, args, t, cx)?;
    // B2 (Run 7): a guest's blocks, card and lines show its registered
    // name; `guest` (the program) stays the key.
    if let Some(program) = &guest {
        cx.update(|cx| super::name_guest(client, &tab, program, cx));
    }
    let connection = cx.update(|cx| tab.read(cx).connection());
    // 16 Dec (the user): an agent never asks to commit. A write the user
    // allowed (once or always) carries permission to commit it, so the
    // agent's COMMIT of its own writes runs, with no card, wait or
    // question. Only a COMMIT that would end the user's own transaction
    // (open in this terminal, not the agent's) is never sent behind their
    // back: at the end it waits for the user's Commit; in the middle it
    // refuses the run. `commits_allowed` stays `None`: there is no commits
    // grant any more.
    let (sql, held_commit, commits_allowed) = {
        let engine = cx.update(|cx| tab.read(cx).engine());
        let rule = cx.update(|cx| {
            let agent = Hub::global(cx).read(cx).client_name(client)?;
            // The user's decision (13 Dec, C8): a transaction the agent
            // began itself (open now, or begun by this same input) is its
            // own to end.
            let tab = tab.read(cx);
            let users_open = tab.txn(cx).is_some() && tab.agent_own_txn().is_none();
            let own = agents_own_commit(tab.agent_own_txn().is_some(), tab.txn(cx).is_some(), &sql, engine);
            Some((holds_agents_commit(users_open, own), agent, None::<String>))
        });
        // Held either way: when its commits are always allowed, the tab
        // sends it after the run (commit_for_agent), tagged and with its
        // visible line ("Committed · Always allow for …"), even after the
        // agent's own BEGIN; otherwise it waits for the user's Commit.
        match rule {
            Some((true, agent, since)) => {
                let allowed = since.map(|s| (agent.clone(), s));
                match hold_commit(&sql, engine) {
                    HeldCommit::None => (sql, None, allowed),
                    HeldCommit::AtEnd { rest, commit } => (rest, Some(commit), allowed),
                    HeldCommit::InMiddle(commit) => return Err(commit_in_middle(&commit, &agent)),
                }
            }
            _ => (sql, None, None),
        }
    };
    let commit_allowed = held_commit.as_ref().and(commits_allowed.clone());
    if sql.trim().is_empty()
        && let Some(commit) = &held_commit
    {
        // A step of its own, so the answer and Activity say which (live
        // retest: the held COMMIT's answer had none).
        let reason = str_arg(args, "reason").unwrap_or("").to_string();
        let (step, entry) = super::collab_tools::begin_step(&tab, jnana_terminal::RunBy::Agent, commit, &reason, crate::agent_steps::AgentState::Idle, cx);
        super::record::claim_tab(args, &tab, entry, cx);
        let before = cx.update(|cx| tab.read(cx).blocks().last().map(|b| b.id));
        let out = if let Some((agent, since)) = &commit_allowed {
            commit_now(&tab, commit, agent, since, Some(step), true, t, cx).await
        } else {
            let txn = cx.update(|cx| transaction_of(tab.read(cx).session_key(), connection, cx));
            held_commit_answer(commit, txn)
        };
        // Live QA C8: this answer had no `blocks` (the agent's code threw
        // on `blocks.map`) and no status, so codemode counted the held
        // COMMIT "done". Now shaped like every run answer: the blocks it
        // sent (none when held) and, when it didn't run, why.
        let sent = cx.update(|cx| {
            let t = tab.read(cx);
            t.blocks().iter().filter(|b| before.is_none_or(|id| b.since(id))).map(|b| tab_block_json(tab.entity_id(), b, cx)).collect::<Vec<_>>()
        });
        let mut out = commit_only_answer(out, sent);
        let outcome = match out["commit"]["status"].as_str() {
            Some("committed_automatically") => "committed automatically",
            Some("committed") => "committed · Always allow",
            Some("waits_for_user") => "waits for your Commit",
            // Not sent (build 6): a not-run step, with why.
            Some("nothing_to_commit") => "not run: nothing to commit",
            _ => "not committed",
        };
        cx.update(|cx| crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, entry, |e| e.outcome = Some(outcome.into()), cx)));
        out["step"] = json!(step);
        return Ok(out);
    }
    // Phase 12: one name per statement (board AgentNames); 14c: Jnana's
    // for those left out. explain and dry_run named theirs on the
    // statement itself and pass `_names` (and `_named_by`).
    let named: Vec<(String, super::names::NamedBy)> = match args.get("_names").and_then(Value::as_array) {
        Some(given) => {
            let by: Vec<&str> = args.get("_named_by").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            given
                .iter()
                .filter_map(|n| n.as_str().map(super::names::clean))
                .enumerate()
                .map(|(i, n)| (n, if by.get(i) == Some(&"jnana") { super::names::NamedBy::Jnana } else { super::names::NamedBy::Agent }))
                .collect()
        }
        None => {
            let engine = cx.update(|cx| tab.read(cx).engine());
            super::names::fill(args, &sql, engine)?
        }
    };
    let names = super::names::only_names(&named);
    // The user's terminal may not be open yet (restored ones open when
    // shown): bring it forward and wait for its connection.
    if guest.is_some() && cx.update(|cx| tab.read(cx).session().is_none()) {
        show_tab(&tab, t, cx)?;
        cx.update(|cx| tab.update(cx, |tab, cx| tab.open_now(cx)));
        let begun = Instant::now();
        // Stuck fix: a connect is waited on up to the terminal's own 25 s
        // deadline, never longer.
        while begun.elapsed() < OPEN_TIMEOUT.min(TERMINAL_CONNECT) && cx.update(|cx| tab.read(cx).session().is_none() && tab.read(cx).open_error().is_none()) {
            sleep(cx, Duration::from_millis(100)).await;
        }
    }
    // Stuck fix: a lost session or a connect in flight answers at once,
    // with the statement as not run (a lost one starts a new session, so
    // the next call finds it connecting or open).
    if let Some(mut answer) = cx.update(|cx| not_connected_answer(&tab, &sql, cx)) {
        if answer["status"] == "not_connected" {
            cx.update(|cx| tab.update(cx, |tab, cx| tab.open_now(cx)));
        }
        // QA Run 12 (c218): the step has its line on the Agent page, under
        // its run, saying it didn't run and why.
        answer["step"] = json!(not_run_step(&tab, args, str_arg(args, "_title").unwrap_or(&sql), &reason, &answer, cx));
        return Ok(answer);
    }
    let (running, confirming, connected, last) = cx.update(|cx| {
        let t = tab.read(cx);
        (t.is_running(), t.confirming(), linked(t), t.blocks().last().map_or(0, |b| b.id))
    });
    if running {
        return Err(busy("the terminal is still running; wait for it, or call stop"));
    }
    // A run waiting for the user's Run anyway / Esc: nothing is stacked on
    // it (a new run would drop that question and what it left open).
    if confirming {
        return Err(busy("the terminal waits for the user to answer Jnana's question about your last statement (Run anyway, or Esc); call again once they have"));
    }
    if !connected {
        let (connection, open_error) = cx.update(|cx| (tab.read(cx).connection(), tab.read(cx).open_error().map(str::to_string)));
        if cx.update(|cx| ConnectionRegistry::global(cx).read(cx).waits_for_keychain(connection)) {
            return Err(keychain_wait());
        }
        let message = open_error.unwrap_or_else(|| "the terminal isn't connected yet".into());
        return Err(err(Code::Disconnected, message));
    }
    // Ask before writes (#85): a write shows its dry run and waits for the
    // user's OK in the agent's own terminal.
    let mut approved = false;
    let mut dry_ran = false;
    // What the dry run before it showed (its own step and block).
    let mut dry_said: Option<Value> = None;
    let mut always_allowed: Option<(jnana_db::AllowKind, String)> = None;
    // Approved on the card: the write's kind, and since when when the card's
    // Always allow was chosen.
    let mut on_card: Option<(Option<jnana_db::AllowKind>, Option<String>)> = None;
    // The card's Autocommit tick as the user allowed (board WC).
    let mut card_tick: Option<bool> = None;
    let mut mark = jnana_terminal::RunMark {
        dry_run: args.get("_dry_run").and_then(Value::as_bool).unwrap_or(false),
        approved: args.get("_said").and_then(Value::as_str).map(str::to_string),
        added: args.get("_added").and_then(Value::as_array).map(|a| a.iter().filter_map(|l| l.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        names: names.clone(),
        ..Default::default()
    };
    let mut sql = sql;
    // Phase 19: Jnana ended the agent's allowed write with its own COMMIT,
    // which stands in for a COMMIT the agent sent (held above).
    let mut ended_by_jnana = false;
    // Board AN5: the same rules in the user's terminal as in its own (the
    // write card, Always allow writes, Read-only refuses).
    let who = cx.update(|cx| tab.read(cx).agent_name().map(str::to_string)).or_else(|| guest.clone()).unwrap_or_default();
    if !args.get("_approved").and_then(Value::as_bool).unwrap_or(false) {
        // The user, 16 Dec (item 3): Jnana's safety questions (no WHERE,
        // TRUNCATE, a commit by itself, EXPLAIN ANALYZE that runs) never
        // ask on an agent's statement: the write card or Always allow
        // writes decides, and the terminal runs past the gate's question
        // with a muted line saying so.
        // Phase 19: an agent commits the way the user does. Always allow
        // and Read and write are permission to write, never to commit: with
        // the agent's Autocommit on, Jnana commits the write where the
        // session would leave it open; with it off, the write leaves the
        // agent's own transaction open for it to end.
        let commit_after = |sql: &str, cx: &mut AsyncApp| -> Option<String> {
            let ends = cx.update(|cx| {
                let tab = tab.read(cx);
                let confirms = ConnectionRegistry::global(cx).read(cx).profile(tab.connection()).is_some_and(|p| p.confirms_commits());
                // Never inside the agent's own transaction (its BEGIN): it
                // ends that itself (the user's decision, 13 Dec).
                super::approval::jnana_commits(sql, tab.engine(), confirms, tab.agent_own_txn().is_some(), tab.agent_autocommit(&who, cx))
            });
            ends.then(|| format!("{}\nCOMMIT;", super::object_tools::terminated(sql)))
        };
        match super::approval::approve(client, args, &tab, &sql, &reason, t, cx).await? {
            super::approval::Approval::NotNeeded => {}
            // The user's Always allow: the block says so, and so does the
            // answer (`by: "always_allow"`), never silent.
            super::approval::Approval::AlwaysAllowed { how, kind, since, dry } => {
                dry_ran = true;
                dry_said = dry;
                mark.always_allowed = Some(how);
                always_allowed = Some((kind, since));
                if let Some(ended) = commit_after(&sql, cx) {
                    sql = ended;
                    ended_by_jnana = true;
                    mark.added.push("COMMIT;".into());
                }
            }
            super::approval::Approval::Approved { how, commit, kind, dry, always_since, autocommit } => {
                approved = true;
                card_tick = autocommit;
                dry_ran = dry.is_some();
                dry_said = dry;
                on_card = Some((kind, always_since));
                mark.approved = Some(how);
                if commit {
                    // Ended first (a PL/SQL block keeps its / line), so
                    // COMMIT is a statement of its own.
                    sql = format!("{}\nCOMMIT;", super::object_tools::terminated(&sql));
                    ended_by_jnana = true;
                    // Shown in the write's block as `COMMIT;  -- committed
                    // by Jnana · Autocommit · time`.
                    mark.added.push("COMMIT;".into());
                }
            }
            super::approval::Approval::Stopped(mut reply) => {
                // Asked on the card and not run (Don't run, or no answer):
                // a step of its own, so the log keeps what was asked and
                // what the user chose (QA D8: the entry vanished).
                let outcome = match reply["status"].as_str() {
                    Some("declined") => Some("declined"),
                    Some("no_answer") => Some("not run: no answer"),
                    _ => None,
                };
                if let Some(outcome) = outcome {
                    let (step, entry) = super::collab_tools::begin_step(&tab, jnana_terminal::RunBy::Agent, str_arg(args, "_title").unwrap_or(&sql), &reason, crate::agent_steps::AgentState::Idle, cx);
                    super::record::claim_tab(args, &tab, entry, cx);
                    let shown_sql = str_arg(args, "_sql").unwrap_or(&sql).to_string();
                    super::collab_tools::name_step(&tab, entry, step_name(&names), Some(shown_sql), Some(crate::agent_log::ASKED), cx);
                    cx.update(|cx| {
                        let connection = tab.read(cx).connection();
                        let waited = (outcome == "not run: no answer").then(|| super::approval::card_wait(args));
                        crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| {
                            s.update(
                                connection,
                                entry,
                                |e| {
                                    e.outcome = Some(outcome.into());
                                    e.waited = waited;
                                },
                                cx,
                            )
                        });
                    });
                    // Its own step: the dry run's stays under dry_run.
                    reply["step"] = json!(step);
                }
                return Ok(reply);
            }
        }
    }
    let last = if approved || dry_ran { cx.update(|cx| tab.read(cx).blocks().last().map_or(0, |b| b.id)) } else { last };
    let preview = Duration::from_millis(args.get("preview_ms").and_then(Value::as_u64).unwrap_or(PREVIEW_MS).min(MAX_PREVIEW_MS));
    // Recalled from the shared history (↑ / ⌃R): the line says whose it was.
    let from_history = match args.get("from_history").and_then(Value::as_u64) {
        Some(i) => {
            let hits = cx.update(|cx| tab.read(cx).shared_history("", None, 500, cx));
            Some(hits.get(i as usize).map(|h| h.by).unwrap_or(jnana_terminal::RunBy::You))
        }
        None => None,
    };
    let (step, entry) = super::collab_tools::begin_step(
        &tab,
        jnana_terminal::RunBy::Agent,
        str_arg(args, "_title").unwrap_or(&sql),
        &reason,
        crate::agent_steps::AgentState::Working("Running a statement".into()),
        cx,
    );
    super::record::claim_tab(args, &tab, entry, cx);
    // The step's header is the query's name (board AgentActivity); a dry
    // run or an approved write says so after it.
    let tag = if mark.dry_run {
        Some("dry run")
    } else if always_allowed.is_some() {
        // Canvas agent-allow: Activity says it ran by the user's choice.
        Some("Always allowed by you")
    } else if approved {
        Some("approved")
    } else {
        str_arg(args, "_tag")
    };
    let shown_sql = str_arg(args, "_sql").unwrap_or(&sql).to_string();
    super::collab_tools::name_step(&tab, entry, step_name(&names), Some(shown_sql), tag, cx);
    show_tab(&tab, t, cx)?;
    // Its title · reason from the first frame (Phase 18 item 14).
    let line_title = step_name(&names).or_else(|| str_arg(args, "_title").map(str::to_string));
    cx.update(|cx| {
        tab.update(cx, |tab, cx| {
            tab.show_agent_line(&sql, from_history, cx);
            tab.describe_agent_line(line_title.as_deref(), Some(&reason), cx);
        })
    });
    // The transaction open before the run, to say when the run ends it.
    let txn_before = cx.update(|cx| tab.read(cx).session_key().and_then(|k| ConnectionRegistry::global(cx).read(cx).txn(k).map(|t| (k, t.id))));
    // And the last one that ended, to tell one the run both began and
    // ended (INSERT …; COMMIT;) from an older one.
    let ended_before = cx.update(|cx| tab.read(cx).session_key().and_then(|k| super::wait_tools::last_ended_of(k, cx)).map(|(id, _)| id));
    // Phase 18 item 14: it runs only once its line is typed in (none under
    // reduced motion, or behind a queued statement).
    let typing = cx.update(|cx| tab.read(cx).agent_line_typing_left());
    let shown_for = preview.max(typing);
    if !shown_for.is_zero() {
        sleep(cx, shown_for).await;
    }
    // A code run's step whose card was answered after the run ended: its
    // block still says "c4 · step 1", never a bare page step (QA pass 3, 64).
    let late_step = args
        .get("_code_step")
        .and_then(|c| Some(jnana_terminal::CodeRunStep::new(c.get("run")?.as_str()?.to_string(), c.get("n")?.as_u64()? as u32)))
        .filter(|_| cx.update(|cx| tab.read(cx).code_run_step().is_none()));
    let started = cx
        .update_window(t.window, |_, window, cx| {
            tab.update(cx, |tab, cx| {
                if late_step.is_some() {
                    tab.set_code_run_step(late_step.clone());
                }
                tab.mark_next_run(mark.clone());
                // Run 9: the time it was held while the user decided is
                // part of its block's wait ("7.3 s waiting for you to close
                // Preferences").
                if let Some(ms) = args.get("_held_ms").and_then(Value::as_u64) {
                    let for_what = format!("for {}", args.get("_held_for").and_then(Value::as_str).unwrap_or("you"));
                    tab.set_agent_held(Some((Duration::from_millis(ms), for_what.into())));
                }
                let started = tab.run_as_agent(&sql, &reason, Some(step), guest.as_deref(), window, cx);
                if late_step.is_some() {
                    tab.set_code_run_step(None);
                }
                started
            })
        })
        .map_err(window_gone)?;
    if !started {
        super::collab_tools::set_state(&tab, crate::agent_steps::AgentState::Idle, cx);
        let why = cx.update(|cx| tab.read(cx).agent_run_blocked());
        return Err(run_blocked(why, "the terminal couldn't run it now (the user's statement is running, or it waits for Connect); try again in a moment"));
    }
    let block_id = cx.update(|cx| tab.read(cx).blocks().last().map(|b| b.id));
    cx.update(|cx| {
        if let Some(id) = block_id {
            remember_run_start(tab.entity_id(), id, cx);
        }
        let connection = tab.read(cx).connection();
        crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, entry, |e| e.block = block_id, cx));
    });
    // Board LN4 for a row lock: a wait on the user's open transaction
    // shows as a wait for their Commit (16 Dec).
    if let Some(id) = block_id {
        let agent = cx.update(|cx| super::name_of_agent(client, &tab, cx));
        super::lock_wait::watch(tab.clone(), id, agent, t.clone(), cx);
    }
    let begun = Instant::now();
    let timed_out = loop {
        if !cx.update(|cx| tab.read(cx).is_running()) {
            break false;
        }
        if begun.elapsed() > wait {
            break true;
        }
        sleep(cx, POLL).await;
    };
    // Stopped while the terminal still waited for its connection: nothing
    // was sent, so the answer says why and when to call again, not a bare
    // "cancelled".
    if !timed_out {
        let unsent = cx.update(|cx| {
            let t = tab.read(cx);
            let block = block_id.and_then(|id| t.block_by_id(id));
            (block.is_some_and(cancelled_unsent) && t.session().is_none()).then(|| t.open_error().map(str::to_string))
        });
        if let Some(open_error) = unsent {
            super::collab_tools::set_state(&tab, crate::agent_steps::AgentState::Idle, cx);
            return Err(not_open_yet(open_error.as_deref()));
        }
    }
    // P0: a dry run never leaves its BEGIN or savepoint behind. Stopped at
    // Jnana's question (no WHERE…), refused or failed with its own BEGIN
    // still open, it is undone here and the question goes: a dry run is
    // never "Run anyway".
    let mut dry_undone = None;
    if mark.dry_run && !timed_out {
        let (confirming, txn_open) = cx.update(|cx| (tab.read(cx).confirming(), tab.read(cx).txn(cx).is_some()));
        if let Some(undo) = dry_run_leftover(&mark.added, confirming, txn_open) {
            let text = undo.join("\n");
            let started = cx
                .update_window(t.window, |_, window, cx| {
                    tab.update(cx, |tab, cx| {
                        tab.dismiss_confirm(cx);
                        tab.mark_next_run(jnana_terminal::RunMark { added: undo.clone(), ..Default::default() });
                        tab.run_as_agent(&text, "Undo the dry run: it never keeps a change", Some(step), guest.as_deref(), window, cx)
                    })
                })
                .map_err(window_gone)?;
            let begun = Instant::now();
            while started && cx.update(|cx| tab.read(cx).is_running()) && begun.elapsed() < OPEN_TIMEOUT {
                sleep(cx, POLL).await;
            }
            dry_undone = Some(confirming);
        }
    }
    // QA Run 11b A: only this call's blocks, never one the user typed.
    let mut out = cx.update(|cx| read_call(&tab, last, Some(step), cx));
    // The user's rule: the run stopped at Jnana's question (Run anyway, or
    // Esc). It waits for the answer (the request says needs_user past
    // wait_ms); nothing after that statement runs, whatever they answer.
    if !timed_out && cx.update(|cx| tab.read(cx).confirming()) {
        out = super::prompts::wait_for_confirm(&tab, args, out, cx).await;
    }
    if let Some(asked) = dry_undone {
        out["dry_run_undone"] = json!(true);
        if asked {
            out["note"] = json!("The dry run stopped at Jnana's question for this statement (no WHERE, or one that commits by itself), so it was undone and nothing changed. The real run asks the user the same question.");
        }
    }
    out["step"] = json!(step);
    if let Some(dry) = dry_said.filter(|d| !d.is_null()) {
        out["dry_run"] = dry;
    }
    out["names"] = json!(names);
    split_names(&mut out);
    out["named_by"] = super::names::named_by_json(&named);
    name_incomplete(&mut out, &names);
    let jnana = mark_named_by(&mut out, &named);
    cx.update(|cx| remember_jnana_named(tab.entity_id(), jnana, cx));
    out["timed_out"] = json!(timed_out);
    if timed_out {
        out["next"] = json!(STILL_RUNNING_NEXT);
    }
    // A row lock of the user's open transaction it waits or waited on
    // (LN4): said truthfully, never as done.
    super::lock_wait::say_waited(&mut out, &tab, block_id, timed_out, cx);
    // A confirmation's outcome (declined, no_answer, confirmed, failed)
    // stands; the card's approval is said beside it.
    if approved && out.get("confirmation").is_some() {
        out["approved"] = json!(true);
    } else if approved {
        approved_outcome(&mut out);
    }
    // A write that waits for Commit isn't saved: say so, or "approved"
    // reads as done.
    if !timed_out {
        match cx.update(|cx| transaction_in(tab.read(cx), cx)) {
            Some(txn) => out["transaction"] = txn,
            // The run ended the one open before (COMMIT, ROLLBACK, DDL
            // that commits): say how, so the agent knows.
            None => {
                let after = cx.update(|cx| tab.read(cx).session_key().and_then(|k| super::wait_tools::last_ended_of(k, cx)));
                if let Some(txn) = ended_in_run(txn_before.map(|(_, id)| id), ended_before, after.as_ref().map(|(id, s)| (*id, *s)), &sql) {
                    out["transaction"] = txn;
                }
            }
        }
        // Every write's answer says where its transaction stands, a
        // failed one too: none open.
        if (approved || dry_ran) && out.get("transaction").is_none_or(Value::is_null) {
            out["transaction"] = no_open_transaction();
        }
        // A COMMIT or ROLLBACK with nothing open (live retest 3: "there is
        // no transaction in progress", and no transaction field): it
        // ended nothing, and the answer says so.
        if out.get("transaction").is_none_or(Value::is_null)
            && let Some(ending) = last_ending(&sql)
        {
            out["transaction"] = nothing_to_end(ending);
        }
        // Writes that ran with no transaction left open: autocommit.
        let engine = cx.update(|cx| tab.read(cx).engine());
        let wrote = out["blocks"].as_array().is_some_and(|bs| {
            bs.iter().any(|b| b["status"] == "ok" && b["statements"].as_array().is_some_and(|ss| ss.iter().filter_map(Value::as_str).any(|s| jnana_db::safety::is_write(s, engine))))
        });
        if wrote && out.get("transaction").is_none_or(Value::is_null) {
            out["transaction"] = no_open_transaction();
        }
        say_autocommit(&mut out, wrote, engine);
    }
    if !timed_out {
        super::collab_tools::set_state(&tab, crate::agent_steps::AgentState::Idle, cx);
    }
    if cx.update(|cx| tab.read(cx).confirming()) && out.get("confirmation").is_none() {
        out["waiting_for_user"] = json!("The user is asked to confirm this in Jnana. Call read_terminal later to see what they chose.");
    }
    if let Some((kind, since)) = &always_allowed {
        out["by"] = json!("always_allow");
        out["always_allowed"] = json!({
            "kind": kind.word(),
            "since": since,
            "message": format!("It ran without asking: the user chose Always allow your {} on this connection ({}). They can revoke it at any time.", kind.word(), since_word(since)),
        });
    }
    // Approved on the card (live retest 5: no by or kind), and the card's
    // Always allow when the user chose it there, as its notice says it.
    if let Some((kind, always_since)) = &on_card {
        out["by"] = json!("user_on_card");
        out["kind"] = json!(kind.map(jnana_db::AllowKind::word));
        // Board WC/AN5: the card's Autocommit tick decided this write.
        if let Some(on) = card_tick {
            out["card_autocommit"] = json!({
                "autocommit": on,
                "message": if on {
                    "The user left the card's Autocommit ticked: this write commits as it runs (see transaction for what happened)."
                } else {
                    "The user unticked the card's Autocommit: this write is in your open transaction; end it with COMMIT or ROLLBACK."
                },
            });
        }
        // What the card covered, each with its kind, and why there was a
        // card when the input has no one kind (explore-pg trace: kind null,
        // no card_covered).
        {
            let engine = cx.update(|cx| tab.read(cx).engine());
            let covered: Vec<Value> = jnana_db::sql::split_statements(&sql, engine)
                .iter()
                .enumerate()
                .filter(|(_, s)| !jnana_db::gate::is_plain_read(s, engine) && !super::approval::transaction_control(s, engine))
                .map(|(i, s)| json!({ "statement": i + 1, "sql": s, "kind": jnana_db::AllowKind::of_script(s, engine).map(jnana_db::AllowKind::word) }))
                .collect();
            // One kind of write since 16 Dec: no kind means something
            // Always allow never covers.
            if kind.is_none() {
                out["card_why"] = json!("Some of it is a statement Jnana can't classify, which Always allow never covers, so the user is always asked.");
            }
            out["card_covered"] = json!(covered);
        }
        if let (Some(kind), Some(since)) = (kind, always_since) {
            out["always_allow"] = json!({
                "on": true,
                "kind": kind.word(),
                "since": since,
                "message": format!("The user approved this one on the card and chose Always allow your {} on this connection ({}): from now on they run without asking. They can revoke it at any time.", kind.word(), since_word(since)),
            });
        }
    }
    // The COMMIT that Confirm commits held: with the agent's commits always
    // allowed (and the run done, nothing asked), the tab commits by
    // itself; otherwise not run, and the transaction waits for the user.
    if let Some(commit) = held_commit.as_ref().filter(|_| !ended_by_jnana) {
        let settled = !timed_out && !cx.update(|cx| tab.read(cx).confirming() || tab.read(cx).is_running()) && out.get("confirmation").is_none();
        match &commit_allowed {
            Some((agent, since)) if settled => {
                // The agent's own COMMIT (held while the run went): goes
                // through even after its own BEGIN.
                let done = commit_now(&tab, commit, agent, since, Some(step), true, t, cx).await;
                out["commit"] = done["commit"].clone();
                if let Some(txn) = done.get("transaction") {
                    out["transaction"] = txn.clone();
                }
                if let Some(not_run) = done.get("not_run") {
                    out["not_run"] = not_run.clone();
                }
            }
            _ => {
                let held = held_commit_answer(commit, out.get("transaction").cloned());
                out["commit"] = held["commit"].clone();
                out["not_run"] = held["not_run"].clone();
            }
        }
    } else if let Some((agent, since)) = &commits_allowed {
        // Live retest: the agent's commits are always allowed here, so its
        // write's transaction commits now, before the answer, and the
        // answer says so (it used to say waits_for_user and then Jnana
        // committed). Not one it began on purpose (BEGIN), nor one still
        // asking, running, or holding the user's writes: commit_now says.
        let settled = !timed_out && !cx.update(|cx| tab.read(cx).confirming() || tab.read(cx).is_running());
        let open = out["transaction"]["open"] == json!(true) && out["transaction"]["writes"] != json!(0);
        // Phase 19: a transaction the agent's write opened with its
        // Autocommit off is its own too: Jnana never commits it.
        let began = cx.update(|cx| tab.read(cx).began_txn() || tab.read(cx).agent_own_txn().is_some());
        if settled && open && !began && out["status"] != json!("declined") && out["status"] != json!("no_answer") {
            let done = commit_now(&tab, "COMMIT", agent, since, Some(step), false, t, cx).await;
            if done["commit"]["status"] == json!("committed_automatically") {
                out["commit"] = done["commit"].clone();
                out["transaction"] = done["transaction"].clone();
                // The prompt as it is after the COMMIT (live retest: it
                // still showed `*` from before).
                let prompt = cx.update(|cx| read(&tab, Some(last), cx))["prompt"].clone();
                if !prompt.is_null() {
                    out["prompt"] = prompt;
                }
            }
        } else if open && began {
            // Live retest 2: the agent began this one (BEGIN), so Jnana
            // doesn't commit it by itself; its own COMMIT runs (always
            // allowed), or the user commits with the Commit bar.
            out["transaction"]["waits_for_user"] = json!(false);
            out["transaction"]["auto_commit"] = json!({ "on": false, "why": "began_by_you" });
            out["transaction"]["message"] = json!(format!(
                "This transaction is yours (you began it, or your write opened it with your Autocommit off), so Jnana won't commit it by itself even though the user always allows your writes here ({}). Send COMMIT when you're done (it runs without asking) or ROLLBACK.",
                since_word(since)
            ));
            out["transaction"]["next"] = json!("COMMIT");
        }
    }
    // Phase 19: an agent's write runs in its own transaction. When it failed
    // before Jnana's COMMIT and left that transaction open (PostgreSQL
    // aborts it), Jnana rolls it back, so it never becomes the user's to end.
    if ended_by_jnana && !timed_out && out["transaction"]["open"] == json!(true) {
        let sent = cx.update_window(t.window, |_, window, cx| tab.update(cx, |tab, cx| tab.end_transaction(false, window, cx))).is_ok();
        let begun = Instant::now();
        while sent && cx.update(|cx| tab.read(cx).is_running()) && begun.elapsed() < Duration::from_secs(10) {
            sleep(cx, Duration::from_millis(40)).await;
        }
        let still = cx.update(|cx| transaction_of(tab.read(cx).session_key(), connection, cx));
        out["transaction"] = still.unwrap_or_else(|| json!({ "open": false }));
        out["transaction"]["ended"] = json!("rolled_back");
        out["transaction"]["message"] = json!("Your write failed before it committed, so Jnana rolled back its transaction: nothing from it was saved.");
    }
    // What didn't run is always listed, as [] when everything ran (live
    // retest: a run with nothing left out had no not_run).
    if out.get("not_run").is_none_or(Value::is_null) && !timed_out {
        out["not_run"] = json!([]);
    }
    // Phase 19: the agent's own Autocommit mode here, on every run answer.
    if out.is_object() {
        out["autocommit"] = json!(cx.update(|cx| tab.read(cx).agent_autocommit(&who, cx)));
    }
    Ok(out)
}

/// The agent's held COMMIT under its commits' Always allow: the tab's own
/// automatic commit (its block tagged "Always allowed", the line
/// "Committed automatically · Always allow for …"). When the tab won't
/// (your writes are in it too, a failed transaction, running), it waits
/// for the user like any held COMMIT.
/// `asked`: the agent sent this COMMIT itself (held, then sent under its
/// allowance, even for a transaction it began with BEGIN: the line says
/// "Committed · Always allow for …", ended_by agent). Otherwise Jnana's
/// automatic commit (never a BEGIN transaction; ended_by jnana).
async fn commit_now(tab: &Entity<TerminalTab>, commit: &str, agent: &str, since: &str, step: Option<u32>, asked: bool, t: &Target, cx: &mut AsyncApp) -> Value {
    cx.update(|cx| super::allow::sync_tab(tab, cx));
    let started = cx
        .update_window(t.window, |_, window, cx| {
            tab.update(cx, |tab, cx| if asked { tab.commit_for_agent(step, window, cx) } else { tab.commit_automatically(step, window, cx) })
        })
        .is_ok_and(|a| a != jnana_terminal::AutoCommit::No);
    let connection = cx.update(|cx| tab.read(cx).connection());
    if !started {
        let txn = cx.update(|cx| transaction_of(tab.read(cx).session_key(), connection, cx));
        let mut held = held_commit_answer(commit, txn);
        // Nothing open: nothing to commit, and nothing to wait for (P20-7).
        if held["commit"]["status"] != json!("waits_for_user") {
            return held;
        }
        held["commit"]["message"] = json!(format!(
            "Your commits are always allowed here, but this transaction can't commit by itself (it holds the user's writes too, or it failed), so your {commit} wasn't run: it waits for the user's Commit or Roll back. Call wait_transaction."
        ));
        return held;
    }
    // Until the COMMIT ran (after the run in progress, if any).
    let begun = Instant::now();
    while cx.update(|cx| tab.read(cx).is_running() || tab.read(cx).auto_commit_pending()) && begun.elapsed() < OPEN_TIMEOUT {
        sleep(cx, POLL).await;
    }
    let txn = cx.update(|cx| transaction_of(tab.read(cx).session_key(), connection, cx));
    let committed = txn.is_none();
    let (status, ended_by, said) = if asked {
        ("committed", "agent", format!("Your {commit} ran without asking: the user chose Always allow {agent}'s writes on this connection ({}), which carries their commit. The terminal says \"Committed · Always allow for {agent}\".", since_word(since)))
    } else {
        // Credited to Jnana (explore-pg trace: it quoted the COMMIT block's
        // reason as if the agent had sent it).
        ("committed_automatically", "jnana", format!("Jnana committed it, under Always allow {agent}'s writes on this connection ({}), which carries their commit: you didn't send a COMMIT, and the user wasn't asked. Your writes are saved.", since_word(since)))
    };
    let mut v = json!({
        "commit": {
            "status": if committed { status } else { "failed" },
            "by": "always_allow",
            "ended_by": if committed { Some(ended_by) } else { None },
            "message": if committed { said } else { "The COMMIT didn't end the transaction; it is still open and waits for the user.".to_string() },
        },
    });
    v["transaction"] = txn.unwrap_or_else(|| json!({ "open": false, "ended": "committed", "ended_by": ended_by, "by": "always_allow" }));
    if committed && !asked {
        cx.update(|cx| note_jnana_commit(tab, connection, agent, step, &v, cx));
    }
    v
}

/// Jnana's automatic COMMIT, on the agent's thread in the log (canvas
/// agent activity, Spec (a)): what it committed, why it didn't ask, and
/// what the agent was told.
pub(super) fn note_jnana_commit(tab: &Entity<TerminalTab>, connection: Uuid, agent: &str, step: Option<u32>, answer: &Value, cx: &mut App) {
    let steps = crate::agent_steps::AgentSteps::global(cx);
    let name = step.and_then(|n| {
        let s = steps.read(cx);
        s.step_entry(connection, n).and_then(|ix| s.entries(connection).get(ix)).and_then(|e| e.name.clone())
    });
    let conn = ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
    let block = tab.read(cx).blocks().last().map(|b| b.id);
    let entry = crate::agent_steps::Entry {
        by: jnana_terminal::RunBy::Jnana,
        title: name.map_or_else(|| "Committed the open transaction".to_string(), |n| format!("Committed “{n}”")),
        tab: Some(tab.downgrade()),
        block,
        outcome: Some("committed automatically".into()),
        ..Default::default()
    };
    let told = crate::agent_steps::Told {
        // C2: the agent's Autocommit is on, and its write was allowed (a
        // write allowed carries its commit, 16 Dec).
        sub: format!("Committed at once: {agent}’s Autocommit is on, and its write on {conn} was allowed, which carries its commit."),
        answer: answer["commit"].to_string(),
        at: chrono::Local::now(),
        failed: false,
    };
    steps.update(cx, |s, cx| {
        s.push_told(connection, entry, told, cx);
    });
}

/// The gate's first question about the agent's `sql` in terminal `tab`
/// (what the terminal would stop at), for the approval card to show.
fn terminal_question(tab: &Entity<TerminalTab>, sql: &str, cx: &App) -> Option<Vec<jnana_db::Reason>> {
    let t = tab.read(cx);
    let engine = t.engine();
    let registry = ConnectionRegistry::global(cx).read(cx);
    let mode = jnana_db::gate::Mode::of(registry.profile(t.connection())?);
    let state = match t.session_key().and_then(|k| registry.txn(k)) {
        Some(x) => jnana_db::gate::GateState { epoch: x.epoch, txn: Some(x.id), open: Some((x.writes.len(), x.uncounted())) },
        None => jnana_db::gate::GateState::idle(jnana_db::Epoch::FIRST),
    };
    let statements = jnana_db::sql::split_statements(sql, engine);
    super::file_tools::first_confirm(&statements, engine, mode, jnana_db::gate::prefs(), state).map(|(_, r)| r)
}

/// Whether the agent's COMMIT waits for the user: only when it would end
/// the user's own open transaction (`users_open`, not one the agent began
/// or this input begins: `own`). A write allowed carries its commit, so
/// the agent's COMMIT of its own writes never asks (16 Dec).
pub(super) fn holds_agents_commit(users_open: bool, own: bool) -> bool {
    users_open && !own
}

/// The agent's COMMIT under Confirm commits.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum HeldCommit {
    /// None in its input.
    None,
    /// At the end: what runs without it, and the COMMIT itself.
    AtEnd { rest: String, commit: String },
    /// Before other statements: the run is refused.
    InMiddle(String),
}

/// Finds the agent's COMMIT (or END) statements in `sql`.
pub(super) fn hold_commit(sql: &str, engine: jnana_db::Engine) -> HeldCommit {
    let ranges = jnana_db::sql::split_with_ranges(sql, engine);
    let stmts: Vec<(std::ops::Range<usize>, &str)> = ranges.into_iter().filter_map(|r| sql.get(r.clone()).map(|s| (r, s))).filter(|(_, s)| !s.trim().is_empty()).collect();
    let is_commit = |s: &str| jnana_db::AllowKind::is_commit(s, engine);
    let Some(first) = stmts.iter().position(|(_, s)| is_commit(s)) else { return HeldCommit::None };
    // Only COMMITs from the first one on: they are held together.
    if stmts[first..].iter().all(|(_, s)| is_commit(s)) {
        let cut = stmts[first].0.start;
        let commit = stmts[first..].iter().map(|(_, s)| s.trim()).collect::<Vec<_>>().join("; ");
        return HeldCommit::AtEnd { rest: sql[..cut].trim_end().to_string(), commit };
    }
    HeldCommit::InMiddle(stmts[first].1.trim().to_string())
}

/// Whether the agent's COMMIT in `sql` ends its own transaction (the
/// user's decision, 13 Dec): the open one is the agent's (`own_open`), or
/// none is open and `sql` begins one itself (`BEGIN; …; COMMIT;`).
pub(super) fn agents_own_commit(own_open: bool, open: bool, sql: &str, engine: jnana_db::Engine) -> bool {
    own_open || (!open && jnana_terminal::TerminalTab::input_begins_txn(sql, engine))
}

/// The refusal of a COMMIT before other statements under Confirm commits.
fn commit_in_middle(commit: &str, agent: &str) -> AgentError {
    err(
        Code::NeedsUser,
        format!("Confirm commits is on for this connection, so your {commit} isn't run: the user commits with the Commit bar. Nothing ran."),
    )
    .hint(format!("The open transaction is the user's, so {agent} can't commit it: send the statements before the COMMIT on their own, then call wait_transaction for the user's Commit."))
}

/// The answer part for a COMMIT that Confirm commits held. With no
/// transaction open (QA P20-7: Jnana's Autocommit had already committed
/// the agent's write) there is nothing to wait for: it says so, and never
/// sends the agent to wait_transaction on nothing.
pub(super) fn held_commit_answer(commit: &str, transaction: Option<Value>) -> Value {
    let Some(transaction) = transaction.filter(|t| t.get("open").and_then(Value::as_bool) != Some(false)) else { return nothing_to_commit(commit) };
    let transaction = Some(transaction);
    let mut v = json!({
        "commit": {
            "status": "waits_for_user",
            "message": format!("Confirm commits is on for this connection, so your {commit} wasn't run: the transaction waits for the user's Commit or Roll back. Call wait_transaction to hear how it ends."),
            "next": "wait_transaction",
        },
        "not_run": [commit],
    });
    if let Some(txn) = transaction {
        v["transaction"] = txn;
    }
    v
}

/// A COMMIT with no transaction open: nothing to commit, so Jnana didn't
/// send it. What ran before already ended (Jnana's Autocommit committed
/// it, or it was committed or rolled back); the blocks say which.
pub(super) fn nothing_to_commit(commit: &str) -> Value {
    json!({
        "commit": {
            "status": "nothing_to_commit",
            "message": format!("No transaction is open on this connection, so there was nothing to commit and your {commit} wasn't sent. What you ran before already ended: on Autocommit, Jnana commits each write when it ends (its block and the Activity list say how it ended). There is nothing to wait for."),
        },
        "transaction": { "open": false },
        "not_run": [commit],
    })
}

/// The answer to a run that was only the agent's COMMIT under Confirm
/// commits (live QA C8), shaped like every run answer: `blocks` (what the
/// terminal ran for it; none when Jnana held it) always; when the COMMIT
/// wasn't run, `status: not_run` with the message and `next`, so codemode
/// never counts it done; when it ran but the transaction is still open,
/// `status: failed`.
pub(super) fn commit_only_answer(mut out: Value, blocks: Vec<Value>) -> Value {
    out["blocks"] = Value::Array(blocks);
    let commit = out["commit"].clone();
    match commit["status"].as_str() {
        Some("committed" | "committed_automatically") => {}
        Some("failed") => {
            out["status"] = json!("failed");
            out["message"] = commit["message"].clone();
        }
        _ => {
            out["status"] = json!("not_run");
            out["message"] = commit["message"].clone();
            if let Some(next) = commit.get("next") {
                out["next"] = next.clone();
            }
        }
    }
    out
}

/// "since 16:58" or "since 5 December", from a stored RFC 3339 time.
pub(super) fn since_word(stamp: &str) -> String {
    format!("since {}", since_clock(stamp))
}

/// "16:58" today, else "5 December", from a stored RFC 3339 time.
pub(crate) fn since_clock(stamp: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(stamp) {
        Ok(at) => {
            let at = at.with_timezone(&chrono::Local);
            if at.date_naive() == chrono::Local::now().date_naive() { at.format("%H:%M").to_string() } else { at.format("%-d %B").to_string() }
        }
        Err(_) => stamp.to_string(),
    }
}

/// What the agent hears about a transaction its run left open: nothing is
/// saved until it ends. With Confirm commits on (`confirms`), ending it is
/// the user's (the Commit bar), so the agent waits; otherwise it may send
/// COMMIT or ROLLBACK itself.
/// `uncounted` (phase 14n): the server holds writes the parser couldn't
/// count, so `writes` is null and the message doesn't give a number.
pub(super) fn open_transaction(writes: usize, uncounted: bool, rows: u64, confirms: bool) -> Value {
    // A transaction with nothing written (BEGIN; SELECT …): it holds no
    // changes, so the agent ends it itself, whatever Confirm commits says.
    if writes == 0 && !uncounted {
        return json!({
            "open": true,
            "writes": 0,
            "rows_changed": rows,
            "waits_for_user": false,
            "message": "A transaction is open but holds no changes (0 writes). End it yourself: COMMIT or ROLLBACK are both safe; there's nothing for the user to commit.",
            "next": "ROLLBACK",
        });
    }
    let what = if uncounted {
        format!("A transaction is open and not committed yet ({})", jnana_terminal::prompt::writes_text(writes, true))
    } else {
        format!("{} not committed yet ({} changed)", if writes == 1 { "1 write is".to_string() } else { format!("{writes} writes are") }, jnana_terminal::write_report::rows_word(rows))
    };
    let message = if confirms {
        format!("{what}. Confirm commits is on for this connection, so the user commits or rolls back in Jnana (the Commit bar). Nothing is saved until then; don't send COMMIT yourself unless the user asks. Call wait_transaction to learn how it ended.")
    } else {
        format!("{what}. Send COMMIT to save it or ROLLBACK to undo it.")
    };
    let mut out = if uncounted {
        json!({ "open": true, "writes": null, "uncounted": true, "rows_changed": rows, "waits_for_user": confirms, "message": message })
    } else {
        json!({ "open": true, "writes": writes, "rows_changed": rows, "waits_for_user": confirms, "message": message })
    };
    // 14a: the hand-off goes through wait_transaction.
    if confirms {
        out["next"] = json!("wait_transaction");
    }
    out
}

/// A run ended the transaction open before it: `{open: false, ended}`,
/// ended "committed" or "rolled_back" (null when Jnana didn't see how).
pub(super) fn ended_transaction(ended: Option<&str>) -> Value {
    json!({ "open": false, "ended": ended })
}

/// What a run that left no transaction open says about one it ended:
/// the one open before it (`open_before`), or one it both began and ended
/// (a last ended transaction other than `ended_before`). Only the one open
/// before falls back to the run's last statement (COMMIT or ROLLBACK) when
/// Jnana saw no end; with none open before and no end seen, `ended` is left
/// out rather than guessed from the SQL text.
pub(super) fn ended_in_run(open_before: Option<jnana_db::TxnId>, ended_before: Option<jnana_db::TxnId>, after: Option<(jnana_db::TxnId, &str)>, sql: &str) -> Option<Value> {
    if let Some(open) = open_before {
        return Some(ended_transaction(after.filter(|(id, _)| *id == open).map(|(_, s)| s).or_else(|| last_ending(sql))));
    }
    match after {
        Some((id, status)) if Some(id) != ended_before => Some(ended_transaction(Some(status))),
        _ => None,
    }
}

/// "committed" or "rolled_back" when the last statement of `sql` is a
/// bare COMMIT or ROLLBACK (`;` or `/` ends it; WORK and comments aside).
fn last_ending(sql: &str) -> Option<&'static str> {
    let text: String = sql.lines().filter(|l| !l.trim_start().starts_with("--")).collect::<Vec<_>>().join("\n");
    let last = text.split([';', '/']).map(str::trim).filter(|s| !s.is_empty()).last()?.to_ascii_lowercase();
    match last.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["commit"] | ["commit", "work"] => Some("committed"),
        ["rollback"] | ["rollback", "work"] => Some("rolled_back"),
        _ => None,
    }
}

/// The open transaction on `key`'s session, for a tool's answer.
pub(super) fn transaction_of(key: Option<jnana_connections::SessionKey>, connection: Uuid, cx: &App) -> Option<Value> {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let txn = registry.txn(key?)?;
    let confirms = registry.profile(connection).is_some_and(|p| p.confirms_commits());
    let open = open_transaction(txn.writes.len(), txn.uncounted(), txn.rows_changed, confirms);
    Some(if txn.aborted() { aborted_transaction(open) } else { open })
}

/// The open transaction in terminal `t`, for a tool's answer: as
/// [`transaction_of`], told as the user's own when only the user wrote in
/// it (live QA 13 Dec: the agent heard "don't send COMMIT yourself" about
/// the user's write, as if it were its own).
pub(super) fn transaction_in(t: &jnana_terminal::TerminalTab, cx: &App) -> Option<Value> {
    let txn = transaction_of(t.session_key(), t.connection(), cx)?;
    let (agent, yours) = t.txn_writers();
    Some(if agent.is_none() && yours {
        users_transaction(txn)
    } else if t.agent_own_txn().is_some() {
        agents_own_transaction(txn)
    } else {
        txn
    })
}

/// A transaction the agent began itself (its BEGIN; none of the user's
/// writes), as the agent hears it: the user's decision (13 Dec) is that it
/// is the agent's own to end, Confirm commits or not. No Commit bar for
/// it; Jnana's automatic rollback of an idle transaction still applies.
pub(super) fn agents_own_transaction(mut open: Value) -> Value {
    if open["open"].as_bool() != Some(true) {
        return open;
    }
    open["opened_by"] = json!("agent");
    open["waits_for_user"] = json!(false);
    if open["aborted"].as_bool() == Some(true) {
        open["message"] = json!("Your own transaction (you began it) is aborted by an error: only ROLLBACK works. Send ROLLBACK to end it.");
        open["next"] = json!("ROLLBACK");
        return open;
    }
    let writes = match open["writes"].as_u64() {
        Some(1) => "1 write".to_string(),
        Some(n) => format!("{n} writes"),
        None => "writes".to_string(),
    };
    open["message"] = json!(format!(
        "This transaction is yours (you began it, or your write opened it with your Autocommit off), so it is yours to end ({writes}, not committed yet): send COMMIT to save it or ROLLBACK to undo it. The user isn't asked to commit it, and nothing is saved until you do; Jnana's automatic rollback of idle transactions still applies to it."
    ));
    open["next"] = json!("COMMIT");
    open
}

/// A transaction the user opened and wrote in, as the agent hears it: the
/// user's to end; the agent's writes there wait for it (phase 19 option 3).
pub(super) fn users_transaction(mut open: Value) -> Value {
    if open["open"].as_bool() != Some(true) {
        return open;
    }
    open["opened_by"] = json!("user");
    open["waits_for_user"] = json!(true);
    open["next"] = json!("wait_transaction");
    if open["aborted"].as_bool() == Some(true) {
        // Aborted, but still the user's: they roll it back, not the agent.
        open["message"] = json!("The user's own transaction in this terminal is aborted by an error: only ROLLBACK works. It is theirs to roll back: don't send ROLLBACK yourself. A write you run here waits until it ends. Call wait_transaction to learn how it ended.");
        return open;
    }
    let writes = match open["writes"].as_u64() {
        Some(1) => "1 write".to_string(),
        Some(n) => format!("{n} writes"),
        None => "writes".to_string(),
    };
    open["message"] = json!(format!(
        "The user has a transaction of their own open in this terminal ({writes}, not committed yet). It is theirs to commit or roll back: don't send COMMIT or ROLLBACK. A write you run here waits for their Commit or Roll back before they can allow it. Call wait_transaction to learn how it ended."
    ));
    open
}

/// PostgreSQL: a statement failed in the open transaction, so only
/// ROLLBACK works.
pub(super) const ABORTED: &str = "The transaction is aborted by an error: only ROLLBACK works; COMMIT would roll it back.";

/// An open transaction's field once it is aborted: `aborted: true` and
/// [`ABORTED`] instead of "not committed yet… commits or rolls back".
pub(super) fn aborted_transaction(mut open: Value) -> Value {
    open["aborted"] = json!(true);
    // The counts stay, but nothing of it can be saved any more: lost only
    // when it held writes (or ones the parser couldn't count).
    let had_writes = open["writes"].as_u64().is_none_or(|n| n > 0);
    open["writes_lost"] = json!(had_writes);
    open["message"] = json!(format!("{ABORTED} Nothing more is lost by ending it, so don't wait for the user: ROLLBACK it yourself."));
    // What ends it: ROLLBACK (COMMIT would roll it back too), the agent's
    // own (explore-pg trace: it waited for the user's Commit instead).
    open["next"] = json!("ROLLBACK");
    open["waits_for_user"] = json!(false);
    open
}

/// 14c: the blocks of an answer whose name Jnana generated say
/// `named_by: jnana` (the terminal records every name given with a run
/// as the agent's).
/// An incomplete block (no statement ran, so the terminal gave it no
/// name) keeps the name the agent gave: the first of `names` no other
/// block of the answer has.
fn name_incomplete(out: &mut Value, names: &[String]) {
    let Some(blocks) = out.get_mut("blocks").and_then(Value::as_array_mut) else { return };
    let taken: Vec<String> = blocks.iter().filter_map(|b| b["name"].as_str().map(str::to_string)).collect();
    let mut free = names.iter().filter(|n| !taken.contains(n));
    for b in blocks.iter_mut().filter(|b| b["status"] == "incomplete" && b["name"].is_null()) {
        if let Some(name) = free.next() {
            b["name"] = json!(name);
        }
    }
}

pub(super) fn mark_named_by(out: &mut Value, named: &[(String, super::names::NamedBy)]) -> Vec<u64> {
    let mut jnana = Vec::new();
    let Some(blocks) = out.get_mut("blocks").and_then(Value::as_array_mut) else { return jnana };
    let mut left: Vec<&(String, super::names::NamedBy)> = named.iter().collect();
    for b in blocks {
        let Some(name) = b.get("name").and_then(Value::as_str).map(str::to_string) else { continue };
        if let Some(at) = left.iter().position(|(n, _)| *n == name) {
            let (_, by) = left.remove(at);
            if *by == super::names::NamedBy::Jnana {
                b["named_by"] = json!("jnana");
                jnana.extend(b.get("block").and_then(Value::as_u64));
            }
        }
    }
    jnana
}

/// Blocks whose name Jnana generated for an agent's run, by terminal:
/// the terminal records every name given with a run as the agent's, so
/// later reads (read_terminal, adopt, results) say `named_by: jnana` from
/// here.
#[derive(Default)]
struct JnanaNamed(std::collections::HashSet<(gpui_kit::EntityId, u64)>);
impl gpui_kit::Global for JnanaNamed {}

fn remember_jnana_named(tab: gpui_kit::EntityId, blocks: Vec<u64>, cx: &mut App) {
    if !blocks.is_empty() {
        cx.default_global::<JnanaNamed>().0.extend(blocks.into_iter().map(|b| (tab, b)));
    }
}

/// [`block_json`] for a block of `tab`, with `named_by: jnana` where
/// Jnana named it for an agent.
pub(super) fn tab_block_json(tab: gpui_kit::EntityId, b: &Block, cx: &App) -> Value {
    let mut out = block_json(b);
    if b.name.is_some() && cx.try_global::<JnanaNamed>().is_some_and(|j| j.0.contains(&(tab, b.id))) {
        out["named_by"] = json!("jnana");
    }
    let runs = cx.try_global::<AgentRuns>();
    let key = (tab, b.id);
    match b.mark {
        // Still running: the time so far (the block's own is set when it
        // ends), and what to do next.
        jnana_terminal::Mark::Running => {
            if let Some(started) = runs.and_then(|r| r.started.get(&key)) {
                out["elapsed_ms"] = json!(started.elapsed().as_millis() as u64);
            }
            out["next"] = json!(STILL_RUNNING_NEXT);
        }
        jnana_terminal::Mark::Cancelled if !b.denied => {
            let by = runs.and_then(|r| r.stopped.get(&key).copied()).unwrap_or("user");
            out["error"]["cancelled_by"] = json!(by);
        }
        _ => {}
    }
    out
}

/// How long `stop` waits for the stopped run to end before it answers.
const STOP_WAIT: Duration = Duration::from_secs(3);

/// `stop`'s answer: whether a run was stopped and, for it, its block,
/// status and time (`block`: its [`tab_block_json`]).
fn stop_answer(stopped: bool, block: Option<&Value>) -> Value {
    let mut out = json!({ "stopped": stopped });
    if let Some(b) = block {
        out["block"] = b["block"].clone();
        out["status"] = b["status"].clone();
        out["elapsed_ms"] = b["elapsed_ms"].clone();
        out["server_ms"] = b["server_ms"].clone();
        if !b["error"].is_null() {
            out["error"] = b["error"].clone();
        }
        if !b["error"]["cancelled_by"].is_null() {
            out["cancelled_by"] = b["error"]["cancelled_by"].clone();
        }
        if !stop_settled(b) {
            out["settling"] = json!(true);
            out["next"] = json!("read_terminal to see it end: the server is still answering the cancel");
        }
    }
    out
}

/// How long `stop` waits, once the run ended, for the server's error.
const STOP_SETTLE: Duration = Duration::from_secs(2);

/// Whether the stopped block `b` settled: it ended.
fn stop_settled(b: &Value) -> bool {
    b["status"] != json!("running")
}

/// Whether `stop` waits a moment more for `b`: still running, or
/// cancelled with only Jnana's own "Cancelled." while the server's words
/// (ORA-01013, "canceling statement due to user request") may follow.
fn stop_awaits_server(b: &Value) -> bool {
    !stop_settled(b) || (b["status"] == json!("cancelled") && b["error"]["message"] == json!("Cancelled."))
}

/// An approved run's status is its outcome: `approved` when it worked,
/// `failed` with the first error when a statement failed (the user's OK
/// is `approved: true` either way).
fn approved_outcome(out: &mut Value) {
    out["approved"] = json!(true);
    let error = out["blocks"].as_array().and_then(|bs| bs.iter().find(|b| !b["error"].is_null())).map(|b| b["error"].clone());
    match error {
        Some(e) => {
            out["status"] = json!("failed");
            out["error"] = e;
        }
        None => out["status"] = json!("approved"),
    }
}

/// `run` as a request of the session that it collects itself: its answer
/// when it comes (its statement wait answers `timed_out` on its own);
/// past `wait_ms` while the user is still asked to Run it, the request to
/// collect, so an approval never blocks the call past its wait.
async fn run_within_wait(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(RUN_WAIT_MS));
    // The terminal and its last block before the run, to say what ran
    // before the statement it stops at.
    let before = cx.update(|cx| own_terminal(client, args, cx).ok().map(|tab| {
        let last = tab.read(cx).blocks().last().map_or(0, |b| b.id);
        (tab, last)
    }));
    let pending = super::wait_tools::start_request(client, tool, args, t, cx)?;
    let id = pending["request"].as_str().unwrap_or_default().to_string();
    let begun = Instant::now();
    loop {
        let found = cx.update(|cx| {
            let hub = Hub::global(cx);
            let token = hub.read(cx).session_token(client).ok_or_else(client_gone)?;
            hub.update(cx, |h, _| h.requests.take(&id, &token))
        })?;
        // Its own answer as it came: a timed_out here is this call's wait.
        if let super::requests::Found::Done(answer) = found {
            // Its steps carry the answer this call gives.
            let told = match &answer {
                Ok(v) => v.clone(),
                Err(e) => e.to_json(),
            };
            cx.update(|cx| super::record::collect(&id, &told, cx));
            return answer;
        }
        if begun.elapsed() > wait && cx.update(|cx| super::approval::request_awaits_user(&id, cx)) {
            let mut out = needs_user(&id, true);
            if let Some((tab, last)) = &before {
                cx.update(|cx| stopped_at(&mut out, tab, *last, cx));
            }
            return Ok(out);
        }
        // Stuck fix: a run waiting on its terminal's connect never outlasts
        // the terminal's own 25 s deadline (it used to wait out wait_ms,
        // up to 30 minutes): said so, nothing sent.
        if let Some((tab, _)) = &before {
            let stuck = cx.update(|cx| match tab.read(cx).link_state() {
                jnana_terminal::LinkState::Connecting { since } => since.elapsed() > TERMINAL_CONNECT + Duration::from_secs(2),
                _ => false,
            });
            if stuck {
                let name = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).profile(tab.read(cx).connection()).map(|p| p.display_name()).unwrap_or_default());
                let sql = args.get("sql").and_then(Value::as_str).unwrap_or_default();
                return Ok(json!({
                    "request": id,
                    "status": "not_connected",
                    "connection": name,
                    "message": format!("Jnana couldn't connect this terminal to {name} within 25 s. Nothing was sent."),
                    "retry_after_ms": 5000,
                    "not_run": [{ "sql": sql, "why": "not connected: nothing was sent" }],
                }));
            }
        }
        sleep(cx, POLL).await;
    }
}

/// A run's answer when its wait ran out while it waits for the user
/// (`asking`) or still goes on in Jnana: its request to collect.
fn needs_user(id: &str, asking: bool) -> Value {
    json!({
        "request": id,
        "status": if asking { "needs_user" } else { "pending" },
        "pending": true,
        "message": if asking {
            "It waits for the user's answer in Jnana (Run it, or Run anyway). The statement it stopped at hasn't run; wait collects the answer, with what ran before it and the statements after it (not_run: they never run unless you call again)."
        } else {
            "It goes on in Jnana."
        },
        "next": "wait { request } or check later; stop cancels it",
    })
}

/// Why a dry run counted no rows: the server gives no row count for
/// TRUNCATE or for DDL (DROP, ALTER, CREATE); otherwise it wasn't reported.
pub(super) fn not_counted_why(statements: &[String]) -> &'static str {
    let verb = statements.iter().map(|s| jnana_db::sql::first_keyword(s)).find(|w| !matches!(w.as_str(), "BEGIN" | "ROLLBACK" | "SAVEPOINT" | "START" | ""));
    match verb.as_deref() {
        Some("TRUNCATE") => "TRUNCATE reports no row count: it empties the table without counting rows (run SELECT count(*) first to know how many)",
        Some("DROP" | "ALTER" | "CREATE" | "RENAME" | "COMMENT" | "GRANT" | "REVOKE") => "a schema change (DDL) changes no rows the server counts",
        _ => "the server reported no row count for it",
    }
}

/// `names` apart by what ran (live MariaDB retest: `names` listed the name
/// of a statement that never ran): `names_written`, those of the blocks
/// that ran, and `names_not_run`, the rest (only when there are any).
pub(super) fn split_names(out: &mut Value) {
    let ran: Vec<Value> = out["blocks"].as_array().map(|bs| bs.iter().map(|b| b["name"].clone()).filter(|n| !n.is_null()).collect()).unwrap_or_default();
    let Some(all) = out["names"].as_array().cloned() else { return };
    let not_run: Vec<Value> = all.into_iter().filter(|n| !n.is_null() && !ran.contains(n)).collect();
    if not_run.is_empty() {
        if let Some(o) = out.as_object_mut() {
            o.remove("names_not_run");
        }
        return;
    }
    out["names_written"] = json!(ran);
    out["names_not_run"] = json!(not_run);
}

/// needs_user's details (live Oracle retest: it named nothing): the
/// statement it stopped at, the question asked about it, what of this run
/// already ran (blocks after `last`), and what won't run unless called
/// again.
fn stopped_at(out: &mut Value, tab: &Entity<TerminalTab>, last: u64, cx: &App) {
    let t = tab.read(cx);
    let ran: Vec<Value> = t
        .blocks()
        .iter()
        .filter(|b| b.since(last) && b.finished.is_some())
        .map(|b| json!({ "block": b.id, "name": b.name(), "input": b.input, "status": format!("{:?}", b.mark).to_lowercase() }))
        .collect();
    if let Some((block, statement, not_run)) = t.pending_confirm() {
        let question = terminal_question(tab, &statement, cx)
            .as_deref()
            .and_then(jnana_query::confirmation_question)
            .map(|(title, description, ok)| json!({ "kind": "confirm", "title": title, "description": description, "answers": [ok, "Esc"] }));
        let ran: Vec<Value> = ran.into_iter().filter(|b| b["block"].as_u64().is_some_and(|id| id < block)).collect();
        out["stopped_at"] = json!({ "statement": statement, "block": block, "question": question });
        out["message"] = json!(format!(
            "It stopped at {} and waits for the user's answer to Jnana's question (Run anyway or Esc); it hasn't run. {} ran before it (ran); not_run never runs unless you call again. wait collects the answer.",
            statement.trim(),
            match ran.len() {
                0 => "Nothing".to_string(),
                1 => "1 statement".to_string(),
                n => format!("{n} statements"),
            }
        ));
        out["ran"] = json!(ran);
        out["not_run"] = json!(not_run);
    } else if t.holds_write() {
        // 13 Dec (one prompt): no card yet; the user's open transaction holds it.
        out["stopped_at"] = json!({ "question": { "kind": "user_transaction", "title": "The user's open transaction (their Commit or Roll back)" } });
        out["ran"] = json!(ran);
    } else if t.awaits_approval() {
        out["stopped_at"] = json!({ "question": { "kind": "approval", "title": "The approval card (Run it)" } });
        out["ran"] = json!(ran);
    }
}

/// `stop`'s answer with the approval it cancelled, if one waited.
fn with_cancelled(mut out: Value, cancelled: Option<Vec<String>>) -> Value {
    if let Some(requests) = cancelled {
        out["stopped"] = json!(true);
        out["cancelled_approval"] = json!(true);
        out["cancelled_requests"] = json!(requests);
        out["message"] = json!("The write waiting for the user's Run it was cancelled; it won't run.");
    }
    out
}

/// What a run that is still running says to do next.
const STILL_RUNNING_NEXT: &str = "read_terminal (or wait) to see it finish, or stop to cancel";

/// Agents' runs as the app saw them: when each began (a running block's
/// time so far) and which ones an agent stopped (`cancelled_by`).
#[derive(Default)]
struct AgentRuns {
    started: std::collections::HashMap<(gpui_kit::EntityId, u64), Instant>,
    /// Who cancelled a block: "agent" (its stop), or a code run's end in
    /// the run's own words (user, agent, limit, jnana). Not here: the user.
    stopped: std::collections::HashMap<(gpui_kit::EntityId, u64), &'static str>,
}
impl gpui_kit::Global for AgentRuns {}

fn remember_run_start(tab: gpui_kit::EntityId, block: u64, cx: &mut App) {
    let runs = cx.default_global::<AgentRuns>();
    // Only a running block's entry is read: kept small by starting over
    // past a few hundred.
    if runs.started.len() > 256 {
        runs.started.clear();
    }
    runs.started.insert((tab, block), Instant::now());
}

fn remember_agent_stop(tab: gpui_kit::EntityId, block: u64, cx: &mut App) {
    remember_stop_by(tab, block, "agent", cx);
}

/// Block `block` of `tab` was cancelled by `by` (live QA, Phase 17: a code
/// run the agent stopped said `cancelled_by: "user"` on its statement).
pub(crate) fn remember_stop_by(tab: gpui_kit::EntityId, block: u64, by: &'static str, cx: &mut App) {
    cx.default_global::<AgentRuns>().stopped.insert((tab, block), by);
}

/// A step's header from its queries' names: the name, or the first and
/// how many more.
pub(super) fn step_name(names: &[String]) -> Option<String> {
    match names {
        [] => None,
        [one] => Some(one.clone()),
        [first, rest @ ..] => Some(format!("{first} and {} more", rest.len())),
    }
}

/// The error a block reports, from its lines (`true`: an error line): the
/// database's own line (ORA-03405: …, ERROR:  relation …, ERROR 1146 …),
/// not a client's header such as SQL*Plus's "ERROR at line 1:".
pub(super) fn error_line(lines: &[(bool, &str)]) -> Option<String> {
    let header = |s: &str| {
        let s = s.trim();
        s.is_empty() || (s.starts_with("ERROR at line ") && s.ends_with(':'))
    };
    let first = lines.iter().position(|(error, _)| *error)?;
    lines[first..].iter().map(|(_, s)| s.trim()).find(|s| !header(s)).or_else(|| Some(lines[first].1.trim())).map(str::to_string)
}

/// Why the terminal refused an agent's run or export (its
/// `agent_run_blocked`): Jnana's question waiting for the user is `busy`
/// in the terminal's words; a running statement or Connect keeps
/// `fallback`.
pub(super) fn run_blocked(why: Option<&str>, fallback: &str) -> AgentError {
    match why {
        Some(w) if w.contains("question") => busy(format!("{w}; call again once the user has answered")),
        _ => busy(fallback),
    }
}

/// The error in parts from a failed block's lines (phase 14): the
/// engine's code and SQLSTATE where its text carries them (MySQL's
/// `ERROR 1146 (42S02): …`, Oracle's `ORA-00942: …`, PostgreSQL's
/// `ERROR 23505: …`), and the DETAIL and HINT lines (psql's too).
pub(super) fn db_error_of(lines: &[&str]) -> Option<jnana_db::DbError> {
    use jnana_db::Engine;
    let coded = (0..lines.len()).find_map(|i| {
        let text = lines[i..].join("\n");
        [Engine::Postgres, Engine::MySql, Engine::Oracle].into_iter().map(|engine| jnana_db::DbError::parse(engine, &text)).find(|e| e.code.is_some())
    });
    let labelled = |label: &str| lines.iter().find_map(|l| l.trim().strip_prefix(label)).map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let mut e = coded.unwrap_or_default();
    if e.detail.is_none() {
        e.detail = labelled("DETAIL:");
    }
    if e.hint.is_none() {
        e.hint = labelled("HINT:");
    }
    (e.code.is_some() || e.detail.is_some() || e.hint.is_some()).then_some(e)
}

/// The hint for an Oracle error that a `::` cast in `input` caused.
fn cast_hint(input: &str, lines: &[&str]) -> Option<&'static str> {
    let oracle_cast_error = lines.iter().any(|l| l.contains("ORA-00923") || l.contains("ORA-00911"));
    (oracle_cast_error && input.contains("::")).then_some("Oracle has no :: cast: use CAST(x AS type)")
}

/// The PostgreSQL driver's `POSITION: 15` line, which
/// [`jnana_db::error::without_position`] drops from what is shown.
fn is_position_line(text: &str) -> bool {
    jnana_db::error::without_position(text).trim().is_empty() && !text.trim().is_empty()
}

/// 1-based line and column of the 0-based character offset `at` in `stmt`.
pub(super) fn line_column(stmt: &str, at: usize) -> (usize, usize) {
    let before: String = stmt.chars().take(at).collect();
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, column)
}

/// Where an error points in the statement, from psql's lines: `LINE 2:
/// UPDATE t SET nme = 1` then a caret under the spot. 1-based line and
/// column (characters), or `None` when the error names no place.
pub(super) fn error_position(lines: &[&str]) -> Option<(usize, usize)> {
    let at = lines.iter().position(|l| l.trim_start().starts_with("LINE "))?;
    let text = lines[at].trim_start();
    let (head, _) = text.split_once(": ")?;
    let line: usize = head.strip_prefix("LINE ")?.trim().parse().ok()?;
    let prefix = head.chars().count() + 2;
    // The caret line: spaces up to the spot under the statement's text.
    let caret = lines.get(at + 1)?;
    let col = caret.chars().position(|c| c == '^')?;
    let indent = lines[at].chars().count() - text.chars().count();
    let column = col.checked_sub(indent + prefix)? + 1;
    // psql cuts long lines with "..." in front: the column is then of the
    // shown text, not the statement.
    Some((line, column))
}

/// `sqlstate`, `db_code`, `detail` and `db_hint` on a `db_error` answer,
/// each only when known; `code` stays "db_error" and `message` the one
/// line it was.
pub(super) fn add_error_parts(out: &mut Value, e: &jnana_db::DbError) {
    for (key, value) in [("sqlstate", &e.sqlstate), ("db_code", &e.code), ("detail", &e.detail), ("db_hint", &e.hint)] {
        if let Some(v) = value {
            out[key] = json!(v);
        }
    }
}

/// Who ran a block, in the agent's words: `user` (the user, never "you",
/// which an agent reads as itself), `agent`, `assisted` or `jnana`.
pub(super) fn run_by_word(by: jnana_terminal::RunBy) -> &'static str {
    match by {
        jnana_terminal::RunBy::You => "user",
        other => other.word(),
    }
}

/// `named_by` as every answer says it: `agent`, `jnana` or `user`.
pub(super) fn named_by_word(by: &jnana_terminal::NameBy) -> &'static str {
    match by {
        jnana_terminal::NameBy::Jnana => "jnana",
        jnana_terminal::NameBy::User => "user",
        jnana_terminal::NameBy::Agent(_) => "agent",
    }
}

pub(super) fn block_json(b: &Block) -> Value {
    // The terminal's text for an agent: long cells cut, the footer kept,
    // and a note on what was cut and how to get the rest.
    let out = b.agent_output(MAX_LINES);
    let out_ran_as = out.ran_as.clone();
    let error = matches!(b.mark, jnana_terminal::Mark::Error | jnana_terminal::Mark::Refused | jnana_terminal::Mark::Cancelled).then(|| {
        // The driver's "POSITION: n" line is not for reading: dropped.
        let lines: Vec<(bool, &str)> = b
            .lines
            .iter()
            .filter(|l| !is_position_line(&l.text))
            .map(|l| (matches!(l.kind, jnana_terminal::LineKind::Error | jnana_terminal::LineKind::Refused), l.text.as_str()))
            .collect();
        // 14d: the server's refusal is db_error, in its own words. A
        // cancelled block says so, with the server's words when it sent
        // some ("canceling statement due to user request").
        let (code, message) = match b.mark {
            jnana_terminal::Mark::Refused => ("refused", error_line(&lines)),
            jnana_terminal::Mark::Cancelled => ("cancelled", error_line(&lines).or_else(|| Some("Cancelled.".to_string()))),
            _ => ("db_error", error_line(&lines)),
        };
        let mut e = json!({ "code": code, "message": message });
        if b.mark == jnana_terminal::Mark::Error {
            let texts: Vec<&str> = lines.iter().map(|(_, t)| *t).collect();
            // The error the database sent, kept on the block, ahead of
            // what its lines say (psql's lines have no SQLSTATE).
            if let Some(parts) = b.db_error.clone().or_else(|| db_error_of(&texts)) {
                add_error_parts(&mut e, &parts);
            }
            // PostgreSQL's x::type on Oracle fails as a missing FROM or an
            // invalid character: say what to write instead.
            if let Some(hint) = cast_hint(&b.input, &texts) {
                e["hint"] = json!(hint);
            }
            // Where in the statement: the server's position on the failed
            // statement, else psql's LINE n: and caret.
            let from_server = b.db_error.as_ref().and_then(|e| e.position).zip(b.statements.last()).map(|(at, stmt)| line_column(stmt, at));
            if let Some((line, column)) = from_server.or_else(|| error_position(&texts)) {
                e["position"] = json!({ "line": line, "column": column });
            }
        }
        e
    });
    let mut out = json!({
        "block": b.id,
        // Phase 12: the query's name and who gave it (jnana, user, or an agent).
        "name": b.name(),
        // One word everywhere: agent, jnana or user (never the agent's
        // own name, which `by` and the session give).
        "named_by": b.name.as_ref().map(|n| named_by_word(&n.by)),
        // Jnana's automatic COMMIT runs in the agent's terminal but is
        // Jnana's (explore-pg trace: it said agent).
        "by": if b.sent_by().is_some() { "jnana" } else { run_by_word(b.by()) },
        "sent_by": b.sent_by(),
        // How its transaction ended, on every block of it (the write's
        // too): "Saved · committed 17:44 · by …"; null while open.
        "transaction_end": b.txn_line(),
        "input": b.input,
        "reason": b.agent.as_ref().map(|a| a.reason.clone()),
        "step": b.agent.as_ref().and_then(|a| a.step),
        "status": format!("{:?}", b.mark).to_lowercase(),
        "output": out.text,
        "truncated": out.truncated,
        "lines": out.lines,
        "output_note": out.note,
        "error": error,
        "highlight": b.highlight,
        "note": b.note,
        "statements": b.statements,
        // Run 8: elapsed_ms is the user's wait (Enter or send to the last
        // line); server_ms the server's own time; took says where the rest went.
        "elapsed_ms": b.elapsed.as_millis() as u64,
        "server_ms": b.server.map(|d| d.as_millis() as u64),
        "took": b.took,
        "rows_changed": b.rows_changed(),
    });
    // A dry run was rolled back: nothing changed. What it would change is
    // said as rows_would_change, never as rows_changed (live retest).
    if b.agent.as_ref().is_some_and(|a| a.dry_run) {
        out["rows_would_change"] = out["rows_changed"].clone();
        out["rows_changed"] = json!(0);
        // Not counted (TRUNCATE, DROP, other DDL): said why (explore-pg).
        if out["rows_would_change"].is_null() {
            out["rows_would_change_why"] = json!(not_counted_why(&b.statements));
        }
    }
    // Canvas agent-allow: run without asking by the user's Always allow,
    // never silent. (Jnana's safety questions never ask on an agent's
    // statement, 16 Dec: nothing to say about them.)
    if let Some(always) = b.agent.as_ref().and_then(|a| a.always_allowed.clone()) {
        out["always_allowed"] = json!({ "by": "always_allow", "write": always });
    }
    // The input ended without a terminator: its last statement didn't run.
    // The terminal's own text (the block doesn't say its engine: any of them).
    let unended = |t: &str| [Engine::Postgres, Engine::MySql, Engine::Oracle].into_iter().any(|e| t == jnana_terminal::no_terminator_text(e));
    if let Some(line) = b.lines.iter().find(|l| matches!(l.kind, jnana_terminal::LineKind::Error | jnana_terminal::LineKind::Refused) && unended(&l.text)) {
        out["status"] = json!("incomplete");
        out["error"] = json!({ "code": "incomplete", "message": line.text });
        out["next"] = json!(INCOMPLETE_NEXT);
    }
    // Live QA (13 Dec): a statement the user denied on its card is a block
    // of its own, never sent.
    if b.denied {
        out["status"] = json!("declined");
        out["error"] = json!({ "code": "declined", "message": "Not run: the user chose Deny on its card. Nothing was sent." });
    }
    // What db sent in place of a statement (Oracle's LIMIT as FETCH FIRST).
    if !out_ran_as.is_empty() {
        out["ran_as"] = json!(out_ran_as.iter().map(|r| json!({ "statement": r.statement, "sent": r.sent })).collect::<Vec<_>>());
    }
    // Canvas P12–P14, TX4: the user's one-write transaction reads as this
    // one block: its BEGIN and its end, joined, each with who and when.
    // Jnana's own ROLLBACK is in the input but not in `statements` (the
    // user didn't send it).
    if !b.joined.is_empty() {
        out["joined"] = json!(b.joined.iter().map(|j| json!({ "sql": j.sql, "note": j.note, "by": j.by.word() })).collect::<Vec<_>>());
    }
    // The blocks folded into this one (its BEGIN's, its end's numbers): a
    // run that ended it answers with this block, not one of its own.
    if !b.folded.is_empty() {
        out["folded_blocks"] = json!(b.folded);
    }
    out
}

/// What an agent does with an input that wasn't ended.
const INCOMPLETE_NEXT: &str = "add ; (or a / line after a PL/SQL block)";

pub(super) fn read(tab: &Entity<TerminalTab>, since: Option<u64>, cx: &App) -> Value {
    let t = tab.read(cx);
    json!({
        "terminal": t.title().to_string(),
        "id": tab.entity_id().as_u64(),
        "connected": linked(t),
        "running": t.is_running(),
        "prompt": prompt_shown(linked(t), t.native_prompt(cx)),
        // A block the run's end folded into (canvas P14) comes too.
        "blocks": t.blocks().iter().filter(|b| since.is_none_or(|s| b.since(s))).map(|b| tab_block_json(tab.entity_id(), b, cx)).collect::<Vec<_>>(),
    })
}

/// A call's own answer (run): as [`read`], but only the blocks of that
/// call (QA Run 11b A): never a block the user typed meanwhile (c180's
/// `lksdf;` became blocks[0] and not_done[0]); with `step`, only that
/// step's blocks and Jnana's own.
pub(super) fn read_call(tab: &Entity<TerminalTab>, since: u64, step: Option<u32>, cx: &App) -> Value {
    let t = tab.read(cx);
    json!({
        "terminal": t.title().to_string(),
        "id": tab.entity_id().as_u64(),
        "connected": linked(t),
        "running": t.is_running(),
        "prompt": prompt_shown(linked(t), t.native_prompt(cx)),
        "blocks": t.call_blocks_since(since, step).into_iter().map(|b| tab_block_json(tab.entity_id(), b, cx)).collect::<Vec<_>>(),
    })
}

/// The latest runs History recorded on connections the agent may see
/// (any author: the user's runs too), newest first.
fn recent_runs(args: &Value, cx: &mut AsyncApp) -> Res {
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(20).min(200) as usize;
    let connection = str_arg(args, "connection").map(str::to_string);
    cx.update(|cx| {
        let shown = visible(cx);
        let only = match &connection {
            Some(arg) => Some(resolve_connection(arg, cx)?.0.id),
            None => None,
        };
        let Some(history) = StatementLog::global(cx).read(cx).history() else {
            return Ok(json!({ "runs": [], "note": "Jnana's run history isn't available (it couldn't be opened), so no runs can be listed" }));
        };
        let runs: Vec<Value> = history
            .recent(only, limit * 4)
            .into_iter()
            .filter_map(|e| {
                let (p, _) = shown.iter().find(|(p, _)| p.id == e.connection)?;
                Some(json!({
                    "at": e.at.to_rfc3339(),
                    "connection": p.name,
                    "sql": e.sql,
                    "ok": e.ok,
                    "summary": e.summary,
                    "elapsed_ms": e.elapsed.as_millis() as u64,
                }))
            })
            .take(limit)
            .collect();
        Ok(json!({ "runs": runs }))
    })
}

/// The tools with their input schemas.
pub fn tool_list() -> Vec<Value> {
    let terminal = json!({
        "type": ["integer", "string"],
        "description": "One of your terminals: the handle (t1), id or title open_terminal returned. Default: the latest you opened.",
    });
    vec![
        json!({
            "name": "list_connections",
            "description": "The saved connections you may use, with their engine, database, environment, your access there (the same on every connection, Production too: ask_writes, each write waits for the user's OK unless always_allow lists writes; read_only where the user marked the connection read only, and writes are refused there), always_allow (what runs without asking for you there) and whether they are connected. duplicate_name: true (another has the same name) or name_empty: true (no name; it reads user@host/db): pass the id as connection, since a name two connections share is refused.",
            "inputSchema": { "type": "object", "properties": {} },
        }),
        json!({
            "name": "open_terminal",
            "description": "Opens a terminal tab for you on a connection, in the user's Jnana window where they can watch it and type too, on any connection (nothing more to ask once the user allowed you). It speaks the engine's own client (psql, mysql, SQL*Plus). On a read_only connection your runs are read-only (the user's are not). Returns its id and title, and your session token: keep it, so resume can take your tabs back after a new connection. It gives back your terminal on that connection when you have one (reused: true), or takes over one an earlier session of yours left there (adopted: true, with its last blocks). new: true opens another, for parallel work only (at most 2 per connection by default). Another agent working on the connection: connection_busy.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "connection": { "type": "string", "description": "The connection's name or id from list_connections." },
                    "reason": { "type": "string", "description": "Why you want to work there, in one sentence the user reads in Activity." },
                    "new": { "type": "boolean", "description": "Open another terminal even though you have one there, to run something in parallel. Past the cap: too_many_terminals." },
                    "focus": { "type": "boolean", "description": "Bring the terminal to the front of the user's window (default false: it opens behind, and the user's front connection and tab stay as they are)." },
                    "autocommit": { "type": "boolean", "description": "Your own Autocommit mode in this terminal (default: the connection's setting; the answer says autocommit). true: each write of yours is committed as it runs; false: your writes stay in your own transaction until you send COMMIT or ROLLBACK. See set_autocommit." },
                    "wait_ms": { "type": "integer", "description": "How long to wait for the connection to open, including the user's answer to the system keychain prompt (default 55000: the connection's 30 s sign-in, then the terminal's 25 s for its own session; past it the answer says waiting_for: keychain)." },
                },
                "required": ["connection"],
            },
        }),
        json!({
            "name": "run",
            "description": "Runs input in a terminal, your own (open_terminal first; the default) or one of the user's (pass terminal; see list_tabs), under the same rules in both, as typed at its prompt: SQL statements or the client's commands. name: one per SQL statement (commands such as \\d or SET take none); History keeps it with the run. Leave it out (or give fewer) and Jnana names the rest: each block says named_by agent or jnana. Waits until it ends and returns the blocks it made with their output; when a statement failed, the top says so too: status failed (every statement failed) or completed_with_errors (some did), failed (how many) and message (\"1 of 1 statement failed: …\"), each block keeping its own error (a long result keeps its footer, values over 500 characters are cut; truncated and output_note say what was cut and how to get the rest, e.g. with LIMIT/OFFSET). While the connection waits for the user to answer the system keychain prompt, it answers code connecting with retry_after_ms: call again then. reason is required: one sentence on why, shown to the user above the input and in Activity. Writes on a read-only connection are refused. Elsewhere, Production too, a write waits for the user's Allow on one write card (up to 10 minutes; Jnana doesn't dry-run it for you: call dry_run first when the user should see what it would change): status \"approved\" (it ran), \"declined\" or \"no_answer\" (nothing ran). The card's Always allow lets your later writes there run without asking (by: always_allow). The card carries an Autocommit tick that starts at your mode: what it shows when the user allows decides whether that write commits at once (card_autocommit in the answer says which applied). A write the user allows (Allow or Always allow) carries permission to commit it: your COMMIT or ROLLBACK of your own writes never asks, and a statement that commits by itself is covered by its write's Allow. You commit the way the user does, by your own Autocommit mode in the terminal (open_terminal's autocommit, set_autocommit; it starts as the connection's setting, and every answer says autocommit): on, Jnana commits each write of yours as it runs (a write that fails is rolled back); off, the write leaves your own transaction open and you end it with COMMIT or ROLLBACK. You never get a Commit bar. While the user's own transaction is open in the terminal, your write waits on its card until the user commits or rolls back, then allows it; your reads still run. PL/SQL blocks, DO blocks and procedure calls are writes too: the same card, and Always allow writes covers them. If you open a transaction yourself (BEGIN), it is yours to end with COMMIT or ROLLBACK. async: true returns a request at once while it waits for the user's OK; collect it with wait.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sql": { "type": "string", "description": "What to run, with its terminator (; or / on Oracle)." },
                    "name": super::names::schema(),
                    "reason": { "type": "string", "description": "Why you run it, in one sentence the user will read." },
                    "terminal": terminal,
                    "wait_ms": { "type": "integer", "description": "How long to wait for it (default 120000)." },
                    "preview_ms": { "type": "integer", "description": "How long your input shows on your line before it runs (default 150, at most 3000)." },
                    "async": super::requests::async_schema(),
                    "from_history": { "type": "integer", "description": "The index of a history_search hit you recalled: your line shows it came from history." },
                },
                "required": ["sql", "reason"],
            },
        }),
        json!({
            "name": "read_terminal",
            "description": "Reads one of your terminals, or one of the user's own (pass terminal; see list_tabs): its blocks (after since_block when given) with input, the query's name and who named it (named_by: jnana, user, or an agent), reason, status and output (cut like run's: truncated and output_note say what was cut and how to get the rest), and whether it is running.",
            "inputSchema": {
                "type": "object",
                "properties": { "terminal": terminal, "since_block": { "type": "integer" } },
            },
        }),
        json!({
            "name": "stop",
            "description": "Cancels what your terminal is running. Answers stopped, and for the run: its block, status, elapsed_ms (how long the run took, from send to its last line) and server_ms (the server's own time, when it said) (a cancelled block's error has cancelled_by).",
            "inputSchema": { "type": "object", "properties": { "terminal": terminal } },
        }),
        json!({
            "name": "recent_runs",
            "description": "The latest runs Jnana recorded (the user's and yours) on connections you may use, newest first: when, connection, SQL, outcome (ok, summary, elapsed_ms). Run records only: no result rows.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "connection": { "type": "string", "description": "Only this connection's runs (name or id)." },
                    "limit": { "type": "integer", "description": "Default 20, at most 200." },
                },
            },
        }),
    ]
    .into_iter()
    .chain(super::identity::tool_list())
    .chain(super::collab_tools::tool_list())
    .chain(super::object_tools::tool_list())
    .chain(super::file_tools::tool_list())
    .chain(super::result_tools::tool_list())
    .chain(super::table_tools::tool_list())
    .chain(super::wait_tools::tool_list())
    .chain(super::check_tools::tool_list())
    .chain(super::catalog_tools::tool_list())
    .chain(super::reconnect::tool_list())
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA Run 11 (a4): a failed statement is said at the top of run's
    /// answer, never only in its block.
    #[test]
    fn a_failed_statement_is_said_at_the_top() {
        let err = json!({ "code": "db_error", "message": "ERROR:  column \"status\" does not exist" });
        let mut one = json!({ "blocks": [{ "status": "error", "statements": ["select status from t"], "error": err }] });
        say_failures(&mut one);
        assert_eq!((one["status"].as_str(), one["failed"].as_u64()), (Some("failed"), Some(1)));
        assert_eq!(one["message"], "1 of 1 statement failed: ERROR:  column \"status\" does not exist");
        let mut some = json!({ "status": "done", "blocks": [{ "status": "ok", "statements": ["select 1"] }, { "status": "error", "statements": ["select x"], "error": err }] });
        say_failures(&mut some);
        assert_eq!(some["status"], "completed_with_errors");
        assert!(some["message"].as_str().unwrap().starts_with("1 of 2 statements failed"));
        // A status that already says what happened stays.
        let mut asked = json!({ "status": "declined", "blocks": [{ "status": "error", "error": err }] });
        say_failures(&mut asked);
        assert_eq!(asked["status"], "declined");
        // ask_to_run: the user ran it and it failed.
        let mut ran = json!({ "status": "ran", "block": { "status": "error", "statements": ["select x"], "error": err } });
        say_failures(&mut ran);
        assert_eq!((ran["status"].as_str(), ran["failed"].as_u64()), (Some("failed"), Some(1)));
        let mut fine = json!({ "blocks": [{ "status": "ok" }] });
        say_failures(&mut fine);
        assert!(fine.get("status").is_none() && fine.get("failed").is_none());
    }

    /// QA D-A: a refusal for a merged-away id carries the note too, keeps
    /// its own extra fields, and names the kept connection.
    #[test]
    fn a_refusal_for_a_merged_away_id_says_where_it_went() {
        let (was, now) = (Uuid::new_v4(), Uuid::new_v4());
        let busy = err(Code::ConnectionBusy, "Codex is working there.").with(json!({ "next": "wait" }));
        let e = mark_merged(Err(busy), was, now, "Ledger").expect_err("still a refusal");
        let v = e.to_json();
        assert_eq!(v["connection_merged"]["now"], json!(now.to_string()), "{v}");
        assert_eq!(v["next"], json!("wait"), "its own fields stay");
        assert!(e.message.contains("Ledger"), "{}", e.message);
        let ok = mark_merged(Ok(json!({ "rows": 1 })), was, now, "Ledger").expect("an answer");
        assert_eq!(ok["connection_merged"]["was"], json!(was.to_string()));
    }

    /// QA D-I: a terminal that isn't connected shows no connected prompt.
    #[test]
    fn a_failed_terminal_answers_with_the_not_connected_prompt() {
        assert_eq!(prompt_shown(false, "shop=>".into()), "(not connected)");
        assert_eq!(prompt_shown(true, "shop=>".into()), "shop=>");
    }

    /// QA D-E: a new terminal's reopen line doesn't speak of an earlier
    /// session; a reused or adopted one's does.
    #[test]
    fn the_reopen_line_follows_how_the_terminal_came() {
        assert!(!reopens_message(false, false).contains("earlier"));
        assert!(reopens_message(true, false).contains("earlier agent session"));
        let mut out = json!({ "reopens_on_first_run": true, "message": reopens_message(false, false) });
        mark_taken(&mut out, false, true);
        assert_eq!(out["adopted"], json!(true));
        assert_eq!(out["message"], json!(reopens_message(false, true)));
    }

    /// Phase 15c: the note an answer for a merged-away id carries; no error
    /// shape, no hint to retry.
    #[test]
    fn a_merged_away_id_is_told_where_it_went() {
        let (was, now) = (Uuid::new_v4(), Uuid::new_v4());
        let v = connection_merged_json(was, now, "Ledger");
        assert_eq!(v["was"], json!(was.to_string()));
        assert_eq!(v["now"], json!(now.to_string()));
        assert!(v["note"].as_str().is_some_and(|n| n.contains("merged into Ledger")));
        assert!(v.get("hint").is_none() && v.get("error").is_none());
    }

    /// 16 Dec (the user): the agent never asks to commit. Its COMMIT after
    /// a write the user allowed runs (no card, no wait), Confirm commits or
    /// not; only one that would end the user's own transaction waits. A
    /// DDL write's Allow covers its implicit commit: the card asks no
    /// question of its own for it.
    #[test]
    fn an_agent_never_asks_to_commit() {
        assert!(!holds_agents_commit(false, false), "its write's transaction: the COMMIT runs");
        assert!(!holds_agents_commit(true, true), "its own BEGIN: the COMMIT runs");
        assert!(holds_agents_commit(true, false), "the user's open transaction: never committed behind their back");
    }

    /// Live bug: an agent's `UPDATE …; COMMIT;` committed with Confirm
    /// commits on. The COMMIT at the end is held (not run, waits for the
    /// user); one in the middle refuses the run; none: nothing held.
    #[test]
    fn confirm_commits_holds_the_agent_s_commit() {
        let pg = Engine::Postgres;
        assert_eq!(
            hold_commit("update t set a = 1 where id = 4;\ncommit;", pg),
            HeldCommit::AtEnd { rest: "update t set a = 1 where id = 4;".into(), commit: "commit".into() }
        );
        assert_eq!(hold_commit("COMMIT", pg), HeldCommit::AtEnd { rest: String::new(), commit: "COMMIT".into() });
        assert_eq!(hold_commit("update t set a = 1 where id = 4; end;", pg), HeldCommit::AtEnd { rest: "update t set a = 1 where id = 4;".into(), commit: "end".into() });
        assert_eq!(hold_commit("update t set a = 1 where id = 4; commit; select 1;", pg), HeldCommit::InMiddle("commit".into()));
        assert_eq!(hold_commit("update t set a = 1 where id = 4; rollback;", pg), HeldCommit::None);
        let held = held_commit_answer("commit", Some(json!({ "open": true, "writes": 1 })));
        assert_eq!(held["commit"]["status"], "waits_for_user");
        assert_eq!(held["not_run"], json!(["commit"]), "what didn't run is listed as not run");
        let e = commit_in_middle("commit", "Claude Code");
        assert!(e.message.contains("Nothing ran"), "{}", e.message);
    }

    /// QA P20-7: Jnana's Autocommit had already committed the agent's
    /// write; its `commit;` then heard "the transaction waits for the
    /// user's Commit … call wait_transaction" with no transaction open.
    /// Now: nothing to commit, said so, and nothing to wait for.
    #[test]
    fn a_commit_with_no_transaction_open_says_nothing_to_commit() {
        for txn in [None, Some(json!({ "open": false }))] {
            let held = held_commit_answer("commit", txn.clone());
            assert_eq!(held["commit"]["status"], "nothing_to_commit", "{txn:?}");
            assert_eq!(held["transaction"]["open"], json!(false));
            assert!(held["commit"].get("next").is_none(), "never sent to wait on nothing");
            let said = held["commit"]["message"].as_str().unwrap_or_default();
            assert!(said.contains("No transaction is open") && !said.contains("wait_transaction") && !said.contains("waits for the user"), "{said}");
            assert_eq!(held["not_run"], json!(["commit"]), "it wasn't sent: listed as not run");
            let only = commit_only_answer(held, Vec::new());
            assert_eq!(only["status"], "not_run");
            assert!(only.get("next").is_none(), "{only}");
            assert!(only["message"].as_str().unwrap_or_default().contains("nothing to commit"));
        }
    }

    /// Live QA C8: the agent's `commit;` on its own, held by Confirm
    /// commits, answered with no `blocks` and no status, and codemode
    /// counted it done. Now it says not_run (never done) with blocks; one
    /// that ran carries its block and no not-done status.
    #[test]
    fn a_commit_only_run_answers_like_every_run() {
        let held = commit_only_answer(held_commit_answer("commit", Some(json!({ "open": true, "writes": 1 }))), Vec::new());
        assert_eq!(held["status"], "not_run");
        assert_eq!(held["blocks"], json!([]), "blocks is always there");
        assert_eq!(held["not_run"], json!(["commit"]));
        assert_eq!(held["next"], "wait_transaction");
        assert!(held["message"].as_str().is_some_and(|m| m.contains("wasn't run")));
        let ran = json!({ "commit": { "status": "committed", "message": "Your commit ran" }, "transaction": { "open": false } });
        let ran = commit_only_answer(ran, vec![json!({ "block": 9, "status": "done", "error": null })]);
        assert!(ran.get("status").is_none() && ran.get("not_run").is_none());
        assert_eq!(ran["blocks"][0]["block"], 9);
        let open = commit_only_answer(json!({ "commit": { "status": "failed", "message": "still open" } }), vec![json!({ "block": 10, "status": "done" })]);
        assert_eq!(open["status"], "failed");
    }

    /// 14k: reuse first, adopt before adding, more only on purpose.
    #[test]
    fn open_terminal_reuses_adopts_and_caps() {
        assert_eq!(pick_terminal(false, 1, 2, true), Pick::Reuse, "its own terminal there comes back");
        assert_eq!(pick_terminal(false, 2, 2, false), Pick::Reuse);
        assert_eq!(pick_terminal(false, 0, 2, true), Pick::Adopt, "one an earlier session left");
        assert_eq!(pick_terminal(false, 0, 2, false), Pick::Open);
        assert_eq!(pick_terminal(true, 1, 2, true), Pick::Open, "new: true opens a second one");
        assert_eq!(pick_terminal(true, 2, 2, false), Pick::TooMany, "past the cap");
        assert_eq!(pick_terminal(true, 0, 1, false), Pick::Open);
    }

    #[test]
    fn only_a_left_terminal_of_the_same_client_is_adopted() {
        assert!(may_adopt(true, false, Left::Gone), "its session expired");
        assert!(may_adopt(true, false, Left::Resumable), "its session waits to be resumed");
        assert!(!may_adopt(true, false, Left::Held), "never one a connected agent has");
        assert!(!may_adopt(false, false, Left::Gone), "another client's");
        assert!(!may_adopt(true, true, Left::Gone), "running something");
    }

    #[test]
    fn too_many_terminals_says_which_to_reuse() {
        let e = too_many_terminals("Local Postgres", 2, &["t1".into(), "t2".into()]);
        assert_eq!(e.code, Code::TooManyTerminals);
        assert_eq!(e.hint.as_deref(), Some("reuse t1 or t2, or close_terminal one"));
        assert_eq!(too_many_terminals("x", 3, &["a".into(), "b".into(), "c".into()]).hint.as_deref(), Some("reuse a, b or c, or close_terminal one"));
    }

    /// 14g: a name two connections share is refused, listing the ids.
    #[test]
    fn an_ambiguous_connection_name_is_refused() {
        let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let shown = vec![(a, "shop".to_string()), (b, "Shop".to_string()), (c, "jnana@localhost/shop".to_string())];
        let e = pick_connection("shop", &shown).unwrap_err();
        assert_eq!(e.code, Code::BadArgs);
        let hint = e.hint.unwrap();
        assert!(hint.contains(&a.to_string()) && hint.contains(&b.to_string()), "{hint}");
        assert_eq!(pick_connection(&a.to_string(), &shown).unwrap(), a, "the id always works");
        assert_eq!(pick_connection("jnana@localhost/shop", &shown).unwrap(), c, "an unnamed one by its user@host/db");
        assert_eq!(pick_connection("nope", &shown).unwrap_err().code, Code::NoAccess);
    }

    #[test]
    fn an_unnamed_connection_reads_user_at_host_db() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.user = "jnana".into();
        p.database = "shop".into();
        assert_eq!(agent_name(&p), "jnana@localhost/shop");
        p.database = String::new();
        assert_eq!(agent_name(&p), "jnana@localhost");
        p.name = "Local".into();
        assert_eq!(agent_name(&p), "Local");
    }

    /// Live QA (13 Dec, option 3): the user's own transaction is told as
    /// theirs, never as the agent's write to wait on or COMMIT.
    #[test]
    fn the_users_transaction_is_told_as_theirs() {
        for confirms in [true, false] {
            let t = users_transaction(open_transaction(1, false, 1, confirms));
            assert_eq!(t["opened_by"], json!("user"));
            assert_eq!(t["waits_for_user"], json!(true));
            assert_eq!(t["next"], json!("wait_transaction"));
            let message = t["message"].as_str().unwrap();
            assert!(message.starts_with("The user has a transaction of their own open in this terminal (1 write, not committed yet)"), "{message}");
            assert!(message.contains("don't send COMMIT or ROLLBACK") && message.contains("waits for their Commit or Roll back"), "{message}");
        }
        // Aborted: still the user's to roll back, not the agent's.
        let aborted = users_transaction(aborted_transaction(open_transaction(1, false, 1, true)));
        assert_eq!(aborted["next"], json!("wait_transaction"));
        assert_eq!(aborted["aborted"], json!(true));
        let message = aborted["message"].as_str().unwrap();
        assert!(message.contains("don't send ROLLBACK yourself"), "{message}");
    }

    /// The user's decision (13 Dec, C8): a transaction the agent began
    /// itself is its own to end, Confirm commits on or off; its COMMIT is
    /// never held for the user.
    #[test]
    fn the_agents_own_transaction_is_told_as_its_own() {
        for confirms in [true, false] {
            let t = agents_own_transaction(open_transaction(1, false, 1, confirms));
            assert_eq!((t["opened_by"].as_str(), t["waits_for_user"].as_bool(), t["next"].as_str()), (Some("agent"), Some(false), Some("COMMIT")));
            let message = t["message"].as_str().unwrap();
            assert!(message.contains("yours to end") && message.contains("send COMMIT"), "{message}");
            assert!(!message.contains("Confirm commits is on") && !message.contains("don't send COMMIT"), "{message}");
        }
        let aborted = agents_own_transaction(aborted_transaction(open_transaction(1, false, 1, true)));
        assert_eq!(aborted["next"], json!("ROLLBACK"));
        assert_eq!(agents_own_transaction(json!({ "open": false })), json!({ "open": false }));
        let pg = Engine::Postgres;
        assert!(agents_own_commit(true, true, "commit;", pg), "its own open transaction");
        assert!(agents_own_commit(false, false, "begin; update t set a = 1 where id = 1; commit;", pg), "begun by the same input");
        assert!(!agents_own_commit(false, true, "begin; update t set a = 1 where id = 1; commit;", pg), "someone else's is open");
        assert!(!agents_own_commit(false, false, "update t set a = 1 where id = 1; commit;", pg), "no BEGIN: held under Confirm commits");
    }

    #[test]
    fn an_open_transaction_says_who_ends_it() {
        let waits = open_transaction(1, false, 5, true);
        assert_eq!(waits["open"], json!(true));
        assert_eq!(waits["waits_for_user"], json!(true));
        let message = waits["message"].as_str().unwrap();
        assert!(message.starts_with("1 write is not committed yet (5 rows changed)"), "{message}");
        assert!(message.contains("Commit bar") && message.contains("don't send COMMIT yourself"), "{message}");
        assert_eq!(waits["next"], json!("wait_transaction"), "14a");
        assert!(message.contains("Call wait_transaction") && !message.contains("ask_user"), "{message}");

        let own = open_transaction(2, false, 1, false);
        assert_eq!(own["waits_for_user"], json!(false));
        assert_eq!(own["writes"], json!(2));
        assert!(own.get("next").is_none(), "the agent ends it itself");
        assert!(own.get("uncounted").is_none(), "only when uncounted");
        let message = own["message"].as_str().unwrap();
        assert!(message.starts_with("2 writes are not committed yet (1 row changed)"), "{message}");
        assert!(message.contains("Send COMMIT"), "{message}");
    }

    #[test]
    fn a_waiting_question_refuses_in_the_terminals_words() {
        let q = run_blocked(Some("Jnana's question on an earlier statement waits for the user (Run anyway, or Esc)"), "fallback");
        assert_eq!(q.code, super::super::errors::Code::Busy);
        assert!(q.message.starts_with("Jnana's question on an earlier statement waits") && q.message.ends_with("once the user has answered"), "{}", q.message);
        for why in [Some("a statement is running in this terminal"), Some("the terminal waits for Connect"), None] {
            assert_eq!(run_blocked(why, "fallback").message, "fallback", "{why:?}");
        }
    }

    #[test]
    fn the_servers_position_comes_first_and_its_line_is_never_shown() {
        assert_eq!(line_column("UPDATE t SET nme = 1", 13), (1, 14));
        assert_eq!(line_column("SELECT 1;\nSELECT * FORM t", 19), (2, 10));
        assert!(is_position_line("POSITION: 15"));
        assert!(!is_position_line("ERROR:  syntax error"));
        let mut b = Block::new(1, "shop=>".into(), "SELECT * FORM t".into());
        b.mark = jnana_terminal::Mark::Error;
        b.statements.push("SELECT * FORM t".into());
        b.lines.push(jnana_terminal::Line::new(jnana_terminal::LineKind::Error, "ERROR:  syntax error at or near \"FORM\""));
        b.lines.push(jnana_terminal::Line::new(jnana_terminal::LineKind::Error, "POSITION: 10"));
        b.db_error = Some(jnana_db::DbError { message: "syntax error at or near \"FORM\"".into(), sqlstate: Some("42601".into()), code: Some("42601".into()), position: Some(9), ..Default::default() });
        let e = &block_json(&b)["error"];
        assert_eq!(e["position"], json!({ "line": 1, "column": 10 }));
        assert!(!e["message"].as_str().unwrap().contains("POSITION"));
    }

    #[test]
    fn an_error_says_where_it_points() {
        let lines = ["ERROR:  column \"nme\" does not exist", "LINE 1: UPDATE t SET nme = 1", "                     ^"];
        assert_eq!(error_position(&lines), Some((1, 14)));
        let two = ["ERROR:  syntax error at or near \"FORM\"", "LINE 2: SELECT * FORM t", "                 ^"];
        assert_eq!(error_position(&two), Some((2, 10)));
        assert_eq!(error_position(&["ERROR:  division by zero"]), None);
    }

    #[test]
    fn a_db_error_carries_its_parts() {
        // psql's lines: no code in the text, the DETAIL is still read.
        let pg = ["ERROR:  duplicate key value violates unique constraint \"t_pkey\"", "DETAIL:  Key (id)=(1) already exists."];
        let e = db_error_of(&pg).expect("a detail");
        assert_eq!((e.detail.as_deref(), e.sqlstate.as_deref()), (Some("Key (id)=(1) already exists."), None));
        let mut out = json!({ "code": "db_error", "message": "x" });
        add_error_parts(&mut out, &e);
        assert_eq!(out, json!({ "code": "db_error", "message": "x", "detail": "Key (id)=(1) already exists." }));
        // MySQL and Oracle say their codes.
        let my = db_error_of(&["ERROR 1146 (42S02): Table 'shop.x' doesn't exist"]).unwrap();
        assert_eq!((my.code.as_deref(), my.sqlstate.as_deref()), (Some("1146"), Some("42S02")));
        let ora = db_error_of(&["ERROR at line 1:", "ORA-00942: table or view does not exist"]).unwrap();
        assert_eq!(ora.code.as_deref(), Some("ORA-00942"));
        // A driver's own text (PostgreSQL with its SQLSTATE) and a HINT.
        let coded = db_error_of(&["ERROR 42703: column \"nope\" does not exist", "HINT: Perhaps you meant \"note\"."]).unwrap();
        let mut out = json!({ "code": "db_error" });
        add_error_parts(&mut out, &coded);
        assert_eq!((out["sqlstate"].as_str(), out["db_code"].as_str(), out["db_hint"].as_str()), (Some("42703"), Some("42703"), Some("Perhaps you meant \"note\".")));
        assert_eq!(out["code"], "db_error", "the agent's code stays");
        // Jnana's own errors have no parts.
        assert!(db_error_of(&["The session was lost."]).is_none());

        // A PostgreSQL block keeps the error the database sent: its
        // SQLSTATE comes through although psql's lines don't show it.
        let mut b = Block::new(1, "shop=>".into(), "insert into t values (1)".into());
        b.mark = jnana_terminal::Mark::Error;
        for text in pg {
            b.lines.push(jnana_terminal::Line::new(jnana_terminal::LineKind::Error, text));
        }
        b.db_error = Some(jnana_db::DbError::parse(jnana_db::Engine::Postgres, "ERROR 23505: duplicate key value violates unique constraint \"t_pkey\"\nDETAIL: Key (id)=(1) already exists."));
        let e = &block_json(&b)["error"];
        assert_eq!(e["code"], "db_error");
        assert_eq!((e["sqlstate"].as_str(), e["db_code"].as_str()), (Some("23505"), Some("23505")));
        assert_eq!(e["detail"], "Key (id)=(1) already exists.");
        assert!(e["message"].as_str().unwrap().contains("duplicate key"), "the message stays the line it was");
        // Without a kept error, the lines still give the DETAIL.
        b.db_error = None;
        let e = &block_json(&b)["error"];
        assert_eq!((e["sqlstate"].clone(), e["detail"].as_str()), (Value::Null, Some("Key (id)=(1) already exists.")));
    }

    #[test]
    fn an_aborted_transaction_says_only_rollback_works() {
        for confirms in [true, false] {
            let t = aborted_transaction(open_transaction(1, false, 1, confirms));
            assert_eq!((t["open"].clone(), t["aborted"].clone()), (json!(true), json!(true)));
            let message = t["message"].as_str().unwrap();
            assert!(message.starts_with("The transaction is aborted by an error: only ROLLBACK works; COMMIT would roll it back."), "{message}");
            assert!(message.contains("ROLLBACK it yourself"), "the agent ends it, never waits: {message}");
            assert!(!message.contains("commits or rolls back"), "{message}");
            assert_eq!((t["writes"].clone(), t["writes_lost"].clone()), (json!(1), json!(true)), "the counts stay, marked lost");
            assert_eq!(t["next"], "ROLLBACK", "not wait_transaction");
            assert_eq!(t["waits_for_user"], false, "nothing for the user to save");
        }
        // A failed SELECT aborted it with nothing written: nothing lost.
        let empty = aborted_transaction(open_transaction(0, false, 0, true));
        assert_eq!((empty["aborted"].clone(), empty["writes_lost"].clone()), (json!(true), json!(false)));
        assert_eq!(super::super::wait_tools::still_open_aborted(Some(0), 0)["writes_lost"], false);
        assert_eq!(super::super::wait_tools::still_open_aborted(None, 0)["writes_lost"], true, "uncounted writes");
        assert!(open_transaction(1, false, 1, true).get("aborted").is_none(), "only when aborted");
    }

    /// BEGIN; SELECT …: nothing to commit, so the agent ends it itself,
    /// with Confirm commits on too.
    #[test]
    fn a_transaction_with_no_writes_needs_no_user() {
        for confirms in [true, false] {
            let t = open_transaction(0, false, 0, confirms);
            assert_eq!(t["open"], json!(true));
            assert_eq!(t["waits_for_user"], json!(false), "{confirms}");
            assert_eq!(t["next"], json!("ROLLBACK"));
            let message = t["message"].as_str().unwrap();
            assert!(message.contains("holds no changes") && message.contains("COMMIT or ROLLBACK are both safe"), "{message}");
            assert!(!message.contains("not committed yet") && !message.contains("wait_transaction"), "{message}");
        }
    }

    #[test]
    fn an_uncounted_transaction_has_no_write_count() {
        for confirms in [true, false] {
            let t = open_transaction(0, true, 0, confirms);
            assert_eq!(t["open"], json!(true));
            assert_eq!(t["writes"], Value::Null, "not \"0 writes\"");
            assert_eq!(t["uncounted"], json!(true));
            assert_eq!(t["waits_for_user"], json!(confirms), "unchanged");
            let message = t["message"].as_str().unwrap();
            assert!(message.contains("writes not counted") && !message.contains("0 writes"), "{message}");
        }
    }

    #[test]
    fn run_s_argument_checks_answer_bad_args() {
        let no_sql = sql_and_reason(&json!({ "reason": "Look" })).unwrap_err();
        assert_eq!((no_sql.code, no_sql.hint.as_deref()), (Code::BadArgs, Some("argument: sql")));
        let no_reason = sql_and_reason(&json!({ "sql": "select 1" })).unwrap_err();
        assert_eq!((no_reason.code, no_reason.hint.as_deref()), (Code::BadArgs, Some("argument: reason")));
        assert!(no_reason.message.starts_with("\"reason\" is required"));
        let (sql, reason) = sql_and_reason(&json!({ "sql": "select 1", "reason": "r".repeat(400) })).unwrap();
        assert_eq!((sql.as_str(), reason.chars().count()), ("select 1", 300));

        let bad = terminal_key(&json!(["t1"])).unwrap_err();
        assert_eq!((bad.code, bad.hint.as_deref()), (Code::BadArgs, Some("argument: terminal")));
        assert_eq!(terminal_key(&json!(" Terminal 2 ")).unwrap(), "Terminal 2");
        assert_eq!(terminal_key(&json!(7)).unwrap(), "7");
    }

    #[test]
    fn every_tool_has_a_schema_and_run_needs_a_reason() {
        let list = tool_list();
        let names: Vec<&str> = list.iter().map(|t| t["name"].as_str().unwrap()).collect();
        let all: Vec<&str> =
            TOOLS.iter().chain(super::super::identity::TOOLS.iter()).chain(super::super::collab_tools::TOOLS.iter()).chain(super::super::object_tools::TOOLS.iter()).chain(super::super::file_tools::TOOLS.iter()).chain(super::super::result_tools::TOOLS.iter()).chain(super::super::table_tools::TOOLS.iter()).chain(super::super::wait_tools::TOOLS.iter()).chain(super::super::check_tools::TOOLS.iter()).chain(super::super::catalog_tools::TOOLS.iter()).chain(super::super::reconnect::TOOLS.iter()).copied().collect();
        assert_eq!(names, all);
        // Canvas terminal-offline: reconnect always says why.
        let reconnect = list.iter().find(|t| t["name"] == "reconnect").unwrap();
        assert_eq!(reconnect["inputSchema"]["required"], json!(["why"]));
        let run = list.iter().find(|t| t["name"] == "run").unwrap();
        assert_eq!(run["inputSchema"]["required"], json!(["sql", "reason"]));
        // 14c: every tool that takes SQL takes a name, but none requires it.
        for tool in ["run", "ask_to_run", "explain", "dry_run", "run_file"] {
            let t = list.iter().find(|t| t["name"] == tool).unwrap();
            assert!(t["inputSchema"]["properties"].get("name").is_some(), "{tool}");
            // explain takes sql or file, so it requires nothing.
            assert!(!t["inputSchema"]["required"].as_array().is_some_and(|r| r.contains(&json!("name"))), "{tool}");
        }
        for tool in ["batch", "open_file", "edit_file"] {
            let t = list.iter().find(|t| t["name"] == tool).unwrap();
            assert!(t["description"].as_str().unwrap().contains("name"), "{tool}");
        }
        for forbidden in ["click", "type_text", "press", "preferences_set", "add_connection", "screenshot"] {
            assert!(!all.contains(&forbidden), "{forbidden}");
        }
    }

    /// Acceptance 7: a failed block reports the database's own line, not
    /// SQL*Plus's header.
    #[test]
    fn a_failed_block_reports_the_database_line() {
        let ora = [(false, "SQL> UPDATE t SET x = 1"), (true, "ERROR at line 1:"), (true, "ORA-03405: end-of-file on communication channel"), (false, "")];
        assert_eq!(error_line(&ora).as_deref(), Some("ORA-03405: end-of-file on communication channel"));
        let pg = [(true, "ERROR:  relation \"nope\" does not exist"), (true, "LINE 1: select * from nope")];
        assert_eq!(error_line(&pg).as_deref(), Some("ERROR:  relation \"nope\" does not exist"));
        assert_eq!(error_line(&[(true, "ERROR at line 1:")]).as_deref(), Some("ERROR at line 1:"), "nothing better: the header");
        assert_eq!(error_line(&[(false, "ok")]), None);
    }

    /// Acceptance 4 and 5: a run that ended the transaction says how; a
    /// missing terminal points at list_tabs.
    #[test]
    fn ended_transactions_and_missing_terminals_say_what_to_do() {
        assert_eq!(ended_transaction(Some("committed")), json!({"open": false, "ended": "committed"}));
        assert_eq!(ended_transaction(None), json!({"open": false, "ended": null}));
        let e = no_terminal("no terminal t9; you may use your own terminals");
        assert_eq!(e.code, Code::NoTerminal);
        assert_eq!(e.hint.as_deref(), Some("see list_tabs for your terminals (t1, t2…)"));
    }

    /// Board AN: no agent mode anywhere the agent reads: open_terminal
    /// opens on any connection, run takes the user's terminals too.
    #[test]
    fn no_tool_mentions_agent_mode() {
        for t in tool_list() {
            let text = t.to_string();
            assert!(!text.contains("agent mode") && !text.contains("agent_mode"), "{}: {text}", t["name"]);
        }
        let run = tool_list().into_iter().find(|t| t["name"] == "run").expect("run");
        assert!(run["description"].as_str().unwrap_or_default().contains("or one of the user's (pass terminal; see list_tabs), under the same rules in both"));
    }

    /// A run that both began and ended a transaction (INSERT …; COMMIT;)
    /// says how it ended, as one that ended an older one does.
    #[test]
    fn a_run_that_began_and_committed_a_transaction_says_so() {
        let id = jnana_db::TxnId::for_test;
        let sql = "INSERT INTO t VALUES (1);\nINSERT INTO t VALUES (2);\nINSERT INTO t VALUES (3);\nCOMMIT;";
        let committed = Some(json!({"open": false, "ended": "committed"}));
        assert_eq!(ended_in_run(None, None, Some((id(4), "committed")), sql), committed, "the first transaction it saw end");
        assert_eq!(ended_in_run(None, Some(id(3)), Some((id(4), "committed")), "UPDATE t SET x = 1; COMMIT").map(|_| ()), Some(()), "a newer one than before");
        assert_eq!(ended_in_run(None, Some(id(4)), Some((id(4), "committed")), "SELECT 1 FROM dual"), None, "the old end isn't this run's");
        assert_eq!(ended_in_run(None, Some(id(4)), Some((id(4), "committed")), sql), None, "no end seen and none open before: not guessed from the COMMIT");
        assert_eq!(ended_in_run(None, None, None, "INSERT INTO t VALUES (1); ROLLBACK"), None, "nor from a ROLLBACK");
        assert_eq!(ended_in_run(None, None, Some((id(5), "rolled_back")), "INSERT INTO t VALUES (1); ROLLBACK"), Some(json!({"open": false, "ended": "rolled_back"})));
        assert_eq!(ended_in_run(Some(id(6)), Some(id(4)), Some((id(6), "rolled_back")), "ROLLBACK"), Some(json!({"open": false, "ended": "rolled_back"})), "the one open before");
        assert_eq!(ended_in_run(Some(id(6)), None, None, "TRUNCATE TABLE t"), Some(json!({"open": false, "ended": null})));
        assert_eq!(ended_in_run(None, None, None, "SELECT 1 FROM dual"), None);
        assert_eq!(last_ending("insert into t values (1);\ncommit work;\n-- done\n"), Some("committed"));
        assert_eq!(last_ending("begin null; end;\n/"), None);
    }

    /// Live retest 3: a COMMIT with nothing open still says where the
    /// transaction stands.
    #[test]
    fn a_commit_with_nothing_open_says_it_ended_nothing() {
        assert_eq!(last_ending("COMMIT;"), Some("committed"));
        let v = nothing_to_end("committed");
        assert_eq!((v["open"].clone(), v["ended"].clone()), (json!(false), Value::Null));
        assert!(v["message"].as_str().unwrap().starts_with("No transaction was open, so your COMMIT ended nothing"));
    }

    #[test]
    fn a_dry_run_left_waiting_or_open_is_undone() {
        let begin = vec!["BEGIN;".to_string(), "ROLLBACK;".to_string()];
        // Refused at the question (no WHERE), or stopped with BEGIN open.
        assert_eq!(dry_run_leftover(&begin, true, true), Some(vec!["ROLLBACK;".to_string()]));
        assert_eq!(dry_run_leftover(&begin, false, true), Some(vec!["ROLLBACK;".to_string()]));
        // Finished: its ROLLBACK ran, nothing is left.
        assert_eq!(dry_run_leftover(&begin, false, false), None);
        let savepoint = vec!["SAVEPOINT jnana_dry;".to_string(), "ROLLBACK TO SAVEPOINT jnana_dry;".to_string(), "RELEASE SAVEPOINT jnana_dry;".to_string()];
        assert_eq!(dry_run_leftover(&savepoint, true, true), Some(vec!["ROLLBACK TO SAVEPOINT jnana_dry;".to_string(), "RELEASE SAVEPOINT jnana_dry;".to_string()]));
        // The user's own transaction stays open: not the dry run's to end.
        assert_eq!(dry_run_leftover(&savepoint, false, true), None);
        // Oracle: no BEGIN added, still rolled back when it waits.
        assert_eq!(dry_run_leftover(&["ROLLBACK;".to_string()], true, false), Some(vec!["ROLLBACK;".to_string()]));
    }

    #[test]
    fn a_long_result_keeps_its_footer_and_says_what_was_cut() {
        let mut b = Block::new(1, "shop=>".into(), "select n from generate_series(1, 1000) n".into());
        b.mark = jnana_terminal::Mark::Ok;
        b.lines.push(jnana_terminal::Line::out(" n"));
        b.lines.push(jnana_terminal::Line::out("------"));
        b.lines.extend((1..=1000).map(|n| jnana_terminal::Line::out(format!(" {n}"))));
        b.lines.push(jnana_terminal::Line::out("(1000 rows)"));
        let out = block_json(&b);
        assert_eq!(out["truncated"], true);
        assert_eq!(out["lines"], 1003);
        assert!(out["output"].as_str().unwrap().ends_with("(1000 rows)"), "the footer stays");
        assert!(out["output_note"].as_str().is_some_and(|n| n.contains("LIMIT")), "{}", out["output_note"]);
        assert_eq!(out["note"], Value::Null, "note stays the agent's own");
        // A short one: nothing cut, no output_note.
        let mut short = Block::new(2, "shop=>".into(), "select 1".into());
        short.lines.push(jnana_terminal::Line::out("(1 row)"));
        let s = block_json(&short);
        assert_eq!((s["truncated"].as_bool(), s["output_note"].clone()), (Some(false), Value::Null));
    }

    #[test]
    fn a_keychain_wait_says_why_and_when_to_call_again() {
        let e = keychain_wait();
        assert_eq!(e.code, super::super::errors::Code::Connecting);
        assert_eq!(e.message, jnana_connections::KEYCHAIN_WAIT);
        assert_eq!(e.retry_after_ms, Some(KEYCHAIN_RETRY_MS));
        let open = with_keychain_wait(json!({ "connected": false, "error": null }), true);
        assert_eq!(open["waiting_for"], "keychain");
        assert_eq!(open["message"], jnana_connections::KEYCHAIN_WAIT);
        assert_eq!(open["retry_after_ms"], KEYCHAIN_RETRY_MS);
        assert!(with_keychain_wait(json!({ "connected": true }), false).get("waiting_for").is_none());
    }

    #[test]
    fn a_run_stopped_before_the_connection_opened_says_why() {
        let mut b = Block::new(1, "shop=>".into(), "select 1".into());
        b.mark = jnana_terminal::Mark::Cancelled;
        assert!(!cancelled_unsent(&b), "a plain cancel was sent");
        b.lines.push(jnana_terminal::Line::new(jnana_terminal::LineKind::Refused, "Not run: the terminal's connection to Local Oracle hadn't opened yet."));
        assert!(cancelled_unsent(&b));
        b.mark = jnana_terminal::Mark::Error;
        assert!(!cancelled_unsent(&b));
        let e = not_open_yet(None);
        assert_eq!(e.code, super::super::errors::Code::Connecting);
        assert_eq!(e.message, "Not run: the terminal's connection hadn't opened");
        assert_eq!(e.retry_after_ms, Some(OPEN_RETRY_MS));
        assert!(not_open_yet(Some("ORA-12541: no listener")).message.contains("(ORA-12541: no listener)"));
    }

    #[test]
    fn a_cancelled_block_says_so_and_stop_says_which() {
        let mut b = Block::new(4, "shop=>".into(), "select pg_sleep(30)".into());
        b.mark = jnana_terminal::Mark::Cancelled;
        b.elapsed = Duration::from_millis(1200);
        b.lines.push(jnana_terminal::Line::new(jnana_terminal::LineKind::Error, "ERROR:  canceling statement due to user request"));
        let out = block_json(&b);
        assert_eq!(out["error"]["code"], "cancelled");
        assert_eq!(out["error"]["message"], "ERROR:  canceling statement due to user request");
        b.lines.clear();
        assert_eq!(block_json(&b)["error"]["message"], "Cancelled.");
        let stop = stop_answer(true, Some(&block_json(&b)));
        assert_eq!((stop["stopped"].clone(), stop["block"].clone(), stop["status"].clone(), stop["elapsed_ms"].clone()), (json!(true), json!(4), json!("cancelled"), json!(1200)));
        assert!(stop.get("next").is_none());
        assert_eq!(stop["error"]["code"], "cancelled", "the stopped block's error");
        let none = stop_answer(false, None);
        assert_eq!(none, json!({ "stopped": false }));
        // The agent's stop: its error and who stopped it; one still
        // running is settling.
        let ora = json!({ "block": 5, "status": "cancelled", "error": { "code": "cancelled", "message": "ORA-01013: user requested cancel of current operation", "cancelled_by": "agent" } });
        let stop = stop_answer(true, Some(&ora));
        assert_eq!((stop["cancelled_by"].as_str(), stop["error"]["message"].as_str()), (Some("agent"), Some("ORA-01013: user requested cancel of current operation")));
        assert!(stop.get("settling").is_none());
        assert!(!stop_awaits_server(&ora));
        let bare = json!({ "status": "cancelled", "error": { "message": "Cancelled." } });
        assert!(stop_awaits_server(&bare), "waits a moment for the server's words");
        let still = stop_answer(true, Some(&json!({ "block": 5, "status": "running" })));
        assert_eq!(still["settling"], true);
    }

    /// An input with no terminator: incomplete, in the terminal's words,
    /// with what to add.
    #[test]
    fn a_postgres_cast_on_oracle_says_what_to_write() {
        let mut b = Block::new(5, "ORA>".into(), "select '1'::int from dual;".into());
        b.mark = jnana_terminal::Mark::Error;
        b.lines.push(jnana_terminal::Line::new(jnana_terminal::LineKind::Error, "ORA-00923: FROM keyword not found where expected"));
        assert_eq!(block_json(&b)["error"]["hint"], "Oracle has no :: cast: use CAST(x AS type)");
        assert_eq!(cast_hint("select 1 from dual", &["ORA-00911: invalid character"]), None, "no :: in the input");
        assert_eq!(cast_hint("select a::text", &["ERROR: column a does not exist"]), None, "not Oracle's error");
    }

    /// What db sent in place of a statement is in the answer.
    #[test]
    fn a_rewritten_statement_says_what_was_sent() {
        let mut b = Block::new(3, "ORA>".into(), "select * from orders limit 5".into());
        b.mark = jnana_terminal::Mark::Ok;
        b.ran_as.push(jnana_terminal::RanAs { statement: "select * from orders limit 5".into(), sent: "select * from orders FETCH FIRST 5 ROWS ONLY".into() });
        let out = block_json(&b);
        assert_eq!(out["ran_as"], json!([{ "statement": "select * from orders limit 5", "sent": "select * from orders FETCH FIRST 5 ROWS ONLY" }]));
        // A plain message line saying "No terminator…" in the output isn't one.
        let mut plain = Block::new(4, "ORA>".into(), "select 1 from dual;".into());
        plain.mark = jnana_terminal::Mark::Ok;
        plain.lines.push(jnana_terminal::Line::new(jnana_terminal::LineKind::Error, "No terminator: something else"));
        assert_ne!(block_json(&plain)["status"], "incomplete");
    }

    #[test]
    fn an_unended_input_is_incomplete() {
        let mut b = Block::new(2, "ORA>".into(), "update t set a = 1".into());
        b.mark = jnana_terminal::Mark::Error;
        b.lines.push(jnana_terminal::Line::new(jnana_terminal::LineKind::Error, jnana_terminal::no_terminator_text(Engine::Oracle)));
        let out = block_json(&b);
        assert_eq!(out["status"], "incomplete");
        assert!(out.get("ran_as").is_none(), "only when db rewrote one");
        assert_eq!(out["error"]["code"], "incomplete");
        assert!(out["error"]["message"].as_str().unwrap().starts_with("No terminator:"));
        assert_eq!(out["next"], INCOMPLETE_NEXT);
    }

    /// Defect 4: the user's Esc on an opening terminal answers `stopped`,
    /// by the user, waits for nothing, and counts as the user's cancel in
    /// a code run, never a failure.
    #[test]
    fn a_users_esc_on_an_open_is_stopped_not_failed() {
        let mut answer = json!({ "connected": false, "error": "Stopped: you pressed Esc before Shop connected. Nothing was sent; Retry opens it again." });
        stopped_by_user_answer(&mut answer, Some("Stopped: you pressed Esc before Shop connected. Nothing was sent; Retry opens it again."));
        let answer = with_open_wait(answer);
        assert_eq!((answer["status"].as_str(), answer["by"].as_str()), (Some("stopped"), Some("user")));
        assert!(answer["error"].is_null() && answer.get("waiting_for").is_none());
        assert!(answer["message"].as_str().unwrap().starts_with("Stopped: you pressed Esc"));
    }

    #[test]
    fn open_terminal_never_says_connected_early() {
        let waiting = with_open_wait(json!({ "connected": false, "error": null }));
        assert_eq!(waiting["waiting_for"], "connection");
        assert_eq!(waiting["retry_after_ms"], OPEN_RETRY_MS);
        assert!(with_open_wait(json!({ "connected": true, "error": null })).get("waiting_for").is_none());
        assert!(with_open_wait(json!({ "connected": false, "error": "refused" })).get("waiting_for").is_none());
        let keychain = with_open_wait(with_keychain_wait(json!({ "connected": false, "error": null }), true));
        assert_eq!(keychain["waiting_for"], "keychain");
    }

    /// Always allow changes neither the agent's name nor read-only, so the
    /// terminal's session is kept; a change of read-only reopens it.
    #[test]
    fn always_allow_never_reopens_the_session() {
        let session = |read_only, ask_writes| jnana_db::AgentSession { name: "Claude Code".into(), read_only, ask_writes };
        let opened = session(false, true);
        assert!(opened_for(Some(&opened), Some(&session(false, false))), "Always allow: ask_writes off");
        assert!(opened_for(Some(&opened), Some(&opened)));
        assert!(!opened_for(Some(&opened), Some(&session(true, false))), "read-only now: reopens");
        assert!(!opened_for(None, Some(&opened)), "the user's session: reopens for the agent");
        assert!(opened_for(None, None));
    }

    /// A request's run stopped since it timed out: wait gives the
    /// cancelled block, not the stale running copy.
    #[test]
    fn a_settled_run_says_how_it_ended() {
        let mut stopped = json!({
            "status": "running", "timed_out": true, "next": STILL_RUNNING_NEXT, "approved": true,
            "blocks": [{ "block": 7, "status": "cancelled", "error": { "code": "ORA-01013", "message": "user requested cancel", "cancelled_by": "Claude Code" } }],
        });
        settle(&mut stopped);
        assert_eq!((stopped["status"].as_str(), stopped["timed_out"].as_bool()), (Some("cancelled"), Some(false)));
        assert_eq!(stopped["cancelled_by"], "Claude Code");
        assert!(stopped.get("next").is_none());
        let mut failed = json!({ "status": "running", "timed_out": true, "approved": true, "blocks": [{ "status": "failed", "error": { "code": "ORA-12899" } }] });
        settle(&mut failed);
        assert_eq!(failed["status"], "failed");
        // Collected while it still runs: not timed out, still running.
        let mut going = json!({ "status": "approved", "timed_out": true, "approved": true });
        still_running(&mut going);
        assert_eq!((going["status"].as_str(), going["timed_out"].as_bool(), going["still_running"].as_bool()), (Some("running"), Some(false), Some(true)));
        assert!(going["next"].as_str().unwrap().contains("stop"));
        assert_eq!(no_open_transaction(), json!({ "open": false }));
    }

    #[test]
    fn the_docs_say_code_blocks_are_writes() {
        let tools = tool_list();
        let run = tools.iter().find(|t| t["name"] == "run").unwrap();
        let desc = run["description"].as_str().unwrap();
        // 16 Dec (the user): one write card, code blocks included; the
        // same on Production; the agent never asks to commit.
        assert!(desc.contains("PL/SQL blocks, DO blocks and procedure calls are writes too"));
        assert!(desc.contains("never asks") && !desc.contains("types the connection's name"));
        assert!(!desc.contains("dry-run first") && !desc.contains("dry_run_failed"), "no automatic dry run (live QA 13 Dec)");
        let list = tools.iter().find(|t| t["name"] == "list_connections").unwrap();
        let list = list["description"].as_str().unwrap();
        assert!(list.contains("Production too") && !list.contains("read_write"), "{list}");
    }

    /// busy_by says a holder left, and when it frees.
    #[test]
    fn busy_by_says_a_detached_holder() {
        let at = |min: i64| chrono::DateTime::parse_from_rfc3339("2026-12-08T07:34:00Z").unwrap().with_timezone(&chrono::Utc) + chrono::Duration::minutes(min);
        let left = busy_by_json("Claude Code", at(0), Some((at(1), at(16))));
        assert_eq!((left["detached"].as_bool(), left["left_at"].as_str(), left["frees_at"].as_str()), (Some(true), Some("13:05 IST"), Some("13:20 IST")));
        let working = busy_by_json("Claude Code", at(0), None);
        assert_eq!(working["detached"], false);
        assert!(working.get("frees_at").is_none());
    }

    /// open_terminal's wait_ms covers the keychain prompt: only open or
    /// failed ends it early.
    #[test]
    fn the_open_wait_covers_the_keychain() {
        assert!(!open_wait_over(false, false), "still connecting or waiting on the keychain: keep waiting");
        assert!(open_wait_over(true, false));
        assert!(open_wait_over(false, true));
    }

    #[test]
    fn an_incomplete_block_keeps_the_agent_s_name() {
        let mut out = json!({ "blocks": [{ "name": "Orders", "status": "done" }, { "name": null, "status": "incomplete" }] });
        name_incomplete(&mut out, &["Orders".into(), "Fix note".into()]);
        assert_eq!(out["blocks"][1]["name"], "Fix note");
        let mut none = json!({ "blocks": [{ "name": null, "status": "incomplete" }] });
        name_incomplete(&mut none, &[]);
        assert!(none["blocks"][0]["name"].is_null());
    }

    #[test]
    fn an_approved_run_that_failed_says_failed() {
        let mut out = json!({ "blocks": [{ "error": null }, { "error": { "code": "ORA-12899", "message": "value too large" } }] });
        approved_outcome(&mut out);
        assert_eq!(out["status"], "failed");
        assert_eq!(out["approved"], true);
        assert_eq!(out["error"]["code"], "ORA-12899");
        let mut ok = json!({ "blocks": [{ "error": null }] });
        approved_outcome(&mut ok);
        assert_eq!((ok["status"].as_str(), ok["approved"].as_bool()), (Some("approved"), Some(true)));
    }

    #[test]
    fn a_run_waiting_for_the_user_answers_as_a_request() {
        let v = needs_user("r1", true);
        assert_eq!((v["request"].as_str(), v["status"].as_str(), v["pending"].as_bool()), (Some("r1"), Some("needs_user"), Some(true)));
        assert!(v["next"].as_str().unwrap().contains("stop cancels it"));
        assert_eq!(needs_user("r2", false)["status"], "pending");
    }

    #[test]
    fn stop_says_the_approval_it_cancelled() {
        let out = with_cancelled(json!({ "stopped": false }), Some(vec!["r1".into()]));
        assert_eq!((out["stopped"].as_bool(), out["cancelled_requests"][0].as_str()), (Some(true), Some("r1")));
        let none = with_cancelled(json!({ "stopped": false }), None);
        assert!(none.get("cancelled_requests").is_none());
    }
}
