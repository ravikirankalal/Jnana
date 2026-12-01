//! The sidebar: the schema tree of the active connection in sections —
//! Favorites (when it has favorites), Recent (the connection's last
//! statements), then the schemas (or object types, per Group and sort) →
//! tables and views → columns.
//! Connections are tabs in the window's title bar; with none open the sidebar
//! says where to open one.
//!
//! Tables and views open in a table tab (double-click, Enter, or the context
//! menu's Preview rows); the shell keeps one table tab per table and selects
//! the front table tab's table here ([`Explorer::reveal_table`]). The tree is virtualised by `Tree`; only expanded branches
//! are materialised, so schemas with thousands of tables stay fast.

mod favorites;
mod inspector;
mod model;
mod schema;

pub use favorites::favorites_first;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _, h_flex, v_flex,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    list::ListItem,
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    spinner::Spinner,
    tooltip::Tooltip,
    tree::{Tree, TreeEntry, TreeEvent, TreeItem, TreeState},
};
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, ElementId, Entity,
    EventEmitter, Global, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StyledText, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    WeakEntity, Window, WindowId, actions, div, prelude::FluentBuilder as _, relative, rems,
};
use jnana_connections::{ConnStatus, Connections, ConnectionsEvent};
use jnana_db::{ColumnInfo, DbObject, ObjectKind, SidebarGroup, SidebarPrefs, SidebarSort, fmt, sql::quote_ident};
use jnana_ui::{AppIcon, AppPrefs, Shortcut, actions::{OpenPalette, ToggleDetails, key_binding}, on_tokio};
use uuid::Uuid;

pub use inspector::{InspectedObject, Inspector, InspectorEvent};
use model::{Query, SchemaGroup};
use schema::Snapshot;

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

/// Rows a preview query fetches.
const PREVIEW_LIMIT: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExplorerEvent {
    OpenQuery { connection: Uuid, sql: String, run: bool },
    /// Open (or bring forward) the table tab of `schema.name` (double-click,
    /// Enter, Preview rows).
    OpenTable { connection: Uuid, schema: SharedString, name: SharedString },
    /// Show this table or view in the inspector (⌘I, row menu › Table details).
    ShowDetails { connection: Uuid, schema: SharedString, name: SharedString },
}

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
}

enum Columns {
    Loading(#[allow(dead_code)] Task<()>),
    Ready(Arc<Vec<ColumnInfo>>),
    Failed(SharedString),
}

/// What the explorer knows about one connection's schema.
#[derive(Default)]
struct SchemaView {
    /// The snapshot `groups` was built from.
    snapshot: Option<Arc<Snapshot>>,
    groups: Vec<SchemaGroup>,
    loading: Option<Task<()>>,
    error: Option<SharedString>,
    columns: HashMap<SharedString, Columns>,
    expanded: HashSet<SharedString>,
    /// The session's current schema `groups` were built with (listed first).
    current_schema: Option<String>,
    /// Whether the Recent section was there at the last rebuild, so it opens
    /// when it first appears.
    recent_shown: bool,
    /// Schemas the user collapsed while a filter auto-expands the rest.
    collapsed_while_filtering: HashSet<SharedString>,
    /// Whether the Favorites folder was there at the last rebuild, so it
    /// opens when it first appears.
    favorites_shown: bool,
}

/// Display data of one materialised tree node, keyed by node id.
#[derive(Clone)]
enum Node {
    Schema { meta: SharedString },
    /// An object-type section (Group by › Object type).
    KindGroup { meta: SharedString },
    /// The Favorites folder, first in the tree.
    Favorites { meta: SharedString },
    /// The Recent section, after Favorites.
    RecentFolder,
    /// A statement under Recent: its full SQL, and how long ago it ran.
    Recent { sql: SharedString, meta: SharedString },
    Object { index: usize, kind: ObjectKind, meta: SharedString },
    /// A favorite the loaded schema lacks: flagged `missing` once loaded,
    /// not judged while loading.
    Absent { kind: ObjectKind, missing: bool },
    Column { meta: SharedString, primary_key: bool },
    Note { error: bool },
}

pub struct Explorer {
    connections: Entity<Connections>,
    filter: Entity<InputState>,
    query: Query,
    tree: Entity<TreeState>,
    views: HashMap<Uuid, SchemaView>,
    nodes: HashMap<SharedString, Node>,
    /// Objects shown in the tree under the current filter.
    shown_objects: usize,
    /// `seq` of the newest activity entry already inspected for schema changes.
    activity_seen: u64,
    /// Debounced reload after DDL ran on the active connection.
    pending_reload: Option<Task<()>>,
    /// Connections whose shared snapshot predates DDL run on them; they load
    /// from the server, not the cache, when they next become active.
    stale: HashSet<Uuid>,
    /// Connections seen as lost, so their return can trigger a reload.
    lost: HashSet<Uuid>,
    /// Tables open in a query tab of the connection in front, lower-case,
    /// both bare ("orders") and qualified ("public.orders").
    open_tables: HashSet<String>,
    /// The row whose "⋯" menu is open, so its button stays visible.
    menu_open: Option<SharedString>,
    /// The table or view last handed to the inspector, so a selection is
    /// followed once.
    followed: Option<SharedString>,
    /// The table of the table tab in front (or of the last one used): the
    /// tree selects it, now or once its connection's tables are loaded.
    revealed: Option<InspectedObject>,
    reveal_pending: bool,
    window: WindowId,
    /// Rebuilds once a minute while Recent is shown, so "2m" keeps counting.
    _clock: Task<()>,
    _subscriptions: Vec<Subscription>,
}

/// How long to wait after a schema change before reloading, so a script of
/// DDL statements causes one reload.
const DDL_RELOAD_DELAY: std::time::Duration = std::time::Duration::from_millis(300);

impl EventEmitter<ExplorerEvent> for Explorer {}

impl Explorer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let connections = Connections::global(cx);
        let connections_seq = connections.read(cx).activity().last_seq();
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter, or ? to search"));
        let tree = cx.new(|cx| TreeState::new(cx));
        let subscriptions = vec![
            cx.subscribe(&connections, Self::on_connections_event),
            cx.subscribe(&tree, Self::on_tree_event),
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
            cx.observe(&tree, |this, _, cx| this.follow_selection(cx)),
        ];
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(60)).await;
                let Ok(()) = this.update(cx, |this, cx| {
                    if this.nodes.values().any(|n| matches!(n, Node::Recent { .. })) {
                        this.rebuild(cx);
                    }
                }) else {
                    break;
                };
            }
        });
        let mut this = Self {
            connections,
            filter,
            query: Query::default(),
            tree,
            views: HashMap::new(),
            nodes: HashMap::new(),
            shown_objects: 0,
            activity_seen: connections_seq,
            pending_reload: None,
            stale: HashSet::new(),
            lost: HashSet::new(),
            open_tables: HashSet::new(),
            menu_open: None,
            followed: None,
            revealed: None,
            reveal_pending: false,
            window: window.window_handle().window_id(),
            _clock: clock,
            _subscriptions: subscriptions,
        };
        this.ensure_loaded(cx);
        this.rebuild(cx);
        this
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

    /// Selects `object` in the tree and scrolls it into view, opening its
    /// section: the table of the table tab in front. Waits for the tables of
    /// its connection when they are not loaded yet.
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
        let Some(view) = self.views.get_mut(&connection) else { return };
        let Some(snapshot) = view.snapshot.clone() else { return };
        self.reveal_pending = false;
        let objects = schema::objects(&snapshot);
        let Some(index) = objects.iter().position(|o| o.schema == schema.as_ref() && o.name == name.as_ref()) else {
            return;
        };
        // Open the section that holds it.
        let mut opened = false;
        if let Some(group) = view.groups.iter().find(|g| g.objects.contains(&index)).map(|g| g.id()) {
            opened = if filtering { view.collapsed_while_filtering.remove(&group) } else { view.expanded.insert(group) };
        }
        let node = model::object_id(&schema, &name);
        // The shell shows this table in the inspector already.
        self.followed = Some(node.clone());
        if opened {
            self.rebuild(cx);
        }
        self.tree.update(cx, |tree, cx| {
            if let Some(ix) = tree.index_of(&node) {
                tree.set_selected_index(Some(ix), cx);
                tree.scroll_to_item(ix, gpui_kit::ScrollStrategy::Center);
            }
        });
        cx.notify();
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
        cx.emit(ExplorerEvent::ShowDetails { connection, schema: obj.schema.into(), name: obj.name.into() });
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
            let Some(conn) = self.connections.read(cx).connection(id) else { continue };
            if let Some(view) = self.views.get_mut(&id)
                && let Some(snapshot) = view.snapshot.clone()
            {
                Self::apply_snapshot(view, snapshot, &conn, prefs);
            }
        }
        self.rebuild(cx);
    }

    fn on_connections_event(&mut self, _: Entity<Connections>, event: &ConnectionsEvent, cx: &mut Context<Self>) {
        match event {
            ConnectionsEvent::ProfilesChanged => {
                let known: HashSet<Uuid> = self.connections.read(cx).profiles().iter().map(|p| p.id).collect();
                self.views.retain(|id, _| known.contains(id));
                cx.notify();
            }
            ConnectionsEvent::StatusChanged(id) => {
                let (status, lost) = {
                    let c = self.connections.read(cx);
                    (c.status(*id), c.is_lost(*id))
                };
                if lost {
                    self.lost.insert(*id);
                }
                match status {
                    // Reconnecting a lost session: keep the tree and its expansion.
                    ConnStatus::Connecting if self.lost.contains(id) => {}
                    ConnStatus::Connected if !lost && self.lost.remove(id) => {
                        // Back after a reconnect: the schema may have changed meanwhile.
                        self.stale.insert(*id);
                        if let Some(view) = self.views.get_mut(id) {
                            view.snapshot = None;
                            view.groups.clear();
                            view.columns.clear();
                            view.loading = None;
                            view.error = None;
                        }
                    }
                    ConnStatus::Connected => {}
                    _ => {
                        self.lost.remove(id);
                        self.views.remove(id);
                    }
                }
                self.ensure_loaded(cx);
                if self.active(cx) == Some(*id) {
                    self.rebuild(cx);
                }
                cx.notify();
            }
            ConnectionsEvent::ActiveChanged(_) => {
                self.ensure_loaded(cx);
                self.rebuild(cx);
            }
            ConnectionsEvent::SchemaChanged(id) => {
                // Someone (maybe us) stored or dropped a snapshot: follow it.
                let cached = schema::cached(&self.connections, *id, cx);
                if let Some(view) = self.views.get_mut(id) {
                    let same = match (&cached, &view.snapshot) {
                        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                        (None, None) => true,
                        _ => false,
                    };
                    if !same {
                        view.snapshot = None;
                        view.groups.clear();
                    }
                }
                self.ensure_loaded(cx);
                if self.active(cx) == Some(*id) {
                    self.rebuild(cx);
                }
            }
            ConnectionsEvent::ActivityChanged => self.check_for_ddl(cx),
            // The session's schema leads the tree and opens.
            ConnectionsEvent::SessionSchemaChanged(id) => {
                let prefs = Self::sidebar_prefs(cx);
                let Some(conn) = self.connections.read(cx).connection(*id) else { return };
                if let Some(view) = self.views.get_mut(id)
                    && let Some(snapshot) = view.snapshot.clone()
                {
                    Self::apply_snapshot(view, snapshot, &conn, prefs);
                    if self.active(cx) == Some(*id) {
                        self.rebuild(cx);
                    }
                }
            }
        }
    }

    /// Makes sure the active, connected connection has its tables: from the
    /// shared cache when present, else loaded from the server.
    fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active(cx) else { return };
        let Some(conn) = self.connections.read(cx).connection(id) else { return };
        let view = self.views.entry(id).or_default();
        if view.snapshot.is_some() || view.loading.is_some() || view.error.is_some() {
            return;
        }
        if self.stale.remove(&id) {
            self.load_objects(id, cx);
            return;
        }
        if let Some(snapshot) = schema::cached(&self.connections, id, cx) {
            Self::apply_snapshot(view, snapshot, &conn, Self::sidebar_prefs(cx));
            return;
        }
        self.load_objects(id, cx);
    }

    fn load_objects(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(conn) = self.connections.read(cx).connection(id) else { return };
        let view = self.views.entry(id).or_default();
        view.error = None;
        view.loading = Some(cx.spawn(async move |this, cx| {
            let fetch = conn.clone();
            let result = on_tokio(&*cx, async move { fetch.list_objects().await }).await;
            _ = this.update(cx, |this, cx| {
                this.connections.update(cx, |c, cx| c.notify_activity(cx));
                let Some(view) = this.views.get_mut(&id) else { return };
                view.loading = None;
                match result {
                    Ok(objects) => {
                        let snapshot = schema::snapshot_from(objects);
                        Self::apply_snapshot(view, snapshot.clone(), &conn, Self::sidebar_prefs(cx));
                        // Emits SchemaChanged, which finds the view already current.
                        schema::store(&this.connections, id, snapshot, cx);
                    }
                    Err(e) => view.error = Some(format!("{e:#}").into()),
                }
                this.rebuild(cx);
                this.reload_expanded_columns(id, cx);
            });
        }));
        cx.notify();
    }

    fn apply_snapshot(view: &mut SchemaView, snapshot: Arc<Snapshot>, conn: &jnana_db::Connection, prefs: SidebarPrefs) {
        let objects = schema::objects(&snapshot);
        let by_schema = model::group_by_schema(objects, None);
        let current = conn.current_schema();
        let preferred = model::preferred_schema(conn.engine(), &conn.info, current.as_deref(), &by_schema);
        view.groups = model::build_groups(objects, prefs.group_by, prefs.sort_by, preferred.as_deref());
        // Something opens: the session's schema on first load and when the
        // session moves to another; the first section when none is open
        // (after switching the grouping).
        let none_open = !view.groups.iter().any(|g| view.expanded.contains(&g.id()));
        let schema_moved = view.current_schema.is_some() && view.current_schema != current;
        match (prefs.group_by, &preferred) {
            (SidebarGroup::Schema, Some(p)) if none_open || schema_moved => {
                view.expanded.insert(model::schema_id(p));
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

    /// After a reload, tables that were open fetch their columns again.
    fn reload_expanded_columns(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(view) = self.views.get(&id) else { return };
        let open: Vec<SharedString> = view
            .expanded
            .iter()
            .filter(|node| matches!(self.nodes.get(*node), Some(Node::Object { .. })))
            .filter(|node| !view.columns.contains_key(&model::canonical_id(node)))
            .cloned()
            .collect();
        for node in open {
            self.load_columns(node, cx);
        }
        if self.views.get(&id).is_some_and(|v| v.columns.values().any(|c| matches!(c, Columns::Loading(_)))) {
            self.rebuild(cx);
        }
    }

    /// Looks at statements logged since the last check; DDL that succeeded on
    /// the active connection schedules a debounced reload of its tables.
    fn check_for_ddl(&mut self, cx: &mut Context<Self>) {
        let connections = self.connections.read(cx);
        let active = connections.active();
        let entries = connections.activity().since(self.activity_seen);
        let (changed, newest) = model::schema_changes(&entries, self.activity_seen);
        self.activity_seen = newest;
        // A statement the user ran is new history: Recent lists it.
        let ran = active.is_some() && entries.iter().any(|e| e.origin == jnana_db::Origin::User && e.connection_id == active);
        if ran && Self::sidebar_prefs(cx).show_recent {
            self.rebuild(cx);
        }
        if changed.is_empty() {
            return;
        }
        let affected: Vec<Uuid> = changed.into_iter().collect();
        for id in &affected {
            if Some(*id) != active {
                // Reload when it becomes active again, keeping its expansion.
                self.stale.insert(*id);
                if let Some(view) = self.views.get_mut(id) {
                    view.snapshot = None;
                    view.groups.clear();
                    view.columns.clear();
                }
            }
        }
        let Some(id) = active.filter(|id| affected.contains(id)) else { return };
        if !self.views.get(&id).is_some_and(|v| v.snapshot.is_some()) {
            return;
        }
        self.pending_reload = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DDL_RELOAD_DELAY).await;
            _ = this.update(cx, |this, cx| {
                this.pending_reload = None;
                if this.active(cx) == Some(id) {
                    this.refresh(cx);
                }
            });
        }));
    }

    /// Whether the active connection's tables are loading (the sidebar's
    /// refresh button spins meanwhile).
    pub fn is_refreshing(&self, cx: &App) -> bool {
        self.active(cx).and_then(|id| self.views.get(&id)).is_some_and(|v| v.loading.is_some())
    }

    /// Reloads the active connection's tables and row estimates, and the
    /// columns of open tables (the sidebar's refresh, ⌘R, F5).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active(cx) else { return };
        if let Some(view) = self.views.get_mut(&id) {
            view.columns.clear();
            view.error = None;
            view.loading = None;
        }
        self.load_objects(id, cx);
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
                if matches!(self.nodes.get(node), Some(Node::Object { .. })) {
                    self.load_columns(node.clone(), cx);
                }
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

    /// Expands or collapses a node through the model (the tree's own toggle
    /// is private), loading columns when a table opens.
    fn toggle(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let filtering = !self.query.is_empty();
        let kind = self.nodes.get(node).cloned();
        let is_schema = kind.as_ref().is_some_and(Node::is_section);
        let Some(id) = self.active(cx) else { return };
        let Some(view) = self.views.get_mut(&id) else { return };
        let filtered_schema = filtering && is_schema;
        let expanded = if filtered_schema {
            !view.collapsed_while_filtering.contains(node)
        } else {
            view.expanded.contains(node)
        };
        let mut load = false;
        if expanded {
            if filtered_schema {
                view.collapsed_while_filtering.insert(node.clone());
            } else {
                view.expanded.remove(node);
            }
        } else {
            view.expanded.insert(node.clone());
            view.collapsed_while_filtering.remove(node);
            load = matches!(kind, Some(Node::Object { .. }));
        }
        if load {
            self.load_columns(node.clone(), cx);
        }
        self.rebuild(cx);
    }

    fn object(&self, node: &SharedString, cx: &App) -> Option<(Uuid, DbObject)> {
        let Some(Node::Object { index, .. }) = self.nodes.get(node) else { return None };
        let id = self.active(cx)?;
        let snapshot = self.views.get(&id)?.snapshot.as_ref()?;
        Some((id, schema::objects(snapshot).get(*index)?.clone()))
    }

    fn load_columns(&mut self, node: SharedString, cx: &mut Context<Self>) {
        let Some((id, obj)) = self.object(&node, cx) else { return };
        let Some(conn) = self.connections.read(cx).connection(id) else { return };
        let Some(view) = self.views.get_mut(&id) else { return };
        // Shared by the object's rows under its schema and under Favorites.
        let key = model::canonical_id(&node);
        if matches!(view.columns.get(&key), Some(Columns::Ready(_) | Columns::Loading(_))) {
            return;
        }
        let cache_key = key.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = on_tokio(&*cx, async move { conn.list_columns(&obj.schema, &obj.name).await }).await;
            _ = this.update(cx, |this, cx| {
                this.connections.update(cx, |c, cx| c.notify_activity(cx));
                let Some(view) = this.views.get_mut(&id) else { return };
                let state = match result {
                    Ok(cols) => Columns::Ready(Arc::new(cols)),
                    Err(e) => Columns::Failed(format!("Couldn’t load columns: {e:#}").into()),
                };
                view.columns.insert(cache_key, state);
                this.rebuild(cx);
            });
        });
        view.columns.insert(key, Columns::Loading(task));
    }

    /// Rebuilds the tree items from the model. Runs on data, filter or
    /// expansion changes, never per frame; only expanded branches are built.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let selected = self.tree.read(cx).selected_item().map(|item| item.id.clone());
        let mut nodes = HashMap::new();
        let mut items = Vec::new();
        let mut shown = 0;
        self.open_new_favorites(cx);
        let recent = self.recent_statements(cx);
        self.open_new_recent(!recent.is_empty(), cx);
        let active = self.active(cx);
        let engine = active.and_then(|id| self.connections.read(cx).profile(id)).map(|p| p.engine);
        if let Some(id) = active
            && let Some(view) = self.views.get(&id)
            && let Some(snapshot) = &view.snapshot
            && engine.is_some()
        {
            let objects = schema::objects(snapshot);
            let filtering = !self.query.is_empty();
            let favorites = favorites::of(id, cx);
            if let Some((folder, hits)) = favorites::folder_item(&favorites, view, objects, &self.query, &mut nodes) {
                shown += hits;
                items.push(folder);
            }
            if let Some(folder) = recent_item(&recent, view, &self.query, &mut nodes) {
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
                    hits.iter().map(|&ix| object_item(view, &objects[ix], ix, false, &mut nodes)).collect()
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

    /// The active connection's last statements for the Recent section (none
    /// when it is hidden).
    fn recent_statements(&self, cx: &App) -> Vec<jnana_db::HistoryEntry> {
        if !Self::sidebar_prefs(cx).show_recent {
            return Vec::new();
        }
        let connections = self.connections.read(cx);
        let (Some(id), Some(history)) = (connections.active(), connections.history()) else { return Vec::new() };
        let entries = history.recent(Some(id), 50);
        model::recent_statements(&entries, model::RECENT_LIMIT).into_iter().cloned().collect()
    }

    /// Opens the Recent section the first time it has statements.
    fn open_new_recent(&mut self, has: bool, cx: &App) {
        let Some(view) = self.active_view_mut(cx).filter(|v| v.snapshot.is_some()) else { return };
        if has && !view.recent_shown {
            view.expanded.insert(model::recent_folder_id());
        }
        view.recent_shown = has;
    }

    /// A new, empty query tab on the active connection (schema header "+").
    fn new_query(&mut self, cx: &mut Context<Self>) {
        if let Some(connection) = self.active(cx) {
            cx.emit(ExplorerEvent::OpenQuery { connection, sql: String::new(), run: false });
        }
    }

    /// "New query on orders": a query tab with the table's preview query, not run.
    fn new_query_on(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let Some((connection, obj)) = self.any_object(node, cx) else { return };
        let Some(engine) = self.connections.read(cx).profile(connection).map(|p| p.engine) else { return };
        let sql = jnana_db::preview_sql(engine, &obj, PREVIEW_LIMIT);
        cx.emit(ExplorerEvent::OpenQuery { connection, sql, run: false });
    }

    /// A statement under Recent opens in a new tab, not run.
    fn open_recent(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let Some(Node::Recent { sql, .. }) = self.nodes.get(node) else { return };
        let Some(connection) = self.active(cx) else { return };
        cx.emit(ExplorerEvent::OpenQuery { connection, sql: sql.to_string(), run: false });
    }

    fn selected_node(&self, cx: &App) -> Option<SharedString> {
        self.tree.read(cx).selected_item().map(|item| item.id.clone())
    }

    /// Opens the table's table tab (or brings it forward).
    fn preview(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let Some((connection, obj)) = self.object(node, cx) else { return };
        cx.emit(ExplorerEvent::OpenTable { connection, schema: obj.schema.into(), name: obj.name.into() });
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
            Some(Node::Schema { .. } | Node::Column { .. }) => node_label(node).unwrap_or_default(),
            Some(Node::Recent { sql, .. }) => sql.to_string(),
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
                Some(Node::Recent { .. }) => self.open_recent(&node, cx),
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
    fn render_no_connection(&self, cx: &App) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .px_2()
            .py_2()
            .gap_1()
            .text_sm()
            .child("No connection open")
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .text_color(muted)
                    .child("Use + in the title bar, or")
                    .child(Shortcut::new(Box::new(OpenPalette), None)),
            )
            .into_any_element()
    }

    /// Why the active connection has no tables to show, with the way back.
    fn render_connection_problem(&self, id: Uuid, error: SharedString, cx: &App) -> AnyElement {
        let danger = cx.theme().danger;
        let conns = self.connections.clone();
        let tip = error.clone();
        v_flex()
            .px_2()
            .py_2()
            .gap_2()
            .items_start()
            .child(
                h_flex()
                    .gap_1p5()
                    .text_sm()
                    .child(Icon::new(AppIcon::Error).small().text_color(danger))
                    .child("Couldn’t connect"),
            )
            .child(
                div()
                    .id("explorer-connect-error")
                    .text_xs()
                    .text_color(danger)
                    .line_clamp(6)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(error),
            )
            .child(
                Button::new("explorer-retry-connect")
                    .outline()
                    .small()
                    .label("Retry")
                    .on_click(move |_, _, cx| conns.update(cx, |c, cx| c.connect(id, cx))),
            )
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
            .child(
                Button::new("explorer-reconnect")
                    .outline()
                    .xsmall()
                    .label("Reconnect")
                    .loading(reconnecting)
                    .on_click(move |_, _, cx| conns.update(cx, |c, cx| c.reconnect(id, cx))),
            )
            .into_any_element()
    }

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let message = |text: SharedString| div().px_2().py_2().text_sm().text_color(muted).child(text);
        let connections = self.connections.read(cx);
        let Some(id) = connections.active() else {
            return self.render_no_connection(cx);
        };
        match connections.status(id) {
            ConnStatus::Idle => {
                let conns = self.connections.clone();
                return v_flex()
                    .gap_2()
                    .items_start()
                    .child(message("Not connected".into()))
                    .child(
                        div().px_2().child(
                            Button::new("explorer-connect")
                                .outline()
                                .small()
                                .label("Connect")
                                .on_click(move |_, _, cx| conns.update(cx, |c, cx| c.set_active(id, cx))),
                        ),
                    )
                    .into_any_element();
            }
            // While a lost session reconnects, keep showing its tables.
            ConnStatus::Connecting if self.lost.contains(&id) => {}
            ConnStatus::Connecting => {
                return h_flex()
                    .px_2()
                    .py_2()
                    .gap_2()
                    .child(Spinner::new().xsmall())
                    .child(div().text_sm().text_color(muted).child("Connecting…"))
                    .into_any_element();
            }
            ConnStatus::Failed(e) => return self.render_connection_problem(id, e.into(), cx),
            ConnStatus::Connected => {}
        }
        let view = self.views.get(&id);
        if let Some(error) = view.and_then(|v| v.error.clone()) {
            return v_flex()
                .px_2()
                .py_2()
                .gap_2()
                .items_start()
                .child(
                    h_flex()
                        .gap_1p5()
                        .text_sm()
                        .child(Icon::new(AppIcon::Error).small().text_color(danger))
                        .child("Couldn’t load tables"),
                )
                .child(div().text_xs().text_color(danger).child(error))
                .child(
                    Button::new("explorer-retry-load")
                        .outline()
                        .small()
                        .label("Retry")
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                )
                .into_any_element();
        }
        if view.is_none_or(|v| v.snapshot.is_none()) {
            return h_flex()
                .px_2()
                .py_2()
                .gap_2()
                .child(Spinner::new().xsmall())
                .child(div().text_sm().text_color(muted).child("Loading tables…"))
                .into_any_element();
        }
        if self.shown_objects == 0 {
            let text = if self.query.is_empty() {
                "No tables or views".to_string()
            } else {
                format!("No tables match “{}”", self.filter.read(cx).value().trim())
            };
            return message(text.into()).into_any_element();
        }
        self.render_tree(cx).into_any_element()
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
        div()
            .key_context(TREE_CONTEXT)
            .size_full()
            .on_action(cx.listener(Self::on_preview_rows))
            .on_action(cx.listener(Self::on_copy_name))
            .on_action(cx.listener(Self::on_copy_qualified))
            .on_action(cx.listener(Self::on_refresh))
            .on_action(cx.listener(Self::on_toggle_favorite))
            .child(
                Tree::new(&self.tree, move |ix, entry, selected, _, cx| render_row(&weak, &tree, ix, entry, selected, cx))
                    .context_menu(move |_, entry, menu, _, cx| tree_menu(&menu_weak, entry, menu, cx))
                    .size_full(),
            )
    }

    /// The Group and sort menu beside the filter.
    fn render_group_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = Self::sidebar_prefs(cx);
        let weak = cx.weak_entity();
        Button::new("explorer-group-sort")
            .ghost()
            .small()
            .icon(AppIcon::GroupSort)
            .tooltip("Group and sort")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let choice = |label: &'static str, checked: bool, edit: fn(&mut SidebarPrefs)| {
                    let weak = weak.clone();
                    PopupMenuItem::new(label).checked(checked).on_click(move |_, _, cx| {
                        _ = weak.update(cx, |this, cx| this.set_sidebar_prefs(edit, cx));
                    })
                };
                menu.label("Group by")
                    .item(choice("Schema", prefs.group_by == SidebarGroup::Schema, |p| p.group_by = SidebarGroup::Schema))
                    .item(choice("Object type", prefs.group_by == SidebarGroup::ObjectType, |p| {
                        p.group_by = SidebarGroup::ObjectType
                    }))
                    .separator()
                    .label("Sort by")
                    .item(choice("Name", prefs.sort_by == SidebarSort::Name, |p| p.sort_by = SidebarSort::Name))
                    .item(choice("Size (largest first)", prefs.sort_by == SidebarSort::Size, |p| p.sort_by = SidebarSort::Size))
                    .separator()
                    .item(choice("Show Recent", prefs.show_recent, |p| p.show_recent = !p.show_recent))
            })
    }
}

impl Render for Explorer {
    /// The schema tree of the active connection, under its filter. The
    /// connections themselves are tabs in the window's title bar.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active(cx);
        let body = self.render_body(cx);
        // Lost, or reconnecting after being lost, until the session is back.
        let notice = active.filter(|id| self.lost.contains(id)).map(|id| self.render_lost_notice(id, cx));
        let group_menu = active.is_some().then(|| self.render_group_menu(cx).into_any_element());
        let theme = cx.theme();
        v_flex()
            .size_full()
            .min_h_0()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .when(active.is_some(), |this| {
                this.child(
                    // The height of the query-tab row beside it, with the same
                    // hairline, so the two read as one header band.
                    h_flex()
                        .flex_none()
                        .h(jnana_ui::BAR_HEIGHT)
                        .gap_1()
                        .pl(rems(0.5))
                        .pr(rems(0.375))
                        .border_b_1()
                        .border_color(theme.border)
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.filter)
                                    .id("explorer-filter")
                                    .small()
                                    .cleanable(true)
                                    .prefix(Icon::new(AppIcon::Filter).small().text_color(theme.muted_foreground)),
                            ),
                        )
                        .children(group_menu),
                )
            })
            .children(notice)
            .child(div().flex_1().min_h_0().pt(rems(0.375)).px(rems(0.375)).child(body))
    }
}

impl Node {
    /// A top-level section of the tree: it folds, and its row is a header.
    fn is_section(&self) -> bool {
        matches!(self, Node::Schema { .. } | Node::KindGroup { .. } | Node::Favorites { .. } | Node::RecentFolder)
    }
}

/// The Recent section: the connection's last statements, newest first,
/// narrowed by the filter; `None` when there are none (or it is hidden).
fn recent_item(
    recent: &[jnana_db::HistoryEntry],
    view: &SchemaView,
    query: &model::Query,
    nodes: &mut HashMap<SharedString, Node>,
) -> Option<TreeItem> {
    let hits: Vec<(usize, &jnana_db::HistoryEntry)> =
        recent.iter().enumerate().filter(|(_, e)| query.matches(&e.sql)).collect();
    if hits.is_empty() {
        return None;
    }
    let fid = model::recent_folder_id();
    let expanded = if query.is_empty() {
        view.expanded.contains(&fid)
    } else {
        !view.collapsed_while_filtering.contains(&fid)
    };
    nodes.insert(fid.clone(), Node::RecentFolder);
    let children: Vec<TreeItem> = if expanded {
        let now = chrono::Local::now();
        hits.into_iter()
            .map(|(i, e)| {
                let id = model::recent_id(e.at.timestamp_millis(), i);
                let meta = model::relative_time(now, e.at);
                nodes.insert(id.clone(), Node::Recent { sql: e.sql.clone().into(), meta: meta.into() });
                TreeItem::new(id, model::one_line(&e.sql, 200))
            })
            .collect()
    } else {
        vec![collapsed_child(&fid)]
    };
    Some(TreeItem::new(fid, "Recent").expanded(expanded).children(children))
}

// -------------------------------------------------------------------------
// Tree items and rows
// -------------------------------------------------------------------------

fn collapsed_child(parent: &SharedString) -> TreeItem {
    // A collapsed branch needs one child to be expandable; its real children
    // are built only when it opens.
    TreeItem::new(model::placeholder_id(parent), "").disabled(true)
}

/// The tree item of a table or view, under its schema or, with `favorite`,
/// under Favorites: there it has ids of its own (it expands and selects on its
/// own) and reads the same columns cache.
fn object_item(
    view: &SchemaView,
    obj: &DbObject,
    index: usize,
    favorite: bool,
    nodes: &mut HashMap<SharedString, Node>,
) -> TreeItem {
    let key = model::object_id(&obj.schema, &obj.name);
    let place = |id: SharedString| if favorite { model::favorite_id(&id) } else { id };
    let oid = place(key.clone());
    let meta: SharedString = match obj.kind {
        ObjectKind::Table => obj.row_estimate.map(fmt::estimate).unwrap_or_default().into(),
        kind => kind.label().into(),
    };
    nodes.insert(oid.clone(), Node::Object { index, kind: obj.kind, meta });
    let expanded = view.expanded.contains(&oid);
    let children: Vec<TreeItem> = if !expanded {
        vec![collapsed_child(&oid)]
    } else {
        let note = |text: SharedString, error: bool, nodes: &mut HashMap<SharedString, Node>| {
            let id = model::placeholder_id(&oid);
            nodes.insert(id.clone(), Node::Note { error });
            vec![TreeItem::new(id, text).disabled(true)]
        };
        match view.columns.get(&key) {
            Some(Columns::Ready(cols)) if cols.is_empty() => note("No columns".into(), false, nodes),
            Some(Columns::Ready(cols)) => cols
                .iter()
                .map(|c| {
                    let id = place(model::column_id(&obj.schema, &obj.name, &c.name));
                    let meta = if c.primary_key { format!("{} · PK", c.data_type) } else { c.data_type.clone() };
                    nodes.insert(id.clone(), Node::Column { meta: meta.into(), primary_key: c.primary_key });
                    TreeItem::new(id, c.name.clone())
                })
                .collect(),
            Some(Columns::Failed(e)) => note(e.clone(), true, nodes),
            Some(Columns::Loading(_)) | None => note("Loading columns…".into(), false, nodes),
        }
    };
    TreeItem::new(oid, obj.name.clone()).expanded(expanded).children(children)
}

/// The label part of a node id, for nodes whose label is their name.
fn node_label(node: &SharedString) -> Option<String> {
    node.rsplit('\u{1f}').next().map(str::to_string)
}

/// The header row of a section (Favorites, Recent, a schema or object type):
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
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let meta = match node {
        Node::Schema { meta } | Node::KindGroup { meta } => meta.clone(),
        // Favorites shows how many; the meta reads "2 objects".
        Node::Favorites { meta } => meta.split(' ').next().unwrap_or_default().to_string().into(),
        _ => SharedString::default(),
    };
    let group = SharedString::from(format!("explorer-section-{}", item.id));
    let group_hover = group.clone();
    // A schema offers Refresh schema while hovered, in place of its count.
    let refresh = matches!(node, Node::Schema { .. }).then(|| {
        let weak = explorer.clone();
        let schema = item.label.clone();
        let tip_schema = schema.clone();
        div()
            .id(ElementId::Name(format!("explorer-refresh-schema-tip-{}", item.id).into()))
            .opacity(0.)
            .group_hover(group.clone(), |s| s.opacity(1.))
            .tooltip(move |window, cx| {
                let schema = tip_schema.clone();
                Tooltip::element(move |_, cx| {
                    v_flex().gap_0p5().child("Refresh schema").child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("Reloads {schema} tables and row estimates")),
                    )
                })
                .build(window, cx)
            })
            .child(
                Button::new(ElementId::Name(format!("explorer-refresh-schema-{}", item.id).into()))
                    .ghost()
                    .xsmall()
                    .icon(AppIcon::Refresh)
                    .accessibility_label(SharedString::from(format!("Refresh schema {schema}")))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        _ = weak.update(cx, |this, cx| this.refresh(cx));
                    }),
            )
    });
    let has_refresh = refresh.is_some();
    ListItem::new(ElementId::Name(format!("explorer-row-{}", item.id).into()))
        .selected(selected)
        .group(group)
        .h(rems(1.625))
        .py_0()
        .pl(rems(0.5))
        .pr(rems(0.375))
        .rounded(theme.radius)
        .text_xs()
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(muted)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .child(div().min_w_0().truncate().child(item.label.clone()))
                .child(
                    Icon::new(if entry.is_expanded() { IconName::ChevronDown } else { IconName::ChevronRight })
                        .xsmall()
                        .text_color(muted),
                )
                .child(div().flex_1())
                // The count and the refresh button share one slot: the button
                // takes the count's place while the row is hovered.
                .child(
                    div()
                        .flex_none()
                        .relative()
                        .min_w(rems(1.25))
                        .flex()
                        .items_center()
                        .justify_end()
                        .when(!meta.is_empty(), |this| {
                            this.child(
                                div()
                                    .font_weight(gpui_kit::FontWeight::NORMAL)
                                    .when(has_refresh, |this| this.group_hover(group_hover.clone(), |s| s.opacity(0.)))
                                    .child(meta),
                            )
                        })
                        .children(refresh.map(|button| {
                            div().absolute().top_0().bottom_0().right_0().flex().items_center().child(button)
                        })),
                ),
        )
}

/// One row of the tree: a section header, a table or view (with its "⋯"
/// menu on hover), a column, a statement under Recent, or a note.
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
    let mono = theme.mono_font_family.clone();
    let muted = theme.muted_foreground;
    // Rows sit under their section header; columns one step further in.
    let depth = entry.depth().saturating_sub(1) as f32;
    let is_object = matches!(node, Some(Node::Object { .. }));
    // A favorite the loaded schema lacks: selectable, but nothing to open.
    let is_absent = matches!(node, Some(Node::Absent { .. }));
    let missing = matches!(node, Some(Node::Absent { missing: true, .. }));
    let is_recent = matches!(node, Some(Node::Recent { .. }));
    // Under Favorites (or grouped by type) a table names its schema, muted,
    // when there are several.
    let schema_hint = (is_object || is_absent)
        && several_schemas
        && (model::is_favorite_node(&item.id) || Explorer::sidebar_prefs(cx).group_by == SidebarGroup::ObjectType);
    let toggle = explorer.clone();
    let toggle_id = item.id.clone();
    let caret = div()
        .id(ElementId::Name(format!("explorer-caret-{}", item.id).into()))
        .flex_none()
        .w(rems(0.75))
        .flex()
        .items_center()
        .justify_center()
        .when(is_object, |this| {
            // Tables expand from the caret (or the arrow keys); a click on the
            // row only selects, so a double-click can preview without toggling.
            this.on_click(move |_, _, cx| {
                cx.stop_propagation();
                _ = toggle.update(cx, |this, cx| this.toggle(&toggle_id, cx));
            })
        })
        .when(entry.is_folder(), |this| {
            this.child(
                Icon::new(if entry.is_expanded() { IconName::ChevronDown } else { IconName::ChevronRight })
                    .xsmall()
                    .text_color(muted),
            )
        });
    let (meta, is_column, error) = match &node {
        Some(Node::Schema { meta } | Node::KindGroup { meta } | Node::Favorites { meta } | Node::Object { meta, .. }) => {
            (Some(meta.clone()), false, false)
        }
        Some(Node::Recent { meta, .. }) => (Some(meta.clone()), false, false),
        Some(Node::Column { meta, .. }) => (Some(meta.clone()), true, false),
        Some(Node::Note { error }) => (None, false, *error),
        Some(Node::Absent { .. } | Node::RecentFolder) | None => (None, false, false),
    };
    // What the row is, at a glance. Columns carry a type name instead of an
    // icon, so the only mark at that level is the key of a primary key.
    let kind_icon = match &node {
        Some(Node::Schema { .. }) if entry.is_expanded() => Some(AppIcon::SchemaOpen),
        Some(Node::Schema { .. }) => Some(AppIcon::Schema),
        Some(Node::Favorites { .. }) => Some(AppIcon::Favorited),
        Some(Node::Object { kind, .. } | Node::Absent { kind, .. }) => Some(AppIcon::for_object(*kind)),
        Some(Node::Recent { .. }) => Some(AppIcon::History),
        Some(Node::Column { primary_key: true, .. }) => Some(AppIcon::PrimaryKey),
        Some(Node::Note { error: true }) => Some(AppIcon::Error),
        _ => None,
    };
    // A fixed slot the width of the icon: names stay on one spine per level
    // whether or not the row has an icon.
    let kind_slot = div().flex_none().w(rems(0.875)).flex().items_center().justify_center().when_some(
        kind_icon,
        |this, icon| this.child(Icon::new(icon).small().text_color(if error { theme.danger } else { muted })),
    );
    // Names are often cut off at sidebar width: the tooltip has the full name
    // and what the row's trailing text abbreviates.
    let label = item.label.clone();
    let tip: Option<SharedString> = match &node {
        Some(Node::Absent { missing: true, .. }) => Some(format!("{label} · Not found in this connection").into()),
        Some(Node::Absent { kind, .. }) => Some(format!("{label} · {}", kind.label()).into()),
        Some(Node::Object { kind: ObjectKind::Table, meta, .. }) if !meta.is_empty() => {
            Some(format!("{label} · table · {meta} rows").into())
        }
        Some(Node::Object { kind, .. }) => Some(format!("{label} · {}", kind.label()).into()),
        Some(Node::Column { meta, .. }) => Some(format!("{label} · {meta}").into()),
        Some(Node::Recent { sql, .. }) => Some(model::one_line(sql, 600).into()),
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
            .map(|this| {
                if is_column {
                    this.flex_1().min_w_0().truncate().text_right().font_family(mono.clone())
                } else {
                    this.flex_none()
                }
            })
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
    ListItem::new(ElementId::Name(format!("explorer-row-{}", item.id).into()))
        .selected(selected)
        .group(group)
        .h(rems(1.75))
        .py_0()
        .pl(rems(0.5 + depth * 0.875))
        .pr(rems(0.375))
        .rounded(theme.radius)
        .text_sm()
        .child(
            h_flex()
                .gap(rems(0.375))
                .w_full()
                .h_full()
                .min_w_0()
                .when(!is_recent, |this| this.child(caret))
                .child(kind_slot)
                .child(
                    div()
                        .id(ElementId::Name(format!("explorer-label-{}", item.id).into()))
                        .when_some(tip, |this, tip| {
                            this.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        })
                        .min_w_0()
                        .truncate()
                        // A column keeps its name and lets a long type truncate
                        // instead; tables and schemas truncate their name.
                        .map(|this| if is_column { this.flex_none().max_w(relative(0.7)) } else { this.flex_1() })
                        .when(is_column || is_recent, |this| this.font_family(mono.clone()).text_xs().text_color(muted))
                        .when(error, |this| this.text_color(theme.danger))
                        .when(missing || matches!(node, Some(Node::Note { error: false })), |this| this.text_color(muted))
                        .map(|this| {
                            if schema_hint {
                                // One run of text, so a narrow sidebar cuts the
                                // schema before the name.
                                let schema = model::object_of(&item.id).map(|(schema, _)| schema).unwrap_or_default();
                                let text = format!("{}  {schema}", item.label);
                                let muted_from = item.label.len();
                                let style = HighlightStyle { color: Some(muted), ..Default::default() };
                                this.child(StyledText::new(text.clone()).with_highlights([(muted_from..text.len(), style)]))
                            } else {
                                this.child(item.label.clone())
                            }
                        }),
                )
                .children(trailing)
                // A table with a query tab open, as the Claude app marks a
                // live session in its sidebar.
                .when(open_in_tab, |this| {
                    this.child(div().flex_none().size_1p5().rounded_full().bg(theme.primary))
                }),
        )
        .when(is_object || is_absent || is_recent, |this| {
            this.on_click(move |event: &ClickEvent, window, cx| {
                // Handled here instead of by the tree, which would toggle on
                // every click of a double-click.
                cx.stop_propagation();
                tree.update(cx, |tree, cx| {
                    tree.set_selected_index(Some(ix), cx);
                    tree.focus(window, cx);
                });
                if is_recent && event.click_count() == 1 {
                    _ = open.update(cx, |this, cx| this.open_recent(&id, cx));
                } else if !is_recent && event.click_count() == 2 {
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
    Button::new(ElementId::Name(format!("explorer-more-{node}").into()))
        .ghost()
        .xsmall()
        .icon(IconName::Ellipsis)
        .tooltip("More actions")
        .selected(open)
        .when(!open, |this| this.opacity(0.).group_hover(group, |s| s.opacity(1.)))
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
            let Some(this) = weak.upgrade() else { return menu };
            object_menu(&this, &menu_node, menu, cx)
        })
        .on_open_change(move |open, _, cx| {
            let node = open_node.clone();
            let open = *open;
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
    let name = explorer.any_object(node, cx).map(|(_, o)| o.name).unwrap_or_default();
    let item = |label: SharedString, f: fn(&mut Explorer, &SharedString, &mut Context<Explorer>)| {
        let this = this.downgrade();
        let node = node.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            _ = this.update(cx, |this, cx| f(this, &node, cx));
        })
    };
    menu.item(item("Preview rows".into(), |this, node, cx| this.preview(node, cx)).action(Box::new(PreviewRows)).disabled(absent))
        .item(
            item("Table details".into(), |this, node, cx| this.show_details(node, cx))
                .action(Box::new(ToggleDetails))
                .disabled(absent),
        )
        .item(item(format!("New query on {name}").into(), |this, node, cx| this.new_query_on(node, cx)).disabled(absent))
        .separator()
        .item(item("Copy name".into(), |this, node, cx| this.copy(node, false, cx)).action(Box::new(CopyName)))
        .item(item("Copy qualified name".into(), |this, node, cx| this.copy(node, true, cx)).action(Box::new(CopyQualifiedName)))
        .separator()
        .when_some(favorites::menu_item(this, node, cx), |menu, star| menu.item(star))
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
        Some(Node::Favorites { .. } | Node::KindGroup { .. }) => menu.item(item("Refresh", |this, _, cx| this.refresh(cx))),
        Some(Node::Schema { .. }) => menu
            .item(item("New query", |this, _, cx| this.new_query(cx)))
            .item(item("Copy name", |this, node, cx| this.copy(node, false, cx)))
            .separator()
            .item(item("Refresh", |this, _, cx| this.refresh(cx))),
        Some(Node::Recent { .. }) => menu
            .item(item("Open in new tab", |this, node, cx| this.open_recent(node, cx)))
            .item(item("Copy SQL", |this, node, cx| this.copy(node, false, cx))),
        Some(Node::RecentFolder) => menu.item(item("Hide Recent", |this, _, cx| {
            this.set_sidebar_prefs(|p| p.show_recent = false, cx)
        })),
        Some(Node::Column { .. }) => menu.item(item("Copy name", |this, node, cx| this.copy(node, false, cx))),
        _ => menu,
    }
}
