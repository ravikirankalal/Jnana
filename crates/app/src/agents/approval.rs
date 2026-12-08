//! Ask before writes (issue #85, canvas "Its write waits for your OK, with a
//! dry run"): on a connection whose access is Ask before writes, the agent's
//! `run` of a write first runs it as a dry run (rolled back), then waits in
//! the agent's terminal for Run it or Don't run. Reads run at once.

use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_connections::ConnectionRegistry;
use jnana_db::{AgentAccess, Environment};
use jnana_terminal::{ApprovalAnswer, ApprovalKind, DryRun, TerminalTab};
use jnana_ui::AppPrefs;
use serde_json::{Value, json};

use super::attention::call_user;
use super::errors::{AgentError, tab_refusal, window_gone};
use super::collab_tools::set_state;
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
pub(super) async fn approve(client: ClientId, args: &Value, tab: &Entity<TerminalTab>, sql: &str, reason: &str, t: &Target, cx: &mut AsyncApp) -> Result<Approval, AgentError> {
    let (access, production, confirms_commits, name) = cx.update(|cx| {
        let connection = tab.read(cx).connection();
        let profile = ConnectionRegistry::global(cx).read(cx).profile(connection).cloned();
        match profile {
            Some(p) => (
                Some(AppPrefs::global(cx).prefs().agents.access_to(&p)),
                p.environment == Some(Environment::Production),
                p.confirms_commits(),
                p.display_name(),
            ),
            None => (None, false, false, String::new()),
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
        let dry = dry_run(client, args, tab, sql, reason, None, t, cx).await?;
        if let DryRun::Failed(message) = dry {
            set_state(tab, AgentState::Idle, cx);
            return Ok(Approval::Stopped(json!({ "status": "dry_run_failed", "message": format!("The dry run failed, so it wasn't run: {message}") })));
        }
        return Ok(Approval::Allowed("without asking · Read and write here".into()));
    }
    let confirm = production.then(|| name.clone());
    let agent = cx.update(|cx| tab.read(cx).agent_name().unwrap_or("The agent").to_string());
    let title = cx.update(|cx| tab.read(cx).title().to_string());
    // Production, step 1: may Jnana dry-run it? A click is enough.
    if production && check.no_dry_run.is_none() {
        cx.update_window(t.window, |_, window, cx| tab.update(cx, |tab, cx| tab.ask_approval(sql, reason, None, ApprovalKind::DryRun, None, window, cx)))
            .map_err(window_gone)?
            .map_err(tab_refusal)?;
        // After the card exists: the Agent page and status bar read it.
        set_state(tab, AgentState::WaitingOk(format!("It asks to dry-run a write in {title}")), cx);
        call_user(t, &format!("{agent} wants to dry-run a write on {name}"), cx);
        match answer(tab, args, cx).await {
            Some(ApprovalAnswer::Run) => {}
            other => return Ok(stopped(tab, other, "dry run", cx)),
        }
    }
    // The dry run, as a block drawn as one: dashed, grey, "Rolled back".
    let dry = match check.no_dry_run {
        Some(why) => DryRun::NotPossible(why),
        // On Production the dry run's block says the user allowed it.
        None => dry_run(client, args, tab, sql, reason, production.then_some("you said Dry run"), t, cx).await?,
    };
    cx.update(|cx| tab.update(cx, |tab, _| tab.set_last_dry_run(Some(dry.clone()))));
    // The real run. On Production it commits in the same step, unless a
    // transaction was already open (that one stays the user's to end).
    let commits = production && !txn_open;
    cx.update_window(t.window, |_, window, cx| {
        tab.update(cx, |tab, cx| tab.ask_approval(sql, reason, None, ApprovalKind::Real { commits }, confirm.clone(), window, cx))
    })
    .map_err(window_gone)?
    .map_err(tab_refusal)?;
    let wanted = wants(&dry, &title);
    set_state(tab, AgentState::WaitingOk(wanted.clone()), cx);
    call_user(t, &format!("{agent} {} on {name}", wanted.trim_start_matches("It ")), cx);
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

/// "It wants to update 3 rows in Terminal 2", for the Agent page and the
/// status bar.
fn wants(dry: &DryRun, title: &str) -> String {
    match dry {
        DryRun::RolledBack(r) => match (r.verb, r.rows) {
            (Some(verb), Some(n)) => format!("It wants to {verb} {} in {title}", jnana_terminal::write_report::rows_word(n)),
            (None, Some(n)) => format!("It wants to change {} in {title}", jnana_terminal::write_report::rows_word(n)),
            _ => format!("It wants to write in {title}"),
        },
        _ => format!("It wants to write in {title}"),
    }
}

/// The `run` arguments of `sql`'s dry run: inside BEGIN / ROLLBACK, after
/// the preview SELECT of an UPDATE or DELETE. The names are the agent's
/// statements' (`_names`), never of the lines Jnana adds around them.
fn dry_run_args(args: &Value, sql: &str, reason: &str, said: Option<&str>, engine: jnana_db::Engine) -> Result<Value, AgentError> {
    let body = sql.trim().trim_end_matches(';').trim();
    let mut a = args.clone();
    let (input, added) = super::object_tools::dry_run_input(engine, body);
    a["_names"] = json!(super::names::require(args, sql, engine)?);
    a["sql"] = json!(input);
    a["_added"] = json!(added);
    a["reason"] = json!(reason);
    a["_title"] = json!(format!("Dry run: {body}"));
    a["_approved"] = json!(true);
    a["_dry_run"] = json!(true);
    a["preview_ms"] = json!(0);
    if let Some(said) = said {
        a["_said"] = json!(said);
    }
    Ok(a)
}

/// The dry run of `sql` in the agent's terminal, as a block drawn as one
/// (dashed, hatched, "added by Jnana"), and what it showed. `said`: how the
/// user allowed it, for its header.
#[allow(clippy::too_many_arguments)]
async fn dry_run(
    client: ClientId,
    args: &Value,
    tab: &Entity<TerminalTab>,
    sql: &str,
    reason: &str,
    said: Option<&str>,
    t: &Target,
    cx: &mut AsyncApp,
) -> Result<DryRun, AgentError> {
    let engine = cx.update(|cx| tab.read(cx).engine());
    let body = sql.trim().trim_end_matches(';').trim();
    let a = dry_run_args(args, sql, reason, said, engine)?;
    let out = Box::pin(super::tools::run_input(client, &a, t, cx)).await?;
    Ok(match out["blocks"].as_array().and_then(|b| b.last()).and_then(|b| b["block"].as_u64()) {
        Some(id) => cx.update(|cx| tab.read(cx).dry_run_outcome(id, body)),
        None => DryRun::Failed("The dry run didn't finish.".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dry_run_names_only_the_agent_s_statement_not_its_preview() {
        let args = json!({ "name": "Mark two rows paid" });
        let sql = "UPDATE public.agent_test SET status = 'paid' WHERE id IN (2, 4);";
        let a = dry_run_args(&args, sql, "Testing", None, jnana_db::Engine::Postgres).expect("one statement, one name");
        assert_eq!(a["_names"], json!(["Mark two rows paid"]));
        let input = a["sql"].as_str().unwrap();
        assert!(input.starts_with("BEGIN;") && input.ends_with("ROLLBACK;"), "{input}");
        assert!(input.matches("SELECT").count() == 1, "the preview SELECT is added: {input}");
        // `run` takes `_names` as given, so the preview never needs a name.
        assert!(super::super::names::require(&args, input, jnana_db::Engine::Postgres).is_err(), "named on the wrapped SQL, it would be refused");
    }

    #[test]
    fn a_dry_run_without_a_name_is_refused_with_the_hint() {
        let err = dry_run_args(&json!({}), "DELETE FROM t WHERE id = 1", "Testing", None, jnana_db::Engine::Postgres).unwrap_err();
        assert!(err.message.starts_with("name is required"), "{err}");
        assert_eq!(err.code, super::super::errors::Code::BadArgs);
    }
}
