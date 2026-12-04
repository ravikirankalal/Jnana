//! Owned runs: every run of user SQL returns a [`RunHandle`] owned by its
//! tab, and a [`RunDone`] future with its result.
//!
//! - The run task is spawned on the database runtime and never aborted.
//! - Dropping the handle cancels the run (one request through the control
//!   lane, when cancel is available), then lets it drain: nothing more is
//!   sent, except a guard's closing ROLLBACK, and the session sees every
//!   statement finish.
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
}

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
    #[cfg(any(test, feature = "test-support"))]
    probe: Option<Arc<RunProbe>>,
}

impl RunShared {
    pub(crate) fn new(session: Weak<UserSession>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(RunState::default()),
            session,
            dropped: tokio::sync::Notify::new(),
            #[cfg(any(test, feature = "test-support"))]
            probe: None,
        })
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
            crate::runtime().spawn(async move {
                let _ = session.cancel_running(run).await;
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
        let r = session.cancel_running(run).await;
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
