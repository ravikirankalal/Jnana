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
}

impl StepEnd {
    pub fn word(self) -> &'static str {
        match self {
            StepEnd::Done => "done",
            StepEnd::Refused => "refused",
            StepEnd::Declined => "declined",
            StepEnd::Failed => "failed",
        }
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
    /// What it waits for while it waits for the user ("approval",
    /// "ask_to_run", "commit").
    pub waits_for: Option<&'static str>,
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
    /// Why it is being stopped, set before the sandbox hears it, so the
    /// end reads right (the sandbox knows no Released).
    pub stopping: Option<StoppedBy>,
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
}

impl Run {
    pub fn is_live(&self) -> bool {
        self.ended.is_none()
    }

    /// Steps by how they ended.
    pub fn counts(&self) -> (u32, u32, u32, u32) {
        let mut c = (0, 0, 0, 0);
        for s in &self.steps {
            match s.end {
                Some(StepEnd::Done) => c.0 += 1,
                Some(StepEnd::Refused) => c.1 += 1,
                Some(StepEnd::Declined) => c.2 += 1,
                Some(StepEnd::Failed) => c.3 += 1,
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
        let (done, refused, declined, failed) = self.counts();
        let not_done: Vec<Value> = self
            .steps
            .iter()
            .filter(|s| s.end.is_some_and(|e| e != StepEnd::Done))
            .map(|s| {
                let mut v = json!({ "step": s.n, "tool": s.tool, "ended": s.end.map(StepEnd::word) });
                if let Some(b) = s.block {
                    v["block"] = json!(b);
                }
                if let Some(e) = &s.error {
                    v["error"] = e.clone();
                }
                v
            })
            .collect();
        let mut out = json!({ "done": done, "refused": refused, "declined": declined, "failed": failed });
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
