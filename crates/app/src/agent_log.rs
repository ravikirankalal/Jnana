//! The Agent page's log (canvas "Jnana: agent activity", approved 11 Dec
//! 2026): what each entry says and how it looks ([`view`]), how entries
//! fall into their agent's threads with a break after 10 quiet minutes
//! ([`layout`]), and the tabs All · Needs you · Changes · Problems with
//! their counts ([`Filter`], [`counts`]). Pure: the workspace reads the
//! record (`AgentSteps`, the blocks, the tabs) into [`Line`]s and draws
//! the [`Item`]s with the design system's EventRow, RailHead and divider.

use chrono::{DateTime, Local};
use jnana_ui::{AppIcon, Tone};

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
    /// What the agent was told: the line under it, the exact answer (JSON
    /// text), and whether it failed.
    pub told: Option<(String, String, bool)>,
    /// Where the user is waited for ("Terminal 2"), while it waits.
    pub waiting_in: Option<String>,
}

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
    pub stamp: Option<String>,
    pub facts: Vec<Fact>,
    pub pointer: Option<String>,
    /// The exact answer, one (key, value) per field.
    pub answer: Vec<(String, String)>,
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
    pub view: View,
}

impl Line {
    pub fn new(ix: usize, at: DateTime<Local>, facts: Facts) -> Self {
        let view = view(&facts);
        Line { ix, who: facts.who, step: facts.step, reason: facts.reason, at, view }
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
    let waiting = tag == "waiting";
    let failed = matches!(outcome.as_str(), "error" | "not sent") || f.told.as_ref().is_some_and(|t| t.2);
    let text = match &f.name {
        Some(name) => match tag {
            "dry run" => format!("dry-ran “{name}”"),
            "explain" => format!("explained “{name}”"),
            "waiting" => format!("asks you to run “{name}”"),
            _ => format!("ran “{name}”"),
        },
        // A run with no name (from before names): its SQL is in its block,
        // where the place leads.
        None if f.queries.is_empty() && f.place.as_ref().is_some_and(|p| p.detail.is_some()) && f.title.trim_start().chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && looks_like_sql(&f.title) => "ran a statement".to_string(),
        None => {
            let title = one_line(&f.title);
            let title = match &f.who {
                Who::You => title.strip_prefix("You ").map(str::to_string).unwrap_or(title),
                Who::Agent(name) => title.strip_prefix(&format!("{name} ")).map(str::to_string).unwrap_or(title),
                Who::Jnana => title.strip_prefix("Jnana ").map(str::to_string).unwrap_or(title),
            };
            lead_lower(&title)
        }
    };
    let (icon, tone) = if waiting {
        (AppIcon::Ask, Tone::Warning)
    } else if failed {
        (AppIcon::Error, Tone::Danger)
    } else {
        match outcome.as_str() {
            "refused" => (AppIcon::Refused, Tone::Warning),
            "declined" | "not now" => (AppIcon::Refused, Tone::Muted),
            "stopped" | "cancelled" => (AppIcon::Stop, Tone::Muted),
            "rolled back" => (AppIcon::RolledBack, Tone::Warning),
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
    let stamp = match (tag, outcome.as_str()) {
        ("approved", _) => Some("You allowed it.".to_string()),
        ("Always allowed by you", _) => Some("Ran at once, because you always allow it here.".to_string()),
        (_, "declined") => Some("You chose Don’t run.".to_string()),
        (_, "not now") => Some("You chose Not now.".to_string()),
        (_, "turned on") => Some("You turned agent mode on.".to_string()),
        _ => None,
    };
    let mut facts: Vec<Fact> = f.queries.iter().map(|(label, sql)| Fact { label: label.clone(), value: one_line(sql), tone: Tone::Normal, mono: true }).collect();
    let quiet_outcome = outcome.is_empty() || matches!(outcome.as_str(), "done" | "running" | "released" | "turned on" | "declined" | "not now") || waiting;
    if !quiet_outcome {
        let tone = match outcome.as_str() {
            "error" | "not sent" => Tone::Danger,
            "refused" | "rolled back" | "still open" => Tone::Warning,
            "committed" | "connected" => Tone::Success,
            _ => Tone::Normal,
        };
        facts.push(Fact { label: "Result".into(), value: capital(&f.outcome), tone, mono: false });
    }
    let pointer = waiting.then(|| match (&f.name, &f.waiting_in) {
        (Some(_), Some(at)) => format!("Run it from your prompt in {at}"),
        (None, Some(at)) => format!("Waiting for you in {at}"),
        (_, None) => "Waiting for you".to_string(),
    });
    let compact = matches!(f.who, Who::You) && outcome == "released";
    let kind = if pointer.is_some() {
        Kind::Waiting
    } else if failed || outcome == "refused" {
        Kind::Problem
    } else if (f.writes && !matches!(tag, "dry run" | "explain") && !matches!(outcome.as_str(), "declined" | "not now" | "stopped"))
        || outcome == "rolled back"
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
        stamp,
        facts,
        pointer,
        // Nothing to open while it waits on the user (one prompt only).
        answer: if waiting { Vec::new() } else { f.told.as_ref().map(|t| answer_lines(&t.1)).unwrap_or_default() },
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
        let own = |l: &Line| (!l.reason.is_empty() && l.reason != self.why).then(|| why_words(&l.reason));
        out.extend(self.lines.iter().enumerate().map(|(i, l)| Item::Entry { ix: l.ix, rail: true, end: i + 1 == n, why: own(l) }));
    }
}

/// The log under `filter`: each agent's steps on its thread (a new
/// thread only when another actor comes, you or another agent, or after a
/// break; agents send a reason with every call, so a new reason is not a
/// new thread: the head says the first, a step with another says its
/// own), Jnana's lines for the agent on its thread, everything else on
/// its own; a break after 10 quiet minutes.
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
        match (&l.who, l.step) {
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
            told: None,
            waiting_in: None,
        }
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
    fn a_waiting_entry_points_and_has_nothing_to_open() {
        let mut f = facts(cc(), Some(7), "Asked you a question");
        f.tag = Some("waiting".into());
        f.waiting_in = Some("Terminal 2".into());
        f.told = Some((String::new(), "{}".into(), false));
        let v = view(&f);
        assert_eq!((v.icon, v.tone, v.kind), (AppIcon::Ask, Tone::Warning, Kind::Waiting));
        assert_eq!(v.pointer.as_deref(), Some("Waiting for you in Terminal 2"));
        assert!(v.answer.is_empty());
        assert_eq!(v.text, "asked you a question");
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
}
