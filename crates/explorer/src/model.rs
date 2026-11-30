//! Pure schema-tree logic: grouping objects by schema, filtering, and the
//! stable ids of tree nodes. No UI types beyond `SharedString`, so it is unit
//! tested directly.

use std::collections::HashSet;

use gpui_kit::SharedString;
use jnana_db::{ActivityEntry, DbObject, Engine, HistoryEntry, ObjectKind, Origin, ServerInfo, SidebarGroup, SidebarSort, sql};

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
            None => schema_id(&self.name),
        }
    }
}

/// The sections of the tree for the Group and sort menu's choice. By schema,
/// `preferred` (the session's current schema) comes first; by object type
/// the order is tables, views, materialized views. Within a group objects are
/// sorted by name, or by size largest first (row estimate where the engine
/// reports no size; unknown last, then by name).
pub(crate) fn build_groups(
    objects: &[DbObject],
    group: SidebarGroup,
    sort: SidebarSort,
    preferred: Option<&str>,
) -> Vec<SchemaGroup> {
    let mut groups = match group {
        SidebarGroup::Schema => group_by_schema(objects, preferred),
        SidebarGroup::ObjectType => group_by_kind(objects),
    };
    if sort == SidebarSort::Size {
        for g in &mut groups {
            sort_by_size(&mut g.objects, objects);
        }
    }
    groups
}

fn group_by_kind(objects: &[DbObject]) -> Vec<SchemaGroup> {
    [ObjectKind::Table, ObjectKind::View, ObjectKind::MaterializedView]
        .into_iter()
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
    let candidates: Vec<String> = match engine {
        // search_path is "$user", public by default.
        Engine::Postgres => vec![info.current_user.clone(), "public".into()],
        Engine::MySql => vec![info.current_database.clone()],
        Engine::Oracle => vec![info.current_user.to_uppercase(), info.current_user.clone()],
    };
    candidates
        .into_iter()
        .find(|c| !c.is_empty() && has(c))
        .or_else(|| (groups.len() == 1).then(|| groups[0].name.clone()))
}

/// Whether a statement can change which tables, views or columns exist.
pub(crate) fn is_schema_change(stmt: &str) -> bool {
    matches!(
        sql::first_keyword(stmt).as_str(),
        "CREATE" | "DROP" | "ALTER" | "RENAME" | "TRUNCATE" | "COMMENT"
    )
}

/// The connections on which a user statement in `entries` (the log since the
/// last check) changed the schema successfully, and the newest `seq` seen.
pub(crate) fn schema_changes(entries: &[ActivityEntry], since: u64) -> (HashSet<uuid::Uuid>, u64) {
    let mut newest = since;
    let mut changed = HashSet::new();
    for e in entries.iter().filter(|e| e.seq > since) {
        newest = newest.max(e.seq);
        if e.origin == Origin::User
            && e.status.is_ok()
            && is_schema_change(&e.sql)
            && let Some(id) = e.connection_id
        {
            changed.insert(id);
        }
    }
    (changed, newest)
}

/// Separator inside node ids; never appears in identifiers users type.
const SEP: char = '\u{1f}';

/// Stable tree-node ids, derived from the object's identity (never an index).
pub(crate) fn schema_id(schema: &str) -> SharedString {
    format!("s{SEP}{schema}").into()
}

pub(crate) fn object_id(schema: &str, name: &str) -> SharedString {
    format!("o{SEP}{schema}{SEP}{name}").into()
}

pub(crate) fn column_id(schema: &str, table: &str, column: &str) -> SharedString {
    format!("c{SEP}{schema}{SEP}{table}{SEP}{column}").into()
}

pub(crate) fn placeholder_id(parent: &str) -> SharedString {
    format!("p{SEP}{parent}").into()
}

/// The Favorites folder.
pub(crate) fn favorites_id() -> SharedString {
    format!("F{SEP}").into()
}

/// The Recent section.
pub(crate) fn recent_folder_id() -> SharedString {
    format!("R{SEP}").into()
}

/// A statement under Recent, by when it ran.
pub(crate) fn recent_id(at_millis: i64, ordinal: usize) -> SharedString {
    format!("r{SEP}{at_millis}{SEP}{ordinal}").into()
}

/// An object-type group (grouped by object type).
pub(crate) fn kind_id(kind: ObjectKind) -> SharedString {
    format!("k{SEP}{}", kind.label()).into()
}

/// How many statements the Recent section lists.
pub(crate) const RECENT_LIMIT: usize = 5;

/// The connection's last distinct statements (newest first, at most
/// `limit`) from its history, newest first.
pub(crate) fn recent_statements(history: &[HistoryEntry], limit: usize) -> Vec<&HistoryEntry> {
    let mut out: Vec<&HistoryEntry> = Vec::new();
    for e in history {
        if out.len() >= limit {
            break;
        }
        if !e.sql.trim().is_empty() && !out.iter().any(|o| o.sql == e.sql) {
            out.push(e);
        }
    }
    out
}

/// A statement on one line, whitespace runs collapsed, for a sidebar row.
pub(crate) fn one_line(sql: &str, max_chars: usize) -> String {
    let mut s = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > max_chars {
        s = s.chars().take(max_chars).collect::<String>() + "…";
    }
    s
}

/// How long ago, as the sidebar abbreviates it: `now`, `4m`, `2h`, `3d`,
/// `5w`, then the date.
pub(crate) fn relative_time(now: chrono::DateTime<chrono::Local>, at: chrono::DateTime<chrono::Local>) -> String {
    let secs = (now - at).num_seconds().max(0);
    match secs {
        0..60 => "now".into(),
        60..3600 => format!("{}m", secs / 60),
        3600..86_400 => format!("{}h", secs / 3600),
        86_400..604_800 => format!("{}d", secs / 86_400),
        604_800..5_184_000 => format!("{}w", secs / 604_800),
        _ => at.format("%Y-%m-%d").to_string(),
    }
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
        let by_kind = build_groups(&objects, SidebarGroup::ObjectType, SidebarSort::Name, None);
        let titles: Vec<_> = by_kind.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(titles, ["Tables", "Views", "Materialized views"]);
        assert_eq!(names(&by_kind, &objects)[0].1, ["Big", "customers", "log", "orders"]);
        assert_eq!(by_kind[0].id(), kind_id(ObjectKind::Table));
        assert_ne!(by_kind[0].id(), schema_id("Tables"));

        let by_size = build_groups(&objects, SidebarGroup::ObjectType, SidebarSort::Size, None);
        // Size, then row estimate where there is no size, unknown last.
        assert_eq!(names(&by_size, &objects)[0].1, ["orders", "customers", "log", "Big"]);

        let schemas = build_groups(&objects, SidebarGroup::Schema, SidebarSort::Size, Some("public"));
        assert_eq!(schemas[0].name, "public");
        assert_eq!(names(&schemas, &objects)[0].1, ["orders", "customers", "mv", "revenue"]);
        assert_eq!(schemas[0].id(), schema_id("public"));
        // No views: no empty group.
        let tables_only = build_groups(&objects[..2], SidebarGroup::ObjectType, SidebarSort::Name, None);
        assert_eq!(tables_only.len(), 1);
    }

    #[test]
    fn recent_statements_are_distinct_and_dated() {
        use chrono::TimeZone as _;
        let at = |m: i64| chrono::Local.timestamp_opt(1_700_000_000 + m * 60, 0).unwrap();
        let entry = |sql: &str, m: i64| HistoryEntry {
            at: at(m),
            connection: uuid::Uuid::nil(),
            sql: sql.into(),
            elapsed: std::time::Duration::ZERO,
            summary: String::new(),
            ok: true,
        };
        let history = vec![entry("SELECT 1", 9), entry("SELECT 1", 8), entry(" ", 7), entry("UPDATE t", 6), entry("SELECT 2", 5)];
        let recent = recent_statements(&history, 2);
        assert_eq!(recent.iter().map(|e| e.sql.as_str()).collect::<Vec<_>>(), ["SELECT 1", "UPDATE t"]);
        assert_eq!(one_line("SELECT id,\n   status\tFROM orders", 100), "SELECT id, status FROM orders");
        assert_eq!(one_line("SELECT abcdef", 6), "SELECT…");
        let now = at(0);
        assert_eq!(relative_time(now, now), "now");
        assert_eq!(relative_time(now, at(-2)), "2m");
        assert_eq!(relative_time(now, at(-61)), "1h");
        assert_eq!(relative_time(now, at(-60 * 24 * 3)), "3d");
        assert_eq!(relative_time(now, at(-60 * 24 * 15)), "2w");
        assert_eq!(relative_time(now, at(1)), "now");
        assert_ne!(recent_id(1, 0), recent_id(1, 1));
        assert_ne!(recent_folder_id(), favorites_id());
    }

    #[test]
    fn ids_are_distinct_per_kind_and_identity() {
        assert_ne!(schema_id("a"), object_id("a", ""));
        assert_ne!(object_id("a.b", "c"), object_id("a", "b.c"));
        assert_ne!(column_id("s", "t", "c"), placeholder_id(&object_id("s", "t")));
    }

    #[test]
    fn favorite_ids_are_their_own_and_map_back() {
        let table = object_id("shop", "orders");
        let fav = favorite_id(&table);
        let fav_column = favorite_id(&column_id("shop", "orders", "id"));
        // Distinct from everything under the schema, and from the folder.
        for other in [&table, &schema_id("shop"), &column_id("shop", "orders", "id"), &favorites_id(), &schema_id("f")] {
            assert_ne!(&fav, other);
        }
        assert!(is_favorite_node(&fav) && is_favorite_node(&fav_column));
        assert!(!is_favorite_node(&table) && !is_favorite_node(&favorites_id()) && !is_favorite_node(&schema_id("f")));
        assert!(!is_favorite_node(&object_id("f", "x")));
        // Both map to the same columns cache key and object.
        assert_eq!(canonical_id(&fav), table);
        assert_eq!(canonical_id(&table), table);
        assert_eq!(canonical_id(&fav_column), column_id("shop", "orders", "id"));
        assert_eq!(object_of(&fav), Some(("shop".into(), "orders".into())));
        assert_eq!(object_of(&table), object_of(&fav));
        assert_eq!(object_of(&schema_id("shop")), None);
        assert_ne!(placeholder_id(&fav), placeholder_id(&table));
    }

    #[test]
    fn detects_ddl() {
        for s in ["CREATE TABLE demo(id int)", "  drop table demo", "ALTER TABLE t ADD c int", "-- note\nTRUNCATE t",
                  "comment on table t is 'x'", "RENAME TABLE a TO b", "create or replace view v as select 1"] {
            assert!(is_schema_change(s), "{s}");
        }
        for s in ["SELECT 1", "INSERT INTO t VALUES (1)", "UPDATE t SET a = 1", "EXPLAIN SELECT 1", ""] {
            assert!(!is_schema_change(s), "{s}");
        }
    }

    #[test]
    fn schema_change_needs_new_successful_user_ddl() {
        use std::time::Duration;
        let (shop, other) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        let entry = |seq: u64, origin, sql: &str, ok: bool, conn: Option<uuid::Uuid>| ActivityEntry {
            at: chrono::Local::now(),
            connection: String::new(),
            connection_id: conn,
            seq,
            origin,
            sql: sql.into(),
            elapsed: Duration::ZERO,
            status: if ok { Ok("done".into()) } else { Err("boom".into()) },
        };
        let mut log = vec![
            entry(1, Origin::User, "DROP TABLE old", true, Some(shop)),
            entry(2, Origin::Internal, "CREATE TEMP TABLE x(i int)", true, Some(shop)),
            entry(3, Origin::User, "DROP TABLE nope", false, Some(shop)),
            entry(4, Origin::User, "CREATE TABLE y(i int)", true, Some(other)),
            entry(5, Origin::User, "SELECT 1", true, Some(shop)),
            entry(6, Origin::User, "CREATE TABLE z(i int)", true, None),
        ];
        let (changed, newest) = schema_changes(&log, 1);
        assert_eq!(changed.into_iter().collect::<Vec<_>>(), vec![other]);
        assert_eq!(newest, 6);

        log.push(entry(7, Origin::User, "create table demo(id int)", true, Some(shop)));
        assert!(schema_changes(&log, newest).0.contains(&shop));
        // Already seen: nothing new.
        assert!(schema_changes(&log, 7).0.is_empty());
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
