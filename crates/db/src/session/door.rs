//! What an agent may run in a terminal's transaction that isn't all its own
//! (#282): with the write permission, everything; without it, only plain
//! reads. One exception: its `BEGIN` isn't sent there.
//!
//! Not here: whose each part is (`model.rs`, kept by `session.rs`), saying any
//! of it (the terminal), or refusing and sending (`UserSession::exec`).

use super::{Party, Writes};
use crate::safety::StatementClass;
use crate::{Engine, sql};

/// What becomes of an agent's statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Runs,
    /// More than a plain read, and the agent hasn't the write permission.
    Write,
    /// `BEGIN` or `START TRANSACTION` where one is open.
    NotSent,
}

/// Whether something of the person's is in `writes` that ending the
/// transaction would save or lose: a write (also one no one counted) or a
/// lock. What an agent let go of, and what can't be told whose it is, is the
/// person's.
pub fn persons_stake(writes: &Writes) -> bool {
    let agents = |by: &Option<Party>| matches!(by, Some(Party::Agent(_)));
    let shares = &writes.held.shares;
    writes.entries().iter().any(|w| w.released || !agents(&w.by))
        || shares.iter().any(|s| (s.released || s.by == Party::You) && (s.uncounted || s.locked))
        || writes.uncounted() && !shares.iter().any(|s| s.uncounted)
}

/// The verdict on an agent's statement in a transaction that isn't all its
/// own.
pub(crate) fn judge(stmt: &str, engine: Engine, class: StatementClass, may_write: bool) -> Verdict {
    // Agents type it from habit, and on MySQL it would save the person's work.
    // (MariaDB's `BEGIN NOT ATOMIC` is a program, and Oracle's BEGIN a block.)
    if engine != Engine::Oracle && !crate::safety::runs_a_program(stmt, engine) {
        let words = sql::leading_keywords(stmt, 2);
        let word = |i: usize| words.get(i).map(String::as_str).unwrap_or("");
        if word(0) == "BEGIN" || (word(0) == "START" && word(1) == "TRANSACTION") {
            return Verdict::NotSent;
        }
    }
    // One that locks rows isn't plain: on MySQL its deadlock costs the
    // person their work.
    let plain_read = class == StatementClass::Read
        && crate::bare_read::calls_nothing_that_writes(stmt, engine)
        && !super::takes_locks(stmt, class);
    if may_write || plain_read { Verdict::Runs } else { Verdict::Write }
}
