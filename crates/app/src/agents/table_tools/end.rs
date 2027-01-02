//! Ending a table tab's transaction: `table_commit`, `table_rollback` and
//! `wait_transaction` on a table tab.
//!
//! Not here: what a commit or rollback answers (`agents/table_end.rs`).

use std::time::{Duration, Instant};

use gpui_kit::{AsyncApp, Entity};
use jnana_query::{AgentOutcome, QueryTab};
use serde_json::{Value, json};

use super::super::file_tools::{begin_step, finish, name_of};
use super::super::tab_state::Call;
use super::super::table_end;
use super::super::tools::{Res, sleep, str_arg};
use super::super::{ClientId, Target};
use super::reach::{run_note, table_tab};
use super::state::{me_and_session, say_kept, state_json, transaction_of, unchanged};
use super::stops::{calm_strip_table, refresh_stop, under_way};
use super::told::{answered, end_json};
use super::{POLL, STRIP};
use crate::agent_steps::AgentState;

/// `table_commit` and `table_rollback`: the agent's own transaction, with no
/// card.
pub(super) async fn table_finish(client: ClientId, args: &Value, commit: bool, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab(client, args, t, cx)?;
    // A COMMIT over changes rolled back behind it is not sent, once
    // (`unsaved`); a ROLLBACK goes through.
    if commit && let Some(e) = cx.update(|cx| crate::agents::unsaved::refuse(client, tab.entity_id(), tab.read(cx).connection(cx), "table_commit", t, cx)) {
        return Err(cx.update(|cx| say_kept(e, client, &tab, cx)));
    }
    cx.update(|cx| unchanged(client, args, &tab, Call::End, cx))?;
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let session = cx.update(|cx| me_and_session(client, cx).1);
    let (changes, owns) = cx.update(|cx| {
        let c = controls.read(cx);
        (c.agent_pending_changes(cx), c.agent_owns_all(&session))
    });
    let name = cx.update(|cx| name_of(&tab, cx));
    let n = changes.len();
    let what = format!("{} {n} {} of {name}", if commit { "Committed" } else { "Rolled back" }, if n == 1 { "change" } else { "changes" });
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let note = cx.update(|cx| run_note(client, args, cx)).ok_or_else(super::super::errors::client_gone)?;
    let (step, ix) = begin_step(client, &tab, &what, &reason, STRIP, AgentState::Working("Ending a transaction".into()), cx)?;
    if !owns {
        finish(&tab, ix, Some("not run".into()), cx);
        let out = if changes.is_empty() { json!({ "status": "not_run", "message": "Nothing of yours is uncommitted in this tab, so nothing was run; table_read's last_end says how your changes ended." }) } else { table_end::not_yours() };
        return Ok(answered(client, &tab, step, out, cx));
    }
    cx.update(|cx| crate::agents::unsaved::sending_table(client, &tab, if commit { "COMMIT" } else { "ROLLBACK" }, cx));
    if !cx.update(|cx| controls.update(cx, |c, cx| c.agent_end(commit, note, &session, cx))) {
        finish(&tab, ix, Some("not run".into()), cx);
        let out = json!({ "status": "not_run", "message": "A change of yours has not run, so neither COMMIT nor ROLLBACK was sent; table_read shows where it stands." });
        return Ok(answered(client, &tab, step, out, cx));
    }
    // The end is this agent's: told as such, never as somebody unknown.
    cx.update(|cx| super::super::session_state::news::agent_did(client, jnana_connections::acts::Did::Ended, tab.entity_id(), cx));
    let outcome = loop {
        let outcome = cx.update(|cx| controls.read(cx).agent_end_outcome(&session));
        if outcome != AgentOutcome::Sending {
            break outcome;
        }
        sleep(cx, POLL).await;
    };
    let out = match &outcome {
        AgentOutcome::Failed { why, words, .. } => {
            let kind = match *why {
                "commit_unknown" => jnana_db::EditFailureKind::CommitUnknown,
                "ended" | "idle" => jnana_db::EditFailureKind::Ended,
                "not_sent" => jnana_db::EditFailureKind::NotRun,
                _ => jnana_db::EditFailureKind::CommitRefused,
            };
            // Found gone as the COMMIT was sent: the same refusal as before
            // the send.
            if commit
                && kind == jnana_db::EditFailureKind::Ended
                && let Some(e) = cx.update(|cx| crate::agents::unsaved::refuse(client, tab.entity_id(), tab.read(cx).connection(cx), "table_commit", t, cx))
            {
                cx.update(|cx| controls.update(cx, |c, cx| c.agent_drop_failed(&session, cx)));
                finish(&tab, ix, Some("not run: its earlier changes were rolled back".into()), cx);
                return Err(e);
            }
            let failure = jnana_db::EditFailure { kind, error: words.clone(), change: None, end: None };
            let out = table_end::end_answer(commit, Err(&failure));
            if kind != jnana_db::EditFailureKind::CommitUnknown {
                cx.update(|cx| controls.update(cx, |c, cx| c.agent_drop_failed(&session, cx)));
            }
            out
        }
        _ => table_end::end_answer(commit, Ok(())),
    };
    let word = out["status"].as_str().unwrap_or("done").replace('_', " ");
    finish(&tab, ix, Some(word), cx);
    calm_strip_table(client, &tab, step, cx);
    Ok(answered(client, &tab, step, out, cx))
}

/// `wait_transaction` on a table tab: waits for anyone's uncommitted changes
/// there to be committed or rolled back; with none, says how the last
/// transaction ended (the user may have ended it already). `None`: the tab is
/// no table tab.
pub(in crate::agents) async fn wait_end(client: ClientId, tab: &Entity<QueryTab>, wait: Duration, cx: &mut AsyncApp) -> Option<Value> {
    if !cx.update(|cx| tab.read(cx).is_table_tab()) {
        return None;
    }
    // Those of the table on show now: the user may follow a key once they
    // are ended, and how they ended is still told.
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let open = |cx: &mut AsyncApp| cx.update(|cx| controls.read(cx).uncommitted_changes().0 > 0);
    let was_open = open(cx);
    let under = cx.update(|cx| under_way(client, tab, cx));
    let begun = Instant::now();
    while open(cx) && begun.elapsed() < wait && !under.flag.get() {
        sleep(cx, POLL).await;
    }
    let waiting = open(cx);
    let me = cx.update(|cx| me_and_session(client, cx).1);
    let end = if waiting { None } else { cx.update(|cx| controls.read(cx).agent_last_end().cloned()) };
    // How it ended: never "ended" where nothing is known to have landed.
    let status = match &end {
        _ if waiting => "pending",
        Some(end) => end.end,
        None if was_open => "ended",
        None => "no_transaction",
    };
    let message = match status {
        "pending" if under.by_user.get() => "The user chose Stop: the changes in this table tab are still uncommitted.",
        "pending" => "The changes in this table tab are still uncommitted: call again to keep waiting.",
        "no_transaction" => "Nothing is uncommitted in this table tab: there is nothing to wait for.",
        "committed" => "The transaction in this table tab was committed.",
        "rolled_back" => "The transaction in this table tab was rolled back: nothing of it is in the database.",
        "unknown" => "The COMMIT was sent but its answer was lost: the changes may or may not be in the database. Check the data.",
        _ => "The transaction in this table tab has ended; tab_state says how it stands.",
    };
    drop(under);
    cx.update(|cx| refresh_stop(tab, cx));
    let tab_state = cx.update(|cx| state_json(client, tab, cx));
    let transaction = cx.update(|cx| transaction_of(tab, &me, cx));
    let mut out = json!({ "status": status, "message": message, "tab_state": tab_state, "transaction": transaction });
    if let Some(end) = end {
        out["last_end"] = end_json(&end, &me);
    }
    Some(out)
}
