//! `table_edit`'s change: planned, asked for on the write card or held for
//! the user, run, and waited for.
//!
//! Not here: its `undo` (`undo`), reading its arguments (`args`), what its
//! changes are told as (`ran`).

use std::time::Duration;

use gpui_kit::{App, AppContext as _, AsyncApp};
use jnana_query::{AgentCard, AgentOutcome, AgentRunRefused, PendingChange, PendingState, PlannedEdit};
use jnana_ui::AppPrefs;
use jnana_ui::system::WriteAnswer;
use serde_json::{Value, json};

use super::super::access::AgentAccess;
use super::super::errors::{AgentError, Code, busy, err, tab_refusal, window_gone};
use super::super::file_tools::{begin_step, finish, name_of};
use super::super::tab_state::Call;
use super::super::tools::{Res, clock_now, sleep, str_arg, waited_since};
use super::super::{ClientId, Hub, Target};
use super::args::{edit_arg, keys_of_rows, undo_arg};
use super::ran::{ALL_ROLLED_BACK, Ran, SEND_AGAIN, changes_json, edit_title, renumbered};
use super::reach::{cannot_load, ensure_rows, on_the_way, run_note, settled, table_tab};
use super::state::{me_and_session, say_kept, unchanged};
use super::stops::{another_held, calm_strip_table, under_way};
use super::told::{answered, object, pending_json};
use super::undo::table_undo;
use super::{POLL, STRIP};
use crate::agent_steps::AgentState;

/// How long a write waits for the user (their Commit, or their Allow) when
/// the call gives no `wait_ms`, as in a terminal.
const ANSWER_WAIT: Duration = Duration::from_secs(10 * 60);
/// Said after the user's Deny or Stop.
const STOPPED_NEXT: &str = " Don't send it again unless they ask.";

/// The card's rows and the rows about to change are the same rows, holding
/// the same: an Allow is never for anything else.
fn as_on_card(card: &PlannedEdit, now: &PlannedEdit) -> bool {
    card.cells.len() == now.cells.len()
        && card.delete.len() == now.delete.len()
        && card.cells.iter().zip(&now.cells).all(|(a, b)| a.key == b.key && a.column == b.column && a.before == b.before)
        && card.delete.iter().zip(&now.delete).all(|(a, b)| a.key == b.key && a.values == b.values)
}

/// How long the call waits for the user.
fn wait_of(args: &Value) -> Duration {
    args.get("wait_ms").and_then(Value::as_u64).map_or(ANSWER_WAIT, Duration::from_millis)
}

pub(super) async fn table_edit(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let tab = table_tab(client, args, t, cx)?;
    // Its earlier changes here were rolled back behind it: not run, once
    // (`unsaved`). Asked again as the last thing before the send.
    if let Some(e) = cx.update(|cx| crate::agents::unsaved::refuse(client, tab.entity_id(), tab.read(cx).connection(cx), "table_edit", t, cx)) {
        return Err(cx.update(|cx| say_kept(e, client, &tab, cx)));
    }
    // A tab without its session takes no change: it would only be kept, and
    // an agent's is not kept to be run later.
    if let Some(why) = cx.update(|cx| tab.update(cx, |t, cx| t.hold_send(cx))) {
        return Err(busy(format!("{why}, so nothing was run; call again once the tab has reconnected")));
    }
    if let Some(answer) = cannot_load(client, args, &tab, cx).await {
        return answer;
    }
    ensure_rows(&tab, t, cx).await?;
    settled(&tab, cx).await?;
    let (access, production, connection, place) = cx.update(|cx| {
        let id = tab.read(cx).connection(cx);
        let profile = id.and_then(|id| jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(id).cloned());
        (
            profile.as_ref().map(super::super::access::access_of),
            profile.as_ref().is_some_and(|p| p.environment == Some(jnana_db::Environment::Production)),
            id,
            profile.map(|p| p.display_name()).unwrap_or_default(),
        )
    });
    if access != Some(AgentAccess::AskWrites) {
        return Err(err(
            Code::ReadOnly,
            "this connection is read only, so its rows can't be edited. Mark the rows and say what to change (table_mark), so the user decides.",
        ));
    }
    let undo = undo_arg(args)?;
    if !undo.is_empty() {
        return table_undo(client, args, undo, tab, cx).await;
    }
    let asked_for = cx.update(|cx| edit_arg(args, &tab, cx))?;
    let by_number = asked_for.by_number;
    // `me` is shown; `session` is who owns the changes.
    let ((me, session), program) = cx.update(|cx| (me_and_session(client, cx), Hub::global(cx).read(cx).client_name(client).unwrap_or_default()));
    let keys = cx.update(|cx| keys_of_rows(&tab, &asked_for.rows, cx));
    cx.update(|cx| unchanged(client, args, &tab, Call::Edit { keys: &keys, by_number }, cx))?;
    let controls = cx.update(|cx| tab.read(cx).results_controls().clone());
    let refused = |r: jnana_query::AgentEditRefusal| {
        let message = format!("Nothing of this call was applied: {}.", r.message.trim_end_matches('.'));
        if r.own_kept {
            err(Code::UnsavedChanges, message)
        } else if r.users {
            err(Code::UnsavedChanges, format!("{message} The user's values are kept.")).hint("leave those out, or ask the user to commit or roll back their changes; where they are typing, tell them rather than trying again")
        } else {
            tab_refusal(message)
        }
    };
    // Planned from the rows as they are at that moment, every time.
    let planned = |cx: &App| -> Result<PlannedEdit, AgentError> {
        // While the call waited the tab may have gone to another table.
        if *tab.read(cx).results_controls() != controls {
            return Err(err(Code::TabChanged, "The tab shows another table now: nothing was run.").hint("read it with table_read, then call again"));
        }
        let edit = asked_for.now(&tab, cx)?;
        tab.read(cx).results_controls().read(cx).agent_plan_edit(&edit, &session, cx).map_err(refused)
    };
    let plan = cx.update(|cx| planned(cx))?;
    let reason = str_arg(args, "reason").unwrap_or("").to_string();
    let note = cx.update(|cx| run_note(client, args, cx)).ok_or_else(super::super::errors::client_gone)?;
    let name = cx.update(|cx| name_of(&tab, cx));
    let title = edit_title(&plan, &name);
    let ticket = cx.update(|cx| super::super::halt::ticket(client, args, &[], Some(&tab), cx));
    let under = cx.update(|cx| under_way(client, &tab, cx));
    let (step, ix) = begin_step(client, &tab, &title, &reason, STRIP, AgentState::Working("Editing a table".into()), cx)?;
    // Why the call is to stop, when it is.
    let stopped = |cx: &mut AsyncApp| -> Option<&'static str> {
        if under.by_user.get() {
            return Some("the user chose Stop");
        }
        if under.flag.get() {
            return Some("you called stop");
        }
        cx.update(|cx| ticket.stopped(t, cx))
    };
    let not_run = |why: &str| json!([{ "edit": title.clone(), "why": why }]);
    let begun = clock_now(cx);
    let wait = wait_of(args);
    let ended = |status: &str, message: String, why: &str, cx: &mut AsyncApp| -> Res {
        let outcome = match status {
            "no_answer" => "no answer".into(),
            // Who stopped it, never read as the user's Deny.
            "cancelled" => format!("stopped · {}", match why {
                "the user chose Stop" => "you stopped it".to_string(),
                "you called stop" => format!("{me} stopped it"),
                why => why.to_string(),
            }),
            _ => status.replace('_', " "),
        };
        finish(&tab, ix, Some(outcome), cx);
        let out = json!({ "status": status, "message": message, "not_run": not_run(why) });
        Ok(answered(client, &tab, step, out, cx))
    };

    let mut allowed = cx.update(|cx| AppPrefs::global(cx).prefs().agents.allowed(&program, jnana_db::AllowKind::Writes).is_some());
    // Allowed before this call: no card will be shown, and the answer says why.
    let always = allowed;
    // What the card showed: an Allow is for that and nothing else.
    let mut on_card: Option<PlannedEdit> = None;
    let (ran, plan) = loop {
        // Until it is sent, an async request's write waits for the user: a
        // code run that ends now says it won't run.
        let waiting = cx.update(|cx| super::super::approval::waits_in_table(args, cx));
        // The terminal's rule: while the user's transaction is open the write
        // waits, with no card.
        if cx.update(|cx| controls.read(cx).agent_blocked(&session, cx)) {
            // One held write at a time, as in a terminal.
            if cx.update(|cx| another_held(client, &tab, cx)) {
                let why = "another write of yours already waits for the user";
                return ended("not_run", format!("Nothing was run: {why} in this tab. wait_transaction says when it can."), why, cx);
            }
            under.held.set(true);
            cx.update(|cx| tab.update(cx, |f, cx| f.set_commit_waiter(Some(me.clone().into()), None, cx)));
            // The line over the grid that says this call waits; dropped
            // before the redraw below.
            let line = cx.update(|cx| controls.update(cx, |c, cx| c.agent_hold(note.clone(), &asked_for.edit, step, cx)));
            let held = loop {
                if let Some(why) = stopped(cx) {
                    break Some(why);
                }
                if waited_since(begun, cx) >= wait {
                    break Some("the user's changes are still uncommitted");
                }
                if !cx.update(|cx| controls.read(cx).agent_blocked(&session, cx)) {
                    break None;
                }
                sleep(cx, POLL).await;
            };
            under.held.set(false);
            drop(line);
            cx.update(|cx| tab.update(cx, |f, cx| f.set_commit_waiter(None, None, cx)));
            if let Some(why) = held {
                let next = match why {
                    "the user's changes are still uncommitted" => " Call wait_transaction, then send it again.",
                    "the user chose Stop" => STOPPED_NEXT,
                    _ => "",
                };
                return ended("not_run", format!("Your write waited for the user's Commit or Roll back in this tab: nothing was run, because {why}.{next}"), why, cx);
            }
        }

        // The write card, unless allowed already. One card at a time: it
        // waits its turn behind another call's.
        if !allowed {
            let ticket = loop {
                let mut holder = None;
                // No card over rows still on their way.
                if !cx.update(|cx| on_the_way(&tab, cx)) {
                    let asked = cx.update(|cx| {
                        let shown = planned(cx)?;
                        let card = controls.update(cx, |c, cx| {
                            let (columns, keys, rows) = c.agent_card_rows(&shown, cx);
                            let card = AgentCard { agent: me.clone(), table: name.clone(), connection: place.clone(), production, columns, keys, rows, reason: reason.clone() };
                            c.agent_ask(card, cx)
                        });
                        Ok::<_, AgentError>(card.map(|ticket| (ticket, shown)))
                    });
                    match asked {
                        Ok(Ok((ticket, shown))) => {
                            on_card = Some(shown);
                            break ticket;
                        }
                        Ok(Err(ahead)) => holder = Some(ahead),
                        Err(e) => {
                            finish(&tab, ix, Some("not run".into()), cx);
                            return Err(e);
                        }
                    }
                }
                let stop = stopped(cx);
                if stop.is_some() || waited_since(begun, cx) >= wait {
                    let (why, message) = match holder {
                        Some(holder) => {
                            let why = stop.unwrap_or("the card ahead of yours was still waiting");
                            (why, format!("Your write was held behind {holder}'s card, which waits for the user: nothing was run, because {why}."))
                        }
                        None => {
                            let why = stop.unwrap_or("the table query had not finished");
                            (why, format!("Nothing was run: {why}."))
                        }
                    };
                    return ended("not_run", message, why, cx);
                }
                sleep(cx, POLL).await;
            };
            super::super::collab_tools::front(t, true, cx);
            let asked = clock_now(cx);
            // What the card's change builds on: the agent's own changes run
            // in the open transaction.
            let (ends, built_on) = cx.update(|cx| {
                let c = controls.read(cx);
                (c.agent_ends(), c.agent_pending_changes(cx).iter().any(|p| p.state == PendingState::Ran && p.session.as_deref() == Some(&session)))
            });
            let answer = loop {
                // They are rolled back (the idle limit, the server): the card
                // goes, and nothing of it can run.
                if built_on && cx.update(|cx| controls.read(cx).agent_ends() != ends && controls.read(cx).agent_last_end().is_some_and(|e| e.end != "committed")) {
                    break Err(("not_run", "the transaction your earlier changes were in was rolled back while the card waited"));
                }
                if let Some(answer) = cx.update(|cx| controls.update(cx, |c, cx| c.agent_take_answer(&ticket, cx))) {
                    break Ok(answer);
                }
                if let Some(why) = stopped(cx) {
                    // Stopped, not declined: nobody answered the card.
                    let status = if super::super::closing::is_gone(why) { "not_run" } else { "cancelled" };
                    break Err((status, why));
                }
                if waited_since(asked, cx) >= wait {
                    break Err(("no_answer", "the user didn't answer"));
                }
                sleep(cx, POLL).await;
            };
            let refusal = match answer {
                Ok(WriteAnswer::Deny) => Some(("declined", "the user chose Deny")),
                Ok(WriteAnswer::Always) => {
                    cx.update(|cx| super::super::allow::set_agent_kind(&program, connection, jnana_db::AllowKind::Writes, true, cx));
                    None
                }
                Ok(WriteAnswer::Allow) => None,
                Err(why) => Some(why),
            };
            if let Some((status, why)) = refusal {
                cx.update(|cx| controls.update(cx, |c, cx| c.agent_withdraw(&ticket, cx)));
                // This answer says the loss: not refused a second time.
                if why.starts_with("the transaction your earlier changes were in") {
                    cx.update(|cx| crate::agents::unsaved::told(client, tab.read(cx).own_session_key(cx), cx));
                }
                let next = match (status, why) {
                    ("no_answer", _) => " Tell the user, and call again once they are there.",
                    (_, "the user chose Deny" | "the user chose Stop") => STOPPED_NEXT,
                    ("not_run", _) => " Read the rows with table_read before calling again.",
                    _ => "",
                };
                return ended(status, format!("Nothing was run: {why}.{next}"), why, cx);
            }
            allowed = true;
        }

        // Checked again: an Allow never applies to a row that changed while
        // it waited.
        if let Err(e) = settled(&tab, cx).await {
            finish(&tab, ix, Some("not run".into()), cx);
            return Err(e);
        }
        // A rollback that came since the call began (held, carded, or a slow
        // read between): nothing is awaited from here to the send.
        if let Some(e) = cx.update(|cx| crate::agents::unsaved::refuse(client, tab.entity_id(), tab.read(cx).connection(cx), &title, t, cx)) {
            finish(&tab, ix, Some("not run: its earlier changes were rolled back".into()), cx);
            return Err(cx.update(|cx| say_kept(e, client, &tab, cx)));
        }
        if let Err(e) = cx.update(|cx| unchanged(client, args, &tab, Call::Edit { keys: &keys, by_number }, cx)) {
            finish(&tab, ix, Some("not run".into()), cx);
            return Err(e);
        }
        if let Some(why) = stopped(cx) {
            return ended("not_run", format!("Stopped before anything was sent: {why}."), why, cx);
        }
        // The user came between: it waits again, allowed as it was.
        if cx.update(|cx| controls.read(cx).agent_blocked(&session, cx)) {
            continue;
        }
        let plan_now = match cx.update(|cx| planned(cx)) {
            Ok(plan) => plan,
            Err(e) => {
                finish(&tab, ix, Some("not run".into()), cx);
                return Err(e);
            }
        };
        if on_card.as_ref().is_some_and(|card| !as_on_card(card, &plan_now)) {
            finish(&tab, ix, Some("not run".into()), cx);
            return Err(err(Code::TabChanged, "What a row on the card holds changed while it waited: nothing was run.").hint("read the rows with table_read, then call again"));
        }
        // From here it is sent: no longer one that waits.
        drop(waiting);
        cx.update(|cx| crate::agents::unsaved::sending_table(client, &tab, "", cx));
        let made = cx
            .update_window(t.window, |_, window, cx| controls.update(cx, |c, cx| c.agent_run_edit(&plan_now, note.clone(), &session, window, cx)))
            .map_err(window_gone)?;
        match made {
            Ok(Some(ran)) => break (ran, plan_now),
            Ok(None) => {
                finish(&tab, ix, Some("nothing to change".into()), cx);
                return Ok(answered(client, &tab, step, json!({ "status": "ran", "changes": [], "message": "Every cell already holds that value: nothing was sent." }), cx));
            }
            Err(AgentRunRefused::Wait) => {}
            Err(AgentRunRefused::Cannot(e)) => {
                finish(&tab, ix, Some("failed".into()), cx);
                return Err(tab_refusal(e));
            }
        }
        sleep(cx, POLL).await;
    };
    let id = ran.action;
    under.action.set(Some(id));
    // The call's line over the grid opens this step in Activity.
    cx.update(|cx| controls.update(cx, |c, _| c.agent_line_step(id, step)));
    // What the transaction holds of the agent's now: a failure undoes it.
    let before: Vec<PendingChange> = cx.update(|cx| controls.read(cx).agent_pending_changes(cx)).into_iter().filter(|c| c.session.as_deref() == Some(&session)).collect();
    let mut told_to_stop = false;
    let mut left_running = false;
    let outcome = loop {
        let outcome = cx.update(|cx| controls.read(cx).agent_outcome(id));
        if outcome != AgentOutcome::Sending {
            break outcome;
        }
        if !told_to_stop && stopped(cx).is_some() {
            told_to_stop = true;
            // The agent's own stop never costs the user's changes; the
            // user's Stop is theirs to spend.
            let by_user = under.by_user.get();
            left_running = !cx.update(|cx| {
                controls.update(cx, |c, cx| match by_user {
                    true => c.agent_user_stop_action(id, &session, cx),
                    false => c.agent_stop_action(id, &session, cx),
                })
            });
        }
        sleep(cx, POLL).await;
    };
    let out = match outcome {
        AgentOutcome::Done => {
            // A run that waited for this statement moves the rows: its
            // numbers are given. Not finishing in time only leaves them out.
            let is_settled = settled(&tab, cx).await.is_ok();
            let told = cx.update(|cx| {
                let c = controls.read(cx);
                Ran {
                    after: plan.cells.iter().map(|cell| c.agent_value(cell, cx)).collect(),
                    cell_rows: plan.cells.iter().map(|cell| c.agent_row_of_key(&cell.key, cx)).collect(),
                    delete_rows: plan.delete.iter().map(|d| c.agent_row_of_key(&d.key, cx)).collect(),
                    added: ran.added.iter().enumerate().map(|(nth, new)| c.agent_added(*new, &plan, nth, cx)).collect(),
                    settled: is_settled,
                }
            });
            finish(&tab, ix, Some("uncommitted".into()), cx);
            // Noted on the session the change went in (a tab may take its
            // session only as it runs).
            cx.update(|cx| crate::agents::unsaved::ran(client, tab.entity_id(), tab.read(cx).own_session_key(cx), false, cx));
            calm_strip_table(client, &tab, step, cx);
            let mut out = json!({ "status": "ran", "changes": changes_json(id, &plan, &told), "not_run": [] });
            if always {
                out["by"] = json!("always_allow");
            }
            if under.by_user.get() {
                out["message"] = json!("The user chose Stop, but this change had already run: it is in the transaction, uncommitted. table_rollback, or the user's Undo or Roll back, takes it back.");
            } else if left_running {
                out["message"] = json!("Stop came while the statement ran beside the user's changes, so it was not cancelled: it ran.");
            }
            out
        }
        AgentOutcome::Failed { why, words, refused } => {
            let changes = cx.update(|cx| controls.read(cx).agent_pending_changes(cx));
            cx.update(|cx| controls.update(cx, |c, cx| c.agent_drop_failed(&session, cx)));
            // The session found the transaction gone as the change was sent:
            // the same refusal as before the send.
            if why == "ended"
                && let Some(e) = cx.update(|cx| crate::agents::unsaved::refuse(client, tab.entity_id(), tab.read(cx).connection(cx), &title, t, cx))
            {
                finish(&tab, ix, Some("not run: its earlier changes were rolled back".into()), cx);
                return Err(cx.update(|cx| say_kept(e, client, &tab, cx)));
            }
            // This answer says everything was rolled back: not refused for
            // it again.
            cx.update(|cx| crate::agents::unsaved::told(client, tab.read(cx).own_session_key(cx), cx));
            finish(&tab, ix, Some("failed".into()), cx);
            if why == "not_sent" {
                json!({ "status": "not_run", "message": format!("Nothing was sent: {words}"), "not_run": not_run(&words) })
            } else {
                let mut failed = json!({ "error": words, "why": why });
                if let Some(refused) = refused {
                    failed["where"] = json!(refused);
                }
                // The change the server stopped at, when it said which.
                if let Some(at) = cx.update(|cx| controls.read(cx).agent_refused_change().cloned()) {
                    failed["id"] = json!(format!("c{id}"));
                    failed["kind"] = json!(at.kind);
                    failed["row"] = json!(cx.update(|cx| controls.read(cx).agent_row_of_key(&at.key, cx)));
                    failed["key"] = object(&at.key);
                    if let Some(column) = at.column {
                        failed["column"] = json!(column);
                        failed["value"] = json!(at.value);
                    }
                }
                // What the transaction held before this call, and what of
                // this call is kept nowhere: all of it is undone.
                let mut undone = before.clone();
                undone.extend(changes.into_iter().filter(|c| !before.contains(c)));
                let undone = cx.update(|cx| renumbered(undone, &tab, cx));
                let message = match under.by_user.get() {
                    true => format!("The user chose Stop. {ALL_ROLLED_BACK}"),
                    false => format!("{ALL_ROLLED_BACK} {SEND_AGAIN}"),
                };
                json!({ "status": "failed", "failed": failed, "rolled_back": true, "undone": pending_json(&undone, &session), "not_run": [], "message": message })
            }
        }
        AgentOutcome::Gone | AgentOutcome::Sending => {
            finish(&tab, ix, Some("ended".into()), cx);
            json!({ "status": "not_run", "message": "The change was taken back before it ran: the user rolled back or gave it up, or stop did. tab_state says how the tab stands.", "not_run": not_run("taken back before it ran") })
        }
    };
    Ok(answered(client, &tab, step, out, cx))
}
