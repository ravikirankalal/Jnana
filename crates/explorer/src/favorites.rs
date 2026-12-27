//! Favorite tables: tables and views the user added (row menu or ⌘D), listed per connection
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
//! own; actions and the columns cache resolve both to one object.
//! One whose object the loaded schema lacks (dropped, renamed) stays listed,
//! muted, so it can be removed; nothing is flagged while the schema is loading.

use std::collections::HashMap;

use gpui_kit::component::{menu::PopupMenuItem, tree::TreeItem};
use gpui_kit::{App, Context, Entity, Global, SharedString, Subscription, Window, actions};
use jnana_connections::{ProfileEvent, ProfileStore};
use jnana_db::{DbObject, FavoriteTable, FavoriteTables, MovedFavorites, Store};
use jnana_ui::AppPrefs;
use uuid::Uuid;

use crate::model::{self, Query};
use crate::{Explorer, Node, Place, SchemaView, collapsed_child, object_item};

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
    /// Merges this run (phase 15): what each moved, by (kept, dropped), so
    /// Undo splits the favorites back. Gone at quit, like the merge's Undo.
    moves: HashMap<(Uuid, Uuid), MovedFavorites>,
    _merges: Option<Subscription>,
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
        cx.set_global(Favorites { list, store, moves: HashMap::new(), _merges: None });
        // One subscription for the app, not one per window: each merge
        // moves the favorites once.
        let merges = cx.subscribe(&ProfileStore::global(cx), |_, event: &ProfileEvent, cx| follow_merge(*event, cx));
        cx.global_mut::<Favorites>()._merges = Some(merges);
    }
}

/// A merge moves the dropped copy's favorites to the kept one (a table
/// favourited on both stays once); its Undo splits them back.
fn follow_merge(event: ProfileEvent, cx: &mut App) {
    match event {
        ProfileEvent::Merged { kept, dropped } => {
            let moved = edit(cx, |list| list.move_connection(dropped, kept));
            cx.global_mut::<Favorites>().moves.insert((kept, dropped), moved);
        }
        ProfileEvent::MergeUndone { kept, dropped } => {
            let moved = cx.global_mut::<Favorites>().moves.remove(&(kept, dropped));
            if let Some(moved) = moved {
                edit(cx, |list| list.undo_move(&moved));
            }
        }
        _ => {}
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

/// The pinned columns of a table, in the order they were pinned (Table
/// details; kept in the same file as the favorite tables).
pub(crate) fn pinned_columns(connection: Uuid, schema: &str, table: &str, cx: &mut App) -> Vec<String> {
    ensure_loaded(cx);
    list(cx).map(|l| l.pinned_columns(connection, schema, table).map(str::to_string).collect()).unwrap_or_default()
}

/// Pins the column, or unpins it; every window follows.
pub(crate) fn toggle_column_pin(connection: Uuid, schema: &str, table: &str, column: &str, cx: &mut App) {
    edit(cx, |list| list.toggle_column(connection, schema, table, column));
}

/// Calls `then` whenever the favorites or the pinned columns change.
pub(crate) fn on_change<T: 'static>(cx: &mut Context<T>, then: impl FnMut(&mut T, &mut Context<T>) + 'static) -> Subscription {
    ensure_loaded(cx);
    cx.observe_global::<Favorites>(then)
}

/// Loads the favorites and rebuilds the explorer's tree whenever they change.
/// When the front table tab's table is the selection, it is bound again, so
/// unstarring it moves the selection from its Favorites row to its schema row.
pub(crate) fn observe(cx: &mut Context<Explorer>) -> Subscription {
    ensure_loaded(cx);
    cx.observe_global::<Favorites>(|this, cx| {
        this.rebind_revealed(cx);
        this.rebuild(cx)
    })
}

/// The rows a table tab's table binds to in the tree, best first, each with
/// the folder that must be open to show it: its row under Favorites while it
/// is a favorite of the connection, then its row under its section
/// (`section`, when it has one). The one place that decides which row of a
/// favorite the tree selects for its tab.
pub(crate) fn binding_rows(
    favorite: bool,
    table: &SharedString,
    section: Option<SharedString>,
) -> Vec<(SharedString, Option<SharedString>)> {
    let mut rows = Vec::with_capacity(2);
    if favorite {
        rows.push((model::favorite_id(table), Some(model::favorites_id())));
    }
    rows.push((table.clone(), section));
    rows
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
        let settled = !view.loading;
        hits.iter()
            .map(|&i| match presence(found[i], settled) {
                Presence::Found(ix) => object_item(&objects[ix], ix, Place::Favorites, nodes),
                state => {
                    let f = favorites[i];
                    let oid = model::favorite_id(&model::object_id(&[f.schema()], f.name()));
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
    /// Whether `schema.name` is a favorite of `connection`.
    pub(crate) fn is_favorite(&self, connection: Uuid, schema: &str, name: &str, cx: &App) -> bool {
        is_favorite(connection, schema, name, cx)
    }

    /// Asks for the front table tab's table to be bound again after the
    /// next rebuild, if it is what the tree has selected.
    fn rebind_revealed(&mut self, cx: &App) {
        let Some((connection, schema, name)) = self.revealed.as_ref() else { return };
        let table = model::object_id(&[schema], name);
        let selected = self.selected_node(cx).is_some_and(|node| model::canonical_id(&node) == table);
        if selected && self.active(cx) == Some(*connection) {
            self.reveal_pending = true;
        }
    }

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
        self.active(cx)
            .and_then(|id| self.views.get(&id))
            .and_then(|v| v.snapshot.as_ref())
            .is_some_and(|s| s.schemas().len() > 1)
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

/// "Add to Favorites" / "Remove from Favorites" (⌘D) for a row's menu; the
/// section is named, so it is capitalised like a name.
pub(crate) fn menu_item(explorer: &Entity<Explorer>, node: &SharedString, cx: &App) -> Option<PopupMenuItem> {
    let (id, obj) = explorer.read(cx).any_object(node, cx)?;
    let label = if is_favorite(id, &obj.schema, &obj.name, cx) { "Remove from Favorites" } else { "Add to Favorites" };
    let weak = explorer.downgrade();
    let node = node.clone();
    Some(PopupMenuItem::new(label).action(Box::new(ToggleFavorite)).on_click(move |_, _, cx| {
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

    /// Phase 15: a merge moves the dropped copy's favorites to the kept one
    /// (one favourited on both stays once) and its Undo splits them back.
    #[gpui_kit::test]
    fn a_merge_moves_favorites_and_its_undo_splits_them_back(cx: &mut gpui_kit::TestAppContext) {
        let (kept, dropped) = (Uuid::new_v4(), Uuid::new_v4());
        let mut list = FavoriteTables::default();
        list.add(fav(kept, "shop", "orders"));
        list.add(fav(dropped, "shop", "orders"));
        list.add(fav(dropped, "shop", "refunds"));
        // No file and no store subscription: the global as a window has it.
        cx.update(|cx| cx.set_global(Favorites { list, store: None, moves: HashMap::new(), _merges: None }));
        let names = |id: Uuid, cx: &App| -> Vec<String> { of(id, cx).iter().map(|f| f.name().to_string()).collect() };

        cx.update(|cx| follow_merge(ProfileEvent::Merged { kept, dropped }, cx));
        cx.read(|cx| {
            assert_eq!(names(kept, cx), vec!["orders", "refunds"], "orders once, refunds moved");
            assert!(names(dropped, cx).is_empty());
        });

        cx.update(|cx| follow_merge(ProfileEvent::MergeUndone { kept, dropped }, cx));
        cx.read(|cx| {
            assert_eq!(names(kept, cx), vec!["orders"]);
            assert_eq!(names(dropped, cx), vec!["orders", "refunds"], "both copies as before");
        });

        // An Undo with no merge recorded this run changes nothing.
        cx.update(|cx| follow_merge(ProfileEvent::MergeUndone { kept, dropped }, cx));
        cx.read(|cx| assert_eq!(names(dropped, cx), vec!["orders", "refunds"]));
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
            [("shop", "orders"), ("shop", "gone"), ("audit", "log")].iter().map(|(s, n)| model::favorite_id(&model::object_id(&[s], n))).collect();
        assert_eq!(ids, fav_ids);
        // A found favorite is the object (index into the snapshot), not the
        // schema's node: that one is neither built nor expanded here.
        assert!(matches!(nodes.get(&ids[0]), Some(Node::Object { index: 1, .. })));
        assert!(matches!(nodes.get(&ids[1]), Some(Node::Absent { missing: true, .. })));
        assert!(!nodes.contains_key(&model::object_id(&["shop"], "orders")));
        // Tables are leaves (phase 21b): nothing under a found favorite either.
        assert!(folder.children[0].children.is_empty(), "a table has no columns in the tree");
        assert!(folder.children[1].children.is_empty(), "a missing favorite has nothing to open");

        // While loading nothing is flagged.
        view.loading = true;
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
    fn a_favorite_binds_to_its_favorites_row_first() {
        let table = model::object_id(&["shop"], "orders");
        let section = Some(model::container_id(&["shop"]));
        assert_eq!(
            binding_rows(true, &table, section.clone()),
            [(model::favorite_id(&table), Some(model::favorites_id())), (table.clone(), section.clone())]
        );
        // Not (or no longer) a favorite: its section's row only.
        assert_eq!(binding_rows(false, &table, section.clone()), [(table.clone(), section)]);
        assert_eq!(binding_rows(false, &table, None), [(table, None)]);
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
