//! Running a file on its tab and watching it: the plan of what to start
//! (`plan_segments`), the parts run in turn (`run_segments`), and one part's
//! run waited for as the tab shows it (`run_once`), including the tab's own
//! question and a connection that is still opening.
//!
//! Not here: what the run leaves as data (`file_run.rs`), the agent's answer
//! (`answer.rs`, `unsent.rs`, `confirm.rs`), or the `run_file` tool's gates
//! and step (`run_file.rs`).

use std::time::{Duration, Instant};

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_query::{CardSql, QueryTab, ResultRows, TextFormat, Tone};
use serde_json::{Value, json};

use super::RESULT_ROWS;
use super::confirm::{CONFIRM_WAIT, possible_reasons};
use super::file_run::{Asked, FileRun, Ran, Which};
use crate::agents::errors::{AgentError, window_gone};
use crate::agents::prompts::Registered;
use crate::agents::tools::{MAX_BYTES, add_rows, sleep};

/// Why an agent's run sends nothing into a file tab whose open transaction
/// isn't its own.
pub(super) const KEPT_OUT: &str = "the user has a transaction open in this file tab";

/// Why a part of a run the user allowed on a card was not sent.
pub(super) const CARD_CHANGED: &str = "the file changed while the approval card waited, so it no longer holds what was allowed";

/// Runs file statement `which` (or the whole script) and waits for it, as
/// the tab shows it. `card`: what the approval card showed, when one let the
/// run go; the tab sends nothing once the file holds something else. `confirm`: the statement waits behind the tab's own
/// confirmation; while it is open the window is blocked (the request says
/// needs_user), and the user's answer is `asked`.
#[allow(clippy::too_many_arguments)]
async fn run_once(file: &Entity<QueryTab>, which: Which, reason: &str, card: Option<&CardSql>, confirm: Option<Registered>, wait: Duration, halted: &dyn Fn(&gpui_kit::App) -> Option<&'static str>, window: gpui_kit::AnyWindowHandle, cx: &mut AsyncApp) -> Result<FileRun, AgentError> {
    // A run that starts and ends between two looks is still seen.
    let seen = std::rc::Rc::new(std::cell::Cell::new(false));
    let _seen = {
        let seen = seen.clone();
        cx.update(|cx| {
            cx.subscribe(file, move |_, e: &jnana_query::QueryTabEvent, _| {
                if matches!(e, jnana_query::QueryTabEvent::RunningChanged) {
                    seen.set(true);
                }
            })
        })
    };
    let kept = cx
        .update_window(window, |_, window, cx| {
            // The last thing before the run, with nothing awaited between.
            if let Some(why) = halted(cx) {
                return Some(why);
            }
            // The tab lost its session while the card waited: nothing is sent.
            if let Some(why) = file.update(cx, |f, cx| f.hold_send(cx)) {
                return Some(why);
            }
            // The user's own run waits for its connection here: theirs.
            if file.read(cx).users_run_waits() {
                return Some("the user's run waits for its connection in this file tab");
            }
            // Or goes, or asks them something: pressed between two parts, it
            // is theirs, and nothing of the agent's is taken for it.
            if file.read(cx).is_running() || file.read(cx).is_paging(cx) || file.read(cx).confirming().is_some() {
                return Some("the user's run is going in this file tab");
            }
            // Nor into a transaction of the user's, opened since or not.
            let (first, last) = match &which {
                Which::Script => (1, file.read(cx).statement_count()),
                Which::One(n) | Which::Answered(n, _) => (*n, *n),
                Which::Range(a, b) => (*a, *b),
            };
            if file.read(cx).agent_kept_out(first, last, cx) {
                return Some(if file.read(cx).users_ran_in_agents_txn() { crate::agents::tools::TAKEN } else { KEPT_OUT });
            }
            file.update(cx, |f, cx| {
                // History keeps the agent's reason with the run's name ("Why").
                f.set_next_run_reason(Some(reason.to_string()));
                f.hold_to_card(card.cloned());
                match which.clone() {
                    Which::Script => f.run_script(window, cx),
                    Which::One(n) => f.run_statement_number(n, window, cx),
                    Which::Range(a, b) => f.run_statements(a..=b, window, cx),
                    Which::Answered(n, reasons) => f.run_statement_confirmed(n, reasons, window, cx),
                }
                f.end_agent_press();
            });
            None
        })
        .map_err(window_gone)?;
    if let Some(why) = kept {
        return Ok(FileRun { halted: Some(why), ..FileRun::default() });
    }
    let mut begun = Instant::now();
    let mut asked = None;
    // A run clears the tab's Messages when it starts, so the count before
    // says nothing: it ended once it was seen running and stopped, or it
    // never started (a confirmation the user declined).
    let mut started = false;
    // The run is waiting for its connection (connecting, or reconnecting
    // after a lost session): it has not started, and it has not ended
    // either. Counted as running, or a connect slower than the 2 s below
    // ended this part with nothing said and the next part was sent behind
    // it. The tab's own fact, never the connection's status: another tab
    // may be the one connecting, and a tab the user stopped waiting (Esc)
    // isn't waiting however long the connect takes.
    let mut waiting: bool;
    // It waited, and whether it began once the wait ended. A held run the
    // user stopped (Esc) ends with no row, no error and no RunningChanged
    // (query-owner: `cancel_by` drops it before anything else), so "began"
    // counts only a start seen after the last look that found it waiting.
    let (mut waited, mut began) = (false, false);
    // It was seen at the server.
    let mut was_busy = false;
    let timed_out = loop {
        sleep(cx, Duration::from_millis(100)).await;
        // The user pressed Run while it waited: theirs goes, this one never.
        if cx.update(|cx| file.read(cx).agent_wait_replaced()) {
            return Ok(FileRun { halted: Some("the user ran something in this tab while it waited for its connection"), ..FileRun::default() });
        }
        waiting = cx.update(|cx| file.read(cx).is_waiting_for_connection());
        let busy = cx.update(|cx| file.read(cx).is_running());
        was_busy |= busy;
        if waiting {
            waited = true;
            seen.set(false);
        } else if busy || seen.get() {
            began = true;
        }
        let running = waiting || busy;
        started |= running || seen.get();
        // The tab's confirmation is up (its own `confirming`): wait for the
        // user's answer.
        if asked.is_none()
            && let Some(r) = confirm.clone()
            && cx.update(|cx| file.read(cx).confirming().is_some())
        {
            let connection = cx.update(|cx| file.read(cx).connection(cx));
            crate::agents::prompts::register(file.entity_id(), crate::agents::prompts::Registered { connection, ..r }, cx);
            let open = Instant::now();
            while cx.update(|cx| file.read(cx).confirming().is_some()) && open.elapsed() < CONFIRM_WAIT {
                sleep(cx, Duration::from_millis(100)).await;
            }
            crate::agents::prompts::unregister(file.entity_id(), cx);
            let still = cx.update(|cx| file.read(cx).confirming().is_some());
            let answer = cx.update(|cx| file.read(cx).confirm_answer());
            asked = Some(match (still, answer) {
                (true, _) => Asked::Unanswered,
                (false, Some(jnana_query::ConfirmAnswer::Cancelled)) => Asked::Declined,
                (false, Some(_)) => Asked::Confirmed,
                (false, None) => Asked::Declined,
            });
            if asked != Some(Asked::Confirmed) {
                break false;
            }
            started = true;
            begun = Instant::now();
            continue;
        }
        // The question opened and was answered between two looks (QA run:
        // a Cancel that quick was lost, the answer said no question). The
        // tab clears its answer when a run of its own starts, so one here
        // is this run's.
        if asked.is_none() && confirm.is_some() {
            match cx.update(|cx| file.read(cx).confirm_answer()) {
                Some(jnana_query::ConfirmAnswer::Cancelled) => {
                    asked = Some(Asked::Declined);
                    break false;
                }
                Some(jnana_query::ConfirmAnswer::RunAnyway) => {
                    asked = Some(Asked::Confirmed);
                    started = true;
                    begun = Instant::now();
                    continue;
                }
                _ => {}
            }
        }
        if !running && (started || begun.elapsed() > Duration::from_secs(2)) {
            break false;
        }
        // The user closed the tab: nothing of this part starts any more.
        if !running && cx.update(|cx| file.read(cx).left().is_some()) {
            break false;
        }
        // Or the statement's time limit passed and it was left running: the
        // agent is told now (the tab's messages say it).
        if begun.elapsed() > wait || cx.update(|cx| file.read(cx).past_limit().is_some()) {
            break true;
        }
    };
    // Not sent: the tab's receipts are an earlier part's.
    if cx.update(|cx| file.read(cx).off_card()) {
        return Ok(FileRun { halted: Some(CARD_CHANGED), ..FileRun::default() });
    }
    // Sent with the card's answer, no dialog: said as such, never "not
    // reached".
    if asked.is_none() && confirm.is_some() {
        match cx.update(|cx| file.read(cx).confirm_answer()) {
            Some(jnana_query::ConfirmAnswer::AnsweredBefore) => asked = Some(Asked::OnCard),
            _ => {}
        }
    }
    // Confirm commits held the agent's COMMIT: nothing after it is sent.
    let held = cx.update(|cx| file.read(cx).held_commit().cloned());
    // The run stopped at a SQL*Plus command; when it came first nothing was
    // sent, and the tab's receipts are an earlier run's.
    let sqlplus = cx.update(|cx| file.read(cx).sqlplus_stop().cloned());
    // The user closed the tab (or disconnected) while this part went on.
    let left = cx.update(|cx| file.read(cx).left());
    // Each result's rows, shared with its grid, to type off the UI thread.
    let to_type = std::cell::RefCell::new(Vec::new());
    let mut run = cx.update(|cx| {
        let f = file.read(cx);
        let messages: Vec<Value> = f
            .messages()
            .iter()
            .map(|m| {
                json!({
                    "tone": match m.tone { Tone::Success => "ok", Tone::Error => "error", Tone::Warning => "warning", Tone::Unknown => "unknown", _ => "info" },
                    "title": m.title,
                    "body": m.body,
                })
            })
            .collect();
        let error_text = f.messages().iter().find(|m| m.tone == Tone::Error).map(|m| m.body.clone().unwrap_or_else(|| m.title.clone()));
        let (receipts, shown_ix) = f.output_receipts(cx);
        let grid_json = |grid: &Entity<gpui_kit::component::table::TableState<jnana_query::ResultsGrid>>| {
            let g = grid.read(cx).delegate();
            let rows = g.export_rows();
            let n = rows.len().min(RESULT_ROWS);
            // The same rows typed, for code (`answer.rs` puts them on the
            // statement): their place in `to_type` until they are.
            let typed = to_type.borrow().len();
            to_type.borrow_mut().push((rows.clone(), g.truncated()));
            let shown = rows.only(&(0..n).collect::<Vec<_>>()).for_an_agent();
            let empty = (g.row_count() == 0).then(|| g.empty_text().title);
            let mut out = json!({ "rows": g.row_count(), "empty": empty, "tsv": shown.render(TextFormat::Tsv, &Default::default()), "truncated": g.row_count() > RESULT_ROWS || g.truncated() });
            if out["truncated"] == json!(true) {
                out["more"] = json!(format!("Only {n} rows are here: export {{ file, statement, reason }} writes every row, or page with LIMIT/OFFSET."));
            }
            if shown.unshown() > 0 {
                out["values_not_shown"] = json!(jnana_query::not_shown_note(shown.unshown()));
            }
            out["typed"] = json!(typed);
            out
        };
        let result = f.shown_results().map(|grid| grid_json(&grid));
        let ran: Vec<Ran> = receipts
            .iter()
            .map(|r| Ran {
                statement: r.statement,
                sql: r.sql.clone(),
                elapsed_ms: r.elapsed.as_millis() as u64,
                body: r.body,
                rows: r.rows,
                affected: r.affected,
                error_text: r.error_text.clone(),
                cancelled_here: r.cancelled_here,
                position: r.error.as_ref().and_then(|e| e.position),
                // Every result set it returned (a CALL), not the first alone.
                result: r.grid.as_ref().map(|first| {
                    let mut v = grid_json(first);
                    if !r.more.is_empty() {
                        v["more_results"] = json!(r.more.iter().map(&grid_json).collect::<Vec<_>>());
                    }
                    v
                }),
                printed: printed_json(&r.output, &r.notices),
            })
            .collect();
        // A declined statement wasn't sent: the receipts on the tab are the
        // run before it (already counted), so only its Messages (what
        // wasn't run) are kept.
        let declined = matches!(asked, Some(Asked::Declined | Asked::Unanswered));
        // Still waiting for its connection when wait_ms ended: nothing of
        // this part started, so whatever the tab shows (an earlier run's
        // receipts, "Reconnecting…") is not this part's.
        // Held for its connection, then gone without starting or failing:
        // the user stopped it (Esc). Nothing of it was sent, and nothing
        // after it may be (it would run behind the user's stop).
        let stopped_waiting = waited && !waiting && !began && !timed_out && error_text.is_none();
        // Closed before this part began (it still waited for its
        // connection): nothing of it was sent, and the tab shows an earlier
        // run's receipts.
        let left_waiting = left.is_some() && !was_busy && !began;
        let none = declined || (timed_out && waiting) || stopped_waiting || left_waiting;
        let unsent_command = sqlplus.as_ref().is_some_and(|s| s.first);
        FileRun {
            timed_out,
            waiting_for_connection: timed_out && waiting,
            stopped_waiting,
            halted: None,
            ran: if none || unsent_command { Vec::new() } else { ran },
            shown_ix,
            result: if none || unsent_command { None } else { result },
            error_text: if none { None } else { error_text },
            messages: if (timed_out && waiting) || stopped_waiting || left_waiting { Vec::new() } else { messages },
            asked,
            held,
            sqlplus,
            left,
            stopped: !(none || unsent_command) && f.run_was_stopped(),
            dialog: None,
            unsent: None,
            part_end: None,
            connecting: None,
        }
    });
    type_rows(&mut run, to_type.into_inner(), cx).await;
    Ok(run)
}

/// Types each result's rows away from the UI thread and puts them where
/// `run`'s results marked their place.
async fn type_rows(run: &mut FileRun, rows: Vec<(ResultRows, bool)>, cx: &mut AsyncApp) {
    if rows.is_empty() {
        return;
    }
    let made = cx
        .background_spawn(async move {
            rows.into_iter()
                .map(|(rows, cut)| {
                    let mut typed = json!({});
                    add_rows(&mut typed, rows.columns(), rows.rows(), rows.len(), cut, MAX_BYTES);
                    typed
                })
                .collect::<Vec<Value>>()
        })
        .await;
    for result in run.ran.iter_mut().filter_map(|r| r.result.as_mut()).chain(run.result.as_mut()) {
        put_typed(result, &made);
        for more in result.get_mut("more_results").and_then(Value::as_array_mut).into_iter().flatten() {
            put_typed(more, &made);
        }
    }
}

/// The typed rows at the place `result` marked for them.
fn put_typed(result: &mut Value, made: &[Value]) {
    if let Some(mark) = result.get_mut("typed")
        && let Some(typed) = mark.as_u64().and_then(|i| made.get(i as usize))
    {
        *mark = typed.clone();
    }
}

/// What run_file starts, given `statement` (one, 1-based) or the whole
/// file: each statement the gate could ask about alone, sent as already
/// answered (no question for an agent's statement), and the statements
/// between them in one go; a file with none runs as a script.
pub(super) fn plan_segments(statement: Option<usize>, statements: &[String], engine: jnana_db::Engine) -> Vec<Which> {
    let reasons = |n: usize| statements.get(n.wrapping_sub(1)).map(|s| possible_reasons(s, engine)).unwrap_or_default();
    let at = |n: usize| {
        let r = reasons(n);
        if r.is_empty() { Which::One(n) } else { Which::Answered(n, r) }
    };
    if let Some(n) = statement {
        return vec![at(n)];
    }
    let asks: Vec<usize> = (1..=statements.len()).filter(|n| !reasons(*n).is_empty()).collect();
    if asks.is_empty() {
        return vec![Which::Script];
    }
    // The statements between them in one go: none of them can ask.
    let mut out = Vec::new();
    let mut from = 1;
    for k in asks {
        if k > from {
            out.push(Which::Range(from, k - 1));
        }
        out.push(at(k));
        from = k + 1;
    }
    if from <= statements.len() {
        out.push(Which::Range(from, statements.len()));
    }
    out
}

/// Runs `segments` in turn on the file tab, stopping at a timeout, an
/// error, or a question the user didn't answer with Run anyway. A
/// statement sent as answered opens no question; should the tab ask
/// anyway, it waits with the window blocked for agents (prompts) until the
/// user answers, and that answer is said.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_segments(
    file: &Entity<QueryTab>,
    segments: Vec<Which>,
    statements: &[String],
    request: Option<String>,
    name: &str,
    reason: &str,
    card: Option<&CardSql>,
    wait: Duration,
    halted: &dyn Fn(&gpui_kit::App) -> Option<&'static str>,
    window: gpui_kit::AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Result<FileRun, AgentError> {
    let mut all = FileRun::default();
    let first_of = |w: &Which| match w {
        Which::Script => 1,
        Which::One(n) | Which::Answered(n, _) | Which::Range(n, _) => *n,
    };
    let mut segments = segments.into_iter();
    while let Some(which) = segments.next() {
        let at = match &which {
            Which::One(n) | Which::Answered(n, _) => Some(*n),
            _ => None,
        };
        let confirm = at.map(|n| Registered {
            request: request.clone(),
            tab: name.to_string(),
            statement: statements.get(n - 1).cloned().unwrap_or_default(),
            file: true,
            connection: None,
        });
        let start = first_of(&which);
        let end = match &which {
            Which::Script => statements.len(),
            Which::One(n) | Which::Answered(n, _) => *n,
            Which::Range(_, b) => *b,
        };
        let one = run_once(file, which, reason, card, confirm, wait, halted, window, cx).await?;
        if one.halted.is_some() {
            // A stop came before this part: it and all after it stay here.
            all.halted = one.halted;
            all.unsent = Some(start);
            break;
        }
        if one.waiting_for_connection {
            // Nothing of this part started: it waits for the connection, and
            // nothing after it is sent behind it (stopped below, like any
            // wait that ended).
            all.connecting = Some((start, end));
        } else if one.timed_out && one.left.is_none() {
            // This part goes on after wait_ms: what follows the slow
            // statement in it still runs (QA run 24).
            all.part_end = Some(end);
        }
        if let (Some(n), Some(a @ (Asked::Confirmed | Asked::Declined | Asked::Unanswered))) = (at, one.asked) {
            all.dialog = Some((n, a));
        }
        // Stopped while it waited for its connection: none of this part was
        // sent, so the list starts at its first, like a failure's.
        // A tab the user closed sends nothing more, and what it hadn't is
        // listed from this part's first.
        let failed = (one.error_text.is_some() && !one.timed_out && one.held.is_none()) || one.stopped_waiting || one.left.is_some();
        let stop = one.left.is_some()
            || one.timed_out
            || one.stopped_waiting
            || one.error_text.is_some()
            || one.held.is_some()
            || one.asked.is_some_and(|a| !matches!(a, Asked::Confirmed | Asked::OnCard));
        all.add(one);
        if stop {
            // A failure or a refusal stops the run inside this part too: the
            // statements after it here were never sent either, so the list
            // starts at this part's first (those that ran are left out of it
            // by the answer). Before phase 23 it started at the next part,
            // and a refusal partway through a Run file listed nothing.
            all.unsent = if failed { Some(start) } else { segments.next().map(|w| first_of(&w)) };
            break;
        }
    }
    Ok(all)
}

/// A receipt's DBMS_OUTPUT lines and notices, `None` when it has neither.
fn printed_json(output: &[String], notices: &[jnana_db::Notice]) -> Option<Value> {
    if output.is_empty() && notices.is_empty() {
        return None;
    }
    let notices: Vec<Value> = notices
        .iter()
        .map(|n| json!({ "severity": n.severity, "message": n.message, "detail": n.detail, "hint": n.hint }))
        .collect();
    Some(json!({ "output": output, "notices": notices }))
}
