//! How a code run ends and what the agent is told of it: stopping a run
//! (the user's Stop, the agent leaving, a release, a limit, Jnana quitting),
//! the sandbox's end (`finish`: the answer, the record, the tabs), the open
//! transactions the run leaves, what a run that ended while the agent was
//! away says on `resume`, and the stored record's account of a quit.
//!
//! Not here: counting or wording how the steps ended (`step_ends.rs`), the
//! `paused` answer while it runs (`waiting.rs`), the head's status words
//! (`status.rs`).

use chrono::{Local, Utc};
use gpui_kit::{App, AppContext as _};
use jnana_codemode::{Finished, LimitKind, RunOutcome as Outcome, StopBy};
use jnana_db::CodeRunId;
use jnana_db::agents::code_runs::{RunOutcome, StoppedBy};
use jnana_query::QueryTab;
use jnana_terminal::AskOutcome;
use serde_json::{Value, json};
use uuid::Uuid;

use super::run::{CodeRuns, Ended, Run, RunsEvent, StepEnd};
use super::step_ends::{cancels_message, cancels_words, failures, user_ended};
use super::store;
use crate::agents::requests::Request;
use crate::agents::{ClientId, Hub, Target};

/// Stops run `id` (`by`): the sandbox stops at once; in its terminals the
/// running statement is cancelled and what waits for the user closes; in
/// its tabs the strip and a delete card go.
pub fn stop_run(id: CodeRunId, by: StoppedBy, cx: &mut App) {
    if record_only(by) {
        jnana_report::fault(jnana_report::Fault::CodeStopReason);
        debug_assert!(false, "{by:?} is read from a stored record, never a stop made now");
        return;
    }
    let stop =CodeRuns::global(cx).update(cx, |r, _| {
        let run = r.get_mut(id)?;
        if !run.is_live() || run.stopping.is_some() {
            return None;
        }
        run.stopping = Some(by);
        let sandbox = match by {
            StoppedBy::User | StoppedBy::Released => StopBy::User,
            StoppedBy::AgentLeft | StoppedBy::AgentStopped => StopBy::Agent,
            StoppedBy::Jnana => StopBy::Jnana,
            // Refused above: only a stored record carries these.
            StoppedBy::AgentLegacy | StoppedBy::Unknown => return None,
            StoppedBy::Limit => StopBy::Limit(LimitKind::WholeRun),
        };
        if let Some(h) = &run.handle {
            h.stop(sandbox);
        }
        Some(())
    });
    if stop.is_some() {
        // What has already gone to a server, noted before the stop reaches
        // it: the answers say what happened to it, never that nothing ran.
        let run = id.to_string();
        CodeRuns::global(cx).update(cx, |r, cx| {
            if let Some(r) = r.get_mut(id) {
                r.handed_over = r
                    .terminals
                    .iter()
                    .filter_map(|w| Some((w.clone(), w.upgrade()?.read(cx).sent_of_run(&run)?)))
                    .collect();
            }
        });
        end_in_tabs(id, true, Some(by), cx);
    }
}

/// What became of each statement already sent when the run was stopped:
/// ran, cancelled by the server, failed, or not known yet.
pub(super) fn handed_over_json(id: CodeRunId, cx: &App) -> Vec<Value> {
    let Some(runs) = CodeRuns::try_global(cx) else { return Vec::new() };
    let Some(run) = runs.read(cx).get(id) else { return Vec::new() };
    run.handed_over
        .iter()
        .filter_map(|(tab, block)| {
            let tab = tab.upgrade()?;
            let t = tab.read(cx);
            let b = t.block_by_id(*block)?;
            let outcome = match b.mark {
                _ if t.outcome_unknown(*block) => "not known",
                jnana_terminal::Mark::Running => "not known yet",
                jnana_terminal::Mark::Ok => "ran",
                jnana_terminal::Mark::Cancelled => "cancelled by the server",
                jnana_terminal::Mark::Refused => "not sent",
                jnana_terminal::Mark::Error => "failed",
            };
            Some(json!({ "terminal": t.title().to_string(), "block": block, "outcome": outcome, "rows_changed": b.rows_changed() }))
        })
        .collect()
}

/// A stopped run's answer brought up to date once the servers have answered
/// its cancels: what was handed over, and the transaction left open.
pub(super) fn say_after_stop(answer: &mut Value, id: CodeRunId, cx: &App) {
    let handed = handed_over_json(id, cx);
    if !handed.is_empty() {
        answer["handed_over"] = json!(handed);
    }
    let open = open_transactions(id, cx);
    let left = !open.is_empty();
    if let Some(o) = answer.as_object_mut() {
        o.remove("transaction");
        o.remove("transactions");
    }
    with_transactions(answer, open);
    if left
        && let Some(message) = answer.get("message").and_then(Value::as_str)
        && !message.contains("transaction")
    {
        let message = format!("{message}. A transaction is still open and nothing in it is saved: see transaction; COMMIT or ROLLBACK ends it.");
        answer["message"] = json!(message);
    }
}

/// Whether a statement handed over before the stop has still to end.
pub(super) fn handed_over_running(id: CodeRunId, cx: &App) -> bool {
    handed_over_json(id, cx).iter().any(|h| h["outcome"] == "not known yet")
}

/// Who cancelled a statement the run's end cut off, in the run's own `by`
/// words; an error in the agent's code (`None`) is the agent's.
///
/// `None` for the values only a stored record carries (`AgentLegacy`:
/// which of the agent's two it was is unknown; `Unknown`: a later build's
/// value): no live stop has them ([`stop_run`] refuses them), and a stop
/// nobody is known to have made is attributed to nobody.
pub(crate) fn cancelled_by_word(by: Option<StoppedBy>) -> Option<&'static str> {
    match by {
        Some(StoppedBy::User | StoppedBy::Released) => Some("user"),
        Some(StoppedBy::AgentLeft | StoppedBy::AgentStopped) | None => Some("agent"),
        Some(StoppedBy::Limit) => Some("limit"),
        Some(StoppedBy::Jnana) => Some("jnana"),
        Some(StoppedBy::AgentLegacy | StoppedBy::Unknown) => None,
    }
}

/// Only a stored record carries these: never a stop made now.
fn record_only(by: StoppedBy) -> bool {
    matches!(by, StoppedBy::AgentLegacy | StoppedBy::Unknown)
}

/// The run's tags come off its terminals and tabs; `cancel`: what of it
/// runs or waits there ends too (Stop, a leave, a limit, a release), and a
/// statement it cancels says who did (`by`).
fn end_in_tabs(id: CodeRunId, cancel: bool, by: Option<StoppedBy>, cx: &mut App) {
    let Some((terminals, files, agent)) = CodeRuns::global(cx)
        .read(cx)
        .get(id)
        .map(|r| (r.terminals.iter().filter_map(|w| w.upgrade()).collect::<Vec<_>>(), r.files.iter().filter_map(|w| w.upgrade()).collect::<Vec<_>>(), r.agent.clone()))
    else {
        return;
    };
    let run = id.to_string();
    let window = cx.try_global::<CodeTarget>().map(|t| t.0);
    // Phase 23: who the statement it cuts off says stopped it. Nobody is
    // only a stored record's (never a live stop): nothing is cut off then.
    let cancelled = cancelled_by(by, agent);
    debug_assert!(cancelled.is_some() || !cancel, "a live stop always has a stopper");
    let cancel = cancel && cancelled.is_some();
    let cancelled = cancelled.unwrap_or(jnana_db::CancelledBy::Jnana);
    let word = cancelled_by_word(by).unwrap_or_default();
    for tab in terminals {
        if cancel && let Some(window) = window {
            let tab2 = tab.clone();
            let run = run.clone();
            let cancelled = cancelled.clone();
            let _ = cx.update_window(window, move |_, window, cx| {
                let ended = tab2.update(cx, |t, cx| t.end_code_run_by(&run, cancelled, window, cx));
                if let Some(block) = ended.cancelled {
                    crate::agents::tools::remember_stop_by(tab2.entity_id(), block, word, cx);
                }
            });
        }
        tab.update(cx, |t, _| {
            t.set_code_run_step(None);
            t.set_code_step_ref(None);
        });
    }
    for f in files {
        let cancelled = cancelled.clone();
        f.update(cx, |f, cx| {
            f.set_agent_note(None);
            f.set_code_run_step(None, cx);
            if cancel {
                f.cancel_delete_ask(cx);
                // Phase 23: a run_file statement the run started stops with
                // it, never running on with no sign of the run left; the
                // row names who ended the run. A run the user started in
                // the same tab is theirs and carries on.
                if f.is_agent_run() {
                    f.cancel_by(cancelled, cx);
                }
            }
        });
    }
}

/// Who stopped a statement a code run's end cut off (phase 23,
/// `CancelledBy`): the user's Stop or Release is the user's; a limit or a
/// quit is Jnana's; the agent's leaving, or an error in its own code
/// (`None`), the agent's, by the name the run began under (`agent`): a clean
/// leave ends its session before the run is stopped, so the session can't be
/// asked.
/// `None` for a stored record's values only (`AgentLegacy`, `Unknown`):
/// nobody is known to have stopped it, so nobody is named.
fn cancelled_by(by: Option<StoppedBy>, agent: String) -> Option<jnana_db::CancelledBy> {
    Some(match by {
        Some(StoppedBy::User | StoppedBy::Released) => jnana_db::CancelledBy::User,
        Some(StoppedBy::Jnana | StoppedBy::Limit) => jnana_db::CancelledBy::Jnana,
        Some(StoppedBy::AgentLegacy | StoppedBy::Unknown) => return None,
        Some(StoppedBy::AgentLeft | StoppedBy::AgentStopped) | None => jnana_db::CancelledBy::Agent(agent.into()),
    })
}

/// The window code runs act in, for ending them in their terminals.
pub(super) struct CodeTarget(pub(super) gpui_kit::AnyWindowHandle);
impl gpui_kit::Global for CodeTarget {}

/// Steps still open when the run ends did not run: not_run.
pub(super) fn cut_off_steps(run: &mut Run) {
    for s in run.steps.iter_mut().filter(|s| s.end.is_none()) {
        s.end = Some(StepEnd::Cancelled);
    }
}

/// The requests of run `id`'s steps that still wait for the user: each
/// step's number and its request.
fn unanswered_requests(id: CodeRunId, cx: &App) -> Vec<(u32, String)> {
    let Some(runs) = CodeRuns::try_global(cx) else { return Vec::new() };
    let Some(run) = runs.read(cx).get(id) else { return Vec::new() };
    run.steps
        .iter()
        .filter(|s| s.end == Some(StepEnd::Waiting) && matches!(s.tool.as_str(), "run" | "ask_to_run" | "table_edit"))
        .filter_map(|s| Some((s.n, s.error.as_ref()?.get("request")?.as_str()?.to_string())))
        // One already sent goes on, and one already answered says its own.
        .filter(|(_, request)| Hub::try_global(cx).is_some_and(|h| h.read(cx).requests.get(request).is_some_and(|r| r.done.is_none() && !r.sent && unsent(r, cx).0 == "not_run")))
        .collect()
}

/// A request open and not sent, as the code ends: its statement will not
/// run, unless the user has just answered it (the terminal takes an ask out
/// as it is answered, before the call has read the answer).
fn unsent(r: &Request, cx: &App) -> (&'static str, &'static str) {
    if let Some((tab, sql)) = &r.asked
        && let Some(tab) = tab.upgrade()
    {
        let tab = tab.read(cx);
        let waits = tab.ask().is_some_and(|a| a.asked.trim() == sql.trim());
        // Only a Run may have sent it: one taken out otherwise (no answer,
        // its connection closing, Don't run) did not.
        if !waits && matches!(tab.ask_outcome(), Some(AskOutcome::Ran { .. })) {
            return ("answered", "It was answered as the script ended; wait { request } has the answer.");
        }
    }
    ("not_run", ENDED_WITH_CODE)
}

/// The words for a request that ended with its code.
const ENDED_WITH_CODE: &str = "It didn't get as far as being sent before the script ended, and won't run. In code, call the tool without async: true and await it, so the code waits for the user before it returns.";

/// What a `pending` request in the code's answer is by now: ended with the
/// code, over and waiting to be collected, or sent and still running.
/// `None`: not a write's request, left as it says.
fn request_now(request: &str, cx: &App) -> Option<Value> {
    let r = Hub::try_global(cx)?.read(cx).requests.get(request)?;
    if !matches!(r.tool.as_str(), "run" | "ask_to_run" | "table_edit") {
        return None;
    }
    // "Sent" only where it is known to have been: everything else, whatever
    // it waited on, is not said to run.
    let (status, message) = match &r.done {
        None if !r.sent => {
            let (status, words) = unsent(r, cx);
            (status, words.to_string())
        }
        None => ("running", "It was sent and still runs: whether it ran isn't known yet. wait { request } has its answer; what it writes is uncommitted in the open transaction.".to_string()),
        Some(answer) => {
            let status = answer.as_ref().ok().and_then(|v| v.get("status")).and_then(Value::as_str).unwrap_or("done");
            let open = answer.as_ref().ok().is_some_and(|v| v["transaction"]["open"] == json!(true));
            let kept = if open { " What it changed is not committed: it is in the open transaction." } else { "" };
            (status, format!("It is over: wait {{ request }} has its answer.{kept}"))
        }
    };
    Some(json!({ "request": request, "status": status, "message": message }))
}

/// Every request `answer`'s result still holds as pending.
fn pending_in(v: &Value, found: &mut Vec<String>) {
    if v.get("status").and_then(Value::as_str) == Some("pending")
        && let Some(request) = v.get("request").and_then(Value::as_str)
    {
        found.push(request.to_string());
    }
    match v {
        Value::Array(a) => a.iter().for_each(|v| pending_in(v, found)),
        Value::Object(o) => o.values().for_each(|v| pending_in(v, found)),
        _ => {}
    }
}

/// Wherever the code's result still holds a request as pending, it says what
/// is true of it now; the answer's message names those that ended with the
/// code (`left`, and any found there).
fn say_ended_with_the_code(answer: &mut Value, mut left: Vec<String>, cx: &App) {
    fn rewrite(v: &mut Value, now: &[(String, Value)]) {
        let pending = v.get("status").and_then(Value::as_str) == Some("pending");
        let request = v.get("request").and_then(Value::as_str);
        if let Some((_, is)) = now.iter().find(|(r, _)| pending && Some(r.as_str()) == request) {
            *v = is.clone();
            return;
        }
        match v {
            Value::Array(a) => a.iter_mut().for_each(|v| rewrite(v, now)),
            Value::Object(o) => o.values_mut().for_each(|v| rewrite(v, now)),
            _ => {}
        }
    }
    let mut held = Vec::new();
    if let Some(result) = answer.get("result") {
        pending_in(result, &mut held);
    }
    let now: Vec<(String, Value)> = held.into_iter().filter_map(|r| request_now(&r, cx).map(|is| (r, is))).collect();
    for (request, is) in &now {
        if is["status"] == "not_run" && !left.contains(request) {
            left.push(request.clone());
        }
    }
    if let Some(result) = answer.get_mut("result") {
        rewrite(result, &now);
    }
    if left.is_empty() {
        return;
    }
    let said = format!(
        "{} had not been sent when the code ended, and won't run. In code, call the tool without async: true and await it, so the code waits for the user before it returns.",
        if left.len() == 1 { format!("Request {}", left[0]) } else { format!("Requests {}", left.join(", ")) }
    );
    answer["message"] = match answer.get("message").and_then(Value::as_str) {
        Some(before) => json!(format!("{before} {said}")),
        None => json!(said),
    };
}

/// The sandbox ended run `id`: its answer, its record, its tabs.
pub(super) fn finish(id: CodeRunId, f: Finished, _t: &Target, cx: &mut App) {
    let connected = |client: ClientId, cx: &App| Hub::try_global(cx).is_some_and(|h| h.read(cx).client_name(client).is_some());
    // QA pass 3: a step the end cut off (Stop, an error, a limit) never
    // finished: it counts not_run, so `steps.not_run` agrees with the
    // answer's `not_run` list and `not_done`.
    CodeRuns::global(cx).update(cx, |r, _| {
        if let Some(run) = r.get_mut(id) {
            cut_off_steps(run);
        }
    });
    // Requests the code left on a card close with it: counted not_run, and
    // never said to be pending.
    let left = unanswered_requests(id, cx);
    CodeRuns::global(cx).update(cx, |r, _| {
        if let Some(run) = r.get_mut(id) {
            for s in run.steps.iter_mut().filter(|s| left.iter().any(|(n, _)| *n == s.n)) {
                s.end = Some(StepEnd::Cancelled);
                s.error = None;
            }
        }
    });
    let Some((mut answer, by, outcome, record, cancel)) = CodeRuns::global(cx).read(cx).get(id).map(|run| ended(run, &f, connected(run.client, cx))) else { return };
    say_ended_with_the_code(&mut answer, left.into_iter().map(|(_, request)| request).collect(), cx);
    // A transaction the run left open is said, as on `run` (ending the run
    // never commits or rolls back by itself).
    with_transactions(&mut answer, open_transactions(id, cx));
    let handed = handed_over_json(id, cx);
    if !handed.is_empty() {
        answer["handed_over"] = json!(handed);
    }
    let at = Local::now();
    // QA run 24: the code returned while a statement it started in a file
    // tab still runs (run_file answered `running`). The code finished; the
    // work didn't. The head says so until those statements end, and only
    // then what the code's end was ("Completed", …). A stop cuts them off
    // (end_in_tabs below), so only an end the code reached itself waits.
    let still: Vec<(gpui_kit::Entity<QueryTab>, String)> = if cancel || by.is_some() {
        Vec::new()
    } else {
        CodeRuns::global(cx)
            .read(cx)
            .get(id)
            .map(|run| run.files.iter().filter_map(|w| w.upgrade()).filter(|f| f.read(cx).is_agent_run()).map(|f| { let t = f.read(cx).title().to_string(); (f, t) }).collect())
            .unwrap_or_default()
    };
    let watching: Vec<gpui_kit::Subscription> = still
        .iter()
        .map(|(file, _)| {
            cx.subscribe(file, move |file, e: &jnana_query::QueryTabEvent, cx| {
                if matches!(e, jnana_query::QueryTabEvent::RunningChanged) && !file.read(cx).is_running() {
                    statements_ended(id, &file, cx);
                }
            })
        })
        .collect();
    CodeRuns::global(cx).update(cx, |r, cx| {
        if let Some(run) = r.get_mut(id) {
            if let Some(w) = run.waits.last_mut().filter(|w| w.1.is_none()) {
                w.1 = Some(at);
            }
            for s in run.steps.iter_mut().filter(|s| s.ended.is_none()) {
                s.ended = Some(at);
                s.waits_for = None;
            }
            run.still_running = still.iter().map(|(f, t)| (f.downgrade(), t.clone())).collect();
            run.watching = watching;
            let outcome = match run.still_running_words() {
                Some(w) => {
                    run.final_words = Some(outcome);
                    format!("Code finished · {w}")
                }
                None => outcome,
            };
            run.ended = Some(Ended { at, answer, stopped_by: by, outcome });
            run.handle = None;
        }
        cx.emit(RunsEvent::Ended(id));
        cx.notify();
    });
    end_in_tabs(id, cancel, by, cx);
    if let Some(store) = store(cx)
        && let Err(e) = store.end_run(id, record, Utc::now())
    {
        log::warn!("agents: code run {id}: {e}");
    }
    cx.refresh_windows();
}

/// The statements run `id` started in `file` ended after its code had
/// returned: the head drops "still running" for that tab, and once none
/// runs, says what the code's end was.
fn statements_ended(id: CodeRunId, file: &gpui_kit::Entity<QueryTab>, cx: &mut App) {
    let Some(runs) = CodeRuns::try_global(cx) else { return };
    let gone = file.downgrade();
    runs.update(cx, |r, cx| {
        let Some(run) = r.get_mut(id) else { return };
        let before = run.still_running.len();
        run.still_running.retain(|(w, _)| *w != gone);
        if run.still_running.len() == before {
            return;
        }
        let words = match run.still_running_words() {
            Some(w) => format!("Code finished · {w}"),
            None => {
                run.watching.clear();
                run.final_words.take().unwrap_or_else(|| "Completed".into())
            }
        };
        if let Some(e) = run.ended.as_mut() {
            e.outcome = words;
        }
        cx.emit(RunsEvent::Ended(id));
        cx.notify();
    });
    cx.refresh_windows();
}

/// For the headless tests (QA run 24): run `id`'s code returned while
/// statements it started in `file` still run, as `finish` records it.
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn code_returned_while_running_for_test(id: u64, file: &gpui_kit::Entity<QueryTab>, cx: &mut App) {
    let title = file.read(cx).title().to_string();
    let watch = {
        let id = CodeRunId(id);
        cx.subscribe(file, move |file, e: &jnana_query::QueryTabEvent, cx| {
            if matches!(e, jnana_query::QueryTabEvent::RunningChanged) && !file.read(cx).is_running() {
                statements_ended(id, &file, cx);
            }
        })
    };
    CodeRuns::global(cx).update(cx, |r, cx| {
        let Some(run) = r.runs.iter_mut().find(|run| run.id.0 == id) else { return };
        run.still_running = vec![(file.downgrade(), title)];
        run.watching = vec![watch];
        run.final_words = Some("Completed".into());
        let words = format!("Code finished · {}", run.still_running_words().unwrap_or_default());
        run.ended = Some(Ended { at: Local::now(), answer: json!({ "status": "completed" }), stopped_by: None, outcome: words });
        cx.notify();
    });
}

/// The transactions open in run `id`'s terminals now, each with its
/// terminal's name (`transaction_of`'s words: writes, rows, who commits,
/// `next`).
fn open_transactions(id: CodeRunId, cx: &App) -> Vec<Value> {
    let Some(runs) = CodeRuns::try_global(cx) else { return Vec::new() };
    let terminals: Vec<_> = runs.read(cx).get(id).map(|r| r.terminals.iter().filter_map(|w| w.upgrade()).collect()).unwrap_or_default();
    terminals
        .iter()
        .filter_map(|tab| {
            let t = tab.read(cx);
            let mut txn = crate::agents::tools::transaction_in(t, cx)?;
            if txn.get("open").and_then(Value::as_bool) != Some(true) {
                return None;
            }
            txn["terminal"] = json!(t.title().to_string());
            // Never in the user's own terminal: there is no wait to call.
            if txn.get("next").is_none() && t.agent_name().is_some() {
                txn["next"] = json!("wait_transaction");
            }
            Some(txn)
        })
        .collect()
}

/// An answer with the transactions the run left open: one in
/// `transaction`, more in `transactions` too; nothing when none is open.
pub(crate) fn with_transactions(answer: &mut Value, open: Vec<Value>) {
    let Some(o) = answer.as_object_mut() else { return };
    match open.len() {
        0 => {}
        1 => {
            o.insert("transaction".into(), open.into_iter().next().unwrap_or(Value::Null));
        }
        _ => {
            o.insert("transaction".into(), open[0].clone());
            o.insert("transactions".into(), Value::Array(open));
        }
    }
}

/// The answer for a run the sandbox ended, who stopped it, its outcome in
/// words, its record, and whether what is left of it must be cancelled.
pub(super) fn ended(run: &Run, f: &Finished, connected: bool) -> (Value, Option<StoppedBy>, String, RunOutcome, bool) {
    let mut answer = serde_json::Map::new();
    answer.insert("run".into(), json!(run.id.to_string()));
    let logs = f.outcome.logs();
    let last = run.steps.len();
    let after = |n: usize| if n == 0 { "None of the code's steps ran.".to_string() } else { format!("The code after step {n} did not run.") };
    let (by, outcome, record, cancel) = match &f.outcome {
        Outcome::Completed { result, result_note, .. } => {
            // QA Run 11 (a4): the code ran to its end, but a statement in
            // it failed or was refused: never a plain "completed".
            // One rule for every answer: "failed" when every step failed,
            // "completed_with_errors" when only some did.
            let failed = failures(run);
            // QA Run 12: the user's own cancel (Esc, Cancel) is never the
            // agent's error: "completed_with_cancels", its steps listed as
            // "cancelled" in steps.not_done. With a failure too, the run
            // is completed_with_errors and not_done tells each apart.
            let stopped = cancels_words(run);
            match (&failed, &stopped) {
                (Some(f), _) => {
                    answer.insert("status".into(), json!(if f.all() { "failed" } else { "completed_with_errors" }));
                    answer.insert("failed".into(), json!(f.failed));
                    answer.insert("message".into(), json!(f.message));
                }
                (None, Some((n, _))) => {
                    answer.insert("status".into(), json!("completed_with_cancels"));
                    answer.insert("cancelled".into(), json!(n));
                    answer.insert("message".into(), json!(cancels_message(run)));
                }
                (None, None) => {
                    answer.insert("status".into(), json!("completed"));
                }
            }
            answer.insert("result".into(), result.clone());
            if let Some(note) = result_note {
                answer.insert("result_note".into(), json!(note));
            }
            // AGL9: the run's outcome in the run line's words.
            let words = match (&failed, &stopped) {
                (Some(f), _) => f.outcome_words(),
                (None, Some((_, w))) => format!("Completed · {w}"),
                (None, None) => "Completed".to_string(),
            };
            (None, words, RunOutcome::Completed, false)
        }
        Outcome::Error { error, .. } => {
            // The sandbox failed on its own account, not the agent's code.
            if error.code == "internal" {
                jnana_report::fault(jnana_report::Fault::CodeSandbox);
            }
            answer.insert("status".into(), json!("error"));
            answer.insert("error".into(), serde_json::to_value(error).unwrap_or(Value::Null));
            answer.insert("not_run".into(), json!([after(last)]));
            // The user's Cancel or Esc ended it (its step threw): said as
            // theirs, never "Error" (QA pass 2, c14).
            let words = match user_ended(run, &error.code) {
                Some(tail) => format!("Ended: {tail}"),
                None => "Error".to_string(),
            };
            (None, words, RunOutcome::Error { message: Some(error.message.clone()) }, true)
        }
        Outcome::Stopped { by, message, hint, during, .. } => {
            let app_by = run.stopping.unwrap_or(match by {
                StopBy::User => StoppedBy::User,
                // The sandbox's own agent stop: the run's client is gone.
                StopBy::Agent => StoppedBy::AgentLeft,
                StopBy::Limit(_) => StoppedBy::Limit,
                StopBy::Jnana => StoppedBy::Jnana,
            });
            let (word, words, said) = match app_by {
                StoppedBy::User => ("user", "Stopped by you".to_string(), format!("The user stopped code run {}", run.id)),
                StoppedBy::Released => ("user", "Ended: you released the connection".to_string(), "The user released the connection; the code run ended".to_string()),
                StoppedBy::AgentStopped => ("agent", format!("Stopped by {}", run.agent), format!("You stopped code run {}", run.id)),
                StoppedBy::AgentLeft if connected => ("agent", format!("Stopped by {}", run.agent), format!("You stopped code run {}", run.id)),
                StoppedBy::AgentLeft => ("agent", format!("Stopped: {} left", run.agent), format!("Code run {} stopped: you left", run.id)),
                // A stored record's: which of the two is unknown, so nobody
                // is named.
                StoppedBy::AgentLegacy => ("agent", "Stopped".to_string(), format!("Code run {} stopped", run.id)),
                StoppedBy::Limit => ("limit", "Stopped at a limit".to_string(), message.clone().unwrap_or_else(|| "A limit stopped the code run".to_string())),
                StoppedBy::Jnana => ("jnana", "Stopped: Jnana quit".to_string(), "Jnana quit while the code ran".to_string()),
                // Only read from a later build's record; never a live stop.
                // Nobody is known to have stopped it: attributed to nobody.
                StoppedBy::Unknown => ("unknown", "Stopped".to_string(), format!("Code run {} stopped", run.id)),
            };
            answer.insert("status".into(), json!("stopped"));
            answer.insert("by".into(), json!(word));
            answer.insert("message".into(), json!(said));
            if let Some(h) = hint {
                answer.insert("hint".into(), json!(h));
            }
            let mut not_run = Vec::new();
            match during {
                Some(d) => {
                    // Never "nothing ran" of a statement already sent.
                    if run.handed_over.is_empty() {
                        not_run.push(json!(format!("Step {} ({}) was cancelled; nothing of it ran unless its block says so.", d.step, d.tool)));
                    } else {
                        answer.insert("message".into(), json!(format!("{said}. Step {} had already sent its statement to the server: see handed_over.", d.step)));
                    }
                    not_run.push(json!(after(d.step as usize)));
                }
                None => not_run.push(json!(after(last))),
            }
            answer.insert("not_run".into(), Value::Array(not_run));
            let detail = message.clone().filter(|_| app_by == StoppedBy::Limit);
            (Some(app_by), words, RunOutcome::Stopped { by: app_by, detail }, true)
        }
    };
    if !logs.is_empty() {
        answer.insert("logs".into(), json!(logs));
    }
    answer.insert("steps".into(), run.steps_json());
    (Value::Object(answer), by, outcome, record, cancel)
}

/// The agent's client left: its run stops at once (decision 11).
pub(in crate::agents) fn client_left(client: ClientId, cx: &mut App) {
    let ids: Vec<CodeRunId> = CodeRuns::try_global(cx).map(|r| r.read(cx).live().filter(|r| r.client == client).map(|r| r.id).collect()).unwrap_or_default();
    for id in ids {
        stop_run(id, StoppedBy::AgentLeft, cx);
    }
}

/// The user released `connection`: runs working there end.
pub(in crate::agents) fn connection_released(connection: Uuid, cx: &mut App) {
    let ids: Vec<CodeRunId> = CodeRuns::try_global(cx).map(|r| r.read(cx).live_on(connection).iter().map(|r| r.id).collect()).unwrap_or_default();
    for id in ids {
        stop_run(id, StoppedBy::Released, cx);
    }
}

/// Jnana quits: every live run ends `stopped`, `by: "jnana"` (decision 13).
pub fn quit(cx: &mut App) {
    let ids: Vec<CodeRunId> = CodeRuns::try_global(cx).map(|r| r.read(cx).live().map(|r| r.id).collect()).unwrap_or_default();
    let store = store(cx);
    for id in ids {
        // What ran when Jnana quit, kept with the record so `resume` after
        // the restart can say it ("step 4 (run) was running; 3 steps done").
        let detail = CodeRuns::try_global(cx).and_then(|r| r.read(cx).get(id).map(quit_detail));
        stop_run(id, StoppedBy::Jnana, cx);
        if let Some(store) = &store {
            let _ = store.end_run(id, RunOutcome::Stopped { by: StoppedBy::Jnana, detail }, Utc::now());
        }
    }
}

/// The record's detail for a run Jnana quit during: the step running then
/// and how many had ended.
pub(crate) fn quit_detail(run: &Run) -> String {
    let ended = run.steps.iter().filter(|s| s.ended.is_some()).count();
    let ended = if ended == 1 { "1 step had ended".to_string() } else { format!("{ended} steps had ended") };
    match run.current() {
        Some(s) => format!("step {} ({}) was running; {ended}", s.n, s.tool),
        None => format!("no step was running; {ended}"),
    }
}

/// `resume`'s `code_runs` (decision 13): the session's runs that ended
/// while the agent was away and whose end it never got, oldest first. A
/// run of this Jnana gives its answer as it was made (`stopped` with `by`,
/// `not_run`, `steps`); one Jnana's quit ended before this start gives what
/// the record keeps: who, when, the step running then, and what did not
/// run. Each is told once.
pub(crate) fn told_on_resume(token: &str, cx: &mut App) -> Vec<Value> {
    let mut out = Vec::new();
    let mut known = std::collections::HashSet::new();
    if let Some(runs) = CodeRuns::try_global(cx) {
        runs.update(cx, |r, _| {
            for run in r.runs.iter_mut().filter(|r| r.session == token) {
                known.insert(run.id);
                if let Some(e) = run.ended.as_ref().filter(|_| !run.told) {
                    let mut v = e.answer.clone();
                    v["ended_at"] = json!(e.at.to_rfc3339());
                    out.push(v);
                    run.told = true;
                }
            }
        });
    }
    let already: Vec<CodeRunId> = cx.default_global::<ToldOnResume>().0.iter().copied().collect();
    let Some(store) = store(cx) else { return out };
    // Of an earlier start, only the session's last run (one at a time per
    // session, decision 30): older ones it heard of then.
    let last = store.runs().into_iter().rev().find(|e| e.session == token && !known.contains(&e.run));
    if let Some(entry) = last.filter(|e| !already.contains(&e.run))
        && let Some(v) = record_answer(&entry)
    {
        cx.default_global::<ToldOnResume>().0.insert(entry.run);
        out.push(v);
    }
    out
}

/// Runs of an earlier start `resume` told about in this one.
#[derive(Default)]
struct ToldOnResume(std::collections::HashSet<CodeRunId>);
impl gpui_kit::Global for ToldOnResume {}

/// What a run's record says of a run Jnana stopped (its quit, or a start
/// after it closed without quitting): `None` for any other end.
pub(crate) fn record_answer(entry: &jnana_db::agents::code_runs::RunEntry) -> Option<Value> {
    let Some(RunOutcome::Stopped { by: StoppedBy::Jnana, detail }) = &entry.outcome else { return None };
    let when = entry.end.map(|e| e.with_timezone(&Local).to_rfc3339());
    let (during, not_run) = match detail {
        Some(d) => (json!(d), vec![
            json!(format!("Jnana quit while the code ran: {d}. The step running then was cancelled; nothing of it ran unless its block says so.")),
            json!("The code after it did not run."),
        ]),
        None => (Value::Null, vec![json!("Jnana closed while the code ran; which step was running is not known. The code after it did not run.")]),
    };
    Some(json!({
        "run": entry.run.to_string(),
        "status": "stopped",
        "by": "jnana",
        "reason": entry.reason,
        "ended_at": when,
        "during": during,
        "message": "Jnana quit while the code ran",
        "not_run": not_run,
        "hint": "Check what its steps did (read_terminal) before running it again: a transaction it left open was not committed (its connection closed with Jnana).",
    }))
}
