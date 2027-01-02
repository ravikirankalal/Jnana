//! The agent's tools with the user (phase 9, docs/PHASE9.md): ask the user to run,
//! highlight and explain results, search the shared
//! history, list its terminals, come to the front. Thin: each checks its
//! arguments, calls the terminal or the record, and shapes the JSON. They
//! return as soon as the work is done; the ones that wait for the user stop
//! waiting at `wait_ms` and say so.

use std::time::{Duration, Instant};

use gpui_kit::component::WindowExt as _;
use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_terminal::{AskOutcome, RunBy, TerminalTab};
use jnana_ui::AppPrefs;
use serde_json::{Value, json};

use super::errors::{AgentError, bad_args, busy, tab_refusal, window_gone};
use super::tools::{Res, own_terminal, show_tab, sleep, str_arg};
use super::{ClientId, Hub, Target};
use crate::agent_steps::{AgentState, AgentSteps, Entry};

/// How long a tool that waits for the user waits, by default.
pub(super) const USER_WAIT_MS: u64 = 300_000;
/// How often a waiting tool looks again.
const POLL: Duration = Duration::from_millis(40);

/// The phase 9 tools, after phase 8's in `tools/list` (the schema test checks the order).
/// `ask_user` is gone (17-0): agents ask their questions in their own client.
pub const TOOLS: [&str; 9] = ["batch", "list_tabs", "ask_to_run", "annotate", "history_search", "bring_to_front", "resume", "close_terminal", "rename_terminal"];

/// Steps one `batch` may hold.
const MAX_BATCH: usize = 50;

pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    Some(match tool {
        "batch" => batch(client, args, t, cx).await,
        "list_tabs" => list_tabs(client, args, t, cx),
        "ask_to_run" => ask_to_run(client, args, t, cx).await,
        "annotate" => annotate(client, args, t, cx),
        "history_search" => history_search(client, args, cx),
        "bring_to_front" => bring_to_front(args, t, cx),
        "resume" => resume(client, args, t, cx),
        "close_terminal" => close_terminal(client, args, t, cx),
        "rename_terminal" => rename_terminal(client, args, t, cx),
        _ => return None,
    })
}

/// Runs a script of tool calls in one round trip (the user asked for
/// agent work to be as fast as possible): each step is `{tool, args}`, run
/// in order exactly as if called alone, so the user sees every step as
/// usual. Stops at the first error unless `stop_on_error` is false.
/// A batch's steps, checked before any runs: 1 to [`MAX_BATCH`]. Steps
/// that leave names out get Jnana's (14c).
fn batch_steps(args: &Value) -> Result<Vec<Value>, AgentError> {
    let steps = args.get("steps").and_then(Value::as_array).ok_or_else(|| bad_args("steps", "\"steps\" is required: a list of {tool, args}"))?.clone();
    if steps.is_empty() || steps.len() > MAX_BATCH {
        return Err(bad_args("steps", format!("\"steps\" holds 1 to {MAX_BATCH} steps")));
    }
    // 14c: a step without names gets Jnana's, so none is checked here.
    Ok(steps)
}

async fn batch(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let steps = batch_steps(args)?;
    let stop_on_error = args.get("stop_on_error").and_then(Value::as_bool).unwrap_or(true);
    // 14h: check the run steps first and refuse up front, instead of
    // stopping partway.
    if stop_on_error {
        let refused = super::check_tools::refused_steps(client, &steps, t, cx).await;
        if !refused.is_empty() {
            return Err(super::check_tools::batch_refusal(&refused));
        }
    }
    let mut results = Vec::with_capacity(steps.len());
    let mut failed = false;
    // The step that stopped at the user's question, if one did.
    let mut waits = None;
    for (i, step) in steps.iter().enumerate() {
        let tool = step.get("tool").and_then(Value::as_str).ok_or_else(|| bad_args(&format!("steps[{i}].tool"), format!("step {i}: \"tool\" is required")))?.to_string();
        if tool == "batch" {
            return Err(bad_args(&format!("steps[{i}].tool"), format!("step {i}: a batch can't hold a batch")));
        }
        let mut step_args = step.get("args").cloned().unwrap_or_else(|| json!({}));
        super::tab_return::mark_batch_step(args, &mut step_args);
        let call: futures::future::LocalBoxFuture<'_, Res> = Box::pin(super::tools::run(client, &tool, &step_args, t, cx));
        match call.await {
            // The user's rule: a step that waits for the user (Run it, Run
            // anyway), or that they declined, ends the batch there,
            // whatever stop_on_error says; the steps after it never run.
            Ok(v) if step_stops_batch(&v) => {
                failed = true;
                waits = Some(i);
                results.push(json!({ "step": i, "tool": tool, "ok": false, "waits_for_user": step_waits(&v), "result": v }));
                break;
            }
            // A statement that failed or was refused fails its step, so a
            // script doesn't go on from a wrong result.
            Ok(v) if step_failed(&v) => {
                failed = true;
                let not_run = not_run(&v);
                results.push(json!({ "step": i, "tool": tool, "ok": false, "not_run": not_run, "result": v }));
                if stop_on_error {
                    break;
                }
            }
            Ok(v) => results.push(json!({ "step": i, "tool": tool, "ok": true, "result": v })),
            Err(e) => {
                failed = true;
                // The step's refusal in the one shape (phase 14d).
                results.push(json!({ "step": i, "tool": tool, "ok": false, "error": e.to_json() }));
                if stop_on_error {
                    break;
                }
            }
        }
    }
    let ran = results.len();
    let mut out = json!({ "results": results, "ran": ran, "of": steps.len(), "failed": failed });
    if let Some(at) = waits {
        out["stopped_at_step"] = json!(at);
        out["not_run_steps"] = json!((at + 1..steps.len()).collect::<Vec<_>>());
        out["message"] = json!(format!(
            "Step {at} waits for the user (a question, or a COMMIT held for them), or they declined it; the steps after it didn't run. Collect its request with wait if it has one, then call again for the rest."
        ));
    }
    Ok(out)
}

/// list_tabs' `opened_by` for a file tab: `you` (yours), else `the user`.
fn opened_by(yours: bool) -> &'static str {
    if yours { "you" } else { "the user" }
}

/// Whether a step's answer `v` waits for the user's answer (Run it, Run
/// anyway): its request to collect.
fn step_waits(v: &Value) -> bool {
    // A held COMMIT waits too, a file's (`status`) or a terminal's.
    matches!(v["status"].as_str(), Some("needs_user" | "no_answer" | "waits_for_user")) || v["commit"]["status"] == json!("waits_for_user") || v["pending"] == json!(true)
}

/// Whether a batch ends at step answer `v`, whatever stop_on_error says:
/// it waits for the user, the user declined it, or it stopped at a
/// confirmation with statements left unrun.
fn step_stops_batch(v: &Value) -> bool {
    step_waits(v) || v["status"] == json!("declined") || v["not_run"].as_array().is_some_and(|n| !n.is_empty())
}

fn bring_to_front(args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let reason = str_arg(args, "reason").ok_or_else(|| bad_args("reason", "\"reason\" is required: the user sees why Jnana came to the front"))?.to_string();
    let came = front(t, false, cx);
    let mut out = json!({ "in_front": came, "reason": reason });
    if !came {
        out["why_not"] = json!(cx.update(|cx| not_in_front_reason(AppPrefs::global(cx).prefs().agents.bring_to_front)));
    }
    Ok(out)
}

/// Why `bring_to_front` didn't, for the agent.
fn not_in_front_reason(pref: jnana_db::BringToFront) -> &'static str {
    match pref {
        jnana_db::BringToFront::WhenNeeded => {
            "The user's preference (Preferences › Agents › Bring Jnana to the front) is \"When an agent needs you\": Jnana comes forward by itself when you ask_to_run, not on request."
        }
        jnana_db::BringToFront::Never => "The user's preference (Preferences › Agents › Bring Jnana to the front) is Never.",
        jnana_db::BringToFront::WheneverAsked => "A dialog is open in Jnana, or its window is gone; it isn't brought over a dialog.",
    }
}

fn reason_arg(args: &Value) -> Result<String, AgentError> {
    Ok(str_arg(args, "reason").ok_or_else(|| bad_args("reason", "\"reason\" is required: one sentence the user reads"))?.chars().take(300).collect())
}

/// Brings Jnana's window to the front when Preferences › Agents allows it
/// (`needed`: the user must act), never over an open dialog. Whether it did.
pub(super) fn front(t: &Target, needed: bool, cx: &mut AsyncApp) -> bool {
    let allowed = cx.update(|cx| AppPrefs::global(cx).prefs().agents.bring_to_front.allows(needed));
    if !allowed {
        return false;
    }
    cx.update_window(t.window, |_, window, cx| {
        if window.has_active_dialog(cx) {
            return false;
        }
        window.activate_window();
        true
    })
    .unwrap_or(false)
}

/// Starts a step on the tab's connection: its number, its Activity entry,
/// and the agent's state. Shared by `run` and the tools here.
pub(super) fn begin_step(tab: &Entity<TerminalTab>, by: RunBy, title: &str, reason: &str, state: AgentState, cx: &mut AsyncApp) -> (u32, usize) {
    begin_step_of(tab, by, title, None, reason, state, cx)
}

/// [`begin_step`] for a statement: its SQL is the step's from the start, so
/// what is kept of the row never holds it as words.
pub(super) fn begin_step_of(tab: &Entity<TerminalTab>, by: RunBy, title: &str, sql: Option<&str>, reason: &str, state: AgentState, cx: &mut AsyncApp) -> (u32, usize) {
    cx.update(|cx| {
        let (connection, agent) = {
            let t = tab.read(cx);
            // The user's own terminal has no agent: the connected one's name.
            let name = t.agent_name().map(str::to_string).or_else(|| Hub::global(cx).read(cx).connected().first().cloned());
            (t.connection(), name.unwrap_or_else(|| "Agent".into()))
        };
        let steps = AgentSteps::global(cx);
        let state = keep_held_wait(connection, state, cx);
        steps.update(cx, |s, cx| {
            s.set_agent(connection, &agent, cx);
            s.arrive(connection, cx);
            let step = s.next_step(connection);
            let entry = Entry { step: Some(step), by, actor: Some(agent.clone()), title: title.to_string(), sql: sql.map(str::to_string), reason: reason.to_string(), tab: Some(tab.downgrade()), ..Entry::default() };
            let ix = s.push(connection, entry, cx);
            s.set_state(connection, state, cx);
            (step, ix)
        })
    })
}

/// Gives a step its query's name, SQL and word after the name (board
/// AgentActivity).
pub(super) fn name_step(tab: &Entity<TerminalTab>, ix: usize, name: Option<String>, sql: Option<String>, tag: Option<&str>, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let connection = tab.read(cx).connection();
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.update(
                connection,
                ix,
                |e| {
                    e.name = name;
                    e.sql = sql;
                    e.tag = tag.map(str::to_string);
                },
                cx,
            )
        });
    });
}

/// Sets the agent's state on the tab's connection.
pub(super) fn set_state(tab: &Entity<TerminalTab>, state: AgentState, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let connection = tab.read(cx).connection();
        let state = keep_held_wait(connection, state, cx);
        AgentSteps::global(cx).update(cx, |s, cx| s.set_state(connection, state, cx));
    });
}

/// QA P20-5: while a write of the agent's is held on the user's open
/// transaction, the agent still waits for the user, whatever its later
/// calls do (an async run returns at once; a read after it set Active):
/// `state`, unless it would hide that wait.
pub(super) fn keep_held_wait(connection: uuid::Uuid, state: AgentState, cx: &gpui_kit::App) -> AgentState {
    if matches!(state, AgentState::WaitingOk(_) | AgentState::WaitingCommit(_) | AgentState::Waiting(_)) {
        return state;
    }
    let held = super::hold_of(connection, cx).and_then(|h| h.terminals.iter().find(|t| t.read(cx).holds_write()).map(|t| t.read(cx).title().to_string()));
    match held {
        // Board LN4: a Commit it waits for, as the Commit bar says.
        Some(title) => AgentState::WaitingCommit(title),
        None => state,
    }
}

/// 14k: seconds since the terminal's last run ended (0 while one runs).
/// `since`: when it went idle, in order of what is known: this run's last
/// run, its blocks' last end (a reopened terminal), when Jnana first saw
/// it (nothing ran yet). `null` only when none is known.
fn idle_for(running: bool, since: Option<chrono::DateTime<chrono::Local>>, now: chrono::DateTime<chrono::Local>) -> Value {
    if running {
        return json!(0);
    }
    match since {
        Some(at) => json!((now - at).num_seconds().max(0)),
        None => Value::Null,
    }
}

/// When Jnana first listed each terminal (`idle_for` of one nothing ran in).
#[derive(Default)]
struct FirstSeen(std::collections::HashMap<gpui_kit::EntityId, chrono::DateTime<chrono::Local>>);
impl gpui_kit::Global for FirstSeen {}

/// Terminal `id` opened now (open_terminal): its idle time counts from
/// here until something runs (live Oracle retest: a terminal opened
/// minutes before said idle_for 0 at its first listing).
pub(super) fn note_opened_now(id: gpui_kit::EntityId, cx: &mut gpui_kit::App) {
    cx.default_global::<FirstSeen>().0.entry(id).or_insert_with(chrono::Local::now);
}

/// When `tab` went idle (see [`idle_for`]).
fn idle_since(tab: &Entity<TerminalTab>, cx: &mut gpui_kit::App) -> Option<chrono::DateTime<chrono::Local>> {
    let seen = *cx.default_global::<FirstSeen>().0.entry(tab.entity_id()).or_insert_with(chrono::Local::now);
    let t = tab.read(cx);
    let ended = t.blocks().iter().rev().find_map(|b| b.finished);
    t.last_run().map(|(_, _, at)| at).or(ended).or(Some(seen))
}

/// The agent's terminals, with their connection and state.
fn list_tabs(client: ClientId, args: &Value, target: &Target, cx: &mut AsyncApp) -> Res {
    let resumable = args.get("resumable").and_then(Value::as_bool) == Some(true);
    let ws = cx.update(|cx| target.startup.read(cx).workspace());
    Ok(cx.update(|cx| {
        // When each went idle (it may note when Jnana first saw it).
        let idle: std::collections::HashMap<gpui_kit::EntityId, Option<chrono::DateTime<chrono::Local>>> = {
            let mut tabs = Hub::global(cx).read(cx).terminals(client);
            tabs.extend(ws.as_ref().map(|w| w.read(cx).shared_terminals(cx)).unwrap_or_default());
            tabs.iter().map(|t| (t.entity_id(), idle_since(t, cx))).collect()
        };
        // 14g: every tab listed gets its short handle (t1, f1…) first.
        {
            let terminals: Vec<u64> = Hub::global(cx).read(cx).terminals(client).iter().chain(ws.as_ref().map(|w| w.read(cx).shared_terminals(cx)).unwrap_or_default().iter()).map(|t| t.entity_id().as_u64()).collect();
            let files: Vec<u64> = Hub::global(cx).read(cx).files(client).iter().chain(ws.as_ref().map(|w| w.read(cx).shared_files(cx)).unwrap_or_default().iter()).map(|f| f.entity_id().as_u64()).collect();
            Hub::global(cx).update(cx, |h, _| {
                for id in terminals {
                    h.handle(client, super::handles::Kind::Terminal, id);
                }
                for id in files {
                    h.handle(client, super::handles::Kind::File, id);
                }
            });
        }
        // Each file listed can be opened again by its handle once closed.
        for file in ws.as_ref().map(|w| w.read(cx).shared_files(cx)).unwrap_or_default() {
            super::tab_return::remember(client, &file, cx);
        }
        let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
        let mine = Hub::global(cx).read(cx).terminals(client);
        let users = ws.as_ref().map(|w| w.read(cx).shared_terminals(cx)).unwrap_or_default();
        let tabs: Vec<Value> = mine
            .iter()
            .map(|tab| (tab, true))
            .chain(users.iter().map(|tab| (tab, false)))
            .map(|(tab, yours)| {
                let t = tab.read(cx);
                let me = Hub::global(cx).read(cx).client_name(client);
                // Who opened it, truthfully, whoever holds it now (live
                // retest 5: Release made the agent's own terminal read "the
                // user").
                // After a restart Jnana no longer knows who opened it, but
                // the terminal remembers its agent (live QA 13 Dec: an
                // agent's old terminals read "the user").
                let remembered = t.last_agent().map(|l| l.name);
                let opened_by: String = match Hub::global(cx).read(cx).opened_by(tab.entity_id().as_u64()).map(str::to_string).or(remembered) {
                    Some(a) if Some(a.as_str()) == me.as_deref() => "you".into(),
                    Some(a) => a,
                    None if yours => "you".into(),
                    None => "the user".into(),
                };
                // Board AN5: an allowed agent runs in any terminal, the
                // user's too, under the same rules.
                let can_run = true;
                // A transaction in a tab you can't run in is the user's:
                // nothing to wait on or commit (live retest 5: it said
                // next: wait_transaction after Release).
                // {open: false} when none is open, as files say it (live
                // MariaDB retest: terminals said null).
                // In the user's terminal, one holding only this agent's own
                // writes is told as its run answers tell it: its to end.
                // Of this session, not merely of its program: another session
                // of the same program is not told to commit it.
                let open = t.session_key().and_then(|key| registry.txn(key)).map(|x| x.id);
                let own = !yours && me.is_some() && t.agent_own_txn() == me && open.is_some() && super::unsaved::builds_on(client, t.session_key(), cx) == open;
                let transaction = super::tools::transaction_of(t.session_key(), t.connection(), cx)
                    .map_or_else(
                        || json!({ "open": false }),
                        |txn| {
                            if yours {
                                txn
                            } else if own {
                                super::tools::transaction_in(t, cx).unwrap_or(txn)
                            } else {
                                users_transaction(txn)
                            }
                        },
                    );
                json!({
                    // 14k: what you have, before opening more; 14g: t1, t2…
                    "handle": Hub::global(cx).read(cx).handle_of(client, super::handles::Kind::Terminal, tab.entity_id().as_u64()),
                    "kind": "terminal",
                    "session": if yours { "yours" } else { "not yours" },
                    "idle_for": idle_for(t.is_running(), idle.get(&tab.entity_id()).copied().flatten(), chrono::Local::now()),
                    "opened_by": opened_by,
                    // Any terminal (board AN5).
                    "can_run": can_run,
                    "id": tab.entity_id().as_u64(),
                    "title": t.title().to_string(),
                    "connection": registry.profile(t.connection()).map(|p| p.display_name()),
                    "running": t.is_running(),
                    "user_typing": !t.input(cx).trim().is_empty(),
                    "blocks": t.blocks().len(),
                    // Its open transaction, as run answers it (writes null
                    // and uncounted true when the server's writes weren't
                    // counted, phase 14n); null when none is open.
                    "transaction": transaction,
                })
            })
            .collect();
        let files: Vec<Value> = {
            let mine = Hub::global(cx).read(cx).files(client);
            let users = ws.as_ref().map(|w| w.read(cx).shared_files(cx)).unwrap_or_default();
            mine.iter()
                .map(|f| (f, true))
                .chain(users.iter().filter(|f| !mine.contains(f)).map(|f| (f, false)))
                .map(|(f, yours)| {
                    let q = f.read(cx);
                    let kind = file_kind(q.is_table_tab());
                    json!({
                        "handle": Hub::global(cx).read(cx).handle_of(client, super::handles::Kind::File, f.entity_id().as_u64()),
                        "kind": kind,
                        // Who opened it, not who works in it now.
                        "opened_by": opened_by(yours && !super::file_tools::opened_by_user(f.entity_id(), cx)),
                        "can_edit": yours,
                        "id": f.entity_id().as_u64(),
                        "title": q.title().to_string(),
                        "path": q.file_path().map(|p| p.display().to_string()),
                        "connection": q.connection(cx).and_then(|c| registry.profile(c)).map(|p| p.display_name()),
                        // A table tab's uncommitted edits count as unsaved, as
                        // table_read says them.
                        "unsaved": q.is_unsaved(cx) || (kind == "table" && q.results_controls().read(cx).agent_pending(cx) > 0),
                        // The file's write is pending (autosave): saved in a moment.
                        "saving": super::file_tools::saving(q, cx),
                        "uncommitted": (kind == "table").then(|| q.results_controls().read(cx).agent_pending(cx)),
                        "running": q.is_running(),
                        // Its own session's open transaction, as run_file
                        // answers it ({open: false} when none).
                        "transaction": super::tools::transaction_of_file(q, cx).unwrap_or_else(|| json!({ "open": false })),
                    })
                })
                .collect()
        };
        // Each table tab says its state: the user may be editing there.
        let mut files = files;
        let mut tables = Hub::global(cx).read(cx).files(client);
        tables.extend(ws.as_ref().map(|w| w.read(cx).shared_files(cx)).unwrap_or_default());
        tables.retain(|f| f.read(cx).is_table_tab());
        for tab in tables {
            let state = super::table_tools::state_json(client, &tab, cx);
            let transaction = super::table_tools::listed_transaction(client, &tab, cx);
            if let Some(entry) = files.iter_mut().find(|f| f["id"] == json!(tab.entity_id().as_u64())) {
                entry["tab_state"] = state;
                // Its grid's edits, with whose they are.
                if let Some(transaction) = transaction {
                    entry["transaction"] = transaction;
                }
            }
        }
        // Schema tabs: what they are and whose table, nothing more.
        files.extend(super::schema_tabs::listed(client, ws.as_ref(), cx));
        // Board AN: every tab is listed (no agent mode hides any).
        let mut out = json!({ "terminals": tabs, "files": files, "session": Hub::global(cx).read(cx).session_token(client) });
        // 14j: sessions of yours that no socket holds, to resume.
        if resumable {
            out["resumable"] = super::resume::resumable(client, target, cx);
            // Terminals of yours from sessions that ended: open_terminal
            // takes them over, so they are said here too.
            out["left_terminals"] = json!(super::tools::left_terminals(client, target, cx));
        }
        out
    }))
}

/// An open transaction in a tab the agent can't run in: the user's, with
/// nothing for the agent to do (no `next`, no waits_for_user advice).
fn users_transaction(txn: Value) -> Value {
    if txn.get("open") != Some(&json!(true)) {
        return txn;
    }
    json!({
        "open": true,
        "writes": txn.get("writes").cloned().unwrap_or(Value::Null),
        "rows_changed": txn.get("rows_changed").cloned().unwrap_or(Value::Null),
        "owner": "user",
        "message": "The user's transaction, in a terminal that isn't yours: nothing for you to do. Don't wait on it, commit or roll it back.",
    })
}

/// A query tab's kind in list_tabs: a table tab, or a query tab (a file or
/// an untitled query).
fn file_kind(table: bool) -> &'static str {
    if table { "table" } else { "query" }
}

/// `close_terminal { terminal, force? }` (14k): closes one of the agent's
/// terminals. Refused with `transaction_open` while it runs a statement or
/// has a transaction open, unless `force` (which stops the run and rolls
/// the transaction back); `force` is never honoured on Production.
fn close_terminal(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    if args.get("terminal").is_none_or(Value::is_null) {
        return Err(bad_args("terminal", "\"terminal\" is required: the id or title of one of your terminals (see list_tabs)"));
    }
    let tab = cx.update(|cx| own_terminal(client, args, cx))?;
    let force = args.get("force").and_then(Value::as_bool).unwrap_or(false);
    let (title, running, writes, production) = cx.update(|cx| {
        let tb = tab.read(cx);
        let profile = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(tb.connection());
        let production = profile.is_some_and(|p| p.environment == Some(jnana_db::Environment::Production));
        let unknown = profile.is_some_and(|p| super::wait_tools::zero_is_unknown(p.engine));
        // Writes the parser couldn't count are never "0 writes", nor is a 0
        // that can't be vouched for.
        let writes = tb.txn(cx).map(|x| match (x.uncounted, x.writes) {
            (true, n) => n.max(UNCOUNTED),
            (false, 0) if unknown => UNKNOWN_ZERO,
            (false, n) => n,
        });
        (tb.title().to_string(), tb.is_running(), writes, production)
    });
    close_refusal(&title, running, writes, force, production)?;
    // Closing ends the session: not over the user's own statement or change,
    // nor a transaction that is theirs to end, whatever `force` says.
    let (running_theirs, change_theirs, txn_theirs, theirs) = cx.update(|cx| {
        let tb = tab.read(cx);
        // What of the user's is in it: changes, or only locks or a setting.
        let theirs = tb
            .session_key()
            .and_then(|key| jnana_connections::ConnectionRegistry::global(cx).read(cx).txn(key))
            .and_then(|txn| jnana_db::stakes(&txn.writes).into_iter().find(|s| s.by == jnana_db::Party::You));
        (tb.persons_run_under_way(), tb.persons_change_open(), super::tools::users_txn_open(&tab, cx), theirs)
    });
    if running_theirs || change_theirs || txn_theirs {
        let held = match theirs {
            Some(s) if s.writes.is_empty() && !s.uncounted && s.locked => "its open transaction holds locks of the user's",
            Some(s) if s.writes.is_empty() && !s.uncounted && s.setting => "its open transaction holds a setting the user changed in it",
            _ => "its open transaction holds the user's own changes",
        };
        let what = match (running_theirs, change_theirs) {
            (true, _) => "a statement the user ran is still running there",
            (false, true) => held,
            (false, false) => "the transaction open there is the user's to commit or roll back",
        };
        return Err(super::errors::err(super::errors::Code::TransactionOpen, format!("{title} wasn't closed: {what}"))
            .hint("only the user can close this terminal now; ask them"));
    }
    if running {
        // Phase 23: the agent's stop, by its registered name, never the
        // user's or the program's. Unregistered, nothing is closed.
        let by = cx.update(|cx| super::Hub::global(cx).read(cx).cancelled_by(client)).ok_or_else(super::identity::needs_name)?;
        cx.update(|cx| tab.update(cx, |tb, cx| tb.cancel_by(by, cx)));
    }
    // SAFETY: a write waiting for the user's Run it never outlives its
    // terminal; the answer says which requests went.
    let cancelled = cx.update(|cx| super::approval::cancel_approvals(&tab, "its terminal was closed", cx));
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(super::errors::still_opening)?;
    log::info!("tab close asked: an agent's close_terminal tool");
    cx.update(|cx| super::session_state::news::agent_did(client, jnana_connections::acts::Did::Closed, tab.entity_id(), cx));
    cx.update_window(t.window, |_, window, cx| ws.update(cx, |w, cx| w.holding_panels(|w| w.close_terminal(&tab, window, cx)))).map_err(window_gone)?;
    Ok(close_answer(&title, writes.is_some(), cancelled))
}

/// The name `rename_terminal` was given: one line, trimmed, not empty, no
/// longer than a tab takes, and not what reads as a handle or an id.
fn new_terminal_name(args: &Value) -> Result<String, AgentError> {
    let name = args.get("name").and_then(Value::as_str).map(str::trim).ok_or_else(|| bad_args("name", "\"name\" is required: the terminal's new name"))?;
    let why = if name.is_empty() {
        "an empty name isn't one".to_string()
    } else if name.chars().any(char::is_control) {
        "a name is one line, with no control characters".to_string()
    } else if name.chars().count() > jnana_terminal::MAX_TAB_NAME {
        format!("a name is at most {} characters", jnana_terminal::MAX_TAB_NAME)
    } else if name.strip_prefix('t').unwrap_or(name).chars().all(|c| c.is_ascii_digit()) {
        format!("{name} reads as a terminal's handle or id")
    } else {
        return Ok(name.to_string());
    };
    Err(bad_args("name", why))
}

/// `rename_terminal { terminal, name, reason }`: names one of the agent's
/// own terminals, in plain sight (a step in Activity, the tab at once) and
/// without taking the front. A name the user gave stays theirs.
fn rename_terminal(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    if args.get("terminal").is_none_or(Value::is_null) {
        return Err(bad_args("terminal", "\"terminal\" is required: the id or title of one of your terminals (see list_tabs)"));
    }
    let name = new_terminal_name(args)?;
    let reason = str_arg(args, "reason").ok_or_else(|| bad_args("reason", "\"reason\" is required: why it is renamed"))?.to_string();
    let tab = match cx.update(|cx| own_terminal(client, args, cx)) {
        Ok(tab) => tab,
        Err(e) => {
            // One that is there but isn't its own: said so.
            return Err(match super::tools::readable_terminal(client, args, t, cx) {
                Ok(_) => bad_args("terminal", "that terminal is the user's: only a terminal you opened can be renamed, so nothing was changed"),
                Err(_) => e,
            });
        }
    };
    let ws = cx.update(|cx| t.startup.read(cx).workspace()).ok_or_else(super::errors::still_opening)?;
    let old = cx.update(|cx| tab.read(cx).title().to_string());
    if let Some(given) = cx.update(|cx| tab.read(cx).given_name().filter(|n| n.agent.is_none()).map(|n| n.text.clone())) {
        return Err(bad_args("terminal", format!("the user named this terminal “{given}”: the name is theirs, so nothing was changed")));
    }
    // Never a name another terminal shows: neither the user nor a call by
    // title could tell them apart.
    let taken = cx.update(|cx| ws.read(cx).terminal_tabs().iter().any(|other| *other != tab && other.read(cx).title().eq_ignore_ascii_case(&name)));
    if taken {
        return Err(bad_args("name", format!("another terminal is called {name}: nothing was changed")));
    }
    let (step, ix) = begin_step(&tab, RunBy::Agent, &format!("Renamed the terminal “{old}” to “{name}”"), &reason, AgentState::Idle, cx);
    let by = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client)).unwrap_or_else(|| "Agent".into());
    cx.update(|cx| super::session_state::news::agent_did(client, jnana_connections::acts::Did::Renamed, tab.entity_id(), cx));
    cx.update(|cx| tab.update(cx, |tab, cx| tab.set_given_name(&name, Some(by), cx)));
    cx.update(|cx| {
        let connection = tab.read(cx).connection();
        AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, ix, |e| e.outcome = Some("renamed".into()), cx));
    });
    let to = cx.update(|cx| tab.read(cx).title().to_string());
    let id = tab.entity_id().as_u64();
    let handle = cx.update(|cx| Hub::global(cx).update(cx, |h, _| h.handle(client, super::handles::Kind::Terminal, id)));
    Ok(json!({ "step": step, "status": "renamed", "from": old, "to": to, "terminal": to, "id": id, "handle": handle }))
}

/// `close_terminal`'s answer; `cancelled`: the approvals waiting there,
/// now cancelled (their requests listed).
fn close_answer(title: &str, rolled_back: bool, cancelled: Option<Vec<String>>) -> Value {
    let mut out = json!({ "closed": title, "rolled_back": rolled_back });
    if let Some(requests) = cancelled {
        out["cancelled_approval"] = json!(true);
        out["cancelled_requests"] = json!(requests);
        out["message"] = json!("A write waiting for the user's Run it was cancelled with the terminal; it won't run.");
    }
    out
}

/// The answers of a step that never ran its statement: it is still
/// running, the user declined or didn't answer, or its approval was
/// cancelled (terminal closed, stop, the agent left).
const NOT_RUN: [&str; 5] = ["running", "declined", "no_answer", "cancelled", "not_run"];

/// Whether a step's answer `v` never ran its statement.
fn not_run(v: &Value) -> bool {
    v["status"].as_str().is_some_and(|s| NOT_RUN.contains(&s))
}

/// Whether a batch step's answer `v` fails the batch: a statement failed
/// or was refused, or the step never ran (a script doesn't go on from a
/// wrong result, or from one that isn't there).
fn step_failed(v: &Value) -> bool {
    not_run(v) || v["blocks"].as_array().is_some_and(|bs| bs.iter().any(|b| !b["error"].is_null()))
}

/// Whether `close_terminal` may close a terminal now (14k).
/// `close_refusal`'s write count for a transaction whose writes the parser
/// couldn't count (phase 14n).
const UNCOUNTED: usize = usize::MAX;
/// The same for 0 counted where that is no proof of none (MySQL).
const UNKNOWN_ZERO: usize = usize::MAX - 1;

pub(super) fn close_refusal(title: &str, running: bool, writes: Option<usize>, force: bool, production: bool) -> Result<(), AgentError> {
    if !running && writes.is_none() {
        return Ok(());
    }
    if force && !production {
        return Ok(());
    }
    let what = match (running, writes) {
        (true, _) => "a statement is still running there".to_string(),
        (false, Some(0)) => "its transaction is open (0 writes: ROLLBACK or force-close loses nothing)".to_string(),
        (false, Some(UNCOUNTED)) => "its transaction is open (writes not counted)".to_string(),
        (false, Some(UNKNOWN_ZERO)) => format!("its transaction is open: {}; ROLLBACK or force-close undoes whatever it holds", super::wait_tools::WRITES_UNKNOWN),
        (false, Some(1)) => "its transaction is open (1 write)".to_string(),
        (false, Some(n)) => format!("its transaction is open ({n} writes)"),
        (false, None) => unreachable!("checked above"),
    };
    let hint = if production {
        "on Production force isn't honoured: commit or roll back first (or stop the run), or ask the user"
    } else {
        "commit or roll back first (or stop the run), or pass force: true to roll back and close"
    };
    Err(super::errors::err(super::errors::Code::TransactionOpen, format!("{title} wasn't closed: {what}")).hint(hint))
}

/// `resume { session }` (14j): takes a session of the same client (name
/// and program) back, within the grace, when no connected agent holds it.
/// Its terminals come back as yours.
fn resume(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let token = args
        .get("session")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad_args("session", "\"session\" is required: the token hello or open_terminal gave you"))?
        .to_string();
    cx.update(|cx| {
        Hub::global(cx).update(cx, |h, _| h.resume(client, &token))?;
        Ok(super::resume::answer(client, &token, t, cx))
    })
}

/// Where ask_to_run asks (board AN7): the user's terminal, since it is the
/// user's run. `terminal` names one (the user's or the agent's own); else
/// the user's terminal in front; else the agent's own latest. The second
/// value is the agent's name when the terminal isn't its own.
pub(super) fn ask_target(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<(Entity<TerminalTab>, Option<String>), AgentError> {
    let name = cx.update(|cx| Hub::global(cx).read(cx).client_name(client)).unwrap_or_default();
    let guest_of = |tab: &Entity<TerminalTab>, cx: &mut AsyncApp| {
        let mine = cx.update(|cx| Hub::global(cx).read(cx).terminals(client).contains(tab));
        (!mine).then(|| name.clone())
    };
    if args.get("terminal").is_some_and(|v| !v.is_null()) {
        let tab = super::tools::readable_terminal(client, args, t, cx)?;
        let guest = guest_of(&tab, cx);
        return Ok((tab, guest));
    }
    let front = cx.update(|cx| t.startup.read(cx).workspace()).and_then(|ws| cx.update(|cx| ws.read(cx).front_terminal().filter(|tab| tab.read(cx).agent().is_none())));
    if let Some(tab) = front {
        return Ok((tab, Some(name)));
    }
    let tab = cx.update(|cx| own_terminal(client, args, cx))?;
    Ok((tab, None))
}

/// Puts a statement in the user's prompt with the agent's request, under
/// it the box with Run (board AN7); waits for Run. Nobody ran it by the
/// end of the wait: the box goes and the agent hears not_run, no_answer
/// (AN9), never "waiting".
async fn ask_to_run(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    // What is put in the prompt is whole (`whole_input`).
    let tab = ask_target(client, args, t, cx).ok().map(|(tab, _)| tab);
    let Some(whole) = super::tools::whole_input(args, tab.as_ref(), cx) else { return ask_whole(client, args, t, cx).await };
    let mut result = ask_whole(client, &whole, t, cx).await;
    super::tools::say_terminator_added(&mut result);
    result
}

async fn ask_whole(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let sql = args.get("sql").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or_else(|| bad_args("sql", "\"sql\" is required"))?.to_string();
    let reason = reason_arg(args)?;
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(USER_WAIT_MS));
    let (tab, guest) = ask_target(client, args, t, cx)?;
    // B2 (Run 7): its Run box names it by its registered name.
    if let Some(program) = &guest {
        cx.update(|cx| {
            super::name_guest(client, &tab, program, cx);
            super::code::join_run(args, &tab, cx);
        });
    }
    let engine = cx.update(|cx| tab.read(cx).engine());
    // A write or COMMIT over changes rolled back behind it is not even
    // handed over, once (`unsaved`).
    if super::unsaved::changes_or_commits(&sql, engine)
        && let Some(e) = cx.update(|cx| super::unsaved::refuse(client, tab.entity_id(), Some(tab.read(cx).connection()), &sql, t, cx))
    {
        return Err(e);
    }
    let names = super::names::require(args, &sql, engine)?;
    let name = names.first().cloned().unwrap_or_default();
    // Stuck fix: on a lost or connecting terminal nothing is handed over;
    // the answer says why at once, with the statement as not run.
    if let Some(mut answer) = cx.update(|cx| super::tools::not_connected_answer(&tab, &sql, cx)) {
        if answer["status"] == "not_connected" {
            cx.update(|cx| tab.update(cx, |tab, cx| tab.open_now(cx)));
        }
        // QA Run 12: its line on the Agent page says it didn't run, and why.
        answer["step"] = json!(super::tools::not_run_step(&tab, args, &sql, &reason, &answer, cx));
        return Ok(answer);
    }
    show_tab(&tab, t, cx)?;
    let connection = cx.update(|cx| tab.read(cx).connection());
    let waiting = AgentState::Waiting("Asked you to run a statement".into());
    // The same statement again: wait on (or collect) the ask already made.
    let open = cx.update(|cx| {
        let step = tab.read(cx).ask_open_for(&sql)??;
        AgentSteps::global(cx).read(cx).step_entry(connection, step).map(|ix| (step, ix))
    });
    let (step, ix) = match open {
        Some(found) => {
            set_state(&tab, waiting, cx);
            found
        }
        None => {
            // Never over the user's words: said before any step is listed.
            if cx.update(|cx| tab.read(cx).ask().is_none() && !tab.read(cx).input(cx).trim().is_empty()) {
                return Err(busy("the user has unfinished input in that prompt, so nothing was put there: call again once it is empty, or ask them in your own chat"));
            }
            let (step, ix) = begin_step_of(&tab, RunBy::Assisted, &sql, Some(&sql), &reason, waiting, cx);
            super::record::claim_tab(args, &tab, ix, cx);
            name_step(&tab, ix, super::tools::step_name(&names), Some(sql.clone()), Some("waiting"), cx);
            cx.update_window(t.window, |_, window, cx| tab.update(cx, |tab, cx| tab.ask_to_run(&sql, &name, &reason, Some(step), guest.as_deref(), window, cx)))
                .map_err(window_gone)?
                .map_err(tab_refusal)?;
            (step, ix)
        }
    };
    // A request's: a code run that ends now asks the terminal about it.
    cx.update(|cx| super::approval::note_asked(args, &tab, &sql, cx));
    front(t, true, cx);
    let started = Instant::now();
    let outcome = loop {
        // The connection went: the statement left the prompt.
        if let Some(gone) = cx.update(|cx| super::closing::gone_since(connection, started, cx)) {
            end_step(connection, step, &format!("not run: {}", gone.why()), cx);
            return Ok(json!({
                "step": step,
                "status": "not_run",
                "why": "connection_closed",
                "message": format!("Your statement was taken out of the user's prompt: {}. It didn't run and won't.", gone.why()),
                "not_run": [sql],
            }));
        }
        // Only this ask's outcome: a later one in the tab is another step's.
        if let Some(o) = cx.update(|cx| tab.update(cx, |t, _| t.take_ask_outcome_of(step)))
            // A code run that ended took it back with no answer: said as
            // that, below, not as a wait that ran out.
            && !(matches!(o, AskOutcome::NoAnswer) && cx.update(|cx| super::halt::run_over(args, cx)).is_some())
        {
            break Some(o);
        }
        // Its code run stopped or ended: the statement leaves the prompt.
        if let Some(why) = cx.update(|cx| super::halt::run_over(args, cx)) {
            let _ = cx.update_window(t.window, |_, window, cx| tab.update(cx, |t, cx| t.end_request_unanswered(&sql, window, cx)));
            end_step(connection, step, &format!("not run: {why}"), cx);
            set_state(&tab, AgentState::Idle, cx);
            return Ok(json!({
                "step": step,
                "status": "not_run",
                "why": "run_over",
                "message": format!("Your statement was taken out of the user's prompt: {why}. It didn't run and won't."),
                "not_run": [sql],
            }));
        }
        // The user released the connection: the statement left the prompt.
        if let Some(released) = cx.update(|cx| super::release::during(client, connection, started, cx)) {
            end_step(connection, step, "cancelled: you released the connection", cx);
            return Ok(json!({
                "step": step,
                "status": "cancelled",
                "why": "released",
                "message": "Your statement was taken out of the user's prompt by their release of the connection: it didn't run and won't.",
                "not_run": [sql],
                "released": [released],
            }));
        }
        if started.elapsed() > wait {
            // Board AN9: the wait ended with no Run. The box goes and the
            // statement leaves the prompt (↑ brings it back); the block
            // says "Not run · no answer". The user's run may have started
            // just now: that outcome wins.
            let ended = cx.update_window(t.window, |_, window, cx| tab.update(cx, |tab, cx| tab.end_request_unanswered(&sql, window, cx))).unwrap_or(false);
            let late = cx.update(|cx| tab.update(cx, |t, _| t.take_ask_outcome_of(step)));
            break late.or(ended.then_some(AskOutcome::NoAnswer));
        }
        sleep(cx, POLL).await;
    };
    match outcome {
        None | Some(AskOutcome::NoAnswer) => {
            cx.update(|cx| {
                AgentSteps::global(cx).update(cx, |s, cx| {
                    s.update(
                        connection,
                        ix,
                        |e| {
                            e.outcome = Some("not run: no answer".into());
                            e.tag = Some(crate::agent_log::ASKED.into());
                            // The real wait (wait_ms, 5 minutes by default).
                            e.waited = Some(wait);
                        },
                        cx,
                    );
                    s.set_state(connection, AgentState::Idle, cx);
                })
            });
            Ok(json!({
                "step": step,
                "status": "not_run",
                "why": "no_answer",
                "message": "The user didn't run it before the wait ended: the request was taken out of their prompt and nothing ran. Ask again if it is still needed.",
                "not_run": [sql],
            }))
        }
        Some(AskOutcome::Declined) => {
            cx.update(|cx| {
                AgentSteps::global(cx).update(cx, |s, cx| {
                    s.update(
                        connection,
                        ix,
                        |e| {
                            e.outcome = Some("declined".into());
                            // Asked, and not run: never "ran" (QA pass 2, 62).
                            e.tag = Some(crate::agent_log::ASKED.into());
                        },
                        cx,
                    );
                    s.set_state(connection, AgentState::Idle, cx);
                })
            });
            Ok(json!({ "step": step, "status": "declined" }))
        }
        Some(AskOutcome::Ran { block, sql, edited }) => {
            cx.update(|cx| {
                super::approval::note_sent(args, cx);
                AgentSteps::global(cx).update(cx, |s, cx| {
                    s.update(
                        connection,
                        ix,
                        |e| {
                            e.block = Some(block);
                            e.tag = None;
                        },
                        cx,
                    )
                });
                // Ran: no outcome word, so the code run that ended on this
                // ask hears it here (its entry's outcome says the rest).
                super::code::step_answered(connection, step, super::code::run::StepEnd::Done, cx);
            });
            // The user's run ends as any run does.
            while cx.update(|cx| tab.read(cx).is_running()) && started.elapsed() <= wait {
                sleep(cx, POLL).await;
            }
            set_state(&tab, AgentState::Idle, cx);
            let out = cx.update(|cx| tab.read(cx).block_by_id(block).map(|b| super::tools::tab_block_json(tab.entity_id(), b, cx)));
            Ok(json!({ "step": step, "status": "ran", "sql": sql, "edited": edited, "block": out }))
        }
    }
}

/// Highlights result rows of a block and/or adds the agent's note.
fn annotate(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    // The user's runs too, in their own terminals (the user asked for it).
    let tab = super::tools::readable_terminal(client, args, t, cx)?;
    show_tab(&tab, t, cx)?;
    let block = match args.get("block") {
        // "last": the terminal's latest block (a batch can't know its id ahead).
        Some(Value::String(s)) if s == "last" => cx.update(|cx| tab.read(cx).blocks().last().map(|b| b.id)).ok_or_else(|| bad_args("block", "the terminal has no blocks yet"))?,
        Some(v) => v.as_u64().ok_or_else(|| bad_args("block", "\"block\" is a block id, or \"last\""))?,
        None => return Err(bad_args("block", "\"block\" is required: a block id from run or read_terminal, or \"last\"")),
    };
    let (rows, note) = rows_and_note(args)?;
    let by = cx.update(|cx| Hub::global(cx).read(cx).client_name(client)).unwrap_or_else(|| "Agent".into());
    let unlit = cx.update(|cx| tab.update(cx, |t, cx| t.annotate(block, rows, note, &by, cx))).map_err(tab_refusal)?;
    let mut out = json!({ "ok": true });
    // Kept, but not in the user's sight: the answer says so.
    if let Some((rows, why)) = unlit {
        out["not_shown"] = json!(rows);
        out["why_not_shown"] = json!(why);
    }
    Ok(out)
}

/// `annotate`'s rows to highlight and note: one of them at least.
fn rows_and_note(args: &Value) -> Result<(Option<Vec<usize>>, Option<String>), AgentError> {
    let rows = match args.get("rows") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => Some(a.iter().map(|v| v.as_u64().map(|n| n as usize).ok_or_else(|| bad_args("rows", "\"rows\" holds 0-based row numbers"))).collect::<Result<Vec<_>, _>>()?),
        Some(_) => return Err(bad_args("rows", "\"rows\" is a list of 0-based row numbers")),
    };
    let note = str_arg(args, "note").map(str::to_string);
    if rows.is_none() && note.is_none() {
        return Err(bad_args("rows", "give \"rows\" to highlight, a \"note\", or both"));
    }
    Ok((rows, note))
}

/// Gives an earlier step its outcome by step number.
fn end_step(connection: uuid::Uuid, step: u32, outcome: &str, cx: &mut AsyncApp) {
    cx.update(|cx| {
        AgentSteps::global(cx).update(cx, |s, cx| {
            if let Some(ix) = s.step_entry(connection, step) {
                s.update(connection, ix, |e| e.outcome = Some(outcome.to_string()), cx);
            }
        })
    });
}

/// The terminal's shared history (decision 6), newest first.
fn history_search(client: ClientId, args: &Value, cx: &mut AsyncApp) -> Res {
    let tab = cx.update(|cx| own_terminal(client, args, cx))?;
    let query = str_arg(args, "query").unwrap_or("").to_string();
    let by = match str_arg(args, "by") {
        // "user" is the user's (RunBy::You); "you" is still understood.
        Some(w) => Some(RunBy::from_word(if w == "user" { "you" } else { w }).ok_or_else(|| bad_args("by", "\"by\" is one of user, agent, assisted, jnana"))?),
        None => None,
    };
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(20).min(200) as usize;
    Ok(cx.update(|cx| {
        let hits = tab.read(cx).shared_history(&query, by, limit, cx);
        let rows: Vec<Value> = hits
            .into_iter()
            .enumerate()
            .map(|(i, h)| json!({ "index": i, "by": super::tools::run_by_word(h.by), "name": h.name, "sql": h.sql, "ok": h.ok, "at": h.at.map(|a| a.to_rfc3339()) }))
            .collect();
        json!({ "history": rows, "hint": "To run one, pass its sql to run with from_history: its index; your line shows it was recalled." })
    }))
}

/// Schemas of the phase 9 tools.
pub fn tool_list() -> Vec<Value> {
    let terminal = json!({ "type": ["integer", "string"], "description": "One of your terminals (its handle like t1, id or title). Default: the latest you opened." });
    vec![
        json!({
            "name": "batch",
            "description": "Runs a script of tool calls in one round trip, in order, each exactly as if called alone (the user sees every step). A step that takes SQL takes its name in its args, as when called alone (optional: Jnana names what you leave out). Use it to chain work without waiting between calls: e.g. run, then annotate its block, then run the next statement. Its run steps are checked first (as check does): a statement outside your access refuses the whole batch before anything runs, with each step's reason. Stops at the first error unless stop_on_error is false (which also skips that look ahead). Tip: preview_ms 0 on run steps skips the input preview.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "steps": {
                        "type": "array",
                        "maxItems": 50,
                        "items": {
                            "type": "object",
                            "properties": { "tool": { "type": "string" }, "args": { "type": "object" } },
                            "required": ["tool"],
                        },
                    },
                    "stop_on_error": { "type": "boolean", "description": "Default true." },
                },
                "required": ["steps"],
            },
        }),
        json!({
            "name": "list_tabs",
            "description": "Every terminal: yours (opened_by you) and the user's own (opened_by the user). You may read, annotate and run in any of them (can_run) under the same rules: reads run at once, each write waits on the write card unless the user always allows your writes, and a read-only connection refuses your writes. Each with handle (t1, t2…: pass it as terminal; files have f1, f2…), session (yours or not yours), idle_for (seconds since its last run ended, from its blocks for a reopened terminal, or since Jnana first listed it when nothing ran yet; 0 while it runs), id, title, connection, whether it runs now, whether the user is typing in its prompt, and its open transaction (as run answers it; writes null with uncounted true when the server holds writes Jnana couldn't count). Also your session token. With resumable: true, also your earlier sessions that no connected agent holds (same client and program, within 15 minutes of their disconnect), with their terminals and files: take one back with resume. saving: autosave's write is pending; unsaved stays true until it lands. A table tab (files, kind table) also has tab_state, uncommitted (a count of its changes) and their transaction. A schema tab (files, kind schema) shows the user one table's columns and keys: it has only its handle, id, title, table and connection, and no tool works in it (use the table tab, describe or relations). An Edit schema tab (files, kind edit_schema) is where the user changes a table's columns and keys: it also has line, which says how many changes wait; no tool edits or applies them (to change a schema, run DDL in your terminal and the user decides).",
            "inputSchema": { "type": "object", "properties": { "resumable": { "type": "boolean", "description": "Also list your sessions you may resume." } } },
        }),
        json!({
            "name": "ask_to_run",
            "description": "Puts a statement in the user's prompt, in their terminal (the one in front, or terminal; with neither and none of yours, Jnana opens one and says opened_terminal), with your reason in a box under it, and waits for the user to run it (maybe edited). Only for when you want the user to run a statement themselves: by default you run your statements yourself with run (reads at once, writes on the write card). The run is the user's (\"assisted\"): your access and Always allow don't apply to it; only the user's own rules do (their read-only; their writes wait for their Commit). Returns status ran with the block (edited: whether the user changed it; when its statement failed, status failed, failed and message say so at the top), or, when the user didn't run it before wait_ms ended, status not_run with why no_answer: the request is taken out of their prompt and nothing ran (ask again if it is still needed). async: true returns a request at once; collect it with wait.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sql": { "type": "string" },
                    "name": super::names::schema(),
                    "reason": { "type": "string", "description": "What it does and why, in one or two sentences." },
                    "terminal": terminal,
                    "wait_ms": { "type": "integer", "description": "Default 300000." },
                    "async": super::requests::async_schema(),
                },
                "required": ["sql", "reason"],
            },
        }),
        json!({
            "name": "annotate",
            "description": "Highlights rows of a block's result and/or adds your note under it, for the user to read: your runs or the user's, in your terminals or the user's (pass terminal). rows are 0-based in result order. Highlighted rows the user can't see lit now are listed as not_shown, with why.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "block": { "type": ["integer", "string"], "description": "A block id, or \"last\" for the latest block (handy in a batch)." },
                    "rows": { "type": "array", "items": { "type": "integer" } },
                    "note": { "type": "string", "description": "What the result means, in one or two sentences." },
                    "terminal": terminal,
                },
                "required": ["block"],
            },
        }),
        json!({
            "name": "history_search",
            "description": "Searches the history you share with the user in a terminal (its history search), newest first, each with who ran it (user, agent, assisted, jnana) and the query's name.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Words that must all appear." },
                    "by": { "type": "string", "enum": ["user", "agent", "assisted", "jnana"] },
                    "limit": { "type": "integer" },
                    "terminal": terminal,
                },
            },
        }),
        json!({
            "name": "bring_to_front",
            "description": "Brings Jnana's window to the front, if the user's preference allows it. When it doesn't come, why_not says why.",
            "inputSchema": { "type": "object", "properties": { "reason": { "type": "string" } }, "required": ["reason"] },
        }),
        json!({
            "name": "resume",
            "description": "Takes your earlier session back after a new connection (your terminals and files come back as yours). session is the token open_terminal or list_tabs gave you; if you lost it, list_tabs with resumable: true lists your sessions no one holds. Works within 15 minutes of your last disconnect, for the same client and program; otherwise refused with no_session. Returns the session's terminals (last block, transaction, transaction_lost when Jnana or the connection closed with one open), files and notes (times are this computer's local time).",
            "inputSchema": { "type": "object", "properties": { "session": { "type": "string" } }, "required": ["session"] },
        }),
        json!({
            "name": "close_terminal",
            "description": "Closes one of your terminals when you no longer need it. Refused with transaction_open while a statement runs there or its transaction is open: commit or roll back first, or pass force: true to stop the run, roll back and close (never honoured on Production). When you close your last terminal and file on a connection, another agent may work there.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "terminal": { "type": "string", "description": "One of your terminals: its handle (t1), id or title (list_tabs gives them)." },
                    "force": { "type": "boolean", "description": "Stop the run and roll the open transaction back, then close. Not on Production." },
                },
                "required": ["terminal"],
            },
        }),
        json!({
            "name": "rename_terminal",
            "description": "Names one of your terminals, so the user can tell what it is for: the tab shows the name at once, without coming to the front, and Activity gets a step. Its handle and id stay; list_tabs says the new title. Refused (nothing changes): a terminal you didn't open, one the user named (the name is theirs), a name another terminal has, an empty or many-line name, one over 60 characters. Returns step, status renamed, from, to, terminal, id and handle.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "terminal": { "type": "string", "description": "One of your terminals: its handle (t1), id or title (list_tabs gives them)." },
                    "name": { "type": "string", "description": "Its new name: one line, at most 60 characters." },
                    "reason": { "type": "string", "description": "Why, shown to the user in Activity." },
                },
                "required": ["terminal", "name", "reason"],
            },
        }),
    ]
}

#[cfg(test)]
mod tests {
    use jnana_db::BringToFront;
    use serde_json::json;

    #[test]
    fn a_transaction_you_cant_run_in_is_the_users() {
        let txn = json!({ "open": true, "writes": 1, "rows_changed": 1, "waits_for_user": true, "next": "wait_transaction", "message": "…" });
        let out = super::users_transaction(txn);
        assert_eq!(out["owner"], "user");
        assert!(out.get("next").is_none() && out.get("waits_for_user").is_none());
        assert_eq!(out["writes"], 1);
        assert_eq!(super::users_transaction(json!({ "open": false })), json!({ "open": false }));
    }

    #[test]
    fn bring_to_front_says_why_it_did_not_come() {
        assert!(super::not_in_front_reason(BringToFront::WhenNeeded).contains("When an agent needs you"));
        assert!(super::not_in_front_reason(BringToFront::Never).contains("Never"));
        assert!(super::not_in_front_reason(BringToFront::WheneverAsked).contains("dialog"));
    }

    /// Phase 14d: each argument check refuses with `bad_args` and names
    /// the argument.
    #[test]
    fn argument_checks_answer_bad_args() {
        use super::super::errors::Code;
        use serde_json::json;
        let hint = |e: super::AgentError| {
            assert_eq!(e.code, Code::BadArgs, "{e}");
            e.hint.unwrap()
        };
        assert_eq!(hint(super::batch_steps(&json!({})).unwrap_err()), "argument: steps");
        assert_eq!(hint(super::batch_steps(&json!({ "steps": [] })).unwrap_err()), "argument: steps");
        // 14c: a step without a name runs; Jnana names it.
        let unnamed = json!({ "steps": [{ "tool": "run", "args": { "sql": "select * from orders", "reason": "r" } }] });
        assert_eq!(super::batch_steps(&unnamed).unwrap().len(), 1);
        let named = json!({ "steps": [{ "tool": "run", "args": { "sql": "select * from orders", "reason": "r", "name": "Orders" } }] });
        assert_eq!(super::batch_steps(&named).unwrap().len(), 1);

        assert_eq!(hint(super::reason_arg(&json!({ "reason": "  " })).unwrap_err()), "argument: reason");
        assert_eq!(hint(super::rows_and_note(&json!({})).unwrap_err()), "argument: rows");
        assert_eq!(hint(super::rows_and_note(&json!({ "rows": "1" })).unwrap_err()), "argument: rows");
        assert_eq!(hint(super::rows_and_note(&json!({ "rows": [1, "x"] })).unwrap_err()), "argument: rows");
        assert_eq!(super::rows_and_note(&json!({ "note": "Look here" })).unwrap(), (None, Some("Look here".to_string())));
    }
}

#[cfg(test)]
mod close_tests {
    use super::super::errors::Code;
    use super::{close_answer, close_refusal, idle_for};
    use serde_json::json;

    /// The user, 16 Dec: ask_to_run is only for when the agent wants the
    /// user to run something, and that run is the user's: no agent
    /// permission applies to it (no write card, no Always allow, no hold).
    /// Board AN: any tab, the user's included, under the same rules; no
    /// agent mode anywhere; an unanswered ask ends as not_run, no_answer.
    #[test]
    fn ask_to_run_is_the_users_run_and_not_the_default_path() {
        let tools = super::tool_list();
        let desc = |name: &str| tools.iter().find(|t| t["name"] == name).and_then(|t| t["description"].as_str()).unwrap_or_default().to_string();
        let ask = desc("ask_to_run");
        assert!(ask.contains("Only for when you want the user to run a statement themselves"), "{ask}");
        assert!(ask.contains("your access and Always allow don't apply to it"), "{ask}");
        assert!(ask.contains("status not_run with why no_answer") && !ask.contains("waiting"), "{ask}");
        let tabs = desc("list_tabs");
        assert!(tabs.contains("You may read, annotate and run in any of them") && !tabs.contains("ask_to_run"), "{tabs}");
        for t in &tools {
            let d = t["description"].as_str().unwrap_or_default();
            assert!(!d.contains("agent mode"), "{}: {d}", t["name"]);
        }
    }

    #[test]
    fn list_tabs_says_each_tab_s_kind() {
        assert_eq!(super::file_kind(true), "table");
        assert_eq!(super::file_kind(false), "query");
    }

    /// Closing a terminal with an approval waiting lists its request.
    #[test]
    fn close_lists_the_cancelled_requests() {
        let out = close_answer("Oracle 2", false, Some(vec!["r1".into()]));
        assert_eq!((out["cancelled_approval"].as_bool(), out["cancelled_requests"][0].as_str()), (Some(true), Some("r1")));
        let plain = close_answer("Oracle 2", true, None);
        assert!(plain.get("cancelled_requests").is_none());
        assert_eq!(plain["rolled_back"], true);
    }

    /// A batch step that the user declined (or that never ran) fails the
    /// batch, marked not_run.
    #[test]
    fn a_step_that_never_ran_fails_the_batch() {
        let declined = json!({ "status": "declined", "message": "The user chose Deny" });
        assert!(super::step_failed(&declined) && super::not_run(&declined));
        for status in ["running", "declined", "no_answer"] {
            assert!(super::step_failed(&json!({ "status": status })), "{status}");
        }
        let errored = json!({ "status": "error", "blocks": [{ "error": { "code": "db_error" } }] });
        assert!(super::step_failed(&errored) && !super::not_run(&errored));
        let fine = json!({ "status": "ok", "blocks": [{ "error": null }] });
        assert!(!super::step_failed(&fine));
    }

    /// The user's rule: a step that waits at a confirmation (or that they
    /// declined) ends the batch, even with stop_on_error false; a step
    /// that ran with nothing left behind doesn't.
    #[test]
    fn a_step_waiting_for_the_user_ends_the_batch() {
        assert!(super::step_stops_batch(&json!({ "request": "r3", "status": "needs_user", "pending": true })));
        assert!(super::step_stops_batch(&json!({ "status": "declined", "not_run": ["SELECT 1;"] })));
        assert!(super::step_stops_batch(&json!({ "status": "confirmed", "not_run": ["SELECT 1;"] })), "statements left behind");
        assert!(super::step_waits(&json!({ "status": "no_answer" })));
        assert!(!super::step_stops_batch(&json!({ "status": "confirmed", "not_run": [] })));
        assert!(!super::step_stops_batch(&json!({ "status": "ok", "blocks": [] })));
    }

    /// 14k: close_terminal is refused while a statement runs or a
    /// transaction is open, unless force; force never on Production.
    #[test]
    fn close_terminal_refuses_a_running_or_open_terminal_unless_forced() {
        assert!(close_refusal("t1", false, None, false, false).is_ok(), "idle: closes");
        assert!(close_refusal("t1", false, None, false, true).is_ok(), "idle on Production: closes");
        let open = close_refusal("t1", false, Some(2), false, false).unwrap_err();
        assert_eq!(open.code, Code::TransactionOpen);
        assert_eq!(open.message, "t1 wasn't closed: its transaction is open (2 writes)");
        assert!(open.hint.as_deref().is_some_and(|h| h.contains("force: true")));
        assert_eq!(close_refusal("t1", true, None, false, false).unwrap_err().code, Code::TransactionOpen, "running");
        assert!(close_refusal("t1", true, Some(1), true, false).is_ok(), "forced");
        let prod = close_refusal("t1", false, Some(1), true, true).unwrap_err();
        assert_eq!(prod.code, Code::TransactionOpen, "force is never honoured on Production");
        assert!(prod.hint.as_deref().is_some_and(|h| h.contains("Production")));
        let read_only = close_refusal("t1", false, Some(0), false, false).unwrap_err();
        assert_eq!(read_only.message, "t1 wasn't closed: its transaction is open (0 writes: ROLLBACK or force-close loses nothing)");
        let uncounted = close_refusal("t1", false, Some(super::UNCOUNTED), false, false).unwrap_err();
        assert_eq!(uncounted.message, "t1 wasn't closed: its transaction is open (writes not counted)");
    }

    #[test]
    fn idle_for_counts_seconds_since_the_last_run() {
        let now = chrono::Local::now();
        assert_eq!(idle_for(true, Some(now - chrono::Duration::seconds(30)), now), json!(0), "running");
        assert_eq!(idle_for(false, Some(now - chrono::Duration::seconds(30)), now), json!(30));
        assert_eq!(idle_for(false, None, now), serde_json::Value::Null, "nothing known");
    }
}
