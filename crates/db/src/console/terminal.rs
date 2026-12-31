//! A terminal tab's own connection (decision 2): held for the tab's whole
//! life, outside the pool's limit, listed under `terminals` in pool
//! snapshots, closed when the tab drops it.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use crate::{
    Borrower, CLOSE_DRAIN, Connection, ConnectionEvent, Engine, OpenSessionError, Origin, SessionEvent, SessionId,
    TERMINAL_BASE, UserSession, connect, session,
};

/// A terminal's connection: dereferences to its session (run statements
/// with [`UserSession::start_console`], read the catalog with
/// [`super::describe`]). Dropping it rolls back an open transaction and
/// closes the connection, so the tab asks before it closes with one.
pub struct TerminalSession {
    session: Arc<UserSession>,
    conn: Weak<Connection>,
}

impl std::ops::Deref for TerminalSession {
    type Target = Arc<UserSession>;

    fn deref(&self) -> &Self::Target {
        &self.session
    }
}

impl std::fmt::Debug for TerminalSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TerminalSession({})", self.session.id)
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.upgrade() {
            let id = self.session.id;
            crate::runtime().spawn(async move { conn.close_terminal(id).await });
        }
    }
}

impl Connection {
    /// Opens a dedicated connection for terminal tab `who`: sign in, the
    /// profile's session setup and checks, upkeep, like a query connection,
    /// but not counted in the pool's limit and never handed to another tab.
    /// Logged "-- connect … (terminal 1)". Oracle: DBMS_OUTPUT is enabled
    /// on it (SERVEROUTPUT decides what is shown) and `defaults`' NLS
    /// formats are set (again on every reconnect, as typed ALTER SESSION
    /// SET NLS_… change them). Build the tab's [`super::Console`] with
    /// [`super::Console::new_with`] and the same `defaults`.
    pub async fn open_terminal(self: &Arc<Self>, who: Borrower, defaults: &super::ConsoleDefaults) -> Result<TerminalSession, OpenSessionError> {
        self.open_terminal_for(who, defaults, None, None).await
    }

    /// [`Connection::open_terminal`] for an AI agent (docs/AGENTS.md): the
    /// session's Activity lines carry the agent's name, and when its access
    /// is read only the server session is opened read-only (as a read-only
    /// profile's is) and the gate refuses writes, whatever the profile says.
    /// `display`: the name the agent registered ("Qa31Bot"), on every row
    /// of the session from the sign-in on; `agent.name` stays the program's
    /// name (its Always allow grants are keyed by it). Renamed later with
    /// [`UserSession::set_agent_name`].
    pub async fn open_terminal_for(
        self: &Arc<Self>,
        who: Borrower,
        defaults: &super::ConsoleDefaults,
        agent: Option<crate::AgentSession>,
        display: Option<&str>,
    ) -> Result<TerminalSession, OpenSessionError> {
        // Every wait below is bounded, and the open lock is held only for
        // quick checks, never across the dial or a statement: an open that
        // stalls can't hold up the next one (an agent's reopen right after
        // an open, live bug 9 Dec: stuck on "Opening its own connection…").
        let name = self.profile.name.clone();
        let stage = |what: &str| log::debug!("open terminal on {name:?} for {who:?}: {what}");
        stage("waiting for the open lock");
        let id = {
            let closing = bounded("the open lock", LOCK_WAIT, self.unless_asked(self.opening.lock())).await??;
            if *closing {
                return Err(OpenSessionError::Closed);
            }
            let mut opening = self.terminals_opening.lock();
            let used: Vec<SessionId> = self.terminals.read().iter().map(|s| s.id).chain(opening.iter().copied()).collect();
            let max = u8::MAX - TERMINAL_BASE;
            let id = (1..=max).map(SessionId::terminal).find(|id| !used.contains(id)).ok_or(OpenSessionError::Limit { limit: max })?;
            opening.push(id);
            id
        };
        // The id is free again when this open ends, however it ends.
        let _reserved = Reserved { conn: self, id };
        stage(&format!("terminal {}: waiting for the transport", id.number() - TERMINAL_BASE));
        let dial = {
            let _r = bounded("a reconnect under way", LOCK_WAIT, self.unless_asked(self.shared.reconnecting.lock())).await??;
            bounded("the transport", LOCK_WAIT, self.shared.ensure_transport(true, &|_, _| {}))
                .await?
                .map_err(OpenSessionError::Connect)?;
            // An agent's read-only access is set per run, not on the dial
            // (phase 9: the user types in the same terminal).
            self.shared.transport.read().dial()
        };
        let label = format!("-- connect {} {} (terminal {})", self.engine().label(), self.profile.target(), id.number() - TERMINAL_BASE);
        let mut s_tracer = self.tracer.for_session(id, Arc::new(|_| {}));
        s_tracer.agent = agent.as_ref().map(|a| Arc::new(crate::AgentTag::named(a.name.clone(), display)));
        stage("signing in");
        // Bounded by its own sign-in timeout.
        let (backend, info) = connect::open_session(&dial, &s_tracer, &label, &|_, _| {}).await.map_err(OpenSessionError::Connect)?;
        let user = UserSession::new_for(id, self.shared.clone(), backend, info.clone(), Some(dial.reach), agent, display);
        user.goes_by(dial.way.clone());
        stage("reading the current schema");
        // A session that doesn't answer its first query is not kept.
        let read = bounded("the current schema", STEP_WAIT, user.refresh_current_schema()).await;
        // The read's own end may have come first: the same failure.
        if read.is_err() || user.read_unanswered() {
            user.close(CLOSE_DRAIN, "-- disconnect: the new terminal session did not answer").await;
            return Err(read.err().unwrap_or_else(|| did_not_open("the current schema", STEP_WAIT)));
        }
        stage("registering");
        {
            // `close` began meanwhile: not registered; closed here.
            let closing = match bounded("the open lock", LOCK_WAIT, self.opening.lock()).await {
                Ok(c) => c,
                Err(e) => {
                    user.close(CLOSE_DRAIN, "-- disconnect: the connection is busy closing").await;
                    return Err(e);
                }
            };
            if *closing {
                drop(closing);
                user.close(CLOSE_DRAIN, "-- disconnect: the connection closed").await;
                return Err(OpenSessionError::Closed);
            }
            // Opened, then its first State, ahead of any of its events.
            let mut terminals = self.terminals.write();
            user.actor.with_snapshot(|snap| {
                self.shared.fanout.publish(ConnectionEvent::SessionOpened { session: id, info });
                self.shared.fanout.session(id, &SessionEvent::State(snap.clone()));
            });
            terminals.push(user.clone());
            self.shared.registry.write().push(Arc::downgrade(&user));
        }
        self.shared.pool_step(|c| {
            c.add_terminal(id, who);
            Vec::new()
        });
        session::start_upkeep(&user);
        user.open_lane_again();
        // From here the handle closes the session if this open is dropped
        // (the tab reopened meanwhile) or fails.
        let terminal = TerminalSession { session: user, conn: Arc::downgrade(self) };
        if self.engine() == Engine::Oracle {
            stage("Oracle session setup (DBMS_OUTPUT, NLS)");
            for sql in defaults.session_setup(Engine::Oracle) {
                if let Some((param, value)) = super::nls_setting(&sql) {
                    terminal.set_terminal_nls(param, value);
                }
            }
            bounded("the session setup", STEP_WAIT, async {
                terminal_setup_on(&terminal, &terminal.backend()).await;
                Ok::<_, OpenSessionError>(())
            })
            .await??;
        }
        stage("open");
        Ok(terminal)
    }

    /// The terminal connections open now.
    pub fn terminals(&self) -> Vec<Arc<UserSession>> {
        self.terminals.read().clone()
    }

    /// Rolls back an open transaction, logs off, publishes `SessionClosed`.
    pub(crate) async fn close_terminal(&self, id: SessionId) {
        let user = {
            let mut t = self.terminals.write();
            let Some(i) = t.iter().position(|s| s.id == id) else { return };
            t.remove(i)
        };
        user.close(CLOSE_DRAIN, "-- disconnect: its terminal tab closed").await;
        self.shared.registry.write().retain(|s| s.upgrade().is_some_and(|s| !Arc::ptr_eq(&s, &user)));
        self.shared.pool_step(|c| {
            c.remove_terminal(id);
            Vec::new()
        });
        self.shared.fanout.publish(ConnectionEvent::SessionClosed { session: id });
    }
}

/// The longest an open waits for a lock or the transport: past one other
/// open's sign-in and its steps.
const LOCK_WAIT: Duration = Duration::from_secs(connect::SIGN_IN_TIMEOUT.as_secs() + 2 * STEP_WAIT.as_secs());

/// The longest a new session's own setup statement may take.
const STEP_WAIT: Duration = Duration::from_secs(20);

/// `f`, or a timeout error naming `what` after `limit`.
async fn bounded<T>(what: &str, limit: Duration, f: impl std::future::Future<Output = T>) -> Result<T, OpenSessionError> {
    // Standing still while a person answers the SSH tunnel.
    crate::ssh::ask::within(limit, f).await.map_err(|_| did_not_open(what, limit))
}

/// The open that waited for `what` longer than `limit`.
fn did_not_open(what: &str, limit: Duration) -> OpenSessionError {
    log::warn!("open terminal: {what} took longer than {} s", limit.as_secs());
    OpenSessionError::Connect(connect::ConnectError::new(
        connect::Stage::Open { target: String::new() },
        connect::ConnectErrorKind::Timeout,
        "The terminal’s connection didn’t open.",
        format!("Waiting for {what} took longer than {} s. Try again.", limit.as_secs()),
        "",
    ))
}

/// A terminal id an open under way holds; freed when the open ends.
struct Reserved<'a> {
    conn: &'a Connection,
    id: SessionId,
}

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        self.conn.terminals_opening.lock().retain(|i| *i != self.id);
    }
}

/// `DBMS_OUTPUT.ENABLE(NULL)` on an Oracle terminal's `backend` (logged as
/// Internal; best effort).
async fn enable_dbms_output_on(user: &UserSession, backend: &crate::SessionBackend) {
    internal_on(user, backend, "BEGIN DBMS_OUTPUT.ENABLE(NULL); END;", "enabled").await;
}

/// An Oracle terminal's session setup on `backend` (when it opens, and
/// after a reconnect before the swap): DBMS_OUTPUT, then its NLS formats.
pub(crate) async fn terminal_setup_on(user: &UserSession, backend: &crate::SessionBackend) {
    enable_dbms_output_on(user, backend).await;
    for sql in user.terminal_nls_sql() {
        internal_on(user, backend, &sql, "set").await;
    }
}

/// Runs `sql` on `backend` for Jnana (logged as Internal; best effort).
async fn internal_on(user: &UserSession, backend: &crate::SessionBackend, sql: &str, done: &str) {
    let started = Instant::now();
    let mut sink = crate::stream::Sink::collect(0);
    let r = backend.execute_own(sql, &mut sink).await;
    let status = match r {
        Ok(crate::Exec::Error(e)) => Err(e),
        Ok(_) => Ok(done.to_string()),
        Err(e) => Err(format!("{e:#}")),
    };
    user.trace(Origin::Internal, sql, started, status);
}
