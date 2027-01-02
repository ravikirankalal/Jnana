//! An agent's statement in a transaction that isn't all its own (#282): what
//! goes around it so that its failure costs nobody else, PostgreSQL's
//! savepoint, and what is said where MySQL rolled back everything all the
//! same.
//!
//! Not here: whose the transaction is (`session.rs`), whether the statement
//! may run at all (`exec`, the gate and `session/door.rs`).

use super::*;
use crate::session::{AgentParty, Party, is_savepoint_statement};

/// Said with the error of an agent's statement whose savepoint Jnana went back
/// to.
pub(super) const ONLY_THIS_UNDONE: &str = "Only this statement was undone: the transaction goes on, with what was in it.";

/// Said where PostgreSQL found a conflict with another session (SQLSTATE
/// 40001): going back works, and the COMMIT may fail all the same, losing
/// everything in the transaction.
pub(super) const CONFLICT_MAY_LOSE_ALL: &str =
    "Only this statement was undone, but the server found a conflict with another session: the transaction’s COMMIT may still fail, and everything in it would be lost.";

/// Said where going back to that savepoint failed.
pub(super) const NOT_KNOWN_KEPT: &str =
    "Jnana couldn’t go back to before this statement, so what is left of the transaction isn’t known: nothing of it is to be counted on.";

/// Said where the failure took the whole transaction with it.
pub(super) const TXN_GONE: &str = "The transaction that was open here is gone with it: nothing of it is to be counted on.";

/// Said of an agent's CALL or block that failed part-way on MySQL.
pub(super) const CALL_MAY_HAVE_LEFT: &str = "It failed part-way: changes it made may still be in the transaction.";

/// An agent's statement that ended a transaction with something of the
/// person's in it, unasked or unseen: what they are to be told in front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEnded {
    pub agent: String,
    pub statement: String,
    pub how: EndedHow,
    /// The person's counted statements that were in it.
    pub yours: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndedHow {
    /// The server rolled it all back: a deadlock, a lock wait.
    RolledBack,
    /// A CALL or block ended it; saved or lost isn't known from that alone.
    Program,
}

/// A savepoint of Jnana's own, and the transaction it is in.
pub(super) struct Shield {
    name: String,
    txn: Option<TxnId>,
}

/// What the person had in the transaction as an agent's statement went into
/// it, for what is said if the server rolls it all back.
pub(super) struct PersonsPart {
    txn: TxnId,
    writes: Vec<String>,
    /// A change or a lock of theirs, counted or not.
    something: bool,
}

impl UserSession {
    /// Whether the open transaction holds anything that isn't `agent`'s own:
    /// someone else opened it, or ran something in it.
    pub(super) fn shared_with_others(&self, agent: &AgentParty) -> bool {
        let own = Party::Agent(agent.clone());
        self.snapshot().txn.is_some_and(|t| {
            let held = t.held();
            held.opened_by.as_ref() != Some(&own) || held.shares.iter().any(|s| s.by != own || s.released)
        })
    }

    /// PostgreSQL: a savepoint of Jnana's own before an agent's statement, by
    /// a name no one else uses, also before one that begins or ends a
    /// transaction: such a one that fails breaks the transaction as any other.
    /// None in a transaction that has failed already, where a savepoint
    /// can't be set and the agent's own `ROLLBACK TO` may repair it. `Err`:
    /// it couldn't be set, so the statement isn't to be sent.
    pub(super) async fn set_shield(&self) -> Option<Result<Shield, (String, Option<ErrorKind>)>> {
        let txn = self.snapshot().txn;
        if self.engine() != Engine::Postgres || txn.as_ref().is_some_and(|t| t.writes.aborted()) {
            return None;
        }
        let name = format!("jnana_agent_{}", uuid::Uuid::new_v4().simple());
        let txn = txn.map(|t| t.id);
        Some(self.own_step(&format!("SAVEPOINT {name}")).await.map(|()| Shield { name, txn }))
    }

    /// After `stmt`: releases the savepoint, or goes back to it where the
    /// statement failed, and says so with its error. `went`: the statement
    /// reached the server.
    pub(super) async fn leave_shield(&self, shield: &Shield, stmt: &str, went: bool, outcome: &mut StreamOutcome) {
        if !self.actor.usable() {
            return;
        }
        let name = &shield.name;
        let open = self.snapshot().txn.map(|t| t.id);
        if let StreamOutcome::Error(e) = outcome {
            let said = if open.is_none() {
                Some(TXN_GONE)
            } else {
                let conflict = crate::DbError::parse(Engine::Postgres, e).sqlstate.as_deref() == Some("40001");
                match self.own_step(&format!("ROLLBACK TO SAVEPOINT {name}")).await {
                    Ok(()) => {
                        self.actor.apply(session::Input::Restored);
                        let _ = self.own_step(&format!("RELEASE SAVEPOINT {name}")).await;
                        Some(if conflict { CONFLICT_MAY_LOSE_ALL } else { ONLY_THIS_UNDONE }).filter(|_| went)
                    }
                    Err(_) => Some(NOT_KNOWN_KEPT),
                }
            };
            if let Some(said) = said {
                e.push('\n');
                e.push_str(said);
            }
        // Ended, or another one by now: the savepoint went with it. And the
        // agent's own SAVEPOINT, RELEASE or ROLLBACK TO: releasing ours would
        // take theirs along, and their ROLLBACK TO takes ours away.
        } else if open == shield.txn && open.is_some() && !is_savepoint_statement(stmt) {
            let _ = self.own_step(&format!("RELEASE SAVEPOINT {name}")).await;
        }
    }

    /// One step of Jnana's around an agent's statement: no transaction opens or
    /// ends by it, nobody is marked for it, and History doesn't list it.
    pub(super) async fn own_step(&self, sql: &str) -> Result<(), (String, Option<ErrorKind>)> {
        let mut sink = stream::Sink::collect(0);
        let step = Box::pin(self.exec(Stmt::from(sql), &mut sink, Origin::Internal, gate::Source::Internal, session::Purpose::Guard));
        let done = UNLISTED.scope((), step).await;
        match done.outcome {
            StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => Err((e, done.kind)),
            _ => Ok(()),
        }
    }

    /// PostgreSQL, Oracle: whether every deferred rule is met, checked before
    /// a COMMIT that would take the person's changes with it if one weren't.
    /// `SET CONSTRAINTS ALL IMMEDIATE` runs behind a savepoint that is gone
    /// back to either way: a failure would break a PostgreSQL transaction,
    /// and rules left immediate would refuse the person's next deferred row.
    /// `Err`: what to say, and no COMMIT is sent.
    pub(super) async fn check_deferred(&self) -> Result<(), (String, Option<ErrorKind>)> {
        const POINT: &str = "jnana_rules";
        let unchecked = |(e, kind): (String, Option<ErrorKind>)| {
            (format!("Not committed: Jnana couldn’t check the rules that are checked at COMMIT.\n{e}"), kind)
        };
        self.own_step(&format!("SAVEPOINT {POINT}")).await.map_err(unchecked)?;
        let met = self.own_step("SET CONSTRAINTS ALL IMMEDIATE").await;
        let back = self.own_step(&format!("ROLLBACK TO SAVEPOINT {POINT}")).await;
        if self.engine() == Engine::Postgres && back.is_ok() {
            let _ = self.own_step(&format!("RELEASE SAVEPOINT {POINT}")).await;
        }
        met.map_err(|(e, kind)| {
            (format!("Not committed: a rule that is checked at COMMIT isn’t met, and the transaction stays open with every change in it.\n{e}"), kind)
        })?;
        back.map_err(unchecked)
    }

    /// The statement that ended a transaction with something of the person's
    /// in it, once.
    pub fn take_agent_ended(&self) -> Option<AgentEnded> {
        self.agent_ended.lock().take()
    }

    /// Keeps it where the transaction `before` saw is gone after `stmt`: by
    /// the server rolling it back, or by a program that went through the
    /// "can't tell" door.
    pub(super) fn note_agent_ended(&self, before: &PersonsPart, agent: &str, stmt: &str, door: Option<session::Door>, rolled: bool) {
        if !before.something || self.snapshot().txn.is_some_and(|t| t.id == before.txn) {
            return;
        }
        let how = match door {
            _ if rolled => EndedHow::RolledBack,
            Some(session::Door::CantTell) => EndedHow::Program,
            _ => return,
        };
        *self.agent_ended.lock() =
            Some(AgentEnded { agent: agent.into(), statement: stmt.trim().into(), how, yours: before.writes.clone() });
    }

    /// What the person has in the open transaction now.
    pub(super) fn persons_part(&self) -> Option<PersonsPart> {
        let txn = self.snapshot().txn?;
        let writes = txn.writes.counted_for_you();
        let something = session::persons_stake(&txn.writes);
        Some(PersonsPart { txn: txn.id, writes, something })
    }

    /// MySQL and MariaDB: the server rolled back the whole transaction with
    /// `stmt`, savepoints too. Says so with its error, and what of the
    /// person's went with it, to run again. `agent`: whose statement it was,
    /// `None` for the person's own.
    pub(super) fn say_all_lost(&self, before: &PersonsPart, agent: Option<&str>, stmt: &str, outcome: &mut StreamOutcome) {
        let StreamOutcome::Error(e) = outcome else { return };
        if !before.something {
            return;
        }
        let why = if e.starts_with("ERROR 1205") {
            "a lock wait that ran out"
        } else if e.starts_with("ERROR 1213") {
            "a deadlock"
        } else if e.starts_with("ERROR 1020") {
            "a row that another session changed"
        } else {
            "this error"
        };
        let verb = sql::leading_keywords(stmt, 1).into_iter().next().unwrap_or_else(|| "statement".into());
        let whose = agent.map_or_else(|| "your".to_string(), |a| format!("{a}’s"));
        let mut said = format!(
            "The server rolled back the whole transaction because of {why} in {whose} {verb}: everything in it is gone, and nothing is to be committed."
        );
        let theirs = if agent.is_some() { "The user’s" } else { "Your" };
        match before.writes.len() {
            0 => {
                let who = if agent.is_some() { "the user" } else { "you" };
                said.push_str(&format!(" What {who} had changed or locked in it is lost too."));
            }
            n => {
                let changes = if n == 1 { "change is" } else { "changes are" };
                said.push_str(&format!(" {theirs} {n} {changes} lost. To run again:\n{};", before.writes.join(";\n")));
            }
        }
        e.push('\n');
        e.push_str(&said);
    }
}
