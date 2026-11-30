//! Favorite tables: tables and views the user starred, listed per connection
//! in a "Favorites" section above the schema tree.
//!
//! A favorite is kept by connection profile id, schema and name (and the kind
//! it had) in `favorites.json` in the settings directory ([`jnana_db::Store`]),
//! shared by every window through a global. Saving is best effort: a file that
//! cannot be written only means the favorites are not there after a restart,
//! and one that cannot be read counts as no favorites. Favorites of a removed
//! connection profile stay in the file, unused.
//!
//! An entry is drawn and opened like its tree row. One whose object the loaded
//! schema lacks (dropped, renamed) stays listed, muted, so it can be removed;
//! nothing is flagged while the schema is loading.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex,
    list::ListItem,
    menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
    tooltip::Tooltip,
    tree::TreeEntry,
};
use gpui_kit::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, ElementId, FocusHandle, Global,
    HighlightStyle, InteractiveElement as _, StyledText, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, actions, div,
    prelude::FluentBuilder as _, relative, rems,
};
use jnana_connections::ConnStatus;
use jnana_db::{DbObject, FavoriteTable, FavoriteTables, ObjectKind, Store, fmt, sql::quote_ident};
use jnana_ui::{AppIcon, AppPrefs, on_tokio};
use uuid::Uuid;

use crate::model::{self, Query};
use crate::schema::{self, Snapshot};
use crate::{
    Columns, CopyName, CopyQualifiedName, Explorer, ExplorerEvent, Node, PREVIEW_LIMIT,
    PreviewRows, TREE_CONTEXT,
};

actions!(
    explorer,
    [
        /// Add the selected table or view to Favorites, or remove it.
        ToggleFavorite,
    ]
);

// -------------------------------------------------------------------------
// The favorites of every connection, loaded once and saved on each change
// -------------------------------------------------------------------------

struct Favorites {
    list: FavoriteTables,
    store: Option<Store>,
}

impl Global for Favorites {}

/// The saved favorites; a missing or unreadable file means none.
fn load(store: &Store) -> FavoriteTables {
    store.load_favorites().unwrap_or_default()
}

fn ensure_loaded(cx: &mut App) {
    if !cx.has_global::<Favorites>() {
        let store = cx.try_global::<AppPrefs>().and_then(|p| p.store().cloned());
        let list = store.as_ref().map(load).unwrap_or_default();
        cx.set_global(Favorites { list, store });
    }
}

fn list(cx: &App) -> Option<&FavoriteTables> {
    cx.try_global::<Favorites>().map(|f| &f.list)
}

fn is_favorite(connection: Uuid, schema: &str, name: &str, cx: &App) -> bool {
    list(cx).is_some_and(|l| l.contains(connection, schema, name))
}

/// Changes the favorites and saves them. Every explorer re-renders.
fn edit<R>(cx: &mut App, change: impl FnOnce(&mut FavoriteTables) -> R) -> R {
    ensure_loaded(cx);
    let this = cx.global_mut::<Favorites>();
    let result = change(&mut this.list);
    if let Some(store) = &this.store {
        // Best effort, like the other settings files.
        let _ = store.save_favorites(&this.list);
    }
    result
}

/// Loads the favorites and re-renders the explorer whenever they change.
pub(crate) fn observe(cx: &mut Context<Explorer>) -> Subscription {
    ensure_loaded(cx);
    cx.observe_global::<Favorites>(|_, cx| cx.notify())
}

/// `objects` with the favorites of `connection` first, in the order they were
/// added, then the rest in their order; and how many favorites lead. For the
/// command palette.
pub fn favorites_first(connection: Uuid, objects: Vec<DbObject>, cx: &mut App) -> (Vec<DbObject>, usize) {
    ensure_loaded(cx);
    let favorites: Vec<&FavoriteTable> = list(cx).map(|l| l.of(connection).collect()).unwrap_or_default();
    order_first(&favorites, objects)
}

fn order_first(favorites: &[&FavoriteTable], objects: Vec<DbObject>) -> (Vec<DbObject>, usize) {
    if favorites.is_empty() {
        return (objects, 0);
    }
    let found = resolve(favorites, &objects);
    let lead: HashSet<usize> = found.iter().flatten().copied().collect();
    let mut first: Vec<DbObject> = Vec::with_capacity(lead.len());
    let mut rest = Vec::with_capacity(objects.len() - lead.len());
    let mut slots: Vec<Option<DbObject>> = objects.into_iter().map(Some).collect();
    for ix in found.into_iter().flatten() {
        first.extend(slots[ix].take());
    }
    rest.extend(slots.into_iter().flatten());
    let count = first.len();
    first.extend(rest);
    (first, count)
}

// -------------------------------------------------------------------------
// Pure logic: matching favorites to the loaded schema, filtering
// -------------------------------------------------------------------------

/// For each favorite, the index of its object in `objects`, if loaded.
pub(crate) fn resolve(favorites: &[&FavoriteTable], objects: &[DbObject]) -> Vec<Option<usize>> {
    let wanted: HashMap<(&str, &str), usize> =
        favorites.iter().enumerate().map(|(i, f)| ((f.schema(), f.name()), i)).collect();
    let mut found = vec![None; favorites.len()];
    for (ix, obj) in objects.iter().enumerate() {
        if let Some(&i) = wanted.get(&(obj.schema.as_str(), obj.name.as_str())) {
            found[i].get_or_insert(ix);
        }
    }
    found
}

/// What the explorer knows about a favorite's object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Presence {
    /// In the loaded schema, at this index.
    Found(usize),
    /// The loaded schema lacks it.
    Missing,
    /// No schema loaded yet (or it is loading): not judged.
    Unknown,
}

pub(crate) fn presence(found: Option<usize>, settled: bool) -> Presence {
    match found {
        Some(ix) => Presence::Found(ix),
        None if settled => Presence::Missing,
        None => Presence::Unknown,
    }
}

/// The favorites (indexes) whose name matches the sidebar filter, as the
/// tree's rows match it.
pub(crate) fn matching<'a>(names: impl IntoIterator<Item = &'a str>, query: &Query) -> Vec<usize> {
    names.into_iter().enumerate().filter(|(_, name)| query.matches(name)).map(|(i, _)| i).collect()
}

// -------------------------------------------------------------------------
// The explorer's view of the favorites
// -------------------------------------------------------------------------

/// Favorites state of one explorer: what is collapsed, open and selected.
#[derive(Default)]
pub(crate) struct FavoritesView {
    /// Connections whose Favorites section is collapsed.
    collapsed: HashSet<Uuid>,
    /// Favorites opened to their columns, by connection and object node id.
    expanded: HashSet<(Uuid, SharedString)>,
    /// The selected favorite; shown while the tree has no selection.
    selected: Option<(Uuid, SharedString)>,
    focus: Option<FocusHandle>,
    resolved: Option<Resolved>,
}

/// `resolve` for one connection, kept until its snapshot or favorites change.
struct Resolved {
    connection: Uuid,
    snapshot: Arc<Snapshot>,
    keys: Vec<(String, String)>,
    found: Vec<Option<usize>>,
}

/// One favorite as the section draws it.
#[derive(Clone)]
struct Entry {
    connection: Uuid,
    /// The object's tree node id, which also keys its columns.
    node: SharedString,
    object: DbObject,
    presence: Presence,
}

impl Entry {
    fn missing(&self) -> bool {
        self.presence == Presence::Missing
    }
}

impl Explorer {
    /// Whether the active connection's tree (and so its favorites) is shown.
    fn favorites_connection(&self, cx: &App) -> Option<Uuid> {
        let connections = self.connections.read(cx);
        let id = connections.active()?;
        match connections.status(id) {
            ConnStatus::Connected => Some(id),
            ConnStatus::Connecting if self.lost.contains(&id) => Some(id),
            _ => None,
        }
    }

    /// The favorites of the active connection, matched to its loaded schema.
    fn favorite_entries(&mut self, cx: &App) -> Vec<Entry> {
        let Some(id) = self.favorites_connection(cx) else { return Vec::new() };
        let Some(favorites) = list(cx).map(|l| l.of(id).collect::<Vec<_>>()) else { return Vec::new() };
        if favorites.is_empty() {
            return Vec::new();
        }
        let view = self.views.get(&id);
        let snapshot = view.and_then(|v| v.snapshot.clone());
        let settled = snapshot.is_some() && view.is_some_and(|v| v.loading.is_none());
        let found: Vec<Option<usize>> = match &snapshot {
            Some(snapshot) => {
                let keys: Vec<(String, String)> =
                    favorites.iter().map(|f| (f.schema().to_string(), f.name().to_string())).collect();
                let cached = self.favorites.resolved.as_ref().filter(|r| {
                    r.connection == id && Arc::ptr_eq(&r.snapshot, snapshot) && r.keys == keys
                });
                match cached {
                    Some(r) => r.found.clone(),
                    None => {
                        let found = resolve(&favorites, schema::objects(snapshot));
                        self.favorites.resolved =
                            Some(Resolved { connection: id, snapshot: snapshot.clone(), keys, found: found.clone() });
                        found
                    }
                }
            }
            None => vec![None; favorites.len()],
        };
        let objects = snapshot.as_deref().map(schema::objects).unwrap_or_default();
        favorites
            .iter()
            .zip(found)
            .map(|(f, found)| {
                let state = presence(found, settled);
                let object = match state {
                    Presence::Found(ix) => objects[ix].clone(),
                    _ => DbObject {
                        schema: f.schema().to_string(),
                        name: f.name().to_string(),
                        kind: f.kind(),
                        row_estimate: None,
                        size_bytes: None,
                    },
                };
                Entry { connection: id, node: model::object_id(f.schema(), f.name()), object, presence: state }
            })
            .collect()
    }

    fn favorite_entry(&mut self, node: &SharedString, cx: &App) -> Option<Entry> {
        self.favorite_entries(cx).into_iter().find(|e| &e.node == node)
    }

    /// Stars or unstars the tree's object `node`.
    pub(crate) fn toggle_tree_favorite(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let Some((id, obj)) = self.object(node, cx) else { return };
        edit(cx, |l| l.toggle(FavoriteTable::new(id, &obj.schema, &obj.name, obj.kind)));
    }

    fn remove_favorite(&mut self, connection: Uuid, node: &SharedString, cx: &mut Context<Self>) {
        let Some(entry) = self.favorite_entry(node, cx) else { return };
        edit(cx, |l| l.remove(connection, &entry.object.schema, &entry.object.name));
        let key = (connection, node.clone());
        self.favorites.expanded.remove(&key);
        if self.favorites.selected.as_ref() == Some(&key) {
            self.favorites.selected = None;
        }
    }

    fn preview_favorite(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let Some(entry) = self.favorite_entry(node, cx).filter(|e| !e.missing()) else { return };
        let Some(engine) = self.connections.read(cx).profile(entry.connection).map(|p| p.engine) else { return };
        let sql = jnana_db::preview_sql(engine, &entry.object, PREVIEW_LIMIT);
        cx.emit(ExplorerEvent::OpenQuery { connection: entry.connection, sql, run: true });
    }

    fn copy_favorite(&mut self, node: &SharedString, qualified: bool, cx: &mut Context<Self>) {
        let Some(entry) = self.favorite_entry(node, cx) else { return };
        let obj = &entry.object;
        let text = if qualified {
            let Some(engine) = self.connections.read(cx).profile(entry.connection).map(|p| p.engine) else { return };
            format!("{}.{}", quote_ident(&obj.schema, engine), quote_ident(&obj.name, engine))
        } else {
            obj.name.clone()
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn select_favorite(&mut self, connection: Uuid, node: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        self.favorites.selected = Some((connection, node.clone()));
        // One selection in the sidebar: the tree's gives way.
        self.tree.update(cx, |tree, cx| tree.set_selected_index(None, cx));
        if let Some(focus) = &self.favorites.focus {
            window.focus(focus, cx);
        }
        cx.notify();
    }

    /// The selected favorite, while the tree has no selection of its own.
    fn selected_favorite(&self, cx: &App) -> Option<(Uuid, SharedString)> {
        if self.tree.read(cx).selected_item().is_some() {
            return None;
        }
        self.favorites.selected.clone().filter(|(id, _)| self.active(cx) == Some(*id))
    }

    fn toggle_favorite_columns(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        let key = (entry.connection, entry.node.clone());
        if self.favorite_open(entry) {
            self.favorites.expanded.remove(&key);
        } else {
            self.favorites.expanded.insert(key);
            self.load_favorite_columns(entry, cx);
        }
        cx.notify();
    }

    /// Open to its columns; columns dropped by a reload close it again.
    fn favorite_open(&self, entry: &Entry) -> bool {
        self.favorites.expanded.contains(&(entry.connection, entry.node.clone()))
            && self.views.get(&entry.connection).is_some_and(|v| v.columns.contains_key(&entry.node))
    }

    /// Loads an object's columns into the cache its tree row shares.
    fn load_favorite_columns(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        let id = entry.connection;
        let Some(conn) = self.connections.read(cx).connection(id) else { return };
        let Some(view) = self.views.get_mut(&id) else { return };
        if matches!(view.columns.get(&entry.node), Some(Columns::Ready(_) | Columns::Loading(_))) {
            return;
        }
        let key = entry.node.clone();
        let (schema, name) = (entry.object.schema.clone(), entry.object.name.clone());
        let task = cx.spawn(async move |this, cx| {
            let result = on_tokio(&*cx, async move { conn.list_columns(&schema, &name).await }).await;
            _ = this.update(cx, |this, cx| {
                this.connections.update(cx, |c, cx| c.notify_activity(cx));
                let Some(view) = this.views.get_mut(&id) else { return };
                let state = match result {
                    Ok(cols) => Columns::Ready(Arc::new(cols)),
                    Err(e) => Columns::Failed(format!("Couldn’t load columns: {e:#}").into()),
                };
                view.columns.insert(key, state);
                // The tree row may be open on the same columns.
                this.rebuild(cx);
            });
        });
        view.columns.insert(entry.node.clone(), Columns::Loading(task));
    }

    // Keyboard: the tree's actions, on the selected favorite.

    fn on_favorite_preview(&mut self, _: &PreviewRows, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, node)) = self.selected_favorite(cx) {
            self.preview_favorite(&node, cx);
        }
    }

    fn on_favorite_copy(&mut self, _: &CopyName, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, node)) = self.selected_favorite(cx) {
            self.copy_favorite(&node, false, cx);
        }
    }

    fn on_favorite_copy_qualified(&mut self, _: &CopyQualifiedName, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, node)) = self.selected_favorite(cx) {
            self.copy_favorite(&node, true, cx);
        }
    }

    fn on_favorite_remove(&mut self, _: &ToggleFavorite, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, node)) = self.selected_favorite(cx) {
            self.remove_favorite(id, &node, cx);
        }
    }

    /// ⌘D in the tree: stars or unstars the selected table or view.
    pub(crate) fn on_toggle_favorite(&mut self, _: &ToggleFavorite, _: &mut Window, cx: &mut Context<Self>) {
        match self.selected_node(cx) {
            Some(node) if matches!(self.nodes.get(&node), Some(Node::Object { .. })) => self.toggle_tree_favorite(&node, cx),
            _ => cx.propagate(),
        }
    }

    // ---------------------------------------------------------------------
    // Rendering
    // ---------------------------------------------------------------------

    /// The Favorites section of the active connection: nothing when it has
    /// no favorites, or none matches the filter.
    pub(crate) fn render_favorites(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entries = self.favorite_entries(cx);
        let shown = matching(entries.iter().map(|e| e.object.name.as_str()), &self.query);
        if shown.is_empty() {
            return None;
        }
        let id = entries[0].connection;
        let focus = self.favorites.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        let collapsed = self.favorites.collapsed.contains(&id);
        let filtering = !self.query.is_empty();
        let view = self.views.get(&id);
        // The schema is worth showing when the tree has several.
        let several_schemas = match view.filter(|v| !v.groups.is_empty()) {
            Some(v) => v.groups.len() > 1,
            None => entries.iter().map(|e| &e.object.schema).collect::<HashSet<_>>().len() > 1,
        };
        let selected = self.selected_favorite(cx);
        let weak = cx.weak_entity();

        let mut rows: Vec<AnyElement> = Vec::new();
        if !collapsed {
            for &i in &shown {
                let entry = &entries[i];
                let is_selected = selected.as_ref().is_some_and(|(c, n)| *c == entry.connection && n == &entry.node);
                let open = self.favorite_open(entry);
                rows.push(favorite_row(&weak, entry, is_selected, open, several_schemas, cx));
                if open && let Some(view) = self.views.get(&id) {
                    rows.extend(column_rows(entry, view.columns.get(&entry.node), cx));
                }
            }
        }

        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let header = h_flex()
            .id("explorer-favorites-header")
            .flex_none()
            .h(rems(1.5))
            .pl(rems(0.5))
            .pr_2()
            .gap(rems(0.375))
            .rounded(theme.radius)
            .text_sm()
            .role(gpui_kit::Role::Button)
            .aria_label(if collapsed { "Show favorites" } else { "Hide favorites" })
            .hover(|s| s.bg(theme.list_hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.favorites.collapsed.remove(&id) {
                    this.favorites.collapsed.insert(id);
                }
                cx.notify();
            }))
            .child(
                div().flex_none().w(rems(0.75)).flex().items_center().justify_center().child(
                    Icon::new(if collapsed { IconName::ChevronRight } else { IconName::ChevronDown })
                        .xsmall()
                        .text_color(muted),
                ),
            )
            .child(
                div()
                    .flex_none()
                    .w(rems(0.875))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new(AppIcon::Favorited).small().text_color(muted)),
            )
            .child(div().flex_1().min_w_0().truncate().child("Favorites"))
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(muted)
                    .child(model::object_count(shown.len(), entries.len(), filtering)),
            );

        Some(
            v_flex()
                .flex_none()
                // A long list scrolls on its own; the tree keeps most of the sidebar.
                .max_h(relative(0.33))
                .min_h_0()
                .px(rems(0.375))
                .pb_1()
                .child(header)
                .child(
                    v_flex()
                        .id("explorer-favorites")
                        .key_context(TREE_CONTEXT)
                        .track_focus(&focus)
                        .w_full()
                        .min_h_0()
                        .overflow_y_scroll()
                        .on_action(cx.listener(Self::on_favorite_preview))
                        .on_action(cx.listener(Self::on_favorite_copy))
                        .on_action(cx.listener(Self::on_favorite_copy_qualified))
                        .on_action(cx.listener(Self::on_favorite_remove))
                        .children(rows),
                )
                .child(div().flex_none().h_px().mx_2().mt_1().bg(theme.border))
                .into_any_element(),
        )
    }
}

/// The trailing star of a table row: always shown on a favorite, on the
/// others while the row is hovered. A click toggles it and nothing else.
fn star(
    id: ElementId,
    group: SharedString,
    favorite: bool,
    name: &str,
    toggle: impl Fn(&mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let tip: &'static str = if favorite { "Remove from favorites" } else { "Add to favorites" };
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .role(gpui_kit::Role::Button)
        .aria_label(SharedString::from(format!("{tip}: {name}")))
        .text_color(theme.muted_foreground)
        .hover(|s| s.text_color(theme.foreground))
        .when(!favorite, |this| this.opacity(0.).group_hover(group, |s| s.opacity(0.6)))
        .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        .on_click(move |event: &ClickEvent, _, cx| {
            // Neither select nor open the row; a double-click toggles once.
            cx.stop_propagation();
            if event.click_count() == 1 {
                toggle(cx);
            }
        })
        .child(Icon::new(if favorite { AppIcon::Favorited } else { AppIcon::Favorite }).xsmall())
}

/// Adds the star to a tree row of a table or view.
pub(crate) fn with_star(explorer: &WeakEntity<Explorer>, entry: &TreeEntry, row: ListItem, cx: &mut App) -> ListItem {
    let node = entry.item().id.clone();
    let Some(this) = explorer.upgrade() else { return row };
    let explorer_ref = this.read(cx);
    if !matches!(explorer_ref.nodes.get(&node), Some(Node::Object { .. })) {
        return row;
    }
    let Some((id, obj)) = explorer_ref.object(&node, cx) else { return row };
    let favorite = is_favorite(id, &obj.schema, &obj.name, cx);
    let group = SharedString::from(format!("explorer-row-{node}"));
    let weak = explorer.clone();
    let star_id = ElementId::Name(format!("explorer-star-{node}").into());
    let toggle_node = node.clone();
    let star = star(
        star_id,
        group.clone(),
        favorite,
        &obj.name,
        move |cx| _ = weak.update(cx, |this, cx| this.toggle_tree_favorite(&toggle_node, cx)),
        cx,
    );
    row.group(group).suffix(suffix(star))
}

/// "Add to favorites" / "Remove from favorites" for a tree row's menu.
pub(crate) fn menu_item(explorer: &gpui_kit::Entity<Explorer>, node: &SharedString, cx: &App) -> Option<PopupMenuItem> {
    let (id, obj) = explorer.read(cx).object(node, cx)?;
    let label = if is_favorite(id, &obj.schema, &obj.name, cx) { "Remove from favorites" } else { "Add to favorites" };
    let weak = explorer.downgrade();
    let node = node.clone();
    Some(PopupMenuItem::new(label).on_click(move |_, _, cx| {
        _ = weak.update(cx, |this, cx| this.toggle_tree_favorite(&node, cx));
    }))
}

fn favorite_row(
    explorer: &WeakEntity<Explorer>,
    entry: &Entry,
    selected: bool,
    open: bool,
    show_schema: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let obj = &entry.object;
    let missing = entry.missing();
    let key = format!("{}-{}", entry.connection, entry.node);
    let group = SharedString::from(format!("explorer-fav-{key}"));
    let meta: SharedString = match (obj.kind, missing) {
        (_, true) => SharedString::default(),
        (ObjectKind::Table, _) => obj.row_estimate.map(fmt::estimate).unwrap_or_default().into(),
        (kind, _) => kind.label().into(),
    };
    let tip: SharedString = if missing {
        format!("{} · Not found in this connection", obj.name).into()
    } else if obj.kind == ObjectKind::Table && !meta.is_empty() {
        format!("{}.{} · table · {meta} rows", obj.schema, obj.name).into()
    } else {
        format!("{}.{} · {}", obj.schema, obj.name, obj.kind.label()).into()
    };
    // One run of text, so a narrow sidebar cuts the schema before the name.
    let label = if show_schema {
        let text = format!("{}  {}", obj.name, obj.schema);
        let schema_at = obj.name.len();
        StyledText::new(text.clone())
            .with_highlights([(schema_at..text.len(), HighlightStyle { color: Some(muted), ..Default::default() })])
    } else {
        StyledText::new(obj.name.clone())
    };
    let caret = {
        let this = explorer.clone();
        let entry = entry.clone();
        div()
            .id(ElementId::Name(format!("explorer-fav-caret-{key}").into()))
            .flex_none()
            .w(rems(0.75))
            .flex()
            .items_center()
            .justify_center()
            .when(!missing, |this_el| {
                this_el
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        _ = this.update(cx, |this, cx| this.toggle_favorite_columns(&entry, cx));
                    })
                    .child(
                        Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight })
                            .xsmall()
                            .text_color(muted),
                    )
            })
    };
    let kind_slot = div()
        .flex_none()
        .w(rems(0.875))
        .flex()
        .items_center()
        .justify_center()
        .child(Icon::new(AppIcon::for_object(obj.kind)).small().text_color(muted));
    let remove = {
        let this = explorer.clone();
        let (connection, node) = (entry.connection, entry.node.clone());
        move |cx: &mut App| _ = this.update(cx, |this, cx| this.remove_favorite(connection, &node, cx))
    };
    let star = star(
        ElementId::Name(format!("explorer-fav-star-{key}").into()),
        group.clone(),
        true,
        &obj.name,
        remove,
        cx,
    );
    let on_click = {
        let this = explorer.clone();
        let (connection, node) = (entry.connection, entry.node.clone());
        move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            _ = this.update(cx, |this, cx| {
                this.select_favorite(connection, &node, window, cx);
                if event.click_count() == 2 {
                    this.preview_favorite(&node, cx);
                }
            });
        }
    };
    let menu = {
        let this = explorer.clone();
        let (connection, node) = (entry.connection, entry.node.clone());
        move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
            let item = |label: &'static str, f: fn(&mut Explorer, Uuid, &SharedString, &mut Context<Explorer>)| {
                let this = this.clone();
                let node = node.clone();
                PopupMenuItem::new(label).on_click(move |_, _, cx| {
                    _ = this.update(cx, |this, cx| f(this, connection, &node, cx));
                })
            };
            menu.item(item("Preview rows", |this, _, node, cx| this.preview_favorite(node, cx)).disabled(missing))
                .separator()
                .item(item("Copy name", |this, _, node, cx| this.copy_favorite(node, false, cx)))
                .item(item("Copy qualified name", |this, _, node, cx| this.copy_favorite(node, true, cx)))
                .separator()
                .item(item("Remove from favorites", |this, id, node, cx| this.remove_favorite(id, node, cx)))
        }
    };
    ListItem::new(ElementId::Name(format!("explorer-fav-{key}").into()))
        .group(group)
        .selected(selected)
        // Inside a scroll area nothing caps the row: keep it to the sidebar.
        .w_full()
        .min_w_0()
        .h(rems(1.5))
        .py_0()
        .pl(rems(0.5 + 0.875))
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
                        .id(ElementId::Name(format!("explorer-fav-label-{key}").into()))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(missing, |this| this.text_color(muted))
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .child(label),
                )
                .when(!meta.is_empty(), |this| this.child(div().flex_none().text_xs().text_color(muted).child(meta)))
                // Where the tree's rows have their star (`with_star` puts it in
                // the item's suffix, a quarter rem after the content). Here it
                // stays inside the row, which a scroll area does not cap.
                .child(div().flex_none().ml(rems(-0.125)).child(star)),
        )
        .on_click(on_click)
        .context_menu(menu)
        .into_any_element()
}

/// A `ListItem::suffix` builder that hands over an element built beforehand.
/// The builder runs once, when the item renders.
fn suffix(element: impl IntoElement) -> impl Fn(&mut Window, &mut App) -> AnyElement + 'static {
    let element = std::cell::RefCell::new(Some(element.into_any_element()));
    move |_, _| element.borrow_mut().take().unwrap_or_else(|| div().into_any_element())
}

/// The column rows under an open favorite, drawn like the tree's.
fn column_rows(entry: &Entry, columns: Option<&Columns>, cx: &App) -> Vec<AnyElement> {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let mono = theme.mono_font_family.clone();
    let key = format!("{}-{}", entry.connection, entry.node);
    let row = |id: String, icon: Option<AppIcon>, label: SharedString, meta: Option<SharedString>, note: bool, error: bool| {
        h_flex()
            .id(ElementId::Name(format!("explorer-fav-col-{key}-{id}").into()))
            .w_full()
            .min_w_0()
            .h(rems(1.5))
            .pl(rems(0.5 + 2.0 * 0.875))
            .pr_2()
            .gap(rems(0.375))
            .text_sm()
            .child(div().flex_none().w(rems(0.75)))
            .child(div().flex_none().w(rems(0.875)).flex().items_center().justify_center().when_some(icon, |this, icon| {
                this.child(Icon::new(icon).small().text_color(if error { theme.danger } else { muted }))
            }))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .map(|this| if note { this.flex_1() } else { this.flex_none().max_w(relative(0.7)) })
                    .when(!note, |this| this.font_family(mono.clone()).text_xs().text_color(muted))
                    .when(note, |this| this.text_color(if error { theme.danger } else { muted }))
                    .child(label),
            )
            .when_some(meta, |this, meta| {
                this.child(
                    div().flex_1().min_w_0().truncate().text_right().font_family(mono.clone()).text_xs().text_color(muted).child(meta),
                )
            })
            .into_any_element()
    };
    match columns {
        Some(Columns::Ready(cols)) if cols.is_empty() => vec![row("note".into(), None, "No columns".into(), None, true, false)],
        Some(Columns::Ready(cols)) => cols
            .iter()
            .map(|c| {
                let meta = if c.primary_key { format!("{} · PK", c.data_type) } else { c.data_type.clone() };
                row(
                    c.name.clone(),
                    c.primary_key.then_some(AppIcon::PrimaryKey),
                    c.name.clone().into(),
                    Some(meta.into()),
                    false,
                    false,
                )
            })
            .collect(),
        Some(Columns::Failed(e)) => vec![row("note".into(), Some(AppIcon::Error), e.clone(), None, true, true)],
        Some(Columns::Loading(_)) | None => vec![row("note".into(), None, "Loading columns…".into(), None, true, false)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(schema: &str, name: &str) -> DbObject {
        DbObject { schema: schema.into(), name: name.into(), kind: ObjectKind::Table, row_estimate: None, size_bytes: None }
    }

    fn fav(connection: Uuid, schema: &str, name: &str) -> FavoriteTable {
        FavoriteTable::new(connection, schema, name, ObjectKind::Table)
    }

    #[test]
    fn favorites_find_their_objects_and_missing_ones_are_flagged_once_loaded() {
        let id = Uuid::new_v4();
        let favs = [fav(id, "shop", "orders"), fav(id, "shop", "gone"), fav(id, "audit", "log")];
        let refs: Vec<&FavoriteTable> = favs.iter().collect();
        let objects = vec![obj("audit", "log"), obj("shop", "customers"), obj("shop", "orders"), obj("SHOP", "gone")];
        let found = resolve(&refs, &objects);
        assert_eq!(found, [Some(2), None, Some(0)]);
        assert_eq!(presence(found[0], true), Presence::Found(2));
        assert_eq!(presence(found[1], true), Presence::Missing);
        // Loading, or nothing loaded yet: never "missing".
        assert_eq!(presence(found[1], false), Presence::Unknown);
        assert_eq!(presence(None, false), Presence::Unknown);
    }

    #[test]
    fn the_filter_matches_favorite_names() {
        let id = Uuid::new_v4();
        // Names only, like the tree: a schema called "orders_schema" is no hit.
        let favs = [fav(id, "shop", "Orders"), fav(id, "orders_schema", "log"), fav(id, "shop", "order_items")];
        let names = || favs.iter().map(|f| f.name());
        assert_eq!(matching(names(), &Query::new(" ORDER")), [0, 2]);
        assert_eq!(matching(names(), &Query::new("")), [0, 1, 2]);
        assert!(matching(names(), &Query::new("zzz")).is_empty());
    }

    #[test]
    fn the_palette_lists_favorites_first_in_the_order_added() {
        let id = Uuid::new_v4();
        let favs = [fav(id, "shop", "orders"), fav(id, "shop", "nope"), fav(id, "audit", "log")];
        let refs: Vec<&FavoriteTable> = favs.iter().collect();
        let objects = vec![obj("audit", "log"), obj("shop", "customers"), obj("shop", "orders"), obj("shop", "x")];
        let (ordered, lead) = order_first(&refs, objects.clone());
        let names: Vec<_> = ordered.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["orders", "log", "customers", "x"]);
        assert_eq!(lead, 2);
        let (same, lead) = order_first(&[], objects);
        assert_eq!((same.len(), lead), (4, 0));
    }

    #[test]
    fn favorites_are_per_connection_and_an_unreadable_file_is_none() {
        let dir = std::env::temp_dir().join(format!("jnana-fav-test-{}", Uuid::new_v4().simple()));
        let store = Store::at(&dir);
        assert!(load(&store).is_empty());
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let mut favs = FavoriteTables::default();
        favs.add(fav(a, "shop", "orders"));
        favs.add(fav(b, "shop", "orders"));
        store.save_favorites(&favs).unwrap();
        let loaded = load(&store);
        assert_eq!(loaded.of(a).count(), 1);
        assert!(loaded.contains(b, "shop", "orders"));
        std::fs::write(store.favorites_path(), "not json").unwrap();
        assert!(load(&store).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
