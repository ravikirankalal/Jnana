//! The agent's COMMIT: held for the user under Confirm commits, or sent by
//! Jnana under the agent's Always allow, and what the agent is told either way.
//!
//! Not here: the transaction's own answers (`transaction.rs`), the rest of
//! the run answer (`run_answer.rs`), or the approval card (`agents/approval.rs`).

use std::time::Instant;

use gpui_kit::{App, AppContext as _, AsyncApp, Entity};
use jnana_connections::ConnectionRegistry;
use jnana_terminal::TerminalTab;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{OPEN_TIMEOUT, POLL, since_word, sleep, transaction_of};
use crate::agents::{ClientId, Hub, Target};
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
/// `request`: the call's arguments, where the COMMIT is all the call sends.
#[allow(clippy::too_many_arguments)]
pub(in crate::agents) async fn commit_now(tab: &Entity<TerminalTab>, commit: &str, agent: &str, since: &str, step: Option<u32>, asked: bool, request: Option<&Value>, t: &Target, cx: &mut AsyncApp) -> Value {
    cx.update(|cx| crate::agents::allow::sync_tab(tab, cx));
    let started = cx
        .update_window(t.window, |_, window, cx| {
            tab.update(cx, |tab, cx| if asked { tab.commit_for_agent(step, window, cx) } else { tab.commit_automatically(step, window, cx) })
        })
        .is_ok_and(|a| a != jnana_terminal::AutoCommit::No);
    // The terminal took it: it goes, now or after the run in progress.
    if started && let Some(args) = request {
        cx.update(|cx| crate::agents::approval::note_sent(args, cx));
    }
    let connection = cx.update(|cx| tab.read(cx).connection());
    if !started {
        let txn = cx.update(|cx| super::transaction_in(tab.read(cx), cx));
        let mut held = held_commit_answer(commit, txn);
        // Nothing open: nothing to commit, and nothing to wait for (P20-7).
        if held["commit"]["status"] != json!("waits_for_user") {
            return held;
        }
        let wait = if held["commit"].get("next").is_some() { " Call wait_transaction." } else { "" };
        held["commit"]["message"] = json!(format!(
            "Your commits are always allowed here, but this transaction can't commit by itself (it holds the user's writes too, or it failed), so your {commit} wasn't run: it waits for the user's Commit or Roll back.{wait}"
        ));
        return held;
    }
    // Until the COMMIT ran (after the run in progress, if any).
    let begun = Instant::now();
    while cx.update(|cx| tab.read(cx).is_running() || tab.read(cx).auto_commit_pending()) && begun.elapsed() < OPEN_TIMEOUT {
        sleep(cx, POLL).await;
    }
    let txn = cx.update(|cx| transaction_of(tab.read(cx).session_key(), connection, cx));
    // None open is not by itself a commit: the server may have rolled it
    // back, or not have said (the block shows its error).
    let errored = cx.update(|cx| tab.read(cx).blocks().last().is_some_and(|b| b.mark == jnana_terminal::Mark::Error));
    if txn.is_none() && errored {
        return json!({
            "commit": {
                "status": "failed",
                "by": "always_allow",
                "message": format!("Your {commit} failed and the transaction is over: its block has what the server said, and whether anything was saved. Don't assume it was."),
            },
            "transaction": { "open": false },
        });
    }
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

/// What a run does with the agent's COMMIT in its input, by the user's rule
/// (16 Dec): an agent never asks to commit. A write the user allowed (once
/// or always) carries permission to commit it, so the agent's COMMIT of its
/// own writes runs, with no card, wait or question. Only a COMMIT that
/// would end the user's own transaction (open in this terminal, not the
/// agent's) is never sent behind their back: at the end it waits for the
/// user's Commit; in the middle it refuses the run. Returns the input
/// without that COMMIT, the COMMIT held, and the agent's commits grant
/// (always `None`: there is no commits grant any more).
pub(in crate::agents) fn split_held_commit(
    client: ClientId,
    tab: &Entity<TerminalTab>,
    sql: String,
    cx: &mut AsyncApp,
) -> Result<(String, Option<String>, Option<(String, String)>), AgentError> {
    let engine = cx.update(|cx| tab.read(cx).engine());
    let rule = cx.update(|cx| {
        let agent = Hub::global(cx).read(cx).client_name(client)?;
        // The user's decision (13 Dec, C8): a transaction the agent
        // began itself (open now, or begun by this same input) is its
        // own to end.
        let tab = tab.read(cx);
        let users_open = tab.txn(cx).is_some() && tab.agent_own_txn().is_none();
        let own = agents_own_commit(tab.agent_own_txn().is_some(), tab.txn(cx).is_some(), &sql, engine);
        Some((holds_agents_commit(users_open, own), agent, None::<String>))
    });
    // Held either way: when its commits are always allowed, the tab
    // sends it after the run (commit_for_agent), tagged and with its
    // visible line ("Committed · Always allow for …"), even after the
    // agent's own BEGIN; otherwise it waits for the user's Commit.
    Ok(match rule {
        Some((true, agent, since)) => {
            let allowed = since.map(|s| (agent.clone(), s));
            match hold_commit(&sql, engine) {
                HeldCommit::None => (sql, None, allowed),
                HeldCommit::AtEnd { rest, commit } => (rest, Some(commit), allowed),
                HeldCommit::InMiddle(commit) => {
                    let refused = commit_in_middle(&commit, &agent);
                    // In the user's own terminal nothing of it runs and there
                    // is no wait to call (#230).
                    return Err(if cx.update(|cx| tab.read(cx).agent_name().is_none()) {
                        refused.hint(format!("The open transaction is the user's, so {agent} can't commit it: run your statements in a terminal of your own (run with connection, without terminal)."))
                    } else {
                        refused
                    });
                }
            }
        }
        _ => (sql, None, None),
    })
}

/// Whether a transaction that isn't the agent's own is open in `tab` (the
/// user's, or both wrote). The agent then runs nothing there, whatever the
/// text: a read that fails aborts a PostgreSQL transaction as surely as a
/// ROLLBACK ends it.
pub(in crate::agents) fn users_txn_open(tab: &Entity<TerminalTab>, cx: &App) -> bool {
    let t = tab.read(cx);
    t.txn(cx).is_some() && t.agent_own_txn().is_none()
}

/// The refusal of a send into `tab` while [`users_txn_open`], saying where
/// the agent can run it instead. Asked as the last thing before each send:
/// a write that waited on its card goes once the user has ended theirs.
pub(in crate::agents) fn users_txn_refusal(tab: &Entity<TerminalTab>, cx: &App) -> Option<AgentError> {
    if !users_txn_open(tab, cx) {
        return None;
    }
    let t = tab.read(cx);
    // wait_transaction takes only an agent's terminals: in the user's own it
    // isn't named (#230).
    let elsewhere = match t.agent_name() {
        Some(_) => "Run it in another terminal (open_terminal, then run with its terminal), or call wait_transaction".to_string(),
        None => {
            let connection = ConnectionRegistry::global(cx).read(cx).profile(t.connection()).map(|p| p.display_name()).unwrap_or_default();
            format!("Run it in a terminal of your own (run with connection \"{connection}\", without terminal)")
        }
    };
    let why = if t.took_agents_txn() { super::TAKEN } else { "The user has a transaction open in this terminal" };
    Some(err(Code::NeedsUser, format!("{why}: nothing was run here. {elsewhere}.")))
}

/// A run whose whole input was the agent's COMMIT, held by Confirm commits
/// or sent under its Always allow: a step of its own, so the answer and
/// Activity say which (live retest: the held COMMIT's answer had none).
pub(in crate::agents) async fn run_held_commit_only(args: &Value, tab: &Entity<TerminalTab>, commit: &str, allowed: &Option<(String, String)>, t: &Target, cx: &mut AsyncApp) -> Value {
    let connection = cx.update(|cx| tab.read(cx).connection());
    let reason = super::str_arg(args, "reason").unwrap_or("").to_string();
    let (step, entry) = crate::agents::collab_tools::begin_step(tab, jnana_terminal::RunBy::Agent, commit, &reason, crate::agent_steps::AgentState::Idle, cx);
    crate::agents::record::claim_tab(args, tab, entry, cx);
    let before = cx.update(|cx| tab.read(cx).blocks().last().map(|b| b.id));
    let out = if let Some((agent, since)) = allowed {
        commit_now(tab, commit, agent, since, Some(step), true, Some(args), t, cx).await
    } else {
        // As the terminal tells it: in the user's own there is nothing to
        // wait on by tool.
        let txn = cx.update(|cx| super::transaction_in(tab.read(cx), cx));
        held_commit_answer(commit, txn)
    };
    // Live QA C8: this answer had no `blocks` (the agent's code threw
    // on `blocks.map`) and no status, so codemode counted the held
    // COMMIT "done". Now shaped like every run answer: the blocks it
    // sent (none when held) and, when it didn't run, why.
    let sent = cx.update(|cx| {
        let t = tab.read(cx);
        t.blocks().iter().filter(|b| before.is_none_or(|id| b.since(id))).map(|b| super::tab_block_json(tab.entity_id(), b, cx)).collect::<Vec<_>>()
    });
    let mut out = commit_only_answer(out, sent);
    let outcome = match out["commit"]["status"].as_str() {
        Some("committed_automatically") => "committed automatically",
        Some("committed") => "committed · Always allow",
        Some("waits_for_user") => "waits for your Commit",
        // Not sent (build 6): a not-run step, with why.
        Some("nothing_to_commit") => "not run: nothing to commit",
        _ => "not committed",
    };
    cx.update(|cx| crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, entry, |e| e.outcome = Some(outcome.into()), cx)));
    // Its line says how the transaction ended, once it does.
    if outcome == "waits for your Commit" {
        cx.update(|cx| {
            if let Some(key) = tab.read(cx).session_key() {
                crate::agents::held_commits::waits(key, connection, entry, "waits for your Commit", cx);
            }
        });
    }
    out["step"] = json!(step);
    out
}

/// The COMMIT that Confirm commits held, said in the run's answer: with the
/// agent's commits always allowed (and the run done, nothing asked), the tab
/// commits by itself; otherwise not run, and the transaction waits for the
/// user.
pub(in crate::agents) async fn settle_held_commit(out: &mut Value, commit: &str, allowed: &Option<(String, String)>, timed_out: bool, step: u32, tab: &Entity<TerminalTab>, t: &Target, cx: &mut AsyncApp) {
    let settled = !timed_out && !cx.update(|cx| tab.read(cx).confirming() || tab.read(cx).is_running()) && out.get("confirmation").is_none();
    match allowed {
        Some((agent, since)) if settled => {
            // The agent's own COMMIT (held while the run went): goes
            // through even after its own BEGIN.
            let done = commit_now(tab, commit, agent, since, Some(step), true, None, t, cx).await;
            out["commit"] = done["commit"].clone();
            if let Some(txn) = done.get("transaction") {
                out["transaction"] = txn.clone();
            }
            if let Some(not_run) = done.get("not_run") {
                out["not_run"] = not_run.clone();
            }
        }
        _ => {
            let held = held_commit_answer(commit, out.get("transaction").cloned());
            out["commit"] = held["commit"].clone();
            out["not_run"] = held["not_run"].clone();
        }
    }
}

/// Live retest: the agent's commits are always allowed here, so its write's
/// transaction commits now, before the answer, and the answer says so (it
/// used to say waits_for_user and then Jnana committed). Not one it began
/// on purpose (BEGIN), nor one still asking, running, or holding the user's
/// writes: commit_now says.
pub(in crate::agents) async fn commit_allowed_write(out: &mut Value, agent: &str, since: &str, timed_out: bool, step: u32, last: u64, tab: &Entity<TerminalTab>, t: &Target, cx: &mut AsyncApp) {
    let settled = !timed_out && !cx.update(|cx| tab.read(cx).confirming() || tab.read(cx).is_running());
    let open = out["transaction"]["open"] == json!(true) && out["transaction"]["writes"] != json!(0);
    // A transaction the agent's write opened is its own too: Jnana never
    // commits it.
    let began = cx.update(|cx| tab.read(cx).began_txn() || tab.read(cx).agent_own_txn().is_some());
    if settled && open && !began && out["status"] != json!("declined") && out["status"] != json!("no_answer") {
        let done = commit_now(tab, "COMMIT", agent, since, Some(step), false, None, t, cx).await;
        if done["commit"]["status"] == json!("committed_automatically") {
            out["commit"] = done["commit"].clone();
            out["transaction"] = done["transaction"].clone();
            // The prompt as it is after the COMMIT (live retest: it
            // still showed `*` from before).
            let prompt = cx.update(|cx| super::read(tab, Some(last), cx))["prompt"].clone();
            if !prompt.is_null() {
                out["prompt"] = prompt;
            }
        }
    } else if open && began {
        // Live retest 2: the agent began this one (BEGIN), so Jnana
        // doesn't commit it by itself; its own COMMIT runs (always
        // allowed), or the user commits with the Commit bar.
        out["transaction"]["waits_for_user"] = json!(false);
        out["transaction"]["auto_commit"] = json!({ "on": false, "why": "began_by_you" });
        out["transaction"]["message"] = json!(format!(
            "This transaction is yours (you began it, or your write left it open), so Jnana won't commit it by itself even though the user always allows your writes here ({}). Send COMMIT when you're done (it runs without asking) or ROLLBACK.",
            since_word(since)
        ));
        out["transaction"]["next"] = json!("COMMIT");
    }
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
    let mut state = match t.session_key().and_then(|k| registry.txn(k)) {
        Some(x) => jnana_db::gate::GateState {
            epoch: x.epoch,
            txn: Some(x.id),
            open: Some((x.writes.len(), x.uncounted())),
            settings: None,
        },
        None => jnana_db::gate::GateState::idle(jnana_db::Epoch::FIRST),
    };
    // Judged as the run will judge it.
    state.settings = registry.server_settings(t.connection(), t.session_key());
    let statements = jnana_db::sql::split_statements_in(sql, engine, state.settings);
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
        format!("The open transaction is the user's to end, so your {commit} isn't run: the user commits with the Commit bar. Nothing ran."),
    )
    .hint(format!("The open transaction is the user's, so {agent} can't commit it: send the statements before the COMMIT on their own, then call wait_transaction for the user's Commit."))
}

/// The answer part for a COMMIT that Confirm commits held. With no
/// transaction open (QA P20-7: Jnana's Autocommit had already committed
/// the agent's write) there is nothing to wait for: it says so, and never
/// sends the agent to wait_transaction on nothing.
pub(in crate::agents) fn held_commit_answer(commit: &str, transaction: Option<Value>) -> Value {
    let Some(transaction) = transaction.filter(|t| t.get("open").and_then(Value::as_bool) != Some(false)) else { return nothing_to_commit(commit) };
    let mut v = json!({
        "commit": {
            "status": "waits_for_user",
            "message": format!("The transaction is the user's to commit or roll back, so your {commit} wasn't run: it waits for them."),
        },
        "not_run": [commit],
    });
    // Told as in the user's own terminal (no `next`): there is nothing of it
    // the agent can wait on by tool (#230).
    if !in_the_users_terminal(&transaction) {
        v["commit"]["message"] = json!(format!("The transaction is the user's to commit or roll back, so your {commit} wasn't run: it waits for them. Call wait_transaction to hear how it ends."));
        v["commit"]["next"] = json!("wait_transaction");
    }
    v["transaction"] = transaction;
    v
}

/// Whether [`super::transaction_in`] told `txn` as one in the user's own
/// terminal: the user's, with no wait to call.
fn in_the_users_terminal(txn: &Value) -> bool {
    txn["opened_by"] == "user" && txn.get("next").is_none()
}

/// A COMMIT with no transaction open: nothing to commit, so Jnana didn't
/// send it. What ran before already ended (Jnana's Autocommit committed
/// it, or it was committed or rolled back); the blocks say which.
fn nothing_to_commit(commit: &str) -> Value {
    json!({
        "commit": {
            "status": "nothing_to_commit",
            "message": format!("No transaction is open in this tab, so there was nothing to commit and your {commit} wasn't sent. There is nothing to wait for."),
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
