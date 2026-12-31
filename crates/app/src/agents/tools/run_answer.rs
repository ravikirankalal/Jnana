//! What a `run` answer says once the statement has run: where the
//! transaction stands, and by whose permission a write ran. Each part is
//! told truthfully, never as done when it is waiting for the user.
//!
//! Not here: running the statement or any step before it (`run_stages.rs`),
//! the agent's COMMIT (`commit.rs`), or the shape of a block (`block_json.rs`).

use gpui_kit::{AsyncApp, Entity};
use jnana_terminal::TerminalTab;
use serde_json::{Value, json};

use super::{last_ending, no_open_transaction, nothing_to_end, say_at_once, say_committed, since_word, transaction_in};

/// A write that waits for Commit isn't saved: say so, or "approved" reads as
/// done. `open_before` is the transaction open before the run, and
/// `ended_before` the last one that ended, so a run that began and ended one
/// (INSERT …; COMMIT;) is told from an older one. `approved_write`: the
/// write was approved on the card or always allowed. Returns how the run
/// meant to end a transaction ("committed" or "rolled_back") when there was
/// none, so it ended nothing.
pub(in crate::agents) fn say_transaction(out: &mut Value, tab: &Entity<TerminalTab>, sql: &str, open_before: Option<jnana_db::TxnId>, ended_before: Option<jnana_db::TxnId>, approved_write: bool, cx: &mut AsyncApp) -> Option<&'static str> {
    let mut nothing_ended = None;
    // How a transaction ended is read from the SQL only when every
    // statement ran: a failed or cancelled COMMIT committed nothing.
    let all_ran = out["blocks"].as_array().is_none_or(|bs| bs.iter().all(|b| !matches!(b["status"].as_str(), Some("error" | "failed" | "cancelled"))));
    let sql_that_ran = if all_ran { sql } else { "" };
    match cx.update(|cx| transaction_in(tab.read(cx), cx)) {
        Some(txn) => out["transaction"] = txn,
        // The run ended the one open before (COMMIT, ROLLBACK, DDL
        // that commits): say how, so the agent knows.
        None => {
            let after = cx.update(|cx| tab.read(cx).session_key().and_then(|k| crate::agents::wait_tools::last_ended_of(k, cx)));
            if let Some(txn) = super::ended_in_run(open_before, ended_before, after.as_ref().map(|(id, s)| (*id, *s)), sql_that_ran) {
                out["transaction"] = txn;
            }
        }
    }
    // Every write's answer says where its transaction stands, a
    // failed one too: none open.
    if approved_write && out.get("transaction").is_none_or(Value::is_null) {
        out["transaction"] = no_open_transaction();
    }
    // A COMMIT or ROLLBACK with nothing open (live retest 3: "there is
    // no transaction in progress", and no transaction field): it
    // ended nothing, and the answer says so.
    if out.get("transaction").is_none_or(Value::is_null)
        && let Some(ending) = last_ending(sql_that_ran)
    {
        out["transaction"] = nothing_to_end(ending);
        nothing_ended = Some(ending);
    }
    // Writes that ran with no transaction left open: none open, and why
    // when a statement committed by itself.
    let engine = cx.update(|cx| tab.read(cx).engine());
    let ran_one = |pred: &dyn Fn(&str) -> bool| {
        out["blocks"].as_array().is_some_and(|bs| {
            bs.iter().any(|b| b["status"] == "ok" && b["statements"].as_array().is_some_and(|ss| ss.iter().filter_map(Value::as_str).any(pred)))
        })
    };
    let wrote = ran_one(&|s| jnana_db::safety::is_write(s, engine));
    // PostgreSQL's VACUUM and the like commit nothing with them: said as
    // taking effect at once.
    let implicit = ran_one(&|s| matches!(jnana_db::irreversible(s, engine), Some(jnana_db::Irreversible::Commits(_))));
    if (wrote || implicit) && out.get("transaction").is_none_or(Value::is_null) {
        out["transaction"] = no_open_transaction();
    }
    say_committed(out, implicit);
    let ran: Vec<String> = out["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["status"] == "ok")
        .flat_map(|b| b["statements"].as_array().into_iter().flatten())
        .filter_map(|s| s.as_str().map(str::to_string))
        .collect();
    say_at_once(out, engine, ran.iter().map(String::as_str));
    nothing_ended
}

/// Said when the write ran by the user's Always allow: `by`, the kind and
/// since when, and that they can revoke it.
pub(in crate::agents) fn say_always_allowed(out: &mut Value, always_allowed: &(jnana_db::AllowKind, String)) {
    let (kind, since) = always_allowed;
    out["by"] = json!("always_allow");
    out["always_allowed"] = json!({
        "kind": kind.word(),
        "since": since,
        "message": format!("It ran without asking: the user chose Always allow your {} on this connection ({}). They can revoke it at any time.", kind.word(), since_word(since)),
    });
}

/// Said when the write was approved on the card (live retest 5: no by or
/// kind), and the card's Always allow when the user chose it there, as its
/// notice says it.
pub(in crate::agents) fn say_approved_on_card(out: &mut Value, kind: Option<jnana_db::AllowKind>, always_since: Option<&str>, sql: &str, tab: &Entity<TerminalTab>, cx: &mut AsyncApp) {
    out["by"] = json!("user_on_card");
    out["kind"] = json!(kind.map(jnana_db::AllowKind::word));
    // What the card covered, each with its kind, and why there was a
    // card when the input has no one kind (explore-pg trace: kind null,
    // no card_covered).
    let engine = cx.update(|cx| tab.read(cx).engine());
    let covered: Vec<Value> = jnana_db::sql::split_statements(sql, engine)
        .iter()
        .enumerate()
        .filter(|(_, s)| !jnana_db::gate::is_plain_read(s, engine) && !crate::agents::approval::transaction_control(s, engine))
        .map(|(i, s)| json!({ "statement": i + 1, "sql": s, "kind": jnana_db::AllowKind::of_script(s, engine).map(jnana_db::AllowKind::word) }))
        .collect();
    // One kind of write since 16 Dec: no kind means something
    // Always allow never covers.
    if kind.is_none() {
        out["card_why"] = json!("Some of it is a statement Jnana can't classify, which Always allow never covers, so the user is always asked.");
    }
    out["card_covered"] = json!(covered);
    if let (Some(kind), Some(since)) = (kind, always_since) {
        out["always_allow"] = json!({
            "on": true,
            "kind": kind.word(),
            "since": since,
            "message": format!("The user approved this one on the card and chose Always allow your {} on this connection ({}): from now on they run without asking. They can revoke it at any time.", kind.word(), since_word(since)),
        });
    }
}
