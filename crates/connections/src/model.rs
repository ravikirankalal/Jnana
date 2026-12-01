use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global, SharedString, Task};
use jnana_db::{ActivityLog, Connection, ConnectionProfile, History, SchemaSnapshot, Store};
use jnana_ui::{AppPrefs, on_tokio};
use uuid::Uuid;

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionsEvent {
    ProfilesChanged,
    StatusChanged(Uuid),
    ActiveChanged(Option<Uuid>),
    /// New entries may be in the activity log.
    ActivityChanged,
    /// The cached schema of a connection was replaced.
    SchemaChanged(Uuid),
    /// The session's current schema (or database) changed.
    SessionSchemaChanged(Uuid),
}

/// The application's connections. One entity, stored as a global.
pub struct Connections {
    profiles: Vec<ConnectionProfile>,
    sessions: HashMap<Uuid, Session>,
    schemas: HashMap<Uuid, Arc<SchemaSnapshot>>,
    /// Sessions already reported as lost, so the change is announced once.
    lost: std::collections::HashSet<Uuid>,
    reconnecting: std::collections::HashSet<Uuid>,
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
        lost: Default::default(),
        reconnecting: Default::default(),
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

    pub fn status(&self, id: Uuid) -> ConnStatus {
        if self.reconnecting.contains(&id) {
            return ConnStatus::Connecting;
        }
        match self.sessions.get(&id) {
            None => ConnStatus::Idle,
            Some(Session::Connecting) => ConnStatus::Connecting,
            Some(Session::Connected(_)) => ConnStatus::Connected,
            Some(Session::Failed(e)) => ConnStatus::Failed(e.clone()),
        }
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
                this.notify_activity(cx);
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
                    Ok(conn) => Session::Connected(conn),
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
                this.check_session_schemas(cx);
                cx.emit(ConnectionsEvent::ActivityChanged);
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
        if let Some(Session::Connected(conn)) = self.sessions.remove(&id) {
            cx.spawn(async move |this, cx| {
                on_tokio(cx, async move { conn.close().await }).await;
                _ = this.update(cx, |_, cx| cx.emit(ConnectionsEvent::ActivityChanged));
            })
            .detach();
        }
        if had_session {
            cx.emit(ConnectionsEvent::StatusChanged(id));
        }
        cx.notify();
    }

    /// Tells observers that statements were sent; call after any database work.
    /// Also notices sessions the server dropped and announces them once.
    pub fn notify_activity(&mut self, cx: &mut Context<Self>) {
        let newly_lost: Vec<Uuid> = self
            .sessions
            .iter()
            .filter_map(|(id, s)| match s {
                Session::Connected(c) if !c.is_alive() && !self.lost.contains(id) => Some(*id),
                _ => None,
            })
            .collect();
        for id in newly_lost {
            self.lost.insert(id);
            cx.emit(ConnectionsEvent::StatusChanged(id));
        }
        self.check_session_schemas(cx);
        cx.emit(ConnectionsEvent::ActivityChanged);
        cx.notify();
    }

    /// Whether the server dropped this connection's session ("Connection lost").
    /// Its status stays `Connected` until [`Self::reconnect`] replaces the session.
    pub fn is_lost(&self, id: Uuid) -> bool {
        matches!(self.sessions.get(&id), Some(Session::Connected(c)) if !c.is_alive())
    }

    /// Opens a fresh session for a lost (or any) connection, keeping the same
    /// connection object so open tabs keep working.
    pub fn reconnect(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(Session::Connected(conn)) = self.sessions.get(&id) else {
            self.connect(id, cx);
            return;
        };
        if !self.reconnecting.insert(id) {
            return;
        }
        let conn = conn.clone();
        cx.emit(ConnectionsEvent::StatusChanged(id));
        cx.notify();
        let fut = on_tokio(cx, async move { conn.reconnect().await.map_err(|e| format!("{e:#}")) });
        cx.spawn(async move |this, cx| {
            let result = fut.await;
            _ = this.update(cx, |this, cx| {
                this.reconnecting.remove(&id);
                match result {
                    Ok(()) => {
                        this.lost.remove(&id);
                    }
                    Err(e) => {
                        this.sessions.insert(id, Session::Failed(e));
                    }
                }
                cx.emit(ConnectionsEvent::StatusChanged(id));
                this.check_session_schemas(cx);
                cx.emit(ConnectionsEvent::ActivityChanged);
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
