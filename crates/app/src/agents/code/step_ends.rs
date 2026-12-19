//! How a run's steps ended, as words and counts: the steps that failed,
//! were refused or didn't run (`failures`, `Failures`), the user's own
//! cancels (`cancels_words`), a run the user's answer ended (`user_ended`),
//! and a step answered later by the user (`step_answered`,
//! `request_answered`), which recounts the run.
//!
//! Not here: the run's answer and its end (`ending.rs`), or the head's
//! status words built from these counts (`status.rs`).

use chrono::Local;
use gpui_kit::App;
use jnana_db::CodeRunId;
use serde_json::Value;
use uuid::Uuid;

use super::host;
use super::run::{CodeRuns, Run, RunsEvent, Step, StepEnd};
use crate::agents::errors::AgentError;

/// The steps of `run` that failed or were refused: how many, and one line
/// saying so ("1 of 3 steps failed: ERROR:  column \"status\" does not
/// exist"). `None` when none did.
pub(crate) fn failures(run: &Run) -> Option<Failures> {
    // QA Run 12 (c218): a step that didn't run (kept back on a lost or
    // connecting session, never answered) is not done either: never
    // "completed". One the user cancelled is theirs: [`cancels_words`].
    let bad: Vec<&Step> = run.steps.iter().filter(|s| matches!(s.end, Some(StepEnd::Failed | StepEnd::Refused | StepEnd::Cancelled)) && !s.user_cancelled()).collect();
    let first = bad.first()?;
    let total = run.steps.len();
    let not_run = bad.iter().filter(|s| s.end == Some(StepEnd::Cancelled)).count();
    let verb = if not_run == bad.len() {
        "didn't run"
    } else if not_run > 0 {
        "failed or didn't run"
    } else if bad.iter().all(|s| s.end == Some(StepEnd::Refused)) {
        "were refused"
    } else {
        "failed"
    };
    let verb = if bad.len() == 1 { verb.replace("were", "was") } else { verb.to_string() };
    let steps = if total == 1 { "step".to_string() } else { "steps".to_string() };
    let why = first.error.as_ref().and_then(|e| e.get("message").and_then(Value::as_str)).map(|m| format!(": {}", m.trim())).unwrap_or_default();
    let more = if bad.len() > 1 { format!(" (step {} first; see steps.not_done)", first.n) } else { format!(" (step {})", first.n) };
    Some(Failures { failed: bad.len(), not_run, total, message: format!("{} of {total} {steps} {verb}{more}{why}", bad.len()) })
}

/// The steps of `run` the user cancelled (Esc, Cancel): how many, and
/// "you stopped 1 step". `None` when they cancelled none.
pub(crate) fn cancels_words(run: &Run) -> Option<(usize, String)> {
    let n = run.steps.iter().filter(|s| s.user_cancelled()).count();
    (n > 0).then(|| (n, format!("you stopped {n} {}", if n == 1 { "step" } else { "steps" })))
}

/// "The user cancelled step 2 (Esc or Cancel); nothing of it ran unless
/// its block says so. Your code went on to its end."
pub(super) fn cancels_message(run: &Run) -> String {
    let n: Vec<String> = run.steps.iter().filter(|s| s.user_cancelled()).map(|s| s.n.to_string()).collect();
    let which = match n.as_slice() {
        [one] => format!("step {one}"),
        [rest @ .., last] => format!("steps {} and {last}", rest.join(", ")),
        [] => "no step".into(),
    };
    format!("The user cancelled {which} (Esc or Cancel); nothing of it ran unless its block says so. Your code went on to its end; see steps.not_done.")
}

/// A run's steps that failed, were refused or didn't run, of all its steps.
pub(crate) struct Failures {
    /// Every step not done this way, `not_run` included.
    pub failed: usize,
    /// Of those, the ones that didn't run.
    pub not_run: usize,
    pub total: usize,
    /// "1 of 3 steps failed (step 2): ERROR: …", for the agent.
    pub message: String,
}

impl Failures {
    /// Every step failed: the run failed.
    pub fn all(&self) -> bool {
        self.failed >= self.total
    }

    /// "1 of 2 steps failed" (board AG, AGL9); "1 of 1 step not run",
    /// "2 of 3 steps failed or not run".
    pub fn count_words(&self) -> String {
        let steps = if self.total == 1 { "step" } else { "steps" };
        let how = match self.not_run {
            0 => "failed",
            n if n == self.failed => "not run",
            _ => "failed or not run",
        };
        format!("{} of {} {steps} {how}", self.failed, self.total)
    }

    /// The run's outcome in the board's words: "Completed with errors · 1
    /// of 2 steps failed", "Failed · 2 of 2 steps failed".
    pub fn outcome_words(&self) -> String {
        let lead = if self.all() { "Failed" } else { "Completed with errors" };
        format!("{lead} · {}", self.count_words())
    }
}

/// A run that ended `error` because its last step threw what the user
/// chose (Cancel, Esc, Don't run) or what didn't run: that, in words ("you
/// declined step 1"), for its header and head. `None` for the code's own
/// errors (`code_error`, a syntax error, …) and a step that failed.
pub(crate) fn user_ended(run: &Run, code: &str) -> Option<String> {
    const CODE_ERRORS: [&str; 5] = ["code_error", "syntax_error", "bad_code", "bad_result", "never_settles"];
    if CODE_ERRORS.contains(&code) {
        return None;
    }
    let s = run.steps.last()?;
    match s.end? {
        StepEnd::Declined => Some(format!("you declined step {}", s.n)),
        StepEnd::Cancelled => Some(format!("step {} did not run", s.n)),
        _ => None,
    }
}

/// The user answered what a run's step left waiting (the Agent page's step
/// `page` on `connection`): the step ends as answered and the run's counts
/// follow, live or ended (QA pass 2: c11 to c13 still said "1 waiting"
/// after Don't run). What the agent was told stays as it was told.
pub(crate) fn step_answered(connection: Uuid, page: u32, end: StepEnd, cx: &mut App) {
    let Some(runs) = CodeRuns::try_global(cx) else { return };
    runs.update(cx, |r, cx| {
        let ids = mark_answered(r, connection, page, end);
        for id in &ids {
            cx.emit(RunsEvent::Step(*id));
        }
        if !ids.is_empty() {
            cx.notify();
        }
    });
}

/// Request `request` got its answer (the user chose on its card or
/// question): a run step that paused on it and ended `waiting` ends as
/// the answer says, and its run recounts (QA pass 3: c-runs kept "1
/// waiting" after Don't run, Allow, Cancel or Esc).
pub(crate) fn request_answered(request: &str, answer: &Result<Value, AgentError>, cx: &mut App) {
    let Some(runs) = CodeRuns::try_global(cx) else { return };
    let (end, error, page) = host::request_end(answer);
    runs.update(cx, |r, cx| {
        let ids = mark_request_answered(r, request, end, error, page);
        for id in &ids {
            cx.emit(RunsEvent::Step(*id));
        }
        if !ids.is_empty() {
            cx.notify();
        }
    });
}

/// A step answered after its run ended ends now: the time it ran (a late
/// Allow) or was declined, for "last ran 17:12" (QA pass 5, A09).
fn stamp_late(s: &mut Step, late: bool) {
    if late {
        s.ended = Some(Local::now());
    }
}

pub(super) fn mark_request_answered(r: &mut CodeRuns, request: &str, end: StepEnd, error: Option<Value>, page: Option<u32>) -> Vec<CodeRunId> {
    if end == StepEnd::Waiting {
        return Vec::new();
    }
    let mut ids = Vec::new();
    for run in r.runs.iter_mut() {
        let paused_on = |s: &Step| s.end == Some(StepEnd::Waiting) && s.error.as_ref().and_then(|e| e.get("request")).and_then(Value::as_str) == Some(request);
        let late = run.ended.is_some();
        if let Some(s) = run.steps.iter_mut().find(|s| paused_on(s)) {
            s.end = Some(end);
            stamp_late(s, late);
            s.error = error.clone();
            if s.page_step.is_none() {
                s.page_step = page;
            }
            run.answered_late |= run.ended.is_some();
            ids.push(run.id);
        }
    }
    ids
}

pub(super) fn mark_answered(r: &mut CodeRuns, connection: Uuid, page: u32, end: StepEnd) -> Vec<CodeRunId> {
    let mut ids = Vec::new();
    for run in r.runs.iter_mut().filter(|run| run.connections.contains(&connection)) {
        let late = run.ended.is_some();
        if let Some(s) = run.steps.iter_mut().find(|s| s.is_page_step(connection, page) && s.end == Some(StepEnd::Waiting)) {
            s.end = Some(end);
            stamp_late(s, late);
            run.answered_late |= run.ended.is_some();
            ids.push(run.id);
        }
    }
    ids
}
