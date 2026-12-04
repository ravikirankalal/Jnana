//! Where the palette's items come from: the actions, the open connection
//! and query tabs, the saved connections, the tables of every open
//! connection's cached catalog, recent queries from history, and the `.sql`
//! files in every connection's script folders.
//!
//! Tables come from [`SchemaCatalog`] snapshots only: a connection whose
//! catalog was never read gets a low-priority read on its UI connection
//! (the metadata lane), never the query pool, and its tables join the list
//! when it arrives. Files are walked on a background thread ([`walk`]).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use gpui_kit::{App, Entity, EntityId, SharedString};
use jnana_connections::{ConnStatus, ConnectionRegistry, SchemaCatalog};
use jnana_db::{HistoryEntry, MetaPriority, ObjectKind, fmt};
use jnana_query::QueryTab;
use jnana_ui::AppIcon;
use uuid::Uuid;

use super::commands::PaletteCommand;
use super::index::{Item, Kind, QueryFile, Target};
use super::memory::Memory;

/// Recent queries listed at most (the newest, one per statement).
const QUERIES: usize = 500;
/// History entries read to find them.
const HISTORY_READ: usize = 3_000;
/// Files listed at most, across every connection.
const FILES: usize = 5_000;

/// One open connection and its query tabs, as the window has them.
pub struct OpenConnection {
    pub id: Uuid,
    pub tabs: Vec<Entity<QueryTab>>,
    /// The query tab in front on this connection.
    pub front: usize,
}

/// The window's tabs when the palette opened: the open connections in tab
/// order, the one in front, and the query tabs visited (oldest first).
pub struct OpenTabs {
    pub connections: Vec<OpenConnection>,
    pub active: Option<Uuid>,
    pub visited: Vec<EntityId>,
    /// The query tab visited before the one in front (⌘K ↵ goes back to it).
    pub previous: Option<EntityId>,
}

impl OpenTabs {
    /// The query tab in front of the window.
    pub fn current_tab(&self) -> Option<EntityId> {
        let conn = self.connections.iter().find(|c| Some(c.id) == self.active)?;
        conn.tabs.get(conn.front).map(|t| t.entity_id())
    }

    pub fn is_open(&self, id: Uuid) -> bool {
        self.connections.iter().any(|c| c.id == id)
    }

    /// The open connections, the one in front first.
    pub fn order(&self) -> Vec<Uuid> {
        let mut ids: Vec<Uuid> = self.connections.iter().map(|c| c.id).collect();
        if let Some(pos) = self.active.and_then(|a| ids.iter().position(|id| *id == a)) {
            let front = ids.remove(pos);
            ids.insert(0, front);
        }
        ids
    }
}

/// "12 min ago", "3 h ago", "yesterday", "3 days ago", "last week".
pub fn ago(seconds: i64) -> String {
    let s = seconds.max(0);
    match s {
        s if s < 60 => "just now".into(),
        s if s < 3_600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3_600),
        s if s < 2 * 86_400 => "yesterday".into(),
        s if s < 7 * 86_400 => format!("{} days ago", s / 86_400),
        s if s < 14 * 86_400 => "last week".into(),
        s if s < 30 * 86_400 => format!("{} weeks ago", s / (7 * 86_400)),
        s if s < 60 * 86_400 => "last month".into(),
        s => format!("{} months ago", s / (30 * 86_400)),
    }
}

/// When a recent query ran, as its row says it: "12 min ago" today,
/// "16:40" yesterday, "Monday" this week, else "Mar 3".
pub fn ran_at(at: chrono::DateTime<chrono::Local>, now: chrono::DateTime<chrono::Local>) -> String {
    match day_of(at, now) {
        0 => ago((now - at).num_seconds()),
        1 => at.format("%H:%M").to_string(),
        _ if (now - at).num_days() < 7 => at.format("%A").to_string(),
        _ => at.format("%b %-d").to_string(),
    }
}

/// 0 today, 1 yesterday, 2 earlier.
pub fn day_of(at: chrono::DateTime<chrono::Local>, now: chrono::DateTime<chrono::Local>) -> u8 {
    match (now.date_naive() - at.date_naive()).num_days() {
        d if d <= 0 => 0,
        1 => 1,
        _ => 2,
    }
}

/// A table's meta column: "≈ 200k", "empty", "view".
pub fn table_meta(kind: ObjectKind, rows: Option<i64>) -> String {
    match (kind, rows) {
        (ObjectKind::Table, Some(0)) => "empty".into(),
        (ObjectKind::Table, Some(n)) if n > 0 => fmt::estimate(n),
        (ObjectKind::Table, _) => String::new(),
        (kind, _) => kind.label().into(),
    }
}

/// A statement on one line, for its row and for matching.
pub fn one_line(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len().min(2_000));
    for word in sql.split_whitespace() {
        if out.len() > 2_000 {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// A recent query's second line: "6 rows · 84 ms", or "failed: <error>".
pub fn query_sub(entry: &HistoryEntry) -> String {
    if entry.ok {
        format!("{} · {}", entry.summary, fmt::duration(entry.elapsed))
    } else {
        format!("failed: {}", entry.summary.lines().next().unwrap_or_default())
    }
}

/// A recent query's file as its row names it: its folder and name
/// ("reports/monthly.sql"), or only the name when it is gone.
pub fn file_note(file: &QueryFile) -> String {
    let name = file.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if !file.exists {
        return format!("{name} — moved or deleted");
    }
    match file.path.parent().and_then(|p| p.file_name()) {
        Some(folder) => format!("{}/{name}", folder.to_string_lossy()),
        None => name,
    }
}

/// Where `sql` sits in a script's `text`: the statement as it ran, or the
/// same statement without its closing semicolon. `None` once it was
/// edited away.
pub fn find_statement(text: &str, sql: &str) -> Option<std::ops::Range<usize>> {
    let sql = sql.trim();
    if sql.is_empty() {
        return None;
    }
    let bare = sql.trim_end_matches(';').trim_end();
    [sql, bare].into_iter().filter(|s| !s.is_empty()).find_map(|s| text.find(s).map(|at| at..at + s.len()))
}

/// The 1-based line where `at` falls in `text`.
pub fn line_of(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].matches('\n').count() + 1
}

/// Everything but the files, which [`walk`] finds in the background.
pub fn gather(open: &OpenTabs, commands: &[PaletteCommand], memory: &Memory, now: i64, cx: &mut App) -> Vec<Item> {
    let mut items = Vec::new();
    let names = connection_names(cx);
    let used = |key: &str| memory.get(key).map(|u| u.last);
    let ago_used = |key: &str| used(key).map(|t| ago(now - t)).unwrap_or_default();

    // Actions.
    for (ix, c) in commands.iter().enumerate() {
        let key = format!("{}:{}", if c.pane { "pane" } else { "action" }, c.id);
        items.push(Item {
            used: used(&key),
            rank: ix as u32,
            target: Target::Command(ix),
            icon: c.icon,
            ..base(Kind::Action, key, c.label.clone())
        });
    }

    // Query tabs, the connection in front first; ranked by when they were
    // last visited.
    let current = open.current_tab();
    let order = open.order();
    let visited_rank = |id: EntityId| -> u32 {
        open.visited.iter().rev().position(|v| *v == id).map(|p| p as u32).unwrap_or(10_000)
    };
    for id in &order {
        let Some(conn) = open.connections.iter().find(|c| c.id == *id) else { continue };
        let conn_name: SharedString = names.get(id).cloned().unwrap_or_default().into();
        for tab in &conn.tabs {
            let tab_id = tab.entity_id();
            let (title, table) = {
                let t = tab.read(cx);
                (t.title(), t.is_table_tab())
            };
            // Tabs live for the session: keyed by the tab itself.
            let key = format!("tab:{id}:{}", tab_id.as_u64());
            let is_current = Some(tab_id) == current;
            let is_previous = Some(tab_id) == open.previous && !is_current;
            let meta = if is_previous {
                "Previous tab".into()
            } else if is_current {
                "Open now".into()
            } else {
                ago_used(&key)
            };
            items.push(Item {
                meta: meta.into(),
                connection: Some(*id),
                conn_name: conn_name.clone(),
                icon: if table { AppIcon::Table } else { AppIcon::Query },
                current: is_current,
                previous: is_previous,
                used: used(&key),
                rank: visited_rank(tab_id),
                target: Target::Tab { id: tab_id, connection: *id },
                ..base(Kind::QueryTab, key, title)
            });
        }
    }

    // Connection tabs, then the saved connections not open.
    let registry = ConnectionRegistry::global(cx).read(cx);
    let mut saved: Vec<(Uuid, String, jnana_db::Engine, Option<jnana_db::Environment>)> = registry
        .profiles()
        .iter()
        .map(|p| (p.id, p.display_name(), p.engine, p.environment))
        .collect();
    saved.sort_by_key(|(_, name, _, _)| name.to_lowercase());
    for (rank, id) in order.iter().enumerate() {
        let Some((_, name, engine, env)) = saved.iter().find(|(p, ..)| p == id).cloned() else { continue };
        let key = format!("conn:{id}");
        let is_current = open.active == Some(*id);
        items.push(Item {
            detail: engine.label().into(),
            meta: if is_current { "Open now".into() } else { ago_used(&key).into() },
            env,
            icon: AppIcon::Database,
            current: is_current,
            used: used(&key),
            rank: rank as u32,
            target: Target::Connection(*id),
            ..base(Kind::ConnTab, key, name)
        });
    }
    for (rank, (id, name, engine, env)) in saved.iter().enumerate() {
        if open.is_open(*id) {
            continue;
        }
        let key = format!("conn:{id}");
        items.push(Item {
            detail: engine.label().into(),
            meta: ago_used(&key).into(),
            env: *env,
            icon: AppIcon::Database,
            used: used(&key),
            rank: rank as u32,
            target: Target::Connection(*id),
            ..base(Kind::SavedConn, key, name.clone())
        });
    }

    // Tables, views and materialized views of every open connection.
    for (conn_rank, id) in order.iter().enumerate() {
        let catalog = SchemaCatalog::global(cx).read(cx);
        let snapshot = catalog.snapshot(*id);
        let Some(snapshot) = snapshot else {
            // Never read: read it on the UI connection, at low priority.
            if matches!(ConnectionRegistry::global(cx).read(cx).status(*id), ConnStatus::Connected) {
                SchemaCatalog::global(cx).update(cx, |c, cx| c.ensure(*id, MetaPriority::Later, cx));
            }
            continue;
        };
        let open_tables: HashSet<(String, String)> = open
            .connections
            .iter()
            .filter(|c| c.id == *id)
            .flat_map(|c| c.tabs.iter())
            .filter_map(|t| t.read(cx).table_target().map(|t| (t.schema().to_string(), t.name().to_string())))
            .collect();
        let (objects, favorites) = jnana_explorer::favorites_first(*id, snapshot.objects.clone(), cx);
        let conn_name: SharedString = names.get(id).cloned().unwrap_or_default().into();
        for (ix, obj) in objects.iter().enumerate() {
            let key = format!("table:{id}:{}.{}", obj.schema, obj.name);
            items.push(Item {
                qualified: Some(format!("{}.{}", obj.schema, obj.name).into()),
                detail: obj.schema.clone().into(),
                meta: table_meta(obj.kind, obj.row_estimate).into(),
                connection: Some(*id),
                conn_name: conn_name.clone(),
                icon: AppIcon::for_object(obj.kind),
                open: open_tables.contains(&(obj.schema.clone(), obj.name.clone())),
                favorite: ix < favorites,
                used: used(&key),
                rank: (conn_rank * 1_000_000 + ix) as u32,
                target: Target::Table {
                    connection: *id,
                    schema: obj.schema.clone().into(),
                    name: obj.name.clone().into(),
                    object: obj.kind,
                    rows: obj.row_estimate,
                    size: obj.size_bytes,
                },
                ..base(Kind::Table, key, obj.name.clone())
            });
        }
    }

    // Recent queries: the newest run of each statement.
    let history = jnana_connections::StatementLog::global(cx).read(cx).history();
    let entries = history.map(|h| h.recent(None, HISTORY_READ)).unwrap_or_default();
    let local_now = chrono::Local::now();
    let mut seen = HashSet::new();
    for entry in entries {
        if seen.len() >= QUERIES {
            break;
        }
        let line = one_line(&entry.sql);
        if line.is_empty() || !seen.insert((entry.connection, line.clone())) {
            continue;
        }
        let key = format!("query:{}:{}", entry.connection, line.chars().take(160).collect::<String>());
        let conn_name: SharedString = names.get(&entry.connection).cloned().unwrap_or_else(|| "—".into()).into();
        let file = entry.file.as_ref().map(|path| QueryFile { path: path.clone(), exists: path.is_file() });
        items.push(Item {
            sub: query_sub(&entry).into(),
            file_note: file.as_ref().map(file_note).unwrap_or_default().into(),
            bad: !entry.ok,
            meta: ran_at(entry.at, local_now).into(),
            connection: Some(entry.connection),
            conn_name,
            mono: true,
            icon: AppIcon::History,
            used: used(&key),
            rank: seen.len() as u32,
            day: day_of(entry.at, local_now),
            target: Target::Query {
                connection: entry.connection,
                sql: entry.sql.clone().into(),
                at: entry.at,
                elapsed: entry.elapsed,
                summary: entry.summary.clone().into(),
                ok: entry.ok,
                file,
            },
            ..base(Kind::Query, key, line)
        });
    }

    // Scratch files (the folder holds a handful: read here, not walked).
    items.extend(scratch_items(open, &names, memory, now, cx));
    items
}

/// Each scratch file: its connection's ("shop scratch"), or one kept from a
/// deleted connection, which opens on the connection in front.
fn scratch_items(open: &OpenTabs, names: &HashMap<Uuid, String>, memory: &Memory, now: i64, cx: &App) -> Vec<Item> {
    let mut files = crate::scratch::list(cx);
    files.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.path.cmp(&b.path)));
    files
        .into_iter()
        .enumerate()
        .filter_map(|(rank, f)| {
            let (label, connection, conn_name) = match f.connection {
                Some(id) => {
                    let name = names.get(&id)?.clone();
                    (crate::scratch::title(&name), id, name)
                }
                None => (f.kept_title(), open.active?, String::new()),
            };
            let key = format!("scratch:{}", f.path.display());
            Some(Item {
                meta: f.modified.map(|m| ago(now - m)).unwrap_or_default().into(),
                connection: f.connection,
                conn_name: conn_name.into(),
                icon: AppIcon::Scratch,
                used: memory.get(&key).map(|u| u.last),
                rank: rank as u32,
                target: Target::File { path: f.path, connection },
                ..base(Kind::Scratch, key, label)
            })
        })
        .collect()
}

/// Every saved connection's display name.
pub fn connection_names(cx: &App) -> HashMap<Uuid, String> {
    ConnectionRegistry::global(cx).read(cx).profiles().iter().map(|p| (p.id, p.display_name())).collect()
}

/// An item with only its kind, key and label set.
fn base(kind: Kind, key: String, label: impl Into<SharedString>) -> Item {
    Item {
        kind,
        key,
        label: label.into(),
        qualified: None,
        detail: SharedString::default(),
        sub: SharedString::default(),
        bad: false,
        file_note: SharedString::default(),
        meta: SharedString::default(),
        connection: None,
        conn_name: SharedString::default(),
        env: None,
        mono: false,
        icon: AppIcon::Query,
        open: false,
        current: false,
        previous: false,
        favorite: false,
        used: None,
        rank: 0,
        day: 0,
        target: Target::Command(0),
    }
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

/// One connection's script folders, its Jnana folder first.
pub struct FileRoot {
    pub connection: Uuid,
    pub folders: Vec<PathBuf>,
}

/// One `.sql` file found.
#[derive(Clone, Debug, PartialEq)]
pub struct FileEntry {
    pub path: PathBuf,
    pub connection: Uuid,
    /// In the connection's Jnana folder (not a folder the user added).
    pub jnana: bool,
    /// Last modified, unix seconds.
    pub modified: Option<i64>,
}

/// Every saved connection's folders, the open ones (front first) first.
pub fn file_roots(open: &OpenTabs, cx: &App) -> Vec<FileRoot> {
    let mut ids = open.order();
    for p in ConnectionRegistry::global(cx).read(cx).profiles() {
        if !ids.contains(&p.id) {
            ids.push(p.id);
        }
    }
    ids.into_iter().map(|id| FileRoot { connection: id, folders: crate::scripts::folders(id, cx) }).collect()
}

/// Walks the folders for `.sql` files (hidden folders skipped, at most
/// [`FILES`]); a path listed under two connections stays with the first.
/// Blocking: run it on a background thread.
pub fn walk(roots: Vec<FileRoot>) -> Vec<FileEntry> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for root in roots {
        for (fi, folder) in root.folders.iter().enumerate() {
            let mut stack = vec![folder.clone()];
            while let Some(dir) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for entry in entries.flatten() {
                    let path = entry.path();
                    let hidden = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'));
                    if hidden {
                        continue;
                    }
                    let Ok(meta) = entry.metadata() else { continue };
                    if meta.is_dir() {
                        stack.push(path);
                    } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sql")) && seen.insert(path.clone()) {
                        let modified =
                            meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
                        out.push(FileEntry { path, connection: root.connection, jnana: fi == 0, modified });
                        if out.len() >= FILES {
                            return out;
                        }
                    }
                }
            }
        }
    }
    out
}

/// The palette items for the files found, newest first.
pub fn file_items(files: &[FileEntry], names: &HashMap<Uuid, String>, memory: &Memory, now: i64) -> Vec<Item> {
    let mut sorted: Vec<&FileEntry> = files.iter().collect();
    sorted.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.path.cmp(&b.path)));
    sorted
        .into_iter()
        .enumerate()
        .map(|(rank, f)| {
            let key = format!("file:{}", f.path.display());
            let name = f.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            Item {
                detail: folder_label(f).into(),
                meta: f.modified.map(|m| ago(now - m)).unwrap_or_default().into(),
                connection: Some(f.connection),
                conn_name: names.get(&f.connection).cloned().unwrap_or_default().into(),
                icon: AppIcon::Scripts,
                used: memory.get(&key).map(|u| u.last),
                rank: rank as u32,
                target: Target::File { path: f.path.clone(), connection: f.connection },
                ..base(Kind::File, key, name)
            }
        })
        .collect()
}

/// Where a file is, in the row's words: "Jnana folder", or the folder's name.
fn folder_label(f: &FileEntry) -> String {
    if f.jnana {
        return "Jnana folder".into();
    }
    f.path.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_as_the_rows_say_them() {
        assert_eq!(ago(30), "just now");
        assert_eq!(ago(12 * 60), "12 min ago");
        assert_eq!(ago(3 * 3_600 + 5), "3 h ago");
        assert_eq!(ago(30 * 3_600), "yesterday");
        assert_eq!(ago(3 * 86_400), "3 days ago");
        assert_eq!(ago(9 * 86_400), "last week");
        assert_eq!(ago(40 * 86_400), "last month");
        use chrono::TimeZone as _;
        let now = chrono::Local.with_ymd_and_hms(2026, 12, 4, 11, 0, 0).unwrap();
        assert_eq!(ran_at(now - chrono::Duration::minutes(12), now), "12 min ago");
        assert_eq!(ran_at(chrono::Local.with_ymd_and_hms(2026, 12, 3, 16, 40, 0).unwrap(), now), "16:40");
        assert_eq!(ran_at(chrono::Local.with_ymd_and_hms(2026, 11, 30, 9, 0, 0).unwrap(), now), "Monday");
        assert_eq!(ran_at(chrono::Local.with_ymd_and_hms(2026, 3, 3, 9, 0, 0).unwrap(), now), "Mar 3");
        assert_eq!(day_of(chrono::Local.with_ymd_and_hms(2026, 12, 3, 23, 0, 0).unwrap(), now), 1);
    }

    #[test]
    fn a_query_s_file_is_named_by_its_folder_or_as_gone() {
        let path = std::path::Path::new("scripts").join("reports").join("monthly.sql");
        assert_eq!(file_note(&QueryFile { path: path.clone(), exists: true }), "reports/monthly.sql");
        assert_eq!(file_note(&QueryFile { path, exists: false }), "monthly.sql — moved or deleted");
    }

    #[test]
    fn a_statement_is_found_where_it_still_is_in_its_file() {
        let text = "-- monthly\nSELECT 1;\n\nSELECT date_trunc('month', settled_at)\nFROM settlement_batch;\n";
        let sql = "SELECT date_trunc('month', settled_at)\nFROM settlement_batch;";
        let range = find_statement(text, sql).unwrap();
        assert_eq!(&text[range.clone()], sql);
        assert_eq!(line_of(text, range.start), 4);
        // Run without its semicolon, or with one the file doesn't have.
        assert_eq!(find_statement(text, "SELECT 1").map(|r| line_of(text, r.start)), Some(2));
        assert_eq!(find_statement("SELECT 2\n", "SELECT 2;").map(|r| r.start), Some(0));
        assert_eq!(find_statement(text, "SELECT 3;"), None, "edited away");
        assert_eq!(find_statement(text, "  "), None);
    }

    #[test]
    fn rows_describe_tables_and_queries() {
        assert_eq!(table_meta(ObjectKind::Table, Some(0)), "empty");
        assert_eq!(table_meta(ObjectKind::Table, Some(200_000)), "≈ 200k");
        assert_eq!(table_meta(ObjectKind::Table, None), "");
        assert_eq!(table_meta(ObjectKind::View, Some(5)), "view");
        assert_eq!(one_line("SELECT a,\n       b\n  FROM t;"), "SELECT a, b FROM t;");
    }

    #[test]
    fn files_are_found_once_newest_first() {
        let dir = std::env::temp_dir().join(format!("jnana-palette-{}", Uuid::new_v4()));
        let sub = dir.join("nested");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        std::fs::write(dir.join("a.sql"), "SELECT 1;").unwrap();
        std::fs::write(sub.join("b.SQL"), "SELECT 2;").unwrap();
        std::fs::write(dir.join(".hidden").join("c.sql"), "").unwrap();
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let found = walk(vec![
            FileRoot { connection: a, folders: vec![dir.clone()] },
            FileRoot { connection: b, folders: vec![sub.clone()] },
        ]);
        let mut names: Vec<String> = found.iter().map(|f| f.path.file_name().unwrap().to_string_lossy().to_string()).collect();
        names.sort();
        assert_eq!(names, vec!["a.sql", "b.SQL"], "hidden folders and other files are skipped");
        assert!(found.iter().all(|f| f.connection == a && f.jnana), "a path stays with the first connection");
        let items = file_items(&found, &HashMap::from([(a, "shop".to_string())]), &Memory::default(), 0);
        assert_eq!(items[0].detail, "Jnana folder");
        assert_eq!(items[0].conn_name, "shop");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
