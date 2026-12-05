//! What the agent did on each connection in agent mode (phase 9,
//! docs/PHASE9.md decision 3): its numbered steps, the user's own runs in
//! the same terminals, the agent's state, and its open question. Only the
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
    /// An outcome that isn't a block's ("declined", "answered").
    pub outcome: Option<String>,
}

/// A question the agent asks the user (decision 9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub id: u64,
    pub step: u32,
    pub text: String,
    /// Label and an optional detail line.
    pub options: Vec<(String, Option<String>)>,
    pub allow_other: bool,
    /// The user's answer, once given; "" when skipped.
    pub answer: Option<String>,
}

#[derive(Default)]
struct Connection {
    agent: String,
    entries: Vec<Entry>,
    last_step: u32,
    state: AgentState,
    question: Option<Question>,
}

/// Activity of agents, per connection.
#[derive(Default)]
pub struct AgentSteps {
    by_connection: HashMap<Uuid, Connection>,
    next_question: u64,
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

    /// Asks a question on `connection`; replaces an unanswered one.
    pub fn ask(&mut self, connection: Uuid, mut q: Question, cx: &mut Context<Self>) -> u64 {
        self.next_question += 1;
        q.id = self.next_question;
        let id = q.id;
        self.conn(connection).question = Some(q);
        cx.notify();
        id
    }

    pub fn question(&self, connection: Uuid) -> Option<&Question> {
        self.by_connection.get(&connection).and_then(|c| c.question.as_ref())
    }

    /// The user answered (or skipped, with "").
    pub fn answer(&mut self, connection: Uuid, answer: String, cx: &mut Context<Self>) {
        if let Some(q) = self.conn(connection).question.as_mut() {
            q.answer = Some(answer);
            cx.notify();
        }
    }

    /// The answer to question `id`, once given; the question is cleared
    /// when its answer is taken.
    pub fn take_answer(&mut self, connection: Uuid, id: u64, cx: &mut Context<Self>) -> Option<String> {
        let c = self.conn(connection);
        let answered = c.question.as_ref().filter(|q| q.id == id).and_then(|q| q.answer.clone());
        if answered.is_some() {
            c.question = None;
            cx.notify();
        }
        answered
    }

    /// Agent mode went off, or the agent left: its question goes, and its
    /// state is idle.
    pub fn end(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        let c = self.conn(connection);
        c.question = None;
        c.state = AgentState::Idle;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn steps_count_per_connection_and_questions_take_their_answer(cx: &mut gpui_kit::TestAppContext) {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let steps = cx.update(AgentSteps::global);
        steps.update(cx, |s, cx| {
            assert_eq!(s.next_step(a), 1);
            assert_eq!(s.next_step(a), 2);
            assert_eq!(s.next_step(b), 1);
            let q = Question { id: 0, step: 3, text: "Which table?".into(), options: vec![("a".into(), None)], allow_other: true, answer: None };
            let id = s.ask(a, q, cx);
            assert_eq!(s.take_answer(a, id, cx), None);
            s.answer(a, "a".into(), cx);
            assert_eq!(s.take_answer(a, id, cx), Some("a".into()));
            assert!(s.question(a).is_none());
        });
    }
}
