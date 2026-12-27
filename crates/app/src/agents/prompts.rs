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
use jnana_terminal::TerminalTab;
use serde_json::{Value, json};

use super::Target;
use super::errors::{AgentError, Code, err};
use super::tools::sleep;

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
    "move_file",
    "rename_file",
    "table_read",
    "table_query",
    "table_edit",
    "table_mark",
    "table_commit",
    "table_rollback",
    "export",
    "explain",
    "open_terminal",
    "close_terminal",
    "rename_terminal",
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
    /// The connection the statement waits on (phase 15: a merge waits
    /// while an agent's question is open there).
    pub connection: Option<uuid::Uuid>,
}

/// The connections an agent's run waits on for the user's answer: a
/// confirmation (Run anyway, a file's dialog) here, or an approval card.
pub(super) fn waiting_connections(cx: &App) -> Vec<uuid::Uuid> {
    let mut out: Vec<uuid::Uuid> = cx.try_global::<Prompts>().map(|p| p.0.values().filter_map(|r| r.connection).collect()).unwrap_or_default();
    out.extend(super::approval::waiting_connections(cx));
    out.sort();
    out.dedup();
    out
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

/// The prompt open in the window of `t`, if any: `{ kind, where, statement,
/// request }` (`kind`: confirm, or approval for the Run it card).
pub(super) fn open_prompt(t: &Target, cx: &App) -> Option<Value> {
    let registered = cx.try_global::<Prompts>();
    // Any question a run of an agent waits on (a file tab's, a terminal's
    // Run anyway), in any tab of the window: nothing else acts behind it.
    if let Some(r) = registered.and_then(|p| p.0.values().find(|r| r.file).or_else(|| p.0.values().next())) {
        return Some(prompt_json("confirm", &r.tab, Some(&r.statement), r.request.as_deref()));
    }
    let ws = t.startup.read(cx).workspace()?;
    // A file tab's confirmation, the user's own Run script's included.
    for tab in ws.read(cx).query_tabs() {
        if let Some(c) = tab.read(cx).confirming() {
            let r = registered.and_then(|p| p.0.get(&tab.entity_id()));
            return Some(prompt_json("confirm", &tab.read(cx).title(), Some(&c.sql), r.and_then(|r| r.request.as_deref())));
        }
    }
    for tab in ws.read(cx).terminal_tabs() {
        let tr = tab.read(cx);
        let id = tab.entity_id();
        if let Some((_, statement, _)) = tr.pending_confirm() {
            let r = registered.and_then(|p| p.0.get(&id));
            return Some(prompt_json("confirm", &tr.title(), Some(&statement), r.and_then(|r| r.request.as_deref())));
        }
        // Live QA D3: a write held by the user's open transaction has no
        // card, so it blocks nothing: reads run at once (in that
        // transaction); a second write is refused by `approve` itself.
        if tr.awaits_approval() && !tr.holds_write() {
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
        Some("approval") => "the Allow card",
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
pub(super) async fn wait_for_confirm(tab: &Entity<TerminalTab>, args: &Value, mut out: Value, cx: &mut AsyncApp) -> Value {
    let title = cx.update(|cx| tab.read(cx).title().to_string());
    // The terminal stopped the rest of the input there: never resumed.
    let Some((block, waiting, not_run)) = cx.update(|cx| tab.read(cx).pending_confirm()) else {
        return out;
    };
    let request = args.get("_request").and_then(Value::as_str).map(str::to_string);
    let connection = cx.update(|cx| tab.read(cx).connection());
    register(tab.entity_id(), Registered { request: request.clone(), tab: title, statement: waiting.clone(), file: false, connection: Some(connection) }, cx);
    let wait = args.get("approval_wait_ms").and_then(Value::as_u64).map_or(ANSWER_WAIT, Duration::from_millis);
    let begun = Instant::now();
    while cx.update(|cx| tab.read(cx).confirming()) && begun.elapsed() < wait {
        sleep(cx, POLL).await;
    }
    let unanswered = cx.update(|cx| tab.read(cx).confirming());
    unregister(tab.entity_id(), cx);
    if let Some(gone) = cx.update(|cx| super::closing::gone_since(connection, begun, cx)) {
        out["status"] = json!("not_run");
        out["message"] = json!(format!("The statement did not run: {}. It won't run later.", gone.why()));
        out["not_run"] = json!([waiting]);
        return out;
    }
    // Run anyway: its statement runs on in the same block.
    while !unanswered && cx.update(|cx| tab.read(cx).is_running()) {
        sleep(cx, POLL).await;
    }
    let since = out["blocks"].as_array().and_then(|b| b.first()).and_then(|b| b["block"].as_u64()).map(|id| id.saturating_sub(1));
    let now = cx.update(|cx| super::tools::read(tab, since, cx));
    let (answer, by) = cx.update(|cx| (tab.read(cx).confirm_answer(block), tab.read(cx).confirm_by(block)));
    out["blocks"] = now["blocks"].clone();
    confirm_outcome(&mut out, &waiting, not_run, unanswered, answer, by);
    out
}

/// How the question was answered, in the agents' words.
fn by_word(by: jnana_terminal::ConfirmBy) -> &'static str {
    match by {
        jnana_terminal::ConfirmBy::Click => "button",
        jnana_terminal::ConfirmBy::Key => "key",
        jnana_terminal::ConfirmBy::Esc => "esc",
        jnana_terminal::ConfirmBy::OtherRun => "other_run",
        jnana_terminal::ConfirmBy::Agent => "agent",
    }
}

/// The answer of a run that stopped at a confirmation: `status` declined
/// (Esc, or the question was left), no_answer (still open after the wait),
/// or the statement's own outcome once Run anyway ran it; `confirmation`
/// (with `by`, how it was answered) and `not_run` either way. Only a
/// recorded Run anyway reads as run_anyway (terminal-owner's audit: a
/// question closed by another run read as run_anyway).
pub(super) fn confirm_outcome(out: &mut Value, waiting: &str, not_run: Vec<String>, unanswered: bool, answer: Option<jnana_terminal::ConfirmAnswer>, by: Option<jnana_terminal::ConfirmBy>) {
    use jnana_terminal::{ConfirmAnswer, ConfirmBy};
    let word = match (unanswered, answer) {
        (true, _) => "none",
        (false, Some(ConfirmAnswer::RunAnyway)) => "run_anyway",
        // Cancel, by its button, Enter on it or Esc (`by` says which):
        // never "esc" for a click (Phase 18 QA, bug 7).
        (false, Some(ConfirmAnswer::Esc)) => "cancel",
        (false, None) => "left",
    };
    out["confirmation"] = json!({ "statement": waiting, "answer": word, "by": by.map(by_word) });
    out["not_run"] = json!(not_run);
    let rest = if not_run.is_empty() { String::new() } else { if not_run.len() == 1 { " The statement after it didn't run: call again for it.".to_string() } else { format!(" The {} statements after it didn't run: call again for them.", not_run.len()) } };
    if unanswered {
        out["status"] = json!("no_answer");
        out["message"] = json!(format!("Jnana's question on this statement is still open in the terminal; it hasn't run.{rest}"));
    } else if word == "cancel" || word == "left" {
        out["status"] = json!("declined");
        let how = match (word, by) {
            ("left", _) => "Jnana's question closed without an answer",
            (_, Some(ConfirmBy::OtherRun)) => "The user ran something else while Jnana asked, which left the question",
            (_, Some(ConfirmBy::Agent)) => "Your stop left Jnana's question",
            (_, Some(ConfirmBy::Click)) => "The user chose Cancel on Jnana's question",
            _ => "The user pressed Esc on Jnana's question",
        };
        out["message"] = json!(format!("{how}: this statement didn't run.{rest}"));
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
    super::tools::split_names(out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esc_declines_and_lists_the_rest() {
        let mut out = json!({ "blocks": [], "waiting_for_user": "x" });
        use jnana_terminal::{ConfirmAnswer, ConfirmBy};
        confirm_outcome(&mut out, "DROP TABLE x;", vec!["SELECT 1;".into()], false, Some(ConfirmAnswer::Esc), Some(ConfirmBy::Esc));
        assert_eq!(out["status"], "declined");
        assert_eq!(out["confirmation"]["answer"], "cancel");
        assert_eq!(out["confirmation"]["by"], "esc");
        assert_eq!(out["not_run"], json!(["SELECT 1;"]));
        assert!(out.get("waiting_for_user").is_none());
        let mut out = json!({ "blocks": [] });
        confirm_outcome(&mut out, "DELETE FROM t;", vec![], false, Some(ConfirmAnswer::Esc), Some(ConfirmBy::Click));
        assert_eq!((out["status"].as_str(), out["confirmation"]["answer"].as_str(), out["confirmation"]["by"].as_str()), (Some("declined"), Some("cancel"), Some("button")), "a click on Cancel is never esc");
        // Left by another run: never run_anyway.
        let mut out = json!({ "blocks": [] });
        confirm_outcome(&mut out, "DROP TABLE x;", vec![], false, Some(ConfirmAnswer::Esc), Some(ConfirmBy::OtherRun));
        assert_eq!((out["status"].as_str(), out["confirmation"]["by"].as_str()), (Some("declined"), Some("other_run")));
        let mut out = json!({ "blocks": [] });
        confirm_outcome(&mut out, "DROP TABLE x;", vec![], false, None, None);
        assert_eq!((out["status"].as_str(), out["confirmation"]["answer"].as_str()), (Some("declined"), Some("left")));
    }

    #[test]
    fn run_anyway_reports_the_statement_s_outcome() {
        use jnana_terminal::{ConfirmAnswer, ConfirmBy};
        let mut out = json!({ "blocks": [{ "error": null }] });
        confirm_outcome(&mut out, "DELETE FROM t;", vec![], false, Some(ConfirmAnswer::RunAnyway), Some(ConfirmBy::Click));
        assert_eq!((out["status"].as_str(), out["confirmation"]["answer"].as_str()), (Some("confirmed"), Some("run_anyway")));
        let mut out = json!({ "blocks": [{ "error": { "code": "db_error" } }] });
        confirm_outcome(&mut out, "DELETE FROM t;", vec![], false, Some(ConfirmAnswer::RunAnyway), Some(ConfirmBy::Key));
        assert_eq!(out["status"], "failed");
        let mut out = json!({ "blocks": [] });
        confirm_outcome(&mut out, "DELETE FROM t;", vec![], true, None, None);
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
