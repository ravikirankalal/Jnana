//! Code mode in the app (docs/PHASE17.md, 17a and 17b): the `codemode`
//! tool, the tools offered beside it (decision 8), `wait` and `stop` on
//! runs, paused runs kept alive, the answers, and saved code. The sandbox
//! is `jnana-codemode`; its `jnana.*` calls go to the same dispatcher as
//! MCP calls ([`host`]); a run's live state is [`run::CodeRuns`].

pub mod export;
mod host;
pub mod run;
pub(crate) use host::join_run;

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, Utc};
use gpui_kit::{App, AppContext as _, AsyncApp};
use jnana_codemode::{Api, Engine, Finished, LimitKind, Limits, RunOutcome as Outcome, StopBy, ToolSpec};
use jnana_db::agents::code_runs::{CodeStore, NewRun, RunOutcome, StoppedBy};
use jnana_db::{CodeLimit, CodeRunId};
use jnana_query::QueryTab;
use jnana_ui::AppPrefs;
use serde_json::{Value, json};
use uuid::Uuid;

use super::errors::{AgentError, Code, bad_args, client_gone, err};
use super::tools::{Res, sleep, str_arg};
use super::{ClientId, Hub, Target};
use run::{CodeRuns, Ended, Run, RunsEvent, Step, StepEnd};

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
        "description": "Runs JavaScript in Jnana's sandbox: write an async arrow function, `async () => { …; return value; }`. Globals: `jnana` (one function per Jnana tool: jnana.run, jnana.search_objects, …, same arguments and answers; a refusal throws JnanaError with code, message and hint) and `codemode` (codemode.search(words) finds functions, codemode.describe(\"jnana.run\") gives their TypeScript types; codemode.save/run/list keep code for reuse). Put the queries for one task in one call, even when one depends on another: your code can read a query's rows and pass values into the next. Every SQL statement shows in the user's terminal with your reason and goes through their approvals; a step that waits for the user pauses the code. No network, files or timers. Answers completed (result, the value you return), completed_with_errors (the code ran to its end but some of its steps failed or were refused: failed counts them, message gives the first error, steps.not_done each one), failed (every step failed or was refused, same fields), completed_with_cancels (the code ran to its end, but the user cancelled some of its steps with Esc or Cancel: cancelled counts them, steps.not_done lists each with ended \"cancelled\"; that is the user's choice, not your error), paused (the run goes on: wait { run }), error or stopped, with steps counted and what did not run.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "code": { "type": "string", "description": "An async arrow function in plain JavaScript (not TypeScript)." },
                "reason": { "type": "string", "description": "One sentence the user reads on the strip, the Agent page and Activity; every step of the run carries it." },
                "terminal": { "type": ["integer", "string"], "description": "The run's home terminal (t1), where its state shows. Default: your terminal in front." },
                "wait_s": { "type": "integer", "description": "How long to wait before answering paused (default 120). The run goes on after that." },
            },
            "required": ["code", "reason"],
        },
    })
}

/// `tools/list` in code mode.
pub fn offered_tools() -> Vec<Value> {
    let mut out = vec![schema()];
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
                props.insert("wait_s".into(), json!({ "type": "integer", "description": "With run: how long to wait before answering paused again (default 120)." }));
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
        let specs = super::tools::tool_list()
            .into_iter()
            .filter_map(|t| {
                let name = t.get("name")?.as_str()?.to_string();
                if NOT_IN_CODE.contains(&name.as_str()) {
                    return None;
                }
                let description = t.get("description").and_then(Value::as_str).unwrap_or("").to_string();
                let schema = t.get("inputSchema").cloned().unwrap_or_else(|| json!({ "type": "object" }));
                Some(ToolSpec::new(name, description, schema))
            })
            .collect();
        Api::new(specs)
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
                Some(Ok(wait_answer(id, Duration::from_secs(5), cx).await))
            } else {
                let wait = Duration::from_secs(args.get("wait_s").and_then(Value::as_u64).unwrap_or(WAIT_S).min(MAX_WAIT_S));
                Some(Ok(wait_answer(id, wait, cx).await))
            }
        }
        _ => None,
    }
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
    let wait = Duration::from_secs(args.get("wait_s").and_then(Value::as_u64).unwrap_or(WAIT_S).min(MAX_WAIT_S));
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
            connections,
            home: home.as_ref().map(|h| h.downgrade()),
            terminals: Vec::new(),
            files: Vec::new(),
            limits_whole_run: limits.whole_run,
            handle: Some(handle),
            saved: Vec::new(),
            told: false,
            still_running: Vec::new(),
            final_words: None,
            watching: Vec::new(),
        };
        CodeRuns::global(cx).update(cx, |r, cx| r.add(run, cx));
        push_summary(id, cx);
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

/// Waits up to `wait` for run `id` to end: its answer, else `paused`.
async fn wait_answer(id: CodeRunId, wait: Duration, cx: &mut AsyncApp) -> Value {
    let begun = Instant::now();
    loop {
        let now = cx.update(|cx| {
            CodeRuns::global(cx).update(cx, |r, _| {
                r.get_mut(id).map(|run| match &run.ended {
                    // The agent has its end now: resume won't tell it again.
                    Some(e) => {
                        run.told = true;
                        (true, e.answer.clone())
                    }
                    None => (false, paused(run)),
                })
            })
        });
        match now {
            None => return json!({ "status": "error", "run": id.to_string(), "error": { "code": "no_session", "message": format!("No code run {id} in this Jnana") } }),
            Some((true, answer)) => return answer,
            Some((false, answer)) if begun.elapsed() >= wait => return answer,
            Some(_) => sleep(cx, host::TICK).await,
        }
    }
}

/// `paused`: the run goes on; what it waits for.
pub(crate) fn paused(run: &Run) -> Value {
    let pending: Vec<Value> = run
        .current()
        .filter(|s| s.waits_for.is_some())
        .map(|s| json!({ "step": s.n, "tool": s.tool, "waits_for": s.waits_for, "request": s.request.clone().unwrap_or_else(|| request_json(s, None)) }))
        .into_iter()
        .collect();
    let message = match run.current() {
        Some(s) if s.waits_for.is_some() => format!("Step {} ({}) waits for the user in Jnana; the run goes on there.", s.n, s.tool),
        Some(s) => format!("Step {} ({}) is still running; the run goes on in Jnana.", s.n, s.tool),
        None => "The code is still running in Jnana.".to_string(),
    };
    json!({
        "status": "paused",
        "run": run.id.to_string(),
        "pending": pending,
        "steps": run.steps_json(),
        "message": message,
        "next": format!("wait {{ run: \"{}\" }} picks it up; stop {{ run: \"{}\" }} ends it", run.id, run.id),
    })
}

/// Where a step waits: a terminal's or a file's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WaitPlace {
    Terminal(String),
    File(String),
    /// Jnana's own question on the statement (no WHERE…) in a terminal or
    /// a file tab (`file`), with the buttons it shows ("Run anyway or
    /// Cancel"): never the approval card's Allow or Deny (QA pass 2, 66).
    Question { place: String, file: bool, buttons: String },
}

/// A paused answer's `request` for step `s` that waits for the user: what
/// it waits for (the card, or the statement handed over), where, and the
/// statement or file, in the agent's own words where it gave them.
pub(crate) fn request_json(s: &Step, place: Option<&WaitPlace>) -> Value {
    let at = match place {
        Some(WaitPlace::Terminal(t)) | Some(WaitPlace::File(t)) | Some(WaitPlace::Question { place: t, .. }) => format!(" in {t}"),
        None => " in Jnana".to_string(),
    };
    let question = match place {
        Some(WaitPlace::Question { buttons, .. }) => Some(buttons.as_str()),
        _ => None,
    };
    let (card, message) = match (s.waits_for, s.tool.as_str()) {
        // A dialog in front of the user (allowing the client),
        // in Jnana's own words for it.
        _ if s.asks_user.is_some() => ("dialog", s.asks_user.clone().unwrap_or_default()),
        _ if question.is_some() => ("confirmation", format!("Jnana asks the user about the statement{at} ({}); it has not run.", question.unwrap_or_default())),
        (Some("ask_to_run"), _) => ("handed_over", format!("The statement was handed to the user{at}: it runs only if they run it from their prompt.")),
        (Some("commit"), _) => ("commit", format!("The transaction waits for the user's Commit or Roll back{at}.")),
        (Some("user_transaction"), _) => (
            "user_transaction",
            format!("The write waits for the user's own transaction{at} to end (their Commit or Roll back); no card yet, nothing has run. Then it runs if always allowed, otherwise the user is asked on its card."),
        ),
        (_, "delete_file") => ("delete_card", format!("The user is asked to delete the file{at} (Delete or Don't delete); nothing is deleted until they choose.")),
        // Phase 19 option 3: Allow stays off while the user's own transaction
        // is open in that terminal, so the agent is told it may wait for that.
        _ => ("approval_card", format!("The user is asked to allow the statement{at} (Allow or Deny, or its typed name); it has not run. If the user has a transaction of their own open there, it waits for their Commit or Roll back first.")),
    };
    let mut out = json!({ "card": card, "message": message });
    match place {
        Some(WaitPlace::Terminal(t)) => out["terminal"] = json!(t),
        Some(WaitPlace::File(f)) => out["file"] = json!(f),
        Some(WaitPlace::Question { place, file, .. }) => out[if *file { "file" } else { "terminal" }] = json!(place),
        None => {}
    }
    if let Some(sql) = &s.sql {
        out["sql"] = json!(sql);
    }
    if let Some(name) = &s.name {
        out[if s.tool == "delete_file" { "path" } else { "name" }] = json!(name);
    }
    out
}

/// Follows run `id` until it ends: what it waits for (paused code time,
/// the band's Warning slots), then its end.
async fn watch(id: CodeRunId, t: Target, cx: &mut AsyncApp) {
    loop {
        let finished = cx.update(|cx| {
            tick_waits(id, cx);
            CodeRuns::global(cx).update(cx, |r, _| r.get_mut(id).and_then(|run| run.handle.as_mut().and_then(|h| h.try_finished())))
        });
        if let Some(f) = finished {
            cx.update(|cx| finish(id, f, &t, cx));
            return;
        }
        sleep(cx, host::TICK).await;
    }
}

/// What the step running now waits for, if it waits for the user.
fn tick_waits(id: CodeRunId, cx: &mut App) {
    let waiting = super::prompts::waiting_connections(cx);
    // Where it waits: its file with a delete card, else its terminal with
    // the card or the handed-over statement, else its home terminal.
    let (terminals, files, home) = CodeRuns::global(cx)
        .read(cx)
        .get(id)
        .map(|r| (r.terminals.iter().filter_map(|w| w.upgrade()).collect::<Vec<_>>(), r.files.iter().filter_map(|w| w.upgrade()).collect::<Vec<_>>(), r.home.as_ref().and_then(|h| h.upgrade())))
        .unwrap_or_default();
    let deleting = files.iter().find(|f| f.read(cx).delete_asking().is_some()).map(|f| {
        let f = f.read(cx);
        f.file_path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.title().to_string())
    });
    // Jnana's own question (no WHERE…) in a file tab or a terminal, with
    // the buttons it shows (QA pass 2, 66: the agent was told "Allow or
    // Don't run" while the user saw Run anyway and Cancel).
    let question = files
        .iter()
        .find_map(|f| {
            let f = f.read(cx);
            let buttons = jnana_query::confirmation_buttons(&f.confirming()?.reasons)?;
            let place = f.file_path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.title().to_string());
            Some(WaitPlace::Question { place, file: true, buttons })
        })
        .or_else(|| {
            terminals.iter().find_map(|t| {
                let t = t.read(cx);
                Some(WaitPlace::Question { buttons: t.confirm_buttons()?, place: t.title().to_string(), file: false })
            })
        });
    let asking = terminals.iter().find(|t| t.read(cx).ask().is_some()).map(|t| t.read(cx).title().to_string());
    // The terminal showing the card first; only then any of the run's
    // terminals on the waiting connection (live QA 13 Dec: the agent was
    // told Terminal 3 while the card was in Terminal 4, same connection).
    let carding = terminals
        .iter()
        .find(|t| t.read(cx).awaits_approval() || t.read(cx).confirming())
        .or_else(|| terminals.iter().find(|t| waiting.contains(&t.read(cx).connection())))
        .map(|t| t.read(cx).title().to_string());
    let home = home.map(|t| t.read(cx).title().to_string());
    // Live QA (13 Dec): a write held by the user's own transaction has no
    // card yet; the agent is told it waits for that transaction to end.
    let holding = terminals.iter().any(|t| t.read(cx).holds_write());
    let changed = CodeRuns::global(cx).update(cx, |r, cx| {
        let Some(run) = r.get_mut(id) else { return None };
        let on_card = run.connections.iter().any(|c| waiting.contains(c));
        let waits_for = run.steps.last().filter(|s| s.ended.is_none()).and_then(|s| match s.tool.as_str() {
            _ if s.asks_user.is_some() => Some("approval"),
            "ask_to_run" => Some("ask_to_run"),
            "wait_transaction" => Some("commit"),
            "delete_file" if deleting.is_some() => Some("approval"),
            _ if holding && question.is_none() => Some("user_transaction"),
            _ if on_card || question.is_some() => Some("approval"),
            _ => None,
        });
        let was = run.waiting();
        if let Some(s) = run.steps.last_mut().filter(|s| s.ended.is_none()) {
            s.waits_for = waits_for;
            let place = match (waits_for, s.tool.as_str()) {
                (None, _) => None,
                (_, "delete_file") => deleting.clone().map(WaitPlace::File),
                (Some("ask_to_run"), _) => asking.clone().or_else(|| home.clone()).map(WaitPlace::Terminal),
                (Some("commit"), _) => home.clone().map(WaitPlace::Terminal),
                _ => question.clone().or_else(|| carding.clone().or_else(|| home.clone()).map(WaitPlace::Terminal)),
            };
            s.request = waits_for.map(|_| request_json(s, place.as_ref()));
        }
        let now = waits_for.is_some();
        if now != was {
            if now {
                run.waits.push((Local::now(), None));
            } else if let Some(w) = run.waits.last_mut() {
                w.1 = Some(Local::now());
            }
            if let Some(h) = &run.handle {
                h.interrupt().set_waiting_for_user(now);
            }
            cx.emit(RunsEvent::Step(id));
            cx.notify();
            return Some(now);
        }
        None
    });
    // QA pass 2: every tab the run shows in says it waits for the user, not
    // "Running code", while it does (one state on the chip, pill and strips).
    if let Some(now) = changed {
        for f in &files {
            f.update(cx, |f, cx| f.set_code_run_waiting(now, cx));
        }
    }
}

/// Stops run `id` (`by`): the sandbox stops at once; in its terminals the
/// running statement is cancelled and what waits for the user closes; in
/// its tabs the strip and a delete card go.
pub fn stop_run(id: CodeRunId, by: StoppedBy, cx: &mut App) {
    if record_only(by) {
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
        end_in_tabs(id, true, Some(by), cx);
    }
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
    let (terminals, files, session) = CodeRuns::global(cx)
        .read(cx)
        .get(id)
        .map(|r| (r.terminals.iter().filter_map(|w| w.upgrade()).collect::<Vec<_>>(), r.files.iter().filter_map(|w| w.upgrade()).collect::<Vec<_>>(), r.session.clone()))
        .unwrap_or_default();
    let run = id.to_string();
    let window = cx.try_global::<CodeTarget>().map(|t| t.0);
    // Phase 23: who the statement it cuts off says stopped it. Nobody is
    // only a stored record's (never a live stop): nothing is cut off then.
    let cancelled = cancelled_by(by, &session, cx);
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
                    super::tools::remember_stop_by(tab2.entity_id(), block, word, cx);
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
/// (`None`), the agent's, by the name session `session` **registered**
/// (kept after it left), never the program's.
/// `None` for a stored record's values only (`AgentLegacy`, `Unknown`):
/// nobody is known to have stopped it, so nobody is named.
fn cancelled_by(by: Option<StoppedBy>, session: &str, cx: &App) -> Option<jnana_db::CancelledBy> {
    Some(match by {
        Some(StoppedBy::User | StoppedBy::Released) => jnana_db::CancelledBy::User,
        Some(StoppedBy::Jnana | StoppedBy::Limit) => jnana_db::CancelledBy::Jnana,
        Some(StoppedBy::AgentLegacy | StoppedBy::Unknown) => return None,
        Some(StoppedBy::AgentLeft | StoppedBy::AgentStopped) | None => {
            let name = Hub::try_global(cx).and_then(|h| h.read(cx).sessions().get(session).and_then(|s| s.identity.name.clone()));
            match name {
                Some(name) => jnana_db::CancelledBy::Agent(name.into()),
                // A session with no registered name can't start a run. Were
                // it ever to, Jnana is what ends it: never the program's
                // name, and never the user, who didn't ask.
                None => {
                    debug_assert!(false, "a code run's session {session} has no registered name");
                    jnana_db::CancelledBy::Jnana
                }
            }
        }
    })
}

/// The window code runs act in, for ending them in their terminals.
struct CodeTarget(gpui_kit::AnyWindowHandle);
impl gpui_kit::Global for CodeTarget {}

/// Steps still open when the run ends did not run: not_run.
fn cut_off_steps(run: &mut Run) {
    for s in run.steps.iter_mut().filter(|s| s.end.is_none()) {
        s.end = Some(StepEnd::Cancelled);
    }
}

/// The sandbox ended run `id`: its answer, its record, its tabs.
fn finish(id: CodeRunId, f: Finished, _t: &Target, cx: &mut App) {
    let connected = |client: ClientId, cx: &App| Hub::try_global(cx).is_some_and(|h| h.read(cx).client_name(client).is_some());
    // QA pass 3: a step the end cut off (Stop, an error, a limit) never
    // finished: it counts not_run, so `steps.not_run` agrees with the
    // answer's `not_run` list and `not_done`.
    CodeRuns::global(cx).update(cx, |r, _| {
        if let Some(run) = r.get_mut(id) {
            cut_off_steps(run);
        }
    });
    let Some((mut answer, by, outcome, record, cancel)) = CodeRuns::global(cx).read(cx).get(id).map(|run| ended(run, &f, connected(run.client, cx))) else { return };
    // A transaction the run left open is said, as on `run` (ending the run
    // never commits or rolls back by itself).
    with_transactions(&mut answer, open_transactions(id, cx));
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
    push_summary(id, cx);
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
    push_summary(id, cx);
    cx.refresh_windows();
}

/// For the headless tests (QA run 24): run `id`'s code returned while
/// statements it started in `file` still run, as `finish` records it.
#[doc(hidden)]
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
            let mut txn = super::tools::transaction_in(t, cx)?;
            if txn.get("open").and_then(Value::as_bool) != Some(true) {
                return None;
            }
            txn["terminal"] = json!(t.title().to_string());
            if txn.get("next").is_none() {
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
fn ended(run: &Run, f: &Finished, connected: bool) -> (Value, Option<StoppedBy>, String, RunOutcome, bool) {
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
                    not_run.push(json!(format!("Step {} ({}) was cancelled; nothing of it ran unless its block says so.", d.step, d.tool)));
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

/// The steps of `run` that failed or were refused: how many, and one line
/// saying so ("1 of 3 steps failed: ERROR:  column \"status\" does not
/// exist"). `None` when none did.
pub(crate) fn failures(run: &Run) -> Option<Failures> {
    // QA Run 12 (c218): a step that didn't run (kept back on a lost or
    // connecting session, never answered) is not done either: never
    // "completed". One the user cancelled is theirs: [`cancels_words`].
    let bad: Vec<&Step> = run.steps.iter().filter(|s| matches!(s.end, Some(StepEnd::Failed | StepEnd::Refused | StepEnd::Cancelled)) && !s.user_cancelled()).collect();
    let first = bad.first()?;
    let total = run.steps.len();
    let not_run = bad.iter().filter(|s| s.end == Some(StepEnd::Cancelled)).count();
    let verb = if not_run == bad.len() {
        "didn't run"
    } else if not_run > 0 {
        "failed or didn't run"
    } else if bad.iter().all(|s| s.end == Some(StepEnd::Refused)) {
        "were refused"
    } else {
        "failed"
    };
    let verb = if bad.len() == 1 { verb.replace("were", "was") } else { verb.to_string() };
    let steps = if total == 1 { "step".to_string() } else { "steps".to_string() };
    let why = first.error.as_ref().and_then(|e| e.get("message").and_then(Value::as_str)).map(|m| format!(": {}", m.trim())).unwrap_or_default();
    let more = if bad.len() > 1 { format!(" (step {} first; see steps.not_done)", first.n) } else { format!(" (step {})", first.n) };
    Some(Failures { failed: bad.len(), not_run, total, message: format!("{} of {total} {steps} {verb}{more}{why}", bad.len()) })
}

/// The steps of `run` the user cancelled (Esc, Cancel): how many, and
/// "you stopped 1 step". `None` when they cancelled none.
pub(crate) fn cancels_words(run: &Run) -> Option<(usize, String)> {
    let n = run.steps.iter().filter(|s| s.user_cancelled()).count();
    (n > 0).then(|| (n, format!("you stopped {n} {}", if n == 1 { "step" } else { "steps" })))
}

/// "The user cancelled step 2 (Esc or Cancel); nothing of it ran unless
/// its block says so. Your code went on to its end."
fn cancels_message(run: &Run) -> String {
    let n: Vec<String> = run.steps.iter().filter(|s| s.user_cancelled()).map(|s| s.n.to_string()).collect();
    let which = match n.as_slice() {
        [one] => format!("step {one}"),
        [rest @ .., last] => format!("steps {} and {last}", rest.join(", ")),
        [] => "no step".into(),
    };
    format!("The user cancelled {which} (Esc or Cancel); nothing of it ran unless its block says so. Your code went on to its end; see steps.not_done.")
}

/// A run's steps that failed, were refused or didn't run, of all its steps.
pub(crate) struct Failures {
    /// Every step not done this way, `not_run` included.
    pub failed: usize,
    /// Of those, the ones that didn't run.
    pub not_run: usize,
    pub total: usize,
    /// "1 of 3 steps failed (step 2): ERROR: …", for the agent.
    pub message: String,
}

impl Failures {
    /// Every step failed: the run failed.
    pub fn all(&self) -> bool {
        self.failed >= self.total
    }

    /// "1 of 2 steps failed" (board AG, AGL9); "1 of 1 step not run",
    /// "2 of 3 steps failed or not run".
    pub fn count_words(&self) -> String {
        let steps = if self.total == 1 { "step" } else { "steps" };
        let how = match self.not_run {
            0 => "failed",
            n if n == self.failed => "not run",
            _ => "failed or not run",
        };
        format!("{} of {} {steps} {how}", self.failed, self.total)
    }

    /// The run's outcome in the board's words: "Completed with errors · 1
    /// of 2 steps failed", "Failed · 2 of 2 steps failed".
    pub fn outcome_words(&self) -> String {
        let lead = if self.all() { "Failed" } else { "Completed with errors" };
        format!("{lead} · {}", self.count_words())
    }
}

/// A run that ended `error` because its last step threw what the user
/// chose (Cancel, Esc, Don't run) or what didn't run: that, in words ("you
/// declined step 1"), for its header and head. `None` for the code's own
/// errors (`code_error`, a syntax error, …) and a step that failed.
pub(crate) fn user_ended(run: &Run, code: &str) -> Option<String> {
    const CODE_ERRORS: [&str; 5] = ["code_error", "syntax_error", "bad_code", "bad_result", "never_settles"];
    if CODE_ERRORS.contains(&code) {
        return None;
    }
    let s = run.steps.last()?;
    match s.end? {
        StepEnd::Declined => Some(format!("you declined step {}", s.n)),
        StepEnd::Cancelled => Some(format!("step {} did not run", s.n)),
        _ => None,
    }
}

/// The agent's client left: its run stops at once (decision 11).
pub(super) fn client_left(client: ClientId, cx: &mut App) {
    let ids: Vec<CodeRunId> = CodeRuns::try_global(cx).map(|r| r.read(cx).live().filter(|r| r.client == client).map(|r| r.id).collect()).unwrap_or_default();
    for id in ids {
        stop_run(id, StoppedBy::AgentLeft, cx);
    }
}

/// The user released `connection`: runs working there end.
pub(super) fn connection_released(connection: Uuid, cx: &mut App) {
    let ids: Vec<CodeRunId> = CodeRuns::try_global(cx).map(|r| r.read(cx).live_on(connection).iter().map(|r| r.id).collect()).unwrap_or_default();
    for id in ids {
        stop_run(id, StoppedBy::Released, cx);
    }
}

/// Stop code run (the strip, the Agent page's header): the user stops the
/// live runs on `connection`.
pub fn stop_on_connection(connection: Uuid, cx: &mut App) {
    let ids: Vec<CodeRunId> = CodeRuns::try_global(cx).map(|r| r.read(cx).live_on(connection).iter().map(|r| r.id).collect()).unwrap_or_default();
    for id in ids {
        stop_run(id, StoppedBy::User, cx);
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

/// The code run the status shows on `connection` (live, else the last one
/// there), with its band for the step rail.
pub fn run_on(connection: Uuid, cx: &App) -> Option<(crate::agent_status::RunFacts, jnana_ui::RunBand)> {
    let runs = CodeRuns::try_global(cx)?;
    let r = runs.read(cx);
    let run = r.latest_on(connection)?;
    let facts = crate::agent_status::RunFacts {
        id: run.id.to_string(),
        reason: run.reason.clone(),
        steps: run.steps.len(),
        waiting: run.current().and_then(|s| s.waits_for),
        live: run.is_live(),
        ended: run.ended.as_ref().map(|e| {
            use crate::agent_status::RunEndBy;
            let by = match e.stopped_by {
                // QA run 24: its statements still run: never "completed".
                _ if !run.still_running.is_empty() => RunEndBy::CodeFinished { words: run.still_running_words().unwrap_or_default() },
                None if e.answer.get("status").and_then(Value::as_str) == Some("error") => {
                    match user_ended(run, e.answer.pointer("/error/code").and_then(Value::as_str).unwrap_or_default()) {
                        Some(tail) => RunEndBy::User(tail),
                        None => RunEndBy::Error,
                    }
                }
                // AGL9: a run that returned with failed steps says so.
                None => match failures(run) {
                    Some(f) if f.all() => RunEndBy::Failed { words: f.count_words() },
                    Some(f) => RunEndBy::CompletedWithErrors { words: f.count_words() },
                    None => match cancels_words(run) {
                        Some((_, words)) => RunEndBy::CompletedWithCancels { words },
                        None => RunEndBy::Completed,
                    },
                },
                Some(StoppedBy::User) => RunEndBy::You,
                Some(StoppedBy::AgentStopped) => RunEndBy::Agent(run.agent.clone()),
                Some(StoppedBy::AgentLeft) => RunEndBy::AgentLeft(run.agent.clone()),
                Some(StoppedBy::AgentLegacy) => RunEndBy::Stopped,
                Some(StoppedBy::Limit) => RunEndBy::Limit,
                Some(StoppedBy::Jnana) => RunEndBy::Jnana,
                Some(StoppedBy::Released) => RunEndBy::Released,
                Some(StoppedBy::Unknown) => RunEndBy::Stopped,
            };
            // One count everywhere (QA pass 3): "N steps" is every step
            // (a declined one too); a stopped run says "N steps ran".
            let steps = if matches!(by, RunEndBy::Completed | RunEndBy::Error | RunEndBy::User(_)) { run.steps.len() } else { run.counts().ran() as usize };
            let mut line = crate::agent_status::run_end_line(&run.id.to_string(), &by, e.at, steps);
            // N9: a completed run says what didn't end done.
            if matches!(by, RunEndBy::Completed)
                && let Some(words) = run_tally_words(run)
            {
                line.push_str(&format!(" ({words})"));
            }
            // QA pass 5 (A09): after a late answer, when its step ran.
            line.push_str(&last_ran_words(run).unwrap_or_default());
            (e.at, line)
        }),
        ended_warns: run.ended.as_ref().is_some_and(|e| e.stopped_by.is_none()) && run_had_trouble(run),
    };
    Some((facts, run.band()))
}

/// The run the status shows on `connection` and the newest of its steps on
/// the Agent page (the header's "Code run c14: …" link opens it there).
pub fn run_page_step(connection: Uuid, cx: &App) -> Option<(CodeRunId, Option<u32>)> {
    let runs = CodeRuns::try_global(cx)?;
    let r = runs.read(cx);
    let run = r.latest_on(connection)?;
    Some((run.id, run.steps.iter().rev().find_map(|s| s.page_step_on(connection))))
}

/// A run's head in Agent activity (17c): its id, reason, tone, whether it
/// ended, its meta line, its outcome and what the agent was told.
pub struct RunHeadFacts {
    pub id: CodeRunId,
    pub reason: String,
    pub tone: jnana_ui::Tone,
    pub ended: bool,
    pub meta: String,
    pub outcome: Option<String>,
    pub agent: String,
    pub told: Option<Value>,
    /// Phase 20's quiet head: when it began, how many steps ("2 steps"),
    /// its state word, and what else to say ("2 not run", "you stopped it").
    pub started: DateTime<Local>,
    pub steps: String,
    pub state: crate::agent_log::State,
    pub also: Option<String>,
}

/// A run head's meta and outcome, on the one count (QA pass 3): "Code run
/// c19 · 7 steps · 17 s" (every step); a stopped run "Code run c19 · 2
/// steps ran · 17 s", its outcome "Stopped by you · 2 done, the rest not
/// run" (the approved copy).
pub(crate) fn run_head_words(run: &Run) -> (String, Option<String>) {
    let c = run.counts();
    let stopped = run.ended.as_ref().is_some_and(|e| e.stopped_by.is_some());
    let n = if stopped { c.ran() as usize } else { run.steps.len() };
    let steps = match (stopped, n) {
        (false, 1) => "1 step".to_string(),
        (false, n) => format!("{n} steps"),
        (true, 1) => "1 step ran".to_string(),
        (true, n) => format!("{n} steps ran"),
    };
    let meta = format!("Code run {} · {steps} · {}", run.id, run::short_duration(run.elapsed()));
    let outcome = run.ended.as_ref().map(|e| match stopped {
        true => format!("{} · {} done, the rest not run", e.outcome, c.done),
        // N9 (Phase 18 QA): never a plain "Completed · 1 done" when steps
        // failed: every count that isn't zero, as the agent was told.
        // AGL9: the outcome already says how many failed.
        false if failures(run).is_some() => {
            let f = failures(run).expect("checked");
            format!("{}{}", f.outcome_words(), last_ran_words(run).unwrap_or_default())
        }
        false => match run_tally_words(run) {
            Some(words) => format!("{} · {words}{}", e.outcome, last_ran_words(run).unwrap_or_default()),
            None => e.outcome.clone(),
        },
    });
    (meta, outcome)
}

/// "1 done, 2 failed": the run's counts that aren't zero, when some step
/// did not end done or one was answered after the run ended (a late
/// Allow: "1 waiting" becomes "1 done", QA pass 4, A09); `None` otherwise.
fn run_tally_words(run: &Run) -> Option<String> {
    let c = run.counts();
    match run.answered_late && c.done > 0 {
        true => Some(count_words(&c)),
        false => tally_words(&c),
    }
}

/// ", last ran 17:12": when a step was answered after the run ended, the
/// time it ran, so the run's (true) end time doesn't read as wrong next to
/// a later step (QA pass 5, A09). `None` in every other case.
pub(crate) fn last_ran_words(run: &Run) -> Option<String> {
    last_ran(run).map(|last| format!(", last ran {}", crate::agent_status::clock(last)))
}

/// When the run's last step ran, if a step was answered after the run
/// ended and so ran later than its end; `None` otherwise.
fn last_ran(run: &Run) -> Option<DateTime<Local>> {
    let ended = run.ended.as_ref()?.at;
    let last = run.steps.iter().filter_map(|s| s.ended).max()?;
    (run.answered_late && last > ended).then_some(last)
}

/// "1 done, 2 failed": the counts that aren't zero, when some step did not
/// end done; `None` when every step did.
fn tally_words(c: &run::Tally) -> Option<String> {
    if c.refused + c.declined + c.failed + c.waiting + c.not_run == 0 {
        return None;
    }
    Some(count_words(c))
}

fn count_words(c: &run::Tally) -> String {
    let parts: Vec<String> = [(c.done, "done"), (c.failed, "failed"), (c.refused, "refused"), (c.declined, "declined"), (c.waiting, "waiting"), (c.not_run, "not run")]
        .into_iter()
        .filter(|(n, word)| *n > 0 || *word == "done")
        .map(|(n, word)| format!("{n} {word}"))
        .collect();
    parts.join(", ")
}

/// A finished run with a step that didn't end done (failed, refused,
/// declined, stopped or still waiting) is never Success: "Completed · 0
/// done, 1 not run" is no success (Phase 18 QA, bug 5).
fn run_had_trouble(run: &Run) -> bool {
    let c = run.counts();
    c.failed + c.refused + c.declined + c.waiting + c.not_run > 0
}

/// The run's own number of the Agent page's step `page_step` on
/// `connection` ("step 1" of its run), when a run made it.
pub fn run_step_number(connection: Uuid, page_step: u32, cx: &App) -> Option<u32> {
    let runs = CodeRuns::try_global(cx)?;
    let r = runs.read(cx);
    r.runs.iter().filter(|run| run.connections.contains(&connection)).find_map(|run| run.steps.iter().find(|s| s.is_page_step(connection, page_step)).map(|s| s.n))
}

/// The run that made the Agent page's step `page_step` on `connection`,
/// with its head's facts.
pub fn run_of_step(connection: Uuid, page_step: u32, cx: &App) -> Option<RunHeadFacts> {
    let runs = CodeRuns::try_global(cx)?;
    let r = runs.read(cx);
    let run = r.runs.iter().find(|run| run.connections.contains(&connection) && run.steps.iter().any(|s| s.is_page_step(connection, page_step)))?;
    Some(head_facts(run))
}

/// Step `n` of run `label` ("c132") is the Agent page's step `page`, known
/// when its entry begins (QA P20-8: a running step sat outside its run
/// until it ended). Kept if already set (its end sets it again).
pub fn link_page_step(label: &str, n: u32, connection: Uuid, page: u32, cx: &mut App) {
    let Some(runs) = CodeRuns::try_global(cx) else { return };
    runs.update(cx, |r, cx| {
        let Some(run) = r.runs.iter_mut().find(|run| run.id.to_string() == label) else { return };
        let Some(step) = run.steps.iter_mut().find(|s| s.n == n).filter(|s| s.page_step.is_none()) else { return };
        step.page_step = Some(page);
        step.page_conn = Some(connection);
        let id = run.id;
        cx.emit(run::RunsEvent::Step(id));
        cx.notify();
    });
}

/// Run `label` ("c112") with its head's facts: the run whose step waits on
/// a card (its step has no page step until answered, QA P20-4).
pub fn run_by_label(label: &str, cx: &App) -> Option<RunHeadFacts> {
    let runs = CodeRuns::try_global(cx)?;
    let r = runs.read(cx);
    r.runs.iter().find(|run| run.id.to_string() == label).map(head_facts)
}

/// For the headless tests (phase 20 run heads): run `id` of `agent` on
/// `connection`, its steps the Agent page's steps `page_steps` in order,
/// live (`ended`: `None`), or ended: "completed", "deny" (its last step
/// declined) or "stopped" (by you).
#[doc(hidden)]
pub fn add_run_for_test(id: u64, connection: Uuid, agent: &str, reason: &str, page_steps: &[u32], ended: Option<&str>, cx: &mut App) {
    let mut run = run::test_run(id);
    run.agent = agent.into();
    run.reason = reason.into();
    run.connections = vec![connection];
    run.steps = page_steps
        .iter()
        .enumerate()
        .map(|(i, page)| {
            let mut s = run::test_step(i as u32 + 1, "run", Some(StepEnd::Done));
            s.page_step = Some(*page);
            s.page_conn = Some(connection);
            s
        })
        .collect();
    let at = run.started;
    run.ended = match ended {
        None => None,
        Some("deny") => {
            if let Some(last) = run.steps.last_mut() {
                last.end = Some(StepEnd::Declined);
            }
            Some(Ended { at, answer: json!({ "status": "error", "error": { "code": "declined" } }), stopped_by: None, outcome: "Ended".into() })
        }
        Some("stopped") => Some(Ended { at, answer: json!({ "status": "stopped" }), stopped_by: Some(StoppedBy::User), outcome: "Stopped by you".into() }),
        Some(_) => Some(Ended { at, answer: json!({ "status": "completed" }), stopped_by: None, outcome: "Completed".into() }),
    };
    CodeRuns::global(cx).update(cx, |r, cx| {
        r.runs.push(run);
        cx.notify();
    });
}

/// For the headless tests (QA P20-8): live run `id` begins step `n` (a
/// `run`), still running: no end and, as in the app until its entry is
/// claimed, no page step.
#[doc(hidden)]
pub fn begin_step_for_test(id: u64, n: u32, cx: &mut App) {
    CodeRuns::global(cx).update(cx, |r, cx| {
        if let Some(run) = r.runs.iter_mut().find(|run| run.id.0 == id) {
            run.steps.push(run::test_step(n, "run", None));
        }
        cx.notify();
    });
}

fn head_facts(run: &Run) -> RunHeadFacts {
    use jnana_ui::Tone;
    let tone = match &run.ended {
        None if run.waiting() => Tone::Warning,
        None => Tone::Agent,
        // Its statements still run: live, not an outcome yet.
        Some(_) if !run.still_running.is_empty() => Tone::Agent,
        Some(e) => match (e.stopped_by, e.answer.get("status").and_then(Value::as_str)) {
            (Some(StoppedBy::Limit), _) => Tone::Warning,
            (Some(_), _) => Tone::Muted,
            // The user's own Cancel or Esc ended it: theirs, not a failure.
            (None, Some("error")) if user_ended(run, e.answer.pointer("/error/code").and_then(Value::as_str).unwrap_or_default()).is_some() => Tone::Muted,
            (None, Some("error")) => Tone::Danger,
            // AGL9: a step failed: Danger, never "Completed".
            _ if failures(run).is_some() => Tone::Danger,
            _ if run_had_trouble(run) => Tone::Warning,
            // The user's own cancel: theirs, muted, never a failure.
            _ if cancels_words(run).is_some() => Tone::Muted,
            _ => Tone::Success,
        },
    };
    let (meta, outcome) = run_head_words(run);
    let (state, also) = run_head_state(run);
    let steps = match run.steps.len() {
        1 => "1 step".to_string(),
        n => format!("{n} steps"),
    };
    RunHeadFacts {
        id: run.id,
        reason: run.reason.clone(),
        tone,
        ended: !run.is_live(),
        meta,
        outcome,
        agent: run.agent.clone(),
        told: run.ended.as_ref().map(|e| e.answer.clone()),
        started: run.started,
        steps,
        state,
        also,
    }
}

/// Phase 20: a run head's state word and what follows it, in the
/// terminal strip's words: running (its time so far), waiting for you,
/// completed (with what didn't end done: "2 not run"), failed, or stopped
/// (by whom: "you stopped it").
fn run_head_state(run: &Run) -> (crate::agent_log::State, Option<String>) {
    use crate::agent_log::State;
    let Some(e) = &run.ended else {
        return if run.waiting() { (State::Waiting, None) } else { (State::Running(jnana_terminal::prompt::clock(run.elapsed())), None) };
    };
    // QA run 24: the code returned, but statements it started still run:
    // never "Completed" while there is something to watch.
    if let Some(w) = run.still_running_words() {
        return (State::Running(jnana_terminal::prompt::clock(run.elapsed())), Some(format!("code finished · {w}")));
    }
    let tally = run_tally_words(run).map(|w| {
        // "0 done, 2 not run" says only what didn't end done.
        w.split(", ").filter(|p| !p.ends_with(" done")).collect::<Vec<_>>().join(", ")
    });
    let tally = tally.filter(|t| !t.is_empty());
    match e.stopped_by {
        Some(StoppedBy::User) => (State::Stopped, Some("you stopped it".into())),
        Some(StoppedBy::AgentLeft) => (State::Stopped, Some(format!("{} left", run.agent))),
        Some(StoppedBy::AgentStopped) => (State::Stopped, Some(format!("{} stopped it", run.agent))),
        Some(StoppedBy::AgentLegacy | StoppedBy::Unknown) => (State::Stopped, None),
        Some(StoppedBy::Released) => (State::Stopped, Some("you released the connection".into())),
        Some(StoppedBy::Jnana) => (State::Stopped, Some("Jnana quit".into())),
        Some(StoppedBy::Limit) => (State::Stopped, Some("a limit stopped it".into())),
        // QA P20-3: a run that ended on the user's answer to a step wasn't
        // stopped: it ended there ("Ended · you chose Deny on step 1").
        None if e.answer.get("status").and_then(Value::as_str) == Some("error") => match user_ended(run, e.answer.pointer("/error/code").and_then(Value::as_str).unwrap_or_default()) {
            Some(_) => {
                let last = run.steps.last();
                let words = match last.and_then(|s| s.end.map(|end| (s.n, end))) {
                    Some((n, StepEnd::Declined)) => format!("you chose Deny on step {n}"),
                    Some((n, _)) => format!("you cancelled step {n}"),
                    None => "on your answer".to_string(),
                };
                (State::Ended, Some(words))
            }
            None => (State::Failed, tally),
        },
        // AGL9: Activity's run group says what the panel says: "1 of 2
        // steps failed", failed when every step did; never "Completed".
        None => match failures(run) {
            Some(f) if f.all() => (State::Failed, Some(f.count_words())),
            Some(f) => (State::CompletedWithErrors, Some(f.count_words())),
            // "Completed · you stopped 1 step": the user's cancel.
            None => match cancels_words(run) {
                Some((_, words)) => (State::Completed, Some(tally.map_or(words.clone(), |t| format!("{words}, {t}")))),
                None => (State::Completed, tally),
            },
        },
    }
}

/// The run's facts for the results' Activity (17e): at its start, after
/// each step and at its end.
pub(super) fn push_summary(id: CodeRunId, cx: &mut App) {
    use jnana_activity::runs::{ActivityRuns, RunSummary, StepCounts};
    let Some(runs) = CodeRuns::try_global(cx) else { return };
    let summary = {
        let r = runs.read(cx);
        let Some(run) = r.get(id) else { return };
        let c = run.counts();
        let waited: Duration = run
            .waits
            .iter()
            .map(|(a, b)| (b.unwrap_or_else(Local::now) - *a).to_std().unwrap_or_default())
            .sum();
        let not_run: Vec<String> = run
            .ended
            .as_ref()
            .and_then(|e| e.answer.get("not_run").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        let outcome = run.ended.as_ref().map(|e| match (&e.stopped_by, e.answer.get("status").and_then(Value::as_str)) {
            (Some(by), _) => RunOutcome::Stopped { by: *by, detail: e.answer.get("message").and_then(Value::as_str).map(str::to_string).filter(|_| *by == StoppedBy::Limit) },
            (None, Some("error")) => RunOutcome::Error { message: e.answer.pointer("/error/message").and_then(Value::as_str).map(str::to_string) },
            _ => RunOutcome::Completed,
        });
        RunSummary {
            agent: run.agent.clone(),
            reason: run.reason.clone(),
            start: Some(run.started),
            end: run.ended.as_ref().map(|e| e.at),
            outcome,
            waiting: run.waiting(),
            waited,
            // Steps that didn't happen (cancelled, still waiting) are not
            // run here; Activity has no waiting count of its own.
            counts: Some(StepCounts {
                done: c.done,
                refused: c.refused,
                declined: c.declined,
                failed: c.failed,
                // One count everywhere (QA pass 3): every step the run
                // started; a step the end cut short is already not_run.
                started: run.steps.len() as u32,
                waiting: c.waiting,
                not_run: c.not_run,
                // The user's own cancels: "Completed · you stopped 1 step".
                cancelled: c.cancelled,
            }),
            not_run,
            told: run.ended.as_ref().map(|e| e.answer.clone()),
            // QA pass 5 (A09): after a late answer, when its step ran.
            last_ran: last_ran(run),
            // QA run 24: the code returned while statements it started
            // still run; the head says so over the stored outcome, never
            // "Completed", until they end.
            still_running: run.still_running_words(),
            // A field added later starts empty rather than breaking this.
            ..Default::default()
        }
    };
    ActivityRuns::set(cx, id, summary);
}

/// The user answered what a run's step left waiting (the Agent page's step
/// `page` on `connection`): the step ends as answered and the run's counts
/// follow, live or ended (QA pass 2: c11 to c13 still said "1 waiting"
/// after Don't run). What the agent was told stays as it was told.
pub(crate) fn step_answered(connection: Uuid, page: u32, end: StepEnd, cx: &mut App) {
    let Some(runs) = CodeRuns::try_global(cx) else { return };
    let changed = runs.update(cx, |r, cx| {
        let ids = mark_answered(r, connection, page, end);
        for id in &ids {
            cx.emit(RunsEvent::Step(*id));
        }
        if !ids.is_empty() {
            cx.notify();
        }
        ids
    });
    for id in changed {
        push_summary(id, cx);
    }
}

/// Request `request` got its answer (the user chose on its card or
/// question): a run step that paused on it and ended `waiting` ends as
/// the answer says, and its run recounts (QA pass 3: c-runs kept "1
/// waiting" after Don't run, Allow, Cancel or Esc).
pub(crate) fn request_answered(request: &str, answer: &Result<Value, AgentError>, cx: &mut App) {
    let Some(runs) = CodeRuns::try_global(cx) else { return };
    let (end, error, page) = host::request_end(answer);
    let changed = runs.update(cx, |r, cx| {
        let ids = mark_request_answered(r, request, end, error, page);
        for id in &ids {
            cx.emit(RunsEvent::Step(*id));
        }
        if !ids.is_empty() {
            cx.notify();
        }
        ids
    });
    for id in changed {
        push_summary(id, cx);
    }
}

/// A step answered after its run ended ends now: the time it ran (a late
/// Allow) or was declined, for "last ran 17:12" (QA pass 5, A09).
fn stamp_late(s: &mut Step, late: bool) {
    if late {
        s.ended = Some(Local::now());
    }
}

fn mark_request_answered(r: &mut CodeRuns, request: &str, end: StepEnd, error: Option<Value>, page: Option<u32>) -> Vec<CodeRunId> {
    if end == StepEnd::Waiting {
        return Vec::new();
    }
    let mut ids = Vec::new();
    for run in r.runs.iter_mut() {
        let paused_on = |s: &Step| s.end == Some(StepEnd::Waiting) && s.error.as_ref().and_then(|e| e.get("request")).and_then(Value::as_str) == Some(request);
        let late = run.ended.is_some();
        if let Some(s) = run.steps.iter_mut().find(|s| paused_on(s)) {
            s.end = Some(end);
            stamp_late(s, late);
            s.error = error.clone();
            if s.page_step.is_none() {
                s.page_step = page;
            }
            run.answered_late |= run.ended.is_some();
            ids.push(run.id);
        }
    }
    ids
}

fn mark_answered(r: &mut CodeRuns, connection: Uuid, page: u32, end: StepEnd) -> Vec<CodeRunId> {
    let mut ids = Vec::new();
    for run in r.runs.iter_mut().filter(|run| run.connections.contains(&connection)) {
        let late = run.ended.is_some();
        if let Some(s) = run.steps.iter_mut().find(|s| s.is_page_step(connection, page) && s.end == Some(StepEnd::Waiting)) {
            s.end = Some(end);
            stamp_late(s, late);
            run.answered_late |= run.ended.is_some();
            ids.push(run.id);
        }
    }
    ids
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

    /// Live QA (12 Dec): saved code saving itself while run through
    /// codemode.run replaced itself with the caller's code.
    #[test]
    fn a_run_never_saves_over_saved_code_it_ran() {
        let ran = vec![("Table count".to_string(), "abc".to_string())];
        let e = host::save_over_running("Table count", &ran).expect("refused");
        assert_eq!(e.code, super::super::errors::Code::BadArgs);
        assert!(e.message.contains("would replace it"), "{}", e.message);
        assert!(host::save_over_running("Other name", &ran).is_none());
        assert!(host::save_over_running("Table count", &[]).is_none());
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
        assert!(wait.pointer("/inputSchema/properties/wait_s").is_some());
    }
}
