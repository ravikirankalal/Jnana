//! The query connection pool of one connection (phase 5a).
//!
//! Query work runs on a pool of up to `limit` server sessions (each a
//! [`crate::UserSession`] with its own Session actor, transaction, epoch and
//! tokens). A tab borrows one for each run and gives it back when the run
//! ends; it gets the one it used last when that one is free. The user never
//! picks one.
//!
//! - **Pins.** A connection stays with its tab between runs while it holds
//!   an open transaction (until Commit or Roll back) or state that exists
//!   only on it (`SET`, `USE`, `ALTER SESSION`, temporary tables, `LOCK`,
//!   user variables: [`crate::safety::session_pin`]). A result still
//!   loading keeps it busy, as its run has not ended. Session state pins
//!   until the tab closes; the connection is then closed rather than given
//!   to another tab with that state on it.
//! - **Waiting.** With every connection busy, runs wait first in, first
//!   out; a waiting run can be cancelled (its [`crate::Acquire`] dropped).
//! - **Opening and closing.** Connections open on demand, each with the
//!   profile's session setup. Idle ones close after [`IDLE_CLOSE`]; one
//!   always stays open. A lost idle connection is closed without a notice
//!   (and replaced when it was the last).
//! - **Not counted.** The UI connection (schema, completion, inspector) and
//!   the cancel connection are outside the limit.
//!
//! [`PoolCore`] is the pure bookkeeping, unit-tested without a runtime; the
//! connection (`crate::Connection`) runs its effects and publishes
//! [`PoolSnapshot`]s as `ConnectionEvent::Pool`.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use crate::SessionId;

/// How long a query connection stays open unused.
pub const IDLE_CLOSE: Duration = Duration::from_secs(5 * 60);

/// Who borrows a connection: a tab (its entity id), opaque to the pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Borrower(pub u64);

/// Why a connection stays with its tab between runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pin {
    /// An open transaction: until Commit or Roll back.
    Transaction,
    /// State only this server session holds (`SET search_path`, a
    /// temporary table…): until the tab closes.
    State(String),
}

/// One query connection as the pool publishes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PooledConn {
    pub session: SessionId,
    /// The tab using it: running on it, or pinned to it.
    pub holder: Option<Borrower>,
    /// The tab that used it last (for "Last used by", and affinity).
    pub last_holder: Option<Borrower>,
    /// A run is out on it (or about to start).
    pub busy: bool,
    /// Busy since (for "Running 0:04").
    pub busy_since: Option<Instant>,
    /// Why it stays with `holder` between runs.
    pub pin: Option<Pin>,
    /// Free since (none while held).
    pub idle_since: Option<Instant>,
}

/// The pool of one connection, as last published.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PoolSnapshot {
    /// Query connections it may hold.
    pub limit: u8,
    /// Open query connections, by session id.
    pub conns: Vec<PooledConn>,
    /// Runs waiting for a connection, first in first.
    pub waiting: Vec<Borrower>,
    /// Connections being opened.
    pub opening: u8,
    /// Terminal tabs' own connections: outside the limit, held for the
    /// tab's life ([`crate::Connection::open_terminal`]).
    pub terminals: Vec<TerminalConn>,
}

/// A terminal tab's own connection as the pool publishes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalConn {
    pub session: SessionId,
    /// The terminal tab.
    pub holder: Borrower,
    /// A statement is running on it.
    pub busy: bool,
    /// Busy since.
    pub busy_since: Option<Instant>,
}

impl PoolSnapshot {
    pub fn open(&self) -> usize {
        self.conns.len()
    }

    /// Open and free.
    pub fn idle(&self) -> usize {
        self.conns.iter().filter(|c| c.holder.is_none()).count()
    }

    /// Open and held by a tab (running or pinned).
    pub fn busy(&self) -> usize {
        self.conns.iter().filter(|c| c.holder.is_some()).count()
    }

    pub fn conn(&self, session: SessionId) -> Option<&PooledConn> {
        self.conns.iter().find(|c| c.session == session)
    }

    /// The connection `who` holds now (running on it or pinned to it).
    pub fn held_by(&self, who: Borrower) -> Option<&PooledConn> {
        self.conns.iter().find(|c| c.holder == Some(who))
    }

    pub fn is_waiting(&self, who: Borrower) -> bool {
        self.waiting.contains(&who)
    }
}

/// The UI connection (phase 4's metadata lane): the app's own reads for the
/// schema tree, completion and the inspector. Not counted in the limit.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UiConnection {
    pub open: bool,
    /// Its server session id (pid / thread / SID), once read.
    pub session_id: Option<String>,
    /// A read is running on it.
    pub busy: bool,
    /// Idle since (the end of its last read, or its opening).
    pub since: Option<Instant>,
}

/// Why [`crate::Connection::acquire`] gave no connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcquireError {
    /// Opening a connection for the run failed; its words, and whose they are.
    Open(String, crate::Speaker),
    /// The connection is closing or closed.
    Closed,
}

impl std::fmt::Display for AcquireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AcquireError::Open(e, _) => f.write_str(e),
            AcquireError::Closed => f.write_str("The connection was closed."),
        }
    }
}

impl std::error::Error for AcquireError {}

/// What a connection holds now, read from its session (outside the pool's
/// lock) and handed to the core.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    pub txn: bool,
    pub state: Option<String>,
    pub lost: bool,
}

impl Facts {
    fn pin(&self) -> Option<Pin> {
        if self.txn {
            Some(Pin::Transaction)
        } else {
            self.state.clone().map(Pin::State)
        }
    }
}

/// One wait for a connection (a queued run, or an open under way).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct WaitId(pub u64);

/// What [`PoolCore::request`] decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grant {
    /// This connection, now (one more use counted).
    Now(SessionId),
    /// Open a connection for wait `WaitId`; it is assigned when it opens.
    Open(WaitId),
    /// Every connection is busy: queued.
    Wait(WaitId),
}

/// Why the pool closes a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseWhy {
    /// Unused for [`IDLE_CLOSE`].
    Idle,
    /// Given back by a tab with state of its own on it.
    Released,
    /// Above a lowered limit.
    OverLimit,
    /// Found lost while nobody held it.
    Lost,
}

/// What the connection does after a core step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    /// Wait `WaitId` gets this connection (counted as one use).
    Assign(WaitId, SessionId),
    /// Open one connection for wait `WaitId` (a spare when nobody waits on it).
    OpenFor(WaitId),
    Close(SessionId, CloseWhy),
}

#[derive(Debug, Clone)]
struct Slot {
    holder: Option<Borrower>,
    last_holder: Option<Borrower>,
    /// Leases and runs out on it.
    uses: usize,
    /// When `uses` last went from 0 to 1.
    busy_since: Option<Instant>,
    pin: Option<Pin>,
    idle_since: Option<Instant>,
    /// Its tab let it go while a run drained: settle closes or frees it.
    released: bool,
    /// Being closed: never given out; still counts against the limit.
    closing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WaitState {
    Queued,
    Opening,
}

#[derive(Debug, Clone, Copy)]
struct Waiter {
    id: WaitId,
    who: Borrower,
    state: WaitState,
}

/// The pool's bookkeeping (pure).
#[derive(Debug, Clone)]
pub(crate) struct PoolCore {
    limit: u8,
    slots: BTreeMap<SessionId, Slot>,
    waiters: VecDeque<Waiter>,
    /// Opens under way (for a waiter or a spare).
    opening: Vec<WaitId>,
    next_wait: u64,
    /// The connection each tab used last.
    affinity: HashMap<Borrower, SessionId>,
    /// The time of the current step (see [`PoolCore::at`]).
    now: Instant,
    /// How long a free connection stays open unused ([`IDLE_CLOSE`]).
    idle_close: Duration,
    /// Terminal connections (outside the limit): holder, uses, busy since.
    terminals: BTreeMap<SessionId, (Borrower, u32, Option<Instant>)>,
}

impl PoolCore {
    pub fn new(limit: u8) -> Self {
        Self {
            limit: crate::clamp_sessions(limit),
            slots: BTreeMap::new(),
            waiters: VecDeque::new(),
            opening: Vec::new(),
            next_wait: 0,
            affinity: HashMap::new(),
            now: Instant::now(),
            idle_close: IDLE_CLOSE,
            terminals: BTreeMap::new(),
        }
    }

    /// A terminal tab's own connection opened (not counted in the limit).
    pub fn add_terminal(&mut self, id: SessionId, who: Borrower) {
        self.terminals.insert(id, (who, 0, None));
    }

    /// A terminal connection closed.
    pub fn remove_terminal(&mut self, id: SessionId) {
        self.terminals.remove(&id);
    }

    pub fn limit(&self) -> u8 {
        self.limit
    }

    /// How long a free connection stays open unused.
    pub fn idle_close(&self) -> Duration {
        self.idle_close
    }

    /// Changes [`Self::idle_close`] (tests; [`IDLE_CLOSE`] otherwise).
    pub fn set_idle_close(&mut self, after: Duration) {
        self.idle_close = after;
    }

    /// Open connections plus those being opened or closed: what counts
    /// against the limit.
    fn occupied(&self) -> usize {
        self.slots.len() + self.opening.len()
    }

    fn live(&self) -> usize {
        self.slots.values().filter(|s| !s.closing).count()
    }

    fn wait_id(&mut self) -> WaitId {
        self.next_wait += 1;
        WaitId(self.next_wait)
    }

    /// A connection opened at connect (S1): free.
    pub fn add_idle(&mut self, id: SessionId, now: Instant) {
        self.slots.insert(
            id,
            Slot { holder: None, last_holder: None, uses: 0, busy_since: None, pin: None, idle_since: Some(now), released: false, closing: false },
        );
    }

    fn take(&mut self, id: SessionId, who: Borrower) {
        let now = self.now;
        let s = self.slots.get_mut(&id).expect("slot");
        s.holder = Some(who);
        s.last_holder = Some(who);
        if s.uses == 0 {
            s.busy_since = Some(now);
        }
        s.uses += 1;
        s.idle_since = None;
        s.released = false;
        self.affinity.insert(who, id);
    }

    /// A free connection for `who`: the one it used last, else one nobody
    /// used yet, else the one free the longest.
    fn pick_free(&self, who: Borrower) -> Option<SessionId> {
        let free = |s: &Slot| s.holder.is_none() && !s.closing && s.uses == 0;
        if let Some(id) = self.affinity.get(&who)
            && self.slots.get(id).is_some_and(free)
        {
            return Some(*id);
        }
        let candidates = self.slots.iter().filter(|(_, s)| free(s));
        candidates.min_by_key(|(id, s)| (s.last_holder.is_some(), s.idle_since, **id)).map(|(id, _)| *id)
    }

    /// The connection `who` holds now.
    pub fn held_by(&self, who: Borrower) -> Option<SessionId> {
        self.slots.iter().find(|(_, s)| s.holder == Some(who) && !s.closing).map(|(id, _)| *id)
    }

    /// A connection for `who` without waiting or opening: the one it holds,
    /// else a free one when nobody waits. Counts one use.
    pub fn try_request(&mut self, who: Borrower) -> Option<SessionId> {
        if let Some(id) = self.held_by(who) {
            self.use_started(id);
            return Some(id);
        }
        if self.waiters.iter().any(|w| w.state == WaitState::Queued) {
            return None;
        }
        let id = self.pick_free(who)?;
        self.take(id, who);
        Some(id)
    }

    /// A connection for `who`: now, or by opening one, or after waiting.
    pub fn request(&mut self, who: Borrower) -> Grant {
        if let Some(id) = self.try_request(who) {
            return Grant::Now(id);
        }
        let id = self.wait_id();
        let queued = self.waiters.iter().any(|w| w.state == WaitState::Queued);
        if !queued && self.occupied() < self.limit as usize {
            self.opening.push(id);
            self.waiters.push_back(Waiter { id, who, state: WaitState::Opening });
            return Grant::Open(id);
        }
        self.waiters.push_back(Waiter { id, who, state: WaitState::Queued });
        Grant::Wait(id)
    }

    /// A wait ended without its connection (its run was cancelled). An open
    /// under way for it goes on: the connection is free when it opens.
    pub fn withdraw(&mut self, wait: WaitId) {
        self.waiters.retain(|w| w.id != wait);
    }

    /// The open for `wait` succeeded with session `id`.
    pub fn opened(&mut self, wait: WaitId, id: SessionId, now: Instant) -> Vec<Effect> {
        self.opening.retain(|w| *w != wait);
        self.add_idle(id, now);
        let mut out = Vec::new();
        if let Some(pos) = self.waiters.iter().position(|w| w.id == wait) {
            let w = self.waiters.remove(pos).expect("waiter");
            self.take(id, w.who);
            out.push(Effect::Assign(wait, id));
        }
        out.extend(self.serve(now));
        out
    }

    /// The open for `wait` failed (its waiter, if any, is told). Others
    /// waiting stay queued.
    pub fn open_failed(&mut self, wait: WaitId) {
        self.opening.retain(|w| *w != wait);
        self.waiters.retain(|w| w.id != wait);
    }

    /// Hands free connections (and room to open) to queued runs, in order.
    fn serve(&mut self, now: Instant) -> Vec<Effect> {
        let _ = now;
        let mut out = Vec::new();
        while let Some(pos) = self.waiters.iter().position(|w| w.state == WaitState::Queued) {
            let w = self.waiters[pos];
            if let Some(id) = self.pick_free(w.who) {
                self.waiters.remove(pos);
                self.take(id, w.who);
                out.push(Effect::Assign(w.id, id));
            } else if self.occupied() < self.limit as usize {
                self.waiters[pos].state = WaitState::Opening;
                self.opening.push(w.id);
                out.push(Effect::OpenFor(w.id));
            } else {
                break;
            }
        }
        out
    }

    /// One more use of `id` (a run starting on a connection already held).
    pub fn use_started(&mut self, id: SessionId) {
        let now = self.now;
        if let Some(t) = self.terminals.get_mut(&id) {
            if t.1 == 0 {
                t.2 = Some(now);
            }
            t.1 += 1;
            return;
        }
        if let Some(s) = self.slots.get_mut(&id) {
            if s.uses == 0 {
                s.busy_since = Some(now);
            }
            s.uses += 1;
        }
    }

    /// The time steps that follow happen at (the runtime sets it before
    /// each step; tests set it as they go).
    pub fn at(&mut self, now: Instant) -> &mut Self {
        self.now = now;
        self
    }

    /// A lease or run on `id` ended; `facts` is what the session holds now.
    pub fn use_ended(&mut self, id: SessionId, facts: &Facts, now: Instant) -> Vec<Effect> {
        if let Some(t) = self.terminals.get_mut(&id) {
            t.1 = t.1.saturating_sub(1);
            if t.1 == 0 {
                t.2 = None;
            }
            return Vec::new();
        }
        if let Some(s) = self.slots.get_mut(&id) {
            s.uses = s.uses.saturating_sub(1);
            if s.uses == 0 {
                s.busy_since = None;
            }
        }
        self.settle(id, facts, now)
    }

    /// Decides what `id` is now: busy, pinned to its tab, or free (then
    /// given to the next waiting run, or closed: released with state on it,
    /// above the limit, or lost).
    pub fn settle(&mut self, id: SessionId, facts: &Facts, now: Instant) -> Vec<Effect> {
        let over = self.live() > self.limit as usize;
        let Some(s) = self.slots.get_mut(&id) else { return Vec::new() };
        if s.closing {
            return Vec::new();
        }
        let pin = facts.pin();
        if s.holder.is_some() {
            s.pin = pin.clone();
        }
        if s.uses > 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        match s.holder {
            Some(_) if pin.is_some() && !s.released => return Vec::new(),
            Some(_) => {
                let dirty = pin.is_some();
                s.holder = None;
                s.pin = None;
                s.released = false;
                s.idle_since = Some(now);
                if dirty || over || facts.lost {
                    s.closing = true;
                    let why = if facts.lost {
                        CloseWhy::Lost
                    } else if dirty {
                        CloseWhy::Released
                    } else {
                        CloseWhy::OverLimit
                    };
                    out.push(Effect::Close(id, why));
                }
            }
            None if facts.lost => {
                s.closing = true;
                out.push(Effect::Close(id, CloseWhy::Lost));
            }
            None if over => {
                s.closing = true;
                out.push(Effect::Close(id, CloseWhy::OverLimit));
            }
            None => {}
        }
        out.extend(self.serve(now));
        out
    }

    /// The tab `who` closed (or moved to another connection): the
    /// connection it holds is freed, or closed when it holds a transaction
    /// or state of its own (`facts`); a run still draining keeps it until
    /// it ends. Its queued waits go.
    pub fn release(&mut self, who: Borrower, facts: &Facts, now: Instant) -> Vec<Effect> {
        self.waiters.retain(|w| w.who != who);
        self.affinity.remove(&who);
        let Some(id) = self.held_by(who) else { return self.serve(now) };
        let s = self.slots.get_mut(&id).expect("slot");
        s.released = true;
        self.settle(id, facts, now)
    }

    /// Idle connections unused for [`IDLE_CLOSE`], oldest first, keeping one
    /// open.
    pub fn reap(&mut self, now: Instant) -> Vec<Effect> {
        let mut stale: Vec<(Instant, SessionId)> = self
            .slots
            .iter()
            .filter(|(_, s)| s.holder.is_none() && !s.closing && s.uses == 0)
            .filter_map(|(id, s)| s.idle_since.filter(|t| now.saturating_duration_since(*t) >= self.idle_close).map(|t| (t, *id)))
            .collect();
        stale.sort();
        let mut out = Vec::new();
        for (_, id) in stale {
            if self.live() <= 1 {
                break;
            }
            self.slots.get_mut(&id).expect("slot").closing = true;
            out.push(Effect::Close(id, CloseWhy::Idle));
        }
        out
    }

    /// When the next idle connection is due to close (for the reaper).
    pub fn next_reap(&self) -> Option<Instant> {
        if self.live() <= 1 {
            return None;
        }
        self.slots.values().filter(|s| s.holder.is_none() && !s.closing).filter_map(|s| s.idle_since).min().map(|t| t + self.idle_close)
    }

    /// Connection `id` was closed (by the pool, or found closed). Frees its
    /// room for a waiting run; opens a spare when none is left and nobody
    /// waits (one always stays open).
    pub fn closed(&mut self, id: SessionId, now: Instant) -> Vec<Effect> {
        self.slots.remove(&id);
        self.affinity.retain(|_, s| *s != id);
        let mut out = self.serve(now);
        if self.slots.is_empty() && self.opening.is_empty() && self.waiters.is_empty() {
            let w = self.wait_id();
            self.opening.push(w);
            out.push(Effect::OpenFor(w));
        }
        out
    }

    /// A new limit (Edit connection › Connections), at once: free
    /// connections above it close; busy ones close when they are freed.
    pub fn set_limit(&mut self, limit: u8, now: Instant) -> Vec<Effect> {
        self.limit = crate::clamp_sessions(limit);
        let mut out = Vec::new();
        let free: Vec<SessionId> =
            self.slots.iter().rev().filter(|(_, s)| s.holder.is_none() && !s.closing && s.uses == 0).map(|(id, _)| *id).collect();
        for id in free {
            if self.live() <= self.limit as usize {
                break;
            }
            self.slots.get_mut(&id).expect("slot").closing = true;
            out.push(Effect::Close(id, CloseWhy::OverLimit));
        }
        out.extend(self.serve(now));
        out
    }

    /// The pool as published (connections being closed are left out).
    pub fn snapshot(&self) -> PoolSnapshot {
        PoolSnapshot {
            limit: self.limit,
            conns: self
                .slots
                .iter()
                .filter(|(_, s)| !s.closing)
                .map(|(id, s)| PooledConn {
                    session: *id,
                    holder: s.holder,
                    last_holder: s.last_holder,
                    busy: s.uses > 0,
                    busy_since: s.busy_since,
                    pin: s.pin.clone(),
                    idle_since: s.idle_since,
                })
                .collect(),
            waiting: self.waiters.iter().filter(|w| w.state == WaitState::Queued).map(|w| w.who).collect(),
            opening: self.opening.len().min(u8::MAX as usize) as u8,
            terminals: self
                .terminals
                .iter()
                .map(|(id, (who, uses, since))| TerminalConn { session: *id, holder: *who, busy: *uses > 0, busy_since: *since })
                .collect(),
        }
    }

    /// Every wait (queued or opening), to fail them when the connection closes.
    pub fn drain_waits(&mut self) -> Vec<WaitId> {
        self.waiters.drain(..).map(|w| w.id).collect()
    }
}

// ---------------------------------------------------------------------------
// The pool at run time (on `crate::Shared`)
// ---------------------------------------------------------------------------

type Delivery = tokio::sync::oneshot::Sender<Result<SessionId, AcquireError>>;

/// The pool of a connection: the core, the runs waiting on it, what was
/// last published. Lock order: a session's lock, then this one, then the
/// fanout; never a session's lock under this one.
pub(crate) struct PoolState {
    pub core: PoolCore,
    waits: HashMap<WaitId, Delivery>,
    published: PoolSnapshot,
    closed: bool,
}

impl PoolState {
    pub fn new(core: PoolCore) -> Self {
        let published = core.snapshot();
        Self { core, waits: HashMap::new(), published, closed: false }
    }

    /// The pool as last published.
    pub fn published(&self) -> &PoolSnapshot {
        &self.published
    }
}

impl crate::Shared {
    /// Runs one core step under the pool's lock, hands assigned connections
    /// to their waits, publishes the new snapshot, then opens and closes
    /// what the step asked for.
    pub(crate) fn pool_step(self: &std::sync::Arc<Self>, step: impl FnOnce(&mut PoolCore) -> Vec<Effect>) {
        let now = self.clock.now();
        let mut actions = Vec::new();
        {
            let mut st = self.pool.lock();
            st.core.at(now);
            let mut queue: VecDeque<Effect> = step(&mut st.core).into();
            while let Some(e) = queue.pop_front() {
                match e {
                    Effect::Assign(wait, id) => {
                        let delivered = st.waits.remove(&wait).is_some_and(|tx| tx.send(Ok(id)).is_ok());
                        if !delivered {
                            // Its run was cancelled meanwhile: given back (it was free).
                            queue.extend(st.core.use_ended(id, &Facts::default(), now));
                        }
                    }
                    other => actions.push(other),
                }
            }
            let snap = st.core.snapshot();
            if snap != st.published {
                st.published = snap.clone();
                self.fanout.publish(crate::ConnectionEvent::Pool(snap));
            }
        }
        for a in actions {
            match a {
                Effect::OpenFor(wait) => self.spawn_open(wait),
                Effect::Close(id, why) => self.spawn_close(id, why),
                Effect::Assign(..) => {}
            }
        }
    }

    fn spawn_open(self: &std::sync::Arc<Self>, wait: WaitId) {
        let shared = self.clone();
        crate::runtime().spawn(async move {
            let conn = shared.owner.get().and_then(std::sync::Weak::upgrade);
            let opened = match &conn {
                Some(c) => c.open_session().await.map_err(|e| match e {
                    crate::OpenSessionError::Closed => AcquireError::Closed,
                    crate::OpenSessionError::Connect(e) => AcquireError::Open(e.to_string(), e.by),
                    // The connection's own limit, in Jnana's words.
                    e => AcquireError::Open(e.to_string(), crate::Speaker::Jnana),
                }),
                None => Err(AcquireError::Closed),
            };
            drop(conn);
            match opened {
                Ok(user) => {
                    let id = user.id;
                    drop(user);
                    let now = shared.clock.now();
                    shared.pool_step(|c| c.opened(wait, id, now));
                }
                Err(e) => {
                    let tx = {
                        let mut st = shared.pool.lock();
                        st.core.open_failed(wait);
                        st.waits.remove(&wait)
                    };
                    if let Some(tx) = tx {
                        let _ = tx.send(Err(e));
                    }
                    shared.pool_step(|_| Vec::new());
                }
            }
        });
    }

    fn spawn_close(self: &std::sync::Arc<Self>, id: SessionId, why: CloseWhy) {
        let shared = self.clone();
        crate::runtime().spawn(async move {
            let label = match why {
                CloseWhy::Idle => "-- disconnect: idle for 5 minutes".to_string(),
                CloseWhy::Released => "-- disconnect: its tab closed, and its session state stays with it".to_string(),
                CloseWhy::OverLimit => format!("-- disconnect: above the limit of {}", shared.pool.lock().core.limit()),
                CloseWhy::Lost => "-- disconnect: lost while idle".to_string(),
            };
            if let Some(conn) = shared.owner.get().and_then(std::sync::Weak::upgrade) {
                conn.close_session_as(id, &label).await;
            }
            let now = shared.clock.now();
            shared.pool_step(|c| c.closed(id, now));
        });
    }

    /// Fails every waiting run and stops the pool (the connection closes).
    pub(crate) fn pool_close(&self) {
        let waits: Vec<Delivery> = {
            let mut st = self.pool.lock();
            st.closed = true;
            st.core.drain_waits();
            st.waits.drain().map(|(_, tx)| tx).collect()
        };
        for tx in waits {
            let _ = tx.send(Err(AcquireError::Closed));
        }
    }

    /// A connection for `who` now, without waiting or opening (see
    /// [`crate::Connection::try_acquire`]).
    pub(crate) fn try_acquire(self: &std::sync::Arc<Self>, who: Borrower) -> Option<Lease> {
        let mut granted = None;
        self.pool_step(|c| {
            granted = c.try_request(who);
            Vec::new()
        });
        let id = granted?;
        self.lease(id).ok()
    }

    /// A connection for `who` (see [`crate::Connection::acquire`]).
    pub(crate) fn acquire(self: &std::sync::Arc<Self>, who: Borrower) -> Acquire {
        if self.pool.lock().closed {
            return Acquire { shared: self.clone(), state: AcquireState::Ready(Some(Err(AcquireError::Closed))) };
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        // Requested and registered under one lock: an open finishing early
        // always finds its wait.
        let now = self.clock.now();
        let (grant, effects) = {
            let mut st = self.pool.lock();
            st.core.at(now);
            let g = st.core.request(who);
            let effects = match g {
                Grant::Now(_) => Vec::new(),
                Grant::Open(w) => {
                    st.waits.insert(w, tx);
                    vec![Effect::OpenFor(w)]
                }
                Grant::Wait(w) => {
                    st.waits.insert(w, tx);
                    Vec::new()
                }
            };
            (g, effects)
        };
        self.pool_step(move |_| effects);
        match grant {
            Grant::Now(id) => Acquire { shared: self.clone(), state: AcquireState::Ready(Some(self.lease(id))) },
            Grant::Open(wait) | Grant::Wait(wait) => Acquire { shared: self.clone(), state: AcquireState::Waiting { wait, rx } },
        }
    }

    /// A lease on query connection `id` (one use already counted).
    fn lease(self: &std::sync::Arc<Self>, id: SessionId) -> Result<Lease, AcquireError> {
        match self.session(id) {
            Some(session) => Ok(Lease { session }),
            None => {
                let now = self.clock.now();
                self.pool_step(|c| c.use_ended(id, &Facts::default(), now));
                Err(AcquireError::Closed)
            }
        }
    }

    /// Settles query connection `id` with what it holds now: after a
    /// transaction ended (Commit, Roll back, the automatic rollback) or the
    /// session was lost or replaced.
    pub(crate) fn pool_settle(self: &std::sync::Arc<Self>, user: &crate::UserSession) {
        let facts = user.pool_facts();
        let now = self.clock.now();
        self.pool_step(|c| c.settle(user.id, &facts, now));
    }

    /// The tab `who` is gone from this connection (see [`crate::Connection::release`]).
    pub(crate) fn pool_release(self: &std::sync::Arc<Self>, who: Borrower) {
        let held = self.pool.lock().core.held_by(who);
        let facts = held.and_then(|id| self.session(id)).map(|u| u.pool_facts()).unwrap_or_default();
        let now = self.clock.now();
        self.pool_step(|c| c.release(who, &facts, now));
    }
}

/// A borrowed query connection: dereferences to its session, to start runs
/// on. Dropping it gives it back, unless a run started on it is still out
/// or it is pinned (a transaction, session state); then the pool keeps it
/// with the tab.
pub struct Lease {
    session: std::sync::Arc<crate::UserSession>,
}

impl std::ops::Deref for Lease {
    type Target = std::sync::Arc<crate::UserSession>;

    fn deref(&self) -> &Self::Target {
        &self.session
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.session.pool_use_ended();
    }
}

impl std::fmt::Debug for Lease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Lease({})", self.session.id)
    }
}

enum AcquireState {
    Ready(Option<Result<Lease, AcquireError>>),
    Waiting { wait: WaitId, rx: tokio::sync::oneshot::Receiver<Result<SessionId, AcquireError>> },
    Done,
}

/// A run's wait for a query connection: a future resolving to a [`Lease`],
/// awaitable from any executor. Dropping it before it resolves cancels the
/// wait (the run leaves the queue).
pub struct Acquire {
    shared: std::sync::Arc<crate::Shared>,
    state: AcquireState,
}

impl Acquire {
    /// Whether it resolved at once (no wait, no open).
    pub fn is_ready(&self) -> bool {
        matches!(self.state, AcquireState::Ready(_))
    }
}

impl Unpin for Acquire {}

impl std::future::Future for Acquire {
    type Output = Result<Lease, AcquireError>;

    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Self::Output> {
        use std::task::Poll;
        match &mut self.state {
            AcquireState::Ready(r) => {
                let r = r.take().unwrap_or(Err(AcquireError::Closed));
                self.state = AcquireState::Done;
                Poll::Ready(r)
            }
            AcquireState::Waiting { rx, .. } => match std::pin::Pin::new(rx).poll(cx) {
                Poll::Pending => Poll::Pending,
                Poll::Ready(r) => {
                    self.state = AcquireState::Done;
                    let r = match r {
                        Ok(Ok(id)) => self.shared.lease(id),
                        Ok(Err(e)) => Err(e),
                        Err(_) => Err(AcquireError::Closed),
                    };
                    Poll::Ready(r)
                }
            },
            AcquireState::Done => Poll::Ready(Err(AcquireError::Closed)),
        }
    }
}

impl Drop for Acquire {
    fn drop(&mut self) {
        if let AcquireState::Waiting { wait, rx } = &mut self.state {
            let wait = *wait;
            {
                let mut st = self.shared.pool.lock();
                st.core.withdraw(wait);
                st.waits.remove(&wait);
            }
            // Assigned just before the wait was cancelled: given back.
            if let Ok(Ok(id)) = rx.try_recv() {
                drop(self.shared.lease(id));
            }
            self.shared.pool_step(|_| Vec::new());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Borrower = Borrower(1);
    const B: Borrower = Borrower(2);
    const C: Borrower = Borrower(3);

    fn s(n: u8) -> SessionId {
        SessionId::new(n)
    }

    fn free() -> Facts {
        Facts::default()
    }

    fn txn() -> Facts {
        Facts { txn: true, ..Facts::default() }
    }

    fn state(r: &str) -> Facts {
        Facts { state: Some(r.into()), ..Facts::default() }
    }

    /// A pool with S1 open and free, limit `limit`.
    fn pool(limit: u8) -> (PoolCore, Instant) {
        let now = Instant::now();
        let mut p = PoolCore::new(limit);
        p.add_idle(s(1), now);
        (p, now)
    }

    #[test]
    fn a_run_borrows_and_returns() {
        let (mut p, now) = pool(4);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        assert_eq!(p.snapshot().held_by(A).map(|c| c.session), Some(s(1)));
        assert!(p.use_ended(s(1), &free(), now).is_empty());
        let snap = p.snapshot();
        assert_eq!(snap.idle(), 1);
        assert_eq!(snap.conns[0].last_holder, Some(A));
        assert_eq!(snap.conns[0].idle_since, Some(now));
    }

    #[test]
    fn opens_on_demand_up_to_the_limit_then_queues_in_order() {
        let (mut p, now) = pool(2);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        let Grant::Open(w) = p.request(B) else { panic!("opens a second") };
        assert_eq!(p.opened(w, s(2), now), vec![Effect::Assign(w, s(2))]);
        let Grant::Wait(wc) = p.request(C) else { panic!("at the limit: waits") };
        let Grant::Wait(_) = p.request(Borrower(4)) else { panic!("waits behind C") };
        assert_eq!(p.snapshot().waiting, vec![C, Borrower(4)]);
        // B's run ends: C, first in, gets B's connection.
        assert_eq!(p.use_ended(s(2), &free(), now), vec![Effect::Assign(wc, s(2))]);
        assert_eq!(p.snapshot().waiting, vec![Borrower(4)]);
    }

    #[test]
    fn a_waiting_run_never_jumps_the_queue() {
        let (mut p, now) = pool(1);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        let Grant::Wait(_) = p.request(B) else { panic!() };
        // C asks right as A's connection is freed and handed to B.
        let effects = p.use_ended(s(1), &free(), now);
        assert!(matches!(effects[..], [Effect::Assign(_, id)] if id == s(1)));
        assert_eq!(p.try_request(C), None);
    }

    #[test]
    fn affinity_prefers_the_tabs_last_connection() {
        let (mut p, now) = pool(4);
        p.add_idle(s(2), now);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        p.use_ended(s(1), &free(), now);
        assert_eq!(p.request(B), Grant::Now(s(2)), "B takes the one nobody used");
        p.use_ended(s(2), &free(), now);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        p.use_ended(s(1), &free(), now);
        assert_eq!(p.request(B), Grant::Now(s(2)));
    }

    #[test]
    fn a_transaction_pins_until_it_ends() {
        let (mut p, now) = pool(2);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        assert!(p.use_ended(s(1), &txn(), now).is_empty());
        let snap = p.snapshot();
        assert_eq!(snap.conns[0].holder, Some(A));
        assert_eq!(snap.conns[0].pin, Some(Pin::Transaction));
        assert!(!snap.conns[0].busy);
        // A's next run goes to the same connection.
        assert_eq!(p.request(A), Grant::Now(s(1)));
        p.use_ended(s(1), &txn(), now);
        // Commit: settled free.
        p.settle(s(1), &free(), now);
        assert_eq!(p.snapshot().conns[0].holder, None);
    }

    #[test]
    fn session_state_pins_until_the_tab_closes_then_the_connection_closes() {
        let (mut p, now) = pool(2);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        p.use_ended(s(1), &state("SET search_path"), now);
        assert_eq!(p.snapshot().conns[0].pin, Some(Pin::State("SET search_path".into())));
        // Nothing frees it but the tab.
        assert!(p.settle(s(1), &state("SET search_path"), now).is_empty());
        let effects = p.release(A, &state("SET search_path"), now);
        assert_eq!(effects[0], Effect::Close(s(1), CloseWhy::Released));
        assert!(p.snapshot().conns.is_empty());
        // The last one closed: a spare opens (one always stays open).
        assert!(matches!(p.closed(s(1), now)[..], [Effect::OpenFor(_)]));
    }

    #[test]
    fn a_released_connection_with_a_draining_run_closes_when_the_run_ends() {
        let (mut p, now) = pool(2);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        assert!(p.release(A, &txn(), now).is_empty(), "the run drains first");
        assert_eq!(p.use_ended(s(1), &txn(), now), vec![Effect::Close(s(1), CloseWhy::Released)]);
    }

    #[test]
    fn a_clean_release_frees_the_connection() {
        let (mut p, now) = pool(2);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        p.use_ended(s(1), &free(), now);
        assert!(p.release(A, &free(), now).is_empty());
        assert_eq!(p.snapshot().idle(), 1);
    }

    #[test]
    fn a_cancelled_wait_leaves_the_queue() {
        let (mut p, now) = pool(1);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        let Grant::Wait(wb) = p.request(B) else { panic!() };
        let Grant::Wait(wc) = p.request(C) else { panic!() };
        p.withdraw(wb);
        assert_eq!(p.use_ended(s(1), &free(), now), vec![Effect::Assign(wc, s(1))]);
    }

    #[test]
    fn an_open_whose_waiter_left_is_free_for_the_next() {
        let (mut p, now) = pool(2);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        let Grant::Open(wb) = p.request(B) else { panic!() };
        let Grant::Wait(wc) = p.request(C) else { panic!("the open counts against the limit") };
        p.withdraw(wb);
        assert_eq!(p.opened(wb, s(2), now), vec![Effect::Assign(wc, s(2))]);
    }

    #[test]
    fn the_idle_timeout_can_be_shortened() {
        let (mut p, now) = pool(4);
        p.add_idle(s(2), now);
        p.set_idle_close(Duration::from_secs(2));
        assert_eq!(p.next_reap(), Some(now + Duration::from_secs(2)));
        assert_eq!(p.reap(now + Duration::from_secs(2)).len(), 1, "one closes, one stays open");
    }

    #[test]
    fn idle_connections_close_after_five_minutes_keeping_one() {
        let (mut p, now) = pool(4);
        p.add_idle(s(2), now + Duration::from_secs(10));
        p.add_idle(s(3), now + Duration::from_secs(20));
        assert!(p.reap(now + IDLE_CLOSE - Duration::from_secs(1)).is_empty());
        assert_eq!(p.next_reap(), Some(now + IDLE_CLOSE));
        let later = now + IDLE_CLOSE + Duration::from_secs(60);
        assert_eq!(p.reap(later), vec![Effect::Close(s(1), CloseWhy::Idle), Effect::Close(s(2), CloseWhy::Idle)]);
        assert_eq!(p.snapshot().open(), 1, "one stays open");
        assert_eq!(p.next_reap(), None);
    }

    #[test]
    fn a_held_connection_is_never_reaped() {
        let (mut p, now) = pool(4);
        p.add_idle(s(2), now);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        p.use_ended(s(1), &txn(), now);
        assert_eq!(p.reap(now + IDLE_CLOSE * 2), vec![Effect::Close(s(2), CloseWhy::Idle)]);
    }

    #[test]
    fn a_lost_idle_connection_closes_quietly() {
        let (mut p, now) = pool(4);
        p.add_idle(s(2), now);
        let lost = Facts { lost: true, ..Facts::default() };
        assert_eq!(p.settle(s(2), &lost, now), vec![Effect::Close(s(2), CloseWhy::Lost)]);
        // A held one stays with its tab (it gets the lost notice).
        assert_eq!(p.request(A), Grant::Now(s(1)));
        p.use_ended(s(1), &txn(), now);
        assert!(p.settle(s(1), &Facts { lost: true, txn: true, ..Facts::default() }, now).is_empty());
    }

    #[test]
    fn lowering_the_limit_closes_free_connections_and_busy_ones_when_freed() {
        let (mut p, now) = pool(4);
        p.add_idle(s(2), now);
        p.add_idle(s(3), now);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        assert_eq!(p.set_limit(1, now), vec![Effect::Close(s(3), CloseWhy::OverLimit), Effect::Close(s(2), CloseWhy::OverLimit)]);
        p.closed(s(3), now);
        p.closed(s(2), now);
        assert!(p.use_ended(s(1), &free(), now).is_empty(), "within the limit now");
        // Raising it lets a waiting run open one.
        assert_eq!(p.request(A), Grant::Now(s(1)));
        let Grant::Wait(w) = p.request(B) else { panic!() };
        assert_eq!(p.set_limit(2, now), vec![Effect::OpenFor(w)]);
    }

    #[test]
    fn a_tab_holding_a_connection_runs_on_it_even_while_busy() {
        let (mut p, now) = pool(2);
        assert_eq!(p.request(A), Grant::Now(s(1)));
        assert_eq!(p.request(A), Grant::Now(s(1)));
        p.use_ended(s(1), &free(), now);
        assert_eq!(p.snapshot().conns[0].holder, Some(A), "one use still out");
        p.use_ended(s(1), &free(), now);
        assert_eq!(p.snapshot().conns[0].holder, None);
    }
}
