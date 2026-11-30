//! Favorite tables: tables and views the user starred, listed per connection
//! as the first folder of the schema tree, "Favorites".
//!
//! A favorite is kept by connection profile id, schema and name (and the kind
//! it had) in `favorites.json` in the settings directory ([`jnana_db::Store`]),
//! shared by every window through a global. Saving is best effort: a file that
//! cannot be written only means the favorites are not there after a restart,
//! and one that cannot be read counts as no favorites. Favorites of a removed
//! connection profile stay in the file, unused.
//!
//! Under the folder a favorite is the same tree node as under its schema, with
//! its own id ([`model::favorite_id`]) so the two expand and select on their
//! own; actions, the columns cache and the star resolve both to one object.
//! One whose object the loaded schema lacks (dropped, renamed) stays listed,
//! muted, so it can be removed; nothing is flagged while the schema is loading.

use std::collections::HashMap;

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, menu::PopupMenuItem, tooltip::Tooltip, tree::{TreeEntry, TreeItem}};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, ElementId, Entity, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity,
    Window, actions, div, prelude::FluentBuilder as _,
};
use jnana_db::{DbObject, FavoriteTable, FavoriteTables, Store};
use jnana_ui::{AppIcon, AppPrefs};
use uuid::Uuid;

use crate::model::{self, Query};
use crate::{Explorer, Node, SchemaView, collapsed_child, object_item};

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

/// The favorites of `connection`, in the order they were added.
pub(crate) fn of(connection: Uuid, cx: &App) -> Vec<FavoriteTable> {
    list(cx).map(|l| l.of(connection).cloned().collect()).unwrap_or_default()
}

fn is_favorite(connection: Uuid, schema: &str, name: &str, cx: &App) -> bool {
    list(cx).is_some_and(|l| l.contains(connection, schema, name))
}

/// Changes the favorites and saves them. Every explorer rebuilds its tree.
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

/// Loads the favorites and rebuilds the explorer's tree whenever they change.
pub(crate) fn observe(cx: &mut Context<Explorer>) -> Subscription {
    ensure_loaded(cx);
    cx.observe_global::<Favorites>(|this, cx| this.rebuild(cx))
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
    let mut slots: Vec<Option<DbObject>> = objects.into_iter().map(Some).collect();
    let mut ordered: Vec<DbObject> = found.into_iter().flatten().filter_map(|ix| slots[ix].take()).collect();
    let count = ordered.len();
    ordered.extend(slots.into_iter().flatten());
    (ordered, count)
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
    /// The schema is loading: not judged.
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
// The Favorites folder of the tree
// -------------------------------------------------------------------------

/// The Favorites folder of connection `id`, and how many favorites it shows;
/// `None` when it has none, or none matches the filter. Folder state follows
/// the schema folders: expanded set, or while filtering open unless the user
/// collapsed it.
pub(crate) fn folder_item(
    favorites: &[FavoriteTable],
    view: &SchemaView,
    objects: &[DbObject],
    query: &Query,
    nodes: &mut HashMap<SharedString, Node>,
) -> Option<(TreeItem, usize)> {
    let favorites: Vec<&FavoriteTable> = favorites.iter().collect();
    let hits = matching(favorites.iter().map(|f| f.name()), query);
    if hits.is_empty() {
        return None;
    }
    let filtering = !query.is_empty();
    let fid = model::favorites_id();
    let expanded = if filtering {
        !view.collapsed_while_filtering.contains(&fid)
    } else {
        view.expanded.contains(&fid)
    };
    let meta = model::object_count(hits.len(), favorites.len(), filtering);
    nodes.insert(fid.clone(), Node::Favorites { meta: meta.into() });
    let children: Vec<TreeItem> = if expanded {
        let found = resolve(&favorites, objects);
        let settled = view.loading.is_none();
        hits.iter()
            .map(|&i| match presence(found[i], settled) {
                Presence::Found(ix) => object_item(view, &objects[ix], ix, true, nodes),
                state => {
                    let f = favorites[i];
                    let oid = model::favorite_id(&model::object_id(f.schema(), f.name()));
                    nodes.insert(oid.clone(), Node::Absent { kind: f.kind(), missing: state == Presence::Missing });
                    TreeItem::new(oid, f.name().to_string())
                }
            })
            .collect()
    } else {
        vec![collapsed_child(&fid)]
    };
    Some((TreeItem::new(fid, "Favorites").expanded(expanded).children(children), hits.len()))
}

impl Explorer {
    /// Opens the Favorites folder of the active connection the first time it
    /// has favorites (again after they were all removed). Call before a
    /// rebuild; a snapshot must be there, so the preferred schema still opens
    /// on first load.
    pub(crate) fn open_new_favorites(&mut self, cx: &App) {
        let Some(id) = self.active(cx) else { return };
        let has = list(cx).is_some_and(|l| l.of(id).next().is_some());
        let Some(view) = self.views.get_mut(&id).filter(|v| v.snapshot.is_some()) else { return };
        if has && !view.favorites_shown {
            view.expanded.insert(model::favorites_id());
        }
        view.favorites_shown = has;
    }

    /// Whether the active connection's tree has several schemas, so a
    /// favorite names its schema after its own name.
    pub(crate) fn several_schemas(&self, cx: &App) -> bool {
        self.active(cx).and_then(|id| self.views.get(&id)).is_some_and(|v| v.groups.len() > 1)
    }

    /// The object of a table or view node, under its schema or Favorites,
    /// including a favorite the loaded schema lacks.
    pub(crate) fn any_object(&self, node: &SharedString, cx: &App) -> Option<(Uuid, DbObject)> {
        match self.nodes.get(node)? {
            Node::Object { .. } => self.object(node, cx),
            Node::Absent { kind, .. } => {
                let (schema, name) = model::object_of(node)?;
                Some((self.active(cx)?, DbObject { schema, name, kind: *kind, row_estimate: None, size_bytes: None }))
            }
            _ => None,
        }
    }

    /// Stars or unstars the object of `node`.
    pub(crate) fn toggle_tree_favorite(&mut self, node: &SharedString, cx: &mut Context<Self>) {
        let Some((id, obj)) = self.any_object(node, cx) else { return };
        edit(cx, |l| l.toggle(FavoriteTable::new(id, &obj.schema, &obj.name, obj.kind)));
    }

    /// ⌘D in the tree: stars or unstars the selected table or view.
    pub(crate) fn on_toggle_favorite(&mut self, _: &ToggleFavorite, _: &mut Window, cx: &mut Context<Self>) {
        match self.selected_node(cx) {
            Some(node) if matches!(self.nodes.get(&node), Some(Node::Object { .. } | Node::Absent { .. })) => {
                self.toggle_tree_favorite(&node, cx)
            }
            _ => cx.propagate(),
        }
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

/// The star for a tree row of a table or view (under its schema or
/// Favorites), with the hover group the row must join; `None` for other rows.
/// The row draws it last in its own content: as a `ListItem` suffix it came
/// after the row's full-width content and was pushed outside the sidebar.
pub(crate) fn tree_star(
    explorer: &WeakEntity<Explorer>,
    entry: &TreeEntry,
    cx: &mut App,
) -> Option<(SharedString, AnyElement)> {
    let node = entry.item().id.clone();
    let this = explorer.upgrade()?;
    let (id, obj) = this.read(cx).any_object(&node, cx)?;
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
    Some((group, star.into_any_element()))
}

/// "Add to favorites" / "Remove from favorites" for a tree row's menu.
pub(crate) fn menu_item(explorer: &Entity<Explorer>, node: &SharedString, cx: &App) -> Option<PopupMenuItem> {
    let (id, obj) = explorer.read(cx).any_object(node, cx)?;
    let label = if is_favorite(id, &obj.schema, &obj.name, cx) { "Remove from favorites" } else { "Add to favorites" };
    let weak = explorer.downgrade();
    let node = node.clone();
    Some(PopupMenuItem::new(label).on_click(move |_, _, cx| {
        _ = weak.update(cx, |this, cx| this.toggle_tree_favorite(&node, cx));
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::ObjectKind;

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
        // Loading: never "missing".
        assert_eq!(presence(found[1], false), Presence::Unknown);
        assert_eq!(presence(None, false), Presence::Unknown);
    }

    #[test]
    fn the_folder_lists_favorites_in_order_with_their_own_ids() {
        let id = Uuid::new_v4();
        let favs = [fav(id, "shop", "orders"), fav(id, "shop", "gone"), fav(id, "audit", "log")];
        let objects = vec![obj("audit", "log"), obj("shop", "orders")];
        let mut view = SchemaView::default();
        let mut nodes = HashMap::new();
        // Collapsed: one placeholder child, the count in the meta.
        let (folder, shown) = folder_item(&favs, &view, &objects, &Query::default(), &mut nodes).unwrap();
        assert_eq!((folder.id.clone(), shown, folder.children.len()), (model::favorites_id(), 3, 1));
        assert!(matches!(nodes.get(&model::favorites_id()), Some(Node::Favorites { meta }) if meta == "3 objects"));

        view.expanded.insert(model::favorites_id());
        let mut nodes = HashMap::new();
        let (folder, _) = folder_item(&favs, &view, &objects, &Query::default(), &mut nodes).unwrap();
        let ids: Vec<SharedString> = folder.children.iter().map(|c| c.id.clone()).collect();
        let fav_ids: Vec<SharedString> =
            [("shop", "orders"), ("shop", "gone"), ("audit", "log")].iter().map(|(s, n)| model::favorite_id(&model::object_id(s, n))).collect();
        assert_eq!(ids, fav_ids);
        // A found favorite is the object (index into the snapshot), not the
        // schema's node: that one is neither built nor expanded here.
        assert!(matches!(nodes.get(&ids[0]), Some(Node::Object { index: 1, .. })));
        assert!(matches!(nodes.get(&ids[1]), Some(Node::Absent { missing: true, .. })));
        assert!(!nodes.contains_key(&model::object_id("shop", "orders")));
        assert_eq!(folder.children[0].children[0].id, model::placeholder_id(&ids[0]));
        assert!(folder.children[1].children.is_empty(), "a missing favorite has nothing to open");

        // Opened under Favorites only: its columns come from the cache the
        // schema's row shares, with ids of their own.
        view.expanded.insert(ids[0].clone());
        let column = jnana_db::ColumnInfo {
            name: "ID".into(),
            data_type: "NUMBER".into(),
            nullable: false,
            primary_key: true,
            default: None,
        };
        view.columns.insert(model::object_id("shop", "orders"), crate::Columns::Ready(std::sync::Arc::new(vec![column])));
        let mut nodes = HashMap::new();
        let (folder, _) = folder_item(&favs, &view, &objects, &Query::default(), &mut nodes).unwrap();
        let col = &folder.children[0].children[0];
        assert_eq!(col.id, model::favorite_id(&model::column_id("shop", "orders", "ID")));
        assert!(matches!(nodes.get(&col.id), Some(Node::Column { primary_key: true, .. })));

        // While loading nothing is flagged.
        view.loading = Some(gpui_kit::Task::ready(()));
        let mut nodes = HashMap::new();
        folder_item(&favs, &view, &objects, &Query::default(), &mut nodes).unwrap();
        assert!(matches!(nodes.get(&fav_ids[1]), Some(Node::Absent { missing: false, .. })));

        // The filter narrows it, and hides it when nothing matches.
        let mut nodes = HashMap::new();
        let (folder, shown) = folder_item(&favs, &view, &objects, &Query::new("LOG"), &mut nodes).unwrap();
        assert_eq!((shown, folder.children.len()), (1, 1));
        assert!(matches!(nodes.get(&model::favorites_id()), Some(Node::Favorites { meta }) if meta == "1 of 3"));
        assert!(folder_item(&favs, &view, &objects, &Query::new("zzz"), &mut HashMap::new()).is_none());
        assert!(folder_item(&[], &view, &objects, &Query::default(), &mut HashMap::new()).is_none());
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
