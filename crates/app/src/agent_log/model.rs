//! The Agent panel list's data model: the facts an entry is read into, the
//! row, state, ink, bar and detail types it is drawn from, and the marker
//! constants the record uses.
//!
//! Not here: turning facts into a row (`row`/`detail`, in the parent
//! `agent_log.rs`), SQL and kind wording (`sql_words.rs`), the list's
//! ordering, folding and selection (`layout.rs`).

use std::time::Duration;

use chrono::{DateTime, Local};
use jnana_db::Engine;
use jnana_terminal::BlockFacts;
use jnana_ui::{EntryKind, MarkKind};

use super::row;

/// Quiet this long between two rows: a "12 min later" break.
pub const BREAK_SECS: i64 = 10 * 60;
/// A code run of more steps than this folds to its last [`FOLDED_TAIL`].
pub const MAX_STEPS: usize = 10;
pub const FOLDED_TAIL: usize = 5;

/// Who an entry is by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    /// An agent, by its name.
    Agent(String),
    You,
    /// Jnana, for the agent (an automatic COMMIT or rollback, a merge note).
    Jnana,
}

/// The tag of a write the user was asked to run on the card and didn't
/// (Don't run, or no answer).
pub const ASKED: &str = "asked";
/// The title of a wait_transaction step that waits for the user.
pub const WAITS_FOR_COMMIT: &str = "Waiting for your Commit or Roll back";
/// Run 10: the outcome of a call held while the user decides ("held: to
/// close Preferences"), and of one whose wait ended first ("not run:
/// held: Preferences was open"). Lower case: outcomes compare so.
pub const HELD: &str = "held:";
pub const HELD_NOT_RUN: &str = "not run: held:";
/// The outcome of a call stopped while it waited, before who stopped it
/// ("stopped · you stopped it").
pub const STOPPED_BY: &str = "stopped · ";
/// QA Run 12 (c218): a statement kept back because its session was lost
/// or still connecting: "⊘ Not run · not connected", "· still connecting".
pub const NOT_RUN_NOT_CONNECTED: &str = "not run: not connected";
pub const NOT_RUN_CONNECTING: &str = "not run: still connecting";
/// QA Run 12 (c217): an open_terminal whose terminal didn't connect:
/// "× Failed · didn't connect: <why>". Followed by the why.
pub const OPEN_FAILED: &str = "failed: didn't connect:";

/// The tags of presence lines and folded reads (as `agent_steps` records
/// them).
pub use crate::agent_steps::{PRESENCE, READ};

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
    /// "explain", "waiting", "approved", [`ASKED`], [`PRESENCE`], [`READ`].
    pub tag: Option<String>,
    /// The entry's own outcome word ("declined", "not run: read only"…);
    /// empty when only its block says.
    pub outcome: String,
    /// Its statement, only to name its kind when it has no name; never
    /// shown.
    pub sql: String,
    pub engine: Engine,
    /// The names of the statements a step on a file touched.
    pub queries: Vec<String>,
    /// The same statements' SQL, to tell reads from writes (never shown).
    pub statements: Vec<String>,
    /// How many of a file run's statements failed.
    pub failed: Option<u32>,
    /// How many times in a row (folded reads).
    pub repeat: u32,
    /// What the agent was told: the line under it, the exact answer (JSON
    /// text), and whether it failed.
    pub told: Option<(String, String, bool)>,
    /// Where it happened or waits: "Terminal 2", "late_refunds.sql".
    pub place: Option<String>,
    /// When the entry was made, "16:41:18".
    pub clock: String,
    /// Its block, as the terminal's margin says it.
    pub block: Option<BlockFacts>,
    /// The agent's name, for "RaviBot was told".
    pub agent: String,
    /// How long the user was asked before it ended with no answer.
    pub waited: Option<std::time::Duration>,
    /// Who ended the transaction it waited on, where no block says it.
    pub ended_by: Option<String>,
}

/// "5 minutes", "1 minute", "45 seconds", "1 min 30 s": how long a request
/// waited for the user, as the detail says it.
pub fn wait_words(d: std::time::Duration) -> String {
    let s = d.as_secs();
    let plural = |n: u64, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    match (s / 60, s % 60) {
        (0, sec) => plural(sec, "second"),
        (min, 0) => plural(min, "minute"),
        (min, sec) => format!("{min} min {sec} s"),
    }
}

/// Which filter an entry also shows under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Plain,
    /// Waits for the user: Needs you.
    Waiting,
    /// Changed data or a file: Changes.
    Change,
    /// Failed, refused or didn't run: Problems.
    Problem,
}

/// The ink a word or a sentence is drawn in: the terminal margin's colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Fg,
    Muted,
    /// Ochre: waiting, uncommitted, refused.
    Warning,
    Danger,
    Success,
    /// Rolled back.
    Rose,
    /// Run time's steel blue.
    Time,
}

/// A row's state word, exactly as the terminal margin draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// The spinner and the time so far.
    Running(String),
    Waiting,
    Failed,
    NotRun,
    Cancelled,
    Refused,
    Uncommitted,
    Committed,
    Autocommitted,
    RolledBack,
    InTransaction,
    CantCommit,
    /// A code run's own ends.
    Completed,
    /// Board AG (AGL9): a code run that returned with some of its steps
    /// failed (Danger, ×): "Completed with errors · 1 of 2 steps failed".
    CompletedWithErrors,
    Stopped,
    /// A code run that ended on the user's answer to a step (Deny, or a
    /// step's Cancel): nobody stopped it (QA P20-3).
    Ended,
}

impl State {
    /// Its mark: which of the shared state marks (`jnana_ui::StateMark`,
    /// the one map of state to shape and colour, the terminal's too).
    pub fn icon(&self) -> MarkKind {
        match self {
            State::Running(_) => MarkKind::Running,
            State::Waiting => MarkKind::Waiting,
            State::Uncommitted => MarkKind::Uncommitted,
            State::InTransaction => MarkKind::InTransaction,
            State::Committed => MarkKind::Committed,
            State::Autocommitted => MarkKind::Autocommitted,
            State::Completed => MarkKind::Completed,
            State::Failed | State::CantCommit | State::CompletedWithErrors => MarkKind::Failed,
            State::NotRun | State::Cancelled | State::Stopped | State::Ended => MarkKind::NotRun,
            State::Refused => MarkKind::Refused,
            State::RolledBack => MarkKind::RolledBack,
        }
    }

    /// Drawn as its icon alone, its word only on hover or focus: the two
    /// commits.
    pub fn icon_only(&self) -> bool {
        matches!(self, State::Committed | State::Autocommitted)
    }

    /// The icon in the margin's icon column (`None`: the spinner or the
    /// ochre ring, drawn).
    pub fn glyph(&self) -> Option<&'static str> {
        match self {
            State::Running(_) | State::Waiting | State::Uncommitted | State::InTransaction => None,
            State::Failed | State::CantCommit | State::CompletedWithErrors => Some("×"),
            State::NotRun | State::Cancelled | State::Refused | State::Stopped | State::Ended => Some("⊘"),
            State::Committed | State::Autocommitted | State::Completed => Some("✓"),
            State::RolledBack => Some("↺"),
        }
    }

    pub fn word(&self) -> String {
        match self {
            State::Running(t) => t.clone(),
            State::Waiting => "Waiting for you".into(),
            State::Failed => "Failed".into(),
            State::NotRun => "Not run".into(),
            State::Cancelled => "Cancelled".into(),
            State::Refused => "Refused".into(),
            State::Uncommitted => "Uncommitted".into(),
            State::Committed => "Committed".into(),
            State::Autocommitted => "Autocommitted".into(),
            State::RolledBack => "Rolled back".into(),
            State::InTransaction => "In transaction".into(),
            State::CantCommit => "Can’t commit".into(),
            State::Completed => "Completed".into(),
            State::CompletedWithErrors => "Completed with errors".into(),
            State::Stopped => "Stopped".into(),
            State::Ended => "Ended".into(),
        }
    }

    /// The icon's ink, and the word's.
    pub fn inks(&self) -> (Ink, Ink) {
        match self {
            State::Running(_) => (Ink::Fg, Ink::Time),
            State::Waiting | State::Uncommitted => (Ink::Warning, Ink::Warning),
            State::Refused => (Ink::Warning, Ink::Warning),
            State::InTransaction => (Ink::Warning, Ink::Muted),
            State::Failed | State::CantCommit | State::CompletedWithErrors => (Ink::Danger, Ink::Danger),
            State::NotRun | State::Cancelled | State::Stopped | State::Ended => (Ink::Muted, Ink::Muted),
            State::Committed | State::Autocommitted | State::Completed => (Ink::Success, Ink::Success),
            State::RolledBack => (Ink::Rose, Ink::Rose),
        }
    }

    pub(super) fn kind(&self) -> Option<Kind> {
        match self {
            State::Waiting => Some(Kind::Waiting),
            State::Failed | State::CantCommit | State::NotRun | State::Cancelled | State::Refused => Some(Kind::Problem),
            _ => None,
        }
    }
}

/// The 3 px bar at a write's edge, as on its block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bar {
    /// Ochre: it changed data.
    Write,
    /// Rose: rolled back.
    Back,
    /// Red: it failed or can't commit.
    Fail,
}

/// The one way from an activity to where it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Go {
    /// "Show in Terminal 8", "Show in late_refunds.sql".
    Show(String),
    /// A waiting step's: "Answer in Terminal 2" (Allow and Deny stay on the
    /// card).
    Answer(String),
}

impl Go {
    pub fn label(&self) -> String {
        match self {
            Go::Show(place) => format!("Show in {place}"),
            Go::Answer(place) => format!("Answer in {place}"),
        }
    }
}

/// What the selected activity opens: its reason, the outcome in words, the
/// user's part, what the agent was told, the one button.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detail {
    pub reason: Option<String>,
    pub prose: Vec<(String, Ink)>,
    /// The user's part, with their badge ("You chose Deny at 16:20:16.").
    pub stamp: Option<String>,
    /// "declined, not run": after "RaviBot was told:".
    pub told: Option<String>,
    pub go: Option<Go>,
}

/// One activity as the list draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// What happened, in plain words: a name or a kind, never SQL.
    pub what: String,
    /// Presence, reads, the user's release: one muted line.
    pub quiet: bool,
    /// ◷ run time ("3 ms").
    pub ms: Option<String>,
    pub state: Option<State>,
    /// A word after the state ("you chose Deny", "3 lines").
    pub also: Option<String>,
    pub bar: Option<Bar>,
    /// A rolled-back write's title is faded, as its block is.
    pub faded: bool,
    pub kind: Kind,
    pub detail: Detail,
    /// It ran (or was to run) a statement: it has an icon in its run head's
    /// strip. Opened Terminal, Turned Autocommit on, Waited for your
    /// Commit… stay rows without one.
    pub statement: bool,
    /// The state as assistive tech hears it: its word, and for the icon-only
    /// commits who committed ("Committed · RaviBot committed it").
    pub state_label: Option<String>,
    /// How long its statement has run, while it runs (past 2 s a hover
    /// offers Stop).
    pub running_for: Option<Duration>,
    /// Its block's piece of its transaction's line (ST23), with the place
    /// it ran in: rows of one transaction share one line.
    pub txn: Option<(String, jnana_terminal::block::TxnSeg)>,
    /// What it is about, for its glyph in the left column.
    pub entry: EntryKind,
    /// A statement that deletes: its run glyph is red.
    pub deletes: bool,
    /// An edit's lines, added and removed (the diffstat).
    pub diff: Option<(u32, u32)>,
    /// A file run's statements: how many read, how many wrote, and how many
    /// of them failed ("3 reads, 2 writes, 1 failed").
    pub counts: Option<(u32, u32, u32)>,
    /// A statement that read (it wrote nothing) and ended: it has no state of
    /// its own, but its outcome icon is the blue tick, "Read".
    pub read: bool,
}

impl Row {
    /// The outcome icon at the right end of the first line and its word (its
    /// hover tooltip and what assistive tech hears): the state's mark and its
    /// full label, or a read's blue tick; `None` when there is nothing to
    /// say (the line then draws the muted filler clock).
    pub fn outcome(&self) -> Option<(MarkKind, String)> {
        match &self.state {
            Some(state) => Some((state.icon(), self.state_label.clone().unwrap_or_else(|| state.word()))),
            None if self.read => Some((MarkKind::Read, "Read".to_string())),
            None => None,
        }
    }
}

/// One entry of the list: its index in the record, who, when, its row.
#[derive(Clone, Debug)]
pub struct Line {
    pub ix: usize,
    pub who: Who,
    pub step: Option<u32>,
    pub reason: String,
    pub at: DateTime<Local>,
    pub row: Row,
}

impl Line {
    pub fn new(ix: usize, at: DateTime<Local>, facts: Facts) -> Self {
        let row = row(&facts);
        Line { ix, who: facts.who, step: facts.step, reason: facts.reason, at, row }
    }
}
