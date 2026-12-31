//! Running a plan ([`Connection::apply_alter`]): read the table again, send
//! each statement through the session's pipeline as the user's own (Activity
//! and History), report each step's state, and say afterwards what ran, what
//! failed, what didn't run and what is unknown.
//!
//! The lock limit is the plan's on PostgreSQL and MySQL. Oracle doesn't obey
//! `DDL_LOCK_TIMEOUT` everywhere, so there Jnana also cancels a statement seen
//! waiting on another session for that long; where the wait can't be seen (no
//! `V$SESSION`), and for a step with `AlterStep::unbounded_wait` (adding a
//! column), it keeps running and Stop is the user's.
//!
//! Not here: making the plan (`plan`), the statement pipeline (`user.rs`),
//! asking the user first (the page), taking a free connection (the pool:
//! `Connection::acquire`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::UnboundedSender;

use super::draft::DraftLine;
use super::plan::{AlterPlan, AlterStep};
use super::table::TableSchema;
use crate::control::BlockedBy;
use crate::gate::Source;
use crate::run::{RUN, RunShared};
use crate::session::Purpose;
use crate::stream::{self, StreamOutcome};
use crate::user::Stmt;
use crate::{
    APPROVED, Connection, Engine, Executed, MetaRequest, MetaTicket, Origin, RUN_SOURCE, RunDone, RunHandle, RunRequest, UserSession,
};

/// When a statement still waiting is said to wait.
const SAY_WAITING: Duration = Duration::from_secs(3);
/// The plan's lock limit, kept by Jnana where the server doesn't.
const LOCK_LIMIT: Duration = Duration::from_secs(10);

/// Said of an Oracle statement stopped as it ran.
const STOPPED_UNKNOWN: &str = "Cancelled, but the server may have finished the statement first.";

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
    /// answered, or (Oracle) it was stopped as it ran.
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
    /// What the server said about a statement it took (its warnings and
    /// notices, in its words). Sent before that step's `Done`.
    Said { index: usize, messages: Vec<String> },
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

impl ApplyReport {
    /// The lines of `plan` whose statements are all done: what
    /// `Draft::onto_after` takes as the server's. A line a later statement
    /// still has to change is not among them.
    pub fn done_lines(&self, plan: &AlterPlan) -> Vec<DraftLine> {
        let (done, left): (Vec<_>, Vec<_>) =
            plan.steps.iter().zip(&self.steps).partition(|(_, state)| matches!(state, StepState::Done { .. }));
        let mut out: Vec<DraftLine> = Vec::new();
        for line in done.iter().flat_map(|(step, _)| &step.lines) {
            if !out.contains(line) && !left.iter().any(|(step, _)| step.lines.contains(line)) {
                out.push(*line);
            }
        }
        out
    }
}

impl Connection {
    /// Applies `plan` on `session`, which must be free: lease one with
    /// [`Connection::acquire`] and keep the lease until the run ends. The
    /// returned handle's `cancel` is Stop. `req` carries the tab and the
    /// History source; the gate's questions are not asked (the page asked).
    /// On Oracle the session is replaced afterwards, so its lock limit ends
    /// with it.
    pub fn apply_alter(
        &self,
        session: &Arc<UserSession>,
        plan: AlterPlan,
        req: RunRequest,
        events: UnboundedSender<ApplyEvent>,
    ) -> (RunHandle, RunDone<ApplyReport>) {
        // Asked for now: it must start after this call.
        let fresh = MetaRequest { fresh: true, ..MetaRequest::now(None) };
        let reread = (!plan.base.name.is_empty()).then(|| self.table_schema(&plan.base.schema, &plan.base.name, fresh));
        let file = req.run_source();
        let (agent, tab) = (req.agent.clone(), req.tab);
        session.start_owned(move |s| async move {
            let run = RUN_SOURCE.scope(file, Box::pin(apply(s, plan, reread, events)));
            crate::as_run_of(agent, tab, run).await
        })
    }
}

/// Whether what the plan was made on still holds (statistics aside).
fn same_table(a: &TableSchema, b: &TableSchema) -> bool {
    a.name == b.name && a.comment == b.comment && a.columns == b.columns && a.keys == b.keys
}

fn stopped() -> bool {
    // A Stop, not only a dropped handle: the person's Stop halts the run.
    RUN.try_with(|r| r.stop_pressed()).unwrap_or(false)
}

fn lock_timeout(engine: Engine, message: &str) -> bool {
    match engine {
        Engine::Postgres => message.contains("lock timeout") || message.contains("55P03"),
        Engine::MySql => message.contains("Lock wait timeout") || message.contains("1205"),
        Engine::Oracle => message.contains("ORA-00054"),
    }
}

/// The error of a statement that did not succeed, and whether its effect is
/// unknown.
fn failure(r: &Executed) -> Option<(String, bool)> {
    match &r.outcome {
        StreamOutcome::Error(e) => Some((e.clone(), false)),
        StreamOutcome::Unknown(e) => Some((e.clone(), true)),
        _ => None,
    }
}

/// What became of a statement, and what the server said about it.
async fn send(s: &Arc<UserSession>, sql: &str) -> (Executed, Vec<String>) {
    let mut sink = stream::Sink::collect(0);
    let r = Box::pin(s.exec(Stmt::from(sql), &mut sink, Origin::User, Source::Generated, Purpose::Statement)).await;
    (r, sink.take_notices().into_iter().map(|n| n.message).collect())
}

/// One step, watched: says when it waits for a lock, and on Oracle cancels it
/// at the limit. The first `true`: Jnana cancelled it for the lock. The
/// second: it was still waiting for a lock at the last look.
async fn watched(s: &Arc<UserSession>, change: &AlterStep, index: usize, events: &UnboundedSender<ApplyEvent>) -> (Executed, bool, bool) {
    let started = Instant::now();
    let work = send(s, &change.sql);
    tokio::pin!(work);
    let mut waiting_since: Option<Instant> = None;
    let mut gave_up = false;
    // MySQL: a Stop looks once more right before its cancel goes.
    if s.engine() == Engine::MySql {
        *s.lock_at_cancel.lock() = Some(None);
    }
    loop {
        tokio::select! {
            (r, messages) = &mut work => {
                if !messages.is_empty() {
                    let _ = events.send(ApplyEvent::Said { index, messages });
                }
                let at_cancel = s.lock_at_cancel.lock().take().flatten();
                return (r, gave_up, at_cancel.unwrap_or(waiting_since.is_some()));
            }
            () = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
        if started.elapsed() < SAY_WAITING || gave_up {
            continue;
        }
        let Some(id) = s.server_session_id() else { continue };
        match s.shared.control.blockers(id).await {
            found @ (BlockedBy::Ids(_) | BlockedBy::Waiting) if !matches!(&found, BlockedBy::Ids(ids) if ids.is_empty()) => {
                if waiting_since.is_none() {
                    // Waiting at the first look: it has been since it began.
                    waiting_since = Some(if started.elapsed() < SAY_WAITING * 2 { started } else { Instant::now() });
                    let _ = events.send(ApplyEvent::Step { index, state: StepState::WaitingForLock });
                }
                // A step the limit doesn't hold for waits, and says so.
                if s.engine() == Engine::Oracle
                    && !change.unbounded_wait
                    && waiting_since.is_some_and(|t| t.elapsed() >= LOCK_LIMIT)
                    && let Some(run) = s.snapshot().running
                {
                    gave_up = s.cancel_running(run).await.is_ok();
                }
            }
            BlockedBy::NotBlocked | BlockedBy::Ids(_) | BlockedBy::Waiting => {
                if waiting_since.take().is_some() {
                    let _ = events.send(ApplyEvent::Step { index, state: StepState::Running });
                }
            }
            BlockedBy::Unknown(_) => {}
        }
    }
}

async fn apply(
    s: Arc<UserSession>,
    plan: AlterPlan,
    reread: Option<MetaTicket<Arc<TableSchema>>>,
    events: UnboundedSender<ApplyEvent>,
) -> ApplyReport {
    let mut report = ApplyReport { outcome: ApplyOutcome::Applied, steps: vec![StepState::NotRun; plan.steps.len()], left_over: None };
    // Never "Applied" for nothing: a change that was asked for and isn't in
    // the plan (a locked column, say) didn't happen.
    if plan.is_empty() {
        report.outcome = ApplyOutcome::NotStarted(NotStarted::Refused("There is nothing to change.".into()));
        return report;
    }
    if let Err(why) = ready(&s, &plan, reread, &events).await {
        report.outcome = ApplyOutcome::NotStarted(why);
        return report;
    }
    let engine = plan.engine;
    let pinned = s.state_pin().is_some();
    let epoch = s.snapshot().epoch;
    // How many of the statements sent before the changes ran.
    let prepared = APPROVED.scope(epoch, run(&s, &plan, &events, &mut report)).await;

    // What follows goes out also after a Stop: a run of its own.
    let cleanup = async {
        let alive = s.snapshot().epoch == epoch && s.actor.usable();
        match engine {
            Engine::Postgres => {
                if report.outcome != ApplyOutcome::Applied && alive && s.snapshot().txn.is_some() {
                    if let Some((e, _)) = failure(&send(&s, "ROLLBACK").await.0) {
                        report.left_over = Some(e);
                    }
                }
            }
            Engine::MySql => {
                // The first saved the old limit; without it there is nothing to put back.
                if prepared > 0 && alive {
                    for sql in &plan.after {
                        if let Some((e, _)) = failure(&send(&s, sql).await.0) {
                            report.left_over = Some(e);
                        }
                    }
                    if report.left_over.is_none() {
                        let sent: Vec<String> = plan.before.iter().chain(&plan.after).cloned().collect();
                        s.actor.forget_settings(&sent, !pinned);
                    }
                } else if prepared > 0 {
                    // The server session is gone, and its limit with it:
                    // nothing of the change keeps this tab on it.
                    let sent: Vec<String> = plan.before.iter().chain(&plan.after).cloned().collect();
                    s.actor.forget_settings(&sent, !pinned);
                }
            }
            Engine::Oracle => {
                // Its lock limit ends with the server session.
                if prepared > 0 {
                    s.actor.forget_settings(&plan.before, !pinned);
                    if let Err(e) = s.reconnect_staged(|_, _| {}).await {
                        report.left_over = Some(e.to_string());
                    }
                }
            }
        }
    };
    RUN.scope(RunShared::new(Arc::downgrade(&s)), cleanup).await;
    report
}

/// Everything that must hold before the first statement.
async fn ready(
    s: &Arc<UserSession>,
    plan: &AlterPlan,
    reread: Option<MetaTicket<Arc<TableSchema>>>,
    events: &UnboundedSender<ApplyEvent>,
) -> Result<(), NotStarted> {
    let name = s.shared.profile.display_name();
    if s.shared.profile.read_only {
        return Err(NotStarted::Refused(crate::safety::read_only_message(&name)));
    }
    if let Some(privilege) = plan.steps.iter().find_map(|step| step.lacks.as_deref()) {
        return Err(NotStarted::Refused(format!("{name} needs {privilege} for this change. Nothing was sent.")));
    }
    // MySQL and Oracle would commit it.
    if s.snapshot().txn.is_some() {
        return Err(NotStarted::Refused(format!("This connection to {name} has a transaction open. Commit or roll it back first.")));
    }
    if !s.actor.usable() {
        let _ = events.send(ApplyEvent::Connecting);
        s.reconnect_staged(|_, _| {}).await.map_err(|e| NotStarted::Refused(e.to_string()))?;
    }
    if let Some(ticket) = reread {
        let _ = events.send(ApplyEvent::Checking);
        let now = ticket.await.map_err(|e| NotStarted::Unread(e.to_string()))?;
        if !same_table(&plan.base, &now) {
            return Err(NotStarted::Changed(Box::new((*now).clone())));
        }
    }
    if stopped() {
        return Err(NotStarted::Stopped);
    }
    Ok(())
}

/// Sends the plan. Returns how many of the `before` statements ran.
async fn run(s: &Arc<UserSession>, plan: &AlterPlan, events: &UnboundedSender<ApplyEvent>, report: &mut ApplyReport) -> usize {
    let engine = plan.engine;
    let set = |report: &mut ApplyReport, index: usize, state: StepState| {
        report.steps[index] = state.clone();
        let _ = events.send(ApplyEvent::Step { index, state });
    };
    // In one transaction, what ran is undone with it.
    let undo = |report: &mut ApplyReport| {
        if plan.all_or_nothing {
            for index in 0..report.steps.len() {
                if matches!(report.steps[index], StepState::Done { .. }) {
                    set(report, index, StepState::Undone);
                }
            }
        }
    };
    let mut prepared = 0;
    for sql in &plan.before {
        if let Some((message, _)) = failure(&send(s, sql).await.0) {
            report.outcome = if stopped() {
                ApplyOutcome::Stopped
            } else {
                ApplyOutcome::Failed { step: None, lock_timeout: lock_timeout(engine, &message), message }
            };
            return prepared;
        }
        prepared += 1;
    }
    for (index, step) in plan.steps.iter().enumerate() {
        if stopped() {
            report.outcome = ApplyOutcome::Stopped;
            undo(report);
            return prepared;
        }
        set(report, index, StepState::Running);
        let (r, gave_up, waiting) = watched(s, step, index, events).await;
        let Some((message, unknown)) = failure(&r) else {
            set(report, index, StepState::Done { elapsed: r.elapsed });
            continue;
        };
        // Without its COMMIT a transaction is never kept, lost link or not.
        // A statement that commits itself, whose connection went (a second
        // Stop closes it), may still be running: never "failed".
        if !plan.all_or_nothing && !s.actor.usable() {
            set(report, index, StepState::Unknown);
            let message = match message.contains("may still run") {
                true => format!("{message} Read the table again before you apply."),
                false => format!("{message} The statement may still run on the server: read the table again before you apply."),
            };
            report.outcome = ApplyOutcome::Unknown { message };
        } else if unknown && !plan.all_or_nothing {
            set(report, index, StepState::Unknown);
            report.outcome = ApplyOutcome::Unknown { message };
        } else if stopped() && (engine == Engine::Oracle || engine == Engine::MySql && !waiting) {
            // A stop that lands as the DDL finishes is answered as an error
            // though the change took effect. On MySQL only one still waiting
            // for its lock is known not to have run; on Oracle the last look
            // is too old to say that.
            set(report, index, StepState::Unknown);
            report.outcome = ApplyOutcome::Unknown { message: STOPPED_UNKNOWN.to_string() };
        } else if stopped() {
            set(report, index, StepState::Stopped);
            report.outcome = ApplyOutcome::Stopped;
        } else {
            let lock = gave_up || lock_timeout(engine, &message);
            set(report, index, StepState::Failed { message: message.clone(), lock_timeout: lock });
            report.outcome = ApplyOutcome::Failed { step: Some(index), message, lock_timeout: lock };
        }
        undo(report);
        return prepared;
    }
    // PostgreSQL's COMMIT. MySQL's `after` only puts the limit back.
    if plan.all_or_nothing {
        if stopped() {
            report.outcome = ApplyOutcome::Stopped;
            undo(report);
            return prepared;
        }
        for sql in &plan.after {
            if let Some((message, unknown)) = failure(&send(s, sql).await.0) {
                if unknown {
                    for index in 0..report.steps.len() {
                        set(report, index, StepState::Unknown);
                    }
                    report.outcome = ApplyOutcome::Unknown { message };
                } else {
                    undo(report);
                    report.outcome = if stopped() {
                        ApplyOutcome::Stopped
                    } else {
                        ApplyOutcome::Failed { step: None, lock_timeout: lock_timeout(engine, &message), message }
                    };
                }
                break;
            }
        }
    }
    prepared
}
