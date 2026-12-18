//! Code runs in the results' Activity (phase 17, part 17e; canvas board
//! "Activity tab with code runs"): the statements a code run sent fold under
//! one row for the run, its reason, outcome and count, with its steps
//! numbered as the run numbers them; the selected run opens to its facts
//! and what the agent was told.
//!
//! The log's rows carry which run and step sent them
//! ([`jnana_db::AgentNote::code`]). What the rows can't say (the run's
//! reason, when it ended and how, how long it waited for the user, what
//! did not run, the answer) the app pushes into [`ActivityRuns`] as the
//! run goes. Pure, apart from the global.

use std::collections::HashMap;
use std::time::Duration;

use chrono::{DateTime, Local};
use gpui_kit::{App, Global};
use jnana_db::agents::code_runs::{RunOutcome, StoppedBy};
use jnana_db::{ActivityEntry, CodeRunId, StatementKind};
use jnana_ui::Tone;

/// Up to this many steps show; a longer run folds to its last
/// [`FOLDED_TAIL`] (decision 24).
pub const MAX_STEPS: usize = 10;
pub const FOLDED_TAIL: usize = 5;

/// What the app knows of a run that its log rows don't say.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunSummary {
    /// The agent's registered name ("RaviBot"), else its client's.
    pub agent: String,
    /// The run's reason, as the agent gave it.
    pub reason: String,
    pub start: Option<DateTime<Local>>,
    /// `None` while the run lives.
    pub end: Option<DateTime<Local>>,
    /// How it ended; `None` while it lives.
    pub outcome: Option<RunOutcome>,
    /// It waits for the user now (a card, Review).
    pub waiting: bool,
    /// Time it spent waiting for the user.
    pub waited: Duration,
    /// Steps by how they ended, when the app counts them (refusals and
    /// declines never reach the log); else counted from the rows.
    pub counts: Option<StepCounts>,
    /// What did not run, in the agent's answer's words.
    pub not_run: Vec<String>,
    /// The code returned while statements it started still run (their
    /// tabs): "statements still running in fix.sql". While this is `Some`
    /// the head is live and never says "Completed" — QA 24 found a run head
    /// claiming completion while its statements were still writing, which
    /// tells the user there is nothing left to watch.
    pub still_running: Option<String>,
    /// What the agent was told (its last answer about the run); `None`
    /// before one.
    pub told: Option<serde_json::Value>,
    /// When the run's last step ran, when that was after its end (a step
    /// the user answered once the run had ended): the Outcome adds ",
    /// last ran 17:12:05". `None` otherwise.
    pub last_ran: Option<DateTime<Local>>,
}

/// A run's steps by how they ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StepCounts {
    pub done: u32,
    pub refused: u32,
    pub declined: u32,
    pub failed: u32,
    pub not_run: u32,
    /// Every step the run started (each jnana.* call, saved-code calls
    /// included): the run's "N steps". 0 when the app didn't count it
    /// (older rows): the rows' count shows instead.
    pub started: u32,
    /// Steps waiting for the user now.
    pub waiting: u32,
    /// Steps the user cancelled (Esc or Cancel on a step): the user's
    /// choice, never an error, and not counted in `not_run`.
    pub cancelled: u32,
}

/// A completed run's failures, as the app tells the agent ("1 of 2 steps
/// failed", "2 of 2 steps not run", "2 of 3 steps failed or not run"),
/// and whether all of its steps went wrong. `None` when none did.
/// `rows_steps` stands in for `started` when the app didn't count it.
fn failures_words(c: &StepCounts, rows_steps: u32) -> Option<(String, bool)> {
    let bad = c.failed + c.refused + c.not_run;
    if bad == 0 {
        return None;
    }
    let total = if c.started > 0 { c.started } else { rows_steps }.max(bad);
    let what = if c.not_run == 0 {
        "failed"
    } else if c.not_run == bad {
        "not run"
    } else {
        "failed or not run"
    };
    let steps = if total == 1 { "step" } else { "steps" };
    Some((format!("{bad} of {total} {steps} {what}"), bad >= total))
}

impl StepCounts {
    /// "7 done, 0 refused, 0 declined, 0 failed, 1 not run".
    pub fn words(&self) -> String {
        let mut s = format!("{} done, {} refused, {} declined, {} failed", self.done, self.refused, self.declined, self.failed);
        if self.waiting > 0 {
            s.push_str(&format!(", {} waiting", self.waiting));
        }
        if self.not_run > 0 {
            s.push_str(&format!(", {} not run", self.not_run));
        }
        s
    }
}

/// The runs the app told Activity about, by id. The app sets a run's
/// summary when it begins, after its steps and when it ends.
#[derive(Default)]
pub struct ActivityRuns {
    runs: HashMap<CodeRunId, RunSummary>,
}

impl Global for ActivityRuns {}

impl ActivityRuns {
    /// Sets (replaces) run `run`'s summary; Activity redraws.
    pub fn set(cx: &mut App, run: CodeRunId, summary: RunSummary) {
        cx.default_global::<ActivityRuns>().runs.insert(run, summary);
    }

    /// Forgets run `run` (pruned with Activity's retention).
    pub fn remove(cx: &mut App, run: CodeRunId) {
        if let Some(runs) = cx.try_global::<ActivityRuns>()
            && runs.runs.contains_key(&run)
        {
            cx.global_mut::<ActivityRuns>().runs.remove(&run);
        }
    }

    pub fn get(cx: &App, run: CodeRunId) -> Option<RunSummary> {
        cx.try_global::<ActivityRuns>()?.runs.get(&run).cloned()
    }
}

/// One code run's statements, newest first.
#[derive(Debug, Clone)]
pub struct RunGroup {
    pub run: CodeRunId,
    pub entries: Vec<ActivityEntry>,
}

/// A step's row: its number in the run and its statement.
#[derive(Debug, Clone, Copy)]
pub struct StepRow<'a> {
    pub step: u32,
    pub entry: &'a ActivityEntry,
}

/// What a run's open row lists: the steps hidden by the fold, then the
/// steps shown (oldest first).
#[derive(Debug)]
pub struct ShownSteps<'a> {
    pub hidden: usize,
    pub steps: Vec<StepRow<'a>>,
}

impl RunGroup {
    pub fn latest(&self) -> &ActivityEntry {
        &self.entries[0]
    }

    /// The steps, oldest first.
    pub fn steps(&self) -> Vec<StepRow<'_>> {
        let mut steps: Vec<StepRow<'_>> = self
            .entries
            .iter()
            .filter_map(|e| e.agent.as_ref().and_then(|a| a.code.as_ref()).map(|c| StepRow { step: c.step, entry: e }))
            .collect();
        steps.sort_by_key(|s| (s.step, s.entry.seq));
        steps
    }

    /// The steps to list: all of them up to [`MAX_STEPS`], else the last
    /// [`FOLDED_TAIL`] after "Steps 1 to N · Show N more" (unless
    /// `show_all`).
    pub fn shown_steps(&self, show_all: bool) -> ShownSteps<'_> {
        let steps = self.steps();
        if show_all || steps.len() <= MAX_STEPS {
            return ShownSteps { hidden: 0, steps };
        }
        let hidden = steps.len() - FOLDED_TAIL;
        ShownSteps { hidden, steps: steps[hidden..].to_vec() }
    }

    /// The highest step number seen (a run's steps, as far as the log has them).
    pub fn step_count(&self) -> u32 {
        self.steps().iter().map(|s| s.step).max().unwrap_or(0)
    }

    /// The run's "N steps": every step it started, as the app counts them
    /// (one count on every surface); else, without the app's count, the
    /// highest step its rows name.
    pub fn steps_started(&self, summary: Option<&RunSummary>) -> u32 {
        match summary.and_then(|s| s.counts).map(|c| c.started) {
            Some(n) if n > 0 => n,
            _ => self.step_count(),
        }
    }

    /// Who ran it: the summary's agent, else the rows' registered name,
    /// else their client's.
    pub fn agent(&self, summary: Option<&RunSummary>) -> String {
        if let Some(s) = summary.filter(|s| !s.agent.is_empty()) {
            return s.agent.clone();
        }
        let note = self.latest().agent.as_ref();
        note.and_then(|a| a.agent_name.as_deref()).or(note.map(|a| &*a.name)).unwrap_or("An agent").to_string()
    }

    /// The run's reason; before the app says, "Code run c4".
    pub fn reason(&self, summary: Option<&RunSummary>) -> String {
        summary.map(|s| s.reason.trim().to_string()).filter(|r| !r.is_empty()).unwrap_or_else(|| format!("Code run {}", self.run))
    }

    /// "code run c4 · 8 steps", with its length once known.
    pub fn meta(&self, summary: Option<&RunSummary>) -> String {
        let n = self.steps_started(summary);
        let mut meta = format!("code run {} · {n} {}", self.run, if n == 1 { "step" } else { "steps" });
        if let Some(d) = self.duration(summary) {
            meta.push_str(&format!(" · {}", jnana_db::fmt::duration(d)));
        }
        meta
    }

    /// From its start to its end (or to its newest row while it lives).
    pub fn duration(&self, summary: Option<&RunSummary>) -> Option<Duration> {
        let start = summary.and_then(|s| s.start)?;
        let end = summary.and_then(|s| s.end).unwrap_or(self.latest().at);
        (end - start).to_std().ok()
    }

    /// Steps by how they ended: the app's count, else the rows' (done or
    /// failed).
    pub fn counts(&self, summary: Option<&RunSummary>) -> StepCounts {
        if let Some(c) = summary.and_then(|s| s.counts) {
            return c;
        }
        let steps = self.steps();
        let failed = steps.iter().filter(|s| crate::groups::failed(s.entry)).count() as u32;
        StepCounts { done: steps.len() as u32 - failed, failed, ..StepCounts::default() }
    }

    /// The outcome in a few words and its tone: "Completed", "Stopped by
    /// you · 7 done, the rest not run", "Stopped at a limit · Steps: 200 ·
    /// 7 done, the rest not run", "Running code ·
    /// step 3", "Waiting for your OK · step 8".
    pub fn outcome(&self, summary: Option<&RunSummary>) -> (String, Tone) {
        let step = self.step_count();
        let Some(summary) = summary else {
            return (format!("Step {step}"), Tone::Muted);
        };
        let done = self.counts(Some(summary)).done;
        // Before any outcome word: the code returning is not the work
        // ending. While statements it started are still on a server, the
        // head stays live and says so, whatever the stored outcome is —
        // "Completed" here would tell the user there is nothing left to
        // watch while their data is still being written (QA 24).
        //
        // "Code finished · statements still running in <file>" is the
        // user's wording, approved in phase 23; `crates/app` says the same
        // words on the agent's side. Change it only on their say-so, and
        // change both together.
        if let Some(where_) = summary.still_running.as_deref() {
            return (format!("Code finished · {where_}"), Tone::Agent);
        }
        match &summary.outcome {
            None if summary.waiting => (format!("Waiting for your OK · step {step}"), Tone::Warning),
            None => (format!("Running code · step {step}"), Tone::Agent),
            // The app says Completed with the counts: steps that failed,
            // were refused or didn't run make it "Completed with errors"
            // (or "Failed" when none succeeded), in the agent's words.
            // Steps the user cancelled are the user's choice: never an
            // error; alone they read "Completed · you stopped 1 step".
            Some(RunOutcome::Completed) => match summary.counts.as_ref().and_then(|c| failures_words(c, step)) {
                Some((words, true)) => (format!("Failed · {words}"), Tone::Danger),
                Some((words, false)) => (format!("Completed with errors · {words}"), Tone::Danger),
                None => match summary.counts.as_ref().map_or(0, |c| c.cancelled) {
                    0 => ("Completed".into(), Tone::Success),
                    1 => ("Completed · you stopped 1 step".into(), Tone::Muted),
                    n => (format!("Completed · you stopped {n} steps"), Tone::Muted),
                },
            },
            Some(RunOutcome::Error { message }) => match message {
                Some(m) => (format!("Error · {}", first_line(m)), Tone::Danger),
                None => ("Error".into(), Tone::Danger),
            },
            // "Stopped by you · 7 done, the rest not run" (canvas): a stop
            // leaves the rest of the code unrun, unless the app's count
            // says nothing was left.
            Some(RunOutcome::Stopped { by, detail }) => {
                let (words, tone) = stopped_words(*by, detail.as_deref(), &summary.agent);
                let none_left = summary.not_run.is_empty() && summary.counts.is_some_and(|c| c.not_run == 0);
                let rest = if none_left { "" } else { ", the rest not run" };
                (format!("{words} · {done} done{rest}"), tone)
            }
        }
    }

    /// Whether the run still lives (no end yet).
    pub fn live(&self, summary: Option<&RunSummary>) -> bool {
        // Still live while statements the code started are running, even
        // though the code itself returned and an outcome is stored: the row
        // has more to tell, and a settled row invites the user to stop
        // watching (QA 24).
        summary.is_some_and(|s| s.still_running.is_some() || (s.outcome.is_none() && s.end.is_none()))
    }

    /// The facts of the open run: Outcome, Ran, Steps, Not run, Changed.
    pub fn facts(&self, summary: Option<&RunSummary>) -> Vec<(String, String, Option<Tone>)> {
        let mut facts = Vec::new();
        let (outcome, tone) = self.outcome(summary);
        let mut at = summary.and_then(|s| s.end).map(|e| format!(" at {}", e.format("%H:%M:%S"))).unwrap_or_default();
        // A step answered after the run ended ran later than its end.
        if let Some(last) = summary.and_then(|s| s.last_ran) {
            at.push_str(&format!(", last ran {}", last.format("%H:%M:%S")));
        }
        let tone = matches!(tone, Tone::Warning | Tone::Danger | Tone::Success).then_some(tone);
        facts.push(("Outcome".into(), format!("{outcome}{at}"), tone));
        if let Some(start) = summary.and_then(|s| s.start) {
            let end = summary.and_then(|s| s.end);
            let mut ran = match end {
                Some(end) => format!("{} to {}", start.format("%H:%M:%S"), end.format("%H:%M:%S")),
                None => format!("Since {}", start.format("%H:%M:%S")),
            };
            if let Some(d) = self.duration(summary) {
                ran.push_str(&format!(" · {}", jnana_db::fmt::duration(d)));
            }
            let waited = summary.map(|s| s.waited).unwrap_or_default();
            if !waited.is_zero() {
                ran.push_str(&format!(", {} of it waiting for you", jnana_db::fmt::duration(waited)));
            }
            facts.push(("Ran".into(), ran, None));
        }
        facts.push(("Steps".into(), self.counts(summary).words(), None));
        if let Some(s) = summary.filter(|s| !s.not_run.is_empty()) {
            facts.push(("Not run".into(), s.not_run.join(" "), None));
        }
        let writes = self.steps().iter().filter(|s| s.entry.status.is_ok() && StatementKind::of(&s.entry.sql).is_change()).count();
        let changed = match writes {
            0 => "Nothing was written.".to_string(),
            1 => "1 statement wrote; see its step.".to_string(),
            n => format!("{n} statements wrote; see their steps."),
        };
        facts.push(("Changed".into(), changed, None));
        facts
    }
}

/// How a stop reads, and its tone (a limit is a warning; the user's, the
/// agent's or Jnana's stop is over and quiet).
/// `agent` is the run's agent by its **registered** name, so the head names
/// whoever stopped it rather than saying "the agent" when several have been
/// near this connection (QA 24).
fn stopped_words(by: StoppedBy, detail: Option<&str>, agent: &str) -> (String, Tone) {
    match by {
        StoppedBy::User => ("Stopped by you".into(), Tone::Muted),
        StoppedBy::Limit => (
            match detail {
                Some(d) => format!("Stopped at a limit · {d}"),
                None => "Stopped at a limit".into(),
            },
            Tone::Warning,
        ),
        // The agent asked, and it is still there: a different event from
        // its client vanishing, and saying "left" of it was false (QA 24).
        StoppedBy::AgentStopped => (format!("Stopped by {agent}"), Tone::Muted),
        StoppedBy::AgentLeft => (format!("Stopped: {agent} left"), Tone::Muted),
        StoppedBy::Jnana => ("Stopped: Jnana quit".into(), Tone::Muted),
        StoppedBy::Released => ("Stopped: you released the connection".into(), Tone::Muted),
        // Two kinds of "nobody recorded it", said the same way because they
        // are the same situation: a run stored before the two agent cases
        // were told apart, and a value written by a later build. The head
        // already names the agent, so "Stopped" is not anonymous — it just
        // declines to guess which of the two it was.
        StoppedBy::AgentLegacy | StoppedBy::Unknown => ("Stopped".into(), Tone::Muted),
    }
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or_default()
}

/// A step's words: "ran “Stale pending orders”" for a named statement,
/// else its SQL's first line.
pub fn step_text(e: &ActivityEntry) -> String {
    match &e.name {
        Some(name) => format!("ran “{name}”"),
        None => e.sql.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

/// Phase 16's rule (decision 15): a finished quick read is compact; a slow
/// step, a write and a failure are full.
pub fn step_is_compact(e: &ActivityEntry) -> bool {
    const SLOW: Duration = Duration::from_secs(1);
    e.status.is_ok() && e.elapsed < SLOW && !StatementKind::of(&e.sql).is_change()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use jnana_db::agents::code_runs::{CodeSha, CodeStepRef, RunOutcome, StoppedBy};
    use jnana_db::{ActivityEntry, AgentNote, CodeRunId, Engine, Origin};
    use jnana_ui::Tone;

    use super::{RunGroup, RunSummary, StepCounts, step_is_compact};

    fn step(run: u64, n: u32, sql: &str, status: Result<&str, &str>) -> ActivityEntry {
        ActivityEntry {
            at: chrono::Local::now(),
            connection: "shop-dev".into(),
            connection_id: None,
            seq: n as u64,
            origin: Origin::User,
            sql: sql.into(),
            elapsed: Duration::from_millis(5),
            status: status.map(str::to_string).map_err(str::to_string),
            session: None,
            lane: None,
            pid: None,
            binds: None,
            engine: Some(Engine::Postgres),
            agent: Some(AgentNote {
                name: Arc::from("Claude Code"),
                agent_name: Some(Arc::from("RaviBot")),
                code: Some(CodeStepRef { run: CodeRunId(run), step: n, sha: CodeSha::of("x"), saved: None }),
                ..Default::default()
            }),
            name: None,
            ..Default::default()
        }
    }

    fn group(n: u32) -> RunGroup {
        RunGroup { run: CodeRunId(4), entries: (1..=n).rev().map(|i| step(4, i, "select 1", Ok("1 row"))).collect() }
    }

    /// One code-run step can send several statements (`run_file`), so
    /// `steps()` gives several rows carrying the same `step` number. The
    /// Activity row keyed them on `step` alone, so those rows — and every
    /// Label inside them — shared one element id, which panicked as a
    /// duplicate a11y node once the run was expanded with the accessibility
    /// tree on (QA 24), and in a release build would silently send a click
    /// to the wrong row. `(step, seq)` is what makes them distinct.
    #[test]
    fn steps_of_one_run_are_told_apart_by_more_than_their_step_number() {
        // Three statements of one `run_file` step, as the log holds them:
        // one step number, three entries.
        let entries: Vec<_> = (1..=3).map(|seq| ActivityEntry { seq, ..step(4, 1, "select 1", Ok("1 row")) }).collect();
        let g = RunGroup { run: CodeRunId(4), entries };
        let steps = g.shown_steps(true).steps;
        assert_eq!(steps.len(), 3, "three statements, three rows");
        assert_eq!(steps.iter().map(|s| s.step).collect::<Vec<_>>(), [1, 1, 1], "sharing one step number");

        let ids: std::collections::HashSet<String> = steps.iter().map(|s| format!("activity-run-4-step-{}-{}", s.step, s.entry.seq)).collect();
        assert_eq!(ids.len(), 3, "but three distinct row ids: {ids:?}");
        // The old key, for the record: it collapsed all three into one.
        let old: std::collections::HashSet<String> = steps.iter().map(|s| format!("activity-run-4-step-{}", s.step)).collect();
        assert_eq!(old.len(), 1, "which the step number alone did not");
    }

    /// QA Run 12: a completed run whose steps failed, were refused or
    /// didn't run says so, in the words the agent was told; only a clean
    /// run is "Completed" in green.
    #[test]
    fn a_completed_run_with_failed_steps_says_so() {
        let g = group(2);
        let done = |c: StepCounts| RunSummary { outcome: Some(RunOutcome::Completed), counts: Some(c), ..Default::default() };
        let words = |c: StepCounts| g.outcome(Some(&done(c)));
        assert_eq!(words(StepCounts { done: 2, started: 2, ..Default::default() }), ("Completed".to_string(), Tone::Success));
        assert_eq!(
            words(StepCounts { done: 1, failed: 1, started: 2, ..Default::default() }),
            ("Completed with errors · 1 of 2 steps failed".to_string(), Tone::Danger)
        );
        assert_eq!(words(StepCounts { failed: 2, started: 2, ..Default::default() }), ("Failed · 2 of 2 steps failed".to_string(), Tone::Danger));
        assert_eq!(words(StepCounts { refused: 1, done: 1, started: 2, ..Default::default() }).0, "Completed with errors · 1 of 2 steps failed");
        assert_eq!(words(StepCounts { not_run: 1, done: 1, started: 2, ..Default::default() }).0, "Completed with errors · 1 of 2 steps not run");
        assert_eq!(words(StepCounts { not_run: 1, failed: 1, done: 1, started: 3, ..Default::default() }).0, "Completed with errors · 2 of 3 steps failed or not run");
        assert_eq!(words(StepCounts { failed: 1, started: 1, ..Default::default() }).0, "Failed · 1 of 1 step failed");
        // Not counted by the app (older rows): the rows' steps stand in.
        assert_eq!(words(StepCounts { failed: 1, ..Default::default() }).0, "Completed with errors · 1 of 2 steps failed");
        // The user's own cancel is never an error.
        assert_eq!(
            words(StepCounts { done: 1, cancelled: 1, started: 2, ..Default::default() }),
            ("Completed · you stopped 1 step".to_string(), Tone::Muted)
        );
        assert_eq!(words(StepCounts { cancelled: 2, started: 2, ..Default::default() }).0, "Completed · you stopped 2 steps");
        // A cancel with a real failure: the failure is told, the cancel isn't one.
        assert_eq!(
            words(StepCounts { failed: 1, cancelled: 1, started: 2, ..Default::default() }),
            ("Completed with errors · 1 of 2 steps failed".to_string(), Tone::Danger)
        );
    }

    #[test]
    fn a_run_reads_its_reason_count_and_outcome() {
        let g = group(8);
        assert_eq!(g.reason(None), "Code run c4");
        assert_eq!(g.meta(None), "code run c4 · 8 steps");
        assert_eq!(g.agent(None), "RaviBot", "the registered name, not the client's");
        let summary = RunSummary {
            agent: "RaviBot".into(),
            reason: "Expire stale pending orders".into(),
            outcome: Some(RunOutcome::Stopped { by: StoppedBy::User, detail: None }),
            counts: Some(StepCounts { done: 7, not_run: 1, ..Default::default() }),
            ..Default::default()
        };
        assert_eq!(g.outcome(Some(&summary)), ("Stopped by you · 7 done, the rest not run".to_string(), Tone::Muted));
        let nothing_left = RunSummary { counts: Some(StepCounts { done: 7, ..Default::default() }), ..summary.clone() };
        assert_eq!(g.outcome(Some(&nothing_left)).0, "Stopped by you · 7 done", "nothing was left unrun");
        assert_eq!(g.counts(Some(&summary)).words(), "7 done, 0 refused, 0 declined, 0 failed, 1 not run");
        let limit = RunSummary { outcome: Some(RunOutcome::Stopped { by: StoppedBy::Limit, detail: Some("Steps, 200".into()) }), ..summary.clone() };
        assert_eq!(g.outcome(Some(&limit)).1, Tone::Warning);
        let live = RunSummary { outcome: None, ..summary.clone() };
        assert_eq!(g.outcome(Some(&live)), ("Running code · step 8".to_string(), Tone::Agent));
        assert!(g.live(Some(&live)));
        let waiting = RunSummary { waiting: true, ..live };
        assert_eq!(g.outcome(Some(&waiting)).1, Tone::Warning);
    }

    /// An agent that stops its own run did not *leave* (QA 24): the head
    /// said "the agent left" for both, which is a plain falsehood on the
    /// user's side when the agent was there and asked. Each one also names
    /// the agent, since "the agent" is ambiguous once more than one has
    /// been near a connection.
    #[test]
    fn a_stopped_run_says_who_stopped_it_and_never_that_they_left() {
        let g = group(8);
        let stopped = |by| {
            let summary = RunSummary {
                agent: "RaviBot".into(),
                outcome: Some(RunOutcome::Stopped { by, detail: None }),
                counts: Some(StepCounts { done: 7, not_run: 1, ..Default::default() }),
                ..Default::default()
            };
            g.outcome(Some(&summary)).0
        };
        assert_eq!(stopped(StoppedBy::AgentStopped), "Stopped by RaviBot · 7 done, the rest not run");
        assert_eq!(stopped(StoppedBy::AgentLeft), "Stopped: RaviBot left · 7 done, the rest not run");
        assert!(!stopped(StoppedBy::AgentStopped).contains("left"), "it was there and it asked");
        // Neither a run stored before the two were told apart nor a value
        // from a later build names anyone: the head already shows whose run
        // it was, so there is nothing to gain by guessing which it was.
        for unresolved in [StoppedBy::AgentLegacy, StoppedBy::Unknown] {
            assert_eq!(stopped(unresolved), "Stopped · 7 done, the rest not run");
            assert!(!stopped(unresolved).contains("RaviBot"), "nobody is named for a stop nobody recorded");
        }
    }

    /// The code returning is not the work ending (QA 24): `wait_ms` ran
    /// out inside a part, the head said "Completed", and the statements
    /// then ran anyway. "Completed" is the worst of the round's false
    /// claims — not because it is more wrong, but because it tells the
    /// user there is nothing left to watch while their data is still
    /// being written. So the stored outcome does not get the last word.
    #[test]
    fn a_run_whose_statements_still_run_never_says_completed() {
        let g = group(8);
        let finished = RunSummary {
            agent: "RaviBot".into(),
            outcome: Some(RunOutcome::Completed),
            counts: Some(StepCounts { done: 8, ..Default::default() }),
            ..Default::default()
        };
        assert_eq!(g.outcome(Some(&finished)).0, "Completed", "nothing outstanding: the stored outcome stands");
        assert!(!g.live(Some(&finished)));

        let still = RunSummary { still_running: Some("statements still running in fix.sql".into()), ..finished.clone() };
        let (words, tone) = g.outcome(Some(&still));
        assert_eq!(words, "Code finished · statements still running in fix.sql");
        assert_eq!(tone, Tone::Agent, "live, not settled");
        assert!(!words.contains("Completed"), "the one word it must not say while work is outstanding");
        assert!(g.live(Some(&still)), "a settled row invites the user to stop watching");

        // It outranks every stored outcome, not just Completed: a run that
        // errored or was stopped can still have statements on a server.
        for outcome in [
            RunOutcome::Error { message: Some("boom".into()) },
            RunOutcome::Stopped { by: StoppedBy::User, detail: None },
        ] {
            let s = RunSummary { outcome: Some(outcome), ..still.clone() };
            assert_eq!(g.outcome(Some(&s)).0, "Code finished · statements still running in fix.sql");
        }
    }

    #[test]
    fn a_long_run_folds_to_its_last_five_steps() {
        let g = group(12);
        let shown = g.shown_steps(false);
        assert_eq!(shown.hidden, 7);
        assert_eq!(shown.steps.iter().map(|s| s.step).collect::<Vec<_>>(), [8, 9, 10, 11, 12]);
        assert_eq!(g.shown_steps(true).steps.len(), 12);
        assert_eq!(group(10).shown_steps(false).hidden, 0, "ten steps all show");
    }

    #[test]
    fn a_step_answered_after_the_end_says_when_it_last_ran() {
        use chrono::{Local, TimeZone};
        let g = group(2);
        let end = Local.with_ymd_and_hms(2026, 12, 12, 17, 11, 0).unwrap();
        let ended = RunSummary { outcome: Some(RunOutcome::Completed), end: Some(end), ..Default::default() };
        assert_eq!(g.facts(Some(&ended))[0].1, "Completed at 17:11:00", "unchanged without last_ran");
        let later = RunSummary { last_ran: Some(end + chrono::Duration::seconds(65)), ..ended };
        assert_eq!(g.facts(Some(&later))[0].1, "Completed at 17:11:00, last ran 17:12:05");
    }

    #[test]
    fn n_steps_is_every_step_started_else_the_rows() {
        let g = group(3);
        assert_eq!(g.meta(None), "code run c4 · 3 steps", "no count from the app: the rows'");
        let older = RunSummary { counts: Some(StepCounts { done: 2, ..Default::default() }), ..Default::default() };
        assert_eq!(g.steps_started(Some(&older)), 3, "started 0 (older rows): the rows'");
        let counted = RunSummary { counts: Some(StepCounts { done: 4, waiting: 1, not_run: 2, started: 7, ..Default::default() }), ..Default::default() };
        assert_eq!(g.meta(Some(&counted)), "code run c4 · 7 steps");
        assert_eq!(counted.counts.unwrap().words(), "4 done, 0 refused, 0 declined, 0 failed, 1 waiting, 2 not run");
    }

    #[test]
    fn counts_come_from_the_rows_without_the_apps() {
        let mut g = group(3);
        g.entries[0] = step(4, 3, "select nope", Err("relation does not exist"));
        assert_eq!(g.counts(None), StepCounts { done: 2, failed: 1, ..Default::default() });
        let facts = g.facts(None);
        assert_eq!(facts.last().map(|f| f.1.as_str()), Some("Nothing was written."));
    }

    #[test]
    fn quick_reads_are_compact_writes_and_failures_full() {
        assert!(step_is_compact(&step(1, 1, "select 1", Ok("1 row"))));
        assert!(!step_is_compact(&step(1, 1, "update t set a = 1", Ok("1 row"))));
        assert!(!step_is_compact(&step(1, 1, "select x", Err("boom"))));
    }
}
