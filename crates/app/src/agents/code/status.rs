//! What a code run says of itself to the rest of the app: the status
//! line's run (`run_on`), a run's head in Agent activity (`RunHeadFacts`,
//! its meta, outcome, tone and state words), the tallies those words are
//! made of, and the lookups from an Agent page step to its run.
//!
//! Not here: stopping or ending a run (`ending.rs`), counting how its steps
//! ended (`step_ends.rs`), the run's state itself (`run.rs`).

use chrono::{DateTime, Local};
use gpui_kit::App;
use jnana_db::CodeRunId;
use jnana_db::agents::code_runs::StoppedBy;
use serde_json::Value;
#[cfg(any(test, feature = "test-support"))]
use serde_json::json;
use uuid::Uuid;

use super::run::{self, CodeRuns, Run, StepEnd};
use super::step_ends::{cancels_words, failures, user_ended};
#[cfg(any(test, feature = "test-support"))]
use super::run::Ended;

/// The code run the status shows on `connection` (live, else the last one
/// there), with its band for the step rail.
pub fn run_on(connection: Uuid, cx: &App) -> Option<(crate::agent_status::RunFacts, jnana_ui::RunBand)> {
    let runs = CodeRuns::try_global(cx)?;
    let r = runs.read(cx);
    let run = r.latest_on(connection)?;
    let facts = crate::agent_status::RunFacts {
        id: run.id.to_string(),
        reason: run.reason.clone(),
        steps: run.steps.len(),
        waiting: run.current().and_then(|s| s.waits_for),
        live: run.is_live(),
        ended: run.ended.as_ref().map(|e| {
            use crate::agent_status::RunEndBy;
            let by = match e.stopped_by {
                // QA run 24: its statements still run: never "completed".
                _ if !run.still_running.is_empty() => RunEndBy::CodeFinished { words: run.still_running_words().unwrap_or_default() },
                None if e.answer.get("status").and_then(Value::as_str) == Some("error") => {
                    match user_ended(run, e.answer.pointer("/error/code").and_then(Value::as_str).unwrap_or_default()) {
                        Some(tail) => RunEndBy::User(tail),
                        None => RunEndBy::Error,
                    }
                }
                // AGL9: a run that returned with failed steps says so.
                None => match failures(run) {
                    Some(f) if f.all() => RunEndBy::Failed { words: f.count_words() },
                    Some(f) => RunEndBy::CompletedWithErrors { words: f.count_words() },
                    None => match cancels_words(run) {
                        Some((_, words)) => RunEndBy::CompletedWithCancels { words },
                        None => RunEndBy::Completed,
                    },
                },
                Some(StoppedBy::User) => RunEndBy::You,
                Some(StoppedBy::AgentStopped) => RunEndBy::Agent(run.agent.clone()),
                Some(StoppedBy::AgentLeft) => RunEndBy::AgentLeft(run.agent.clone()),
                Some(StoppedBy::AgentLegacy) => RunEndBy::Stopped,
                Some(StoppedBy::Limit) => RunEndBy::Limit,
                Some(StoppedBy::Jnana) => RunEndBy::Jnana,
                Some(StoppedBy::Released) => RunEndBy::Released,
                Some(StoppedBy::Unknown) => RunEndBy::Stopped,
            };
            // One count everywhere (QA pass 3): "N steps" is every step
            // (a declined one too); a stopped run says "N steps ran".
            let steps = if matches!(by, RunEndBy::Completed | RunEndBy::Error | RunEndBy::User(_)) { run.steps.len() } else { run.counts().ran() as usize };
            let mut line = crate::agent_status::run_end_line(&run.id.to_string(), &by, e.at, steps);
            // N9: a completed run says what didn't end done.
            if matches!(by, RunEndBy::Completed)
                && let Some(words) = run_tally_words(run)
            {
                line.push_str(&format!(" ({words})"));
            }
            // QA pass 5 (A09): after a late answer, when its step ran.
            line.push_str(&last_ran_words(run).unwrap_or_default());
            (e.at, line)
        }),
        ended_warns: run.ended.as_ref().is_some_and(|e| e.stopped_by.is_none()) && run_had_trouble(run),
        // The run head's own tone, so the chip and the head never disagree.
        ended_chip: run.ended.as_ref().and_then(|_| match head_facts(run).tone {
            jnana_ui::Tone::Danger | jnana_ui::Tone::Warning => Some(jnana_ui::AgentTone::Trouble),
            jnana_ui::Tone::Muted => Some(jnana_ui::AgentTone::Idle),
            _ => None,
        }),
    };
    Some((facts, run.band()))
}

/// A run's head in Agent activity (17c): its id, reason, tone, whether it
/// ended, its meta line, its outcome and what the agent was told.
pub struct RunHeadFacts {
    pub id: CodeRunId,
    pub reason: String,
    pub tone: jnana_ui::Tone,
    pub ended: bool,
    pub meta: String,
    pub outcome: Option<String>,
    pub agent: String,
    pub told: Option<Value>,
    /// Phase 20's quiet head: when it began, how many steps ("2 steps"),
    /// its state word, and what else to say ("2 not run", "you stopped it").
    pub started: DateTime<Local>,
    pub steps: String,
    pub state: crate::agent_log::State,
    pub also: Option<String>,
}

/// A run head's meta and outcome, on the one count (QA pass 3): "Code run
/// c19 · 7 steps · 17 s" (every step); a stopped run "Code run c19 · 2
/// steps ran · 17 s", its outcome "Stopped by you · 2 done, the rest not
/// run" (the approved copy).
pub(crate) fn run_head_words(run: &Run) -> (String, Option<String>) {
    let c = run.counts();
    let stopped = run.ended.as_ref().is_some_and(|e| e.stopped_by.is_some());
    let n = if stopped { c.ran() as usize } else { run.steps.len() };
    let steps = match (stopped, n) {
        (false, 1) => "1 step".to_string(),
        (false, n) => format!("{n} steps"),
        (true, 1) => "1 step ran".to_string(),
        (true, n) => format!("{n} steps ran"),
    };
    let meta = format!("Code run {} · {steps} · {}", run.id, run::short_duration(run.elapsed()));
    let outcome = run.ended.as_ref().map(|e| match stopped {
        true => format!("{} · {} done, the rest not run", e.outcome, c.done),
        // N9 (Phase 18 QA): never a plain "Completed · 1 done" when steps
        // failed: every count that isn't zero, as the agent was told.
        // AGL9: the outcome already says how many failed.
        false if failures(run).is_some() => {
            let f = failures(run).expect("checked");
            format!("{}{}", f.outcome_words(), last_ran_words(run).unwrap_or_default())
        }
        false => match run_tally_words(run) {
            Some(words) => format!("{} · {words}{}", e.outcome, last_ran_words(run).unwrap_or_default()),
            None => e.outcome.clone(),
        },
    });
    (meta, outcome)
}

/// "1 done, 2 failed": the run's counts that aren't zero, when some step
/// did not end done or one was answered after the run ended (a late
/// Allow: "1 waiting" becomes "1 done", QA pass 4, A09); `None` otherwise.
pub(super) fn run_tally_words(run: &Run) -> Option<String> {
    let c = run.counts();
    match run.answered_late && c.done > 0 {
        true => Some(count_words(&c)),
        false => tally_words(&c),
    }
}

/// ", last ran 17:12": when a step was answered after the run ended, the
/// time it ran, so the run's (true) end time doesn't read as wrong next to
/// a later step (QA pass 5, A09). `None` in every other case.
pub(crate) fn last_ran_words(run: &Run) -> Option<String> {
    last_ran(run).map(|last| format!(", last ran {}", crate::agent_status::clock(last)))
}

/// When the run's last step ran, if a step was answered after the run
/// ended and so ran later than its end; `None` otherwise.
pub(super) fn last_ran(run: &Run) -> Option<DateTime<Local>> {
    let ended = run.ended.as_ref()?.at;
    let last = run.steps.iter().filter_map(|s| s.ended).max()?;
    (run.answered_late && last > ended).then_some(last)
}

/// "1 done, 2 failed": the counts that aren't zero, when some step did not
/// end done; `None` when every step did.
fn tally_words(c: &run::Tally) -> Option<String> {
    if c.refused + c.declined + c.failed + c.waiting + c.not_run == 0 {
        return None;
    }
    Some(count_words(c))
}

fn count_words(c: &run::Tally) -> String {
    let parts: Vec<String> = [(c.done, "done"), (c.failed, "failed"), (c.refused, "refused"), (c.declined, "declined"), (c.waiting, "waiting"), (c.not_run, "not run")]
        .into_iter()
        .filter(|(n, word)| *n > 0 || *word == "done")
        .map(|(n, word)| format!("{n} {word}"))
        .collect();
    parts.join(", ")
}

/// A finished run with a step that didn't end done (failed, refused,
/// declined, stopped or still waiting) is never Success: "Completed · 0
/// done, 1 not run" is no success (Phase 18 QA, bug 5).
pub(super) fn run_had_trouble(run: &Run) -> bool {
    let c = run.counts();
    c.failed + c.refused + c.declined + c.waiting + c.not_run > 0
}

/// The run's own number of the Agent page's step `page_step` on
/// `connection` ("step 1" of its run), when a run made it.
pub fn run_step_number(connection: Uuid, page_step: u32, cx: &App) -> Option<u32> {
    let runs = CodeRuns::try_global(cx)?;
    let r = runs.read(cx);
    r.runs.iter().filter(|run| run.connections.contains(&connection)).find_map(|run| run.steps.iter().find(|s| s.is_page_step(connection, page_step)).map(|s| s.n))
}

/// The run that made the Agent page's step `page_step` on `connection`,
/// with its head's facts.
pub fn run_of_step(connection: Uuid, page_step: u32, cx: &App) -> Option<RunHeadFacts> {
    let runs = CodeRuns::try_global(cx)?;
    let r = runs.read(cx);
    let run = r.runs.iter().find(|run| run.connections.contains(&connection) && run.steps.iter().any(|s| s.is_page_step(connection, page_step)))?;
    Some(head_facts(run))
}

/// Step `n` of run `label` ("c132") is the Agent page's step `page`, known
/// when its entry begins (QA P20-8: a running step sat outside its run
/// until it ended). Kept if already set (its end sets it again).
pub fn link_page_step(label: &str, n: u32, connection: Uuid, page: u32, cx: &mut App) {
    let Some(runs) = CodeRuns::try_global(cx) else { return };
    runs.update(cx, |r, cx| {
        let Some(run) = r.runs.iter_mut().find(|run| run.id.to_string() == label) else { return };
        let Some(step) = run.steps.iter_mut().find(|s| s.n == n).filter(|s| s.page_step.is_none()) else { return };
        step.page_step = Some(page);
        step.page_conn = Some(connection);
        let id = run.id;
        cx.emit(run::RunsEvent::Step(id));
        cx.notify();
    });
}

/// Run `label` ("c112") with its head's facts: the run whose step waits on
/// a card (its step has no page step until answered, QA P20-4).
pub fn run_by_label(label: &str, cx: &App) -> Option<RunHeadFacts> {
    let runs = CodeRuns::try_global(cx)?;
    let r = runs.read(cx);
    r.runs.iter().find(|run| run.id.to_string() == label).map(head_facts)
}

/// The head of a run of an earlier start, from its record on file, for the
/// `steps` rows of it the panel kept. `None` when the record is gone.
pub fn past_head(label: &str, steps: usize, cx: &App) -> Option<RunHeadFacts> {
    use crate::agent_log::State;
    use jnana_db::agents::code_runs::RunOutcome;
    let id = jnana_db::CodeRunId::parse(label)?;
    let entry = cx.try_global::<super::Store>()?.0.as_ref()?.runs().into_iter().find(|e| e.run == id)?;
    let (state, word) = match &entry.outcome {
        Some(RunOutcome::Completed) => (State::Completed, "Completed".to_string()),
        Some(RunOutcome::Error { .. }) => (State::Failed, "Error".to_string()),
        Some(RunOutcome::Stopped { by: StoppedBy::Jnana, .. }) => (State::Stopped, "Stopped: Jnana quit".to_string()),
        Some(RunOutcome::Stopped { by: StoppedBy::User | StoppedBy::Released, .. }) => (State::Stopped, "Stopped by you".to_string()),
        Some(RunOutcome::Stopped { .. }) => (State::Stopped, "Stopped".to_string()),
        None => (State::Ended, "Ended".to_string()),
    };
    let steps = if steps == 1 { "1 step".to_string() } else { format!("{steps} steps") };
    Some(RunHeadFacts {
        id,
        reason: entry.reason,
        tone: jnana_ui::Tone::Muted,
        ended: true,
        meta: format!("Code run {label} · {steps}"),
        outcome: Some(word),
        agent: entry.agent_name.unwrap_or(entry.client),
        told: None,
        started: entry.start.with_timezone(&Local),
        steps,
        state,
        also: None,
    })
}

/// For the headless tests (phase 20 run heads): run `id` of `agent` on
/// `connection`, its steps the Agent page's steps `page_steps` in order,
/// live (`ended`: `None`), or ended: "completed", "deny" (its last step
/// declined) or "stopped" (by you).
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn add_run_for_test(id: u64, connection: Uuid, agent: &str, reason: &str, page_steps: &[u32], ended: Option<&str>, cx: &mut App) {
    let mut run = run::test_run(id);
    run.agent = agent.into();
    run.reason = reason.into();
    run.connections = vec![connection];
    run.steps = page_steps
        .iter()
        .enumerate()
        .map(|(i, page)| {
            let mut s = run::test_step(i as u32 + 1, "run", Some(StepEnd::Done));
            s.page_step = Some(*page);
            s.page_conn = Some(connection);
            s
        })
        .collect();
    let at = run.started;
    run.ended = match ended {
        None => None,
        Some("deny") => {
            if let Some(last) = run.steps.last_mut() {
                last.end = Some(StepEnd::Declined);
            }
            Some(Ended { at, answer: json!({ "status": "error", "error": { "code": "declined" } }), stopped_by: None, outcome: "Ended".into() })
        }
        Some("stopped") => Some(Ended { at, answer: json!({ "status": "stopped" }), stopped_by: Some(StoppedBy::User), outcome: "Stopped by you".into() }),
        Some(_) => Some(Ended { at, answer: json!({ "status": "completed" }), stopped_by: None, outcome: "Completed".into() }),
    };
    CodeRuns::global(cx).update(cx, |r, cx| {
        r.runs.push(run);
        cx.notify();
    });
}

/// For the headless tests (QA P20-8): live run `id` begins step `n` (a
/// `run`), still running: no end and, as in the app until its entry is
/// claimed, no page step.
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn begin_step_for_test(id: u64, n: u32, cx: &mut App) {
    CodeRuns::global(cx).update(cx, |r, cx| {
        if let Some(run) = r.runs.iter_mut().find(|run| run.id.0 == id) {
            run.steps.push(run::test_step(n, "run", None));
        }
        cx.notify();
    });
}

pub(super) fn head_facts(run: &Run) -> RunHeadFacts {
    use jnana_ui::Tone;
    let tone = match &run.ended {
        None if run.waiting() => Tone::Warning,
        None => Tone::Agent,
        // Its statements still run: live, not an outcome yet.
        Some(_) if !run.still_running.is_empty() => Tone::Agent,
        Some(e) => match (e.stopped_by, e.answer.get("status").and_then(Value::as_str)) {
            (Some(StoppedBy::Limit), _) => Tone::Warning,
            (Some(_), _) => Tone::Muted,
            // The user's own Cancel or Esc ended it: theirs, not a failure.
            (None, Some("error")) if user_ended(run, e.answer.pointer("/error/code").and_then(Value::as_str).unwrap_or_default()).is_some() => Tone::Muted,
            (None, Some("error")) => Tone::Danger,
            // AGL9: a step failed: Danger, never "Completed".
            _ if failures(run).is_some() => Tone::Danger,
            _ if run_had_trouble(run) => Tone::Warning,
            // The user's own cancel: theirs, muted, never a failure.
            _ if cancels_words(run).is_some() => Tone::Muted,
            _ => Tone::Success,
        },
    };
    let (meta, outcome) = run_head_words(run);
    let (state, also) = run_head_state(run);
    let steps = match run.steps.len() {
        1 => "1 step".to_string(),
        n => format!("{n} steps"),
    };
    RunHeadFacts {
        id: run.id,
        reason: run.reason.clone(),
        tone,
        ended: !run.is_live(),
        meta,
        outcome,
        agent: run.agent.clone(),
        told: run.ended.as_ref().map(|e| e.answer.clone()),
        started: run.started,
        steps,
        state,
        also,
    }
}

/// Phase 20: a run head's state word and what follows it, in the
/// terminal strip's words: running (its time so far), waiting for you,
/// completed (with what didn't end done: "2 not run"), failed, or stopped
/// (by whom: "you stopped it").
pub(super) fn run_head_state(run: &Run) -> (crate::agent_log::State, Option<String>) {
    use crate::agent_log::State;
    let Some(e) = &run.ended else {
        return if run.waiting() { (State::Waiting, None) } else { (State::Running(jnana_terminal::prompt::clock(run.elapsed())), None) };
    };
    // QA run 24: the code returned, but statements it started still run:
    // never "Completed" while there is something to watch.
    if let Some(w) = run.still_running_words() {
        return (State::Running(jnana_terminal::prompt::clock(run.elapsed())), Some(format!("code finished · {w}")));
    }
    let tally = run_tally_words(run).map(|w| {
        // "0 done, 2 not run" says only what didn't end done.
        w.split(", ").filter(|p| !p.ends_with(" done")).collect::<Vec<_>>().join(", ")
    });
    let tally = tally.filter(|t| !t.is_empty());
    match e.stopped_by {
        Some(StoppedBy::User) => (State::Stopped, Some("you stopped it".into())),
        Some(StoppedBy::AgentLeft) => (State::Stopped, Some(format!("{} left", run.agent))),
        Some(StoppedBy::AgentStopped) => (State::Stopped, Some(format!("{} stopped it", run.agent))),
        Some(StoppedBy::AgentLegacy | StoppedBy::Unknown) => (State::Stopped, None),
        Some(StoppedBy::Released) => (State::Stopped, Some("you released the connection".into())),
        Some(StoppedBy::Jnana) => (State::Stopped, Some("Jnana quit".into())),
        Some(StoppedBy::Limit) => (State::Stopped, Some("a limit stopped it".into())),
        // QA P20-3: a run that ended on the user's answer to a step wasn't
        // stopped: it ended there ("Ended · you chose Deny on step 1").
        None if e.answer.get("status").and_then(Value::as_str) == Some("error") => match user_ended(run, e.answer.pointer("/error/code").and_then(Value::as_str).unwrap_or_default()) {
            Some(_) => {
                let last = run.steps.last();
                let words = match last.and_then(|s| s.end.map(|end| (s.n, end))) {
                    Some((n, StepEnd::Declined)) => format!("you chose Deny on step {n}"),
                    Some((n, _)) => format!("you cancelled step {n}"),
                    None => "on your answer".to_string(),
                };
                (State::Ended, Some(words))
            }
            None => (State::Failed, tally),
        },
        // AGL9: Activity's run group says what the panel says: "1 of 2
        // steps failed", failed when every step did; never "Completed".
        None => match failures(run) {
            Some(f) if f.all() => (State::Failed, Some(f.count_words())),
            Some(f) => (State::CompletedWithErrors, Some(f.count_words())),
            // "Completed · you stopped 1 step": the user's cancel.
            None => match cancels_words(run) {
                Some((_, words)) => (State::Completed, Some(tally.map_or(words.clone(), |t| format!("{words}, {t}")))),
                None => (State::Completed, tally),
            },
        },
    }
}
