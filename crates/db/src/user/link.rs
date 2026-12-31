//! The session's link to the server: cancelling its running statement,
//! pinging it, and replacing it with a fresh server session (reconnect,
//! Jnana's own recovery).
//!
//! Not here: the link state machine ([`crate::session`]), the upkeep task
//! that calls `ping` ([`crate::session`]), the shared transport and its
//! tunnel (`connection.rs`).

use super::*;

/// How often a cancel goes again while its statement still runs, and how
/// many times ([`UserSession::send_again_while_running`]).
const CANCEL_AGAIN_EVERY: Duration = Duration::from_secs(1);
const CANCEL_AGAIN_TIMES: u32 = 5;
/// Said beside a statement that outlived every one of them.
const STILL_RUNNING: &str = "The cancel was sent, and the statement is still running.";

/// How long after a reconnect another is given to ask for its turn, before the
/// control session is opened for them all ([`UserSession::open_lane_again`]).
const LANE_ROUND: Duration = Duration::from_millis(250);

/// How long the upkeep waits for a ping while it holds the run lock.
const PING_HAND_OVER: Duration = Duration::from_secs(1);

/// A replacement the session core allowed and that has no new session yet:
/// dropped like this (a fault of Jnana's, the future cut off), the session is
/// as it was, free to start statements and to be reconnected.
struct Replacing<'a> {
    actor: &'a session::Session,
    over: bool,
}

impl Drop for Replacing<'_> {
    fn drop(&mut self) {
        if !self.over {
            let message = "The reconnect didn’t finish.".to_string();
            self.actor.apply(session::Input::ReconnectFailed { message, by: crate::connect::Speaker::Jnana, announce: true });
        }
    }
}

/// A task aborted when whoever waits for it is.
struct AbortOnDrop(tokio::task::JoinHandle<bool>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Why a session may be replaced. Whatever the reason, the session core
/// decides ([`session::Input::Replace`]): nothing with a change open goes
/// unless it is already gone or the person said so.
#[derive(Clone, Copy)]
enum Why {
    /// Only with nothing open: a reconnect, Jnana's recovery, a schema
    /// change's fresh session.
    Free,
    /// Only if it is gone: an agent's reconnect.
    IfLost,
    /// The person's Reconnect of a silent session, asked about first.
    Asked(SilentSession),
}

/// A session the server has stopped answering, as the person was shown it
/// before their Reconnect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SilentSession {
    pub session: SessionId,
    pub epoch: session::Epoch,
    /// The transaction open on it then.
    pub txn: Option<session::TxnId>,
    /// A change was open, or couldn't be ruled out (a statement was on it):
    /// the person is asked before it is given up.
    pub open: bool,
}

impl UserSession {
    /// This session as [`SilentSession`], while the server isn't answering or
    /// the SSH tunnel it goes by says nothing.
    pub(crate) fn silent(&self) -> Option<SilentSession> {
        (self.server_silent().is_some() || self.through_silent_tunnel()).then(|| self.as_seen())
    }

    pub(crate) fn through_silent_tunnel(&self) -> bool {
        self.way().is_some_and(|w| w.is_silent())
    }

    /// What a person asked about this session now would be shown.
    pub(crate) fn as_seen(&self) -> SilentSession {
        let snap = self.snapshot();
        let txn = snap.txn.as_ref().map(|t| t.id);
        SilentSession { session: self.id, epoch: snap.epoch, txn, open: txn.is_some() || snap.running.is_some() }
    }

    /// The person's Reconnect of a silent session, looked at again right
    /// before it is given up: one with a change they weren't asked about is
    /// left alone, still waiting.
    pub(crate) async fn give_up_silent(&self, seen: SilentSession) -> Result<(), ConnectError> {
        self.replace_as(|_, _| {}, Why::Asked(seen)).await
    }

    /// An agent's Reconnect: the session is replaced only if it is gone. One
    /// that answers (again) is left as it is, `Ok`.
    pub async fn reconnect_if_lost(&self) -> Result<(), ConnectError> {
        self.replace_as(|_, _| {}, Why::IfLost).await
    }

    async fn replace_as(&self, progress: impl Fn(Stage, StageState) + Send + Sync, why: Why) -> Result<(), ConnectError> {
        let work = crate::opening(crate::Opening::Again, self.replace_session_now(progress, false, why));
        crate::contained("reconnecting", Box::pin(work))
            .await
            .unwrap_or_else(|said| Err(crate::connection::internal(self.profile().user.clone(), said)))
    }

    // -----------------------------------------------------------------------
    // Cancel
    // -----------------------------------------------------------------------

    /// Whether a dropped run sends a cancel (a failed lane is retried).
    pub(crate) fn cancel_available(&self) -> bool {
        self.cancel_unavailable().is_none()
    }

    /// Why this session cannot cancel, unless a retry might (a failed lane).
    pub(crate) fn cancel_unavailable(&self) -> Option<CancelUnavailable> {
        match self.shared.control.path() {
            CancelPath::Unavailable(CancelUnavailable::LaneFailed { .. }) => None,
            CancelPath::Unavailable(u) => Some(u),
            _ => {
                if let Target::OracleSidSerial(s, _) = &*self.address.read()
                    && s.is_empty()
                    && self.shared.control.path() == CancelPath::ControlSession
                {
                    return Some(CancelUnavailable::SessionIdUnknown { user: self.server_info().current_user });
                }
                None
            }
        }
    }

    /// Cancels `run` when it is the statement running on this session now
    /// (checked under the session's lock, so a cancel never reaches another
    /// run). Through the control lane, or Oracle's break.
    pub(crate) async fn cancel_running(&self, run: session::RunId) -> Result<(), CancelError> {
        // Between two fetches nothing is on the server: the loop stops.
        if self.stop_fetching(run) {
            return Ok(());
        }
        if let Some(u) = self.cancel_unavailable() {
            return Err(CancelError::Unavailable(u));
        }
        // Never once the statement's answer is in: what runs on the server
        // then is not what was to be stopped.
        let answered = || *self.answered_run.lock() == Some(run);
        if !self.actor.is_running(run) || answered() {
            return Err(CancelError::NotRunning);
        }
        if self.shared.control.path() == CancelPath::Break {
            // Held while it goes: the statement's answer waits for it before
            // Jnana sends anything else.
            let _on_its_way = self.cancels.read().await;
            if answered() {
                return Err(CancelError::NotRunning);
            }
            let started = Instant::now();
            let r = control::interrupt(&self.backend()).map_err(|e| e.to_string());
            self.tracer.record(Origin::Internal, "-- cancel (break)", started, r.clone().map(|_| "cancel requested".into()));
            return r.map_err(CancelError::Failed);
        }
        let target = self.address.read().clone();
        // Looked at again right before it goes: a lane reopened on the way
        // takes long enough for the next statement to be on the session.
        // Nor is it sent, or tried again, once the call it was for is over.
        let backend = self.backend();
        let between_calls = || matches!(&*backend, crate::SessionBackend::Oracle(o) if !o.is_running());
        let still = || self.actor.is_running(run) && !answered() && !between_calls();
        // A watched DDL: the last look is up to a second old, and the lock
        // may have been granted since.
        if self.lock_at_cancel.lock().is_some()
            && let Some(id) = self.server_session_id()
        {
            // Not answered: the watch's last look stands.
            let waiting = self.shared.control.waits_for_metadata(id).await;
            if let Some(seen) = self.lock_at_cancel.lock().as_mut() {
                *seen = waiting;
            }
        }
        match self.shared.cancel_with(&target, &self.tracer, &still, &self.cancels).await {
            // It ended on the way there: the fetch loop has been told.
            Err(CancelError::NotRunning | CancelError::NotTaken(_)) if self.actor.is_running(run) && between_calls() => Ok(()),
            result => {
                if result.is_ok() {
                    self.note_cancel_taken(run);
                }
                if result.is_ok() && self.engine() != Engine::Oracle {
                    self.send_again_while_running(run);
                }
                result
            }
        }
    }

    /// PostgreSQL, MySQL: a cancel that reaches the server before the
    /// statement does is lost, and the server says nothing of it. While the
    /// same statement still runs it goes again every second
    /// ([`Self::cancel_again`]), one loop to a run.
    fn send_again_while_running(&self, run: session::RunId) {
        if self.resending.lock().replace(run) == Some(run) {
            return;
        }
        let Some(me) = self.shared.session(self.id) else { return };
        crate::runtime().spawn(async move {
            for _ in 0..CANCEL_AGAIN_TIMES {
                tokio::time::sleep(CANCEL_AGAIN_EVERY).await;
                // One that doesn't get through leaves the next to try.
                if matches!(me.cancel_again(run).await, Err(CancelError::NotRunning)) {
                    return;
                }
            }
            tokio::time::sleep(CANCEL_AGAIN_EVERY).await;
            if me.actor.is_running(run) && *me.answered_run.lock() != Some(run) {
                *me.past_limit.lock() = Some((run, STILL_RUNNING.into(), false));
            }
        });
    }

    /// One of Jnana's own tries, under the same guard as the first cancel. On
    /// PostgreSQL only where the server shows this session's statement under
    /// the pid read at connect (behind a pooler in transaction mode that pid
    /// may serve somebody else by now), else the try is skipped. MySQL's KILL
    /// goes by the server's own ids, and its process list shows the innermost
    /// statement, often not the one sent: no look.
    async fn cancel_again(&self, run: session::RunId) -> Result<(), CancelError> {
        let still = || self.actor.is_running(run) && *self.answered_run.lock() != Some(run);
        if !still() {
            return Err(CancelError::NotRunning);
        }
        if self.engine() == Engine::Postgres {
            let (sent, _, at) = self.last_sent.lock().clone();
            let shown = match self.server_session_id() {
                Some(pid) => self.shared.control.running_statement(pid).await,
                None => None,
            };
            if !shown.is_some_and(|(ran, text)| crate::shows_statement(&text, ran, &sent, at.elapsed())) {
                return Ok(());
            }
        }
        let target = self.address.read().clone();
        let result = self.shared.cancel_with(&target, &self.tracer, &still, &self.cancels).await;
        if result.is_ok() {
            self.note_cancel_taken(run);
        }
        result
    }

    fn note_cancel_taken(&self, run: session::RunId) {
        let now = Instant::now();
        let mut taken = self.cancel_taken.lock();
        let first = taken.filter(|(of, ..)| *of == run).map_or(now, |(_, first, _)| first);
        *taken = Some((run, first, now));
    }

    /// Whether the server took a cancel of `run` [`limits::BREAK_ANSWER`] ago
    /// or longer and the statement still hasn't answered: its own line may be
    /// dead where the control session's isn't.
    pub(crate) fn cancel_unanswered(&self, run: session::RunId) -> bool {
        self.cancel_taken.lock().is_some_and(|(of, first, _)| of == run && first.elapsed() >= limits::BREAK_ANSWER.get())
    }

    /// The control session open before a cancel's time starts to count. Opened
    /// by a task of its own: a caller that stops waiting doesn't stop it, so
    /// a slow line's opening is finished for the next one.
    pub(crate) async fn open_lane(&self) -> bool {
        let (shared, tracer) = (self.shared.clone(), self.tracer.clone());
        crate::runtime().spawn(async move { shared.open_lane(&tracer).await }).await.unwrap_or(false)
    }

    /// Whether the control session is there (see [`control::ControlLane`]);
    /// `None`: busy with a request.
    pub(crate) async fn lane_has_session(&self) -> Option<bool> {
        self.shared.control.has_session().await
    }

    /// Whether the server took a cancel of `run` within `lately` before `at`,
    /// or since: it is there, however many more wait their turn.
    pub(crate) fn cancel_taken_lately(&self, run: session::RunId, at: Instant, lately: Duration) -> bool {
        self.cancel_taken.lock().is_some_and(|(of, _, last)| of == run && last + lately >= at)
    }

    /// Has `run`'s fetch loop, where it has one (Oracle: PostgreSQL's and
    /// MySQL's rows stream, and the server's cancel ends the stream), send no
    /// further fetch. `true`: no call of it is under way, so there is nothing
    /// to tell the server.
    pub(crate) fn stop_fetching(&self, run: session::RunId) -> bool {
        self.actor.is_running(run) && matches!(&*self.backend(), crate::SessionBackend::Oracle(o) if o.stop_fetching())
    }

    /// Nothing of the session's is on an Oracle server now: its fetch loop,
    /// told to stop, sends no more.
    pub(crate) fn between_calls(&self) -> bool {
        matches!(&*self.backend(), crate::SessionBackend::Oracle(o) if !o.is_running())
    }

    /// An Oracle fetch is under way: a stop asked takes effect when it
    /// returns.
    pub(crate) fn fetch_under_way(&self) -> bool {
        matches!(&*self.backend(), crate::SessionBackend::Oracle(o) if o.is_fetching())
    }

    /// Whether a cancel is Oracle's break on the session's own socket.
    pub fn cancels_by_break(&self) -> bool {
        self.shared.control.path() == CancelPath::Break
    }

    pub(super) fn canceller(&self) -> Canceller {
        // The cancel runs on the control lane, its own server session: it is
        // logged as the lane's (`session: None`), like every lane statement.
        Canceller { lane: self.shared.clone(), target: self.address.read().clone(), tracer: self.shared.tracer.clone() }
    }

    // -----------------------------------------------------------------------
    // Liveness
    // -----------------------------------------------------------------------

    /// Pings the session and reports the result (a dead one is lost).
    pub async fn check_alive(&self) -> bool {
        // A ping would wait behind the outstanding answer: not a dead link.
        if self.read_unanswered() {
            return true;
        }
        self.probe(limits::PING.get()).await.is_some_and(|p| p.0)
    }

    /// Pings the session now, reporting liveness and latency. Never reconnects.
    pub async fn ping(&self) -> Option<Duration> {
        if self.read_unanswered() {
            return None;
        }
        self.probe(limits::PING_IDLE.get()).await.and_then(|(alive, took)| alive.then_some(took))
    }

    /// The upkeep's ping, sent under the run lock: still unanswered after a
    /// moment, it is waited for on its own and the lock is given back.
    pub(crate) async fn keep_alive_ping(&self) {
        if !self.read_unanswered() {
            self.probe(PING_HAND_OVER).await;
        }
    }

    /// Pings the session and waits `wait` for the answer: whether it is
    /// alive and how long that took. `None`: no answer yet. The ping is never
    /// cut off for it, since that would cut the connection and lose an open
    /// change ([`Self::wait_for_ping`]).
    async fn probe(&self, wait: Duration) -> Option<(bool, Duration)> {
        let (epoch, backend) = self.actor.current(|| self.backend());
        // A statement is on the session: its own answer says how the link is.
        let busy = self.actor.snapshot().running.is_some();
        let started = Instant::now();
        let mut ping = self.send_ping(backend.clone());
        let answer = tokio::time::timeout(wait, &mut ping).await;
        match answer {
            Ok(alive) => {
                let (alive, took) = (alive.unwrap_or(false), started.elapsed());
                if !busy {
                    self.actor.apply(session::Input::Ping { alive, rtt: alive.then_some(took), epoch });
                }
                Some((alive, took))
            }
            Err(_) => {
                // Busy: the ping waits its turn and is heard by no one.
                // Asked again: a run may have started while it waited.
                if !busy && self.actor.snapshot().running.is_none() {
                    self.wait_for_ping(AbortOnDrop(ping), epoch, backend, limits::PING_IDLE.get().saturating_sub(wait));
                }
                None
            }
        }
    }

    /// A ping on a task of its own, given up only after
    /// [`limits::PING_HELD`].
    fn send_ping(&self, backend: Arc<SessionBackend>) -> tokio::task::JoinHandle<bool> {
        crate::runtime().spawn(async move { tokio::time::timeout(limits::PING_HELD.get(), backend.ping()).await.unwrap_or(false) })
    }

    /// Goes on waiting for a ping's answer as an outstanding statement:
    /// nothing more is sent on the session until it comes, a run waits for it
    /// (Stop ends that), and closing the connection ends it. After
    /// `idle_left` more, a session with nothing open is given up and its
    /// half-read connection closed; one with a change open is kept.
    fn wait_for_ping(&self, mut ping: AbortOnDrop, epoch: session::Epoch, backend: Arc<SessionBackend>, idle_left: Duration) {
        let Some(me) = self.shared.session(self.id) else { return };
        let followed = crate::runtime().spawn(async move {
            let first = tokio::time::timeout(idle_left, &mut ping.0).await;
            let alive = match first {
                Ok(alive) => alive,
                Err(_) => {
                    me.actor.apply(session::Input::PingSilent { epoch });
                    if me.actor.snapshot().epoch != epoch || !me.actor.usable() {
                        drop(ping);
                        let _ = tokio::time::timeout(Duration::from_secs(2), backend.close()).await;
                        return false;
                    }
                    (&mut ping.0).await
                }
            };
            me.actor.apply(session::Input::Ping { alive: alive.unwrap_or(false), rtt: None, epoch });
            true
        });
        self.keep_waiting_for(super::outstanding::PING, followed, |answered| *answered);
    }

    /// The ping after a failed statement, `held`: a transaction was open
    /// before it. `false`: the link is taken as lost. With a change open
    /// silence never says that: the ping is waited for.
    pub(super) async fn answers_after_failure(&self, backend: &Arc<SessionBackend>, wait: Duration, held: bool) -> bool {
        if self.read_unanswered() {
            return true;
        }
        let epoch = self.actor.snapshot().epoch;
        let mut ping = self.send_ping(backend.clone());
        let answer = tokio::time::timeout(wait, &mut ping).await;
        match answer {
            Ok(alive) => alive.unwrap_or(false),
            Err(_) if held => {
                self.wait_for_ping(AbortOnDrop(ping), epoch, backend.clone(), limits::PING_IDLE.get());
                true
            }
            Err(_) => {
                ping.abort();
                let backend = backend.clone();
                tokio::spawn(async move {
                    let _ = tokio::time::timeout(Duration::from_secs(2), backend.close()).await;
                });
                false
            }
        }
    }

    // -----------------------------------------------------------------------
    // Reconnect
    // -----------------------------------------------------------------------

    /// Opens a fresh server session for this one and swaps it in (a new
    /// epoch). A live session with a change open is left as it is and said
    /// so ([`ConnectErrorKind::ChangeOpen`](crate::connect::ConnectErrorKind)).
    /// Re-establishes the shared transport first when it is down (a dead
    /// tunnel), once.
    pub async fn reconnect_staged(&self, progress: impl Fn(Stage, StageState) + Send + Sync) -> Result<(), ConnectError> {
        self.replace_as(progress, Why::Free).await
    }

    /// See [`UserSession::reconnect_staged`]. `announce`: Jnana's own
    /// recovery after a loss, so a failure is published as `ReconnectFailed`.
    pub(crate) async fn replace_session(
        &self,
        progress: impl Fn(Stage, StageState) + Send + Sync,
        announce: bool,
    ) -> Result<(), ConnectError> {
        // Jnana's own rows say what each step was for (reconnect, settings
        // restored, server checked), not "read the catalog".
        crate::opening(crate::Opening::Again, self.replace_session_now(progress, announce, Why::Free)).await
    }

    async fn replace_session_now(
        &self,
        progress: impl Fn(Stage, StageState) + Send + Sync,
        announce: bool,
        why: Why,
    ) -> Result<(), ConnectError> {
        use crate::OwnKind;
        let before = self.actor.snapshot().epoch;
        // The one reconnecting may be asking a person, without a limit: a run
        // is told so, as an open is, and is not sent later.
        let waiting = crate::ssh::ask::unless_person_asked(self.shared.profile.id, self.shared.reconnecting.lock());
        let _one_at_a_time = waiting.await.map_err(|words| {
            ConnectError::new(
                Stage::SignIn { user: self.profile().user.clone() },
                crate::connect::ConnectErrorKind::WaitingForUser,
                words,
                "It waits for your answer in Jnana. Nothing ran.",
                "",
            )
        })?;
        // Another reconnect got there while this one waited: done.
        if self.actor.snapshot().epoch != before && self.actor.usable() {
            return Ok(());
        }
        // A Stop sent long ago that brought no answer (a session no server
        // process answers): the person's Reconnect gives the run up, as a
        // second Stop does, over only what they were asked about.
        let mut gave_up = false;
        if let Why::Asked(seen) = why
            && seen.session == self.id
            && seen.epoch == self.snapshot().epoch
            && seen.txn == self.snapshot().txn.map(|t| t.id)
            && let Some(run) = self.unanswered_stop()
        {
            run.give_up_unanswered_stop();
            gave_up = true;
            for _ in 0..40 {
                if self.actor.snapshot().running.is_none() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        // Decided here, after the wait for other reconnects. A session proved
        // gone is found so first.
        self.notice_cut();
        self.lost_with_tunnel();
        let asked = match why {
            // Answered since the person was asked: nothing to give up.
            Why::Asked(_) if !gave_up && !self.read_unanswered() => return Ok(()),
            Why::Asked(seen) if seen.open && seen.session == self.id => Some((seen.epoch, seen.txn)),
            _ => None,
        };
        let only_lost = matches!(why, Why::IfLost);
        if self.actor.apply(session::Input::Replace { asked, only_lost }).kept {
            return match why {
                Why::Free => Err(self.change_open()),
                Why::IfLost | Why::Asked(_) => Ok(()),
            };
        }
        // Lifted however this ends without a new session, a crash included.
        let mut replacing = Replacing { actor: &self.actor, over: false };
        // A reconnect doesn't wait behind an unanswered ping: the old
        // connection is given up now.
        if self.read_unanswered() {
            let (epoch, old) = self.actor.current(|| self.backend());
            // Lost before the wait ends: nothing starting in between goes to
            // the old connection.
            self.actor.apply(session::Input::IdleLinkLost { epoch });
            self.abort_outstanding();
            tokio::spawn(async move {
                let _ = tokio::time::timeout(Duration::from_secs(2), old.close()).await;
            });
        }
        self.actor.apply(session::Input::ReconnectStarted);
        let label = format!("-- reconnect {} {} {}", self.engine().label(), self.profile().target(), self.id);
        // One end for all of it: the lock above keeps every other session's
        // reconnect and open waiting.
        let started = Instant::now();
        let limit = self.reconnect_limit();
        let deadline = tokio::time::Instant::now() + limit;
        // The limit stands still while a person answers the SSH tunnel.
        let opened = crate::ssh::ask::within(limit, async {
            self.shared.ensure_transport(false, &progress).await?;
            let t = self.shared.transport.read().dial();
            let (backend, info) = crate::connect::open_session(&t, &self.tracer, &label, &progress).await?;
            let mut output_on = false;
            if !self.closing.load(Ordering::SeqCst) {
                // A terminal's Oracle session gets DBMS_OUTPUT before it is
                // swapped in, as when the terminal opened: no statement runs
                // on it with DBMS_OUTPUT off, so no output is lost.
                if self.id.is_terminal() && self.engine() == Engine::Oracle {
                    crate::as_own(OwnKind::RestoreSettings, crate::console::terminal_setup_on(self, &backend)).await;
                }
                // A query tab's Oracle session gets it back too (unless the
                // user turned it off), before any statement runs on it.
                output_on = crate::as_own(OwnKind::RestoreSettings, self.enable_tab_output_on(&backend)).await;
            }
            Ok::<_, ConnectError>((backend, info, (t.reach, t.way), output_on))
        })
        .await
        .unwrap_or_else(|_| {
            let e = self.reconnect_silent();
            self.tracer.record(Origin::Internal, &label, started, Err(e.to_string()));
            Err(e)
        });
        let (backend, info, (reach, way), output_on) = match opened {
            Ok(v) => v,
            Err(e) => {
                self.actor.apply(session::Input::ReconnectFailed { message: e.to_string(), by: e.by, announce });
                replacing.over = true;
                return Err(e);
            }
        };
        if self.closing.load(Ordering::SeqCst) {
            // Closed meanwhile: the new session is not installed or announced,
            // and nor is a reconnect that failed.
            replacing.over = true;
            let message = "The connection was closed.".to_string();
            self.actor.apply(session::Input::ReconnectFailed { message, by: crate::connect::Speaker::Jnana, announce: false });
            let _ = tokio::time::timeout(Duration::from_secs(2), backend.close()).await;
            return Ok(());
        }
        let address = backend.target();
        let mut old = None;
        // The swap and the new epoch go together (see `Session::apply_with`).
        self.actor.apply_with(session::Input::Reconnected { latency: Some(reach) }, || {
            old = Some(std::mem::replace(&mut *self.backend.write(), Arc::new(backend)));
            self.goes_by(way);
        });
        replacing.over = true;
        let old = old.expect("swapped");
        // What the old session left unanswered says nothing of this one.
        self.abort_outstanding();
        self.recheck_due.store(false, Ordering::Relaxed);
        *self.info.write() = info.clone();
        *self.pid.write() = Some(info.session_id.clone()).filter(|s| !s.is_empty());
        // The new server details (pid / thread / SID) for the projection.
        self.shared.fanout.publish(crate::ConnectionEvent::SessionOpened { session: self.id, info });
        *self.address.write() = address;
        // A fresh session starts from the server's default schema again,
        // and with the profile's autocommit.
        *self.session_schema.write() = SessionSchema::default();
        *self.autocommit_on.lock() = None;
        // Reconnecting ran the profile's safety statements again.
        let p = &self.shared.profile;
        self.confirm_applied.store(p.engine == Engine::MySql && p.engine.capabilities().confirm_commits_turns_autocommit_off && p.confirms_commits(), Ordering::Relaxed);
        self.output_enabled.store(output_on, Ordering::Relaxed);
        self.server_read_only.store(false, Ordering::Relaxed);
        // A person's answer may have taken longer than the whole limit.
        let deadline = deadline.max(tokio::time::Instant::now() + limits::SESSION_STEP.get());
        let read = crate::as_own(OwnKind::ServerCheck, self.refresh_current_schema());
        let answered = tokio::time::timeout_at(deadline, read).await.is_ok() && !self.read_unanswered();
        let _ = tokio::time::timeout(Duration::from_secs(2), old.close()).await;
        if !answered {
            // Mid-statement: the new session can't be used either.
            self.abort_outstanding();
            self.set_aside(String::new(), session::SessionEnd::SetAside(None));
            let _ = tokio::time::timeout(Duration::from_secs(2), self.backend().close()).await;
            return Err(self.reconnect_silent());
        }
        self.open_lane_again();
        Ok(())
    }

    /// Wherever a session comes back (a reconnect, a new one the pool or a
    /// terminal opens), the control session is opened again where it has
    /// none, in the background, as on the first connect: the one a silent
    /// server let die was dropped, and a Stop shouldn't be what opens it.
    ///
    /// Once for all the sessions coming back together, after the last of
    /// them: it mustn't take the server's last free place from one of them.
    pub(crate) fn open_lane_again(&self) {
        let (shared, tracer) = (self.shared.clone(), self.tracer.clone());
        let round = shared.control.next_round();
        crate::runtime().spawn(async move {
            loop {
                // Behind every reconnect already waiting its turn.
                drop(shared.reconnecting.lock().await);
                // One about to ask for its turn (lost at the same moment).
                tokio::time::sleep(LANE_ROUND).await;
                if !shared.control.is_round(round) {
                    // A later session is back: its round opens it.
                    return;
                }
                if shared.reconnecting.try_lock().is_ok() {
                    break;
                }
            }
            // One still lost comes first, however late the person reconnects
            // it: its reconnect asks again.
            if shared.any_lost() {
                return;
            }
            shared.control.let_go().await;
            shared.open_lane(&tracer).await;
        });
    }

    /// How long a reconnect may take: every step's own limit added up, so a
    /// connection that opened can always reopen ([`limits::RECONNECT`]).
    fn reconnect_limit(&self) -> Duration {
        let set = limits::RECONNECT.get();
        if !set.is_zero() {
            return set;
        }
        let p = self.profile();
        // Reach, TLS and Sign in; over SSH each hop and the forward too.
        let mut sum = crate::connect::REACH_TIMEOUT + crate::connect::TLS_TIMEOUT + crate::connect::SIGN_IN_TIMEOUT;
        if let Some(ssh) = &p.ssh {
            // And the question whether the tunnel there still answers.
            sum += crate::ssh::HOP_TIMEOUT * (ssh.hops().len() as u32 + 1) + crate::ssh::PROBE_TIMEOUT;
        }
        let own = safety::session_sql(p).len();
        if own > 0 {
            sum += limits::SETUP_SQL.get();
        }
        // Jnana's own statements: the settings and their checks, `sql_mode`,
        // the schema read and DBMS_OUTPUT.
        let jnana = safety::setup_statements(p, false).len() - own + safety::safety_checks(p, "").len() + 3;
        sum + limits::SESSION_STEP.get() * jnana as u32
    }

    /// The reconnect refused: a change is open and nobody said give it up.
    fn change_open(&self) -> ConnectError {
        ConnectError::new(
            Stage::Open { target: self.profile().database.clone() },
            crate::connect::ConnectErrorKind::ChangeOpen,
            format!("A change is open on this connection to {}.", self.profile().display_name()),
            "It was left as it is: nothing was reconnected.",
            "",
        )
    }

    /// The reconnect that did not finish within its limit.
    fn reconnect_silent(&self) -> ConnectError {
        let secs = self.reconnect_limit().as_secs();
        ConnectError::new(
            Stage::Open { target: self.profile().database.clone() },
            crate::connect::ConnectErrorKind::Timeout,
            format!("{} didn’t answer.", self.profile().display_name()),
            format!("Reconnecting took longer than {secs} s. Check the server, then reconnect."),
            "",
        )
        .said_by(crate::connect::Speaker::Jnana)
    }

    /// The session was lost before a statement was sent: reconnect once
    /// (published as `Reconnected` / `ReconnectFailed`) and say so.
    pub(super) async fn recover(&self) -> String {
        let name = self.profile().display_name();
        match Box::pin(self.replace_session(|_, _| {}, true)).await {
            // The pool is closing this session (a lost connection nobody
            // held): no new one was installed here.
            Ok(()) if self.closing.load(Ordering::SeqCst) => {
                format!("The connection to {name} was closed. Your last statement did not run; run it again.")
            }
            Ok(()) => format!("Reconnected to {name}. Your last statement did not run; run it again."),
            Err(e) if e.kind == crate::connect::ConnectErrorKind::WaitingForUser => {
                format!("{SESSION_LOST}\n{}. {} Run it again once you have answered.", e.title, e.hint)
            }
            Err(e) => format!("{SESSION_LOST}\nReconnecting failed: {e}"),
        }
    }
}
