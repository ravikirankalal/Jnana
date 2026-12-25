//! A code run's live state (docs/PHASE17.md, Modules: "Run state"): one
//! observable entity holding every run of every agent session (`code_runs`
//! on the session). The status, the strip, the step rail's band, Agent
//! activity and the results' Activity read it; the `codemode` tool writes
//! it. It knows nothing of the screens that read it.

use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global, WeakEntity};
use jnana_codemode::RunHandle;
use jnana_db::CodeRunId;
use jnana_db::agents::code_runs::StoppedBy;
use jnana_query::QueryTab;
use jnana_terminal::TerminalTab;
use serde_json::{Value, json};
use uuid::Uuid;

use super::super::ClientId;

/// How a step ended, for the answer's `steps` counts (decision 21).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepEnd {
    Done,
    Refused,
    Declined,
    Failed,
    /// The step's answer said it waits for the user (`needs_user`,
    /// `pending`): its own `waiting` count, never done or declined.
    Waiting,
    /// Nothing of it happened and nobody said no: a Stop took it back, its
    /// card went unanswered, it was cancelled. Counted `not_run`.
    Cancelled,
}

impl StepEnd {
    pub fn word(self) -> &'static str {
        match self {
            StepEnd::Done => "done",
            StepEnd::Refused => "refused",
            StepEnd::Declined => "declined",
            StepEnd::Failed => "failed",
            StepEnd::Waiting => "waiting_for_user",
            StepEnd::Cancelled => "not_run",
        }
    }
}

/// A run's steps by how they ended (the answer's `steps`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub done: u32,
    pub refused: u32,
    pub declined: u32,
    pub failed: u32,
    pub waiting: u32,
    pub not_run: u32,
    /// Steps the user cancelled (Esc, Cancel): theirs, never the agent's
    /// failure, and not in `not_run`.
    pub cancelled: u32,
}

impl Tally {
    /// Steps that ran (done or failed: a statement was sent).
    pub fn ran(&self) -> u32 {
        self.done + self.failed
    }
}

/// One `jnana.*` call of a run.
#[derive(Clone, Debug)]
pub struct Step {
    /// The step's number in the run, from 1.
    pub n: u32,
    pub tool: String,
    /// The step's own reason, when it gave one.
    pub reason: Option<String>,
    pub started: DateTime<Local>,
    pub ended: Option<DateTime<Local>>,
    pub end: Option<StepEnd>,
    /// Its refusal or error, as the agent got it.
    pub error: Option<Value>,
    /// Its block in a terminal, when its answer named one.
    pub block: Option<u64>,
    /// Its number on the Agent page ("Step 263 · code run c4, step 6",
    /// decision 16), when its answer gave one.
    pub page_step: Option<u32>,
    /// The connection whose Agent page `page_step` numbers (each page
    /// counts its own steps; QA Run 12 item 4: Orcl's step 1 went under a
    /// Shop run's head). `None` when not known (older runs).
    pub page_conn: Option<Uuid>,
    /// The Agent page's log mark when the step began: the page step it
    /// made is found after it.
    pub log_mark: u64,
    /// What it waits for while it waits for the user ("approval",
    /// "ask_to_run", "commit").
    pub waits_for: Option<&'static str>,
    /// The statement it sends or hands over (`sql`), and its name, as the
    /// call gave them: a paused answer's `request` says them.
    pub sql: Option<String>,
    pub name: Option<String>,
    /// While it waits for the user: what for and where (the card or the
    /// handed-over statement, its terminal or file, the statement), as a
    /// paused answer's `pending[].request`.
    pub request: Option<Value>,
    /// While a dialog in front of the user holds it (allow the client):
    /// what Jnana asks them. The run waits for it.
    pub asks_user: Option<String>,
    /// While its call is held because the user is deciding (`hold.rs`):
    /// what is open. Nothing of the step has run.
    pub held: Option<String>,
}

impl Step {
    /// Whether the user cancelled it (Esc, Cancel on its statement): their
    /// choice, never the agent's failure (the coordinator, QA Run 12).
    pub fn user_cancelled(&self) -> bool {
        let by_user = |x: &Value| x.get("cancelled_by").or_else(|| x.get("error").and_then(|e| e.get("cancelled_by"))).and_then(Value::as_str) == Some("user");
        self.end == Some(StepEnd::Cancelled)
            && self.error.as_ref().is_some_and(|v| by_user(v) || v.get("blocks").and_then(Value::as_array).is_some_and(|b| b.iter().any(by_user)))
    }

    /// Its `ended` word in an answer's `not_done`: "cancelled" when the
    /// user cancelled it, else its end's word.
    pub fn ended_word(&self) -> Option<&'static str> {
        if self.user_cancelled() { Some("cancelled") } else { self.end.map(StepEnd::word) }
    }

    /// Whether it is step `page` of `connection`'s Agent page. One whose
    /// page isn't known (older runs) is taken as its run's.
    pub fn is_page_step(&self, connection: Uuid, page: u32) -> bool {
        self.page_step == Some(page) && self.page_conn.is_none_or(|c| c == connection)
    }

    /// Its page step on `connection`'s Agent page, when it made one there.
    pub fn page_step_on(&self, connection: Uuid) -> Option<u32> {
        self.page_step.filter(|_| self.page_conn.is_none_or(|c| c == connection))
    }
}

/// How a run ended, in the app's words (the store's [`StoppedBy`] adds
/// Released to the sandbox's own).
#[derive(Clone, Debug)]
pub struct Ended {
    pub at: DateTime<Local>,
    /// The answer the agent gets (completed, error or stopped).
    pub answer: Value,
    /// `None`: completed or error; else who stopped it.
    pub stopped_by: Option<StoppedBy>,
    /// "Completed", "Stopped by you", …: the run's outcome in words.
    pub outcome: String,
}

/// A code run.
pub struct Run {
    pub id: CodeRunId,
    pub client: ClientId,
    /// The session's token.
    pub session: String,
    /// The program's name (the key: Always allow, allowed clients).
    pub client_name: String,
    /// The name shown ("RaviBot", else the program's).
    pub agent: String,
    pub reason: String,
    pub sha: String,
    pub started: DateTime<Local>,
    pub started_at: Instant,
    pub steps: Vec<Step>,
    /// Spans it waited for the user (start, end), for the band's Warning
    /// slots; the last is open while it waits.
    pub waits: Vec<(DateTime<Local>, Option<DateTime<Local>>)>,
    pub ended: Option<Ended>,
    /// A step the run left waiting was answered after it ended (a late
    /// Allow): its counts then show even when every step ended done, so the
    /// earlier "1 waiting" visibly becomes "1 done" (QA pass 4, A09).
    pub answered_late: bool,
    /// Why it is being stopped, set before the sandbox hears it, so the
    /// end reads right (the sandbox knows no Released).
    pub stopping: Option<StoppedBy>,
    /// Statements already sent to a server when it was stopped: (terminal,
    /// block). Never told as not run.
    pub handed_over: Vec<(WeakEntity<TerminalTab>, u64)>,
    /// Connections its steps worked on.
    pub connections: Vec<Uuid>,
    /// Its home terminal (the strip and status show the run there).
    pub home: Option<WeakEntity<TerminalTab>>,
    /// Terminals and tabs its steps were tagged in, to end it there.
    pub terminals: Vec<WeakEntity<TerminalTab>>,
    pub files: Vec<WeakEntity<QueryTab>>,
    /// The Whole run limit it took when it began (a step that waits for
    /// the user may wait that long).
    pub limits_whole_run: Duration,
    pub(super) handle: Option<RunHandle>,
    /// The saved code a `codemode.run` runs now (its name and hash).
    pub(super) saved: Vec<(String, String)>,
    /// The agent got the run's end (a `codemode`, `wait` or `stop` answer);
    /// until then `resume` tells it how the run ended.
    pub told: bool,
    /// The code returned while statements it started still run in these
    /// file tabs (their titles): the run's head says so, never "Completed",
    /// until they end (QA run 24). Empty otherwise.
    pub still_running: Vec<(WeakEntity<QueryTab>, String)>,
    /// What the head says once they end ("Completed", …).
    pub(super) final_words: Option<String>,
    /// Watches those tabs for their statements ending.
    pub(super) watching: Vec<gpui_kit::Subscription>,
}

impl Run {
    /// The code returned but statements it started still run: "Code
    /// finished · statements still running in fix.sql". `None` otherwise.
    pub fn still_running_words(&self) -> Option<String> {
        let names: Vec<&str> = self.still_running.iter().map(|(_, t)| t.as_str()).collect();
        match names.as_slice() {
            [] => None,
            [one] => Some(format!("statements still running in {one}")),
            more => Some(format!("statements still running in {}", more.join(", "))),
        }
    }

    pub fn is_live(&self) -> bool {
        self.ended.is_none()
    }

    /// Steps by how they ended.
    pub fn counts(&self) -> Tally {
        let mut c = Tally::default();
        for s in &self.steps {
            match s.end {
                Some(StepEnd::Done) => c.done += 1,
                Some(StepEnd::Refused) => c.refused += 1,
                Some(StepEnd::Declined) => c.declined += 1,
                Some(StepEnd::Failed) => c.failed += 1,
                Some(StepEnd::Waiting) => c.waiting += 1,
                Some(StepEnd::Cancelled) if s.user_cancelled() => c.cancelled += 1,
                Some(StepEnd::Cancelled) => c.not_run += 1,
                None => {}
            }
        }
        c
    }

    /// The step running now, if one is.
    pub fn current(&self) -> Option<&Step> {
        self.steps.last().filter(|s| s.ended.is_none())
    }

    /// Whether it waits for the user now.
    pub fn waiting(&self) -> bool {
        self.is_live() && self.waits.last().is_some_and(|w| w.1.is_none())
    }

    /// Wall time since it began (decision 17: shown as wall time).
    pub fn elapsed(&self) -> Duration {
        match &self.ended {
            Some(e) => (e.at - self.started).to_std().unwrap_or_default(),
            None => self.started_at.elapsed(),
        }
    }

    /// "7 steps · 2 min": the chip on the strip and the status.
    pub fn chip(&self) -> String {
        let n = self.steps.len();
        let steps = if n == 1 { "1 step".to_string() } else { format!("{n} steps") };
        format!("{steps} · {}", short_duration(self.elapsed()))
    }

    /// `steps` in an answer: counts, and every step that did not end done
    /// (never silent about a step).
    pub fn steps_json(&self) -> Value {
        let c = self.counts();
        let not_done: Vec<Value> = self
            .steps
            .iter()
            .filter(|s| s.end.is_some_and(|e| e != StepEnd::Done))
            .map(|s| {
                let mut v = json!({ "step": s.n, "tool": s.tool, "ended": s.ended_word() });
                // Live QA, Phase 17: a block's `step` (the Agent page's)
                // and this one (the run's) differed with nothing tying them;
                // the page's number is said under its own key.
                if let Some(p) = s.page_step {
                    v["page_step"] = json!(p);
                }
                if let Some(b) = s.block {
                    v["block"] = json!(b);
                }
                if let Some(e) = &s.error {
                    // One numbering in an answer, the run's (QA pass 4): a
                    // tool's answer carries the Agent page's step, which
                    // the run's `step` would contradict.
                    let mut e = e.clone();
                    if let Some(o) = e.as_object_mut() {
                        o.remove("step");
                    }
                    v["error"] = e;
                }
                v
            })
            .collect();
        let mut out = json!({ "done": c.done, "refused": c.refused, "declined": c.declined, "failed": c.failed, "waiting": c.waiting, "not_run": c.not_run });
        if c.cancelled > 0 {
            out["cancelled"] = json!(c.cancelled);
        }
        if !not_done.is_empty() {
            out["not_done"] = Value::Array(not_done);
        }
        out
    }

    /// The band on the step rail: start, end, the spans it waited.
    pub fn band(&self) -> jnana_ui::RunBand {
        jnana_ui::RunBand { start: self.started, end: self.ended.as_ref().map(|e| e.at), waits: self.waits.clone() }
    }
}

/// A run and steps for tests: no sandbox, no tabs (the headless app tests
/// too, through `add_run_for_test`).
#[doc(hidden)]
pub fn test_run(id: u64) -> Run {
    Run {
        id: CodeRunId(id),
        client: 1,
        session: "as_test".into(),
        client_name: "Claude Code".into(),
        agent: "RaviBot".into(),
        reason: "count today's orders".into(),
        sha: "0".repeat(64),
        started: Local::now(),
        started_at: Instant::now(),
        steps: Vec::new(),
        waits: Vec::new(),
        ended: None,
        answered_late: false,
        stopping: None,
        handed_over: Vec::new(),
        connections: Vec::new(),
        home: None,
        terminals: Vec::new(),
        files: Vec::new(),
        limits_whole_run: Duration::from_secs(1800),
        handle: None,
        saved: Vec::new(),
        told: false,
        still_running: Vec::new(),
        final_words: None,
        watching: Vec::new(),
    }
}

#[doc(hidden)]
pub fn test_step(n: u32, tool: &str, end: Option<StepEnd>) -> Step {
    Step {
        n,
        tool: tool.into(),
        reason: None,
        started: Local::now(),
        ended: end.map(|_| Local::now()),
        end,
        error: None,
        block: None,
        page_step: None,
        page_conn: None,
        log_mark: 0,
        waits_for: None,
        sql: None,
        name: None,
        request: None,
        asks_user: None,
        held: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `steps` counts every end and lists each step that did not end done
    /// (never silent about a step, decision 21).
    #[test]
    fn steps_count_and_list_what_did_not_end_done() {
        let mut run = test_run(3);
        run.steps = vec![test_step(1, "run", Some(StepEnd::Done)), test_step(2, "run", Some(StepEnd::Refused)), test_step(3, "ask_to_run", Some(StepEnd::Declined)), test_step(4, "run", None)];
        assert_eq!(run.counts(), Tally { done: 1, refused: 1, declined: 1, ..Default::default() });
        let s = run.steps_json();
        assert_eq!((s["done"].as_u64(), s["refused"].as_u64(), s["declined"].as_u64(), s["failed"].as_u64()), (Some(1), Some(1), Some(1), Some(0)));
        let not_done: Vec<u64> = s["not_done"].as_array().unwrap().iter().map(|v| v["step"].as_u64().unwrap()).collect();
        assert_eq!(not_done, vec![2, 3]);
        assert_eq!(run.current().map(|s| s.n), Some(4), "the step still running");
        assert!(run.is_live());
    }

    #[test]
    fn a_run_waits_while_its_last_wait_is_open() {
        let mut run = test_run(4);
        assert!(!run.waiting());
        run.waits.push((Local::now(), None));
        assert!(run.waiting());
        run.waits[0].1 = Some(Local::now());
        assert!(!run.waiting());
    }

    #[test]
    fn durations_read_short() {
        assert_eq!(short_duration(Duration::from_secs(6)), "6 s");
        assert_eq!(short_duration(Duration::from_secs(150)), "2 min");
        assert_eq!(short_duration(Duration::from_secs(3900)), "1 h 5 min");
    }
}

/// "6 s", "2 min", "1 h 5 min".
pub fn short_duration(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min", s / 60)
    } else {
        format!("{} h {} min", s / 3600, (s % 3600) / 60)
    }
}

/// Something changed in a run.
#[derive(Clone, Debug)]
pub enum RunsEvent {
    Began(CodeRunId),
    Step(CodeRunId),
    Ended(CodeRunId),
}

/// Every code run of this Jnana (live ones and those ended since it
/// started).
#[derive(Default)]
pub struct CodeRuns {
    pub runs: Vec<Run>,
}

impl EventEmitter<RunsEvent> for CodeRuns {}

struct GlobalRuns(Entity<CodeRuns>);
impl Global for GlobalRuns {}

/// How long an ended run stays in memory for the strip ("You stopped code
/// run c4" for 60 s, decision 18) and the Agent page.
const KEEP_ENDED: usize = 50;

impl CodeRuns {
    pub fn global(cx: &mut App) -> Entity<CodeRuns> {
        if let Some(g) = cx.try_global::<GlobalRuns>() {
            return g.0.clone();
        }
        let e = cx.new(|_| CodeRuns::default());
        cx.set_global(GlobalRuns(e.clone()));
        e
    }

    pub fn try_global(cx: &App) -> Option<Entity<CodeRuns>> {
        cx.try_global::<GlobalRuns>().map(|g| g.0.clone())
    }

    pub fn get(&self, id: CodeRunId) -> Option<&Run> {
        self.runs.iter().find(|r| r.id == id)
    }

    pub(super) fn get_mut(&mut self, id: CodeRunId) -> Option<&mut Run> {
        self.runs.iter_mut().find(|r| r.id == id)
    }

    /// The live run of session `token` (one at most, decision 30).
    pub fn live_of_session(&self, token: &str) -> Option<&Run> {
        self.runs.iter().find(|r| r.is_live() && r.session == token)
    }

    /// The live runs on connection `connection`.
    pub fn live_on(&self, connection: Uuid) -> Vec<&Run> {
        self.runs.iter().filter(|r| r.is_live() && r.connections.contains(&connection)).collect()
    }

    /// The last run of the session that works in `connection` (live first),
    /// for the strip and the Agent page.
    pub fn latest_on(&self, connection: Uuid) -> Option<&Run> {
        self.runs.iter().rev().find(|r| r.is_live() && r.connections.contains(&connection)).or_else(|| self.runs.iter().rev().find(|r| r.connections.contains(&connection)))
    }

    /// Every live run.
    pub fn live(&self) -> impl Iterator<Item = &Run> {
        self.runs.iter().filter(|r| r.is_live())
    }

    /// Step `n` of run `run` ("c4") is held while the user decides (`what`
    /// is open), or no longer is.
    pub(in crate::agents) fn set_held(&mut self, run: &str, n: u32, what: Option<String>) {
        if let Some(step) = self.runs.iter_mut().find(|r| r.id.to_string() == run).and_then(|r| r.steps.iter_mut().find(|s| s.n == n)) {
            step.held = what;
        }
    }

    pub(super) fn add(&mut self, run: Run, cx: &mut Context<Self>) {
        let id = run.id;
        self.runs.push(run);
        // Ended runs beyond the cap go, oldest first.
        while self.runs.iter().filter(|r| !r.is_live()).count() > KEEP_ENDED {
            let Some(i) = self.runs.iter().position(|r| !r.is_live()) else { break };
            self.runs.remove(i);
        }
        cx.emit(RunsEvent::Began(id));
        cx.notify();
    }
}
