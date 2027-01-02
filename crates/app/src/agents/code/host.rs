//! The bridge from the sandbox's `jnana.*` calls to the tool dispatcher
//! (17a). The sandbox runs on its own thread; each call it makes is sent
//! here, to the UI thread, and run by [`super::super::tools::run`] with the
//! agent's session, the run's reason and the run and step ids, so every
//! gate, block and Activity row is the one a direct call makes.

use std::time::Duration;

use chrono::Local;
use futures::FutureExt as _;
use futures::StreamExt as _;
use futures::channel::{mpsc, oneshot};
use futures::future::LocalBoxFuture;
use gpui_kit::AsyncApp;
use jnana_codemode::{Host, HostError};
use jnana_db::agents::code_runs::{CodeSha, CodeStepRef, Saved};
use jnana_db::CodeRunId;
use serde_json::{Value, json};

use super::super::errors::{AgentError, Code};
use super::super::{ClientId, Hub, Target};
use super::run::{CodeRuns, Step, StepEnd};

/// One call from the sandbox.
pub(super) struct HostCall {
    step: u32,
    tool: String,
    args: Value,
    saved: Option<String>,
    reply: oneshot::Sender<Result<Value, HostError>>,
}

/// The sandbox's end: sends each call to the UI thread and waits for its
/// answer there.
pub(super) struct BridgeHost {
    pub(super) tx: mpsc::UnboundedSender<HostCall>,
}

impl Host for BridgeHost {
    fn call(&self, step: u32, tool: &str, args: Value) -> LocalBoxFuture<'_, Result<Value, HostError>> {
        self.call_in(step, tool, args, None)
    }

    fn call_in(&self, step: u32, tool: &str, args: Value, saved: Option<&str>) -> LocalBoxFuture<'_, Result<Value, HostError>> {
        let (reply, answer) = oneshot::channel();
        let sent = self.tx.unbounded_send(HostCall { step, tool: tool.to_string(), args, saved: saved.map(str::to_string), reply });
        async move {
            if sent.is_err() {
                return Err(HostError::new("jnana_gone", "Jnana stopped this run's calls"));
            }
            answer.await.unwrap_or_else(|_| Err(HostError::new("jnana_gone", "Jnana stopped this run's calls")))
        }
        .boxed_local()
    }
}

/// Tools whose call waits for the user (a Run it card, a handed-over
/// statement, a Commit, a table tab's card): in code they wait as long as the
/// run lives.
const WAITING_TOOLS: [&str; 10] = ["run", "run_file", "ask_to_run", "wait_transaction", "delete_file", "table_edit", "table_commit", "table_rollback", "explain", "export"];

/// Refusals counted as `refused` (the connection's safety said no).
const REFUSED: [Code; 8] =
    [Code::ReadOnly, Code::NoAccess, Code::ConnectionBusy, Code::UserPromptOpen, Code::TransactionOpen, Code::NeedsUser, Code::NotYours, Code::Busy];

/// Runs run `id`'s calls, one at a time as the sandbox makes them, until
/// the sandbox ends (its sender drops).
pub(super) async fn pump(client: ClientId, id: CodeRunId, mut rx: mpsc::UnboundedReceiver<HostCall>, t: Target, cx: &mut AsyncApp) {
    while let Some(call) = rx.next().await {
        let HostCall { step, tool, args, saved, reply } = call;
        let live = cx.update(|cx| CodeRuns::try_global(cx).is_some_and(|r| r.read(cx).get(id).is_some_and(|r| r.is_live() && r.stopping.is_none())));
        if !live {
            let _ = reply.send(Err(HostError::new("stopped", "The code run is ending; this call did not run")));
            continue;
        }
        let answer = one_step(client, id, step, &tool, args, saved, &t, cx).await;
        let _ = reply.send(answer);
    }
}

/// A step's reason as its rows show it: the run's, then the step's own,
/// said once (Run 5: the same words joined by " · " read twice). When
/// one holds the other, the longer alone.
fn joined_reason(run: &str, step: Option<&str>) -> String {
    let (run, step) = (run.trim(), step.map(str::trim).unwrap_or_default());
    if step.is_empty() || run.contains(step) {
        run.to_string()
    } else if run.is_empty() || step.contains(run) {
        step.to_string()
    } else {
        format!("{run} · {step}")
    }
}

#[cfg(test)]
mod did_nothing_tests {
    use super::did_nothing;
    use serde_json::json;

    #[test]
    fn a_call_that_did_nothing_is_thrown_and_one_under_way_is_not() {
        for status in ["needs_user", "not_connected", "reconnecting", "no_answer", "not_run", "incomplete"] {
            assert_eq!(did_nothing(&json!({ "status": status })).map(|(code, _)| code), Some(status));
        }
        for answer in [
            json!({ "status": "running" }),
            json!({ "status": "reviewing" }),
            json!({ "status": "needs_user", "request": "r1", "pending": true }),
            json!({ "status": "incomplete", "blocks": [{ "status": "ok" }] }),
            json!({ "rows": [] }),
        ] {
            assert!(did_nothing(&answer).is_none(), "{answer}");
        }
    }
}

#[cfg(test)]
mod reason_tests {
    use super::joined_reason;

    #[test]
    fn a_reason_is_said_once() {
        assert_eq!(joined_reason("Check the late orders", None), "Check the late orders");
        assert_eq!(joined_reason("Check the late orders", Some("Check the late orders")), "Check the late orders");
        assert_eq!(joined_reason("Check the late orders", Some("late orders")), "Check the late orders");
        assert_eq!(joined_reason("Check", Some("Check the late orders")), "Check the late orders");
        assert_eq!(joined_reason("", Some("Count them")), "Count them");
        assert_eq!(joined_reason("Check the late orders", Some("Count them")), "Check the late orders · Count them");
    }
}

async fn one_step(client: ClientId, id: CodeRunId, n: u32, tool: &str, mut args: Value, saved: Option<String>, t: &Target, cx: &mut AsyncApp) -> Result<Value, HostError> {
    if !args.is_object() {
        args = json!({});
    }
    super::super::unknown_args::refuse_own_keys(&args).map_err(host_error)?;
    let step_reason = super::super::tools::str_arg(&args, "reason").map(str::to_string);
    // The run's reason carries every step; a step's own reason follows it.
    let (run_reason, sha) = cx.update(|cx| {
        CodeRuns::try_global(cx)
            .and_then(|r| r.read(cx).get(id).map(|r| (r.reason.clone(), saved_sha(r, saved.as_deref()))))
            .unwrap_or_default()
    });
    args["reason"] = json!(joined_reason(&run_reason, step_reason.as_deref()));
    // Run 9: the wait the code gave goes to the hold as it was given.
    let given = super::super::hold::given_wait_ms(&args);
    if let Some(ms) = given {
        args[super::super::hold::CODE_WAIT] = json!(ms);
    }
    // A step waits for the user as long as its run lives: only a wait the
    // code gave ends it earlier (a Stop, the agent leaving or a run's limit
    // end the run, and its cards with it). The waits themselves don't count
    // against the whole-run limit.
    let life = super::super::hold::RUN_LIFE.as_millis() as u64;
    if WAITING_TOOLS.contains(&tool) && args.get("wait_ms").is_none() {
        args["wait_ms"] = json!(given.unwrap_or(life));
    }
    if args.get("approval_wait_ms").is_none() {
        args["approval_wait_ms"] = json!(given.unwrap_or(life));
    }
    // Its run and step go with the call: a statement its card lets run
    // after the run ended still carries them (QA pass 3, 64).
    args["_code_step"] = json!({ "run": id.to_string(), "n": n });
    cx.update(|cx| super::super::tab_return::mark_step(&id.to_string(), &mut args, cx));
    // The step begins: in the run, and tagged in the session's tabs.
    cx.update(|cx| {
        let step = Step {
            n,
            tool: tool.to_string(),
            reason: step_reason.clone(),
            started: Local::now(),
            ended: None,
            end: None,
            error: None,
            block: None,
            page_step: None,
            page_conn: None,
            log_mark: crate::agent_steps::AgentSteps::try_global(cx).map_or(0, |s| s.read(cx).mark()),
            waits_for: None,
            sql: args.get("sql").and_then(Value::as_str).map(str::to_string),
            name: ["name", "path", "file"].iter().find_map(|k| args.get(*k).and_then(Value::as_str)).map(str::to_string),
            request: None,
            asks_user: None,
            held: None,
        };
        let runs = CodeRuns::global(cx);
        runs.update(cx, |r, cx| {
            if let Some(run) = r.get_mut(id) {
                run.steps.push(step);
            }
            cx.emit(super::run::RunsEvent::Step(id));
            cx.notify();
        });
        tag_tabs(client, id, n, tool, sha.clone(), saved.clone(), cx);
    });
    let result = match tool {
        "codemode.save" | "codemode.list" | "codemode.get" | "codemode.remove" | "codemode.run" => cx.update(|cx| {
            let result = saved_code(client, id, tool, &args, cx);
            // A step like any other (decision 4): its entry on the Agent
            // page with what it was told (no terminal block: no SQL sent).
            let step = record_saved_step(client, jnana_terminal::CodeRunStep::new(id.to_string(), n), tool, &args, &result, cx);
            result.map(|mut v| {
                if let (Some(step), Some(o)) = (step, v.as_object_mut()) {
                    o.insert("step".into(), json!(step));
                }
                v
            })
        }),
        _ => run_until_answered(client, id, n, tool, &args, t, cx).await,
    };
    // A step stays small: it hears only what happened in its own tab while
    // the run went on (the run's answer says it all).
    let mut result = result;
    cx.update(|cx| {
        let Some(since) = CodeRuns::global(cx).read(cx).get(id).map(|r| r.started) else { return };
        let Some(news) = super::super::session_state::news::for_step(client, &args, &result, since, t, cx) else { return };
        match &mut result {
            Ok(Value::Object(o)) => {
                o.insert("since_last_call".into(), news);
            }
            Ok(_) => {}
            Err(e) => {
                let mut extra = e.extra.take().unwrap_or_else(|| json!({}));
                extra["since_last_call"] = news;
                e.extra = Some(extra);
            }
        }
    });
    // The step ends.
    // A step of which nothing happened never counts as done (QA: a
    // delete_file whose card the stop took back, `no_answer`, was "done").
    let stopping = cx.update(|cx| CodeRuns::global(cx).read(cx).get(id).is_some_and(|r| r.stopping.is_some()));
    let (end, error, block) = match &result {
        Ok(v) => {
            let end = step_end_of(&own_blocks(tool, v), stopping);
            // QA pass 2: a card the Stop took back says so, never
            // "no_answer" (the user didn't fail to answer: they stopped it).
            let error = match end {
                StepEnd::Done => None,
                StepEnd::Cancelled if stopping => Some(json!({ "status": "cancelled", "message": "The code run was stopped before this step finished; nothing of it happened unless its block says so." })),
                // Live retest: a refused statement's step carried the whole
                // answer as its error; it says the refusal, as a failure does.
                StepEnd::Failed | StepEnd::Refused => Some(failure_of(&own_blocks(tool, v))),
                _ => Some(v.clone()),
            };
            (end, error, v.get("block").and_then(Value::as_u64))
        }
        Err(e) => {
            let end = if stopping && !REFUSED.contains(&e.code) {
                StepEnd::Cancelled
            } else if e.code == Code::Declined {
                StepEnd::Declined
            } else if REFUSED.contains(&e.code) {
                StepEnd::Refused
            } else {
                StepEnd::Failed
            };
            (end, Some(e.to_json()), e.extra.as_ref().and_then(|x| x.get("block")).and_then(Value::as_u64))
        }
    };
    let page_step = match &result {
        Ok(v) => v.get("step").and_then(Value::as_u64),
        Err(e) => e.extra.as_ref().and_then(|x| x.get("step")).and_then(Value::as_u64),
    }
    .map(|s| s as u32);
    cx.update(|cx| {
        // QA Run 12 item 4: which connection's page that step is on (each
        // page numbers its own steps): the entry it made since it began.
        let mark = CodeRuns::global(cx).read(cx).get(id).and_then(|run| run.steps.iter().find(|s| s.n == n)).map(|s| s.log_mark);
        let page_conn = page_step.zip(mark).and_then(|(page, mark)| page_conn_of(page, mark, cx));
        let runs = CodeRuns::global(cx);
        runs.update(cx, |r, cx| {
            if let Some(run) = r.get_mut(id)
                && let Some(s) = run.steps.iter_mut().find(|s| s.n == n)
            {
                s.ended = Some(Local::now());
                s.end = Some(end);
                s.error = error;
                s.block = block;
                // A page step linked when its entry began (with its
                // connection) stays.
                if s.page_conn.is_none() {
                    s.page_step = page_step;
                    s.page_conn = page_conn;
                }
                s.waits_for = None;
            }
            cx.emit(super::run::RunsEvent::Step(id));
            cx.notify();
        });
        // QA pass 3: a step the Stop took back reads "Not run" on the Agent
        // page too (a delete card it closed said "No answer"), as the agent
        // is told.
        if let (StepEnd::Cancelled, true, Some(page)) = (end, stopping, page_step) {
            mark_not_run(id, page, cx);
        }
        untag_files(id, cx);
        // A terminal it opened in this step joins the run.
        tag_tabs_quietly(client, id, cx);
    });
    // Live QA (12 Dec): a Don't run came back to the code as a plain value
    // with no blocks (the code then failed on it); a refused or declined
    // step throws, as PHASE17 says, with the whole answer as its data.
    if let Ok(v) = &result
        && let Some((code, message)) = thrown_for(end, tool, &own_blocks(tool, v))
    {
        return Err(HostError::new(code, message).data(v.clone()));
    }
    // So does a call that did nothing: its answer has no rows for the code
    // to read, and reading on would be a TypeError.
    if let Ok(v) = &result
        && let Some((code, message)) = did_nothing(v)
    {
        let mut e = HostError::new(code, message).data(v.clone());
        if code == "needs_user" {
            e = e.hint("call again once the user has answered in Jnana");
        }
        return Err(e);
    }
    result.map_err(host_error)
}

/// The code and message of an answer saying nothing of the call happened:
/// the user is deciding (`needs_user` with nothing to collect), no
/// connection (`not_connected`, `reconnecting`), no answer, not run, or SQL
/// with no terminator. `None` for results, for what is under way (`running`,
/// `pending`, `reviewing`, `waiting_for_connection`: the code checks
/// `status`), for the user's own cancel, and when any statement ran.
pub(crate) fn did_nothing(v: &Value) -> Option<(&'static str, String)> {
    let status = v.get("status").and_then(Value::as_str).unwrap_or_default();
    let code = match status {
        "needs_user" if held_unrun(v) || (v.get("request").is_none() && v.get("pending") != Some(&json!(true))) => "needs_user",
        "not_connected" => "not_connected",
        "reconnecting" => "reconnecting",
        "no_answer" => "no_answer",
        "not_run" => "not_run",
        "incomplete" => "incomplete",
        _ => return None,
    };
    let ran = |b: &Value| matches!(b.get("status").and_then(Value::as_str), Some("ok" | "done" | "running"));
    let blocks = v.get("blocks").and_then(Value::as_array).into_iter().flatten().chain(v.get("statements").and_then(Value::as_array).into_iter().flatten());
    if blocks.into_iter().any(ran) {
        return None;
    }
    let message = v.get("message").and_then(Value::as_str).unwrap_or("Nothing of this call happened.");
    Some((code, message.to_string()))
}

/// The JnanaError a step that answered (rather than erred) throws: `declined`
/// for the user's no, `refused` for a statement Jnana would not send; None
/// for any other end.
pub(crate) fn thrown_for(end: StepEnd, tool: &str, v: &Value) -> Option<(&'static str, String)> {
    let message = |fallback: &str| {
        let e = failure_of(v);
        e.get("message").and_then(Value::as_str).or_else(|| v.get("message").and_then(Value::as_str)).unwrap_or(fallback).to_string()
    };
    // Live QA (12 Dec): a Don't delete was told "Don't run; nothing was
    // written". The no is said as the card asked it.
    let no = match tool {
        "delete_file" => match v.get("path").and_then(Value::as_str) {
            Some(path) => format!("The user chose Don't delete; {path} was kept."),
            None => "The user chose Don't delete; the file was kept.".to_string(),
        },
        _ => "The user chose Deny; nothing was written.".to_string(),
    };
    match end {
        StepEnd::Declined => Some(("declined", message(&no))),
        StepEnd::Refused => Some(("refused", message("Jnana refused this step; nothing of it ran."))),
        _ => None,
    }
}

/// Calls `tool` for step `n`; while its answer says a dialog waits for the
/// user (allowing the client), the step waits there inside the
/// run, as at a Run it card (PHASE17, paused runs), and asks again until the
/// user answers, the run is stopped or the agent leaves. Live QA, Phase 17:
/// open_terminal's agent-mode dialog came back to the code as a plain
/// value, the code went on without a terminal and the run ended in error.
async fn run_until_answered(client: ClientId, id: CodeRunId, n: u32, tool: &str, args: &Value, t: &Target, cx: &mut AsyncApp) -> Result<Value, AgentError> {
    loop {
        let result = super::super::tools::run(client, tool, args, t, cx).await;
        let Ok(v) = &result else { return result };
        if !needs_dialog(v) {
            set_asks_user(id, n, None, cx);
            return result;
        }
        let ending = cx.update(|cx| CodeRuns::try_global(cx).is_none_or(|r| r.read(cx).get(id).is_none_or(|r| !r.is_live() || r.stopping.is_some())));
        if ending {
            set_asks_user(id, n, None, cx);
            return result;
        }
        set_asks_user(id, n, v.get("message").and_then(Value::as_str).map(str::to_string), cx);
        let retry = v.get("retry_after_ms").and_then(Value::as_u64).unwrap_or(1000).clamp(250, 3000);
        super::super::tools::sleep(cx, Duration::from_millis(retry)).await;
    }
}

/// Step `n` of run `id` waits for a dialog in front of the user (`Some`,
/// what it asks), or no longer does.
/// The connection whose Agent page has step `page` among the entries
/// pushed after `mark` (QA Run 12 item 4). `None` when no such entry.
fn page_conn_of(page: u32, mark: u64, cx: &gpui_kit::App) -> Option<uuid::Uuid> {
    let steps = crate::agent_steps::AgentSteps::try_global(cx)?;
    let s = steps.read(cx);
    s.since(mark).into_iter().find(|(c, ix)| s.entries(*c).get(*ix).is_some_and(|e| e.step == Some(page))).map(|(c, _)| c)
}

fn set_asks_user(id: CodeRunId, n: u32, asks: Option<String>, cx: &mut AsyncApp) {
    cx.update(|cx| {
        if let Some(runs) = CodeRuns::try_global(cx) {
            runs.update(cx, |r, _| {
                if let Some(s) = r.get_mut(id).and_then(|run| run.steps.iter_mut().find(|s| s.n == n)) {
                    s.asks_user = asks;
                }
            });
        }
    });
}

/// The hash a step points at: the saved code it was made in, else the run's.
fn saved_sha(run: &super::run::Run, saved: Option<&str>) -> String {
    saved.and_then(|name| run.saved.iter().rev().find(|(n, _)| n == name).map(|(_, sha)| sha.clone())).unwrap_or_else(|| run.sha.clone())
}

/// Whether `tool` works in a file or table tab, not in a terminal.
pub(super) fn works_in_tab(tool: &str) -> bool {
    use super::super::{file_tools, result_tools, table_tools};
    file_tools::TOOLS.contains(&tool) || table_tools::TOOLS.contains(&tool) || result_tools::TOOLS.contains(&tool)
}

/// Tags the session's terminals (every block and card of the step says
/// "code run c3, step 4", and its rows carry the step) and, for a step in
/// a file or table tab, the session's tabs (their strip reads "Code run c3,
/// step 4: …").
fn tag_tabs(client: ClientId, id: CodeRunId, n: u32, tool: &str, sha: String, saved: Option<String>, cx: &mut gpui_kit::App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    let (terminals, files) = {
        let h = hub.read(cx);
        (h.terminals(client), h.files(client))
    };
    let tag = jnana_terminal::CodeRunStep::new(id.to_string(), n);
    let step_ref = CodeSha::parse(&sha).map(|sha| CodeStepRef { run: id, step: n, sha, saved: saved.clone() });
    let mut connections = Vec::new();
    for tab in &terminals {
        tab.update(cx, |t, _| {
            t.set_code_run_step(Some(tag.clone()));
            t.set_code_step_ref(step_ref.clone());
        });
        connections.push(tab.read(cx).connection());
    }
    let in_tab = works_in_tab(tool);
    let chip = CodeRuns::try_global(cx).and_then(|r| r.read(cx).get(id).map(|r| r.chip()));
    if in_tab {
        // The rows its runs make there carry the step (17f) and the name (17h).
        let note = CodeRuns::try_global(cx).and_then(|r| {
            r.read(cx).get(id).map(|run| jnana_db::AgentNote {
                name: run.client_name.as_str().into(),
                reason: Some(run.reason.as_str().into()),
                agent_name: Some(run.agent.as_str().into()),
                code: step_ref.clone(),
                session: Hub::try_global(cx).and_then(|h| h.read(cx).session_token(run.client)).map(Into::into),
                may_write: false,
            })
        });
        // The strip counts the run's time from its start (query-owner).
        let started = CodeRuns::try_global(cx).and_then(|r| r.read(cx).get(id).map(|run| run.started_at));
        for f in &files {
            f.update(cx, |f, cx| {
                f.set_agent_note(note.clone());
                f.set_code_run_step(Some(jnana_query::CodeRunStep { run: id.to_string(), step: n, chip: chip.clone() }), cx);
                f.set_code_run_started(started, cx);
            });
        }
    }
    let runs = CodeRuns::global(cx);
    runs.update(cx, |r, _| {
        if let Some(run) = r.get_mut(id) {
            for tab in &terminals {
                if !run.terminals.iter().any(|w| w.entity_id() == tab.entity_id()) {
                    run.terminals.push(tab.downgrade());
                }
            }
            if in_tab {
                for f in &files {
                    if !run.files.iter().any(|w| w.entity_id() == f.entity_id()) {
                        run.files.push(f.downgrade());
                    }
                }
            }
            for c in connections {
                if !run.connections.contains(&c) {
                    run.connections.push(c);
                }
            }
            if run.home.as_ref().and_then(|h| h.upgrade()).is_none() {
                run.home = terminals.last().map(|t| t.downgrade());
            }
        }
    });
}

/// The code run and step a call with `args` comes from, for the rows of a
/// run in a tab the step itself opens.
pub(crate) fn step_ref_of(args: &Value, cx: &gpui_kit::App) -> Option<CodeStepRef> {
    let step = args.get("_code_step")?;
    let id = CodeRunId::parse(step.get("run")?.as_str()?)?;
    let n = step.get("n")?.as_u64()? as u32;
    let runs = CodeRuns::try_global(cx)?;
    let sha = CodeSha::parse(&runs.read(cx).get(id)?.sha)?;
    Some(CodeStepRef { run: id, step: n, sha, saved: None })
}

/// Run 8: a code run's step works in `tab`, a terminal of the user's (a
/// guest's card or Run box): it joins the run, so the run's wait names the
/// terminal that holds its card, not the agent's own.
pub(crate) fn join_run(args: &Value, tab: &gpui_kit::Entity<jnana_terminal::TerminalTab>, cx: &mut gpui_kit::App) {
    let Some(id) = args.get("_code_step").and_then(|c| c.get("run")).and_then(Value::as_str).and_then(CodeRunId::parse) else { return };
    let connection = tab.read(cx).connection();
    let Some(runs) = CodeRuns::try_global(cx) else { return };
    runs.update(cx, |r, _| {
        if let Some(run) = r.get_mut(id) {
            if !run.terminals.iter().any(|w| w.entity_id() == tab.entity_id()) {
                run.terminals.push(tab.downgrade());
            }
            if !run.connections.contains(&connection) {
                run.connections.push(connection);
            }
        }
    });
}

/// While a step works in a file or table tab: a tab of the user's it is the
/// first to work in became the session's after the step began, so it joins
/// the run now. Its strip names the run and stops it, and its card is what
/// the run waits for.
pub(super) fn join_tabs(id: CodeRunId, cx: &mut gpui_kit::App) {
    let (Some(hub), Some(runs)) = (Hub::try_global(cx), CodeRuns::try_global(cx)) else { return };
    let Some((client, n, chip, started, note)) = runs.read(cx).get(id).and_then(|run| {
        let n = run.steps.last().filter(|s| s.ended.is_none() && works_in_tab(&s.tool))?.n;
        let note = jnana_db::AgentNote {
            name: run.client_name.as_str().into(),
            reason: Some(run.reason.as_str().into()),
            agent_name: Some(run.agent.as_str().into()),
            code: CodeSha::parse(&run.sha).map(|sha| CodeStepRef { run: id, step: n, sha, saved: None }),
            session: hub.read(cx).session_token(run.client).map(Into::into),
            may_write: false,
        };
        Some((run.client, n, run.chip(), run.started_at, note))
    }) else {
        return;
    };
    let known: Vec<_> = runs.read(cx).get(id).map(|run| run.files.iter().map(|w| w.entity_id()).collect()).unwrap_or_default();
    let new: Vec<_> = hub.read(cx).files(client).into_iter().filter(|f| !known.contains(&f.entity_id())).collect();
    for f in new {
        f.update(cx, |f, cx| {
            f.set_agent_note(Some(note.clone()));
            f.set_code_run_step(Some(jnana_query::CodeRunStep { run: id.to_string(), step: n, chip: Some(chip.clone()) }), cx);
            f.set_code_run_started(Some(started), cx);
        });
        runs.update(cx, |r, _| {
            if let Some(run) = r.get_mut(id) {
                run.files.push(f.downgrade());
            }
        });
    }
}

/// After a step: terminals it opened join the run (connections, home).
fn tag_tabs_quietly(client: ClientId, id: CodeRunId, cx: &mut gpui_kit::App) {
    let Some(hub) = Hub::try_global(cx) else { return };
    let terminals = hub.read(cx).terminals(client);
    let connections: Vec<_> = terminals.iter().map(|t| t.read(cx).connection()).collect();
    let runs = CodeRuns::global(cx);
    runs.update(cx, |r, cx| {
        if let Some(run) = r.get_mut(id) {
            for tab in &terminals {
                if !run.terminals.iter().any(|w| w.entity_id() == tab.entity_id()) {
                    run.terminals.push(tab.downgrade());
                }
            }
            for c in connections {
                if !run.connections.contains(&c) {
                    run.connections.push(c);
                }
            }
            if run.home.as_ref().and_then(|h| h.upgrade()).is_none() {
                run.home = terminals.last().map(|t| t.downgrade());
            }
            cx.notify();
        }
    });
}

/// A step in a file or table tab is over: its strip no longer names it.
fn untag_files(id: CodeRunId, cx: &mut gpui_kit::App) {
    let files: Vec<_> = CodeRuns::try_global(cx).map(|r| r.read(cx).get(id).map(|r| r.files.iter().filter_map(|w| w.upgrade()).collect()).unwrap_or_default()).unwrap_or_default();
    for f in files {
        f.update(cx, |f, cx| {
            f.set_agent_note(None);
            f.set_code_run_step(None, cx)
        });
    }
}

/// A tool's refusal as the error the code catches (`JnanaError`).
fn host_error(e: AgentError) -> HostError {
    let mut h = HostError::new(e.code.word(), e.message.clone());
    if let Some(hint) = &e.hint {
        h = h.hint(hint.clone());
    }
    if let Some(extra) = &e.extra {
        h = h.data(extra.clone());
    }
    h
}

/// The saved code's name in `args` (QA pass 2: an object saved as
/// "[object Object]"): a non-empty string, else `bad_args`; `list` takes none.
pub(crate) fn saved_name(tool: &str, args: &Value) -> Result<String, AgentError> {
    if tool == "codemode.list" {
        return Ok(String::new());
    }
    match args.get("name") {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.trim().to_string()),
        Some(Value::String(_)) | None | Some(Value::Null) => Err(super::super::errors::bad_args("name", "name is required: a string, such as \"Table sizes\"")),
        Some(other) => {
            let kind = match other {
                Value::Bool(_) => "a boolean",
                Value::Number(_) => "a number",
                Value::Array(_) => "an array",
                _ => "an object",
            };
            Err(super::super::errors::bad_args("name", format!("name must be a string, not {kind}")).hint("codemode.save(\"Table sizes\", { description: \"…\" })"))
        }
    }
}

/// `codemode.save`, `.list`, `.get`, `.remove` and `.run` (saved code,
/// decision 4): never shown in the UI.
fn saved_code(client: ClientId, id: CodeRunId, tool: &str, args: &Value, cx: &mut gpui_kit::App) -> Result<Value, AgentError> {
    let store = super::store(cx).ok_or_else(|| super::super::errors::err(Code::Internal, "Jnana could not open its store of agents' code"))?;
    let name = saved_name(tool, args)?;
    let not_found = |name: &str| {
        super::super::errors::err(Code::NoFile, format!("No saved code is called {name:?}")).hint("codemode.list() gives the names saved")
    };
    match tool {
        "codemode.save" => {
            // What is saved is the `code` argument, exactly (a tester saw the
            // calling run's own source stored instead, and a recursion).
            let code = saved_source(args)?;
            let saved_by = {
                let runs = CodeRuns::global(cx);
                let r = runs.read(cx);
                r.get(id).ok_or_else(|| super::super::errors::err(Code::Internal, "The run is gone"))?.client_name.clone()
            };
            let description = super::super::tools::str_arg(args, "description").unwrap_or("");
            let _ = client;
            match store.save(&name, description, &code, &saved_by, chrono::Utc::now()) {
                Ok(how) => Ok(saved_answer(&name, &code, how == Saved::Replaced)),
                Err(e) => Err(super::super::errors::err(Code::BadArgs, format!("Not saved: {e}"))),
            }
        }
        "codemode.list" => Ok(Value::Array(
            store.list().into_iter().map(|s| json!({ "name": s.name, "description": s.description, "saved_by": s.saved_by })).collect(),
        )),
        "codemode.get" => {
            let s = store.get(&name).ok_or_else(|| not_found(&name))?;
            Ok(json!({ "name": s.name, "description": s.description, "code": s.code, "saved_by": s.saved_by }))
        }
        "codemode.remove" => Ok(json!({ "removed": store.remove(&name) })),
        "codemode.run" => {
            let s = store.mark_used(&name).ok_or_else(|| not_found(&name))?;
            let sha = s.sha().to_string();
            let runs = CodeRuns::global(cx);
            runs.update(cx, |r, _| {
                if let Some(run) = r.get_mut(id) {
                    run.saved.push((s.name.clone(), sha.clone()));
                }
            });
            Ok(json!({ "name": s.name, "code": s.code, "sha": sha }))
        }
        _ => Err(super::super::errors::err(Code::BadArgs, format!("codemode has no {tool}"))),
    }
}

/// The `code` of a `codemode.save`: a non-empty string, kept exactly as
/// given; anything else is `bad_args` naming `code`, never a substitute.
pub(crate) fn saved_source(args: &Value) -> Result<String, AgentError> {
    let hint = "codemode.save(\"Table sizes\", { code: \"async () => { … }\", description: \"…\" })";
    match args.get("code") {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.clone()),
        Some(Value::String(_)) | None | Some(Value::Null) => {
            Err(super::super::errors::bad_args("code", "code is required: the source of the function to save, as a string. Nothing was saved.").hint(hint))
        }
        Some(other) => {
            let kind = match other {
                Value::Bool(_) => "a boolean",
                Value::Number(_) => "a number",
                Value::Array(_) => "an array",
                _ => "an object",
            };
            Err(super::super::errors::bad_args("code", format!("code must be a string, not {kind}. Nothing was saved.")).hint(hint))
        }
    }
}

/// What `codemode.save` tells the agent: the name, how much was stored, and
/// whether it replaced a routine of that name.
pub(crate) fn saved_answer(name: &str, code: &str, replaced: bool) -> Value {
    json!({
        "status": if replaced { "replaced" } else { "saved" },
        "name": name,
        "replaced": replaced,
        "bytes": code.len(),
        "lines": code.lines().count(),
    })
}

/// The Agent page's step `page` of run `id` says it did not run.
fn mark_not_run(id: CodeRunId, page: u32, cx: &mut gpui_kit::App) {
    use crate::agent_steps::AgentSteps;
    let connections = CodeRuns::global(cx).read(cx).get(id).map(|r| r.connections.clone()).unwrap_or_default();
    let Some(steps) = AgentSteps::try_global(cx) else { return };
    steps.update(cx, |s, cx| {
        for c in connections {
            if let Some(ix) = s.step_entry(c, page) {
                s.update(c, ix, |e| e.outcome = Some("not run".into()), cx);
            }
        }
    });
}

/// The answer as the step's end reads it: only blocks this step sent count.
/// open_terminal on an adopted or restored terminal, and read_terminal,
/// list the terminal's earlier blocks; an old error or incomplete block
/// there is not this step failing (QA pass 3, c16).
pub(crate) fn own_blocks(tool: &str, v: &Value) -> Value {
    let mut v = v.clone();
    if matches!(tool, "open_terminal" | "read_terminal")
        && let Some(o) = v.as_object_mut()
    {
        o.remove("blocks");
    }
    v
}

/// What a failed step's `error` says: the answer's own error, else its
/// first failed block (with the block's number), never the whole answer.
pub(crate) fn failure_of(v: &Value) -> Value {
    if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
        let mut e = e.clone();
        // What didn't run, and that nothing was sent, go with the error:
        // a step's error alone told the agent less than the panel told the
        // user (QA run 24, run_file on a connection that failed).
        if let Some(o) = e.as_object_mut() {
            for key in ["not_run", "nothing_sent", "not_sent"] {
                if let Some(x) = v.get(key).filter(|x| !x.is_null()) {
                    o.entry(key).or_insert_with(|| x.clone());
                }
            }
        }
        return e;
    }
    let failed = |b: &&Value| b.get("error").is_some_and(|e| !e.is_null()) || matches!(b.get("status").and_then(Value::as_str), Some("failed" | "error" | "incomplete"));
    if let Some(b) = v.get("blocks").and_then(Value::as_array).and_then(|bs| bs.iter().find(failed)) {
        let mut e = b.get("error").filter(|e| !e.is_null()).cloned().unwrap_or_else(|| json!({ "status": b.get("status") }));
        if let (Some(o), Some(n)) = (e.as_object_mut(), b.get("block")) {
            o.insert("block".into(), n.clone());
        }
        return e;
    }
    json!({ "status": v.get("status"), "message": v.get("message") })
}

/// How a request's run ended once the user answered it (Allow, Don't run,
/// Run anyway, Cancel, Esc): the end, the step's error, its page step. A
/// run step that paused on it (`needs_user` with the request) ends so
/// (QA pass 3: "1 waiting" stayed after the answer).
pub(crate) fn request_end(answer: &Result<Value, AgentError>) -> (StepEnd, Option<Value>, Option<u32>) {
    match answer {
        // Its statement still runs: not ended yet, nothing to say.
        Ok(v) if v.get("timed_out") == Some(&json!(true)) || v.get("status").and_then(Value::as_str) == Some("running") => (StepEnd::Waiting, None, None),
        Ok(v) => {
            let end = step_end_of(v, false);
            let error = match end {
                StepEnd::Done => None,
                StepEnd::Failed | StepEnd::Refused => Some(failure_of(v)),
                _ => Some(v.clone()),
            };
            (end, error, v.get("step").and_then(Value::as_u64).map(|s| s as u32))
        }
        Err(e) => {
            let end = if e.code == Code::Declined {
                StepEnd::Declined
            } else if REFUSED.contains(&e.code) {
                StepEnd::Refused
            } else {
                StepEnd::Failed
            };
            (end, Some(e.to_json()), e.extra.as_ref().and_then(|x| x.get("step")).and_then(Value::as_u64).map(|s| s as u32))
        }
    }
}

/// How a step whose tool answered `v` ended (QA pass 2): waiting for the
/// user; declined only when the user said no; cancelled (not run) when it
/// was stopped or never answered; failed on any statement error ("No
/// terminator", an `error` in the answer or one of its blocks); else done.
pub(crate) fn step_end_of(v: &Value, stopping: bool) -> StepEnd {
    let status = v.get("status").and_then(Value::as_str).unwrap_or_default();
    let has_error = |x: &Value| x.get("error").is_some_and(|e| !e.is_null()) || matches!(x.get("status").and_then(Value::as_str), Some("failed" | "error" | "incomplete" | "refused" | "cancelled"));
    let blocks: &[Value] = v.get("blocks").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let failed: Vec<&Value> = std::iter::once(v).chain(blocks.iter()).filter(|x| has_error(x)).collect();
    if waits_for_user(v) && !stopping {
        StepEnd::Waiting
    } else if matches!(status, "declined" | "not now") && !stopping {
        StepEnd::Declined
    } else if not_done_status(status) || held_unrun(v) || (stopping && waits_for_user(v)) {
        StepEnd::Cancelled
    } else if failed.is_empty() {
        StepEnd::Done
    } else if failed.iter().all(|x| was_cancelled(x)) && (stopping || failed.iter().all(|x| cancelled_by_user(x))) {
        // Live QA, Phase 17: the statement a Stop cancelled counted
        // `failed`, while the answer listed it as not run. Phase 18 QA
        // pass 2 (c15): so did one the user cancelled with Cancel or Esc.
        StepEnd::Cancelled
    } else if failed.iter().all(|x| was_refused(x)) {
        // Live QA, Phase 17: a statement Jnana refused (`\c` in an agent's
        // terminal) counted `failed`, not `refused`.
        StepEnd::Refused
    } else {
        StepEnd::Failed
    }
}

/// The error code of an answer or block, when it has one.
fn error_code(x: &Value) -> Option<&str> {
    x.get("error").and_then(|e| e.get("code")).and_then(Value::as_str)
}

/// An answer or block that Jnana refused to run (nothing reached the server).
fn was_refused(x: &Value) -> bool {
    x.get("status").and_then(Value::as_str) == Some("refused") || error_code(x).is_some_and(|c| c == "refused" || REFUSED.iter().any(|r| r.word() == c))
}

/// An answer or block whose statement was cancelled.
fn was_cancelled(x: &Value) -> bool {
    x.get("status").and_then(Value::as_str) == Some("cancelled") || error_code(x) == Some("cancelled") || x.get("error").and_then(|e| e.get("cancelled_by")).is_some()
}

/// A statement the user cancelled (Cancel, Esc): never the step failing.
/// An answer that only repeats its block's cancel counts with it.
fn cancelled_by_user(x: &Value) -> bool {
    let by = |x: &Value| x.get("cancelled_by").or_else(|| x.get("error").and_then(|e| e.get("cancelled_by"))).and_then(Value::as_str).map(str::to_string);
    by(x).is_some_and(|b| b == "user")
}

/// A `needs_user` answer for a dialog in front of the user (allowing the
/// client, another dialog first): asking again picks up their answer. Not
/// one that carries a `request` (a confirmation: `wait` collects it; asking
/// again would send the statement again).
pub(crate) fn needs_dialog(v: &Value) -> bool {
    v.get("status").and_then(Value::as_str) == Some("needs_user")
        && v.get("request").is_none()
        && matches!(v.get("needs").and_then(Value::as_str), Some("allow_client" | "dialog_open"))
}

/// An answer saying the step still waits for the user (a request left
/// pending): never done.
pub(crate) fn waits_for_user(v: &Value) -> bool {
    // Run 8: a call held while the user decided, whose wait ended, is a
    // final answer: nothing ran (not run), never a pause with no request.
    if held_unrun(v) {
        return false;
    }
    matches!(v.get("status").and_then(Value::as_str), Some("needs_user" | "pending" | "waiting" | "waits_for_user")) || v.get("pending") == Some(&json!(true))
}

/// An answer's `status` saying nothing of the step happened: the user said
/// no or didn't answer, it was cancelled (a Stop, a release), or not run.
/// Counted with `declined`, never `done`.
/// The hold's answer (needs `user_deciding`): the call's wait ended while
/// the user decided, and nothing of it ran.
pub(crate) fn held_unrun(v: &Value) -> bool {
    v.get("needs").and_then(Value::as_str) == Some("user_deciding")
}

pub(crate) fn not_done_status(status: &str) -> bool {
    // QA Run 12 (c218): a statement kept back on a lost or connecting
    // session never ran.
    matches!(status, "declined" | "no_answer" | "cancelled" | "not_run" | "not now" | "stopped" | "timeout" | "not_possible" | "not_connected" | "reconnecting")
        || status.starts_with("not run")
}

/// What a saved-code step says on its line: "Saved code 'Table sizes' for
/// reuse" (PHASE17, saved code).
pub(crate) fn saved_step_title(tool: &str, name: &str) -> String {
    match tool {
        "codemode.save" => format!("Saved code '{name}' for reuse"),
        "codemode.run" => format!("Ran saved code '{name}'"),
        "codemode.get" => format!("Read saved code '{name}'"),
        "codemode.remove" => format!("Removed saved code '{name}'"),
        _ => "Listed the saved code".to_string(),
    }
}

/// Records a saved-code step on the agent's terminal's connection (its
/// latest terminal), with what the agent was told; its step number there.
/// It sends no SQL, so it adds nothing to the terminal.
pub(crate) fn record_saved_step(client: ClientId, _code_run: jnana_terminal::CodeRunStep, tool: &str, args: &Value, result: &Result<Value, AgentError>, cx: &mut gpui_kit::App) -> Option<u32> {
    use crate::agent_steps::{AgentSteps, Entry, Told};
    let hub = Hub::try_global(cx)?;
    let (agent, tab) = {
        let h = hub.read(cx);
        (h.client_name(client)?, h.terminals(client).last().cloned()?)
    };
    let connection = tab.read(cx).connection();
    let name = super::super::tools::str_arg(args, "name").unwrap_or("").trim().to_string();
    let reason = super::super::tools::str_arg(args, "reason").unwrap_or("").to_string();
    let (answer, outcome, failed) = match result {
        Ok(v) => (v.clone(), None, false),
        Err(e) => (e.to_json(), Some(super::super::record::outcome_of(e.code)), true),
    };
    let title = saved_step_title(tool, &name);
    let steps = AgentSteps::global(cx);
    let step = steps.update(cx, |s, _| s.next_step(connection));
    // No block in the terminal: the step sent no SQL, and a terminal block
    // means a statement was sent. It lives on the Agent page and Activity.
    let block: Option<u64> = None;
    Some(steps.update(cx, |s, cx| {
        let entry = Entry {
            step: Some(step),
            by: jnana_terminal::RunBy::Agent,
            actor: Some(agent),
            title,
            reason,
            tab: Some(tab.downgrade()),
            block,
            outcome,
            ..Entry::default()
        };
        let mut told_answer = answer;
        if let Some(o) = told_answer.as_object_mut() {
            o.insert("step".into(), json!(step));
        }
        s.push_told(connection, entry, Told { sub: String::new(), answer: told_answer.to_string(), at: Local::now(), failed }, cx);
        step
    }))
}

/// How long the waits tick looks again.
pub(super) const TICK: Duration = Duration::from_millis(100);
