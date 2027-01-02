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
    /// Something of theirs that no one counted was in it too: there may have
    /// been more than `yours` lists.
    pub more: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndedHow {
    /// The server rolled it all back: a deadlock, a lock wait.
    RolledBack,
    /// A CALL or block ended it; saved or lost isn't known from that alone.
    Program,
    /// The agent rolled the person's changes back, or ended the connection.
    ByAgent,
}

/// A CALL or block: what it did in a transaction can't be read from its words.
/// Not on PostgreSQL, whose server answers for it.
pub(super) fn calls_a_program(stmt: &str, engine: Engine) -> bool {
    let first = sql::leading_keywords(stmt, 1).into_iter().next().unwrap_or_default();
    match engine {
        Engine::Postgres => false,
        Engine::Oracle => matches!(first.as_str(), "BEGIN" | "DECLARE" | "CALL" | "EXEC" | "EXECUTE"),
        Engine::MySql => first == "EXECUTE" || safety::runs_a_program(stmt, engine),
    }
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
    /// A change of anyone's.
    any: bool,
    /// Something of theirs that no one counted.
    uncounted: bool,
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
            // A release that fails says that the transaction has failed under
            // the statement, whatever its answer said.
            if self.own_step(&format!("RELEASE SAVEPOINT {name}")).await.is_err() {
                let said = match self.own_step(&format!("ROLLBACK TO SAVEPOINT {name}")).await {
                    Ok(()) => {
                        self.actor.apply(session::Input::Restored);
                        ONLY_THIS_UNDONE
                    }
                    Err(_) => NOT_KNOWN_KEPT,
                };
                *outcome = StreamOutcome::Error(format!("The server says this statement left the transaction failed.\n{said}"));
            }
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

    /// A read of Jnana's for a terminal command (psql's `\d`, `\dt`): in a
    /// PostgreSQL transaction behind a savepoint, so that one that fails (an
    /// older server) breaks nobody's transaction.
    pub(crate) async fn shielded<T>(&self, read: impl std::future::Future<Output = anyhow::Result<T>>) -> anyhow::Result<T> {
        let shield = match self.in_transaction() {
            true => self.set_shield().await,
            false => None,
        };
        let out = read.await;
        if let Some(Ok(point)) = shield {
            let name = point.name;
            if out.is_err() && self.own_step(&format!("ROLLBACK TO SAVEPOINT {name}")).await.is_ok() {
                self.actor.apply(session::Input::Restored);
            }
            let _ = self.own_step(&format!("RELEASE SAVEPOINT {name}")).await;
        }
        out
    }

    /// PostgreSQL, Oracle: whether every deferred rule is met, checked before
    /// a COMMIT that would take the person's changes with it if one weren't.
    /// `SET CONSTRAINTS ALL IMMEDIATE` runs behind a savepoint that is gone
    /// back to either way: a failure would break a PostgreSQL transaction,
    /// and rules left immediate would refuse the person's next deferred row.
    /// `Err`: what to say, and no COMMIT is sent.
    pub(super) async fn check_deferred(&self) -> Result<(), (String, Option<ErrorKind>)> {
        const POINT: &str = "jnana_rules";
        if self.snapshot().txn.is_some_and(|t| t.writes.aborted()) {
            let said = "Not committed: the transaction has failed, and the server would roll back everything in it. It stays as it is until it is rolled back, whole or to a savepoint.";
            return Err((said.to_string(), Some(ErrorKind::Refused)));
        }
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

    /// Keeps it where an agent's `stmt` took or ended what the person had at
    /// `before`: the server rolled all back with it, the agent rolled it back
    /// (or ended the connection), or a CALL or block ended the transaction.
    pub(super) fn note_agent_ended(&self, before: &PersonsPart, agent: &str, stmt: &str, rolled: bool) {
        if !before.something {
            return;
        }
        // The person's counted statements still there, if it is the same one.
        let left = self.snapshot().txn.filter(|t| t.id == before.txn).map(|t| t.writes.counted_for_you().len());
        let verb = sql::leading_keywords(stmt, 1).into_iter().next().unwrap_or_default();
        let (how, yours) = if rolled {
            (EndedHow::RolledBack, before.writes.clone())
        } else if matches!(verb.as_str(), "ROLLBACK" | "ABORT" | "KILL") {
            match left {
                Some(n) if n >= before.writes.len() => return,
                Some(n) => (EndedHow::ByAgent, before.writes[n..].to_vec()),
                None => (EndedHow::ByAgent, before.writes.clone()),
            }
        } else if left.is_none() && calls_a_program(stmt, self.engine()) {
            (EndedHow::Program, before.writes.clone())
        } else {
            return;
        };
        *self.agent_ended.lock() =
            Some(AgentEnded { agent: agent.into(), statement: stmt.trim().into(), how, yours, more: before.uncounted });
    }

    /// What is in the open transaction now.
    pub(super) fn persons_part(&self) -> Option<PersonsPart> {
        let txn = self.snapshot().txn?;
        let writes = txn.writes.counted_for_you();
        let something = session::persons_stake(&txn.writes);
        let any = !txn.writes.is_empty() || txn.writes.uncounted();
        let shares = &txn.held().shares;
        let uncounted = shares.iter().any(|s| (s.released || s.by == Party::You) && s.uncounted)
            || txn.writes.uncounted() && !shares.iter().any(|s| s.uncounted);
        Some(PersonsPart { txn: txn.id, writes, something, any, uncounted })
    }

    /// MySQL and MariaDB: the server rolled back the whole transaction with
    /// `stmt`, savepoints too. Says so with its error, and what of the
    /// person's went with it, to run again. `agent`: whose statement it was,
    /// `None` for the person's own. Also where only an agent's changes went.
    pub(super) fn say_all_lost(&self, before: &PersonsPart, agent: Option<&str>, stmt: &str, outcome: &mut StreamOutcome) {
        let StreamOutcome::Error(e) = outcome else { return };
        if !before.something && !before.any {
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
            // Only an agent's went.
            0 if !before.something => {}
            0 => {
                let who = if agent.is_some() { "the user" } else { "you" };
                said.push_str(&format!(" What {who} had changed or locked in it is lost too."));
            }
            n => {
                let changes = if n == 1 { "change is" } else { "changes are" };
                said.push_str(&format!(" {theirs} {n} {changes} lost. To run again:\n{};", before.writes.join(";\n")));
                if before.uncounted {
                    said.push_str("\nThere may have been more: not all of it was counted.");
                }
            }
        }
        e.push('\n');
        e.push_str(&said);
    }
}
