//! What the terminal says of a transaction the user and agents share (#282):
//! the bar's words, the line saying who ended whose part, and what the user is
//! told in front where an agent's statement ended it unasked or unseen.
//!
//! Not here: the card that asks first (`door_card`), the bar's look
//! (`jnana_ui::system::CommitBar`), drawing it (`view.rs`), whose a change is
//! (`jnana-db`'s session).

use gpui_kit::{App, Context};
use jnana_connections::ConnectionRegistry;
use jnana_db::{AgentEnded, EndedHow, Engine, Party, Stake};

use super::approval::AnswerLine;
use super::{TerminalEvent, TerminalTab};
use crate::block::RunBy;

/// The counted changes of the user's, and of each agent.
fn counts(parts: &[Stake]) -> (usize, Vec<(String, usize)>) {
    let yours = parts.iter().filter(|s| s.by == Party::You).map(|s| s.writes.len()).sum();
    let agents = parts
        .iter()
        .filter_map(|s| match &s.by {
            Party::Agent(agent) => Some((agent.name.to_string(), s.writes.len())),
            Party::You => None,
        })
        .filter(|(_, n)| *n > 0)
        .collect();
    (yours, agents)
}

fn changes(n: usize) -> String {
    jnana_db::fmt::counted(n as u64, "change")
}

/// The bar's title and note; `on`: " on Shop", " on Shop (Production)".
pub(super) fn bar_words(parts: &[Stake], on: &str) -> (String, String) {
    let (yours, agents) = counts(parts);
    let total = yours + agents.iter().map(|(_, n)| n).sum::<usize>();
    if parts.iter().any(|s| s.uncounted) {
        let mut of = vec![format!("{} of yours", changes(yours))];
        of.extend(agents.iter().map(|(name, n)| format!("{n} of {name}’s")));
        return (
            format!("Not committed{on}: {}", of.join(", ")),
            "Whether it holds more isn’t known. Commit saves it all, Roll back undoes it all.".into(),
        );
    }
    if total == 0 {
        return (format!("Not committed{on}: rows are locked"), "Commit or Roll back lets them go.".into());
    }
    let of = if agents.is_empty() {
        match total {
            1 => "yours".to_string(),
            2 => "both yours".to_string(),
            _ => "all yours".to_string(),
        }
    } else {
        let mut of = vec![format!("{yours} yours")];
        of.extend(agents.iter().map(|(name, n)| format!("{n} {name}’s")));
        of.join(", ")
    };
    let note = match (total, agents.is_empty()) {
        (1, _) => "Commit saves it, Roll back undoes it.",
        (_, true) => "Commit saves them, Roll back undoes them.",
        _ => "Commit saves them all, Roll back undoes them all.",
    };
    (format!("{} not committed{on}: {of}", changes(total)), note.into())
}

/// Who committed or rolled back what of whom; `None` where nothing counted
/// was another's. `by`: an agent, `None` for the user.
fn ended_words(parts: &[Stake], by: Option<&str>, committed: bool) -> Option<String> {
    let (yours, agents) = counts(parts);
    let total = yours + agents.iter().map(|(_, n)| n).sum::<usize>();
    let did = if committed { "committed" } else { "rolled back" };
    match by {
        Some(agent) if yours > 0 => {
            let of = if yours == total { "all yours".to_string() } else { format!("{yours} of them yours") };
            Some(format!("{agent} {did} {}, {of}", changes(total)))
        }
        None if !agents.is_empty() => {
            let of: Vec<String> = agents.iter().map(|(name, n)| format!("{n} of them {name}’s")).collect();
            Some(format!("You {did} {}, {}", changes(total), of.join(", ")))
        }
        _ => None,
    }
}

impl TerminalTab {
    /// What is in the open transaction, where the user and an agent are both
    /// in it: something of the user's, and a statement of an agent's.
    pub(super) fn shared_parts(&self, cx: &App) -> Option<Vec<Stake>> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(parts) = &self.simulated_parts {
            return Some(parts.clone());
        }
        let txn = ConnectionRegistry::global(cx).read(cx).txn(self.session_key()?)?;
        let agent_ran = txn.held().shares.iter().any(|s| matches!(s.by, Party::Agent(_)));
        let parts = jnana_db::stakes(&txn.writes);
        (agent_ran && parts.first().is_some_and(|s| s.by == Party::You)).then_some(parts)
    }

    /// Headless tests: the next blocks stand in a transaction holding `parts`,
    /// which a simulated run has no session to say.
    #[cfg(any(test, feature = "test-support"))]
    pub fn simulate_shared_txn(&mut self, parts: Option<Vec<Stake>>) {
        self.simulated_txn_open = parts.is_some();
        self.shared_seen.clone_from(&parts);
        self.simulated_parts = parts;
    }

    /// The shared transaction ended (`committed`) by the last block: who ended
    /// what of whom, under it. An agent's own end over the user's changes is
    /// said in Activity too.
    pub(super) fn say_shared_end(&mut self, committed: bool, cx: &mut Context<Self>) {
        let Some(parts) = self.shared_seen.take() else { return };
        let Some(block) = self.blocks.last() else { return };
        let agent = block.agent.as_ref().filter(|_| block.run_by == RunBy::Agent);
        let right = match agent {
            Some(a) if a.always_allowed.is_some() => " · Always allow",
            Some(a) if a.approved.is_some() => " · you allowed it",
            _ => "",
        };
        let by = agent.map(|a| self.block_agent_shown(a));
        if by.is_none() && !matches!(block.run_by, RunBy::You | RunBy::Assisted) {
            return;
        }
        let Some(words) = ended_words(&parts, by.as_deref(), committed) else { return };
        if by.is_some() {
            cx.emit(TerminalEvent::SharedEnd { line: words.clone(), in_front: false });
        }
        self.add_answer(AnswerLine { text: format!("{words}{right}"), declined: false });
        cx.notify();
    }

    /// An agent's statement ended a transaction with something of the user's
    /// in it, by the server's doing or unseen: said in front, with their
    /// statements to run again.
    pub fn tell_agent_ended(&mut self, ended: AgentEnded, cx: &mut Context<Self>) {
        let server = match self.engine {
            Engine::MySql => "MySQL",
            Engine::Oracle => "Oracle",
            Engine::Postgres => "PostgreSQL",
        };
        let verb = jnana_db::sql::leading_keywords(&ended.statement, 1).into_iter().next().unwrap_or_else(|| "statement".into());
        // Why, where the error under the statement says it.
        let said = |code: &str| self.blocks.last().is_some_and(|b| b.lines.iter().any(|l| l.text.contains(code)));
        let why = if said("ERROR 1213") {
            " because of a deadlock"
        } else if said("ERROR 1205") {
            " because a lock wait ran out"
        } else {
            ""
        };
        let (agent, n) = (&ended.agent, ended.yours.len());
        let head = match ended.how {
            EndedHow::RolledBack => {
                let lost = match n {
                    0 => "what you had changed or locked in it is lost".to_string(),
                    1 => "your change is lost".to_string(),
                    n => format!("your {n} changes are lost"),
                };
                format!("{server} rolled back the whole transaction{why} in {agent}’s {verb}: {lost}.")
            }
            EndedHow::Program => {
                let what = match n {
                    0 => "your changes".to_string(),
                    1 => "your change".to_string(),
                    n => format!("your {n} changes"),
                };
                format!("{agent}’s {verb} ended the transaction with {what} in it. Jnana can’t tell whether they were saved or lost.")
            }
        };
        self.shared_seen = None;
        self.add_answer(AnswerLine { text: head.clone(), declined: true });
        if !ended.yours.is_empty() {
            let to_run: Vec<String> = ended.yours.iter().map(|sql| format!("{};", sql.trim().trim_end_matches(';'))).collect();
            self.add_answer(AnswerLine { text: format!("To run again:\n{}", to_run.join("\n")), declined: false });
        }
        cx.emit(TerminalEvent::SharedEnd { line: head, in_front: true });
        cx.notify();
    }
}
