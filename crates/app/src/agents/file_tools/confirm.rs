//! Everything a file run asks the user, and what the agent is told of the
//! answer. Two questions: the tab's own (no WHERE, DROP, TRUNCATE, a
//! statement that commits by itself: which statement the gate would ask
//! about, the reasons sent with a statement as already answered, what
//! `run_file` says of a statement that needed a confirmation), and the one
//! approval card that covers a file's writes (the
//! agent's reply when it ended without running anything). The agent never
//! applies what the user is asked to decide.
//!
//! Not here: waiting for the tab's answer while a run is in flight
//! (`segments.rs`), or the run that follows an approval (`run_file.rs`).

use std::time::Duration;

use gpui_kit::{AsyncApp, Entity};
use jnana_query::QueryTab;
use serde_json::{Value, json};

use super::file_run::Asked;
use super::left::TAB_CLOSED_WHY;
use crate::agents::tools::sleep;
use super::{begin_step, file_connection_gone, finish, name_of};
use crate::agent_steps::AgentState;
use crate::agents::errors::{AgentError, Code, err};
use crate::agents::{ClientId, Hub, Target};

/// The writes of a file run wait for the user's Run it on the approval
/// card in the agent's terminal on the file's connection: approved, no
/// card shown, or stopped with the answer (declined, no answer, cancelled; nothing ran).
#[allow(clippy::too_many_arguments)]
pub(super) async fn approve_file_writes(
    client: ClientId,
    file: &Entity<QueryTab>,
    writes: &[&str],
    engine: jnana_db::Engine,
    reason: &str,
    args: &Value,
    t: &Target,
    cx: &mut AsyncApp,
) -> Result<FileApproval, AgentError> {
    let connection = cx.update(|cx| file.read(cx).connection(cx)).ok_or_else(file_connection_gone)?;
    let terminal = cx.update(|cx| Hub::global(cx).read(cx).session_terminals_on(client, connection, cx).into_iter().next());
    let Some(terminal) = terminal else {
        return Err(err(Code::NeedsUser, "this file writes, and a write from a file waits for the user's Run it on the approval card in your terminal on this connection; you have none open")
            .hint("open_terminal on this connection, then call run_file again (or run the writes there with run)"));
    };
    let sql = writes.iter().map(|w| terminated_for(w, engine)).collect::<Vec<_>>().join("\n");
    let mut a = args.clone();
    a["_file_writes"] = json!(true);
    // The card answers the writes alone: Jnana's own questions never apply
    // to an agent's statement, so the file tab asks none.
    // The card is in the terminal: closing the file's tab meanwhile takes it
    // back, so the user is never asked to run what no longer can.
    let _watch = {
        let (file, terminal, t) = (file.clone(), terminal.clone(), t.startup.clone());
        cx.spawn(async move |cx| {
            loop {
                sleep(cx, Duration::from_millis(100)).await;
                let withdrawn = cx.update(|cx| {
                    let closed = t.read(cx).workspace().is_some_and(|w| !w.read(cx).shared_files(cx).contains(&file));
                    closed && crate::agents::cancel_approvals(&terminal, TAB_CLOSED_WHY, cx).is_some()
                });
                if withdrawn {
                    break;
                }
            }
        })
    };
    Ok(match crate::agents::approval::approve(client, &a, &terminal, &sql, reason, t, cx).await? {
        crate::agents::approval::Approval::Stopped(reply) => FileApproval::Stopped(reply),
        crate::agents::approval::Approval::Approved { kind, always_since, .. } => FileApproval::Approved { kind, always_since },
        crate::agents::approval::Approval::NotNeeded => FileApproval::NoCard,
        // The user's Always allow for this kind: no card.
        crate::agents::approval::Approval::AlwaysAllowed { kind, since, .. } => FileApproval::AlwaysAllowed { kind, since },
    })
}

/// One statement of a file as answers list it: its number (1-based), its
/// SQL and its kind of write (null for a read or one with no kind).
pub(super) fn statement_json(n: usize, sql: &str, engine: jnana_db::Engine) -> Value {
    json!({
        "statement": n,
        "sql": sql.trim(),
        "kind": jnana_db::AllowKind::of_script(sql, engine).map(jnana_db::AllowKind::word),
    })
}

/// run_file's answer when its card ended without running anything (Don't
/// run, no answer, cancelled): a step of its own in Activity, every
/// chosen statement listed as not run (one entry each), and which ones the
/// card covered (live Oracle retest: step null, one joined string, the
/// count missing).
pub(super) fn file_stopped(client: ClientId, args: &Value, file: &Entity<QueryTab>, mut reply: Value, covered: &[Value], chosen: Vec<Value>, reason: &str, cx: &mut AsyncApp) -> Value {
    let name = cx.update(|cx| name_of(file, cx));
    let status = reply["status"].as_str().unwrap_or("stopped").to_string();
    let outcome = match status.as_str() {
        "declined" => "not run: the user chose Deny",
        "no_answer" => "not run: no answer",
        _ => "not run",
    };
    if let Ok((step, ix)) = begin_step(client, file, &format!("Asked to run {name}"), reason, "asked the user on the approval card.", AgentState::Idle, cx) {
        crate::agents::record::claim_file(args, file, ix, cx);
        finish(file, ix, Some(outcome.into()), cx);
        reply["step"] = json!(step);
    }
    let numbers: Vec<String> = covered.iter().filter_map(|c| c["statement"].as_u64()).map(|n| n.to_string()).collect();
    let card = match numbers.len() {
        0 => String::new(),
        1 => format!("The card covered statement {}. ", numbers[0]),
        _ => format!("One card covered statements {} together. ", numbers.join(", ")),
    };
    if status == "declined" {
        reply["message"] = json!(format!(
            "{card}The user chose Deny, so none of the {} statement{} you asked for ran (see not_run). Nothing was written.",
            chosen.len(),
            if chosen.len() == 1 { "" } else { "s" }
        ));
    }
    reply["card_covered"] = json!(covered);
    reply["not_run"] = json!(chosen);
    reply["file"] = json!(file.entity_id().as_u64());
    reply
}

/// How a file's writes were approved before the run.
pub(super) enum FileApproval {
    /// The user's Allow on the card. `kind`: the writes' kind;
    /// `always_since`: the card's Always allow, chosen.
    Approved { kind: Option<jnana_db::AllowKind>, always_since: Option<String> },
    /// No card was shown (nothing to ask about).
    NoCard,
    /// No card: the user always allows this kind of write here.
    AlwaysAllowed { kind: jnana_db::AllowKind, since: String },
    /// Declined or not answered: the agent's reply, nothing ran.
    Stopped(Value),
}

/// A statement as the approval card shows it: ended (`;`, or a PL/SQL
/// block's `/` line on Oracle).
pub(super) fn terminated_for(stmt: &str, engine: jnana_db::Engine) -> String {
    let s = stmt.trim_end();
    if engine == jnana_db::Engine::Oracle && crate::agents::check_tools::procedural_kind(s, engine).is_some() {
        format!("{s}\n/")
    } else {
        crate::agents::object_tools::terminated(s)
    }
}

/// What [`jnana_db::gate::reasons_on`] needs to know of the server, from the
/// profile's mark.
pub(in crate::agents) fn server_kind(mark: Option<jnana_db::EngineMark>) -> &'static str {
    if mark == Some(jnana_db::EngineMark::MariaDb) { "MariaDB" } else { "" }
}

/// The first of `statements` (index) that the tab's gate asks about before
/// it runs (no WHERE, DROP or TRUNCATE, one that commits by itself), as the
/// gate folds the transaction through them.
pub(in crate::agents) fn first_confirm(statements: &[String], engine: jnana_db::Engine, version: &str, mode: jnana_db::gate::Mode, prefs: jnana_db::gate::GatePrefs, state: jnana_db::gate::GateState) -> Option<(usize, Vec<jnana_db::Reason>)> {
    (0..statements.len()).find_map(|i| match jnana_db::gate::evaluate(mode, engine, prefs, state, jnana_db::gate::Source::Typed, &statements[..=i], "") {
        jnana_db::gate::Verdict::Confirm(reasons) => Some((i, jnana_db::gate::reasons_on(reasons, &statements[..=i], version))).filter(|(_, r)| !r.is_empty()),
        _ => None,
    })
}

/// What run_file says when no question was asked: Jnana's own questions
/// never apply to an agent's statement.
pub(super) const NOT_ASKED: &str = "Jnana's own questions (no WHERE, TRUNCATE, a statement that commits by itself) never stop your statements: the write card or Always allow writes decides.";

/// Every reason the file tab's gate could ask about `stmt`, whatever the
/// transaction and switches then: sent with the statement as already
/// answered, so no question opens for an agent's statement.
pub(super) fn possible_reasons(stmt: &str, engine: jnana_db::Engine, version: &str) -> Vec<jnana_db::Reason> {
    let mut reasons = Vec::new();
    if let Some((verb, table)) = jnana_db::gate::unbounded_write_on(stmt, engine) {
        reasons.push(jnana_db::Reason::UnboundedWrite { verb, table });
    }
    if let Some(verb) = jnana_db::gate::takes_effect_at_once(stmt, engine) {
        reasons.push(jnana_db::Reason::ImplicitCommit { verb, engine });
    }
    jnana_db::gate::reasons_on(reasons, &[stmt.to_string()], version)
}

/// How long a file run waits for the user's answer to the tab's
/// confirmation, as for an approval card.
pub(super) const CONFIRM_WAIT: Duration = Duration::from_secs(10 * 60);

/// `run_file`'s answer when statement `k` (1-based) needed the tab's
/// confirmation: `confirmation` (the statement, the user's answer), the
/// statements after it (`not_run`: they never run unless the agent calls
/// again), and `status` declined or no_answer when it didn't run.
pub(super) fn file_confirm_outcome(out: &mut Value, k: usize, sql: &str, asked: Option<Asked>, k_ran: bool, mut not_run: Vec<String>) {
    // What the answer says is what happened: a statement that ran is never
    // in not_run, and a question that never opened isn't "not reached"
    // when the statement ran anyway.
    let answer = match (asked, k_ran) {
        (Some(Asked::Confirmed), _) => "run_anyway",
        (Some(Asked::Declined), _) => "cancel",
        (Some(Asked::Unanswered), _) => "none",
        (Some(Asked::OnCard), _) => "approved_on_card",
        (None, true) => "not_asked",
        // An earlier statement stopped the file: it was never asked.
        (None, false) => "not_reached",
    };
    // Each not_run with why (explore-pg trace: bare strings, though the
    // description promises why).
    let after = match asked {
        Some(Asked::OnCard | Asked::Confirmed) | None if k_ran => "after the statement Jnana asks about: the file run stops there, so it didn't run (call run_file again with statement: N)",
        None => "an earlier statement stopped the file run before it",
        _ => "after the statement Jnana asked about: a question stops the file run, whatever the answer",
    };
    let mut not_run: Vec<Value> = not_run.drain(..).map(|s| json!({ "sql": s, "why": after })).collect();
    if !k_ran && !matches!(asked, Some(Asked::Confirmed | Asked::OnCard)) {
        let why = match asked {
            Some(Asked::Declined) => "Jnana asked the user about it and they cancelled",
            Some(Asked::Unanswered) => "Jnana's question on it is still open",
            _ => "an earlier statement stopped the file run before it",
        };
        not_run.insert(0, json!({ "statement": k, "sql": sql, "why": why }));
    }
    let by = match asked {
        Some(Asked::Confirmed | Asked::Declined | Asked::Unanswered) => json!("dialog"),
        Some(Asked::OnCard) => json!("card"),
        None => Value::Null,
    };
    out["confirmation"] = json!({ "statement": k, "sql": sql, "answer": answer, "by": by });
    if asked.is_none() && k_ran {
        out["confirmation"]["note"] = json!("Jnana expected to ask the user about this statement, but the file tab ran it without a question.");
    }
    let rest = if not_run.is_empty() { String::new() } else { " The statements in not_run didn't run: call run_file again for them (statement: N).".to_string() };
    match asked {
        Some(Asked::Declined) => {
            out["status"] = json!("declined");
            out["message"] = json!(format!("Statement {k} needed the user's confirmation, and they cancelled it.{rest}"));
        }
        Some(Asked::Unanswered) => {
            out["status"] = json!("no_answer");
            out["message"] = json!(format!("Statement {k} waits for the user's confirmation in Jnana; it hasn't run.{rest}"));
        }
        Some(Asked::Confirmed) => {
            out["confirmed"] = json!(true);
            if !rest.is_empty() {
                out["message"] = json!(format!("The user confirmed statement {k}, and it ran.{rest}"));
            }
        }
        Some(Asked::OnCard) => {
            out["confirmed"] = json!(true);
            out["message"] = json!(format!("The user approved statement {k} on the approval card, which showed Jnana's question, and it ran.{rest}"));
        }
        None => {}
    }
    out["not_run"] = json!(not_run);
}
