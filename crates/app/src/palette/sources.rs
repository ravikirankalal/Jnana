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
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use gpui_kit::{App, Entity, EntityId, SharedString};
use jnana_connections::{ConnStatus, ConnectionRegistry, SchemaCatalog};
use jnana_db::{History, MetaPriority, ObjectKind, QueryKey, QuerySummary, RunFilter, RunRecord, RunSource, fmt};
use jnana_query::QueryTab;
use jnana_ui::AppIcon;
use uuid::Uuid;

use super::commands::PaletteCommand;
use super::conns::{ConnGroup, ConnInfo, ConnState, Sign};
use super::index::{InTab, Item, Kind, QueryFile, QueryInfo, Target};
use super::memory::Memory;
use super::qnames::{self, Above, NamedBy, QName};

/// Recent queries read when the palette opens (the newest, one per query):
/// as many as a scope lists. Typing searches History for more.
pub const QUERIES: usize = 200;
/// Queries a typed search adds at most.
pub const SEARCHED: usize = 200;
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
/// "16:40" yesterday, else the date as History writes dates ("2 Dec").
pub fn ran_at(at: chrono::DateTime<chrono::Local>, now: chrono::DateTime<chrono::Local>) -> String {
    match day_of(at, now) {
        0 => ago((now - at).num_seconds()),
        1 => at.format("%H:%M").to_string(),
        _ => short_date(at, now),
    }
}

/// A date as History writes dates: "2 Dec", with the year when it is not
/// this year's ("2 Dec 2025").
pub fn short_date(at: chrono::DateTime<chrono::Local>, now: chrono::DateTime<chrono::Local>) -> String {
    use chrono::Datelike as _;
    if at.year() == now.year() { at.format("%-d %b").to_string() } else { at.format("%-d %b %Y").to_string() }
}

/// The day a run was on, for the preview: "Today", "Yesterday" or "2 Dec".
pub fn day_label(at: chrono::DateTime<chrono::Local>, now: chrono::DateTime<chrono::Local>) -> String {
    match day_of(at, now) {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => short_date(at, now),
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

/// A recent query's second line: its last run's "6 rows · 84 ms", or
/// "failed: <error>"; with more than one run kept, "48 runs" first.
pub fn query_sub(ok: bool, summary: &str, elapsed: Duration, runs: u64) -> String {
    let last = if ok {
        format!("{summary} · {}", fmt::duration(elapsed))
    } else {
        format!("failed: {}", summary.lines().next().unwrap_or_default())
    };
    if runs > 1 { format!("{} runs · {last}", fmt::count(runs)) } else { last }
}

/// An imported query's second line (phase 11f: never where it came from):
/// "A statement from refund_audit.sql, line 12, not run yet", or "Not run
/// yet" when its script isn't known.
pub fn not_run_yet(imported: Option<&jnana_db::history::ImportedFrom>) -> String {
    let file = imported.and_then(|i| i.path.as_ref()).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
    match (file, imported.and_then(|i| i.line)) {
        (Some(file), Some(line)) => format!("A statement from {file}, line {line}, not run yet"),
        (Some(file), None) => format!("A statement from {file}, not run yet"),
        _ => "Not run yet".into(),
    }
}

// ---------------------------------------------------------------------------
// Recent queries
// ---------------------------------------------------------------------------

/// One query from History, with what its row needs of its runs.
#[derive(Clone, Debug)]
pub struct RecentQuery {
    pub summary: QuerySummary,
    /// The last run (its outcome and time), when History still has it.
    pub last: Option<RunRecord>,
    /// Its latest runs, newest first: time and whether each worked (the
    /// run strip).
    pub ticks: Vec<(Duration, bool)>,
    /// The distinct names its runs read carried ("5, under 2 names").
    pub run_names: usize,
    /// The file it opens in: that of the newest run not started from the
    /// palette (a palette run goes back to the query's own file, so it
    /// doesn't move the query away from it).
    pub file: Option<PathBuf>,
}

/// Runs read per query to find its file past runs from the palette (and
/// drawn in its run strip).
const RUNS_READ: usize = 12;

/// The file a query opens in, from its runs (newest first): the newest
/// run not from the palette, when it ran from a file.
pub fn file_of(runs: &[RunRecord]) -> Option<PathBuf> {
    runs.iter().find(|r| r.source != RunSource::Palette).and_then(|r| r.source.path()).map(Path::to_path_buf)
}

/// Adds what each query's row needs of its runs.
fn with_runs(history: &History, summaries: Vec<QuerySummary>) -> Vec<RecentQuery> {
    summaries
        .into_iter()
        .map(|summary| {
            let runs = history.runs(summary.key, &RunFilter::default(), None, RUNS_READ).map(|p| p.runs).unwrap_or_default();
            let ticks = runs.iter().map(|r| (r.elapsed, r.ok)).collect();
            let run_names = runs.iter().filter_map(|r| r.name.as_deref()).collect::<HashSet<&str>>().len();
            RecentQuery { file: file_of(&runs), last: runs.into_iter().next(), ticks, run_names, summary }
        })
        .collect()
}

/// The queries run last, newest first (one per query).
pub fn recent_queries(history: &History, limit: usize) -> Vec<RecentQuery> {
    match history.recent_queries(None, limit) {
        Ok(summaries) => with_runs(history, summaries),
        Err(e) => {
            log::warn!("palette: recent queries: {e:#}");
            Vec::new()
        }
    }
}

/// The queries whose text holds every word of `text`, newest first.
pub fn search_queries(history: &History, text: &str, limit: usize) -> Vec<RecentQuery> {
    match history.search_queries(text, None, limit) {
        Ok(summaries) => with_runs(history, summaries),
        Err(e) => {
            log::warn!("palette: query search: {e:#}");
            Vec::new()
        }
    }
}

/// Adds `more` to `queries`, skipping queries already there; keeps them
/// newest first.
pub fn merge_queries(queries: &mut Vec<RecentQuery>, more: Vec<RecentQuery>) -> bool {
    let known: HashSet<QueryKey> = queries.iter().map(|q| q.summary.key).collect();
    let before = queries.len();
    queries.extend(more.into_iter().filter(|q| !known.contains(&q.summary.key)));
    if queries.len() == before {
        return false;
    }
    queries.sort_by(|a, b| b.summary.last_run.cmp(&a.summary.last_run));
    true
}

/// Where a query's statement is in its file, once the file was read: its
/// first line and the comment above it.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub line: usize,
    pub above: Above,
}

/// Queries' statements in their files, by file and SQL: `None` when the
/// statement was edited away since it ran.
pub type Spots = HashMap<(PathBuf, SharedString), Option<Spot>>;

/// Where `sql` is in `text`, with the comment above it.
pub fn spot_in(text: &str, sql: &str, engine: jnana_db::Engine) -> Option<Spot> {
    let range = find_statement(text, sql)?;
    Some(Spot { line: line_of(text, range.start), above: qnames::above(text, range.start, engine) })
}

/// The engine a connection runs (Postgres when it is gone), for reading
/// its statements.
pub fn engine_of(connection: Uuid, cx: &App) -> jnana_db::Engine {
    ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.engine).unwrap_or(jnana_db::Engine::Postgres)
}

/// A statement in an open query tab (phase 12: Queries lists these first).
#[derive(Clone, Debug)]
pub struct TabStatement {
    pub tab: EntityId,
    pub connection: Uuid,
    pub engine: jnana_db::Engine,
    pub key: QueryKey,
    pub start: usize,
    pub line: usize,
    pub sql: String,
    pub above: Above,
    pub current: bool,
    pub file: Option<PathBuf>,
    /// The tab's title ("Query 2"), for where it lives.
    pub title: String,
    /// The file as people know it ("month_end.sql", "shop scratch"):
    /// never a scratch file's id.
    pub file_label: Option<String>,
    /// The tab shows its connection's scratch file.
    pub scratch: bool,
}

/// A file as rows and previews name it: a scratch file by its connection
/// ("shop scratch", never the id it is stored under), else its name.
pub fn file_label(path: &Path, scratch_dir: &Path, names: &HashMap<Uuid, String>) -> String {
    if let Some(id) = scratch_id(path, scratch_dir) {
        return match names.get(&id) {
            Some(name) => crate::scratch::title(name),
            None => "Scratch file".into(),
        };
    }
    path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// The connection whose scratch file `path` is (stored as `<id>.sql` in
/// the scratch folder).
fn scratch_id(path: &Path, scratch_dir: &Path) -> Option<Uuid> {
    if path.parent()? != scratch_dir || path.extension()? != "sql" {
        return None;
    }
    Uuid::parse_str(path.file_stem()?.to_str()?).ok()
}

/// Statements read per tab at most, and the text read of a tab.
const TAB_STATEMENTS: usize = 200;
const TAB_TEXT: usize = 256 * 1024;

/// Every statement of every open query tab (not table tabs), the tab in
/// front first.
pub fn tab_statements(open: &OpenTabs, cx: &App) -> Vec<TabStatement> {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let current = open.current_tab();
    let scratch_dir = crate::scratch::dir(cx);
    let names = connection_names(cx);
    let mut out = Vec::new();
    for id in open.order() {
        let Some(conn) = open.connections.iter().find(|c| c.id == id) else { continue };
        let Some(engine) = registry.profile(id).map(|p| p.engine) else { continue };
        for tab in &conn.tabs {
            let t = tab.read(cx);
            if t.is_table_tab() {
                continue;
            }
            let text = t.sql(cx);
            if text.len() > TAB_TEXT {
                continue;
            }
            let (title, file) = (t.title().to_string(), t.file_path().map(Path::to_path_buf));
            let scratch = t.is_scratch() || file.as_deref().is_some_and(|f| scratch_id(f, &scratch_dir).is_some());
            let label = file.as_deref().map(|f| file_label(f, &scratch_dir, &names));
            // A scratch tab is its connection's scratch, whatever its title.
            let title = match (scratch, names.get(&id)) {
                (true, Some(name)) => crate::scratch::title(name),
                _ => title,
            };
            for range in jnana_db::sql::split_with_ranges(&text, engine).into_iter().take(TAB_STATEMENTS) {
                let sql = text[range.clone()].to_string();
                out.push(TabStatement {
                    tab: tab.entity_id(),
                    connection: id,
                    engine,
                    key: QueryKey::of(id, engine, &sql),
                    start: range.start,
                    line: line_of(&text, range.start),
                    above: qnames::above(&text, range.start, engine),
                    sql,
                    current: Some(tab.entity_id()) == current,
                    file: file.clone(),
                    title: title.clone(),
                    file_label: label.clone(),
                    scratch,
                });
            }
        }
    }
    out
}

/// Where a query in a tab lives, as its row says it: "this tab",
/// "month_end.sql:12", or the tab's title ("shop scratch", "Query 2").
pub fn tab_place(s: &TabStatement) -> String {
    if s.current {
        return "this tab".into();
    }
    match s.file_label.as_ref().filter(|_| !s.scratch) {
        Some(name) => format!("{name}:{}", s.line),
        None => s.title.clone(),
    }
}

/// Where a query from History lives when no open tab has it: its file at
/// the line, the terminal it ran in, or when it ran.
pub fn history_place(
    file: Option<&QueryFile>,
    label: Option<&str>,
    spot: Option<&Spot>,
    last: Option<&RunRecord>,
    at: chrono::DateTime<chrono::Local>,
    now: chrono::DateTime<chrono::Local>,
) -> String {
    let time = match day_of(at, now) {
        0 => at.format("%H:%M").to_string(),
        1 => "yesterday".into(),
        _ => short_date(at, now),
    };
    if let Some(f) = file.filter(|f| f.exists) {
        let name = match label {
            Some(label) => label.to_string(),
            None => f.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
        };
        return match spot {
            Some(s) => format!("{name}:{}", s.line),
            None => name,
        };
    }
    match last.map(|r| &r.source) {
        Some(RunSource::Terminal { title }) => format!("{title}, {time}"),
        _ => time,
    }
}

/// The name a query has: written above it where it lives (its tab, its
/// file), else the one History keeps; another comment above is kept as
/// the user's ("Your comment: …").
fn name_of(above: Option<&Above>, kept: Option<QName>) -> (Option<QName>, Option<SharedString>) {
    match above {
        Some(Above::Jnana(name)) => {
            // The same name History has: who wrote it and what it was.
            let q = match kept {
                Some(k) if k.name.as_ref() == name => k,
                Some(k) => QName { name: name.clone().into(), by: NamedBy::User, was: None, why: k.why },
                None => QName::new(name.clone(), NamedBy::Jnana),
            };
            (Some(q), None)
        }
        Some(Above::Other(text)) if !text.is_empty() => (None, Some(text.clone().into())),
        _ => (kept, None),
    }
}

/// The palette items for queries: those in History, one per query, and the
/// named statements of open tabs History hasn't seen run (phase 12). A
/// query in an open tab goes there (`Target::Query::tab`).
pub fn query_items(
    queries: &[RecentQuery],
    statements: &[TabStatement],
    spots: &Spots,
    scratch_dir: &Path,
    names: &HashMap<Uuid, String>,
    memory: &Memory,
) -> Vec<Item> {
    let local_now = chrono::Local::now();
    let by_key: HashMap<QueryKey, &TabStatement> = {
        // The tab in front wins when two tabs hold the same query.
        let mut map = HashMap::new();
        for s in statements.iter().rev() {
            map.insert(s.key, s);
        }
        map
    };
    let registry_engine = |s: &TabStatement| s.engine;
    let mut items: Vec<Item> = queries
        .iter()
        .enumerate()
        .filter_map(|(rank, q)| {
            let s = &q.summary;
            let line = one_line(&s.text);
            if line.is_empty() {
                return None;
            }
            let key = format!("query:{}", s.key.to_hex());
            let conn_name: SharedString = names.get(&s.connection).cloned().unwrap_or_else(|| "—".into()).into();
            let file = q.file.as_ref().map(|path| QueryFile { path: path.clone(), exists: path.is_file() });
            let (elapsed, summary) = match &q.last {
                Some(run) => (run.elapsed, run.summary.clone()),
                None => (Duration::ZERO, String::new()),
            };
            // Imported only (phase 11d): where it came from, not "0 runs".
            let sub = match (&s.imported, s.run_count) {
                (imported, 0) => not_run_yet(imported.as_ref()),
                _ => query_sub(s.last_ok, &summary, elapsed, s.run_count),
            };
            let tab = by_key.get(&s.key).copied();
            let spot = file
                .as_ref()
                .filter(|f| f.exists)
                .and_then(|f| spots.get(&(f.path.clone(), SharedString::from(s.text.clone()))))
                .and_then(Option::as_ref);
            let above = tab.map(|t| &t.above).or(spot.map(|s| &s.above));
            let (name, comment) = name_of(above, qnames::summary_name(s, q.last.as_ref()));
            let shown_file = file.as_ref().map(|f| file_label(&f.path, scratch_dir, names));
            let place = match tab {
                Some(t) => tab_place(t),
                None => history_place(file.as_ref(), shown_file.as_deref(), spot, q.last.as_ref(), s.last_run, local_now),
            };
            let write = q.last.as_ref().and_then(|r| r.class).is_some_and(|c| c.writes());
            let label: SharedString = name.as_ref().map(|n| n.name.clone()).unwrap_or_else(|| line.clone().into());
            Some(Item {
                sub: sub.into(),
                file_note: match (&file, &shown_file) {
                    (Some(f), Some(l)) if scratch_id(&f.path, scratch_dir).is_some() => l.clone(),
                    (Some(f), _) => file_note(f),
                    _ => String::new(),
                }
                .into(),
                bad: !s.last_ok && s.run_count > 0,
                meta: ran_at(s.last_run, local_now).into(),
                connection: Some(s.connection),
                conn_name,
                mono: name.is_none(),
                icon: AppIcon::History,
                used: memory.get(&key).map(|u| u.last),
                rank: rank as u32,
                q: Some(Box::new(QueryInfo {
                    name,
                    comment,
                    place: place.into(),
                    write,
                    ticks: q.ticks.clone(),
                    run_names: q.run_names,
                    file_label: tab.and_then(|t| t.file_label.clone()).or(shown_file.clone()).unwrap_or_default().into(),
                    open: tab.is_some(),
                    day: day_label(s.last_run, local_now).into(),
                    // Jnana's own reads come from Activity, never History.
                    by_jnana: false,
                    engine: tab.map(registry_engine),
                    tables: tables_text(&s.text).into(),
                })),
                target: Target::Query {
                    connection: s.connection,
                    key: s.key,
                    sql: s.text.clone().into(),
                    at: s.last_run,
                    elapsed,
                    summary: summary.into(),
                    ok: s.last_ok,
                    runs: s.run_count,
                    file,
                    tab: tab.map(in_tab),
                },
                ..base(Kind::Query, key, label)
            })
        })
        .collect();
    // Named statements in open tabs that History hasn't seen run: listed
    // first, where they live.
    let known: HashSet<QueryKey> = queries.iter().map(|q| q.summary.key).collect();
    let mut seen: HashSet<QueryKey> = HashSet::new();
    for st in statements {
        let Above::Jnana(name) = &st.above else { continue };
        if known.contains(&st.key) || !seen.insert(st.key) {
            continue;
        }
        let key = format!("query:{}", st.key.to_hex());
        let rank = items.len() as u32;
        items.push(Item {
            sub: "Not run yet".into(),
            connection: Some(st.connection),
            conn_name: names.get(&st.connection).cloned().unwrap_or_default().into(),
            icon: AppIcon::Query,
            used: memory.get(&key).map(|u| u.last),
            rank,
            q: Some(Box::new(QueryInfo {
                name: Some(QName::new(name.clone(), NamedBy::Jnana)),
                place: tab_place(st).into(),
                write: jnana_db::safety::classify(&st.sql, st.engine).writes(),
                file_label: st.file_label.clone().unwrap_or_default().into(),
                open: true,
                day: "Today".into(),
                engine: Some(st.engine),
                tables: tables_text(&st.sql).into(),
                ..Default::default()
            })),
            target: Target::Query {
                connection: st.connection,
                key: st.key,
                sql: st.sql.clone().into(),
                at: local_now,
                elapsed: Duration::ZERO,
                summary: SharedString::default(),
                ok: true,
                runs: 0,
                file: None,
                tab: Some(in_tab(st)),
            },
            ..base(Kind::Query, key, name.clone())
        });
    }
    items
}

/// What a folded row of Jnana's own reads is called (boards RowAnatomy,
/// Activity).
pub const JNANA_READS: &str = "Jnana read the catalog";

/// Statements of the Activity log read for Jnana's own reads at most.
const LOG_READ: usize = 2_000;

/// Jnana's own reads on `connection` from the Activity log (History never
/// records them, HLD D14): one row per statement, its runs folded in as
/// Activity folds them, named "Jnana read the catalog". Shown only while
/// "Show Jnana's reads" is on.
pub fn jnana_read_items(entries: &[jnana_db::ActivityEntry], connection: Option<Uuid>, conn_name: &str) -> Vec<Item> {
    let Some(connection) = connection else { return Vec::new() };
    let local_now = chrono::Local::now();
    // Newest first, as Activity builds its rows.
    let mine: Vec<jnana_db::ActivityEntry> = entries
        .iter()
        .rev()
        .filter(|e| e.origin == jnana_db::Origin::Internal && e.connection_id == Some(connection) && !e.sql.trim().is_empty())
        .cloned()
        .collect();
    jnana_activity::groups::build(&mine, true, "")
        .into_iter()
        .filter_map(|row| match row {
            jnana_activity::groups::Row::Query(g) => Some(g),
            jnana_activity::groups::Row::JnanaReads(_) => None,
        })
        .enumerate()
        .map(|(rank, g)| {
            let latest = g.latest().clone();
            let engine = latest.engine.unwrap_or(jnana_db::Engine::Postgres);
            let key = QueryKey::of(connection, engine, &latest.sql);
            let (ok, summary) = match &latest.status {
                Ok(s) => (true, s.clone()),
                Err(e) => (false, e.lines().next().unwrap_or_default().to_string()),
            };
            Item {
                connection: Some(connection),
                conn_name: conn_name.to_string().into(),
                icon: AppIcon::History,
                rank: 1_000_000 + rank as u32,
                q: Some(Box::new(QueryInfo {
                    name: Some(QName::new(JNANA_READS, NamedBy::Jnana)),
                    place: jnana_activity::groups::tables_label(&latest.sql).unwrap_or_default().into(),
                    ticks: g.entries.iter().map(|e| (e.elapsed, e.status.is_ok())).collect(),
                    day: day_label(latest.at, local_now).into(),
                    by_jnana: true,
                    engine: Some(engine),
                    tables: tables_text(&latest.sql).into(),
                    ..Default::default()
                })),
                target: Target::Query {
                    connection,
                    key,
                    sql: latest.sql.clone().into(),
                    at: latest.at,
                    elapsed: latest.elapsed,
                    summary: summary.into(),
                    ok,
                    runs: g.entries.len() as u64,
                    file: None,
                    tab: None,
                },
                ..base(Kind::Query, format!("jnana-read:{}", key.to_hex()), JNANA_READS)
            }
        })
        .collect()
}

/// Jnana's own reads on the connection in front, from the Activity log.
fn jnana_reads(open: &OpenTabs, names: &HashMap<Uuid, String>, cx: &App) -> Vec<Item> {
    let Some(active) = open.active else { return Vec::new() };
    let page = jnana_connections::StatementLog::global(cx).read(cx).read(0, usize::MAX);
    let skip = page.entries.len().saturating_sub(LOG_READ);
    jnana_read_items(&page.entries[skip..], Some(active), names.get(&active).map(String::as_str).unwrap_or_default())
}

/// Where a tab's statement is, for Enter. A scratch tab has no file to
/// name: the preview calls it a query tab.
fn in_tab(t: &TabStatement) -> InTab {
    InTab { id: t.tab, start: t.start, line: t.line, current: t.current, file: t.file.clone().filter(|_| !t.scratch) }
}

/// The tables a query names, for its preview: "refunds, customers".
pub fn tables_text(sql: &str) -> String {
    let mut names: Vec<String> = jnana_db::history::tables_used(sql).into_iter().map(|(_, t)| t).collect();
    names.truncate(6);
    names.join(", ")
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

/// The History the palette reads recent queries from (`None` when it
/// couldn't be opened).
pub fn history(cx: &App) -> Option<Arc<History>> {
    jnana_connections::StatementLog::global(cx).read(cx).history()
}

/// Everything but the files, which [`walk`] finds in the background.
/// `queries` are the recent queries read from History ([`recent_queries`]);
/// `spots` where those from a file are in it, once read.
pub fn gather(
    open: &OpenTabs,
    commands: &[PaletteCommand],
    queries: &[RecentQuery],
    spots: &Spots,
    memory: &Memory,
    now: i64,
    cx: &mut App,
) -> Vec<Item> {
    let mut items = Vec::new();
    let names = connection_names(cx);
    let used = |key: &str| memory.get(key).map(|u| u.last);
    let ago_used = |key: &str| used(key).map(|t| ago(now - t)).unwrap_or_default();

    // Actions.
    for (ix, c) in commands.iter().enumerate() {
        let key = format!("{}:{}", if c.pane { "pane" } else { "action" }, c.id);
        items.push(Item {
            meta: c.meta.clone(),
            keywords: c.keywords.into(),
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
            let (title, (icon, kind)) = {
                let t = tab.read(cx);
                let scratch = t.file_path().is_some_and(|path| path == crate::scratch::path(*id, cx));
                (t.title(), crate::workspace::query_tab_mark(*id, t, scratch, cx))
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
                icon,
                tab: Some(kind),
                current: is_current,
                previous: is_previous,
                used: used(&key),
                rank: visited_rank(tab_id),
                target: Target::Tab { id: tab_id, connection: *id },
                ..base(Kind::QueryTab, key, title)
            });
        }
    }

    // Connection tabs (the `@` scope); every connection, open, saved or
    // found, is listed once more in the `+` scope.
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
    items.extend(connection_items(open, memory, cx));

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
            .filter_map(|t| t.read(cx).home_target().map(|t| (t.schema().to_string(), t.name().to_string())))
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
                tab: Some(jnana_ui::TabKind::for_object(obj.kind)),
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

    // Recent queries: one per query, read from History when the palette
    // opened (and found by a search since).
    let statements = tab_statements(open, cx);
    items.extend(query_items(queries, &statements, spots, &crate::scratch::dir(cx), &names, memory));
    items.extend(jnana_reads(open, &names, cx));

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
                tab: Some(jnana_ui::TabKind::Scratch),
                used: memory.get(&key).map(|u| u.last),
                rank: rank as u32,
                target: Target::File { path: f.path, connection },
                ..base(Kind::Scratch, key, label)
            })
        })
        .collect()
}

/// Keeps only the tables, queries and files of the connection in front
/// (and those of no connection): another connection's would open it in a
/// new tab, which the palette doesn't offer yet. Tabs and connections, the
/// ways to switch, stay.
pub fn front_only(items: &mut Vec<Item>, front: Option<Uuid>) {
    items.retain(|i| match i.kind {
        Kind::Table | Kind::Query | Kind::File | Kind::Scratch => i.connection.is_none() || i.connection == front,
        Kind::Action | Kind::QueryTab | Kind::ConnTab | Kind::Conn => true,
    });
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
        keywords: SharedString::default(),
        connection: None,
        conn_name: SharedString::default(),
        env: None,
        mono: false,
        icon: AppIcon::Query,
        tab: None,
        open: false,
        current: false,
        previous: false,
        favorite: false,
        used: None,
        conn: None,
        q: None,
        rank: 0,
        target: Target::Command(0),
    }
}

// ---------------------------------------------------------------------------
// Connections (the `+` scope)
// ---------------------------------------------------------------------------

/// The palette's copy of a sign-in result.
pub fn sign_of(sign: jnana_connections::SignIn) -> Sign {
    use jnana_connections::SignIn as S;
    match sign {
        S::Untried => Sign::Untried,
        S::Trying => Sign::Trying,
        S::Ok { user, server } => Sign::Ok { user, server },
        S::NoPassword => Sign::NoPassword,
        S::Refused { message, server } => Sign::Refused { message, server },
        S::Unreachable { message } => Sign::Unreachable { message },
        S::NeedsYou { what } => Sign::NeedsYou { what },
    }
}

fn unix(t: std::time::SystemTime) -> Option<i64> {
    t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
}

/// Every connection: those with a tab open (Open) and the others, each in
/// its group, with their status from the registry and `Discovery`. Found
/// ones are told apart only for how a sign-in reads; where one came from is
/// never shown (phase 11f).
pub fn connection_items(open: &OpenTabs, memory: &Memory, cx: &App) -> Vec<Item> {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let discovery = jnana_connections::Discovery::try_global(cx).map(|d| d.read(cx));
    // How recently each open connection was in front: the latest visit to
    // any of its query tabs (the one in front counts as the latest).
    let tab_conn: HashMap<EntityId, Uuid> =
        open.connections.iter().flat_map(|c| c.tabs.iter().map(move |t| (t.entity_id(), c.id))).collect();
    let mut visits: Vec<Uuid> = Vec::new();
    for id in open.active.into_iter().chain(open.visited.iter().rev().filter_map(|t| tab_conn.get(t).copied())) {
        if !visits.contains(&id) {
            visits.push(id);
        }
    }
    let previous = visits.iter().copied().find(|id| Some(*id) != open.active && open.is_open(*id));
    let mut items = Vec::new();
    for p in registry.profiles() {
        let id = p.id;
        let is_open = open.is_open(id);
        let group = if is_open {
            ConnGroup::Open
        } else if p.origin.is_some() {
            ConnGroup::Found
        } else {
            ConnGroup::Saved
        };
        let state = if is_open {
            match registry.status(id) {
                ConnStatus::Connected if registry.tunnel_silent(id) => ConnState::NotAnswering,
                ConnStatus::Connected => ConnState::Connected,
                ConnStatus::Connecting => ConnState::Connecting,
                ConnStatus::Failed(why) => ConnState::Failed(why),
                ConnStatus::Idle => ConnState::Connecting,
            }
        } else {
            ConnState::Sign(discovery.map(|d| sign_of(d.sign_in(id))).unwrap_or(Sign::Untried))
        };
        let key = format!("conn:{id}");
        let visit = visits.iter().position(|v| *v == id).map(|p| p as u32).unwrap_or(u32::MAX);
        let address = p.target();
        items.push(Item {
            detail: address.clone().into(),
            env: p.environment,
            icon: AppIcon::Database,
            current: is_open && open.active == Some(id),
            previous: previous == Some(id),
            used: memory.get(&key).map(|u| u.last),
            keywords: format!("{} {}", p.engine.label(), p.host).into(),
            conn: Some(ConnInfo {
                group,
                engine: p.engine,
                mark: p.mark(),
                address: address.into(),
                state,
                fresh: discovery.is_some_and(|d| d.is_fresh(id)),
                visit,
                tried_at: p.origin.as_ref().and_then(|o| o.last_sign_in.as_ref()).and_then(|(_, at)| unix(*at)),
                folder: p.group.clone(),
                last_used: p.last_used.and_then(unix),
                earlier: !is_open && discovery.is_some_and(|d| !d.tried_this_run(id)),
                not_answering: !is_open && discovery.is_some_and(|d| d.reach(id).is_not_answering()),
                // As the Connections page names it (phase 15f).
                twins: jnana_explorer::twins::twins_of(id, cx).menu_twins().into_iter().map(|t| (t.id, t.name.clone())).collect(),
            }),
            target: Target::Connection(id),
            ..base(Kind::Conn, key, p.display_name())
        });
    }
    items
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
    ids.into_iter().map(|id| FileRoot { connection: id, folders: crate::scripts::readable_folders(id, cx) }).collect()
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
                tab: Some(jnana_ui::TabKind::File),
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
        // Dates read as History writes them ("2 Dec"), never "Wed Dec 2".
        assert_eq!(ran_at(chrono::Local.with_ymd_and_hms(2026, 11, 30, 9, 0, 0).unwrap(), now), "30 Nov");
        assert_eq!(ran_at(chrono::Local.with_ymd_and_hms(2026, 12, 2, 9, 0, 0).unwrap(), now), "2 Dec");
        assert_eq!(ran_at(chrono::Local.with_ymd_and_hms(2026, 3, 3, 9, 0, 0).unwrap(), now), "3 Mar");
        assert_eq!(ran_at(chrono::Local.with_ymd_and_hms(2025, 12, 2, 9, 0, 0).unwrap(), now), "2 Dec 2025");
        assert_eq!(day_label(now - chrono::Duration::hours(1), now), "Today");
        assert_eq!(day_label(chrono::Local.with_ymd_and_hms(2026, 12, 3, 9, 0, 0).unwrap(), now), "Yesterday");
        assert_eq!(day_label(chrono::Local.with_ymd_and_hms(2026, 12, 2, 9, 0, 0).unwrap(), now), "2 Dec");
        assert_eq!(day_of(chrono::Local.with_ymd_and_hms(2026, 12, 3, 23, 0, 0).unwrap(), now), 1);
    }

    #[test]
    fn a_recent_query_reads_as_its_last_run_and_its_run_count() {
        let ms = std::time::Duration::from_millis(84);
        assert_eq!(query_sub(true, "6 rows", ms, 1), "6 rows · 84.0 ms");
        assert_eq!(query_sub(true, "6 rows", ms, 48), "48 runs · 6 rows · 84.0 ms");
        assert_eq!(query_sub(false, "relation \"x\" does not exist\nLINE 1", ms, 1), "failed: relation \"x\" does not exist");
        assert_eq!(not_run_yet(None), "Not run yet");
        let imported = jnana_db::history::ImportedFrom {
            from: "DBeaver".into(),
            path: Some("/home/u/.local/share/DBeaverData/Scripts/refund_audit.sql".into()),
            line: Some(12),
            at: chrono::Local::now(),
        };
        assert_eq!(not_run_yet(Some(&imported)), "A statement from refund_audit.sql, line 12, not run yet", "board ConnNoSource: no DBeaver");
    }

    fn run(id: i64, source: RunSource) -> RunRecord {
        RunRecord {
            id: jnana_db::HistoryRunId(id),
            query: QueryKey([0; 16]),
            connection: Uuid::nil(),
            at: chrono::Local::now(),
            source,
            class: None,
            elapsed: std::time::Duration::from_millis(1),
            rows: None,
            ok: true,
            summary: "1 row".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_query_opens_in_the_file_of_its_newest_run_not_from_the_palette() {
        let path = PathBuf::from("reports").join("monthly.sql");
        // Run again from the palette: it still goes back to its file.
        let runs = [run(3, RunSource::Palette), run(2, RunSource::File(path.clone())), run(1, RunSource::Unknown)];
        assert_eq!(file_of(&runs), Some(path.clone()));
        // Run last in a query tab: no file to go back to.
        let runs = [run(3, RunSource::QueryTab { title: "Query 3".into() }), run(2, RunSource::File(path))];
        assert_eq!(file_of(&runs), None);
        assert_eq!(file_of(&[run(1, RunSource::Palette)]), None);
    }

    fn recent(key: u8, at_min: i64) -> RecentQuery {
        let at = chrono::Local::now() - chrono::Duration::minutes(at_min);
        RecentQuery {
            summary: QuerySummary {
                key: QueryKey([key; 16]),
                connection: Uuid::nil(),
                text: format!("SELECT {key}"),
                first_run: at,
                last_run: at,
                run_count: 1,
                last_ok: true,
                source_kind: jnana_db::SourceKind::QueryTab,
                imported: None,
                name: None,
                named_by: None,
            },
            last: None,
            ticks: vec![(Duration::from_millis(5), true)],
            run_names: 0,
            file: None,
        }
    }

    fn statement(key: u8, sql: &str, above: Above, current: bool) -> TabStatement {
        TabStatement {
            tab: EntityId::from(1u64),
            connection: Uuid::nil(),
            engine: jnana_db::Engine::Postgres,
            key: QueryKey([key; 16]),
            start: 20,
            line: 2,
            sql: sql.into(),
            above,
            current,
            file: None,
            title: "Query 2".into(),
            file_label: None,
            scratch: false,
        }
    }

    #[test]
    fn a_query_in_an_open_tab_goes_there_with_the_name_above_it() {
        let queries = vec![recent(1, 1), recent(2, 30)];
        let statements = vec![
            statement(1, "SELECT 1", Above::Jnana("One row".into()), true),
            statement(9, "SELECT 9", Above::Jnana("Nine, not run yet".into()), false),
            statement(8, "SELECT 8", Above::Nothing, false),
        ];
        let items = query_items(&queries, &statements, &Spots::new(), Path::new("/scratch"), &HashMap::new(), &Memory::default());
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_ref()).collect();
        assert_eq!(labels, vec!["One row", "SELECT 2", "Nine, not run yet"], "one row per query; unnamed, unrun ones stay out");
        let q = items[0].q.as_ref().unwrap();
        assert!(q.open && q.place == "this tab");
        assert_eq!(q.name.as_ref().unwrap().by, NamedBy::Jnana);
        assert!(matches!(&items[0].target, Target::Query { tab: Some(t), .. } if t.start == 20 && t.current));
        let new = items[2].q.as_ref().unwrap();
        assert_eq!(new.place, "Query 2");
        assert!(matches!(items[2].target, Target::Query { runs: 0, .. }));
        assert!(items[1].q.as_ref().unwrap().name.is_none() && items[1].mono, "no name yet: the SQL leads");
    }

    #[test]
    fn a_scratch_file_is_named_by_its_connection_never_its_id() {
        let dir = Path::new("/data/scratch");
        let id = Uuid::from_u128(0x53229d7e);
        let names: HashMap<Uuid, String> = [(id, "Shop Postgres".to_string())].into();
        let scratch = dir.join(format!("{id}.sql"));
        assert_eq!(file_label(&scratch, dir, &names), "Shop Postgres scratch", "QA: never the id");
        assert_eq!(file_label(&scratch, dir, &HashMap::new()), "Scratch file");
        assert_eq!(file_label(Path::new("/code/month_end.sql"), dir, &names), "month_end.sql");
        let mut st = statement(1, "SELECT 1", Above::Nothing, false);
        st.file = Some(scratch.clone());
        st.file_label = Some("Shop Postgres scratch".into());
        st.scratch = true;
        st.title = "Shop Postgres scratch".into();
        assert_eq!(tab_place(&st), "Shop Postgres scratch", "no line, no id");
        assert_eq!(in_tab(&st).file, None, "the preview says query tab");
        st.current = true;
        assert_eq!(tab_place(&st), "this tab");
        let file = QueryFile { path: scratch, exists: true };
        let now = chrono::Local::now();
        assert_eq!(history_place(Some(&file), Some("Shop Postgres scratch"), None, None, now, now), "Shop Postgres scratch");
    }

    #[test]
    fn a_query_lives_in_its_file_its_terminal_or_its_time() {
        use chrono::TimeZone as _;
        let now = chrono::Local.with_ymd_and_hms(2026, 12, 6, 9, 0, 0).unwrap();
        let at = chrono::Local.with_ymd_and_hms(2026, 12, 6, 7, 31, 0).unwrap();
        let file = QueryFile { path: PathBuf::from("payments_checks.sql"), exists: true };
        let spot = Spot { line: 12, above: Above::Nothing };
        assert_eq!(history_place(Some(&file), None, Some(&spot), None, at, now), "payments_checks.sql:12");
        assert_eq!(history_place(Some(&file), None, None, None, at, now), "payments_checks.sql");
        let mut terminal = run(1, RunSource::Terminal { title: "Terminal 1".into() });
        terminal.at = at;
        assert_eq!(history_place(None, None, None, Some(&terminal), at, now), "Terminal 1, 07:31");
        assert_eq!(history_place(None, None, None, None, at, now), "07:31");
        let yesterday = chrono::Local.with_ymd_and_hms(2026, 12, 5, 7, 31, 0).unwrap();
        assert_eq!(history_place(None, None, None, None, yesterday, now), "yesterday");
    }

    fn log_entry(seq: u64, origin: jnana_db::Origin, connection: Uuid, sql: &str) -> jnana_db::ActivityEntry {
        jnana_db::ActivityEntry {
            at: chrono::Local::now(),
            connection: "shop-pg".into(),
            connection_id: Some(connection),
            seq,
            origin,
            sql: sql.into(),
            elapsed: Duration::from_millis(seq),
            status: Ok("7 rows".into()),
            engine: Some(jnana_db::Engine::Postgres),
            // New fields (notices, the tab, …) take their defaults.
            ..Default::default()
        }
    }

    #[test]
    fn jnana_s_own_reads_come_from_activity_one_row_per_statement() {
        use jnana_db::Origin;
        let (shop, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let cols = "SELECT a.attname FROM pg_attribute a WHERE a.attrelid = $1";
        // Oldest first, as the log reads.
        let entries = vec![
            log_entry(1, Origin::Internal, shop, cols),
            log_entry(2, Origin::User, shop, "select 1"),
            log_entry(3, Origin::Internal, shop, "select   a.attname from pg_attribute a where a.attrelid = $1"),
            log_entry(4, Origin::Internal, other, cols),
            log_entry(5, Origin::Internal, shop, "SELECT current_schema()"),
        ];
        let items = jnana_read_items(&entries, Some(shop), "shop-pg");
        assert_eq!(items.len(), 2, "the user's statement and another connection's stay out; runs fold");
        assert!(items.iter().all(|i| i.label == JNANA_READS && i.q.as_ref().unwrap().by_jnana));
        assert!(matches!(items[0].target, Target::Query { ref sql, runs: 1, .. } if sql.as_ref() == "SELECT current_schema()"), "newest first");
        assert!(matches!(items[1].target, Target::Query { runs: 2, .. }));
        assert_eq!(items[1].q.as_ref().unwrap().ticks.len(), 2);
        assert!(jnana_read_items(&entries, None, "").is_empty());
    }

    #[test]
    fn a_name_above_wins_and_another_comment_is_the_user_s() {
        let kept = QName::new("Old name", NamedBy::Jnana);
        let (name, comment) = name_of(Some(&Above::Jnana("New name".into())), Some(kept.clone()));
        assert_eq!(name.unwrap().by, NamedBy::User, "a name changed in the editor is yours");
        assert!(comment.is_none());
        let (name, comment) = name_of(Some(&Above::Other("daily check for support".into())), None);
        assert!(name.is_none());
        assert_eq!(comment.as_deref(), Some("daily check for support"));
        assert_eq!(name_of(None, Some(kept.clone())).0, Some(kept));
        let text = "-- jnana: Refunded payments\nselect 1;";
        assert_eq!(spot_in(text, "select 1;", jnana_db::Engine::Postgres), Some(Spot { line: 2, above: Above::Jnana("Refunded payments".into()) }));
    }

    #[test]
    fn searched_queries_join_once_newest_first() {
        let mut queries = vec![recent(1, 1), recent(2, 30)];
        assert!(merge_queries(&mut queries, vec![recent(3, 10), recent(1, 1)]));
        let keys: Vec<u8> = queries.iter().map(|q| q.summary.key.0[0]).collect();
        assert_eq!(keys, vec![1, 3, 2]);
        assert!(!merge_queries(&mut queries, vec![recent(2, 30)]), "nothing new");
        let items = query_items(&queries, &[], &Spots::new(), Path::new("/scratch"), &HashMap::new(), &Memory::default());
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].label, "SELECT 1");
        assert!(matches!(items[1].target, Target::Query { runs: 1, .. }));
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

    #[test]
    fn only_the_front_connection_s_tables_queries_and_files_are_suggested() {
        let (front, other) = (Uuid::new_v4(), Uuid::new_v4());
        let on = |kind: Kind, key: &str, connection: Option<Uuid>| Item { connection, ..base(kind, key.into(), key) };
        let mut items = vec![
            on(Kind::Table, "orders-front", Some(front)),
            on(Kind::Table, "orders-other", Some(other)),
            on(Kind::Query, "query-other", Some(other)),
            on(Kind::File, "file-other", Some(other)),
            on(Kind::Scratch, "scratch-other", Some(other)),
            on(Kind::Scratch, "scratch-kept", None),
            on(Kind::QueryTab, "tab-other", Some(other)),
            on(Kind::Conn, "conn-other", None),
            on(Kind::Action, "action", None),
        ];
        front_only(&mut items, Some(front));
        let keys: Vec<&str> = items.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(keys, vec!["orders-front", "scratch-kept", "tab-other", "conn-other", "action"]);

        // No connection in front: nothing tied to one is suggested.
        let mut items = vec![on(Kind::Query, "query", Some(front)), on(Kind::Action, "action", None)];
        front_only(&mut items, None);
        assert_eq!(items.len(), 1);
    }
}
