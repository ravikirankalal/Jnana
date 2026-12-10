//! What the agent did on each connection in agent mode (phase 9,
//! docs/PHASE9.md decision 3): its numbered steps, the user's own runs in
//! the same terminals, and the agent's state. Only the
//! record: the Agent page draws it, the agents' tools and the workspace
//! write it. A block's outcome is read from the block itself, so nothing
//! here goes stale.

use std::collections::HashMap;

use chrono::{DateTime, Local};
use gpui_kit::{App, AppContext as _, Context, Entity, Global, WeakEntity};
use jnana_terminal::{RunBy, TerminalTab};
use uuid::Uuid;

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
#[derive(Debug, Clone)]
pub struct Entry {
    /// The agent's step number; `None` for the user's own runs.
    pub step: Option<u32>,
    pub by: RunBy,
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
    /// A word after the name: "dry run", "explain", "waiting", "approved".
    pub tag: Option<String>,
    /// A step on a file or tab keeps its action as header and lists the
    /// queries it touched: (name, or "Query N", and SQL).
    pub queries: Vec<(String, String)>,
}

#[derive(Default)]
struct Connection {
    agent: String,
    entries: Vec<Entry>,
    /// When each entry was added (the log's times and its breaks).
    times: Vec<DateTime<Local>>,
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
    /// Entries that carry what the agent was told (a reconnect, board f4),
    /// by entry index.
    told: HashMap<usize, Told>,
}

/// An entry's line under its header and the exact answer the agent got
/// (canvas terminal-offline, board f4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// "Reconnected on attempt 2 of 3 (attempt 1 didn’t answer) · pid 41822 · Why: “…”".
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
    pub step_times: Vec<DateTime<Local>>,
    pub working: Option<(DateTime<Local>, String)>,
    pub waiting_since: Option<DateTime<Local>>,
    pub released: Option<(DateTime<Local>, String)>,
}

/// Activity of agents, per connection.
#[derive(Default)]
pub struct AgentSteps {
    by_connection: HashMap<Uuid, Connection>,
    /// The entry the user selected on the Agent page.
    pub selected: Option<(Uuid, usize)>,
}

struct GlobalSteps(Entity<AgentSteps>);
impl Global for GlobalSteps {}

impl AgentSteps {
    pub fn global(cx: &mut App) -> Entity<AgentSteps> {
        if let Some(g) = cx.try_global::<GlobalSteps>() {
            return g.0.clone();
        }
        let e = cx.new(|_| AgentSteps::default());
        cx.set_global(GlobalSteps(e.clone()));
        e
    }

    pub fn try_global(cx: &App) -> Option<Entity<AgentSteps>> {
        cx.try_global::<GlobalSteps>().map(|g| g.0.clone())
    }

    fn conn(&mut self, connection: Uuid) -> &mut Connection {
        self.by_connection.entry(connection).or_default()
    }

    /// The agent working on `connection` (its name), set when it starts.
    pub fn set_agent(&mut self, connection: Uuid, name: &str, cx: &mut Context<Self>) {
        self.conn(connection).agent = name.to_string();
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
        let c = self.conn(connection);
        let now = Local::now();
        // An agent's step: the rail and "Last step" count it, and a
        // connection it works on again is no longer "released".
        if entry.step.is_some() {
            c.step_times.retain(|t| now.signed_duration_since(*t) <= chrono::Duration::minutes(crate::agent_status::RAIL_MINUTES));
            c.step_times.push(now);
            c.released = None;
        }
        c.entries.push(entry);
        c.times.push(now);
        cx.notify();
        c.entries.len() - 1
    }

    /// Adds an entry with what the agent was told; returns its index.
    pub fn push_told(&mut self, connection: Uuid, entry: Entry, told: Told, cx: &mut Context<Self>) -> usize {
        let ix = self.push(connection, entry, cx);
        self.conn(connection).told.insert(ix, told);
        ix
    }

    /// What the agent was told on entry `ix`, when it carries it.
    pub fn told(&self, connection: Uuid, ix: usize) -> Option<&Told> {
        self.by_connection.get(&connection).and_then(|c| c.told.get(&ix))
    }

    /// Updates entry `ix` (an ask that was run gets its block).
    pub fn update(&mut self, connection: Uuid, ix: usize, f: impl FnOnce(&mut Entry), cx: &mut Context<Self>) {
        if let Some(e) = self.conn(connection).entries.get_mut(ix) {
            f(e);
            cx.notify();
        }
    }

    /// Whether a user's run (tab, block) is already listed.
    pub fn has_block(&self, connection: Uuid, tab: &Entity<TerminalTab>, block: u64) -> bool {
        self.by_connection.get(&connection).is_some_and(|c| {
            c.entries.iter().any(|e| e.block == Some(block) && e.tab.as_ref().is_some_and(|t| t.entity_id() == tab.entity_id()))
        })
    }

    pub fn entries(&self, connection: Uuid) -> &[Entry] {
        self.by_connection.get(&connection).map(|c| c.entries.as_slice()).unwrap_or_default()
    }

    /// When entry `ix` was added.
    pub fn entry_time(&self, connection: Uuid, ix: usize) -> Option<DateTime<Local>> {
        self.by_connection.get(&connection).and_then(|c| c.times.get(ix).copied())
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
            cx.notify();
        }
    }

    /// Canvas agent-status: what the agent's status on `connection` is
    /// worked out from.
    pub fn facts(&self, connection: Uuid) -> StatusFacts {
        let Some(c) = self.by_connection.get(&connection) else { return StatusFacts::default() };
        let last_step = c.entries.iter().rev().find_map(|e| e.step.map(|n| (n, step_title(e))));
        StatusFacts {
            agent: c.agent.clone(),
            state: c.state.clone(),
            last_step: last_step.zip(c.step_times.last().copied()).map(|((n, title), at)| (n, title, at)),
            step_times: c.step_times.clone(),
            working: c.working.clone(),
            waiting_since: c.waiting_since,
            released: c.released.clone(),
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

    /// Agent mode went off, or the agent left: its state is idle.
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

#[cfg(test)]
mod tests {
    use super::*;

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
            let entry = Entry { step: Some(n), by: RunBy::Agent, title: "Ran statement 2 of retest.sql".into(), reason: String::new(), tab: None, block: None, file: None, outcome: None, name: None, sql: None, tag: None, queries: Vec::new() };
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
}
