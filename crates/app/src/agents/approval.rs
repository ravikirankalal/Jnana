//! Ask before writes (issue #85, canvas "Its write waits for your OK, with a
//! dry run"): on a connection whose access is Ask before writes, the agent's
//! `run` of a write first runs it as a dry run (rolled back), then waits in
//! the agent's terminal for Run it or Don't run. Reads run at once.

use std::collections::HashMap;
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
    /// `question_shown`: the card showed the gate's own question (the
    /// caller's `question`), so its Run anyway answers that question too.
    /// `kind`: the write's kind, for the answer's `by: "user_on_card"`;
    /// `dry`: its dry run (step, block, rows), as Allowed; `always_since`:
    /// the card's Always allow was chosen, since then (live retest 5: card
    /// answers said neither).
    Approved { how: String, commit: bool, question_shown: bool, kind: Option<jnana_db::AllowKind>, dry: Option<Value>, always_since: Option<String> },
    /// Read and write access: its dry run passed and it runs without a
    /// question, still marked as a write ("without asking"). `dry`: the
    /// dry run's step, block and rows_would_change, for the answer (live
    /// retest 3: it went unreported, and its step and block numbers
    /// looked skipped).
    Allowed { how: String, dry: Option<Value> },
    /// The user's Always allow for this agent's `kind` here (canvas
    /// agent-allow): its dry run passed (none for a file) and it runs
    /// without a question, marked "Always allowed" (`how`), and its answer
    /// says `by: "always_allow"`. `since`: when the user chose it.
    AlwaysAllowed { how: String, kind: jnana_db::AllowKind, since: String, dry: Option<Value> },
    /// Declined or not answered: the agent's reply, nothing ran.
    Stopped(Value),
}

/// The approvals waiting on each terminal: the request they answer (a run
/// that waits as a request), and why one was cancelled (its terminal
/// closed, Stop, agent mode off, the agent left). A cancelled approval
/// never runs, there or on a later or reopened terminal.
#[derive(Default)]
struct Waits(HashMap<gpui_kit::EntityId, Wait>);
impl gpui_kit::Global for Waits {}

#[derive(Default)]
struct Wait {
    request: Option<String>,
    cancelled: Option<String>,
    /// The terminal's connection (phase 15: a merge waits meanwhile).
    connection: Option<uuid::Uuid>,
}

/// The connections whose terminals hold an approval card that still waits.
pub(super) fn waiting_connections(cx: &gpui_kit::App) -> Vec<uuid::Uuid> {
    cx.try_global::<Waits>().map(|w| w.0.values().filter(|w| w.cancelled.is_none()).filter_map(|w| w.connection).collect()).unwrap_or_default()
}

/// Cancels the approval waiting on `tab`, if one is (`why`: "the terminal
/// was closed"): its card goes and its run answers `cancelled`. The
/// requests it answered, for the caller's answer (`cancelled_requests`);
/// `None` when nothing was waiting.
pub(crate) fn cancel_approvals(tab: &Entity<TerminalTab>, why: &str, cx: &mut gpui_kit::App) -> Option<Vec<String>> {
    let id = tab.entity_id();
    let waiting = tab.read(cx).awaits_approval();
    let waits = cx.default_global::<Waits>();
    let known = waits.0.get(&id).map(|w| w.cancelled.is_some());
    // Nothing waits, or it was cancelled already.
    if known == Some(true) || (known.is_none() && !waiting) {
        return None;
    }
    let wait = waits.0.entry(id).or_default();
    wait.cancelled = Some(why.to_string());
    let requests: Vec<String> = wait.request.iter().cloned().collect();
    tab.update(cx, |t, cx| t.withdraw_approval_because(why, cx));
    Some(requests)
}

/// What the user is called about, so one pending request (both of its
/// cards on Production) notifies once: its request id, else this one
/// approval (`approve` makes the key once for both its cards).
fn call_key(args: &Value) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    match args.get("_request").and_then(Value::as_str) {
        Some(request) => format!("request:{request}"),
        None => format!("approval:{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)),
    }
}


/// Whether request `id` is waiting for the user's answer on a card.
pub(super) fn request_awaits_user(id: &str, cx: &gpui_kit::App) -> bool {
    cx.try_global::<Waits>().is_some_and(|w| w.0.values().any(|w| w.cancelled.is_none() && w.request.as_deref() == Some(id)))
        // Or a confirmation its run stopped at (Run anyway, a file's dialog).
        || super::prompts::request_waits(id, cx)
}

/// The request whose approval card waits on terminal `tab`, if one does.
pub(super) fn waiting_request(tab: gpui_kit::EntityId, cx: &gpui_kit::App) -> Option<String> {
    cx.try_global::<Waits>()?.0.get(&tab).filter(|w| w.cancelled.is_none())?.request.clone()
}

/// Why the approval on `tab` was cancelled, if it was (taken once).
fn take_cancelled(tab: &Entity<TerminalTab>, cx: &mut AsyncApp) -> Option<String> {
    cx.update(|cx| cx.default_global::<Waits>().0.remove(&tab.entity_id()).and_then(|w| w.cancelled))
}

/// The answer of a run whose approval was cancelled.
fn cancelled_answer(why: &str) -> Value {
    json!({ "status": "cancelled", "message": format!("The approval was cancelled: {why}. Nothing ran, and it won't run later.") })
}

/// Waits for the answer to the card on `tab`; `None`: no answer in time,
/// or the approval was cancelled.
async fn answer(tab: &Entity<TerminalTab>, args: &Value, cx: &mut AsyncApp) -> Option<ApprovalAnswer> {
    let wait = args.get("approval_wait_ms").and_then(Value::as_u64).map_or(ANSWER_WAIT, Duration::from_millis);
    let request = args.get("_request").and_then(Value::as_str).map(str::to_string);
    let id = tab.entity_id();
    cx.update(|cx| {
        let connection = Some(tab.read(cx).connection());
        cx.default_global::<Waits>().0.insert(id, Wait { request, cancelled: None, connection });
    });
    let cancelled = |cx: &mut AsyncApp| cx.update(|cx| cx.default_global::<Waits>().0.get(&id).is_some_and(|w| w.cancelled.is_some()));
    let begun = Instant::now();
    loop {
        if cancelled(cx) {
            return None;
        }
        if let Some(a) = cx.update(|cx| tab.read(cx).approval_answer()) {
            cx.update(|cx| cx.default_global::<Waits>().0.remove(&id));
            return Some(a);
        }
        if begun.elapsed() > wait || !cx.update(|cx| tab.read(cx).awaits_approval()) {
            let a = cx.update(|cx| tab.read(cx).approval_answer());
            if !cancelled(cx) {
                cx.update(|cx| cx.default_global::<Waits>().0.remove(&id));
            }
            return if cancelled(cx) { None } else { a };
        }
        sleep(cx, POLL).await;
    }
}

/// The reply when the user didn't say run.
/// Statement verbs any engine Jnana speaks accepts (PostgreSQL, MySQL /
/// MariaDB, Oracle), with the client words its terminals take.
const KNOWN_VERBS: &[&str] = &[
    "SELECT", "WITH", "VALUES", "TABLE", "SHOW", "DESCRIBE", "DESC", "EXPLAIN", "PRAGMA", "HELP", "FETCH", "INSERT", "UPDATE", "DELETE",
    "MERGE", "REPLACE", "UPSERT", "CALL", "EXEC", "EXECUTE", "DO", "LOAD", "COPY", "LOCK", "UNLOCK", "HANDLER", "IMPORT", "REFRESH",
    "NOTIFY", "LISTEN", "UNLISTEN", "PREPARE", "DEALLOCATE", "ANALYZE", "ANALYSE", "CHECKPOINT", "SECURITY", "CHECKSUM", "CHECK",
    "FLUSH", "KILL", "INSTALL", "UNINSTALL", "XA", "BINLOG", "CACHE", "CHANGE", "PURGE", "RESET", "SHUTDOWN", "BACKUP", "RESTORE",
    "ASSOCIATE", "DISASSOCIATE", "BEGIN", "DECLARE", "START", "COMMIT", "ROLLBACK", "SAVEPOINT", "RELEASE", "END", "ABORT", "SET", "USE",
    "DISCARD", "CREATE", "ALTER", "DROP", "TRUNCATE", "RENAME", "COMMENT", "GRANT", "REVOKE", "REINDEX", "CLUSTER", "VACUUM",
    "FLASHBACK", "AUDIT", "NOAUDIT", "OPTIMIZE", "REPAIR", "REASSIGN", "SECURITY", "CLOSE", "MOVE", "OPEN", "GET", "SIGNAL", "RESIGNAL",
    "INSTALL", "STOP", "SHUTDOWN", "RETURN", "PERFORM", "RAISE", "ADMINISTER", "NOAUDIT", "COMPUTE",
];

/// A statement no engine can parse because its first word is no statement
/// verb at all (`SELEC 1`): it is never treated as a write that needs the
/// user's card; the server's syntax error comes back instead (live MariaDB
/// retest: a write card for `SELEC 1`, kind null). A statement Jnana can't
/// read a first word from at all (an executable comment, a label) is not
/// called unparsable: it stays a write.
pub(super) fn unparsable(stmt: &str, engine: jnana_db::Engine) -> bool {
    if !jnana_db::safety::is_write(stmt, engine) {
        return false;
    }
    let first = jnana_db::sql::first_keyword(stmt);
    !first.is_empty() && !KNOWN_VERBS.contains(&first.as_str())
}

/// Transaction control (ROLLBACK, COMMIT, SAVEPOINT, BEGIN / START
/// TRANSACTION on its own): no write, so no write card (explore-pg trace:
/// the agent's ROLLBACK got one, kind null, "0 rows changed"). COMMIT
/// still waits under Confirm commits, by the tab's own rules. On Oracle
/// BEGIN opens a PL/SQL block, never this.
pub(super) fn transaction_control(stmt: &str, engine: jnana_db::Engine) -> bool {
    let words: Vec<String> = jnana_db::sql::split_statements(stmt, engine)
        .first()
        .map(|s| s.trim().trim_end_matches([';', '/']).split_whitespace().map(str::to_ascii_uppercase).collect())
        .unwrap_or_default();
    match words.first().map(String::as_str) {
        Some("ROLLBACK" | "COMMIT" | "SAVEPOINT" | "RELEASE" | "ABORT") => true,
        Some("END") => words.len() == 1 || matches!(words[1].as_str(), "WORK" | "TRANSACTION"),
        Some("BEGIN") => engine != jnana_db::Engine::Oracle && (words.len() == 1 || matches!(words[1].as_str(), "WORK" | "TRANSACTION")),
        Some("START") => words.get(1).is_some_and(|w| w == "TRANSACTION"),
        _ => false,
    }
}

/// Phase 19: whether Jnana ends the agent's allowed write with COMMIT. An
/// agent's statements manage their own transactions: each write runs in its
/// own and commits when it is allowed, so the agent never gets a Commit
/// bar. Not when the agent's own SQL ends or opens one (BEGIN, COMMIT,
/// ROLLBACK…): that is its to end. Only where a write stays open: under
/// Confirm commits, and on Oracle, which never autocommits; elsewhere the
/// session already commits each statement by itself.
pub(super) fn commits_on_allow(sql: &str, engine: jnana_db::Engine, confirms_commits: bool) -> bool {
    let own = jnana_db::sql::split_statements(sql, engine).iter().any(|s| transaction_control(s, engine));
    !own && (confirms_commits || engine == jnana_db::Engine::Oracle)
}

/// What the agent asked for, for a card that ended without running it:
/// the write, its kind, and its dry run when there was one.
struct Asked<'a> {
    sql: &'a str,
    kind: Option<jnana_db::AllowKind>,
    dry: Option<&'a Value>,
}

fn stopped(tab: &Entity<TerminalTab>, answer: Option<ApprovalAnswer>, what: &str, asked: Asked<'_>, cx: &mut AsyncApp) -> Approval {
    set_state(tab, AgentState::Idle, cx);
    if let Some(why) = take_cancelled(tab, cx) {
        return Approval::Stopped(cancelled_answer(&why));
    }
    // Where its transaction stands, as a run's answer says it (live retest
    // 5: Don't run said only "declined").
    let transaction = cx.update(|cx| super::tools::transaction_of(tab.read(cx).session_key(), tab.read(cx).connection(), cx)).unwrap_or_else(|| json!({ "open": false }));
    let mut out = match answer {
        Some(_) => {
            let after = if asked.dry.is_some() { " after a dry run" } else { "" };
            json!({
                "status": "declined",
                "by": "user_on_card",
                "card": what,
                "message": format!("You were asked on the card{after}; the user chose Don't allow at the {what}. Nothing was written."),
            })
        }
        None => {
            cx.update(|cx| tab.update(cx, |tab, cx| tab.withdraw_approval(cx)));
            json!({ "status": "no_answer", "card": what, "message": "The user didn't answer in 10 minutes. Nothing ran." })
        }
    };
    out["kind"] = json!(asked.kind.map(jnana_db::AllowKind::word));
    // The dry run happened (its own step and block, rolled back); null when
    // the user said no before it.
    out["dry_run"] = asked.dry.cloned().map_or(Value::Null, |mut d| {
        if d["status"] != "rolled_back" {
            return d;
        }
        d["message"] = json!(format!(
            "Jnana dry-ran it first in its own step and block ({}); it was rolled back, so it changed nothing.",
            match (d["step"].as_u64(), d["block"].as_u64()) {
                (Some(s), Some(b)) => format!("step {s}, block {b}"),
                (None, Some(b)) => format!("block {b}"),
                _ => "before the card".into(),
            }
        ));
        d
    });
    out["step"] = asked.dry.and_then(|d| d.get("step").cloned()).unwrap_or(Value::Null);
    out["transaction"] = transaction;
    out["not_run"] = json!([asked.sql.trim()]);
    Approval::Stopped(out)
}

/// Asks the user before the agent's `sql` runs in `tab`, when the access
/// there is Ask before writes and `sql` writes (boards "A dry run never
/// looks like a run" and "On Production: one click to try it, the name to
/// run it"). Off Production: the dry run runs at once, then the real run
/// waits for Run it. On Production: Dry run (a click) first, then the
/// real run waits for the name, and commits in the same step.
/// `question`: the gate's own question about `sql` (what the tab would ask:
/// no WHERE, DROP, a commit by itself), shown on the real-run card so its
/// answer is the answer to that question (asked once, with Run anyway and
/// never Always allow).
#[allow(clippy::too_many_arguments)]
pub(super) async fn approve(
    client: ClientId,
    args: &Value,
    tab: &Entity<TerminalTab>,
    sql: &str,
    reason: &str,
    question: Option<jnana_terminal::ApprovalQuestion>,
    t: &Target,
    cx: &mut AsyncApp,
) -> Result<Approval, AgentError> {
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
    let (check, txn_open, engine) = cx.update(|cx| (tab.read(cx).check_writes(sql, cx), tab.read(cx).txn(cx).is_some(), tab.read(cx).engine()));
    // A caller that can't dry-run what it runs (a file's writes) says why:
    // asked always, like procedural code.
    let forced = args.get("_no_dry_run").and_then(Value::as_str).map(str::to_string);
    // Procedural code may write whatever its statements say: asked always.
    if !check.writes && forced.is_none() && procedural_reason(sql, engine).is_none() {
        return Ok(Approval::NotNeeded);
    }
    // Its only "writes" are statements no server can parse: no card, the
    // server's syntax error comes back.
    if forced.is_none() && procedural_reason(sql, engine).is_none() {
        let statements = jnana_db::sql::split_statements(sql, engine);
        let writes: Vec<&String> = statements.iter().filter(|s| jnana_db::safety::is_write(s, engine)).collect();
        if !writes.is_empty() && writes.iter().all(|s| unparsable(s, engine) || transaction_control(s, engine)) {
            return Ok(Approval::NotNeeded);
        }
    }
    // 14e: inside an open transaction the dry run uses a savepoint; only
    // what a savepoint can't undo goes without one.
    // A procedural block or procedure call is never dry-run (its dry run
    // would run it for real), and always waits for the user's Run it, also
    // on Read and write.
    let procedural = forced.or_else(|| procedural_reason(sql, engine));
    let no_dry_run = procedural.clone().or_else(|| savepoint_aware(check.no_dry_run, txn_open, sql, engine));
    // Always allow (canvas agent-allow): the user's choice for this agent's
    // kind of write here, never on Production (the stored check says so)
    // and never for procedural code (it has no kind). Edits and deletes
    // still dry-run first; a file's writes can't, and run as the user chose.
    let always = cx.update(|cx| {
        let agent = tab.read(cx).agent_name()?.to_string();
        let profile = ConnectionRegistry::global(cx).read(cx).profile(tab.read(cx).connection()).cloned()?;
        let kind = jnana_db::AllowKind::of_script(sql, engine)?;
        let since = AppPrefs::global(cx).prefs().agents.allowed(&agent, &profile, kind)?.to_string();
        Some((agent, kind, since))
    });
    // Phase 19 (option 3): one connection holds one transaction. While the
    // user's is open in the tab, the agent's write can't run in its own: no
    // shortcut (Always allow, Read and write) runs it; it waits on the card,
    // whose Allow stays off until the user commits or rolls back.
    let held = txn_open;
    if let Some((agent, kind, since)) = always
        && procedural_reason(sql, engine).is_none()
        && !held
    {
        let how = format!("Always allowed · {} {}", super::allow::owned_kind(Some(&agent), kind), super::tools::since_word(&since));
        let file = args.get("_no_dry_run").is_some();
        let mut dry_said = None;
        if !file && no_dry_run.is_none() {
            let (dry, at, said) = match dry_run_at(client, args, tab, sql, reason, None, t, cx).await? {
                Ok(done) => done,
                Err(running) => return Ok(Approval::Stopped(running)),
            };
            if let DryRun::Failed(message) = dry {
                set_state(tab, AgentState::Idle, cx);
                return Ok(Approval::Stopped(at.answer(&message)));
            }
            dry_said = Some(said);
        }
        if file || no_dry_run.is_none() {
            return Ok(Approval::AlwaysAllowed { how, kind, since, dry: dry_said });
        }
        // Not a file, and it can't be dry-run (inside a transaction, what a
        // savepoint can't undo): it still asks.
    }
    // Read and write: no question, but every write still dry-runs first;
    // a dry run that fails stops it.
    if access == Some(AgentAccess::ReadWrite) && procedural.is_none() && !held {
        if let Some(why) = &no_dry_run {
            // Said plainly (live MariaDB retest: a DROP ran with nothing
            // said about why no dry run or question came first).
            let dry = json!({
                "status": "not_possible",
                "why": why,
                "message": format!("Jnana didn't dry-run it: {why}."),
            });
            return Ok(Approval::Allowed { how: "without asking · Read and write here".into(), dry: Some(dry) });
        }
        let (dry, at, said) = match dry_run_at(client, args, tab, sql, reason, None, t, cx).await? {
            Ok(done) => done,
            // Still running: the real run never starts.
            Err(running) => return Ok(Approval::Stopped(running)),
        };
        if let DryRun::Failed(message) = dry {
            set_state(tab, AgentState::Idle, cx);
            return Ok(Approval::Stopped(at.answer(&message)));
        }
        return Ok(Approval::Allowed { how: "without asking · Read and write here".into(), dry: Some(said) });
    }
    let confirm = production.then(|| name.clone());
    // The write's kind (edits, deletes…), said in the card's answer.
    let write_kind = jnana_db::AllowKind::of_script(sql, engine);
    let agent = cx.update(|cx| tab.read(cx).agent_name().unwrap_or("The agent").to_string());
    let title = cx.update(|cx| tab.read(cx).title().to_string());
    // One system notification for this approval, whatever its cards.
    let key = call_key(args);
    // Production, step 1: may Jnana dry-run it? A click is enough.
    if production && no_dry_run.is_none() {
        cx.update_window(t.window, |_, window, cx| tab.update(cx, |tab, cx| tab.ask_approval(sql, reason, None, ApprovalKind::DryRun, None, window, cx)))
            .map_err(window_gone)?
            .map_err(tab_refusal)?;
        // After the card exists: the Agent page and status bar read it.
        set_state(tab, AgentState::WaitingOk(format!("It asks to dry-run a write in {title}")), cx);
        call_user(t, &key, &format!("{agent} wants to dry-run a write on {name}"), cx);
        match answer(tab, args, cx).await {
            Some(ApprovalAnswer::Run) => {}
            other => return Ok(stopped(tab, other, "dry run", Asked { sql, kind: write_kind, dry: None }, cx)),
        }
    }
    // The dry run, as a block drawn as one: dashed, grey, "Rolled back";
    // its summary for the answer (live retest 5: the card path skipped
    // step numbers with no dry_run said).
    let (dry, dry_said) = match no_dry_run {
        Some(why) => (DryRun::NotPossible(why), None),
        // On Production the dry run's block says the user allowed it.
        None => match dry_run_at(client, args, tab, sql, reason, production.then_some("you said Dry run"), t, cx).await? {
            Ok((dry, _, said)) => (dry, Some(said).filter(|s| !s.is_null())),
            // Still running: no card, the real run never starts.
            Err(running) => return Ok(Approval::Stopped(running)),
        },
    };
    cx.update(|cx| tab.update(cx, |tab, _| tab.set_last_dry_run(Some(dry.clone()))));
    // The real run (phase 19): Allow runs it in its own transaction and
    // commits it, on every connection; while the user's transaction is open
    // the card holds it (Allow off) until it ends.
    let commits = commits_on_allow(sql, engine, confirms_commits);
    let is_code = procedural.is_some();
    cx.update_window(t.window, |_, window, cx| {
        tab.update(cx, |tab, cx| {
            tab.ask_approval(sql, reason, None, ApprovalKind::Real { commits }, confirm.clone(), window, cx)?;
            if is_code {
                tab.set_approval_code_block(cx);
            }
            Ok::<(), String>(())
        })
    })
    .map_err(window_gone)?
    .map_err(tab_refusal)?;
    // The gate's question on the same card, right after it is asked. A
    // card that refuses it shows only the write: its Run it then answers
    // the write alone, and the tab still asks its question.
    let question_shown = match question {
        Some(q) => cx.update(|cx| tab.update(cx, |tab, cx| tab.set_approval_question(q, cx))).is_ok()
            && cx.update(|cx| tab.read(cx).approval_summary().is_some_and(|s| s.question.is_some())),
        None => false,
    };
    let wanted = if held { format!("It waits for your Commit or Roll back in {title}") } else { wants(&dry, &title) };
    set_state(tab, AgentState::WaitingOk(wanted.clone()), cx);
    call_user(t, &key, &format!("{agent} {} on {name}", wanted.trim_start_matches("It ")), cx);
    match answer(tab, args, cx).await {
        Some(ApprovalAnswer::Run) => Ok(Approval::Approved {
            how: if production { format!("you typed {name}") } else { "approved by you".into() },
            commit: commits,
            question_shown,
            kind: write_kind,
            dry: dry_said,
            always_since: None,
        }),
        // Canvas agent-allow: Always allow <agent>'s <kind> here (the card
        // offers it off Production only, never with Jnana's question): this
        // one runs, and from now on that kind runs without asking (after a
        // dry run). Stored per agent and connection; the access level stays.
        Some(ApprovalAnswer::RunAlways(kind)) => {
            let id = cx.update(|cx| tab.read(cx).connection());
            let agent_name = agent.clone();
            cx.update(|cx| super::allow::set_agent_kind(&agent_name, id, kind, true, cx));
            // When it was stored, as the notice says it.
            let since = cx.update(|cx| {
                let profile = ConnectionRegistry::global(cx).read(cx).profile(id).cloned()?;
                AppPrefs::global(cx).prefs().agents.allowed(&agent_name, &profile, kind).map(str::to_string)
            });
            Ok(Approval::Approved {
                how: format!("approved by you · Always allow {} from now on", super::allow::owned_kind(Some(&agent), kind)),
                commit: commits,
                question_shown,
                kind: Some(kind),
                dry: dry_said,
                always_since: Some(since.unwrap_or_else(|| chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))),
            })
        }
        other => Ok(stopped(tab, other, "real run", Asked { sql, kind: write_kind, dry: dry_said.as_ref() }, cx)),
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

/// Why `sql` is never dry-run because it holds procedural code (a PL/SQL
/// or DO block, a procedure call), shown on the approval card.
fn procedural_reason(sql: &str, engine: jnana_db::Engine) -> Option<String> {
    jnana_db::sql::split_with_ranges(sql, engine)
        .into_iter()
        .filter_map(|r| sql.get(r))
        .find_map(|stmt| super::check_tools::procedural_kind(stmt, engine))
        .map(|what| format!("{what} can't be dry-run: running it twice could repeat its side effects or commit inside it"))
}

/// Why `sql` goes without a dry run, if it does: inside an open
/// transaction (14e) what a savepoint can't undo, else the terminal's word.
fn savepoint_aware(no_dry_run: Option<String>, txn_open: bool, sql: &str, engine: jnana_db::Engine) -> Option<String> {
    let in_txn = txn_open
        .then(|| {
            jnana_db::sql::split_with_ranges(sql, engine)
                .into_iter()
                .filter_map(|r| sql.get(r))
                .find_map(|stmt| super::object_tools::in_transaction_refusal(stmt, engine))
                .map(|e| e.message)
        })
        .flatten();
    in_txn.or(no_dry_run)
}

/// The `run` arguments of `sql`'s dry run: inside BEGIN / ROLLBACK, after
/// the preview SELECT of an UPDATE or DELETE. The names are the agent's
/// statements' (`_names`), never of the lines Jnana adds around them.
fn dry_run_args(args: &Value, sql: &str, reason: &str, said: Option<&str>, engine: jnana_db::Engine, in_transaction: bool) -> Result<Value, AgentError> {
    let body = sql.trim().trim_end_matches(';').trim();
    let mut a = args.clone();
    let (input, added) = super::object_tools::dry_run_input(engine, body, in_transaction);
    // 14c: the agent's names, Jnana's for those it left out.
    let named = super::names::fill(args, sql, engine)?;
    a["_names"] = json!(super::names::only_names(&named));
    a["_named_by"] = super::names::named_by_json(&named);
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

/// The answer while the dry run in `block` is still running: the real run
/// never starts before it ends.
fn still_running(block: u64) -> Value {
    json!({
        "status": "running",
        "block": block,
        "message": "The dry run is still running, so the real run hasn't started. Nothing else ran.",
        "next": "wait, read_terminal, or stop",
    })
}

/// What the answer of the real run says of its dry run: its own step and
/// block (why the numbers skip one), and what it would change.
fn dry_summary(step: Option<u64>, block: Option<u64>, dry: &DryRun) -> Value {
    let rows = match dry {
        DryRun::RolledBack(r) => r.rows,
        _ => None,
    };
    let would = rows.map_or_else(|| "what it would change wasn't counted".to_string(), |n| format!("it would change {n} row{}", if n == 1 { "" } else { "s" }));
    let at = match (step, block) {
        (Some(s), Some(b)) => format!("step {s}, block {b}"),
        (None, Some(b)) => format!("block {b}"),
        _ => "before this one".to_string(),
    };
    if let DryRun::Failed(why) = dry {
        return json!({
            "status": "failed",
            "step": step,
            "block": block,
            "rows_would_change": null,
            "message": format!("Jnana dry-ran it first in its own step and block ({at}); the dry run failed ({why}) and changed nothing."),
        });
    }
    json!({
        "status": "rolled_back",
        "step": step,
        "block": block,
        "rows_would_change": rows,
        "message": format!("Jnana dry-ran it first in its own step and block ({at}, rolled back: {would}), then ran it for real: that is why the step and block numbers skip one."),
    })
}

/// The dry run of `sql` in the agent's terminal, as a block drawn as one
/// (dashed, hatched, "added by Jnana"), what it showed, where it failed
/// when it did, and [`dry_summary`]. `said`: how the user allowed it, for
/// its header.
#[allow(clippy::too_many_arguments)]
async fn dry_run_at(
    client: ClientId,
    args: &Value,
    tab: &Entity<TerminalTab>,
    sql: &str,
    reason: &str,
    said: Option<&str>,
    t: &Target,
    cx: &mut AsyncApp,
) -> Result<Result<(DryRun, FailedAt, Value), Value>, AgentError> {
    let (engine, open) = cx.update(|cx| (tab.read(cx).engine(), tab.read(cx).txn(cx).is_some()));
    let body = sql.trim().trim_end_matches(';').trim();
    let a = dry_run_args(args, sql, reason, said, engine, open)?;
    let names: Vec<String> = serde_json::from_value(a["_names"].clone()).unwrap_or_default();
    let out = Box::pin(super::tools::run_input(client, &a, t, cx)).await?;
    let last = out["blocks"].as_array().and_then(|b| b.last()).and_then(|b| b["block"].as_u64());
    // Still running (its wait ran out): not a failure, and never runnable.
    if let Some(id) = last
        && cx.update(|cx| tab.read(cx).dry_run_running(id))
    {
        return Ok(Err(still_running(id)));
    }
    Ok(Ok(match last {
        Some(id) => cx.update(|cx| {
            let tab = tab.read(cx);
            let dry = tab.dry_run_outcome(id, body);
            let at = match (&dry, tab.blocks().iter().find(|b| b.id == id)) {
                (DryRun::Failed(_), Some(b)) => {
                    let lines: Vec<&str> = b.lines.iter().map(|l| l.text.as_str()).collect();
                    let mut at = failed_at(body, engine, b.statements.last().map(String::as_str), &names, &lines);
                    // The error the database sent, in parts (PostgreSQL's
                    // SQLSTATE too), ahead of what its lines say.
                    if let Some(e) = &b.db_error {
                        at.detail = e.detail.clone().or(at.detail);
                        at.error = Some(e.clone());
                        at.position = e.position.zip(b.statements.last()).map(|(p, s)| super::tools::line_column(s, p));
                    }
                    at
                }
                _ => FailedAt::default(),
            };
            let mut summary = dry_summary(out["step"].as_u64(), Some(id), &dry);
            // Not counted (TRUNCATE, DDL): said why (explore-pg trace).
            if summary["status"] == "rolled_back" && summary["rows_would_change"].is_null() {
                summary["rows_would_change_why"] = json!(super::tools::not_counted_why(&[body.to_string()]));
            }
            (dry, at, summary)
        }),
        None => (DryRun::Failed("The dry run didn't finish.".into()), FailedAt::default(), Value::Null),
    }))
}

/// Where a failed dry run stopped: the agent's statement (1-based, of how
/// many), the name it had, and the database's DETAIL line; `error`: the
/// error's parts (SQLSTATE, code, DETAIL, HINT) when its text has them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct FailedAt {
    pub statement: Option<(usize, usize)>,
    pub name: Option<String>,
    pub detail: Option<String>,
    pub error: Option<jnana_db::DbError>,
    /// Where the server says the error is in the failed statement: 1-based
    /// line and column.
    pub position: Option<(usize, usize)>,
}

impl FailedAt {
    /// The `dry_run_failed` answer: "at statement 2 of 3 (its name)", the
    /// error, then its DETAIL, and the same as fields.
    pub(super) fn answer(&self, error: &str) -> Value {
        let at = match (self.statement, &self.name) {
            (Some((i, n)), Some(name)) if n > 1 => format!(" at statement {i} of {n} ({name})"),
            (Some((i, n)), None) if n > 1 => format!(" at statement {i} of {n}"),
            (_, Some(name)) => format!(" ({name})"),
            _ => String::new(),
        };
        let detail = self.detail.as_deref().map(|d| format!(" DETAIL: {d}")).unwrap_or_default();
        // The driver's "POSITION: n" line is not for reading.
        let error = jnana_db::error::without_position(error);
        let error = error.trim_end();
        let mut out = json!({ "status": "dry_run_failed", "message": format!("The dry run failed{at}, so nothing was run: {error}{detail}") });
        if let Some((line, column)) = self.position {
            out["position"] = json!({ "line": line, "column": column });
        }
        if let Some((i, n)) = self.statement {
            out["statement"] = json!(i);
            out["statements"] = json!(n);
        }
        if let Some(name) = &self.name {
            out["name"] = json!(name);
        }
        if let Some(e) = &self.error {
            super::tools::add_error_parts(&mut out, e);
        }
        if let Some(d) = &self.detail {
            out["detail"] = json!(d);
        }
        out
    }
}

/// [`FailedAt`] from the dry run's block: `failed` is the last statement it
/// sent (the one that failed), matched against the agent's statements of
/// `sql`; `names` are those statements' names (one per nameable statement);
/// `lines` the block's output.
pub(super) fn failed_at(sql: &str, engine: jnana_db::Engine, failed: Option<&str>, names: &[String], lines: &[&str]) -> FailedAt {
    let key = |s: &str| s.trim().trim_end_matches(';').split_whitespace().collect::<Vec<_>>().join(" ");
    let all: Vec<std::ops::Range<usize>> = jnana_db::sql::split_with_ranges(sql, engine).into_iter().filter(|r| !sql[r.clone()].trim().is_empty()).collect();
    let nameable = super::names::nameable(sql, engine);
    let at = failed.map(key).and_then(|f| all.iter().position(|r| key(&sql[r.clone()]) == f));
    let name = at.and_then(|i| nameable.iter().position(|r| *r == all[i])).and_then(|k| names.get(k)).filter(|n| !n.is_empty()).cloned();
    let error = super::tools::db_error_of(lines);
    let detail = error.as_ref().and_then(|e| e.detail.clone());
    FailedAt { statement: at.map(|i| (i + 1, all.len())), name, detail, error, position: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    use jnana_db::Engine::{MySql, Oracle, Postgres};

    #[test]
    fn a_statement_with_no_verb_gets_no_card() {
        assert!(unparsable("SELEC 1", MySql));
        assert!(!unparsable("SELECT 1", MySql), "a read");
        assert!(!unparsable("DELETE FROM t", Postgres), "a known write");
        assert!(!unparsable("DROP TABLE t", Oracle), "DDL");
    }

    /// Live retest 3: on read_write the real run's answer says its dry run
    /// (own step and block, rows_would_change) and why numbers skip one.
    #[test]
    fn the_real_run_says_its_dry_run() {
        let report = jnana_terminal::WriteReport { verb: Some("update"), table: Some("jnana_b".into()), rows: Some(1), keys: None, changes: Vec::new(), preview: None };
        let v = dry_summary(Some(26), Some(28), &DryRun::RolledBack(report));
        assert_eq!((v["step"].clone(), v["block"].clone(), v["rows_would_change"].clone()), (json!(26), json!(28), json!(1)));
        let message = v["message"].as_str().unwrap();
        assert!(message.contains("step 26, block 28, rolled back: it would change 1 row)"), "{message}");
        assert!(message.contains("skip one"), "{message}");
    }

    #[test]
    fn a_dry_run_names_only_the_agent_s_statement_not_its_preview() {
        let args = json!({ "name": "Mark two rows paid" });
        let sql = "UPDATE public.agent_test SET status = 'paid' WHERE id IN (2, 4);";
        let a = dry_run_args(&args, sql, "Testing", None, Postgres, false).expect("one statement, one name");
        assert_eq!(a["_names"], json!(["Mark two rows paid"]));
        assert_eq!(a["_named_by"], json!(["agent"]));
        let input = a["sql"].as_str().unwrap();
        assert!(input.starts_with("BEGIN;") && input.ends_with("ROLLBACK;"), "{input}");
        assert!(input.matches("SELECT").count() == 1, "the preview SELECT is added: {input}");
        // Named on the wrapped SQL, the preview would take a name: `run`
        // takes `_names` as given instead.
        let wrapped = super::super::names::require(&json!({}), input, Postgres).unwrap();
        assert_eq!(wrapped.len(), 2, "the preview and the update are both nameable: {wrapped:?}");
    }

    /// 14c: Jnana names a write the agent left unnamed.
    #[test]
    fn a_dry_run_without_a_name_gets_jnana_s() {
        let a = dry_run_args(&json!({}), "DELETE FROM t WHERE id = 1", "Testing", None, Postgres, false).unwrap();
        assert_eq!(a["_names"].as_array().map(Vec::len), Some(1));
        assert_eq!(a["_named_by"], json!(["jnana"]));
        let extra = dry_run_args(&json!({ "name": ["A", "B"] }), "DELETE FROM t WHERE id = 1", "Testing", None, Postgres, false).unwrap_err();
        assert_eq!(extra.code, super::super::errors::Code::NamesExtra);
    }

    /// The write path end to end (RuPay session, 8 Dec): an ask_writes DML
    /// `run` with one and with two statements reaches the approval card with
    /// one name per statement, and the preview SELECT is never named. The
    /// dry run's block takes `_names` (the agent's statements only); the
    /// real run, after the card, names the same statements from the same
    /// arguments.
    #[test]
    fn the_write_path_names_each_statement_once_and_never_the_preview() {
        for (sql, given) in [
            ("UPDATE orders SET status = 'paid' WHERE id = 2;", json!({ "name": "Mark order paid" })),
            ("UPDATE orders SET status = 'paid' WHERE id = 2;\nDELETE FROM refunds WHERE order_id = 2;", json!({ "name": ["Mark order paid", "Drop its refund"] })),
            ("UPDATE orders SET status = 'paid' WHERE id = 2;\nDELETE FROM refunds WHERE order_id = 2;", json!({ "name": "Mark order paid" })),
            ("UPDATE orders SET status = 'paid' WHERE id = 2;\nDELETE FROM refunds WHERE order_id = 2;", json!({})),
        ] {
            let statements = super::super::names::nameable(sql, Postgres).len();
            let dry = dry_run_args(&given, sql, "Testing", None, Postgres, false).unwrap();
            let dry_names = dry["_names"].as_array().unwrap().clone();
            assert_eq!(dry_names.len(), statements, "one name per statement in the dry run: {sql}");
            let input = dry["sql"].as_str().unwrap();
            if statements == 1 {
                assert!(input.contains("SELECT"), "the preview is part of the dry run: {input}");
            }
            for added in dry["_added"].as_array().unwrap() {
                let line = added.as_str().unwrap();
                assert!(!dry_names.iter().any(|n| line.contains(n.as_str().unwrap())), "a line Jnana added carries no name: {line}");
            }
            // The real run, once approved: the same names, in order.
            let real = super::super::names::require(&given, sql, Postgres).unwrap();
            assert_eq!(json!(real), json!(dry_names), "{sql}");
        }
    }

    /// 14e: inside an open transaction the dry run uses the savepoint.
    #[test]
    fn inside_a_transaction_the_dry_run_uses_a_savepoint() {
        let a = dry_run_args(&json!({ "name": "Mark paid" }), "UPDATE orders SET status = 'paid' WHERE id = 2", "Testing", None, Postgres, true).unwrap();
        let input = a["sql"].as_str().unwrap();
        assert!(input.starts_with("SAVEPOINT jnana_dry;"), "{input}");
        assert!(input.ends_with("ROLLBACK TO SAVEPOINT jnana_dry;\nRELEASE SAVEPOINT jnana_dry;"), "{input}");
        assert!(!input.contains("BEGIN"), "{input}");
        let (oracle, added) = super::super::object_tools::dry_run_input(Oracle, "DELETE FROM t WHERE id = 1", true);
        assert!(oracle.ends_with("ROLLBACK TO SAVEPOINT jnana_dry;"), "no RELEASE on Oracle: {oracle}");
        assert!(added.contains(&"SAVEPOINT jnana_dry;".to_string()));
        let (outside, _) = super::super::object_tools::dry_run_input(MySql, "DELETE FROM t WHERE id = 1", false);
        assert!(outside.starts_with("START TRANSACTION;") && outside.ends_with("ROLLBACK;"), "{outside}");
    }

    #[test]
    fn inside_a_transaction_only_what_a_savepoint_can_t_undo_skips_the_dry_run() {
        assert_eq!(savepoint_aware(None, true, "UPDATE t SET a = 1", Postgres), None, "a savepoint undoes it");
        assert!(savepoint_aware(None, true, "VACUUM t", Postgres).is_some(), "VACUUM can't run in a transaction");
        assert_eq!(savepoint_aware(None, false, "VACUUM t", Postgres), None, "outside one the terminal decides");
        let ddl = Some("CREATE commits as it runs on Oracle".to_string());
        assert!(savepoint_aware(ddl.clone(), true, "CREATE TABLE x (a int)", Oracle).unwrap().contains("commits it on Oracle"));
        assert_eq!(savepoint_aware(ddl.clone(), false, "CREATE TABLE x (a int)", Oracle), ddl);
    }

    #[test]
    fn a_failed_batch_dry_run_says_which_statement_and_the_detail() {
        let sql = "INSERT INTO jnana_x VALUES (4,'d'); INSERT INTO jnana_x VALUES (1,'dup'); INSERT INTO jnana_x VALUES (5,'e')";
        let names = vec!["Insert row 4".to_string(), "Insert duplicate row 1".to_string(), "Insert row 5".to_string()];
        let lines = ["ERROR:  duplicate key value violates unique constraint \"jnana_x_pkey\"", "DETAIL:  Key (id)=(1) already exists."];
        let at = failed_at(sql, Postgres, Some("INSERT INTO jnana_x VALUES (1,'dup');"), &names, &lines);
        assert_eq!((at.statement, at.name.as_deref(), at.detail.as_deref()), (Some((2, 3)), Some("Insert duplicate row 1"), Some("Key (id)=(1) already exists.")));
        let out = at.answer("ERROR:  duplicate key value violates unique constraint \"jnana_x_pkey\"");
        assert_eq!(out["status"], "dry_run_failed");
        assert_eq!((out["statement"].as_u64(), out["statements"].as_u64()), (Some(2), Some(3)));
        let message = out["message"].as_str().unwrap();
        assert!(message.starts_with("The dry run failed at statement 2 of 3 (Insert duplicate row 1), so nothing was run: ERROR:"), "{message}");
        assert!(message.ends_with("DETAIL: Key (id)=(1) already exists."), "{message}");
        assert_eq!(out["detail"], "Key (id)=(1) already exists.");
        // With the code in the text: its SQLSTATE too.
        let coded = failed_at(sql, Postgres, None, &names, &["ERROR 23505: duplicate key value violates unique constraint \"jnana_x_pkey\"", "DETAIL: Key (id)=(1) already exists."]);
        let out = coded.answer("ERROR: duplicate key");
        assert_eq!((out["sqlstate"].as_str(), out["db_code"].as_str(), out["detail"].as_str()), (Some("23505"), Some("23505"), Some("Key (id)=(1) already exists.")));
    }

    #[test]
    fn a_failed_dry_run_of_jnana_s_own_line_names_no_statement() {
        let at = failed_at("UPDATE t SET a = 1 WHERE id = 2", Postgres, Some("BEGIN"), &["Set a".into()], &["ERROR: oops"]);
        assert_eq!(at, FailedAt::default());
        assert_eq!(at.answer("ERROR: oops")["message"], "The dry run failed, so nothing was run: ERROR: oops");
        let one = failed_at("UPDATE t SET a = 1 WHERE id = 2", Postgres, Some("UPDATE t SET a = 1 WHERE id = 2"), &["Set a".into()], &[]);
        assert_eq!(one.answer("ERROR: x")["message"], "The dry run failed (Set a), so nothing was run: ERROR: x");
    }

    /// A cancelled approval answers cancelled: nothing ran, nothing will.
    #[test]
    fn a_cancelled_approval_never_runs() {
        let a = cancelled_answer("its terminal was closed");
        assert_eq!(a["status"], "cancelled");
        assert!(a["message"].as_str().unwrap().contains("its terminal was closed. Nothing ran, and it won't run later"));
    }

    /// A dry run still running is neither failed nor runnable: the answer
    /// says so and what to do.
    #[test]
    fn a_dry_run_still_running_is_not_a_failure() {
        let a = still_running(7);
        assert_eq!(a["status"], "running");
        assert_eq!(a["block"], 7);
        assert_eq!(a["next"], "wait, read_terminal, or stop");
        assert!(a["message"].as_str().unwrap().contains("the real run hasn't started"));
        assert_ne!(a["status"], "dry_run_failed");
    }

    /// PostgreSQL's position: never "POSITION: 15" in the message, and
    /// given as line and column.
    #[test]
    fn a_failed_dry_run_says_where_and_hides_the_position_line() {
        let at = FailedAt { position: Some((2, 5)), ..Default::default() };
        let out = at.answer("ERROR:  column \"nme\" does not exist\nPOSITION: 15");
        assert_eq!(out["message"], "The dry run failed, so nothing was run: ERROR:  column \"nme\" does not exist");
        assert_eq!(out["position"], json!({ "line": 2, "column": 5 }));
        assert!(FailedAt::default().answer("ERROR: x").get("position").is_none());
    }
}
