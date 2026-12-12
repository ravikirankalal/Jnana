//! The Agent page's log (canvas "Jnana: agent activity", approved 11 Dec
//! 2026): what each entry says and how it looks ([`view`]), how entries
//! fall into their agent's threads with a break after 10 quiet minutes
//! ([`layout`]), and the tabs All · Needs you · Changes · Problems with
//! their counts ([`Filter`], [`counts`]). Pure: the workspace reads the
//! record (`AgentSteps`, the blocks, the tabs) into [`Line`]s and draws
//! the [`Item`]s with the design system's EventRow, RailHead and divider.

use chrono::{DateTime, Local};
use jnana_ui::{AppIcon, DiffLine, Tone};

/// An edit's lines shown under its entry before "N more lines".
pub const DIFF_LINES: usize = 8;

/// An edit_file answer's lines as a diff: what it replaced (removed, with
/// its old numbers from `start_line`), then what the file has there now (added, numbered from
/// `start_line`). `None` for any other answer.
pub fn edit_diff(answer: &serde_json::Value) -> Option<(Vec<DiffLine>, usize)> {
    let start = answer.get("start_line")?.as_u64()? as u32;
    let written = answer.get("written")?.as_str()?;
    let replaced = answer.get("replaced").and_then(serde_json::Value::as_str).unwrap_or_default();
    // Removed lines carry their old numbers (they began at `start` too).
    let mut lines: Vec<DiffLine> = replaced.lines().enumerate().map(|(i, l)| DiffLine::removed_at(start + i as u32, l.to_string())).collect();
    lines.extend(written.lines().enumerate().map(|(i, l)| DiffLine::added(start + i as u32, l.to_string())));
    if lines.is_empty() {
        return None;
    }
    let more = lines.len().saturating_sub(DIFF_LINES);
    lines.truncate(DIFF_LINES);
    Some((lines, more))
}

/// Quiet this long between two entries: a "12 min later" break.
pub const BREAK_SECS: i64 = 10 * 60;

/// Who an entry is by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    /// An agent, by its name.
    Agent(String),
    You,
    /// Jnana, for the agent (an automatic COMMIT or rollback, a merge note).
    Jnana,
}

/// Where it happened: "Terminal 2 · block 6 ›", "refunds.sql ›".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub icon: AppIcon,
    pub label: String,
    pub detail: Option<String>,
}

/// What the record says about one entry, read once.
#[derive(Clone, Debug)]
pub struct Facts {
    pub who: Who,
    pub step: Option<u32>,
    /// The agent's reason.
    pub reason: String,
    pub title: String,
    /// The query's name, for a step that runs or hands over SQL.
    pub name: Option<String>,
    /// "dry run", "explain", "waiting", "approved".
    pub tag: Option<String>,
    /// Its outcome word: the entry's, else its block's ("done", "error",
    /// "UPDATE 3", "declined"…); empty when none.
    pub outcome: String,
    /// Its SQL changes data (INSERT, UPDATE, DELETE, DDL…).
    pub writes: bool,
    pub place: Option<Place>,
    /// The statements a step on a file touched: (name, SQL).
    pub queries: Vec<(String, String)>,
    /// How many times in a row (folded reads).
    pub repeat: u32,
    /// What the agent was told: the line under it, the exact answer (JSON
    /// text), and whether it failed.
    pub told: Option<(String, String, bool)>,
    /// Where the user is waited for ("Terminal 2"), while it waits.
    pub waiting_in: Option<String>,
    /// When the entry was made, "16:41:18": the user's stamps say it ("You
    /// allowed it at 16:41:18, in Terminal 2."). Empty: unknown.
    pub clock: String,
}

/// The tag of a write the user was asked to run on the card and didn't
/// (Don't run, or no answer): "asked you to run “…”".
pub const ASKED: &str = "asked";
/// The title of a wait_transaction step that waits for the user.
pub const WAITS_FOR_COMMIT: &str = "Waiting for your Commit or Roll back";

/// Which tab an entry also shows under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Plain,
    /// Waits for the user: Needs you.
    Waiting,
    /// Changed data or a file: Changes.
    Change,
    /// Failed, refused or not sent: Problems.
    Problem,
}

/// One fact row: label, value, tone, whether the value is code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub label: String,
    pub value: String,
    pub tone: Tone,
    pub mono: bool,
}

/// What an entry shows (EventRow's slots).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub icon: AppIcon,
    pub tone: Tone,
    pub text: String,
    pub place: Option<Place>,
    pub sentence: Option<String>,
    /// What it asked, quoted once ("“Should I also archive…?”").
    pub quote: Option<String>,
    pub stamp: Option<String>,
    pub facts: Vec<Fact>,
    pub pointer: Option<String>,
    /// The exact answer, one (key, value) per field.
    pub answer: Vec<(String, String)>,
    /// 17k: the exact answer as it was sent, drawn as plain facts
    /// (AnswerFacts); `None` while nothing opens.
    pub told: Option<serde_json::Value>,
    /// 17l: an edit_file entry's lines (LineDiff), folded to [`DIFF_LINES`],
    /// with how many more there are.
    pub diff: Option<(Vec<DiffLine>, usize)>,
    pub compact: bool,
    pub kind: Kind,
}

/// One entry of the log: its index in the record, who, when, and what
/// it shows.
#[derive(Clone, Debug)]
pub struct Line {
    pub ix: usize,
    pub who: Who,
    pub step: Option<u32>,
    pub reason: String,
    pub at: DateTime<Local>,
    /// Agent mode on or off, an agent connected, stopped or left: always
    /// on its own, never in a thread.
    pub presence: bool,
    pub view: View,
}

impl Line {
    pub fn new(ix: usize, at: DateTime<Local>, facts: Facts) -> Self {
        let view = view(&facts);
        let presence = facts.tag.as_deref() == Some(PRESENCE);
        Line { ix, who: facts.who, step: facts.step, reason: facts.reason, at, presence, view }
    }
}

/// The tags of presence lines and folded reads (as `agent_steps` records
/// them).
pub use crate::agent_steps::{PRESENCE, READ};

/// "", " twice", " 3 times".
fn times(n: u32) -> String {
    match n {
        0 | 1 => String::new(),
        2 => " twice".into(),
        n => format!(" {n} times"),
    }
}

/// A tab as the log names it: an agent's terminal is titled "Claude Code ·
/// Terminal 2", and the agent leads the line already, so "Terminal 2"
/// (QA D4: "opened Claude Code · Terminal 2").
pub fn tab_label(title: &str, agent: &str) -> String {
    match title.strip_prefix(agent).and_then(|rest| rest.strip_prefix(" · ")) {
        Some(rest) if !agent.is_empty() && !rest.is_empty() => rest.to_string(),
        _ => title.to_string(),
    }
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "Opened Terminal 2" → "opened Terminal 2" (the actor leads the line);
/// a word in capitals (SQL, a name) stays.
fn lead_lower(s: &str) -> String {
    let mut c = s.chars();
    match (c.next(), c.clone().next()) {
        (Some(f), Some(n)) if f.is_uppercase() && n.is_lowercase() => f.to_lowercase().chain(c).collect(),
        _ => s.to_string(),
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// The exact answer as its lines: `"status":` `"error",` (the last
/// without its comma). Not JSON: one line as it is.
pub fn answer_lines(answer: &str) -> Vec<(String, String)> {
    let Ok(serde_json::Value::Object(fields)) = serde_json::from_str::<serde_json::Value>(answer) else { return vec![(String::new(), answer.to_string())] };
    let n = fields.len();
    fields.iter().enumerate().map(|(i, (k, v))| (format!("{}:", serde_json::Value::from(k.as_str())), format!("{v}{}", if i + 1 < n { "," } else { "" }))).collect()
}

/// What an entry says and how it looks.
pub fn view(f: &Facts) -> View {
    let outcome = f.outcome.trim().to_lowercase();
    let tag = f.tag.as_deref().unwrap_or_default();
    // A wait for the user's Commit waits until it has an outcome (QA D6b):
    // it points to where, and has no answer yet. (Agents' questions left
    // Jnana in 17-0: there is no question entry.)
    let waits_commit = f.title == WAITS_FOR_COMMIT;
    let waiting = tag == "waiting" || (waits_commit && outcome.is_empty());
    let presence = tag == PRESENCE;
    let read = tag == READ;
    let asked = tag == ASKED;
    // Refused, or never sent: what didn't run says so ("Not run: read
    // only"), never a result.
    let not_run = outcome.starts_with("not run");
    let failed = matches!(outcome.as_str(), "error" | "not sent") || f.told.as_ref().is_some_and(|t| t.2);
    let text = match &f.name {
        // Asked on the card, and it didn't run (QA D8).
        Some(name) if asked || outcome == "declined" => format!("asked you to run “{name}”"),
        Some(name) if not_run => format!("was refused “{name}”"),
        // Cancelled on Jnana's question or stopped while running: it never
        // "ran" (Phase 18 QA, bug 1).
        Some(name) if matches!(outcome.as_str(), "stopped" | "cancelled") && !matches!(tag, "dry run" | "explain") => format!("was stopped “{name}”"),
        Some(name) => match tag {
            "dry run" => format!("dry-ran “{name}”"),
            "explain" => format!("explained “{name}”"),
            "waiting" => format!("asks you to run “{name}”"),
            // Still going: never "ran" before it ended (QA D5).
            _ if outcome == "running" => format!("is running “{name}”"),
            _ => format!("ran “{name}”"),
        },
        None if asked => "asked you to run a statement".into(),
        None if waits_commit => (if waiting { "waits for your Commit or Roll back" } else { "waited for your Commit or Roll back" }).into(),
        None if read => format!("read{}{}", f.place.as_ref().map(|p| format!(" {}", p.label)).unwrap_or_default(), times(f.repeat)),
        None if not_run && f.title == "Was refused" => match &f.place {
            Some(p) => format!("was refused in {}", p.label),
            None => "was refused".into(),
        },
        // A run with no name (from before names): its SQL is in its block,
        // where the place leads.
        None if f.queries.is_empty() && f.place.as_ref().is_some_and(|p| p.detail.is_some()) && f.title.trim_start().chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && looks_like_sql(&f.title) => "ran a statement".to_string(),
        None => {
            let title = one_line(&f.title);
            let title = match &f.who {
                Who::You => title.strip_prefix("You ").map(str::to_string).unwrap_or(title),
                // Its own terminal's title names it again ("Opened Claude
                // Code · Terminal 2"): once is enough.
                Who::Agent(name) => title.strip_prefix(&format!("{name} ")).map(str::to_string).unwrap_or(title).replace(&format!("{name} · "), ""),
                Who::Jnana => title.strip_prefix("Jnana ").map(str::to_string).unwrap_or(title),
            };
            lead_lower(&title)
        }
    };
    let (icon, tone) = if waiting {
        (AppIcon::Lasts, Tone::Warning)
    } else if failed {
        (AppIcon::Error, Tone::Danger)
    } else if not_run {
        (AppIcon::Refused, Tone::Warning)
    } else if read {
        (AppIcon::Watch, Tone::Muted)
    } else if presence {
        match text.as_str() {
            "turned agent mode on" | "connected" => (if text == "connected" { AppIcon::Connections } else { AppIcon::Power }, Tone::Success),
            "turned agent mode off" => (AppIcon::Power, Tone::Muted),
            "stopped" => (AppIcon::Stop, Tone::Muted),
            _ => (AppIcon::Left, Tone::Muted),
        }
    } else if outcome.starts_with("rolled back") {
        (AppIcon::RolledBack, Tone::Warning)
    } else {
        match outcome.as_str() {
            "merged" => (AppIcon::Merged, Tone::Muted),
            "committed automatically" => (AppIcon::Database, Tone::Success),
            "refused" => (AppIcon::Refused, Tone::Warning),
            "declined" | "not now" => (AppIcon::Refused, Tone::Muted),
            "stopped" | "cancelled" => (AppIcon::Stop, Tone::Muted),
            "released" => (AppIcon::Release, Tone::Muted),
            "turned on" => (AppIcon::Power, Tone::Success),
            "running" => (AppIcon::Run, Tone::Agent),
            _ => match tag {
                "dry run" => (AppIcon::DryRun, Tone::Agent),
                "explain" => (AppIcon::Explain, Tone::Agent),
                _ => match &f.who {
                    Who::Jnana => (AppIcon::Database, Tone::Muted),
                    Who::You => (AppIcon::You, Tone::Normal),
                    Who::Agent(_) if f.name.is_some() || f.place.as_ref().is_some_and(|p| p.detail.is_some()) => (AppIcon::Success, Tone::Success),
                    Who::Agent(_) => (AppIcon::Agent, Tone::Agent),
                },
            },
        }
    };
    // When and where the user did it, when known (QA D10): "You allowed it
    // at 16:41:18, in Terminal 2."
    let at = if f.clock.is_empty() { String::new() } else { format!(" at {}", f.clock) };
    let place = f.place.as_ref().map(|p| p.label.clone()).or_else(|| f.waiting_in.clone());
    let stamp = match (tag, outcome.as_str()) {
        ("approved", _) => Some(match &place {
            Some(p) if !at.is_empty() => format!("You allowed it{at}, in {p}."),
            _ => format!("You allowed it{at}."),
        }),
        ("Always allowed by you", _) => Some("Ran at once, because you always allow it here.".to_string()),
        (_, "declined") => Some(format!("You chose Don’t allow{at}.")),
        (ASKED, o) if o.contains("no answer") => Some("You didn’t answer in 10 minutes.".to_string()),
        (_, "not now") => Some("You chose Not now.".to_string()),
        (_, "turned on") => Some("You turned agent mode on.".to_string()),
        // Presence that wasn't the user's doing says why ("At once, because
        // you always allow …").
        _ if presence && !f.reason.is_empty() => Some(f.reason.clone()),
        _ => None,
    };
    let mut facts: Vec<Fact> = f.queries.iter().map(|(label, sql)| Fact { label: label.clone(), value: one_line(sql), tone: Tone::Normal, mono: true }).collect();
    let quiet_outcome = outcome.is_empty() || matches!(outcome.as_str(), "done" | "running" | "released" | "turned on" | "not now" | "merged") || waiting;
    if outcome == "declined" {
        facts.push(Fact { label: "Result".into(), value: "Not run: you declined".into(), tone: Tone::Normal, mono: false });
    } else if !quiet_outcome {
        let tone = match outcome.as_str() {
            "error" | "not sent" => Tone::Danger,
            "refused" | "still open" => Tone::Warning,
            o if o.starts_with("not run") || o.starts_with("rolled back") => Tone::Warning,
            "committed" | "committed automatically" | "connected" => Tone::Success,
            _ => Tone::Normal,
        };
        facts.push(Fact { label: "Result".into(), value: capital(&f.outcome), tone, mono: false });
    }
    let pointer = waiting.then(|| match (&f.name, &f.waiting_in) {
        (_, Some(at)) if waits_commit => format!("Commit or Roll back in {at}"),
        (Some(_), Some(at)) => format!("Run it from your prompt in {at}"),
        (None, Some(at)) => format!("Waiting for you in {at}"),
        (_, None) => "Waiting for you".to_string(),
    });
    // Nothing quotes an agent's question any more (17-0).
    let quote = None;
    let compact = (matches!(f.who, Who::You) && outcome == "released") || read || (presence && stamp.is_none());
    let kind = if pointer.is_some() {
        Kind::Waiting
    } else if failed || not_run || outcome == "refused" {
        Kind::Problem
    } else if (f.writes && !matches!(tag, "dry run" | "explain") && !matches!(outcome.as_str(), "declined" | "not now" | "stopped"))
        || outcome.starts_with("rolled back")
        || outcome == "committed automatically"
        || ["Edited", "Saved", "Committed"].iter().any(|w| f.title.starts_with(w))
    {
        Kind::Change
    } else {
        Kind::Plain
    };
    View {
        icon,
        tone,
        text,
        place: f.place.clone(),
        sentence: f.told.as_ref().map(|t| t.0.clone()).filter(|s| !s.is_empty()),
        quote,
        stamp,
        facts,
        // Nothing to open while it waits on the user (one prompt only; QA
        // D6b: on no waiting entry, selected or not).
        answer: if pointer.is_some() { Vec::new() } else { f.told.as_ref().map(|t| answer_lines(&t.1)).unwrap_or_default() },
        told: if pointer.is_some() {
            None
        } else {
            f.told.as_ref().filter(|t| !answer_lines(&t.1).is_empty()).map(|t| serde_json::from_str(&t.1).unwrap_or_else(|_| serde_json::Value::String(t.1.clone())))
        },
        diff: f.told.as_ref().filter(|t| !t.2).and_then(|t| serde_json::from_str(&t.1).ok()).and_then(|v| edit_diff(&v)),
        pointer,
        compact,
        kind,
    }
}

/// Whether text is a statement (its first word an SQL verb).
fn looks_like_sql(s: &str) -> bool {
    let word = s.split_whitespace().next().unwrap_or_default().to_uppercase();
    matches!(
        word.as_str(),
        "SELECT" | "WITH" | "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "BEGIN" | "COMMIT" | "ROLLBACK" | "EXPLAIN" | "SHOW" | "SET" | "CALL" | "GRANT" | "REVOKE" | "VALUES" | "TABLE"
    )
}

/// The log's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    NeedsYou,
    Changes,
    Problems,
}

impl Filter {
    pub const ALL: [Filter; 4] = [Filter::All, Filter::NeedsYou, Filter::Changes, Filter::Problems];

    pub fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::NeedsYou => "Needs you",
            Filter::Changes => "Changes",
            Filter::Problems => "Problems",
        }
    }

    pub fn keeps(self, view: &View) -> bool {
        match self {
            Filter::All => true,
            Filter::NeedsYou => view.kind == Kind::Waiting,
            Filter::Changes => view.kind == Kind::Change,
            Filter::Problems => view.kind == Kind::Problem,
        }
    }
}

/// Each tab's count, in [`Filter::ALL`] order.
pub fn counts(lines: &[Line]) -> [usize; 4] {
    Filter::ALL.map(|f| lines.iter().filter(|l| f.keeps(&l.view)).count())
}

/// What the log draws, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// A thread's head: the agent, its steps and time, why.
    Head { actor: String, meta: String, why: String },
    /// "12 min later".
    Break(String),
    /// Entry `ix` of the record; on its thread's line (`rail`), the last
    /// of it (`end`); its own reason when it isn't the thread's (`why`,
    /// "Why: “…”").
    Entry { ix: usize, rail: bool, end: bool, why: Option<String> },
}

/// "12 min later", "1 h later", "2 h 5 min later".
pub fn later(secs: i64) -> String {
    let min = secs / 60;
    match (min / 60, min % 60) {
        (0, m) => format!("{m} min later"),
        (h, 0) => format!("{h} h later"),
        (h, m) => format!("{h} h {m} min later"),
    }
}

struct Thread<'a> {
    agent: String,
    why: String,
    lines: Vec<&'a Line>,
}

impl Thread<'_> {
    fn flush(self, out: &mut Vec<Item>) {
        let steps: Vec<u32> = self.lines.iter().filter_map(|l| l.step).collect();
        let at = self.lines.first().map(|l| l.at.format("%H:%M").to_string()).unwrap_or_default();
        let meta = match (steps.iter().min(), steps.iter().max()) {
            (Some(a), Some(b)) if a != b => format!("steps {a}–{b} · {at}"),
            (Some(a), _) => format!("step {a} · {at}"),
            _ => at,
        };
        let why_words = |why: &str| format!("Why: “{why}”");
        let head_why = if self.why.is_empty() { String::new() } else { why_words(&self.why) };
        out.push(Item::Head { actor: self.agent, meta, why: head_why });
        let n = self.lines.len();
        let own = |l: &Line| (l.step.is_some() && !l.reason.is_empty() && l.reason != self.why).then(|| why_words(&l.reason));
        out.extend(self.lines.iter().enumerate().map(|(i, l)| Item::Entry { ix: l.ix, rail: true, end: i + 1 == n, why: own(l) }));
    }
}

/// The log under `filter`: each agent's steps on its thread (a new
/// thread only when another actor comes, you or another agent, or after a
/// break; agents send a reason with every call, so a new reason is not a
/// new thread: the head says the first, a step with another says its
/// own), Jnana's lines for the agent and the agent's own lines that aren't
/// steps (its refusals, its reads) on its thread, presence and everything
/// else on its own; a break after 10 quiet minutes.
pub fn layout(lines: &[Line], filter: Filter) -> Vec<Item> {
    let mut out = Vec::new();
    let mut thread: Option<Thread> = None;
    let mut prev: Option<DateTime<Local>> = None;
    for l in lines.iter().filter(|l| filter.keeps(&l.view)) {
        if let Some(p) = prev {
            let quiet = l.at.signed_duration_since(p).num_seconds();
            if quiet >= BREAK_SECS {
                if let Some(t) = thread.take() {
                    t.flush(&mut out);
                }
                out.push(Item::Break(later(quiet)));
            }
        }
        prev = Some(l.at);
        let threads_agent = thread.as_ref().map(|t| t.agent.clone());
        match (&l.who, l.step) {
            _ if l.presence => {
                if let Some(t) = thread.take() {
                    t.flush(&mut out);
                }
                out.push(Item::Entry { ix: l.ix, rail: false, end: false, why: None });
            }
            // Not a step (a refusal, its reads) of the thread's agent: on
            // its thread.
            (Who::Agent(name), None) if threads_agent.as_ref() == Some(name) => {
                if let Some(t) = thread.as_mut() {
                    t.lines.push(l);
                }
            }
            (Who::Agent(name), Some(_)) => {
                let same = thread.as_ref().is_some_and(|t| t.agent == *name);
                if !same {
                    if let Some(t) = thread.take() {
                        t.flush(&mut out);
                    }
                    thread = Some(Thread { agent: name.clone(), why: String::new(), lines: Vec::new() });
                }
                if let Some(t) = thread.as_mut() {
                    if t.why.is_empty() {
                        t.why = l.reason.clone();
                    }
                    t.lines.push(l);
                }
            }
            (Who::Jnana, _) if thread.is_some() => {
                if let Some(t) = thread.as_mut() {
                    t.lines.push(l);
                }
            }
            _ => {
                if let Some(t) = thread.take() {
                    t.flush(&mut out);
                }
                out.push(Item::Entry { ix: l.ix, rail: false, end: false, why: None });
            }
        }
    }
    if let Some(t) = thread.take() {
        t.flush(&mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    fn at(h: u32, m: u32, s: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 11, h, m, s).unwrap()
    }

    fn facts(who: Who, step: Option<u32>, title: &str) -> Facts {
        Facts {
            who,
            step,
            reason: String::new(),
            title: title.into(),
            name: None,
            tag: None,
            outcome: String::new(),
            writes: false,
            place: None,
            queries: Vec::new(),
            repeat: 0,
            told: None,
            waiting_in: None,
            clock: String::new(),
        }
    }

    fn t2() -> Option<Place> {
        Some(Place { icon: AppIcon::Terminal, label: "Terminal 2".into(), detail: None })
    }

    /// CLAUDE.md: what didn't run is listed as not run, never as a result.
    #[test]
    fn what_did_not_run_says_not_run() {
        let mut f = facts(cc(), None, "Was refused");
        f.outcome = "not run: read only".into();
        f.place = t2();
        f.told = Some(("Shop is Read only for agents, so it wasn’t sent.".into(), r#"{"code":"read_only"}"#.into(), false));
        let v = view(&f);
        assert_eq!((v.icon, v.tone, v.text.as_str(), v.kind), (AppIcon::Refused, Tone::Warning, "was refused in Terminal 2", Kind::Problem));
        assert_eq!(v.facts, [Fact { label: "Result".into(), value: "Not run: read only".into(), tone: Tone::Warning, mono: false }]);
        assert_eq!(v.sentence.as_deref(), Some("Shop is Read only for agents, so it wasn’t sent."));
        let mut f = facts(cc(), Some(9), "update orders set void = true");
        f.name = Some("Void order 4".into());
        f.outcome = "not run: transaction open".into();
        assert_eq!(view(&f).text, "was refused “Void order 4”", "a step that didn't run isn't “ran”");
        let mut f = facts(cc(), Some(3), "Asked you to run “Drop the archive”");
        f.outcome = "declined".into();
        assert_eq!(view(&f).facts[0].value, "Not run: you declined");
    }

    #[test]
    fn reads_presence_and_jnana_lines() {
        let mut read = facts(cc(), None, "Read");
        read.tag = Some(READ.into());
        read.repeat = 2;
        read.place = t2();
        let v = view(&read);
        assert_eq!((v.text.as_str(), v.icon, v.compact, v.kind), ("read Terminal 2 twice", AppIcon::Watch, true, Kind::Plain));
        let mut on = facts(Who::You, None, "You turned agent mode on");
        on.tag = Some(PRESENCE.into());
        let v = view(&on);
        assert_eq!((v.text.as_str(), v.icon, v.tone, v.compact), ("turned agent mode on", AppIcon::Power, Tone::Success, true));
        let mut by_jnana = facts(Who::Jnana, None, "Turned agent mode on");
        by_jnana.tag = Some(PRESENCE.into());
        by_jnana.reason = "At once, because you always allow Claude Code on Shop.".into();
        let v = view(&by_jnana);
        assert_eq!((v.compact, v.stamp.as_deref()), (false, Some("At once, because you always allow Claude Code on Shop.")));
        let mut left = facts(cc(), None, "Claude Code left (its session ended)");
        left.tag = Some(PRESENCE.into());
        assert_eq!((view(&left).text.as_str(), view(&left).icon), ("left (its session ended)", AppIcon::Left));
        let mut commit = facts(Who::Jnana, None, "Committed “Mark paid”");
        commit.outcome = "committed automatically".into();
        let v = view(&commit);
        assert_eq!((v.icon, v.tone, v.kind, v.facts[0].value.as_str()), (AppIcon::Database, Tone::Success, Kind::Change, "Committed automatically"));
        let mut back = facts(Who::Jnana, None, "Rolled back the open transaction");
        back.outcome = "rolled back automatically".into();
        let v = view(&back);
        assert_eq!((v.icon, v.kind, v.facts[0].value.as_str()), (AppIcon::RolledBack, Kind::Change, "Rolled back automatically"));
        let mut merged = facts(Who::Jnana, None, "The copy it asked for is now Shop");
        merged.outcome = "merged".into();
        let v = view(&merged);
        assert_eq!((v.icon, v.text.as_str(), v.facts.len()), (AppIcon::Merged, "the copy it asked for is now Shop", 0));
    }

    /// Presence stands alone; the thread's agent's refusals and reads stay
    /// on its thread, another agent's refusal doesn't.
    #[test]
    fn presence_stands_alone_and_the_agents_other_lines_join_its_thread() {
        let presence = |ix, who: Who, title: &str, when| {
            let mut f = facts(who, None, title);
            f.tag = Some(PRESENCE.into());
            Line::new(ix, when, f)
        };
        let mut read = facts(cc(), None, "Read");
        read.tag = Some(READ.into());
        let mut busy = facts(Who::Agent("Codex".into()), None, "Was refused");
        busy.outcome = "not run: connection busy".into();
        let lines = vec![
            presence(0, Who::You, "You turned agent mode on", at(9, 0, 0)),
            presence(1, cc(), "Claude Code connected", at(9, 0, 0)),
            step(2, 1, "count", at(9, 0, 1)),
            Line::new(3, at(9, 0, 2), read),
            Line::new(4, at(9, 0, 3), busy),
            step(5, 2, "count", at(9, 0, 4)),
        ];
        let e = |ix, rail, end| Item::Entry { ix, rail, end, why: None };
        assert_eq!(
            layout(&lines, Filter::All),
            [
                e(0, false, false),
                e(1, false, false),
                Item::Head { actor: "Claude Code".into(), meta: "step 1 · 09:00".into(), why: "Why: “count”".into() },
                e(2, true, false),
                e(3, true, true),
                e(4, false, false),
                Item::Head { actor: "Claude Code".into(), meta: "step 2 · 09:00".into(), why: "Why: “count”".into() },
                e(5, true, true),
            ]
        );
    }

    fn cc() -> Who {
        Who::Agent("Claude Code".into())
    }

    fn step(ix: usize, n: u32, why: &str, when: DateTime<Local>) -> Line {
        let mut f = facts(cc(), Some(n), "Opened Terminal 2");
        f.reason = why.into();
        Line::new(ix, when, f)
    }

    #[test]
    fn a_run_says_what_it_ran_and_where_and_its_result() {
        let mut f = facts(cc(), Some(6), "select refund_at from refunds");
        f.name = Some("Find late refunds".into());
        f.outcome = "error".into();
        f.place = Some(Place { icon: AppIcon::Terminal, label: "Terminal 2".into(), detail: Some("· block 6".into()) });
        f.told = Some((String::new(), r#"{"status":"error","sqlstate":"42703"}"#.into(), false));
        let v = view(&f);
        assert_eq!((v.icon, v.tone, v.text.as_str(), v.kind), (AppIcon::Error, Tone::Danger, "ran “Find late refunds”", Kind::Problem));
        assert_eq!(v.facts, [Fact { label: "Result".into(), value: "Error".into(), tone: Tone::Danger, mono: false }]);
        assert_eq!(v.answer, [("\"status\":".to_string(), "\"error\",".to_string()), ("\"sqlstate\":".into(), "\"42703\"".into())], "as sent, in its order");
    }

    #[test]
    fn a_stopped_or_cancelled_statement_never_ran() {
        for outcome in ["stopped", "cancelled", "Stopped"] {
            let mut f = facts(cc(), Some(14), "SELECT pg_sleep(120)");
            f.name = Some("Value of pg sleep".into());
            f.outcome = outcome.into();
            assert_eq!(view(&f).text, "was stopped “Value of pg sleep”", "{outcome}");
        }
        let mut f = facts(cc(), Some(11), "DELETE FROM jnana_tt");
        f.name = Some("Delete all jnana tt".into());
        f.tag = Some("dry run".into());
        f.outcome = "stopped".into();
        assert_eq!(view(&f).text, "dry-ran “Delete all jnana tt”", "a dry run keeps its own verb");
    }

    #[test]
    fn a_waiting_entry_points_and_has_nothing_to_open() {
        let mut f = facts(cc(), Some(7), "Asked you a question");
        f.tag = Some("waiting".into());
        f.waiting_in = Some("Terminal 2".into());
        f.told = Some((String::new(), "{}".into(), false));
        let v = view(&f);
        assert_eq!((v.icon, v.tone, v.kind), (AppIcon::Lasts, Tone::Warning, Kind::Waiting));
        assert_eq!(v.pointer.as_deref(), Some("Waiting for you in Terminal 2"));
        assert!(v.answer.is_empty());
        assert_eq!(v.text, "asked you a question");
    }

    /// 17-0: an old "question" step (from before ask_user left) reads as a
    /// plain step: no "Answer in" pointer, no quote, no "You answered" stamp.
    #[test]
    fn an_old_question_step_has_no_pointer_quote_or_stamp() {
        let mut f = facts(cc(), Some(7), "Asked: Should I also archive the old ones?");
        f.tag = Some("question".into());
        f.waiting_in = Some("Terminal 2".into());
        f.outcome = "answered".into();
        let v = view(&f);
        assert!(v.pointer.is_none() && v.quote.is_none() && v.stamp.is_none(), "{v:?}");
        assert_ne!(v.kind, Kind::Waiting);
    }

    /// QA D6b: waiting for the user's Commit, nothing to open (selected or
    /// not); ended, its answer opens.
    #[test]
    fn a_wait_for_commit_has_no_answer_until_it_ends() {
        let mut f = facts(cc(), Some(8), WAITS_FOR_COMMIT);
        f.waiting_in = Some("Terminal 2".into());
        f.told = Some((String::new(), r#"{"request":"r2","status":"pending"}"#.into(), false));
        let v = view(&f);
        assert_eq!((v.kind, v.text.as_str(), v.pointer.as_deref()), (Kind::Waiting, "waits for your Commit or Roll back", Some("Commit or Roll back in Terminal 2")));
        assert!(v.answer.is_empty());
        f.outcome = "committed".into();
        let v = view(&f);
        assert_eq!((v.text.as_str(), v.pointer.is_none(), v.answer.is_empty()), ("waited for your Commit or Roll back", true, false));
    }

    /// QA D8: a write asked on the card and declined stays in the log as
    /// what it was: asked, your Don't run with its time, not run.
    #[test]
    fn a_declined_write_says_you_chose_dont_run() {
        let mut f = facts(cc(), Some(5), "drop table archive");
        f.name = Some("Drop the archive".into());
        f.tag = Some(ASKED.into());
        f.outcome = "declined".into();
        f.clock = "17:07:10".into();
        f.told = Some((String::new(), r#"{"status":"declined"}"#.into(), false));
        let v = view(&f);
        assert_eq!((v.icon, v.tone, v.text.as_str()), (AppIcon::Refused, Tone::Muted, "asked you to run “Drop the archive”"));
        assert_eq!(v.stamp.as_deref(), Some("You chose Don’t allow at 17:07:10."));
        assert_eq!(v.facts, [Fact { label: "Result".into(), value: "Not run: you declined".into(), tone: Tone::Normal, mono: false }]);
        assert_eq!(v.answer, [("\"status\":".to_string(), "\"declined\"".to_string())]);
        f.outcome = "not run: no answer".into();
        let v = view(&f);
        assert_eq!((v.text.as_str(), v.stamp.as_deref()), ("asked you to run “Drop the archive”", Some("You didn’t answer in 10 minutes.")));
    }

    /// QA D5, D10, D4: a run still going says so; your OK says when and
    /// where; the agent's terminal is named once.
    #[test]
    fn running_allowed_and_named_once() {
        let mut f = facts(cc(), Some(9), "select count(*) from orders");
        f.name = Some("Slow count".into());
        f.outcome = "running".into();
        assert_eq!(view(&f).text, "is running “Slow count”");
        f.outcome = "UPDATE 3".into();
        f.tag = Some("approved".into());
        f.clock = "16:41:18".into();
        f.place = t2();
        assert_eq!(view(&f).stamp.as_deref(), Some("You allowed it at 16:41:18, in Terminal 2."));
        assert_eq!(view(&facts(cc(), Some(1), "Opened Claude Code · Terminal 2")).text, "opened Terminal 2");
        assert_eq!(tab_label("Claude Code · Terminal 2", "Claude Code"), "Terminal 2");
        assert_eq!(tab_label("Terminal 2", "Claude Code"), "Terminal 2");
        assert_eq!(tab_label("Codex · Terminal 3", "Claude Code"), "Codex · Terminal 3");
    }

    #[test]
    fn writes_are_changes_and_dry_runs_are_not() {
        let mut f = facts(cc(), Some(4), "update orders set paid = true");
        f.name = Some("Mark paid".into());
        f.writes = true;
        f.tag = Some("approved".into());
        f.outcome = "UPDATE 3".into();
        let v = view(&f);
        assert_eq!((v.kind, v.stamp.as_deref()), (Kind::Change, Some("You allowed it.")));
        assert_eq!(v.facts[0].value, "UPDATE 3");
        f.tag = Some("dry run".into());
        let v = view(&f);
        assert_eq!((v.icon, v.text.as_str(), v.kind), (AppIcon::DryRun, "dry-ran “Mark paid”", Kind::Plain));
    }

    #[test]
    fn your_release_is_one_quiet_line() {
        let mut f = facts(Who::You, None, "You released Shop from Claude Code");
        f.outcome = "released".into();
        let v = view(&f);
        assert_eq!((v.text.as_str(), v.icon, v.compact), ("released Shop from Claude Code", AppIcon::Release, true));
        assert!(v.facts.is_empty());
    }

    #[test]
    fn steps_thread_per_agent_with_a_break_after_ten_quiet_minutes() {
        let mut busy = facts(Who::Agent("Codex".into()), None, "Was refused");
        busy.outcome = "refused".into();
        let lines = vec![
            step(0, 1, "count today’s orders", at(16, 40, 2)),
            step(1, 2, "", at(16, 40, 5)),
            Line::new(2, at(16, 41, 20), facts(Who::Jnana, None, "Committed “Mark paid”")),
            Line::new(3, at(16, 42, 10), busy),
            step(4, 5, "find the refunds that are late", at(16, 53, 2)),
            step(5, 6, "find the refunds that are late", at(16, 53, 15)),
        ];
        let items = layout(&lines, Filter::All);
        let head = |actor: &str, meta: &str, why: &str| Item::Head { actor: actor.into(), meta: meta.into(), why: why.into() };
        let e = |ix, rail, end| Item::Entry { ix, rail, end, why: None };
        assert_eq!(
            items,
            [
                head("Claude Code", "steps 1–2 · 16:40", "Why: “count today’s orders”"),
                e(0, true, false),
                e(1, true, false),
                e(2, true, true),
                e(3, false, false),
                Item::Break("10 min later".into()),
                head("Claude Code", "steps 5–6 · 16:53", "Why: “find the refunds that are late”"),
                e(4, true, false),
                e(5, true, true),
            ]
        );
        assert_eq!(counts(&lines), [6, 0, 1, 1], "the refusal is a problem; Jnana's commit a change");
        assert_eq!(layout(&lines, Filter::Problems), [e(3, false, false)]);
    }

    #[test]
    fn a_session_with_a_new_reason_on_every_call_is_one_thread() {
        let lines = vec![
            step(0, 1, "count today’s orders", at(9, 0, 0)),
            step(1, 2, "check which are paid", at(9, 0, 5)),
            step(2, 3, "", at(9, 0, 9)),
            step(3, 4, "count today’s orders", at(9, 0, 12)),
            step(4, 5, "mark the paid ones", at(9, 0, 20)),
        ];
        let why = |s: &str| Some(format!("Why: “{s}”"));
        assert_eq!(
            layout(&lines, Filter::All),
            [
                Item::Head { actor: "Claude Code".into(), meta: "steps 1–5 · 09:00".into(), why: "Why: “count today’s orders”".into() },
                Item::Entry { ix: 0, rail: true, end: false, why: None },
                Item::Entry { ix: 1, rail: true, end: false, why: why("check which are paid") },
                Item::Entry { ix: 2, rail: true, end: false, why: None },
                Item::Entry { ix: 3, rail: true, end: false, why: None },
                Item::Entry { ix: 4, rail: true, end: true, why: why("mark the paid ones") },
            ],
            "one head with the first reason; a step with another says its own"
        );
    }

    #[test]
    fn breaks_say_how_long() {
        assert_eq!(later(12 * 60 + 30), "12 min later");
        assert_eq!(later(60 * 60), "1 h later");
        assert_eq!(later(125 * 60), "2 h 5 min later");
    }

    /// 17l: an edit's answer is drawn as its lines: replaced ones removed
    /// (no number), written ones added from start_line, folded after 8.
    #[test]
    fn an_edit_shows_its_lines() {
        let answer = serde_json::json!({ "start_line": 4, "replaced": "select 1;", "written": "select 2;\nselect 3;" });
        let (lines, more) = edit_diff(&answer).expect("a diff");
        assert_eq!(lines, vec![DiffLine::removed_at(4, "select 1;"), DiffLine::added(4, "select 2;"), DiffLine::added(5, "select 3;")]);
        assert_eq!(more, 0);
        let long = serde_json::json!({ "start_line": 1, "written": (1..=12).map(|n| format!("l{n}")).collect::<Vec<_>>().join("\n") });
        let (lines, more) = edit_diff(&long).expect("a diff");
        assert_eq!((lines.len(), more), (DIFF_LINES, 4));
        assert!(edit_diff(&serde_json::json!({ "step": 3 })).is_none(), "not an edit");
    }
}
