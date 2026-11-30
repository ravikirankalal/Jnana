//! The sidebar: saved connections with their status, and the schema tree of
//! the active connection (schemas → tables and views → columns).
//!
//! Tables and views open as a preview query (double-click, Enter, or the
//! context menu). The tree is virtualised by `Tree`; only expanded branches
//! are materialised, so schemas with thousands of tables stay fast.

mod model;
mod schema;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    list::ListItem,
    menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
    spinner::Spinner,
    tooltip::Tooltip,
    tree::{Tree, TreeEntry, TreeEvent, TreeItem, TreeState},
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, ElementId, Entity,
    EventEmitter, Global, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    WeakEntity, Window, actions, div, prelude::FluentBuilder as _, relative, rems,
};
use jnana_connections::{ConnStatus, Connections, ConnectionsEvent, StatusIndicator};
use jnana_db::{ColumnInfo, DbObject, ObjectKind, fmt, sql::quote_ident};
use jnana_ui::{AppIcon, EngineBadge, actions::key_binding, on_tokio};
use uuid::Uuid;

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
    /// Schemas the user collapsed while a filter auto-expands the rest.
    collapsed_while_filtering: HashSet<SharedString>,
}

/// Display data of one materialised tree node, keyed by node id.
#[derive(Clone)]
enum Node {
    Schema { meta: SharedString },
    Object { index: usize, kind: ObjectKind, meta: SharedString },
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
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter tables"));
        let tree = cx.new(|cx| TreeState::new(cx));
        let subscriptions = vec![
            cx.subscribe(&connections, Self::on_connections_event),
            cx.subscribe(&tree, Self::on_tree_event),
            cx.subscribe_in(&filter, window, |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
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
        ];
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
            Self::apply_snapshot(view, snapshot, &conn);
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
                        Self::apply_snapshot(view, snapshot.clone(), &conn);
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

    fn apply_snapshot(view: &mut SchemaView, snapshot: Arc<Snapshot>, conn: &jnana_db::Connection) {
        let objects = schema::objects(&snapshot);
        let groups = model::group_by_schema(objects, None);
        let preferred = model::preferred_schema(conn.engine(), &conn.info, &groups);
        view.groups = model::group_by_schema(objects, preferred.as_deref());
        if view.expanded.is_empty()
            && let Some(p) = preferred
        {
            view.expanded.insert(model::schema_id(&p));
        }
        view.snapshot = Some(snapshot);
    }

    /// After a reload, tables that were open fetch their columns again.
    fn reload_expanded_columns(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(view) = self.views.get(&id) else { return };
        let open: Vec<SharedString> = view
            .expanded
            .iter()
            .filter(|node| matches!(self.nodes.get(*node), Some(Node::Object { .. })))
            .filter(|node| !view.columns.contains_key(*node))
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

    fn refresh(&mut self, cx: &mut Context<Self>) {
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
                if filtering && matches!(self.nodes.get(node), Some(Node::Schema { .. })) {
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
        let is_schema = matches!(kind, Some(Node::Schema { .. }));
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
        if matches!(view.columns.get(&node), Some(Columns::Ready(_) | Columns::Loading(_))) {
            return;
        }
        let key = node.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = on_tokio(&*cx, async move { conn.list_columns(&obj.schema, &obj.name).await }).await;
            _ = this.update(cx, |this, cx| {
                this.connections.update(cx, |c, cx| c.notify_activity(cx));
                let Some(view) = this.views.get_mut(&id) else { return };
                let state = match result {
                    Ok(cols) => Columns::Ready(Arc::new(cols)),
                    Err(e) => Columns::Failed(format!("Couldn’t load columns: {e:#}").into()),
                };
                view.columns.insert(key, state);
                this.rebuild(cx);
            });
        });
        view.columns.insert(node, Columns::Loading(task));
    }

    /// Rebuilds the tree items from the model. Runs on data, filter or
    /// expansion changes, never per frame; only expanded branches are built.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let selected = self.tree.read(cx).selected_item().map(|item| item.id.clone());
        let mut nodes = HashMap::new();
        let mut items = Vec::new();
        let mut shown = 0;
        let engine = self.active(cx).and_then(|id| self.connections.read(cx).profile(id)).map(|p| p.engine);
        if let Some(view) = self.active(cx).and_then(|id| self.views.get(&id))
            && let Some(snapshot) = &view.snapshot
            && engine.is_some()
        {
            let objects = schema::objects(snapshot);
            let filtering = !self.query.is_empty();
            for (group, hits) in model::filter_groups(&view.groups, objects, &self.query) {
                shown += hits.len();
                let sid = model::schema_id(&group.name);
                let expanded = if filtering {
                    !view.collapsed_while_filtering.contains(&sid)
                } else {
                    view.expanded.contains(&sid)
                };
                let meta = model::object_count(hits.len(), group.objects.len(), filtering);
                nodes.insert(sid.clone(), Node::Schema { meta: meta.into() });
                let children: Vec<TreeItem> = if expanded {
                    hits.iter().map(|&ix| object_item(view, &objects[ix], ix, &mut nodes)).collect()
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
        cx.notify();
    }

    fn selected_node(&self, cx: &App) -> Option<SharedString> {
        self.tree.read(cx).selected_item().map(|item| item.id.clone())
    }

    fn preview(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let Some((connection, obj)) = self.object(node, cx) else { return };
        let Some(engine) = self.connections.read(cx).profile(connection).map(|p| p.engine) else { return };
        let sql = jnana_db::preview_sql(engine, &obj, PREVIEW_LIMIT);
        cx.emit(ExplorerEvent::OpenQuery { connection, sql, run: true });
    }

    fn copy(&self, node: &SharedString, qualified: bool, cx: &mut Context<Self>) {
        let text = match self.nodes.get(node) {
            Some(Node::Object { .. }) => {
                let Some((id, obj)) = self.object(node, cx) else { return };
                if qualified {
                    let Some(engine) = self.connections.read(cx).profile(id).map(|p| p.engine) else { return };
                    format!("{}.{}", quote_ident(&obj.schema, engine), quote_ident(&obj.name, engine))
                } else {
                    obj.name
                }
            }
            Some(Node::Schema { .. } | Node::Column { .. }) => node_label(node).unwrap_or_default(),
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
                Some(Node::Schema { .. }) => self.toggle(&node, cx),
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

    fn render_connections(&self, cx: &App) -> AnyElement {
        let connections = self.connections.read(cx);
        let active = connections.active();
        let (radius, list_active, list_hover, muted, danger) = {
            let t = cx.theme();
            (t.radius, t.list_active, t.list_hover, t.muted_foreground, t.danger)
        };
        let rows: Vec<AnyElement> = connections
            .profiles()
            .iter()
            .map(|profile| {
                let id = profile.id;
                let status = connections.status(id);
                // A dropped session still reads as Connected until reconnected.
                let lost = connections.is_lost(id) && status != ConnStatus::Connecting;
                let is_active = active == Some(id);
                let conns = self.connections.clone();
                let failed = match &status {
                    ConnStatus::Failed(e) => Some(SharedString::from(e.clone())),
                    _ => None,
                };
                let menu_conns = self.connections.clone();
                let menu_status = status.clone();
                let menu_lost = lost;
                v_flex()
                    .id(ElementId::Name(format!("connection-{id}").into()))
                    .px_2()
                    .py(rems(0.3125))
                    .gap_0p5()
                    .rounded(radius)
                    .when(is_active, |this| this.bg(list_active))
                    .when(!is_active, |this| this.hover(|s| s.bg(list_hover)))
                    .on_click(move |_, _, cx| conns.update(cx, |c, cx| c.set_active(id, cx)))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(StatusIndicator::new(status.clone()).lost(lost))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .when(is_active, |this| this.font_semibold())
                                    .child(profile.display_name()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(if lost { danger } else { muted })
                                    .child(if lost { "connection lost" } else { status.label() }),
                            )
                            .child(EngineBadge::new(profile.engine).short()),
                    )
                    .when_some(failed, |this, error| {
                        let retry_conns = self.connections.clone();
                        let tip = error.clone();
                        this.child(
                            h_flex()
                                .gap_2()
                                .pl(rems(1.5))
                                .child(
                                    div()
                                        .id(ElementId::Name(format!("connection-error-{id}").into()))
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(danger)
                                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                                        .child(error),
                                )
                                .child(
                                    Button::new(ElementId::Name(format!("connection-retry-{id}").into()))
                                        .ghost()
                                        .xsmall()
                                        .label("Retry")
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            retry_conns.update(cx, |c, cx| c.connect(id, cx));
                                        }),
                                ),
                        )
                    })
                    .when(lost, |this| {
                        let reconnect_conns = self.connections.clone();
                        this.child(
                            h_flex()
                                .gap_2()
                                .pl(rems(1.5))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(muted)
                                        .child("Session ended by the server"),
                                )
                                .child(
                                    Button::new(ElementId::Name(format!("connection-reconnect-{id}").into()))
                                        .ghost()
                                        .xsmall()
                                        .label("Reconnect")
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            reconnect_conns.update(cx, |c, cx| c.reconnect(id, cx));
                                        }),
                                ),
                        )
                    })
                    .context_menu(move |menu, _, _| {
                        let edit = PopupMenuItem::new("Edit…")
                            .on_click(move |_, window, cx| jnana_connections::open_connection_dialog(Some(id), window, cx));
                        let conns = menu_conns.clone();
                        let session = match &menu_status {
                            ConnStatus::Connected | ConnStatus::Connecting => PopupMenuItem::new("Disconnect")
                                .on_click(move |_, _, cx| conns.update(cx, |c, cx| c.disconnect(id, cx))),
                            ConnStatus::Failed(_) => PopupMenuItem::new("Retry")
                                .on_click(move |_, _, cx| conns.update(cx, |c, cx| c.connect(id, cx))),
                            ConnStatus::Idle => PopupMenuItem::new("Connect")
                                .on_click(move |_, _, cx| conns.update(cx, |c, cx| c.set_active(id, cx))),
                        };
                        let menu = menu.item(edit);
                        let menu = if menu_lost {
                            let conns = menu_conns.clone();
                            menu.item(
                                PopupMenuItem::new("Reconnect")
                                    .on_click(move |_, _, cx| conns.update(cx, |c, cx| c.reconnect(id, cx))),
                            )
                        } else {
                            menu
                        };
                        menu.item(session)
                    })
                    .into_any_element()
            })
            .collect();

        v_flex().gap_px().px(rems(0.375)).when(rows.is_empty(), |this| {
            this.child(
                v_flex()
                    .px_2()
                    .py_2()
                    .gap_2()
                    .items_start()
                    .child(div().text_sm().text_color(muted).child("No connections yet"))
                    .child(
                        Button::new("explorer-new-connection")
                            .outline()
                            .small()
                            .label("New connection…")
                            .on_click(|_, window, cx| jnana_connections::open_connection_dialog(None, window, cx)),
                    ),
            )
        })
        .children(rows)
        .into_any_element()
    }

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let message = |text: SharedString| div().px_2().py_2().text_sm().text_color(muted).child(text);
        let connections = self.connections.read(cx);
        let Some(id) = connections.active() else {
            return message("Choose a connection to see its tables".into()).into_any_element();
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
            ConnStatus::Failed(_) => {
                return message("Couldn’t connect. See the error above.".into()).into_any_element();
            }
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
            .child(
                Tree::new(&self.tree, move |ix, entry, selected, _, cx| render_row(&weak, &tree, ix, entry, selected, cx))
                    .context_menu(move |_, entry, menu, _, cx| tree_menu(&menu_weak, entry, menu, cx))
                    .size_full(),
            )
    }
}

impl Render for Explorer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connections = self.render_connections(cx);
        let body = self.render_body(cx);
        let theme = cx.theme();
        v_flex()
            .size_full()
            .min_h_0()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(
                h_flex()
                    .flex_none()
                    .h(rems(2.125))
                    .pl(rems(0.875))
                    .pr_2()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("Connections"),
                    )
                    .child(
                        Button::new("explorer-add-connection")
                            .ghost()
                            .xsmall()
                            .icon(AppIcon::Add)
                            .accessibility_label("Add connection")
                            .tooltip("Add connection")
                            .on_click(|_, window, cx| jnana_connections::open_connection_dialog(None, window, cx)),
                    ),
            )
            .child(connections)
            .child(div().flex_none().h_px().mt(rems(0.625)).mb_2().bg(theme.border))
            .child(
                div().flex_none().px(rems(0.625)).pb(rems(0.375)).child(
                    Input::new(&self.filter)
                        .small()
                        .cleanable(true)
                        .prefix(Icon::new(AppIcon::Filter).small().text_color(theme.muted_foreground)),
                ),
            )
            .child(div().flex_1().min_h_0().px(rems(0.375)).child(body))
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

fn object_item(view: &SchemaView, obj: &DbObject, index: usize, nodes: &mut HashMap<SharedString, Node>) -> TreeItem {
    let oid = model::object_id(&obj.schema, &obj.name);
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
        match view.columns.get(&oid) {
            Some(Columns::Ready(cols)) if cols.is_empty() => note("No columns".into(), false, nodes),
            Some(Columns::Ready(cols)) => cols
                .iter()
                .map(|c| {
                    let id = model::column_id(&obj.schema, &obj.name, &c.name);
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

fn render_row(explorer: &WeakEntity<Explorer>, tree: &Entity<TreeState>, ix: usize, entry: &TreeEntry, selected: bool, cx: &mut App) -> ListItem {
    let item = entry.item();
    let node = explorer.upgrade().and_then(|e| e.read(cx).nodes.get(&item.id).cloned());
    let theme = cx.theme();
    let mono = theme.mono_font_family.clone();
    let muted = theme.muted_foreground;
    let depth = entry.depth() as f32;
    let is_object = matches!(node, Some(Node::Object { .. }));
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
        Some(Node::Schema { meta } | Node::Object { meta, .. }) => (Some(meta.clone()), false, false),
        Some(Node::Column { meta, .. }) => (Some(meta.clone()), true, false),
        Some(Node::Note { error }) => (None, false, *error),
        None => (None, false, false),
    };
    // What the row is, at a glance. Columns carry a type name instead of an
    // icon, so the only mark at that level is the key of a primary key.
    let kind_icon = match &node {
        Some(Node::Schema { .. }) if entry.is_expanded() => Some(AppIcon::SchemaOpen),
        Some(Node::Schema { .. }) => Some(AppIcon::Schema),
        Some(Node::Object { kind, .. }) => Some(AppIcon::for_object(*kind)),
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
        Some(Node::Schema { meta }) => Some(format!("{label} · {meta}").into()),
        Some(Node::Object { kind: ObjectKind::Table, meta, .. }) if !meta.is_empty() => {
            Some(format!("{label} · table · {meta} rows").into())
        }
        Some(Node::Object { kind, .. }) => Some(format!("{label} · {}", kind.label()).into()),
        Some(Node::Column { meta, .. }) => Some(format!("{label} · {meta}").into()),
        _ => None,
    };
    let id = item.id.clone();
    let open = explorer.clone();
    let tree = tree.clone();
    ListItem::new(ElementId::Name(format!("explorer-row-{}", item.id).into()))
        .selected(selected)
        .h(rems(1.5))
        .py_0()
        .pl(rems(0.5 + depth * 0.875))
        .pr_2()
        .rounded(theme.radius)
        .text_sm()
        .child(
            h_flex()
                .gap(rems(0.375))
                .w_full()
                .min_w_0()
                .child(caret)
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
                        .when(is_column, |this| this.font_family(mono.clone()).text_xs().text_color(muted))
                        .when(error, |this| this.text_color(theme.danger))
                        .when(matches!(node, Some(Node::Note { error: false })), |this| this.text_color(muted))
                        .child(item.label.clone()),
                )
                .when_some(meta.filter(|m| !m.is_empty()), |this, meta| {
                    this.child(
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
                            .child(meta),
                    )
                }),
        )
        .when(is_object, |this| {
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
        Some(Node::Object { .. }) => menu
            .item(item("Preview rows", |this, node, cx| this.preview(node, cx)))
            .separator()
            .item(item("Copy name", |this, node, cx| this.copy(node, false, cx)))
            .item(item("Copy qualified name", |this, node, cx| this.copy(node, true, cx)))
            .separator()
            .item(item("Refresh", |this, _, cx| this.refresh(cx))),
        Some(Node::Schema { .. }) => menu
            .item(item("Copy name", |this, node, cx| this.copy(node, false, cx)))
            .separator()
            .item(item("Refresh", |this, _, cx| this.refresh(cx))),
        Some(Node::Column { .. }) => menu.item(item("Copy name", |this, node, cx| this.copy(node, false, cx))),
        _ => menu,
    }
}
