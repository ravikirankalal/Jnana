//! Owned runs: every run of user SQL returns a [`RunHandle`] owned by its
//! tab, and a [`RunDone`] future with its result.
//!
//! - The run task is spawned on the database runtime and never aborted.
//! - Dropping the handle cancels the run (one request through the control
//!   lane, when cancel is available), then lets it drain: nothing more is
//!   sent, except a guard's closing ROLLBACK, and the session sees every
//!   statement finish.
//! - A cancel (Esc, or a dropped handle) that can't reach the server within
//!   [`CANCEL_DELIVERY`] stops the wait for the statement: the session's
//!   link is treated as lost and the statement's outcome is unknown.
//! - A run whose handle is dropped while it waits for its session's run
//!   lock never starts.
//!
//! [`RunState`] is the pure part (unit-tested); [`RunShared`] holds it.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Weak};
use std::task::{Context, Poll};

use parking_lot::Mutex;
use tokio::sync::oneshot;

use crate::control::CancelError;
use crate::session::RunId;
use crate::{SessionId, UserSession};

tokio::task_local! {
    /// The owned run the current statements belong to.
    pub(crate) static RUN: Arc<RunShared>;
}

/// The run's state (pure).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct RunState {
    started: bool,
    finished: bool,
    dropped: bool,
    /// The statement of this run on the server now.
    running: Option<RunId>,
    /// The statement a cancel was requested for (one request per statement).
    cancelled: Option<RunId>,
    /// When to stop waiting for `RunId`'s answer and let the session go
    /// (its link is then treated as lost): set when a cancel is requested,
    /// cleared once the server took the request, brought forward to now
    /// when it could not be delivered. See [`RunShared::stop_wanted`].
    stop_at: Option<(RunId, std::time::Instant)>,
}

impl RunState {
    /// Whether the run may start (it was not dropped while waiting).
    pub(crate) fn may_start(&self) -> bool {
        !self.dropped
    }

    /// Whether the next statement (or opening guard) may be sent.
    pub(crate) fn may_send(&self) -> bool {
        !self.dropped
    }

    pub(crate) fn start(&mut self) {
        self.started = true;
    }

    /// Registers the statement about to be sent; `false` (nothing
    /// registered) when the handle was dropped, unless `forced` (a guard's
    /// closing ROLLBACK). Checked and set together, so a drop either comes
    /// before (refused) or after (cancels it).
    pub(crate) fn statement_started(&mut self, run: RunId, forced: bool) -> bool {
        if self.dropped && !forced {
            return false;
        }
        self.running = Some(run);
        true
    }

    pub(crate) fn statement_ended(&mut self) {
        self.running = None;
    }

    pub(crate) fn finish(&mut self) {
        self.finished = true;
        self.running = None;
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.finished
    }

    /// An explicit cancel: the statement to cancel, once per statement.
    pub(crate) fn cancel(&mut self, available: bool) -> Option<RunId> {
        let run = self.running?;
        if !available || self.cancelled == Some(run) || self.finished {
            return None;
        }
        self.cancelled = Some(run);
        Some(run)
    }

    /// The cancel request for `run` did not reach the server.
    pub(crate) fn cancel_not_delivered(&mut self, run: RunId) {
        if self.cancelled == Some(run) {
            self.cancelled = None;
        }
    }

    /// The handle was dropped: nothing more is sent; the statement to
    /// cancel, if one runs and cancel is available.
    pub(crate) fn drop_handle(&mut self, available: bool) -> Option<RunId> {
        if self.finished {
            return None;
        }
        self.dropped = true;
        self.cancel(available)
    }

    /// Stop waiting for `run` at `at` at the latest (an earlier time
    /// already set stays).
    pub(crate) fn stop_by(&mut self, run: RunId, at: std::time::Instant) {
        match self.stop_at {
            Some((r, t)) if r == run && t <= at => {}
            _ => self.stop_at = Some((run, at)),
        }
    }

    /// The server took the cancel for `run`: its answer is awaited.
    pub(crate) fn stop_not_needed(&mut self, run: RunId) {
        if self.stop_at.is_some_and(|(r, _)| r == run) {
            self.stop_at = None;
        }
    }

    /// When to stop waiting for `run`, if ever.
    pub(crate) fn stop_time(&self, run: RunId) -> Option<std::time::Instant> {
        self.stop_at.filter(|(r, _)| *r == run && !self.finished).map(|(_, t)| t)
    }
}

/// How long a cancel request may take to reach the server before the run
/// stops waiting for its statement (the server is then out of reach: the
/// session's link is treated as lost). A server that takes the request
/// answers the statement itself, however long it takes.
pub(crate) const CANCEL_DELIVERY: std::time::Duration = std::time::Duration::from_secs(3);

/// What tests watch on a test handle.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Default)]
pub struct RunProbe {
    cancels: std::sync::atomic::AtomicUsize,
    dropped: std::sync::atomic::AtomicBool,
}

#[cfg(any(test, feature = "test-support"))]
impl RunProbe {
    /// Cancel requests the run got (explicit or from a drop).
    pub fn cancels(&self) -> usize {
        self.cancels.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn dropped(&self) -> bool {
        self.dropped.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// A run's state shared by its handle, its task and its session.
pub(crate) struct RunShared {
    state: Mutex<RunState>,
    session: Weak<UserSession>,
    dropped: tokio::sync::Notify,
    /// Wakes [`RunShared::stop_wanted`] when `stop_at` changes.
    stop: tokio::sync::Notify,
    #[cfg(any(test, feature = "test-support"))]
    probe: Option<Arc<RunProbe>>,
}

impl RunShared {
    pub(crate) fn new(session: Weak<UserSession>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(RunState::default()),
            session,
            dropped: tokio::sync::Notify::new(),
            stop: tokio::sync::Notify::new(),
            #[cfg(any(test, feature = "test-support"))]
            probe: None,
        })
    }

    fn stop_by(&self, run: RunId, at: std::time::Instant) {
        self.state.lock().stop_by(run, at);
        self.stop.notify_waiters();
    }

    fn stop_not_needed(&self, run: RunId) {
        self.state.lock().stop_not_needed(run);
        self.stop.notify_waiters();
    }

    /// After a cancel request for `run`: waits for it to reach the server
    /// (the run's answer is then awaited as usual) and stops the wait when
    /// it can't be delivered, at once or after [`CANCEL_DELIVERY`].
    async fn deliver_cancel(self: &Arc<Self>, session: &UserSession, run: RunId) -> Result<(), CancelError> {
        self.stop_by(run, std::time::Instant::now() + CANCEL_DELIVERY);
        let r = session.cancel_running(run).await;
        match &r {
            Ok(()) => self.stop_not_needed(run),
            Err(CancelError::Failed(_) | CancelError::Unavailable(_)) => self.stop_by(run, std::time::Instant::now()),
            Err(_) => {}
        }
        r
    }

    /// Resolves when the run should stop waiting for statement `run`'s
    /// answer: a cancel (Esc, or the handle dropped) could not reach the
    /// server. Never resolves otherwise.
    pub(crate) async fn stop_wanted(&self, run: RunId) {
        loop {
            let changed = self.stop.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let at = self.state.lock().stop_time(run);
            match at {
                Some(at) => {
                    tokio::select! {
                        () = tokio::time::sleep_until(at.into()) => {
                            // Still wanted (not cleared meanwhile)?
                            if self.state.lock().stop_time(run).is_some_and(|t| t <= std::time::Instant::now()) {
                                return;
                            }
                        }
                        () = &mut changed => {}
                    }
                }
                None => changed.await,
            }
        }
    }

    pub(crate) fn may_send(&self) -> bool {
        self.state.lock().may_send()
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.state.lock().is_finished()
    }

    pub(crate) fn statement_started(&self, run: RunId, forced: bool) -> bool {
        self.state.lock().statement_started(run, forced)
    }

    pub(crate) fn statement_ended(&self) {
        self.state.lock().statement_ended();
    }

    /// Takes the start: `false` when the handle was dropped meanwhile.
    pub(crate) fn start(&self) -> bool {
        let mut s = self.state.lock();
        if !s.may_start() {
            return false;
        }
        s.start();
        true
    }

    pub(crate) fn finish(&self) {
        self.state.lock().finish();
    }

    /// Resolves once the handle is dropped.
    pub(crate) async fn wait_dropped(&self) {
        loop {
            let notified = self.dropped.notified();
            if !self.state.lock().may_send() {
                return;
            }
            notified.await;
        }
    }

    fn cancel_available(&self) -> bool {
        self.session.upgrade().is_some_and(|s| s.cancel_available())
    }

    /// Marks the run dropped and sends its one cancel (closing a tab or the
    /// connection).
    pub(crate) fn abandon(self: &Arc<Self>) {
        let available = self.cancel_available();
        let to_cancel = self.state.lock().drop_handle(available);
        self.dropped.notify_waiters();
        #[cfg(any(test, feature = "test-support"))]
        if let Some(p) = &self.probe {
            p.dropped.store(true, std::sync::atomic::Ordering::SeqCst);
            if self.session.upgrade().is_none() {
                p.cancels.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
        if let (Some(run), Some(session)) = (to_cancel, self.session.upgrade()) {
            let me = self.clone();
            crate::runtime().spawn(async move {
                let _ = me.deliver_cancel(&session, run).await;
            });
        }
    }
}

/// The owner's handle on a run. Not `Clone`: dropping it cancels the run,
/// then lets it drain.
pub struct RunHandle {
    shared: Arc<RunShared>,
    session: SessionId,
}

impl RunHandle {
    pub(crate) fn new(shared: Arc<RunShared>, session: SessionId) -> Self {
        Self { shared, session }
    }

    /// The session the run runs on.
    pub fn session(&self) -> SessionId {
        self.session
    }

    pub fn is_finished(&self) -> bool {
        self.shared.is_finished()
    }

    /// Explicit Cancel (the button, Esc). Idempotent: a statement gets one
    /// request. The run then ends with the server's cancellation error.
    pub async fn cancel(&self) -> Result<(), CancelError> {
        self.canceller().cancel().await
    }

    /// A cancel that can be sent from another task (the handle stays with
    /// its owner).
    pub fn canceller(&self) -> RunCancel {
        RunCancel { shared: self.shared.clone() }
    }

    /// A handle on no session, for UI tests: cancels and drops are counted
    /// in the returned probe.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(session: SessionId) -> (Self, Arc<RunProbe>) {
        let probe = Arc::new(RunProbe::default());
        let shared = Arc::new(RunShared {
            state: Mutex::new(RunState { started: true, running: Some(RunId::for_test(1)), ..RunState::default() }),
            session: Weak::new(),
            dropped: tokio::sync::Notify::new(),
            stop: tokio::sync::Notify::new(),
            probe: Some(probe.clone()),
        });
        (Self { shared, session }, probe)
    }
}

impl Drop for RunHandle {
    fn drop(&mut self) {
        if !self.shared.is_finished() {
            self.shared.abandon();
        }
    }
}

impl std::fmt::Debug for RunHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunHandle").field("session", &self.session).field("finished", &self.is_finished()).finish()
    }
}

/// An explicit cancel of a run, apart from its handle (see
/// [`RunHandle::canceller`]). Holding it does not keep the run alive.
#[derive(Clone)]
pub struct RunCancel {
    shared: Arc<RunShared>,
}

impl RunCancel {
    /// See [`RunHandle::cancel`].
    pub async fn cancel(&self) -> Result<(), CancelError> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(p) = &self.shared.probe {
            p.cancels.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Ok(());
        }
        let Some(session) = self.shared.session.upgrade() else { return Err(CancelError::NotRunning) };
        if let Some(u) = session.cancel_unavailable() {
            // The control lane can't reach the server: stop waiting for the
            // statement now (the session's link is treated as lost), so the
            // user is never stuck behind a server out of reach.
            if matches!(u, crate::control::CancelUnavailable::LaneFailed { .. }) {
                let running = self.shared.state.lock().running;
                if let Some(run) = running {
                    self.shared.stop_by(run, std::time::Instant::now());
                }
            }
            return Err(CancelError::Unavailable(u));
        }
        let run = {
            let mut s = self.shared.state.lock();
            if s.running.is_none() {
                return Err(CancelError::NotRunning);
            }
            match s.cancel(true) {
                Some(run) => run,
                // Already requested for this statement.
                None => return Ok(()),
            }
        };
        let r = self.shared.deliver_cancel(&session, run).await;
        if matches!(r, Err(CancelError::Failed(_) | CancelError::Unavailable(_))) {
            // Not delivered: a later Cancel may try again.
            self.shared.state.lock().cancel_not_delivered(run);
        }
        r
    }
}

/// A run's handle was dropped before it delivered (or it never started).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunDropped;

impl std::fmt::Display for RunDropped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The run was stopped before it finished.")
    }
}

impl std::error::Error for RunDropped {}

/// A run's result: a plain future, awaitable from any executor.
pub struct RunDone<T>(oneshot::Receiver<T>);

impl<T> RunDone<T> {
    pub(crate) fn new(rx: oneshot::Receiver<T>) -> Self {
        Self(rx)
    }

    /// A result known at once (tests, or a run refused before it started).
    pub fn ready(value: T) -> Self {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(value);
        Self(rx)
    }
}

impl<T> Future for RunDone<T> {
    type Output = Result<T, RunDropped>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0).poll(cx).map(|r| r.map_err(|_| RunDropped))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(n: u64) -> RunId {
        RunId::for_test(n)
    }

    #[test]
    fn a_cancel_that_cannot_reach_the_server_stops_the_wait() {
        let now = std::time::Instant::now();
        let mut s = RunState::default();
        s.start();
        assert!(s.statement_started(run(1), false));
        assert_eq!(s.stop_time(run(1)), None, "no cancel: waited for as long as it runs");
        s.stop_by(run(1), now + CANCEL_DELIVERY);
        assert_eq!(s.stop_time(run(1)), Some(now + CANCEL_DELIVERY), "the cancel's delivery limit");
        s.stop_by(run(1), now);
        assert_eq!(s.stop_time(run(1)), Some(now), "not delivered: at once");
        s.stop_by(run(1), now + CANCEL_DELIVERY);
        assert_eq!(s.stop_time(run(1)), Some(now), "never put off again");
        assert_eq!(s.stop_time(run(2)), None, "another statement's");
        s.stop_not_needed(run(1));
        assert_eq!(s.stop_time(run(1)), None, "the server took the cancel: its answer is awaited");
        s.stop_by(run(1), now);
        s.finish();
        assert_eq!(s.stop_time(run(1)), None, "a finished run waits for nothing");
    }

    #[test]
    fn dropped_before_start_never_starts() {
        let mut s = RunState::default();
        assert_eq!(s.drop_handle(true), None, "nothing runs, nothing to cancel");
        assert!(!s.may_start());
    }

    #[test]
    fn dropped_during_a_statement_cancels_it_once_and_sends_no_more() {
        let mut s = RunState::default();
        s.start();
        assert!(s.statement_started(run(1), false));
        s.statement_ended();
        assert!(s.statement_started(run(2), false));
        assert_eq!(s.drop_handle(true), Some(run(2)), "one cancel request for statement k");
        assert_eq!(s.drop_handle(true), None, "never a second one");
        assert!(!s.may_send(), "no statement k+1");
        // The closing guard ROLLBACK is sent by exec regardless of may_send
        // (only user statements and opening guards check it).
        s.statement_ended();
        s.finish();
        assert!(s.is_finished());
    }

    #[test]
    fn dropped_after_finish_sends_nothing() {
        let mut s = RunState::default();
        s.start();
        assert!(s.statement_started(run(1), false));
        s.finish();
        assert_eq!(s.drop_handle(true), None);
    }

    #[test]
    fn unavailable_cancel_only_drains() {
        let mut s = RunState::default();
        s.start();
        assert!(s.statement_started(run(1), false));
        assert_eq!(s.drop_handle(false), None);
        assert!(!s.may_send());
    }

    #[test]
    fn cancel_after_the_statement_ended_sends_nothing() {
        let mut s = RunState::default();
        s.start();
        assert!(s.statement_started(run(1), false));
        s.statement_ended();
        assert_eq!(s.cancel(true), None);
    }

    #[test]
    fn a_statement_registered_after_the_drop_is_refused_but_the_closing_rollback_is_not() {
        let mut s = RunState::default();
        s.start();
        assert_eq!(s.drop_handle(true), None, "between statements: nothing to cancel");
        assert!(!s.statement_started(run(4), false), "the next statement is not sent");
        assert!(s.statement_started(run(5), true), "the guard's ROLLBACK still is");
    }

    #[test]
    fn a_cancel_that_failed_to_send_can_be_tried_again() {
        let mut s = RunState::default();
        s.start();
        assert!(s.statement_started(run(6), false));
        assert_eq!(s.cancel(true), Some(run(6)));
        s.cancel_not_delivered(run(6));
        assert_eq!(s.cancel(true), Some(run(6)), "tried again");
    }

    #[test]
    fn cancel_twice_is_one_request() {
        let mut s = RunState::default();
        s.start();
        assert!(s.statement_started(run(3), false));
        assert_eq!(s.cancel(true), Some(run(3)));
        assert_eq!(s.cancel(true), None);
    }
}
