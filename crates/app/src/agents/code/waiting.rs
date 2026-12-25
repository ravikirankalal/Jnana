//! A code run that goes on while the agent waits: what `codemode`, `wait`
//! and `stop` answer while it runs (`paused` with what it waits for), and
//! the watcher that follows the run, tells it what the user is being asked
//! (card, question, handed-over statement, delete card) and ends it when the
//! sandbox does.
//!
//! Not here: how a run ends and what the agent is told then (`ending.rs`),
//! or the run's state itself (`run.rs`).

use std::time::{Duration, Instant};

use chrono::Local;
use gpui_kit::{App, AsyncApp};
use jnana_db::CodeRunId;
use serde_json::{Value, json};

use super::ending::finish;
use super::host;
use super::run::{CodeRuns, Run, RunsEvent, Step};
use crate::agents::Target;
use crate::agents::tools::sleep;

/// Waits up to `wait` for run `id` to end: its answer, else `paused`.
pub(super) async fn wait_answer(id: CodeRunId, wait: Duration, cx: &mut AsyncApp) -> Value {
    let begun = Instant::now();
    loop {
        let now = cx.update(|cx| {
            CodeRuns::global(cx).update(cx, |r, _| {
                r.get_mut(id).map(|run| match &run.ended {
                    // The agent has its end now: resume won't tell it again.
                    Some(e) => {
                        run.told = true;
                        (true, e.answer.clone())
                    }
                    None => (false, paused(run)),
                })
            })
        });
        match now {
            None => return json!({ "status": "error", "run": id.to_string(), "error": { "code": "no_session", "message": format!("No code run {id} in this Jnana") } }),
            Some((true, answer)) => return answer,
            Some((false, answer)) if begun.elapsed() >= wait => return answer,
            Some(_) => sleep(cx, host::TICK).await,
        }
    }
}

/// `paused`: the run goes on; what it waits for.
pub(crate) fn paused(run: &Run) -> Value {
    let pending: Vec<Value> = run
        .current()
        .filter(|s| s.waits_for.is_some())
        .map(|s| json!({ "step": s.n, "tool": s.tool, "waits_for": s.waits_for, "request": s.request.clone().unwrap_or_else(|| request_json(s, None)) }))
        .into_iter()
        .collect();
    let message = match run.current() {
        Some(s) if s.waits_for.is_some() => format!("Step {} ({}) waits for the user in Jnana; the run goes on there.", s.n, s.tool),
        Some(s) => format!("Step {} ({}) is still running; the run goes on in Jnana.", s.n, s.tool),
        None => "The code is still running in Jnana.".to_string(),
    };
    json!({
        "status": "paused",
        "run": run.id.to_string(),
        "pending": pending,
        "steps": run.steps_json(),
        "message": message,
        "next": format!("wait {{ run: \"{}\" }} picks it up; stop {{ run: \"{}\" }} ends it", run.id, run.id),
    })
}

/// Where a step waits: a terminal's or a file's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WaitPlace {
    Terminal(String),
    File(String),
    /// Jnana's own question on the statement (no WHERE…) in a terminal or
    /// a file tab (`file`), with the buttons it shows ("Run anyway or
    /// Cancel"): never the approval card's Allow or Deny (QA pass 2, 66).
    Question { place: String, file: bool, buttons: String },
}

/// A paused answer's `request` for step `s` that waits for the user: what
/// it waits for (the card, or the statement handed over), where, and the
/// statement or file, in the agent's own words where it gave them.
pub(crate) fn request_json(s: &Step, place: Option<&WaitPlace>) -> Value {
    let at = match place {
        Some(WaitPlace::Terminal(t)) | Some(WaitPlace::File(t)) | Some(WaitPlace::Question { place: t, .. }) => format!(" in {t}"),
        None => " in Jnana".to_string(),
    };
    let question = match place {
        Some(WaitPlace::Question { buttons, .. }) => Some(buttons.as_str()),
        _ => None,
    };
    let (card, message) = match (s.waits_for, s.tool.as_str()) {
        // Held while the user decides (a question of their own, Preferences,
        // a card): which, and that nothing of the step ran.
        _ if s.held.is_some() => ("user_question", format!("{}. This step hasn't started, so nothing of it has run; it starts once the user is done.", capital(s.held.as_deref().unwrap_or_default()))),
        // A dialog in front of the user (allowing the client),
        // in Jnana's own words for it.
        _ if s.asks_user.is_some() => ("dialog", s.asks_user.clone().unwrap_or_default()),
        _ if question.is_some() => ("confirmation", format!("Jnana asks the user about the statement{at} ({}); it has not run.", question.unwrap_or_default())),
        (Some("ask_to_run"), _) => ("handed_over", format!("The statement was handed to the user{at}: it runs only if they run it from their prompt.")),
        (Some("commit"), _) => ("commit", format!("The transaction waits for the user's Commit or Roll back{at}.")),
        (Some("user_transaction"), _) => (
            "user_transaction",
            format!("The write waits for the user's own transaction{at} to end (their Commit or Roll back); no card yet, nothing has run. Then it runs if always allowed, otherwise the user is asked on its card."),
        ),
        (_, "delete_file") => ("delete_card", format!("The user is asked to delete the file{at} (Delete or Don't delete); nothing is deleted until they choose.")),
        (_, "table_edit") => ("table_card", format!("The user is asked to allow the change in the table tab{at} (Allow or Deny); nothing of it has run.")),
        // Phase 19 option 3: Allow stays off while the user's own transaction
        // is open in that terminal, so the agent is told it may wait for that.
        _ => ("approval_card", format!("The user is asked to allow the statement{at} (Allow or Deny, or its typed name); it has not run. If the user has a transaction of their own open there, it waits for their Commit or Roll back first.")),
    };
    let mut out = json!({ "card": card, "message": message });
    match place {
        Some(WaitPlace::Terminal(t)) => out["terminal"] = json!(t),
        Some(WaitPlace::File(f)) => out["file"] = json!(f),
        Some(WaitPlace::Question { place, file, .. }) => out[if *file { "file" } else { "terminal" }] = json!(place),
        None => {}
    }
    if let Some(sql) = &s.sql {
        out["sql"] = json!(sql);
    }
    if let Some(name) = &s.name {
        out[if s.tool == "delete_file" { "path" } else { "name" }] = json!(name);
    }
    out
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// Follows run `id` until it ends: what it waits for (paused code time,
/// the band's Warning slots), then its end.
pub(super) async fn watch(id: CodeRunId, t: Target, cx: &mut AsyncApp) {
    loop {
        let finished = cx.update(|cx| {
            tick_waits(id, cx);
            CodeRuns::global(cx).update(cx, |r, _| r.get_mut(id).and_then(|run| run.handle.as_mut().and_then(|h| h.try_finished())))
        });
        if let Some(f) = finished {
            cx.update(|cx| finish(id, f, &t, cx));
            return;
        }
        sleep(cx, host::TICK).await;
    }
}

/// What the step running now waits for, if it waits for the user.
fn tick_waits(id: CodeRunId, cx: &mut App) {
    let waiting = crate::agents::prompts::waiting_connections(cx);
    // Where it waits: its file with a delete card, else its terminal with
    // the card or the handed-over statement, else its home terminal.
    host::join_tabs(id, cx);
    let (terminals, files, home) = CodeRuns::global(cx)
        .read(cx)
        .get(id)
        .map(|r| (r.terminals.iter().filter_map(|w| w.upgrade()).collect::<Vec<_>>(), r.files.iter().filter_map(|w| w.upgrade()).collect::<Vec<_>>(), r.home.as_ref().and_then(|h| h.upgrade())))
        .unwrap_or_default();
    let deleting = files.iter().find(|f| f.read(cx).delete_asking().is_some()).map(|f| {
        let f = f.read(cx);
        f.file_path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.title().to_string())
    });
    // A table tab's write card, or a write held there for the user's Commit
    // or Roll back: its title, and which of the two.
    let table = files.iter().find_map(|f| {
        let f = f.read(cx);
        if !f.is_table_tab() {
            return None;
        }
        let waits = if f.results_controls().read(cx).agent_asking() {
            "approval"
        } else if f.commit_waiter().is_some() {
            "user_transaction"
        } else {
            return None;
        };
        Some((waits, f.title().to_string()))
    });
    // Jnana's own question (no WHERE…) in a file tab or a terminal, with
    // the buttons it shows (QA pass 2, 66: the agent was told "Allow or
    // Don't run" while the user saw Run anyway and Cancel).
    let question = files
        .iter()
        .find_map(|f| {
            let f = f.read(cx);
            let buttons = jnana_query::confirmation_buttons(&f.confirming()?.reasons)?;
            let place = f.file_path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.title().to_string());
            Some(WaitPlace::Question { place, file: true, buttons })
        })
        .or_else(|| {
            terminals.iter().find_map(|t| {
                let t = t.read(cx);
                Some(WaitPlace::Question { buttons: t.confirm_buttons()?, place: t.title().to_string(), file: false })
            })
        });
    let asking = terminals.iter().find(|t| t.read(cx).ask().is_some()).map(|t| t.read(cx).title().to_string());
    // The terminal showing the card first; only then any of the run's
    // terminals on the waiting connection (live QA 13 Dec: the agent was
    // told Terminal 3 while the card was in Terminal 4, same connection).
    let carding = terminals
        .iter()
        .find(|t| t.read(cx).awaits_approval() || t.read(cx).confirming())
        .or_else(|| terminals.iter().find(|t| waiting.contains(&t.read(cx).connection())))
        .map(|t| t.read(cx).title().to_string());
    let home = home.map(|t| t.read(cx).title().to_string());
    // Live QA (13 Dec): a write held by the user's own transaction has no
    // card yet; the agent is told it waits for that transaction to end.
    let holding = terminals.iter().any(|t| t.read(cx).holds_write());
    let changed = CodeRuns::global(cx).update(cx, |r, cx| {
        let Some(run) = r.get_mut(id) else { return None };
        let on_card = run.connections.iter().any(|c| waiting.contains(c));
        let waits_for = run.steps.last().filter(|s| s.ended.is_none()).and_then(|s| match s.tool.as_str() {
            _ if s.held.is_some() => Some("user_deciding"),
            _ if s.asks_user.is_some() => Some("approval"),
            "ask_to_run" => Some("ask_to_run"),
            "wait_transaction" => Some("commit"),
            "delete_file" if deleting.is_some() => Some("approval"),
            "table_edit" => table.as_ref().map(|(waits, _)| *waits),
            _ if holding && question.is_none() => Some("user_transaction"),
            _ if on_card || question.is_some() => Some("approval"),
            _ => None,
        });
        let was = run.waiting();
        if let Some(s) = run.steps.last_mut().filter(|s| s.ended.is_none()) {
            s.waits_for = waits_for;
            let place = match (waits_for, s.tool.as_str()) {
                (None | Some("user_deciding"), _) => None,
                (_, "delete_file") => deleting.clone().map(WaitPlace::File),
                (_, "table_edit") => table.as_ref().map(|(_, title)| WaitPlace::File(title.clone())),
                (Some("ask_to_run"), _) => asking.clone().or_else(|| home.clone()).map(WaitPlace::Terminal),
                (Some("commit"), _) => home.clone().map(WaitPlace::Terminal),
                _ => question.clone().or_else(|| carding.clone().or_else(|| home.clone()).map(WaitPlace::Terminal)),
            };
            s.request = waits_for.map(|_| request_json(s, place.as_ref()));
        }
        let now = waits_for.is_some();
        if now != was {
            if now {
                run.waits.push((Local::now(), None));
            } else if let Some(w) = run.waits.last_mut() {
                w.1 = Some(Local::now());
            }
            if let Some(h) = &run.handle {
                h.interrupt().set_waiting_for_user(now);
            }
            cx.emit(RunsEvent::Step(id));
            cx.notify();
            return Some(now);
        }
        None
    });
    // QA pass 2: every tab the run shows in says it waits for the user, not
    // "Running code", while it does (one state on the chip, pill and strips).
    if let Some(now) = changed {
        for f in &files {
            f.update(cx, |f, cx| f.set_code_run_waiting(now, cx));
        }
    }
}
