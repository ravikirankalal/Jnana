//! An agent's statement in a transaction that isn't all its own (#282): what
//! goes around it so that its failure costs nobody else, PostgreSQL's
//! savepoint, and what is said where MySQL rolled back everything all the
//! same.
//!
//! Not here: whose the transaction is (`session.rs`), whether the statement
//! may run at all (`exec` and the gate).

use super::*;
use crate::session::{AgentParty, Party, is_savepoint_statement};

/// Said with the error of an agent's statement whose savepoint Jnana went back
/// to.
pub(super) const ONLY_THIS_UNDONE: &str = "Only this statement was undone: the transaction goes on, with what was in it.";

/// Said where going back to that savepoint failed.
pub(super) const NOT_KNOWN_KEPT: &str =
    "Jnana couldn’t go back to before this statement, so what is left of the transaction isn’t known: nothing of it is to be counted on.";

/// Said of an agent's CALL or block that failed part-way on MySQL.
pub(super) const CALL_MAY_HAVE_LEFT: &str = "It failed part-way: changes it made may still be in the transaction.";

/// What the person had in the transaction as an agent's statement went into
/// it, for what is said if the server rolls it all back.
pub(super) struct PersonsPart {
    txn: TxnId,
    writes: Vec<String>,
    /// A change or a lock of theirs, counted or not.
    something: bool,
}

/// Whether `stmt` begins or ends a transaction: a savepoint around it would go
/// with it, or mean nothing.
fn bounds_txn(stmt: &str) -> bool {
    let words = sql::leading_keywords(stmt, 2);
    let word = |i: usize| words.get(i).map(String::as_str).unwrap_or("");
    !is_savepoint_statement(stmt)
        && (matches!(word(0), "BEGIN" | "START" | "COMMIT" | "END" | "ROLLBACK" | "ABORT")
            || (word(0) == "PREPARE" && word(1) == "TRANSACTION"))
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

    /// PostgreSQL: a savepoint of Jnana's own before `stmt`, by a name no one
    /// else uses; `None` where the statement bounds a transaction itself.
    /// `Err`: it couldn't be set, so the statement isn't to be sent.
    pub(super) async fn set_shield(&self, stmt: &str) -> Option<Result<String, (String, Option<ErrorKind>)>> {
        if self.engine() != Engine::Postgres || bounds_txn(stmt) {
            return None;
        }
        let name = format!("jnana_agent_{}", uuid::Uuid::new_v4().simple());
        Some(self.own_step(&format!("SAVEPOINT {name}")).await.map(|()| name))
    }

    /// After `stmt`: releases the savepoint `name`, or goes back to it where
    /// the statement failed, and says so with its error.
    pub(super) async fn leave_shield(&self, name: &str, stmt: &str, outcome: &mut StreamOutcome) {
        if !self.actor.usable() {
            return;
        }
        if let StreamOutcome::Error(e) = outcome {
            match self.own_step(&format!("ROLLBACK TO SAVEPOINT {name}")).await {
                Ok(()) => {
                    self.actor.apply(session::Input::Restored);
                    let _ = self.own_step(&format!("RELEASE SAVEPOINT {name}")).await;
                    e.push('\n');
                    e.push_str(ONLY_THIS_UNDONE);
                }
                Err(_) => {
                    e.push('\n');
                    e.push_str(NOT_KNOWN_KEPT);
                }
            }
        // The agent's own SAVEPOINT, RELEASE or ROLLBACK TO: releasing ours
        // would take theirs along, and their ROLLBACK TO takes ours away.
        } else if !is_savepoint_statement(stmt) {
            let _ = self.own_step(&format!("RELEASE SAVEPOINT {name}")).await;
        }
    }

    /// One step of Jnana's around an agent's statement: no transaction opens or
    /// ends by it, nobody is marked for it, and History doesn't list it.
    async fn own_step(&self, sql: &str) -> Result<(), (String, Option<ErrorKind>)> {
        let mut sink = stream::Sink::collect(0);
        let step = Box::pin(self.exec(Stmt::from(sql), &mut sink, Origin::Internal, gate::Source::Internal, session::Purpose::Guard));
        let done = UNLISTED.scope((), step).await;
        match done.outcome {
            StreamOutcome::Error(e) | StreamOutcome::Unknown(e) => Err((e, done.kind)),
            _ => Ok(()),
        }
    }

    /// What the person has in the open transaction now.
    pub(super) fn persons_part(&self) -> Option<PersonsPart> {
        let txn = self.snapshot().txn?;
        let writes = txn.writes.counted_for_you();
        let yours = |s: &&session::Share| s.released || s.by == Party::You;
        let something = !writes.is_empty() || txn.held().shares.iter().filter(yours).any(|s| s.wrote || s.locked);
        Some(PersonsPart { txn: txn.id, writes, something })
    }

    /// MySQL and MariaDB: where `outcome` says the server rolled back the
    /// whole transaction an agent's `stmt` ran in (a deadlock; a lock wait
    /// with the server set to), says so with it, and what of the person's went
    /// with it, to run again. Whether one was also what `before` saw.
    pub(super) fn say_all_lost(&self, before: &PersonsPart, agent: &str, stmt: &str, outcome: &mut StreamOutcome) {
        let StreamOutcome::Error(e) = outcome else { return };
        if self.snapshot().txn.is_some_and(|t| t.id == before.txn) {
            return;
        }
        let why = if e.starts_with("ERROR 1205") {
            "a lock wait that ran out"
        } else if sql::server_rolled_back(self.engine(), e) {
            "a deadlock"
        } else {
            return;
        };
        let verb = sql::leading_keywords(stmt, 1).into_iter().next().unwrap_or_else(|| "statement".into());
        let mut said = format!(
            "The server rolled back the whole transaction because of {why} in {agent}’s {verb}: everything in it is gone, and nothing is to be committed."
        );
        match before.writes.len() {
            0 if before.something => said.push_str(" What the user had changed or locked in it is lost too."),
            0 => {}
            n => {
                let changes = if n == 1 { "change is" } else { "changes are" };
                said.push_str(&format!(" The user’s {n} {changes} lost. To run again:\n{};", before.writes.join(";\n")));
            }
        }
        e.push('\n');
        e.push_str(&said);
    }
}
