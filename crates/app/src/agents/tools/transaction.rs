//! What an agent is told about a transaction: open, ended, its own, the
//! user's, aborted. The answers are built from the registry's view of the
//! session and from the terminal's record of who wrote in it.
//!
//! Not here: sending a COMMIT (`commit.rs`), or the rest of a run answer
//! (`run_answer.rs`).

use gpui_kit::App;
use jnana_connections::ConnectionRegistry;
use serde_json::{Value, json};
use uuid::Uuid;

/// "since 16:58" or "since 5 December", from a stored RFC 3339 time.
pub(in crate::agents) fn since_word(stamp: &str) -> String {
    format!("since {}", since_clock(stamp))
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
    let open = open_transaction(txn.writes.len(), txn.uncounted(), txn.rows_changed, confirms);
    // A query tab's runs record who wrote: only agents' writes make it the
    // agent's own to end.
    let agents = key.is_some_and(|k| {
        jnana_query::txn::Transactions::try_global(cx)
            .and_then(|t| t.read(cx).pending(k).map(|p| !p.writers().is_empty() && p.writers().iter().all(Option::is_some)))
            .unwrap_or(false)
    });
    let open = if txn.aborted() { aborted_transaction(open) } else { open };
    Some(if agents { agents_own_transaction(open) } else { open })
}

/// The open transaction in terminal `t`, for a tool's answer: as
/// [`transaction_of`], told as the user's own when only the user wrote in
/// it (live QA 13 Dec: the agent heard "don't send COMMIT yourself" about
/// the user's write, as if it were its own).
pub(in crate::agents) fn transaction_in(t: &jnana_terminal::TerminalTab, cx: &App) -> Option<Value> {
    let txn = transaction_of(t.session_key(), t.connection(), cx)?;
    let (agent, yours) = t.txn_writers();
    Some(if agent.is_none() && yours {
        users_transaction(txn)
    } else if t.agent_own_txn().is_some() {
        agents_own_transaction(txn)
    } else {
        txn
    })
}

/// A transaction the agent began itself (its BEGIN; none of the user's
/// writes), as the agent hears it: the user's decision (13 Dec) is that it
/// is the agent's own to end, Confirm commits or not. No Commit bar for
/// it; Jnana's automatic rollback of an idle transaction still applies.
pub(in crate::agents) fn agents_own_transaction(mut open: Value) -> Value {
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
    let writes = match open["writes"].as_u64() {
        Some(1) => "1 write".to_string(),
        Some(n) => format!("{n} writes"),
        None => "writes".to_string(),
    };
    open["message"] = json!(format!(
        "This transaction is yours (you began it, or your write left it open), so it is yours to end ({writes}, not committed yet): send COMMIT to save it or ROLLBACK to undo it. The user isn't asked to commit it, and nothing is saved until you do; Jnana's automatic rollback of idle transactions still applies to it."
    ));
    open["next"] = json!("COMMIT");
    open
}

/// A transaction the user opened and wrote in, as the agent hears it: the
/// user's to end; the agent's writes there wait for it (phase 19 option 3).
pub(in crate::agents) fn users_transaction(mut open: Value) -> Value {
    if open["open"].as_bool() != Some(true) {
        return open;
    }
    open["opened_by"] = json!("user");
    open["waits_for_user"] = json!(true);
    open["next"] = json!("wait_transaction");
    if open["aborted"].as_bool() == Some(true) {
        // Aborted, but still the user's: they roll it back, not the agent.
        open["message"] = json!("The user's own transaction in this terminal is aborted by an error: only ROLLBACK works. It is theirs to roll back: don't send ROLLBACK yourself. A write you run here waits until it ends. Call wait_transaction to learn how it ended.");
        return open;
    }
    let writes = match open["writes"].as_u64() {
        Some(1) => "1 write".to_string(),
        Some(n) => format!("{n} writes"),
        None => "writes".to_string(),
    };
    open["message"] = json!(format!(
        "The user has a transaction of their own open in this terminal ({writes}, not committed yet). It is theirs to commit or roll back: don't send COMMIT or ROLLBACK. A write you run here waits for their Commit or Roll back before they can allow it. Call wait_transaction to learn how it ended."
    ));
    open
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
