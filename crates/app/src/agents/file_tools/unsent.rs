//! What a file run did not send, said the same to the agent and to the
//! user: the `not_run` list with each statement's why, the tab's matching
//! Activity rows, and the answer for parts still queued or still waiting
//! for the connection. Never a silent or empty answer for what didn't run.
//!
//! Not here: the run's data (`file_run.rs`), the answer for statements that
//! ran (`answer.rs`), or the user's confirmation question (`confirm.rs`).

use gpui_kit::Entity;
use jnana_query::QueryTab;
use serde_json::{Value, json};

use super::file_run::{Asked, FileRun};

/// The `not_run` list of a file run that stopped between or inside its
/// parts (`all.unsent`), each with why; empty when it didn't stop. What
/// ran is never in it. `cause` is [`unsent_cause`]'s, the same one the
/// tab's rows give: after a refusal the first statement not run is the
/// refused one, said as such, never "failed".
pub(super) fn unsent_json(statements: &[String], all: &FileRun, cause: jnana_query::Unsent) -> Vec<Value> {
    use jnana_query::Unsent;
    let Some(from) = all.unsent else { return Vec::new() };
    let timed_out = all.timed_out;
    // In a closed tab a statement still running was sent, and is no less so.
    let ran_ix = |ix: usize| all.ran.iter().any(|r| r.statement == Some(ix) && (r.body != "pending" || all.left.is_some()));
    statements
        .iter()
        .enumerate()
        .skip(from - 1)
        .filter(|(ix, _)| !ran_ix(*ix))
        .enumerate()
        .map(|(i, (ix, s))| {
            let why = match cause {
                _ if all.left.is_some() => super::left::not_sent_why(all.left),
                _ if all.sqlplus.as_ref().is_some_and(|s| s.statement == Some(ix)) => SQLPLUS_WHY,
                _ if all.connecting.is_some() => CONNECTING_AFTER_WHY,
                _ if timed_out => "not sent: the run was still going when wait_ms ended (call run_file again with statement: N)",
                Unsent::Refused if i == 0 => REFUSED_WHY,
                Unsent::Refused => "not sent: an earlier statement was refused, so the file run stopped there",
                Unsent::Failed => "not sent: an earlier statement failed, so the file run stopped there",
                Unsent::Connect => CONNECT_WHY,
                Unsent::Confirmation => "not sent: the file run stopped at a confirmation before its turn",
                Unsent::Stopped | Unsent::StoppedWaiting { .. } => "not sent: the file run was stopped before its turn",
            };
            json!({ "statement": ix + 1, "sql": s, "why": why })
        })
        .collect()
}

/// Lists in the file tab's Activity what [`unsent_json`] tells the agent,
/// so the two accounts name the same statements in the same order. The tab
/// lists what was left of the part it ran; the parts after it were never a
/// run of the tab's, so run_file lists them, in the same rows (keyed by
/// statement, so a row the tab already wrote is replaced, not repeated).
/// A refused statement has the refusal's own row and is not listed again.
/// When wait_ms ended, nothing failed: the statement running goes on and
/// the rows say the agent stopped waiting, never that the run stopped.
pub(super) fn list_unsent_in_tab(file: &Entity<QueryTab>, statements: &[String], all: &FileRun, cx: &mut gpui_kit::App) {
    let Some(from) = all.unsent else { return };
    let total = statements.len();
    if all.timed_out {
        // `from` is the first statement (1-based) of the first part never
        // sent; the part before it is still running.
        let Some(after) = from.checked_sub(2) else { return };
        let running = all.ran.iter().find(|r| r.body == "pending").and_then(|r| r.statement).unwrap_or(after);
        let rest = total.saturating_sub(from - 1);
        file.update(cx, |f, cx| f.list_unsent(after, rest, jnana_query::Unsent::StoppedWaiting { running }, cx));
        return;
    }
    let why = unsent_cause(all, &file.read(cx).not_sent_notes());
    let first = unsent_json(statements, all, why)
        .iter()
        // A refused statement and a SQL*Plus command have rows of their own.
        .find(|v| v["why"] != json!(REFUSED_WHY) && v["why"] != json!(SQLPLUS_WHY))
        .and_then(|v| v["statement"].as_u64())
        .map(|n| n as usize);
    // For Failed, Refused and Confirmation, the first statement not run
    // follows one that ran or was refused, so it is never statement 1: rows
    // list it and the rest. Two exceptions start at statement 1, with
    // nothing run: `Connect` (statement 1's SQL is already on the tab's
    // connect row, `show_driver_problem`; QA run 24d: none were listed) and
    // `Stopped` when the user stopped the run while it waited for its
    // connection (Esc; the tab writes no row for a stop of its own). Rows
    // list statements 2 to the end.
    match (first, why) {
        (Some(1), jnana_query::Unsent::Connect | jnana_query::Unsent::Stopped) => {
            file.update(cx, |f, cx| f.list_unsent(0, total.saturating_sub(1), why, cx));
        }
        (Some(n), _) if n >= 2 => {
            file.update(cx, |f, cx| f.list_unsent(n - 2, total - (n - 1), why, cx));
        }
        _ => {}
    }
}

/// Why a run that stopped (not one whose wait ended) left statements
/// unsent, the same on both sides: [`unsent_json`] tells the agent, the
/// tab's rows tell the user. Each specific cause needs its own evidence:
/// Jnana couldn't connect (nothing ran, and the tab's connect row says
/// so), a statement failed (an error among those that ran, unless the last
/// one ended by a cancel someone asked for), Jnana refused
/// one (the tab's refusal row), or a confirmation stopped it (declined or
/// unanswered). Anything else (a stop by the user, a path not foreseen) is
/// only "stopped", which claims nothing more. QA run 24 found the panel
/// saying "stopped" where the agent was told the true cause; a default
/// naming a cause would be the same error the other way.
pub(super) fn unsent_cause(all: &FileRun, notes: &[jnana_query::NotSentNote]) -> jnana_query::Unsent {
    use jnana_query::Unsent;
    let note = |key: &str| notes.iter().any(|n| n.key == key && !n.not_run);
    if all.left.is_some() {
        Unsent::Stopped
    } else if all.ran.is_empty() && all.error_text.is_some() && note("connect") {
        Unsent::Connect
    } else if all.stopped {
        // Its error is the answer to the cancel, not a failure.
        Unsent::Stopped
    } else if all.sqlplus.is_some() || all.ran.iter().any(|r| r.body == "error") {
        Unsent::Failed
    } else if all.error_text.is_some() && note("refused") {
        Unsent::Refused
    } else if matches!(all.asked, Some(Asked::Declined | Asked::Unanswered)) {
        Unsent::Confirmation
    } else {
        Unsent::Stopped
    }
}

/// The step's last word while a part of its file still waits for the
/// connection; [`super::settle::settle_when_ended`] replaces it once that
/// wait ends.
pub(super) const WAITING_OUTCOME: &str = "waiting for the connection";

/// run_file's answer when wait_ms ended while statements `first..=last`
/// (1-based) still waited for the connection: each listed with that status
/// (never in `not_run`: they may yet run), the run's status and message
/// saying so, never "running".
pub(super) fn connecting_answer(out: &mut Value, statements: &[String], all: &FileRun, first: usize, last: usize) {
    let waiting: Vec<Value> = statements
        .iter()
        .enumerate()
        .take(last)
        .skip(first - 1)
        .map(|(ix, s)| json!({ "statement": ix + 1, "sql": s, "status": "waiting_for_connection", "message": CONNECTING_MESSAGE }))
        .collect();
    if let Some(ss) = out["statements"].as_array_mut() {
        ss.extend(waiting);
    }
    let which = if first == last { format!("statement {first} hasn't") } else { format!("statements {first} to {last} haven't") };
    let them = if first == last { "it" } else { "them" };
    let after = if out.get("not_run").is_some() { " The statements in not_run won't be sent by this call: call run_file again for them once the connection is open." } else { "" };
    out["status"] = json!("waiting_for_connection");
    out["running"] = json!(false);
    out["nothing_sent"] = json!(!all.ran.iter().any(|r| r.body != "pending"));
    out["waiting_for_connection"] = json!({ "first": first, "last": last });
    out["message"] = json!(format!(
        "wait_ms ended while Jnana was still waiting for a connection (connecting, or every one is busy), so {which} started: nothing of {them} has been sent. It runs once there is one, unless the connect fails or the user stops waiting; the tab shows which.{after}"
    ));
}

/// When wait_ms ended inside a part, the statements after the slow one in
/// that part: never "not run" (they run once it finishes), each said as
/// such. Empty when the wait didn't end inside a part.
pub(super) fn still_to_run(statements: &[String], all: &FileRun) -> Vec<Value> {
    let Some(end) = all.part_end.filter(|_| all.timed_out) else { return Vec::new() };
    // The slow one is the last the tab has a receipt for (running or done).
    let Some(slow) = all.ran.iter().filter_map(|r| r.statement).max() else { return Vec::new() };
    statements
        .iter()
        .enumerate()
        .take(end)
        .skip(slow + 1)
        .map(|(ix, s)| {
            json!({
                "statement": ix + 1,
                "sql": s,
                "status": "queued",
                "message": format!("Not sent yet: it runs when statement {} finishes (this part of the file continues).", slow + 1),
            })
        })
        .collect()
}

/// Each statement's `why` in `not_run` when the file's connection
/// couldn't be opened: nothing of the run reached a server.
pub(super) const CONNECT_WHY: &str = "not sent: Jnana couldn't connect, so nothing in this run was sent";

/// Each `why` in `not_run` for the parts after one still waiting for its
/// connection when wait_ms ended: this call sends none of them.
pub(super) const CONNECTING_AFTER_WHY: &str = "not sent: wait_ms ended while an earlier part of the file was still waiting for the connection, so this call sends nothing after it (call run_file again with statement: N once the connection is open)";

/// Each statement of the part still waiting for its connection when
/// wait_ms ended, in `statements` (never `not_run`: it may yet run).
const CONNECTING_MESSAGE: &str = "Not started: Jnana is still waiting for a connection, and nothing of it has been sent. It runs once there is one, unless the connect fails or the user stops waiting.";

/// A SQL*Plus command's own `why` in `not_run`.
const SQLPLUS_WHY: &str = "not sent: a SQL*Plus command, not SQL (see error in this answer)";

/// The refused statement's own `why` in `not_run`.
pub(super) const REFUSED_WHY: &str = "not sent: Jnana refused this statement (see error and the messages array in this answer), so nothing of it reached the server";
