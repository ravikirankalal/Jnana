use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global, SharedString, Task};
use jnana_db::{
    ActivityLog, Connection, ConnectionProfile, History, Link, SchemaSnapshot, SessionEvent, SessionSnapshot, Store,
    TxnInfo,
};
use jnana_ui::{AppPrefs, on_tokio};
use uuid::Uuid;

use crate::projection::{Projection, SessionNotice, TxnEnding, Typed};

/// How long `ActivityChanged` waits to gather the log entries that follow:
/// at most one announcement per frame, however fast a script runs.
const ACTIVITY_FRAME: Duration = Duration::from_millis(16);

/// Where a profile's session stands, as shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnStatus {
    Idle,
    Connecting,
    Connected,
    /// Connecting failed; the server's message, verbatim.
    Failed(String),
}

impl ConnStatus {
    /// Short state text ("connected", "connecting…", "failed", "").
    pub fn label(&self) -> &'static str {
        match self {
            ConnStatus::Idle => "",
            ConnStatus::Connecting => "connecting…",
            ConnStatus::Connected => "connected",
            ConnStatus::Failed(_) => "failed",
        }
    }
}


enum Session {
    Connecting,
    Connected(Arc<Connection>),
    Failed(String),
    /// A session without a server, driven by [`Connections::simulate_session`].
    #[cfg(any(test, feature = "test-support"))]
    Simulated,
}

/// What [`Connections`] announces. Session events arrive in batches (see
/// the event bridge on [`Connections`]); for each batch the projection is
/// updated first, then `StatusChanged`, then `TxnChanged`, then the typed
/// events (`TxnEnded`, `DdlExecuted`, `SessionNotice`) in the order the
/// session published them. So a handler always reads the state that
/// follows the event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionsEvent {
    ProfilesChanged,
    /// The connection's status changed: connecting, connected, failed or
    /// closed, or its session's `link`, `running` or `latency`.
    StatusChanged(Uuid),
    ActiveChanged(Option<Uuid>),
    /// New entries may be in the activity log. At most one per frame.
    ActivityChanged,
    /// The cached schema of a connection was replaced.
    SchemaChanged(Uuid),
    /// The session's current schema (or database) changed.
    SessionSchemaChanged(Uuid),
    /// The session's transaction opened, changed (a write, a new deadline)
    /// or ended: read [`Connections::txn`].
    TxnChanged(Uuid),
    /// How a transaction ended (after its `TxnChanged`).
    TxnEnded(Uuid, TxnEnding),
    /// The user's DDL succeeded on the session.
    DdlExecuted(Uuid),
    /// Jnana's own recovery after a loss: for the tab that last ran on the
    /// connection, or its front tab.
    SessionNotice(Uuid, SessionNotice),
}

/// The application's connections. One entity, stored as a global.
pub struct Connections {
    profiles: Vec<ConnectionProfile>,
    sessions: HashMap<Uuid, Session>,
    schemas: HashMap<Uuid, Arc<SchemaSnapshot>>,
    /// Each connected session's state, only from its events.
    projection: Projection,
    /// One event bridge per session: reads `Connection::events()` until the
    /// stream ends. Numbered so an ending bridge removes only itself.
    bridges: HashMap<Uuid, (u64, Task<()>)>,
    last_bridge: u64,
    /// The pending `ActivityChanged`, sent at the end of the frame.
    activity_flush: Option<Task<()>>,
    active: Option<Uuid>,
    log: ActivityLog,
    store: Option<Store>,
    history: Option<Arc<History>>,
    store_error: Option<SharedString>,
    tasks: HashMap<Uuid, Task<()>>,
    /// Each session's current schema as last announced, so a change found
    /// after a statement is announced once (`SessionSchemaChanged`).
    session_schemas: HashMap<Uuid, Option<String>>,
    /// Connections made active without connecting ("Save without
    /// connecting"): the next `set_active` leaves them idle.
    hold: std::collections::HashSet<Uuid>,
    /// Schemas to switch to once the connection opens (the dialog's
    /// "Choose a database" step).
    pending_schema: HashMap<Uuid, SharedString>,
}

struct GlobalConnections(Entity<Connections>);
impl Global for GlobalConnections {}

impl EventEmitter<ConnectionsEvent> for Connections {}

/// Creates the global [`Connections`] with `store` (none: nothing is read or
/// written). `restore` opens the first saved connection, as at launch.
pub(crate) fn install(cx: &mut App, store: Option<Store>, restore: bool) -> Entity<Connections> {
    let (profiles, store_error) = match store.as_ref().map(|s| s.load_profiles()) {
        Some(Ok(p)) => (p, None),
        Some(Err(e)) => (Vec::new(), Some(format!("Couldn’t read saved connections: {e:#}").into())),
        None => (Vec::new(), None),
    };
    let history = store.as_ref().and_then(|s| s.open_history().ok());
    let entity = cx.new(|_| Connections {
        history,
        active: profiles.first().map(|p| p.id),
        profiles,
        sessions: HashMap::new(),
        schemas: HashMap::new(),
        projection: Projection::default(),
        bridges: HashMap::new(),
        last_bridge: 0,
        activity_flush: None,
        log: ActivityLog::default(),
        store,
        store_error,
        tasks: HashMap::new(),
        session_schemas: HashMap::new(),
        hold: Default::default(),
        pending_schema: HashMap::new(),
    });
    cx.set_global(GlobalConnections(entity.clone()));
    // Pick up where the user left off: open the first saved connection.
    entity.update(cx, |this, cx| {
        if let Some(id) = this.active.filter(|_| restore) {
            this.connect(id, cx);
        }
    });

    entity
}

/// For headless tests: no store, no keychain, nothing restored or connected.
#[cfg(test)]
pub(crate) fn init_for_test(cx: &mut App) {
    install(cx, None, false);
}

/// Loads saved profiles and installs the global. With `JNANA_DEV_CONNECT` set to a
/// URL such as `postgres://user:pass@host:5432/db`, also opens that connection
/// (not saved) so a development build reaches a live session at once.
pub fn init(cx: &mut App) {
    let entity = install(cx, Store::open_default().ok(), true);
    if let Ok(url) = std::env::var("JNANA_DEV_CONNECT")
        && let Some(profile) = parse_dev_url(&url)
    {
        entity.update(cx, |this, cx| {
            let id = profile.id;
            this.profiles.retain(|p| p.target() != profile.target() || p.user != profile.user);
            this.profiles.insert(0, profile);
            this.active = Some(id);
            this.connect(id, cx);
        });
    }
}

fn parse_dev_url(url: &str) -> Option<ConnectionProfile> {
    let mut p = ConnectionProfile::from_url(url).ok()?;
    p.name = if p.database.is_empty() { p.host.clone() } else { p.database.clone() };
    Some(p)
}

impl Connections {
    pub fn global(cx: &App) -> Entity<Connections> {
        cx.global::<GlobalConnections>().0.clone()
    }

    pub fn profiles(&self) -> &[ConnectionProfile] {
        &self.profiles
    }

    pub fn profile(&self, id: Uuid) -> Option<&ConnectionProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// The connection's status, from the session's projection once it is
    /// open: `Connecting` while it reconnects, `Idle` once closed.
    pub fn status(&self, id: Uuid) -> ConnStatus {
        match self.sessions.get(&id) {
            None => ConnStatus::Idle,
            Some(Session::Connecting) => ConnStatus::Connecting,
            Some(Session::Connected(_)) => match self.link(id) {
                Some(Link::Reconnecting) => ConnStatus::Connecting,
                Some(Link::Closed) => ConnStatus::Idle,
                _ => ConnStatus::Connected,
            },
            Some(Session::Failed(e)) => ConnStatus::Failed(e.clone()),
            #[cfg(any(test, feature = "test-support"))]
            Some(Session::Simulated) => match self.link(id) {
                Some(Link::Reconnecting) => ConnStatus::Connecting,
                Some(Link::Closed) => ConnStatus::Idle,
                _ => ConnStatus::Connected,
            },
        }
    }

    /// For headless tests: `id` gets a session without a server, whose
    /// events come from [`Self::push_session_events`].
    #[cfg(any(test, feature = "test-support"))]
    pub fn simulate_session(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.bridges.remove(&id);
        self.projection.remove(id);
        self.sessions.insert(id, Session::Simulated);
        cx.emit(ConnectionsEvent::StatusChanged(id));
        cx.notify();
    }

    /// For headless tests: what a session's event bridge would deliver, as
    /// one batch.
    #[cfg(any(test, feature = "test-support"))]
    pub fn push_session_events(&mut self, id: Uuid, events: Vec<SessionEvent>, cx: &mut Context<Self>) {
        self.apply_session_events(id, events, cx);
    }

    /// The session's state as last published (none before it opens).
    pub fn snapshot(&self, id: Uuid) -> Option<&SessionSnapshot> {
        self.projection.get(id)
    }

    /// The session's link to the server, as last published.
    pub fn link(&self, id: Uuid) -> Option<Link> {
        self.snapshot(id).map(|s| s.link)
    }

    /// The session's open transaction, as last published.
    pub fn txn(&self, id: Uuid) -> Option<&TxnInfo> {
        self.snapshot(id).and_then(|s| s.txn.as_ref())
    }

    /// Round trip of the session's last keep-alive ping (or of reaching
    /// the host when it connected): "Connected · 12 ms".
    pub fn latency(&self, id: Uuid) -> Option<Duration> {
        self.snapshot(id).and_then(|s| s.latency)
    }

    /// The session's current schema: the head of `search_path` (PostgreSQL),
    /// `DATABASE()` (MySQL) or `CURRENT_SCHEMA` (Oracle), once known. Read
    /// after connecting and after any statement that may change it.
    pub fn current_schema(&self, id: Uuid) -> Option<SharedString> {
        self.connection(id)?.current_schema().map(Into::into)
    }

    /// The exact statement switching the session to `schema` runs, for the
    /// menu to show before it is chosen: `SET search_path TO analytics,
    /// "$user", public` (the rest of the path is kept), ``USE `shop` ``,
    /// `ALTER SESSION SET CURRENT_SCHEMA = HR`. `None` without a session.
    pub fn schema_switch_sql(&self, id: Uuid, schema: &str) -> Option<String> {
        Some(self.connection(id)?.schema_switch_sql(schema))
    }

    /// Switches the session to `schema` with [`Self::schema_switch_sql`]
    /// (logged in the activity log, like errors); emits
    /// `SessionSchemaChanged` and `ActivityChanged` when done.
    pub fn set_current_schema(&mut self, id: Uuid, schema: SharedString, cx: &mut Context<Self>) {
        let Some(conn) = self.connection(id) else { return };
        let fut = on_tokio(cx, async move { conn.set_current_schema(&schema).await });
        cx.spawn(async move |this, cx| {
            let _ = fut.await;
            _ = this.update(cx, |this, cx| {
                // Announced even when the server kept the old schema, so the
                // menu shows what really happened.
                let current = this.connection(id).and_then(|c| c.current_schema());
                this.session_schemas.insert(id, current);
                cx.emit(ConnectionsEvent::SessionSchemaChanged(id));
                this.queue_activity(cx);
            });
        })
        .detach();
    }

    /// The schemas of the cached snapshot with their object counts, in the
    /// snapshot's order, for the location row's schema menu. The session's
    /// current schema is listed (with 0) even when it holds no tables. Empty
    /// until the explorer has loaded the schema.
    pub fn schema_names(&self, id: Uuid) -> Vec<(SharedString, usize)> {
        let mut out: Vec<(SharedString, usize)> = Vec::new();
        if let Some(snapshot) = self.schema(id) {
            for o in &snapshot.objects {
                match out.last_mut() {
                    Some((name, n)) if name.as_ref() == o.schema => *n += 1,
                    _ => out.push((o.schema.clone().into(), 1)),
                }
            }
        }
        if let Some(current) = self.current_schema(id)
            && !out.iter().any(|(name, _)| *name == current)
        {
            out.push((current, 0));
        }
        out
    }

    /// Announces sessions whose current schema changed since last announced.
    fn check_session_schemas(&mut self, cx: &mut Context<Self>) {
        let changed: Vec<(Uuid, Option<String>)> = self
            .sessions
            .iter()
            .filter_map(|(id, s)| match s {
                Session::Connected(c) => {
                    let current = c.current_schema();
                    (self.session_schemas.get(id) != Some(&current)).then_some((*id, current))
                }
                _ => None,
            })
            .collect();
        for (id, current) in changed {
            self.session_schemas.insert(id, current);
            cx.emit(ConnectionsEvent::SessionSchemaChanged(id));
        }
    }

    pub fn connection(&self, id: Uuid) -> Option<Arc<Connection>> {
        match self.sessions.get(&id) {
            Some(Session::Connected(c)) => Some(c.clone()),
            _ => None,
        }
    }

    pub fn active(&self) -> Option<Uuid> {
        self.active
    }

    /// The row limit from Preferences, for every fetch.
    pub fn row_limit(&self, cx: &App) -> usize {
        AppPrefs::global(cx).row_limit()
    }

    pub fn active_connection(&self) -> Option<Arc<Connection>> {
        self.active.and_then(|id| self.connection(id))
    }

    /// The cached schema of a connection, if someone has loaded it. Shared by the
    /// explorer, the ⌘K palette and editor completions.
    pub fn schema(&self, id: Uuid) -> Option<Arc<SchemaSnapshot>> {
        self.schemas.get(&id).cloned()
    }

    pub fn set_schema(&mut self, id: Uuid, snapshot: Arc<SchemaSnapshot>, cx: &mut Context<Self>) {
        self.schemas.insert(id, snapshot);
        cx.emit(ConnectionsEvent::SchemaChanged(id));
        cx.notify();
    }

    pub fn activity(&self) -> &ActivityLog {
        &self.log
    }

    /// Where saved passwords go: the system keychain, or the settings file.
    pub fn password_storage(&self) -> Option<jnana_db::store::PasswordStorage> {
        self.store.as_ref().map(|s| s.password_storage())
    }

    /// The query history shared by every connection, when the store is available.
    pub fn history(&self) -> Option<Arc<History>> {
        self.history.clone()
    }

    pub fn store_error(&self) -> Option<&SharedString> {
        self.store_error.as_ref()
    }

    /// Makes `id` the active connection, connecting it when it has no session.
    pub fn set_active(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.profile(id).is_none() {
            return;
        }
        if !self.hold.remove(&id) && !matches!(self.sessions.get(&id), Some(Session::Connected(_) | Session::Connecting)) {
            self.connect(id, cx);
        }
        if self.active != Some(id) {
            self.active = Some(id);
            cx.emit(ConnectionsEvent::ActiveChanged(Some(id)));
        }
        cx.notify();
    }

    /// Makes `id` the active connection without connecting it: its tab opens
    /// idle and connects when the user asks ("Save without connecting").
    pub fn activate_idle(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.profile(id).is_none() {
            return;
        }
        self.hold.insert(id);
        if self.active != Some(id) {
            self.active = Some(id);
            cx.emit(ConnectionsEvent::ActiveChanged(Some(id)));
        }
        cx.notify();
    }

    /// Hosts used recently, most recent first, with the saved connections on
    /// each (the Host field's suggestions).
    pub fn recent_hosts(&self) -> Vec<jnana_db::RecentHost> {
        let mut hosts: Vec<jnana_db::RecentHost> = self
            .store
            .as_ref()
            .and_then(|s| s.load_recent_hosts().ok())
            .map(|r| r.hosts().to_vec())
            .unwrap_or_default();
        // Saved connections whose host isn't listed yet come after.
        for p in &self.profiles {
            if p.host.is_empty() {
                continue;
            }
            let host = if p.port == p.engine.default_port() { p.host.clone() } else { format!("{}:{}", p.host, p.port) };
            match hosts.iter_mut().find(|h| h.host == host) {
                Some(h) => {
                    if !h.connections.contains(&p.display_name()) {
                        h.connections.push(p.display_name());
                    }
                }
                None => hosts.push(jnana_db::RecentHost { host, connections: vec![p.display_name()] }),
            }
        }
        hosts
    }

    /// Records that `profile` was saved or connected, for [`Self::recent_hosts`].
    pub fn note_recent_host(&self, profile: &ConnectionProfile) {
        if let Some(store) = &self.store {
            let _ = store.note_recent_host(profile);
        }
    }

    /// Switches the session to `schema` as soon as `id` is connected (now, if it is).
    pub fn switch_schema_when_connected(&mut self, id: Uuid, schema: SharedString, cx: &mut Context<Self>) {
        if self.connection(id).is_some() {
            self.set_current_schema(id, schema, cx);
        } else {
            self.pending_schema.insert(id, schema);
        }
    }

    /// Leaves no connection active, as when the last connection tab closes.
    pub fn clear_active(&mut self, cx: &mut Context<Self>) {
        if self.active.take().is_some() {
            cx.emit(ConnectionsEvent::ActiveChanged(None));
            cx.notify();
        }
    }

    /// Adds or replaces a profile and saves the list.
    pub fn save_profile(&mut self, profile: ConnectionProfile, cx: &mut Context<Self>) {
        match self.profiles.iter_mut().find(|p| p.id == profile.id) {
            Some(slot) => *slot = profile,
            None => self.profiles.push(profile),
        }
        self.persist();
        cx.emit(ConnectionsEvent::ProfilesChanged);
        cx.notify();
    }

    pub fn delete_profile(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.disconnect(id, cx);
        self.profiles.retain(|p| p.id != id);
        if self.active == Some(id) {
            self.active = self.profiles.first().map(|p| p.id);
            cx.emit(ConnectionsEvent::ActiveChanged(self.active));
        }
        self.persist();
        cx.emit(ConnectionsEvent::ProfilesChanged);
        cx.notify();
    }

    fn persist(&mut self) {
        if let Some(store) = &self.store {
            self.store_error = store
                .save_profiles(&self.profiles)
                .err()
                .map(|e| format!("Couldn’t save connections: {e:#}").into());
        }
    }

    /// Opens a session for the profile on the database runtime.
    pub fn connect(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(profile) = self.profile(id).cloned() else { return };
        if matches!(self.sessions.get(&id), Some(Session::Connecting)) {
            return;
        }
        self.sessions.insert(id, Session::Connecting);
        let log = self.log.clone();
        let history = self.history.clone();
        let task = cx.spawn(async move |this, cx| {
            let opened = on_tokio(cx, async move {
                let conn = Connection::open(profile, log).await?;
                // Every statement the user runs on this session is recorded.
                conn.set_history(history);
                anyhow::Ok(conn)
            })
            .await;
            _ = this.update(cx, |this, cx| {
                let status = match opened {
                    Ok(conn) => {
                        this.bridge(id, &conn, cx);
                        Session::Connected(conn)
                    }
                    Err(e) => Session::Failed(format!("{e:#}")),
                };
                let connected = matches!(status, Session::Connected(_));
                this.sessions.insert(id, status);
                this.tasks.remove(&id);
                if let Some(schema) = this.pending_schema.remove(&id)
                    && connected
                {
                    this.set_current_schema(id, schema, cx);
                }
                cx.emit(ConnectionsEvent::StatusChanged(id));
                // Opening logged its statements before the bridge listened.
                this.queue_activity(cx);
                cx.notify();
            });
        });
        self.tasks.insert(id, task);
        cx.emit(ConnectionsEvent::StatusChanged(id));
        cx.notify();
    }

    pub fn disconnect(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.tasks.remove(&id);
        self.session_schemas.remove(&id);
        let had_session = self.sessions.contains_key(&id);
        if self.schemas.remove(&id).is_some() {
            cx.emit(ConnectionsEvent::SchemaChanged(id));
        }
        let had_txn = self.projection.remove(id).is_some_and(|s| s.txn.is_some());
        if let Some(Session::Connected(conn)) = self.sessions.remove(&id) {
            // The bridge stays until the stream ends, so the session's last
            // word (`TxnRolledBack { SessionLost }`) still goes out.
            cx.spawn(async move |this, cx| {
                on_tokio(cx, async move { conn.close().await }).await;
                _ = this.update(cx, |this, cx| this.queue_activity(cx));
            })
            .detach();
        } else {
            self.bridges.remove(&id);
        }
        if had_session {
            cx.emit(ConnectionsEvent::StatusChanged(id));
        }
        if had_txn {
            cx.emit(ConnectionsEvent::TxnChanged(id));
        }
        cx.notify();
    }

    /// Starts the event bridge of `conn`, the session of `id`: one task
    /// reading `events()` in batches (everything waiting when it wakes)
    /// into the projection, until the stream ends. The first state is read
    /// at once, so the projection is never behind the status.
    fn bridge(&mut self, id: Uuid, conn: &Arc<Connection>, cx: &mut Context<Self>) {
        let mut events = conn.events();
        let mut first = Vec::new();
        while let Some(event) = events.try_recv() {
            first.push(event);
        }
        self.projection.remove(id);
        self.projection.apply(id, first, true);
        self.last_bridge += 1;
        let number = self.last_bridge;
        let task = cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                let mut batch = vec![event];
                while let Some(event) = events.try_recv() {
                    batch.push(event);
                }
                if this.update(cx, |this, cx| this.apply_session_events(id, batch, cx)).is_err() {
                    return;
                }
            }
            _ = this.update(cx, |this, _| {
                if this.bridges.get(&id).is_some_and(|(n, _)| *n == number) {
                    // Dropping our own handle once the future is done.
                    if let Some((_, task)) = this.bridges.remove(&id) {
                        task.detach();
                    }
                }
            });
        });
        self.bridges.insert(id, (number, task));
    }

    /// Applies a batch of `id`'s session events to the projection and
    /// announces what changed (see [`ConnectionsEvent`] for the order).
    /// A session that is no longer `id`'s (closing, replaced) only has its
    /// typed events announced.
    pub(crate) fn apply_session_events(&mut self, id: Uuid, events: Vec<SessionEvent>, cx: &mut Context<Self>) {
        let keep = self.has_live_session(id);
        let changes = self.projection.apply(id, events, keep);
        if changes.is_empty() {
            return;
        }
        if changes.status {
            cx.emit(ConnectionsEvent::StatusChanged(id));
        }
        if changes.txn && keep {
            cx.emit(ConnectionsEvent::TxnChanged(id));
        }
        for typed in changes.typed {
            cx.emit(match typed {
                Typed::TxnEnded(ending) => ConnectionsEvent::TxnEnded(id, ending),
                Typed::Ddl => ConnectionsEvent::DdlExecuted(id),
                Typed::Notice(notice) => ConnectionsEvent::SessionNotice(id, notice),
            });
        }
        if changes.activity {
            self.queue_activity(cx);
        }
        cx.notify();
    }

    fn has_live_session(&self, id: Uuid) -> bool {
        match self.sessions.get(&id) {
            Some(Session::Connected(_)) => true,
            #[cfg(any(test, feature = "test-support"))]
            Some(Session::Simulated) => true,
            _ => false,
        }
    }

    /// Announces `ActivityChanged` at the end of the frame, once for
    /// everything logged until then; also checks each session's current
    /// schema, which a statement may have changed.
    fn queue_activity(&mut self, cx: &mut Context<Self>) {
        if self.activity_flush.is_some() {
            return;
        }
        self.activity_flush = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ACTIVITY_FRAME).await;
            _ = this.update(cx, |this, cx| {
                this.activity_flush = None;
                this.check_session_schemas(cx);
                cx.emit(ConnectionsEvent::ActivityChanged);
                cx.notify();
            });
        }));
    }

    /// Does nothing: the sessions publish what they do (see
    /// [`ConnectionsEvent`]). Kept until each crate removes its calls.
    pub fn notify_activity(&mut self, _cx: &mut Context<Self>) {}

    /// Whether the session was found lost ("Connection lost"), as last
    /// published. Its status stays `Connected` until a reconnect replaces it.
    pub fn is_lost(&self, id: Uuid) -> bool {
        self.has_live_session(id) && self.link(id) == Some(Link::Lost)
    }

    /// Opens a fresh session for a lost (or any) connection, keeping the same
    /// connection object so open tabs keep working.
    pub fn reconnect(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(Session::Connected(conn)) = self.sessions.get(&id) else {
            self.connect(id, cx);
            return;
        };
        // Already reconnecting: the session says so as soon as it starts.
        if self.link(id) == Some(Link::Reconnecting) {
            return;
        }
        let conn = conn.clone();
        let fut = on_tokio(cx, async move { conn.reconnect().await.map_err(|e| format!("{e:#}")) });
        cx.spawn(async move |this, cx| {
            let result = fut.await;
            _ = this.update(cx, |this, cx| {
                // Success arrives as session events; a failure ends the
                // session as the user sees it.
                if let Err(e) = result {
                    let had_txn = this.projection.remove(id).is_some_and(|s| s.txn.is_some());
                    this.sessions.insert(id, Session::Failed(e));
                    cx.emit(ConnectionsEvent::StatusChanged(id));
                    if had_txn {
                        cx.emit(ConnectionsEvent::TxnChanged(id));
                    }
                }
                this.queue_activity(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens a short-lived session to check a profile, without saving it.
    /// Resolves to the time it took and the server version.
    pub fn test_profile(
        &self,
        profile: ConnectionProfile,
        cx: &App,
    ) -> impl std::future::Future<Output = Result<(std::time::Duration, String), String>> + 'static {
        let log = self.log.clone();
        on_tokio(cx, async move {
            let started = std::time::Instant::now();
            let conn = Connection::open(profile, log).await.map_err(|e| format!("{e:#}"))?;
            let elapsed = started.elapsed();
            let version = conn.info.version.clone();
            conn.close().await;
            Ok((elapsed, version))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::TestAppContext;
    use jnana_db::{Link, SessionEvent, SessionSnapshot};

    use super::*;

    fn snap(rev: u64, link: Link) -> SessionSnapshot {
        SessionSnapshot { rev, link, txn: None, running: None, latency: None }
    }

    /// A simulated session's events, the announcements they make and the
    /// status read back.
    fn setup(cx: &mut TestAppContext) -> (Entity<Connections>, Uuid, Rc<RefCell<Vec<ConnectionsEvent>>>) {
        let entity = cx.update(|cx| install(cx, None, false));
        let id = Uuid::new_v4();
        let seen: Rc<RefCell<Vec<ConnectionsEvent>>> = Rc::default();
        let log = seen.clone();
        cx.update(|cx| {
            cx.subscribe(&entity, move |_, e: &ConnectionsEvent, _| log.borrow_mut().push(e.clone())).detach();
            entity.update(cx, |c, cx| c.simulate_session(id, cx));
        });
        seen.borrow_mut().clear();
        (entity, id, seen)
    }

    fn push(cx: &mut TestAppContext, entity: &Entity<Connections>, id: Uuid, events: Vec<SessionEvent>) {
        cx.update(|cx| entity.update(cx, |c, cx| c.push_session_events(id, events, cx)));
    }

    #[gpui_kit::test]
    fn status_and_loss_read_the_projection(cx: &mut TestAppContext) {
        let (entity, id, seen) = setup(cx);
        push(cx, &entity, id, vec![SessionEvent::State(snap(0, Link::Connected))]);
        assert_eq!(*seen.borrow(), vec![ConnectionsEvent::StatusChanged(id)]);
        cx.update(|cx| {
            let c = entity.read(cx);
            assert_eq!(c.status(id), ConnStatus::Connected);
            assert!(!c.is_lost(id));
        });
        seen.borrow_mut().clear();
        push(cx, &entity, id, vec![SessionEvent::State(snap(1, Link::Lost))]);
        assert_eq!(*seen.borrow(), vec![ConnectionsEvent::StatusChanged(id)]);
        cx.update(|cx| assert!(entity.read(cx).is_lost(id)));
        push(cx, &entity, id, vec![SessionEvent::State(snap(2, Link::Reconnecting))]);
        cx.update(|cx| assert_eq!(entity.read(cx).status(id), ConnStatus::Connecting));
        // Disconnecting forgets it.
        cx.update(|cx| entity.update(cx, |c, cx| c.disconnect(id, cx)));
        cx.update(|cx| {
            let c = entity.read(cx);
            assert_eq!(c.status(id), ConnStatus::Idle);
            assert!(c.snapshot(id).is_none() && !c.is_lost(id));
        });
    }

    #[gpui_kit::test]
    fn state_comes_before_typed_events(cx: &mut TestAppContext) {
        let (entity, id, seen) = setup(cx);
        push(
            cx,
            &entity,
            id,
            vec![
                SessionEvent::Reconnected { statement: Some("SELECT 1".into()), lost_txn: None },
                SessionEvent::DdlExecuted { statement: "CREATE TABLE t (a int)".into() },
                SessionEvent::State(snap(0, Link::Connected)),
            ],
        );
        assert_eq!(
            *seen.borrow(),
            vec![
                ConnectionsEvent::StatusChanged(id),
                ConnectionsEvent::SessionNotice(
                    id,
                    SessionNotice::Reconnected { statement: Some("SELECT 1".into()), lost_txn: None }
                ),
                ConnectionsEvent::DdlExecuted(id),
            ]
        );
    }

    #[gpui_kit::test]
    fn activity_is_announced_once_per_frame(cx: &mut TestAppContext) {
        let (entity, id, seen) = setup(cx);
        for seq in 0..5 {
            push(cx, &entity, id, vec![SessionEvent::LogAppended { seq }]);
        }
        cx.run_until_parked();
        assert!(seen.borrow().is_empty(), "{:?}", seen.borrow());
        cx.executor().advance_clock(ACTIVITY_FRAME);
        cx.run_until_parked();
        assert_eq!(*seen.borrow(), vec![ConnectionsEvent::ActivityChanged]);
        // A later entry: another one.
        push(cx, &entity, id, vec![SessionEvent::LogAppended { seq: 9 }]);
        cx.executor().advance_clock(ACTIVITY_FRAME);
        cx.run_until_parked();
        assert_eq!(seen.borrow().len(), 2);
        // notify_activity no longer announces anything.
        cx.update(|cx| entity.update(cx, |c, cx| c.notify_activity(cx)));
        cx.executor().advance_clock(ACTIVITY_FRAME);
        cx.run_until_parked();
        assert_eq!(seen.borrow().len(), 2);
    }
}
