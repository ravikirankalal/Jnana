//! A connection's sessions as the rest of the app names them: the session
//! ids, the backend a session talks to, and the stream of events a
//! connection publishes about them (open, close, state, pool, capabilities).
//!
//! Not here: the connection that owns the sessions ([`crate::connection`]),
//! one session's transaction state machine (`session.rs`), the pool's
//! bookkeeping (`pool.rs`).

use super::*;

// ---------------------------------------------------------------------------
// Sessions and backends
// ---------------------------------------------------------------------------

/// What a server said with its answer to a statement, besides the rows.
#[derive(Debug, Clone, Default)]
pub(crate) struct LastAnswer {
    /// PostgreSQL's transaction status: `b'I'`, `b'T'` or `b'E'`.
    pub(crate) status: Option<u8>,
    /// PostgreSQL's command tags ("COMMIT", "ROLLBACK", "UPDATE 3").
    pub(crate) tags: Vec<String>,
}

/// A user session of a connection: S1 opens at connect, the others on
/// demand (1-based; the lowest free number is reused).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(u8);

impl SessionId {
    /// The session opened at connect; open while the connection is.
    pub const FIRST: SessionId = SessionId(1);

    pub fn number(self) -> u8 {
        self.0
    }

    /// Session `n` (1-based); for tests and stand-ins.
    pub fn new(n: u8) -> Self {
        Self(n.max(1))
    }

    /// Terminal connection `n` (1-based): ids above every query connection's.
    pub fn terminal(n: u8) -> Self {
        Self(TERMINAL_BASE.saturating_add(n.max(1)))
    }

    /// A terminal tab's own connection ([`Connection::open_terminal`]),
    /// not a query connection of the pool.
    pub fn is_terminal(self) -> bool {
        self.0 > TERMINAL_BASE
    }
}

/// Terminal connections are numbered from here up (T1 is 101).
pub(crate) const TERMINAL_BASE: u8 = 100;

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_terminal() { write!(f, "T{}", self.0 - TERMINAL_BASE) } else { write!(f, "S{}", self.0) }
    }
}

/// Why [`Connection::open_session`] did not open one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenSessionError {
    /// All `limit` sessions are open.
    Limit { limit: u8 },
    Connect(ConnectError),
    /// The connection is closing.
    Closed,
}

impl std::fmt::Display for OpenSessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenSessionError::Limit { limit } => write!(f, "All {limit} sessions are in use."),
            OpenSessionError::Connect(e) => write!(f, "{e}"),
            OpenSessionError::Closed => f.write_str("The connection was closed."),
        }
    }
}

impl std::error::Error for OpenSessionError {}

/// The id the next session gets: the lowest number not open, within
/// `limit` (pure).
pub(crate) fn next_session_id(open: &[SessionId], limit: u8) -> Result<SessionId, OpenSessionError> {
    if open.len() >= limit as usize {
        return Err(OpenSessionError::Limit { limit });
    }
    (1..=limit).map(SessionId).find(|id| !open.contains(id)).ok_or(OpenSessionError::Limit { limit })
}

/// One user session's server connection.
pub(crate) enum SessionBackend {
    Postgres(crate::engine::postgres::driver::PgSession),
    MySql(crate::engine::mysql::driver::MySession),
    Oracle(crate::engine::oracle::driver::OraSession),
}

impl SessionBackend {
    /// The engine's driver behind this session.
    pub(crate) fn driver(&self) -> &dyn engine::SessionDriver {
        match self {
            SessionBackend::Postgres(b) => b,
            SessionBackend::MySql(b) => b,
            SessionBackend::Oracle(b) => b,
        }
    }

    /// Runs one statement, with `binds` for its placeholders (generated
    /// edits only). `early_stop` cancels a fetch the sink stopped early
    /// (through the control lane).
    pub(crate) async fn execute(
        &self,
        stmt: &str,
        binds: &[bind::Bind],
        sink: &mut stream::Sink<'_>,
        early_stop: Option<&control::Canceller>,
    ) -> Result<Exec> {
        self.driver().execute(stmt, binds, sink, early_stop).await
    }

    /// Runs one of Jnana's own statements: Oracle's Stop flag, set for the
    /// person's statement, doesn't keep it unsent. Never for theirs.
    pub(crate) async fn execute_own(&self, stmt: &str, sink: &mut stream::Sink<'_>) -> Result<Exec> {
        match self {
            SessionBackend::Oracle(o) => o.execute_own(stmt, sink).await,
            _ => self.execute(stmt, &[], sink, None).await,
        }
    }

    pub(crate) async fn ping(&self) -> bool {
        self.driver().ping().await
    }

    pub(crate) async fn close(&self) {
        self.driver().close().await
    }

    /// See [`engine::SessionDriver::peer_closed`].
    pub(crate) fn peer_closed(&self) -> Option<bool> {
        self.driver().peer_closed()
    }

    /// See [`engine::SessionDriver::is_cut`].
    pub(crate) fn is_cut(&self) -> bool {
        self.driver().is_cut()
    }

    /// See [`engine::SessionDriver::cut_why`].
    pub(crate) fn cut_why(&self) -> Option<String> {
        self.driver().cut_why()
    }

    /// What the control lane cancels for this session.
    pub(crate) fn target(&self) -> control::Target {
        self.driver().target()
    }

    /// How the server reads this session's text, when it has said.
    pub(crate) fn server_settings(&self) -> Option<crate::sql::ServerSettings> {
        match self {
            SessionBackend::Postgres(b) => b.server_settings(),
            SessionBackend::MySql(b) => b.server_settings(),
            SessionBackend::Oracle(_) => None,
        }
    }

    /// PostgreSQL: what the server said with its answer to the last
    /// statement (nothing for the other engines).
    pub(crate) fn last_answer(&self) -> LastAnswer {
        match self {
            SessionBackend::Postgres(b) => b.last_answer(),
            _ => LastAnswer::default(),
        }
    }

    /// How literals are written for this session (MySQL: its SQL mode).
    pub(crate) fn literal_style(&self) -> engine::LiteralStyle {
        match self {
            SessionBackend::MySql(b) => b.literal_style(),
            _ => engine::LiteralStyle::default(),
        }
    }
}

/// The session's current schema as last read from the server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SessionSchema {
    pub current: Option<String>,
    /// PostgreSQL only: `current_setting('search_path')`.
    pub search_path: Option<String>,
}

// ---------------------------------------------------------------------------
// Connection events
// ---------------------------------------------------------------------------

/// What a connection publishes: its capabilities, and every session's
/// opening, events and closing, merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionEvent {
    /// First item of a stream; again on change.
    Capabilities(Capabilities),
    /// Then that session's `State`. Published again after the session is
    /// reconnected, with the new server details.
    SessionOpened { session: SessionId, info: ServerInfo },
    Session { session: SessionId, event: SessionEvent },
    /// The last item for that session.
    SessionClosed { session: SessionId },
    /// The query connection pool changed: who holds which connection, pins,
    /// waiting runs, the limit (see [`pool`]).
    Pool(PoolSnapshot),
    /// The UI connection changed: opened, a read started or ended.
    UiConnection(UiConnection),
}

/// A subscription to a connection's events: unbounded, so a subscriber that
/// falls behind loses nothing. First `Capabilities`, then `SessionOpened` and
/// `State` per open session, then `Pool` and `UiConnection`; each session's
/// events keep their order. It
/// ends when the connection is closed or dropped. Usable from any executor.
pub struct ConnectionEvents(tokio::sync::mpsc::UnboundedReceiver<ConnectionEvent>);

impl ConnectionEvents {
    pub async fn recv(&mut self) -> Option<ConnectionEvent> {
        self.0.recv().await
    }

    pub fn try_recv(&mut self) -> Option<ConnectionEvent> {
        self.0.try_recv().ok()
    }
}

impl futures::Stream for ConnectionEvents {
    type Item = ConnectionEvent;

    fn poll_next(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<ConnectionEvent>> {
        self.0.poll_recv(cx)
    }
}

impl std::fmt::Debug for ConnectionEvents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ConnectionEvents")
    }
}

/// The connection's subscribers. Lock order: a session's lock, then this
/// one, never the reverse.
#[derive(Default)]
pub(crate) struct Fanout {
    subscribers: Mutex<Vec<tokio::sync::mpsc::UnboundedSender<ConnectionEvent>>>,
    closed: std::sync::atomic::AtomicBool,
}

impl Fanout {
    pub(crate) fn publish(&self, e: ConnectionEvent) {
        self.subscribers.lock().retain(|s| s.send(e.clone()).is_ok());
    }

    /// A session's event (called under that session's lock).
    pub(crate) fn session(&self, session: SessionId, event: &SessionEvent) {
        self.publish(ConnectionEvent::Session { session, event: event.clone() });
    }

    /// Registers a subscriber whose stream starts with `first`.
    pub(crate) fn subscribe(&self, first: Vec<ConnectionEvent>) -> ConnectionEvents {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        for e in first {
            let _ = tx.send(e);
        }
        // Checked and registered under one lock, so `close` can't fall between.
        let mut subscribers = self.subscribers.lock();
        if !self.closed.load(std::sync::atomic::Ordering::SeqCst) {
            subscribers.push(tx);
        }
        ConnectionEvents(rx)
    }

    pub(crate) fn close(&self) {
        let mut subscribers = self.subscribers.lock();
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        subscribers.clear();
    }
}
