use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{App, AppContext as _, Context, Entity, EntityId, EventEmitter, Global, SharedString, Task};
use jnana_db::{
    Acquire, AcquireError, Borrower, Capabilities, Connection, ConnectionEvent, ConnectionProfile, Lease, Link, PoolSnapshot,
    PooledConn, ServerInfo, SessionSnapshot, SilentSession, SshStep, SshStepState, Store, TxnInfo, UiConnection, UserSession,
};
use futures::StreamExt as _;
use jnana_ui::{AppPrefs, on_tokio};
use uuid::Uuid;

use crate::log::StatementLog;
use crate::profiles::{ProfileEvent, ProfileStore};
use crate::projection::{Projection, SessionKey, SessionNotice, TxnEnding, Typed};

/// The pool's name for a tab.
pub fn borrower(tab: EntityId) -> Borrower {
    Borrower(tab.as_u64())
}

/// How long the session-schema check waits to gather the log entries that
/// follow: at most one check per frame, however fast a script runs.
const SCHEMA_CHECK_FRAME: Duration = Duration::from_millis(16);
/// Why a connect waits while the saved passwords load: the keychain may be
/// asking the user (macOS shows its own prompt).
#[cfg(target_os = "macos")]
pub const KEYCHAIN_WAIT: &str = "Waiting for macOS keychain access (answer the keychain prompt)";
#[cfg(not(target_os = "macos"))]
pub const KEYCHAIN_WAIT: &str = "Waiting for the system keyring (answer its prompt)";

/// How often a connect checks whether the saved passwords have loaded.
const PASSWORDS_POLL: Duration = Duration::from_millis(50);

/// Who asks for a connect. A secret a server refused is sent again only for
/// the person ([`jnana_db::send_again`]), so every caller says which it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
///
/// `ByPerson` lifts the guard on a refused secret and lets an SSH tunnel ask,
/// so only the person's own click or key may reach it. A type no other caller
/// could make is not what holds this; these call sites are. Add yours here:
///
/// | Passes `ByPerson` | Reached from |
/// | --- | --- |
/// | `password_prompt::ask` (tunnel refused) | Enter password… buttons and menu items (header, status bar, panels, start page, palette, form, terminal); `Workspace::open_connection`, the person's way in |
/// | `ssh_asks::again` | a card's answer, its Answer… / Try again button, the palette's row |
/// | `connect_box` Try again | the box's button |
/// | `connect_pressed` | `Workspace::pressed_to_open`: start page, panel, switcher, tab, New terminal, Reopen |
/// | `Workspace::reconnect_now` | Retry, Reconnect, Connect buttons; the Restore card's buttons |
/// | `QueryTab::reconnect` (`lease.rs`) | Reconnect buttons of the strip and Activity, a table's Try again |
/// | schema tabs' `connect` | their Connect button |
/// | explorer | its Try again and Reconnect buttons |
/// | dialog | Save and connect |
/// | `Discovery::try_again` (lifts the guard) | a found row's Try again |
/// | debug automation `connect` | only with `as_person: true` |
///
/// The person's own run passes `ByRun` (`run.rs`: `run_by` none, not a table
/// read): a tunnel may ask them, and a secret a server refused stays refused,
/// however many runs wait or come after. One refusal is one send until the
/// secret changes or they press Connect.
///
/// Agents' paths (`open_terminal`, resume, their runs, their reconnect) pass
/// `ByItself`, and open through `Workspace::open_connection_unasked`, which
/// never asks (`password_prompt::waits_for_the_user`).
pub enum Asked {
    /// The person's own Connect, Try again or Reconnect.
    ByPerson,
    /// The person's own run of a statement on a connection that isn't open:
    /// theirs to be asked about, and no press to send a refused secret again.
    ByRun,
    /// An agent's call, a table's read, a restore: anything Jnana does by
    /// itself.
    ByItself,
}

/// Where a profile's session stands, as shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnStatus {
    Idle,
    Connecting,
    Connected,
    /// Connecting failed: whatever the driver reported, as text. That may be
    /// the server's own message or a transport or operating-system error
    /// ("connection refused (os error 61)"), and nothing here tells which:
    /// never present it as the server's words.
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
    /// A session without a server, driven by [`ConnectionRegistry::simulate_session`].
    #[cfg(any(test, feature = "test-support"))]
    Simulated,
}

/// What [`ConnectionRegistry`] announces. Session events arrive in batches
/// (see the event bridge on [`ConnectionRegistry`]); for each batch the projection is
/// updated first, then `StatusChanged`, then `TxnChanged`, then the typed
/// events (`TxnEnded`, `DdlExecuted`, `SessionNotice`) in the order the
/// session published them. So a handler always reads the state that
/// follows the event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryEvent {
    /// The connection's status changed: connecting, connected, failed or
    /// closed, any session's `link`, `running` or `latency`, a session opened
    /// or closed, the pool changed, or the capabilities changed.
    StatusChanged(Uuid),
    /// A query connection opened or closed, the pool changed (who holds
    /// which, pins, waiting runs, the limit) or the UI connection changed.
    SessionsChanged(Uuid),
    ActiveChanged(Option<Uuid>),
    /// The session's current schema (or database) changed.
    SessionSchemaChanged(Uuid),
    /// A session's transaction opened, changed (a write, a new deadline)
    /// or ended: read [`ConnectionRegistry::txn`].
    TxnChanged(SessionKey),
    /// How a transaction ended (after its `TxnChanged`).
    TxnEnded(SessionKey, TxnEnding),
    /// The user's DDL succeeded on a session (the schema cache is per
    /// connection).
    DdlExecuted(Uuid),
    /// Jnana's own recovery after a loss: for the tab of that session that
    /// last ran, or its front tab.
    SessionNotice(SessionKey, SessionNotice),
    /// The person asked to reconnect, and doing it would give up a change
    /// they haven't been asked about: the window asks.
    ReconnectNeedsAsking(Uuid),
}

/// Where a reader's metadata comes from: the connection's metadata lane, or
/// in headless tests a lane without a server ([`ConnectionRegistry::simulate_metadata`]).
#[derive(Clone)]
pub enum MetaSource {
    Live(Arc<Connection>),
    #[cfg(any(test, feature = "test-support"))]
    Fake(Arc<jnana_db::FakeMeta>),
}

impl MetaSource {
    pub fn list_objects(&self, r: jnana_db::MetaRequest) -> jnana_db::MetaTicket<Arc<Vec<jnana_db::DbObject>>> {
        match self {
            MetaSource::Live(c) => c.list_objects(r),
            #[cfg(any(test, feature = "test-support"))]
            MetaSource::Fake(f) => f.list_objects(r),
        }
    }

    /// Whether names are read before row estimates and sizes (MariaDB).
    pub fn object_names_first(&self) -> bool {
        match self {
            MetaSource::Live(c) => c.object_names_first(),
            #[cfg(any(test, feature = "test-support"))]
            MetaSource::Fake(f) => f.object_names_first(),
        }
    }

    pub fn list_object_names(&self, r: jnana_db::MetaRequest) -> jnana_db::MetaTicket<Arc<Vec<jnana_db::DbObject>>> {
        match self {
            MetaSource::Live(c) => c.list_object_names(r),
            #[cfg(any(test, feature = "test-support"))]
            MetaSource::Fake(f) => f.list_object_names(r),
        }
    }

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

    /// Every column of `schema` (all schemas with `None`), in one query
    /// (phase 14f).
    pub fn all_columns(&self, schema: Option<&str>, r: jnana_db::MetaRequest) -> jnana_db::MetaTicket<Arc<Vec<jnana_db::CatalogColumn>>> {
        match self {
            MetaSource::Live(c) => c.all_columns(schema, r),
            #[cfg(any(test, feature = "test-support"))]
            MetaSource::Fake(f) => f.all_columns(schema, r),
        }
    }

    /// The foreign keys whose referencing table is in `schema` (all with
    /// `None`), in one query (phase 14f).
    pub fn foreign_keys(&self, schema: Option<&str>, r: jnana_db::MetaRequest) -> jnana_db::MetaTicket<Arc<Vec<jnana_db::ForeignKey>>> {
        match self {
            MetaSource::Live(c) => c.foreign_keys(schema, r),
            #[cfg(any(test, feature = "test-support"))]
            MetaSource::Fake(f) => f.foreign_keys(schema, r),
        }
    }
}

/// One open query connection, for the Connections popover.
#[derive(Debug, Clone)]
pub struct SessionView {
    pub key: SessionKey,
    pub info: ServerInfo,
    /// As last published (none before its first state).
    pub state: Option<SessionSnapshot>,
    /// What the pool says of it: who holds it, why, since when it is free.
    pub pool: Option<PooledConn>,
}

/// The live connections: lifecycle, the projection of every session's
/// events, tabs' attachments and the active connection (phase 4 step 7.1:
/// `Connections` minus profiles, schemas and the log). One entity, stored as
/// a global.
pub struct ConnectionRegistry {
    /// The [`ProfileStore`]'s profiles, mirrored on every `ProfileEvent` for
    /// the registry's own decisions (connect, limits, the active one).
    profiles: Vec<ConnectionProfile>,
    sessions: HashMap<Uuid, Session>,
    /// Each connected session's state, only from its events.
    projection: Projection,
    /// One event bridge per session: reads `Connection::events()` until the
    /// stream ends. Numbered so an ending bridge removes only itself.
    bridges: HashMap<Uuid, (u64, Task<()>)>,
    last_bridge: u64,
    /// The pending session-schema check, run at the end of the frame.
    schema_check: Option<Task<()>>,
    active: Option<Uuid>,
    tasks: HashMap<Uuid, Task<()>>,
    /// Each session's current schema as last announced, so a change found
    /// after a statement is announced once (`SessionSchemaChanged`).
    session_schemas: HashMap<SessionKey, Option<String>>,
    /// What to say where a session's schema was picked, when the switch
    /// failed or the server hasn't answered it.
    schema_notes: HashMap<SessionKey, SharedString>,
    /// Each tab's title when it last borrowed a connection, for the
    /// waiting panel and "Last used by".
    tab_titles: HashMap<EntityId, SharedString>,
    /// Simulated connections' metadata lanes (headless tests).
    #[cfg(any(test, feature = "test-support"))]
    fake_meta: HashMap<Uuid, Arc<jnana_db::FakeMeta>>,
    /// Connections made active without connecting ("Save without
    /// connecting"): the next `set_active` leaves them idle.
    hold: std::collections::HashSet<Uuid>,
    /// Connects waiting for the saved passwords to load from the keychain
    /// ([`KEYCHAIN_WAIT`]).
    keychain_waits: std::collections::HashSet<Uuid>,
    /// Schemas to switch to once the connection opens (the dialog's
    /// "Choose a database" step).
    pending_schema: HashMap<Uuid, SharedString>,
    /// When each connection last failed to connect (an agent's reconnect
    /// reads it as `refused_at` for a refused password).
    failed_at: HashMap<Uuid, std::time::SystemTime>,
    /// Why the last Reconnect of an open connection didn't bring its lost
    /// sessions back; gone with the next one.
    reconnect_errors: HashMap<Uuid, (String, jnana_db::Speaker)>,
    /// Connections the person pressed Connect or Reconnect on since their
    /// last loss (`crate::acts`).
    pressed: std::collections::HashSet<Uuid>,
    /// Whose words each failed connect's status carries.
    failed_by: HashMap<Uuid, jnana_db::Speaker>,
    /// The hop of the tunnel the last failed connect stopped at
    /// ([`Self::failed_hop`]).
    failed_hop: HashMap<Uuid, usize>,
    /// The SSH tunnel's steps of each connect ([`Self::connect_steps`]).
    connect_steps: HashMap<Uuid, Vec<SshStep>>,
    #[cfg(any(test, feature = "test-support"))]
    silent_for_test: std::collections::HashSet<Uuid>,
    #[cfg(any(test, feature = "test-support"))]
    silent_sessions_for_test: HashMap<Uuid, Vec<SilentSession>>,
    #[cfg(any(test, feature = "test-support"))]
    commit_unsent_for_test: std::collections::HashSet<SessionKey>,
    #[cfg(any(test, feature = "test-support"))]
    closed_for_test: std::collections::HashSet<Uuid>,
    /// What each simulated connection was "opened" on.
    #[cfg(any(test, feature = "test-support"))]
    simulated_databases: HashMap<Uuid, String>,
    /// See [`Self::set_literal_style_for_test`].
    #[cfg(any(test, feature = "test-support"))]
    test_styles: HashMap<SessionKey, jnana_db::LiteralStyle>,
    /// Each connect's failure from before it, so a cancelled connect puts
    /// it back ([`Self::cancel_connect`]).
    before_connect: HashMap<Uuid, String>,
    _profiles: gpui_kit::Subscription,
}

struct GlobalRegistry(Entity<ConnectionRegistry>);
impl Global for GlobalRegistry {}

impl EventEmitter<RegistryEvent> for ConnectionRegistry {}

/// Creates the four globals ([`ProfileStore`], [`ConnectionRegistry`],
/// [`SchemaCatalog`], [`StatementLog`]) with `store` (none: nothing is read
/// or written). `restore` opens the first saved connection, as at launch.
pub(crate) fn install(cx: &mut App, store: Option<Store>, restore: bool) -> Entity<ConnectionRegistry> {
    let history = store.as_ref().and_then(|s| s.open_history().ok());
    let dir = store.as_ref().map(|s| s.dir().to_path_buf());
    let profiles = crate::profiles::install(cx, store);
    crate::log::install(cx, history);
    crate::discovery::install(cx, dir);
    let asks = crate::ssh_asks::install(cx);
    let entity = cx.new(|cx: &mut Context<ConnectionRegistry>| {
        cx.observe(&asks, |this: &mut ConnectionRegistry, asks, cx| this.follow_asks(asks, cx)).detach();
        let mirrored = profiles.read(cx).profiles().to_vec();
        ConnectionRegistry {
            active: mirrored.first().map(|p| p.id),
            profiles: mirrored,
            sessions: HashMap::new(),
            projection: Projection::default(),
            bridges: HashMap::new(),
            last_bridge: 0,
            schema_check: None,
            tasks: HashMap::new(),
            session_schemas: HashMap::new(),
            schema_notes: HashMap::new(),
            tab_titles: HashMap::new(),
            #[cfg(any(test, feature = "test-support"))]
            fake_meta: HashMap::new(),
            hold: Default::default(),
            keychain_waits: Default::default(),
            reconnect_errors: HashMap::new(),
            pressed: Default::default(),
            failed_by: HashMap::new(),
            failed_hop: HashMap::new(),
            connect_steps: HashMap::new(),
            #[cfg(any(test, feature = "test-support"))]
            silent_for_test: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            silent_sessions_for_test: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            commit_unsent_for_test: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            closed_for_test: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            simulated_databases: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            test_styles: Default::default(),
            pending_schema: HashMap::new(),
            failed_at: HashMap::new(),
            before_connect: HashMap::new(),
            _profiles: cx.subscribe(&profiles, ConnectionRegistry::on_profiles),
        }
    });
    cx.set_global(GlobalRegistry(entity.clone()));
    crate::catalog::install(cx, &entity);
    crate::keys::install(cx, &entity);
    // A headless test says which tunnel is silent by hand: the watch is one
    // for the whole process.
    if !cx.is_test() {
        entity.update(cx, |_, cx| {
            let mut changes = jnana_db::ssh_tunnel_changes();
            cx.spawn(async move |this, cx| {
                while changes.changed().await.is_ok() {
                    if this.update(cx, |this, cx| this.tunnels_changed(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        });
    }
    // Pick up where the user left off: open the first saved connection.
    entity.update(cx, |this, cx| {
        if let Some(id) = this.active.filter(|_| restore) {
            this.connect(id, Asked::ByItself, cx);
        }
    });
    entity
}

/// For headless tests: no store, no keychain, nothing restored or connected.
#[cfg(test)]
pub(crate) fn init_for_test(cx: &mut App) {
    install(cx, None, false);
}

/// Loads saved profiles and installs the globals. With `JNANA_DEV_CONNECT`
/// set to a URL such as `postgres://user:pass@host:5432/db`, also opens that
/// connection (not saved) so a development build reaches a live session at once.
pub fn init(cx: &mut App) {
    let entity = install(cx, Store::open_default().ok(), true);
    if let Ok(url) = std::env::var("JNANA_DEV_CONNECT")
        && let Some(profile) = parse_dev_url(&url)
    {
        let id = profile.id;
        ProfileStore::global(cx).update(cx, |s, cx| s.insert_unsaved(profile, cx));
        entity.update(cx, |this, cx| {
            this.active = Some(id);
            this.connect(id, Asked::ByItself, cx);
        });
    }
}

/// The hop a failed tunnel stopped at.
fn refused_hop(error: &jnana_db::ConnectError) -> Option<usize> {
    match error.kind {
        jnana_db::ConnectErrorKind::TunnelFailed { hop } => Some(hop),
        _ => None,
    }
}

fn parse_dev_url(url: &str) -> Option<ConnectionProfile> {
    let mut p = ConnectionProfile::from_url(url).ok()?;
    p.name = if p.database.is_empty() { p.host.clone() } else { p.database.clone() };
    Some(p)
}

impl ConnectionRegistry {
    pub fn global(cx: &App) -> Entity<ConnectionRegistry> {
        cx.global::<GlobalRegistry>().0.clone()
    }

    /// The registry, when one is installed (not in some store tests).
    pub fn try_global(cx: &App) -> Option<Entity<ConnectionRegistry>> {
        cx.try_global::<GlobalRegistry>().map(|g| g.0.clone())
    }

    /// A profile, as the [`ProfileStore`] last announced it (the registry's
    /// mirror; changes go through the store).
    pub fn profile(&self, id: Uuid) -> Option<&ConnectionProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// The person asked for `id` themselves (Try again, Reconnect): what a
    /// server refused of its secrets may be sent once more. Never for a run or
    /// an agent's call ([`jnana_db::send_again`]).
    pub fn send_again(&self, id: Uuid) {
        if let Some(profile) = self.profile(id) {
            jnana_db::send_again(profile);
        }
    }

    /// The saved profiles, as last announced (the registry's mirror).
    pub fn profiles(&self) -> &[ConnectionProfile] {
        &self.profiles
    }

    /// Takes the store's profiles now, before acting on one: a profile saved
    /// in the same update (the dialog's Save and connect) is announced to the
    /// registry only after that update ends.
    fn sync_profiles(&mut self, cx: &App) {
        if let Some(store) = cx.try_global::<crate::profiles::GlobalProfilesRef>().map(|g| g.0.clone()) {
            self.profiles = store.read(cx).profiles().to_vec();
        }
    }

    /// The store's profiles changed: follow them, disconnecting a deleted
    /// one and moving the active connection off it.
    fn on_profiles(&mut self, store: Entity<ProfileStore>, _: &ProfileEvent, cx: &mut Context<Self>) {
        self.profiles = store.read(cx).profiles().to_vec();
        let gone: Vec<Uuid> = self.sessions.keys().copied().filter(|id| self.profile(*id).is_none()).collect();
        for id in gone {
            self.disconnect(id, cx);
        }
        // A new query connection limit applies at once, without reconnecting.
        // (Keep results went with Result history in phase 23: the profile's
        // flag still loads and saves, and nothing reads it.)
        for p in &self.profiles {
            if let Some(Session::Connected(conn)) = self.sessions.get(&p.id) {
                if conn.session_limit() != p.session_limit() {
                    conn.set_pool_limit(p.session_limit());
                }
                // Confirm commits too (the terminal's Autocommit checkbox).
                if conn.confirm_commits_flag() != p.confirm_commits {
                    conn.set_confirm_commits(p.confirm_commits);
                }
            }
        }
        if let Some(active) = self.active
            && self.profile(active).is_none()
        {
            // Merged away: the kept copy takes its place.
            let kept = store.read(cx).resolve(active);
            self.active = self.profile(kept).or_else(|| self.profiles.first()).map(|p| p.id);
            cx.emit(RegistryEvent::ActiveChanged(self.active));
        }
        cx.notify();
    }

    /// The connection's status, from the session's projection once it is
    /// open: `Connecting` while it reconnects, `Idle` once closed.
    pub fn status(&self, id: Uuid) -> ConnStatus {
        match self.sessions.get(&id) {
            None => ConnStatus::Idle,
            Some(Session::Connecting) => ConnStatus::Connecting,
            Some(Session::Connected(_)) => match self.worst_link(id) {
                Some(Link::Reconnecting) => ConnStatus::Connecting,
                Some(Link::Closed) => ConnStatus::Idle,
                _ => ConnStatus::Connected,
            },
            Some(Session::Failed(e)) => ConnStatus::Failed(e.clone()),
            #[cfg(any(test, feature = "test-support"))]
            Some(Session::Simulated) => match self.worst_link(id) {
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
        self.sync_profiles(cx);
        // A connect still under way (the one opening the connection tab
        // started) would end after this and put its failure in its place.
        self.tasks.remove(&id);
        self.keychain_waits.remove(&id);
        self.bridges.remove(&id);
        self.projection.remove(id);
        self.sessions.insert(id, Session::Simulated);
        let database = self.profile(id).map(|p| p.database.clone()).unwrap_or_default();
        self.simulated_databases.insert(id, database);
        let limit = self.profile(id).map_or(1, |p| p.session_limit());
        let engine = self.profile(id).map_or(jnana_db::Engine::Postgres, |p| p.engine).capabilities();
        let caps = Capabilities { engine, cancel: jnana_db::CancelPath::ControlSession, session_limit: limit };
        self.projection.apply(
            id,
            vec![ConnectionEvent::Capabilities(caps), ConnectionEvent::SessionOpened { session: jnana_db::SessionId::FIRST, info: ServerInfo::default() }],
            true,
        );
        cx.emit(RegistryEvent::StatusChanged(id));
        cx.notify();
    }

    /// Whether `id` is a [`Self::simulate_session`] one.
    #[cfg(any(test, feature = "test-support"))]
    pub fn is_simulated(&self, id: Uuid) -> bool {
        matches!(self.sessions.get(&id), Some(Session::Simulated))
    }

    /// Stop on an agent's reconnect (canvas terminal-offline): a connect
    /// still in flight is dropped (nothing opens behind the user's back)
    /// and the connection is as it was before it: its earlier failure, or
    /// idle. Whether one was in flight.
    pub fn cancel_connect(&mut self, id: Uuid, cx: &mut Context<Self>) -> bool {
        if !matches!(self.sessions.get(&id), Some(Session::Connecting)) {
            return false;
        }
        self.tasks.remove(&id);
        self.keychain_waits.remove(&id);
        self.connect_steps.remove(&id);
        match self.before_connect.remove(&id) {
            Some(e) => {
                self.sessions.insert(id, Session::Failed(e));
            }
            None => {
                self.sessions.remove(&id);
            }
        }
        cx.emit(RegistryEvent::StatusChanged(id));
        cx.notify();
        true
    }

    /// Whether a connect of `id` is in flight: what Cancel can drop.
    pub fn is_connecting(&self, id: Uuid) -> bool {
        matches!(self.sessions.get(&id), Some(Session::Connecting))
    }

    /// The user's Cancel on a connect: as [`Self::cancel_connect`], but the
    /// connection is idle afterwards, an earlier failure or not.
    pub fn stop_connect(&mut self, id: Uuid, cx: &mut Context<Self>) -> bool {
        if !self.is_connecting(id) {
            return false;
        }
        self.before_connect.remove(&id);
        self.cancel_connect(id, cx)
    }

    /// For headless tests: `id` is connecting (a connect in flight that
    /// never answers by itself).
    #[cfg(any(test, feature = "test-support"))]
    pub fn connecting_for_test(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if let Some(Session::Failed(e)) = self.sessions.get(&id) {
            let e = e.clone();
            self.before_connect.insert(id, e);
        }
        self.sessions.insert(id, Session::Connecting);
        cx.emit(RegistryEvent::StatusChanged(id));
        cx.notify();
    }

    /// The SSH tunnel's steps of `id`'s connect, as `test_tunnel_live` tells
    /// a test's: live while it connects, kept while it has failed, gone once
    /// it is open. `None` without a tunnel. A running step says nothing of
    /// its program's words; a failed one has them.
    pub fn connect_steps(&self, id: Uuid) -> Option<&[SshStep]> {
        self.connect_steps.get(&id).map(Vec::as_slice)
    }

    /// For headless tests: `id`'s connect has these steps.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_connect_steps_for_test(&mut self, id: Uuid, steps: Vec<SshStep>, cx: &mut Context<Self>) {
        self.connect_steps.insert(id, steps);
        cx.notify();
    }

    /// A stage of `id`'s connect changed: its step, when it is the tunnel's.
    fn note_step(&mut self, id: Uuid, engine: jnana_db::Engine, stage: jnana_db::Stage, state: jnana_db::StageState, cx: &mut Context<Self>) {
        use jnana_db::{Stage, StageState};
        if !matches!(stage, Stage::Tunnel { .. } | Stage::Program { .. }) {
            return;
        }
        let Some(steps) = self.connect_steps.get_mut(&id) else { return };
        let ms = |d: Duration| d.as_millis() as u64;
        let state = match state {
            StageState::Running => SshStepState::Running { said: None },
            StageState::Queued { said } => SshStepState::Queued { said },
            StageState::Done { elapsed, detail } => SshStepState::Passed { detail, ms: ms(elapsed) },
            StageState::Failed { elapsed, detail } => {
                SshStepState::Failed { detail, help: String::new(), said: None, ms: ms(elapsed) }
            }
            StageState::Off | StageState::Skipped => SshStepState::Waiting,
        };
        let label = stage.label(engine);
        match steps.iter_mut().find(|step| step.label == label) {
            Some(step) => step.state = state,
            None => {
                let at = if matches!(stage, Stage::Program { .. }) { 0 } else { steps.len() };
                steps.insert(at, SshStep { label, state });
            }
        }
        cx.notify();
    }

    /// The connect failed with `error`: its failed step says why in full.
    fn failed_steps(&mut self, id: Uuid, error: &str) {
        for step in self.connect_steps.get_mut(&id).into_iter().flatten() {
            if let SshStepState::Failed { help, said, .. } = &mut step.state {
                *help = error.to_string();
                *said = jnana_db::ssh_program_said(id);
            }
        }
    }

    /// A step is "asking" while a connect holds a server open for the person.
    fn follow_asks(&mut self, asks: Entity<crate::SshAsks>, cx: &mut Context<Self>) {
        let mut changed = false;
        for (id, steps) in &mut self.connect_steps {
            let asking = asks.read(cx).of_profile(*id).is_some_and(|w| w.live);
            for step in steps {
                let now = match step.state {
                    SshStepState::Running { .. } if asking => SshStepState::Asking,
                    SshStepState::Asking if !asking => SshStepState::Running { said: None },
                    _ => continue,
                };
                step.state = now;
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// Whether the open connection `id`'s SSH tunnel says nothing just now.
    pub fn tunnel_silent(&self, id: Uuid) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        if self.silent_for_test.contains(&id) {
            return true;
        }
        self.connection(id).is_some_and(|c| c.tunnel_silent())
    }

    /// For headless tests: `id`'s tunnel says nothing, or answers again.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_tunnel_silent_for_test(&mut self, id: Uuid, silent: bool, cx: &mut Context<Self>) {
        if silent {
            self.silent_for_test.insert(id);
        } else {
            self.silent_for_test.remove(&id);
        }
        cx.emit(RegistryEvent::StatusChanged(id));
        cx.notify();
    }

    /// A tunnel stopped answering, answers again or closed: said of every
    /// open connection.
    fn tunnels_changed(&mut self, cx: &mut Context<Self>) {
        let open: Vec<Uuid> = self.sessions.iter().filter(|(_, s)| matches!(s, Session::Connected(_))).map(|(id, _)| *id).collect();
        for id in open {
            if let Some(conn) = self.connection(id) {
                conn.lose_with_tunnel();
            }
            cx.emit(RegistryEvent::StatusChanged(id));
            self.drop_dead_tunnel(id, cx);
        }
        cx.notify();
    }

    fn tunnel_closed(&self, id: Uuid) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        if self.closed_for_test.contains(&id) {
            return true;
        }
        self.connection(id).is_some_and(|c| c.tunnel_closed())
    }

    /// For headless tests: `id`'s tunnel has closed.
    #[cfg(any(test, feature = "test-support"))]
    pub fn close_tunnel_for_test(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.closed_for_test.insert(id);
        cx.emit(RegistryEvent::StatusChanged(id));
        self.drop_dead_tunnel(id, cx);
        cx.notify();
    }

    /// A connection whose tunnel has closed and that has no session left to
    /// show as lost is not connected: it says why, and the next connect (the
    /// person's Reconnect or Answer…) opens a tunnel afresh, asking what it
    /// has to.
    fn drop_dead_tunnel(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if !self.has_live_session(id) || !self.tunnel_closed(id) || !self.sessions(id).is_empty() {
            return;
        }
        #[cfg(any(test, feature = "test-support"))]
        self.closed_for_test.remove(&id);
        let with_txn = self.projection.remove(id);
        self.failed_at.insert(id, std::time::SystemTime::now());
        self.failed_by.insert(id, jnana_db::Speaker::Jnana);
        if let Some(Session::Connected(conn)) = self.sessions.insert(id, Session::Failed("The SSH tunnel closed.".into())) {
            cx.spawn(async move |_, cx| on_tokio(cx, async move { conn.close().await }).await).detach();
        }
        cx.emit(RegistryEvent::StatusChanged(id));
        cx.emit(RegistryEvent::SessionsChanged(id));
        for session in with_txn {
            cx.emit(RegistryEvent::TxnChanged(SessionKey::new(id, session)));
        }
    }

    /// Why the Reconnect of `id` that just ended didn't succeed.
    pub fn reconnect_error(&self, id: Uuid) -> Option<(&str, jnana_db::Speaker)> {
        self.reconnect_errors.get(&id).map(|(e, by)| (e.as_str(), *by))
    }

    /// Whose words the failed connect of `id` ([`ConnStatus::Failed`]) carries.
    pub fn failed_by(&self, id: Uuid) -> jnana_db::Speaker {
        self.failed_by.get(&id).copied().unwrap_or_default()
    }

    /// Which hop of its tunnel (jumps first) the last failed connect of `id`
    /// stopped at, when the tunnel is what failed.
    pub fn failed_hop(&self, id: Uuid) -> Option<usize> {
        self.failed_hop.get(&id).copied()
    }

    fn note_hop(&mut self, id: Uuid, hop: Option<usize>) {
        match hop {
            Some(hop) => self.failed_hop.insert(id, hop),
            None => self.failed_hop.remove(&id),
        };
    }

    /// When `id`'s saved sign-in was last refused, while neither the user's
    /// Connect nor a changed password has cleared it: no one tries it again by
    /// themselves. The database layer remembers it for every sign-in (files,
    /// tables, connections, terminals) and sends nothing; a failed connect's
    /// words say it too.
    pub fn refused_sign_in(&self, id: Uuid, cx: &App) -> Option<std::time::SystemTime> {
        let profile = self.profile(id)?;
        let refused = jnana_db::refused_at(profile).or_else(|| match self.sessions.get(&id) {
            Some(Session::Failed(e)) if jnana_ui::status::is_refused_sign_in(e) && !jnana_ui::status::no_password_mends(e) => self.failed_at(id),
            _ => None,
        })?;
        let changed = ProfileStore::global(cx).read(cx).password_changed_at(id);
        changed.is_none_or(|changed| changed <= refused).then_some(refused)
    }

    /// When `id` last failed to connect.
    pub fn failed_at(&self, id: Uuid) -> Option<std::time::SystemTime> {
        self.failed_at.get(&id).copied()
    }

    /// For headless tests: `id` failed to connect with `error`, at `at`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_for_test(&mut self, id: Uuid, error: &str, at: std::time::SystemTime, cx: &mut Context<Self>) {
        self.tasks.remove(&id);
        self.failed_at.insert(id, at);
        self.sessions.insert(id, Session::Failed(error.to_string()));
        cx.emit(RegistryEvent::StatusChanged(id));
        cx.notify();
    }

    /// For headless tests: whose words the failed connect of `id` carries.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_failed_by_for_test(&mut self, id: Uuid, by: jnana_db::Speaker, cx: &mut Context<Self>) {
        self.failed_by.insert(id, by);
        cx.emit(RegistryEvent::StatusChanged(id));
        cx.notify();
    }

    /// For headless tests: makes `id` active without connecting it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_active_for_test(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.active = Some(id);
        cx.emit(RegistryEvent::ActiveChanged(Some(id)));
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

    /// The worst link of the connection's sessions (`Lost` > `Reconnecting`
    /// > `Connected`). Not the connection's state: that is
    /// [`Self::own_link`], and whether it is lost [`Self::connection_lost`].
    pub fn worst_link(&self, id: Uuid) -> Option<Link> {
        self.projection.link(id)
    }

    /// Board CS: the connection's own link (Connected while any session
    /// is), which the switcher and the connection tab show; a lost session
    /// among live ones is counted by [`Self::lost_sessions`].
    pub fn own_link(&self, id: Uuid) -> Option<Link> {
        self.projection.own_link(id)
    }

    /// Board CS: `id`'s held sessions whose link is lost ("1 session lost").
    pub fn lost_sessions(&self, id: Uuid) -> Vec<SessionKey> {
        self.projection.lost_sessions(id).into_iter().map(|s| SessionKey::new(id, s)).collect()
    }

    /// A session's open transaction, as last published.
    pub fn txn(&self, key: SessionKey) -> Option<&TxnInfo> {
        self.snapshot(key).and_then(|s| s.txn.as_ref())
    }

    /// Whether any session of the connection has an open transaction.
    pub fn any_txn(&self, id: Uuid) -> bool {
        self.projection.connection(id).is_some_and(|c| c.sessions.values().any(|(s, _)| s.as_ref().is_some_and(|s| s.txn.is_some())))
    }

    /// Whether any session of the connection is running a statement, with a
    /// transaction or without one.
    pub fn any_running(&self, id: Uuid) -> bool {
        self.projection.connection(id).is_some_and(|c| c.sessions.values().any(|(s, _)| s.as_ref().is_some_and(|s| s.running.is_some())))
    }

    /// How SQL for connection `id` writes literals: as `own`, the asker's
    /// own session, reads them, else as the server said at sign-in. Never as
    /// a session that is another tab's.
    pub fn literal_style(&self, id: Uuid, own: Option<SessionKey>) -> jnana_db::LiteralStyle {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(style) = own.and_then(|k| self.test_styles.get(&k)) {
            return *style;
        }
        own.and_then(|k| self.user_session(k))
            .map(|s| s.literal_style())
            .or_else(|| self.connection(id).map(|c| c.signin_literal_style()))
            .unwrap_or_default()
    }

    /// How the server reads typed text, by the same rule as
    /// [`Self::literal_style`].
    pub fn server_settings(&self, id: Uuid, own: Option<SessionKey>) -> Option<jnana_db::sql::ServerSettings> {
        match own.and_then(|k| self.user_session(k)) {
            Some(s) => s.server_settings(),
            None => self.connection(id).and_then(|c| c.signin_server_settings()),
        }
    }

    /// Headless tests: `key`'s session writes literals as `style`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_literal_style_for_test(&mut self, key: SessionKey, style: jnana_db::LiteralStyle) {
        self.test_styles.insert(key, style);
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

    /// Query connections the pool may hold: as published once connected,
    /// else the profile's.
    pub fn session_limit(&self, id: Uuid) -> u8 {
        self.pool(id)
            .map(|p| p.limit)
            .or_else(|| self.capabilities(id).map(|c| c.session_limit))
            .or_else(|| self.profile(id).map(|p| p.session_limit()))
            .unwrap_or(jnana_db::DEFAULT_MAX_SESSIONS)
    }

    /// The open query connections of `id`, by id, with what the pool says of them.
    pub fn sessions(&self, id: Uuid) -> Vec<SessionView> {
        let Some(c) = self.projection.connection(id) else { return Vec::new() };
        c.sessions
            .iter()
            .map(|(sid, (state, info))| {
                let key = SessionKey::new(id, *sid);
                let pool = c.pool.as_ref().and_then(|p| p.conn(*sid)).cloned();
                SessionView { key, info: info.clone(), state: state.clone(), pool }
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
    /// `SessionSchemaChanged` when done.
    pub fn set_current_schema(&mut self, key: SessionKey, schema: SharedString, cx: &mut Context<Self>) {
        let Some(user) = self.user_session(key) else { return };
        self.schema_notes.remove(&key);
        let want = schema.clone();
        // The connection's own choice: no tab holds it, so nothing pins.
        let fut = on_tokio(cx, async move { user.set_default_schema(&schema).await });
        cx.spawn(async move |this, cx| {
            let result = fut.await;
            _ = this.update(cx, |this, cx| this.schema_switched(key, want, result, cx));
        })
        .detach();
    }

    /// What to say where `key`'s schema was picked: why the last switch
    /// didn't happen, or that the server hasn't answered it.
    pub fn schema_note(&self, key: SessionKey) -> Option<SharedString> {
        self.schema_notes.get(&key).cloned()
    }

    /// A switch of `key`'s schema to `want` ended with `result`. Announced
    /// even when the server kept the old schema, so the menu shows what
    /// really happened. One the server still owes an answer is waited for.
    fn schema_switched(&mut self, key: SessionKey, want: SharedString, result: anyhow::Result<()>, cx: &mut Context<Self>) {
        let user = self.user_session(key);
        if let Err(e) = &result {
            self.schema_notes.insert(key, format!("{e:#}").into());
        }
        self.announce_schema(key, cx);
        let (Some(user), true) = (user, result.is_err_and(|e| e.is::<jnana_db::SchemaOwed>())) else { return };
        let settled = on_tokio(cx, async move { user.settle_schema().await });
        cx.spawn(async move |this, cx| {
            settled.await;
            _ = this.update(cx, |this, cx| {
                // Gone with its connection: nothing left to say.
                let Some(user) = this.user_session(key) else { return };
                if user.current_schema().as_deref() == Some(want.as_ref()) {
                    this.schema_notes.remove(&key);
                } else {
                    this.schema_notes.insert(key, "The server has answered: the schema is not switched.".into());
                }
                this.announce_schema(key, cx);
            });
        })
        .detach();
    }

    fn announce_schema(&mut self, key: SessionKey, cx: &mut Context<Self>) {
        let current = self.user_session(key).and_then(|u| u.current_schema());
        self.session_schemas.insert(key, current);
        cx.emit(RegistryEvent::SessionSchemaChanged(key.connection));
        cx.notify();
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
            self.schema_notes.remove(&key);
            if !announced.contains(&key.connection) {
                announced.push(key.connection);
                cx.emit(RegistryEvent::SessionSchemaChanged(key.connection));
            }
        }
    }

    /// The database `id`'s open connection was opened on, which is where its
    /// sessions are whatever has been saved since. `None`: not open.
    pub fn opened_database(&self, id: Uuid) -> Option<&str> {
        match self.sessions.get(&id) {
            Some(Session::Connected(c)) => Some(&c.profile.database),
            #[cfg(any(test, feature = "test-support"))]
            Some(Session::Simulated) => self.simulated_databases.get(&id).map(String::as_str),
            _ => None,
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

    /// The person pressed to open `id` (palette, start page, a tab, Save and
    /// connect): an idle one connects as theirs, so that what its SSH tunnel
    /// asks is asked at once. One already open, opening, failed, or saved
    /// without connecting is left to [`Self::set_active`].
    pub fn connect_pressed(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.sync_profiles(cx);
        if self.profile(id).is_some() && !self.hold.contains(&id) && !self.sessions.contains_key(&id) {
            self.connect(id, Asked::ByPerson, cx);
        }
    }

    /// Makes `id` the active connection, connecting it when it has no session.
    pub fn set_active(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.sync_profiles(cx);
        if self.profile(id).is_none() {
            return;
        }
        if !self.hold.remove(&id) && !matches!(self.sessions.get(&id), Some(Session::Connected(_) | Session::Connecting)) {
            self.connect(id, Asked::ByItself, cx);
        }
        if self.active != Some(id) {
            self.active = Some(id);
            cx.emit(RegistryEvent::ActiveChanged(Some(id)));
        }
        cx.notify();
    }

    /// Makes `id` the active connection as a switch does (focus, ⌃⌘1): it
    /// connects as [`Self::set_active`] does, except when its last connect
    /// failed. That one stays Failed with its Retry: a switch never retries
    /// it silently (QA Run 12 continued, defect 5); Retry or an agent's run
    /// does.
    ///
    /// `stopped`: the user stopped its open (Esc on a terminal opening on
    /// it). Never undone by a switch either (Run 12d): it stays as the user
    /// left it until their Retry.
    pub fn switch_to(&mut self, id: Uuid, stopped: bool, cx: &mut Context<Self>) {
        if !stopped && !matches!(self.sessions.get(&id), Some(Session::Failed(_))) {
            self.set_active(id, cx);
            return;
        }
        self.sync_profiles(cx);
        if self.profile(id).is_none() {
            return;
        }
        if self.active != Some(id) {
            self.active = Some(id);
            cx.emit(RegistryEvent::ActiveChanged(Some(id)));
        }
        cx.notify();
    }

    /// Makes `id` the active connection without connecting it: its tab opens
    /// idle and connects when the user asks ("Save without connecting").
    pub fn activate_idle(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.sync_profiles(cx);
        if self.profile(id).is_none() {
            return;
        }
        self.hold.insert(id);
        if self.active != Some(id) {
            self.active = Some(id);
            cx.emit(RegistryEvent::ActiveChanged(Some(id)));
        }
        cx.notify();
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
            cx.emit(RegistryEvent::ActiveChanged(None));
            cx.notify();
        }
    }

    /// Opens a session for the profile on the database runtime.
    /// Whether connecting `id` waits for the saved passwords to load from
    /// the keychain (say [`KEYCHAIN_WAIT`]).
    pub fn waits_for_keychain(&self, id: Uuid) -> bool {
        self.keychain_waits.contains(&id) && matches!(self.sessions.get(&id), Some(Session::Connecting))
    }

    pub fn connect(&mut self, id: Uuid, asked: Asked, cx: &mut Context<Self>) {
        self.connect_leaving(id, asked, None, cx);
    }

    /// The person's connect after the tunnel refused `hop`'s saved password
    /// or passphrase: that one is left out, so the card asks for it and only
    /// what they type is sent. The refused one stays held back.
    pub(crate) fn connect_asking(&mut self, id: Uuid, hop: usize, cx: &mut Context<Self>) {
        self.connect_leaving(id, Asked::ByPerson, Some(hop), cx);
    }

    /// The person's own Connect or Reconnect, written down as theirs.
    fn note_press(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.pressed.insert(id);
        crate::acts::record(crate::acts::Subject::Connection(id), crate::acts::Did::Connected, Some(crate::acts::Who::User), cx);
    }

    /// A lost session came back with nobody's press: on an Automatic
    /// profile that is Jnana's doing.
    fn note_reconnected_itself(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let automatic = self.profile(id).is_some_and(|p| p.reconnect == jnana_db::ReconnectMode::Automatic);
        if automatic && !self.pressed.contains(&id) {
            crate::acts::record(crate::acts::Subject::Connection(id), crate::acts::Did::Connected, Some(crate::acts::Who::Jnana), cx);
        }
    }

    fn connect_leaving(&mut self, id: Uuid, asked: Asked, leave_out: Option<usize>, cx: &mut Context<Self>) {
        self.sync_profiles(cx);
        let Some(profile) = self.profile(id).cloned() else { return };
        if matches!(self.sessions.get(&id), Some(Session::Connecting)) {
            return;
        }
        // A simulated session (headless tests) has no server to connect to.
        #[cfg(any(test, feature = "test-support"))]
        if matches!(self.sessions.get(&id), Some(Session::Simulated)) {
            return;
        }
        // Its failure before this connect, for `cancel_connect`.
        match self.sessions.get(&id) {
            Some(Session::Failed(e)) => {
                let e = e.clone();
                self.before_connect.insert(id, e);
            }
            _ => {
                self.before_connect.remove(&id);
            }
        }
        self.sessions.insert(id, Session::Connecting);
        if asked != Asked::ByItself {
            self.note_press(id, cx);
            crate::ssh_asks::pressed(id, cx);
        }
        // The tunnel's steps, listed from the start.
        self.connect_steps.remove(&id);
        if let Some(ssh) = &profile.ssh {
            let steps = jnana_db::Stage::tunnel_steps(ssh, &profile.host, profile.port)
                .into_iter()
                .map(|stage| SshStep { label: stage.label(profile.engine), state: SshStepState::Waiting })
                .collect();
            self.connect_steps.insert(id, steps);
        }
        let (log, history) = {
            let l = StatementLog::global(cx).read(cx);
            (l.activity().clone(), l.history())
        };
        let task = cx.spawn(async move |this, cx| {
            // A connect right after launch (restored tabs, an agent) waits
            // for the saved password, which loads off the main thread.
            // Meanwhile the status says why (KEYCHAIN_WAIT): macOS may be
            // showing its keychain prompt.
            let mut profile = profile;
            if cx.update(|cx| ProfileStore::global(cx).read(cx).is_loading()) {
                let _ = this.update(cx, |this, cx| {
                    this.keychain_waits.insert(id);
                    cx.emit(RegistryEvent::StatusChanged(id));
                    cx.notify();
                });
                while cx.update(|cx| ProfileStore::global(cx).read(cx).is_loading()) {
                    cx.background_executor().timer(PASSWORDS_POLL).await;
                }
                let _ = this.update(cx, |this, _| this.keychain_waits.remove(&id));
                if let Some(p) = cx.update(|cx| ProfileStore::global(cx).read(cx).profile(id).cloned()) {
                    profile = p;
                }
            }
            // The keychain couldn't be read (denied, or the list failed to
            // load) and this connection's password lives there: fail with
            // why instead of signing in without it.
            let unavailable = cx.update(|cx| ProfileStore::global(cx).read(cx).password_unavailable(&profile));
            // Jnana's own words, where it never reached for the server.
            let ours = unavailable.is_some();
            let opened = match unavailable {
                Some(why) => Err(anyhow::anyhow!(why)),
                None => {
                    // Here, where the password is the loaded one.
                    if asked == Asked::ByPerson {
                        // Refused once, and another program may have changed
                        // it in the keychain since: it is read again before
                        // anything is sent.
                        if jnana_db::was_refused(&profile)
                            && let Some(store) = cx.update(|cx| ProfileStore::global(cx).read(cx).secrets_reader())
                        {
                            let mut fresh = profile.clone();
                            let fresh = cx
                                .background_executor()
                                .spawn(async move {
                                    store.read_secrets_again(&mut fresh);
                                    fresh
                                })
                                .await;
                            cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.take_secrets(&mut profile, &fresh, cx)));
                        }
                    }
                    // After the reading above, which would bring it back.
                    if let Some((ssh, hop)) = profile.ssh.as_mut().zip(leave_out) {
                        match ssh.jumps.get_mut(hop) {
                            Some(jump) => jump.secret.clear(),
                            None => ssh.secret.clear(),
                        }
                    }
                    if asked == Asked::ByPerson {
                        jnana_db::send_again(&profile);
                    }
                    let engine = profile.engine;
                    let (tell, mut told) = futures::channel::mpsc::unbounded();
                    let open = async move {
                        let progress = move |stage, state| {
                            let _ = tell.unbounded_send((stage, state));
                        };
                        let conn = Connection::connect_staged(profile, log, progress).await?;
                        // Every statement the user runs on this session is recorded.
                        conn.set_history(history);
                        anyhow::Ok(conn)
                    };
                    // Pressed by a person: an SSH tunnel may ask them.
                    // Otherwise its question waits and the connect fails.
                    // Cancel drops this task: the connect ends with it, and
                    // so does a program its tunnel runs.
                    let opening = if asked != Asked::ByItself {
                        futures::future::Either::Left(jnana_ui::on_tokio_stoppable(cx, jnana_db::by_person(open)))
                    } else {
                        futures::future::Either::Right(jnana_ui::on_tokio_stoppable(cx, open))
                    };
                    // Its stages end with it: the channel closes then.
                    let steps = async {
                        while let Some((stage, state)) = told.next().await {
                            let _ = this.update(cx, |this, cx| this.note_step(id, engine, stage, state, cx));
                        }
                    };
                    futures::join!(opening, steps).0
                }
            };
            _ = this.update(cx, |this, cx| {
                // Signed in: a found profile no longer says "Needs a password".
                if let Ok(conn) = &opened {
                    let server = conn.info.version.clone();
                    cx.defer(move |cx| {
                        if let Some(d) = crate::Discovery::try_global(cx) {
                            d.update(cx, |d, cx| d.note_connected(id, server, cx));
                        }
                    });
                }
                let status = match opened {
                    Ok(conn) => {
                        this.bridge(id, &conn, cx);
                        // MySQL or MariaDB: the server says which (its mark).
                        if conn.engine() == jnana_db::Engine::MySql {
                            let flavor = jnana_db::Flavor::from_server_version(&conn.info.version);
                            ProfileStore::global(cx).update(cx, |s, cx| s.set_server_flavor(id, flavor, cx));
                        }
                        Session::Connected(conn)
                    }
                    // The driver's "POSITION: n" line is not for reading.
                    Err(e) => {
                        let by = if ours { jnana_db::Speaker::Jnana } else { jnana_db::Speaker::of(&e) };
                        this.failed_by.insert(id, by);
                        this.note_hop(id, e.downcast_ref::<jnana_db::ConnectError>().and_then(refused_hop));
                        Session::Failed(jnana_db::error::without_position(&format!("{e:#}")).into_owned())
                    }
                };
                let connected = matches!(status, Session::Connected(_));
                match &status {
                    Session::Failed(e) => this.failed_steps(id, e),
                    _ => {
                        this.connect_steps.remove(&id);
                    }
                }
                // What the connect found out about the server (phase 11f).
                let reach = match &status {
                    Session::Connected(_) => Some(crate::discovery::Reach::Answering),
                    Session::Failed(e) if jnana_ui::status::is_not_answering(e) => Some(crate::discovery::Reach::NotAnswering {
                        at: std::time::SystemTime::now(),
                        detail: e.lines().next().unwrap_or_default().to_string(),
                    }),
                    _ => None,
                };
                if let Some(reach) = reach
                    && let Some(d) = crate::Discovery::try_global(cx)
                {
                    d.update(cx, |d, cx| d.note_reach(id, reach, cx));
                }
                if matches!(status, Session::Failed(_)) {
                    this.failed_at.insert(id, std::time::SystemTime::now());
                }
                this.sessions.insert(id, status);
                this.tasks.remove(&id);
                if let Some(schema) = this.pending_schema.remove(&id)
                    && connected
                {
                    this.set_current_schema(SessionKey::first(id), schema, cx);
                }
                cx.emit(RegistryEvent::StatusChanged(id));
                // Opening read the session's schema before the bridge listened.
                this.queue_schema_check(cx);
                cx.notify();
            });
        });
        self.tasks.insert(id, task);
        cx.emit(RegistryEvent::StatusChanged(id));
        cx.notify();
    }

    pub fn disconnect(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.tasks.remove(&id);
        self.keychain_waits.remove(&id);
        self.connect_steps.remove(&id);
        self.reconnect_errors.remove(&id);
        self.session_schemas.retain(|k, _| k.connection != id);
        self.schema_notes.retain(|k, _| k.connection != id);
        let had_session = self.sessions.contains_key(&id);
        let with_txn = self.projection.remove(id);
        let had_tabs = self.projection.connection(id).and_then(|c| c.pool.as_ref()).is_some_and(|p| p.busy() > 0 || !p.waiting.is_empty());
        if let Some(Session::Connected(conn)) = self.sessions.remove(&id) {
            // The bridge stays until the stream ends, so the session's last
            // word (`TxnRolledBack { SessionLost }`) still goes out.
            cx.spawn(async move |this, cx| {
                on_tokio(cx, async move { conn.close().await }).await;
                _ = this.update(cx, |this, cx| this.queue_schema_check(cx));
            })
            .detach();
        } else {
            self.bridges.remove(&id);
        }
        if had_session {
            cx.emit(RegistryEvent::StatusChanged(id));
        }
        if had_session || had_tabs {
            cx.emit(RegistryEvent::SessionsChanged(id));
        }
        for session in with_txn {
            cx.emit(RegistryEvent::TxnChanged(SessionKey::new(id, session)));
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
    /// what changed (see [`RegistryEvent`] for the order). A connection
    /// that is no longer `id`'s (closing, replaced) only has its typed
    /// events announced.
    pub(crate) fn apply_events(&mut self, id: Uuid, events: Vec<ConnectionEvent>, cx: &mut Context<Self>) {
        let keep = self.has_live_session(id);
        let changes = self.projection.apply(id, events, keep);
        if changes.is_empty() {
            return;
        }
        if changes.status {
            cx.emit(RegistryEvent::StatusChanged(id));
        }
        if changes.sessions {
            cx.emit(RegistryEvent::SessionsChanged(id));
        }
        for session in changes.txn {
            cx.emit(RegistryEvent::TxnChanged(SessionKey::new(id, session)));
        }
        for (session, typed) in changes.typed {
            let key = SessionKey::new(id, session);
            match &typed {
                Typed::Notice(SessionNotice::Lost { .. }) => {
                    self.pressed.remove(&id);
                }
                Typed::Notice(SessionNotice::Reconnected { .. }) => self.note_reconnected_itself(id, cx),
                _ => {}
            }
            cx.emit(match typed {
                Typed::TxnEnded(ending) => RegistryEvent::TxnEnded(key, ending),
                Typed::Ddl => RegistryEvent::DdlExecuted(id),
                Typed::Notice(notice) => RegistryEvent::SessionNotice(key, notice),
            });
        }
        if changes.activity {
            // A statement may have changed a session's current schema.
            self.queue_schema_check(cx);
        }
        // The last one lost to a closed tunnel may just have gone.
        self.drop_dead_tunnel(id, cx);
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

    /// Checks each session's current schema at the end of the frame, once
    /// for every statement logged until then (a statement may have changed it).
    fn queue_schema_check(&mut self, cx: &mut Context<Self>) {
        if self.schema_check.is_some() {
            return;
        }
        self.schema_check = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SCHEMA_CHECK_FRAME).await;
            _ = this.update(cx, |this, cx| {
                this.schema_check = None;
                this.check_session_schemas(cx);
            });
        }));
    }

    /// Why the connection's lost session ended, as its session knows.
    pub fn lost_end(&self, id: Uuid) -> Option<jnana_db::SessionEnd> {
        self.projection.lost_end(id)
    }

    /// Whether this session was found lost, as last published (one the
    /// registry no longer has isn't).
    pub fn session_lost(&self, key: SessionKey) -> bool {
        self.snapshot(key).is_some_and(|s| s.link == Link::Lost)
    }

    /// Whether the whole connection is lost: it was open, and no session of
    /// it that counts is left. One tab's lost session among live ones is not
    /// this. Its status stays `Connected` until a reconnect replaces it.
    pub fn connection_lost(&self, id: Uuid) -> bool {
        self.has_live_session(id) && self.own_link(id) == Some(Link::Lost)
    }

    /// Whether any of its sessions is lost (a tab's among live ones, or all
    /// of them): there is something for a reconnect to bring back.
    pub fn has_lost_session(&self, id: Uuid) -> bool {
        self.has_live_session(id) && self.worst_link(id) == Some(Link::Lost)
    }

    /// Reconnects every lost session of the connection (the status bar's
    /// Reconnect), keeping the same connection object so open tabs keep
    /// working; connects one that has no connection.
    pub fn reconnect(&mut self, id: Uuid, asked: Asked, cx: &mut Context<Self>) {
        self.reconnect_with(id, asked, Vec::new(), cx);
    }

    /// Whether `key`'s COMMIT waits, unsent, for a server that isn't
    /// answering.
    pub fn commit_unsent(&self, key: SessionKey) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        if self.commit_unsent_for_test.contains(&key) {
            return true;
        }
        self.user_session(key).is_some_and(|s| s.commit_unsent())
    }

    /// For headless tests: `key`'s COMMIT waits for a silent server.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_commit_unsent_for_test(&mut self, key: SessionKey, cx: &mut Context<Self>) {
        self.commit_unsent_for_test.insert(key);
        cx.emit(RegistryEvent::StatusChanged(key.connection));
        cx.notify();
    }

    /// The person's Reconnect when the server has stopped answering some of
    /// `id`'s sessions: the sessions of `seen` are replaced too, and what is
    /// open on them is given up, after they were asked about each one with a
    /// change open ([`jnana_db::Connection::reconnect_giving_up`]).
    pub fn reconnect_giving_up_silent(&mut self, id: Uuid, seen: Vec<SilentSession>, cx: &mut Context<Self>) {
        self.reconnect_with(id, Asked::ByPerson, seen, cx);
    }

    /// The sessions of `id` the server has stopped answering, as they are now.
    pub fn silent_sessions(&self, id: Uuid) -> Vec<SilentSession> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(silent) = self.silent_sessions_for_test.get(&id) {
            return silent.clone();
        }
        self.connection(id).map(|c| c.silent_sessions()).unwrap_or_default()
    }

    /// For headless tests: the server has stopped answering these of `id`'s
    /// sessions.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_silent_sessions_for_test(&mut self, id: Uuid, silent: Vec<SilentSession>, cx: &mut Context<Self>) {
        self.silent_sessions_for_test.insert(id, silent);
        cx.emit(RegistryEvent::StatusChanged(id));
        cx.notify();
    }

    /// Whether the person's Reconnect of `id` would close a silent tunnel
    /// with a change open on it, so it is asked about first.
    pub fn reconnect_asks_first(&self, id: Uuid) -> bool {
        self.tunnel_silent(id) && self.silent_sessions(id).iter().any(|s| s.open)
    }

    fn reconnect_with(&mut self, id: Uuid, asked: Asked, seen: Vec<SilentSession>, cx: &mut Context<Self>) {
        // A Reconnect that asked nothing (a tab's own, the start view's)
        // goes to the window's question first; nothing is done before it.
        if asked == Asked::ByPerson && seen.is_empty() && self.reconnect_asks_first(id) {
            cx.emit(RegistryEvent::ReconnectNeedsAsking(id));
            return;
        }
        // A closed tunnel with nothing on it: there is no session to
        // reconnect, so this is a connect.
        self.drop_dead_tunnel(id, cx);
        let Some(Session::Connected(conn)) = self.sessions.get(&id) else {
            self.connect(id, asked, cx);
            return;
        };
        let conn = conn.clone();
        if asked == Asked::ByPerson {
            self.note_press(id, cx);
            self.send_again(id);
            crate::ssh_asks::pressed(id, cx);
        }
        // Already reconnecting: the session says so as soon as it starts.
        if self.worst_link(id) == Some(Link::Reconnecting) {
            return;
        }
        self.reconnect_errors.remove(&id);
        let started_on = conn.clone();
        let by_person = asked == Asked::ByPerson;
        // A change opened on a silent tunnel while the person was asked: it
        // stays up, and they are asked again.
        let refused = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let told = refused.clone();
        let again = async move {
            // A silent tunnel is closed for the person's Reconnect alone.
            if by_person && conn.close_silent_tunnel(&seen).is_err() {
                told.store(true, std::sync::atomic::Ordering::SeqCst);
                return Ok(());
            }
            let done = conn.reconnect_giving_up(&seen).await;
            done.map_err(|e| (format!("{e:#}"), e.by, refused_hop(&e)))
        };
        let fut = if asked == Asked::ByPerson { futures::future::Either::Left(on_tokio(cx, jnana_db::by_person(again))) } else { futures::future::Either::Right(on_tokio(cx, again)) };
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
                if let Err((e, by, _)) = &result
                    && current
                {
                    this.reconnect_errors.insert(id, (e.clone(), *by));
                }
                let by = result.as_ref().err().map(|(_, by, _)| *by);
                let hop = result.as_ref().err().and_then(|(_, _, hop)| *hop);
                let result = result.map_err(|(e, _, _)| e);
                // Whoever waits for this Reconnect hears that it ended, also
                // where nothing changed.
                if current {
                    cx.emit(RegistryEvent::StatusChanged(id));
                }
                if current && refused.load(std::sync::atomic::Ordering::SeqCst) {
                    cx.emit(RegistryEvent::ReconnectNeedsAsking(id));
                }
                if let Err(e) = result
                    && current
                    && !any_alive
                {
                    let with_txn = this.projection.remove(id);
                    this.failed_at.insert(id, std::time::SystemTime::now());
                    this.failed_by.insert(id, by.unwrap_or_default());
                    this.note_hop(id, hop);
                    this.sessions.insert(id, Session::Failed(e));
                    cx.emit(RegistryEvent::StatusChanged(id));
                    cx.emit(RegistryEvent::SessionsChanged(id));
                    for session in with_txn {
                        cx.emit(RegistryEvent::TxnChanged(SessionKey::new(id, session)));
                    }
                }
                this.queue_schema_check(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // -----------------------------------------------------------------------
    // Tabs and the query connection pool (phase 5a, see `jnana_db::pool`)
    // -----------------------------------------------------------------------

    /// The query connection pool of `id`, as last published.
    pub fn pool(&self, id: Uuid) -> Option<&PoolSnapshot> {
        self.projection.connection(id)?.pool.as_ref()
    }

    /// The UI connection of `id` (schema, completion), as last published.
    pub fn ui_connection(&self, id: Uuid) -> Option<&UiConnection> {
        self.projection.connection(id)?.ui.as_ref()
    }

    /// The query connection `tab` holds now (running on it, or pinned to
    /// it by a transaction or session state), on any connection.
    pub fn session_of(&self, tab: EntityId) -> Option<SessionKey> {
        let who = borrower(tab);
        self.sessions.keys().find_map(|id| {
            let conn = self.pool(*id)?.held_by(who)?;
            Some(SessionKey::new(*id, conn.session))
        })
    }

    /// The tab holding query connection `key`, if any.
    pub fn holder_of(&self, key: SessionKey) -> Option<EntityId> {
        self.pool(key.connection)?.conn(key.session)?.holder.map(|b| EntityId::from(b.0))
    }

    /// The tabs holding `key` (one at most, with the pool).
    pub fn tabs_of(&self, key: SessionKey) -> Vec<EntityId> {
        self.holder_of(key).into_iter().collect()
    }

    /// The open query connection with the lowest id: for connection-wide
    /// reads (the current schema before a tab has run anything).
    pub fn primary(&self, id: Uuid) -> Option<SessionKey> {
        let c = self.projection.connection(id)?;
        c.sessions.keys().next().map(|s| SessionKey::new(id, *s))
    }

    /// A tab's title when it last borrowed a connection.
    pub fn tab_title(&self, tab: EntityId) -> Option<SharedString> {
        self.tab_titles.get(&tab).cloned()
    }

    /// A query connection of `id` for `tab`'s run now, without waiting or
    /// opening one (the one it holds, else a free one when no run waits).
    pub fn try_acquire(&mut self, tab: EntityId, id: Uuid, title: SharedString) -> Option<Lease> {
        let conn = self.connection(id)?;
        self.tab_titles.insert(tab, title);
        conn.try_acquire(borrower(tab))
    }

    /// A query connection of `id` for `tab`'s run: a future that resolves
    /// when one is free (dropping it cancels the wait). `Err(Closed)` when
    /// the connection is not open.
    pub fn acquire(&mut self, tab: EntityId, id: Uuid, title: SharedString) -> Result<Acquire, AcquireError> {
        let conn = self.connection(id).ok_or(AcquireError::Closed)?;
        self.tab_titles.insert(tab, title);
        Ok(conn.acquire(borrower(tab)))
    }

    /// `tab` closed or moved to another connection: what it holds goes back
    /// to the pool (closed when it holds a transaction or session state),
    /// and its waits end, on every connection.
    pub fn release(&mut self, tab: EntityId, cx: &mut Context<Self>) {
        self.tab_titles.remove(&tab);
        for s in self.sessions.values() {
            if let Session::Connected(conn) = s {
                conn.release(borrower(tab));
            }
        }
        cx.notify();
    }

    /// Switches the schema of the connection `lease` holds for its tab (the
    /// connection then stays pinned to the tab); emits
    /// `SessionSchemaChanged` when done.
    pub fn set_schema_on(&mut self, lease: Lease, connection: Uuid, schema: SharedString, cx: &mut Context<Self>) {
        let key = SessionKey::new(connection, lease.id);
        self.schema_notes.remove(&key);
        let want = schema.clone();
        let fut = on_tokio(cx, async move {
            let r = lease.set_current_schema(&schema).await;
            drop(lease);
            r
        });
        cx.spawn(async move |this, cx| {
            let result = fut.await;
            _ = this.update(cx, |this, cx| this.schema_switched(key, want, result, cx));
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
        let log = StatementLog::global(cx).read(cx).activity().clone();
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
        SessionSnapshot { rev, link, txn: None, running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None }
    }

    /// A simulated session's events, the announcements they make and the
    /// status read back.
    fn setup(cx: &mut TestAppContext) -> (Entity<ConnectionRegistry>, Uuid, Rc<RefCell<Vec<RegistryEvent>>>) {
        let entity = cx.update(|cx| install(cx, None, false));
        let id = Uuid::new_v4();
        let seen: Rc<RefCell<Vec<RegistryEvent>>> = Rc::default();
        let log = seen.clone();
        cx.update(|cx| {
            cx.subscribe(&entity, move |_, e: &RegistryEvent, _| log.borrow_mut().push(e.clone())).detach();
            entity.update(cx, |c, cx| c.simulate_session(id, cx));
        });
        seen.borrow_mut().clear();
        (entity, id, seen)
    }

    fn push(cx: &mut TestAppContext, entity: &Entity<ConnectionRegistry>, id: Uuid, events: Vec<SessionEvent>) {
        cx.update(|cx| entity.update(cx, |c, cx| c.push_session_events(id, events, cx)));
    }

    #[gpui_kit::test]
    fn status_and_loss_read_the_projection(cx: &mut TestAppContext) {
        let (entity, id, seen) = setup(cx);
        push(cx, &entity, id, vec![SessionEvent::State(snap(0, Link::Connected))]);
        assert_eq!(*seen.borrow(), vec![RegistryEvent::StatusChanged(id)]);
        cx.update(|cx| {
            let c = entity.read(cx);
            assert_eq!(c.status(id), ConnStatus::Connected);
            assert!(!c.has_lost_session(id) && !c.connection_lost(id) && !c.session_lost(SessionKey::first(id)));
        });
        seen.borrow_mut().clear();
        push(cx, &entity, id, vec![SessionEvent::State(snap(1, Link::Lost))]);
        assert_eq!(*seen.borrow(), vec![RegistryEvent::StatusChanged(id)]);
        cx.update(|cx| {
            let c = entity.read(cx);
            // Its only session: this session, and the whole connection.
            assert!(c.has_lost_session(id) && c.connection_lost(id) && c.session_lost(SessionKey::first(id)));
        });
        push(cx, &entity, id, vec![SessionEvent::State(snap(2, Link::Reconnecting))]);
        cx.update(|cx| assert_eq!(entity.read(cx).status(id), ConnStatus::Connecting));
        // Disconnecting forgets it.
        cx.update(|cx| entity.update(cx, |c, cx| c.disconnect(id, cx)));
        cx.update(|cx| {
            let c = entity.read(cx);
            assert_eq!(c.status(id), ConnStatus::Idle);
            assert!(c.snapshot(SessionKey::first(id)).is_none() && !c.has_lost_session(id));
        });
    }

    /// Stop on an agent's reconnect: the connect in flight goes, and the
    /// connection is as it was before it (canvas terminal-offline).
    #[gpui_kit::test]
    fn a_cancelled_connect_puts_the_earlier_failure_back(cx: &mut TestAppContext) {
        let (entity, id, _) = setup(cx);
        let at = std::time::SystemTime::now();
        cx.update(|cx| {
            entity.update(cx, |c, cx| {
                assert!(!c.cancel_connect(id, cx), "nothing in flight");
                c.fail_for_test(id, "Connection refused", at, cx);
                c.connecting_for_test(id, cx);
            })
        });
        cx.update(|cx| assert_eq!(entity.read(cx).status(id), ConnStatus::Connecting));
        assert!(cx.update(|cx| entity.update(cx, |c, cx| c.cancel_connect(id, cx))));
        cx.update(|cx| {
            let c = entity.read(cx);
            assert_eq!(c.status(id), ConnStatus::Failed("Connection refused".into()));
            assert_eq!(c.failed_at(id), Some(at), "the same failure, not a new one");
        });
        // Never failed before: back to idle.
        let other = Uuid::new_v4();
        cx.update(|cx| entity.update(cx, |c, cx| c.connecting_for_test(other, cx)));
        assert!(cx.update(|cx| entity.update(cx, |c, cx| c.cancel_connect(other, cx))));
        cx.update(|cx| assert_eq!(entity.read(cx).status(other), ConnStatus::Idle));
    }

    /// Defect 5: switching to a connection whose last connect failed keeps
    /// it Failed (with its Retry); it never retries on its own.
    #[gpui_kit::test]
    fn a_switch_never_retries_a_failed_connect(cx: &mut TestAppContext) {
        let (entity, id, _) = setup(cx);
        let at = std::time::SystemTime::now();
        cx.update(|cx| entity.update(cx, |c, cx| c.fail_for_test(id, "Connection refused", at, cx)));
        cx.update(|cx| entity.update(cx, |c, cx| c.switch_to(id, false, cx)));
        cx.update(|cx| {
            let c = entity.read(cx);
            assert_eq!(c.status(id), ConnStatus::Failed("Connection refused".into()));
            assert_eq!(c.failed_at(id), Some(at), "the same failure: nothing was tried");
        });
        // Run 12d: an open the user stopped (Esc) leaves it idle; a switch
        // keeps it so.
        let stopped = Uuid::new_v4();
        cx.update(|cx| entity.update(cx, |c, cx| c.switch_to(stopped, true, cx)));
        cx.update(|cx| assert_eq!(entity.read(cx).status(stopped), ConnStatus::Idle));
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
                RegistryEvent::StatusChanged(id),
                RegistryEvent::SessionNotice(
                    SessionKey::first(id),
                    SessionNotice::Reconnected { epoch: jnana_db::Epoch::for_test(2), not_restored: vec![] }
                ),
                RegistryEvent::DdlExecuted(id),
            ]
        );
    }

    /// A connect made while the saved passwords load waits for them, and
    /// fails with why when the load fails, instead of signing in without
    /// the password or waiting forever.
    #[gpui_kit::test]
    fn a_connect_fails_with_why_when_the_passwords_cant_load(cx: &mut TestAppContext) {
        let registry = cx.update(|cx| install(cx, None, false));
        let dir = std::env::temp_dir().join(format!("jnana-keychain-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let store = Store::at(&dir).with_password_storage(jnana_db::store::PasswordStorage::File);
        std::fs::write(store.connections_path(), "not json").expect("a broken list");
        let profiles = cx.update(|cx| crate::profiles::install(cx, Some(store)));
        cx.update(|cx| assert!(profiles.read(cx).is_loading()));
        let p = ConnectionProfile::new(jnana_db::Engine::Postgres);
        let id = p.id;
        cx.update(|cx| profiles.update(cx, |s, cx| s.save(p, cx)));
        cx.update(|cx| registry.update(cx, |r, cx| r.connect(id, Asked::ByItself, cx)));
        cx.update(|cx| assert_eq!(registry.read(cx).status(id), ConnStatus::Connecting));
        cx.run_until_parked();
        cx.update(|cx| {
            let r = registry.read(cx);
            assert!(matches!(r.status(id), ConnStatus::Failed(ref e) if e.contains("Couldn’t read saved connections")), "{:?}", r.status(id));
            assert!(!r.waits_for_keychain(id), "the wait ended");
        });
    }

    /// A silent tunnel changes what is said, not the connection's status.
    #[gpui_kit::test]
    fn a_silent_tunnel_is_said_and_closes_nothing(cx: &mut TestAppContext) {
        let registry = cx.update(|cx| install(cx, None, false));
        let id = Uuid::new_v4();
        cx.update(|cx| registry.update(cx, |r, cx| {
            let before = r.status(id);
            r.set_tunnel_silent_for_test(id, true, cx);
            assert!(r.tunnel_silent(id));
            assert_eq!(r.status(id), before);
            r.set_tunnel_silent_for_test(id, false, cx);
            assert!(!r.tunnel_silent(id));
        }));
    }

    /// A closed tunnel: never "Connected" once nothing is on it, and the
    /// person's Reconnect (or Answer…) connects afresh.
    #[gpui_kit::test]
    fn a_closed_tunnel_with_no_session_left_is_not_connected(cx: &mut TestAppContext) {
        let registry = cx.update(|cx| install(cx, None, false));
        let profiles = cx.update(|cx| ProfileStore::global(cx));
        let mut p = ConnectionProfile::new(jnana_db::Engine::Postgres);
        p.ssh = Some(jnana_db::SshTunnel::new("bastion.example.invalid", "dana"));
        let id = p.id;
        cx.update(|cx| profiles.update(cx, |s, cx| s.save(p, cx)));
        cx.update(|cx| registry.update(cx, |r, cx| {
            r.simulate_session(id, cx);
            // A session is still there, to be shown as lost.
            r.close_tunnel_for_test(id, cx);
            assert_eq!(r.status(id), ConnStatus::Connected);
            // The pool closes it.
            r.push_connection_events(id, vec![ConnectionEvent::SessionClosed { session: jnana_db::SessionId::FIRST }], cx);
            assert_eq!(r.status(id), ConnStatus::Failed("The SSH tunnel closed.".into()));
            r.reconnect(id, Asked::ByPerson, cx);
            assert_eq!(r.status(id), ConnStatus::Connecting);
            assert!(r.cancel_connect(id, cx));
        }));
    }

    /// The person's press connects an idle connection with its tunnel's
    /// steps listed; one saved without connecting stays as it is.
    #[gpui_kit::test]
    fn a_press_connects_what_is_idle(cx: &mut TestAppContext) {
        let registry = cx.update(|cx| install(cx, None, false));
        let profiles = cx.update(|cx| ProfileStore::global(cx));
        let mut p = ConnectionProfile::new(jnana_db::Engine::Postgres);
        p.ssh = Some(jnana_db::SshTunnel::new("bastion.example.invalid", "dana"));
        let held = ConnectionProfile::new(jnana_db::Engine::Postgres);
        let (id, other) = (p.id, held.id);
        cx.update(|cx| profiles.update(cx, |s, cx| {
            s.save(p, cx);
            s.save(held, cx);
        }));
        cx.update(|cx| registry.update(cx, |r, cx| {
            r.activate_idle(other, cx);
            r.connect_pressed(other, cx);
            assert_eq!(r.status(other), ConnStatus::Idle);
            assert_eq!(r.connect_steps(other), None);
            r.connect_pressed(id, cx);
            assert_eq!(r.status(id), ConnStatus::Connecting);
            assert!(r.connect_steps(id).is_some_and(|steps| steps.len() == 2), "{:?}", r.connect_steps(id));
            assert!(r.cancel_connect(id, cx));
            assert_eq!(r.connect_steps(id), None);
        }));
    }
}
