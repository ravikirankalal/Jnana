//! `table_edit`'s `undo`: taking back the agent's own changes.
//!
//! Not here: making changes (`edit`), what changes are told as (`ran`).

use gpui_kit::{AsyncApp, Entity};
use jnana_query::{AgentOutcome, PendingChange, QueryTab};
use serde_json::{Value, json};

use super::super::ClientId;
use super::super::errors::bad_args;
use super::super::file_tools::{begin_step, finish, name_of};
use super::super::tab_state::Call;
use super::super::tools::{Res, sleep, str_arg};
use super::ran::{ALL_ROLLED_BACK, SEND_AGAIN, renumbered};
use super::reach::run_note;
use super::state::{me_and_session, unchanged};
use super::stops::{calm_strip_table, under_way};
use super::told::{answered, pending_json};
use super::{POLL, STRIP};
use crate::agent_steps::AgentState;

/// `table_edit`'s `undo`: takes back changes of the agent's own that haven't
/// run. Nothing is written, so there is no card.
pub(super) async fn table_undo(client: ClientId, args: &Value, ids: Vec<u32>, tab: Entity<QueryTab>, cx: &mut AsyncApp) -> Res {
    if ["cells", "add", "delete"].into_iter().any(|k| args.get(k).and_then(Value::as_array).is_some_and(|a| !a.is_empty())) {
        return Err(bad_args("undo", "\"undo\" goes alone: nothing was run. Send the other changes in their own call."));
    }
    cx.update(|cx| unchanged(client, args, &tab, Call::Edit { keys: &[], by_number: false }, cx))?;
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let session = cx.update(|cx| me_and_session(client, cx).1);
    let name = cx.update(|cx| name_of(&tab, cx));
    let count = ids.len();
    let title = format!("Undid {count} {} of {name}", if count == 1 { "change" } else { "changes" });
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let note = cx.update(|cx| run_note(client, args, cx)).ok_or_else(super::super::errors::client_gone)?;
    let under = cx.update(|cx| under_way(client, &tab, cx));
    let (step, ix) = begin_step(client, &tab, &title, &reason, STRIP, AgentState::Working("Undoing a change".into()), cx)?;
    // What the transaction holds of the agent's now: a failure undoes it.
    let held: Vec<PendingChange> = cx.update(|cx| controls.read(cx).agent_pending_changes(cx)).into_iter().filter(|c| c.session.as_deref() == Some(&session)).collect();
    let asked = cx.update(|cx| controls.update(cx, |c, cx| c.agent_undo(&ids, note, &session, cx)));
    // Taken: its ROLLBACK TO SAVEPOINT, and the later changes run again,
    // are on their way.
    if asked.is_ok() {
        cx.update(|cx| super::super::approval::note_sent(args, cx));
    }
    let before = match asked {
        Ok(before) => before,
        Err(why) => {
            finish(&tab, ix, Some("not run".into()), cx);
            let out = json!({ "status": "not_run", "message": format!("Nothing was undone: {why}."), "not_run": [{ "edit": title, "why": why }] });
            return Ok(answered(client, &tab, step, out, cx));
        }
    };
    let mut told_to_stop = false;
    let outcome = loop {
        let outcome = cx.update(|cx| controls.read(cx).agent_undo_outcome(&ids, &before));
        if outcome != AgentOutcome::Sending {
            break outcome;
        }
        if !told_to_stop && (under.flag.get() || under.by_user.get()) {
            told_to_stop = true;
            // Only the user's Stop cancels a statement running again.
            if under.by_user.get() {
                cx.update(|cx| controls.update(cx, |c, cx| c.agent_user_stop_replay(&session, cx)));
            }
        }
        sleep(cx, POLL).await;
    };
    let named = |ids: &[u32]| ids.iter().map(|id| format!("c{id}")).collect::<Vec<_>>();
    let out = match outcome {
        AgentOutcome::Failed { why, words, .. } if why == "not_sent" => {
            json!({ "status": "not_run", "message": format!("Nothing was undone: {words}."), "not_run": [{ "edit": title, "why": words }] })
        }
        AgentOutcome::Failed { why, words, refused } => {
            cx.update(|cx| controls.update(cx, |c, cx| c.agent_drop_failed(&session, cx)));
            let mut failed = json!({ "error": words, "why": why });
            if let Some(refused) = refused {
                failed["where"] = json!(refused);
            }
            let held = cx.update(|cx| renumbered(held, &tab, cx));
            json!({ "status": "failed", "failed": failed, "rolled_back": true, "undone": pending_json(&held, &session), "not_run": [], "message": format!("{ALL_ROLLED_BACK} {SEND_AGAIN}") })
        }
        _ => {
            // With the ids asked for go any of the agent's that only changed
            // a row one of them added.
            let gone = cx.update(|cx| controls.read(cx).agent_gone(&before));
            let mut out = json!({ "status": "ran", "undid": named(&gone), "not_run": [] });
            if told_to_stop && under.by_user.get() {
                out["message"] = json!("The user chose Stop, but the undo had already run.");
            }
            out
        }
    };
    let word = match out["status"].as_str() {
        Some("ran") => None,
        status => status.map(|s| s.replace('_', " ")),
    };
    finish(&tab, ix, word, cx);
    calm_strip_table(client, &tab, step, cx);
    Ok(answered(client, &tab, step, out, cx))
}
