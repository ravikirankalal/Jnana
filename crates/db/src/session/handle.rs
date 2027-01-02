//! The live session: [`Session`] holds the [`super::SessionCore`] behind one
//! lock, fans its events out to subscribers, keeps the confirmation tokens,
//! reads time from a [`Clock`], and runs the upkeep task (link watch, tick,
//! keep-alive, automatic rollback).
//!
//! Not here: the state machine itself ([`super::SessionCore`]), the ids,
//! state and events it speaks in ([`super::model`]), the transaction rules
//! ([`super::policy`]), the user session the upkeep drives (`user.rs`).

use super::*;

// ---------------------------------------------------------------------------
// Clock
// ---------------------------------------------------------------------------

/// Where the session reads the time, so tests can drive it.
pub trait Clock: Send + Sync {
    fn now(&self) -> Instant;
    /// Time since a fixed point on a clock that goes on while the computer
    /// sleeps (`now` stops then, on macOS and Linux).
    fn with_sleep(&self) -> Duration {
        since_boot()
    }
}

/// The clock that counts sleep and that setting the wall clock (by hand,
/// NTP) doesn't move: a jump of the wall clock is not idle time.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn since_boot() -> Duration {
    #[cfg(target_os = "macos")]
    const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC_RAW;
    #[cfg(target_os = "linux")]
    const CLOCK: libc::clockid_t = libc::CLOCK_BOOTTIME;
    // SAFETY: an all-zero timespec is valid, and clock_gettime writes only it.
    let (read, at) = unsafe {
        let mut at: libc::timespec = std::mem::zeroed();
        (libc::clock_gettime(CLOCK, &mut at), at)
    };
    if read != 0 {
        return Duration::ZERO;
    }
    Duration::new(at.tv_sec as u64, at.tv_nsec as u32)
}

/// Elsewhere `Instant` counts sleep itself (Windows), so nothing is added.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn since_boot() -> Duration {
    Duration::ZERO
}

/// The real clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// A clock that moves only when told to.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug)]
pub struct ManualClock(Mutex<(Instant, Duration)>);

#[cfg(any(test, feature = "test-support"))]
impl ManualClock {
    pub fn new() -> Self {
        Self(Mutex::new((Instant::now(), Duration::ZERO)))
    }

    pub fn advance(&self, by: Duration) {
        let mut at = self.0.lock();
        at.0 += by;
        at.1 += by;
    }

    /// The computer asleep for `by`: only the clock that counts sleep goes on.
    pub fn sleep(&self, by: Duration) {
        self.0.lock().1 += by;
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Default for ManualClock {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Clock for ManualClock {
    fn now(&self) -> Instant {
        self.0.lock().0
    }

    fn with_sleep(&self) -> Duration {
        self.0.lock().1
    }
}

// ---------------------------------------------------------------------------
// Session: the core behind one lock, with subscribers
// ---------------------------------------------------------------------------

/// A subscription to a session's events: unbounded, so a subscriber that
/// falls behind loses nothing. The first item is `State`. It ends when the
/// connection is closed or dropped. Usable from any executor.
pub struct SessionEvents(mpsc::UnboundedReceiver<SessionEvent>);

impl SessionEvents {
    /// The next event; `None` once the session is closed or gone.
    pub async fn recv(&mut self) -> Option<SessionEvent> {
        self.0.recv().await
    }

    /// The next event if one is waiting.
    pub fn try_recv(&mut self) -> Option<SessionEvent> {
        self.0.try_recv().ok()
    }
}

impl futures::Stream for SessionEvents {
    type Item = SessionEvent;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<SessionEvent>> {
        self.0.poll_recv(cx)
    }
}

impl fmt::Debug for SessionEvents {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionEvents")
    }
}

/// What [`Session::apply`] left for the caller.
#[derive(Debug, Default)]
pub(crate) struct Applied {
    pub actions: Vec<Action>,
    pub gone: bool,
    /// The named transaction was lost with this session.
    pub lost: Option<Epoch>,
    /// [`Input::Replace`] was refused.
    pub kept: bool,
}

// ---------------------------------------------------------------------------
// Confirmation tokens
// ---------------------------------------------------------------------------

/// How long a confirmation stays valid.
pub const CONFIRM_TTL: Duration = Duration::from_secs(120);
/// Tokens kept per connection; the oldest is dropped first.
const MAX_TOKENS: usize = 8;

#[derive(Debug, Clone)]
struct Issued {
    script_hash: u64,
    source: Source,
    reasons: Vec<Reason>,
    state: GateState,
    expires: Instant,
}

/// The confirmations a session has issued (kept apart from the core: they
/// are not session state anyone subscribes to). A token is valid for the
/// same exact script, source, session (epoch) and transaction, before it
/// expires, and covers exactly the reasons it was issued for.
#[derive(Debug, Default)]
pub struct TokenBook {
    issued: Vec<(u64, Issued)>,
}

impl TokenBook {
    /// Records a confirmation of `reasons` under `id` (random) and returns
    /// its token.
    pub fn issue(
        &mut self,
        id: u64,
        script_hash: u64,
        source: Source,
        reasons: Vec<Reason>,
        state: GateState,
        now: Instant,
    ) -> ConfirmToken {
        if self.issued.len() >= MAX_TOKENS {
            self.issued.remove(0);
        }
        self.issued.push((id, Issued { script_hash, source, reasons, state, expires: now + CONFIRM_TTL }));
        ConfirmToken(id)
    }

    /// Consumes `token`, valid or not. The reasons it covers when it is
    /// valid for this run; `None` otherwise.
    pub fn take(
        &mut self,
        token: ConfirmToken,
        script_hash: u64,
        source: Source,
        state: GateState,
        now: Instant,
    ) -> Option<Vec<Reason>> {
        let at = self.issued.iter().position(|(id, _)| *id == token.0)?;
        let (_, issued) = self.issued.remove(at);
        (issued.script_hash == script_hash && issued.source == source && issued.state == state && now < issued.expires)
            .then_some(issued.reasons)
    }
}

/// A 64-bit SipHash of the exact script text.
pub(crate) fn script_hash(statements: &[String]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    statements.hash(&mut h);
    h.finish()
}

/// A token id nobody can guess.
fn random_id() -> u64 {
    let b = *uuid::Uuid::new_v4().as_bytes();
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

struct Inner {
    core: SessionCore,
    tokens: TokenBook,
    subscribers: Vec<mpsc::UnboundedSender<SessionEvent>>,
    upkeep: Option<tokio::task::JoinHandle<()>>,
}

/// Where a session's events also go (its connection's merged stream),
/// called under the session's lock (lock order: session, then fanout).
pub(crate) type Publish = Arc<dyn Fn(&SessionEvent) + Send + Sync>;

pub(crate) struct Session {
    inner: Mutex<Inner>,
    clock: Arc<dyn Clock>,
    policy: TxnPolicy,
    ids: Arc<IdSource>,
    publish: Option<Publish>,
}

impl Session {
    #[cfg(test)]
    pub(crate) fn new(policy: TxnPolicy, clock: Arc<dyn Clock>, latency: Option<Duration>) -> Self {
        Self::with(policy, clock, latency, Arc::default(), None)
    }

    /// A session of a connection: ids from the connection's `ids`, events
    /// also to `publish`.
    pub(crate) fn with(
        policy: TxnPolicy,
        clock: Arc<dyn Clock>,
        latency: Option<Duration>,
        ids: Arc<IdSource>,
        publish: Option<Publish>,
    ) -> Self {
        let core = SessionCore::with_ids(clock.now(), latency, ids.clone());
        Self {
            inner: Mutex::new(Inner { core, tokens: TokenBook::default(), subscribers: Vec::new(), upkeep: None }),
            clock,
            policy,
            ids,
            publish,
        }
    }

    /// Runs `f` with the current snapshot under the session's lock (a
    /// subscriber of the connection reads every session's state this way).
    pub(crate) fn with_snapshot<R>(&self, f: impl FnOnce(&SessionSnapshot) -> R) -> R {
        let inner = self.inner.lock();
        f(&inner.core.snapshot())
    }

    /// Whether `run` is the statement running on the session now, read
    /// under its lock (a cancel goes only to the run that asked).
    pub(crate) fn is_running(&self, run: RunId) -> bool {
        self.inner.lock().core.in_flight.iter().any(|(r, _, _)| *r == run)
    }

    /// Whether a statement committing the open transaction is in flight.
    pub(crate) fn is_committing(&self) -> bool {
        self.inner.lock().core.committing().is_some()
    }

    pub(crate) fn now(&self) -> Instant {
        self.clock.now()
    }

    /// Feeds `input` to the core and publishes its events, in order, under
    /// the one lock. Never call it from inside itself (the tracer hook runs
    /// outside it).
    pub(crate) fn apply(&self, input: Input) -> Applied {
        self.apply_with(input, || ())
    }

    /// [`Session::apply`], running `before` first under the same lock: a
    /// reconnect swaps the backend in `before`, so no statement or ping can
    /// pair the new backend with the old epoch, or the reverse.
    pub(crate) fn apply_with(&self, input: Input, before: impl FnOnce()) -> Applied {
        let mut inner = self.inner.lock();
        before();
        self.apply_locked(&mut inner, input)
    }

    fn apply_locked(&self, inner: &mut Inner, input: Input) -> Applied {
        let now = self.clock.now();
        let was_closed = inner.core.link() == Link::Closed;
        // Time slept counts first: the input (a Keep open, a statement's
        // end) sees the deadline as it now is.
        let mut outputs: Vec<Output> = inner.core.keep_time(now, self.clock.with_sleep()).into_iter().collect();
        outputs.extend(inner.core.apply(input, now, &self.policy));
        let mut applied = Applied::default();
        for output in outputs {
            match output {
                Output::Event(e) => {
                    if !was_closed && let Some(publish) = &self.publish {
                        publish(&e);
                    }
                    inner.subscribers.retain(|s| s.send(e.clone()).is_ok())
                }
                Output::Action(a) => applied.actions.push(a),
                Output::TxnGone => applied.gone = true,
                Output::TxnLost { epoch } => applied.lost = Some(epoch),
                Output::Kept => applied.kept = true,
            }
        }
        if inner.core.link() == Link::Closed {
            // Closed: every stream ends after what it already holds.
            inner.subscribers.clear();
        }
        applied
    }

    pub(crate) fn snapshot(&self) -> SessionSnapshot {
        self.inner.lock().core.snapshot()
    }

    /// See [`SessionCore::state_pin`].
    pub(crate) fn state_pin(&self) -> Option<String> {
        self.inner.lock().core.state_pin().map(str::to_string)
    }

    /// See [`SessionCore::pin_state`].
    pub(crate) fn pin_state(&self, reason: String) {
        self.inner.lock().core.pin_state(reason);
    }

    /// See [`SessionCore::forget_settings`].
    pub(crate) fn forget_settings(&self, sent: &[String], unpin: bool) {
        self.inner.lock().core.forget_settings(sent, unpin);
    }

    pub(crate) fn usable(&self) -> bool {
        self.inner.lock().core.usable()
    }

    pub(crate) fn committed(&self, txn: TxnId) -> bool {
        self.inner.lock().core.committed(txn)
    }

    /// [`SessionCore::takes_persons_savepoint`].
    pub(crate) fn takes_persons_savepoint(&self, stmt: &str) -> bool {
        self.inner.lock().core.takes_persons_savepoint(stmt)
    }

    /// [`SessionCore::rolls_back_yours`].
    pub(crate) fn rolls_back_yours(&self, stmt: &str) -> bool {
        self.inner.lock().core.rolls_back_yours(stmt)
    }

    pub(crate) fn gate_state(&self) -> GateState {
        self.inner.lock().core.gate_state()
    }

    /// Records a confirmation and returns its token (see [`TokenBook`]).
    pub(crate) fn issue_token(&self, hash: u64, source: Source, reasons: Vec<Reason>, state: GateState) -> ConfirmToken {
        let now = self.clock.now();
        self.inner.lock().tokens.issue(random_id(), hash, source, reasons, state, now)
    }

    /// Consumes `token`; the reasons it covers when valid (see [`TokenBook::take`]).
    pub(crate) fn take_token(&self, token: ConfirmToken, hash: u64, source: Source, state: GateState) -> Option<Vec<Reason>> {
        let now = self.clock.now();
        self.inner.lock().tokens.take(token, hash, source, state, now)
    }

    pub(crate) fn subscribe(&self) -> SessionEvents {
        let mut inner = self.inner.lock();
        let (tx, rx) = mpsc::unbounded_channel();
        let _ = tx.send(SessionEvent::State(inner.core.snapshot()));
        if inner.core.link() != Link::Closed {
            inner.subscribers.push(tx);
        }
        SessionEvents(rx)
    }

    /// A statement starts on the session: a fresh [`RunId`], reported, and
    /// `target()` (the backend it runs on), read under the same lock so the
    /// run is bound to that backend's epoch.
    /// Starts a run on the current session and picks its backend under one
    /// lock. `None` (nothing started) when `expect` names an epoch the
    /// session has moved past: the run was approved for an earlier session.
    /// `commits`: the statement, when it commits the open transaction
    /// ([`Input::StatementStarted`]).
    pub(crate) fn start_run<R>(
        &self,
        expect: Option<Epoch>,
        commits: Option<String>,
        target: impl FnOnce() -> R,
    ) -> Option<(RunId, Epoch, R)> {
        let mut inner = self.inner.lock();
        // Nothing new starts on a session about to be replaced.
        if inner.core.sealed() || expect.is_some_and(|e| e != inner.core.epoch()) {
            return None;
        }
        let run = self.ids.next_run();
        self.apply_locked(&mut inner, Input::StatementStarted { run, commits });
        Some((run, inner.core.epoch(), target()))
    }

    /// The current epoch with `target()` (the backend), read under one lock,
    /// for a ping to report with [`Input::Ping`].
    pub(crate) fn current<R>(&self, target: impl FnOnce() -> R) -> (Epoch, R) {
        let inner = self.inner.lock();
        (inner.core.epoch(), target())
    }

    pub(crate) fn set_upkeep(&self, task: tokio::task::JoinHandle<()>) {
        if let Some(old) = self.inner.lock().upkeep.replace(task) {
            old.abort();
        }
    }

    pub(crate) fn stop_upkeep(&self) {
        if let Some(task) = self.inner.lock().upkeep.take() {
            task.abort();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(task) = self.inner.get_mut().upkeep.take() {
            task.abort();
        }
    }
}

/// Reports a run as failed when dropped armed: the statement's future was
/// dropped before it finished, and `running` must not stay set.
pub(crate) struct RunGuard<'a> {
    session: &'a Session,
    run: Option<RunId>,
}

impl<'a> RunGuard<'a> {
    pub(crate) fn new(session: &'a Session, run: RunId) -> Self {
        Self { session, run: Some(run) }
    }

    /// The run is reported by its owner.
    pub(crate) fn disarm(&mut self) {
        self.run = None;
    }
}

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        if let Some(run) = self.run.take() {
            self.session.apply(Input::StatementFinished {
                run,
                statement: String::new(),
                class: StatementClass::Read,
                step: TxnStep::None,
                origin: Origin::Internal,
                purpose: Purpose::Statement,
                ok: false,
                rows_changed: 0,
                server_rolled_back: false,
                server: None,
            });
        }
    }
}

/// Starts the upkeep of one user session: once a second it reports a dead
/// SSH tunnel, then ticks the core and runs what it asks for. This is the
/// only place the automatic ROLLBACK is sent (it takes the session's run
/// lock, so it never slips between a run's statements).
pub(crate) fn start_upkeep(user: &Arc<crate::UserSession>) {
    let weak: Weak<crate::UserSession> = Arc::downgrade(user);
    let task = crate::runtime().spawn(async move {
        // The loss checks run on their own clock, beside the tick's
        // ROLLBACK and ping: neither a run holding the run lock nor a tick
        // action waiting on the server ever holds them up (QA Run 12: an
        // idle terminal's killed session went unnoticed for minutes).
        tokio::join!(watch_link(weak.clone()), tick_upkeep(weak));
    });
    user.actor.set_upkeep(task);
}

/// Once a second, for a Connected session: a tunnel whose SSH session
/// closed, or a server that closed the session's connection (the session
/// killed, the server restarted), marks it lost. Nothing is sent: the
/// server's close is read from the socket's TCP state, and only while no
/// statement is on it (`SessionDriver::peer_closed`). Marked lost only; the
/// next use reconnects (Automatic). Worst case about a second.
async fn watch_link(weak: Weak<crate::UserSession>) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let Some(user) = weak.upgrade() else { break };
        let link = user.actor.snapshot().link;
        if link == Link::Closed {
            break;
        }
        // Two states, two mechanisms (keep both; don't drop this guard to
        // "speed up" detection):
        // - idle (no statement on the session): this check, about a second;
        // - a statement in flight: that statement's own `send()`, which sees
        //   the failure and reports the loss with what it was doing
        //   (`InFlight`: a COMMIT's outcome unknown, a write rolled back).
        //   Marking the session lost from here instead, without knowing the
        //   statement, could report a COMMIT that landed (or may have) as
        //   rolled back.
        if link != Link::Connected || user.actor.snapshot().running.is_some() {
            continue;
        }
        let tunnel_gone = user.tunnel_closed();
        if tunnel_gone || user.backend().peer_closed() == Some(true) {
            let epoch = user.actor.snapshot().epoch;
            // Applied only if the session is still idle (checked under the
            // session's lock: a statement may have started meanwhile).
            // A closed socket doesn't say who closed it (a silent link's
            // keep-alive closes it too); the tunnel's end does.
            if tunnel_gone {
                user.actor.apply(Input::Ending { end: SessionEnd::TunnelClosed, epoch });
            }
            user.actor.apply(Input::IdleLinkLost { epoch });
            if user.actor.snapshot().link != Link::Connected {
                log::info!(
                    "session {:?}: {}; marked lost",
                    user.id,
                    if tunnel_gone { "its SSH tunnel closed" } else { "the server closed its connection" }
                );
            }
        }
    }
}

/// Once a second: ticks the core and runs what it asks for (the idle
/// transaction's ROLLBACK, the keep-alive ping).
async fn tick_upkeep(weak: Weak<crate::UserSession>) {
    {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(user) = weak.upgrade() else { break };
            let link = user.actor.snapshot().link;
            if link == Link::Closed {
                break;
            }
            // Decided under the run lock: a run waiting for it can't use the
            // transaction between the idle check and its rollback. A busy
            // session is in use, so it needs neither this tick's rollback nor
            // its ping.
            // Behind an unanswered ping nothing is sent: no second ping, and
            // an idle rollback goes out once the server answers.
            if user.read_unanswered() {
                continue;
            }
            let Ok(_lock) = user.run_lock.try_lock() else { continue };
            for action in user.actor.apply(Input::Tick).actions {
                match action {
                    Action::Rollback { txn, cause } => {
                        // Holds the run lock: Stop ends its wait too.
                        let _ = user.stoppable(user.send_end(txn, TxnEnd::Rollback(cause), Origin::Internal)).await;
                    }
                    Action::Ping => {
                        user.keep_alive_ping().await;
                    }
                    // Only commands ask for a commit; a lost session
                    // reconnects on its next use, never from here.
                    Action::Commit { .. } | Action::Reconnect => {}
                }
            }
        }
    }
}
