//! `SchemaCatalog`: each connection's objects, versioned and invalidated by
//! the user's DDL (phase 4 step 7.1; decision D7). The explorer, the palette
//! and completion read the same snapshot; the explorer keeps only tree state.
//!
//! The rules live in a pure core ([`CatalogCore`]), unit-tested without a
//! runtime:
//! - `version` goes up by 1 on every new snapshot and every invalidation;
//! - `DdlExecuted` makes an entry `Stale` (its snapshot still shown); a
//!   `Ready` or `Loading` entry of the active connection reloads 300 ms after
//!   the last DDL, another one when it is next ensured (on activate);
//! - a session back after a loss makes the entry `Stale`, keeping its snapshot;
//! - disconnect, failure or a fresh connect drop the entry.
//!
//! Loads go through the registry's metadata lane (the scheduler), so a
//! headless test's fake lane works unchanged.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global, SharedString, Task};
use jnana_db::{MetaPriority, MetaRequest, SchemaSnapshot};
use uuid::Uuid;

use crate::model::{ConnStatus, ConnectionRegistry, RegistryEvent};
use crate::projection::SessionKey;

/// How long to wait after a schema change before reloading, so a script of
/// DDL statements causes one reload.
pub const DDL_RELOAD_DELAY: Duration = Duration::from_millis(300);

/// Where one connection's catalog stands.
#[derive(Clone, Debug, PartialEq)]
pub enum CatalogState {
    Empty,
    Loading,
    Ready,
    /// Changed on the server since it was read (DDL, a reconnect); the old
    /// snapshot is still shown.
    Stale,
    Failed(SharedString),
}

/// One connection's catalog.
#[derive(Clone, Debug)]
pub struct CatalogEntry {
    pub version: u64,
    pub snapshot: Option<Arc<SchemaSnapshot>>,
    pub state: CatalogState,
}

/// What [`SchemaCatalog`] announces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogEvent {
    /// The entry of `connection` changed (a new snapshot, an invalidation,
    /// loading, a failure, dropped): rebuild when `version` differs from the
    /// one a view was built from.
    Changed { connection: Uuid, version: u64 },
}

// ---------------------------------------------------------------------------
// The pure core
// ---------------------------------------------------------------------------

/// What happened, as the core reads it.
#[derive(Debug, Clone)]
pub enum CatalogInput {
    /// A reader wants the objects (loads when Empty, Stale or Failed).
    Ensure { id: Uuid, priority: MetaPriority },
    /// Refresh: reload now, even when Ready.
    Reload { id: Uuid },
    /// Load `load` answered.
    Loaded { id: Uuid, load: u64, result: Result<Arc<SchemaSnapshot>, SharedString> },
    /// The row estimates and sizes of load `load` answered, after its names.
    SizesLoaded { id: Uuid, load: u64, snapshot: Arc<SchemaSnapshot> },
    /// The user's DDL succeeded on `id`; `active` is whether it is in front.
    Ddl { id: Uuid, active: bool },
    /// The debounce after the last DDL ran out.
    ReloadDue { id: Uuid },
    /// The connection's link changed.
    Link { id: Uuid, link: CatalogLink },
}

/// The connection's link, as the catalog reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogLink {
    Connected,
    /// Lost, or reconnecting after a loss.
    Lost,
    /// Disconnected, failed, or connecting afresh.
    Gone,
}

/// What the core asks the entity to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogOutput {
    /// Read the objects (`fresh`: from a read that starts now).
    Load { id: Uuid, load: u64, fresh: bool, priority: MetaPriority },
    /// Start (or restart) the DDL debounce.
    ScheduleReload { id: Uuid },
    /// Announce [`CatalogEvent::Changed`].
    Changed { id: Uuid, version: u64 },
}

/// The catalog's rules (see the module docs).
#[derive(Default)]
pub struct CatalogCore {
    entries: HashMap<Uuid, CatalogEntry>,
    /// Versions outlive dropped entries, so a version never repeats.
    versions: HashMap<Uuid, u64>,
    /// The load each entry waits for (older answers are dropped).
    loads: HashMap<Uuid, u64>,
    /// The load each entry's snapshot came from.
    shown: HashMap<Uuid, u64>,
    last_load: u64,
    /// Connections seen lost, so their return makes the entry stale.
    lost: HashSet<Uuid>,
}

impl CatalogCore {
    pub fn get(&self, id: Uuid) -> Option<&CatalogEntry> {
        self.entries.get(&id)
    }

    fn bump(&mut self, id: Uuid) -> u64 {
        let v = self.versions.entry(id).or_default();
        *v += 1;
        let v = *v;
        if let Some(e) = self.entries.get_mut(&id) {
            e.version = v;
        }
        v
    }

    fn entry(&mut self, id: Uuid) -> &mut CatalogEntry {
        let version = self.versions.get(&id).copied().unwrap_or(0);
        self.entries.entry(id).or_insert(CatalogEntry { version, snapshot: None, state: CatalogState::Empty })
    }

    fn start_load(&mut self, id: Uuid, fresh: bool, priority: MetaPriority, out: &mut Vec<CatalogOutput>) {
        self.last_load += 1;
        let load = self.last_load;
        self.loads.insert(id, load);
        self.entry(id).state = CatalogState::Loading;
        out.push(CatalogOutput::Load { id, load, fresh, priority });
    }

    pub fn apply(&mut self, input: CatalogInput) -> Vec<CatalogOutput> {
        let mut out = Vec::new();
        match input {
            CatalogInput::Ensure { id, priority } => {
                let state = self.entry(id).state.clone();
                match state {
                    CatalogState::Empty | CatalogState::Failed(_) => self.start_load(id, false, priority, &mut out),
                    CatalogState::Stale => self.start_load(id, true, priority, &mut out),
                    CatalogState::Loading | CatalogState::Ready => {}
                }
            }
            CatalogInput::Reload { id } => self.start_load(id, true, MetaPriority::Soon, &mut out),
            CatalogInput::Loaded { id, load, result } => {
                if self.loads.get(&id) != Some(&load) || !self.entries.contains_key(&id) {
                    return out;
                }
                self.loads.remove(&id);
                let e = self.entry(id);
                match result {
                    Ok(snapshot) => {
                        e.snapshot = Some(snapshot);
                        e.state = CatalogState::Ready;
                        self.shown.insert(id, load);
                    }
                    Err(message) => e.state = CatalogState::Failed(message),
                }
                let version = self.bump(id);
                out.push(CatalogOutput::Changed { id, version });
            }
            CatalogInput::SizesLoaded { id, load, snapshot } => {
                // Only for the list still shown, unchanged since.
                if self.shown.get(&id) != Some(&load) {
                    return out;
                }
                let Some(e) = self.entries.get_mut(&id).filter(|e| e.state == CatalogState::Ready) else { return out };
                e.snapshot = Some(snapshot);
                let version = self.bump(id);
                out.push(CatalogOutput::Changed { id, version });
            }
            CatalogInput::Ddl { id, active } => {
                let Some(e) = self.entries.get_mut(&id) else { return out };
                // Every DDL of the active connection restarts the debounce:
                // one reload, 300 ms after the last one.
                let reload = matches!(e.state, CatalogState::Ready | CatalogState::Loading | CatalogState::Stale) && active;
                e.state = CatalogState::Stale;
                // A load under way read the schema before the DDL.
                self.loads.remove(&id);
                let version = self.bump(id);
                out.push(CatalogOutput::Changed { id, version });
                if reload {
                    out.push(CatalogOutput::ScheduleReload { id });
                }
            }
            CatalogInput::ReloadDue { id } => {
                if self.entries.get(&id).is_some_and(|e| e.state == CatalogState::Stale) {
                    self.start_load(id, true, MetaPriority::Soon, &mut out);
                }
            }
            CatalogInput::Link { id, link } => match link {
                CatalogLink::Lost => {
                    self.lost.insert(id);
                }
                CatalogLink::Connected => {
                    if self.lost.remove(&id)
                        && let Some(e) = self.entries.get_mut(&id)
                    {
                        // Back after a loss: the schema may have changed meanwhile.
                        e.state = CatalogState::Stale;
                        self.loads.remove(&id);
                        let version = self.bump(id);
                        out.push(CatalogOutput::Changed { id, version });
                    }
                }
                CatalogLink::Gone => {
                    self.lost.remove(&id);
                    self.loads.remove(&id);
                    self.shown.remove(&id);
                    if self.entries.remove(&id).is_some() {
                        let version = self.bump(id);
                        out.push(CatalogOutput::Changed { id, version });
                    }
                }
            },
        }
        out
    }
}

// ---------------------------------------------------------------------------
// The entity
// ---------------------------------------------------------------------------

/// The schema catalogs of every connection. One entity, stored as a global.
pub struct SchemaCatalog {
    core: CatalogCore,
    loads: HashMap<Uuid, Task<()>>,
    /// Sizes being read after their names.
    sizes: HashMap<Uuid, Task<()>>,
    debounce: HashMap<Uuid, Task<()>>,
    _subscription: gpui_kit::Subscription,
}

pub(crate) struct GlobalCatalog(Entity<SchemaCatalog>);
impl Global for GlobalCatalog {}

impl EventEmitter<CatalogEvent> for SchemaCatalog {}

pub(crate) fn install(cx: &mut App, registry: &Entity<ConnectionRegistry>) -> Entity<SchemaCatalog> {
    let registry = registry.clone();
    let entity = cx.new(|cx: &mut Context<SchemaCatalog>| SchemaCatalog {
        core: CatalogCore::default(),
        loads: HashMap::new(),
        sizes: HashMap::new(),
        debounce: HashMap::new(),
        _subscription: cx.subscribe(&registry, SchemaCatalog::on_registry_event),
    });
    cx.set_global(GlobalCatalog(entity.clone()));
    entity
}

impl SchemaCatalog {
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<GlobalCatalog>().0.clone()
    }

    pub fn get(&self, id: Uuid) -> Option<&CatalogEntry> {
        self.core.get(id)
    }

    /// The objects as last read (also while stale or reloading).
    pub fn snapshot(&self, id: Uuid) -> Option<Arc<SchemaSnapshot>> {
        self.core.get(id).and_then(|e| e.snapshot.clone())
    }

    /// The entry's version (0 before anything was read).
    pub fn version(&self, id: Uuid) -> u64 {
        self.core.get(id).map_or(0, |e| e.version)
    }

    /// Loads when Empty, Stale or Failed (one load per connection at a time,
    /// `list_objects` at `priority`).
    pub fn ensure(&mut self, id: Uuid, priority: MetaPriority, cx: &mut Context<Self>) {
        self.apply(CatalogInput::Ensure { id, priority }, cx);
    }

    /// Refresh: reloads now even when Ready. The foreign keys read are
    /// forgotten with it.
    pub fn reload(&mut self, id: Uuid, cx: &mut Context<Self>) {
        crate::keys::ForeignKeys::global(cx).update(cx, |k, cx| k.forget(id, cx));
        self.apply(CatalogInput::Reload { id }, cx);
    }

    /// The schemas of the snapshot with their object counts, in the
    /// snapshot's order, for the location row's schema menu. The session's
    /// current schema is listed (with 0) even when it holds no tables. Empty
    /// until the objects are loaded.
    pub fn schema_names(&self, id: Uuid, cx: &App) -> Vec<(SharedString, usize)> {
        let mut out: Vec<(SharedString, usize)> = Vec::new();
        if let Some(snapshot) = self.snapshot(id) {
            for o in &snapshot.objects {
                match out.last_mut() {
                    Some((name, n)) if name.as_ref() == o.schema => *n += 1,
                    _ => out.push((o.schema.clone().into(), 1)),
                }
            }
        }
        let connections = ConnectionRegistry::global(cx).read(cx);
        if let Some(current) = connections.current_schema(connections.primary(id).unwrap_or(SessionKey::first(id)))
            && !out.iter().any(|(name, _)| *name == current)
        {
            out.push((current, 0));
        }
        out
    }

    fn apply(&mut self, input: CatalogInput, cx: &mut Context<Self>) {
        for output in self.core.apply(input) {
            match output {
                CatalogOutput::Changed { id, version } => {
                    cx.emit(CatalogEvent::Changed { connection: id, version });
                    cx.notify();
                }
                CatalogOutput::ScheduleReload { id } => {
                    let task = cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(DDL_RELOAD_DELAY).await;
                        _ = this.update(cx, |this, cx| {
                            this.debounce.remove(&id);
                            this.apply(CatalogInput::ReloadDue { id }, cx);
                        });
                    });
                    self.debounce.insert(id, task);
                }
                CatalogOutput::Load { id, load, fresh, priority } => self.load(id, load, fresh, priority, cx),
            }
        }
    }

    fn load(&mut self, id: Uuid, load: u64, fresh: bool, priority: MetaPriority, cx: &mut Context<Self>) {
        let Some(meta) = ConnectionRegistry::global(cx).read(cx).metadata(id) else {
            self.core.apply(CatalogInput::Link { id, link: CatalogLink::Gone });
            return;
        };
        let req = match priority {
            MetaPriority::Later => MetaRequest::later(),
            MetaPriority::Soon => MetaRequest::soon(),
            MetaPriority::Now => MetaRequest::now(None),
        };
        let request = if fresh { req.fresh() } else { req };
        // Where sizes are slow, the panel gets the names first and the
        // sizes fill in.
        let names_first = meta.object_names_first();
        let ticket = if names_first { meta.list_object_names(request) } else { meta.list_objects(request) };
        let task = cx.spawn(async move |this, cx| {
            let result = ticket.await;
            _ = this.update(cx, |this, cx| {
                this.loads.remove(&id);
                let named = names_first && result.is_ok();
                let result = result.map(|o| Arc::new(SchemaSnapshot::new((*o).clone()))).map_err(|e| SharedString::from(e.to_string()));
                this.apply(CatalogInput::Loaded { id, load, result }, cx);
                if named {
                    this.load_sizes(id, load, fresh, cx);
                }
            });
        });
        self.loads.insert(id, task);
    }

    /// The row estimates and sizes, behind every other read. A failure
    /// leaves the names as they are (Activity has it).
    fn load_sizes(&mut self, id: Uuid, load: u64, fresh: bool, cx: &mut Context<Self>) {
        let Some(meta) = ConnectionRegistry::global(cx).read(cx).metadata(id) else { return };
        let req = MetaRequest::later();
        let ticket = meta.list_objects(if fresh { req.fresh() } else { req });
        let task = cx.spawn(async move |this, cx| {
            let Ok(objects) = ticket.await else { return };
            _ = this.update(cx, |this, cx| {
                let snapshot = Arc::new(SchemaSnapshot::new((*objects).clone()));
                this.apply(CatalogInput::SizesLoaded { id, load, snapshot }, cx);
            });
        });
        self.sizes.insert(id, task);
    }

    fn on_registry_event(&mut self, registry: Entity<ConnectionRegistry>, event: &RegistryEvent, cx: &mut Context<Self>) {
        match event {
            RegistryEvent::DdlExecuted(id) => {
                let active = registry.read(cx).active() == Some(*id);
                self.apply(CatalogInput::Ddl { id: *id, active }, cx);
            }
            RegistryEvent::StatusChanged(id) => {
                let r = registry.read(cx);
                let was_lost = self.core.lost.contains(id);
                let link = match r.status(*id) {
                    ConnStatus::Connected if r.has_lost_session(*id) => CatalogLink::Lost,
                    ConnStatus::Connected => CatalogLink::Connected,
                    // Reconnecting a lost session keeps the entry.
                    ConnStatus::Connecting if was_lost => CatalogLink::Lost,
                    _ => CatalogLink::Gone,
                };
                self.apply(CatalogInput::Link { id: *id, link }, cx);
            }
            _ => {}
        }
    }

    /// For headless tests: the catalog's rules as they stand.
    #[cfg(any(test, feature = "test-support"))]
    pub fn core(&self) -> &CatalogCore {
        &self.core
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod entity {
        use gpui_kit::TestAppContext;
        use jnana_db::{DbObject, ObjectKind, SessionEvent};

        use super::super::*;

        /// Runs the app until `done` holds: the fake metadata answers on the
        /// jnana-db runtime's own thread, which `run_until_parked` does not
        /// wait for.
        fn settle(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                cx.run_until_parked();
                if done(cx) {
                    return;
                }
                assert!(std::time::Instant::now() < until, "timed out waiting for {what}");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }

        fn object(name: &str) -> DbObject {
            DbObject { schema: "public".into(), name: name.into(), kind: ObjectKind::Table, row_estimate: None, size_bytes: None }
        }

        /// Where sizes are slow (MariaDB), the list shows from the names and
        /// the row estimates and sizes fill in.
        #[gpui_kit::test]
        fn names_show_before_sizes(cx: &mut TestAppContext) {
            cx.executor().allow_parking();
            let registry = cx.update(|cx| crate::model::install(cx, None, false));
            let id = Uuid::new_v4();
            let fake = cx.update(|cx| {
                registry.update(cx, |r, cx| {
                    r.simulate_session(id, cx);
                    let fake = r.simulate_metadata(id);
                    fake.set_objects(vec![DbObject { row_estimate: Some(7), size_bytes: Some(4096), ..object("orders") }]);
                    fake.set_names_first(true);
                    fake.ungate_objects();
                    fake
                })
            });
            let catalog = cx.update(|cx| SchemaCatalog::global(cx));
            cx.update(|cx| catalog.update(cx, |c, cx| c.ensure(id, MetaPriority::Soon, cx)));
            let size = |cx: &mut TestAppContext| {
                cx.update(|cx| catalog.read(cx).snapshot(id).map(|s| (s.objects[0].row_estimate, s.objects[0].size_bytes)))
            };
            settle(cx, "the names", |cx| size(cx).is_some());
            assert_eq!(size(cx), Some((None, None)));
            settle(cx, "the sizes to be asked for", |_| fake.started().len() == 2);
            fake.release();
            settle(cx, "the sizes", |cx| size(cx) == Some((Some(7), Some(4096))));
        }

        /// DdlExecuted → Stale → one reload 300 ms after the last of three
        /// DDL statements; a connection not in front reloads only when ensured.
        #[gpui_kit::test]
        fn ddl_reloads_once_and_only_the_active_one(cx: &mut TestAppContext) {
            // The fake metadata answers from the jnana-db runtime's thread.
            cx.executor().allow_parking();
            let registry = cx.update(|cx| crate::model::install(cx, None, false));
            let (front, other) = (Uuid::new_v4(), Uuid::new_v4());
            let fakes = cx.update(|cx| {
                registry.update(cx, |r, cx| {
                    let mut fakes = Vec::new();
                    for id in [front, other] {
                        r.simulate_session(id, cx);
                        let fake = r.simulate_metadata(id);
                        fake.set_objects(vec![object("orders")]);
                        fake.release();
                        fakes.push(fake);
                    }
                    r.set_active_for_test(front, cx);
                    fakes
                })
            });
            let catalog = cx.update(|cx| SchemaCatalog::global(cx));
            for id in [front, other] {
                cx.update(|cx| catalog.update(cx, |c, cx| c.ensure(id, MetaPriority::Soon, cx)));
            }
            let ready = |cx: &mut TestAppContext, id| cx.update(|cx| catalog.read(cx).get(id).unwrap().state == CatalogState::Ready);
            settle(cx, "both catalogs to load", |cx| ready(cx, front) && ready(cx, other));
            let loads = |_: &mut TestAppContext, i: usize| fakes[i].started().len();
            let before = (loads(cx, 0), loads(cx, 1));
            for id in [front, other] {
                for n in 0..3 {
                    cx.update(|cx| {
                        registry.update(cx, |r, cx| {
                            r.push_session_events(id, vec![SessionEvent::DdlExecuted { statement: format!("CREATE TABLE t{n} (a int)") }], cx)
                        })
                    });
                }
            }
            cx.run_until_parked();
            cx.update(|cx| assert_eq!(catalog.read(cx).get(front).unwrap().state, CatalogState::Stale));
            // A later DDL restarts the wait: nothing at 300 ms after the first.
            cx.executor().advance_clock(DDL_RELOAD_DELAY / 2);
            cx.update(|cx| {
                registry.update(cx, |r, cx| {
                    r.push_session_events(front, vec![SessionEvent::DdlExecuted { statement: "DROP TABLE t0".into() }], cx)
                })
            });
            cx.run_until_parked();
            cx.executor().advance_clock(DDL_RELOAD_DELAY / 2);
            cx.run_until_parked();
            assert_eq!(loads(cx, 0), before.0, "still waiting after the later DDL");
            cx.executor().advance_clock(DDL_RELOAD_DELAY);
            settle(cx, "the reload", |cx| ready(cx, front));
            assert_eq!(loads(cx, 0), before.0 + 1, "one reload for three DDL statements");
            assert_eq!(loads(cx, 1), before.1, "not in front: no reload yet");
            cx.update(|cx| catalog.update(cx, |c, cx| c.ensure(other, MetaPriority::Later, cx)));
            settle(cx, "the reload on activate", |cx| ready(cx, other));
            assert_eq!(loads(cx, 1), before.1 + 1, "reloaded on activate");
        }
    }

    fn snapshot() -> Arc<SchemaSnapshot> {
        Arc::new(SchemaSnapshot::new(Vec::new()))
    }

    #[test]
    fn loads_once_and_versions_grow() {
        let mut core = CatalogCore::default();
        let id = Uuid::new_v4();
        let out = core.apply(CatalogInput::Ensure { id, priority: MetaPriority::Soon });
        assert_eq!(out, [CatalogOutput::Load { id, load: 1, fresh: false, priority: MetaPriority::Soon }]);
        // One load per connection at a time.
        assert!(core.apply(CatalogInput::Ensure { id, priority: MetaPriority::Soon }).is_empty());
        let out = core.apply(CatalogInput::Loaded { id, load: 1, result: Ok(snapshot()) });
        assert_eq!(out, [CatalogOutput::Changed { id, version: 1 }]);
        assert_eq!(core.get(id).unwrap().state, CatalogState::Ready);
        assert!(core.apply(CatalogInput::Ensure { id, priority: MetaPriority::Soon }).is_empty(), "ready");
        // Refresh reloads even when ready, from a fresh read.
        let out = core.apply(CatalogInput::Reload { id });
        assert!(matches!(out[0], CatalogOutput::Load { fresh: true, .. }));
    }

    #[test]
    fn ddl_makes_it_stale_and_the_active_one_reloads() {
        let mut core = CatalogCore::default();
        let (front, other) = (Uuid::new_v4(), Uuid::new_v4());
        for id in [front, other] {
            core.apply(CatalogInput::Ensure { id, priority: MetaPriority::Soon });
        }
        core.apply(CatalogInput::Loaded { id: front, load: 1, result: Ok(snapshot()) });
        core.apply(CatalogInput::Loaded { id: other, load: 2, result: Ok(snapshot()) });
        // Three DDL statements in a row: each restarts the debounce; one reload.
        for _ in 0..3 {
            let out = core.apply(CatalogInput::Ddl { id: front, active: true });
            assert!(out.contains(&CatalogOutput::ScheduleReload { id: front }), "every DDL restarts the timer");
        }
        assert_eq!(core.get(front).unwrap().state, CatalogState::Stale);
        assert!(core.get(front).unwrap().snapshot.is_some(), "the old snapshot stays shown");
        let out = core.apply(CatalogInput::ReloadDue { id: front });
        assert!(matches!(out[..], [CatalogOutput::Load { fresh: true, .. }]));
        assert!(core.apply(CatalogInput::ReloadDue { id: front }).is_empty(), "one reload");
        // Not in front: stale until ensured (on activate).
        let out = core.apply(CatalogInput::Ddl { id: other, active: false });
        assert!(!out.iter().any(|o| matches!(o, CatalogOutput::ScheduleReload { .. })));
        let out = core.apply(CatalogInput::Ensure { id: other, priority: MetaPriority::Later });
        assert!(matches!(out[..], [CatalogOutput::Load { fresh: true, priority: MetaPriority::Later, .. }]));
    }

    #[test]
    fn a_load_from_before_the_ddl_is_dropped() {
        let mut core = CatalogCore::default();
        let id = Uuid::new_v4();
        core.apply(CatalogInput::Ensure { id, priority: MetaPriority::Soon });
        core.apply(CatalogInput::Ddl { id, active: true });
        assert!(core.apply(CatalogInput::Loaded { id, load: 1, result: Ok(snapshot()) }).is_empty());
        assert_eq!(core.get(id).unwrap().state, CatalogState::Stale);
    }

    #[test]
    fn loss_and_disconnect() {
        let mut core = CatalogCore::default();
        let id = Uuid::new_v4();
        core.apply(CatalogInput::Ensure { id, priority: MetaPriority::Soon });
        core.apply(CatalogInput::Loaded { id, load: 1, result: Ok(snapshot()) });
        assert!(core.apply(CatalogInput::Link { id, link: CatalogLink::Lost }).is_empty());
        let out = core.apply(CatalogInput::Link { id, link: CatalogLink::Connected });
        assert_eq!(out, [CatalogOutput::Changed { id, version: 2 }]);
        assert_eq!(core.get(id).unwrap().state, CatalogState::Stale);
        assert!(core.get(id).unwrap().snapshot.is_some());
        let out = core.apply(CatalogInput::Link { id, link: CatalogLink::Gone });
        assert_eq!(out, [CatalogOutput::Changed { id, version: 3 }]);
        assert!(core.get(id).is_none());
        // A fresh entry keeps counting.
        core.apply(CatalogInput::Ensure { id, priority: MetaPriority::Soon });
        let out = core.apply(CatalogInput::Loaded { id, load: 2, result: Err("nope".into()) });
        assert_eq!(out, [CatalogOutput::Changed { id, version: 4 }]);
        assert_eq!(core.get(id).unwrap().state, CatalogState::Failed("nope".into()));
    }
}
