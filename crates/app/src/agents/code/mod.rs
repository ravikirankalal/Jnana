//! Code mode in the app (docs/PHASE17.md, 17a and 17b): the `codemode`
//! tool, the tools offered beside it (decision 8), `wait` and `stop` on
//! runs, paused runs kept alive, the answers, and saved code. The sandbox
//! is `jnana-codemode`; its `jnana.*` calls go to the same dispatcher as
//! MCP calls ([`host`]); a run's live state is [`run::CodeRuns`].
//!
//! This file owns the tool surface (what is offered, `codemode`'s schema,
//! the `intercept` of `codemode` / `wait` / `stop` with a run), the code
//! store, and starting a run. Its single responsibility is *beginning* a
//! run; everything else about one lives in a child, re-exported here so
//! every old path keeps working:
//!
//! - `waiting`: a run that goes on while the agent waits (`paused`, the
//!   watcher, what the user is asked).
//! - `ending`: how a run ends (stop, finish, quit) and what the agent is
//!   told of it (`resume`, the record).
//! - `step_ends`: how steps ended, as counts and words, and a step the user
//!   answered later.
//! - `status`: what a run says of itself to the status line and Agent
//!   activity (heads, tallies, step lookups).
//! - `signatures`: the argument lists `codemode`'s description gives.
//! - `host` (the bridge to the dispatcher), `run` (live state), `export`
//!   (code out to files).
//!
//! Not here: anything about a run's state after it began, its end or its
//! words: add it to the child that owns that concept, not to this file.

pub mod export;
mod host;
pub mod run;
pub(crate) use host::join_run;
#[cfg(any(test, feature = "test-support"))]
pub(crate) use host::record_saved_step;
pub(crate) use host::step_ref_of;
#[cfg(any(test, feature = "test-support"))]
pub(crate) use host::did_nothing;

mod ending;
mod signatures;
mod status;
mod step_ends;
mod waiting;

pub use ending::{quit, stop_run};
pub(crate) use ending::told_on_resume;
pub(in crate::agents) use ending::{client_left, connection_released};
#[cfg(any(test, feature = "test-support"))]
pub use ending::code_returned_while_running_for_test;
pub use status::{RunHeadFacts, link_page_step, past_head, run_by_label, run_of_step, run_on, run_step_number};
#[cfg(any(test, feature = "test-support"))]
pub use status::{add_run_for_test, begin_step_for_test};
pub(crate) use step_ends::{request_answered, step_answered};
use ending::CodeTarget;
use waiting::{wait_answer, watch};

// What the in-file tests reach through `super::*` (the tests stay here).
#[cfg(test)]
use ending::{cancelled_by_word, cut_off_steps, ended, quit_detail, record_answer, with_transactions};
#[cfg(test)]
use jnana_codemode::{Finished, LimitKind, RunOutcome as Outcome, StopBy};
#[cfg(test)]
use jnana_db::agents::code_runs::RunOutcome;
#[cfg(test)]
use run::Ended;
#[cfg(test)]
use status::{head_facts, last_ran, last_ran_words, run_had_trouble, run_head_state, run_head_words, run_tally_words};
#[cfg(test)]
use step_ends::{failures, mark_answered, mark_request_answered, user_ended};
#[cfg(test)]
use waiting::{WaitPlace, paused, request_json};

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use chrono::{Local, Utc};
use gpui_kit::{App, AsyncApp};
use jnana_codemode::{Api, Engine, Limits, ToolSpec};
use jnana_db::agents::code_runs::{CodeStore, NewRun, StoppedBy};
use jnana_db::{CodeLimit, CodeRunId};
use jnana_ui::AppPrefs;
use serde_json::{Value, json};
use uuid::Uuid;

use super::errors::{AgentError, Code, bad_args, client_gone, err};
use super::tools::{Res, str_arg};
use super::{ClientId, Hub, Target};
use run::{CodeRuns, Run};

/// The tool this module adds.
pub const TOOLS: [&str; 1] = ["codemode"];

/// What `tools/list` offers (decision 8): `codemode` and a few direct
/// tools. Every other tool is a `jnana.*` function inside code.
pub const OFFERED: [&str; 7] = ["codemode", "register", "list_connections", "describe", "wait", "stop", "resume"];

/// Tools that are not `jnana.*` functions: `codemode` itself (no nesting),
/// `wait` and `requests` (code simply awaits), `resume`, `register` (a run
/// belongs to a session that has a name) and `batch` (code is the batch).
const NOT_IN_CODE: [&str; 6] = ["codemode", "wait", "requests", "resume", "register", "batch"];

/// How long `codemode` waits before answering `paused`, by default.
const WAIT_S: u64 = 120;
const MAX_WAIT_S: u64 = 3_600;

/// Whether the bridge offers `name` (and lets an agent call it).
pub fn is_offered(name: &str) -> bool {
    OFFERED.contains(&name) || super::catalog_tools::RESOURCE_CALLS.contains(&name)
}

/// `codemode`'s schema.
fn schema() -> Value {
    json!({
        "name": "codemode",
        "description": "One task = one codemode call: put all its queries in one function, read one result's rows and decide the next query from them, loop over ids or tables, handle an error with try/catch and go on; call again only when you must think about what came back or ask the user. Runs JavaScript in Jnana's sandbox: write an async arrow function, `async () => { …; return value; }`. Globals: `jnana` (one function per Jnana tool: jnana.run, jnana.search_objects, …, same arguments and answers; not `batch`, code does that. A call that did nothing throws JnanaError with code, message and hint: refused, declined, needs_user, not_connected, reconnecting, no_answer, not_run, incomplete. One under way answers status running, pending, reviewing or waiting_for_connection: check status before reading rows. The user's Esc or Cancel comes back as the answer) and `codemode` (codemode.search(words) finds functions, codemode.describe(\"jnana.run\") gives their TypeScript types; codemode.save/run/list keep code for reuse). Each block of your run and each statement of run_file has `columns`, `types` and `rows` (objects by column; values whole but for long binary and hidden ones; the last result's, for several statements in one block) besides its text; codemode.describe(\"code\") has examples. Every answer carries `now` and `since_last_call`: read them instead of asking again with list_tabs. Every SQL statement shows in the user's terminal with your reason and goes through their approvals; a step that waits for the user pauses the code, however long the user takes (only a wait_ms your code passes ends it earlier). No network, files or timers. Answers completed (result, the value you return), completed_with_errors (the code ran to its end but some of its steps failed or were refused: failed counts them, message gives the first error, steps.not_done each one), failed (every step failed or was refused, same fields), completed_with_cancels (the code ran to its end, but the user cancelled some of its steps with Esc or Cancel: cancelled counts them, steps.not_done lists each with ended \"cancelled\"; that is the user's choice, not your error), paused (the run goes on: wait { run }), error or stopped, with steps counted and what did not run.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "code": { "type": "string", "description": "An async arrow function in plain JavaScript (not TypeScript)." },
                "reason": { "type": "string", "description": "One sentence the user reads on the strip, the Agent page and Activity; every step of the run carries it." },
                "terminal": { "type": ["integer", "string"], "description": "The run's home terminal (t1), where its state shows. Default: your terminal in front." },
                "wait_ms": { "type": "integer", "description": "How long to wait before answering paused (default 120000). The run goes on after that." },
            },
            "required": ["code", "reason"],
        },
    })
}

/// `codemode` as offered: [`schema`], with the functions' arguments after
/// its description.
fn codemode_tool() -> Value {
    let mut tool = schema();
    let description = tool["description"].as_str().unwrap_or_default().to_string();
    tool["description"] = json!(format!("{description} {}", signatures::text()));
    tool
}

/// `tools/list` in code mode.
pub fn offered_tools() -> Vec<Value> {
    let mut out = vec![codemode_tool()];
    for mut t in super::tools::tool_list() {
        let name = t.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        if name == "codemode" || !OFFERED.contains(&name.as_str()) {
            continue;
        }
        // wait and stop also take a code run.
        if matches!(name.as_str(), "wait" | "stop")
            && let Some(props) = t.pointer_mut("/inputSchema/properties").and_then(Value::as_object_mut)
        {
            let what = if name == "wait" { "A code run (c3) to wait for again: answers like codemode." } else { "A code run (c3) to stop: its running statement is cancelled and the rest does not run." };
            props.insert("run".into(), json!({ "type": "string", "description": what }));
            if name == "wait" {
                props.insert("wait_ms".into(), json!({ "type": "integer", "description": "How long to wait (default 120000)." }));
            }
        }
        // Live QA, Phase 17: wait required `request`, so a client that
        // checks schemas refused wait { run }. One of the two is needed.
        if name == "wait" {
            if let Some(schema) = t.pointer_mut("/inputSchema").and_then(Value::as_object_mut) {
                schema.remove("required");
            }
            if let Some(d) = t.get("description").and_then(Value::as_str).map(str::to_string) {
                t["description"] = json!(format!("{d} Give request, or run to pick up a paused code run (c3)."));
            }
        }
        out.push(t);
    }
    out
}

/// The `jnana.*` API: every tool but those not in code, from their schemas.
fn api() -> &'static Api {
    static API: OnceLock<Api> = OnceLock::new();
    API.get_or_init(|| {
        let mut specs: Vec<ToolSpec> = super::tools::tool_list()
            .into_iter()
            .filter_map(|t| {
                let name = t.get("name")?.as_str()?.to_string();
                if NOT_IN_CODE.contains(&name.as_str()) {
                    return None;
                }
                let description = t.get("description").and_then(Value::as_str).unwrap_or("").to_string();
                let schema = t.get("inputSchema").cloned().unwrap_or_else(|| json!({ "type": "object" }));
                let answer = super::answers::schema(&name);
                let spec = ToolSpec::new(name, description, schema);
                Some(match answer {
                    Some(answer) => spec.returns(answer),
                    None => spec,
                })
            })
            .collect();
        // Code written for the removed dry_run gets its answer from the tool
        // dispatcher, not a "not a function" error that hides why; neither is
        // listed or found.
        specs.push(ToolSpec::new("dry_run", format!("Removed. {}", super::tools::DRY_RUN_REMOVED), json!({ "type": "object" })).hidden());
        specs.push(ToolSpec::new("set_autocommit", format!("Removed. {}", super::tools::NO_AUTOCOMMIT), json!({ "type": "object" })).hidden());
        Api::new(specs).with_guides(super::guides::all())
    })
}

// ---------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------

struct Store(Option<CodeStore>);
impl gpui_kit::Global for Store {}

/// Code mode's store (`<config dir>/agent-code/`), opened once.
pub(crate) fn store(cx: &mut App) -> Option<CodeStore> {
    if let Some(s) = cx.try_global::<Store>() {
        return s.0.clone();
    }
    let opened = jnana_db::Store::default_dir().ok().and_then(|dir| match CodeStore::in_config_dir(&dir) {
        Ok(s) => Some(s),
        Err(e) => {
            log::warn!("agents: code store: {e:#}");
            None
        }
    });
    cx.set_global(Store(opened.clone()));
    opened
}

/// At start: runs left open by a quit end as stopped by Jnana (decision
/// 13), and run records past Activity's retention go (never one a kept row
/// points to).
pub(crate) fn start(cx: &mut App) {
    let Some(store) = store(cx) else { return };
    match store.end_unfinished(Utc::now()) {
        Ok(ended) if !ended.is_empty() => log::info!("agents: {} code run(s) left by a quit marked stopped by Jnana", ended.len()),
        Ok(_) => {}
        Err(e) => log::warn!("agents: code runs: {e}"),
    }
    let history = jnana_connections::StatementLog::try_global(cx).and_then(|l| l.read(cx).history());
    if let Some(history) = history {
        let _ = std::thread::Builder::new().name("code-prune".into()).spawn(move || {
            let (Ok(refs), Ok(oldest)) = (history.code_refs(), history.oldest_run_at()) else { return };
            // Records older than the oldest row kept go, except those a kept
            // row points to; with no rows, nothing is pruned by age.
            let Some(oldest) = oldest else { return };
            if let Err(e) = store.prune(oldest.with_timezone(&Utc), &refs) {
                log::warn!("agents: code prune: {e}");
            }
        });
    }
}

/// How many pieces of saved code there are (Preferences › Agents), once
/// the store is open.
pub fn saved_count(cx: &App) -> usize {
    cx.try_global::<Store>().and_then(|s| s.0.as_ref()).map_or(0, |s| s.count())
}

/// Whether a code run is alive now (a limit shows "Applies to the next
/// run" only then, decision 20).
pub fn any_live(cx: &App) -> bool {
    CodeRuns::try_global(cx).is_some_and(|r| r.read(cx).live().next().is_some())
}

/// Clear in Preferences: removes saved code only, never run records.
pub fn clear_saved_now(cx: &mut App) -> usize {
    store(cx).map_or(0, |s| s.clear_saved())
}

// ---------------------------------------------------------------------------
// The tools
// ---------------------------------------------------------------------------

/// `codemode`, and `wait`/`stop` given a `run`; `None` for every other call.
pub(super) async fn intercept(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Option<Res> {
    match tool {
        "codemode" => Some(codemode(client, args, t, cx).await),
        "wait" | "stop" if args.get("run").is_some() => {
            let id = match run_arg(client, args, cx) {
                Ok(id) => id,
                Err(e) => return Some(Err(e)),
            };
            if tool == "stop" {
                // The agent stopped its own run (QA run 24: stored as
                // Agent, the head read "the agent left").
                cx.update(|cx| stop_run(id, StoppedBy::AgentStopped, cx));
                // What was already sent: give its server a moment to say
                // how it ended, then answer with what really happened.
                let begun = Instant::now();
                while cx.update(|cx| ending::handed_over_running(id, cx)) && begun.elapsed() < Duration::from_secs(5) {
                    super::tools::sleep(cx, host::TICK).await;
                }
                let mut answer = wait_answer(id, Duration::from_secs(5), cx).await;
                cx.update(|cx| ending::say_after_stop(&mut answer, id, cx));
                Some(Ok(answer))
            } else {
                Some(Ok(wait_answer(id, run_wait(args), cx).await))
            }
        }
        _ => None,
    }
}

/// How long to wait for a run: `wait_ms` (or `wait_s`), 120 s by default.
fn run_wait(args: &Value) -> Duration {
    Duration::from_millis(super::hold::given_wait_ms(args).unwrap_or(WAIT_S * 1000).min(MAX_WAIT_S * 1000))
}

/// The run `args.run` names, one of this session's.
fn run_arg(client: ClientId, args: &Value, cx: &mut AsyncApp) -> Result<CodeRunId, AgentError> {
    let text = match args.get("run") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return Err(bad_args("run", "run is a code run's id, like c3")),
    };
    let id = CodeRunId::parse(&text).ok_or_else(|| bad_args("run", format!("{text:?} is not a code run's id (c3)")))?;
    cx.update(|cx| {
        let token = Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client)).ok_or_else(client_gone)?;
        let runs = CodeRuns::global(cx);
        match runs.read(cx).get(id) {
            Some(r) if r.session == token => Ok(id),
            Some(_) => Err(err(Code::NotYours, format!("Code run {id} is another agent session's"))),
            None => Err(err(Code::NoSession, format!("No code run {id} in this Jnana")).hint("a run ended before Jnana restarted is gone; its rows stay in Activity")),
        }
    })
}

async fn codemode(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let code = str_arg(args, "code").map(str::trim).filter(|c| !c.is_empty()).ok_or_else(|| bad_args("code", "code is required: an async arrow function, async () => { … }"))?.to_string();
    let reason = str_arg(args, "reason").map(str::trim).filter(|r| !r.is_empty()).ok_or_else(|| bad_args("reason", "reason is required: one sentence the user reads"))?.to_string();
    let wait = run_wait(args);
    let (token, client_name, agent) = cx.update(|cx| {
        let hub = Hub::try_global(cx).ok_or_else(client_gone)?;
        let h = hub.read(cx);
        let token = h.session_token(client).ok_or_else(client_gone)?;
        let name = h.client_name(client).ok_or_else(client_gone)?;
        let label = h.agent_label(client).unwrap_or_else(|| name.clone());
        Ok::<_, AgentError>((token, name, label))
    })?;
    // One run per session (decision 30): `busy`, under All only (26).
    if let Some(live) = cx.update(|cx| CodeRuns::global(cx).read(cx).live_of_session(&token).map(|r| r.id)) {
        return Err(super::errors::busy(format!("Code run {live} is still running")).hint(format!("wait for run {live}, or stop it")).with(json!({ "run": live.to_string() })));
    }
    let limits = cx.update(|cx| limits_of(&AppPrefs::global(cx).prefs().agents.code_runs));
    let store = cx.update(store).ok_or_else(|| err(Code::Internal, "Jnana could not open its store of agents' code"))?;
    let entry = store
        .begin_run(NewRun { session: &token, client: &client_name, agent_name: Some(agent.as_str()), reason: &reason, code: &code, start: Utc::now() })
        .map_err(|e| err(Code::BadArgs, e.to_string()).hint("code is at most 64 KB"))?;
    let id = entry.run;
    // A tab the user closes during the run is never reopened by its steps.
    cx.update(|cx| super::tab_return::note_run(&id.to_string(), args, cx));
    // Its home terminal: the one named, else the agent's in front.
    let home = cx.update(|cx| {
        if args.get("terminal").is_some() {
            super::tools::own_terminal(client, args, cx).ok()
        } else {
            Hub::try_global(cx).and_then(|h| h.read(cx).terminals(client).last().cloned())
        }
    });
    let (tx, rx) = futures::channel::mpsc::unbounded();
    let engine = Engine::new(api().clone(), limits);
    let handle = engine.start(code, Box::new(host::BridgeHost { tx }));
    cx.update(|cx| {
        cx.set_global(CodeTarget(t.window));
        let connections: Vec<Uuid> = home.iter().map(|h| h.read(cx).connection()).collect();
        let run = Run {
            id,
            client,
            session: token.clone(),
            client_name: client_name.clone(),
            agent: agent.clone(),
            reason: reason.clone(),
            sha: entry.sha.to_string(),
            started: Local::now(),
            started_at: Instant::now(),
            steps: Vec::new(),
            waits: Vec::new(),
            ended: None,
            answered_late: false,
            stopping: None,
            handed_over: Vec::new(),
            connections,
            home: home.as_ref().map(|h| h.downgrade()),
            terminals: Vec::new(),
            files: Vec::new(),
            handle: Some(handle),
            saved: Vec::new(),
            told: false,
            still_running: Vec::new(),
            final_words: None,
            watching: Vec::new(),
        };
        CodeRuns::global(cx).update(cx, |r, cx| r.add(run, cx));
        let pump_target = t.clone();
        cx.spawn(async move |cx| host::pump(client, id, rx, pump_target, cx).await).detach();
        let watch_target = t.clone();
        cx.spawn(async move |cx| watch(id, watch_target, cx).await).detach();
    });
    Ok(wait_answer(id, wait, cx).await)
}

/// The sandbox's limits from Preferences › Agents › Code runs, the values
/// in force (kept in range) when the run starts.
pub(crate) fn limits_of(l: &jnana_db::CodeRunLimits) -> Limits {
    Limits {
        code_time: Duration::from_secs(l.effective(CodeLimit::CodeTime) as u64),
        whole_run: Duration::from_secs(l.effective(CodeLimit::WholeRun) as u64 * 60),
        memory_bytes: l.effective(CodeLimit::Memory) as usize * 1024 * 1024,
        steps: l.effective(CodeLimit::Steps),
    }
}

#[cfg(test)]
mod tests {
    use super::run::{StepEnd, test_run, test_step};
    use super::*;
    use jnana_codemode::{RunError, StepRef};

    fn finished(outcome: Outcome) -> Finished {
        Finished { outcome, steps: 0, code_time: Duration::ZERO, elapsed: Duration::ZERO }
    }

    fn stopped(by: StopBy, during: Option<(u32, &str)>) -> Finished {
        finished(Outcome::Stopped {
            by,
            message: matches!(by, StopBy::Limit(_)).then(|| "Steps: 200".to_string()),
            hint: None,
            during: during.map(|(step, tool)| StepRef { step, tool: tool.into() }),
            logs: Vec::new(),
        })
    }

    fn two_steps() -> Run {
        let mut run = test_run(4);
        run.steps = vec![test_step(1, "run", Some(StepEnd::Done)), test_step(2, "run", None)];
        run
    }

    #[test]
    fn a_completed_run_answers_its_result_and_steps() {
        let run = two_steps();
        let (a, by, words, record, cancel) = ended(&run, &finished(Outcome::Completed { result: json!(42), result_note: None, logs: vec!["hi".into()] }), true);
        assert_eq!((a["status"].as_str(), a["run"].as_str(), &a["result"]), (Some("completed"), Some("c4"), &json!(42)));
        assert_eq!(a["logs"], json!(["hi"]));
        assert_eq!(a["steps"]["done"], json!(1));
        assert!(a.get("not_run").is_none(), "nothing is said not run when all ran");
        assert_eq!((by, words.as_str(), record, cancel), (None, "Completed", RunOutcome::Completed, false));
    }

    /// QA Run 11 (a4): code that ran to its end with a failed statement is
    /// never a plain "completed".
    #[test]
    fn a_run_with_a_failed_statement_completes_with_errors() {
        let mut run = test_run(170);
        let mut bad = test_step(1, "run", Some(StepEnd::Failed));
        bad.error = Some(json!({ "code": "db_error", "message": "ERROR:  column \"status\" does not exist" }));
        run.steps = vec![bad];
        let (a, _, words, ..) = ended(&run, &finished(Outcome::Completed { result: Value::Null, result_note: None, logs: vec![] }), true);
        // One rule: every step failed, so the run failed.
        assert_eq!((a["status"].as_str(), a["failed"].as_u64()), (Some("failed"), Some(1)));
        assert_eq!(a["message"], "1 of 1 step failed (step 1): ERROR:  column \"status\" does not exist");
        assert_eq!(a["steps"]["failed"], json!(1), "the per-step detail stays");
        assert_eq!(words, "Failed · 1 of 1 step failed");
        // Only some failed: completed_with_errors.
        run.steps.insert(0, test_step(1, "run", Some(StepEnd::Done)));
        run.steps[1].n = 2;
        let (a, _, words, ..) = ended(&run, &finished(Outcome::Completed { result: Value::Null, result_note: None, logs: vec![] }), true);
        assert_eq!((a["status"].as_str(), a["failed"].as_u64()), (Some("completed_with_errors"), Some(1)));
        assert_eq!(words, "Completed with errors · 1 of 2 steps failed");
    }

    /// QA pass 3: the step a Stop cut off counts not_run, as the answer's
    /// `not_run` list and `not_done` say it.
    #[test]
    fn a_step_cut_off_by_stop_counts_not_run() {
        let mut run = two_steps();
        cut_off_steps(&mut run);
        let (a, ..) = ended(&run, &stopped(StopBy::User, Some((2, "run"))), true);
        assert_eq!(a["steps"]["not_run"], json!(1));
        assert_eq!(a["steps"]["done"], json!(1));
        assert_eq!(a["steps"]["not_done"][0]["ended"], json!("not_run"));
        assert!(a["not_run"][0].as_str().unwrap().starts_with("Step 2 (run) was cancelled"));
    }

    /// QA pass 4 (c21): an answer numbers steps the run's way only; the
    /// Agent page's step in a tool's answer is not repeated in `not_done`.
    #[test]
    fn not_done_uses_the_runs_numbering() {
        let mut run = test_run(21);
        let mut declined = test_step(6, "delete_file", Some(StepEnd::Declined));
        declined.error = Some(json!({ "status": "declined", "step": 7, "path": "tmp2.sql" }));
        run.steps = vec![declined];
        let s = run.steps_json();
        assert_eq!(s["not_done"][0]["step"], json!(6));
        assert_eq!(s["not_done"][0]["error"], json!({ "status": "declined", "path": "tmp2.sql" }));
    }

    /// QA pass 3: one count. Completed: every step, a declined one too;
    /// stopped: the steps that ran, and the approved outcome copy.
    #[test]
    fn run_heads_use_the_one_count() {
        let mut run = test_run(19);
        run.steps = vec![test_step(1, "run", Some(StepEnd::Done)), test_step(2, "run", Some(StepEnd::Done)), test_step(3, "delete_file", Some(StepEnd::Declined))];
        let at = run.started;
        run.ended = Some(Ended { at, answer: json!({ "status": "completed" }), stopped_by: None, outcome: "Completed".into() });
        let (meta, outcome) = run_head_words(&run);
        assert!(meta.starts_with("Code run c19 · 3 steps · "), "{meta}");
        assert_eq!(outcome.as_deref(), Some("Completed · 2 done, 1 declined"));
        assert!(run_had_trouble(&run), "a declined step is no success");
        run.steps[2].end = Some(StepEnd::Cancelled);
        assert!(run_had_trouble(&run), "0 done, 1 not run is no success");
        run.steps[2].end = Some(StepEnd::Done);
        assert!(!run_had_trouble(&run));
        // N9, board AG (AGL9): failed steps are said, never "Completed".
        run.steps[1].end = Some(StepEnd::Failed);
        run.steps[2].end = Some(StepEnd::Failed);
        assert_eq!(run_head_words(&run).1.as_deref(), Some("Completed with errors · 2 of 3 steps failed"));
        assert_eq!(run_head_state(&run), (crate::agent_log::State::CompletedWithErrors, Some("2 of 3 steps failed".into())));
        assert_eq!(head_facts(&run).tone, jnana_ui::Tone::Danger);
        run.steps[0].end = Some(StepEnd::Failed);
        assert_eq!(run_head_words(&run).1.as_deref(), Some("Failed · 3 of 3 steps failed"));
        run.steps[0].end = Some(StepEnd::Done);
        assert!(run_had_trouble(&run));
        run.steps[1].end = Some(StepEnd::Done);
        run.steps[2].end = Some(StepEnd::Declined);
        run.steps[2].end = Some(StepEnd::Cancelled);
        run.ended = Some(Ended { at, answer: json!({ "status": "stopped" }), stopped_by: Some(StoppedBy::User), outcome: "Stopped by you".into() });
        let (meta, outcome) = run_head_words(&run);
        assert!(meta.starts_with("Code run c19 · 2 steps ran · "), "{meta}");
        assert_eq!(outcome.as_deref(), Some("Stopped by you · 2 done, the rest not run"));
    }

    /// QA P20-3 (c111): a run that ended because the user chose Deny was
    /// not stopped: its head says it ended on the declined step.
    #[test]
    fn a_run_ended_by_deny_says_so() {
        use crate::agent_log::State;
        let mut run = test_run(111);
        run.steps = vec![test_step(1, "run", Some(StepEnd::Declined))];
        let at = run.started;
        run.ended = Some(Ended { at, answer: json!({ "status": "error", "error": { "code": "declined" } }), stopped_by: None, outcome: "Ended".into() });
        assert_eq!(run_head_state(&run), (State::Ended, Some("you chose Deny on step 1".to_string())));
        run.ended = Some(Ended { at, answer: json!({ "status": "stopped" }), stopped_by: Some(StoppedBy::User), outcome: "Stopped by you".into() });
        assert_eq!(run_head_state(&run), (State::Stopped, Some("you stopped it".to_string())));
    }

    /// QA pass 2 (c11 to c13): a step that ended waiting and was answered
    /// since counts as answered, never "1 waiting" after Don't run.
    #[test]
    fn an_answered_wait_recounts() {
        let on = Uuid::new_v4();
        let mut run = test_run(11);
        run.connections = vec![on];
        run.steps = vec![test_step(1, "ask_to_run", Some(StepEnd::Waiting))];
        run.steps[0].page_step = Some(40);
        let mut runs = CodeRuns { runs: vec![run] };
        assert!(mark_answered(&mut runs, Uuid::new_v4(), 40, StepEnd::Declined).is_empty(), "another connection's step 40");
        assert!(mark_answered(&mut runs, on, 41, StepEnd::Declined).is_empty());
        assert_eq!(mark_answered(&mut runs, on, 40, StepEnd::Declined), vec![CodeRunId(11)]);
        let c = runs.runs[0].counts();
        assert_eq!((c.waiting, c.declined), (0, 1));
        assert!(mark_answered(&mut runs, on, 40, StepEnd::Done).is_empty(), "answered once");
    }

    /// QA Run 12 item 4: each Agent page numbers its own steps. A run on
    /// Shop and Orcl whose step 1 is Shop's page step 1 never claims
    /// Orcl's step 1; one whose page isn't known still matches its run's.
    #[test]
    fn a_page_step_belongs_to_its_own_connection() {
        let (shop, orcl) = (Uuid::new_v4(), Uuid::new_v4());
        let mut s = test_step(1, "run", Some(StepEnd::Waiting));
        s.page_step = Some(1);
        s.page_conn = Some(shop);
        assert!(s.is_page_step(shop, 1));
        assert!(!s.is_page_step(orcl, 1), "Orcl's step 1 is another step");
        assert_eq!((s.page_step_on(shop), s.page_step_on(orcl)), (Some(1), None));
        let mut run = test_run(209);
        run.connections = vec![shop, orcl];
        run.steps = vec![s];
        let mut runs = CodeRuns { runs: vec![run] };
        assert!(mark_answered(&mut runs, orcl, 1, StepEnd::Done).is_empty(), "Orcl's step 1 isn't c209's");
        assert_eq!(mark_answered(&mut runs, shop, 1, StepEnd::Done), vec![CodeRunId(209)]);
        let mut older = test_step(2, "run", None);
        older.page_step = Some(7);
        assert!(older.is_page_step(orcl, 7) && older.is_page_step(shop, 7), "page unknown: its run's");
    }

    /// QA Run 12 (the coordinator's rule): the user's own cancel (Esc,
    /// Cancel) is never the agent's error. Cancels only: completed_with_
    /// cancels, "Completed · you stopped 1 step", the step "cancelled" in
    /// not_done. With a failure too: completed_with_errors, and not_done
    /// tells "failed" from "cancelled".
    #[test]
    fn the_users_cancel_is_never_the_agents_error() {
        let completed = || finished(Outcome::Completed { result: Value::Null, result_note: None, logs: vec![] });
        let mut run = test_run(230);
        let mut cancelled = test_step(2, "run", Some(StepEnd::Cancelled));
        cancelled.error = Some(json!({ "status": "cancelled", "blocks": [{ "status": "cancelled", "error": { "code": "cancelled", "cancelled_by": "user" } }] }));
        run.steps = vec![test_step(1, "run", Some(StepEnd::Done)), cancelled.clone()];
        assert!(failures(&run).is_none(), "no error");
        let (a, _, words, ..) = ended(&run, &completed(), true);
        assert_eq!((a["status"].as_str(), a["cancelled"].as_u64(), words.as_str()), (Some("completed_with_cancels"), Some(1), "Completed · you stopped 1 step"));
        assert!(a["message"].as_str().unwrap().starts_with("The user cancelled step 2"));
        assert_eq!((a["steps"]["cancelled"].as_u64(), a["steps"]["not_run"].as_u64()), (Some(1), Some(0)));
        assert_eq!(a["steps"]["not_done"][0]["ended"], json!("cancelled"));
        run.ended = Some(Ended { at: Local::now(), answer: a.clone(), stopped_by: None, outcome: words.clone() });
        assert_eq!(run_head_state(&run), (crate::agent_log::State::Completed, Some("you stopped 1 step".to_string())));
        assert_eq!(head_facts(&run).tone, jnana_ui::Tone::Muted);
        run.ended = None;
        // A failure and a cancel: completed_with_errors, each said as it ended.
        let mut failed = test_step(3, "run", Some(StepEnd::Failed));
        failed.error = Some(json!({ "status": "error", "error": { "message": "boom" } }));
        run.steps.push(failed);
        let (a, _, words, ..) = ended(&run, &completed(), true);
        assert_eq!((a["status"].as_str(), words.as_str()), (Some("completed_with_errors"), "Completed with errors · 1 of 3 steps failed"));
        let ended_words: Vec<&str> = a["steps"]["not_done"].as_array().unwrap().iter().filter_map(|s| s["ended"].as_str()).collect();
        assert_eq!(ended_words, ["cancelled", "failed"]);
    }

    /// QA Run 12 item 2 (c218): a step kept back on a lost or connecting
    /// session never ran: the run is failed (all) or completed with errors
    /// (some), never "completed".
    #[test]
    fn a_step_not_run_for_its_connection_is_not_done() {
        use serde_json::json;
        for status in ["not_connected", "reconnecting"] {
            assert_eq!(host::step_end_of(&json!({ "status": status, "not_run": [{ "sql": "select 1" }] }), false), StepEnd::Cancelled, "{status}");
        }
        let mut run = test_run(218);
        run.steps = vec![test_step(1, "run", Some(StepEnd::Cancelled))];
        let f = failures(&run).expect("not done");
        assert!(f.all());
        assert_eq!(f.outcome_words(), "Failed · 1 of 1 step not run");
        run.steps.push(test_step(2, "run", Some(StepEnd::Done)));
        assert_eq!(failures(&run).expect("one not done").outcome_words(), "Completed with errors · 1 of 2 steps not run");
        run.steps.push(test_step(3, "run", Some(StepEnd::Failed)));
        assert_eq!(failures(&run).expect("two").count_words(), "2 of 3 steps failed or not run");
    }

    /// QA pass 3 (c30, c32): a step that paused on a card ends as
    /// answered, never "waiting".
    #[test]
    fn a_paused_step_ends_when_its_card_is_answered() {
        let mut run = test_run(32);
        run.steps = vec![test_step(1, "run", Some(StepEnd::Waiting)), test_step(2, "open_terminal", Some(StepEnd::Done))];
        run.steps[0].error = Some(json!({ "request": "r7", "status": "needs_user", "pending": true }));
        let mut runs = CodeRuns { runs: vec![run] };
        // Allowed, and it ran.
        let (end, error, page) = host::request_end(&Ok(json!({ "status": "approved", "step": 4, "blocks": [{ "block": 1, "status": "ok" }] })));
        assert_eq!((end, error.is_none(), page), (StepEnd::Done, true, Some(4)));
        assert!(mark_request_answered(&mut runs, "r8", end, error.clone(), page).is_empty(), "another request");
        assert_eq!(mark_request_answered(&mut runs, "r7", end, error, page), vec![CodeRunId(32)]);
        assert_eq!(runs.runs[0].steps[0].page_step, Some(4));
        // Don't run, Cancel or Esc: declined, never failed.
        assert_eq!(host::request_end(&Ok(json!({ "status": "declined" }))).0, StepEnd::Declined);
        // Still running: nothing to say yet.
        assert_eq!(host::request_end(&Ok(json!({ "status": "running", "timed_out": true }))).0, StepEnd::Waiting);
        let c = runs.runs[0].counts();
        assert_eq!((c.done, c.waiting), (2, 0));
    }

    /// QA pass 4 (A09, c49): a late Allow after the run ended recounts,
    /// and the count shows ("1 done"), not a bare "1 step".
    #[test]
    fn a_late_allow_shows_its_count() {
        let mut run = test_run(49);
        run.steps = vec![test_step(1, "run", Some(StepEnd::Waiting))];
        run.steps[0].error = Some(json!({ "request": "r9", "status": "needs_user" }));
        run.ended = Some(Ended { at: Local::now(), answer: json!({ "status": "completed" }), stopped_by: None, outcome: "Completed".into() });
        assert_eq!(run_tally_words(&run).as_deref(), Some("0 done, 1 waiting"));
        let mut runs = CodeRuns { runs: vec![run] };
        let (end, error, page) = host::request_end(&Ok(json!({ "status": "approved", "step": 5 })));
        assert_eq!(mark_request_answered(&mut runs, "r9", end, error, page), vec![CodeRunId(49)]);
        assert_eq!(run_tally_words(&runs.runs[0]).as_deref(), Some("1 done"));
        // QA pass 5: the time it ran, after the run's (true) end.
        let ended = runs.runs[0].ended.as_ref().unwrap().at;
        let ran = ended + chrono::Duration::minutes(1);
        runs.runs[0].steps[0].ended = Some(ran);
        let last = format!(", last ran {}", crate::agent_status::clock(ran));
        assert_eq!(last_ran_words(&runs.runs[0]).as_deref(), Some(last.as_str()));
        assert_eq!(last_ran(&runs.runs[0]), Some(ran), "Activity's summary gets it too");
        assert_eq!(run_head_words(&runs.runs[0]).1, Some(format!("Completed · 1 done{last}")));
        // A run whose steps all ended done in time keeps its plain outcome.
        let mut plain = test_run(50);
        plain.steps = vec![test_step(1, "run", Some(StepEnd::Done))];
        plain.ended = runs.runs[0].ended.clone();
        assert_eq!(run_tally_words(&plain), None);
    }

    /// QA pass 2 (c14, c15): the user's Cancel or Esc is theirs, never an
    /// error or a failure.
    #[test]
    fn a_users_cancel_is_never_an_error() {
        let mut run = test_run(14);
        run.steps = vec![test_step(1, "run", Some(StepEnd::Declined))];
        assert_eq!(user_ended(&run, "declined").as_deref(), Some("you declined step 1"));
        assert_eq!(user_ended(&run, "code_error"), None, "the code's own throw");
        run.steps[0].end = Some(StepEnd::Failed);
        assert_eq!(user_ended(&run, "db_error"), None);
        let at = run.started;
        let line = crate::agent_status::run_end_line("c14", &crate::agent_status::RunEndBy::User("you declined step 1".into()), at, 1);
        assert!(line.starts_with("Code run c14 ended at ") && line.ends_with(": you declined step 1 · 1 step"), "{line}");
        // A statement the user cancelled while it ran: not run, not failed.
        let cancelled = json!({ "status": "ok", "blocks": [{ "block": 4, "status": "cancelled", "error": { "code": "cancelled", "message": "ERROR:  canceling statement due to user request", "cancelled_by": "user" } }] });
        assert_eq!(host::step_end_of(&cancelled, false), StepEnd::Cancelled);
    }

    /// Live QA C8: the agent's `commit;` alone, held by Confirm commits,
    /// counted "done". It counts not run; one that ran counts done; one
    /// that ran but left the transaction open counts failed.
    #[test]
    fn a_held_commit_step_never_counts_done() {
        use super::super::tools::{commit_only_answer, held_commit_answer};
        let held = commit_only_answer(held_commit_answer("commit", None), Vec::new());
        assert_eq!(host::step_end_of(&held, false), StepEnd::Cancelled);
        assert_eq!(host::thrown_for(StepEnd::Cancelled, "run", &held), None, "the code gets the answer, with its empty blocks");
        let ran = commit_only_answer(json!({ "commit": { "status": "committed" } }), vec![json!({ "block": 9, "status": "done", "error": null })]);
        assert_eq!(host::step_end_of(&ran, false), StepEnd::Done);
        let open = commit_only_answer(json!({ "commit": { "status": "failed", "message": "still open" } }), vec![json!({ "block": 10, "status": "done" })]);
        assert_eq!(host::step_end_of(&open, false), StepEnd::Failed);
    }

    /// Defect 4: an open_terminal the user stopped with Esc is their
    /// cancel: not run, never the step failing.
    #[test]
    fn an_open_the_user_stopped_is_their_cancel() {
        let stopped = json!({ "status": "stopped", "by": "user", "cancelled_by": "user", "connected": false, "error": null });
        assert_eq!(host::step_end_of(&stopped, false), StepEnd::Cancelled);
        let mut step = test_step(1, "open_terminal", Some(StepEnd::Cancelled));
        step.error = Some(stopped);
        assert!(step.user_cancelled());
    }

    #[test]
    fn an_error_says_what_did_not_run() {
        let run = two_steps();
        let error = RunError { code: "code_error".into(), message: "boom".into(), hint: None, data: Value::Null, stack: None };
        let (a, by, words, record, cancel) = ended(&run, &finished(Outcome::Error { error, logs: Vec::new() }), true);
        assert_eq!(a["status"], json!("error"));
        assert_eq!(a["error"]["message"], json!("boom"));
        assert_eq!(a["not_run"], json!(["The code after step 2 did not run."]));
        assert_eq!((by, words.as_str(), cancel), (None, "Error", true));
        assert_eq!(record, RunOutcome::Error { message: Some("boom".into()) });
    }

    /// Every stop path says who, in words the agent and the user read, and
    /// what did not run (the cancelled step, then the code after it).
    #[test]
    fn each_stop_says_who_and_what_did_not_run() {
        let cases: [(Option<StoppedBy>, StopBy, bool, &str, &str); 6] = [
            (Some(StoppedBy::User), StopBy::User, true, "user", "Stopped by you"),
            (Some(StoppedBy::Released), StopBy::User, true, "user", "Ended: you released the connection"),
            (None, StopBy::Agent, true, "agent", "Stopped by RaviBot"),
            (None, StopBy::Agent, false, "agent", "Stopped: RaviBot left"),
            (None, StopBy::Limit(LimitKind::Steps), true, "limit", "Stopped at a limit"),
            (None, StopBy::Jnana, true, "jnana", "Stopped: Jnana quit"),
        ];
        for (stopping, by, connected, word, words) in cases {
            let mut run = two_steps();
            run.stopping = stopping;
            let (a, app_by, w, record, cancel) = ended(&run, &stopped(by, Some((2, "run"))), connected);
            assert_eq!(a["status"], json!("stopped"), "{words}");
            assert_eq!(a["by"], json!(word), "{words}");
            assert_eq!(w, words);
            assert!(cancel, "{words}: what is left of it ends");
            assert!(app_by.is_some());
            let not_run: Vec<&str> = a["not_run"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            assert_eq!(not_run.len(), 2, "{words}: {not_run:?}");
            assert!(not_run[0].starts_with("Step 2 (run) was cancelled"), "{not_run:?}");
            assert_eq!(not_run[1], "The code after step 2 did not run.");
            assert!(matches!(record, RunOutcome::Stopped { .. }));
        }
        // A limit keeps its words in the record.
        let (a, _, _, record, _) = ended(&two_steps(), &stopped(StopBy::Limit(LimitKind::Steps), None), true);
        assert_eq!(a["message"], json!("Steps: 200"));
        assert_eq!(record, RunOutcome::Stopped { by: StoppedBy::Limit, detail: Some("Steps: 200".into()) });
    }

    /// A paused answer names what its waiting step waits for, where, and
    /// the statement (never a null `request`).
    #[test]
    fn a_paused_run_says_what_it_waits_for() {
        let mut run = two_steps();
        run.steps[1].waits_for = Some("approval");
        run.steps[1].sql = Some("UPDATE orders SET paid = true".into());
        run.steps[1].name = Some("Mark paid".into());
        run.steps[1].request = Some(request_json(&run.steps[1], Some(&WaitPlace::Terminal("Terminal 2".into()))));
        let p = paused(&run);
        assert_eq!(p["status"], json!("paused"));
        let r = &p["pending"][0]["request"];
        assert_eq!(p["pending"][0]["waits_for"], json!("approval"));
        assert_eq!((r["card"].as_str(), r["terminal"].as_str(), r["sql"].as_str(), r["name"].as_str()), (Some("approval_card"), Some("Terminal 2"), Some("UPDATE orders SET paid = true"), Some("Mark paid")));
        assert!(r["message"].as_str().unwrap().contains("has not run"));
        // Before the tick placed it, it still says what it waits for.
        run.steps[1].request = None;
        assert_eq!(paused(&run)["pending"][0]["request"]["card"], json!("approval_card"));
    }

    #[test]
    fn each_wait_has_its_card() {
        let mut s = test_step(3, "ask_to_run", None);
        s.waits_for = Some("ask_to_run");
        assert_eq!(request_json(&s, None)["card"], json!("handed_over"));
        s.waits_for = Some("commit");
        assert_eq!(request_json(&s, Some(&WaitPlace::Terminal("Terminal 1".into())))["card"], json!("commit"));
        let mut d = test_step(4, "delete_file", None);
        d.waits_for = Some("approval");
        d.name = Some("old.sql".into());
        let r = request_json(&d, Some(&WaitPlace::File("old.sql".into())));
        assert_eq!((r["card"].as_str(), r["file"].as_str(), r["path"].as_str()), (Some("delete_card"), Some("old.sql"), Some("old.sql")));
        // QA pass 2 (66): Jnana's own question names its own buttons.
        let mut q = test_step(5, "run", None);
        q.waits_for = Some("approval");
        let r = request_json(&q, Some(&WaitPlace::Question { place: "Terminal 2".into(), file: false, buttons: "Run anyway or Cancel".into() }));
        assert_eq!((r["card"].as_str(), r["terminal"].as_str()), (Some("confirmation"), Some("Terminal 2")));
        let message = r["message"].as_str().unwrap();
        assert!(message.contains("(Run anyway or Cancel)") && !message.contains("Allow"), "{message}");
    }

    /// A step held while the user decides says it waits for them, and for
    /// which question: never only that it is still running.
    #[test]
    fn a_held_step_says_which_question_it_waits_for() {
        let mut run = two_steps();
        run.steps[1].held = Some("jnana's question is open: “Query 3 isn’t saved yet”".into());
        run.steps[1].waits_for = Some("user_deciding");
        let p = paused(&run);
        assert_eq!(p["pending"][0]["waits_for"], json!("user_deciding"));
        let r = &p["pending"][0]["request"];
        assert_eq!(r["card"], json!("user_question"));
        let message = r["message"].as_str().unwrap();
        assert!(message.contains("Query 3 isn’t saved yet") && message.contains("nothing of it has run"), "{message}");
        assert!(p["message"].as_str().unwrap().contains("waits for the user"), "{p}");
    }

    #[test]
    fn an_open_transaction_is_in_the_answer() {
        let mut a = json!({ "status": "completed" });
        with_transactions(&mut a, Vec::new());
        assert!(a.get("transaction").is_none(), "none open: nothing said");
        let t1 = json!({ "open": true, "writes": 1, "terminal": "Terminal 2", "next": "wait_transaction" });
        with_transactions(&mut a, vec![t1.clone()]);
        assert_eq!(a["transaction"], t1);
        assert!(a.get("transactions").is_none());
        let t2 = json!({ "open": true, "writes": 0, "terminal": "Terminal 3", "next": "ROLLBACK" });
        let mut b = json!({ "status": "stopped" });
        with_transactions(&mut b, vec![t1.clone(), t2.clone()]);
        assert_eq!((b["transaction"].clone(), b["transactions"].clone()), (t1.clone(), json!([t1, t2])));
    }

    /// Jnana's quit keeps the step running then; resume says it after the
    /// restart (decision 13).
    #[test]
    fn a_run_jnana_quit_during_is_told_on_resume() {
        let run = two_steps();
        let detail = quit_detail(&run);
        assert_eq!(detail, "step 2 (run) was running; 1 step had ended");
        let entry = jnana_db::agents::code_runs::RunEntry {
            run: CodeRunId(4),
            session: "as_test".into(),
            client: "Claude Code".into(),
            agent_name: Some("RaviBot".into()),
            reason: "count".into(),
            start: Utc::now(),
            end: Some(Utc::now()),
            outcome: Some(RunOutcome::Stopped { by: StoppedBy::Jnana, detail: Some(detail.clone()) }),
            sha: jnana_db::CodeSha::of("async () => 1"),
        };
        let a = record_answer(&entry).expect("told");
        assert_eq!((a["status"].as_str(), a["by"].as_str(), a["run"].as_str(), a["during"].as_str()), (Some("stopped"), Some("jnana"), Some("c4"), Some(detail.as_str())));
        assert_eq!(a["not_run"].as_array().map(Vec::len), Some(2));
        assert!(a["ended_at"].is_string());
        // Closed without quitting: which step is not known, and it says so.
        let crashed = jnana_db::agents::code_runs::RunEntry { outcome: Some(RunOutcome::Stopped { by: StoppedBy::Jnana, detail: None }), ..entry.clone() };
        let c = record_answer(&crashed).unwrap();
        assert!(c["not_run"][0].as_str().unwrap().contains("not known"));
        // Any other end is not Jnana's to tell.
        let done = jnana_db::agents::code_runs::RunEntry { outcome: Some(RunOutcome::Completed), ..entry };
        assert!(record_answer(&done).is_none());
    }

    #[test]
    fn limits_follow_preferences_in_range() {
        let mut l = jnana_db::CodeRunLimits::default();
        let d = limits_of(&l);
        assert_eq!((d.code_time, d.whole_run, d.memory_bytes, d.steps), (Duration::from_secs(30), Duration::from_secs(30 * 60), 64 * 1024 * 1024, 200));
        l.memory_mb = 4096; // hand-edited past the range: kept to 256 MB
        l.steps = 0;
        let k = limits_of(&l);
        assert_eq!((k.memory_bytes, k.steps), (256 * 1024 * 1024, 1));
    }

    /// QA: a delete card the stop took back (`no_answer`) counted as done.
    #[test]
    fn what_did_not_happen_is_never_done() {
        for s in ["no_answer", "declined", "cancelled", "not_run", "not run: no answer", "stopped", "timeout"] {
            assert!(host::not_done_status(s), "{s}");
        }
        for s in ["deleted", "ok", "done", "confirmed", "approved", "committed", ""] {
            assert!(!host::not_done_status(s), "{s}");
        }
    }

    /// QA round 2: open_terminal answered needs_user (waiting for agent
    /// mode) and the step counted done.
    #[test]
    fn a_step_waiting_for_the_user_is_not_done() {
        use serde_json::json;
        assert!(host::waits_for_user(&json!({ "status": "needs_user" })));
        // Run 8: the hold's answer is final (nothing ran), never a pause.
        let held = json!({ "status": "needs_user", "needs": "user_deciding", "not_run": [{ "tool": "run" }] });
        assert!(!host::waits_for_user(&held));
        assert_eq!(host::step_end_of(&held, false), StepEnd::Cancelled);
        assert!(host::waits_for_user(&json!({ "request": "r1", "status": "pending" })));
        assert!(host::waits_for_user(&json!({ "terminal": "t1", "pending": true })));
        assert!(!host::waits_for_user(&json!({ "status": "ok", "terminal": "t1" })));
        let mut run = test_run(5);
        run.steps = vec![test_step(1, "open_terminal", Some(StepEnd::Waiting))];
        assert_eq!(run.counts(), super::run::Tally { waiting: 1, ..Default::default() });
        assert_eq!(StepEnd::Waiting.word(), "waiting_for_user");
    }

    /// Live QA (12 Dec): a Don't run and a refused statement came back to
    /// the code as plain values; they throw declined / refused.
    #[test]
    fn declined_and_refused_steps_throw() {
        use serde_json::json;
        let no = json!({ "status": "declined", "message": "the user chose Don't run at the real run. Nothing was written." });
        let (code, message) = host::thrown_for(StepEnd::Declined, "run", &no).expect("throws");
        assert_eq!(code, "declined");
        assert!(message.contains("Don't run"), "{message}");
        // A delete card's no says Don't delete and the file kept.
        let kept = json!({ "path": "qa/scratch.sql", "status": "declined" });
        let (code, message) = host::thrown_for(StepEnd::Declined, "delete_file", &kept).expect("throws");
        assert_eq!(code, "declined");
        assert_eq!(message, "The user chose Don't delete; qa/scratch.sql was kept.");
        let refused = json!({ "blocks": [{ "block": 2, "status": "refused", "error": { "code": "refused", "message": "Not run: this terminal's connection is fixed." } }] });
        let (code, message) = host::thrown_for(StepEnd::Refused, "run", &refused).expect("throws");
        assert_eq!(code, "refused");
        assert!(message.contains("connection is fixed"), "{message}");
        assert!(host::thrown_for(StepEnd::Done, "run", &json!({ "blocks": [] })).is_none());
        assert!(host::thrown_for(StepEnd::Failed, "run", &refused).is_none());
    }

    /// Tester report: codemode.save(name, {code, description}) stored the
    /// calling run's own source. The code given is what is stored, and the
    /// answer says name, size and whether it replaced.
    #[test]
    fn save_stores_the_code_given_and_says_so() {
        use serde_json::json;
        let src = "async () => {\n  return 1;\n}";
        let args = json!({ "name": "row count", "code": src, "description": "d" });
        assert_eq!(host::saved_source(&args).unwrap(), src, "exactly the code given");
        let a = host::saved_answer("row count", src, false);
        assert_eq!((a["status"].as_str(), a["replaced"].as_bool()), (Some("saved"), Some(false)));
        assert_eq!((a["name"].as_str(), a["bytes"].as_u64(), a["lines"].as_u64()), (Some("row count"), Some(src.len() as u64), Some(3)));
        assert_eq!(host::saved_answer("row count", src, true)["status"], "replaced");
    }

    /// A save without code, or with something that is not a string, fails
    /// naming `code`; nothing else is stored in its place.
    #[test]
    fn save_without_code_says_which_argument_is_missing() {
        use serde_json::json;
        for args in [json!({ "name": "n" }), json!({ "name": "n", "code": null }), json!({ "name": "n", "code": "  " })] {
            let e = host::saved_source(&args).unwrap_err();
            assert_eq!(e.code, super::super::errors::Code::BadArgs);
            assert!(e.message.contains("code is required") && e.message.contains("Nothing was saved"), "{}", e.message);
        }
        let e = host::saved_source(&json!({ "code": { "a": 1 } })).unwrap_err();
        assert!(e.message.contains("code must be a string, not an object"), "{}", e.message);
    }

    /// QA pass 2: codemode.save({..}) saved "[object Object]".
    #[test]
    fn a_saved_code_name_must_be_a_string() {
        use serde_json::json;
        assert_eq!(host::saved_name("codemode.save", &json!({ "name": " Table sizes " })).unwrap(), "Table sizes");
        let e = host::saved_name("codemode.save", &json!({ "name": { "a": 1 } })).unwrap_err();
        assert_eq!(e.code, super::super::errors::Code::BadArgs);
        assert!(e.message.contains("not an object"), "{}", e.message);
        assert!(host::saved_name("codemode.get", &json!({ "name": 3 })).is_err());
        assert!(host::saved_name("codemode.run", &json!({})).is_err());
        assert_eq!(host::saved_name("codemode.list", &json!({})).unwrap(), "");
    }

    /// QA pass 2: a Stop is never "declined"; an unanswered card is not
    /// run; a statement error ("No terminator") is failed, never done.
    #[test]
    fn each_step_ends_as_what_happened() {
        use serde_json::json;
        let end = host::step_end_of;
        assert_eq!(end(&json!({ "status": "no_answer" }), true), StepEnd::Cancelled);
        assert_eq!(end(&json!({ "status": "no_answer" }), false), StepEnd::Cancelled);
        assert_eq!(end(&json!({ "status": "declined" }), true), StepEnd::Cancelled, "stopped, not declined");
        assert_eq!(end(&json!({ "status": "declined" }), false), StepEnd::Declined);
        assert_eq!(end(&json!({ "status": "needs_user", "pending": true }), false), StepEnd::Waiting);
        assert_eq!(end(&json!({ "status": "incomplete", "error": { "code": "incomplete", "message": "No terminator: …" } }), false), StepEnd::Failed);
        assert_eq!(end(&json!({ "blocks": [{ "status": "ok" }, { "error": { "message": "No terminator" } }] }), false), StepEnd::Failed);
        assert_eq!(end(&json!({ "status": "ok", "error": null, "rows": 3 }), false), StepEnd::Done);
        assert_eq!(end(&json!({ "status": "deleted" }), false), StepEnd::Done);
    }

    /// QA pass 3 (c16): open_terminal on an adopted terminal lists its old
    /// blocks; an incomplete one there is not this step failing. A failed
    /// step's error is its own error, never the whole answer.
    #[test]
    fn only_this_steps_blocks_count() {
        use serde_json::json;
        let adopted = json!({ "connected": true, "error": null, "blocks": [{ "block": 3, "status": "incomplete" }] });
        assert_eq!(host::step_end_of(&host::own_blocks("open_terminal", &adopted), false), StepEnd::Done);
        assert_eq!(host::step_end_of(&host::own_blocks("run", &adopted), false), StepEnd::Failed, "run's blocks are its own");
        let ran = json!({ "status": "ok", "blocks": [{ "block": 7, "error": { "message": "No terminator" } }] });
        assert_eq!(host::failure_of(&ran), json!({ "message": "No terminator", "block": 7 }));
        assert_eq!(host::failure_of(&json!({ "error": { "code": "db_error" }, "rows": 1 })), json!({ "code": "db_error" }));
    }

    #[test]
    fn saved_code_steps_have_their_line() {
        assert_eq!(host::saved_step_title("codemode.save", "Table sizes"), "Saved code 'Table sizes' for reuse");
        assert_eq!(host::saved_step_title("codemode.run", "Table sizes"), "Ran saved code 'Table sizes'");
        assert_eq!(host::saved_step_title("codemode.list", ""), "Listed the saved code");
    }

    /// Decision 8: only codemode and a few direct tools are offered; code
    /// reaches every other tool, never codemode, wait or resume.
    #[test]
    fn the_offered_tools_and_the_api() {
        assert!(is_offered("codemode") && is_offered("register") && is_offered("wait"));
        assert!(!is_offered("run") && !is_offered("open_terminal"));
        let offered = offered_tools();
        let names: Vec<&str> = offered.iter().filter_map(|t| t["name"].as_str()).collect();
        assert_eq!(names.first(), Some(&"codemode"));
        for t in NOT_IN_CODE {
            assert!(api().describe(&format!("jnana.{t}")).is_none(), "{t} is not in code");
        }
        assert!(api().describe("jnana.run").is_some(), "run is in code");
        for f in ["search", "describe", "save", "run", "list", "get", "remove"] {
            assert!(api().describe(&format!("codemode.{f}")).is_some(), "codemode.{f} is described");
        }
    }

    /// A client cuts a description at about 4,090 characters.
    #[test]
    fn the_codemode_description_gives_the_arguments_and_fits() {
        let offered = offered_tools();
        let description = offered[0]["description"].as_str().expect("its description");
        assert!(description.chars().count() < 4000, "{}", description.chars().count());
        assert!(description.contains("No need to describe first: jnana.run({"), "{description}");
    }

    #[test]
    fn a_run_and_its_blocks_are_typed_down_to_the_rows() {
        let run = api().describe("jnana.run").expect("run");
        let blocks = run.split("blocks?: ").nth(1).expect("blocks");
        assert!(blocks.starts_with('{'), "{run}");
        assert!(run.contains("rows?: Record<string, string | number | boolean | null>[];"), "{run}");
        for field in ["status: string;", "error?: {", "columns?: string[];"] {
            assert!(run.contains(field), "{field} in {run}");
        }
    }

    /// Live QA, Phase 17 (c4): `\c shop` refused in an agent's terminal
    /// counted `failed`; (c6) the statement a Stop cancelled counted
    /// `failed` while the answer listed it as not run.
    #[test]
    fn refusals_and_stopped_statements_count_as_what_they_were() {
        use serde_json::json;
        let end = host::step_end_of;
        let refused = json!({ "blocks": [{ "block": 6, "status": "refused", "error": { "code": "refused", "message": "Not run: this terminal's connection is fixed." } }] });
        assert_eq!(end(&refused, false), StepEnd::Refused);
        assert_eq!(end(&json!({ "error": { "code": "read_only", "message": "read only" } }), false), StepEnd::Refused);
        let mixed = json!({ "blocks": [{ "status": "refused", "error": { "code": "refused" } }, { "status": "error", "error": { "code": "db_error" } }] });
        assert_eq!(end(&mixed, false), StepEnd::Failed, "a database error among them is a failure");
        let cancelled = json!({ "blocks": [{ "block": 13, "status": "cancelled", "error": { "code": "cancelled", "message": "ERROR:  canceling statement due to user request", "cancelled_by": "agent" } }] });
        assert_eq!(end(&cancelled, true), StepEnd::Cancelled, "cut off by the stop: not run");
        assert_eq!(end(&cancelled, false), StepEnd::Failed, "cancelled outside a stop is still not done");
        let db = json!({ "blocks": [{ "status": "error", "error": { "code": "db_error", "sqlstate": "42P01" } }] });
        assert_eq!(end(&db, true), StepEnd::Failed, "a real error during a stop stays failed");
        let mut run = test_run(6);
        let mut s = test_step(1, "run", Some(end(&cancelled, true)));
        s.page_step = Some(13);
        run.steps = vec![s];
        let steps = run.steps_json();
        assert_eq!((steps["failed"].as_u64(), steps["not_run"].as_u64()), (Some(0), Some(1)));
        assert_eq!((steps["not_done"][0]["step"].as_u64(), steps["not_done"][0]["page_step"].as_u64()), (Some(1), Some(13)), "both numbers, each under its own key");
    }

    /// Live QA, Phase 17 (c1): open_terminal's agent-mode dialog came back
    /// to the code as a value. Such answers make the step wait (and ask
    /// again); a confirmation with a request never does: asking again would
    /// send the statement again.
    #[test]
    fn a_dialog_holds_the_step_and_a_confirmation_does_not() {
        use serde_json::json;
        assert!(host::needs_dialog(&json!({ "status": "needs_user", "needs": "allow_client", "retry_after_ms": 3000 })));
        assert!(host::needs_dialog(&json!({ "status": "needs_user", "needs": "dialog_open" })));
        assert!(!host::needs_dialog(&json!({ "status": "needs_user", "needs": "agent_mode" })), "board AN: no agent mode");
        assert!(!host::needs_dialog(&json!({ "status": "needs_user", "needs": "allow_client", "request": "r4" })));
        assert!(!host::needs_dialog(&json!({ "status": "needs_user", "request": "r4" })));
        assert!(!host::needs_dialog(&json!({ "status": "ok", "terminal": "t1" })));
        let mut s = test_step(2, "open_terminal", None);
        s.asks_user = Some("Jnana asks the user to allow Claude Code to use it.".into());
        s.waits_for = Some("approval");
        let r = request_json(&s, None);
        assert_eq!((r["card"].as_str(), r["message"].as_str()), (Some("dialog"), Some("Jnana asks the user to allow Claude Code to use it.")));
    }

    /// Live QA, Phase 17 (c6): the agent stopped its run and the statement
    /// said `cancelled_by: "user"`.
    #[test]
    fn a_cancelled_statement_says_who_ended_the_run() {
        assert_eq!(cancelled_by_word(Some(StoppedBy::AgentLeft)), Some("agent"));
        assert_eq!(cancelled_by_word(Some(StoppedBy::AgentStopped)), Some("agent"));
        assert_eq!(cancelled_by_word(None), Some("agent"), "the agent's code threw");
        assert_eq!(cancelled_by_word(Some(StoppedBy::User)), Some("user"));
        assert_eq!(cancelled_by_word(Some(StoppedBy::Released)), Some("user"));
        assert_eq!(cancelled_by_word(Some(StoppedBy::Limit)), Some("limit"));
        assert_eq!(cancelled_by_word(Some(StoppedBy::Jnana)), Some("jnana"));
        // A stored record's values name nobody: never Jnana or the agent.
        assert_eq!(cancelled_by_word(Some(StoppedBy::AgentLegacy)), None);
        assert_eq!(cancelled_by_word(Some(StoppedBy::Unknown)), None);
    }

    /// Live QA, Phase 17: wait required `request`, so a strict client
    /// refused wait { run: "c5" }.
    #[test]
    fn wait_takes_a_run_without_a_request() {
        let offered = offered_tools();
        let wait = offered.iter().find(|t| t["name"] == "wait").expect("wait is offered");
        assert!(wait.pointer("/inputSchema/required").is_none(), "neither argument is required alone");
        assert!(wait.pointer("/inputSchema/properties/run").is_some());
        assert!(wait.pointer("/inputSchema/properties/request").is_some());
        assert!(wait.pointer("/inputSchema/properties/wait_ms").is_some(), "one unit everywhere; wait_s still works");
    }
}
