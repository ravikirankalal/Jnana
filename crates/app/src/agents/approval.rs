//! Ask before writes (issue #85, canvas "Its write waits for your OK, with a
//! dry run"): on a connection whose access is Ask before writes, the agent's
//! `run` of a write first runs it as a dry run (rolled back), then waits in
//! the agent's terminal for Run it or Don't run. Reads run at once.

use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_connections::ConnectionRegistry;
use jnana_db::{AgentAccess, Engine, Environment};
use jnana_terminal::{ApprovalAnswer, DryRun, TerminalTab};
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
    /// The user chose Run it: run it now.
    Approved,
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

/// Asks the user before the agent's `sql` runs in `tab`, when the access
/// there is Ask before writes and `sql` writes.
pub(super) async fn approve(client: ClientId, args: &Value, tab: &Entity<TerminalTab>, sql: &str, reason: &str, t: &Target, cx: &mut AsyncApp) -> Result<Approval, String> {
    let (access, production, name, engine) = cx.update(|cx| {
        let connection = tab.read(cx).connection();
        let profile = ConnectionRegistry::global(cx).read(cx).profile(connection).cloned();
        match profile {
            Some(p) => (
                Some(AppPrefs::global(cx).prefs().agents.access_to(&p)),
                p.environment == Some(Environment::Production),
                p.display_name(),
                p.engine,
            ),
            None => (None, false, String::new(), tab.read(cx).engine()),
        }
    });
    if access != Some(AgentAccess::AskWrites) {
        return Ok(Approval::NotNeeded);
    }
    let check = cx.update(|cx| tab.read(cx).check_writes(sql, cx));
    if !check.writes {
        return Ok(Approval::NotNeeded);
    }
    // The dry run, as a block the user can read above the card.
    let dry = match check.no_dry_run {
        Some(why) => DryRun::NotPossible(why),
        None => {
            let body = sql.trim().trim_end_matches(';').trim();
            let mut a = args.clone();
            a["sql"] = json!(super::object_tools::dry_run_input(engine, body));
            a["reason"] = json!(format!("Dry run for your OK, rolled back: {reason}"));
            a["_title"] = json!(format!("Dry run: {body}"));
            a["_approved"] = json!(true);
            a["preview_ms"] = json!(0);
            let out = Box::pin(super::tools::run_input(client, &a, t, cx)).await?;
            match out["blocks"].as_array().and_then(|b| b.last()) {
                Some(block) => dry_outcome(engine, block),
                None => DryRun::Failed("The dry run didn't finish.".into()),
            }
        }
    };
    set_state(tab, AgentState::Waiting("Waits for your OK to write".into()), cx);
    let confirm = production.then_some(name);
    cx.update_window(t.window, |_, window, cx| tab.update(cx, |tab, cx| tab.ask_approval(sql, reason, None, dry, confirm, window, cx)))
        .map_err(|e| format!("Jnana's window is gone: {e}"))??;
    front(t, true, cx);
    let wait = args.get("approval_wait_ms").and_then(Value::as_u64).map_or(ANSWER_WAIT, Duration::from_millis);
    let begun = Instant::now();
    let answer = loop {
        if let Some(a) = cx.update(|cx| tab.read(cx).approval_answer()) {
            break Some(a);
        }
        if begun.elapsed() > wait || !cx.update(|cx| tab.read(cx).awaits_approval()) {
            break cx.update(|cx| tab.read(cx).approval_answer());
        }
        sleep(cx, POLL).await;
    };
    match answer {
        Some(ApprovalAnswer::Run) => Ok(Approval::Approved),
        Some(ApprovalAnswer::DontRun) => {
            set_state(tab, AgentState::Idle, cx);
            Ok(Approval::Stopped(json!({ "status": "declined", "message": "The user chose Don't run. Nothing ran." })))
        }
        None => {
            cx.update(|cx| tab.update(cx, |tab, cx| tab.withdraw_approval(cx)));
            set_state(tab, AgentState::Idle, cx);
            Ok(Approval::Stopped(json!({ "status": "no_answer", "message": "The user didn't answer in 10 minutes. Nothing ran." })))
        }
    }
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
