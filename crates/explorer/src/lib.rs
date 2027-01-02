//! The sidebar: the schema tree of the active connection in sections —
//! Favorites (when it has favorites), Frequently opened (the tables and views
//! opened or queried most in the last 30 days, once there are any), then the schemas (or object types, per Group and sort) →
//! tables and views. Tables and views are leaf rows (phase 21b): their
//! columns are in Table details, where each has Copy name.
//! Connections are tabs in the window's title bar; with none open the sidebar
//! says where to open one.
//!
//! Tables and views open in a table tab (double-click, Enter, or the context
//! menu's Show rows); the shell keeps one table tab per table and selects
//! the front table tab's table here ([`Explorer::reveal_table`]). The tree is virtualised by `Tree`; only expanded branches
//! are materialised, so schemas with thousands of tables stay fast.

mod connections;
mod failure;
mod favorites;
mod frequent;
mod inspector;
mod model;
pub mod twins;

pub use connections::{ConnectionsPage, ConnectionsPageEvent, OpenConnection, PAGE_CONTEXT as CONNECTIONS_PAGE_CONTEXT};
#[cfg(any(test, feature = "test-support"))]
pub use connections::panel_draws;
pub use favorites::favorites_first;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, Size, h_flex, v_flex,
    button::{Button, ButtonVariants as _},
    input::{InputEvent, InputState},
    list::ListItem,
    menu::{PopupMenu, PopupMenuItem},
    tooltip::Tooltip,
    tree::{Tree, TreeEntry, TreeEvent, TreeItem, TreeState},
};
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, ElementId, Entity,
    EventEmitter, FontWeight, Global, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    WeakEntity, Window, WindowId, actions, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::{CatalogEvent, CatalogState, ConnStatus, ConnectionRegistry, ProfileEvent, ProfileStore, RegistryEvent, SchemaCatalog};
use jnana_db::{DbObject, Engine, ObjectKind, ServerInfo, SidebarGroup, SidebarPrefs, SidebarSort, fmt, sql::quote_ident};
use gpui_kit::base::TestSupportExt as _;
use jnana_ui::system::{EmptyState, ErrorNote, IconButton, ListRow, LoadingRow, MarkColumn, ObjectMark, Tone, busy};
use jnana_ui::{tab_icon, tab_icon_box, AppIcon, AppPrefs, ItemAnchor, PanelBar, PanelFilter, Shortcut, StatusDot, actions::{FocusPanelFilter, OpenContextMenu, OpenPalette, RefreshSidebar, ToggleDetails, key_binding}};
use jnana_connections::SessionKey;
use uuid::Uuid;

pub use inspector::{DetailsContext, InspectedObject, Inspector, TableName};
pub use jnana_ui::intent::Intent;
use model::{Query, SchemaGroup};
type Snapshot = jnana_connections::SchemaSnapshot;

actions!(
    explorer,
    [
        /// Open the selected table or view as a preview query.
        PreviewRows,
        /// Copy the selected object's name.
        CopyName,
        /// Copy the selected object's schema-qualified, quoted name.
        CopyQualifiedName,
        /// Reload the tables of the active connection.
        RefreshSchema,
    ]
);

/// Key context of the schema tree.
pub const TREE_CONTEXT: &str = "ExplorerTree";

/// The Database panel's body while its connection isn't connected (phase
/// 21b): the state and Connect are the connection header's.
pub const NOT_CONNECTED: &str = "Tables show here once connected.";

/// Rows a preview query fetches.
const PREVIEW_LIMIT: usize = 100;


struct KeysBound;
impl Global for KeysBound {}

/// Registers the explorer's key bindings. Call once at startup, after
/// `jnana_ui::init`; calling it again is harmless.
pub fn init(cx: &mut App) {
    if cx.has_global::<KeysBound>() {
        return;
    }
    cx.set_global(KeysBound);
    let bindings = [
        key_binding("enter", Box::new(PreviewRows), Some(TREE_CONTEXT), cx),
        key_binding("secondary-c", Box::new(CopyName), Some(TREE_CONTEXT), cx),
        key_binding("secondary-shift-c", Box::new(CopyQualifiedName), Some(TREE_CONTEXT), cx),
        key_binding("f5", Box::new(RefreshSchema), Some(TREE_CONTEXT), cx),
        key_binding("secondary-d", Box::new(favorites::ToggleFavorite), Some(TREE_CONTEXT), cx),
    ];
    cx.bind_keys(bindings);
    connections::bind_keys(cx);
}

/// What the explorer knows about one connection's schema.
#[derive(Default)]
struct SchemaView {
    /// The snapshot `groups` was built from.
    snapshot: Option<Arc<Snapshot>>,
    groups: Vec<SchemaGroup>,
    /// The catalog's version `groups` were built from.
    version: u64,
    /// The catalog is reading the objects.
    loading: bool,
    error: Option<SharedString>,
    expanded: HashSet<SharedString>,
    /// The session's current schema `groups` were built with (listed first).
    current_schema: Option<String>,
    /// Schemas the user collapsed while a filter auto-expands the rest.
    collapsed_while_filtering: HashSet<SharedString>,
    /// Whether the Favorites folder was there at the last rebuild, so it
    /// opens when it first appears.
    favorites_shown: bool,
    /// Likewise for the Frequently opened folder.
    frequent_shown: bool,
}

/// Display data of one materialised tree node, keyed by node id.
#[derive(Clone)]
enum Node {
    Schema { meta: SharedString },
    /// An object-type section (Group by › Object type).
    KindGroup { meta: SharedString },
    /// The Favorites folder.
    Favorites { meta: SharedString },
    /// The Frequently opened folder, after Favorites ("last 30 days").
    Frequent { meta: SharedString },
    Object { index: usize, kind: ObjectKind, meta: SharedString },
    /// A favorite the loaded schema lacks: flagged `missing` once loaded,
    /// not judged while loading.
    Absent { kind: ObjectKind, missing: bool },
}

pub struct Explorer {
    connections: Entity<ConnectionRegistry>,
    filter: Entity<InputState>,
    /// The PanelBar's filter (phase 21b): the field shows after Filter or
    /// ⌘F, and while it holds text.
    panel_filter: Entity<PanelFilter>,
    query: Query,
    tree: Entity<TreeState>,
    views: HashMap<Uuid, SchemaView>,
    nodes: HashMap<SharedString, Node>,
    /// Objects shown in the tree under the current filter.
    shown_objects: usize,
    catalog: Entity<SchemaCatalog>,
    /// Connections seen as lost, for the notice over the tree (the catalog
    /// keeps their objects and reloads them on return).
    lost: HashSet<Uuid>,
    /// Tables open in a query tab of the connection in front, lower-case,
    /// both bare ("orders") and qualified ("public.orders").
    open_tables: HashSet<String>,
    /// The row whose "⋯" menu is open, so its button stays visible.
    menu_open: Option<SharedString>,
    /// Where the selected row is, for ⇧F10.
    menu_anchor: ItemAnchor,
    /// The window has no Table details now: a row's menu greys them.
    details_off: bool,
    /// The table or view last handed to the inspector, so a selection is
    /// followed once.
    followed: Option<SharedString>,
    /// The table of the table tab in front (or of the last one used): the
    /// tree selects it, now or once its connection's tables are loaded.
    revealed: Option<InspectedObject>,
    reveal_pending: bool,
    window: WindowId,
    /// Each connection's frequently opened tables, as History last said.
    frequent: HashMap<Uuid, Vec<jnana_db::history::OftenUsed>>,
    frequent_task: Option<Task<()>>,
    /// When each connection's connect failed this run (the last few), for
    /// "Connection refused, tried 10:07 and 10:08".
    tries: HashMap<Uuid, Vec<std::time::SystemTime>>,
    #[cfg(any(test, feature = "test-support"))]
    renders: usize,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Intent> for Explorer {}

impl Explorer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let connections = ConnectionRegistry::global(cx);
        let catalog = SchemaCatalog::global(cx);
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter, or ? to search"));
        let tree = cx.new(|cx| TreeState::new(cx));
        // Esc in the field folds it and gives focus back to the tree.
        let tree_weak = tree.downgrade();
        let panel_filter = cx.new(|cx| {
            let mut f = PanelFilter::new(filter.clone(), window, cx);
            f.on_fold(move |window, cx| _ = tree_weak.update(cx, |t, cx| t.focus(window, cx)));
            f
        });
        let subscriptions = vec![
            cx.subscribe(&connections, Self::on_connections_event),
            cx.subscribe(&catalog, Self::on_catalog_event),
            cx.subscribe(&ProfileStore::global(cx), |this, profiles, _: &ProfileEvent, cx| {
                let known: HashSet<Uuid> = profiles.read(cx).profiles().iter().map(|p| p.id).collect();
                this.views.retain(|id, _| known.contains(id));
                this.frequent.retain(|id, _| known.contains(id));
                // An import brings statements to History with its profiles.
                this.history_grew(cx);
                cx.notify();
            }),
            // Runs reach History: Frequently opened follows.
            cx.subscribe(&jnana_connections::StatementLog::global(cx), |this, _, event: &jnana_connections::log::LogEvent, cx| {
                if matches!(event, jnana_connections::log::LogEvent::Appended { .. }) {
                    this.history_grew(cx);
                }
            }),
            cx.subscribe(&tree, Self::on_tree_event),
            // The field opens or folds: the bar redraws.
            cx.observe(&panel_filter, |_, _, cx| cx.notify()),
            cx.subscribe_in(&filter, window, |this, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    // "?" in an empty filter hands over to the command palette,
                    // which searches every table and command.
                    if input.read(cx).value() == "?" {
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                        window.dispatch_action(Box::new(jnana_ui::actions::OpenPalette), cx);
                        return;
                    }
                    let query = Query::new(&input.read(cx).value());
                    if query != this.query {
                        this.query = query;
                        if let Some(view) = this.active_view_mut(cx) {
                            view.collapsed_while_filtering.clear();
                        }
                        this.rebuild(cx);
                    }
                }
            }),
            favorites::observe(cx),
            // The window keeps this panel's last drawing until the panel
            // notifies (`cached`): whatever its render reads elsewhere is
            // watched. The tree's selection and open rows:
            cx.observe(&tree, |this, _, cx| {
                this.follow_selection(cx);
                cx.notify();
            }),
            // and the connections: which is in front, their state and profile.
            cx.observe(&connections, |_, _, cx| cx.notify()),
        ];
        let mut subscriptions = subscriptions;
        // What the last check of a connection that can't be reached said.
        if let Some(discovery) = jnana_connections::Discovery::try_global(cx) {
            subscriptions.push(cx.observe(&discovery, |_, _, cx| cx.notify()));
        }
        let mut this = Self {
            connections,
            filter,
            panel_filter,
            query: Query::default(),
            tree,
            views: HashMap::new(),
            nodes: HashMap::new(),
            shown_objects: 0,
            catalog: catalog.clone(),
            lost: HashSet::new(),
            open_tables: HashSet::new(),
            menu_open: None,
            menu_anchor: ItemAnchor::default(),
            details_off: false,
            followed: None,
            revealed: None,
            reveal_pending: false,
            window: window.window_handle().window_id(),
            frequent: HashMap::new(),
            frequent_task: None,
            tries: HashMap::new(),
            #[cfg(any(test, feature = "test-support"))]
            renders: 0,
            _subscriptions: subscriptions,
        };
        this.ensure_loaded(cx);
        this.rebuild(cx);
        this
    }

    /// How often the panel has been drawn (headless tests).
    #[cfg(any(test, feature = "test-support"))]
    pub fn renders(&self) -> usize {
        self.renders
    }

    /// The container level the active connection's catalog declares (the
    /// schema level when none is active).
    fn container_level(&self, cx: &App) -> &'static jnana_db::ContainerLevel {
        self.active(cx)
            .and_then(|id| self.connections.read(cx).profile(id).map(|p| p.engine.capabilities().catalog.container()))
            .unwrap_or(&jnana_db::engine::SCHEMA_LEVEL)
    }

    fn active(&self, cx: &App) -> Option<Uuid> {
        self.connections.read(cx).active()
    }

    fn active_view_mut(&mut self, cx: &App) -> Option<&mut SchemaView> {
        let id = self.active(cx)?;
        self.views.get_mut(&id)
    }

    /// The table or view selected in the tree (under its schema or
    /// Favorites), for ⌘I and the inspector.
    pub fn selected_object(&self, cx: &App) -> Option<InspectedObject> {
        let node = self.selected_node(cx)?;
        let (id, obj) = self.any_object(&node, cx)?;
        Some((id, obj.schema.into(), obj.name.into()))
    }

    /// Whether a row's "Table details" is greyed: the window's to say, read
    /// when the menu opens.
    pub fn set_details_off(&mut self, off: bool) {
        self.details_off = off;
    }

    /// Selects `object` in the tree and scrolls it into view, opening its
    /// section: the table of the table tab in front. A favorite binds to its
    /// row under Favorites, unless the row it was opened from (either one) is
    /// selected already ([`favorites::binding_rows`] decides). Waits for the
    /// tables of its connection when they are not loaded yet.
    pub fn reveal_table(&mut self, object: Option<InspectedObject>, cx: &mut Context<Self>) {
        self.reveal_pending = object.is_some();
        self.revealed = object;
        self.apply_reveal(cx);
    }

    /// The table the shell asked the tree to select ([`Self::reveal_table`]).
    pub fn revealed_table(&self) -> Option<&InspectedObject> {
        self.revealed.as_ref()
    }

    fn apply_reveal(&mut self, cx: &mut Context<Self>) {
        if !self.reveal_pending {
            return;
        }
        let Some((connection, schema, name)) = self.revealed.clone() else { return };
        if self.active(cx) != Some(connection) {
            return;
        }
        let filtering = !self.query.is_empty();
        let favorite = self.is_favorite(connection, &schema, &name, cx);
        let Some(view) = self.views.get(&connection) else { return };
        let Some(snapshot) = view.snapshot.clone() else { return };
        self.reveal_pending = false;
        let objects = &snapshot.objects;
        let Some(index) = objects.iter().position(|o| o.schema == schema.as_ref() && o.name == name.as_ref()) else {
            return;
        };
        let section = view.groups.iter().find(|g| g.objects.contains(&index)).map(|g| g.id());
        let table = model::object_id(&[&schema], &name);
        // The shell shows this table in the inspector already.
        self.followed = Some(table.clone());
        // Opened from one of its rows (or already bound): that row stays.
        let selected = self.selected_node(cx).filter(|node| {
            model::canonical_id(node) == table && matches!(self.nodes.get(node), Some(Node::Object { .. }))
        });
        if let Some(node) = selected {
            self.select_row(&node, cx);
            return;
        }
        // Else its row under Favorites when it is one, then under its section,
        // opening the folder that holds it.
        for (node, folder) in favorites::binding_rows(favorite, &table, section) {
            let Some(view) = self.views.get_mut(&connection) else { return };
            let opened = folder.is_some_and(|folder| {
                if filtering { view.collapsed_while_filtering.remove(&folder) } else { view.expanded.insert(folder) }
            });
            if opened {
                self.rebuild(cx);
            }
            if self.select_row(&node, cx) {
                return;
            }
        }
    }

    /// Selects tree row `node` and scrolls it to the middle; false when the
    /// tree does not show it.
    fn select_row(&mut self, node: &SharedString, cx: &mut Context<Self>) -> bool {
        let shown = self.tree.update(cx, |tree, cx| {
            let ix = tree.index_of(node)?;
            tree.set_selected_index(Some(ix), cx);
            tree.scroll_to_item(ix, gpui_kit::ScrollStrategy::Center);
            Some(())
        });
        cx.notify();
        shown.is_some()
    }

    /// The inspector of this window follows the selected table or view.
    fn follow_selection(&mut self, cx: &mut Context<Self>) {
        let node = self.selected_node(cx).filter(|n| matches!(self.nodes.get(n), Some(Node::Object { .. })));
        let Some(node) = node else { return };
        let canonical = model::canonical_id(&node);
        if self.followed.as_ref() == Some(&canonical) {
            return;
        }
        let Some(object) = self.selected_object(cx) else { return };
        self.followed = Some(canonical);
        inspector::follow(self.window, object, cx);
    }

    /// Table details (row menu): shows `node` in the inspector, opening it.
    fn show_details(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let Some((connection, obj)) = self.any_object(node, cx) else { return };
        self.followed = Some(model::canonical_id(node));
        cx.emit(Intent::ShowDetails { connection, schema: obj.schema.into(), name: obj.name.into() });
    }

    /// The Group and sort choices (saved with the preferences).
    fn sidebar_prefs(cx: &App) -> SidebarPrefs {
        cx.try_global::<AppPrefs>().map(|p| p.prefs().sidebar).unwrap_or_default()
    }

    fn set_sidebar_prefs(&mut self, edit: impl FnOnce(&mut SidebarPrefs), cx: &mut Context<Self>) {
        if cx.try_global::<AppPrefs>().is_none() {
            return;
        }
        AppPrefs::update(cx, |p| edit(&mut p.sidebar));
        self.regroup_all(cx);
    }

    /// Rebuilds every view's sections from its snapshot (grouping, sorting or
    /// the current schema changed).
    fn regroup_all(&mut self, cx: &mut Context<Self>) {
        let prefs = Self::sidebar_prefs(cx);
        let ids: Vec<Uuid> = self.views.keys().copied().collect();
        for id in ids {
            let Some(server) = self.server(id, cx) else { continue };
            let current = self.current_schema(id, cx);
            if let Some(view) = self.views.get_mut(&id)
                && let Some(snapshot) = view.snapshot.clone()
            {
                Self::apply_snapshot(view, snapshot, &server, current, prefs);
            }
        }
        self.rebuild(cx);
    }

    fn on_connections_event(&mut self, _: Entity<ConnectionRegistry>, event: &RegistryEvent, cx: &mut Context<Self>) {
        match event {
            RegistryEvent::StatusChanged(id) => {
                // The notice over the tree: lost, or reconnecting after a loss.
                let (status, lost) = {
                    let c = self.connections.read(cx);
                    (c.status(*id), c.connection_lost(*id))
                };
                let keep = match status {
                    ConnStatus::Connected => lost,
                    ConnStatus::Connecting => lost || self.lost.contains(id),
                    _ => false,
                };
                if keep {
                    self.lost.insert(*id);
                } else {
                    self.lost.remove(id);
                }
                if matches!(status, ConnStatus::Idle | ConnStatus::Failed(_)) {
                    self.views.remove(id);
                }
                match status {
                    ConnStatus::Failed(_) => {
                        let tries = self.tries.entry(*id).or_default();
                        tries.push(std::time::SystemTime::now());
                        let extra = tries.len().saturating_sub(2);
                        tries.drain(..extra);
                    }
                    ConnStatus::Connected => {
                        self.tries.remove(id);
                    }
                    _ => {}
                }
                self.ensure_loaded(cx);
                if self.active(cx) == Some(*id) {
                    self.rebuild(cx);
                }
                cx.notify();
            }
            RegistryEvent::ActiveChanged(_) => {
                self.ensure_loaded(cx);
                self.rebuild(cx);
            }
            // The session's schema leads the tree and opens.
            RegistryEvent::SessionSchemaChanged(id) => {
                let prefs = Self::sidebar_prefs(cx);
                let Some(server) = self.server(*id, cx) else { return };
                let current = self.current_schema(*id, cx);
                if let Some(view) = self.views.get_mut(id)
                    && let Some(snapshot) = view.snapshot.clone()
                {
                    Self::apply_snapshot(view, snapshot, &server, current, prefs);
                    if self.active(cx) == Some(*id) {
                        self.rebuild(cx);
                    }
                }
            }
            _ => {}
        }
    }

    /// The catalog of a connection changed: rebuild from it when its
    /// version is not the one the tree was built from.
    fn on_catalog_event(&mut self, _: Entity<SchemaCatalog>, event: &CatalogEvent, cx: &mut Context<Self>) {
        let CatalogEvent::Changed { connection, version } = *event;
        if self.views.get(&connection).is_some_and(|v| v.version == version) {
            return;
        }
        self.sync_view(connection, cx);
        if self.active(cx) == Some(connection) {
            self.rebuild(cx);
        }
        cx.notify();
    }

    /// Makes sure the active, connected connection has its tables: asks the
    /// catalog (`Soon`; it loads when empty, stale or failed) and shows what
    /// it holds.
    fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active(cx) else { return };
        if self.connections.read(cx).metadata(id).is_none() {
            return;
        }
        self.catalog.update(cx, |c, cx| c.ensure(id, jnana_db::MetaPriority::Soon, cx));
        self.sync_view(id, cx);
        self.load_frequent(false, std::time::Duration::ZERO, cx);
    }

    /// Takes `id`'s state from the catalog: loading, the error, and a new
    /// snapshot (grouped again).
    fn sync_view(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(server) = self.server(id, cx) else {
            if let Some(entry) = self.catalog.read(cx).get(id).cloned() {
                let view = self.views.entry(id).or_default();
                view.version = entry.version;
                view.loading = entry.state == CatalogState::Loading;
            }
            return;
        };
        let current = self.current_schema(id, cx);
        let prefs = Self::sidebar_prefs(cx);
        let entry = self.catalog.read(cx).get(id).cloned();
        let view = self.views.entry(id).or_default();
        let Some(entry) = entry else {
            view.snapshot = None;
            view.groups.clear();
            view.loading = false;
            view.error = None;
            return;
        };
        view.version = entry.version;
        view.loading = entry.state == CatalogState::Loading;
        view.error = match &entry.state {
            CatalogState::Failed(e) => Some(e.clone()),
            _ => None,
        };
        match entry.snapshot {
            Some(snapshot) if !view.snapshot.as_ref().is_some_and(|s| Arc::ptr_eq(s, &snapshot)) => {
                Self::apply_snapshot(view, snapshot, &server, current, prefs);
            }
            Some(_) => {}
            None => {
                view.snapshot = None;
                view.groups.clear();
            }
        }
    }

    /// The connection's current schema (its first open query
    /// connection's), as last read: the tree leads with it. Until the
    /// session says, the schema it opens in (phase 11f).
    fn current_schema(&self, id: Uuid, cx: &App) -> Option<String> {
        let connections = self.connections.read(cx);
        let key = connections.primary(id).unwrap_or(SessionKey::first(id));
        connections
            .current_schema(key)
            .map(|s| s.to_string())
            .or_else(|| connections.profile(id).and_then(|p| p.opens_in()).map(str::to_string))
    }

    /// The schema the active connection opens in ("opens here"); none for
    /// MySQL and MariaDB, where the database is the schema.
    fn opens_in(&self, cx: &App) -> Option<String> {
        let id = self.active(cx)?;
        ProfileStore::global(cx).read(cx).profile(id).and_then(|p| p.opens_in()).map(str::to_string)
    }

    /// The engine and server details the tree is grouped by: the live
    /// connection's, else (a simulated connection in headless tests, with
    /// a metadata lane but no server) its profile's engine and no details.
    fn server(&self, id: Uuid, cx: &App) -> Option<(Engine, ServerInfo)> {
        let connections = self.connections.read(cx);
        if let Some(conn) = connections.connection(id) {
            return Some((conn.engine(), conn.info.clone()));
        }
        connections.metadata(id)?;
        Some((connections.profile(id).map_or(Engine::Postgres, |p| p.engine), ServerInfo::default()))
    }

    fn apply_snapshot(
        view: &mut SchemaView,
        snapshot: Arc<Snapshot>,
        (engine, info): &(Engine, ServerInfo),
        current: Option<String>,
        prefs: SidebarPrefs,
    ) {
        let objects = &snapshot.objects;
        let by_schema = model::group_by_schema(objects, None);
        let preferred = model::preferred_schema(*engine, info, current.as_deref(), &by_schema);
        view.groups = model::build_groups(objects, engine.capabilities().catalog, prefs.group_by, prefs.sort_by, preferred.as_deref());
        // Something opens: the session's schema on first load and when the
        // session moves to another; the first section when none is open
        // (after switching the grouping).
        let none_open = !view.groups.iter().any(|g| view.expanded.contains(&g.id()));
        let schema_moved = view.current_schema.is_some() && view.current_schema != current;
        match (prefs.group_by, &preferred) {
            (SidebarGroup::Schema, Some(p)) if none_open || schema_moved => {
                view.expanded.insert(model::container_id(&[p]));
            }
            (_, _) if none_open => {
                if let Some(g) = view.groups.first() {
                    view.expanded.insert(g.id());
                }
            }
            _ => {}
        }
        view.current_schema = current;
        view.snapshot = Some(snapshot);
    }

    /// For headless tests: the tree's rows as listed, two spaces per level,
    /// a section with its count ("public · 2 objects"), a favorite the
    /// schema lacks with " · missing".
    #[cfg(any(test, feature = "test-support"))]
    pub fn rows(&self, cx: &App) -> Vec<String> {
        let tree = self.tree.read(cx);
        (0..)
            .map_while(|ix| tree.entry(ix))
            .map(|e| {
                let item = e.item();
                let meta = match self.nodes.get(&item.id) {
                    Some(Node::Schema { meta } | Node::KindGroup { meta } | Node::Favorites { meta } | Node::Frequent { meta }) => {
                        format!(" · {meta}")
                    }
                    Some(Node::Absent { missing: true, .. }) => " · missing".into(),
                    _ => String::new(),
                };
                format!("{}{}{meta}", "  ".repeat(e.depth()), item.label)
            })
            .collect()
    }

    /// For headless tests: the node id of the row `label` (first match).
    #[cfg(any(test, feature = "test-support"))]
    pub fn node_of(&self, label: &str, cx: &App) -> Option<SharedString> {
        let tree = self.tree.read(cx);
        (0..).map_while(|ix| tree.entry(ix)).find(|e| e.item().label.as_ref() == label).map(|e| e.item().id.clone())
    }

    /// For headless tests: opens or closes the section `label`, as its
    /// chevron does (tables and views are leaves: nothing happens).
    #[cfg(any(test, feature = "test-support"))]
    pub fn toggle_row(&mut self, label: &str, cx: &mut Context<Self>) {
        if let Some(node) = self.node_of(label, cx) {
            self.toggle(&node, cx);
        }
    }

    /// Whether there are tables to filter: the active connection is
    /// connected, or lost with its tables kept. Filter and ⌘F work only
    /// then.
    fn filterable(&self, cx: &App) -> bool {
        self.active(cx).is_some_and(|id| {
            let status = self.connections.read(cx).status(id);
            status == ConnStatus::Connected || (status == ConnStatus::Connecting && self.lost.contains(&id))
        })
    }

    /// Whether the active connection's tables are loading (the sidebar's
    /// refresh button spins meanwhile).
    pub fn is_refreshing(&self, cx: &App) -> bool {
        self.active(cx).and_then(|id| self.views.get(&id)).is_some_and(|v| v.loading)
    }

    /// Reloads the active connection's tables and row estimates (the
    /// sidebar's refresh, ⌘R, F5).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active(cx) else { return };
        if let Some(view) = self.views.get_mut(&id) {
            view.error = None;
        }
        self.catalog.update(cx, |c, cx| c.reload(id, cx));
        self.sync_view(id, cx);
        self.rebuild(cx);
    }

    fn on_tree_event(&mut self, _: Entity<TreeState>, event: &TreeEvent, cx: &mut Context<Self>) {
        let filtering = !self.query.is_empty();
        let Some(id) = self.active(cx) else { return };
        let Some(view) = self.views.get_mut(&id) else { return };
        match event {
            TreeEvent::Expanded(node) => {
                view.expanded.insert(node.clone());
                view.collapsed_while_filtering.remove(node);
                self.rebuild(cx);
            }
            TreeEvent::Collapsed(node) => {
                if filtering && self.nodes.get(node).is_some_and(Node::is_section) {
                    view.collapsed_while_filtering.insert(node.clone());
                } else {
                    view.expanded.remove(node);
                }
            }
        }
    }

    /// Expands or collapses a section through the model (the tree's own
    /// toggle is private). Tables and views are leaves: nothing to open.
    fn toggle(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let filtering = !self.query.is_empty();
        let Some(is_schema) = self.nodes.get(node).map(Node::is_section) else { return };
        if !is_schema {
            return;
        }
        let Some(id) = self.active(cx) else { return };
        let Some(view) = self.views.get_mut(&id) else { return };
        let filtered_schema = filtering && is_schema;
        let expanded = if filtered_schema {
            !view.collapsed_while_filtering.contains(node)
        } else {
            view.expanded.contains(node)
        };
        if expanded {
            if filtered_schema {
                view.collapsed_while_filtering.insert(node.clone());
            } else {
                view.expanded.remove(node);
            }
        } else {
            view.expanded.insert(node.clone());
            view.collapsed_while_filtering.remove(node);
        }
        self.rebuild(cx);
    }

    fn object(&self, node: &SharedString, cx: &App) -> Option<(Uuid, DbObject)> {
        let Some(Node::Object { index, .. }) = self.nodes.get(node) else { return None };
        let id = self.active(cx)?;
        let snapshot = self.views.get(&id)?.snapshot.as_ref()?;
        Some((id, snapshot.objects.get(*index)?.clone()))
    }

    /// Rebuilds the tree items from the model. Runs on data, filter or
    /// expansion changes, never per frame; only expanded branches are built.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let selected = self.tree.read(cx).selected_item().map(|item| item.id.clone());
        let mut nodes = HashMap::new();
        let mut items = Vec::new();
        let mut shown = 0;
        self.open_new_favorites(cx);
        self.open_new_frequent(cx);
        let active = self.active(cx);
        let engine = active.and_then(|id| self.connections.read(cx).profile(id)).map(|p| p.engine);
        if let Some(id) = active
            && let Some(view) = self.views.get(&id)
            && let Some(snapshot) = &view.snapshot
            && engine.is_some()
        {
            let objects = &snapshot.objects;
            let filtering = !self.query.is_empty();
            let favorites = favorites::of(id, cx);
            if let Some((folder, hits)) = favorites::folder_item(&favorites, view, objects, &self.query, &mut nodes) {
                shown += hits;
                items.push(folder);
            }
            // After Favorites; nothing at all until something is counted.
            let frequent = self.frequent_entries(id, view, view.current_schema.as_deref());
            if let Some((folder, hits)) = frequent::folder_item(&frequent, view, objects, &self.query, &mut nodes) {
                shown += hits;
                items.push(folder);
            }
            for (group, hits) in model::filter_groups(&view.groups, objects, &self.query) {
                shown += hits.len();
                let sid = group.id();
                let expanded = if filtering {
                    !view.collapsed_while_filtering.contains(&sid)
                } else {
                    view.expanded.contains(&sid)
                };
                let meta: SharedString = model::object_count(hits.len(), group.objects.len(), filtering).into();
                nodes.insert(sid.clone(), if group.kind.is_some() { Node::KindGroup { meta } } else { Node::Schema { meta } });
                let children: Vec<TreeItem> = if expanded {
                    hits.iter().map(|&ix| object_item(&objects[ix], ix, Place::Section, &mut nodes)).collect()
                } else {
                    vec![collapsed_child(&sid)]
                };
                items.push(TreeItem::new(sid, group.name.clone()).expanded(expanded).children(children));
            }
        }
        self.nodes = nodes;
        self.shown_objects = shown;
        self.tree.update(cx, |tree, cx| {
            tree.set_items(items, cx);
            if let Some(id) = selected {
                let ix = tree.index_of(&id);
                tree.set_selected_index(ix, cx);
            }
        });
        // A table tab's table waiting for its connection's tables.
        self.apply_reveal(cx);
        cx.notify();
    }

    /// A new, empty query tab on the active connection (schema header "+").
    fn new_query(&mut self, cx: &mut Context<Self>) {
        if let Some(connection) = self.active(cx) {
            cx.emit(Intent::OpenSql { connection, sql: String::new(), run: false });
        }
    }

    /// "New query on orders": a query tab with the table's preview query, not run.
    fn new_query_on(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let Some((connection, obj)) = self.any_object(node, cx) else { return };
        let Some(engine) = self.connections.read(cx).profile(connection).map(|p| p.engine) else { return };
        let sql = jnana_db::preview_sql(engine, &obj, PREVIEW_LIMIT);
        cx.emit(Intent::OpenSql { connection, sql, run: false });
    }

    fn selected_node(&self, cx: &App) -> Option<SharedString> {
        self.tree.read(cx).selected_item().map(|item| item.id.clone())
    }

    /// Opens the table's table tab (or brings it forward).
    fn preview(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let Some((connection, obj)) = self.object(node, cx) else { return };
        cx.emit(Intent::OpenTable { connection, schema: obj.schema.into(), name: obj.name.into() });
    }

    /// Opens the table's schema tab (or brings it forward).
    fn open_schema(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let Some((connection, obj)) = self.object(node, cx) else { return };
        cx.emit(Intent::OpenSchema { connection, schema: obj.schema.into(), name: obj.name.into() });
    }

    /// Opens the table's Edit schema tab (or brings it forward).
    fn edit_schema(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let Some((connection, obj)) = self.object(node, cx) else { return };
        cx.emit(Intent::EditSchema { connection, schema: obj.schema.into(), name: obj.name.into(), column: None });
    }

    /// The Edit schema page for a new table in `schema`, or in the
    /// connection's own.
    fn new_table(&mut self, schema: Option<SharedString>, cx: &mut Context<Self>) {
        if let Some(connection) = self.active(cx) {
            cx.emit(Intent::NewTable { connection, schema });
        }
    }

    fn copy(&self, node: &SharedString, qualified: bool, cx: &mut Context<Self>) {
        let text = match self.nodes.get(node) {
            Some(Node::Object { .. } | Node::Absent { .. }) => {
                let Some((id, obj)) = self.any_object(node, cx) else { return };
                if qualified {
                    let Some(engine) = self.connections.read(cx).profile(id).map(|p| p.engine) else { return };
                    format!("{}.{}", quote_ident(&obj.schema, engine), quote_ident(&obj.name, engine))
                } else {
                    obj.name
                }
            }
            Some(Node::Schema { .. }) => node_label(node).unwrap_or_default(),
            _ => return,
        };
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn on_preview_rows(&mut self, _: &PreviewRows, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(node) = self.selected_node(cx) {
            match self.nodes.get(&node) {
                Some(Node::Object { .. }) => self.preview(&node, cx),
                Some(n) if n.is_section() => self.toggle(&node, cx),
                _ => cx.propagate(),
            }
        }
    }

    fn on_copy_name(&mut self, _: &CopyName, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(node) = self.selected_node(cx) {
            self.copy(&node, false, cx);
        }
    }

    fn on_copy_qualified(&mut self, _: &CopyQualifiedName, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(node) = self.selected_node(cx) {
            self.copy(&node, true, cx);
        }
    }

    fn on_refresh(&mut self, _: &RefreshSchema, _: &mut Window, cx: &mut Context<Self>) {
        self.refresh(cx);
    }

    // ---------------------------------------------------------------------
    // Rendering
    // ---------------------------------------------------------------------

    /// No connection tab is open: point at where one opens.
    fn render_no_connection(&self) -> AnyElement {
        let how = h_flex()
            .flex_wrap()
            .justify_center()
            .gap_1()
            .child("Use + in the title bar, or")
            .child(Shortcut::new(Box::new(OpenPalette), None));
        EmptyState::new("explorer-no-connection", AppIcon::Connections, "No connection open").rich_description(how).into_any_element()
    }

    /// Why the active connection has no tables to show, with the way back
    /// (board `ConnRefusedClean`): the plain cause, what the system said
    /// with when it was tried, then Try again and Edit connection…. The
    /// state words ("Can't connect") are the connection header's line 2
    /// (phase 21b).
    fn render_connection_problem(&self, id: Uuid, error: SharedString, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let trouble = failure::trouble_of(&error);
        let profile = self.connections.read(cx).profile(id).cloned();
        let target = profile.as_ref().and_then(|p| p.reach_target());
        // The SSH tunnel's failure is its host's: never blamed on the database.
        let by_ssh = self.connections.read(cx).failed_by(id) == jnana_db::Speaker::Ssh;
        let cause = profile.as_ref().map(|p| {
            if by_ssh {
                return failure::first_sentence(&error);
            }
            failure::cause(trouble, p.engine, target.as_ref().map(|(h, port)| (h.as_str(), *port)), &p.user)
        });
        // What the system said, in plain words: the last check's when it
        // has one, else the connect error's.
        let reach = jnana_connections::Discovery::try_global(cx).map(|d| d.read(cx).reach(id));
        let (detail, checked_at) = match reach {
            Some(jnana_db::found::reach::Reach::NotAnswering { at, detail }) if trouble == failure::Trouble::NotAnswering => {
                // A failed connect notes its whole error here: short too.
                (failure::short_detail(&detail), Some(at))
            }
            _ => (failure::short_detail(&error), None),
        };
        let mut times: Vec<std::time::SystemTime> = self.tries.get(&id).cloned().unwrap_or_default();
        if times.is_empty() {
            times.extend(checked_at);
        }
        let times: Vec<String> = times.into_iter().map(jnana_ui::status::clock).collect();
        let tried = failure::tried_line(&detail, &times);
        let conns = self.connections.clone();
        // Enter password… asks the database's, or, for the tunnel, its own
        // question (`password_prompt`); Edit opens the page at fault.
        let asks = trouble == failure::Trouble::PasswordRefused;
        let section = if by_ssh { Some(jnana_connections::Section::Ssh) } else { asks.then_some(jnana_connections::Section::Password) };
        let tip = error.clone();
        v_flex()
            .px_2()
            .py_2()
            .gap_2()
            .items_start()
            .child(
                v_flex()
                    .gap_1()
                    // As an ErrorNote reads: what, why, then the buttons.
                    .children(cause.map(|c| {
                        div()
                            .id("explorer-connect-cause")
                            .test_support()
                            .role(gpui_kit::Role::Label)
                            .aria_label(SharedString::from(c.clone()))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.danger)
                            .child(c)
                    }))
                    .child(
                        div()
                            .id("explorer-connect-error")
                            .text_xs()
                            .text_color(theme.foreground)
                            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                            .child(tried),
                    ),
            )
            .child(
                // Wraps in the narrow sidebar rather than clip the last
                // button (QA D7, phase 15).
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    // It gives way to the box's, over the tabs.
                    .when(!jnana_connections::connect_box_up(id, cx), |row| {
                        row.child(
                            Button::new("explorer-retry-connect")
                                .outline()
                                .xsmall()
                                .label("Try again")
                                .on_click(move |_, _, cx| conns.update(cx, |c, cx| c.connect(id, jnana_connections::Asked::ByPerson, cx))),
                        )
                    })
                    .when(asks, |row| {
                        row.child(
                            Button::new("explorer-enter-password")
                                .ghost()
                                .xsmall()
                                .text_color(theme.link)
                                .label("Enter password…")
                                .on_click(move |_, window, cx| jnana_connections::password_prompt::enter_password(id, window, cx)),
                        )
                    })
                    .child(
                        Button::new("explorer-edit-connection")
                            .ghost()
                            .xsmall()
                            .text_color(theme.link)
                            .label("Edit connection…")
                            .on_click(move |_, window, cx| {
                                jnana_connections::open_connection_dialog(jnana_connections::Mode::Edit(id, section), window, cx)
                            }),
                    ),
            )
            .children(failure::hint(trouble).map(|h| div().text_xs().text_color(muted).child(h)))
            .into_any_element()
    }

    /// Above the tree while the server has dropped the session: the tables
    /// stay browsable from the cache, and Reconnect is one click away.
    fn render_lost_notice(&self, id: Uuid, cx: &App) -> AnyElement {
        let conns = self.connections.clone();
        let reconnecting = self.connections.read(cx).status(id) == ConnStatus::Connecting;
        h_flex()
            .flex_none()
            .mx(rems(0.625))
            .mb(rems(0.375))
            .gap_2()
            .text_xs()
            .child(Icon::new(AppIcon::Error).xsmall().text_color(cx.theme().danger))
            .child(div().flex_1().min_w_0().truncate().child("Session ended by the server"))
            .child({
                let button = Button::new("explorer-reconnect").outline().xsmall().accessibility_label("Reconnect");
                if reconnecting {
                    busy(button, Some("Reconnect".into()), Size::XSmall, false)
                } else {
                    button.label("Reconnect").on_click(move |_, _, cx| conns.update(cx, |c, cx| c.reconnect(id, jnana_connections::Asked::ByPerson, cx)))
                }
            })
            .into_any_element()
    }

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let message = |text: SharedString| div().px_2().py_2().text_sm().text_color(muted).child(text);
        let connections = self.connections.read(cx);
        let Some(id) = connections.active() else {
            return self.render_no_connection();
        };
        // Not connected, or connecting: the connection header's line 2 says
        // so and has Connect (phase 21b); the panel says what it will show.
        match connections.status(id) {
            // While a lost session reconnects, keep showing its tables.
            ConnStatus::Connecting if self.lost.contains(&id) => {}
            ConnStatus::Idle | ConnStatus::Connecting => {
                return message(NOT_CONNECTED.into()).into_any_element();
            }
            ConnStatus::Failed(e) => return self.render_connection_problem(id, e.into(), cx),
            ConnStatus::Connected => {}
        }
        let view = self.views.get(&id);
        if let Some(error) = view.and_then(|v| v.error.clone()) {
            let note = ErrorNote::new("explorer-load", "Couldn’t load tables").body(error).fix("Try again", cx.listener(|this, _, _, cx| this.refresh(cx)));
            return div().px_2().py_2().child(note).into_any_element();
        }
        if view.is_none_or(|v| v.snapshot.is_none()) {
            return LoadingRow::new("Loading tables…").id("explorer-loading").into_any_element();
        }
        if self.shown_objects == 0 {
            return if self.query.is_empty() {
                EmptyState::new("explorer-empty", AppIcon::Table, "No tables or views")
                    .inline()
                    .action("explorer-empty-refresh", "Refresh", cx.listener(|this, _, _, cx| this.refresh(cx)))
                    .into_any_element()
            } else {
                let title = format!("No tables match “{}”", self.filter.read(cx).value().trim());
                EmptyState::new("explorer-no-match", AppIcon::Find, title)
                    .inline()
                    .action("explorer-clear-filter", "Clear filter", cx.listener(|this, _, window, cx| this.clear_filter(window, cx)))
                    .into_any_element()
            };
        }
        self.render_tree(cx).into_any_element()
    }

    /// Empties the filter: every table shows again.
    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |input, cx| input.set_value("", window, cx));
        self.query = Query::new("");
        if let Some(view) = self.active_view_mut(cx) {
            view.collapsed_while_filtering.clear();
        }
        self.rebuild(cx);
    }

    /// Marks the tables that have a query tab open, from the names the tabs'
    /// SQL is about.
    pub fn set_open_tables(&mut self, names: impl IntoIterator<Item = String>, cx: &mut Context<Self>) {
        let mut open = HashSet::new();
        for name in names {
            let name = name.replace(['"', '`', '[', ']'], "").to_lowercase();
            if let Some((_, bare)) = name.rsplit_once('.') {
                open.insert(bare.to_string());
            }
            open.insert(name);
        }
        if open != self.open_tables {
            self.open_tables = open;
            cx.notify();
        }
    }

    fn render_tree(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let tree = self.tree.clone();
        let menu_weak = weak.clone();
        let filter = self.panel_filter.clone();
        let filterable = weak.clone();
        // Edit › Copy (the menu bar) is live only on a row with a name.
        let copyable = self
            .selected_node(cx)
            .is_some_and(|id| matches!(self.nodes.get(&id), Some(Node::Object { .. } | Node::Absent { .. } | Node::Schema { .. })));
        div()
            .key_context(TREE_CONTEXT)
            .when(copyable, |el| {
                el.on_action(cx.listener(|this, _: &gpui_kit::component::input::Copy, window, cx| this.on_copy_name(&CopyName, window, cx)))
            })
            .size_full()
            // ⌘F in the tree opens the Database filter (phase 21b), as its
            // Filter button does: not while that rests disabled.
            .on_action(move |_: &FocusPanelFilter, window, cx| {
                if filterable.upgrade().is_some_and(|e| e.read(cx).filterable(cx)) {
                    filter.update(cx, |f, cx| f.show(window, cx));
                }
            })
            .on_action(cx.listener(Self::on_preview_rows))
            .on_action(cx.listener(Self::on_copy_name))
            .on_action(cx.listener(Self::on_copy_qualified))
            .on_action(cx.listener(Self::on_refresh))
            .on_action(cx.listener(Self::on_toggle_favorite))
            // ⇧F10: the selected row's menu.
            .on_action({
                let anchor = self.menu_anchor.clone();
                move |_: &OpenContextMenu, window, cx| {
                    anchor.open_menu(window, cx);
                }
            })
            .child(
                Tree::new(&self.tree, {
                    let anchor = self.menu_anchor.clone();
                    move |ix, entry, selected, _, cx| anchor.mark(render_row(&weak, &tree, ix, entry, selected, cx), selected)
                })
                    .context_menu(move |_, entry, menu, _, cx| tree_menu(&menu_weak, entry, menu, cx))
                    .size_full(),
            )
    }

    /// The Group and sort menu, in the PanelBar after Filter.
    fn render_group_menu(&self, disabled: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = Self::sidebar_prefs(cx);
        let weak = cx.weak_entity();
        let level = self.container_level(cx);
        IconButton::in_bar("explorer-group-sort", AppIcon::GroupSort, "Group and sort")
            .when(disabled, |b| b.disabled_because("not connected"))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let choice = |label: &'static str, checked: bool, edit: fn(&mut SidebarPrefs)| {
                    let weak = weak.clone();
                    PopupMenuItem::new(label).checked(checked).on_click(move |_, _, cx| {
                        _ = weak.update(cx, |this, cx| this.set_sidebar_prefs(edit, cx));
                    })
                };
                menu.label("Group by")
                    .item(choice(level.title, prefs.group_by == SidebarGroup::Schema, |p| p.group_by = SidebarGroup::Schema))
                    .item(choice("Object type", prefs.group_by == SidebarGroup::ObjectType, |p| {
                        p.group_by = SidebarGroup::ObjectType
                    }))
                    .separator()
                    .label("Sort by")
                    .item(choice("Name", prefs.sort_by == SidebarSort::Name, |p| p.sort_by = SidebarSort::Name))
                    .item(choice("Size (largest first)", prefs.sort_by == SidebarSort::Size, |p| p.sort_by = SidebarSort::Size))

            })
    }
}

impl Render for Explorer {
    /// The panel's bar (phase 21b: "Database", then Filter, Group and sort,
    /// Refresh; the connection header names the connection), then the
    /// schema tree of the active connection.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.renders += 1;
        }
        let active = self.active(cx);
        // The selected row records its place again, if it is drawn.
        self.menu_anchor.clear();
        let body = self.render_body(cx);
        // Lost, or reconnecting after being lost, until the session is back.
        let notice = active.filter(|id| self.lost.contains(id)).map(|id| self.render_lost_notice(id, cx));
        let connected = self.filterable(cx);
        // Ids: explorer-name, explorer-filter (the button), explorer-field.
        let mut bar = PanelBar::new("explorer", "Database", &self.panel_filter).filters("tables").filter_disabled(!connected);
        if active.is_some() {
            bar = bar.action(self.render_group_menu(!connected, cx));
        }
        // Refresh, as ⌘R and F5 (the workspace's RefreshSidebar); not while
        // there is nothing to reload.
        if connected {
            let refreshing = self.is_refreshing(cx);
            bar = bar.action(
                IconButton::in_bar("sidebar-refresh", AppIcon::Refresh, "Refresh")
                    .shortcut(Box::new(RefreshSidebar), None)
                    .loading(refreshing)
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(RefreshSidebar), cx)),
            );
        }
        let theme = cx.theme();
        v_flex()
            .size_full()
            .min_h_0()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(bar)
            .children(notice)
            // 0.5 + a row's 0.5 inset: the marks' column starts 1 rem in.
            .child(div().flex_1().min_h_0().pt(rems(0.375)).px(rems(0.5)).child(body))
    }
}

impl Node {
    /// A top-level section of the tree: it folds, and its row is a header.
    fn is_section(&self) -> bool {
        matches!(self, Node::Schema { .. } | Node::KindGroup { .. } | Node::Favorites { .. } | Node::Frequent { .. })
    }
}

// -------------------------------------------------------------------------
// Tree items and rows
// -------------------------------------------------------------------------

fn collapsed_child(parent: &SharedString) -> TreeItem {
    // A collapsed branch needs one child to be expandable; its real children
    // are built only when it opens.
    TreeItem::new(model::placeholder_id(parent), "").disabled(true)
}

/// Where a table's row is in the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// Under its schema (or object type).
    Section,
    Favorites,
    /// Under Frequently opened, with its opens plus runs (its row's meta).
    Frequent(u64),
}

/// The tree item of a table or view, under its schema or under Favorites or
/// Frequently opened: there it has an id of its own (it selects on its own). A
/// leaf (phase 21b): its columns are in Table details.
fn object_item(obj: &DbObject, index: usize, under: Place, nodes: &mut HashMap<SharedString, Node>) -> TreeItem {
    let key = model::object_id(&[&obj.schema], &obj.name);
    let oid = match under {
        Place::Section => key,
        Place::Favorites => model::favorite_id(&key),
        Place::Frequent(_) => model::frequent_id(&key),
    };
    let meta: SharedString = match (under, obj.kind) {
        (Place::Frequent(uses), _) => fmt::count(uses).into(),
        (_, ObjectKind::Table) => obj.row_estimate.map(fmt::estimate).unwrap_or_default().into(),
        (_, kind) => kind.label().into(),
    };
    nodes.insert(oid.clone(), Node::Object { index, kind: obj.kind, meta });
    TreeItem::new(oid, obj.name.clone())
}

/// The label part of a node id, for nodes whose label is their name.
fn node_label(node: &SharedString) -> Option<String> {
    node.rsplit('\u{1f}').next().map(str::to_string)
}

/// The header row of a section (Favorites, a schema or object type):
/// its title with a fold chevron, its count, and for a schema a "+" on hover
/// that opens a new query tab on the connection.
fn render_section(
    explorer: &WeakEntity<Explorer>,
    entry: &TreeEntry,
    node: &Node,
    selected: bool,
    cx: &mut App,
) -> ListItem {
    let item = entry.item();
    // "Refresh schema": the noun of the container level the catalog declares.
    let noun = explorer.upgrade().map_or(jnana_db::engine::SCHEMA_LEVEL.noun, |e| e.read(cx).container_level(cx).noun);
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let meta = match node {
        Node::Schema { meta } | Node::KindGroup { meta } => meta.clone(),
        // Favorites shows how many; the meta reads "2 objects".
        Node::Favorites { meta } => meta.split(' ').next().unwrap_or_default().to_string().into(),
        // Frequently opened says what its counts are: "last 30 days".
        Node::Frequent { meta } => meta.clone(),
        _ => SharedString::default(),
    };
    let group = SharedString::from(format!("explorer-section-{}", item.id));
    let group_hover = group.clone();
    // The schema the connection opens in says so (phase 11f).
    let opens_here = matches!(node, Node::Schema { .. })
        && explorer
            .upgrade()
            .and_then(|e| e.read(cx).opens_in(cx))
            .is_some_and(|s| s.eq_ignore_ascii_case(&item.label));
    let link = cx.theme().link;
    // A schema offers Refresh schema while hovered, in place of its count.
    let refresh = matches!(node, Node::Schema { .. }).then(|| {
        let weak = explorer.clone();
        let schema = item.label.clone();
        IconButton::new(format!("explorer-refresh-schema-{}", item.id), AppIcon::Refresh, format!("Refresh {noun} {schema}"))
            .tooltip(format!("Refresh {noun} {schema} · reloads {schema} tables and row estimates"))
            .named(format!("Refresh {noun} {schema}"))
            .reveal_on_hover(group.clone())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                _ = weak.update(cx, |this, cx| this.refresh(cx));
            })
    });
    let has_refresh = refresh.is_some();
    // The count and the refresh button share one slot: the button takes the
    // count's place while the row is hovered.
    let slot = div()
        .flex_none()
        .relative()
        .min_w(rems(1.25))
        .flex()
        .items_center()
        .justify_end()
        .when(!meta.is_empty(), |this| {
            this.child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .when(has_refresh, |this| this.group_hover(group_hover.clone(), |s| s.opacity(0.)))
                    .child(meta),
            )
        })
        .children(refresh.map(|button| div().absolute().top_0().bottom_0().right_0().flex().items_center().child(button)));
    // Board "connections-rows": the fold chevron in the first mark column,
    // the title as a section heading (12 px semibold), the count at the right.
    let chevron = MarkColumn::new(Icon::new(if entry.is_expanded() { IconName::ChevronDown } else { IconName::ChevronRight }).xsmall().text_color(muted));
    let words: SharedString = match node {
        Node::Schema { meta } | Node::KindGroup { meta } if !meta.is_empty() => format!("{}, {meta}", item.label).into(),
        _ => item.label.clone(),
    };
    let line = ListRow::new(format!("explorer-line-{}", item.id), item.label.clone()).heading().selected(selected).leading(chevron).trailing(slot);
    let line = if opens_here { line.after_title(div().flex_none().text_xs().text_color(link).child("opens here")) } else { line };
    let labelled = div().id(ElementId::Name(format!("explorer-section-label-{}", item.id).into())).test_support().role(Role::Label).aria_label(words).w_full().child(line);
    ListRow::shell(ElementId::Name(format!("explorer-row-{}", item.id).into()), cx).group(group).child(labelled)
}

/// One row of the tree: a section header, or a table or view (a leaf, with
/// its "⋯" menu on hover).
fn render_row(
    explorer: &WeakEntity<Explorer>,
    tree: &Entity<TreeState>,
    ix: usize,
    entry: &TreeEntry,
    selected: bool,
    cx: &mut App,
) -> ListItem {
    let item = entry.item();
    let (node, several_schemas, open_in_tab, menu_open) = explorer
        .upgrade()
        .map(|e| {
            let e = e.read(cx);
            let open = matches!(e.nodes.get(&item.id), Some(Node::Object { .. }))
                && model::object_of(&item.id).is_some_and(|(schema, name)| {
                    let name = name.to_lowercase();
                    e.open_tables.contains(&format!("{}.{name}", schema.to_lowercase()))
                        || e.open_tables.contains(&name)
                });
            (e.nodes.get(&item.id).cloned(), e.several_schemas(cx), open, e.menu_open.as_ref() == Some(&item.id))
        })
        .unwrap_or_default();
    if let Some(section) = node.as_ref().filter(|n| n.is_section() && entry.depth() == 0) {
        return render_section(explorer, entry, section, selected, cx);
    }
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    // Rows sit under their section header.
    let depth = entry.depth().saturating_sub(1) as u8;
    let is_object = matches!(node, Some(Node::Object { .. }));
    // A favorite the loaded schema lacks: selectable, but nothing to open.
    let is_absent = matches!(node, Some(Node::Absent { .. }));
    let missing = matches!(node, Some(Node::Absent { missing: true, .. }));
    // Under Favorites (or grouped by type) a table names its schema, muted,
    // when there are several.
    let schema_hint = (is_object || is_absent)
        && several_schemas
        && (model::is_favorite_node(&item.id)
            || model::is_frequent_node(&item.id)
            || Explorer::sidebar_prefs(cx).group_by == SidebarGroup::ObjectType);
    let meta = match &node {
        Some(
            Node::Schema { meta } | Node::KindGroup { meta } | Node::Favorites { meta } | Node::Frequent { meta } | Node::Object { meta, .. },
        ) => Some(meta.clone()),
        Some(Node::Absent { .. }) | None => None,
    };
    // What the row is, at a glance, in the 1 rem column every list's marks
    // stand in (board "connections-rows"): names stay on one text line whether
    // or not the row has an icon. A coloured mark opens as a tab with the same
    // mark (board "panel-marks").
    let kind_slot = match &node {
        Some(Node::Object { kind, .. }) => ObjectMark::table(*kind).front(selected).into_any_element(),
        Some(Node::Absent { kind, .. }) => ObjectMark::missing(*kind).into_any_element(),
        Some(Node::Schema { .. }) => ObjectMark::folder(entry.is_expanded()).into_any_element(),
        Some(Node::Favorites { .. }) => MarkColumn::new(tab_icon_box(tab_icon(AppIcon::Favorited).text_color(muted))).into_any_element(),
        _ => MarkColumn::new(div()).into_any_element(),
    };
    // Names are often cut off at sidebar width: the tooltip has the full name
    // and what the row's trailing text abbreviates.
    let label = item.label.clone();
    let tip: Option<SharedString> = match &node {
        Some(Node::Absent { missing: true, .. }) => Some(format!("{label} · Not found in this connection").into()),
        Some(Node::Absent { kind, .. }) => Some(format!("{label} · {}", kind.label()).into()),
        Some(Node::Object { kind, meta, .. }) => {
            Some(model::object_tip(&label, *kind, meta, model::is_frequent_node(&item.id)).into())
        }
        _ => None,
    };
    let group = SharedString::from(format!("explorer-row-{}", item.id));
    // The "⋯" menu takes the place of the row's trailing text on hover (and
    // while it is open).
    let more = (is_object || is_absent).then(|| row_more_button(explorer, &item.id, group.clone(), menu_open));
    let meta = meta.filter(|m| !m.is_empty()).map(|meta| {
        div()
            .text_xs()
            .text_color(muted)
            .flex_none()
            .when(more.is_some(), |this| {
                this.when(menu_open, |this| this.opacity(0.)).group_hover(group.clone(), |s| s.opacity(0.))
            })
            .child(meta)
    });
    let trailing = match more {
        // One slot for the estimate and the button over it, at least the
        // button's width so it never covers the name.
        Some(more) => Some(
            div()
                .flex_none()
                .relative()
                .min_w(rems(1.25))
                .h_full()
                .flex()
                .items_center()
                .justify_end()
                .children(meta)
                .child(div().absolute().top_0().bottom_0().right_0().flex().items_center().child(more))
                .into_any_element(),
        ),
        None => meta.map(|m| m.into_any_element()),
    };
    let id = item.id.clone();
    let open = explorer.clone();
    let tree = tree.clone();
    let leading = kind_slot;
    // Under Favorites (or grouped by type) a table names its schema, in the
    // meta words after its name, when there are several.
    let schema: Vec<String> = if schema_hint { model::object_of(&item.id).map(|(schema, _)| schema).into_iter().collect() } else { Vec::new() };
    let line = ListRow::new(format!("explorer-line-{}", item.id), item.label.clone())
        .selected(selected)
        .depth(depth)
        .leading(leading)
        .tone(if missing { Tone::Muted } else { Tone::Normal })
        .meta(schema);
    let line = match tip {
        Some(tip) => line.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
        None => line,
    };
    let line = match trailing {
        Some(trailing) => line.trailing(trailing),
        None => line,
    };
    // A table with a query tab open, as the Claude app marks a live session
    // in its sidebar.
    // The dot stands in the right-edge column, which a table or view row
    // always has so the dots line up.
    let line = if is_object || is_absent {
        let dot = open_in_tab.then(|| StatusDot::accent().label("Open in a tab").id(ElementId::Name(format!("explorer-open-dot-{}", item.id).into())));
        line.trailing(MarkColumn::new(div().children(dot)))
    } else {
        line
    };
    // The row's name for a screen reader, on a wrapper that takes no click
    // (the shell keeps them): "refunds, 38 opens and runs".
    let spoken: SharedString = match &node {
        Some(Node::Object { kind, meta, .. }) => model::object_spoken(&item.label, *kind, meta, model::is_frequent_node(&item.id)).into(),
        Some(Node::Absent { missing: true, .. }) => format!("{}, not found in this connection", item.label).into(),
        Some(Node::Absent { kind, .. }) => format!("{}, {}", item.label, kind.label()).into(),
        _ => item.label.clone(),
    };
    let line = div().id(ElementId::Name(format!("explorer-row-label-{}", item.id).into())).test_support().role(Role::Label).aria_label(spoken).w_full().child(line);
    ListRow::shell(ElementId::Name(format!("explorer-row-{}", item.id).into()), cx)
        .group(group)
        .child(line)
        .when(is_object || is_absent, |this| {
            this.on_click(move |event: &ClickEvent, window, cx| {
                // Handled here instead of by the tree, which would toggle on
                // every click of a double-click.
                cx.stop_propagation();
                tree.update(cx, |tree, cx| {
                    tree.set_selected_index(Some(ix), cx);
                    tree.focus(window, cx);
                });
                if event.click_count() == 2 {
                    _ = open.update(cx, |this, cx| this.preview(&id, cx));
                }
            })
        })
}

/// The "⋯" button of a table or view row and its menu (the same as the
/// row's context menu).
fn row_more_button(explorer: &WeakEntity<Explorer>, node: &SharedString, group: SharedString, open: bool) -> AnyElement {
    let weak = explorer.clone();
    let menu_node = node.clone();
    let open_weak = explorer.clone();
    let open_node = node.clone();
    IconButton::new(format!("explorer-more-{node}"), AppIcon::More, "More actions")
        .pressed(open)
        .reveal_on_hover(group)
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
            let Some(this) = weak.upgrade() else { return menu };
            object_menu(&this, &menu_node, menu, cx)
        })
        .on_menu_open_change(move |open, _, cx| {
            let node = open_node.clone();
            _ = open_weak.update(cx, |this, cx| {
                this.menu_open = open.then_some(node);
                cx.notify();
            });
        })
        .into_any_element()
}

/// The commands of a table or view (or a favorite the schema lacks), for its
/// "⋯" button and its context menu. Shortcuts show where they are bound.
fn object_menu(this: &Entity<Explorer>, node: &SharedString, menu: PopupMenu, cx: &App) -> PopupMenu {
    let explorer = this.read(cx);
    let absent = matches!(explorer.nodes.get(node), Some(Node::Absent { .. }));
    let table = matches!(explorer.nodes.get(node), Some(Node::Object { kind: ObjectKind::Table, .. }));
    let name = explorer.any_object(node, cx).map(|(_, o)| o.name).unwrap_or_default();
    let item = |label: SharedString, f: fn(&mut Explorer, &SharedString, &mut Context<Explorer>)| {
        let this = this.downgrade();
        let node = node.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            _ = this.update(cx, |this, cx| f(this, &node, cx));
        })
    };
    menu.item(item("Show rows".into(), |this, node, cx| this.preview(node, cx)).action(Box::new(PreviewRows)).disabled(absent))
        .item(
            item("Table details".into(), |this, node, cx| this.show_details(node, cx))
                .action(Box::new(ToggleDetails))
                .disabled(absent || explorer.details_off),
        )
        .item(item(format!("New query on {name}").into(), |this, node, cx| this.new_query_on(node, cx)).disabled(absent))
        .item(item("Show schema".into(), |this, node, cx| this.open_schema(node, cx)).disabled(absent))
        // Tables only: a view is a query, and a missing one has no table.
        .when(table, |menu| menu.item(item("Edit schema".into(), |this, node, cx| this.edit_schema(node, cx))))
        .separator()
        .item(item("Copy name".into(), |this, node, cx| this.copy(node, false, cx)).action(Box::new(CopyName)))
        .item(item("Copy qualified name".into(), |this, node, cx| this.copy(node, true, cx)).action(Box::new(CopyQualifiedName)))
        .separator()
        .when_some(favorites::menu_item(this, node, cx), |menu, star| menu.item(star))
}

/// "Open shop-prod in audit" (board `ConnOpensIn`): makes the schema the
/// one the connection opens in; open tabs keep theirs. None for MySQL and
/// MariaDB (the database is the schema) and for the schema it opens in.
fn open_in_item(explorer: &Entity<Explorer>, node: &SharedString, cx: &App) -> Option<PopupMenuItem> {
    let id = explorer.read(cx).active(cx)?;
    let profile = ProfileStore::global(cx).read(cx).profile(id)?.clone();
    if profile.engine == Engine::MySql {
        return None;
    }
    let schema = node_label(node)?;
    let was = profile.opens_in().map(str::to_string);
    if was.as_deref().is_some_and(|w| w.eq_ignore_ascii_case(&schema)) {
        return None;
    }
    let label = format!("Open {} in {schema}", profile.display_name());
    let note = match &was {
        Some(was) => format!("New tabs and the sidebar start in this schema. Was {was}."),
        None => "New tabs and the sidebar start in this schema. Was the server’s default.".to_string(),
    };
    Some(
        jnana_ui::system::MenuRow::new("explorer-menu-open-in", label)
            .note(note)
            .on_click(move |_, _, cx| {
                let schema = schema.clone();
                ProfileStore::global(cx).update(cx, |s, cx| s.set_opens_in(id, Some(schema), cx));
            })
            .into_item(cx),
    )
}

fn tree_menu(explorer: &WeakEntity<Explorer>, entry: &TreeEntry, menu: PopupMenu, cx: &mut Context<TreeState>) -> PopupMenu {
    let Some(this) = explorer.upgrade() else { return menu };
    let node = entry.item().id.clone();
    let kind = this.read(cx).nodes.get(&node).cloned();
    let item = |label: &'static str, f: fn(&mut Explorer, &SharedString, &mut Context<Explorer>)| {
        let this = this.downgrade();
        let node = node.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            _ = this.update(cx, |this, cx| f(this, &node, cx));
        })
    };
    match kind {
        Some(Node::Object { .. } | Node::Absent { .. }) => object_menu(&this, &node, menu, cx),
        // Grouped by object type: the Tables group, in the connection's own
        // schema.
        Some(Node::KindGroup { .. }) if entry.item().label.as_ref() == "Tables" => menu
            .item(item("New table\u{2026}", |this, _, cx| this.new_table(None, cx)))
            .item(item("Refresh", |this, _, cx| this.refresh(cx))),
        Some(Node::Favorites { .. } | Node::KindGroup { .. } | Node::Frequent { .. }) => {
            menu.item(item("Refresh", |this, _, cx| this.refresh(cx)))
        }
        Some(Node::Schema { .. }) => {
            let menu = menu
                .item(item("New query", |this, _, cx| this.new_query(cx)))
                .item(item("New table\u{2026}", |this, node, cx| this.new_table(node_label(node).map(Into::into), cx)))
                .item(item("Copy name", |this, node, cx| this.copy(node, false, cx)))
                .separator()
                .item(item("Refresh", |this, _, cx| this.refresh(cx)));
            match open_in_item(&this, &node, cx) {
                Some(open_in) => menu.separator().item(open_in),
                None => menu,
            }
        }
        _ => menu,
    }
}
