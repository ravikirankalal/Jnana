use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, EventEmitter, Global, SharedString, Task};
use jnana_db::{
    ActivityLog, Capabilities, Connection, ConnectionEvent, ConnectionProfile, History, Link, SchemaSnapshot, ServerInfo,
    SessionId, SessionSnapshot, Store, TxnInfo, UserSession,
};
use jnana_ui::{AppPrefs, on_tokio};
use uuid::Uuid;

use crate::projection::{Projection, SessionKey, SessionNotice, TxnEnding, Typed};
use crate::sessions::{AttachError, LeaveError, Plan, SessionSlot, TabRole, plan_attach};

/// The tab count of a session no tab may take now (see `slots`): never the
/// least busy.
const TAKEN: usize = usize::MAX / 2;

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
    /// closed, any session's `link`, `running` or `latency`, a session opened
    /// or closed, or the capabilities changed.
    StatusChanged(Uuid),
    /// A session opened or closed, or a tab's attachment (a group) changed.
    SessionsChanged(Uuid),
    ActiveChanged(Option<Uuid>),
    /// New entries may be in the activity log. At most one per frame.
    ActivityChanged,
    /// The cached schema of a connection was replaced.
    SchemaChanged(Uuid),
    /// The session's current schema (or database) changed.
    SessionSchemaChanged(Uuid),
    /// A session's transaction opened, changed (a write, a new deadline)
    /// or ended: read [`Connections::txn`].
    TxnChanged(SessionKey),
    /// How a transaction ended (after its `TxnChanged`).
    TxnEnded(SessionKey, TxnEnding),
    /// The user's DDL succeeded on a session (the schema cache is per
    /// connection).
    DdlExecuted(Uuid),
    /// Jnana's own recovery after a loss: for the tab of that session that
    /// last ran, or its front tab.
    SessionNotice(SessionKey, SessionNotice),
}

/// Where a reader's metadata comes from: the connection's metadata lane, or
/// in headless tests a lane without a server ([`Connections::simulate_metadata`]).
#[derive(Clone)]
pub enum MetaSource {
    Live(Arc<Connection>),
    #[cfg(any(test, feature = "test-support"))]
    Fake(Arc<jnana_db::FakeMeta>),
}

impl MetaSource {
    pub fn table_details_part(
        &self,
        schema: &str,
        name: &str,
        kind: jnana_db::ObjectKind,
        part: jnana_db::DetailsPart,
        r: jnana_db::MetaRequest,
    ) -> jnana_db::MetaTicket<Arc<jnana_db::PartialDetails>> {
        match self {
            MetaSource::Live(c) => c.table_details_part(schema, name, kind, part, r),
            #[cfg(any(test, feature = "test-support"))]
            MetaSource::Fake(f) => f.table_details_part(schema, name, kind, part, r),
        }
    }

    pub fn list_columns(&self, schema: &str, table: &str, r: jnana_db::MetaRequest) -> jnana_db::MetaTicket<Arc<Vec<jnana_db::ColumnInfo>>> {
        match self {
            MetaSource::Live(c) => c.list_columns(schema, table, r),
            #[cfg(any(test, feature = "test-support"))]
            MetaSource::Fake(f) => f.list_columns(schema, table, r),
        }
    }
}

/// One open session of a connection, for the session list and pickers.
#[derive(Debug, Clone)]
pub struct SessionView {
    pub key: SessionKey,
    pub info: ServerInfo,
    /// As last published (none before its first state).
    pub state: Option<SessionSnapshot>,
    /// Tabs attached to it, in attach order.
    pub tabs: Vec<EntityId>,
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
    session_schemas: HashMap<SessionKey, Option<String>>,
    /// The session each tab uses, in attach order (see [`crate::sessions`]).
    attachments: Vec<(EntityId, SessionKey)>,
    /// Sessions being opened for tabs, per connection.
    opening: HashMap<Uuid, usize>,
    /// Per tab, the open under way for it (its number): a tab that closed or
    /// moved meanwhile no longer owns what it opens.
    pending: HashMap<EntityId, u64>,
    last_pending: u64,
    /// Sessions being closed: no tab takes them.
    closing: std::collections::HashSet<SessionKey>,
    /// Simulated connections' metadata lanes (headless tests).
    #[cfg(any(test, feature = "test-support"))]
    fake_meta: HashMap<Uuid, Arc<jnana_db::FakeMeta>>,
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
        attachments: Vec::new(),
        opening: HashMap::new(),
        pending: HashMap::new(),
        last_pending: 0,
        closing: std::collections::HashSet::new(),
        #[cfg(any(test, feature = "test-support"))]
        fake_meta: HashMap::new(),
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

    /// For headless tests: `id` gets a connection without a server, with
    /// S1 open, whose events come from [`Self::push_session_events`] and
    /// [`Self::push_connection_events`]. Its session limit is the profile's
    /// (1 without a profile).
    #[cfg(any(test, feature = "test-support"))]
    pub fn simulate_session(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.bridges.remove(&id);
        self.projection.remove(id);
        self.sessions.insert(id, Session::Simulated);
        let limit = self.profile(id).map_or(1, |p| p.session_limit());
        let engine = self.profile(id).map_or(jnana_db::Engine::Postgres, |p| p.engine).capabilities();
        let caps = Capabilities { engine, cancel: jnana_db::CancelPath::ControlSession, session_limit: limit };
        self.projection.apply(
            id,
            vec![ConnectionEvent::Capabilities(caps), ConnectionEvent::SessionOpened { session: SessionId::FIRST, info: ServerInfo::default() }],
            true,
        );
        cx.emit(ConnectionsEvent::StatusChanged(id));
        cx.notify();
    }

    /// For headless tests: simulated connection `id` gets a metadata lane
    /// without a server, whose reads answer only when released.
    #[cfg(any(test, feature = "test-support"))]
    pub fn simulate_metadata(&mut self, id: Uuid) -> Arc<jnana_db::FakeMeta> {
        self.fake_meta.entry(id).or_insert_with(|| Arc::new(jnana_db::FakeMeta::new())).clone()
    }

    /// Where `id`'s metadata reads go: its metadata lane while connected.
    pub fn metadata(&self, id: Uuid) -> Option<MetaSource> {
        if let Some(c) = self.connection(id) {
            return Some(MetaSource::Live(c));
        }
        #[cfg(any(test, feature = "test-support"))]
        if let Some(f) = self.fake_meta.get(&id) {
            return Some(MetaSource::Fake(f.clone()));
        }
        None
    }

    /// For headless tests: what a connection's S1 would deliver, as one batch.
    #[cfg(any(test, feature = "test-support"))]
    pub fn push_session_events(&mut self, id: Uuid, events: Vec<jnana_db::SessionEvent>, cx: &mut Context<Self>) {
        self.push_events_of(SessionKey::first(id), events, cx);
    }

    /// For headless tests: what session `key` would deliver, as one batch.
    #[cfg(any(test, feature = "test-support"))]
    pub fn push_events_of(&mut self, key: SessionKey, events: Vec<jnana_db::SessionEvent>, cx: &mut Context<Self>) {
        let events = events.into_iter().map(|event| ConnectionEvent::Session { session: key.session, event }).collect();
        self.apply_events(key.connection, events, cx);
    }

    /// For headless tests: what the connection's event stream would
    /// deliver, as one batch (sessions opening and closing, capabilities).
    #[cfg(any(test, feature = "test-support"))]
    pub fn push_connection_events(&mut self, id: Uuid, events: Vec<ConnectionEvent>, cx: &mut Context<Self>) {
        self.apply_events(id, events, cx);
    }

    /// A session's state as last published (none before it opens).
    pub fn snapshot(&self, key: SessionKey) -> Option<&SessionSnapshot> {
        self.projection.get(key)
    }

    /// The connection's link: the worst of its open sessions (`Lost` >
    /// `Reconnecting` > `Connected`), for the dot, the tab and the sidebar.
    pub fn link(&self, id: Uuid) -> Option<Link> {
        self.projection.link(id)
    }

    /// A session's open transaction, as last published.
    pub fn txn(&self, key: SessionKey) -> Option<&TxnInfo> {
        self.snapshot(key).and_then(|s| s.txn.as_ref())
    }

    /// Whether any session of the connection has an open transaction.
    pub fn any_txn(&self, id: Uuid) -> bool {
        self.projection.connection(id).is_some_and(|c| c.sessions.values().any(|(s, _)| s.as_ref().is_some_and(|s| s.txn.is_some())))
    }

    /// A session's server details (pid / thread / SID,serial), as opened.
    pub fn server_info(&self, key: SessionKey) -> Option<&ServerInfo> {
        self.projection.info(key)
    }

    /// Round trip of a session's last keep-alive ping (or of reaching the
    /// host when it connected): "Connected · 12 ms".
    pub fn latency(&self, key: SessionKey) -> Option<Duration> {
        self.snapshot(key).and_then(|s| s.latency)
    }

    /// What the connection can do (cancel path, session limit), as published.
    pub fn capabilities(&self, id: Uuid) -> Option<&Capabilities> {
        self.projection.connection(id)?.capabilities.as_ref()
    }

    /// Sessions the connection may hold: as published once connected, else
    /// the profile's.
    pub fn session_limit(&self, id: Uuid) -> u8 {
        self.capabilities(id).map(|c| c.session_limit).or_else(|| self.profile(id).map(|p| p.session_limit())).unwrap_or(1)
    }

    /// The open sessions of `id`, by id, with their tabs.
    pub fn sessions(&self, id: Uuid) -> Vec<SessionView> {
        let Some(c) = self.projection.connection(id) else { return Vec::new() };
        c.sessions
            .iter()
            .map(|(sid, (state, info))| {
                let key = SessionKey::new(id, *sid);
                SessionView { key, info: info.clone(), state: state.clone(), tabs: self.tabs_of(key) }
            })
            .collect()
    }

    /// The server session `key`, to run on (none for a simulated connection).
    pub fn user_session(&self, key: SessionKey) -> Option<Arc<UserSession>> {
        self.connection(key.connection)?.session(key.session)
    }

    /// A session's current schema: the head of `search_path` (PostgreSQL),
    /// `DATABASE()` (MySQL) or `CURRENT_SCHEMA` (Oracle), once known. Read
    /// after connecting and after any statement that may change it.
    pub fn current_schema(&self, key: SessionKey) -> Option<SharedString> {
        self.user_session(key)?.current_schema().map(Into::into)
    }

    /// The exact statement switching session `key` to `schema` runs, for
    /// the menu to show before it is chosen. `None` without a session.
    pub fn schema_switch_sql(&self, key: SessionKey, schema: &str) -> Option<String> {
        Some(self.user_session(key)?.schema_switch_sql(schema))
    }

    /// Switches session `key` to `schema` with [`Self::schema_switch_sql`]
    /// (logged in the activity log, like errors); emits
    /// `SessionSchemaChanged` and `ActivityChanged` when done.
    pub fn set_current_schema(&mut self, key: SessionKey, schema: SharedString, cx: &mut Context<Self>) {
        let Some(user) = self.user_session(key) else { return };
        let fut = on_tokio(cx, async move { user.set_current_schema(&schema).await });
        cx.spawn(async move |this, cx| {
            let _ = fut.await;
            _ = this.update(cx, |this, cx| {
                // Announced even when the server kept the old schema, so the
                // menu shows what really happened.
                let current = this.user_session(key).and_then(|u| u.current_schema());
                this.session_schemas.insert(key, current);
                cx.emit(ConnectionsEvent::SessionSchemaChanged(key.connection));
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
        if let Some(current) = self.current_schema(SessionKey::first(id))
            && !out.iter().any(|(name, _)| *name == current)
        {
            out.push((current, 0));
        }
        out
    }

    /// Announces sessions whose current schema changed since last announced.
    fn check_session_schemas(&mut self, cx: &mut Context<Self>) {
        let mut changed: Vec<(SessionKey, Option<String>)> = Vec::new();
        for (id, s) in &self.sessions {
            if let Session::Connected(c) = s {
                for user in c.sessions() {
                    let key = SessionKey::new(*id, user.id);
                    let current = user.current_schema();
                    if self.session_schemas.get(&key) != Some(&current) {
                        changed.push((key, current));
                    }
                }
            }
        }
        let mut announced: Vec<Uuid> = Vec::new();
        for (key, current) in changed {
            self.session_schemas.insert(key, current);
            if !announced.contains(&key.connection) {
                announced.push(key.connection);
                cx.emit(ConnectionsEvent::SessionSchemaChanged(key.connection));
            }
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
            self.set_current_schema(SessionKey::first(id), schema, cx);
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
                    this.set_current_schema(SessionKey::first(id), schema, cx);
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
        self.session_schemas.retain(|k, _| k.connection != id);
        let had_session = self.sessions.contains_key(&id);
        if self.schemas.remove(&id).is_some() {
            cx.emit(ConnectionsEvent::SchemaChanged(id));
        }
        let with_txn = self.projection.remove(id);
        let had_tabs = self.attachments.iter().any(|(_, k)| k.connection == id);
        self.attachments.retain(|(_, k)| k.connection != id);
        self.opening.remove(&id);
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
        if had_session || had_tabs {
            cx.emit(ConnectionsEvent::SessionsChanged(id));
        }
        for session in with_txn {
            cx.emit(ConnectionsEvent::TxnChanged(SessionKey::new(id, session)));
        }
        cx.notify();
    }

    /// Starts the event bridge of `conn`, the connection of `id`: one task
    /// reading `events()` (capabilities, sessions opening and closing, and
    /// every session's events, merged) in batches into the projection,
    /// until the stream ends. The first states are read at once, so the
    /// projection is never behind the status.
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
                if this.update(cx, |this, cx| this.apply_events(id, batch, cx)).is_err() {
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

    /// Applies a batch of `id`'s events to the projection and announces
    /// what changed (see [`ConnectionsEvent`] for the order). A connection
    /// that is no longer `id`'s (closing, replaced) only has its typed
    /// events announced.
    pub(crate) fn apply_events(&mut self, id: Uuid, events: Vec<ConnectionEvent>, cx: &mut Context<Self>) {
        let keep = self.has_live_session(id);
        let changes = self.projection.apply(id, events, keep);
        if changes.is_empty() {
            return;
        }
        if changes.sessions {
            // Tabs of a closed session attach again on their next run.
            let open: Vec<SessionId> =
                self.projection.connection(id).map(|c| c.sessions.keys().copied().collect()).unwrap_or_default();
            self.attachments.retain(|(_, k)| k.connection != id || open.contains(&k.session));
        }
        if changes.status {
            cx.emit(ConnectionsEvent::StatusChanged(id));
        }
        if changes.sessions {
            cx.emit(ConnectionsEvent::SessionsChanged(id));
        }
        for session in changes.txn {
            cx.emit(ConnectionsEvent::TxnChanged(SessionKey::new(id, session)));
        }
        for (session, typed) in changes.typed {
            let key = SessionKey::new(id, session);
            cx.emit(match typed {
                Typed::TxnEnded(ending) => ConnectionsEvent::TxnEnded(key, ending),
                Typed::Ddl => ConnectionsEvent::DdlExecuted(id),
                Typed::Notice(notice) => ConnectionsEvent::SessionNotice(key, notice),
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

    /// Whether the session was found lost ("Session lost"), as last
    /// published. Its status stays `Connected` until a reconnect replaces it.
    pub fn is_lost(&self, id: Uuid) -> bool {
        self.has_live_session(id) && self.link(id) == Some(Link::Lost)
    }

    /// Reconnects every lost session of the connection (the status bar's
    /// Reconnect), keeping the same connection object so open tabs keep
    /// working; connects one that has no connection.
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
        let started_on = conn.clone();
        let fut = on_tokio(cx, async move { conn.reconnect_lost().await.map_err(|e| format!("{e:#}")) });
        cx.spawn(async move |this, cx| {
            let result = fut.await;
            _ = this.update(cx, |this, cx| {
                // Success arrives as session events; a failure ends the
                // session as the user sees it, unless it is no longer `id`'s
                // session (disconnected and connected again meanwhile).
                let current = matches!(this.sessions.get(&id), Some(Session::Connected(c)) if Arc::ptr_eq(c, &started_on));
                // A session that could not come back stays lost (Reconnect
                // again); the connection fails only when none is left alive.
                let any_alive = this.sessions(id).iter().any(|v| v.state.as_ref().is_some_and(|s| s.link == jnana_db::Link::Connected));
                if let Err(e) = result
                    && current
                    && !any_alive
                {
                    let with_txn = this.projection.remove(id);
                    this.attachments.retain(|(_, k)| k.connection != id);
                    this.sessions.insert(id, Session::Failed(e));
                    cx.emit(ConnectionsEvent::StatusChanged(id));
                    cx.emit(ConnectionsEvent::SessionsChanged(id));
                    for session in with_txn {
                        cx.emit(ConnectionsEvent::TxnChanged(SessionKey::new(id, session)));
                    }
                }
                this.queue_activity(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // -----------------------------------------------------------------------
    // Tabs and sessions (see `crate::sessions`)
    // -----------------------------------------------------------------------

    /// The session `tab` uses, once attached.
    pub fn session_of(&self, tab: EntityId) -> Option<SessionKey> {
        self.attachments.iter().find(|(t, _)| *t == tab).map(|(_, k)| *k)
    }

    /// The tabs attached to `key`, in attach order.
    pub fn tabs_of(&self, key: SessionKey) -> Vec<EntityId> {
        self.attachments.iter().filter(|(_, k)| *k == key).map(|(t, _)| *t).collect()
    }

    /// The sessions as attach plans with them. One no tab may take now
    /// counts as [`TAKEN`]: closing, or empty while an open is under way
    /// (it may be the one opened, which belongs to the tab that asked).
    fn slots(&self, id: Uuid) -> Vec<SessionSlot> {
        let opening = self.opening.get(&id).copied().unwrap_or(0) > 0;
        self.sessions(id)
            .into_iter()
            .map(|v| SessionSlot {
                id: v.key.session,
                tabs: if self.closing.contains(&v.key) || (opening && v.tabs.is_empty()) { TAKEN } else { v.tabs.len() },
                txn_open: v.state.as_ref().is_some_and(|s| s.txn.is_some()),
            })
            .collect()
    }

    /// Attaches `tab` to a session of `connection` (see [`plan_attach`]):
    /// its own when it has one there, an empty one, a new one under the
    /// limit, or at the limit `Err(Choose)` for query and file tabs (the
    /// picker), or the least busy session for table and restored tabs.
    pub fn attach(&mut self, tab: EntityId, connection: Uuid, role: TabRole, cx: &mut Context<Self>) -> Task<Result<SessionKey, AttachError>> {
        if let Some(k) = self.session_of(tab) {
            if k.connection == connection && self.projection.info(k).is_some() {
                return Task::ready(Ok(k));
            }
            self.detach(tab, cx);
        }
        if !self.has_live_session(connection) {
            return Task::ready(Err(AttachError::NotConnected));
        }
        let mut slots = self.slots(connection);
        // Sessions being opened count against the limit, never joinable.
        for n in 0..self.opening.get(&connection).copied().unwrap_or(0) {
            slots.push(SessionSlot { id: SessionId::new(200u8.saturating_add(n as u8)), tabs: TAKEN, txn_open: false });
        }
        match plan_attach(&slots, self.session_limit(connection), role) {
            Plan::Use(s) | Plan::AutoJoin(s) => Task::ready(Ok(self.set_attachment(tab, SessionKey::new(connection, s), cx))),
            Plan::Ask => Task::ready(Err(AttachError::Choose)),
            Plan::Open => self.open_for(tab, connection, cx),
        }
    }

    fn set_attachment(&mut self, tab: EntityId, key: SessionKey, cx: &mut Context<Self>) -> SessionKey {
        // Placed now: an open still under way for it no longer owns it.
        self.pending.remove(&tab);
        self.attachments.retain(|(t, _)| *t != tab);
        self.attachments.push((tab, key));
        cx.emit(ConnectionsEvent::SessionsChanged(key.connection));
        cx.notify();
        key
    }

    /// Opens a session for `tab`. A simulated connection opens the next id
    /// at once.
    fn open_for(&mut self, tab: EntityId, connection: Uuid, cx: &mut Context<Self>) -> Task<Result<SessionKey, AttachError>> {
        #[cfg(any(test, feature = "test-support"))]
        if matches!(self.sessions.get(&connection), Some(Session::Simulated)) {
            let open: Vec<SessionId> = self.slots(connection).iter().map(|s| s.id).collect();
            let next = (1..=self.session_limit(connection)).map(SessionId::new).find(|s| !open.contains(s)).unwrap_or(SessionId::FIRST);
            let snap = SessionSnapshot {
                rev: 0,
                link: Link::Connected,
                txn: None,
                running: None,
                latency: None,
                epoch: jnana_db::Epoch::FIRST,
                not_restored: vec![],
            };
            self.apply_events(
                connection,
                vec![
                    ConnectionEvent::SessionOpened { session: next, info: ServerInfo::default() },
                    ConnectionEvent::Session { session: next, event: jnana_db::SessionEvent::State(snap) },
                ],
                cx,
            );
            return Task::ready(Ok(self.set_attachment(tab, SessionKey::new(connection, next), cx)));
        }
        let Some(conn) = self.connection(connection) else { return Task::ready(Err(AttachError::NotConnected)) };
        *self.opening.entry(connection).or_default() += 1;
        self.last_pending += 1;
        let ticket = self.last_pending;
        self.pending.insert(tab, ticket);
        let started_on = conn.clone();
        let opened = on_tokio(cx, async move { conn.open_session().await });
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            this.update(cx, |this, cx| {
                if let Some(n) = this.opening.get_mut(&connection) {
                    *n = n.saturating_sub(1);
                }
                let owned = this.pending.get(&tab) == Some(&ticket);
                if owned {
                    this.pending.remove(&tab);
                }
                let current = matches!(this.sessions.get(&connection), Some(Session::Connected(c)) if Arc::ptr_eq(c, &started_on));
                // Opened for a tab that left, or on a connection since
                // replaced: closed again, never shown.
                if !owned || !current {
                    if let Ok(user) = opened {
                        let id = user.id;
                        drop(user);
                        cx.spawn(async move |_, cx| on_tokio(cx, async move { started_on.close_session(id).await }).await).detach();
                    }
                    return Err(AttachError::NotConnected);
                }
                match opened {
                    Ok(user) => {
                        // Known before its events arrive, so the next tab
                        // plans with it.
                        this.projection.apply(
                            connection,
                            vec![ConnectionEvent::SessionOpened { session: user.id, info: user.server_info() }],
                            this.has_live_session(connection),
                        );
                        Ok(this.set_attachment(tab, SessionKey::new(connection, user.id), cx))
                    }
                    // Another tab took the last one meanwhile: join the least busy.
                    Err(jnana_db::OpenSessionError::Limit { .. }) => {
                        let slots = this.slots(connection);
                        let s = crate::sessions::auto_join(&slots).unwrap_or(SessionId::FIRST);
                        Ok(this.set_attachment(tab, SessionKey::new(connection, s), cx))
                    }
                    Err(jnana_db::OpenSessionError::Connect(e)) => Err(AttachError::Open(e.to_string())),
                    Err(jnana_db::OpenSessionError::Closed) => Err(AttachError::NotConnected),
                }
            })
            .unwrap_or(Err(AttachError::NotConnected))
        })
    }

    /// Moves `tab` onto session `key`, explicitly (the join picker, Share).
    /// The session it leaves closes when no tab is left on it (not S1).
    pub fn join(&mut self, tab: EntityId, key: SessionKey, cx: &mut Context<Self>) {
        let old = self.session_of(tab);
        self.set_attachment(tab, key, cx);
        if let Some(old) = old
            && old != key
        {
            self.close_if_unused(old, cx);
        }
    }

    /// Moves `tab` out of its group onto a fresh session. `Err(AtLimit)`
    /// when all sessions are in use.
    pub fn leave_group(&mut self, tab: EntityId, cx: &mut Context<Self>) -> Result<(), LeaveError> {
        let Some(key) = self.session_of(tab) else { return Err(LeaveError::NotGrouped) };
        if self.tabs_of(key).len() < 2 {
            return Err(LeaveError::NotGrouped);
        }
        let limit = self.session_limit(key.connection);
        let open = self.slots(key.connection).len() + self.opening.get(&key.connection).copied().unwrap_or(0);
        if let Some(empty) = self.slots(key.connection).iter().find(|s| s.tabs == 0 && !s.txn_open) {
            self.set_attachment(tab, SessionKey::new(key.connection, empty.id), cx);
            return Ok(());
        }
        if open >= limit as usize {
            return Err(LeaveError::AtLimit { limit });
        }
        // The tab stays in its group until the new session is open: a failed
        // open leaves it where it was.
        self.open_for(tab, key.connection, cx).detach();
        Ok(())
    }

    /// `tab` closed or moved to another connection: it leaves its session,
    /// which closes when it was the last tab on it (never S1).
    pub fn detach(&mut self, tab: EntityId, cx: &mut Context<Self>) {
        self.pending.remove(&tab);
        let Some(key) = self.session_of(tab) else { return };
        self.attachments.retain(|(t, _)| *t != tab);
        cx.emit(ConnectionsEvent::SessionsChanged(key.connection));
        self.close_if_unused(key, cx);
        cx.notify();
    }

    fn close_if_unused(&mut self, key: SessionKey, cx: &mut Context<Self>) {
        if key.session == SessionId::FIRST || !self.tabs_of(key).is_empty() {
            return;
        }
        #[cfg(any(test, feature = "test-support"))]
        if matches!(self.sessions.get(&key.connection), Some(Session::Simulated)) {
            self.apply_events(key.connection, vec![ConnectionEvent::SessionClosed { session: key.session }], cx);
            return;
        }
        let Some(conn) = self.connection(key.connection) else { return };
        self.closing.insert(key);
        cx.spawn(async move |this, cx| {
            on_tokio(cx, async move { conn.close_session(key.session).await }).await;
            _ = this.update(cx, |this, cx| {
                this.closing.remove(&key);
                this.queue_activity(cx);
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
        SessionSnapshot { rev, link, txn: None, running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![] }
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
            assert!(c.snapshot(SessionKey::first(id)).is_none() && !c.is_lost(id));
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
                SessionEvent::Reconnected { epoch: jnana_db::Epoch::for_test(2), not_restored: vec![] },
                SessionEvent::DdlExecuted { statement: "CREATE TABLE t (a int)".into() },
                SessionEvent::State(snap(0, Link::Connected)),
            ],
        );
        assert_eq!(
            *seen.borrow(),
            vec![
                ConnectionsEvent::StatusChanged(id),
                ConnectionsEvent::SessionNotice(
                    SessionKey::first(id),
                    SessionNotice::Reconnected { epoch: jnana_db::Epoch::for_test(2), not_restored: vec![] }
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
    }
}
