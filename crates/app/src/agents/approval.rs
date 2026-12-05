//! Ask before writes (issue #85, canvas "Its write waits for your OK, with a
//! dry run"): on a connection whose access is Ask before writes, the agent's
//! `run` of a write first runs it as a dry run (rolled back), then waits in
//! the agent's terminal for Run it or Don't run. Reads run at once.

use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_connections::ConnectionRegistry;
use jnana_db::{AgentAccess, Engine, Environment};
use jnana_terminal::{ApprovalAnswer, ApprovalKind, DryRun, TerminalTab};
use jnana_ui::AppPrefs;
use serde_json::{Value, json};

use super::collab_tools::{front, set_state};
use super::tools::sleep;
use super::{ClientId, Target};
use crate::agent_steps::AgentState;

/// How long the agent waits for the user's answer.
const ANSWER_WAIT: Duration = Duration::from_secs(10 * 60);
const POLL: Duration = Duration::from_millis(40);

/// What the approval came to.
pub(super) enum Approval {
    /// Not needed (a read, or access other than Ask before writes).
    NotNeeded,
    /// The user said run it: run it now, marked `how` ("approved by you",
    /// "you typed shop-pg"); `commit`: add a COMMIT (Production that
    /// confirms commits: one step, no Commit bar after).
    Approved { how: String, commit: bool },
    /// Read and write access: its dry run passed and it runs without a
    /// question, still marked as a write ("without asking").
    Allowed(String),
    /// Declined or not answered: the agent's reply, nothing ran.
    Stopped(Value),
}

/// The dry run's block, read as what the client printed for the write
/// (without the transaction's own BEGIN and ROLLBACK lines).
fn dry_outcome(engine: Engine, block: &Value) -> DryRun {
    if block["status"] == "error" || block["status"] == "refused" {
        let message = block["error"]["message"].as_str().unwrap_or("It failed.").to_string();
        return DryRun::Failed(message);
    }
    let output = block["output"].as_str().unwrap_or("");
    let mut lines: Vec<String> = output.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
    match engine {
        Engine::Postgres => lines.retain(|l| l != "BEGIN" && l != "ROLLBACK"),
        Engine::Oracle => lines.retain(|l| l != "Rollback complete."),
        Engine::MySql => {
            // START TRANSACTION's and ROLLBACK's own "Query OK, 0 rows affected".
            let ok: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| l.starts_with("Query OK")).map(|(i, _)| i).collect();
            if ok.len() >= 2 {
                let (first, last) = (ok[0], ok[ok.len() - 1]);
                lines = lines.into_iter().enumerate().filter(|(i, _)| *i != first && *i != last).map(|(_, l)| l).collect();
            }
        }
    }
    DryRun::RolledBack(lines)
}

/// Waits for the answer to the card on `tab`; `None`: no answer in time.
async fn answer(tab: &Entity<TerminalTab>, args: &Value, cx: &mut AsyncApp) -> Option<ApprovalAnswer> {
    let wait = args.get("approval_wait_ms").and_then(Value::as_u64).map_or(ANSWER_WAIT, Duration::from_millis);
    let begun = Instant::now();
    loop {
        if let Some(a) = cx.update(|cx| tab.read(cx).approval_answer()) {
            return Some(a);
        }
        if begun.elapsed() > wait || !cx.update(|cx| tab.read(cx).awaits_approval()) {
            return cx.update(|cx| tab.read(cx).approval_answer());
        }
        sleep(cx, POLL).await;
    }
}

/// The reply when the user didn't say run.
fn stopped(tab: &Entity<TerminalTab>, answer: Option<ApprovalAnswer>, what: &str, cx: &mut AsyncApp) -> Approval {
    set_state(tab, AgentState::Idle, cx);
    match answer {
        Some(_) => Approval::Stopped(json!({ "status": "declined", "message": format!("The user chose Don't run at the {what}. Nothing ran.") })),
        None => {
            cx.update(|cx| tab.update(cx, |tab, cx| tab.withdraw_approval(cx)));
            Approval::Stopped(json!({ "status": "no_answer", "message": "The user didn't answer in 10 minutes. Nothing ran." }))
        }
    }
}

/// Asks the user before the agent's `sql` runs in `tab`, when the access
/// there is Ask before writes and `sql` writes (boards "A dry run never
/// looks like a run" and "On Production: one click to try it, the name to
/// run it"). Off Production: the dry run runs at once, then the real run
/// waits for Run it. On Production: Dry run (a click) first, then the
/// real run waits for the name, and commits in the same step.
pub(super) async fn approve(client: ClientId, args: &Value, tab: &Entity<TerminalTab>, sql: &str, reason: &str, t: &Target, cx: &mut AsyncApp) -> Result<Approval, String> {
    let (access, production, confirms_commits, name, engine) = cx.update(|cx| {
        let connection = tab.read(cx).connection();
        let profile = ConnectionRegistry::global(cx).read(cx).profile(connection).cloned();
        match profile {
            Some(p) => (
                Some(AppPrefs::global(cx).prefs().agents.access_to(&p)),
                p.environment == Some(Environment::Production),
                p.confirms_commits(),
                p.display_name(),
                p.engine,
            ),
            None => (None, false, false, String::new(), tab.read(cx).engine()),
        }
    });
    if !matches!(access, Some(AgentAccess::AskWrites | AgentAccess::ReadWrite)) {
        return Ok(Approval::NotNeeded);
    }
    let (check, txn_open) = cx.update(|cx| (tab.read(cx).check_writes(sql, cx), tab.read(cx).txn(cx).is_some()));
    if !check.writes {
        return Ok(Approval::NotNeeded);
    }
    // Read and write: no question, but every write still dry-runs first;
    // a dry run that fails stops it.
    if access == Some(AgentAccess::ReadWrite) {
        if check.no_dry_run.is_some() {
            return Ok(Approval::Allowed("without asking · Read and write here".into()));
        }
        let dry = dry_run(client, args, sql, reason, engine, t, cx).await?;
        if let DryRun::Failed(message) = dry {
            set_state(tab, AgentState::Idle, cx);
            return Ok(Approval::Stopped(json!({ "status": "dry_run_failed", "message": format!("The dry run failed, so it wasn't run: {message}") })));
        }
        return Ok(Approval::Allowed("without asking · Read and write here".into()));
    }
    let confirm = production.then(|| name.clone());
    set_state(tab, AgentState::Waiting("Waits for your OK to write".into()), cx);
    // Production, step 1: may Jnana dry-run it? A click is enough.
    if production && check.no_dry_run.is_none() {
        cx.update_window(t.window, |_, window, cx| tab.update(cx, |tab, cx| tab.ask_approval(sql, reason, None, ApprovalKind::DryRun, None, window, cx)))
            .map_err(|e| format!("Jnana's window is gone: {e}"))??;
        front(t, true, cx);
        match answer(tab, args, cx).await {
            Some(ApprovalAnswer::Run) => {}
            other => return Ok(stopped(tab, other, "dry run", cx)),
        }
    }
    // The dry run, as a block drawn as one: dashed, grey, "Rolled back".
    let dry = match check.no_dry_run {
        Some(why) => DryRun::NotPossible(why),
        None => dry_run(client, args, sql, reason, engine, t, cx).await?,
    };
    cx.update(|cx| tab.update(cx, |tab, _| tab.set_last_dry_run(Some(dry))));
    // The real run. On Production it commits in the same step, unless a
    // transaction was already open (that one stays the user's to end).
    let commits = production && !txn_open;
    set_state(tab, AgentState::Waiting("Waits for your OK to write".into()), cx);
    cx.update_window(t.window, |_, window, cx| {
        tab.update(cx, |tab, cx| tab.ask_approval(sql, reason, None, ApprovalKind::Real { commits }, confirm.clone(), window, cx))
    })
    .map_err(|e| format!("Jnana's window is gone: {e}"))??;
    front(t, true, cx);
    match answer(tab, args, cx).await {
        Some(ApprovalAnswer::Run) => Ok(Approval::Approved {
            how: if production { format!("you typed {name}") } else { "approved by you".into() },
            commit: commits && confirms_commits,
        }),
        // Off Production only (the card offers it there): this connection
        // becomes Read and write; writes still dry-run first.
        Some(ApprovalAnswer::RunAlways) => {
            let id = cx.update(|cx| tab.read(cx).connection());
            cx.update(|cx| AppPrefs::update(cx, move |p| {
                p.agents.per_connection.insert(id, AgentAccess::ReadWrite);
            }));
            Ok(Approval::Approved { how: "approved by you · always allowed here".into(), commit: false })
        }
        other => Ok(stopped(tab, other, "real run", cx)),
    }
}

/// The dry run of `sql` in the agent's terminal, as a block drawn as one.
async fn dry_run(client: ClientId, args: &Value, sql: &str, reason: &str, engine: Engine, t: &Target, cx: &mut AsyncApp) -> Result<DryRun, String> {
    let body = sql.trim().trim_end_matches(';').trim();
    let mut a = args.clone();
    a["sql"] = json!(super::object_tools::dry_run_input(engine, body));
    a["reason"] = json!(reason);
    a["_title"] = json!(format!("Dry run: {body}"));
    a["_approved"] = json!(true);
    a["_dry_run"] = json!(true);
    a["preview_ms"] = json!(0);
    let out = Box::pin(super::tools::run_input(client, &a, t, cx)).await?;
    Ok(match out["blocks"].as_array().and_then(|b| b.last()) {
        Some(block) => dry_outcome(engine, block),
        None => DryRun::Failed("The dry run didn't finish.".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::dry_outcome;
    use jnana_db::Engine;
    use jnana_terminal::DryRun;
    use serde_json::json;

    #[test]
    fn the_dry_run_names_what_the_write_did() {
        let pg = json!({ "status": "ok", "output": "BEGIN\nUPDATE 3\nROLLBACK" });
        assert_eq!(dry_outcome(Engine::Postgres, &pg), DryRun::RolledBack(vec!["UPDATE 3".into()]));
        let my = json!({ "status": "ok", "output": "Query OK, 0 rows affected (0.00 sec)\nQuery OK, 3 rows affected (0.01 sec)\nRows matched: 3  Changed: 3  Warnings: 0\nQuery OK, 0 rows affected (0.00 sec)" });
        assert_eq!(
            dry_outcome(Engine::MySql, &my),
            DryRun::RolledBack(vec!["Query OK, 3 rows affected (0.01 sec)".into(), "Rows matched: 3  Changed: 3  Warnings: 0".into()])
        );
        let failed = json!({ "status": "error", "error": { "message": "ERROR:  relation \"nope\" does not exist" } });
        assert!(matches!(dry_outcome(Engine::Postgres, &failed), DryRun::Failed(_)));
    }
}
