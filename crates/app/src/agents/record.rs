//! What every tool call leaves in the Agent page's log, after it answered
//! (canvas "Jnana: agent activity", Spec (a)–(d)). CLAUDE.md: the agent is
//! told exactly what happened, and the log shows that same answer.
//!
//! - Each step the call began carries the exact answer the agent got. A
//!   request's step (14b, `async: true`) carries the answer it got at
//!   once, then what `wait` collected; the `wait` answer names its step
//!   (`connection`, `step`).
//! - A step that didn't run says why ("Not run: read only"), never a
//!   result; a refusal that began no step is its own line.
//! - Reads of one place fold into one line until something else comes.
//! - An answer given for a merged-away connection id gets Jnana's line.

use std::collections::HashSet;

use gpui_kit::{App, AsyncApp, Global};
use serde_json::Value;
use uuid::Uuid;

use super::errors::{AgentError, Code};
use super::{ClientId, Hub, Target};
use crate::agent_steps::{AgentSteps, Entry, Told};

/// Where the log is before a call: [`after_call`] reads what came after.
pub(super) fn mark(cx: &mut AsyncApp) -> u64 {
    cx.update(|cx| AgentSteps::try_global(cx).map_or(0, |s| s.read(cx).mark()))
}

/// The call `tool` of `client` with `args` answered `result`; `mark` is
/// where the log was when it began.
pub(super) async fn after_call(client: ClientId, tool: &str, args: &Value, result: &Result<Value, AgentError>, mark: u64, t: &Target, cx: &mut AsyncApp) {
    let Some(agent) = cx.update(|cx| Hub::try_global(cx).and_then(|h| h.read(cx).client_name(client))) else { return };
    let answer = match result {
        Ok(v) => v.clone(),
        Err(e) => e.to_json(),
    };
    let code = result.as_ref().err().map(|e| e.code);
    let call = Call {
        // The call is a request's own run (14b): the agent hears its
        // answer only through `wait`.
        inner: args.get("_request").and_then(Value::as_str).map(str::to_string),
        // The call answered with a request to collect (async: true, or a
        // run still waiting for the user).
        asked: result.as_ref().ok().filter(|_| !matches!(tool, "wait" | "requests")).and_then(|v| v.get("request")).and_then(Value::as_str).map(str::to_string),
    };
    let added = cx.update(|cx| tell_steps(&agent, mark, &answer, code, &call, cx));
    if tool == "wait" {
        cx.update(|cx| collected(args, &answer, cx));
    }
    if !added && let Some(code) = code.filter(|c| refusal_line(*c)) {
        refused(client, &agent, args, &answer, code, t, cx).await;
    }
    if result.is_ok() {
        match tool {
            "read_terminal" => {
                if let Ok(tab) = super::tools::readable_terminal(client, args, t, cx) {
                    cx.update(|cx| {
                        let connection = tab.read(cx).connection();
                        AgentSteps::global(cx).update(cx, |s, cx| s.read(connection, &agent, Some(&tab), None, cx));
                    });
                }
            }
            "read_file" => {
                if let Ok(file) = super::file_tools::readable_file(client, args, t, cx) {
                    cx.update(|cx| {
                        let Some(connection) = file.read(cx).connection(cx) else { return };
                        AgentSteps::global(cx).update(cx, |s, cx| s.read(connection, &agent, None, Some(&file), cx));
                    });
                }
            }
            _ => {}
        }
    }
    cx.update(|cx| note_merged(&agent, &answer, cx));
}

/// How a call relates to requests (14b).
struct Call {
    /// It is request `inner`'s own run.
    inner: Option<String>,
    /// It answered with request `asked` to collect.
    asked: Option<String>,
}

/// Each request's steps, and the answer the agent got at once for a
/// request whose step hadn't begun yet. A request's steps carry the
/// latest answer the agent got about them: the request at once, then
/// what `wait` collected.
#[derive(Default)]
struct RequestSteps {
    steps: std::collections::HashMap<String, Vec<(Uuid, usize)>>,
    first: std::collections::HashMap<String, Value>,
}
impl Global for RequestSteps {}

/// The steps `agent` began since `mark` carry the answer it got: this
/// call's, or for a request's own run the one its request got at once
/// (the agent hears the run's own answer only through `wait`). One that
/// didn't run (`code` and no block) says so. Whether the call added any
/// line of the agent's.
fn tell_steps(agent: &str, mark: u64, answer: &Value, code: Option<Code>, call: &Call, cx: &mut App) -> bool {
    let Some(steps) = AgentSteps::try_global(cx) else { return false };
    let mine: Vec<(Uuid, usize)> = {
        let s = steps.read(cx);
        s.since(mark).into_iter().filter(|(c, ix)| s.entries(*c).get(*ix).is_some_and(|e| e.actor.as_deref() == Some(agent) && e.step.is_some())).collect()
    };
    let added = !mine.is_empty() || {
        let s = steps.read(cx);
        s.since(mark).into_iter().any(|(c, ix)| s.entries(c).get(ix).is_some_and(|e| e.actor.as_deref() == Some(agent)))
    };
    let requests = cx.default_global::<RequestSteps>();
    let told = match (&call.inner, &call.asked) {
        (Some(id), _) => {
            requests.steps.entry(id.clone()).or_default().extend(mine.iter().copied());
            requests.first.get(id).cloned()
        }
        (None, Some(id)) => {
            if mine.is_empty() {
                requests.first.insert(id.clone(), answer.clone());
            } else {
                requests.steps.entry(id.clone()).or_default().extend(mine.iter().copied());
            }
            Some(answer.clone())
        }
        (None, None) => Some(answer.clone()),
    };
    steps.update(cx, |s, cx| {
        for &(connection, ix) in &mine {
            let Some(e) = s.entries(connection).get(ix) else { continue };
            // A step that already carries what it was told (a reconnect)
            // is its own; a request's run settles its step's outcome.
            if let Some(had) = s.told(connection, ix)
                && (call.inner.is_none() || told.as_ref().map(Value::to_string).as_ref() != Some(&had.answer))
            {
                continue;
            }
            // Its own outcome, or its block's, says what happened; else
            // the refusal does.
            if let Some(outcome) = code.filter(|_| e.outcome.is_none() && e.block.is_none()).map(outcome_of) {
                s.update(connection, ix, |e| e.outcome = Some(outcome), cx);
            }
            if let Some(told) = told.as_ref().filter(|_| s.told(connection, ix).is_none()) {
                s.set_told(connection, ix, Told { sub: String::new(), answer: told.to_string(), at: chrono::Local::now(), failed: false }, cx);
            }
        }
    });
    added
}

/// `wait { request }` collected a request's answer: its steps carry it
/// (a `pending` answer changes nothing).
fn collected(args: &Value, answer: &Value, cx: &mut App) {
    let Some(id) = args.get("request").and_then(Value::as_str) else { return };
    if answer.get("status").and_then(Value::as_str) == Some("pending") {
        return;
    }
    let requests = cx.default_global::<RequestSteps>();
    requests.first.remove(id);
    let Some(steps) = requests.steps.remove(id) else { return };
    let Some(record) = AgentSteps::try_global(cx) else { return };
    record.update(cx, |s, cx| {
        for (connection, ix) in steps {
            s.set_told(connection, ix, Told { sub: String::new(), answer: answer.to_string(), at: chrono::Local::now(), failed: false }, cx);
        }
    });
}

/// The step request `id` began, as the agent names it: its connection and
/// step number (the `wait` answer carries them).
pub(super) fn step_of_request(id: &str, cx: &App) -> Option<(Uuid, u32)> {
    let (connection, ix) = *cx.try_global::<RequestSteps>()?.steps.get(id)?.first()?;
    let step = AgentSteps::try_global(cx)?.read(cx).entries(connection).get(ix)?.step?;
    Some((connection, step))
}

/// What a refused call's step shows as its result.
pub(super) fn outcome_of(code: Code) -> String {
    let why = match code {
        Code::DbError | Code::Internal => return "error".into(),
        Code::Disconnected | Code::JnanaGone => return "not sent".into(),
        Code::Timeout => return "timed out".into(),
        Code::Declined => return "declined".into(),
        Code::ReadOnly => "read only",
        Code::UserPromptOpen => "a confirmation was open",
        Code::TransactionOpen => "transaction open",
        Code::ConnectionBusy => "connection busy",
        Code::NoAccess => "no access",
        Code::NeedsUser => "you have to answer first",
        Code::BadArgs | Code::NamesExtra => "it couldn’t be read",
        Code::NoTerminal => "no such terminal",
        Code::NotYours => "not its terminal",
        Code::Busy => "its last run hadn’t ended",
        Code::NoFile => "no such file",
        Code::UnsavedChanges => "unsaved changes",
        Code::TooManyTerminals => "too many terminals",
        Code::NoSession => "no session",
        Code::Connecting => "still connecting",
    };
    format!("not run: {why}")
}

/// Refusals that are a line of their own when no step began: the
/// connection's safety said no (Spec (d)). `connection_busy` leaves its
/// line where it is decided (`check_hold`).
fn refusal_line(code: Code) -> bool {
    matches!(code, Code::ReadOnly | Code::UserPromptOpen | Code::TransactionOpen | Code::NoAccess)
}

/// The refusal's own line, on the connection it was about (its
/// `connection`, terminal or file), with what the agent got.
async fn refused(client: ClientId, agent: &str, args: &Value, answer: &Value, code: Code, t: &Target, cx: &mut AsyncApp) {
    let given = |k: &str| args.get(k).is_some_and(|v| !v.is_null());
    // A terminal named, or none of terminal, file and connection (the
    // tools then use the agent's latest terminal).
    let tab = if given("terminal") || !(given("file") || given("connection")) { super::tools::readable_terminal(client, args, t, cx).ok() } else { None };
    let file = if tab.is_none() && given("file") { super::file_tools::readable_file(client, args, t, cx).ok() } else { None };
    cx.update(|cx| {
        let by_arg = args.get("connection").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s.trim()).ok());
        let connection = by_arg.or_else(|| tab.as_ref().map(|t| t.read(cx).connection())).or_else(|| file.as_ref().and_then(|f| f.read(cx).connection(cx)));
        let Some(connection) = connection else { return };
        let conn = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_else(|| "the connection".into());
        let place = tab.as_ref().map(|t| format!(" in {}", t.read(cx).title()));
        let sentence = match code {
            Code::ReadOnly => format!("{conn} is Read only for agents, so it wasn’t sent."),
            Code::UserPromptOpen => "A confirmation was open in Jnana, so nothing ran behind it.".to_string(),
            Code::TransactionOpen => format!("A transaction is open{}; it has to end first, so this didn’t run.", place.unwrap_or_default()),
            _ => format!("Agents have no access to {conn}, so nothing was sent."),
        };
        let entry = Entry {
            by: jnana_terminal::RunBy::Agent,
            actor: Some(agent.to_string()),
            title: "Was refused".into(),
            name: args.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string),
            tab: tab.as_ref().map(|t| t.downgrade()),
            file: file.as_ref().map(|f| f.downgrade()),
            outcome: Some(outcome_of(code)),
            ..Entry::default()
        };
        let told = Told { sub: sentence, answer: answer.to_string(), at: chrono::Local::now(), failed: false };
        AgentSteps::global(cx).update(cx, |s, cx| {
            s.push_told(connection, entry, told, cx);
        });
    });
}

/// The merges each agent has had Jnana's line about: (old id, kept id,
/// agent), once each.
#[derive(Default)]
struct MergesNoted(HashSet<(Uuid, Uuid, String)>);
impl Global for MergesNoted {}

/// An answer that says `connection_merged`: Jnana's line on the kept
/// connection, once per merge for each agent.
fn note_merged(agent: &str, answer: &Value, cx: &mut App) {
    let Some(merged) = answer.get("connection_merged") else { return };
    let id = |k: &str| merged.get(k).and_then(Value::as_str).and_then(|s| Uuid::parse_str(s).ok());
    let (Some(was), Some(now)) = (id("was"), id("now")) else { return };
    if !cx.default_global::<MergesNoted>().0.insert((was, now, agent.to_string())) {
        return;
    }
    let name = jnana_connections::ProfileStore::try_global(cx).and_then(|s| s.read(cx).profile(now).map(|p| p.display_name())).unwrap_or_else(|| "the kept connection".into());
    let entry = Entry { by: jnana_terminal::RunBy::Jnana, title: format!("The copy it asked for is now {name}"), outcome: Some("merged".into()), ..Entry::default() };
    let told = Told {
        sub: format!("{agent} asked for a connection you merged into {name}; Jnana used {name} and told it so."),
        answer: serde_json::json!({ "connection_merged": merged }).to_string(),
        at: chrono::Local::now(),
        failed: false,
    };
    AgentSteps::global(cx).update(cx, |s, cx| {
        s.push_told(now, entry, told, cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CLAUDE.md: a refused call's step never reads as a result.
    #[test]
    fn every_refusal_is_not_run_or_a_failure() {
        for code in Code::ALL {
            let o = outcome_of(code);
            assert!(o.starts_with("not run: ") || matches!(o.as_str(), "error" | "not sent" | "timed out" | "declined"), "{code}: {o}");
        }
        assert_eq!(outcome_of(Code::ReadOnly), "not run: read only");
    }

    /// An async step keeps the answer the agent got at once, then what
    /// `wait` collected, never the run's answer before the agent heard it.
    #[gpui_kit::test]
    fn a_request_s_step_keeps_each_answer_the_agent_got(cx: &mut gpui_kit::TestAppContext) {
        use serde_json::json;
        let c = Uuid::new_v4();
        cx.update(|cx| {
            let steps = AgentSteps::global(cx);
            let told = |cx: &App| steps.read(cx).told(c, 0).map(|t| t.answer.clone());
            let mark = steps.read(cx).mark();
            let pending = json!({ "request": "r1", "status": "pending" });
            assert!(!tell_steps("Claude Code", mark, &pending, None, &Call { inner: None, asked: Some("r1".into()) }, cx), "no step yet");
            // Its run begins the step and ends; the agent hasn't heard.
            let mark = steps.read(cx).mark();
            steps.update(cx, |s, cx| {
                s.push(c, Entry { step: Some(1), actor: Some("Claude Code".into()), title: "Asked you a question".into(), ..Entry::default() }, cx);
            });
            assert!(tell_steps("Claude Code", mark, &json!({ "answer": "yes" }), None, &Call { inner: Some("r1".into()), asked: None }, cx));
            assert_eq!(told(cx), Some(pending.to_string()), "what it got at once");
            assert_eq!(step_of_request("r1", cx), Some((c, 1)), "wait names the step");
            collected(&json!({ "request": "r1" }), &json!({ "request": "r1", "status": "pending" }), cx);
            assert_eq!(told(cx), Some(pending.to_string()), "still pending: unchanged");
            collected(&json!({ "request": "r1" }), &json!({ "answer": "yes", "step": 1 }), cx);
            assert_eq!(told(cx), Some(json!({ "answer": "yes", "step": 1 }).to_string()), "then what wait collected");
        });
    }
}
