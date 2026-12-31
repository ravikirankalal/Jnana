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
use crate::{CancelledBy, SessionId, UserSession};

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
    /// A stop was asked for: nothing more of the run is sent, also when
    /// nothing of it was on the server to cancel.
    halted: bool,
    /// The statement of this run on the server now.
    running: Option<RunId>,
    /// The statement a cancel was requested for (one request per statement).
    cancelled: Option<RunId>,
    /// Who asked for that cancel (`None`: no one named).
    cancelled_by: Option<CancelledBy>,
    /// Who closed what the run belongs to, named by the drop's cancel.
    closed_by: Option<CancelledBy>,
    /// When to stop waiting for `RunId`'s answer and let the session go
    /// (its link is then treated as lost): set when a cancel is requested,
    /// cleared once the server took the request, brought forward to now
    /// when it could not be delivered. See [`RunShared::stop_wanted`].
    stop_at: Option<(RunId, std::time::Instant)>,
    /// When Oracle's break for `RunId` went out.
    broke: Option<(RunId, std::time::Instant)>,
    /// A Stop was told that nothing can tell the server to stop `RunId`.
    told_cannot: Option<RunId>,
    /// A Stop was told that `RunId`'s cancel was taken long ago and nothing
    /// has answered.
    told_unanswered: Option<RunId>,
    /// Who asked for the wait to be ended.
    ended_by: Option<CancelledBy>,
    /// The wait for `RunId` was ended for that reason.
    given_up: Option<(RunId, crate::control::CancelUnavailable)>,
    /// Who asked to stop `RunId`, delivered to the server or not.
    asked: Option<(RunId, Option<CancelledBy>)>,
    /// Jnana stopped `RunId` itself: its fetch loop sent no more.
    ended_here: Option<RunId>,
    /// Who stopped the run while it waited for a silent server, before any
    /// statement of it was registered.
    stopped_waiting: Option<CancelledBy>,
    /// When the person last pressed Stop for `RunId`, by key or button.
    pressed: Option<(RunId, std::time::Instant)>,
    /// When they were told what a second Stop of `RunId` would cost.
    told_at: Option<(RunId, std::time::Instant)>,
    /// The run whose refused press has been told.
    refused: Option<RunId>,
}

/// One press of Stop by the person.
#[derive(Clone, Copy)]
struct Press {
    at: std::time::Instant,
    /// Their press before this one, of the same statement.
    previous: Option<std::time::Instant>,
    /// The stop key down at the time, and since when ([`crate::stop_keys`]);
    /// none for a button, menu or palette.
    key: Option<(&'static str, std::time::Instant)>,
}

impl Press {
    /// Whether it is no further press: it follows the one before too
    /// closely, or its key has been down since then (a held key's first
    /// repeat comes later than that).
    fn repeats(self) -> bool {
        self.previous.is_some_and(|previous| {
            self.at.saturating_duration_since(previous) < REPEATS_WITHIN || self.key.is_some_and(|(_, since)| since <= previous)
        })
    }
}

/// How long after the words about its cost a second Stop counts, and the
/// longest gap between presses that is taken for a double click.
const SECOND_AFTER: std::time::Duration = std::time::Duration::from_secs(1);
/// Said to an agent whose Stop was sent long ago and brought nothing.
const STOP_UNANSWERED: &str = "The cancel was sent and has brought no answer: the statement may still be running. Only the person can close the connection.";
const REPEATS_WITHIN: std::time::Duration = std::time::Duration::from_millis(300);

impl RunState {
    /// Whether the run may start (it was not dropped while waiting).
    pub(crate) fn may_start(&self) -> bool {
        !self.dropped
    }

    /// Whether the next statement (or opening guard) may be sent.
    pub(crate) fn may_send(&self) -> bool {
        !self.dropped
    }

    /// Whether the run was asked to stop: a Stop pressed, or its handle
    /// dropped.
    pub(crate) fn stop_pressed(&self) -> bool {
        self.halted || self.dropped
    }

    pub(crate) fn start(&mut self) {
        self.started = true;
    }

    /// Notes who first asked to stop `run`.
    fn ask_stop(&mut self, run: RunId, by: Option<CancelledBy>) {
        if self.asked.as_ref().is_none_or(|(asked, _)| *asked != run) {
            self.asked = Some((run, by));
        }
    }

    /// Jnana stopped `run` itself: whoever asked is credited, also where
    /// the server was never told (or refused).
    fn end_here(&mut self, run: RunId) {
        self.ended_here = Some(run);
        if self.cancelled != Some(run)
            && let Some((asked, by)) = &self.asked
            && *asked == run
        {
            self.cancelled_by = by.clone();
            self.cancelled = Some(run);
        }
    }

    /// Registers the statement about to be sent; `false` (nothing
    /// registered) when a stop was asked for or the handle was dropped,
    /// unless `forced` (a guard's closing ROLLBACK). Checked and set
    /// together, so a stop either comes before (refused) or after (cancels
    /// it): there is no moment in which it is lost.
    pub(crate) fn statement_started(&mut self, run: RunId, forced: bool) -> bool {
        if (self.dropped || self.halted) && !forced {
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

    /// A stop: from here nothing more of the run is sent.
    pub(crate) fn halt(&mut self) {
        self.halted = true;
    }

    /// An explicit cancel, asked for by `by`: the statement to cancel, once
    /// per statement.
    pub(crate) fn cancel(&mut self, available: bool, by: Option<CancelledBy>) -> Option<RunId> {
        let run = self.running?;
        if !available || self.cancelled == Some(run) || self.finished {
            return None;
        }
        self.cancelled = Some(run);
        self.cancelled_by = by;
        Some(run)
    }

    /// The cancel request for `run` did not reach the server.
    pub(crate) fn cancel_not_delivered(&mut self, run: RunId) {
        if self.cancelled == Some(run) {
            self.cancelled = None;
            self.cancelled_by = None;
        }
    }

    /// Who asked to stop statement `run`, when a cancel was requested for
    /// it (and not withdrawn as undelivered).
    pub(crate) fn stopped_by(&self, run: RunId) -> Option<CancelledBy> {
        if self.cancelled == Some(run) { self.cancelled_by.clone() } else { None }
    }

    /// The handle was dropped: nothing more is sent; the statement to
    /// cancel, if one runs and cancel is available.
    pub(crate) fn drop_handle(&mut self, available: bool) -> Option<RunId> {
        if self.finished {
            return None;
        }
        self.dropped = true;
        // A dropped handle names whoever closed it, when that was said.
        self.cancel(available, self.closed_by.clone())
    }

    /// `by` closed what the run belongs to; nothing is asked of the server
    /// until the handle is dropped.
    pub(crate) fn close_by(&mut self, by: CancelledBy) {
        self.closed_by = Some(by);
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

    /// Oracle's break for `run` went out: nothing says it arrived, so the
    /// wait stays, and a second Stop may end it after
    /// [`crate::limits::BREAK_ANSWER`].
    pub(crate) fn break_sent(&mut self, run: RunId, at: std::time::Instant) {
        self.broke = Some((run, at));
    }

    /// Whether what `run`'s person was last told about closing still stands
    /// ([`crate::limits::TOLD_STANDS`]).
    fn told_stands(&self, run: RunId) -> bool {
        self.told_at.is_some_and(|(told, at)| told == run && at.elapsed() < crate::limits::TOLD_STANDS.get())
    }

    /// A second Stop at `now`: a break for the statement on the server has
    /// gone unanswered long enough to stop waiting.
    pub(crate) fn second_stop(&mut self, now: std::time::Instant) -> bool {
        let Some((run, at)) = self.broke.filter(|(r, _)| self.running == Some(*r)) else { return false };
        let due = now >= at + crate::limits::BREAK_ANSWER.get();
        if due {
            self.stop_by(run, now);
        }
        due
    }

    /// When the break for `run` was sent.
    fn broke_at(&self, run: RunId) -> Option<std::time::Instant> {
        self.broke.filter(|(r, _)| *r == run).map(|(_, at)| at)
    }

    pub(crate) fn broke(&self, run: RunId) -> bool {
        self.broke.is_some_and(|(r, _)| r == run)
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

/// A control session that had died says so in its error before this; one that fails later got no answer, which is a silent server's.
const DIED_BY: std::time::Duration = std::time::Duration::from_millis(2500);

/// How long opening the control session anew may take before the server is
/// out of reach: several ways there and back, on a slow line each a second.
const LANE_OPENING: std::time::Duration = std::time::Duration::from_secs(8);

/// Whether the control session is open, or was opened in [`LANE_OPENING`].
/// The opening goes on past that for a later press to find.
async fn lane_open(session: &UserSession) -> bool {
    tokio::time::timeout(LANE_OPENING, session.open_lane()).await.unwrap_or(false)
}

/// The time a cancel has to reach the server: [`CANCEL_DELIVERY`], counted
/// from when the control session is open.
async fn delivery_window(session: &UserSession) {
    if lane_open(session).await {
        tokio::time::sleep(CANCEL_DELIVERY).await;
    }
}

/// A server that took a cancel of the statement this long before a further
/// Stop is not called out of reach.
const TAKEN_LATELY: std::time::Duration = std::time::Duration::from_secs(10);

/// What tests watch on a test handle.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Default)]
pub struct RunProbe {
    cancels: std::sync::atomic::AtomicUsize,
    dropped: std::sync::atomic::AtomicBool,
    cancelled_by: Mutex<Option<CancelledBy>>,
    answers: Mutex<Option<CancelError>>,
}

#[cfg(any(test, feature = "test-support"))]
impl RunProbe {
    /// Who the last explicit cancel named (`None`: no one, or none yet).
    pub fn cancelled_by(&self) -> Option<CancelledBy> {
        self.cancelled_by.lock().clone()
    }

    /// Every explicit cancel from now on is answered `error`.
    pub fn answers(&self, error: CancelError) {
        *self.answers.lock() = Some(error);
    }

    /// Cancels go through again.
    pub fn takes_cancels(&self) {
        *self.answers.lock() = None;
    }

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
    /// `confirmed`: the person was told what closing costs and pressed again,
    /// so no control session is waited for to open.
    async fn deliver_cancel(self: &Arc<Self>, session: &UserSession, run: RunId, confirmed: bool) -> Result<(), CancelError> {
        // Gone, or busy with a request nothing has answered: silent either way.
        if confirmed && !session.cancels_by_break() && session.lane_has_session().await != Some(true) {
            // The wait ends now, as for a cancel that didn't arrive.
            self.stop_by(run, std::time::Instant::now());
            return Ok(());
        }
        let delivery = if lane_open(session).await { CANCEL_DELIVERY } else { std::time::Duration::ZERO };
        self.stop_by(run, std::time::Instant::now() + delivery);
        let asked = std::time::Instant::now();
        let mut r = session.cancel_running(run).await;
        // The control session itself had died, unnoticed until now: that
        // says nothing of the server. It is opened anew and asked once more.
        if matches!(r, Err(CancelError::Failed(_))) && asked.elapsed() < DIED_BY && session.engine() != crate::Engine::Oracle && session.lane_has_session().await == Some(false) {
            self.stop_not_needed(run);
            if lane_open(session).await {
                self.stop_by(run, std::time::Instant::now() + CANCEL_DELIVERY);
                r = session.cancel_running(run).await;
            }
        }
        match &r {
            Ok(()) => {
                self.stop_not_needed(run);
                // Oracle: `Ok` says only that the break's bytes went out, or
                // that the server took ALTER SYSTEM CANCEL SQL, and behind a
                // dispatcher the statement may still never answer.
                if session.engine() == crate::Engine::Oracle {
                    self.state.lock().break_sent(run, std::time::Instant::now());
                }
            }
            Err(CancelError::Failed(_) | CancelError::Unavailable(_)) => self.stop_by(run, std::time::Instant::now()),
            // Refused by a server that answers: the statement is waited for.
            Err(CancelError::NotTaken(_)) => self.stop_not_needed(run),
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

    pub(crate) fn stop_pressed(&self) -> bool {
        self.state.lock().stop_pressed()
    }

    /// Stop waiting for `run` now because nothing can tell the server to
    /// stop it: its connection is closed.
    pub(crate) fn give_up(&self, run: RunId, why: crate::control::CancelUnavailable) {
        self.state.lock().given_up = Some((run, why));
        self.stop_by(run, std::time::Instant::now());
    }

    /// Why the wait for `run` was ended, when it was for that.
    pub(crate) fn given_up(&self, run: RunId) -> Option<crate::control::CancelUnavailable> {
        self.state.lock().given_up.as_ref().filter(|(r, _)| *r == run).map(|(_, why)| why.clone())
    }

    /// Who asked for the wait to be ended, when a cancel did that.
    pub(crate) fn ended_by(&self) -> Option<CancelledBy> {
        self.state.lock().ended_by.clone()
    }

    /// See [`RunState::broke`].
    pub(crate) fn broke(&self, run: RunId) -> bool {
        self.state.lock().broke(run)
    }

    /// Whether a cancel of statement `run` was asked for (by anyone) and not
    /// withdrawn as undelivered.
    pub(crate) fn cancel_asked(&self, run: RunId) -> bool {
        self.state.lock().cancelled == Some(run)
    }

    /// Waits for `ready`, unless the run is stopped or its handle dropped
    /// first (`false`): for what must be in before anything is sent.
    pub(crate) async fn unless_halted(&self, ready: impl Future<Output = ()>) -> bool {
        tokio::pin!(ready);
        loop {
            let changed = self.stop.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let s = self.state.lock();
                if s.halted || s.dropped {
                    return false;
                }
            }
            tokio::select! {
                () = &mut ready => return true,
                () = &mut changed => {}
                () = self.wait_dropped() => return false,
            }
        }
    }

    /// See [`RunState::stopped_by`].
    pub(crate) fn stopped_by(&self, run: RunId) -> Option<CancelledBy> {
        self.state.lock().stopped_by(run)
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

    /// Whether a Stop sent for the statement on the server has brought no
    /// answer for [`crate::limits::BREAK_ANSWER`].
    pub(crate) fn stop_unanswered(&self) -> bool {
        let s = self.state.lock();
        let at = s.running.filter(|_| !s.finished).and_then(|run| s.broke_at(run));
        at.is_some_and(|at| at.elapsed() >= crate::limits::BREAK_ANSWER.get())
    }

    /// The person's Reconnect over such a statement: its wait ends, as at a
    /// second Stop.
    pub(crate) fn give_up_unanswered_stop(&self) {
        let ended = {
            let mut s = self.state.lock();
            let ended = s.second_stop(std::time::Instant::now());
            if ended {
                s.ended_by = Some(CancelledBy::User);
            }
            ended
        };
        if ended {
            self.stop.notify_waiters();
        }
    }

    /// Resolves once statement `run` is no longer the one running.
    async fn ended(&self, run: RunId) {
        while self.state.lock().running == Some(run) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    /// Whether this press of the person's may be the one that closes: not
    /// within [`SECOND_AFTER`] of the words, and see [`Self::single_press`].
    /// A key must have gone down that long after them too: one pressed
    /// sooner, and refused, never counts by being held on.
    async fn second_press(&self, run: RunId, press: Press) -> Result<(), CancelError> {
        let told = self.state.lock().told_at.filter(|(told, _)| *told == run).map(|(_, at)| at);
        match told {
            Some(told) if press.at.saturating_duration_since(told) >= SECOND_AFTER => self.single_press(run, press, told + SECOND_AFTER).await,
            _ => Err(self.refused_press(run, press)),
        }
    }

    /// Whether the person's press stands alone: not a key held since before
    /// `from` (however slowly it repeats), not one of a double click, and
    /// nothing follows it at once. A statement over by then is left alone.
    async fn single_press(&self, run: RunId, press: Press, from: std::time::Instant) -> Result<(), CancelError> {
        let held = press.key.is_some_and(|(_, since)| since < from);
        if held || press.previous.is_some_and(|previous| press.at.saturating_duration_since(previous) < REPEATS_WITHIN) {
            return Err(self.refused_press(run, press));
        }
        // A second click or a repeat right after it takes this one's place.
        tokio::time::sleep(REPEATS_WITHIN).await;
        {
            let mut s = self.state.lock();
            if s.running != Some(run) {
                return Err(CancelError::TooSoon { first: false, key: None });
            }
            if s.pressed == Some((run, press.at)) {
                // It counts: what follows it (the same key held on) is
                // never told that nothing was closed.
                s.refused = Some(run);
                return Ok(());
            }
        }
        Err(self.refused_press(run, press))
    }

    /// A press that does nothing: the first one of the run is told why.
    fn refused_press(&self, run: RunId, press: Press) -> CancelError {
        let mut s = self.state.lock();
        let first = s.refused != Some(run);
        s.refused = Some(run);
        CancelError::TooSoon { first, key: press.key.map(|(key, _)| key) }
    }

    /// See [`RunState::stopped_waiting`].
    pub(crate) fn stopped_waiting_by(&self) -> Option<CancelledBy> {
        self.state.lock().stopped_waiting.clone()
    }

    /// See [`RunState::end_here`].
    pub(crate) fn end_here(&self, run: RunId) {
        self.state.lock().end_here(run);
    }

    /// Whether the stop asked for statement `run` ends it on Jnana's side.
    /// A fetch under way is waited for ([`CANCEL_DELIVERY`] at most).
    /// `false`: it runs on at the server, or it ended some other way.
    async fn stopped_by_us(&self, session: &UserSession, run: RunId) -> bool {
        let until = std::time::Instant::now() + CANCEL_DELIVERY;
        loop {
            let (ended, running) = {
                let s = self.state.lock();
                (s.ended_here == Some(run), s.running == Some(run))
            };
            if ended {
                return true;
            }
            if !running {
                return false;
            }
            if session.between_calls() {
                return true;
            }
            if !session.fetch_under_way() || std::time::Instant::now() >= until {
                return false;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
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

    /// Its Stop, without a handle: for what no tab owns as a run (COMMIT,
    /// ROLLBACK, a grid edit).
    pub(crate) fn canceller(self: Arc<Self>) -> RunCancel {
        RunCancel { shared: self }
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
                if let Some(by) = self.state.lock().closed_by.clone() {
                    *p.cancelled_by.lock() = Some(by);
                }
            }
        }
        if let (Some(run), Some(session)) = (to_cancel, self.session.upgrade()) {
            let me = self.clone();
            // An agent's close never gives up a connection that holds the
            // person's change: the server is only asked.
            let ask_only = matches!(self.state.lock().closed_by, Some(CancelledBy::Agent(_))) && session.persons_change_open();
            crate::runtime().spawn(async move {
                if ask_only {
                    let _ = session.cancel_running(run).await;
                } else {
                    let _ = me.deliver_cancel(&session, run, false).await;
                }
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
    /// Names no one: prefer [`RunHandle::cancel_by`].
    pub async fn cancel(&self) -> Result<(), CancelError> {
        self.canceller().cancel().await
    }

    /// [`RunHandle::cancel`], asked for by `by`: the statement's Activity
    /// row says who stopped it ([`crate::ActivityEntry::cancelled_by`]).
    pub async fn cancel_by(&self, by: CancelledBy) -> Result<(), CancelError> {
        self.canceller().cancel_by(by).await
    }

    /// Says who closed what the run belongs to (a tab), just before the
    /// handle is dropped: the drop's cancel then names them in the Activity
    /// row. Nothing is sent by this itself.
    pub fn closed_by(&self, by: CancelledBy) {
        self.shared.state.lock().close_by(by);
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
    /// See [`RunHandle::cancel`]: names no one (the row says only that the
    /// statement was stopped).
    pub async fn cancel(&self) -> Result<(), CancelError> {
        self.request(None).await
    }

    /// See [`RunHandle::cancel_by`].
    pub async fn cancel_by(&self, by: CancelledBy) -> Result<(), CancelError> {
        self.request(Some(by)).await
    }

    /// Stops what of the run has not been sent yet, at once: call it where
    /// the stop is decided, before the cancel travels to the database
    /// thread.
    pub fn halt(&self) {
        self.shared.state.lock().halt();
        self.shared.stop.notify_waiters();
    }

    async fn request(&self, by: Option<CancelledBy>) -> Result<(), CancelError> {
        self.halt();
        #[cfg(any(test, feature = "test-support"))]
        if let Some(p) = &self.shared.probe {
            p.cancels.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            *p.cancelled_by.lock() = by;
            return p.answers.lock().clone().map_or(Ok(()), Err);
        }
        let Some(session) = self.shared.session.upgrade() else { return Err(CancelError::NotRunning) };
        // Only a person's press can give anything up; agents and Jnana only
        // ask the server. Every press of the person's is noted, so that a
        // held key is known for one.
        let person = !matches!(by, Some(CancelledBy::Agent(_) | CancelledBy::Jnana));
        let press = person.then(|| {
            let crate::StopPress { at, key } = crate::StopPress::current();
            let mut s = self.shared.state.lock();
            let previous = s.pressed.filter(|(run, _)| s.running == Some(*run)).map(|(_, at)| at);
            s.pressed = s.running.map(|run| (run, at));
            Press { at, previous, key }
        });
        // It waits behind an answer the server hasn't given: nothing of it is
        // there to cancel, and the stop above ends its wait.
        if session.read_unanswered() {
            let mut s = self.shared.state.lock();
            if s.running.is_none() {
                s.stopped_waiting = by.clone();
            }
            s.cancel(true, by);
            return Ok(());
        }
        // Between two fetches nothing is on the server to cancel, whoever
        // may cancel there: the fetch loop stops itself.
        let running = self.shared.state.lock().running;
        if let Some(run) = running {
            self.shared.state.lock().ask_stop(run, by.clone());
            if session.stop_fetching(run) {
                self.shared.state.lock().cancel(true, by);
                return Ok(());
            }
        }
        if let Some(u) = session.cancel_unavailable() {
            // A fetch is under way and no more follow it: nothing runs on
            // that the server would have to be told about.
            if let Some(run) = running
                && self.shared.stopped_by_us(&session, run).await
            {
                return Ok(());
            }
            // Stopping now means closing the connection: with a change open
            // before the statement that is the person's to decide, and an
            // agent's Stop neither does it nor counts as the person's first
            // one.
            if !person && session.change_was_open() {
                let words = session.past_limit().map_or_else(|| session.only_closing_stops(), |w| w.to_string());
                return Err(CancelError::PersonOnly(words));
            }
            // The control lane can't reach the server: stop waiting for the
            // statement now (the session's link is treated as lost), so the
            // user is never stuck behind a server out of reach.
            if matches!(u, crate::control::CancelUnavailable::LaneFailed { .. }) {
                let running = self.shared.state.lock().running;
                if let Some(run) = running {
                    self.shared.state.lock().ended_by = by;
                    self.shared.stop_by(run, std::time::Instant::now());
                }
                return Err(CancelError::Unavailable(u));
            }
            // This user may not cancel: the first Stop says so, a second
            // closes the connection, so no wait is left without an end.
            let again = {
                let mut s = self.shared.state.lock();
                let Some(run) = s.running else { return Err(CancelError::NotRunning) };
                let again = s.told_cannot == Some(run) && s.told_stands(run);
                // An agent or Jnana hears it, and its Stop counts for
                // nothing.
                if person && !again {
                    s.told_cannot = Some(run);
                    s.told_at = Some((run, std::time::Instant::now()));
                }
                again.then_some(run)
            };
            let (Some(run), Some(press)) = (again, press) else {
                return Err(CancelError::Refused { why: u, costs: session.closing_costs() });
            };
            self.shared.second_press(run, press).await?;
            self.shared.state.lock().ended_by = by;
            self.shared.give_up(run, u);
            return Ok(());
        }
        // PostgreSQL, MySQL: the server took the cancel long ago and the
        // statement's answer still hasn't come. The person's way out, as for
        // Oracle's break: told what closing costs, the Stop after that
        // closes. A held key is one press, and nothing happens by itself.
        // Oracle's ALTER SYSTEM with a change open too: a long rollback is
        // the server at work on the cancel it took, never one that "hasn't
        // taken" it. With none open, its second Stop ends the wait as ever.
        if let (Some(press), Some(run)) = (press, running)
            && (session.engine() != crate::Engine::Oracle || session.change_was_open() && !session.cancels_by_break())
            && session.cancel_unanswered(run)
        {
            if press.repeats() {
                return Ok(());
            }
            // The first ones may have been swallowed (a handler in a
            // procedure): it goes again with whatever this press is told.
            let on = session.clone();
            crate::runtime().spawn(async move { on.cancel_running(run).await });
            // These words first, also where an earlier Stop was told that the
            // cancel hadn't arrived and it then did.
            let stands = {
                let s = self.shared.state.lock();
                s.told_unanswered == Some(run) && s.told_stands(run)
            };
            if !stands {
                let mut s = self.shared.state.lock();
                (s.told_unanswered, s.told_cannot) = (Some(run), Some(run));
                s.told_at = Some((run, std::time::Instant::now()));
                return Err(CancelError::Unanswered { costs: session.closing_costs() });
            }
            self.shared.second_press(run, press).await?;
            {
                let mut s = self.shared.state.lock();
                // The wait ends as for a cancel nothing answered.
                s.ended_by = by;
                s.break_sent(run, std::time::Instant::now());
            }
            self.shared.stop_by(run, std::time::Instant::now());
            return Ok(());
        }
        // With a change open, a first Stop closes nothing: where the cancel
        // doesn't arrive, it says what a second one would cost.
        let mut confirmed = false;
        if let Some(run) = running
            && session.change_was_open()
        {
            let told = {
                let s = self.shared.state.lock();
                s.told_cannot == Some(run) && s.told_stands(run)
            };
            let (Some(press), true) = (press, told) else {
                return self.stop_keeping_change(&session, run, by, press.is_some_and(Press::repeats)).await;
            };
            self.shared.second_press(run, press).await?;
            confirmed = true;
        }
        let asked = {
            let mut s = self.shared.state.lock();
            if s.running.is_none() {
                // It may have been this cancel that ended it.
                let ours = running.is_some() && s.ended_here == running;
                return if ours { Ok(()) } else { Err(CancelError::NotRunning) };
            }
            s.cancel(true, by.clone())
        };
        let Some(run) = asked else {
            // Already requested for this statement. A second Stop ends the
            // wait for a break nothing answered, and gives the connection up:
            // the person's own press only. An agent's is told so, not Ok.
            if !person && self.shared.stop_unanswered() {
                return Err(CancelError::PersonOnly(STOP_UNANSWERED.into()));
            }
            // PostgreSQL, MySQL: the first may have reached the server before
            // the statement did. A further Stop sends it again.
            if let Some(run) = running
                && session.engine() != crate::Engine::Oracle
            {
                return self.send_again(&session, run, by, press.is_some_and(Press::repeats)).await;
            }
            let (Some(press), Some(run)) = (press, running) else { return Ok(()) };
            // Its words come once the break has had its time.
            let words = self.shared.state.lock().broke_at(run).map(|at| at + crate::limits::BREAK_ANSWER.get());
            let Some(words) = words.filter(|w| *w <= press.at) else { return Ok(()) };
            self.shared.single_press(run, press, words).await?;
            let ended = {
                let mut s = self.shared.state.lock();
                let ended = s.second_stop(std::time::Instant::now());
                if ended {
                    s.ended_by = by;
                }
                ended
            };
            if ended {
                self.shared.stop.notify_waiters();
            }
            return Ok(());
        };
        // Returns once the statement has ended, also while the request (or
        // what it tears down) is still going: that goes on behind.
        let mut request = {
            let (shared, on) = (self.shared.clone(), session.clone());
            crate::runtime().spawn(async move { shared.deliver_cancel(&on, run, confirmed).await })
        };
        let r = tokio::select! {
            r = &mut request => r.unwrap_or_else(|e| Err(CancelError::Failed(e.to_string()))),
            () = self.shared.ended(run) => return Ok(()),
        };
        // Whatever became of the request (the statement over before the
        // server took it, or refused for now), Jnana's own stop may have
        // ended it: that is the answer then.
        if r.is_err() && self.shared.stopped_by_us(&session, run).await {
            self.shared.stop_not_needed(run);
            return Ok(());
        }
        if matches!(r, Err(CancelError::Failed(_) | CancelError::NotTaken(_) | CancelError::Unavailable(_))) {
            // Not delivered: a later Cancel may try again.
            self.shared.state.lock().cancel_not_delivered(run);
        }
        r
    }
}

impl RunCancel {
    /// A further Stop of a statement still running: the cancel goes again.
    /// A key held down or a double click is no further Stop. An agent is not
    /// told `Ok` while nothing has stopped. A press is answered in time: a
    /// run that ends meanwhile has nothing more to say, and a cancel not
    /// delivered in [`CANCEL_DELIVERY`] counts as one that didn't arrive.
    async fn send_again(&self, session: &Arc<UserSession>, run: RunId, by: Option<CancelledBy>, repeats: bool) -> Result<(), CancelError> {
        if repeats {
            return Ok(());
        }
        let person = !matches!(by, Some(CancelledBy::Agent(_) | CancelledBy::Jnana));
        let pressed = std::time::Instant::now();
        // A task of its own: a silent server's answer is not cut off halfway.
        let on = session.clone();
        let mut request = crate::runtime().spawn(async move { on.cancel_running(run).await });
        let sent = tokio::select! {
            r = &mut request => Some(r.unwrap_or_else(|e| Err(CancelError::Failed(e.to_string())))),
            () = self.shared.ended(run) => return Ok(()),
            () = delivery_window(session) => None,
        };
        // Behind other cancels in the queue, or while the lane opens anew: a
        // server that took one of this statement just now is there.
        let sent = match sent {
            None if session.cancel_taken_lately(run, pressed, TAKEN_LATELY) => Some(Ok(())),
            sent => sent,
        };
        match sent {
            Some(Ok(())) if !person => {}
            Some(Ok(()) | Err(CancelError::NotRunning)) => return Ok(()),
            Some(Err(e)) => return Err(e),
            None => {
                self.shared.state.lock().cancel_not_delivered(run);
                // By the rules of a first Stop: with a change open it is
                // told what closing costs, else the wait ends now.
                if session.change_was_open() {
                    return Err(self.unreached(session, run, person));
                }
                self.shared.state.lock().ended_by = by;
                self.shared.stop_by(run, std::time::Instant::now());
                return Ok(());
            }
        }
        tokio::select! {
            () = self.shared.ended(run) => Ok(()),
            () = tokio::time::sleep(SECOND_AFTER) => {
                Err(CancelError::PersonOnly("The cancel was sent again, and the statement is still running.".into()))
            }
        }
    }

    /// The first Stop of a statement with a change open: the cancel is sent,
    /// and nothing is given up however it goes. One that didn't arrive is
    /// told with what stopping again would cost (only the person may).
    async fn stop_keeping_change(&self, session: &Arc<UserSession>, run: RunId, by: Option<CancelledBy>, repeats: bool) -> Result<(), CancelError> {
        let person = !matches!(by, Some(CancelledBy::Agent(_) | CancelledBy::Jnana));
        let asked = {
            let mut s = self.shared.state.lock();
            // Asked before and unanswered: only Oracle's break, which says
            // nothing of whether it arrived.
            let again = s.cancel(true, by.clone()).is_none();
            // A cancel the server took may take long to be answered: only
            // past the bound is it unanswered.
            let now = std::time::Instant::now();
            again.then(|| s.broke(run) && (session.cancels_by_break() || s.broke_at(run).is_some_and(|at| now >= at + crate::limits::BREAK_ANSWER.get())))
        };
        match asked {
            // The request is on its way, or was taken before the statement
            // got there.
            Some(false) if session.engine() == crate::Engine::Oracle => return Ok(()),
            Some(false) => return self.send_again(session, run, by, repeats).await,
            Some(true) => {}
            None => {
                let asked_at = std::time::Instant::now();
                let on = session.clone();
                // Not cut off where it takes long: the lane ends its own wait.
                let mut request = crate::runtime().spawn(async move { on.cancel_running(run).await });
                let mut answered = tokio::select! {
                    r = &mut request => Some(r),
                    () = delivery_window(session) => None,
                };
                // The control session itself had died, unnoticed until now:
                // that says nothing of the server. It is opened anew and
                // asked once more.
                if matches!(answered, Some(Ok(Err(CancelError::Failed(_)))))
                    && asked_at.elapsed() < DIED_BY
                    && session.engine() != crate::Engine::Oracle
                    && session.lane_has_session().await == Some(false)
                    && lane_open(session).await
                {
                    let on = session.clone();
                    request = crate::runtime().spawn(async move { on.cancel_running(run).await });
                    answered = tokio::time::timeout(CANCEL_DELIVERY, &mut request).await.ok();
                }
                match answered {
                    Some(Ok(Ok(()))) => {
                        if session.engine() == crate::Engine::Oracle {
                            self.shared.state.lock().break_sent(run, std::time::Instant::now());
                        }
                        return Ok(());
                    }
                    // The server answered the request: the statement is waited for.
                    Some(Ok(Err(e @ (CancelError::NotRunning | CancelError::NotTaken(_))))) => {
                        self.shared.state.lock().cancel_not_delivered(run);
                        return Err(e);
                    }
                    _ => self.shared.state.lock().cancel_not_delivered(run),
                }
            }
        }
        Err(self.unreached(session, run, person))
    }

    /// What a Stop that didn't arrive is answered with while a change is
    /// open: the person is told the cost of stopping again, which counts from
    /// here.
    fn unreached(&self, session: &Arc<UserSession>, run: RunId, person: bool) -> CancelError {
        if !person {
            return CancelError::PersonOnly(session.only_closing_stops());
        }
        {
            let mut s = self.shared.state.lock();
            if s.told_cannot != Some(run) || !s.told_stands(run) {
                s.told_cannot = Some(run);
                s.told_at = Some((run, std::time::Instant::now()));
            }
        }
        CancelError::Unreached { costs: session.closing_costs() }
    }
}

/// A run's handle was dropped before it delivered (or it never started), or
/// a fault of Jnana's own ended it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunDropped {
    /// What ended it, when a fault of Jnana's own did.
    said: Option<Arc<str>>,
}

impl std::fmt::Display for RunDropped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.said.as_deref().unwrap_or("The run was stopped before it finished."))
    }
}

impl std::error::Error for RunDropped {}

/// When a run passed each step on its way to its caller, for timing
/// diagnostics (the terminal's `JNANA_TIMING` log): plain `Instant` reads
/// taken by the run's own task, never anything that waits.
#[derive(Debug, Clone, Copy, Default)]
pub struct RunMarks {
    /// The run was queued (its task was spawned).
    pub queued: Option<std::time::Instant>,
    /// It held the connection's run lock and began its work.
    pub locked: Option<std::time::Instant>,
    /// Its work (gate, statement, History and Activity records) was done.
    pub worked: Option<std::time::Instant>,
    /// The connection was settled and the answer was sent to the caller.
    pub replied: Option<std::time::Instant>,
}

/// A shared view of a run's [`RunMarks`], which stays readable after the
/// [`RunDone`] future was awaited (and consumed).
#[derive(Debug, Clone, Default)]
pub struct RunClock(Arc<Mutex<RunMarks>>);

impl RunClock {
    /// The marks taken so far.
    pub fn marks(&self) -> RunMarks {
        *self.0.lock()
    }

    pub(crate) fn mark(&self, set: impl FnOnce(&mut RunMarks)) {
        set(&mut self.0.lock());
    }
}

/// A run's result: a plain future, awaitable from any executor.
pub struct RunDone<T>(oneshot::Receiver<T>, RunClock, Arc<std::sync::OnceLock<Arc<str>>>);

impl<T> RunDone<T> {
    pub(crate) fn new(rx: oneshot::Receiver<T>, clock: RunClock) -> Self {
        Self(rx, clock, Arc::default())
    }

    /// Where the run's task leaves the words of a fault that ended it.
    pub(crate) fn fault(&self) -> Arc<std::sync::OnceLock<Arc<str>>> {
        self.2.clone()
    }

    /// A result known at once (tests, or a run refused before it started).
    pub fn ready(value: T) -> Self {
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(value);
        Self(rx, RunClock::default(), Arc::default())
    }

    /// The run's timing marks, readable after this future was awaited.
    pub fn clock(&self) -> RunClock {
        self.1.clone()
    }
}

impl<T> Future for RunDone<T> {
    type Output = Result<T, RunDropped>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let said = self.2.clone();
        Pin::new(&mut self.0).poll(cx).map(|r| r.map_err(|_| RunDropped { said: said.get().cloned() }))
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

    /// A stop between Allow and sending: the run holds no statement on the
    /// server yet, and none may follow. A guard's closing ROLLBACK still
    /// goes.
    #[test]
    fn a_stop_before_the_statement_is_sent_keeps_it_back() {
        let mut s = RunState::default();
        s.start();
        s.halt();
        assert!(!s.statement_started(run(1), false), "handed over, not yet sent: never sent");
        assert!(s.statement_started(run(2), true));
        let mut t = RunState::default();
        t.start();
        assert!(t.statement_started(run(3), false));
        t.halt();
        assert_eq!(t.cancel(true, Some(CancelledBy::User)), Some(run(3)), "sent already: cancelled on the server");
        t.statement_ended();
        assert!(!t.statement_started(run(4), false), "and nothing after it");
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
        assert_eq!(s.cancel(true, Some(CancelledBy::User)), None);
        assert_eq!(s.stopped_by(run(1)), None, "a statement that ended was stopped by no one");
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
        assert_eq!(s.cancel(true, Some(CancelledBy::User)), Some(run(6)));
        s.cancel_not_delivered(run(6));
        assert_eq!(s.stopped_by(run(6)), None, "an undelivered cancel stopped nothing");
        let bot = CancelledBy::Agent("LedgerBot".into());
        assert_eq!(s.cancel(true, Some(bot.clone())), Some(run(6)), "tried again");
        assert_eq!(s.stopped_by(run(6)), Some(bot), "the one whose request went");
    }

    #[test]
    fn a_drop_names_who_closed_it() {
        let (handle, probe) = RunHandle::for_test(SessionId::FIRST);
        handle.closed_by(CancelledBy::User);
        assert_eq!((probe.cancels(), probe.cancelled_by()), (0, None), "saying so sends nothing");
        drop(handle);
        assert_eq!((probe.cancels(), probe.cancelled_by()), (1, Some(CancelledBy::User)));
        let mut s = RunState::default();
        s.start();
        assert!(s.statement_started(run(1), false));
        s.close_by(CancelledBy::User);
        assert_eq!(s.drop_handle(true), Some(run(1)));
        assert_eq!(s.stopped_by(run(1)), Some(CancelledBy::User));
    }

    #[test]
    fn cancel_twice_is_one_request() {
        let mut s = RunState::default();
        s.start();
        assert!(s.statement_started(run(3), false));
        assert_eq!(s.cancel(true, Some(CancelledBy::User)), Some(run(3)));
        assert_eq!(s.cancel(true, Some(CancelledBy::Agent("LedgerBot".into()))), None);
        assert_eq!(s.stopped_by(run(3)), Some(CancelledBy::User), "the first request is the one sent");
    }

    #[test]
    fn who_stopped_a_statement_is_kept_for_it_alone() {
        let mut s = RunState::default();
        s.start();
        assert!(s.statement_started(run(7), false));
        let bot = CancelledBy::Agent("LedgerBot".into());
        assert_eq!(s.cancel(true, Some(bot.clone())), Some(run(7)));
        assert_eq!(s.stopped_by(run(7)), Some(bot));
        s.statement_ended();
        assert!(s.statement_started(run(8), false));
        assert_eq!(s.stopped_by(run(8)), None, "the next statement was not stopped");
        // A dropped handle (a closed tab) names no one.
        assert_eq!(s.drop_handle(true), Some(run(8)));
        assert_eq!(s.stopped_by(run(8)), None);
        // A cancel that names no one ([`RunCancel::cancel`]) says only "stopped".
        let mut t = RunState::default();
        t.start();
        assert!(t.statement_started(run(9), false));
        assert_eq!(t.cancel(true, None), Some(run(9)));
        assert_eq!(t.stopped_by(run(9)), None);
    }
}
