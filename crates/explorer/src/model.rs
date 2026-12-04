//! Pure schema-tree logic: grouping objects by schema, filtering, and the
//! stable ids of tree nodes. No UI types beyond `SharedString`, so it is unit
//! tested directly.

use gpui_kit::SharedString;
use jnana_db::{CatalogShape, DbObject, Engine, ObjectKind, ServerInfo, SidebarGroup, SidebarSort};

/// One section of the tree and its objects, as indices into the snapshot's
/// object list: a schema, or (grouped by object type) the tables, views or
/// materialized views of every schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SchemaGroup {
    pub name: String,
    pub objects: Vec<usize>,
    /// Grouped by object type: the kind every object of the group has.
    pub kind: Option<ObjectKind>,
}

impl SchemaGroup {
    /// The group's tree-node id.
    pub fn id(&self) -> SharedString {
        match self.kind {
            Some(kind) => kind_id(kind),
            None => container_id(&[&self.name]),
        }
    }
}

/// The sections of the tree for the Group and sort menu's choice, by the
/// levels the engine's catalog declares (`shape`). By container (schema),
/// `preferred` (the session's current schema) comes first; by object type
/// the order is the shape's kinds (tables, views, materialized views). Within a group objects are
/// sorted by name, or by size largest first (row estimate where the engine
/// reports no size; unknown last, then by name).
pub(crate) fn build_groups(
    objects: &[DbObject],
    shape: &CatalogShape,
    group: SidebarGroup,
    sort: SidebarSort,
    preferred: Option<&str>,
) -> Vec<SchemaGroup> {
    // One container level (the schema) in this batch.
    debug_assert_eq!(shape.containers.len(), 1);
    let mut groups = match group {
        SidebarGroup::Schema => group_by_schema(objects, preferred),
        SidebarGroup::ObjectType => group_by_kind(objects, shape),
    };
    if sort == SidebarSort::Size {
        for g in &mut groups {
            sort_by_size(&mut g.objects, objects);
        }
    }
    groups
}

fn group_by_kind(objects: &[DbObject], shape: &CatalogShape) -> Vec<SchemaGroup> {
    shape
        .kinds
        .iter()
        .copied()
        .filter_map(|kind| {
            let mut ixs: Vec<usize> = (0..objects.len()).filter(|&i| objects[i].kind == kind).collect();
            ixs.sort_by(|&a, &b| {
                let (a, b) = (&objects[a], &objects[b]);
                cmp_ci(&a.name, &b.name).then_with(|| cmp_ci(&a.schema, &b.schema))
            });
            (!ixs.is_empty()).then(|| SchemaGroup { name: kind_title(kind).into(), objects: ixs, kind: Some(kind) })
        })
        .collect()
}

/// The section title of an object-type group.
pub(crate) fn kind_title(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Table => "Tables",
        ObjectKind::View => "Views",
        ObjectKind::MaterializedView => "Materialized views",
    }
}

/// Largest first; the stable sort keeps name order among equals.
fn sort_by_size(ixs: &mut [usize], objects: &[DbObject]) {
    let weight = |o: &DbObject| o.size_bytes.or(o.row_estimate);
    ixs.sort_by(|&a, &b| match (weight(&objects[a]), weight(&objects[b])) {
        (Some(x), Some(y)) => y.cmp(&x),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
}

/// Groups `objects` by schema. Schemas are sorted case-insensitively, except
/// that `preferred` (the user's current schema) comes first when present.
pub(crate) fn group_by_schema(objects: &[DbObject], preferred: Option<&str>) -> Vec<SchemaGroup> {
    let mut order: Vec<usize> = (0..objects.len()).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&objects[a], &objects[b]);
        cmp_ci(&a.schema, &b.schema).then_with(|| cmp_ci(&a.name, &b.name))
    });
    let mut groups: Vec<SchemaGroup> = Vec::new();
    for ix in order {
        let schema = &objects[ix].schema;
        match groups.last_mut() {
            Some(g) if &g.name == schema => g.objects.push(ix),
            _ => groups.push(SchemaGroup { name: schema.clone(), objects: vec![ix], kind: None }),
        }
    }
    if let Some(p) = preferred
        && let Some(pos) = groups.iter().position(|g| g.name == p)
    {
        let g = groups.remove(pos);
        groups.insert(0, g);
    }
    groups
}

fn cmp_ci(a: &str, b: &str) -> std::cmp::Ordering {
    let ka = a.chars().flat_map(char::to_lowercase);
    let kb = b.chars().flat_map(char::to_lowercase);
    ka.cmp(kb).then_with(|| a.cmp(b))
}

/// A lowercased filter query; empty means "show everything".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Query(String);

impl Query {
    pub fn new(text: &str) -> Self {
        Self(text.trim().to_lowercase())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn matches(&self, name: &str) -> bool {
        self.0.is_empty() || name.to_lowercase().contains(&self.0)
    }
}

/// The groups that have matching objects under `query`, each with its matching
/// object indices. With an empty query every group is returned whole.
pub(crate) fn filter_groups<'a>(
    groups: &'a [SchemaGroup],
    objects: &[DbObject],
    query: &Query,
) -> Vec<(&'a SchemaGroup, Vec<usize>)> {
    groups
        .iter()
        .filter_map(|g| {
            let hits: Vec<usize> = if query.is_empty() {
                g.objects.clone()
            } else {
                g.objects.iter().copied().filter(|&ix| query.matches(&objects[ix].name)).collect()
            };
            (!hits.is_empty()).then_some((g, hits))
        })
        .collect()
}

/// The schema a session is in, so it can be listed first and expanded: the
/// current schema the server reported, else the one it lands in by default.
pub(crate) fn preferred_schema(
    engine: Engine,
    info: &ServerInfo,
    current: Option<&str>,
    groups: &[SchemaGroup],
) -> Option<String> {
    let has = |s: &str| groups.iter().any(|g| g.name == s);
    if let Some(current) = current.filter(|c| has(c)) {
        return Some(current.to_string());
    }
    // Where a new session lands, best first, as the engine's catalog says.
    let candidates = engine.catalog().default_containers(info);
    candidates
        .into_iter()
        .find(|c| !c.is_empty() && has(c))
        .or_else(|| (groups.len() == 1).then(|| groups[0].name.clone()))
}

/// What a successful user DDL statement on one connection does to the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DdlAction {
    /// The connection in front, with its tables shown: reload them after a
    /// short delay, so a script of DDL statements causes one reload.
    ReloadSoon,
    /// Another connection: drop its tables and reload them from the server
    /// (not the shared cache) when it next becomes active.
    MarkStale,
    /// The connection in front, still loading its tables: nothing to do.
    Nothing,
}

/// Decides what `DdlExecuted(id)` does, given the active connection and
/// whether the tree shows `id`'s tables.
pub(crate) fn ddl_action(id: uuid::Uuid, active: Option<uuid::Uuid>, loaded: bool) -> DdlAction {
    match (active == Some(id), loaded) {
        (false, _) => DdlAction::MarkStale,
        (true, true) => DdlAction::ReloadSoon,
        (true, false) => DdlAction::Nothing,
    }
}

/// What a `StatusChanged(id)` does to the tree, read from the Connections
/// projection (`status`, `is_lost`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkAction {
    /// Keep the tree as it is (connected, or reconnecting a lost session).
    Keep,
    /// Back after a lost session: the schema may have changed meanwhile, so
    /// the tables load from the server again, keeping the expansion.
    Reload,
    /// Disconnected, failed or connecting afresh: drop the connection's tree.
    Drop,
}

/// `was_lost` is whether the explorer had seen the connection as lost.
/// Returns the action and whether it is to be remembered as lost afterwards.
pub(crate) fn link_action(status: &jnana_connections::ConnStatus, lost: bool, was_lost: bool) -> (LinkAction, bool) {
    use jnana_connections::ConnStatus;
    let was_lost = was_lost || lost;
    match status {
        ConnStatus::Connecting if was_lost => (LinkAction::Keep, true),
        ConnStatus::Connected if !lost && was_lost => (LinkAction::Reload, false),
        ConnStatus::Connected => (LinkAction::Keep, was_lost),
        _ => (LinkAction::Drop, false),
    }
}

/// Separator inside node ids; never appears in identifiers users type.
const SEP: char = '\u{1f}';

fn joined(path: &[&str]) -> String {
    path.join(&SEP.to_string())
}

/// Stable tree-node ids, derived from the object's identity (never an
/// index), generic over the catalog's container levels (`path`, outermost
/// first). With one level they are byte-identical to the schema ids before
/// the levels were declared, so expansion, selection and favorites keep.
pub(crate) fn container_id(path: &[&str]) -> SharedString {
    format!("s{SEP}{}", joined(path)).into()
}

pub(crate) fn object_id(path: &[&str], name: &str) -> SharedString {
    format!("o{SEP}{}{SEP}{name}", joined(path)).into()
}

pub(crate) fn column_id(path: &[&str], table: &str, column: &str) -> SharedString {
    format!("c{SEP}{}{SEP}{table}{SEP}{column}", joined(path)).into()
}

pub(crate) fn placeholder_id(parent: &str) -> SharedString {
    format!("p{SEP}{parent}").into()
}

/// The Favorites folder.
pub(crate) fn favorites_id() -> SharedString {
    format!("F{SEP}").into()
}

/// An object-type group (grouped by object type).
pub(crate) fn kind_id(kind: ObjectKind) -> SharedString {
    format!("k{SEP}{}", kind.label()).into()
}

/// A node under the Favorites folder: the id of the same node under its
/// schema, prefixed, so the two can expand and be selected independently.
pub(crate) fn favorite_id(node: &str) -> SharedString {
    format!("f{SEP}{node}").into()
}

/// Whether `node` lies under the Favorites folder.
pub(crate) fn is_favorite_node(node: &str) -> bool {
    node.strip_prefix('f').is_some_and(|rest| rest.starts_with(SEP))
}

/// The id of the same node under its schema; it keys the columns cache.
pub(crate) fn canonical_id(node: &str) -> SharedString {
    node.strip_prefix('f').and_then(|rest| rest.strip_prefix(SEP)).unwrap_or(node).to_string().into()
}

/// Schema and name of an object node id (under its schema or Favorites).
pub(crate) fn object_of(node: &str) -> Option<(String, String)> {
    let canonical = canonical_id(node);
    let mut parts = canonical.strip_prefix('o')?.strip_prefix(SEP)?.splitn(2, SEP);
    Some((parts.next()?.to_string(), parts.next()?.to_string()))
}

/// "1 object", "6 objects"; while filtering "2 of 6".
pub(crate) fn object_count(shown: usize, total: usize, filtering: bool) -> String {
    if filtering && shown != total {
        format!("{shown} of {total}")
    } else if total == 1 {
        "1 object".into()
    } else {
        format!("{total} objects")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::ObjectKind;

    fn obj(schema: &str, name: &str) -> DbObject {
        DbObject { schema: schema.into(), name: name.into(), kind: ObjectKind::Table, row_estimate: None, size_bytes: None }
    }

    fn names(groups: &[SchemaGroup], objects: &[DbObject]) -> Vec<(String, Vec<String>)> {
        groups
            .iter()
            .map(|g| (g.name.clone(), g.objects.iter().map(|&i| objects[i].name.clone()).collect()))
            .collect()
    }

    #[test]
    fn groups_sorted_case_insensitively_with_preferred_first() {
        let objects = vec![obj("public", "orders"), obj("audit", "log"), obj("public", "Customers"), obj("Billing", "x")];
        let g = group_by_schema(&objects, None);
        assert_eq!(
            names(&g, &objects),
            vec![
                ("audit".into(), vec!["log".into()]),
                ("Billing".into(), vec!["x".into()]),
                ("public".into(), vec!["Customers".into(), "orders".into()]),
            ]
        );
        let g = group_by_schema(&objects, Some("public"));
        assert_eq!(g[0].name, "public");
        assert_eq!(g[1].name, "audit");
        // Unknown preferred schema leaves the order alone.
        assert_eq!(group_by_schema(&objects, Some("nope"))[0].name, "audit");
    }

    #[test]
    fn filter_is_case_insensitive_substring_and_drops_empty_schemas() {
        let objects = vec![obj("public", "Orders"), obj("public", "order_items"), obj("public", "products"), obj("audit", "log")];
        let groups = group_by_schema(&objects, None);
        let hits = filter_groups(&groups, &objects, &Query::new("  ORDER "));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0.name, "public");
        let hit_names: Vec<_> = hits[0].1.iter().map(|&i| objects[i].name.as_str()).collect();
        assert_eq!(hit_names, vec!["order_items", "Orders"]);

        assert_eq!(filter_groups(&groups, &objects, &Query::new("")).len(), 2);
        assert!(filter_groups(&groups, &objects, &Query::new("zzz")).is_empty());
    }

    /// Every engine's declared shape gives today's tree, for both Group by values.
    #[test]
    fn tree_parity_per_engine_shape() {
        let objects = vec![
            sized("public", "orders", ObjectKind::Table, Some(10), None),
            sized("audit", "log", ObjectKind::Table, None, None),
            sized("public", "revenue", ObjectKind::View, None, None),
            sized("public", "mv", ObjectKind::MaterializedView, None, None),
        ];
        let ids = |g: &[SchemaGroup]| g.iter().map(|g| (g.id().to_string(), g.name.clone(), g.objects.clone())).collect::<Vec<_>>();
        for e in Engine::ALL {
            let shape = e.capabilities().catalog;
            let by_schema = build_groups(&objects, shape, SidebarGroup::Schema, SidebarSort::Name, Some("public"));
            assert_eq!(
                ids(&by_schema),
                [
                    ("s\u{1f}public".to_string(), "public".to_string(), vec![3, 0, 2]),
                    ("s\u{1f}audit".to_string(), "audit".to_string(), vec![1]),
                ],
                "{e:?}"
            );
            let by_kind = build_groups(&objects, shape, SidebarGroup::ObjectType, SidebarSort::Name, None);
            let titles: Vec<_> = by_kind.iter().map(|g| g.name.as_str()).collect();
            // MySQL lists no materialized views, so its tree never had that group.
            if shape.kinds.contains(&ObjectKind::MaterializedView) {
                assert_eq!(titles, ["Tables", "Views", "Materialized views"], "{e:?}");
            } else {
                assert_eq!(titles, ["Tables", "Views"], "{e:?}");
            }
            assert_eq!(by_kind[0].id().as_ref(), "k\u{1f}table");
        }
    }

    #[test]
    fn preferred_schema_per_engine() {
        let objects = vec![obj("public", "a"), obj("shop", "b"), obj("JNANA", "c")];
        let groups = group_by_schema(&objects, None);
        let info = ServerInfo { current_user: "jnana".into(), current_database: "shop".into(), ..Default::default() };
        assert_eq!(preferred_schema(Engine::Postgres, &info, None, &groups).as_deref(), Some("public"));
        assert_eq!(preferred_schema(Engine::MySql, &info, None, &groups).as_deref(), Some("shop"));
        assert_eq!(preferred_schema(Engine::Oracle, &info, None, &groups).as_deref(), Some("JNANA"));
        // The session's current schema wins when it has objects.
        assert_eq!(preferred_schema(Engine::Postgres, &info, Some("shop"), &groups).as_deref(), Some("shop"));
        assert_eq!(preferred_schema(Engine::Postgres, &info, Some("empty"), &groups).as_deref(), Some("public"));
    }

    fn sized(schema: &str, name: &str, kind: ObjectKind, size: Option<i64>, rows: Option<i64>) -> DbObject {
        DbObject { schema: schema.into(), name: name.into(), kind, row_estimate: rows, size_bytes: size }
    }

    #[test]
    fn groups_by_object_type_and_sorts_by_size() {
        let objects = vec![
            sized("public", "orders", ObjectKind::Table, Some(24_000_000), None),
            sized("public", "customers", ObjectKind::Table, Some(5_000_000), None),
            sized("audit", "log", ObjectKind::Table, None, Some(900)),
            sized("audit", "Big", ObjectKind::Table, None, None),
            sized("public", "revenue", ObjectKind::View, None, None),
            sized("public", "mv", ObjectKind::MaterializedView, Some(10), None),
        ];
        let by_kind = build_groups(&objects, Engine::Postgres.capabilities().catalog, SidebarGroup::ObjectType, SidebarSort::Name, None);
        let titles: Vec<_> = by_kind.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(titles, ["Tables", "Views", "Materialized views"]);
        assert_eq!(names(&by_kind, &objects)[0].1, ["Big", "customers", "log", "orders"]);
        assert_eq!(by_kind[0].id(), kind_id(ObjectKind::Table));
        assert_ne!(by_kind[0].id(), container_id(&["Tables"]));

        let by_size = build_groups(&objects, Engine::Postgres.capabilities().catalog, SidebarGroup::ObjectType, SidebarSort::Size, None);
        // Size, then row estimate where there is no size, unknown last.
        assert_eq!(names(&by_size, &objects)[0].1, ["orders", "customers", "log", "Big"]);

        let schemas = build_groups(&objects, Engine::Postgres.capabilities().catalog, SidebarGroup::Schema, SidebarSort::Size, Some("public"));
        assert_eq!(schemas[0].name, "public");
        assert_eq!(names(&schemas, &objects)[0].1, ["orders", "customers", "mv", "revenue"]);
        assert_eq!(schemas[0].id(), container_id(&["public"]));
        // No views: no empty group.
        let tables_only = build_groups(&objects[..2], Engine::Postgres.capabilities().catalog, SidebarGroup::ObjectType, SidebarSort::Name, None);
        assert_eq!(tables_only.len(), 1);
    }

    #[test]
    fn ids_are_distinct_per_kind_and_identity() {
        // One container level: byte-identical to the schema ids before the
        // levels were declared (expansion, favorites and goldens keep).
        assert_eq!(container_id(&["shop"]).as_ref(), "s\u{1f}shop");
        assert_eq!(object_id(&["shop"], "orders").as_ref(), "o\u{1f}shop\u{1f}orders");
        assert_eq!(column_id(&["shop"], "orders", "id").as_ref(), "c\u{1f}shop\u{1f}orders\u{1f}id");
        assert_ne!(container_id(&["a"]), object_id(&["a"], ""));
        assert_ne!(object_id(&["a.b"], "c"), object_id(&["a"], "b.c"));
        assert_ne!(column_id(&["s"], "t", "c"), placeholder_id(&object_id(&["s"], "t")));
    }

    #[test]
    fn favorite_ids_are_their_own_and_map_back() {
        let table = object_id(&["shop"], "orders");
        let fav = favorite_id(&table);
        let fav_column = favorite_id(&column_id(&["shop"], "orders", "id"));
        // Distinct from everything under the schema, and from the folder.
        for other in [&table, &container_id(&["shop"]), &column_id(&["shop"], "orders", "id"), &favorites_id(), &container_id(&["f"])] {
            assert_ne!(&fav, other);
        }
        assert!(is_favorite_node(&fav) && is_favorite_node(&fav_column));
        assert!(!is_favorite_node(&table) && !is_favorite_node(&favorites_id()) && !is_favorite_node(&container_id(&["f"])));
        assert!(!is_favorite_node(&object_id(&["f"], "x")));
        // Both map to the same columns cache key and object.
        assert_eq!(canonical_id(&fav), table);
        assert_eq!(canonical_id(&table), table);
        assert_eq!(canonical_id(&fav_column), column_id(&["shop"], "orders", "id"));
        assert_eq!(object_of(&fav), Some(("shop".into(), "orders".into())));
        assert_eq!(object_of(&table), object_of(&fav));
        assert_eq!(object_of(&container_id(&["shop"])), None);
        assert_ne!(placeholder_id(&fav), placeholder_id(&table));
    }

    #[test]
    fn ddl_reloads_the_active_connection_and_marks_others_stale() {
        let (shop, other) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        assert_eq!(ddl_action(shop, Some(shop), true), DdlAction::ReloadSoon);
        // Still loading: the load under way is followed, nothing more.
        assert_eq!(ddl_action(shop, Some(shop), false), DdlAction::Nothing);
        assert_eq!(ddl_action(other, Some(shop), true), DdlAction::MarkStale);
        assert_eq!(ddl_action(other, Some(shop), false), DdlAction::MarkStale);
        assert_eq!(ddl_action(other, None, false), DdlAction::MarkStale);
    }

    #[test]
    fn lost_session_keeps_the_tree_and_reloads_on_return() {
        use jnana_connections::ConnStatus;
        // Connected and healthy: nothing.
        assert_eq!(link_action(&ConnStatus::Connected, false, false), (LinkAction::Keep, false));
        // The server dropped it: the tree stays, remembered as lost.
        assert_eq!(link_action(&ConnStatus::Connected, true, false), (LinkAction::Keep, true));
        // Reconnecting it: still kept.
        assert_eq!(link_action(&ConnStatus::Connecting, false, true), (LinkAction::Keep, true));
        // Back: reload from the server, no longer lost.
        assert_eq!(link_action(&ConnStatus::Connected, false, true), (LinkAction::Reload, false));
        // Reconnect failed or disconnected: the tree goes.
        assert_eq!(link_action(&ConnStatus::Failed("x".into()), false, true), (LinkAction::Drop, false));
        assert_eq!(link_action(&ConnStatus::Idle, false, false), (LinkAction::Drop, false));
        // A fresh connect (never lost) starts from nothing.
        assert_eq!(link_action(&ConnStatus::Connecting, false, false), (LinkAction::Drop, false));
    }

    #[test]
    fn counts() {
        assert_eq!(object_count(1, 1, false), "1 object");
        assert_eq!(object_count(6, 6, false), "6 objects");
        assert_eq!(object_count(2, 6, true), "2 of 6");
        assert_eq!(object_count(6, 6, true), "6 objects");
    }

    #[test]
    fn grouping_many_objects_is_fast() {
        let objects: Vec<_> = (0..20_000).map(|i| obj(&format!("s{}", i % 40), &format!("t{i}"))).collect();
        let started = std::time::Instant::now();
        let groups = group_by_schema(&objects, Some("s3"));
        let _ = filter_groups(&groups, &objects, &Query::new("t19"));
        assert_eq!(groups.len(), 40);
        assert!(started.elapsed().as_millis() < 500, "took {:?}", started.elapsed());
    }
}
