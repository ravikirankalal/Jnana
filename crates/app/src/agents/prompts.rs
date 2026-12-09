//! Confirmations that block Jnana's window (the user's rule, phase 14:
//! "these are blocking prompt modals"). Jnana's Run anyway (no WHERE, DROP
//! or TRUNCATE, a statement that commits by itself), the approval card's
//! Run it, and Production's typed name wait for the user. While one is
//! open:
//!
//! - the run that raised it stops at that statement: what came after it is
//!   `not_run`, and it answers `needs_user` with its request (`wait`
//!   collects the user's answer); nothing after it runs when the user
//!   answers, unless the agent calls again;
//! - any other call that would act in that window answers
//!   `user_prompt_open` with the prompt and its request ([`ACTS`]); reads
//!   that don't touch the window (read_file, read_terminal, list_tabs,
//!   describe…) still answer.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::{App, AsyncApp, Entity, EntityId};
use jnana_terminal::{Block, TerminalTab};
use serde_json::{Value, json};

use super::Target;
use super::errors::{AgentError, Code, err};
use super::tools::sleep;

/// The last line of a terminal block whose statement waits for Run anyway.
pub(super) const CONFIRM_LINE: &str = "Run anyway, or Esc to leave it.";
/// The line Esc leaves under it.
const NOT_RUN_LINE: &str = "Not run.";
/// How long a run waits for the user's answer to its confirmation, as for
/// an approval card (`approval_wait_ms` changes it).
const ANSWER_WAIT: Duration = Duration::from_secs(10 * 60);
const POLL: Duration = Duration::from_millis(50);

/// Tools that act in Jnana's window (run, open, edit, show, ask): they don't
/// proceed behind an open confirmation.
pub(super) const ACTS: &[&str] = &[
    "run",
    "run_file",
    "edit_file",
    "open_file",
    "save_file",
    "release_file",
    "table_read",
    "table_query",
    "table_edit",
    "table_mark",
    "table_review",
    "export",
    "explain",
    "dry_run",
    "open_terminal",
    "close_terminal",
    "ask_user",
    "ask_to_run",
    "annotate",
    "bring_to_front",
    "click",
    "show_as",
    "batch",
];

/// A confirmation a run of the agent's stopped at, while it waits.
#[derive(Clone, Debug)]
pub(super) struct Registered {
    /// The request that collects the answer.
    pub request: Option<String>,
    /// The tab's title.
    pub tab: String,
    /// The statement that waits.
    pub statement: String,
    /// A file tab's dialog (a terminal's question is seen live).
    pub file: bool,
}

#[derive(Default)]
struct Prompts(HashMap<EntityId, Registered>);
impl gpui_kit::Global for Prompts {}

pub(super) fn register(tab: EntityId, r: Registered, cx: &mut AsyncApp) {
    cx.update(|cx| {
        cx.default_global::<Prompts>().0.insert(tab, r);
    });
}

pub(super) fn unregister(tab: EntityId, cx: &mut AsyncApp) {
    cx.update(|cx| {
        cx.default_global::<Prompts>().0.remove(&tab);
    });
}

/// Whether request `id` waits on a confirmation its run stopped at.
pub(super) fn request_waits(id: &str, cx: &App) -> bool {
    cx.try_global::<Prompts>().is_some_and(|p| p.0.values().any(|r| r.request.as_deref() == Some(id)))
}

/// The terminal block whose statement waits for Run anyway: the last one
/// ending with Jnana's question.
pub(super) fn confirm_block(blocks: &[Block]) -> Option<&Block> {
    blocks.iter().rev().find(|b| b.lines.last().is_some_and(|l| l.text == CONFIRM_LINE))
}

/// Whether the user left block `b`'s question with Esc.
pub(super) fn left_with_esc(b: &Block) -> bool {
    b.lines.last().is_some_and(|l| l.text == NOT_RUN_LINE)
}

/// The statements of `sql` after `waiting` (the one stopped at), as sent,
/// leaving out any that ran anyway (`ran`: inputs of later blocks).
pub(super) fn not_run_after(sql: &str, engine: jnana_db::Engine, waiting: &str, ran: &[String]) -> Vec<String> {
    let all = jnana_db::sql::split_statements(sql, engine);
    let norm = |s: &str| s.trim().trim_end_matches(';').trim().to_string();
    let w = norm(waiting);
    let Some(at) = all.iter().position(|s| norm(s) == w) else { return Vec::new() };
    let ran: Vec<String> = ran.iter().map(|s| norm(s)).collect();
    all[at + 1..].iter().filter(|s| !ran.contains(&norm(s))).cloned().collect()
}

/// The prompt open in the window of `t`, if any: `{ kind, where, statement,
/// request }` (`kind`: confirm, or approval for the Run it card).
pub(super) fn open_prompt(t: &Target, cx: &App) -> Option<Value> {
    let registered = cx.try_global::<Prompts>();
    if let Some(r) = registered.and_then(|p| p.0.values().find(|r| r.file)) {
        return Some(prompt_json("confirm", &r.tab, Some(&r.statement), r.request.as_deref()));
    }
    let ws = t.startup.read(cx).workspace()?;
    for tab in ws.read(cx).terminal_tabs() {
        let tr = tab.read(cx);
        let id = tab.entity_id();
        if tr.confirming() {
            let r = registered.and_then(|p| p.0.get(&id));
            let statement = confirm_block(tr.blocks()).map(|b| b.input.clone());
            return Some(prompt_json("confirm", &tr.title(), statement.as_deref(), r.and_then(|r| r.request.as_deref())));
        }
        if tr.awaits_approval() {
            let request = super::approval::waiting_request(id, cx);
            return Some(prompt_json("approval", &tr.title(), None, request.as_deref()));
        }
    }
    None
}

fn prompt_json(kind: &str, place: &str, statement: Option<&str>, request: Option<&str>) -> Value {
    json!({ "kind": kind, "where": place, "statement": statement, "request": request })
}

/// `user_prompt_open`: the call doesn't proceed behind the open prompt.
pub(super) fn refusal(prompt: &Value) -> AgentError {
    let place = prompt["where"].as_str().unwrap_or("Jnana");
    let what = match prompt["kind"].as_str() {
        Some("approval") => "the Run it card",
        _ => "Jnana's confirmation (Run anyway, or Esc)",
    };
    let request = prompt["request"].as_str();
    let next = match request {
        Some(r) => format!("wait {{ \"request\": \"{r}\" }}"),
        None => "call again once the user has answered it".to_string(),
    };
    err(Code::UserPromptOpen, format!("{what} waits for the user in {place}; nothing else acts in that window until they answer it"))
        .hint(next.clone())
        .with(json!({ "prompt": prompt, "request": request, "next": next }))
}

/// Whether `tool` (with `args`) must not proceed behind an open prompt: one
/// that acts in the window, called by the agent (a request's own run, which
/// raised the prompt, goes on).
pub(super) fn guarded(tool: &str, args: &Value) -> bool {
    ACTS.contains(&tool) && args.get("_request").is_none()
}

/// `run` stopped at the terminal's question (Run anyway, or Esc): waits
/// for the user's answer (the request answers `needs_user` meanwhile), then
/// says how it went. `out`: the run's answer so far; `sql`: what it sent.
/// Nothing after the statement runs, whatever the user answers.
pub(super) async fn wait_for_confirm(tab: &Entity<TerminalTab>, sql: &str, args: &Value, mut out: Value, cx: &mut AsyncApp) -> Value {
    let (engine, title) = cx.update(|cx| (tab.read(cx).engine(), tab.read(cx).title().to_string()));
    let Some((waiting, block)) = cx.update(|cx| confirm_block(tab.read(cx).blocks()).map(|b| (b.input.clone(), b.id))) else {
        return out;
    };
    let request = args.get("_request").and_then(Value::as_str).map(str::to_string);
    register(tab.entity_id(), Registered { request: request.clone(), tab: title, statement: waiting.clone(), file: false }, cx);
    let wait = args.get("approval_wait_ms").and_then(Value::as_u64).map_or(ANSWER_WAIT, Duration::from_millis);
    let begun = Instant::now();
    while cx.update(|cx| tab.read(cx).confirming()) && begun.elapsed() < wait {
        sleep(cx, POLL).await;
    }
    let unanswered = cx.update(|cx| tab.read(cx).confirming());
    unregister(tab.entity_id(), cx);
    // Run anyway: its statement runs on in the same block.
    while !unanswered && cx.update(|cx| tab.read(cx).is_running()) {
        sleep(cx, POLL).await;
    }
    let since = out["blocks"].as_array().and_then(|b| b.first()).and_then(|b| b["block"].as_u64()).map(|id| id.saturating_sub(1));
    let now = cx.update(|cx| super::tools::read(tab, since, cx));
    let ran: Vec<String> = cx.update(|cx| tab.read(cx).blocks().iter().filter(|b| b.id > block).map(|b| b.input.clone()).collect());
    let esc = cx.update(|cx| tab.read(cx).blocks().iter().find(|b| b.id == block).is_some_and(left_with_esc));
    out["blocks"] = now["blocks"].clone();
    confirm_outcome(&mut out, &waiting, not_run_after(sql, engine, &waiting, &ran), unanswered, esc);
    out
}

/// The answer of a run that stopped at a confirmation: `status` declined
/// (Esc), no_answer (still open after the wait), or the statement's own
/// outcome once confirmed; `confirmation` and `not_run` either way.
pub(super) fn confirm_outcome(out: &mut Value, waiting: &str, not_run: Vec<String>, unanswered: bool, esc: bool) {
    let answer = if unanswered {
        "none"
    } else if esc {
        "esc"
    } else {
        "run_anyway"
    };
    out["confirmation"] = json!({ "statement": waiting, "answer": answer });
    out["not_run"] = json!(not_run);
    let rest = if not_run.is_empty() { String::new() } else { format!(" The {} after it didn't run: call again for them.", if not_run.len() == 1 { "statement" } else { "statements" }) };
    if unanswered {
        out["status"] = json!("no_answer");
        out["message"] = json!(format!("Jnana's question on this statement is still open in the terminal; it hasn't run.{rest}"));
    } else if esc {
        out["status"] = json!("declined");
        out["message"] = json!(format!("The user pressed Esc on Jnana's question: this statement didn't run.{rest}"));
    } else {
        let failed = out["blocks"].as_array().and_then(|bs| bs.iter().find(|b| !b["error"].is_null())).map(|b| b["error"].clone());
        match failed {
            Some(e) => {
                out["status"] = json!("failed");
                out["error"] = e;
            }
            None => out["status"] = json!("confirmed"),
        }
        out["message"] = json!(format!("The user chose Run anyway, and this statement ran.{rest}"));
    }
    if let Some(o) = out.as_object_mut() {
        o.remove("waiting_for_user");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::Engine;

    #[test]
    fn the_statements_after_the_question_are_not_run() {
        let sql = "UPDATE t SET a = 1; DROP TABLE x; SELECT 1;";
        assert_eq!(not_run_after(sql, Engine::Postgres, "DROP TABLE x;", &[]), vec!["SELECT 1;".to_string()]);
        // One the terminal ran anyway isn't listed as not run.
        assert!(not_run_after(sql, Engine::Postgres, "DROP TABLE x", &["SELECT 1;".into()]).is_empty());
        assert!(not_run_after(sql, Engine::Postgres, "SELECT 1", &[]).is_empty());
    }

    #[test]
    fn esc_declines_and_lists_the_rest() {
        let mut out = json!({ "blocks": [], "waiting_for_user": "x" });
        confirm_outcome(&mut out, "DROP TABLE x;", vec!["SELECT 1;".into()], false, true);
        assert_eq!(out["status"], "declined");
        assert_eq!(out["confirmation"]["answer"], "esc");
        assert_eq!(out["not_run"], json!(["SELECT 1;"]));
        assert!(out.get("waiting_for_user").is_none());
    }

    #[test]
    fn run_anyway_reports_the_statement_s_outcome() {
        let mut out = json!({ "blocks": [{ "error": null }] });
        confirm_outcome(&mut out, "DELETE FROM t;", vec![], false, false);
        assert_eq!((out["status"].as_str(), out["confirmation"]["answer"].as_str()), (Some("confirmed"), Some("run_anyway")));
        let mut out = json!({ "blocks": [{ "error": { "code": "db_error" } }] });
        confirm_outcome(&mut out, "DELETE FROM t;", vec![], false, false);
        assert_eq!(out["status"], "failed");
        let mut out = json!({ "blocks": [] });
        confirm_outcome(&mut out, "DELETE FROM t;", vec![], true, false);
        assert_eq!(out["status"], "no_answer");
    }

    #[test]
    fn a_second_call_behind_an_open_prompt_is_refused() {
        // A second tool call while the confirmation modal is open.
        let prompt = prompt_json("confirm", "Terminal 2", Some("DROP TABLE x;"), Some("r4"));
        for tool in ["run_file", "edit_file", "open_file", "table_query", "export", "run"] {
            assert!(guarded(tool, &json!({})), "{tool}");
        }
        for tool in ["read_file", "read_terminal", "list_tabs", "describe", "wait", "stop", "requests"] {
            assert!(!guarded(tool, &json!({})), "{tool} still answers");
        }
        // The request that raised it goes on.
        assert!(!guarded("run", &json!({ "_request": "r4" })));
        let e = refusal(&prompt).to_json();
        assert_eq!(e["code"], "user_prompt_open");
        assert_eq!(e["request"], "r4");
        assert_eq!(e["prompt"]["statement"], "DROP TABLE x;");
        assert_eq!(e["next"], "wait { \"request\": \"r4\" }");
    }
}
