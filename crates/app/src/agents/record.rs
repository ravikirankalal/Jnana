//! What every tool call leaves in the Agent page's log, after it answered
//! (canvas "Jnana: agent activity", Spec (a)–(d)). CLAUDE.md: the agent is
//! told exactly what happened, and the log shows that same answer.
//!
//! - Each step the call began carries the answer the agent got, but for its
//!   typed rows (`tools::without_rows`: "N rows given to the code"). A
//!   request's step (14b, `async: true`) carries the answer it got at
//!   once, then what `wait` collected; the `wait` answer names its step
//!   (`connection`, `step`). A step knows its request by id
//!   (`Entry::request`, set where the request's run begins it), never by
//!   agent name or time.
//! - A step that didn't run says why ("Not run: read only"), never a
//!   result; a refusal that began no step is its own line.
//! - Reads of one place fold into one line until something else comes.
//! - An answer given for a merged-away connection id gets Jnana's line.

use std::collections::HashSet;

use gpui_kit::{App, AsyncApp, Global};
use serde_json::Value;
use uuid::Uuid;

use super::errors::{AgentError, Code};
use super::tools::without_rows;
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
    // Without the rows: nothing below reads them, and the log mustn't keep them.
    let answer = match result {
        Ok(v) => without_rows(v, true),
        Err(e) => e.to_json(),
    };
    let code = result.as_ref().err().map(|e| e.code);
    // The call is a request's own run (14b): the agent hears its answer
    // only through `wait`.
    let inner = args.get("_request").and_then(Value::as_str);
    let added = cx.update(|cx| tell_steps(&agent, mark, &answer, code, inner, cx));
    // It answered with a request to collect (async: true, or a run still
    // waiting for the user): that request's steps carry this answer.
    if !matches!(tool, "wait" | "requests")
        && let Some(id) = result.as_ref().ok().and_then(|v| v.get("request")).and_then(Value::as_str)
    {
        let token = cx.update(|cx| Hub::try_global(cx).and_then(|h| h.read(cx).session_token(client))).unwrap_or_default();
        cx.update(|cx| answered_at_once(&token, id, &answer, cx));
    }
    // What `wait` collects, it records itself (`wait_tools::wait`): a wait
    // that fails (an unknown or already collected request) changes nothing.
    if !added && let Some(code) = code.filter(|c| refusal_line(*c)) {
        refused(client, &agent, args, &answer, code, t, cx).await;
    }
    if result.is_ok() {
        match tool {
            "read_terminal" => {
                if let Ok(tab) = super::tools::readable_terminal(client, args, t, cx) {
                    cx.update(|cx| {
                        let connection = tab.read(cx).connection();
                        AgentSteps::global(cx).update(cx, |s, cx| {
                            s.read(connection, &agent, Some(&tab), None, cx);
                            s.mark_code_step(connection, code_step(args), cx);
                        });
                    });
                }
            }
            "read_file" => {
                if let Ok(file) = super::file_tools::readable_file(client, args, t, cx) {
                    cx.update(|cx| {
                        let Some(connection) = file.read(cx).connection(cx) else { return };
                        AgentSteps::global(cx).update(cx, |s, cx| {
                            s.read(connection, &agent, None, Some(&file), cx);
                            s.mark_code_step(connection, code_step(args), cx);
                        });
                    });
                }
            }
            _ => {}
        }
    }
    cx.update(|cx| note_merged(&agent, &answer, cx));
}

/// The code run step a call came from (`_code_step`: "c135", 1).
fn code_step(args: &Value) -> Option<(String, u32)> {
    let code = args.get("_code_step")?;
    Some((code.get("run")?.as_str()?.to_string(), code.get("n")?.as_u64()? as u32))
}

/// The answer each session got at once for its open requests, by request
/// id (with the session's token), for a step its run begins later.
/// Dropped when `wait` collects the request, or when the agent leaves or
/// is released.
#[derive(Default)]
struct AtOnce(std::collections::HashMap<String, (String, Value)>);
impl Global for AtOnce {}

/// What the log keeps of `answer`: not the typed rows code was given (a
/// run's 200 steps of them would stay for the session).
fn told(answer: &Value) -> Told {
    Told { sub: String::new(), answer: without_rows(answer, true).to_string(), at: chrono::Local::now(), failed: false }
}

/// The steps `agent` began since `mark` carry the answer it got. A step a
/// request's run began (`Entry::request`) carries its request's answers
/// instead ([`claim`], [`answered_at_once`], [`collect`]): the agent hears
/// the run's own answer only through `wait`; the run, `inner`, only
/// settles its outcome. One that didn't run (`code` and no block) says so.
/// Whether the call added any line of the agent's.
fn tell_steps(agent: &str, mark: u64, answer: &Value, code: Option<Code>, inner: Option<&str>, cx: &mut App) -> bool {
    let Some(steps) = AgentSteps::try_global(cx) else { return false };
    steps.update(cx, |s, cx| {
        // A request's run: only the steps it began. Else the agent's lines
        // since the call began that no request's run began.
        let mine: Vec<(Uuid, usize)> = s
            .since(mark)
            .into_iter()
            .filter(|(c, ix)| s.entries(*c).get(*ix).is_some_and(|e| e.actor.as_deref() == Some(agent) && e.request.as_deref() == inner))
            .collect();
        for &(connection, ix) in &mine {
            let Some(e) = s.entries(connection).get(ix) else { continue };
            // One that carries what it was told already (a reconnect) is
            // its own.
            if e.step.is_none() || (inner.is_none() && s.told(connection, ix).is_some()) {
                continue;
            }
            // Its own outcome, or its block's, says what happened; else
            // the refusal does.
            if let Some(outcome) = code.filter(|_| e.outcome.is_none() && e.block.is_none()).map(outcome_of) {
                s.update(connection, ix, |e| e.outcome = Some(outcome), cx);
            }
            if inner.is_none() {
                s.set_told(connection, ix, told(answer), cx);
            }
        }
        // Whether the call left a line of its own (a refusal then needs
        // none): its steps, or a line of the agent's that is no step.
        !mine.is_empty()
            || s.since(mark).into_iter().any(|(c, ix)| s.entries(c).get(ix).is_some_and(|e| e.actor.as_deref() == Some(agent) && e.step.is_none() && e.request.is_none()))
    })
}

/// The step at `ix` on `connection` was begun by the call with `args`:
/// when that call is a request's run (`_request`), the step is that
/// request's, and carries the answer the agent got for it at once.
pub(super) fn claim(args: &Value, connection: Uuid, ix: usize, cx: &mut App) {
    // QA P20-8: a code run's step is its run's from the moment it begins
    // (its page step known now, not when it ends), so a running step sits
    // under its run head and in its strip while it runs.
    if let Some(code) = args.get("_code_step")
        && let (Some(run), Some(n)) = (code.get("run").and_then(Value::as_str), code.get("n").and_then(Value::as_u64))
        && let Some(page) = AgentSteps::try_global(cx).and_then(|s| s.read(cx).entries(connection).get(ix).and_then(|e| e.step))
    {
        super::code::link_page_step(run, n as u32, connection, page, cx);
    }
    let Some(id) = args.get("_request").and_then(Value::as_str) else { return };
    let first = cx.try_global::<AtOnce>().and_then(|a| a.0.get(id)).map(|(_, v)| v.clone());
    let Some(steps) = AgentSteps::try_global(cx) else { return };
    steps.update(cx, |s, cx| {
        s.update(connection, ix, |e| e.request = Some(id.to_string()), cx);
        if let Some(first) = first {
            s.set_told(connection, ix, told(&first), cx);
        }
    });
}

/// [`claim`] for a step on terminal `tab`.
pub(super) fn claim_tab(args: &Value, tab: &gpui_kit::Entity<jnana_terminal::TerminalTab>, ix: usize, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let connection = tab.read(cx).connection();
        claim(args, connection, ix, cx);
    });
}

/// [`claim`] for a step on file tab `file`.
pub(super) fn claim_file(args: &Value, file: &gpui_kit::Entity<jnana_query::QueryTab>, ix: usize, cx: &mut AsyncApp) {
    cx.update(|cx| {
        if let Some(connection) = file.read(cx).connection(cx) {
            claim(args, connection, ix, cx);
        }
    });
}

/// Session `token` was answered request `id` to collect: the request's steps
/// carry that answer, and one its run begins later will.
pub(super) fn answered_at_once(token: &str, id: &str, answer: &Value, cx: &mut App) {
    cx.default_global::<AtOnce>().0.insert(id.to_string(), (token.to_string(), answer.clone()));
    let Some(steps) = AgentSteps::try_global(cx) else { return };
    steps.update(cx, |s, cx| {
        for (connection, ix) in s.request_steps(id) {
            s.set_told(connection, ix, told(answer), cx);
        }
    });
}

/// Request `id`'s answer was collected (by `wait`, or by the run that
/// waited for it itself): its steps carry it. A `pending` answer changes
/// nothing.
pub(super) fn collect(id: &str, answer: &Value, cx: &mut App) {
    if answer.get("status").and_then(Value::as_str) == Some("pending") {
        return;
    }
    if let Some(at_once) = cx.try_global::<AtOnce>().is_some().then(|| cx.global_mut::<AtOnce>()) {
        at_once.0.remove(id);
    }
    let Some(steps) = AgentSteps::try_global(cx) else { return };
    steps.update(cx, |s, cx| {
        for (connection, ix) in s.request_steps(id) {
            s.set_told(connection, ix, told(answer), cx);
        }
    });
}

/// The agent of session `token` left, or Jnana released it: the answers
/// kept for its uncollected requests go (their steps keep what they
/// carry).
pub(super) fn forget_session(token: &str, cx: &mut App) {
    if cx.try_global::<AtOnce>().is_some() {
        cx.global_mut::<AtOnce>().0.retain(|_, (t, _)| t != token);
    }
}

/// How many request answers are kept (tests).
#[cfg(test)]
fn kept(cx: &App) -> usize {
    cx.try_global::<AtOnce>().map_or(0, |a| a.0.len())
}

/// The step request `id` began, as the agent names it: its connection and
/// step number (the `wait` answer carries them).
pub(super) fn step_of_request(id: &str, cx: &App) -> Option<(Uuid, u32)> {
    let s = AgentSteps::try_global(cx)?;
    let s = s.read(cx);
    let (connection, ix) = *s.request_steps(id).first()?;
    Some((connection, s.entries(connection).get(ix)?.step?))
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
        Code::TabChanged => "the tab changed",
        Code::TooManyTerminals => "too many terminals",
        Code::NoSession => "no session",
        Code::Connecting => "still connecting",
        Code::NeedsName => "it hadn’t registered a name",
        Code::NameTaken => "that name was taken",
        Code::TransactionLost => "its earlier changes were rolled back",
    };
    format!("not run: {why}")
}

/// Refusals that are a line of their own when no step began: the
/// connection's safety said no (Spec (d)). `connection_busy` leaves its
/// line where it is decided (`check_hold`).
fn refusal_line(code: Code) -> bool {
    matches!(code, Code::ReadOnly | Code::UserPromptOpen | Code::TransactionOpen | Code::NoAccess | Code::TransactionLost)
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
            Code::TransactionLost => format!("Its earlier changes{} were rolled back, so this wasn’t sent.", place.unwrap_or_default()),
            _ => format!("Agents have no access to {conn}, so nothing was sent."),
        };
        let entry = Entry {
            by: jnana_terminal::RunBy::Agent,
            actor: Some(agent.to_string()),
            // The refused agent's own name, never that of whoever holds the
            // connection (both may be one program).
            agent_name: Hub::try_global(cx).and_then(|h| h.read(cx).agent_label(client)),
            // For the row's words ("Update on orders"); never shown as SQL.
            sql: args.get("sql").and_then(Value::as_str).map(str::to_string),
            title: "Was refused".into(),
            name: args.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string),
            reason: args.get("reason").and_then(Value::as_str).unwrap_or_default().chars().take(300).collect(),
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
            assert!(!tell_steps(AGENT, mark, &pending, None, None, cx), "no step yet");
            answered_at_once("t1", "r1", &pending, cx);
            // Its run begins the step and ends; the agent hasn't heard.
            let mark = steps.read(cx).mark();
            begin(c, 1, "r1", cx);
            assert!(tell_steps(AGENT, mark, &json!({ "answer": "yes" }), None, Some("r1"), cx));
            assert_eq!(told(cx), Some(pending.to_string()), "what it got at once");
            assert_eq!(step_of_request("r1", cx), Some((c, 1)), "wait names the step");
            collect("r1", &json!({ "request": "r1", "status": "pending" }), cx);
            assert_eq!(told(cx), Some(pending.to_string()), "still pending: unchanged");
            collect("r1", &json!({ "answer": "yes", "step": 1 }), cx);
            assert_eq!(told(cx), Some(json!({ "answer": "yes", "step": 1 }).to_string()), "then what wait collected");
            assert_eq!(kept(cx), 0, "collected: nothing kept");
        });
    }

    const AGENT: &str = "Claude Code";

    /// The run of request `id` begins step `step` on `connection`.
    fn begin(connection: Uuid, step: u32, id: &str, cx: &mut App) -> usize {
        let ix = AgentSteps::global(cx).update(cx, |s, cx| {
            s.push(connection, Entry { step: Some(step), actor: Some(AGENT.into()), title: format!("Step {step}"), ..Entry::default() }, cx)
        });
        claim(&serde_json::json!({ "_request": id }), connection, ix, cx);
        ix
    }

    /// Two async calls of one agent at once, and a plain call between
    /// them: each step carries its own request's answers, linked by id,
    /// whatever order the runs begin, end and are collected in.
    #[gpui_kit::test]
    fn two_requests_of_one_agent_at_once_keep_their_own_answers(cx: &mut gpui_kit::TestAppContext) {
        use serde_json::json;
        let c = Uuid::new_v4();
        cx.update(|cx| {
            let steps = AgentSteps::global(cx);
            let told = |ix: usize, cx: &App| steps.read(cx).told(c, ix).map(|t| t.answer.clone());
            let (p1, p2) = (json!({ "request": "r1", "status": "pending" }), json!({ "request": "r2", "status": "pending" }));
            answered_at_once("t1", "r1", &p1, cx);
            answered_at_once("t1", "r2", &p2, cx);
            // Both runs are under way: r2's step begins first.
            let mark = steps.read(cx).mark();
            let s2 = begin(c, 1, "r2", cx);
            let s1 = begin(c, 2, "r1", cx);
            // A plain call of the same agent meanwhile has its own step.
            let plain_mark = steps.read(cx).mark();
            let plain = steps.update(cx, |s, cx| s.push(c, Entry { step: Some(3), actor: Some(AGENT.into()), title: "Described".into(), ..Entry::default() }, cx));
            assert!(tell_steps(AGENT, plain_mark, &json!({ "described": 1 }), None, None, cx));
            assert_eq!(told(plain, cx), Some(json!({ "described": 1 }).to_string()));
            assert_eq!((told(s1, cx), told(s2, cx)), (Some(p1.to_string()), Some(p2.to_string())), "each its own at once");
            // r1's run ends refused, r2's ends fine: each settles only its own.
            assert!(tell_steps(AGENT, mark, &json!({ "error": "read only" }), Some(Code::ReadOnly), Some("r1"), cx));
            assert!(tell_steps(AGENT, mark, &json!({ "rows": 2 }), None, Some("r2"), cx));
            let outcome = |ix: usize, cx: &App| steps.read(cx).entries(c)[ix].outcome.clone();
            assert_eq!(outcome(s1, cx).as_deref(), Some("not run: read only"));
            assert_eq!(outcome(s2, cx), None);
            assert_eq!(outcome(plain, cx), None);
            assert_eq!((told(s1, cx), told(s2, cx)), (Some(p1.to_string()), Some(p2.to_string())), "the agent heard neither run yet");
            assert_eq!(told(plain, cx), Some(json!({ "described": 1 }).to_string()), "the plain step keeps its own");
            assert_eq!((step_of_request("r1", cx), step_of_request("r2", cx)), (Some((c, 2)), Some((c, 1))));
            // Collected in the other order.
            collect("r2", &json!({ "rows": 2, "step": 1 }), cx);
            assert_eq!(told(s2, cx), Some(json!({ "rows": 2, "step": 1 }).to_string()));
            assert_eq!(told(s1, cx), Some(p1.to_string()), "r1 not collected yet");
            collect("r1", &json!({ "error": "read only", "step": 2 }), cx);
            assert_eq!(told(s1, cx), Some(json!({ "error": "read only", "step": 2 }).to_string()));
            assert_eq!(told(plain, cx), Some(json!({ "described": 1 }).to_string()));
        });
    }

    /// The answers kept for uncollected requests go with their session
    /// (it left, or Jnana released it); another session's stay.
    #[gpui_kit::test]
    fn uncollected_requests_go_with_their_session(cx: &mut gpui_kit::TestAppContext) {
        use serde_json::json;
        cx.update(|cx| {
            answered_at_once("t1", "r1", &json!({ "request": "r1" }), cx);
            answered_at_once("t1", "r2", &json!({ "request": "r2" }), cx);
            answered_at_once("t2", "r3", &json!({ "request": "r3" }), cx);
            assert_eq!(kept(cx), 3);
            forget_session("t1", cx);
            assert_eq!(kept(cx), 1, "only the other session's");
            forget_session("t2", cx);
            assert_eq!(kept(cx), 0);
        });
    }
}
