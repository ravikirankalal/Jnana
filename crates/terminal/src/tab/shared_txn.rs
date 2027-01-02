//! What the terminal says of a transaction the user and agents share (#282):
//! whether an agent's statement there asks as a write, the bar's words, the
//! line saying who ended whose part, and the user's statements to run again.
//!
//! Not here: the card (`approval`), the bar's look
//! (`jnana_ui::system::CommitBar`), drawing it (`view.rs`), whose a change is
//! and what is a plain read (`jnana-db`'s session).

use gpui_kit::{App, Context};
use jnana_connections::ConnectionRegistry;
use jnana_db::{AgentEnded, AgentNote, EndedHow, Engine, Party, Verdict, Who};

use super::approval::AnswerLine;
use super::{TerminalEvent, TerminalTab};
use crate::block::RunBy;

/// Whose the changes in the open transaction are.
#[derive(Debug, Clone, Default)]
pub(crate) struct SharedParts {
    /// The user's counted changes, with what agents let go of.
    pub yours: usize,
    /// Each agent's counted changes.
    pub agents: Vec<(String, usize)>,
    /// It may hold more than anyone counted.
    pub uncounted: bool,
    /// An agent ran something in it.
    pub agent_ran: bool,
    /// Something of the user's can be saved or lost in it.
    pub persons: bool,
}

impl SharedParts {
    fn total(&self) -> usize {
        self.yours + self.agents.iter().map(|(_, n)| n).sum::<usize>()
    }
}

fn changes(n: usize) -> String {
    jnana_db::fmt::counted(n as u64, "change")
}

/// The bar's title and note; `on`: " on Shop", " on Shop (Production)".
pub(super) fn bar_words(parts: &SharedParts, on: &str) -> (String, String) {
    let SharedParts { yours, agents, .. } = parts;
    let total = parts.total();
    if parts.uncounted {
        let mut of = vec![format!("{} of yours", changes(*yours))];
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
fn ended_words(parts: &SharedParts, by: Option<&str>, committed: bool) -> Option<String> {
    let SharedParts { yours, agents, .. } = parts;
    let total = parts.total();
    let did = if committed { "committed" } else { "rolled back" };
    match by {
        Some(agent) if *yours > 0 => {
            let of = if *yours == total { "all yours".to_string() } else { format!("{yours} of them yours") };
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
    /// Whether the agent's `sql` asks here because the user's transaction is
    /// open: anything but a plain read. `session`: its session token, by
    /// which the send names it; `guest`: an agent working in the user's own
    /// terminal.
    pub fn asks_in_yours(&self, sql: &str, session: Option<&str>, guest: Option<&str>) -> bool {
        let Some(user) = self.session() else { return false };
        let Some(program) = guest.map(str::to_string).or_else(|| self.agent_name().map(str::to_string)) else { return false };
        let note = AgentNote { agent_name: Some(self.shown_agent_name(&program).into()), name: program.into(), session: session.map(Into::into), ..Default::default() };
        let who = Who::Agent(Some(note));
        jnana_db::sql::split_statements_in(sql, self.engine, user.server_settings()).iter().any(|s| matches!(user.judge(s, &who), Verdict::Write))
    }

    /// Whose changes the open transaction holds, where something of the
    /// user's is in it or an agent ran in it.
    pub(super) fn txn_parts(&self, cx: &App) -> Option<SharedParts> {
        #[cfg(test)]
        if let Some(parts) = &self.simulated_parts {
            return Some(parts.clone());
        }
        let txn = ConnectionRegistry::global(cx).read(cx).txn(self.session_key()?)?;
        let shares = &txn.held().shares;
        let mut parts = SharedParts {
            uncounted: txn.writes.uncounted() || shares.iter().any(|s| s.uncounted),
            agent_ran: shares.iter().any(|s| matches!(s.by, Party::Agent(_))),
            persons: jnana_db::persons_stake(&txn.writes),
            ..Default::default()
        };
        for write in txn.writes.entries() {
            match &write.by {
                Some(Party::Agent(agent)) if !write.released => match parts.agents.iter_mut().find(|(name, _)| name.as_str() == &*agent.name) {
                    Some((_, n)) => *n += 1,
                    None => parts.agents.push((agent.name.to_string(), 1)),
                },
                _ => parts.yours += 1,
            }
        }
        (parts.agent_ran || parts.persons).then_some(parts)
    }

    /// What the bar of a shared transaction counts: one the user and an agent
    /// are both in.
    pub(super) fn shared_parts(&self, cx: &App) -> Option<SharedParts> {
        self.txn_parts(cx).filter(|p| p.agent_ran && p.persons)
    }

    /// Headless tests: the next blocks stand in a transaction holding `parts`,
    /// which a simulated run has no session to say.
    #[cfg(test)]
    pub(crate) fn simulate_shared_txn(&mut self, parts: Option<SharedParts>) {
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
    /// in it: their statements to run again, and, where it was the server's
    /// doing or unseen, what happened, said in front.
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
            // Its own ROLLBACK: the line under its block says so already.
            EndedHow::ByAgent => None,
            EndedHow::RolledBack => {
                let lost = match n {
                    0 => "what you had changed or locked in it is lost".to_string(),
                    1 => "your change is lost".to_string(),
                    n => format!("your {n} changes are lost"),
                };
                Some(format!("{server} rolled back the whole transaction{why} in {agent}’s {verb}: {lost}."))
            }
            EndedHow::Program => {
                let what = match n {
                    0 => "your changes".to_string(),
                    1 => "your change".to_string(),
                    n => format!("your {n} changes"),
                };
                Some(format!("{agent}’s {verb} ended the transaction with {what} in it. Jnana can’t tell whether they were saved or lost."))
            }
        };
        if let Some(head) = head.clone() {
            self.shared_seen = None;
            self.add_answer(AnswerLine { text: head, declined: true });
        }
        // Something uncounted of the user's went too: never silent, and the
        // list is never said to be all.
        if !ended.yours.is_empty() || ended.more {
            let mut to_run: Vec<String> = ended.yours.iter().map(|sql| format!("{};", sql.trim().trim_end_matches(';'))).collect();
            if ended.more {
                to_run.push("There may have been more.".into());
            }
            self.add_answer(AnswerLine { text: format!("To run again:\n{}", to_run.join("\n")), declined: false });
        }
        if let Some(line) = head {
            cx.emit(TerminalEvent::SharedEnd { line, in_front: true });
        }
        cx.notify();
    }
}
