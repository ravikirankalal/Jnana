//! What the agent did on each connection (phase 9,
//! docs/PHASE9.md decision 3): its numbered steps, the user's own runs in
//! the same terminals, and the agent's state. Only the
//! record: the Agent page draws it, the agents' tools and the workspace
//! write it. A block's outcome is read from the block itself, so nothing
//! here goes stale.
//!
//! Not here: keeping the rows across restarts (`kept.rs`).

mod kept;

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, Local};
use gpui_kit::{App, AppContext as _, Context, Entity, Global, WeakEntity};
use jnana_terminal::{RunBy, TerminalTab};
use uuid::Uuid;

pub use kept::{Card, LOST_UNCOMMITTED, LOST_WAITING, QUIT_RUNNING, QUIT_UNCOMMITTED, QUIT_WAITING};

/// What the agent is doing on a connection.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AgentState {
    /// Connected; nothing done yet.
    #[default]
    JustConnected,
    /// Working: what on ("Running a statement").
    Working(String),
    /// Waiting for the user: on what ("Asked you to run a statement").
    Waiting(String),
    /// Waiting for the user's OK to write (phase 10): what it wants ("It
    /// wants to update 3 rows in Terminal 2").
    WaitingOk(String),
    /// 14a: waiting for the user to Commit or Roll back the transaction
    /// its write left open (`wait_transaction`): in what ("Terminal 2").
    WaitingCommit(String),
    Idle,
}

/// One line of Activity.
#[derive(Debug, Clone, Default)]
pub struct Entry {
    /// The agent's step number; `None` for what isn't one of its steps (a
    /// refusal, a read, presence, Jnana's and the user's lines).
    pub step: Option<u32>,
    pub by: RunBy,
    /// The agent it is by, when an agent's: another agent than the
    /// connection's can be refused there (`connection_busy`).
    pub actor: Option<String>,
    /// How many times it happened in a row (reads fold into one line).
    pub repeat: u32,
    /// The request (14b, `async: true`) whose run began this step: the
    /// answers of that request, at once and collected, are this step's.
    pub request: Option<String>,
    /// What happened: the statement, or the action ("Opened Terminal 2").
    pub title: String,
    /// The agent's reason.
    pub reason: String,
    /// The terminal and its block, when the entry is a run.
    pub tab: Option<WeakEntity<TerminalTab>>,
    pub block: Option<u64>,
    /// The file, when the entry is about one (open, edit, save, run).
    pub file: Option<WeakEntity<jnana_query::QueryTab>>,
    /// An outcome that isn't a block's ("declined", "answered").
    pub outcome: Option<String>,
    /// Phase 12 (board AgentActivity): a step that runs or hands over SQL
    /// takes its query's name as header, with the SQL under it.
    pub name: Option<String>,
    pub sql: Option<String>,
    /// A word after the name: "explain", "waiting", "approved";
    /// [`PRESENCE`] and [`READ`] mark those lines.
    pub tag: Option<String>,
    /// A step on a file or tab keeps its action as header and lists the
    /// queries it touched: (name, or "Query N", and SQL).
    pub queries: Vec<(String, String)>,
    /// The code run step that made a line with no step number of its own
    /// (a read: "Read Terminal 5"): its run ("c135") and its number there,
    /// so it sits under that run's head (QA build 5).
    pub code_step: Option<(String, u32)>,
    /// How long the user was asked before it ended with no answer: the
    /// card's wait, or ask_to_run's wait_ms (5 minutes by default). The
    /// detail says this real time.
    pub waited: Option<std::time::Duration>,
    /// How many of a file run's statements failed (its row says "1 failed").
    pub failed_statements: Option<u32>,
    /// Run 10: the name the user knew its agent by when it was written
    /// (its session's registered name, else its program's). Kept, so a
    /// later session of the same program never renames old rows.
    pub agent_name: Option<String>,
    /// The tab's name as it was, for a restored row whose tab is gone.
    pub place: Option<String>,
    /// Who ended the transaction this line waited on, where no block of its
    /// own says it ("you", "Jnana"); else whose row it is.
    pub ended_by: Option<String>,
}

/// The tag of a presence line: an agent connected, stopped or left.
pub const PRESENCE: &str = "presence";
/// The tag of an agent's reads of one place, folded into one line.
pub const READ: &str = "read";

impl Entry {
    /// A presence line by `by` (and `actor`, an agent's): `title` names
    /// the actor first ("Claude Code connected", "Claude Code left");
    /// `stamp` says why, when it isn't the user's doing.
    pub fn presence(by: RunBy, actor: Option<&str>, title: String, stamp: &str) -> Entry {
        Entry { by, actor: actor.map(str::to_string), title, reason: stamp.to_string(), tag: Some(PRESENCE.into()), ..Entry::default() }
    }
}

#[derive(Default)]
struct Connection {
    agent: String,
    /// Its agent is here: it connected and hasn't stopped, left or been
    /// released (a presence line marks each change).
    present: bool,
    entries: Vec<Entry>,
    /// When each entry was added (the log's times and its breaks).
    times: Vec<DateTime<Local>>,
    /// Each entry's place in the order of every push (see [`AgentSteps::since`]).
    seqs: Vec<u64>,
    last_step: u32,
    state: AgentState,
    /// Canvas agent-status: when each of the agent's steps began, for the
    /// 5-minute step rail and "Last step 4 s ago" (newest last).
    step_times: Vec<DateTime<Local>>,
    /// When the state last turned Working, and on what: Working shows at
    /// least 1 s, so a fast step doesn't flash.
    working: Option<(DateTime<Local>, String)>,
    /// When the state turned to waiting for the user.
    waiting_since: Option<DateTime<Local>>,
    /// The user released the connection: when, and from which agent.
    released: Option<(DateTime<Local>, String)>,
    /// Run 10: when its agent left (its session ended), until it comes
    /// back; the header says "Left", never "Active".
    left: Option<DateTime<Local>>,
    /// Entries that carry what the agent was told (a reconnect, board f4),
    /// by entry index.
    told: HashMap<usize, Told>,
    /// Each entry's identity in History.
    uids: Vec<u64>,
    /// How many entries, the first ones, came back from before this start.
    old: usize,
    /// Entries below this were cleared with History: not shown.
    hidden: usize,
    /// Entries below this are never written again (History was cleared).
    forgotten: usize,
    /// Something of this start happened here (not only a kept record read).
    live: bool,
    /// Where restored entries' tabs were, to link them.
    places: HashMap<usize, kept::Place>,
    /// Entries whose kept words can still change with their terminal.
    unsettled: BTreeSet<usize>,
    /// What each entry's terminal last said of it.
    seen: HashMap<usize, kept::Seen>,
    /// A hash of each entry as last written.
    sent: HashMap<usize, u64>,
}

/// An entry's line under its header and the exact answer the agent got
/// (canvas terminal-offline, board f4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// "Reconnected on attempt 2 of 3 (attempt 1 didn’t answer) · pid 41822"
    /// (the entry's own Why line says why).
    pub sub: String,
    /// The answer as sent (JSON text).
    pub answer: String,
    pub at: DateTime<Local>,
    /// A failure mark (✕) instead of the agent's.
    pub failed: bool,
}

/// What the status of an agent on a connection is worked out from
/// (`crate::agent_status`), read at once.
#[derive(Debug, Clone, Default)]
pub struct StatusFacts {
    pub agent: String,
    pub state: AgentState,
    /// Its last step: number, title, when.
    pub last_step: Option<(u32, String, DateTime<Local>)>,
    /// Its last step's query name ("Slow count"), when it has one.
    pub last_name: Option<String>,
    pub step_times: Vec<DateTime<Local>>,
    pub working: Option<(DateTime<Local>, String)>,
    pub waiting_since: Option<DateTime<Local>>,
    pub released: Option<(DateTime<Local>, String)>,
    /// When its agent left (its session ended), unless it came back.
    pub left: Option<DateTime<Local>>,
}

/// Activity of agents, per connection.
#[derive(Default)]
pub struct AgentSteps {
    by_connection: HashMap<Uuid, Connection>,
    /// The entry the user selected on the Agent page.
    pub selected: Option<(Uuid, usize)>,
    /// Entries pushed so far, on every connection.
    pushed: u64,
    /// Where a connection's record is read from the first time.
    history: Option<std::sync::Arc<jnana_db::History>>,
    /// Whether rows are written and read back at all. Always, except in
    /// the headless tests, which share one History between them.
    keeps: bool,
    /// Jnana is quitting: what is written now is marked so.
    quitting: bool,
    /// The write cards waiting now, kept apart until answered.
    cards: HashMap<u64, kept::KeptCard>,
    /// Entries changed since the last write.
    dirty: BTreeSet<(Uuid, usize)>,
    /// The terminals with rows that can still change.
    watched: HashMap<gpui_kit::EntityId, gpui_kit::Subscription>,
    /// The last identity given: from the clock, so it never repeats one of
    /// an earlier start.
    uid: u64,
}

struct GlobalSteps(Entity<AgentSteps>);
impl Global for GlobalSteps {}

impl AgentSteps {
    pub fn global(cx: &mut App) -> Entity<AgentSteps> {
        if let Some(g) = cx.try_global::<GlobalSteps>() {
            return g.0.clone();
        }
        let history = kept::history(cx);
        let uid = Local::now().timestamp_micros() as u64;
        let e = cx.new(|cx| {
            cx.observe_global::<jnana_ui::HistoryCleared>(|this: &mut AgentSteps, cx| this.history_cleared(cx)).detach();
            // What changed last is on the file before Jnana goes.
            cx.on_app_quit(|this, cx| {
                this.quit_kept(cx);
                async {}
            })
            .detach();
            AgentSteps { history, uid, keeps: true, ..AgentSteps::default() }
        });
        cx.set_global(GlobalSteps(e.clone()));
        e
    }

    pub fn try_global(cx: &App) -> Option<Entity<AgentSteps>> {
        cx.try_global::<GlobalSteps>().map(|g| g.0.clone())
    }

    /// `connection`'s record, for writing to it: what History kept is read
    /// first, so what happens now goes after it.
    fn conn(&mut self, connection: Uuid) -> &mut Connection {
        let (history, cards) = (self.history.as_deref().filter(|_| self.keeps), &self.cards);
        let c = self.by_connection.entry(connection).or_insert_with(|| kept::load(history, connection, cards));
        c.live = true;
        c
    }

    /// The agent working on `connection` (its name), set when it starts.
    pub fn set_agent(&mut self, connection: Uuid, name: &str, cx: &mut Context<Self>) {
        self.conn(connection).agent = name.to_string();
        cx.notify();
    }

    /// Whether an agent touched `connection` this run (any record there):
    /// its Agent page is shown there by default (board AN: no agent mode).
    pub fn has(&self, connection: Uuid) -> bool {
        self.by_connection.get(&connection).is_some_and(|c| c.live)
    }

    /// Opens `connection`'s record with nothing in it yet (headless tests:
    /// the Agent page as if an agent had come).
    #[doc(hidden)]
    pub fn touch(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        self.conn(connection);
        cx.notify();
    }

    pub fn agent(&self, connection: Uuid) -> Option<&str> {
        self.by_connection.get(&connection).map(|c| c.agent.as_str()).filter(|n| !n.is_empty())
    }

    /// The next step number on `connection`.
    pub fn next_step(&mut self, connection: Uuid) -> u32 {
        let c = self.conn(connection);
        c.last_step += 1;
        c.last_step
    }

    /// Adds an entry; returns its index.
    pub fn push(&mut self, connection: Uuid, entry: Entry, cx: &mut Context<Self>) -> usize {
        self.pushed += 1;
        let seq = self.pushed;
        let c = self.conn(connection);
        c.seqs.push(seq);
        let now = Local::now();
        // An agent's step: the rail and "Last step" count it, and a
        // connection it works on again is no longer "released".
        if entry.step.is_some() {
            c.step_times.retain(|t| now.signed_duration_since(*t) <= chrono::Duration::minutes(crate::agent_status::RAIL_MINUTES));
            c.step_times.push(now);
            c.released = None;
            c.left = None;
        }
        let program = entry.actor.clone().filter(|_| entry.agent_name.is_none());
        c.entries.push(entry);
        c.times.push(now);
        let ix = c.entries.len() - 1;
        self.uid += 1;
        let uid = self.uid;
        self.conn(connection).uids.push(uid);
        self.keep(connection, ix, cx);
        // Run 10: the agent's name as the user knows it now, kept on the
        // row. Deferred: the caller may be updating the agents' hub.
        if let Some(program) = program {
            cx.defer(move |cx| {
                let name = crate::agents::shown_name(Some(connection), &program, cx);
                // Before it registered, its program's name: not kept, the
                // name it registers next shows instead.
                if name == program {
                    return;
                }
                if let Some(steps) = AgentSteps::try_global(cx) {
                    steps.update(cx, |s, cx| s.name_row(connection, ix, name, cx));
                }
            });
        }
        cx.notify();
        ix
    }

    /// Entry `ix` keeps `name` as its agent's name (once).
    pub fn name_row(&mut self, connection: Uuid, ix: usize, name: String, cx: &mut Context<Self>) {
        if let Some(e) = self.conn(connection).entries.get_mut(ix).filter(|e| e.agent_name.is_none()) {
            e.agent_name = Some(name);
            self.keep(connection, ix, cx);
            cx.notify();
        }
    }

    /// Adds an entry with what the agent was told; returns its index.
    pub fn push_told(&mut self, connection: Uuid, entry: Entry, told: Told, cx: &mut Context<Self>) -> usize {
        let ix = self.push(connection, entry, cx);
        self.conn(connection).told.insert(ix, told);
        self.keep(connection, ix, cx);
        ix
    }

    /// What the agent was told on entry `ix`, when it carries it.
    pub fn told(&self, connection: Uuid, ix: usize) -> Option<&Told> {
        self.by_connection.get(&connection).and_then(|c| c.told.get(&ix))
    }

    /// Entry `ix` carries what the agent was told (its latest answer).
    pub fn set_told(&mut self, connection: Uuid, ix: usize, told: Told, cx: &mut Context<Self>) {
        self.conn(connection).told.insert(ix, told);
        self.keep(connection, ix, cx);
        cx.notify();
    }

    /// The steps request `id`'s run began, on every connection.
    pub fn request_steps(&self, id: &str) -> Vec<(Uuid, usize)> {
        self.by_connection
            .iter()
            .flat_map(|(c, conn)| conn.entries.iter().enumerate().filter(|(_, e)| e.request.as_deref() == Some(id)).map(move |(ix, _)| (*c, ix)))
            .collect()
    }

    /// Where the order of pushes is now: [`Self::since`] lists what came
    /// after it.
    pub fn mark(&self) -> u64 {
        self.pushed
    }

    /// The entries pushed after `mark`, on every connection, in order.
    pub fn since(&self, mark: u64) -> Vec<(Uuid, usize)> {
        let mut out: Vec<(u64, Uuid, usize)> = self
            .by_connection
            .iter()
            .flat_map(|(id, c)| c.seqs.iter().enumerate().filter(|(_, s)| **s > mark).map(move |(ix, s)| (*s, *id, ix)))
            .collect();
        out.sort_unstable_by_key(|(s, _, _)| *s);
        out.into_iter().map(|(_, id, ix)| (id, ix)).collect()
    }

    /// The connection's agent starts to work there: "Claude Code connected",
    /// once until it stops, leaves or is released.
    pub fn arrive(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        let c = self.conn(connection);
        if c.present || c.agent.is_empty() {
            return;
        }
        c.present = true;
        c.left = None;
        let agent = c.agent.clone();
        self.push(connection, Entry::presence(RunBy::Agent, Some(&agent), format!("{agent} connected"), ""), cx);
    }

    /// The agent was stopped there: it "stopped", when it was there.
    pub fn stopped(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        let c = self.conn(connection);
        if !std::mem::take(&mut c.present) {
            return;
        }
        let agent = c.agent.clone();
        self.push(connection, Entry::presence(RunBy::Agent, Some(&agent), format!("{agent} stopped"), ""), cx);
    }

    /// Agent `agent`'s client went away: "left (its session ended)" where
    /// it was.
    /// QA Run 11b: a clean leave (goodbye) reads "{agent} left" (AGL3); a
    /// drop, which can resume, "{agent} dropped · can resume until 00:24"
    /// (`resume_until`).
    ///
    /// `agent` is the program's name, the key its connections know it by;
    /// `shown` the name the line says: its registered name (Run 12d), never
    /// the program's once it registered.
    pub fn left(&mut self, agent: &str, shown: &str, resume_until: Option<DateTime<Local>>, cx: &mut Context<Self>) {
        let here: Vec<Uuid> = self.by_connection.iter().filter(|(_, c)| c.present && c.agent == agent).map(|(id, _)| *id).collect();
        let title = match resume_until {
            Some(until) => format!("{shown} dropped · can resume until {}", until.format("%H:%M")),
            None => format!("{shown} left"),
        };
        for connection in here {
            let c = self.conn(connection);
            c.present = false;
            c.left = Some(Local::now());
            c.working = None;
            self.push(connection, Entry::presence(RunBy::Agent, Some(agent), title.clone(), ""), cx);
        }
    }

    /// The agent read `tab` or `file`: one line per run of reads of one
    /// place ("read Terminal 2 twice"), a new one after anything else.
    pub fn read(&mut self, connection: Uuid, actor: &str, tab: Option<&Entity<TerminalTab>>, file: Option<&Entity<jnana_query::QueryTab>>, cx: &mut Context<Self>) {
        let same = |e: &Entry| {
            e.tag.as_deref() == Some(READ)
                && e.actor.as_deref() == Some(actor)
                && e.tab.as_ref().map(|w| w.entity_id()) == tab.map(Entity::entity_id)
                && e.file.as_ref().map(|w| w.entity_id()) == file.map(Entity::entity_id)
        };
        let c = self.conn(connection);
        let (old, n) = (c.old, c.entries.len());
        if let Some(last) = c.entries.last_mut().filter(|e| n > old && same(&**e)) {
            last.repeat += 1;
            self.keep(connection, n - 1, cx);
            cx.notify();
            return;
        }
        let entry = Entry {
            by: RunBy::Agent,
            actor: Some(actor.to_string()),
            repeat: 1,
            title: "Read".into(),
            tag: Some(READ.into()),
            tab: tab.map(Entity::downgrade),
            file: file.map(Entity::downgrade),
            ..Entry::default()
        };
        self.push(connection, entry, cx);
    }

    /// The last line (a read just made or folded into) came from code run
    /// step `code` (QA build 5: a run of only reads had no head): it sits
    /// under that run. A folded read keeps its first run's.
    pub fn mark_code_step(&mut self, connection: Uuid, code: Option<(String, u32)>, cx: &mut Context<Self>) {
        let Some(code) = code else { return };
        let c = self.conn(connection);
        let (old, n) = (c.old, c.entries.len());
        if let Some(e) = c.entries.last_mut().filter(|e| n > old && e.code_step.is_none() && e.step.is_none()) {
            e.code_step = Some(code);
            self.keep(connection, n - 1, cx);
            cx.notify();
        }
    }

    /// Updates entry `ix` (an ask that was run gets its block).
    pub fn update(&mut self, connection: Uuid, ix: usize, f: impl FnOnce(&mut Entry), cx: &mut Context<Self>) {
        if let Some(e) = self.conn(connection).entries.get_mut(ix) {
            let before = e.outcome.clone();
            f(e);
            // The user answered what a code run's step left waiting: the
            // run's counts follow (QA pass 2, c11 to c13 said "1 waiting").
            // Deferred: the caller may hold the runs.
            if let (Some(page), Some(end)) = (e.step, e.outcome.as_deref().filter(|o| before.as_deref() != Some(*o)).and_then(answered_end)) {
                cx.defer(move |cx| crate::agents::code::step_answered(connection, page, end, cx));
            }
            self.keep(connection, ix, cx);
            cx.notify();
        }
    }

    pub fn entries(&self, connection: Uuid) -> &[Entry] {
        self.by_connection.get(&connection).map(|c| c.entries.as_slice()).unwrap_or_default()
    }

    /// When entry `ix` was added.
    pub fn entry_time(&self, connection: Uuid, ix: usize) -> Option<DateTime<Local>> {
        self.by_connection.get(&connection).and_then(|c| c.times.get(ix).copied())
    }

    /// For the headless tests: entry `ix` was added at `at` (the log's
    /// times and its 10-minute breaks).
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_time_for_test(&mut self, connection: Uuid, ix: usize, at: DateTime<Local>, cx: &mut Context<Self>) {
        if let Some(t) = self.conn(connection).times.get_mut(ix) {
            *t = at;
            cx.notify();
        }
    }

    /// For the headless screenshots: entry `ix` on `connection` was added
    /// `seconds_ago[ix]` seconds ago (entries past the list keep theirs);
    /// the step rail and "Last step … ago" follow the steps' new times.
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_times_ago_for_test(&mut self, connection: Uuid, seconds_ago: &[i64], cx: &mut Context<Self>) {
        let now = Local::now();
        let c = self.conn(connection);
        for (t, ago) in c.times.iter_mut().zip(seconds_ago) {
            *t = now - chrono::Duration::seconds(*ago);
        }
        c.step_times = c.entries.iter().zip(&c.times).filter(|(e, _)| e.step.is_some()).map(|(_, t)| *t).collect();
        cx.notify();
    }

    /// For the headless screenshots: everything on `connection` happened
    /// `by` earlier (Idle after a quiet minute, how long it has waited).
    #[doc(hidden)]
    #[cfg(any(test, feature = "test-support"))]
    pub fn age_for_test(&mut self, connection: Uuid, by: chrono::Duration, cx: &mut Context<Self>) {
        let c = self.conn(connection);
        for t in c.step_times.iter_mut().chain(c.times.iter_mut()) {
            *t -= by;
        }
        if let Some((t, _)) = c.working.as_mut() {
            *t -= by;
        }
        if let Some(t) = c.waiting_since.as_mut() {
            *t -= by;
        }
        cx.notify();
    }

    /// The entry of step `step`.
    pub fn step_entry(&self, connection: Uuid, step: u32) -> Option<usize> {
        self.entries(connection).iter().position(|e| e.step == Some(step))
    }

    pub fn state(&self, connection: Uuid) -> AgentState {
        self.by_connection.get(&connection).map(|c| c.state.clone()).unwrap_or_default()
    }

    pub fn set_state(&mut self, connection: Uuid, state: AgentState, cx: &mut Context<Self>) {
        let c = self.conn(connection);
        if c.state != state {
            let now = Local::now();
            if let AgentState::Working(what) = &state {
                c.working = Some((now, what.clone()));
            }
            let waits = |s: &AgentState| matches!(s, AgentState::Waiting(_) | AgentState::WaitingOk(_) | AgentState::WaitingCommit(_));
            if !waits(&state) {
                c.waiting_since = None;
            } else if !waits(&c.state) {
                c.waiting_since = Some(now);
            }
            c.state = state;
            // Whether the last step waits is part of what is kept of it.
            let last = c.entries.iter().rposition(|e| e.step.is_some()).filter(|ix| *ix >= c.old);
            if let Some(ix) = last {
                self.keep(connection, ix, cx);
            }
            cx.notify();
        }
    }

    /// Canvas agent-status: what the agent's status on `connection` is
    /// worked out from.
    pub fn facts(&self, connection: Uuid) -> StatusFacts {
        let Some(c) = self.by_connection.get(&connection) else { return StatusFacts::default() };
        // Only this start's: nothing kept from before is a step of now.
        let here = c.entries.get(c.old..).unwrap_or_default();
        let last_step = here.iter().rev().find_map(|e| e.step.map(|n| (n, step_title(e))));
        StatusFacts {
            agent: c.agent.clone(),
            state: c.state.clone(),
            last_step: last_step.zip(c.step_times.last().copied()).map(|((n, title), at)| (n, title, at)),
            last_name: here.iter().rev().find(|e| e.step.is_some()).and_then(|e| e.name.clone()),
            step_times: c.step_times.clone(),
            working: c.working.clone(),
            waiting_since: c.waiting_since,
            released: c.released.clone(),
            left: c.left,
        }
    }

    /// The connections an agent worked on (the 1 s status tick).
    pub fn connections(&self) -> Vec<Uuid> {
        self.by_connection.iter().filter(|(_, c)| !c.agent.is_empty()).map(|(id, _)| *id).collect()
    }

    /// The user released `connection` from `agent` (Release): the page
    /// says "No agent holds …" until an agent works there again.
    pub fn set_released(&mut self, connection: Uuid, agent: &str, cx: &mut Context<Self>) {
        let c = self.conn(connection);
        c.released = Some((Local::now(), agent.to_string()));
        c.present = false;
        c.state = AgentState::Idle;
        c.waiting_since = None;
        c.working = None;
        cx.notify();
    }

    /// The first connection whose agent waits for the user's OK to write:
    /// the connection, the agent's name, and what it wants.
    pub fn waiting_ok(&self) -> Option<(Uuid, String, String)> {
        self.by_connection.iter().find_map(|(id, c)| match &c.state {
            AgentState::WaitingOk(what) => Some((*id, c.agent.clone(), what.clone())),
            _ => None,
        })
    }

    /// 14a (canvas decision 3): the connection whose transaction an agent
    /// waits on, and the agent.
    pub fn waiting_commit(&self) -> Option<(Uuid, String)> {
        self.by_connection.iter().find_map(|(id, c)| match &c.state {
            AgentState::WaitingCommit(_) => Some((*id, c.agent.clone())),
            _ => None,
        })
    }

    /// The wait the status bar names (Run 6, LN7): the `front`
    /// connection's first, as header line 2 does; else an OK anywhere, else
    /// a Commit anywhere. `(connection, agent, commit)`: `commit` is a
    /// wait for the user's Commit or Roll back, else for their OK.
    pub fn wait_first(&self, front: Option<Uuid>) -> Option<(Uuid, String, bool)> {
        let of = |id: &Uuid, c: &Connection| match &c.state {
            AgentState::WaitingOk(_) => Some((*id, c.agent.clone(), false)),
            AgentState::WaitingCommit(_) => Some((*id, c.agent.clone(), true)),
            _ => None,
        };
        front
            .and_then(|f| self.by_connection.get(&f).and_then(|c| of(&f, c)))
            .or_else(|| self.waiting_ok().map(|(id, agent, _)| (id, agent, false)))
            .or_else(|| self.waiting_commit().map(|(id, agent)| (id, agent, true)))
    }

    /// The agent was stopped, or left: its state is idle.
    pub fn end(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        let c = self.conn(connection);
        c.state = AgentState::Idle;
        cx.notify();
    }
}

/// A step as the status line names it: its query's name, else its title's
/// first line ("Ran statement 2 of retest.sql").
fn step_title(e: &Entry) -> String {
    let text = e.name.as_deref().unwrap_or(&e.title);
    text.lines().next().unwrap_or_default().trim().to_string()
}

/// How a step ended, by the outcome the user's answer gave its entry; `None`
/// while it still waits or runs, or for words that say neither.
fn answered_end(outcome: &str) -> Option<crate::agents::code::run::StepEnd> {
    use crate::agents::code::run::StepEnd;
    let o = outcome.trim().to_lowercase();
    Some(match o.as_str() {
        "running" | "still running" | "still open" | "waits for the user" | "waiting" | "timed out" => return None,
        "declined" | "not now" | "cancelled at the confirmation" => StepEnd::Declined,
        o if o.starts_with("not run: the user chose") => StepEnd::Declined,
        o if o.starts_with("not run") || o.starts_with("cancelled") || o == "stopped" => StepEnd::Cancelled,
        "error" | "failed" | "not sent" | "outcome unknown" => StepEnd::Failed,
        "refused" => StepEnd::Refused,
        "done" | "ran" | "turned on" | "committed" | "committed automatically" | "approved" | "confirmed" | "rolled back" => StepEnd::Done,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run 10: a row keeps the agent's name it was written with; a later
    /// name (another session of the same program) never renames it.
    #[gpui_kit::test]
    fn a_row_keeps_its_agents_name(cx: &mut gpui_kit::TestAppContext) {
        let shop = Uuid::new_v4();
        let steps = cx.update(AgentSteps::global);
        let ix = steps.update(cx, |s, cx| {
            let ix = s.push(shop, Entry { actor: Some("Claude Code".into()), title: "Opened Terminal 1".into(), ..Entry::default() }, cx);
            s.name_row(shop, ix, "Qa30Bot".into(), cx);
            s.name_row(shop, ix, "Qa31Bot".into(), cx);
            ix
        });
        cx.run_until_parked();
        steps.read_with(cx, |s, _| assert_eq!(s.entries(shop)[ix].agent_name.as_deref(), Some("Qa30Bot")));
    }

    /// Run 6 (LN7): Shop waits for the user's Commit and Orcl for an OK.
    /// The status bar names the front connection's wait first, whichever
    /// kind; with nothing waiting in front, an OK anywhere comes first.
    #[gpui_kit::test]
    fn the_front_connections_wait_comes_first(cx: &mut gpui_kit::TestAppContext) {
        let (shop, orcl, other) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let steps = cx.update(AgentSteps::global);
        steps.update(cx, |s, cx| {
            s.set_agent(shop, "Qa21Bot", cx);
            s.set_agent(orcl, "Qa22Bot", cx);
            s.set_state(shop, AgentState::WaitingCommit("Terminal 1".into()), cx);
            s.set_state(orcl, AgentState::WaitingOk("It wants to write in Terminal 1".into()), cx);
            assert_eq!(s.wait_first(Some(shop)), Some((shop, "Qa21Bot".to_string(), true)), "Shop in front: its Commit");
            assert_eq!(s.wait_first(Some(orcl)), Some((orcl, "Qa22Bot".to_string(), false)), "Orcl in front: its OK");
            assert_eq!(s.wait_first(Some(other)), Some((orcl, "Qa22Bot".to_string(), false)), "nothing in front: an OK anywhere");
            s.set_state(orcl, AgentState::Idle, cx);
            assert_eq!(s.wait_first(Some(other)), Some((shop, "Qa21Bot".to_string(), true)), "then a Commit anywhere");
        });
        assert_eq!(
            crate::agents::status_wait_words("Qa21Bot", "Shop", true),
            "Qa21Bot is waiting for your Commit or Roll back on Shop"
        );
    }

    /// Canvas agent-status: a step is timed, Working is remembered after
    /// it ends (shown at least 1 s), and a new step ends "released".
    #[gpui_kit::test]
    fn facts_follow_steps_and_release(cx: &mut gpui_kit::TestAppContext) {
        let c = Uuid::new_v4();
        let steps = cx.update(AgentSteps::global);
        steps.update(cx, |s, cx| {
            s.set_agent(c, "Claude Code", cx);
            s.set_released(c, "Claude Code", cx);
            let n = s.next_step(c);
            let entry = Entry { step: Some(n), by: RunBy::Agent, title: "Ran statement 2 of retest.sql".into(), ..Entry::default() };
            s.push(c, entry, cx);
            s.set_state(c, AgentState::Working("Running a statement".into()), cx);
            s.set_state(c, AgentState::Idle, cx);
            let f = s.facts(c);
            assert!(f.released.is_none(), "a new step ends the release");
            assert_eq!(f.last_step.as_ref().map(|(n, t, _)| (*n, t.as_str())), Some((1, "Ran statement 2 of retest.sql")));
            assert_eq!(f.working.as_ref().map(|(_, w)| w.as_str()), Some("Running a statement"));
            assert_eq!(f.step_times.len(), 1);
            s.set_state(c, AgentState::WaitingCommit("Terminal 1".into()), cx);
            assert!(s.facts(c).waiting_since.is_some());
        });
    }

    /// Presence: "connected" once until it stops or leaves; reads of one
    /// place fold until something else comes; `since` lists what a call
    /// added, in order, across connections.
    #[gpui_kit::test]
    fn presence_reads_and_what_a_call_added(cx: &mut gpui_kit::TestAppContext) {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let steps = cx.update(AgentSteps::global);
        steps.update(cx, |s, cx| {
            s.set_agent(a, "Claude Code", cx);
            s.arrive(a, cx);
            s.arrive(a, cx);
            assert_eq!(s.entries(a).len(), 1, "connected once");
            assert_eq!(s.entries(a)[0].title, "Claude Code connected");
            let mark = s.mark();
            s.read(a, "Claude Code", None, None, cx);
            s.read(a, "Claude Code", None, None, cx);
            assert_eq!((s.entries(a).len(), s.entries(a)[1].repeat), (2, 2), "two reads, one line");
            s.push(b, Entry { title: "Ran".into(), ..Entry::default() }, cx);
            s.read(a, "Claude Code", None, None, cx);
            assert_eq!(s.since(mark), [(a, 1), (b, 0)], "a fold adds nothing");
            s.push(a, Entry { step: Some(1), title: "Ran".into(), ..Entry::default() }, cx);
            s.read(a, "Claude Code", None, None, cx);
            assert_eq!(s.entries(a).len(), 4, "a read after a step is a new line");
            s.left("Claude Code", "Claude Code", None, cx);
            s.stopped(a, cx);
            let titles: Vec<&str> = s.entries(a).iter().map(|e| e.title.as_str()).collect();
            assert_eq!(titles.last(), Some(&"Claude Code left"), "left once; nothing to stop after");
            s.arrive(a, cx);
            s.stopped(a, cx);
            let titles: Vec<&str> = s.entries(a).iter().rev().take(2).map(|e| e.title.as_str()).collect();
            assert_eq!(titles, ["Claude Code stopped", "Claude Code connected"]);
        });
    }

    #[gpui_kit::test]
    fn steps_count_per_connection(cx: &mut gpui_kit::TestAppContext) {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let steps = cx.update(AgentSteps::global);
        steps.update(cx, |s, _| {
            assert_eq!(s.next_step(a), 1);
            assert_eq!(s.next_step(a), 2);
            assert_eq!(s.next_step(b), 1);
        });
    }

    /// QA pass 2: the answer's outcome ends a waiting step; a Cancel or an
    /// Esc is declined or not run, never failed.
    #[test]
    fn an_answer_ends_a_waiting_step() {
        use crate::agents::code::run::StepEnd;
        assert_eq!(answered_end("declined"), Some(StepEnd::Declined));
        assert_eq!(answered_end("not run: the user chose Don't run"), Some(StepEnd::Declined));
        assert_eq!(answered_end("cancelled at the confirmation"), Some(StepEnd::Declined));
        assert_eq!(answered_end("not run: no answer"), Some(StepEnd::Cancelled));
        assert_eq!(answered_end("cancelled: you released the connection"), Some(StepEnd::Cancelled));
        assert_eq!(answered_end("error"), Some(StepEnd::Failed));
        assert_eq!(answered_end("waits for the user"), None);
        assert_eq!(answered_end("still running"), None);
    }
}
