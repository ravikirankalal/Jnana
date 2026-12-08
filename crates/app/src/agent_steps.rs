//! What the agent did on each connection in agent mode (phase 9,
//! docs/PHASE9.md decision 3): its numbered steps, the user's own runs in
//! the same terminals, and the agent's state. Only the
//! record: the Agent page draws it, the agents' tools and the workspace
//! write it. A block's outcome is read from the block itself, so nothing
//! here goes stale.

use std::collections::HashMap;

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
    last_step: u32,
    state: AgentState,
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
        c.entries.push(entry);
        cx.notify();
        c.entries.len() - 1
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
            c.state = state;
            cx.notify();
        }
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

#[cfg(test)]
mod tests {
    use super::*;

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
