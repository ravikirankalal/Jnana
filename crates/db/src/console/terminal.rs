//! A terminal tab's own connection (decision 2): held for the tab's whole
//! life, outside the pool's limit, listed under `terminals` in pool
//! snapshots, closed when the tab drops it.

use std::sync::{Arc, Weak};
use std::time::Instant;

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
        self.open_terminal_for(who, defaults, None).await
    }

    /// [`Connection::open_terminal`] for an AI agent (docs/AGENTS.md): the
    /// session's Activity lines carry the agent's name, and when its access
    /// is read only the server session is opened read-only (as a read-only
    /// profile's is) and the gate refuses writes, whatever the profile says.
    pub async fn open_terminal_for(
        self: &Arc<Self>,
        who: Borrower,
        defaults: &super::ConsoleDefaults,
        agent: Option<crate::AgentSession>,
    ) -> Result<TerminalSession, OpenSessionError> {
        let closing = self.opening.lock().await;
        if *closing {
            return Err(OpenSessionError::Closed);
        }
        let used: Vec<SessionId> = self.terminals.read().iter().map(|s| s.id).collect();
        let max = u8::MAX - TERMINAL_BASE;
        let id = (1..=max).map(SessionId::terminal).find(|id| !used.contains(id)).ok_or(OpenSessionError::Limit { limit: max })?;
        let dial = {
            let _r = self.shared.reconnecting.lock().await;
            self.shared.ensure_transport(true, &|_, _| {}).await.map_err(OpenSessionError::Connect)?;
            // An agent's read-only access is set per run, not on the dial
            // (phase 9: the user types in the same terminal).
            self.shared.transport.read().dial()
        };
        let label = format!("-- connect {} {} (terminal {})", self.engine().label(), self.profile.target(), id.number() - TERMINAL_BASE);
        let mut s_tracer = self.tracer.for_session(id, Arc::new(|_| {}));
        s_tracer.agent = agent.as_ref().map(|a| Arc::new(crate::AgentTag::new(a.name.clone())));
        let (backend, info) = connect::open_session(&dial, &s_tracer, &label, &|_, _| {}).await.map_err(OpenSessionError::Connect)?;
        let user = UserSession::new_for(id, self.shared.clone(), backend, info.clone(), Some(dial.reach), agent);
        let _ = user.refresh_current_schema().await;
        {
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
        drop(closing);
        if self.engine() == Engine::Oracle {
            for sql in defaults.session_setup(Engine::Oracle) {
                if let Some((param, value)) = super::nls_setting(&sql) {
                    user.set_terminal_nls(param, value);
                }
            }
            terminal_setup_on(&user, &user.backend()).await;
        }
        Ok(TerminalSession { session: user, conn: Arc::downgrade(self) })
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
    let r = backend.execute(sql, &[], &mut sink, None).await;
    let status = match r {
        Ok(crate::Exec::Error(e)) => Err(e),
        Ok(_) => Ok(done.to_string()),
        Err(e) => Err(format!("{e:#}")),
    };
    user.trace(Origin::Internal, sql, started, status);
}
