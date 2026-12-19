//! The agent's COMMIT: held for the user under Confirm commits, or sent by
//! Jnana under the agent's Always allow, and what the agent is told either way.

use std::time::Instant;

use gpui_kit::{App, AppContext as _, AsyncApp, Entity};
use jnana_connections::ConnectionRegistry;
use jnana_terminal::TerminalTab;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{OPEN_TIMEOUT, POLL, since_word, sleep, transaction_of};
use crate::agents::Target;
use crate::agents::errors::{AgentError, Code, err};

/// The agent's held COMMIT under its commits' Always allow: the tab's own
/// automatic commit (its block tagged "Always allowed", the line
/// "Committed automatically · Always allow for …"). When the tab won't
/// (your writes are in it too, a failed transaction, running), it waits
/// for the user like any held COMMIT.
/// `asked`: the agent sent this COMMIT itself (held, then sent under its
/// allowance, even for a transaction it began with BEGIN: the line says
/// "Committed · Always allow for …", ended_by agent). Otherwise Jnana's
/// automatic commit (never a BEGIN transaction; ended_by jnana).
pub(in crate::agents) async fn commit_now(tab: &Entity<TerminalTab>, commit: &str, agent: &str, since: &str, step: Option<u32>, asked: bool, t: &Target, cx: &mut AsyncApp) -> Value {
    cx.update(|cx| crate::agents::allow::sync_tab(tab, cx));
    let started = cx
        .update_window(t.window, |_, window, cx| {
            tab.update(cx, |tab, cx| if asked { tab.commit_for_agent(step, window, cx) } else { tab.commit_automatically(step, window, cx) })
        })
        .is_ok_and(|a| a != jnana_terminal::AutoCommit::No);
    let connection = cx.update(|cx| tab.read(cx).connection());
    if !started {
        let txn = cx.update(|cx| transaction_of(tab.read(cx).session_key(), connection, cx));
        let mut held = held_commit_answer(commit, txn);
        // Nothing open: nothing to commit, and nothing to wait for (P20-7).
        if held["commit"]["status"] != json!("waits_for_user") {
            return held;
        }
        held["commit"]["message"] = json!(format!(
            "Your commits are always allowed here, but this transaction can't commit by itself (it holds the user's writes too, or it failed), so your {commit} wasn't run: it waits for the user's Commit or Roll back. Call wait_transaction."
        ));
        return held;
    }
    // Until the COMMIT ran (after the run in progress, if any).
    let begun = Instant::now();
    while cx.update(|cx| tab.read(cx).is_running() || tab.read(cx).auto_commit_pending()) && begun.elapsed() < OPEN_TIMEOUT {
        sleep(cx, POLL).await;
    }
    let txn = cx.update(|cx| transaction_of(tab.read(cx).session_key(), connection, cx));
    let committed = txn.is_none();
    let (status, ended_by, said) = if asked {
        ("committed", "agent", format!("Your {commit} ran without asking: the user chose Always allow {agent}'s writes on this connection ({}), which carries their commit. The terminal says \"Committed · Always allow for {agent}\".", since_word(since)))
    } else {
        // Credited to Jnana (explore-pg trace: it quoted the COMMIT block's
        // reason as if the agent had sent it).
        ("committed_automatically", "jnana", format!("Jnana committed it, under Always allow {agent}'s writes on this connection ({}), which carries their commit: you didn't send a COMMIT, and the user wasn't asked. Your writes are saved.", since_word(since)))
    };
    let mut v = json!({
        "commit": {
            "status": if committed { status } else { "failed" },
            "by": "always_allow",
            "ended_by": if committed { Some(ended_by) } else { None },
            "message": if committed { said } else { "The COMMIT didn't end the transaction; it is still open and waits for the user.".to_string() },
        },
    });
    v["transaction"] = txn.unwrap_or_else(|| json!({ "open": false, "ended": "committed", "ended_by": ended_by, "by": "always_allow" }));
    if committed && !asked {
        cx.update(|cx| note_jnana_commit(tab, connection, agent, step, &v, cx));
    }
    v
}

/// Jnana's automatic COMMIT, on the agent's thread in the log (canvas
/// agent activity, Spec (a)): what it committed, why it didn't ask, and
/// what the agent was told.
pub(in crate::agents) fn note_jnana_commit(tab: &Entity<TerminalTab>, connection: Uuid, agent: &str, step: Option<u32>, answer: &Value, cx: &mut App) {
    let steps = crate::agent_steps::AgentSteps::global(cx);
    let name = step.and_then(|n| {
        let s = steps.read(cx);
        s.step_entry(connection, n).and_then(|ix| s.entries(connection).get(ix)).and_then(|e| e.name.clone())
    });
    let conn = ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
    let block = tab.read(cx).blocks().last().map(|b| b.id);
    let entry = crate::agent_steps::Entry {
        by: jnana_terminal::RunBy::Jnana,
        title: name.map_or_else(|| "Committed the open transaction".to_string(), |n| format!("Committed “{n}”")),
        tab: Some(tab.downgrade()),
        block,
        outcome: Some("committed automatically".into()),
        ..Default::default()
    };
    let told = crate::agent_steps::Told {
        // C2: the agent's Autocommit is on, and its write was allowed (a
        // write allowed carries its commit, 16 Dec).
        sub: format!("Committed at once: {agent}’s Autocommit is on, and its write on {conn} was allowed, which carries its commit."),
        answer: answer["commit"].to_string(),
        at: chrono::Local::now(),
        failed: false,
    };
    steps.update(cx, |s, cx| {
        s.push_told(connection, entry, told, cx);
    });
}

/// The gate's first question about the agent's `sql` in terminal `tab`
/// (what the terminal would stop at), for the approval card to show.
pub(in crate::agents) fn terminal_question(tab: &Entity<TerminalTab>, sql: &str, cx: &App) -> Option<Vec<jnana_db::Reason>> {
    let t = tab.read(cx);
    let engine = t.engine();
    let registry = ConnectionRegistry::global(cx).read(cx);
    let mode = jnana_db::gate::Mode::of(registry.profile(t.connection())?);
    let state = match t.session_key().and_then(|k| registry.txn(k)) {
        Some(x) => jnana_db::gate::GateState { epoch: x.epoch, txn: Some(x.id), open: Some((x.writes.len(), x.uncounted())) },
        None => jnana_db::gate::GateState::idle(jnana_db::Epoch::FIRST),
    };
    let statements = jnana_db::sql::split_statements(sql, engine);
    crate::agents::file_tools::first_confirm(&statements, engine, mode, jnana_db::gate::prefs(), state).map(|(_, r)| r)
}

/// Whether the agent's COMMIT waits for the user: only when it would end
/// the user's own open transaction (`users_open`, not one the agent began
/// or this input begins: `own`). A write allowed carries its commit, so
/// the agent's COMMIT of its own writes never asks (16 Dec).
pub(in crate::agents) fn holds_agents_commit(users_open: bool, own: bool) -> bool {
    users_open && !own
}

/// The agent's COMMIT under Confirm commits.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::agents) enum HeldCommit {
    /// None in its input.
    None,
    /// At the end: what runs without it, and the COMMIT itself.
    AtEnd { rest: String, commit: String },
    /// Before other statements: the run is refused.
    InMiddle(String),
}

/// Finds the agent's COMMIT (or END) statements in `sql`.
pub(in crate::agents) fn hold_commit(sql: &str, engine: jnana_db::Engine) -> HeldCommit {
    let ranges = jnana_db::sql::split_with_ranges(sql, engine);
    let stmts: Vec<(std::ops::Range<usize>, &str)> = ranges.into_iter().filter_map(|r| sql.get(r.clone()).map(|s| (r, s))).filter(|(_, s)| !s.trim().is_empty()).collect();
    let is_commit = |s: &str| jnana_db::AllowKind::is_commit(s, engine);
    let Some(first) = stmts.iter().position(|(_, s)| is_commit(s)) else { return HeldCommit::None };
    // Only COMMITs from the first one on: they are held together.
    if stmts[first..].iter().all(|(_, s)| is_commit(s)) {
        let cut = stmts[first].0.start;
        let commit = stmts[first..].iter().map(|(_, s)| s.trim()).collect::<Vec<_>>().join("; ");
        return HeldCommit::AtEnd { rest: sql[..cut].trim_end().to_string(), commit };
    }
    HeldCommit::InMiddle(stmts[first].1.trim().to_string())
}

/// Whether the agent's COMMIT in `sql` ends its own transaction (the
/// user's decision, 13 Dec): the open one is the agent's (`own_open`), or
/// none is open and `sql` begins one itself (`BEGIN; …; COMMIT;`).
pub(in crate::agents) fn agents_own_commit(own_open: bool, open: bool, sql: &str, engine: jnana_db::Engine) -> bool {
    own_open || (!open && jnana_terminal::TerminalTab::input_begins_txn(sql, engine))
}

/// The refusal of a COMMIT before other statements under Confirm commits.
pub(in crate::agents) fn commit_in_middle(commit: &str, agent: &str) -> AgentError {
    err(
        Code::NeedsUser,
        format!("Confirm commits is on for this connection, so your {commit} isn't run: the user commits with the Commit bar. Nothing ran."),
    )
    .hint(format!("The open transaction is the user's, so {agent} can't commit it: send the statements before the COMMIT on their own, then call wait_transaction for the user's Commit."))
}

/// The answer part for a COMMIT that Confirm commits held. With no
/// transaction open (QA P20-7: Jnana's Autocommit had already committed
/// the agent's write) there is nothing to wait for: it says so, and never
/// sends the agent to wait_transaction on nothing.
pub(in crate::agents) fn held_commit_answer(commit: &str, transaction: Option<Value>) -> Value {
    let Some(transaction) = transaction.filter(|t| t.get("open").and_then(Value::as_bool) != Some(false)) else { return nothing_to_commit(commit) };
    let transaction = Some(transaction);
    let mut v = json!({
        "commit": {
            "status": "waits_for_user",
            "message": format!("Confirm commits is on for this connection, so your {commit} wasn't run: the transaction waits for the user's Commit or Roll back. Call wait_transaction to hear how it ends."),
            "next": "wait_transaction",
        },
        "not_run": [commit],
    });
    if let Some(txn) = transaction {
        v["transaction"] = txn;
    }
    v
}

/// A COMMIT with no transaction open: nothing to commit, so Jnana didn't
/// send it. What ran before already ended (Jnana's Autocommit committed
/// it, or it was committed or rolled back); the blocks say which.
fn nothing_to_commit(commit: &str) -> Value {
    json!({
        "commit": {
            "status": "nothing_to_commit",
            "message": format!("No transaction is open on this connection, so there was nothing to commit and your {commit} wasn't sent. What you ran before already ended: on Autocommit, Jnana commits each write when it ends (its block and the Activity list say how it ended). There is nothing to wait for."),
        },
        "transaction": { "open": false },
        "not_run": [commit],
    })
}

/// The answer to a run that was only the agent's COMMIT under Confirm
/// commits (live QA C8), shaped like every run answer: `blocks` (what the
/// terminal ran for it; none when Jnana held it) always; when the COMMIT
/// wasn't run, `status: not_run` with the message and `next`, so codemode
/// never counts it done; when it ran but the transaction is still open,
/// `status: failed`.
pub(in crate::agents) fn commit_only_answer(mut out: Value, blocks: Vec<Value>) -> Value {
    out["blocks"] = Value::Array(blocks);
    let commit = out["commit"].clone();
    match commit["status"].as_str() {
        Some("committed" | "committed_automatically") => {}
        Some("failed") => {
            out["status"] = json!("failed");
            out["message"] = commit["message"].clone();
        }
        _ => {
            out["status"] = json!("not_run");
            out["message"] = commit["message"].clone();
            if let Some(next) = commit.get("next") {
                out["next"] = next.clone();
            }
        }
    }
    out
}
