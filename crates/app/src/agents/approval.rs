//! Ask before writes (issue #85; phase 19): on a connection whose access is
//! Ask before writes, the agent's `run` of a write waits in the agent's
//! terminal for Allow or Deny. Reads run at once. No automatic dry
//! run (live QA 13 Dec, the user's call): the agent may call dry_run itself.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_connections::ConnectionRegistry;
use jnana_db::{AgentAccess, Environment};
use jnana_terminal::{ApprovalAnswer, ApprovalKind, TerminalTab};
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

/// Phase 19 (canvas WR1–WR2): whether Jnana appends its COMMIT to an
/// agent's write that is allowed to run. An agent commits the way the user
/// does: only under its own Autocommit (`autocommit`), where the session
/// would leave the write open ([`commits_on_allow`]), and never inside its
/// own transaction (`own_open`). Allow, Always allow and Read and write
/// are permission to write, never to commit.
pub(super) fn jnana_commits(sql: &str, engine: jnana_db::Engine, confirms_commits: bool, own_open: bool, autocommit: bool) -> bool {
    autocommit && !own_open && commits_on_allow(sql, engine, confirms_commits)
}

/// What the agent asked for, for a card that ended without running it:
/// the write, its kind, and its dry run when there was one.
struct Asked<'a> {
    sql: &'a str,
    kind: Option<jnana_db::AllowKind>,
    dry: Option<&'a Value>,
    /// A code block (its card says so; no allow kind covers it).
    code: bool,
}

fn stopped(tab: &Entity<TerminalTab>, answer: Option<ApprovalAnswer>, what: &str, asked: Asked<'_>, cx: &mut AsyncApp) -> Approval {
    set_state(tab, AgentState::Idle, cx);
    if let Some(why) = take_cancelled(tab, cx) {
        return Approval::Stopped(cancelled_answer(&why));
    }
    // Where its transaction stands, as a run's answer says it (live retest
    // 5: Don't run said only "declined").
    let transaction = cx.update(|cx| super::tools::transaction_in(tab.read(cx), cx)).unwrap_or_else(|| json!({ "open": false }));
    let mut out = match answer {
        Some(_) => {
            let after = if asked.dry.is_some() { " after a dry run" } else { "" };
            json!({
                "status": "declined",
                "by": "user_on_card",
                "card": what,
                "message": format!("You were asked on the card{after}; the user chose Deny on it. Nothing was written."),
            })
        }
        None => {
            cx.update(|cx| tab.update(cx, |tab, cx| tab.withdraw_approval(cx)));
            json!({ "status": "no_answer", "card": what, "message": "The user didn't answer in 10 minutes. Nothing ran." })
        }
    };
    // Master query list C6 (13 Dec): a denied code block said kind null.
    out["kind"] = json!(asked.kind.map(jnana_db::AllowKind::word).or(asked.code.then_some("code block")));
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
#[allow(clippy::too_many_arguments)]
pub(super) async fn approve(
    _client: ClientId,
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
    // The agent's own transaction (its BEGIN, the user's decision 13 Dec)
    // holds nothing back: its writes go in it, asked as usual.
    let (check, txn_open, engine) =
        cx.update(|cx| (tab.read(cx).check_writes(sql, cx), tab.read(cx).txn(cx).is_some() && tab.read(cx).agent_own_txn().is_none(), tab.read(cx).engine()));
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
    // Live QA D3: one write waits on the user's transaction at a time. A
    // second one would replace the first on the Commit bar and race it, so
    // it is refused, saying why; reads still run.
    if cx.update(|cx| tab.read(cx).holds_write()) {
        let title = cx.update(|cx| tab.read(cx).title().to_string());
        return Err(second_held_write(&title));
    }
    // Live QA (13 Dec, the user's call): no automatic dry run, anywhere. The
    // card asks only who, what kind and where; the agent may still call
    // dry_run itself, which the user sees as its own step.
    // A procedural block or procedure call always waits for the user's
    // Allow, also on Read and write.
    let procedural = forced.or_else(|| procedural_reason(sql, engine));
    // Always allow (canvas agent-allow): the user's choice for this agent's
    // kind of write here, never on Production (the stored check says so)
    // and never for procedural code (it has no kind).
    let always = cx.update(|cx| {
        let agent = tab.read(cx).agent_name()?.to_string();
        let profile = ConnectionRegistry::global(cx).read(cx).profile(tab.read(cx).connection()).cloned()?;
        let kind = jnana_db::AllowKind::of_script(sql, engine)?;
        let since = AppPrefs::global(cx).prefs().agents.allowed(&agent, &profile, kind)?.to_string();
        Some((agent, kind, since))
    });
    // Phase 19 (option 3): one connection holds one transaction. While the
    // user's is open in the tab, the agent's write can't run in its own: no
    // shortcut (Always allow, Read and write) runs it yet. It waits, with no
    // card (13 Dec), until the user commits or rolls back; then it is
    // evaluated again (see `hold_for_user_txn` below).
    let held = txn_open;
    if let Some((agent, kind, since)) = always
        && procedural_reason(sql, engine).is_none()
        && !held
    {
        let how = format!("Always allowed · {} {}", super::allow::owned_kind(Some(&agent), kind), super::tools::since_word(&since));
        return Ok(Approval::AlwaysAllowed { how, kind, since, dry: None });
    }
    // Read and write: no question.
    if access == Some(AgentAccess::ReadWrite) && procedural.is_none() && !held {
        return Ok(Approval::Allowed { how: "without asking · Read and write here".into(), dry: None });
    }
    let confirm = production.then(|| name.clone());
    // The write's kind (edits, deletes…), said in the card's answer.
    let write_kind = jnana_db::AllowKind::of_script(sql, engine);
    let agent = cx.update(|cx| tab.read(cx).agent_name().unwrap_or("The agent").to_string());
    let title = cx.update(|cx| tab.read(cx).title().to_string());
    // One system notification for this approval, whatever its cards.
    let key = call_key(args);
    // 13 Dec (the user's call, one prompt): while the user's transaction is
    // open here, no card. The Commit bar says the agent waits; once it ends
    // (Commit or Roll back) the write is evaluated again: it runs when
    // always allowed (or on Read and write), else its card comes.
    if held {
        if let Some(stop) = hold_for_user_txn(args, tab, sql, write_kind, &agent, &title, &name, t, &key, cx).await {
            return Ok(stop);
        }
        return Box::pin(approve(_client, args, tab, sql, reason, question, t, cx)).await;
    }
    // No dry run before the card (live QA 13 Dec): nothing of the agent's
    // runs until the user's Allow.
    let dry_said: Option<Value> = None;
    cx.update(|cx| tab.update(cx, |tab, _| tab.set_last_dry_run(None)));
    // The real run (phase 19): Allow is permission to write, never to
    // commit. Jnana commits it only under the agent's own Autocommit (where
    // the session would leave it open); with its Autocommit off the write
    // leaves the agent's own transaction open. While the user's transaction
    // is open the card holds it (Allow off) until it ends. Never inside the
    // agent's own transaction: its COMMIT ends that.
    let commits = cx.update(|cx| {
        let t = tab.read(cx);
        jnana_commits(sql, engine, confirms_commits, t.agent_own_txn().is_some(), t.agent_autocommit(t.agent_name().unwrap_or_default(), cx))
    });
    let is_code = procedural.is_some();
    cx.update_window(t.window, |_, window, cx| {
        tab.update(cx, |tab, cx| {
            tab.ask_approval(sql, reason, None, ApprovalKind::Real { commits }, confirm.clone(), window, cx)?;
            tab.label_approval_line(super::names::sent(args).into_iter().next(), reason, cx);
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
    let wanted = if held { format!("It waits for your Commit or Roll back in {title}") } else { format!("It wants to write in {title}") };
    // Board LN4: a held write waits for a Commit, not an OK.
    set_state(tab, if held { AgentState::WaitingCommit(title.to_string()) } else { AgentState::WaitingOk(wanted.clone()) }, cx);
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
        other => Ok(stopped(tab, other, "allow", Asked { sql, kind: write_kind, dry: dry_said.as_ref(), code: is_code }, cx)),
    }
}

/// The agent's write waits, with no card, while the user's own transaction
/// is open on `tab` (13 Dec, one prompt). `None`: the transaction ended, so
/// the caller evaluates the write again; `Some`: the wait was cancelled or
/// ran out (nothing ran).
#[allow(clippy::too_many_arguments)]
async fn hold_for_user_txn(
    args: &Value,
    tab: &Entity<TerminalTab>,
    sql: &str,
    kind: Option<jnana_db::AllowKind>,
    agent: &str,
    title: &str,
    name: &str,
    t: &Target,
    key: &str,
    cx: &mut AsyncApp,
) -> Option<Approval> {
    let wait = args.get("approval_wait_ms").and_then(Value::as_u64).map_or(ANSWER_WAIT, Duration::from_millis);
    let request = args.get("_request").and_then(Value::as_str).map(str::to_string);
    let id = tab.entity_id();
    cx.update(|cx| {
        let connection = Some(tab.read(cx).connection());
        cx.default_global::<Waits>().0.insert(id, Wait { request, cancelled: None, connection });
        // Live QA D2: the Commit bar says the name the agent sent.
        let sent = super::names::sent(args).into_iter().next();
        tab.update(cx, |tab, cx| tab.hold_write(sql, sent, cx));
    });
    let wanted = format!("It waits for your Commit or Roll back in {title}");
    // Board LN4: a Commit it waits for, not an OK.
    set_state(tab, AgentState::WaitingCommit(title.to_string()), cx);
    call_user(t, key, &format!("{agent} {} on {name}", wanted.trim_start_matches("It ")), cx);
    let cancelled = |cx: &mut AsyncApp| cx.update(|cx| cx.default_global::<Waits>().0.get(&id).is_some_and(|w| w.cancelled.is_some()));
    let begun = Instant::now();
    loop {
        if cancelled(cx) {
            cx.update(|cx| tab.update(cx, |tab, cx| tab.release_held_write(cx)));
            return Some(stopped(tab, None, "held write", Asked { sql, kind, dry: None, code: false }, cx));
        }
        // Live QA D7: the terminal withdrew it (its code run was stopped):
        // it is cancelled for good, never evaluated again, so no card
        // comes once the user commits.
        if cx.update(|cx| !tab.read(cx).holds_write()) {
            return Some(held_write_withdrawn(tab, cx));
        }
        if cx.update(|cx| tab.read(cx).txn(cx).is_none()) {
            cx.update(|cx| {
                cx.default_global::<Waits>().0.remove(&id);
                tab.update(cx, |tab, cx| tab.release_held_write(cx));
            });
            return None;
        }
        if begun.elapsed() > wait {
            // stopped() withdraws it with "No answer in 10 minutes".
            cx.update(|cx| cx.default_global::<Waits>().0.remove(&id));
            return Some(stopped(tab, None, "held write", Asked { sql, kind, dry: None, code: false }, cx));
        }
        sleep(cx, POLL).await;
    }
}

/// The held write the terminal withdrew before the user's transaction
/// ended (live QA D7: the code run was stopped): cancelled, never run.
fn held_write_withdrawn(tab: &Entity<TerminalTab>, cx: &mut AsyncApp) -> Approval {
    set_state(tab, AgentState::Idle, cx);
    let why = take_cancelled(tab, cx).unwrap_or_else(|| HELD_WITHDRAWN.to_string());
    Approval::Stopped(cancelled_answer(&why))
}

/// The refusal of a write while an earlier one of the agent's waits on the
/// user's open transaction in terminal `title` (live QA D3).
fn second_held_write(title: &str) -> AgentError {
    super::errors::err(
        super::errors::Code::TransactionOpen,
        format!("Your earlier write waits for the user's Commit or Roll back in {title}, so this write wasn't run (nothing was sent). Reads still run, in the user's transaction."),
    )
    .hint("Wait for the earlier write's answer, then send this one again.")
}

/// Why a held write the terminal withdrew didn't run.
const HELD_WITHDRAWN: &str = "the agent's code run ended while the write waited for the user's Commit or Roll back";

/// Why `sql` is never dry-run because it holds procedural code (a PL/SQL
/// or DO block, a procedure call), shown on the approval card.
fn procedural_reason(sql: &str, engine: jnana_db::Engine) -> Option<String> {
    jnana_db::sql::split_with_ranges(sql, engine)
        .into_iter()
        .filter_map(|r| sql.get(r))
        .find_map(|stmt| super::check_tools::procedural_kind(stmt, engine))
        .map(|what| format!("{what} can't be dry-run: running it twice could repeat its side effects or commit inside it"))
}

#[cfg(test)]
mod tests {
    use super::*;

    use jnana_db::Engine::{MySql, Oracle, Postgres};

    /// Phase 19: Jnana commits an agent's allowed write only under the
    /// agent's own Autocommit; off, the write stays in its own transaction.
    #[test]
    fn jnana_commits_only_under_the_agents_autocommit() {
        let update = "UPDATE t SET a = 1 WHERE id = 1";
        // Autocommit on: Jnana's COMMIT where the session leaves it open.
        assert!(jnana_commits(update, Postgres, true, false, true), "Confirm commits on");
        assert!(jnana_commits(update, Oracle, false, false, true), "Oracle never autocommits");
        assert!(!jnana_commits(update, Postgres, false, false, true), "the session commits it by itself");
        // Autocommit off: never, whatever let it run.
        assert!(!jnana_commits(update, Postgres, true, false, false));
        assert!(!jnana_commits(update, Oracle, false, false, false));
        // Inside its own transaction its COMMIT ends it.
        assert!(!jnana_commits(update, Postgres, true, true, true));
        assert!(!jnana_commits("begin; update t set a = 1 where id = 1", Postgres, true, false, true), "its BEGIN");
    }

    #[test]
    fn a_statement_with_no_verb_gets_no_card() {
        assert!(unparsable("SELEC 1", MySql));
        assert!(!unparsable("SELECT 1", MySql), "a read");
        assert!(!unparsable("DELETE FROM t", Postgres), "a known write");
        assert!(!unparsable("DROP TABLE t", Oracle), "DDL");
    }

    /// 14e: the agent's own dry_run, inside an open transaction, uses a
    /// savepoint.
    #[test]
    fn inside_a_transaction_the_dry_run_uses_a_savepoint() {
        let (input, _) = super::super::object_tools::dry_run_input(Postgres, "UPDATE orders SET status = 'paid' WHERE id = 2", true);
        assert!(input.starts_with("SAVEPOINT jnana_dry;"), "{input}");
        assert!(input.ends_with("ROLLBACK TO SAVEPOINT jnana_dry;\nRELEASE SAVEPOINT jnana_dry;"), "{input}");
        assert!(!input.contains("BEGIN"), "{input}");
        let (oracle, added) = super::super::object_tools::dry_run_input(Oracle, "DELETE FROM t WHERE id = 1", true);
        assert!(oracle.ends_with("ROLLBACK TO SAVEPOINT jnana_dry;"), "no RELEASE on Oracle: {oracle}");
        assert!(added.contains(&"SAVEPOINT jnana_dry;".to_string()));
        let (outside, _) = super::super::object_tools::dry_run_input(MySql, "DELETE FROM t WHERE id = 1", false);
        assert!(outside.starts_with("START TRANSACTION;") && outside.ends_with("ROLLBACK;"), "{outside}");
    }

    /// A cancelled approval answers cancelled: nothing ran, nothing will.
    #[test]
    fn a_cancelled_approval_never_runs() {
        let a = cancelled_answer("its terminal was closed");
        assert_eq!(a["status"], "cancelled");
        assert!(a["message"].as_str().unwrap().contains("its terminal was closed. Nothing ran, and it won't run later"));
    }

    /// Live QA D7: a held write withdrawn by its code run's stop answers
    /// cancelled, saying it won't run later.
    #[test]
    fn a_withdrawn_held_write_answers_cancelled() {
        let a = cancelled_answer(HELD_WITHDRAWN);
        assert_eq!(a["status"], "cancelled");
        let m = a["message"].as_str().unwrap();
        assert!(m.contains("code run ended") && m.contains("won't run later"), "{m}");
    }

    /// Live QA D3: a second write while one is held is refused truthfully
    /// (no card is open; the earlier write waits for the user's Commit).
    #[test]
    fn a_second_write_behind_a_held_one_is_refused_truthfully() {
        let e = second_held_write("Qa19Bot · Terminal 7").to_json();
        assert_eq!(e["code"], "transaction_open");
        let m = e["message"].as_str().unwrap();
        assert!(m.contains("earlier write waits for the user's Commit or Roll back in Qa19Bot · Terminal 7") && m.contains("wasn't run"), "{m}");
        assert!(!m.contains("card"), "there is no card: {m}");
    }
}
