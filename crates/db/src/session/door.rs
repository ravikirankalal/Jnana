//! The doors of a transaction shared with the person (#282): whether an agent's
//! statement runs, needs the person's word or isn't sent, from the facts of
//! what is in the transaction and what the statement would do to it.
//!
//! Not here: whose each part is (`model.rs`, kept by `session.rs`), saying any
//! of it (the terminal), or refusing and sending (`UserSession::exec`).

use super::{Counted, Party, TxnId, TxnInfo, TxnStep, Writes};
use crate::Engine;
use crate::sql::{self, TokenKind};

/// What a statement would do to what is in the open transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Door {
    /// It commits.
    Saves,
    /// It takes changes back, or sets them aside.
    Loses,
    /// It may do either: Jnana can't see into it.
    CantTell,
}

/// What one party has in the transaction that can be saved or lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stake {
    /// The person ([`Party::You`], with what agents let go of) or an agent.
    pub by: Party,
    pub writes: Vec<Counted>,
    /// They may have written more than anyone counted.
    pub uncounted: bool,
    pub locked: bool,
    /// A setting of the session they changed.
    pub setting: bool,
}

/// What a permission was given at: good for exactly that, and for what the
/// agent it was given to changes itself (the input it was asked for).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Seen {
    pub txn: TxnId,
    changes: u64,
}

/// The person's word for an agent's statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    /// "Always allow writes and commits": what saves or can't be told, never
    /// what loses.
    Always,
    /// Allow, on the card of what was seen then.
    Once(Seen),
}

/// What the person is to be asked, as data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub door: Door,
    /// The person's first.
    pub parts: Vec<Stake>,
    pub seen: Seen,
}

/// What becomes of an agent's statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Through the door named, by the person's word.
    Runs(Option<Door>),
    NeedsWord(Box<Asked>),
    /// `BEGIN` or `START TRANSACTION` where one is open: never sent.
    NotSent,
}

/// What of whom is in `writes`, the person's first; a party with nothing that
/// can be saved or lost isn't listed. What an agent let go of, and what can't
/// be told whose it is, is the person's.
pub fn stakes(writes: &Writes) -> Vec<Stake> {
    let empty = |by: Party| Stake { by, writes: Vec::new(), uncounted: false, locked: false, setting: false };
    let mut out = vec![empty(Party::You)];
    let at = |out: &mut Vec<Stake>, by: Party| match out.iter().position(|s| s.by == by) {
        Some(at) => at,
        None => {
            out.push(empty(by));
            out.len() - 1
        }
    };
    for write in writes.entries() {
        let by = match &write.by {
            Some(by) if !write.released => by.clone(),
            _ => Party::You,
        };
        let i = at(&mut out, by);
        out[i].writes.push(write);
    }
    let mut named = false;
    for share in &writes.held.shares {
        let by = if share.released { Party::You } else { share.by.clone() };
        named |= share.uncounted;
        let i = at(&mut out, by);
        out[i].uncounted |= share.uncounted;
        out[i].locked |= share.locked;
        out[i].setting |= share.setting;
    }
    // Writes the server holds that no statement of anyone's accounts for.
    out[0].uncounted |= writes.uncounted() && !named;
    out.retain(|s| !s.writes.is_empty() || s.uncounted || s.locked || s.setting);
    out
}

/// Whether something of the person's is in `writes`.
pub fn persons_stake(writes: &Writes) -> bool {
    stakes(writes).first().is_some_and(|s| s.by == Party::You)
}

/// An agent's statement, as the doors judge it.
pub(crate) struct Judged<'a> {
    pub stmt: &'a str,
    pub engine: Engine,
    pub step: TxnStep,
    /// The agent whose statement it is.
    pub by: Party,
    /// The transaction isn't all the agent's own.
    pub shared: bool,
    /// It goes back past something of the person's
    /// (`SessionCore::rolls_back_yours`).
    pub rolls_back_yours: bool,
    pub word: Option<Word>,
}

/// The verdict on an agent's statement in the open transaction `txn`.
pub(crate) fn judge(txn: &TxnInfo, ask: Judged<'_>) -> Verdict {
    // Also with nothing of the person's in it yet: their statements would
    // run by what this sets.
    // (A compound statement begins with BEGIN too: it has its own door.)
    if ask.shared && ask.engine != Engine::Oracle && changes_how_it_runs(ask.stmt) && !cant_tell(ask.stmt, ask.engine) {
        return Verdict::NotSent;
    }
    let parts = stakes(&txn.writes);
    if parts.first().is_none_or(|s| s.by != Party::You) {
        return Verdict::Runs(None);
    }
    let words = sql::leading_keywords(ask.stmt, 2);
    let word = |i: usize| words.get(i).map(String::as_str).unwrap_or("");
    let program = cant_tell(ask.stmt, ask.engine);
    let begins = word(0) == "BEGIN" || (word(0) == "START" && word(1) == "TRANSACTION");
    if begins && !program && ask.engine != Engine::Oracle {
        return Verdict::NotSent;
    }
    let door = if ends_a_session(ask.stmt, ask.engine) ||sql::prepared_as(ask.stmt).is_some() && ask.engine == Engine::Postgres {
        Door::Loses
    } else if program {
        Door::CantTell
    } else {
        match ask.step {
            TxnStep::Commits | TxnStep::CommitsAndOpens => Door::Saves,
            TxnStep::RollsBack | TxnStep::RollsBackAndOpens => Door::Loses,
            _ if ask.rolls_back_yours => Door::Loses,
            // An executable comment that says nothing Jnana reads.
            _ if ask.engine == Engine::MySql && only_comments(ask.stmt) => Door::CantTell,
            _ => return Verdict::Runs(None),
        }
    };
    let seen = Seen { txn: txn.id, changes: txn.writes.held.changes_but(&ask.by) };
    let allowed = match ask.word {
        Some(Word::Always) => door != Door::Loses,
        Some(Word::Once(then)) => then == seen,
        None => false,
    };
    if allowed { Verdict::Runs(Some(door)) } else { Verdict::NeedsWord(Box::new(Asked { door, parts, seen })) }
}

/// A statement that may commit or roll back where Jnana can't see it. Not on
/// PostgreSQL, where a block or procedure can't end the transaction it is
/// run in.
fn cant_tell(stmt: &str, engine: Engine) -> bool {
    let first = sql::leading_keywords(stmt, 1).into_iter().next().unwrap_or_default();
    match engine {
        Engine::Postgres => false,
        Engine::Oracle => matches!(first.as_str(), "BEGIN" | "DECLARE" | "CALL" | "EXEC" | "EXECUTE"),
        Engine::MySql => first == "EXECUTE" || crate::safety::runs_a_program(stmt, engine),
    }
}

/// Only comments, one of them an executable one.
fn only_comments(stmt: &str) -> bool {
    (stmt.contains("/*!") || stmt.contains("/*M!"))
        && sql::tokenize(stmt, Engine::MySql).iter().all(|t| matches!(t.kind, TokenKind::Comment | TokenKind::Whitespace))
}

/// `SHUTDOWN`, `RESTART`, or any `KILL`: whose connection an expression names
/// isn't known, and it may be this one.
fn ends_a_session(stmt: &str, engine: Engine) -> bool {
    engine == Engine::MySql
        && sql::leading_keywords(stmt, 1).first().is_some_and(|w| w == "SHUTDOWN" || w == "RESTART" || w == "KILL")
}

/// A statement that sets how the transaction it is in, or the session's next
/// ones, behave (read-only, the isolation level): `BEGIN` or `START
/// TRANSACTION` with anything after it, `SET … TRANSACTION`, `SET SESSION
/// CHARACTERISTICS`, and the same settings by name.
fn changes_how_it_runs(stmt: &str) -> bool {
    let words = sql::leading_keywords(stmt, 6);
    let word = |i: usize| words.get(i).map(String::as_str).unwrap_or("");
    match word(0) {
        "BEGIN" => !matches!(word(1), "" | "WORK" | "TRANSACTION") || !word(2).is_empty(),
        "START" => word(1) == "TRANSACTION" && !word(2).is_empty(),
        "SET" => words.iter().any(|w| {
            w == "TRANSACTION" || w == "CHARACTERISTICS" || w.starts_with("TRANSACTION_") || w.starts_with("DEFAULT_TRANSACTION_") || w.starts_with("TX_")
        }),
        _ => false,
    }
}
