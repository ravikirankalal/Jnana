//! Running a plan ([`Connection::apply_alter`]): read the table again, send
//! each statement through the session's pipeline as the user's own (Activity
//! and History), report each step's state, and say afterwards what ran, what
//! failed, what didn't run and what is unknown.
//!
//! Not here: making the plan (`plan`), the statement pipeline (`user.rs`),
//! asking the user first (the page), taking a free connection (the pool:
//! `Connection::acquire`).

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc::UnboundedSender;

use super::plan::AlterPlan;
use super::table::TableSchema;
use crate::{Connection, RunDone, RunHandle, RunRequest, UserSession};

/// A statement's state, in the order of `AlterPlan::steps`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepState {
    NotRun,
    Running,
    /// Running for 3 s and held up by another session's lock.
    WaitingForLock,
    Done { elapsed: Duration },
    /// The server's words. `lock_timeout`: it gave up waiting for a lock.
    Failed { message: String, lock_timeout: bool },
    /// Cancelled on the user's Stop.
    Stopped,
    /// It ran, then the transaction was rolled back (`all_or_nothing`).
    Undone,
    /// The connection was lost while it ran or before the COMMIT was
    /// answered.
    Unknown,
}

/// What happens while a plan runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyEvent {
    /// The session was lost: connecting first.
    Connecting,
    /// Reading the table again to compare.
    Checking,
    Step { index: usize, state: StepState },
}

/// Why nothing was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotStarted {
    /// The table is not as the draft was made on: put the draft on this
    /// (`Draft::onto`).
    Changed(Box<TableSchema>),
    /// The table couldn't be read (gone, or the read failed), in words.
    Unread(String),
    /// The connection is read-only, the session has a transaction open, or
    /// it couldn't connect: in words.
    Refused(String),
    /// Stopped before the first statement.
    Stopped,
}

/// How it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyOutcome {
    Applied,
    NotStarted(NotStarted),
    /// A statement failed, the one at `step` (`None`: one sent before the
    /// first or after the last, `COMMIT` included).
    Failed { step: Option<usize>, message: String, lock_timeout: bool },
    /// Stopped by the user.
    Stopped,
    /// The connection was lost: what took effect is not known until the
    /// table is read again.
    Unknown { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyReport {
    pub outcome: ApplyOutcome,
    /// One per plan step: what became of it.
    pub steps: Vec<StepState>,
    /// Problems putting the session back (the lock limit), in words.
    pub left_over: Option<String>,
}

impl Connection {
    /// Applies `plan` on `session`, which must be free: lease one with
    /// [`Connection::acquire`] and keep the lease until the run ends. The
    /// returned handle's `cancel` is Stop. `req` carries the tab and the
    /// History source; the gate's questions are not asked (the page asked).
    pub fn apply_alter(
        &self,
        session: &Arc<UserSession>,
        plan: AlterPlan,
        req: RunRequest,
        events: UnboundedSender<ApplyEvent>,
    ) -> (RunHandle, RunDone<ApplyReport>) {
        let _ = (session, plan, req, events);
        todo!("step 2")
    }
}
