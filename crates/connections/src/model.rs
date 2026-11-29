use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global, SharedString, Task};
use jnana_db::{ActivityLog, Connection, ConnectionProfile, Engine, Store};
use jnana_ui::run_db;
use uuid::Uuid;

/// Where a profile's session stands.
#[derive(Clone)]
pub enum SessionStatus {
    Connecting,
    Connected(Arc<Connection>),
    Failed(SharedString),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionsEvent {
    /// Profiles, sessions or the active connection changed.
    Changed,
    /// New entries may be in the activity log.
    ActivityChanged,
}

/// The application's connections. One entity, stored as a global.
pub struct Connections {
    profiles: Vec<ConnectionProfile>,
    sessions: HashMap<Uuid, SessionStatus>,
    active: Option<Uuid>,
    log: ActivityLog,
    store: Option<Store>,
    store_error: Option<SharedString>,
    tasks: HashMap<Uuid, Task<()>>,
}

struct GlobalConnections(Entity<Connections>);
impl Global for GlobalConnections {}

impl EventEmitter<ConnectionsEvent> for Connections {}

/// Loads saved profiles and installs the global. With `JNANA_DEV_CONNECT` set to a
/// URL such as `postgres://user:pass@host:5432/db`, also opens that connection
/// (not saved) so a development build reaches a live session at once.
pub fn init(cx: &mut App) {
    let store = Store::open_default().ok();
    let (profiles, store_error) = match store.as_ref().map(|s| s.load_profiles()) {
        Some(Ok(p)) => (p, None),
        Some(Err(e)) => (Vec::new(), Some(format!("Couldn’t read saved connections: {e:#}").into())),
        None => (Vec::new(), None),
    };
    let entity = cx.new(|_| Connections {
        active: profiles.first().map(|p| p.id),
        profiles,
        sessions: HashMap::new(),
        log: ActivityLog::default(),
        store,
        store_error,
        tasks: HashMap::new(),
    });
    cx.set_global(GlobalConnections(entity.clone()));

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
    let (scheme, rest) = url.split_once("://")?;
    let engine = match scheme {
        "postgres" | "postgresql" | "pg" => Engine::Postgres,
        "mysql" | "mariadb" => Engine::MySql,
        "oracle" => Engine::Oracle,
        _ => return None,
    };
    let mut p = ConnectionProfile::new(engine);
    let (auth, hostpart) = rest.rsplit_once('@').unwrap_or(("", rest));
    if !auth.is_empty() {
        let (user, pass) = auth.split_once(':').unwrap_or((auth, ""));
        p.user = user.into();
        p.password = pass.into();
    }
    let (hostport, db) = hostpart.split_once('/').unwrap_or((hostpart, ""));
    let (host, port) = hostport.split_once(':').unwrap_or((hostport, ""));
    if !host.is_empty() {
        p.host = host.into();
    }
    if let Ok(port) = port.parse() {
        p.port = port;
    }
    if !db.is_empty() {
        p.database = db.into();
    }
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

    pub fn status(&self, id: Uuid) -> Option<&SessionStatus> {
        self.sessions.get(&id)
    }

    pub fn connection(&self, id: Uuid) -> Option<Arc<Connection>> {
        match self.sessions.get(&id) {
            Some(SessionStatus::Connected(c)) => Some(c.clone()),
            _ => None,
        }
    }

    pub fn active_id(&self) -> Option<Uuid> {
        self.active
    }

    pub fn active_connection(&self) -> Option<Arc<Connection>> {
        self.active.and_then(|id| self.connection(id))
    }

    pub fn log(&self) -> &ActivityLog {
        &self.log
    }

    pub fn store_error(&self) -> Option<&SharedString> {
        self.store_error.as_ref()
    }

    /// Makes `id` the active connection, connecting it when it has no session.
    pub fn activate(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.active = Some(id);
        if !matches!(self.sessions.get(&id), Some(SessionStatus::Connected(_) | SessionStatus::Connecting)) {
            self.connect(id, cx);
        }
        cx.emit(ConnectionsEvent::Changed);
        cx.notify();
    }

    /// Adds or replaces a profile and saves the list.
    pub fn save_profile(&mut self, profile: ConnectionProfile, cx: &mut Context<Self>) {
        match self.profiles.iter_mut().find(|p| p.id == profile.id) {
            Some(slot) => *slot = profile,
            None => self.profiles.push(profile),
        }
        self.persist();
        cx.emit(ConnectionsEvent::Changed);
        cx.notify();
    }

    pub fn delete_profile(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.disconnect(id, cx);
        self.profiles.retain(|p| p.id != id);
        if self.active == Some(id) {
            self.active = self.profiles.first().map(|p| p.id);
        }
        self.persist();
        cx.emit(ConnectionsEvent::Changed);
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
        self.sessions.insert(id, SessionStatus::Connecting);
        let log = self.log.clone();
        let task = cx.spawn(async move |this, cx| {
            let opened = run_db(async move { Connection::open(profile, log).await }).await;
            _ = this.update(cx, |this, cx| {
                let status = match opened {
                    Ok(conn) => SessionStatus::Connected(conn),
                    Err(e) => SessionStatus::Failed(format!("{e:#}").into()),
                };
                this.sessions.insert(id, status);
                this.tasks.remove(&id);
                cx.emit(ConnectionsEvent::Changed);
                cx.emit(ConnectionsEvent::ActivityChanged);
                cx.notify();
            });
        });
        self.tasks.insert(id, task);
        cx.emit(ConnectionsEvent::Changed);
        cx.notify();
    }

    pub fn disconnect(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.tasks.remove(&id);
        if let Some(SessionStatus::Connected(conn)) = self.sessions.remove(&id) {
            cx.spawn(async move |this, cx| {
                run_db(async move { conn.close().await }).await;
                _ = this.update(cx, |_, cx| cx.emit(ConnectionsEvent::ActivityChanged));
            })
            .detach();
        }
        cx.emit(ConnectionsEvent::Changed);
        cx.notify();
    }

    /// Tells observers that statements were sent; call after any database work.
    pub fn note_activity(&mut self, cx: &mut Context<Self>) {
        cx.emit(ConnectionsEvent::ActivityChanged);
    }
}

/// Convenience: notify the global connections that activity was logged.
pub fn note_activity(cx: &mut App) {
    Connections::global(cx).update(cx, |this, cx| this.note_activity(cx));
}

impl Connections {
    /// See [`note_activity`].
    pub fn note_activity_global(cx: &mut App) {
        note_activity(cx);
    }
}
