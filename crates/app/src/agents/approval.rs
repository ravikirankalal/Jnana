//! Ask before writes (issue #85; phase 19): on a connection whose access is
//! Ask before writes, the agent's `run` of a write waits in the agent's
//! terminal for Allow or Deny. Reads run at once. Nothing of the agent's
//! runs before the user's answer: the card is the only decision.
//!
//! Not here: how the write then runs and what the agent is told of it
//! (`tools`), or a file's own questions (`file_tools::confirm`).

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_connections::{ConnectionRegistry, SessionKey};
use super::access::AgentAccess;
use jnana_terminal::{ApprovalAnswer, ApprovalKind, TerminalTab};
use jnana_ui::AppPrefs;
use serde_json::{Value, json};

use super::attention::call_user;
use super::errors::{AgentError, tab_refusal, window_gone};
use super::collab_tools::set_state;
use super::tools::{clock_now, sleep, waited_since};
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
    /// "you typed shop-pg"). It never commits: the agent sends COMMIT.
    /// `kind`: the write's kind, for the answer's `by: "user_on_card"`;
    /// `always_since`: the card's Always allow was chosen, since then (live
    /// retest 5: card answers said neither). The card never carries Jnana's
    /// safety question: those never ask on an agent's statement (the user,
    /// 16 Dec).
    /// `word`: a door card's, for what it showed (#282).
    Approved { how: String, kind: Option<jnana_db::AllowKind>, always_since: Option<String>, word: Option<jnana_db::Word> },
    /// The user's Always allow for this agent's `kind` here (canvas
    /// agent-allow): it runs without a question, marked "Always allowed"
    /// (`how`), and its answer says `by: "always_allow"`. `since`: when the
    /// user chose it.
    AlwaysAllowed { how: String, kind: jnana_db::AllowKind, since: String },
    /// Declined or not answered: the agent's reply, nothing ran.
    Stopped(Value),
}

/// The approvals waiting on each terminal: the request they answer (a run
/// that waits as a request), and why one was cancelled (its terminal
/// closed, Stop, the agent left). A cancelled approval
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

/// The statement of `args` has gone (a request's; other calls say their own).
pub(super) fn note_sent(args: &Value, cx: &mut gpui_kit::App) {
    if let Some(request) = args.get("_request").and_then(Value::as_str)
        && let Some(hub) = super::Hub::try_global(cx)
    {
        hub.update(cx, |h, _| {
            if let Some(r) = h.requests.get_mut(request) {
                r.sent = true;
            }
        });
    }
}

/// The `ask_to_run` of `args` is in `tab`'s prompt, as `sql`.
pub(super) fn note_asked(args: &Value, tab: &Entity<TerminalTab>, sql: &str, cx: &mut gpui_kit::App) {
    if let Some(request) = args.get("_request").and_then(Value::as_str)
        && let Some(hub) = super::Hub::try_global(cx)
    {
        let asked = (tab.downgrade(), sql.to_string());
        hub.update(cx, |h, _| {
            if let Some(r) = h.requests.get_mut(request) {
                r.asked = Some(asked);
            }
        });
    }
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
    // The connection went: listed as not run, so a code run's step is too.
    if super::closing::is_gone(why) {
        return json!({ "status": "not_run", "message": format!("The statement did not run: {why}. It won't run later.") });
    }
    json!({ "status": "cancelled", "message": format!("The approval was cancelled: {why}. Nothing ran, and it won't run later.") })
}

/// The transaction of the agent's own that a write waiting on its card
/// would join.
pub(super) type BuiltOn = (SessionKey, jnana_db::TxnId);

/// Whose transaction the write on the card joins: the terminal's own
/// session's, or (a file's run) the file tab's session's.
#[derive(Clone, Copy)]
pub(super) enum Joins {
    Terminal,
    File(Option<BuiltOn>),
}

/// The one open on `key` now.
pub(super) fn built_on(key: SessionKey, cx: &gpui_kit::App) -> Option<BuiltOn> {
    ConnectionRegistry::global(cx).read(cx).txn(key).map(|t| (key, t.id))
}

const ROLLED_BACK: &str = "the transaction your earlier changes were in was rolled back while the card waited";

/// Why a write still waiting must not run: its code run is over, or the
/// transaction it builds on is gone.
fn closed_why(args: &Value, built_on: Option<BuiltOn>, cx: &gpui_kit::App) -> Option<&'static str> {
    if let Some(why) = super::halt::run_over(args, cx) {
        return Some(why);
    }
    let (key, noted) = built_on?;
    let open = ConnectionRegistry::global(cx).read(cx).txn(key).map(|t| t.id);
    // Gone without having committed: it may have committed and another
    // begun and ended since, and a committed one is never called rolled back.
    (open != Some(noted) && super::wait_tools::status_of(key, noted, cx) != Some("committed")).then_some(ROLLED_BACK)
}

/// How long the card waits for the user's answer (Activity says this real
/// time when nobody answered).
pub(super) fn card_wait(args: &Value) -> Duration {
    args.get("approval_wait_ms").and_then(Value::as_u64).map_or(ANSWER_WAIT, Duration::from_millis)
}

/// Waits for the answer to the card on `tab`; `None`: no answer in time,
/// or the approval was cancelled.
async fn answer(tab: &Entity<TerminalTab>, args: &Value, built_on: Option<BuiltOn>, cx: &mut AsyncApp) -> Option<ApprovalAnswer> {
    let wait = card_wait(args);
    let request = args.get("_request").and_then(Value::as_str).map(str::to_string);
    let id = tab.entity_id();
    cx.update(|cx| {
        let connection = Some(tab.read(cx).connection());
        cx.default_global::<Waits>().0.insert(id, Wait { request, cancelled: None, connection });
    });
    let cancelled = |cx: &mut AsyncApp| cx.update(|cx| cx.default_global::<Waits>().0.get(&id).is_some_and(|w| w.cancelled.is_some()));
    let begun = clock_now(cx);
    loop {
        // The run is over, or the transaction the write builds on is gone:
        // the caller takes the card back.
        if cancelled(cx) || cx.update(|cx| closed_why(args, built_on, cx)).is_some() {
            return None;
        }
        if let Some(a) = cx.update(|cx| tab.read(cx).approval_answer()) {
            cx.update(|cx| cx.default_global::<Waits>().0.remove(&id));
            return Some(a);
        }
        if waited_since(begun, cx) > wait || !cx.update(|cx| tab.read(cx).awaits_approval()) {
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

/// What the agent asked for, for a card that ended without running it:
/// the write and its kind.
struct Asked<'a> {
    sql: &'a str,
    kind: Option<jnana_db::AllowKind>,
}

/// `d` as an unanswered card says it: "10 minutes", "45 seconds".
fn waited_words(d: Duration) -> String {
    let (n, unit) = if d.as_secs() >= 60 { (d.as_secs() / 60, "minute") } else { (d.as_secs(), "second") };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// `waited`: how long the card or held write waited, should nobody have answered.
fn stopped(tab: &Entity<TerminalTab>, answer: Option<ApprovalAnswer>, what: &str, asked: Asked<'_>, waited: Duration, cx: &mut AsyncApp) -> Approval {
    set_state(tab, AgentState::Idle, cx);
    if let Some(why) = take_cancelled(tab, cx) {
        return Approval::Stopped(cancelled_answer(&why));
    }
    // Where its transaction stands, as a run's answer says it (live retest
    // 5: Don't run said only "declined").
    let transaction = cx.update(|cx| super::tools::transaction_in(tab.read(cx), cx)).unwrap_or_else(|| json!({ "open": false }));
    let mut out = match answer {
        Some(_) => json!({
            "status": "declined",
            "by": "user_on_card",
            "card": what,
            "message": "You were asked on the card; the user chose Deny on it. Nothing was written.",
        }),
        None => {
            let words = waited_words(waited);
            let message = format!("The user didn't answer in {words}. Nothing ran.");
            cx.update(|cx| tab.update(cx, |tab, cx| tab.withdraw_approval(&words, cx)));
            json!({ "status": "no_answer", "card": what, "message": message })
        }
    };
    // Master query list C6 (13 Dec): a denied code block said kind null.
    // 16 Dec (the user): a code block is a write like any other.
    out["kind"] = json!(asked.kind.unwrap_or(jnana_db::AllowKind::Writes).word());
    out["step"] = Value::Null;
    out["transaction"] = transaction;
    out["not_run"] = json!([asked.sql.trim()]);
    Approval::Stopped(out)
}

/// Why a statement of `sql` can't be proven to only read on `tab`'s
/// connection ([`jnana_db::unproven`]), if one can't.
pub(super) async fn unproven_write(tab: &Entity<TerminalTab>, sql: &str, engine: jnana_db::Engine, cx: &mut AsyncApp) -> Option<String> {
    let (connection, schema, settings) = cx.update(|cx| {
        let tab = tab.read(cx);
        let session = tab.session().cloned();
        (
            ConnectionRegistry::global(cx).read(cx).connection(tab.connection()),
            session.as_ref().and_then(|s| s.current_schema()),
            session.and_then(|s| s.server_settings()),
        )
    });
    let connection = connection?;
    let statements = jnana_db::sql::split_statements_in(sql, engine, settings);
    let found = jnana_ui::on_tokio(cx, async move { connection.unproven_writes(&statements, schema.as_deref()).await }).await;
    found.into_iter().next().map(|hidden| hidden.why)
}

/// Writes the waiting write down ([`crate::agent_steps::Card`]).
fn keep_card(args: &Value, tab: &Entity<TerminalTab>, sql: &str, reason: &str, who: Option<&str>, agent: &str, cx: &mut AsyncApp) -> Option<u64> {
    cx.update(|cx| {
        let t = tab.read(cx);
        let code = args.get("_code_step").and_then(|c| Some((c.get("run")?.as_str()?.to_string(), u32::try_from(c.get("n")?.as_u64()?).ok()?)));
        let card = crate::agent_steps::Card {
            connection: t.connection(),
            sql: sql.to_string(),
            name: args.get("name").and_then(Value::as_str).map(str::to_string),
            reason: reason.to_string(),
            actor: who.map(str::to_string),
            agent_name: agent.to_string(),
            terminal: t.id(),
            place: t.title().to_string(),
            code,
        };
        crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| s.card_waits(card, cx))
    })
}

fn card_gone(card: Option<u64>, cx: &mut AsyncApp) {
    if let Some(uid) = card {
        cx.update(|cx| crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| s.card_gone(uid, cx)));
    }
}

/// Asks the user before the agent's `sql` runs in `tab`, when the access
/// there is Ask before writes and `sql` writes: one card, the same on
/// every connection, Production included (16 Dec: no typed name).
#[allow(clippy::too_many_arguments)]
pub(super) async fn approve(
    _client: ClientId,
    args: &Value,
    tab: &Entity<TerminalTab>,
    sql: &str,
    reason: &str,
    joins: Joins,
    t: &Target,
    cx: &mut AsyncApp,
) -> Result<Approval, AgentError> {
    let (access, name) = cx.update(|cx| {
        let connection = tab.read(cx).connection();
        let profile = ConnectionRegistry::global(cx).read(cx).profile(connection).cloned();
        match profile {
            Some(p) => (Some(super::access::access_of(&p)), p.display_name()),
            None => (None, String::new()),
        }
    });
    if access != Some(AgentAccess::AskWrites) {
        return Ok(Approval::NotNeeded);
    }
    // Who writes: the terminal's own agent, or (board AN5: the same rules
    // in the user's terminal) the agent working there as a guest.
    let who = cx.update(|cx| tab.read(cx).agent_name().map(str::to_string).or_else(|| super::Hub::global(cx).read(cx).client_name(_client)));
    // The agent's own transaction (its BEGIN, the user's decision 13 Dec)
    // holds nothing back: its writes go in it, asked as usual.
    let (check, txn_open, engine) =
        cx.update(|cx| (tab.read(cx).check_writes(sql, cx), tab.read(cx).txn(cx).is_some() && tab.read(cx).agent_own_txn().is_none(), tab.read(cx).engine()));
    // Board `shared-transaction` (#282): the session may want the user's word
    // for this, whatever it is called. Reached once the app's blanket refusal
    // goes: until then a transaction with the user's in it holds it (below).
    if !txn_open
        && matches!(joins, Joins::Terminal)
        && let Some(approval) = ask_the_door(_client, args, tab, sql, reason, who.as_deref(), &name, t, cx).await?
    {
        return Ok(approval);
    }
    // A file's writes are asked always, like procedural code.
    let file_writes = args.get("_file_writes").and_then(Value::as_bool).unwrap_or(false);
    // A read by its words that the server can't be held to (a function with
    // its own transaction): a possible write, asked like one, saying why.
    let hidden = if check.writes { None } else { unproven_write(tab, sql, engine, cx).await };
    let why = hidden.map(|why| format!("{why} {reason}"));
    let asked = why.as_deref().unwrap_or(reason);
    // Procedural code may write whatever its statements say: asked always.
    if !check.writes && why.is_none() && !file_writes && !holds_procedural_code(sql, engine) {
        return Ok(Approval::NotNeeded);
    }
    // Its only "writes" are statements no server can parse: no card, the
    // server's syntax error comes back.
    if !file_writes && why.is_none() && !holds_procedural_code(sql, engine) {
        let statements = jnana_db::sql::split_statements(sql, engine);
        let writes: Vec<&String> = statements.iter().filter(|s| jnana_db::safety::is_write(s, engine)).collect();
        if !writes.is_empty() && writes.iter().all(|s| unparsable(s, engine) || transaction_control(s, engine)) {
            return Ok(Approval::NotNeeded);
        }
    }
    // What the server refuses inside the agent's own transaction (or one
    // its input opens) is refused at once, with the reason, as the person's
    // terminal does: no card with its Allow off.
    if !txn_open
        && let Some((verb, sessions)) = cx.update(|cx| tab.read(cx).refused_inside_txn(sql, cx))
    {
        return Ok(Approval::Stopped(refused_answer(&verb, sessions, sql, engine)));
    }
    // Live QA D3: one write waits on the user's transaction at a time. A
    // second one would replace the first on the Commit bar and race it, so
    // it is refused, saying why; reads still run.
    if cx.update(|cx| tab.read(cx).holds_write()) {
        let title = cx.update(|cx| tab.read(cx).title().to_string());
        return Err(second_held_write(&title));
    }
    // The card asks only who, what kind and where; nothing runs before it.
    // Always allow (canvas agent-allow): the user's choice for this agent's
    // writes here, Production too, code blocks too (16 Dec: a code block
    // is a write, no type of its own).
    let always = cx.update(|cx| {
        let agent = who.clone()?;
        // A file's writes (`_file_writes`) and code blocks are writes too.
        let kind = jnana_db::AllowKind::of_script(sql, engine)
            .or_else(|| (file_writes || why.is_some() || holds_procedural_code(sql, engine)).then_some(jnana_db::AllowKind::Writes))?;
        // Board AC: the agent's grant, the same on every connection.
        let since = AppPrefs::global(cx).prefs().agents.allowed(&agent, kind)?.to_string();
        Some((agent, kind, since))
    });
    // Phase 19 (option 3): one connection holds one transaction. While the
    // user's is open in the tab, the agent's write can't run in its own: no
    // shortcut (Always allow, Read and write) runs it yet. It waits, with no
    // card (13 Dec), until the user commits or rolls back; then it is
    // evaluated again (see `hold_for_user_txn` below).
    let held = txn_open;
    if let Some((agent, kind, since)) = always
        && !held
    {
        // On the block, so as the screen says times.
        let how = format!("Always allowed · {} since {}", super::allow::owned_kind(Some(&agent), kind), super::tools::since_clock(&since));
        return Ok(Approval::AlwaysAllowed { how, kind, since });
    }
    // The write's kind ("writes"), said in the card's answer.
    let write_kind = jnana_db::AllowKind::of_script(sql, engine).or(Some(jnana_db::AllowKind::Writes));
    // B2 (Run 7): the user knows the agent by one name, its session's
    // registered name ({agent}): never the program's, never "The agent".
    let agent = cx.update(|cx| super::name_of_agent(_client, tab, cx));
    // A guest's card shows its registered name (`who` stays the key).
    if let Some(program) = who.as_deref()
        && cx.update(|cx| tab.read(cx).agent_name().is_none())
    {
        cx.update(|cx| {
            super::name_guest(_client, tab, program, cx);
            // Run 8: a code run's wait names this terminal, where its card is.
            super::code::join_run(args, tab, cx);
        });
    }
    let title = cx.update(|cx| tab.read(cx).title().to_string());
    // One system notification for this approval, whatever its cards.
    let key = call_key(args);
    // 13 Dec (the user's call, one prompt): while the user's transaction is
    // open here, no card. The Commit bar says the agent waits; once it ends
    // (Commit or Roll back) the write is evaluated again: it runs when
    // always allowed (or on Read and write), else its card comes.
    if held {
        let card = keep_card(args, tab, sql, reason, who.as_deref(), &agent, cx);
        let stop = hold_for_user_txn(args, tab, sql, write_kind, &agent, &title, &name, t, &key, cx).await;
        card_gone(card, cx);
        if let Some(stop) = stop {
            return Ok(stop);
        }
        return Box::pin(approve(_client, args, tab, sql, reason, joins, t, cx)).await;
    }
    // What the write would join as its card is shown. A terminal's open
    // transaction is the agent's here: with the user's, there is no card.
    let built_on = match joins {
        Joins::File(built_on) => built_on,
        Joins::Terminal => cx.update(|cx| tab.read(cx).session_key().and_then(|key| built_on(key, cx))),
    };
    // Nothing of the agent's runs until the user's Allow.
    // The real run (phase 19): Allow is permission to write, never to
    // commit. The write leaves the agent's own transaction open and its
    // COMMIT ends it. While the user's transaction is open the card holds
    // it (Allow off) until it ends.
    cx.update_window(t.window, |_, window, cx| {
        tab.update(cx, |tab, cx| {
            // 16 Dec (the user): one write card, the same on Production (no
            // typed name) and for a code block (no card of its own).
            // Board AN5: in the user's terminal the card is the guest agent's.
            // `guest` is the program (B2: its display name is the
            // terminal's).
            let guest = if tab.agent_name().is_none() { who.as_deref() } else { None };
            tab.ask_approval(sql, asked, None, ApprovalKind::Real { commits: false }, None, guest, window, cx)?;
            tab.label_approval_line(super::names::sent(args).into_iter().next(), asked, cx);
            Ok::<(), String>(())
        })
    })
    .map_err(window_gone)?
    .map_err(tab_refusal)?;
    let wanted = if held { format!("It waits for your Commit or Roll back in {title}") } else { format!("It wants to write in {title}") };
    // Board LN4: a held write waits for a Commit, not an OK.
    set_state(tab, if held { AgentState::WaitingCommit(title.to_string()) } else { AgentState::WaitingOk(wanted.clone()) }, cx);
    call_user(t, &key, &format!("{agent} {} on {name}", wanted.trim_start_matches("It ")), cx);
    // Kept while it waits: no step exists until it is answered.
    let card = keep_card(args, tab, sql, reason, who.as_deref(), &agent, cx);
    let answered = answer(tab, args, built_on, cx).await;
    card_gone(card, cx);
    // Whatever was answered: not for a run that is over, nor on a
    // transaction that is gone (it would save half the work). A cancel
    // already under way says its own why.
    let withdrawn = cx.update(|cx| cx.default_global::<Waits>().0.get(&tab.entity_id()).is_some_and(|w| w.cancelled.is_some()));
    if !withdrawn && let Some(why) = cx.update(|cx| closed_why(args, built_on, cx)) {
        cx.update(|cx| {
            cx.default_global::<Waits>().0.remove(&tab.entity_id());
            // The user sees why the card went.
            tab.update(cx, |tab, cx| tab.withdraw_approval_because(why, cx));
            // This answer says the loss: not refused a second time.
            if why == ROLLED_BACK {
                super::unsaved::told(_client, built_on.map(|b| b.0), cx);
            }
        });
        set_state(tab, AgentState::Idle, cx);
        let transaction = cx.update(|cx| super::tools::transaction_in(tab.read(cx), cx)).unwrap_or_else(|| json!({ "open": false }));
        return Ok(Approval::Stopped(json!({
            "status": "not_run",
            "message": format!("The statement did not run: {why}. It won't run later."),
            "transaction": transaction,
            "step": null,
            "not_run": [sql.trim()],
        })));
    }
    match answered {
        Some(ApprovalAnswer::Run) => Ok(Approval::Approved { how: "approved by you".into(), kind: write_kind, always_since: None, word: None }),
        // Canvas agent-allow: Always allow <agent>'s <kind> here (the card
        // offers it on every connection, never with Jnana's question): this
        // one runs, and from now on that kind runs without asking. Stored
        // per agent, Jnana-wide (board AC).
        Some(ApprovalAnswer::RunAlways(kind)) => {
            let id = cx.update(|cx| tab.read(cx).connection());
            // Under the program's name, the key every check looks it up by;
            // the registered name is only what the user is shown.
            let agent_name = who.clone().unwrap_or_else(|| agent.clone());
            cx.update(|cx| super::allow::allow_writes_and_commits(&agent_name, Some(id), cx));
            // When it was stored, as the notice says it.
            let since = cx.update(|cx| AppPrefs::global(cx).prefs().agents.allowed(&agent_name, kind).map(str::to_string));
            Ok(Approval::Approved {
                how: format!("approved by you · Always allow {} from now on", super::allow::owned_kind(Some(&agent), kind)),
                kind: Some(kind),
                always_since: Some(since.unwrap_or_else(|| chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))),
                word: None,
            })
        }
        other => Ok(stopped(tab, other, "allow", Asked { sql, kind: write_kind }, card_wait(args), cx)),
    }
}

/// The card of a transaction shared with the user (#282): `None` where the
/// session wants no word for `sql`. A standing "writes and commits" gives the
/// word for what saves or can't be told; a rollback is always asked.
#[allow(clippy::too_many_arguments)]
async fn ask_the_door(
    client: ClientId,
    args: &Value,
    tab: &Entity<TerminalTab>,
    sql: &str,
    reason: &str,
    who: Option<&str>,
    name: &str,
    t: &Target,
    cx: &mut AsyncApp,
) -> Result<Option<Approval>, AgentError> {
    let (token, guest) = cx.update(|cx| {
        let guest = tab.read(cx).agent_name().is_none().then(|| who.map(str::to_string)).flatten();
        (super::Hub::global(cx).read(cx).session_token(client), guest)
    });
    let Some(mut ask) = cx.update(|cx| tab.read(cx).door(sql, token.as_deref(), guest.as_deref())) else { return Ok(None) };
    let (covers, since) = cx.update(|cx| {
        let agents = &AppPrefs::global(cx).prefs().agents;
        let since = who.and_then(|who| agents.allowed(who, jnana_db::AllowKind::Writes)).map(str::to_string);
        (who.is_some_and(|who| agents.covers_commits(who)), since)
    });
    if covers
        && ask.door != jnana_db::Door::Loses
        && let Some(since) = since.clone()
    {
        let how = format!("Always allowed · {} and commits since {}", super::allow::owned_kind(who, jnana_db::AllowKind::Writes), super::tools::since_clock(&since));
        return Ok(Some(Approval::AlwaysAllowed { how, kind: jnana_db::AllowKind::Writes, since }));
    }
    ask.widens = since.is_some() && !covers;
    let seen = ask.seen.clone();
    let agent = cx.update(|cx| super::name_of_agent(client, tab, cx));
    if let Some(program) = guest.as_deref() {
        cx.update(|cx| {
            super::name_guest(client, tab, program, cx);
            super::code::join_run(args, tab, cx);
        });
    }
    let title = cx.update(|cx| tab.read(cx).title().to_string());
    let id = tab.entity_id();
    let request = args.get("_request").and_then(Value::as_str).map(str::to_string);
    cx.update_window(t.window, |_, window, cx| {
        tab.update(cx, |tab, cx| {
            tab.ask_door(sql, reason, None, guest.as_deref(), token.as_deref(), ask, window, cx)?;
            tab.label_approval_line(super::names::sent(args).into_iter().next(), reason, cx);
            Ok::<(), String>(())
        })
    })
    .map_err(window_gone)?
    .map_err(tab_refusal)?;
    cx.update(|cx| {
        let connection = Some(tab.read(cx).connection());
        cx.default_global::<Waits>().0.insert(id, Wait { request, cancelled: None, connection });
    });
    let wanted = format!("It waits for your Allow in {title}");
    set_state(tab, AgentState::WaitingOk(wanted.clone()), cx);
    call_user(t, &call_key(args), &format!("{agent} {} on {name}", wanted.trim_start_matches("It ")), cx);
    let card = keep_card(args, tab, sql, reason, who, &agent, cx);
    let (answered, ended) = door_answer(tab, args, cx).await;
    card_gone(card, cx);
    if ended {
        return Ok(Some(Approval::Stopped(ended_under_the_card(client, tab, sql, seen, cx))));
    }
    let kind = Some(jnana_db::AllowKind::Writes);
    Ok(Some(match answered {
        Some(ApprovalAnswer::Run) => {
            let word = cx.update(|cx| tab.read(cx).answered_seen()).map(jnana_db::Word::Once);
            Approval::Approved { how: "approved by you".into(), kind, always_since: None, word }
        }
        Some(ApprovalAnswer::RunAlways(chosen)) => {
            let agent_name = who.map_or_else(|| agent.clone(), str::to_string);
            let connection = cx.update(|cx| tab.read(cx).connection());
            cx.update(|cx| super::allow::allow_writes_and_commits(&agent_name, Some(connection), cx));
            let since = cx.update(|cx| AppPrefs::global(cx).prefs().agents.allowed(&agent_name, chosen).map(str::to_string));
            Approval::Approved {
                how: format!("approved by you · Always allow {} and commits from now on", super::allow::owned_kind(Some(&agent), chosen)),
                kind: Some(chosen),
                always_since: Some(since.unwrap_or_else(|| chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))),
                word: Some(jnana_db::Word::Always),
            }
        }
        other => stopped(tab, other, "allow", Asked { sql, kind }, card_wait(args), cx),
    }))
}

/// Waits for the answer to the door card on `tab`, keeping what it shows as
/// the transaction is. `true`: the transaction ended meanwhile, so the card
/// went unanswered.
async fn door_answer(tab: &Entity<TerminalTab>, args: &Value, cx: &mut AsyncApp) -> (Option<ApprovalAnswer>, bool) {
    let wait = card_wait(args);
    let id = tab.entity_id();
    let cancelled = |cx: &mut AsyncApp| cx.update(|cx| cx.default_global::<Waits>().0.get(&id).is_some_and(|w| w.cancelled.is_some()));
    let begun = clock_now(cx);
    loop {
        if cancelled(cx) || cx.update(|cx| super::halt::run_over(args, cx)).is_some() {
            return (None, false);
        }
        let answered = cx.update(|cx| tab.read(cx).approval_answer());
        let waits = cx.update(|cx| tab.read(cx).awaits_approval());
        let stands = !waits || cx.update(|cx| tab.update(cx, |tab, cx| tab.door_stands(cx)));
        if answered.is_some() || !waits || !stands || waited_since(begun, cx) > wait {
            cx.update(|cx| cx.default_global::<Waits>().0.remove(&id));
            return (answered, !stands);
        }
        sleep(cx, POLL).await;
    }
}

/// The card's transaction ended before an answer: the card goes, and the
/// agent is told how.
fn ended_under_the_card(client: ClientId, tab: &Entity<TerminalTab>, sql: &str, seen: Option<jnana_db::Seen>, cx: &mut AsyncApp) -> Value {
    let (key, committed) = cx.update(|cx| {
        let key = tab.read(cx).session_key();
        let committed = key.zip(seen).is_some_and(|(key, seen)| super::wait_tools::status_of(key, seen.txn, cx) == Some("committed"));
        (key, committed)
    });
    let why = match committed {
        true => "the transaction was committed while the card waited, your changes in it too",
        false => "the transaction was rolled back while the card waited, and your changes in it are gone",
    };
    cx.update(|cx| {
        tab.update(cx, |tab, cx| tab.withdraw_approval_because(why, cx));
        if !committed {
            super::unsaved::told(client, key, cx);
        }
    });
    set_state(tab, AgentState::Idle, cx);
    let transaction = cx.update(|cx| super::tools::transaction_in(tab.read(cx), cx)).unwrap_or_else(|| json!({ "open": false }));
    json!({
        "status": "not_run",
        "message": format!("Nothing was sent: {why}. It won't run later."),
        "transaction": transaction,
        "step": null,
        "not_run": [sql.trim()],
    })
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
    let begun = clock_now(cx);
    loop {
        // Its code run is over: the write is let go, never run.
        if let Some(why) = cx.update(|cx| super::halt::run_over(args, cx)) {
            cx.update(|cx| {
                cx.default_global::<Waits>().0.remove(&id);
                tab.update(cx, |tab, cx| {
                    tab.withdraw_approval_because(why, cx);
                    tab.release_held_write(cx);
                });
            });
            set_state(tab, AgentState::Idle, cx);
            return Some(Approval::Stopped(cancelled_answer(why)));
        }
        if cancelled(cx) {
            cx.update(|cx| tab.update(cx, |tab, cx| tab.release_held_write(cx)));
            return Some(stopped(tab, None, "held write", Asked { sql, kind }, wait, cx));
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
        if waited_since(begun, cx) > wait {
            // stopped() withdraws it, saying how long it waited.
            cx.update(|cx| cx.default_global::<Waits>().0.remove(&id));
            return Some(stopped(tab, None, "held write", Asked { sql, kind }, wait, cx));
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

/// The answer to an input the server would refuse for the transaction it
/// would run in. `sessions`: that one is open now.
fn refused_answer(verb: &str, sessions: bool, sql: &str, engine: jnana_db::Engine) -> Value {
    let why = match sessions {
        true => "and one is open here: COMMIT or ROLLBACK first.",
        false => "and the statements before it open one. Put a COMMIT before it, or run it on its own.",
    };
    let message = format!("{verb} can't run inside a transaction, {why} Nothing ran.");
    json!({
        "status": "refused",
        "message": message,
        "error": { "code": super::errors::Code::TransactionOpen.word(), "message": message },
        "blocks": [],
        "not_run": jnana_db::sql::split_statements(sql, engine),
    })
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

/// Whether `sql` holds procedural code (a PL/SQL or DO block, a procedure
/// call): it may write whatever its statements say, so it is always asked.
pub(super) fn holds_procedural_code(sql: &str, engine: jnana_db::Engine) -> bool {
    jnana_db::sql::split_with_ranges(sql, engine)
        .into_iter()
        .filter_map(|r| sql.get(r))
        .any(|stmt| super::check_tools::procedural_kind(stmt, engine).is_some())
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
