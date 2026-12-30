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

/// The Frequently opened folder.
pub(crate) fn frequent_folder_id() -> SharedString {
    format!("U{SEP}").into()
}

/// A node under the Frequently opened folder, like [`favorite_id`].
pub(crate) fn frequent_id(node: &str) -> SharedString {
    format!("u{SEP}{node}").into()
}

/// Whether `node` lies under the Frequently opened folder.
pub(crate) fn is_frequent_node(node: &str) -> bool {
    node.strip_prefix('u').is_some_and(|rest| rest.starts_with(SEP))
}

/// The id of the same node under its schema (from under Favorites or
/// Frequently opened); it keys the columns cache.
pub(crate) fn canonical_id(node: &str) -> SharedString {
    node.strip_prefix(['f', 'u']).and_then(|rest| rest.strip_prefix(SEP)).unwrap_or(node).to_string().into()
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

/// An object row's tooltip: its full name, its kind and what the row's
/// trailing `meta` abbreviates. Under Frequently opened, `meta` is its opens
/// plus the runs that name it in the last 30 days; elsewhere a table's is its
/// row estimate ("≈ 1", "0"). The noun is singular for exactly one.
pub(crate) fn object_tip(label: &str, kind: ObjectKind, meta: &str, frequent: bool) -> String {
    let one = meta.trim_start_matches('≈').trim() == "1";
    let what = match (frequent, kind) {
        (true, kind) if !meta.is_empty() => {
            format!("{label} · {} · {meta} {}, 30 days", kind.label(), if one { "open or run" } else { "opens and runs" })
        }
        (false, ObjectKind::Table) if !meta.is_empty() => {
            format!("{label} · table · {meta} {}", if one { "row" } else { "rows" })
        }
        (_, kind) => format!("{label} · {}", kind.label()),
    };
    format!("{what}\nDouble-click or ↵ to show its rows")
}

/// What an object row is called to a screen reader: "refunds, 38 opens and
/// runs" under Frequently opened, "orders, ≈ 12k rows" for a table with an
/// estimate, otherwise its name and its kind ("orders, view").
pub(crate) fn object_spoken(label: &str, kind: ObjectKind, meta: &str, frequent: bool) -> String {
    let one = meta.trim_start_matches('≈').trim() == "1";
    match (frequent, kind) {
        (true, _) if !meta.is_empty() => format!("{label}, {meta} {}", if one { "open or run" } else { "opens and runs" }),
        (false, ObjectKind::Table) if !meta.is_empty() => format!("{label}, {meta} {}", if one { "row" } else { "rows" }),
        // The server gave no estimate (a table never analysed): said so,
        // never a bare "table" beside its neighbours' numbers.
        (false, ObjectKind::Table) => format!("{label}, table, no row estimate"),
        (_, kind) => format!("{label}, {}", kind.label()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::ObjectKind;

    #[test]
    fn object_rows_are_spoken_with_their_count() {
        assert_eq!(object_spoken("refunds", ObjectKind::Table, "38", true), "refunds, 38 opens and runs");
        assert_eq!(object_spoken("refunds", ObjectKind::Table, "1", true), "refunds, 1 open or run");
        assert_eq!(object_spoken("orders", ObjectKind::Table, "≈ 12k", false), "orders, ≈ 12k rows");
        assert_eq!(object_spoken("orders", ObjectKind::View, "view", false), "orders, view");
        assert_eq!(object_spoken("jt_customers", ObjectKind::Table, "", false), "jt_customers, table, no row estimate");
    }

    #[test]
    fn object_tips_say_one_row_and_one_run() {
        assert!(object_tip("orders", ObjectKind::View, "view", false).ends_with("\nDouble-click or ↵ to show its rows"));
        let object_tip = |label: &str, kind, meta: &str, frequent| object_tip(label, kind, meta, frequent).lines().next().unwrap_or_default().to_string();
        assert_eq!(object_tip("customers", ObjectKind::Table, "≈ 1", false), "customers · table · ≈ 1 row");
        assert_eq!(object_tip("customers", ObjectKind::Table, "≈ 12k", false), "customers · table · ≈ 12k rows");
        assert_eq!(object_tip("customers", ObjectKind::Table, "0", false), "customers · table · 0 rows");
        assert_eq!(object_tip("customers", ObjectKind::Table, "", false), "customers · table");
        // Under Frequently opened the count is opens and runs, not rows.
        assert_eq!(object_tip("customers", ObjectKind::Table, "1", true), "customers · table · 1 open or run, 30 days");
        assert_eq!(object_tip("orders", ObjectKind::View, "1,204", true), "orders · view · 1,204 opens and runs, 30 days");
        assert_eq!(object_tip("orders", ObjectKind::View, "view", false), "orders · view");
    }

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
        assert_ne!(container_id(&["a"]), object_id(&["a"], ""));
        assert_ne!(object_id(&["a.b"], "c"), object_id(&["a"], "b.c"));
    }

    #[test]
    fn frequently_opened_ids_are_their_own_and_map_back() {
        let table = object_id(&["shop"], "orders");
        let frequent = frequent_id(&table);
        for other in [&table, &favorite_id(&table), &frequent_folder_id(), &favorites_id(), &container_id(&["u"])] {
            assert_ne!(&frequent, other);
        }
        assert!(is_frequent_node(&frequent) && !is_frequent_node(&table) && !is_favorite_node(&frequent));
        assert!(!is_frequent_node(&object_id(&["u"], "x")));
        assert_eq!(canonical_id(&frequent), table);
        assert_eq!(object_of(&frequent), Some(("shop".into(), "orders".into())));
    }

    #[test]
    fn favorite_ids_are_their_own_and_map_back() {
        let table = object_id(&["shop"], "orders");
        let fav = favorite_id(&table);
        // Distinct from everything under the schema, and from the folder.
        for other in [&table, &container_id(&["shop"]), &favorites_id(), &container_id(&["f"])] {
            assert_ne!(&fav, other);
        }
        assert!(is_favorite_node(&fav));
        assert!(!is_favorite_node(&table) && !is_favorite_node(&favorites_id()) && !is_favorite_node(&container_id(&["f"])));
        assert!(!is_favorite_node(&object_id(&["f"], "x")));
        // Both map to the same object.
        assert_eq!(canonical_id(&fav), table);
        assert_eq!(canonical_id(&table), table);
        assert_eq!(object_of(&fav), Some(("shop".into(), "orders".into())));
        assert_eq!(object_of(&table), object_of(&fav));
        assert_eq!(object_of(&container_id(&["shop"])), None);
        assert_ne!(placeholder_id(&fav), placeholder_id(&table));
    }

    #[test]
    fn counts() {
        assert_eq!(object_count(1, 1, false), "1 object");
        assert_eq!(object_count(6, 6, false), "6 objects");
        assert_eq!(object_count(2, 6, true), "2 of 6");
        assert_eq!(object_count(6, 6, true), "6 objects");
    }

    #[test]
    fn grouping_many_objects_grows_with_their_number() {
        let objects = |n: usize| -> Vec<_> { (0..n).map(|i| obj(&format!("s{}", i % 40), &format!("t{i}"))).collect() };
        let took = |objects: &[_]| {
            let started = std::time::Instant::now();
            let groups = group_by_schema(objects, Some("s3"));
            let _ = filter_groups(&groups, objects, &Query::new("t19"));
            assert_eq!(groups.len(), 40);
            started.elapsed().as_secs_f64()
        };
        // Growth, not a stopwatch: a busy machine slows both alike. Ten times
        // the objects take about ten times as long, and a hundred times if
        // each one were compared with every other. The best of a few turns.
        let (few, many) = (objects(2_000), objects(20_000));
        let (small, large) = (0..6).fold((f64::MAX, f64::MAX), |(s, l), _| (s.min(took(&few)), l.min(took(&many))));
        assert!(large < small * 40., "{small} s for 2,000, {large} s for 20,000");
    }
}
