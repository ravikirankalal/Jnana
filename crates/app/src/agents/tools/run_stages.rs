//! The stages of `run` that happen around the terminal's own run: naming the
//! statements, bringing the terminal up, checking it is free, recording a
//! write the user declined, and undoing a dry run.
//!
//! Not here: what the answer says afterwards (`run_answer.rs`), the COMMIT
//! (`commit.rs`), or the approval itself (`agents/approval.rs`).

use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_connections::ConnectionRegistry;
use jnana_terminal::TerminalTab;
use serde_json::{Value, json};

use super::{OPEN_TIMEOUT, POLL, TERMINAL_CONNECT, dry_run_leftover, keychain_wait, linked, show_tab, sleep, step_name, str_arg};
use crate::agents::Target;
use crate::agents::errors::{AgentError, Code, busy, err, window_gone};

/// Phase 12: one name per statement (board AgentNames); 14c: Jnana's for
/// those left out. explain and dry_run named theirs on the statement itself
/// and pass `_names` (and `_named_by`).
pub(in crate::agents) fn name_statements(args: &Value, tab: &Entity<TerminalTab>, sql: &str, cx: &mut AsyncApp) -> Result<Vec<(String, crate::agents::names::NamedBy)>, AgentError> {
    use crate::agents::names::{NamedBy, clean, fill};
    Ok(match args.get("_names").and_then(Value::as_array) {
        Some(given) => {
            let by: Vec<&str> = args.get("_named_by").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            given
                .iter()
                .filter_map(|n| n.as_str().map(clean))
                .enumerate()
                .map(|(i, n)| (n, if by.get(i) == Some(&"jnana") { NamedBy::Jnana } else { NamedBy::Agent }))
                .collect()
        }
        None => {
            let engine = cx.update(|cx| tab.read(cx).engine());
            fill(args, sql, engine)?
        }
    })
}

/// The user's terminal may not be open yet (restored ones open when shown):
/// bring it forward and wait for its connection.
pub(in crate::agents) async fn open_guest_terminal(tab: &Entity<TerminalTab>, t: &Target, cx: &mut AsyncApp) -> Result<(), AgentError> {
    if cx.update(|cx| tab.read(cx).session().is_none()) {
        show_tab(tab, t, cx)?;
        cx.update(|cx| tab.update(cx, |tab, cx| tab.open_now(cx)));
        let begun = Instant::now();
        // Stuck fix: a connect is waited on up to the terminal's own 25 s
        // deadline, never longer.
        while begun.elapsed() < OPEN_TIMEOUT.min(TERMINAL_CONNECT) && cx.update(|cx| tab.read(cx).session().is_none() && tab.read(cx).open_error().is_none()) {
            sleep(cx, Duration::from_millis(100)).await;
        }
    }
    Ok(())
}

/// The terminal is free to run: not running, not asking the user, and
/// connected. Returns the id of its last block, so the answer carries only
/// this call's blocks.
pub(in crate::agents) fn free_and_connected(tab: &Entity<TerminalTab>, cx: &mut AsyncApp) -> Result<u64, AgentError> {
    let (running, confirming, connected, last) = cx.update(|cx| {
        let t = tab.read(cx);
        (t.is_running(), t.confirming(), linked(t), t.blocks().last().map_or(0, |b| b.id))
    });
    if running {
        return Err(busy("the terminal is still running; wait for it, or call stop"));
    }
    // A run waiting for the user's Run anyway / Esc: nothing is stacked on
    // it (a new run would drop that question and what it left open).
    if confirming {
        return Err(busy("the terminal waits for the user to answer Jnana's question about your last statement (Run anyway, or Esc); call again once they have"));
    }
    if !connected {
        let (connection, open_error) = cx.update(|cx| (tab.read(cx).connection(), tab.read(cx).open_error().map(str::to_string)));
        if cx.update(|cx| ConnectionRegistry::global(cx).read(cx).waits_for_keychain(connection)) {
            return Err(keychain_wait());
        }
        let message = open_error.unwrap_or_else(|| "the terminal isn't connected yet".into());
        return Err(err(Code::Disconnected, message));
    }
    Ok(last)
}

/// A write asked about on the card and not run (Don't run, or no answer): a
/// step of its own, so the log keeps what was asked and what the user chose
/// (QA D8: the entry vanished). Returns `reply` with that step's number.
pub(in crate::agents) fn record_unrun_write(args: &Value, tab: &Entity<TerminalTab>, sql: &str, reason: &str, names: &[String], mut reply: Value, cx: &mut AsyncApp) -> Value {
    let outcome = match reply["status"].as_str() {
        Some("declined") => Some("declined"),
        Some("no_answer") => Some("not run: no answer"),
        _ => None,
    };
    let Some(outcome) = outcome else { return reply };
    let (step, entry) = crate::agents::collab_tools::begin_step(tab, jnana_terminal::RunBy::Agent, str_arg(args, "_title").unwrap_or(sql), reason, crate::agent_steps::AgentState::Idle, cx);
    crate::agents::record::claim_tab(args, tab, entry, cx);
    let shown_sql = str_arg(args, "_sql").unwrap_or(sql).to_string();
    crate::agents::collab_tools::name_step(tab, entry, step_name(names), Some(shown_sql), Some(crate::agent_log::ASKED), cx);
    cx.update(|cx| {
        let connection = tab.read(cx).connection();
        let waited = (outcome == "not run: no answer").then(|| crate::agents::approval::card_wait(args));
        crate::agent_steps::AgentSteps::global(cx).update(cx, |s, cx| {
            s.update(
                connection,
                entry,
                |e| {
                    e.outcome = Some(outcome.into());
                    e.waited = waited;
                },
                cx,
            )
        });
    });
    // Its own step: the dry run's stays under dry_run.
    reply["step"] = json!(step);
    reply
}

/// P0: a dry run never leaves its BEGIN or savepoint behind. Stopped at
/// Jnana's question (no WHERE…), refused or failed with its own BEGIN still
/// open, it is undone here and the question goes: a dry run is never "Run
/// anyway". Returns whether it had stopped at Jnana's question, when it was
/// undone.
pub(in crate::agents) async fn undo_dry_run(tab: &Entity<TerminalTab>, added: &[String], step: u32, guest: Option<&str>, t: &Target, cx: &mut AsyncApp) -> Result<Option<bool>, AgentError> {
    let (confirming, txn_open) = cx.update(|cx| (tab.read(cx).confirming(), tab.read(cx).txn(cx).is_some()));
    let Some(undo) = dry_run_leftover(added, confirming, txn_open) else { return Ok(None) };
    let text = undo.join("\n");
    let started = cx
        .update_window(t.window, |_, window, cx| {
            tab.update(cx, |tab, cx| {
                tab.dismiss_confirm(cx);
                tab.mark_next_run(jnana_terminal::RunMark { added: undo.clone(), ..Default::default() });
                tab.run_as_agent(&text, "Undo the dry run: it never keeps a change", Some(step), guest, window, cx)
            })
        })
        .map_err(window_gone)?;
    let begun = Instant::now();
    while started && cx.update(|cx| tab.read(cx).is_running()) && begun.elapsed() < OPEN_TIMEOUT {
        sleep(cx, POLL).await;
    }
    Ok(Some(confirming))
}
