//! What an agent is told about a transaction: open, ended, its own, the
//! user's, aborted. The answers are built from the registry's view of the
//! session and from the terminal's record of who wrote in it.
//!
//! Not here: sending a COMMIT (`commit.rs`), or the rest of a run answer
//! (`run_answer.rs`).

use gpui_kit::App;
use jnana_connections::{ConnectionRegistry, SessionKey};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::agents::handles::Kind;
use crate::agents::{ClientId, Hub};

/// "since 16:58 +05:30" or "since 5 December", from a stored RFC 3339
/// time: an agent's clock times carry their offset.
pub(in crate::agents) fn since_word(stamp: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(stamp) {
        Ok(at) if at.with_timezone(&chrono::Local).date_naive() == chrono::Local::now().date_naive() => format!("since {}", crate::agents::sessions::clock(at)),
        _ => format!("since {}", since_clock(stamp)),
    }
}

/// "16:58" today, else "5 December", from a stored RFC 3339 time.
pub(crate) fn since_clock(stamp: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(stamp) {
        Ok(at) => {
            let at = at.with_timezone(&chrono::Local);
            if at.date_naive() == chrono::Local::now().date_naive() { at.format("%H:%M").to_string() } else { at.format("%-d %B").to_string() }
        }
        Err(_) => stamp.to_string(),
    }
}

/// What the agent hears about a transaction its run left open: nothing is
/// saved until it ends. Where the connection confirms commits (`confirms`,
/// every connection), ending one that isn't only the agent's is the user's
/// (the Commit bar), so the agent waits; [`agents_own_transaction`] says
/// otherwise for its own.
/// `uncounted` (phase 14n): the server holds writes the parser couldn't
/// count, so `writes` is null and the message doesn't give a number.
pub(in crate::agents) fn open_transaction(writes: usize, uncounted: bool, rows: u64, confirms: bool) -> Value {
    // A transaction with nothing written (BEGIN; SELECT …): it holds no
    // changes, so the agent ends it itself, whatever Confirm commits says.
    if writes == 0 && !uncounted {
        return json!({
            "open": true,
            "writes": 0,
            "rows_changed": rows,
            "waits_for_user": false,
            "message": "A transaction is open but holds no changes (0 writes). End it yourself: COMMIT or ROLLBACK are both safe; there's nothing for the user to commit.",
            "next": "ROLLBACK",
        });
    }
    let what = if uncounted {
        format!("A transaction is open and not committed yet ({})", jnana_terminal::prompt::writes_text(writes, true))
    } else {
        format!("{} not committed yet ({} changed)", if writes == 1 { "1 write is".to_string() } else { format!("{writes} writes are") }, jnana_terminal::write_report::rows_word(rows))
    };
    let message = if confirms {
        format!("{what}. Writes wait for COMMIT here and this transaction is not only yours, so the user commits or rolls back in Jnana (the Commit bar). Nothing is saved until then; don't send COMMIT yourself unless the user asks. Call wait_transaction to learn how it ended.")
    } else {
        format!("{what}. Send COMMIT to save it or ROLLBACK to undo it.")
    };
    let mut out = if uncounted {
        json!({ "open": true, "writes": null, "uncounted": true, "rows_changed": rows, "waits_for_user": confirms, "message": message })
    } else {
        json!({ "open": true, "writes": writes, "rows_changed": rows, "waits_for_user": confirms, "message": message })
    };
    // 14a: the hand-off goes through wait_transaction.
    if confirms {
        out["next"] = json!("wait_transaction");
    }
    out
}

/// A run ended the transaction open before it: `{open: false, ended}`,
/// ended "committed" or "rolled_back" (null when Jnana didn't see how).
pub(in crate::agents) fn ended_transaction(ended: Option<&str>) -> Value {
    json!({ "open": false, "ended": ended })
}

/// What a run that left no transaction open says about one it ended:
/// the one open before it (`open_before`), or one it both began and ended
/// (a last ended transaction other than `ended_before`). Only the one open
/// before falls back to the run's last statement (COMMIT or ROLLBACK) when
/// Jnana saw no end; with none open before and no end seen, `ended` is left
/// out rather than guessed from the SQL text.
pub(in crate::agents) fn ended_in_run(open_before: Option<jnana_db::TxnId>, ended_before: Option<jnana_db::TxnId>, after: Option<(jnana_db::TxnId, &str)>, sql: &str) -> Option<Value> {
    if let Some(open) = open_before {
        return Some(ended_transaction(after.filter(|(id, _)| *id == open).map(|(_, s)| s).or_else(|| last_ending(sql))));
    }
    match after {
        Some((id, status)) if Some(id) != ended_before => Some(ended_transaction(Some(status))),
        _ => None,
    }
}

/// "committed" or "rolled_back" when the last statement of `sql` is a
/// bare COMMIT or ROLLBACK (`;` or `/` ends it; WORK and comments aside).
pub(in crate::agents) fn last_ending(sql: &str) -> Option<&'static str> {
    let text: String = sql.lines().filter(|l| !l.trim_start().starts_with("--")).collect::<Vec<_>>().join("\n");
    let last = text.split([';', '/']).map(str::trim).filter(|s| !s.is_empty()).last()?.to_ascii_lowercase();
    match last.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["commit"] | ["commit", "work"] => Some("committed"),
        ["rollback"] | ["rollback", "work"] => Some("rolled_back"),
        _ => None,
    }
}

/// The open transaction on `key`'s session, for a tool's answer.
pub(in crate::agents) fn transaction_of(key: Option<jnana_connections::SessionKey>, connection: Uuid, cx: &App) -> Option<Value> {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let txn = registry.txn(key?)?;
    let confirms = registry.profile(connection).is_some_and(|p| p.confirms_commits());
    let limit = registry.profile(connection).and_then(|p| p.auto_rollback);
    let mut open = open_transaction(txn.writes.len(), txn.uncounted(), txn.rows_changed, confirms);
    // On MySQL a 0 counted is not a 0 written: never said to be safe.
    if txn.writes.is_empty() && !txn.uncounted() && registry.profile(connection).is_some_and(|p| crate::agents::wait_tools::zero_is_unknown(p.engine)) {
        open["message"] = json!(format!("A transaction is open: {}. It is yours to end (COMMIT or ROLLBACK); the user isn't asked to commit it.", crate::agents::wait_tools::WRITES_UNKNOWN));
    }
    // A query tab's runs record who wrote: only agents' writes make it the
    // agent's own to end.
    let agents = key.is_some_and(|k| {
        jnana_query::txn::Transactions::try_global(cx)
            .and_then(|t| t.read(cx).pending(k).map(|p| !p.writers().is_empty() && p.writers().iter().all(Option::is_some)))
            .unwrap_or(false)
    });
    let open = if txn.aborted() { aborted_transaction(open) } else { open };
    Some(if agents { agents_own_transaction(open, limit) } else { open })
}

/// The open transaction in terminal `t`, for a tool's answer: as
/// [`transaction_of`], told as the user's own when only the user wrote in
/// it (live QA 13 Dec: the agent heard "don't send COMMIT yourself" about
/// the user's write, as if it were its own).
pub(in crate::agents) fn transaction_in(t: &jnana_terminal::TerminalTab, cx: &App) -> Option<Value> {
    let txn = transaction_of(t.session_key(), t.connection(), cx)?;
    Some(if t.agent_own_txn().is_some() {
        let limit = ConnectionRegistry::global(cx).read(cx).profile(t.connection()).and_then(|p| p.auto_rollback);
        agents_own_transaction(txn, limit)
    } else {
        let whose = match (t.took_agents_txn(), other_agents_txn(t, cx)) {
            (true, _) => Whose::Taken,
            (false, Some(agent)) => Whose::Agent(agent),
            (false, None) => Whose::User,
        };
        shared_transaction(txn, whose)
    })
}

/// The agent that opened the transaction open in `t`, where nothing of the
/// user's is in it: by the session's own record.
pub(in crate::agents) fn other_agents_txn(t: &jnana_terminal::TerminalTab, cx: &App) -> Option<String> {
    let txn = ConnectionRegistry::global(cx).read(cx).txn(t.session_key()?)?;
    if jnana_db::persons_stake(&txn.writes) {
        return None;
    }
    match &txn.held().opened_by {
        Some(jnana_db::Party::Agent(agent)) => Some(agent.name.to_string()),
        _ => None,
    }
}

/// Whose a terminal's transaction is, where it isn't the agent's own.
pub(in crate::agents) enum Whose {
    User,
    /// It began as the agent's, and the user ran a statement in it.
    Taken,
    /// Another agent's, by its name.
    Agent(String),
}

/// A terminal's transaction that isn't the agent's own (#282), as the agent
/// hears it: the agent works in it; only plain reads run without permission.
/// Nothing to wait on (no `next`).
pub(in crate::agents) fn shared_transaction(mut open: Value, whose: Whose) -> Value {
    if open["open"].as_bool() != Some(true) {
        return open;
    }
    open["opened_by"] = json!(if matches!(whose, Whose::Agent(_)) { "another_agent" } else { "user" });
    open["waits_for_user"] = json!(false);
    if let Some(o) = open.as_object_mut() {
        o.remove("next");
    }
    let (opening, theirs) = match whose {
        Whose::Taken => ("The user ran a statement in your transaction: it holds their changes now".to_string(), "the user's changes".to_string()),
        Whose::User => (format!("The user has a transaction of their own open in this terminal ({}, not committed yet)", held_words(&open)), "the user's changes".to_string()),
        Whose::Agent(agent) => (format!("{agent} has a transaction open in this terminal ({}, not committed yet)", held_words(&open)), format!("{agent}'s changes")),
    };
    let works = if open["aborted"].as_bool() == Some(true) {
        format!("It is aborted by an error: only ROLLBACK works, and it undoes {theirs} too.")
    } else {
        format!("What you run here joins it; COMMIT and ROLLBACK end {theirs} too. BEGIN isn't sent: it is already open.")
    };
    open["message"] = json!(format!("{opening}. {works} Only plain reads run without asking, unless the user always allows your writes."));
    open
}

/// Said of the agent's own transaction once the user has run a statement in
/// it.
pub(in crate::agents) const TAKEN: &str = "The user ran a statement in this transaction: it is theirs to commit or roll back now";

fn taken_transaction(open: Value) -> Value {
    let mut open = users_transaction(open);
    open["message"] = json!(format!("{TAKEN}. Call wait_transaction to learn how it ended."));
    open
}

/// The open transaction in file tab `f`'s own session, for a tool's answer,
/// told as the user's when it isn't the agent's own.
pub(in crate::agents) fn transaction_of_file(f: &jnana_query::QueryTab, cx: &App) -> Option<Value> {
    let txn = transaction_of(f.session_key(cx), f.connection(cx)?, cx)?;
    Some(if f.users_ran_in_agents_txn() && f.users_txn_open(cx) {
        taken_transaction(txn)
    } else if f.users_txn_open(cx) {
        users_transaction(txn)
    } else {
        txn
    })
}

/// What the open transaction `open` holds, in words: a 0 that is no proof of
/// none (its message says so, from [`transaction_of`]) is "no write counted".
fn held_words(open: &Value) -> String {
    let unknown = || open["message"].as_str().is_some_and(|m| m.contains(crate::agents::wait_tools::WRITES_UNKNOWN));
    match open["writes"].as_u64() {
        Some(0) if unknown() => "no write counted".to_string(),
        Some(1) => "1 write".to_string(),
        Some(n) => format!("{n} writes"),
        None => "writes".to_string(),
    }
}

/// A transaction the agent began itself (its BEGIN; none of the user's
/// writes), as the agent hears it: the user's decision (13 Dec) is that it
/// is the agent's own to end, Confirm commits or not. No Commit bar for
/// it; the connection's automatic rollback of an idle transaction, `limit`
/// (`None`: off, and nothing is said of it), still applies.
pub(in crate::agents) fn agents_own_transaction(mut open: Value, limit: Option<std::time::Duration>) -> Value {
    if open["open"].as_bool() != Some(true) {
        return open;
    }
    open["opened_by"] = json!("agent");
    open["waits_for_user"] = json!(false);
    if open["aborted"].as_bool() == Some(true) {
        open["message"] = json!("Your own transaction (you began it) is aborted by an error: only ROLLBACK works. Send ROLLBACK to end it.");
        open["next"] = json!("ROLLBACK");
        return open;
    }
    let writes = held_words(&open);
    let idle = limit.map_or_else(String::new, |limit| format!(" Left idle for {}, it is rolled back: that is the connection's automatic rollback limit.", crate::agents::wait_tools::span_words(limit)));
    open["message"] = json!(format!(
        "This transaction is yours (you began it, or your write left it open), so it is yours to end ({writes}, not committed yet): send COMMIT to save it or ROLLBACK to undo it. The user isn't asked to commit it, and nothing is saved until you do.{idle}"
    ));
    open["next"] = json!("COMMIT");
    open
}

/// A file tab's transaction of the user's, as the agent hears it: theirs to
/// end; nothing of the agent's is sent into it.
pub(in crate::agents) fn users_transaction(mut open: Value) -> Value {
    if open["open"].as_bool() != Some(true) {
        return open;
    }
    open["opened_by"] = json!("user");
    open["waits_for_user"] = json!(true);
    open["next"] = json!("wait_transaction");
    if open["aborted"].as_bool() == Some(true) {
        // Aborted, but still the user's: they roll it back, not the agent.
        open["message"] = json!("The user's own transaction in this file tab is aborted by an error. It is theirs to roll back: nothing of yours is sent into it. Call wait_transaction with this file to learn how it ended.");
        return open;
    }
    let writes = held_words(&open);
    open["message"] = json!(format!(
        "The user has a transaction of their own open in this file tab ({writes}, not committed yet). It is theirs to commit or roll back: nothing of yours is sent into it. Call wait_transaction with this file to learn how it ended."
    ));
    open
}

/// The uncommitted writes client `client`'s agent holds in its tabs other
/// than the one whose session is `here` (each tab has its own session): the
/// tab by handle, the writes (null: not counted) and what to `call`.
pub(in crate::agents) fn uncommitted_elsewhere(client: ClientId, here: Option<SessionKey>, ending: &str, cx: &mut App) -> Vec<Value> {
    let verb = if ending == "rolled_back" { "ROLLBACK" } else { "COMMIT" };
    let hub = Hub::global(cx);
    let (terminals, files) = {
        let hub = hub.read(cx);
        (hub.terminals(client), hub.files(client))
    };
    // Writes that can still be saved: an aborted transaction holds none.
    let held = |key: SessionKey, cx: &App| {
        let txn = ConnectionRegistry::global(cx).read(cx).txn(key)?;
        let uncounted = txn.uncounted();
        (!txn.aborted() && (uncounted || !txn.writes.is_empty())).then(|| (!uncounted).then(|| txn.writes.len()))
    };
    // (tab id, its handle's kind, writes, whether it is the agent's alone)
    let mut found = Vec::new();
    for tab in terminals {
        let t = tab.read(cx);
        let Some(key) = t.session_key().filter(|k| Some(*k) != here) else { continue };
        let Some(writes) = held(key, cx) else { continue };
        if t.txn_writers().0.is_none() {
            continue;
        }
        let own = transaction_in(t, cx).is_some_and(|x| x["opened_by"] == "agent");
        found.push((tab.entity_id().as_u64(), Kind::Terminal, writes, own));
    }
    for tab in files {
        let f = tab.read(cx);
        let Some(key) = f.session_key(cx).filter(|k| Some(*k) != here) else { continue };
        let Some(writes) = held(key, cx) else { continue };
        let by_agent = jnana_query::txn::Transactions::try_global(cx)
            .and_then(|t| t.read(cx).pending(key).map(|p| p.writers().iter().any(Option::is_some)))
            .unwrap_or(false);
        if !by_agent {
            continue;
        }
        let own = transaction_of(Some(key), key.connection, cx).is_some_and(|x| x["opened_by"] == "agent");
        found.push((tab.entity_id().as_u64(), Kind::File, writes, own));
    }
    found
        .into_iter()
        .filter_map(|(id, kind, writes, own)| {
            let handle = hub.update(cx, |h, _| h.handle(client, kind, id))?;
            let (place, call) = match (kind, own) {
                (Kind::Terminal, true) => ("terminal", format!("run {{ terminal: \"{handle}\", sql: \"{verb};\" }}")),
                (Kind::Terminal, false) => ("terminal", format!("wait_transaction {{ terminal: \"{handle}\" }}")),
                (_, true) => ("file", format!("add {verb}; to {handle} with edit_file, then run_file {{ file: \"{handle}\", statement: its number }}")),
                (_, false) => ("file", format!("wait_transaction {{ file: \"{handle}\" }}")),
            };
            let mut entry = json!({ "writes": writes, "call": call });
            entry[place] = json!(handle);
            Some(entry)
        })
        .collect()
}

/// Says on `out` where the agent's uncommitted writes are (`elsewhere`, as
/// [`uncommitted_elsewhere`] gives them), after its message, with `next`.
pub(in crate::agents) fn say_elsewhere(out: &mut Value, elsewhere: Vec<Value>) {
    let Some(first) = elsewhere.first() else { return };
    out["next"] = first["call"].clone();
    let places: Vec<String> = elsewhere
        .iter()
        .map(|e| {
            let place = e["file"].as_str().or_else(|| e["terminal"].as_str()).unwrap_or_default();
            format!("Your uncommitted write is in {place}: {}.", e["call"].as_str().unwrap_or_default())
        })
        .collect();
    add_message(out, &places.join(" "));
    out["uncommitted_elsewhere"] = Value::Array(elsewhere);
}

/// A COMMIT or ROLLBACK (`ending`) that ran with nothing open in its tab:
/// nothing was committed or rolled back, and `status` says so when the call
/// was nothing but that (`only`) or the agent's writes wait elsewhere.
pub(in crate::agents) fn say_nothing_ended(out: &mut Value, ending: &str, only: bool, elsewhere: Vec<Value>) {
    let (verb, done, status) = if ending == "rolled_back" { ("ROLLBACK", "rolled back", "nothing_to_roll_back") } else { ("COMMIT", "committed", "nothing_to_commit") };
    // A failure or a stop already said stays.
    let plain = out["status"].as_str().is_none_or(|s| matches!(s, "done" | "ok" | "completed" | "ran"));
    if plain && (only || !elsewhere.is_empty()) {
        out["status"] = json!(status);
    }
    add_message(out, &format!("No transaction was open in this tab, so your {verb} {done} nothing."));
    say_elsewhere(out, elsewhere);
}

fn add_message(out: &mut Value, more: &str) {
    let message = match out["message"].as_str() {
        Some(said) => format!("{said} {more}"),
        None => more.to_string(),
    };
    out["message"] = json!(message);
}

/// PostgreSQL: a statement failed in the open transaction, so only
/// ROLLBACK works.
pub(in crate::agents) const ABORTED: &str = "The transaction is aborted by an error: only ROLLBACK works; COMMIT would roll it back.";

/// An open transaction's field once it is aborted: `aborted: true` and
/// [`ABORTED`] instead of "not committed yet… commits or rolls back".
pub(in crate::agents) fn aborted_transaction(mut open: Value) -> Value {
    open["aborted"] = json!(true);
    // The counts stay, but nothing of it can be saved any more: lost only
    // when it held writes (or ones the parser couldn't count).
    let had_writes = open["writes"].as_u64().is_none_or(|n| n > 0);
    open["writes_lost"] = json!(had_writes);
    open["message"] = json!(format!("{ABORTED} Nothing more is lost by ending it, so don't wait for the user: ROLLBACK it yourself."));
    // What ends it: ROLLBACK (COMMIT would roll it back too), the agent's
    // own (explore-pg trace: it waited for the user's Commit instead).
    open["next"] = json!("ROLLBACK");
    open["waits_for_user"] = json!(false);
    open
}
