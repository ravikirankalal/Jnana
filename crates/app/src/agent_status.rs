//! Agent status (Phase 14, canvas agent-status, approved 9 Dec 2026):
//! the status follows the agent's session, not the tool call. A step takes
//! milliseconds, so the header used to flash Working and fall back to
//! "idle" while the agent was busy.
//!
//! - Working while a step runs, shown for at least 1 s.
//! - Active for 60 s after a step: "Last step 4 s ago · …".
//! - Waiting for you while a question, card or Commit of its is open.
//! - Idle after 60 s quiet: "No step since 15:02 · 20 steps this session".
//! - Left but holding: "Frees at 15:17 unless it comes back" (the grace).
//!
//! The same status shows in the Agent page header, the strips' state chip
//! and the status bar pill; the step rail under the header has a tick for
//! each step in the last 10 minutes. Pure: the workspace reads the facts
//! (`AgentSteps::facts`, the hub's hold) and draws what this returns.

use chrono::{DateTime, Local};
use jnana_ui::{AgentChip, AgentTone};

use crate::agent_steps::{AgentState, StatusFacts};

/// Active this long after a step.
pub const ACTIVE_SECS: i64 = 60;
/// A step shows Working at least this long.
pub const WORKING_AT_LEAST_MS: i64 = 1000;
/// The rail: 30 slots of 20 s (10 minutes), newest on the right, as the
/// design system's StepRail draws it.
pub use jnana_ui::{RAIL_SLOTS, SLOT_SECS};
/// The minutes the rail covers.
pub const RAIL_MINUTES: i64 = RAIL_SLOTS as i64 * SLOT_SECS / 60;

/// Who holds the connection, from the agents hub.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HoldFacts {
    /// An agent session holds it.
    pub held: bool,
    /// Its client left: when, and when the hold frees unless it comes back.
    pub left: Option<(DateTime<Local>, DateTime<Local>)>,
}

/// What every surface shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    /// `None` once the user released the connection ("No agent holds …").
    pub tone: Option<AgentTone>,
    pub title: String,
    pub detail: String,
    /// The strips' state chip; `None` with no agent.
    pub chip: Option<AgentChip>,
    /// The status bar pill's words; empty with no agent.
    pub pill: String,
    /// Waiting for you: the header's line links to where it waits.
    pub show_it: bool,
    /// Beside the rail: "20 steps in 10 min", "Waiting 1 min 10 s",
    /// "Quiet 6 min", "Left 14:59".
    pub rail_label: String,
    /// The rail's words for a status summary: "20 steps in 10 minutes".
    pub rail_aria: String,
}

pub(crate) fn clock(at: DateTime<Local>) -> String {
    at.format("%H:%M").to_string()
}

/// "4 s", "1 min 10 s", "6 min".
fn span(secs: i64) -> String {
    let secs = secs.max(0);
    match (secs / 60, secs % 60) {
        (0, s) => format!("{s} s"),
        (m, 0) => format!("{m} min"),
        (m, s) if m < 5 => format!("{m} min {s} s"),
        (m, _) => format!("{m} min"),
    }
}

/// Steps per 20 s slot over the last 10 minutes, oldest first.
pub fn rail(step_times: &[DateTime<Local>], now: DateTime<Local>) -> [u8; RAIL_SLOTS] {
    let mut slots = [0u8; RAIL_SLOTS];
    for t in step_times {
        let ago = now.signed_duration_since(*t).num_seconds().max(0);
        let back = (ago / SLOT_SECS) as usize;
        if back < RAIL_SLOTS {
            let i = RAIL_SLOTS - 1 - back;
            slots[i] = slots[i].saturating_add(1);
        }
    }
    slots
}

/// The rail's slot that `at` falls in, seen at `now` (as [`rail`] counts
/// it); `None` before the rail.
pub fn slot_of(now: DateTime<Local>, at: DateTime<Local>) -> Option<usize> {
    let back = (now.signed_duration_since(at).num_seconds().max(0) / SLOT_SECS) as usize;
    (back < RAIL_SLOTS).then(|| RAIL_SLOTS - 1 - back)
}

fn steps_words(n: usize) -> (String, String) {
    match n {
        0 => (format!("No steps in {RAIL_MINUTES} min"), format!("No steps in the last {RAIL_MINUTES} minutes")),
        1 => (format!("1 step in {RAIL_MINUTES} min"), format!("1 step in {RAIL_MINUTES} minutes")),
        n => (format!("{n} steps in {RAIL_MINUTES} min"), format!("{n} steps in {RAIL_MINUTES} minutes")),
    }
}

/// The status of the agent on `connection` (its display name) at `now`.
pub fn status(f: &StatusFacts, hold: &HoldFacts, connection: &str, now: DateTime<Local>) -> Status {
    // Agent mode is on, and no agent has come yet (QA D3: it said "Agent
    // just connected" before any had): said so, never a made-up agent.
    if f.agent.is_empty() && !hold.held && f.released.is_none() {
        let (steps_label, steps_aria) = steps_words(0);
        return Status {
            tone: None,
            title: "No agent connected".into(),
            detail: format!("Agent mode is on for {connection}; an agent’s first call here connects it"),
            chip: None,
            pill: String::new(),
            show_it: false,
            rail_label: steps_label,
            rail_aria: steps_aria,
        };
    }
    let agent = if f.agent.is_empty() { "Agent" } else { f.agent.as_str() };
    let recent = f.step_times.iter().filter(|t| now.signed_duration_since(**t).num_seconds() < RAIL_SLOTS as i64 * SLOT_SECS).count();
    let (steps_label, steps_aria) = steps_words(recent);
    let step_no = f.last_step.as_ref().map(|(n, _, _)| *n);
    let with_step = |what: &str| match step_no {
        Some(n) => format!("Step {n} · {what}"),
        None => what.to_string(),
    };
    let chip = |tone, text: String| Some(AgentChip { tone, text: text.into() });

    // Released: no agent holds it until one asks again.
    if let Some((at, by)) = f.released.as_ref().filter(|_| !hold.held) {
        return Status {
            tone: None,
            title: format!("No agent holds {connection}"),
            detail: format!("You released it at {}. {by}’s next call asks again.", clock(*at)),
            chip: None,
            pill: String::new(),
            show_it: false,
            rail_label: steps_label,
            rail_aria: steps_aria,
        };
    }
    // Left but holding (the 15-minute grace).
    if let Some((left, frees)) = hold.left {
        return Status {
            tone: Some(AgentTone::Left),
            title: format!("{agent} left; it still holds {connection}"),
            detail: format!("Frees at {} unless it comes back", clock(frees)),
            chip: chip(AgentTone::Left, format!("Left · frees at {}", clock(frees))),
            pill: format!("{agent} not connected · holds {connection}"),
            show_it: false,
            rail_label: format!("Left {}", clock(left)),
            rail_aria: "No steps since it left".into(),
        };
    }
    // Run 10: it left and no longer holds the connection (its session
    // ended, e.g. a clean goodbye): "Left", never "Active".
    if let Some(at) = f.left.filter(|_| !hold.held) {
        return Status {
            tone: Some(AgentTone::Left),
            title: format!("{agent} left"),
            detail: format!("Its session ended at {}", clock(at)),
            chip: chip(AgentTone::Left, format!("Left at {}", clock(at))),
            pill: String::new(),
            show_it: false,
            rail_label: format!("Left {}", clock(at)),
            rail_aria: "No steps since it left".into(),
        };
    }
    // Waiting for the user.
    let waiting = match &f.state {
        AgentState::Waiting(what) => Some(("you", what.clone())),
        AgentState::WaitingOk(what) => Some(("your OK", what.clone())),
        AgentState::WaitingCommit(what) => Some(("your Commit", format!("Commit or Roll back in {what}"))),
        _ => None,
    };
    // Run 8: held while the user decides, the words name what is open
    // ("Waiting for you to close Preferences") on Line 2, the status bar and
    // the Agent panel alike.
    if let AgentState::Waiting(words) = &f.state
        && let Some(rest) = words.strip_prefix("Waiting for ")
    {
        let waited = f.waiting_since.map(|at| now.signed_duration_since(at).num_seconds()).unwrap_or(0);
        return Status {
            tone: Some(AgentTone::Waiting),
            title: format!("{agent} is waiting for {rest}"),
            detail: words.clone(),
            chip: chip(AgentTone::Waiting, words.clone()),
            pill: format!("{agent} is waiting for {rest} on {connection}"),
            show_it: true,
            rail_label: format!("Waiting {}", span(waited)),
            rail_aria: steps_aria,
        };
    }
    if let Some((on, what)) = waiting {
        let waited = f.waiting_since.map(|at| now.signed_duration_since(at).num_seconds()).unwrap_or(0);
        return Status {
            tone: Some(AgentTone::Waiting),
            title: format!("{agent} is waiting for {on}"),
            detail: with_step(&what),
            chip: chip(AgentTone::Waiting, "Waiting for you".into()),
            // Board LN4: the status bar says what the Commit bar says.
            pill: format!("{agent} is waiting for {} on {connection}", if on == "your Commit" { "your Commit or Roll back" } else { on }),
            show_it: true,
            rail_label: format!("Waiting {}", span(waited)),
            rail_aria: steps_aria,
        };
    }
    // Working: while a step runs, and for at least 1 s after it began.
    let working = match (&f.state, &f.working) {
        (AgentState::Working(what), _) => Some(what.clone()),
        (_, Some((at, what))) if now.signed_duration_since(*at).num_milliseconds() < WORKING_AT_LEAST_MS => Some(what.clone()),
        _ => None,
    };
    if let Some(what) = working {
        let n = step_no.unwrap_or(0);
        // The step's name when it has one ("Step 9 · Slow count"), else
        // what it does (QA D5).
        let what = f.last_name.clone().unwrap_or(what);
        return Status {
            tone: Some(AgentTone::Working),
            title: format!("{agent} is working"),
            detail: with_step(&what),
            chip: chip(AgentTone::Working, if n > 0 { format!("Working · step {n}") } else { "Working".into() }),
            pill: format!("{agent} · working on {connection}"),
            show_it: false,
            rail_label: steps_label,
            rail_aria: steps_aria,
        };
    }
    let Some((n, title, at)) = f.last_step.clone() else {
        // Connected, nothing done yet.
        return Status {
            tone: Some(AgentTone::Active),
            title: format!("{agent} just connected"),
            detail: "It hasn’t done anything yet".into(),
            chip: chip(AgentTone::Active, "Just connected".into()),
            pill: format!("{agent} · connected to {connection}"),
            show_it: false,
            rail_label: steps_label,
            rail_aria: steps_aria,
        };
    };
    let ago = now.signed_duration_since(at).num_seconds().max(0);
    if ago < ACTIVE_SECS {
        return Status {
            tone: Some(AgentTone::Active),
            title: format!("{agent} is active"),
            detail: format!("Last step {} ago · {title}", span(ago)),
            chip: chip(AgentTone::Active, format!("Active · {} ago", span(ago))),
            pill: format!("{agent} · active on {connection}"),
            show_it: false,
            rail_label: steps_label,
            rail_aria: steps_aria,
        };
    }
    let steps = if n == 1 { "1 step this session".to_string() } else { format!("{n} steps this session") };
    Status {
        tone: Some(AgentTone::Idle),
        title: format!("{agent} is idle"),
        detail: format!("No step since {} · {steps}", clock(at)),
        chip: chip(AgentTone::Idle, format!("Idle since {}", clock(at))),
        pill: format!("{agent} · idle on {connection}"),
        show_it: false,
        // Idle is a minute's quiet at least: the rail shows its older steps,
        // its label how long it has been quiet (canvas Header, Idle).
        rail_label: format!("Quiet {}", span(ago - ago % 60)),
        rail_aria: steps_aria,
    }
}

/// The hold line: "Holds Local Postgres since 14:31", or "until 15:17"
/// once its client left.
pub fn hold_line(connection: &str, since: DateTime<Local>, frees: Option<DateTime<Local>>) -> String {
    match frees {
        Some(at) => format!("Holds {connection} until {}", clock(at)),
        None => format!("Holds {connection} since {}", clock(since)),
    }
}

/// What the hold covers: "2 terminals, 1 file, a transaction open
/// (DELETE, 3 rows)". `txn`: the open transaction's verbs and rows.
pub fn hold_sub(terminals: usize, files: usize, txn: Option<(&[String], Option<u64>)>) -> String {
    let count = |n: usize, one: &str, many: &str| match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    };
    let mut parts = Vec::new();
    if terminals > 0 {
        parts.push(count(terminals, "terminal", "terminals"));
    }
    if files > 0 {
        parts.push(count(files, "file", "files"));
    }
    if let Some((verbs, rows)) = txn {
        let mut what: Vec<String> = verbs.to_vec();
        if let Some(rows) = rows {
            what.push(if rows == 1 { "1 row".into() } else { format!("{rows} rows") });
        }
        parts.push(if what.is_empty() { "a transaction open".into() } else { format!("a transaction open ({})", what.join(", ")) });
    }
    if parts.is_empty() { "Nothing open yet".into() } else { parts.join(", ") }
}

/// The distinct verbs of a transaction's writes, in order: ["DELETE"].
pub fn write_verbs(writes: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in writes {
        let verb = w.split_whitespace().next().unwrap_or_default().to_uppercase();
        if !verb.is_empty() && !out.contains(&verb) {
            out.push(verb);
        }
    }
    out
}

/// 17c: a code run on the connection, as the status reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunFacts {
    /// "c4".
    pub id: String,
    pub reason: String,
    pub steps: usize,
    /// What it waits for now ("approval", "ask_to_run", "commit").
    pub waiting: Option<&'static str>,
    pub live: bool,
    /// When it ended and the header's line for it ("Code run c4 completed
    /// at 15:02 · 7 steps", "You stopped code run c4 at 15:02 · 7 steps",
    /// "QaBot stopped code run c4 …"): shown while the agent is Active, 60 s
    /// (decision 18).
    pub ended: Option<(DateTime<Local>, String)>,
    /// It completed with steps that didn't end done: its line is in the
    /// warning tone (Phase 18 QA, bug 5).
    pub ended_warns: bool,
    /// How the ended run's chip looks when it isn't a success: in trouble,
    /// or muted when it was stopped.
    pub ended_chip: Option<AgentTone>,
}

/// Who ended a run, for its header line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunEndBy {
    Completed,
    /// Board AG (AGL9): the code returned, but some of its steps failed or
    /// didn't run; `words` counts them ("1 of 2 steps failed", "1 of 2
    /// steps not run"): "Code run c170 completed with errors · …", Danger.
    CompletedWithErrors { words: String },
    /// No step was done ("Code run c171 failed · 2 of 2 steps failed").
    Failed { words: String },
    /// The code ran to its end; the user cancelled some of its steps (Esc,
    /// Cancel): "Code run c12 completed · you stopped 1 step", never an
    /// error.
    CompletedWithCancels { words: String },
    Error,
    /// Its step threw what the user chose ("you declined step 1"): their
    /// Cancel or Esc, never an error (QA pass 2, c14).
    User(String),
    You,
    /// The agent stopped it (its registered name).
    Agent(String),
    /// The agent's client left (its registered name): not its choice to
    /// stop, never said as if it were (QA run 24).
    AgentLeft(String),
    Limit,
    Jnana,
    Released,
    /// Stopped, by a cause this build doesn't know (a later build's record).
    Stopped,
    /// The code returned while statements it started still run (QA run
    /// 24): "Code run c12 finished · statements still running in fix.sql",
    /// never "completed" while there is something to watch.
    CodeFinished { words: String },
}

/// The header's line for an ended run: who ended it, by name, when, and its
/// steps (canvas Header board, completed and stopped).
/// `steps` counts the steps that ran (QA pass 2: a stopped run's cancelled
/// step isn't one): "7 steps" once it completed, "14 steps ran" otherwise.
pub fn run_end_line(id: &str, by: &RunEndBy, at: DateTime<Local>, steps: usize) -> String {
    // AGL9: what failed is the line; no time or count after it.
    match by {
        RunEndBy::CompletedWithErrors { words } => return format!("Code run {id} completed with errors · {words}"),
        RunEndBy::Failed { words } => return format!("Code run {id} failed · {words}"),
        RunEndBy::CompletedWithCancels { words } => return format!("Code run {id} completed · {words}"),
        RunEndBy::CodeFinished { words } => return format!("Code run {id} finished at {} · {words}", clock(at)),
        _ => {}
    }
    let steps = match (by, steps) {
        (RunEndBy::Completed | RunEndBy::Error | RunEndBy::User(_), 1) => "1 step".to_string(),
        (RunEndBy::Completed | RunEndBy::Error | RunEndBy::User(_), n) => format!("{n} steps"),
        (_, 1) => "1 step ran".to_string(),
        (_, n) => format!("{n} steps ran"),
    };
    let at = clock(at);
    let what = match by {
        RunEndBy::Completed => format!("Code run {id} completed at {at}"),
        RunEndBy::CompletedWithErrors { .. } | RunEndBy::Failed { .. } | RunEndBy::CompletedWithCancels { .. } | RunEndBy::CodeFinished { .. } => unreachable!("said above"),
        RunEndBy::Error => format!("Code run {id} ended with an error at {at}"),
        RunEndBy::User(tail) => format!("Code run {id} ended at {at}: {tail}"),
        RunEndBy::You => format!("You stopped code run {id} at {at}"),
        RunEndBy::Agent(name) => format!("{name} stopped code run {id} at {at}"),
        RunEndBy::AgentLeft(name) => format!("Code run {id} stopped at {at}: {name} left"),
        RunEndBy::Stopped => format!("Code run {id} stopped at {at}"),
        RunEndBy::Limit => format!("Code run {id} stopped at a limit at {at}"),
        RunEndBy::Jnana => format!("Jnana stopped code run {id} at {at}"),
        RunEndBy::Released => format!("Code run {id} ended at {at}: you released the connection"),
    };
    format!("{what} · {steps}")
}

/// The agent's status with its code run on top (decision 6): Running code
/// holds for the whole run, between steps too; Waiting for you takes
/// priority while one of its cards or handed statements is open; after
/// Stop the agent stays Active for 60 s with "You stopped code run c4".
pub fn with_code_run(mut st: Status, run: &RunFacts, agent: &str, connection: &str, now: DateTime<Local>) -> Status {
    let steps = if run.steps == 1 { "1 step".to_string() } else { format!("{} steps", run.steps) };
    let chip = |tone, text: String| Some(AgentChip { tone, text: text.into() });
    // Run 10: a step held while the user decides keeps the hold's words
    // ("… is waiting for you to close Preferences") over "running code".
    if run.live && st.tone == Some(AgentTone::Waiting) && st.detail.starts_with("Waiting for ") {
        if !st.pill.ends_with("code run") {
            st.pill = format!("{} · code run", st.pill);
        }
        return st;
    }
    if run.live {
        match run.waiting {
            Some(what) => {
                let title = if what == "ask_to_run" { "Waiting for you · code run" } else if what == "commit" { "Waiting for your Commit" } else { "Waiting for your OK · code run" };
                st.tone = Some(AgentTone::Waiting);
                st.title = title.into();
                st.detail = format!("Code run {}: {}", run.id, run.reason);
                st.chip = chip(AgentTone::Waiting, title.into());
                st.pill = format!("{agent} · waiting for you on {connection} · code run");
                st.show_it = true;
            }
            None => {
                st.tone = Some(AgentTone::Working);
                st.title = format!("{agent} is running code");
                st.detail = if run.reason.trim().is_empty() { format!("Step {}", run.steps) } else { format!("Step {} · {}", run.steps, run.reason) };
                st.chip = chip(AgentTone::Working, format!("Running code · {steps}"));
                st.pill = format!("{agent} · running code on {connection} · {steps}");
                st.show_it = false;
            }
        }
    } else if let Some((at, line)) = &run.ended
        && now.signed_duration_since(*at).num_seconds() < ACTIVE_SECS
        // QA Run 12 (defect 6): never over a release ("Released at"), a
        // leave or a lost connection: only a live agent is "active".
        && matches!(st.tone, Some(AgentTone::Active | AgentTone::Idle))
    {
        st.tone = Some(AgentTone::Active);
        st.title = format!("{agent} is active");
        st.detail = line.clone();
        // The chip keeps the short form ("You stopped code run c4").
        let short = line.split(" at ").next().unwrap_or(line).to_string();
        st.chip = chip(run.ended_chip.unwrap_or(AgentTone::Active), short);
        st.pill = format!("{agent} · active on {connection}");
    }
    st
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    fn at(h: u32, m: u32, s: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 9, h, m, s).unwrap()
    }

    /// QA D3: before any agent came, it says so; never "Agent just
    /// connected".
    #[test]
    fn before_any_agent_it_says_none_is_connected() {
        let s = status(&StatusFacts::default(), &HoldFacts::default(), "Shop", at(15, 0, 0));
        assert_eq!((s.title.as_str(), s.tone, s.chip.is_none(), s.pill.as_str()), ("No agent connected", None, true, ""));
        let came = StatusFacts { agent: "Claude Code".into(), ..Default::default() };
        assert_eq!(status(&came, &HoldFacts::default(), "Shop", at(15, 0, 0)).title, "Claude Code just connected");
    }

    fn facts(state: AgentState, steps: &[DateTime<Local>]) -> StatusFacts {
        StatusFacts {
            agent: "Claude Code".into(),
            state,
            last_step: steps.last().map(|t| (steps.len() as u32, "Ran statement 2 of retest.sql".into(), *t)),
            step_times: steps.to_vec(),
            ..Default::default()
        }
    }

    #[test]
    fn a_held_agent_names_what_is_open() {
        let f = facts(AgentState::Waiting("Waiting for you to close Preferences".into()), &[at(15, 0, 0)]);
        let s = status(&f, &HoldFacts { held: true, left: None }, "Shop", at(15, 0, 5));
        assert_eq!(s.title, "Claude Code is waiting for you to close Preferences");
        assert_eq!(s.pill, "Claude Code is waiting for you to close Preferences on Shop");
        assert_eq!(s.chip.unwrap().text.as_ref(), "Waiting for you to close Preferences");
    }

    /// Run 10: after a clean goodbye the header says Left, not Active, even
    /// right after a code run ended.
    #[test]
    fn an_agent_that_left_is_left_not_active() {
        let mut f = facts(AgentState::Idle, &[at(15, 0, 0)]);
        f.left = Some(at(15, 0, 2));
        let s = status(&f, &HoldFacts::default(), "Shop", at(15, 0, 3));
        assert_eq!((s.tone, s.title.as_str()), (Some(AgentTone::Left), "Claude Code left"));
        let run = RunFacts { id: "c4".into(), reason: "Check".into(), steps: 1, waiting: None, live: false, ended: Some((at(15, 0, 1), "Code run c4 completed".into())), ended_warns: false, ended_chip: None };
        assert_eq!(with_code_run(s, &run, "Qa30Bot", "Shop", at(15, 0, 3)).tone, Some(AgentTone::Left));
    }

    /// Run 10: a code run's held step shows the hold's words, not "running code".
    #[test]
    fn a_held_code_run_step_says_what_it_waits_for() {
        let f = facts(AgentState::Waiting("Waiting for you to close Preferences".into()), &[at(15, 0, 0)]);
        let base = status(&f, &HoldFacts { held: true, left: None }, "Shop", at(15, 0, 5));
        let run = RunFacts { id: "c4".into(), reason: "Check".into(), steps: 1, waiting: None, live: true, ended: None, ended_warns: false, ended_chip: None };
        let s = with_code_run(base, &run, "Qa30Bot", "Shop", at(15, 0, 5));
        assert_eq!(s.tone, Some(AgentTone::Waiting));
        assert_eq!(s.chip.unwrap().text.as_ref(), "Waiting for you to close Preferences");
        assert_eq!(s.pill, "Claude Code is waiting for you to close Preferences on Shop · code run");
    }

    #[test]
    fn a_fast_step_shows_working_for_a_second_then_active() {
        let start = at(15, 0, 0);
        let mut f = facts(AgentState::Idle, &[start]);
        f.working = Some((start, "Running statement 3 of retest.sql".into()));
        let held = HoldFacts { held: true, left: None };
        let s = status(&f, &held, "Local Postgres", start + chrono::Duration::milliseconds(400));
        assert_eq!(s.title, "Claude Code is working");
        assert_eq!(s.detail, "Step 1 · Running statement 3 of retest.sql");
        assert_eq!(s.chip.unwrap().text.as_ref(), "Working · step 1");
        // QA D5: a named step says its name, not "Running a statement".
        let named = StatusFacts { last_name: Some("Slow count".into()), ..f.clone() };
        assert_eq!(status(&named, &held, "Local Postgres", start + chrono::Duration::milliseconds(400)).detail, "Step 1 · Slow count");
        let s = status(&f, &held, "Local Postgres", start + chrono::Duration::seconds(4));
        assert_eq!(s.title, "Claude Code is active");
        assert_eq!(s.detail, "Last step 4 s ago · Ran statement 2 of retest.sql");
        assert_eq!(s.chip.unwrap().text.as_ref(), "Active · 4 s ago");
        assert_eq!(s.pill, "Claude Code · active on Local Postgres");
    }

    /// QA round 2 (canvas Header): the header names the agent while it runs
    /// code and after, and says who ended the run, by name.
    #[test]
    fn a_code_run_header_names_the_agent_and_who_ended_it() {
        let base = status(&facts(AgentState::Idle, &[at(15, 0, 0)]), &HoldFacts { held: true, left: None }, "Shop", at(15, 0, 1));
        let mut run = RunFacts { id: "c4".into(), reason: "Check sizes".into(), steps: 3, waiting: None, live: true, ended: None, ended_warns: false, ended_chip: None };
        let s = with_code_run(base.clone(), &run, "RaviBot", "Shop", at(15, 0, 1));
        assert_eq!((s.title.as_str(), s.detail.as_str()), ("RaviBot is running code", "Step 3 · Check sizes"));
        run.live = false;
        run.ended = Some((at(15, 2, 0), run_end_line("c4", &RunEndBy::Completed, at(15, 2, 0), 3)));
        let s = with_code_run(base.clone(), &run, "RaviBot", "Shop", at(15, 2, 10));
        assert_eq!((s.title.as_str(), s.detail.as_str()), ("RaviBot is active", "Code run c4 completed at 15:02 · 3 steps"));
        assert_eq!(s.chip.map(|c| c.tone), Some(AgentTone::Active));
        // A run that didn't all succeed is never a success chip.
        run.ended_chip = Some(AgentTone::Trouble);
        let s = with_code_run(base.clone(), &run, "RaviBot", "Shop", at(15, 2, 10));
        assert_eq!(s.chip.map(|c| c.tone), Some(AgentTone::Trouble));
        run.ended_chip = None;
        assert_eq!(run_end_line("c12", &RunEndBy::You, at(15, 2, 0), 1), "You stopped code run c12 at 15:02 · 1 step ran");
        assert_eq!(run_end_line("c12", &RunEndBy::Agent("QaBot".into()), at(15, 2, 0), 14), "QaBot stopped code run c12 at 15:02 · 14 steps ran");
        // Board AG (AGL9): what failed is the line.
        assert_eq!(run_end_line("c170", &RunEndBy::CompletedWithErrors { words: "1 of 2 steps failed".into() }, at(15, 2, 0), 2), "Code run c170 completed with errors · 1 of 2 steps failed");
        assert_eq!(run_end_line("c171", &RunEndBy::Failed { words: "2 of 2 steps failed".into() }, at(15, 2, 0), 2), "Code run c171 failed · 2 of 2 steps failed");
        // The user's own cancel: never an error.
        assert_eq!(run_end_line("c172", &RunEndBy::CompletedWithCancels { words: "you stopped 1 step".into() }, at(15, 2, 0), 2), "Code run c172 completed · you stopped 1 step");
        assert_eq!(run_end_line("c169", &RunEndBy::Completed, at(17, 13, 0), 1), "Code run c169 completed at 17:13 · 1 step");
        // A minute on, the run no longer leads the header.
        assert_ne!(with_code_run(base, &run, "RaviBot", "Shop", at(15, 3, 30)).detail, run.ended.as_ref().unwrap().1);
    }

    #[test]
    fn quiet_for_a_minute_is_idle_since_the_last_step() {
        let f = facts(AgentState::Idle, &[at(15, 1, 0), at(15, 2, 0)]);
        let s = status(&f, &HoldFacts { held: true, left: None }, "Local Postgres", at(15, 8, 10));
        assert_eq!(s.title, "Claude Code is idle");
        assert_eq!(s.detail, "No step since 15:02 · 2 steps this session");
        assert_eq!(s.chip.unwrap().text.as_ref(), "Idle since 15:02");
        assert_eq!(s.rail_label, "Quiet 6 min");
    }

    #[test]
    fn waiting_offers_show_it_and_says_how_long() {
        let mut f = facts(AgentState::WaitingCommit("retest.sql".into()), &[at(15, 0, 0)]);
        f.waiting_since = Some(at(15, 0, 0));
        let s = status(&f, &HoldFacts { held: true, left: None }, "Local Postgres", at(15, 1, 10));
        assert!(s.show_it);
        assert_eq!(s.title, "Claude Code is waiting for your Commit");
        assert_eq!(s.pill, "Claude Code is waiting for your Commit or Roll back on Local Postgres");
        assert_eq!(s.rail_label, "Waiting 1 min 10 s");
    }

    #[test]
    fn left_but_holding_says_when_it_frees() {
        let f = facts(AgentState::Idle, &[at(14, 58, 0)]);
        let s = status(&f, &HoldFacts { held: true, left: Some((at(14, 59, 0), at(15, 14, 0))) }, "Local Postgres", at(15, 2, 0));
        assert_eq!(s.detail, "Frees at 15:14 unless it comes back");
        assert_eq!(s.chip.unwrap().text.as_ref(), "Left · frees at 15:14");
        assert_eq!(s.pill, "Claude Code not connected · holds Local Postgres");
    }

    #[test]
    fn released_says_no_agent_holds_it() {
        let mut f = facts(AgentState::Idle, &[at(15, 0, 0)]);
        f.released = Some((at(15, 20, 0), "Claude Code".into()));
        let s = status(&f, &HoldFacts::default(), "Local Postgres", at(15, 21, 0));
        assert_eq!(s.title, "No agent holds Local Postgres");
        assert_eq!(s.detail, "You released it at 15:20. Claude Code’s next call asks again.");
        assert!(s.chip.is_none() && s.tone.is_none());
        // QA Run 12 (defect 6): a code run that ended a moment ago never
        // makes a released connection's agent "Active" again.
        let run = RunFacts { id: "c4".into(), reason: "Check".into(), steps: 1, waiting: None, live: false, ended: Some((at(15, 20, 50), "Code run c4 completed".into())), ended_warns: false, ended_chip: None };
        let s = with_code_run(s, &run, "Claude Code", "Local Postgres", at(15, 21, 0));
        assert!(s.tone.is_none(), "released: no live agent");
    }

    #[test]
    fn the_rail_counts_steps_per_twenty_seconds_over_ten_minutes_newest_right() {
        let now = at(15, 0, 0);
        let ago = |s: i64| now - chrono::Duration::seconds(s);
        let slots = rail(&[ago(3), ago(5), ago(25), ago(6 * 60), ago(11 * 60)], now);
        assert_eq!(slots[RAIL_SLOTS - 1], 2);
        assert_eq!(slots[RAIL_SLOTS - 2], 1);
        assert_eq!(slots[RAIL_SLOTS - 19], 1, "6 minutes ago is still on the rail");
        assert_eq!(slots.iter().map(|n| *n as usize).sum::<usize>(), 4, "11 minutes ago is off it");
        let f = facts(AgentState::Idle, &[ago(30), ago(10)]);
        let s = status(&f, &HoldFacts { held: true, left: None }, "Shop", now);
        assert_eq!((s.rail_label.as_str(), s.rail_aria.as_str()), ("2 steps in 10 min", "2 steps in 10 minutes"));
    }

    #[test]
    fn each_step_falls_in_one_slot_as_the_rail_counts_it() {
        let now = at(15, 0, 0);
        let ago = |s: i64| now - chrono::Duration::seconds(s);
        let slots = rail(&[ago(25), ago(35)], now);
        let picked = RAIL_SLOTS - 2;
        assert_eq!(slots[picked], 2);
        assert_eq!((slot_of(now, ago(25)), slot_of(now, ago(35)), slot_of(now, ago(5))), (Some(picked), Some(picked), Some(RAIL_SLOTS - 1)));
        assert_eq!(slot_of(now, ago(11 * 60)), None, "off the rail");
        let later = now + chrono::Duration::seconds(45);
        assert_eq!(slot_of(later, ago(25)), Some(picked - 2), "the rail moves left as time goes");
    }

    #[test]
    fn the_hold_line_lists_what_becomes_yours() {
        let verbs = write_verbs(&["delete from jnana_q where id > 1".into()]);
        assert_eq!(hold_sub(2, 1, Some((&verbs, Some(3)))), "2 terminals, 1 file, a transaction open (DELETE, 3 rows)");
        assert_eq!(hold_sub(1, 0, None), "1 terminal");
        assert_eq!(hold_line("Local Postgres", at(14, 31, 0), None), "Holds Local Postgres since 14:31");
    }
}
